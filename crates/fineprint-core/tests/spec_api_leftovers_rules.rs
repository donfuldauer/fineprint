// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Permissions, prohibitions and conditions of whole cards: loyalty abilities at instant speed, cards
//! that can't enter from a graveyard or library, a bonus for the types of the cards exiled with the
//! permanent, and an entry that asks for a card to behold (REQ-CAST-001, REQ-DSL-014,
//! REQ-EVENT-001, REQ-ING-008; CR 101.2, 606.3, 607.2a, 614.1c). Public match API only; synthetic
//! cards only.

#[path = "spec_api_registration_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::zones::ZoneId;
use support::*;

const CARD: &str = "test.subject";
const LAW: &str = "test.law";

fn law(rule: Value) -> CardDefinitionDSL {
    card(
        LAW,
        "Artifact",
        &[],
        "{0}",
        json!([fixed("law", json!([rule]))]),
    )
}
fn permission() -> Value {
    let own = json!({"pred": "CONTROLLED_BY", "player": you()});
    json!({"type": "RULE", "kind": "TIMING_PERMISSION", "action": "LOYALTY", "timing": "INSTANT",
        "players": you(), "objects": within("BATTLEFIELD", both(&[has_type("Luminary"), own]))})
}
fn ban() -> Value {
    json!({"type": "RULE", "kind": "PROHIBITION", "action": "ENTER_BATTLEFIELD",
        "objects": {"zones": ["GRAVEYARD", "LIBRARY"], "pred": "IS_CREATURE"}})
}

/// REQ-ING-008, REQ-DSL-014: a rule with a part that play wouldn't read is refused.
#[test]
fn req_ing_008_new_rule_actions_state_exactly_their_terms() {
    for rule in [permission(), ban()] {
        accepted(&law(rule.clone()));
        for (key, value) in [("objects", json!("all")), ("maxUses", json!(1))] {
            let mut bad = rule.clone();
            bad[key] = value;
            refused(&law(bad), &[rule["action"].as_str().unwrap()]);
        }
    }
    let mut everywhere = ban();
    everywhere["objects"] = json!({"zones": ["STACK"], "pred": "IS_CREATURE"});
    refused(&law(everywhere), &["ENTER_BATTLEFIELD"]);
}

/// REQ-CAST-001, REQ-DSL-014, CR 606.3: until end of turn the loyalty ability can be activated in an
/// opponent's turn, but still only once.
#[test]
fn req_cast_001_loyalty_abilities_at_instant_speed() {
    let mut up = activated(
        "up",
        json!([{"cost": "LOYALTY", "delta": lit(1)}]),
        json!([gain(10)]),
    );
    up["isLoyalty"] = json!(true);
    let mut subject = card(CARD, "Luminary", &[], "{0}", json!([up]));
    subject.faces[0].loyalty = Some(3);
    let grant = json!([{"op": "CREATE_CONTINUOUS_EFFECT", "effects": [permission()],
        "duration": {"kind": "UNTIL_END_OF_TURN"}}]);
    let mut t = game(vec![subject.seal().unwrap(), console(&[("grant", grant)])]);
    let id = in_hand(&mut t, CARD);
    cast(&mut t, id, "NORMAL");
    complete(&mut t);
    let id = found(&t, "battlefield", CARD);
    let desk = field(&mut t, CONSOLE);
    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    assert!(!ability_offered(&t, id, "up"), "CR 606.3");
    respond_with(&mut t, desk, "grant");
    let turn = |t: &mut Table| {
        for _ in 0..4 {
            if t.request().chooser == P1 {
                return;
            }
            submit(t, R::PassPriority);
        }
        panic!("player 1 gets no priority");
    };
    turn(&mut t);
    assert!(ability_offered(&t, id, "up"), "with the permission");
    let life = t.life(1);
    activate(&mut t, id, "up");
    complete(&mut t);
    assert_eq!(t.life(1), life + 10);
    turn(&mut t);
    assert!(!ability_offered(&t, id, "up"), "once each turn");
    until(&mut t, 4, "PRECOMBAT_MAIN", None, P1);
    assert!(!ability_offered(&t, id, "up"), "the permission ended");
}

/// REQ-EVENT-001, REQ-DSL-014, CR 101.2: the creature card stays in the graveyard, the artifact
/// card enters, and a creature spell still resolves.
#[test]
fn req_event_001_creature_cards_cant_enter_from_a_graveyard() {
    let own = json!({"zones": ["GRAVEYARD"], "pred": "OWNED_BY", "player": you()});
    let raise = json!([{"op": "MOVE", "objects": own, "toZone": "BATTLEFIELD"}]);
    for banned in [false, true] {
        let mut t = game(vec![
            law(ban()),
            creature(CARD, 2),
            card(THING, "Artifact", &[], "{0}", json!([])),
            console(&[("raise", raise.clone())]),
        ]);
        if banned {
            field(&mut t, LAW);
        }
        let desk = field(&mut t, CONSOLE);
        put(&mut t, CARD, ZoneId::Graveyard(P1), P1);
        put(&mut t, THING, ZoneId::Graveyard(P1), P1);
        activate(&mut t, desk, "raise");
        complete(&mut t);
        let there = usize::from(!banned);
        assert_eq!(t.count("battlefield", CARD), there, "banned: {banned}");
        assert_eq!(t.count("graveyards", CARD), 1 - there, "banned: {banned}");
        assert_eq!(t.count("battlefield", THING), 1, "banned: {banned}");
        let spell = in_hand(&mut t, CARD);
        cast(&mut t, spell, "NORMAL");
        complete(&mut t);
        assert_eq!(t.count("battlefield", CARD), there + 1, "banned: {banned}");
    }
}

/// REQ-DSL-014, REQ-LAYER-001, CR 607.2a, 613.1: the bonus starts with the fourth card type among
/// the cards that this permanent exiled. A card that something else exiled doesn't count.
#[test]
fn req_dsl_014_a_bonus_reads_the_types_exiled_with_the_permanent() {
    let link = "action.linked.exiled.shared.bonus";
    let kept = "action.linked.selection.shared.bonus";
    let subject = json!([
        {"kind": "ACTIVATED", "abilityId": "take", "linkIds": [link],
            "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}],
            "targets": [target(0, json!({"zones": ["GRAVEYARD"], "pred": "IS_CARD_OR_TOKEN"}))],
            "effect": [
                {"op": "REMEMBER", "key": kept, "into": "MEMORY",
                    "objects": {"ref": "TARGET", "slot": 0}},
                {"op": "MOVE", "objects": {"ref": "REMEMBERED", "key": kept}, "toZone": "EXILE"}]},
        {"kind": "STATIC", "abilityId": "bonus", "linkIds": [link],
            "condition": {"pred": "COMPARE", "cmp": "GE", "rhs": lit(4),
                "lhs": {"DISTINCT": {"attr": "CARD_TYPE", "selector": {"zones": ["EXILE"],
                    "pred": "SAME_AS", "ref": "LINKED", "linkId": link}}}},
            "effects": [part("7c", itself(),
                json!({"op": "MODIFY_PT", "power": 4, "toughness": 4}))]}
    ]);
    let subject = with_power(card(CARD, "Creature", &[], "{0}", subject), 2);
    accepted(&subject);
    let kinds = ["Artifact", "Enchantment", "Instant", "Sorcery"];
    let names = kinds.map(|k| format!("test.{}", k.to_lowercase()));
    let mut cards = vec![subject];
    cards.extend(
        kinds
            .iter()
            .zip(&names)
            .map(|(k, id)| card(id, k, &[], "{0}", json!([]))),
    );
    let mut t = game(cards);
    let id = field(&mut t, CARD);
    let strength =
        |t: &Table| t.objects("battlefield", CARD)[0]["evaluatedCharacteristics"]["power"].clone();
    put(&mut t, &names[3], ZoneId::Exile, P1);
    for (n, name) in names.iter().enumerate() {
        assert_eq!(strength(&t), json!(2), "{n} types");
        let fuel = put(&mut t, name, ZoneId::Graveyard(P1), P1);
        activate(&mut t, id, "take");
        if matches!(t.request().payload, ChoicePayload::ChooseTargets { .. }) {
            choose_targets(&mut t, &[fuel]);
        }
        complete(&mut t);
    }
    assert_eq!(strength(&t), json!(6));
}

/// REQ-EVENT-001, REQ-DSL-014, CR 614.1c: the land enters untapped if its controller chooses an Elf
/// that they control or reveals an Elf card from their hand.
#[test]
fn req_event_001_an_entry_may_behold() {
    let behold = json!({"kind": "REPLACEMENT", "abilityId": "enter",
        "match": {"event": "ENTERS", "affected": itself()},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"tapUnlessBehold":
            {"pred": "HAS_SUBTYPE", "value": {"name": "Elf"}}}}]});
    let land = card(CARD, "Land", &[], "", json!([behold]));
    accepted(&land);
    let elf = card("test.elf", "Creature", &["Elf"], "{99}", json!([]));
    let places = [
        (None, false),
        (Some(ZoneId::Hand(P1)), true),
        (Some(ZoneId::Battlefield), true),
        (Some(ZoneId::Graveyard(P1)), false),
    ];
    for (place, able) in places {
        for wanted in [false, true] {
            let mut t = game(vec![land.clone(), elf.clone()]);
            let shown = place.map(|zone| put(&mut t, "test.elf", zone, P1));
            let id = in_hand(&mut t, CARD);
            submit(
                &mut t,
                R::PlayLand {
                    object: id,
                    face_index: 0,
                },
            );
            let mut asked: Vec<ObjectId> = vec![];
            while !has_priority(&t) {
                let q = t.request();
                let answer = if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload
                {
                    asked.extend(candidates);
                    let take = usize::from(wanted).min(candidates.len());
                    R::SubmitObjectSelection {
                        objects: candidates[..take].to_vec(),
                    }
                } else {
                    reply(&q, true)
                };
                submit(&mut t, answer);
            }
            if able {
                assert_eq!(asked, [shown.unwrap()], "{place:?}");
            } else {
                assert!(asked.is_empty(), "{place:?}: {asked:?}");
            }
            assert_eq!(
                t.objects("battlefield", CARD)[0]["status"]["tapped"],
                json!(!(able && wanted)),
                "{place:?} {wanted}"
            );
        }
    }
}
