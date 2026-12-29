// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Alternative costs of cards that an effect lets a player cast from exile or a graveyard
//! (REQ-CAST-001, REQ-DSL-013; CR 118.9, 601.3, 702.37c, 708.4). Synthetic cards only.
#[path = "spec_api_hand_support.rs"]
mod hand;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use hand::*;
use serde_json::{Value, json};

/// The offered casts of the probe: mode and answer.
fn offers(t: &Table) -> Vec<(String, R)> {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    let own: Vec<Value> = ["hands", "graveyards", "exile"]
        .iter()
        .flat_map(|zone| t.objects(zone, "test.probe"))
        .map(|o| o["objectId"].clone())
        .collect();
    actions
        .into_iter()
        .filter_map(|a| match &a {
            R::InitiateCast {
                object, cast_mode, ..
            } if own.contains(&json!(format!("OBJ_{}", object.get()))) => {
                Some((cast_mode.clone(), a))
            }
            _ => None,
        })
        .collect()
}

/// Answers the pending question; takes the alternative cost and pays with mana abilities.
fn step(t: &mut Table) {
    if let ChoicePayload::PayManaAndCosts {
        auto_pay,
        mana_abilities,
        ..
    } = t.request().payload
    {
        t.answer(R::PayCosts {
            auto_pay,
            methods: vec![],
            mana_abilities: if auto_pay { vec![] } else { mana_abilities },
        });
        return;
    }
    let q = t.request();
    if let ChoicePayload::ChooseCostsAndX { .. } = q.payload
        && let mut answer = q.default_on_timeout
        && let R::ConfigureCosts { alternative, .. } = &mut answer
    {
        *alternative = Some(0);
        t.answer(answer);
    } else {
        t.step();
    }
}

fn modes(t: &Table) -> Vec<String> {
    offers(t).into_iter().map(|o| o.0).collect()
}

/// A player with three mana and a creature with `keyword` and the mana cost `cost`, which has
/// moved from hand to `zone`; the permission has the extra parameters `scope`.
fn moved(keyword: &str, params: &Value, cost: &str, zone: &str, scope: &Value) -> Table {
    let probe = card(
        "test.probe",
        "Creature",
        &[],
        cost,
        json!([{"kind": "KEYWORD", "abilityId": "kw", "keyword": keyword, "params": params}]),
    );
    let make = json!([{"kind": "ACTIVATED", "abilityId": "make", "isManaAbility": true,
        "cost": [{"cost": "TAP_SOURCE"}],
        "effect": [{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
            "params": {"mana": "{C}{C}{G}"}}]}]);
    let rock = card("test.rock", "Artifact", &[], "{0}", make);
    let mut effect = vec![json!({"op": "MOVE", "toZone": zone,
        "objects": {"zones": ["HAND"], "op": "AND", "conditions": [
            {"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}},
            {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}}]}})];
    if zone == "EXILE" {
        effect.push(
            json!({"op": "PLAY_PERMISSION_GRANT", "objects": {"zones": ["EXILE"]},
            "duration": {"kind": "UNTIL_END_OF_TURN"}, "who": {"ref": "CONTROLLER"}}),
        );
    }
    let mut rule = json!({"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST",
        "zone": "GRAVEYARD"});
    if !scope.is_null() {
        rule["objects"] = scope.clone();
    }
    let allow = card(
        "test.allow",
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind": "STATIC", "abilityId": "allow", "effects": [rule]}]),
    );
    let shift = sorcery("test.shift", Value::Null, json!(effect), &[]);
    let mut t = Table::new(&[(probe, 1), (rock, 1), (allow, 1), (shift, 1)], 2, 0);
    t.act("test.rock", None);
    t.act("test.allow", None);
    t.act("test.shift", None);
    t
}

/// REQ-CAST-001, CR 118.9, 601.3, 702.37c: a permission to cast the card from another zone
/// allows each alternative cost that is not limited to one zone.
#[test]
fn req_cast_001_alternative_costs_from_permitted_zones() {
    let morph = json!({"cost": {"cost": "PAY_MANA", "mana": "{1}"}});
    let evoke = json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}]});
    for zone in ["EXILE", "GRAVEYARD"] {
        for (keyword, params) in [("MORPH", &morph), ("EVOKE", &evoke)] {
            let t = moved(keyword, params, "{3}", zone, &Value::Null);
            let mut all = modes(&t);
            all.sort();
            let mut expected = vec!["NORMAL".to_owned(), keyword.to_owned()];
            expected.sort();
            assert_eq!(all, expected, "{keyword} from {zone}");

            let mut t = moved(keyword, params, "{9}", zone, &Value::Null);
            let offered = offers(&t);
            assert_eq!(modes(&t), [keyword], "{keyword} from {zone}");
            t.answer(offered[0].1.clone());
            for _ in 0..40 {
                if matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
                    && t.view()["zones"]["stack"] == json!([])
                {
                    break;
                }
                step(&mut t);
            }
            // The morph is a face-down permanent; the evoked creature was sacrificed.
            let v = t.view();
            let creatures = v["zones"]["battlefield"].as_array().unwrap().len() - 2;
            let left = usize::from(keyword == "EVOKE");
            assert_eq!(creatures, 1 - left, "{keyword} from {zone}");
            assert_eq!(t.count("graveyards", "test.probe"), left, "{keyword}");
            assert_eq!(t.count("exile", "test.probe"), 0, "{keyword} from {zone}");
        }
    }
}

/// REQ-CAST-001, CR 702.170a, 702.35a, 702.185a: an alternative cost that is tied to a zone or
/// to its own permission is not added by a general one.
#[test]
fn req_cast_001_zone_bound_alternative_costs_stay_bound() {
    let cost = json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}]});
    for keyword in ["MADNESS", "FORETELL", "PLOT", "WARP"] {
        let t = moved(keyword, &cost, "{9}", "EXILE", &Value::Null);
        assert_eq!(modes(&t), [""; 0], "{keyword}");
    }
}

/// REQ-CAST-001, REQ-DSL-013, CR 702.37c, 708.4: a permission is applied to the face-down
/// characteristics when the card is cast face down.
#[test]
fn req_cast_001_permission_sees_the_face_down_spell() {
    let morph = json!({"cost": {"cost": "PAY_MANA", "mana": "{1}"}});
    let green = json!({"pred": "HAS_COLOR", "value": {"name": "green"}});
    for (scope, expected) in [
        (green.clone(), "NORMAL"),
        (json!({"op": "NOT", "condition": green}), "MORPH"),
    ] {
        let mut scope = scope;
        scope["zones"] = json!(["STACK"]);
        let t = moved("MORPH", &morph, "{2}{G}", "GRAVEYARD", &scope);
        assert_eq!(modes(&t), [expected], "{scope}");
    }
}

/// REQ-CAST-001, CR 118.9, 716.3d: the card of a resolved Adventure may be played from exile
/// for its alternative cost too.
#[test]
fn req_cast_001_alternative_cost_after_an_adventure() {
    let evoke = json!([{"kind": "KEYWORD", "abilityId": "kw", "keyword": "EVOKE",
        "params": {"cost": [{"cost": "PAY_MANA", "mana": "{0}"}]}}]);
    let mut probe = card("test.probe", "Creature", &[], "{9}", evoke);
    let journey = json!([{"kind": "SPELL", "abilityId": "journey", "effect": [
        {"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}]}]);
    let mut face = card("test.probe", "Sorcery", &[], "{0}", journey)
        .faces
        .remove(0);
    face.face_kind = FaceKind::Adventure;
    probe.faces.push(face);
    probe.layout = LayoutBehavior::Adventurer;
    let mut t = Table::new(&[(probe.seal().unwrap(), 1)], 2, 0);
    let journey = offers(&t)
        .into_iter()
        .find(|(_, a)| matches!(a, R::InitiateCast { face_index: 1, .. }))
        .expect("the Adventure is offered");
    t.answer(journey.1);
    for _ in 0..20 {
        if t.count("exile", "test.probe") == 1 {
            break;
        }
        step(&mut t);
    }
    assert_eq!(t.life(1), 21);
    assert_eq!(modes(&t), ["EVOKE"]);
}

/// REQ-CAST-001, CR 118.9a, 601.2f. A permission for a free cast
/// does not also grant another alternative cost.
#[test]
fn req_cast_001_free_permission_is_an_alternative_cost() {
    let probe = card(
        "test.probe",
        "Creature",
        &[],
        "{9}",
        json!([{"kind":"KEYWORD","abilityId":"ev","keyword":"EVOKE","params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}}]),
    );
    let shift = sorcery(
        "test.shift",
        Value::Null,
        json!([
            {"op":"MOVE","objects":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},"toZone":"EXILE"},
            {"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"]},
            "duration":{"kind":"UNTIL_END_OF_TURN"},"who":{"ref":"CONTROLLER"},"alsoAs":"PLAY_WITHOUT_PAYING"}
        ]),
        &[],
    );
    let mut t = Table::new(&[(probe, 1), (shift, 1)], 2, 0);
    t.act("test.shift", None);
    assert_eq!(modes(&t), ["WITHOUT_PAYING"]);
    let answer = offers(&t)[0].1.clone();
    t.answer(answer);
    for _ in 0..40 {
        if t.count("battlefield", "test.probe") == 1 {
            break;
        }
        t.step();
    }
    assert_eq!(t.count("battlefield", "test.probe"), 1);
    assert_eq!(t.count("exile", "test.probe"), 0);
}
