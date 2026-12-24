// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cycling a card is one event that is both "discarded" and "cycled" (REQ-TRG-001,
//! REQ-ACT-001, REQ-DSL-014; CR 702.29).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

const SUBJECT: &str = "test.subject";
/// Life gained by the "cycles or discards" watcher, the "cycles" watcher and the card's own
/// "when you cycle this card" ability. The digits of the life total count each of them.
const DISCARD: i64 = 1;
const CYCLE: i64 = 10;
const OWN: i64 = 100;

fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": n}})
}
fn keyword(id: &str, name: &str, params: Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": id, "keyword": name, "params": params})
}
fn cycling() -> Value {
    keyword("k", "CYCLING", json!({"cost": free()}))
}
fn on(event: Value, n: i64, id: &str) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "effect": [gain(n)],
        "trigger": {"mode": "EVENT", "event": event}})
}
/// "When you cycle this card", naming `zones` as its zones of function, if any.
fn own(zones: Option<&[&str]>) -> Value {
    let mut a = on(
        json!({"kind": "CYCLED", "subject": {"ref": "SELF"}}),
        OWN,
        "own",
    );
    if let Some(z) = zones {
        a["functionsIn"] = json!(z);
    }
    a
}
fn watcher() -> CardDefinitionDSL {
    card(
        "test.watcher",
        "Enchantment",
        &[],
        "{0}",
        json!([
            on(json!({"kind": "DISCARDED"}), DISCARD, "d"),
            on(json!({"kind": "CYCLED"}), CYCLE, "c"),
        ]),
    )
}
fn subject(abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", &[], "{0}", abilities)
}
fn rock() -> CardDefinitionDSL {
    card("test.rock", "Artifact", &["Clue"], "{4}", json!([]))
}
/// Puts the artifacts of the hand into the library, so there is something to draw.
fn shelve() -> CardDefinitionDSL {
    let all = json!({"zones": ["HAND"], "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}});
    sorcery(
        "test.shelve",
        Value::Null,
        json!([{"op": "MOVE", "objects": all, "toZone": "LIBRARY"}]),
        &[],
    )
}
/// The watcher is on the battlefield, `subject` and `extra` are in hand, a rock is the library.
/// The `fields` enchantments of `extra` are put onto the battlefield first.
fn table(subject: CardDefinitionDSL, extra: &[CardDefinitionDSL], fields: &[&str]) -> Table {
    let mut cards = vec![(subject, 1), (watcher(), 1), (rock(), 1), (shelve(), 1)];
    cards.extend(extra.iter().map(|c| (c.clone(), 1)));
    let mut t = Table::new(&cards, 2, 0);
    t.act("test.shelve", None);
    t.act("test.watcher", None);
    for f in fields {
        t.act(f, None);
    }
    assert_eq!(t.life(1), 20);
    t
}
/// The ids of the abilities of the card `name` that are offered now.
fn offered(t: &Table, name: &str) -> Vec<String> {
    let ids: Vec<_> = t.objects("hands", name);
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    actions
        .iter()
        .filter_map(|a| match a {
            R::Activate { object, ability_id }
                if ids
                    .iter()
                    .any(|o| o["objectId"] == format!("OBJ_{}", object.get())) =>
            {
                Some(ability_id.clone())
            }
            _ => None,
        })
        .collect()
}
/// Activates the only ability of the card in hand and resolves everything. Searches and
/// discards take the first candidate.
fn use_it(t: &mut Table) {
    let ids = offered(t, SUBJECT);
    assert_eq!(ids.len(), 1, "one ability: {ids:?}");
    t.begin(SUBJECT, Some(&ids[0]));
    finish(t);
}
fn finish(t: &mut Table) {
    for _ in 0..80 {
        let q = t.request();
        match q.payload {
            ChoicePayload::PriorityAction { .. }
                if t.view()["zones"]["stack"] == json!([]) && q.chooser == P1 =>
            {
                return;
            }
            ChoicePayload::SelectObjectsFromZone { candidates } if !candidates.is_empty() => {
                t.answer(R::SubmitObjectSelection {
                    objects: vec![candidates[0]],
                });
            }
            _ => t.step(),
        }
    }
    panic!("the stack does not empty");
}

/// REQ-TRG-001, REQ-ACT-001; CR 702.29a, 702.29c, 702.29d: cycling a card fires a "cycles or
/// discards" ability (written with DISCARDED alone) exactly once and a "cycles" ability once.
#[test]
fn req_trg_001_cycling_is_one_discarded_and_cycled_occurrence() {
    let mut t = table(subject(json!([cycling()])), &[], &[]);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.count("hands", "test.rock"), 1, "drawn");
    assert_eq!(t.life(1), 20 + DISCARD + CYCLE);
}

/// REQ-TRG-001, REQ-DSL-014; CR 702.29e, 702.29f: typecycling is cycling.
#[test]
fn req_trg_001_typecycling_is_cycling() {
    let quality = json!({"pred": "HAS_SUBTYPE", "value": {"name": "Clue"}});
    let k = keyword("k", "CYCLING", json!({"cost": free(), "quality": quality}));
    let mut t = table(subject(json!([k, own(None)])), &[], &[]);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.count("hands", "test.rock"), 1, "searched");
    assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN);
}

/// REQ-TRG-001; CR 702.29c: "when you cycle this card" works from the graveyard, whether or
/// not the ability names its zones.
#[test]
fn req_trg_001_own_cycle_trigger_from_the_graveyard() {
    for zones in [
        None,
        Some(&["GRAVEYARD"][..]),
        Some(&["GRAVEYARD", "EXILE"][..]),
    ] {
        let mut t = table(subject(json!([cycling(), own(zones)])), &[], &[]);
        use_it(&mut t);
        assert_eq!(t.count("graveyards", SUBJECT), 1, "{zones:?}");
        assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN, "{zones:?}");
    }
}

/// REQ-TRG-001; CR 702.29c, 702.35a: the discard replaced by madness, the card is in exile and
/// its "when you cycle this card" ability still triggers.
#[test]
fn req_trg_001_own_cycle_trigger_after_madness() {
    let madness = keyword("m", "MADNESS", json!({"cost": [free()]}));
    for zones in [
        None,
        Some(&["GRAVEYARD"][..]),
        Some(&["GRAVEYARD", "EXILE"][..]),
    ] {
        let mut t = table(
            subject(json!([cycling(), madness.clone(), own(zones)])),
            &[],
            &[],
        );
        // The madness cast is declined.
        t.accept = false;
        use_it(&mut t);
        assert_eq!(t.count("battlefield", SUBJECT), 0, "{zones:?}");
        assert!(
            t.asked
                .iter()
                .any(|(_, cr, _)| cr.starts_with("702.35") || cr == "CR 702.35a"),
            "{zones:?}: madness applied: {:?}",
            t.asked
        );
        assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN, "{zones:?}");
    }
}

/// REQ-TRG-001; CR 702.29c, 614.6: the discard redirected to exile by a replacement effect.
#[test]
fn req_trg_001_own_cycle_trigger_after_a_replacement() {
    let redirect = json!([{"kind": "REPLACEMENT", "abilityId": "r",
        "match": {"event": "ZONE_CHANGE", "filters": {"to": "GRAVEYARD"},
            "affected": {"pred": "HAS_CARD_TYPE", "value": {"name": "Creature"}}},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]}]);
    let rip = card("test.redirect", "Enchantment", &[], "{0}", redirect);
    for zones in [
        None,
        Some(&["GRAVEYARD"][..]),
        Some(&["GRAVEYARD", "EXILE"][..]),
    ] {
        let mut t = table(
            subject(json!([cycling(), own(zones)])),
            std::slice::from_ref(&rip),
            &["test.redirect"],
        );
        use_it(&mut t);
        assert_eq!(t.count("exile", SUBJECT), 1, "{zones:?}: redirected");
        assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN, "{zones:?}");
    }
}

/// REQ-TRG-001, REQ-ACT-001; CR 702.29a, 702.29c, 611.2c: cycling granted to a card in hand
/// by a resolved effect is cycling too.
#[test]
fn req_trg_001_granted_cycling() {
    let cards = json!({"zones": ["HAND"], "pred": "HAS_CARD_TYPE",
        "value": {"name": "Creature"}});
    let grant = json!([{"op": "CREATE_CONTINUOUS_EFFECT",
        "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "6", "affected": cards,
            "modification": {"op": "ADD_KEYWORD", "keyword": "CYCLING",
                "params": {"cost": free()}}}]}]);
    let teacher = sorcery("test.teacher", Value::Null, grant, &[]);
    let mut t = table(subject(json!([own(None)])), &[teacher], &["test.teacher"]);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.count("hands", "test.rock"), 1, "drawn");
    assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN);
}

/// REQ-TRG-001; CR 702.29a, 702.29c, 702.53a, 702.77a: any other "discard this card" cost is
/// not cycling.
#[test]
fn req_trg_001_other_discard_costs_are_not_cycling() {
    let discard_self = json!({"kind": "ACTIVATED", "abilityId": "k", "functionsIn": ["HAND"],
        "cost": [{"cost": "DISCARD", "selector": {"ref": "SELF"}, "count": {"LITERAL": 1}}],
        "effect": [gain(0)]});
    let others = [
        keyword("k", "TRANSMUTE", json!({"cost": free()})),
        keyword("k", "REINFORCE", json!({"n": 1, "cost": free()})),
        discard_self,
    ];
    for ability in others {
        let mut t = table(
            subject(json!([ability.clone(), own(None)])),
            &[card("test.bear", "Creature", &[], "{0}", json!([]))],
            &["test.bear"],
        );
        use_it(&mut t);
        assert_eq!(t.count("graveyards", SUBJECT), 1, "{ability}");
        assert_eq!(t.life(1), 20 + DISCARD, "{ability}");
    }
}

/// REQ-TRG-001; CR 702.29c: a discard by an effect is not cycling.
#[test]
fn req_trg_001_effect_discard_is_not_cycling() {
    let all = json!([{"op": "DISCARD", "player": {"ref": "CONTROLLER"},
        "count": {"LITERAL": 2}}]);
    let loot = sorcery("test.loot", Value::Null, all, &[]);
    let mut t = table(subject(json!([cycling(), own(None)])), &[loot], &[]);
    t.act("test.loot", None);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.life(1), 20 + DISCARD);
}

/// The objects on the stack.
fn stack(t: &Table) -> Vec<Value> {
    t.view()["zones"]["stack"].as_array().unwrap().clone()
}

/// REQ-TRG-001; CR 702.29c, 603.3: the trigger happens when the cost is paid, so it resolves
/// before the cycling ability and does not depend on that ability resolving.
#[test]
fn req_trg_001_cycle_trigger_resolves_before_the_cycling_ability() {
    let mut t = table(subject(json!([cycling(), own(None)])), &[], &[]);
    let id = offered(&t, SUBJECT).remove(0);
    t.begin(SUBJECT, Some(&id));
    assert!(
        stack(&t).len() > 1,
        "triggers above the ability: {:?}",
        stack(&t)
    );
    for _ in 0..20 {
        if t.life(1) == 20 + DISCARD + CYCLE + OWN {
            break;
        }
        t.step();
    }
    assert_eq!(t.life(1), 20 + DISCARD + CYCLE + OWN);
    assert_eq!(t.count("hands", "test.rock"), 0, "not drawn yet");
    finish(&mut t);
    assert_eq!(t.count("hands", "test.rock"), 1);
}
