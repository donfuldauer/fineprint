// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! HAUNT on instants and sorceries in live matches (REQ-DSL-014, CR 702.55).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use hand::*;
use serde_json::{Value, json};

fn token() -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1},
        "inline": {"cardTypes": ["Creature"], "power": 2, "toughness": 2}})
}
fn creature_target() -> Value {
    json!([{"slot": 0, "min": 1, "max": 1,
        "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}])
}
fn haunt() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "haunt", "keyword": "HAUNT"})
}

/// REQ-DSL-014, CR 702.55a, 608.2n. The last step of its resolution puts a sorcery with haunt
/// into the graveyard, and the trigger exiles it.
#[test]
fn resolved_sorcery_with_haunt_is_exiled() {
    let spell = sorcery("test.haunt", Value::Null, json!([token()]), &[haunt()]);
    let mut t = Table::new(&[(spell, 1)], 2, 0);
    t.act("test.haunt", None);
    assert_eq!(t.count("graveyards", "test.haunt"), 0);
    assert_eq!(t.count("exile", "test.haunt"), 1);
}

/// REQ-DSL-014, CR 702.55a, 608.2b, 701.6a. A sorcery with haunt that does not resolve, or
/// that is countered, stays in the graveyard.
#[test]
fn unresolved_sorcery_with_haunt_stays_in_the_graveyard() {
    let destroy = json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]);
    let instant = |effect: Value, targets: Value| {
        let mut spell = json!({"kind": "SPELL", "abilityId": "run", "effect": effect});
        if !targets.is_null() {
            spell["targets"] = targets;
        }
        card("test.answer", "Instant", &[], "{0}", json!([spell]))
    };
    let counter = instant(
        json!([{"op": "COUNTER_SPELL", "objects": {"ref": "TARGET", "slot": 0}}]),
        json!([{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}]),
    );
    let wipe = instant(
        json!([{"op": "DESTROY", "objects": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE",
            "value": {"name": "Beast"}}}]),
        Value::Null,
    );
    for answer in [counter, wipe] {
        let mut t = Table::new(
            &[
                (
                    card("test.beast", "Creature", &["Beast"], "{0}", json!([])),
                    1,
                ),
                (card("test.bear", "Creature", &[], "{0}", json!([])), 1),
                (
                    sorcery("test.haunt", creature_target(), destroy.clone(), &[haunt()]),
                    1,
                ),
                (answer, 1),
            ],
            2,
            0,
        );
        t.act("test.beast", None);
        t.act("test.bear", None);
        t.begin("test.haunt", None);
        t.act("test.answer", None);
        assert_eq!(t.count("battlefield", "test.bear"), 1);
        assert_eq!(t.count("graveyards", "test.haunt"), 1);
        assert_eq!(t.count("exile", "test.haunt"), 0);
    }
}

// ---------------------------------------------------------------------------------------------
// What the abilities of a card read through the links of its HAUNT and CRAFT abilities.

const HAUNTER: &str = "test.haunter";

fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn linked(name: &str) -> Value {
    json!({"ref": "LINKED", "linkId": name})
}
fn haunt_as(id: &str, link: &str) -> Value {
    json!({"kind": "KEYWORD", "abilityId": id, "keyword": "HAUNT", "linkIds": [link]})
}
fn gain(amount: Value) -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": amount}])
}
/// "When the creature it haunts does `event`, `effect`."
fn from_exile(id: &str, link: &str, event: &str, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "functionsIn": ["EXILE"], "effect": effect,
        "trigger": {"mode": "EVENT", "event": {"kind": event, "subject": linked(link)}}})
}
fn beast() -> CardDefinitionDSL {
    card("test.beast", "Creature", &["Beast"], "{0}", json!([]))
}
fn destroy(id: &str, subtype: &str) -> CardDefinitionDSL {
    let what = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE",
        "value": {"name": subtype}});
    sorcery(
        id,
        Value::Null,
        json!([{"op": "DESTROY", "objects": what}]),
        &[],
    )
}
/// A sorcery that moves the cards named by their only subtype between zones.
fn put(id: &str, subtype: &str, from: &str, to: &str) -> CardDefinitionDSL {
    let what = json!({"zones": [from], "pred": "HAS_SUBTYPE", "value": {"name": subtype}});
    let effect = json!([{"op": "MOVE", "objects": what, "toZone": to}]);
    sorcery(id, Value::Null, effect, &[])
}
/// A beast is on the battlefield and haunted by a card with `abilities`: a creature that died or
/// a sorcery that resolved.
fn haunted(spell: bool, abilities: &[Value], extra: &[CardDefinitionDSL]) -> Table {
    let haunter = if spell {
        sorcery(HAUNTER, Value::Null, gain(json!({"LITERAL": 0})), abilities)
    } else {
        card(HAUNTER, "Creature", &["Elf"], "{0}", json!(abilities))
    };
    let mut cards = vec![
        (haunter, 1),
        (beast(), 1),
        (destroy("test.kill", "Elf"), 1),
        (destroy("test.slay", "Beast"), 1),
    ];
    cards.extend(extra.iter().map(|c| (c.clone(), 1)));
    let mut t = Table::new(&cards, 2, 0);
    if spell {
        t.act("test.beast", None);
        t.act(HAUNTER, None);
    } else {
        t.act(HAUNTER, None);
        t.act("test.beast", None);
        t.act("test.kill", None);
    }
    assert_eq!(t.count("exile", HAUNTER), 1);
    assert_eq!(t.life(1), 20);
    t
}

/// REQ-DSL-014, REQ-TRG-001, CR 702.55b, 702.55c, 603.10a, 608.2h. The exiled card triggers when
/// the creature it haunts dies, and reads that creature as it last existed.
#[test]
fn req_trg_001_haunting_card_sees_its_creature_die() {
    let power = json!({"ATTR": {"ref": "LINKED", "linkId": "prey", "attr": "POWER"}});
    for spell in [false, true] {
        let abilities = [
            haunt_as("haunt", "prey"),
            from_exile("dies", "prey", "DIES", gain(power.clone())),
        ];
        let mut t = haunted(spell, &abilities, &[]);
        let root = t.session;
        let deck = [
            (HAUNTER, 1),
            ("test.beast", 1),
            ("test.kill", 1),
            ("test.slay", 1),
        ];
        let mut copies = vec![t.restored(), t.fork(None, &[]), root];
        copies.push(t.fork(Some(P1), &deck));
        copies.push(t.fork(Some(P2), &deck));
        for session in copies {
            t.session = session;
            t.act("test.slay", None);
            assert_eq!(t.life(1), 22, "spell: {spell}");
        }
    }
}

/// REQ-TRG-001, CR 702.55b. Another creature is not the one it haunts; the haunted object still
/// is when it is no longer a creature.
#[test]
fn req_trg_001_haunted_object_need_not_be_a_creature() {
    let abilities = [
        haunt_as("haunt", "prey"),
        from_exile("dies", "prey", "DIES", gain(json!({"LITERAL": 3}))),
    ];
    let beasts = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE",
        "value": {"name": "Beast"}});
    let become_rock = json!([{"op": "CREATE_CONTINUOUS_EFFECT",
        "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [{"type": "CHAR", "layer": "4", "affected": beasts,
            "modification": {"op": "SET_TYPES", "cardTypes": ["Artifact"]}}]}]);
    let wipe = json!([{"op": "DESTROY", "objects": of_type("Artifact")}]);
    let extra = [
        card("test.bear", "Creature", &["Bear"], "{0}", json!([])),
        destroy("test.trap", "Bear"),
        sorcery("test.petrify", Value::Null, become_rock, &[]),
        sorcery("test.crush", Value::Null, wipe, &[]),
    ];
    let mut t = haunted(false, &abilities, &extra);
    t.act("test.bear", None);
    t.act("test.trap", None);
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    assert_eq!(t.life(1), 20, "another creature");
    t.act("test.petrify", None);
    t.act("test.crush", None);
    assert_eq!(t.count("graveyards", "test.beast"), 1);
    assert_eq!(t.life(1), 23);
}

/// REQ-DSL-014, CR 702.55b, 400.7. The link ends when the card leaves exile, also if it comes
/// back, and a card that was exiled in another way haunts nothing.
#[test]
fn req_dsl_014_haunting_ends_when_the_card_leaves_exile() {
    let abilities = [
        haunt_as("haunt", "prey"),
        from_exile("dies", "prey", "DIES", gain(json!({"LITERAL": 3}))),
    ];
    let extra = [
        put("test.back", "Elf", "EXILE", "HAND"),
        put("test.away", "Elf", "HAND", "EXILE"),
    ];
    let mut t = haunted(false, &abilities, &extra);
    t.act("test.back", None);
    t.act("test.away", None);
    // Both cards: player 2 had one in hand.
    assert_eq!(t.count("exile", HAUNTER), 2);
    t.act("test.slay", None);
    assert_eq!(t.life(1), 20);
}

/// REQ-DSL-014, REQ-TRG-001, CR 702.55b, 607.3. Two instances keep their own link: only the one
/// whose ability exiled the card haunts.
#[test]
fn req_dsl_014_two_haunt_instances_do_not_share_a_link() {
    let abilities = [
        haunt_as("h1", "one"),
        haunt_as("h2", "two"),
        from_exile("d1", "one", "DIES", gain(json!({"LITERAL": 1}))),
        from_exile("d2", "two", "DIES", gain(json!({"LITERAL": 10}))),
    ];
    let mut t = haunted(false, &abilities, &[]);
    t.act("test.slay", None);
    let life = t.life(1);
    assert!(life == 21 || life == 30, "exactly one link: {life}");
}

/// REQ-TRG-001, CR 702.55b, 603.4. The condition and the effect of an ability read the link too.
#[test]
fn req_trg_001_haunt_link_in_effects_and_conditions() {
    // At each end step, if the creature it haunts is there, sacrifice it.
    let at_end = json!({"kind": "TRIGGERED", "abilityId": "end", "functionsIn": ["EXILE"],
        "interveningIf": {"pred": "COMPARE", "cmp": "EQ", "lhs": {"COUNT": linked("prey")},
            "rhs": {"LITERAL": 1}},
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"ref": "CONTROLLER"}},
        "effect": [{"op": "DESTROY", "objects": linked("prey")}]});
    let mut t = haunted(false, &[haunt_as("haunt", "prey"), at_end], &[]);
    assert_eq!(t.count("battlefield", "test.beast"), 1);
    for _ in 0..200 {
        if t.view()["turnInfo"]["turnNumber"] == 2 {
            break;
        }
        t.step();
    }
    assert_eq!(t.count("graveyards", "test.beast"), 1);
}

const MAKER: &str = "test.maker";

/// CRAFT with one material of each of `kinds`, linked as `link`.
fn craft(id: &str, kinds: &[&str], link: &str) -> Value {
    let materials: Vec<_> = kinds
        .iter()
        .map(|k| json!({"pred": "HAS_SUBTYPE", "value": {"name": k}}))
        .collect();
    json!({"kind": "KEYWORD", "abilityId": id, "keyword": "CRAFT", "linkIds": [link],
        "params": {"materials": materials, "cost": free()}})
}
/// Gains life for the number of objects linked as `link`.
fn report(id: &str, link: &str) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": id, "cost": [free()],
        "effect": gain(json!({"COUNT": linked(link)}))})
}
/// A double-faced artifact with `front` whose back face reports each of `links`.
fn maker(front: &[Value], links: &[&str]) -> CardDefinitionDSL {
    let mut d = card(MAKER, "Artifact", &["Clue"], "{0}", json!(front));
    d.layout = LayoutBehavior::DfcNonmodal;
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.made".into();
    back.mana_cost = None;
    let reports: Vec<_> = links.iter().map(|l| report(&format!("n.{l}"), l)).collect();
    back.abilities = serde_json::from_value(json!(reports)).unwrap();
    d.faces.push(back);
    d.seal().unwrap()
}
fn bear() -> CardDefinitionDSL {
    card("test.bear", "Creature", &["Bear"], "{0}", json!([]))
}
/// The life that player 1 gains when the made permanent reports `link`.
fn reported(t: &mut Table, link: &str) -> i64 {
    let before = t.life(1);
    t.act(MAKER, Some(&format!("n.{link}")));
    t.life(1) - before
}

/// REQ-DSL-014, REQ-CORE-007, CR 702.167a, 702.167c. The permanent counts the cards exiled to
/// craft it, from the battlefield and the graveyard, without itself and other exiled cards.
#[test]
fn req_core_007_crafted_permanent_reads_its_materials() {
    let deck = [
        (
            maker(&[craft("k", &["Bear", "Beast"], "made")], &["made"]),
            1,
        ),
        (bear(), 1),
        (beast(), 1),
        (card("test.rat", "Creature", &["Rat"], "{0}", json!([])), 1),
        (put("test.away", "Rat", "HAND", "EXILE"), 1),
        (destroy("test.slay", "Beast"), 1),
        (put("test.back", "Bear", "EXILE", "HAND"), 1),
        (put("test.again", "Bear", "HAND", "EXILE"), 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    for c in ["test.away", "test.bear", "test.beast", "test.slay", MAKER] {
        t.act(c, None);
    }
    t.act(MAKER, Some("k.k0"));
    assert_eq!(
        t.count("exile", "test.bear") + t.count("exile", "test.beast"),
        2
    );
    let root = t.session;
    let names: Vec<_> = deck
        .iter()
        .map(|(c, n)| (c.card_def_id.as_str(), *n))
        .collect();
    let mut copies = vec![t.restored(), t.fork(None, &[]), root];
    copies.push(t.fork(Some(P1), &names));
    copies.push(t.fork(Some(P2), &names));
    for session in copies {
        t.session = session;
        assert_eq!(reported(&mut t, "made"), 2);
        // CR 400.7. A card that left exile no longer counts, also if it is exiled again.
        t.act("test.back", None);
        assert_eq!(reported(&mut t, "made"), 1);
        t.act("test.again", None);
        assert_eq!(reported(&mut t, "made"), 1);
    }
}

/// REQ-CORE-007, CR 702.167c. A token is no card in exile.
#[test]
fn req_core_007_token_materials_do_not_count() {
    let mut make = token();
    make["inline"]["subtypes"] = json!(["Bear"]);
    let deck = [
        (maker(&[craft("k", &["Bear"], "made")], &["made"]), 1),
        (sorcery("test.make", Value::Null, json!([make]), &[]), 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    t.act("test.make", None);
    t.act(MAKER, None);
    t.act(MAKER, Some("k.k0"));
    assert_eq!(t.count("battlefield", MAKER), 1);
    assert_eq!(reported(&mut t, "made"), 0);
}

/// REQ-CORE-007, CR 702.167c, 607.3. Two craft abilities have separate links, and a card put into
/// the graveyard instead was not exiled to pay the cost.
#[test]
fn req_core_007_craft_instances_and_redirected_materials() {
    let front = [craft("a", &["Bear"], "one"), craft("b", &["Beast"], "two")];
    let deck = [
        (maker(&front, &["one", "two"]), 1),
        (bear(), 1),
        (beast(), 1),
    ];
    for (ability, counts) in [("a.k0", (1, 0)), ("b.k0", (0, 1))] {
        let mut t = Table::new(&deck, 2, 0);
        for c in ["test.bear", "test.beast", MAKER] {
            t.act(c, None);
        }
        t.act(MAKER, Some(ability));
        let read = (reported(&mut t, "one"), reported(&mut t, "two"));
        assert_eq!(read, counts, "{ability}");
    }
    let redirect = json!({"kind": "REPLACEMENT", "abilityId": "r",
        "match": {"event": "ZONE_CHANGE", "affected": {"ref": "SELF"},
            "filters": {"to": "EXILE"}},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "GRAVEYARD"}}]});
    let stubborn = card("test.bear", "Creature", &["Bear"], "{0}", json!([redirect]));
    let deck = [
        (maker(&[craft("k", &["Bear"], "made")], &["made"]), 1),
        (stubborn, 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    t.act("test.bear", None);
    t.act(MAKER, None);
    t.act(MAKER, Some("k.k0"));
    assert_eq!(t.count("graveyards", "test.bear"), 1);
    assert_eq!(reported(&mut t, "made"), 0);
}

/// REQ-CORE-007, CR 702.167c, 614.12. The permanent has the link as it enters: a replacement of
/// its entry and an enters trigger read it.
#[test]
fn req_core_007_craft_link_is_there_as_the_permanent_enters() {
    let mut d = maker(&[craft("k", &["Bear", "Beast"], "made")], &["made"]);
    let count = json!({"COUNT": linked("made")});
    let mut abilities = json!(d.faces[1].abilities);
    let list = abilities.as_array_mut().unwrap();
    list.push(json!({"kind": "REPLACEMENT", "abilityId": "e",
        "match": {"event": "ENTERS", "affected": {"ref": "SELF"}},
        "condition": {"pred": "COMPARE", "cmp": "EQ", "lhs": count, "rhs": {"LITERAL": 2}},
        "replaceWith": [{"op": "MODIFY_EVENT",
            "set": {"counterKind": "charge", "counterCount": 5}}]}));
    list.push(
        json!({"kind": "TRIGGERED", "abilityId": "t", "effect": gain(count),
        "trigger": {"mode": "EVENT",
            "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}}}),
    );
    d.faces[1].abilities = serde_json::from_value(abilities).unwrap();
    let mut t = Table::new(&[(d.seal().unwrap(), 1), (bear(), 1), (beast(), 1)], 2, 0);
    for c in ["test.bear", "test.beast", MAKER] {
        t.act(c, None);
    }
    t.act(MAKER, Some("k.k0"));
    assert_eq!(t.life(1), 22);
    let o = &t.objects("battlefield", MAKER)[0];
    assert_eq!(o["counters"]["charge"], 5, "{o}");
}

/// REQ-CORE-007, CR 702.167c, 400.7. The link ends when the permanent leaves, and one that enters
/// without craft has none.
#[test]
fn req_core_007_craft_link_belongs_to_one_permanent() {
    let front = [craft("k", &["Bear"], "made"), report("n.front", "made")];
    let deck = [
        (maker(&front, &["made"]), 1),
        (bear(), 1),
        (put("test.lift", "Clue", "BATTLEFIELD", "HAND"), 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    t.act("test.bear", None);
    t.act(MAKER, None);
    assert_eq!(reported(&mut t, "front"), 0, "not crafted");
    t.act(MAKER, Some("k.k0"));
    assert_eq!(reported(&mut t, "made"), 1);
    t.act("test.lift", None);
    t.act(MAKER, None);
    assert_eq!(reported(&mut t, "front"), 0, "a new object");
}

/// REQ-CORE-007, CR 702.167c, 707.2. A copy of the crafted permanent was not crafted.
#[test]
fn req_core_007_copy_of_a_crafted_permanent_has_no_link() {
    let copy = json!([{"op": "CREATE_COPY_TOKEN", "of": of_type("Artifact")}]);
    let deck = [
        (maker(&[craft("k", &["Bear"], "made")], &["made"]), 1),
        (bear(), 1),
        (sorcery("test.copy", Value::Null, copy, &[]), 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    for (c, ability) in [("test.bear", None), (MAKER, None), (MAKER, Some("k.k0"))] {
        t.act(c, ability);
    }
    t.act("test.copy", None);
    // Every permanent with the ability uses it once.
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    let uses: Vec<_> = actions
        .into_iter()
        .filter(|a| matches!(a, R::Activate { ability_id, .. } if ability_id == "n.made"))
        .collect();
    assert_eq!(uses.len(), 2, "the permanent and its copy");
    for action in uses {
        t.answer(action);
        while t.stack_len() > 0 || t.request().chooser != P1 {
            t.step();
        }
    }
    assert_eq!(t.life(1), 21);
}

/// REQ-CORE-007, CR 702.167c, 707.10. A copy of the craft ability uses the cards exiled for the
/// original. It resolves first and returns the card with the link; the original then finds no
/// card to return, and its end takes nothing from the permanent.
#[test]
fn req_core_007_copy_of_a_craft_ability_keeps_the_materials() {
    let copy = json!([{"op": "COPY_SPELL_OR_ABILITY", "objects": {"ref": "TARGET", "slot": 0}}]);
    let twice = json!([{"kind": "SPELL", "abilityId": "run", "effect": copy,
        "targets": [{"slot": 0, "min": 1, "max": 1, "selector": {"zones": ["STACK"]}}]}]);
    let front = [craft("k", &["Bear", "Beast"], "made")];
    let deck = [
        (maker(&front, &["made"]), 1),
        (bear(), 1),
        (beast(), 1),
        (card("test.twice", "Instant", &[], "{0}", twice), 1),
    ];
    let mut t = Table::new(&deck, 2, 0);
    for c in ["test.bear", "test.beast", MAKER] {
        t.act(c, None);
    }
    t.begin(MAKER, Some("k.k0"));
    t.begin("test.twice", None);
    assert_eq!(t.stack_len(), 2);
    while t.count("graveyards", "test.twice") == 0 {
        t.step();
    }
    assert_eq!(t.stack_len(), 2, "the ability and its copy");
    assert_eq!(t.count("battlefield", MAKER), 0);
    while t.stack_len() == 2 {
        t.step();
    }
    let made = t.objects("battlefield", MAKER);
    assert_eq!((made.len(), t.stack_len()), (1, 1), "the copy resolved");
    while t.stack_len() > 0 || t.request().chooser != P1 {
        t.step();
    }
    let after = t.objects("battlefield", MAKER);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["objectId"], made[0]["objectId"], "it did not move");
    assert_eq!(reported(&mut t, "made"), 2);
}
