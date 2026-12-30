// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that stand for activated abilities, played in a live match (REQ-DSL-014,
//! REQ-ACT-001).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior, SupportStatus};
use hand::*;
use serde_json::{Value, json};

const SUBJECT: &str = "test.subject";

fn keyword(id: &str, params: Value) -> Value {
    json!({"kind": "KEYWORD", "abilityId": "k", "keyword": id, "params": params})
}
fn free() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{0}"})
}
fn cost_only(id: &str) -> Value {
    json!([keyword(id, json!({"cost": free()}))])
}
fn gain(n: u32) -> Value {
    json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": n}}])
}
fn bear() -> CardDefinitionDSL {
    card("t.bear", "Creature", &["Bear"], "{0}", json!([]))
}
/// Moves every card of `kind` in the hands to `to`.
fn mover(id: &str, kind: &str, to: &str) -> CardDefinitionDSL {
    let all = json!({"zones": ["HAND"], "pred": "HAS_CARD_TYPE", "value": {"name": kind}});
    sorcery(
        id,
        Value::Null,
        json!([{"op": "MOVE", "objects": all, "toZone": to}]),
        &[],
    )
}
/// A 2/2 creature with the abilities.
fn creature(cost: &str, abilities: Value) -> CardDefinitionDSL {
    card(SUBJECT, "Creature", &["Elf"], cost, abilities)
}

/// Turn 1, main phase of player 1: a bear and a land are on the battlefield and the subject is
/// in `zone`. Every seat has the same deck; `library` cards of it stay in the library.
fn table(subject: CardDefinitionDSL, zone: &str) -> Table {
    seats(subject, zone, &[], 2)
}
/// [`table`] with cards in the libraries, so that later turns can be played.
fn long_table(subject: CardDefinitionDSL, zone: &str) -> Table {
    let deck = mover("t.deck", "Artifact", "LIBRARY");
    let mut t = seats(subject, zone, &[(deck, 1), (rock(), 4)], 2);
    t.act("t.deck", None);
    t
}
fn seats(
    subject: CardDefinitionDSL,
    zone: &str,
    extra: &[(CardDefinitionDSL, u32)],
    seats: usize,
) -> Table {
    let kind = subject.faces[0].card_types[0].clone();
    let mut cards = vec![
        (subject, 1),
        (bear(), 1),
        (card("t.land", "Land", &["Plains"], "", json!([])), 1),
        (mover("t.lands", "Land", "BATTLEFIELD"), 1),
        (mover("t.bury", &kind, "GRAVEYARD"), 1),
    ];
    cards.extend_from_slice(extra);
    // The first player of a multiplayer game draws.
    let mut t = Table::new(&cards, seats, u32::from(seats > 2));
    t.act("t.lands", None);
    t.act("t.bear", None);
    match zone {
        "graveyards" => t.act("t.bury", None),
        "battlefield" => t.act(SUBJECT, None),
        _ => {}
    }
    assert_eq!(t.count(zone, SUBJECT), 1, "{zone}: {}", t.view()["zones"]);
    t
}
/// The abilities of the subject that can be activated now.
fn offers(t: &Table) -> Vec<String> {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    actions
        .iter()
        .filter_map(|a| match a {
            R::Activate { ability_id, .. } if ability_id.starts_with("k.") => {
                Some(ability_id.clone())
            }
            _ => None,
        })
        .collect()
}
/// The subject's only ability, activated and resolved.
fn use_it(t: &mut Table) {
    assert_eq!(offers(t), ["k.k0"]);
    t.begin(SUBJECT, Some("k.k0"));
    while t.view()["zones"]["stack"] != json!([]) || t.request().chooser != P1 {
        // A search finds the first card it can.
        if let ChoicePayload::SelectObjectsFromZone { candidates } = t.request().payload
            && let Some(&first) = candidates.first()
        {
            t.answer(R::SubmitObjectSelection {
                objects: vec![first],
            });
        } else {
            t.step();
        }
    }
}
fn stats(o: &Value) -> (i64, i64) {
    let c = &o["evaluatedCharacteristics"];
    let n = |k: &str| c[k].as_i64().unwrap_or_else(|| panic!("{k}: {o}"));
    (n("power"), n("toughness"))
}
/// Puts every card of player 1's hand with card type `kind` into the library.
fn shelve(kind: &str) -> CardDefinitionDSL {
    mover("t.shelve", kind, "LIBRARY")
}

/// REQ-ACT-001, CR 702.29a. Cycling discards the card and draws a card.
#[test]
fn req_act_001_cycling() {
    let mut t = seats(
        creature("{4}", cost_only("CYCLING")),
        "hands",
        &[(mover("t.deck", "Artifact", "LIBRARY"), 1), (rock(), 1)],
        2,
    );
    t.act("t.deck", None);
    assert_eq!(t.count("hands", "t.rock"), 0);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.count("hands", "t.rock"), 1);
}
fn rock() -> CardDefinitionDSL {
    card("t.rock", "Artifact", &["Clue"], "{4}", json!([]))
}

/// REQ-ACT-001, CR 702.29e. Typecycling searches for a card with the quality instead.
#[test]
fn req_act_001_cycling_with_quality() {
    let quality = json!({"pred": "HAS_SUBTYPE", "value": {"name": "Clue"}});
    let mut t = seats(
        creature(
            "{1}",
            json!([keyword(
                "CYCLING",
                json!({"cost": free(), "quality": quality})
            )]),
        ),
        "hands",
        &[
            (mover("t.deck", "Artifact", "LIBRARY"), 1),
            (rock(), 1),
            (relic(), 1),
        ],
        2,
    );
    t.act("t.deck", None);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(
        (t.count("hands", "t.rock"), t.count("hands", "t.relic")),
        (1, 0)
    );
}
fn relic() -> CardDefinitionDSL {
    card("t.relic", "Artifact", &[], "{1}", json!([]))
}

/// REQ-ACT-001, CR 702.53a. Transmute finds a card with the mana value of the discarded card.
#[test]
fn req_act_001_transmute() {
    let mut t = seats(
        creature("{4}", cost_only("TRANSMUTE")),
        "hands",
        &[
            (mover("t.deck", "Artifact", "LIBRARY"), 1),
            (rock(), 1),
            (relic(), 1),
        ],
        2,
    );
    t.act("t.deck", None);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(
        (t.count("hands", "t.rock"), t.count("hands", "t.relic")),
        (1, 0)
    );
}

/// REQ-ACT-001, CR 702.77a. Reinforce puts N +1/+1 counters on the target creature.
#[test]
fn req_act_001_reinforce() {
    let k = keyword("REINFORCE", json!({"n": 2, "cost": free()}));
    let mut t = table(creature("{4}", json!([k])), "hands");
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(stats(&t.objects("battlefield", "t.bear")[0]), (4, 4));
}

/// REQ-ACT-001, CR 702.97a. Scavenge exiles the card and puts counters equal to its power.
#[test]
fn req_act_001_scavenge() {
    let mut t = table(creature("{4}", cost_only("SCAVENGE")), "graveyards");
    use_it(&mut t);
    assert_eq!(t.count("exile", SUBJECT), 1);
    assert_eq!(stats(&t.objects("battlefield", "t.bear")[0]), (4, 4));
}

/// REQ-ACT-001, CR 702.107a. Outlast taps the creature and puts a +1/+1 counter on it.
#[test]
fn req_act_001_outlast() {
    let mut abilities = cost_only("OUTLAST");
    let haste = json!({"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"});
    abilities.as_array_mut().unwrap().push(haste);
    let mut t = table(creature("{0}", abilities), "battlefield");
    use_it(&mut t);
    assert_eq!(stats(&t.objects("battlefield", SUBJECT)[0]), (3, 3));
    assert!(offers(&t).is_empty(), "it is tapped");
}

/// REQ-ACT-001, CR 702.87a. Level up puts a level counter on the permanent, repeatedly.
#[test]
fn req_act_001_level_up() {
    let mut d = creature("{0}", cost_only("LEVEL_UP"));
    d.layout = LayoutBehavior::Leveler;
    let mut t = table(d.seal().unwrap(), "battlefield");
    use_it(&mut t);
    use_it(&mut t);
    let o = &t.objects("battlefield", SUBJECT)[0];
    assert_eq!(o["counters"]["level"], 2, "{o}");
}

/// REQ-ACT-001, CR 702.71a. Transfigure puts a creature card with the same mana value onto the
/// battlefield.
#[test]
fn req_act_001_transfigure() {
    let twin = card("t.twin", "Creature", &["Elf"], "{0}", json!([]));
    let mut t = Table::new(
        &[
            (creature("{0}", cost_only("TRANSFIGURE")), 1),
            (shelve("Creature"), 1),
            (twin, 1),
        ],
        2,
        0,
    );
    t.act(SUBJECT, None);
    t.act("t.shelve", None);
    use_it(&mut t);
    assert_eq!(t.count("graveyards", SUBJECT), 1);
    assert_eq!(t.count("battlefield", "t.twin"), 1);
}

/// REQ-ACT-001, CR 702.67a. Fortify attaches the Fortification to a land.
#[test]
fn req_act_001_fortify() {
    let d = card(
        SUBJECT,
        "Artifact",
        &["Fortification"],
        "{0}",
        cost_only("FORTIFY"),
    );
    let mut t = table(d, "battlefield");
    use_it(&mut t);
    let land = t.objects("battlefield", "t.land")[0]["objectId"].clone();
    let o = &t.objects("battlefield", SUBJECT)[0];
    assert_eq!(o["attachedTo"], land, "{o}");
}

/// REQ-ACT-001, CR 702.177a. An exhaust ability is activated only once.
#[test]
fn req_act_001_exhaust_once() {
    let k = keyword("EXHAUST", json!({"cost": free(), "effect": gain(3)}));
    let mut t = long_table(creature("{0}", json!([k])), "battlefield");
    use_it(&mut t);
    assert_eq!(t.life(1), 23);
    assert!(offers(&t).is_empty());
    t.advance_to(3, "MAIN");
    assert!(offers(&t).is_empty(), "nor in a later turn");
}

/// REQ-ACT-001, CR 702.169d. A solved ability is offered once the permanent is solved, also when
/// the ability is written as a keyword.
#[test]
fn req_act_001_solved() {
    let inner = json!({"kind": "ACTIVATED", "abilityId": "inner", "cost": [free()],
        "effect": gain(3)});
    let boost = keyword("LEVEL_UP", json!({"cost": free()}));
    for (ability, id) in [(inner, "k.k0"), (boost, "k.k0.k0")] {
        let solve = json!({"kind": "ACTIVATED", "abilityId": "s", "cost": [free()],
            "effect": [{"op": "SET_DESIGNATION", "kind": "solved", "value": true,
                "to": {"ref": "SELF"}}]});
        let k = keyword("SOLVED", json!({"ability": ability}));
        let d = card(SUBJECT, "Enchantment", &["Case"], "{0}", json!([k, solve]));
        let mut t = table(d, "battlefield");
        assert!(offers(&t).is_empty(), "not solved");
        t.act(SUBJECT, Some("s"));
        assert_eq!(offers(&t), [id]);
        t.act(SUBJECT, Some(id));
    }
}

/// REQ-ACT-001, CR 702.57a, 702.57b. Forecast is offered from the hand in its owner's upkeep
/// step only, once a turn, and the card stays in the hand.
#[test]
fn req_act_001_forecast_in_upkeep() {
    let ability = json!({"kind": "ACTIVATED", "abilityId": "f", "cost": [free()],
        "effect": gain(3)});
    let k = keyword("FORECAST", json!({"ability": ability}));
    let mut t = long_table(creature("{4}", json!([k])), "hands");
    let mut offered = vec![];
    let mut used = false;
    for _ in 0..200 {
        let info = t.view()["turnInfo"].clone();
        if info["turnNumber"] == 3 && info["phase"].to_string().contains("MAIN") {
            break;
        }
        let priority = matches!(t.request().payload, ChoicePayload::PriorityAction { .. });
        if priority && t.request().chooser == P1 && !offers(&t).is_empty() {
            offered.push((info["turnNumber"].clone(), info["step"].clone()));
            assert!(!used, "once a turn: {offered:?}");
            t.begin(SUBJECT, Some("k.k0"));
            used = true;
        } else {
            t.step();
        }
    }
    assert_eq!(offered, [(json!(3), json!("UPKEEP"))]);
    assert_eq!(t.life(1), 23);
    assert_eq!(t.count("hands", SUBJECT), 1);
}

/// REQ-ACT-001, CR 702.128a, 702.129a, 202.1b. The token is a Zombie copy without a mana cost;
/// eternalize makes it 4/4.
#[test]
fn req_act_001_embalm_and_eternalize() {
    for (id, pt) in [("EMBALM", (2, 2)), ("ETERNALIZE", (4, 4))] {
        let mut t = table(creature("{4}", cost_only(id)), "graveyards");
        use_it(&mut t);
        assert_eq!(t.count("exile", SUBJECT), 1, "{id}");
        let o = token(&t);
        assert_eq!(stats(&o), pt, "{id}: {o}");
        let o = &o["evaluatedCharacteristics"];
        assert!(o["subtypes"].to_string().contains("Zombie"), "{id}: {o}");
        assert!(o["subtypes"].to_string().contains("Elf"), "{id}: {o}");
        assert_eq!(o["manaValue"].as_i64().unwrap_or(0), 0, "{id}: {o}");
        assert!(o["manaCost"].is_null() || o["manaCost"] == "", "{id}: {o}");
    }
}
fn tokens(t: &Table) -> Vec<Value> {
    t.view()["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| !["t.bear", "t.land"].contains(&o["cardDefId"].as_str().unwrap()))
        .cloned()
        .collect()
}
fn token(t: &Table) -> Value {
    let all = tokens(t);
    assert_eq!(all.len(), 1, "{all:?}");
    all[0].clone()
}

/// REQ-ACT-001, CR 702.141a. Encore makes one token for each opponent. Each has haste, attacks
/// its own opponent if able, and is sacrificed at the beginning of the next end step.
#[test]
fn req_act_001_encore_token_per_opponent() {
    let mut t = seats(creature("{4}", cost_only("ENCORE")), "graveyards", &[], 3);
    use_it(&mut t);
    assert_eq!(t.count("exile", SUBJECT), 1);
    let ids: Vec<_> = tokens(&t).iter().map(|o| o["objectId"].clone()).collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    for _ in 0..40 {
        if matches!(t.request().payload, ChoicePayload::DeclareAttackers { .. }) {
            break;
        }
        t.step();
    }
    let q = t.request();
    let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload else {
        panic!("no attack: {q:?}")
    };
    let mine: Vec<_> = attackers
        .iter()
        .filter(|a| ids.contains(&json!(format!("OBJ_{}", a.0.get()))))
        .collect();
    assert_eq!(mine.len(), 2, "haste: {attackers:?}");
    let declare = |x: usize, y: usize| R::SubmitAttackers {
        attacks: vec![(mine[0].0, mine[0].1[x]), (mine[1].0, mine[1].1[y])],
    };
    // Tokens were made for the opponents in turn order.
    let refused = |t: &mut Table, a: R| {
        let q = t.request();
        support::respond(&mut t.engine, t.session, q.chooser, q.request_id, a).is_err()
            || t.request().request_id == q.request_id
            || matches!(t.request().payload, ChoicePayload::DeclareAttackers { .. })
    };
    assert!(refused(&mut t, R::SubmitAttackers { attacks: vec![] }));
    assert!(refused(&mut t, declare(0, 0)));
    assert!(refused(&mut t, declare(1, 0)));
    t.answer(declare(0, 1));
    assert!(!matches!(
        t.request().payload,
        ChoicePayload::DeclareAttackers { .. }
    ));
    t.advance_to(2, "MAIN");
    assert!(tokens(&t).is_empty(), "sacrificed");
}

/// REQ-ACT-001, CR 702.142a. Boast is offered once a turn, only after the creature was declared
/// as an attacker that turn.
#[test]
fn req_act_001_boast_after_attacking() {
    let boast = keyword("BOAST", json!({"cost": free(), "effect": gain(3)}));
    let haste = json!({"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"});
    let mut t = long_table(creature("{0}", json!([boast, haste])), "battlefield");
    assert!(offers(&t).is_empty(), "it did not attack");
    let subject = t.objects("battlefield", SUBJECT)[0]["objectId"].clone();
    for _ in 0..40 {
        if matches!(t.request().payload, ChoicePayload::DeclareAttackers { .. }) {
            break;
        }
        t.step();
    }
    let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload else {
        panic!("no attack")
    };
    let a = attackers
        .iter()
        .find(|a| subject == format!("OBJ_{}", a.0.get()))
        .unwrap();
    t.answer(R::SubmitAttackers {
        attacks: vec![(a.0, a.1[0])],
    });
    while !matches!(t.request().payload, ChoicePayload::PriorityAction { .. }) {
        t.step();
    }
    assert_eq!(offers(&t), ["k.k0"]);
    t.begin(SUBJECT, Some("k.k0"));
    assert!(offers(&t).is_empty(), "once a turn");
    t.advance_to(3, "MAIN");
    assert_eq!(t.life(1), 23);
    assert!(offers(&t).is_empty(), "a new turn");
}

/// REQ-ACT-001, CR 702.84a. The unearthed creature has haste and is exiled at the next end step.
#[test]
fn req_act_001_unearth() {
    let mut t = long_table(creature("{4}", cost_only("UNEARTH")), "graveyards");
    use_it(&mut t);
    assert_eq!(t.count("battlefield", SUBJECT), 1);
    let o = t.objects("battlefield", SUBJECT)[0].to_string();
    assert!(o.contains("HASTE"), "{o}");
    t.advance_to(2, "MAIN");
    assert_eq!(
        (t.count("battlefield", SUBJECT), t.count("exile", SUBJECT)),
        (0, 1)
    );
}

/// A sorcery with one target creature; the match below offers it the subject first.
fn aimed(id: &str, effect: Value) -> CardDefinitionDSL {
    let targets = json!([{"slot": 0, "min": 1, "max": 1, "selector": creatures()}]);
    sorcery(id, targets, effect, &[])
}
fn kill() -> CardDefinitionDSL {
    aimed(
        "t.kill",
        json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]),
    )
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
/// The subject enters, then a bear, and `how` is cast on the subject.
fn after(subject: CardDefinitionDSL, how: CardDefinitionDSL) -> Table {
    let name = how.card_def_id.clone();
    let mut t = Table::new(&[(subject, 1), (bear(), 1), (how, 1)], 2, 0);
    t.act(SUBJECT, None);
    t.act("t.bear", None);
    t.act(&name, None);
    assert_eq!(t.count("battlefield", "t.bear"), 1);
    assert_eq!(t.count("battlefield", SUBJECT), 0);
    t
}

/// REQ-ACT-001, CR 702.84a. An unearthed creature that would leave the battlefield is exiled
/// instead; one that was cast is not.
#[test]
fn req_act_001_unearthed_creature_is_exiled_instead() {
    let subject = || creature("{0}", cost_only("UNEARTH"));
    assert_eq!(after(subject(), kill()).count("graveyards", SUBJECT), 1);
    let bury = mover("t.bury", "Creature", "GRAVEYARD");
    let mut t = Table::new(&[(subject(), 1), (bury, 1), (kill(), 1)], 2, 0);
    t.act("t.bury", None);
    use_it(&mut t);
    t.act("t.kill", None);
    assert_eq!(t.count("exile", SUBJECT), 1, "{}", t.view()["zones"]);
}

/// REQ-TRG-001, CR 702.55a, 400.7e. A creature with haunt is exiled from the graveyard.
#[test]
fn req_trg_001_haunt_exiles_the_card() {
    let haunt = json!([{"kind": "KEYWORD", "abilityId": "k", "keyword": "HAUNT"}]);
    let t = after(creature("{0}", haunt), kill());
    assert_eq!(
        (t.count("graveyards", SUBJECT), t.count("exile", SUBJECT)),
        (0, 1)
    );
}

/// REQ-TRG-001, CR 400.7e. A dies trigger moves its own card, also inside an optional part, and
/// a leaves-the-battlefield trigger does not follow the card into a hidden zone.
#[test]
fn req_trg_001_dies_trigger_moves_its_card() {
    let exile = json!({"op": "MOVE", "objects": {"ref": "SELF"}, "toZone": "EXILE"});
    let may = json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [exile]});
    let bounce = aimed(
        "t.bounce",
        json!([{"op": "MOVE", "objects": {"ref": "TARGET", "slot": 0}, "toZone": "HAND"}]),
    );
    for (event, effect, how, end) in [
        ("DIES", &exile, kill(), "exile"),
        ("DIES", &may, kill(), "exile"),
        ("LEAVES_BATTLEFIELD", &exile, bounce, "hands"),
    ] {
        let abilities = json!([{"kind": "TRIGGERED", "abilityId": "t", "effect": [effect],
            "trigger": {"mode": "EVENT", "event": {"kind": event, "subject": {"ref": "SELF"}}}}]);
        let t = after(creature("{0}", abilities), how);
        assert_eq!(t.count(end, SUBJECT), 1, "{event}: {}", t.view()["zones"]);
    }
}

/// A double-faced artifact whose back face enters with two charge counters.
fn crafted(material: Value) -> CardDefinitionDSL {
    let k = keyword("CRAFT", json!({"materials": [material], "cost": free()}));
    let mut d = card(SUBJECT, "Artifact", &[], "{0}", json!([k]));
    d.layout = LayoutBehavior::DfcNonmodal;
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities = serde_json::from_value(json!([
        {"kind": "ACTIVATED", "abilityId": "k.back", "cost": [free()], "effect": gain(1)},
        {"kind": "REPLACEMENT", "abilityId": "e",
            "match": {"event": "ENTERS", "affected": {"ref": "SELF"}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"counterKind": "charge", "counterCount": 2}}]}
    ]))
    .unwrap();
    d.faces.push(back);
    d.seal().unwrap()
}

/// REQ-ACT-001, CR 702.167a, 702.167b, 712.11a. Craft exiles the permanent and a material, a
/// permanent its player controls or a card in their graveyard, and returns the card transformed.
#[test]
fn req_act_001_craft() {
    let material = json!({"pred": "IS_CREATURE"});
    let mut t = table(crafted(material.clone()), "battlefield");
    use_it(&mut t);
    assert_eq!(t.count("exile", "t.bear"), 1);
    assert_eq!(t.count("battlefield", SUBJECT), 1);
    assert_eq!(offers(&t), ["k.back"], "the back face is up");
    let o = &t.objects("battlefield", SUBJECT)[0];
    assert_eq!(
        o["counters"]["charge"], 2,
        "it enters as its back face: {o}"
    );

    // A creature card in the graveyard.
    let mut t = Table::new(
        &[
            (crafted(material), 1),
            (bear(), 1),
            (mover("t.bury", "Creature", "GRAVEYARD"), 1),
        ],
        2,
        0,
    );
    t.act(SUBJECT, None);
    assert!(offers(&t).is_empty(), "no material");
    t.act("t.bury", None);
    use_it(&mut t);
    assert_eq!(t.count("exile", "t.bear"), 1);
    assert_eq!(offers(&t), ["k.back"]);
}

/// REQ-ACT-001, CR 702.151a, 702.151b, 301.5c. The Equipment stops being a creature while it is
/// attached, and is one again when it is unattached.
#[test]
fn req_act_001_reconfigure() {
    let mut d = card(
        SUBJECT,
        "Creature",
        &["Equipment"],
        "{0}",
        cost_only("RECONFIGURE"),
    );
    d.faces[0].card_types = vec!["Artifact".into(), "Creature".into()];
    let mut t = Table::new(&[(d.seal().unwrap(), 1), (bear(), 1)], 2, 0);
    t.act("t.bear", None);
    t.act(SUBJECT, None);
    let kinds = |t: &Table| {
        t.objects("battlefield", SUBJECT)[0]["evaluatedCharacteristics"]["cardTypes"].to_string()
    };
    assert!(
        kinds(&t).contains("CREATURE"),
        "{}",
        t.objects("battlefield", SUBJECT)[0]
    );
    assert_eq!(offers(&t), ["k.k0"], "it is not attached");
    t.act(SUBJECT, Some("k.k0"));
    let bear = t.objects("battlefield", "t.bear")[0]["objectId"].clone();
    assert_eq!(t.objects("battlefield", SUBJECT)[0]["attachedTo"], bear);
    assert!(!kinds(&t).contains("CREATURE"), "{}", kinds(&t));
    assert!(offers(&t).contains(&"k.k1".to_owned()));
    t.act(SUBJECT, Some("k.k1"));
    assert!(t.objects("battlefield", SUBJECT)[0]["attachedTo"].is_null());
    assert!(kinds(&t).contains("CREATURE"));
    assert_eq!(offers(&t), ["k.k0"]);
}

/// REQ-DSL-014, REQ-CAST-001. CR 701.12, 702.65. A paid activation
/// resolves as a single optional exchange with the attached creature unchanged.
#[test]
fn req_dsl_014_aura_swap_pays_on_activation_and_exchanges_on_resolution() {
    for accept in [false, true] {
        let enchant = json!({"abilityId":"enchant","kind":"KEYWORD","keyword":"ENCHANT","params":{"object":creatures()}});
        let swap = keyword(
            "AURA_SWAP",
            json!({"cost":{"cost":"PAY_LIFE","amount":{"LITERAL":2}}}),
        );
        let subject = card(
            SUBJECT,
            "Enchantment",
            &["Aura"],
            "{0}",
            json!([enchant, swap]),
        );
        let other = card("t.other", "Enchantment", &["Aura"], "{0}", json!([enchant]));
        let mut t = seats(subject, "battlefield", &[(other, 1)], 2);
        let host = t.objects("battlefield", SUBJECT)[0]["attachedTo"].clone();
        assert!(!host.is_null());
        let life = t.life(1);
        t.begin(SUBJECT, Some("k.k0"));
        assert_eq!(t.stack_len(), 1);
        assert_eq!(t.life(1), life - 2);
        for _ in 0..10 {
            if let ChoicePayload::SelectObjectsFromZone { candidates } = t.request().payload {
                assert_eq!(candidates.len(), 1);
                assert!(t.request().hidden);
                t.answer(R::SubmitObjectSelection {
                    objects: if accept { candidates } else { vec![] },
                });
                break;
            }
            t.step();
        }
        assert_eq!(t.stack_len(), 0);
        assert_eq!(t.life(1), life - 2);
        let (worn, held) = if accept {
            ("t.other", SUBJECT)
        } else {
            (SUBJECT, "t.other")
        };
        assert_eq!(t.objects("battlefield", worn)[0]["attachedTo"], host);
        assert_eq!(t.count("hands", held), 1);
    }
}

/// REQ-DSL-014: a keyword that the host cannot play makes the card unsupported, itself or inside
/// another keyword.
#[test]
fn req_dsl_014_unplayable_activated_keywords_are_unsupported() {
    let power_up = keyword("POWER_UP", json!({"cost": free()}));
    for (k, kind, subtypes) in [
        (power_up.clone(), "Creature", vec!["Elf"]),
        (
            keyword("SOLVED", json!({"ability": power_up})),
            "Enchantment",
            vec!["Case"],
        ),
    ] {
        let mut engine = RulesEngine::new();
        let d = card(SUBJECT, kind, &subtypes, "{0}", json!([k]));
        let _ = engine.register_card_definitions(vec![d]);
        let report = engine.get_card_support_report();
        let r = report.iter().find(|r| r.card_def_id == SUBJECT).unwrap();
        assert_eq!(r.status, SupportStatus::Unsupported, "{k}");
        assert!(!r.faults.is_empty(), "{k}");
    }
}

/// A static ability that applies `modification` in layer 6 to each creature.
fn anthem(modification: Value) -> Value {
    json!({"kind": "STATIC", "abilityId": "s", "effects": [layer_6(of_type("Creature"), modification)]})
}
fn layer_6(affected: Value, modification: Value) -> Value {
    json!({"type": "CHAR", "layer": "6", "affected": affected, "modification": modification})
}
fn until_end_of_turn(modification: Value) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
        "effects": [layer_6(json!({"ref": "SELF"}), modification)]})
}
fn on_event(id: &str, kind: &str, subject: Value, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "effect": effect,
        "trigger": {"mode": "EVENT", "event": {"kind": kind, "subject": subject}}})
}
fn activated(effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "a", "cost": [free()], "effect": effect})
}
fn token_with(ability: &str) -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1}, "inline": {"name": "test.token",
        "cardTypes": ["Creature"], "power": 1, "toughness": 1, "abilities": [ability]}})
}
/// The status and the faults that registering `d` gives.
fn support(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut engine = RulesEngine::new();
    let issues = engine.register_card_definitions(vec![d]).rejected;
    assert!(issues.is_empty(), "{issues:?}");
    let r = engine.get_card_support_report().remove(0);
    (r.status, r.faults)
}
/// Keywords the host cannot play, with parameters. The last two grant an ability that functions
/// where nothing can follow their condition.
fn unplayable() -> [(&'static str, Value); 3] {
    let mut ability = activated(gain(1));
    ability["functionsIn"] = json!(["HAND"]);
    [
        ("POWER_UP", json!({"cost": free()})),
        ("MAX_SPEED", json!({"ability": ability})),
        ("INFINITY", json!({"ability": ability})),
    ]
}

/// REQ-DSL-014, REQ-ING-016, CR 702.178a, 702.186b, 702.193a: a definition that has or
/// grants a keyword the host cannot play is unsupported, however it grants it.
#[test]
fn req_dsl_014_granted_unplayable_keywords_are_unsupported() {
    for (name, params) in unplayable() {
        let k = keyword(name, params.clone());
        let add = json!({"op": "ADD_KEYWORD", "keyword": name, "params": params});
        let ability = json!({"op": "ADD_ABILITY", "ability": k});
        let several = json!({"op": "ADD_ABILITIES", "abilities": [keyword("HASTE", json!({})), k]});
        let gains = until_end_of_turn(add.clone());
        let enters = json!({"mode": "EVENT",
            "event": {"kind": "ENTERS", "subject": of_type("Creature")}});
        let phrase = name.to_ascii_lowercase().replace('_', " ");
        let nested = keyword("FORECAST", json!({"ability": activated(json!([gains]))}));
        for (how, a) in [
            ("direct", k.clone()),
            ("solved", keyword("SOLVED", json!({"ability": k}))),
            ("nested effect", nested),
            ("static keyword", anthem(add)),
            ("static ability", anthem(ability.clone())),
            ("static abilities", anthem(several)),
            ("resolved keyword", activated(json!([gains]))),
            (
                "resolved ability",
                activated(json!([until_end_of_turn(ability)])),
            ),
            ("token", activated(json!([token_with(&phrase)]))),
            (
                "delayed",
                activated(json!([{"op": "CREATE_DELAYED_TRIGGER", "trigger": enters,
                "oneShot": true, "effect": [gains]}])),
            ),
            (
                "reflexive",
                activated(json!([{"op": "REFLEXIVE_TRIGGER",
                "ifActionTaken": gain(1), "effect": [gains]}])),
            ),
            (
                "chosen",
                activated(json!([{"op": "CHOOSE_MODE", "min": 1, "max": 1,
                "chooser": {"ref": "CONTROLLER"},
                "modes": [{"id": "x", "effect": gain(1)}, {"id": "y", "effect": [gains]}]}])),
            ),
            ("mode", {
                let mut a = activated(gain(1));
                a["modes"] = json!({"min": 1, "max": 1,
                    "modes": [{"id": "x", "effect": gain(1)}, {"id": "y", "effect": [gains]}]});
                a
            }),
            (
                "trigger",
                on_event("t", "ENTERS", json!({"ref": "SELF"}), json!([gains])),
            ),
        ] {
            let (status, faults) = support(creature("{0}", json!([a])));
            assert_eq!(status, SupportStatus::Unsupported, "{name} {how}");
            assert!(
                faults.iter().any(|f| f.contains(name)),
                "{name} {how}: {faults:?}"
            );
        }
        // Either face of a double-faced card, and an emblem.
        for front in [true, false] {
            let mut d = creature("{0}", json!([]));
            d.layout = LayoutBehavior::DfcModal;
            let mut back = d.faces[0].clone();
            back.face_kind = FaceKind::Back;
            back.name = "test.back".into();
            d.faces.push(back);
            d.faces[usize::from(!front)].abilities =
                serde_json::from_value(json!([k.clone()])).unwrap();
            let (status, faults) = support(d.seal().unwrap());
            assert_eq!(status, SupportStatus::Unsupported, "{name} {front}");
            assert!(faults[0].contains(name), "{faults:?}");
        }
        let mut emblem = card(SUBJECT, "Emblem", &[], "{0}", json!([k]));
        emblem.layout = LayoutBehavior::Token;
        emblem.faces[0].mana_cost = None;
        let (status, faults) = support(emblem.seal().unwrap());
        assert_eq!(status, SupportStatus::Unsupported, "{name}");
        assert!(faults[0].contains(name), "{faults:?}");
    }
    // The spellings of a token's ability phrase.
    for phrase in [
        "Power-up",
        "POWER UP",
        "power_up",
        "\u{221e}",
        "Max speed \u{2014} flying",
    ] {
        let (status, _) = support(creature(
            "{0}",
            json!([activated(json!([token_with(phrase)]))]),
        ));
        assert_eq!(status, SupportStatus::Unsupported, "{phrase}");
    }
}

/// REQ-DSL-014, REQ-ING-016: naming an unplayable keyword in a predicate, a removal, an event
/// filter or a rule parameter does not grant it.
#[test]
fn req_dsl_014_naming_a_keyword_is_no_grant() {
    for (name, _) in unplayable() {
        let has = json!({"zones": ["BATTLEFIELD"], "pred": "HAS_KEYWORD", "keyword": name});
        let mut filtered = on_event("t", "ACTIVATED", json!({"players": "ALL_PLAYERS"}), gain(1));
        filtered["trigger"]["event"]["filters"] = json!({"keyword": name});
        let rule = json!({"kind": "STATIC", "abilityId": "s", "effects": [
            {"type": "RULE", "kind": "PROHIBITION", "action": "ACTIVATE", "keyword": name}]});
        for (how, a) in [
            (
                "selector",
                activated(json!([{"op": "DESTROY", "objects": has}])),
            ),
            ("subject", on_event("t", "ENTERS", has.clone(), gain(1))),
            ("filter", filtered),
            ("rule", rule),
            (
                "another keyword",
                keyword(
                    "EXHAUST",
                    json!({"cost": free(),
                "effect": [{"op": "DESTROY", "objects": has}]}),
                ),
            ),
            ("another token", activated(json!([token_with("flying")]))),
        ] {
            let (status, faults) = support(creature("{0}", json!([a])));
            assert_eq!(
                status,
                SupportStatus::AutoParsed,
                "{name} {how}: {faults:?}"
            );
        }
        // No layer carries out REMOVE_KEYWORD (#442), so this card is unsupported. The reason is
        // the operation and not the keyword that it names.
        let removal = json!({"op": "REMOVE_KEYWORD", "keyword": name});
        let removal = activated(json!([until_end_of_turn(removal)]));
        let (status, faults) = support(creature("{0}", json!([removal])));
        assert_eq!(status, SupportStatus::Unsupported, "{name}");
        assert_eq!(faults.len(), 1, "{name}: {faults:?}");
        assert!(faults[0].contains("REMOVE_KEYWORD"), "{name}: {faults:?}");
        assert!(!faults[0].contains(name), "{name}: {faults:?}");
    }
}

/// REQ-ING-007, REQ-DSL-014: an override that grants such a keyword is refused.
#[test]
fn req_ing_007_an_override_cannot_grant_an_unplayable_keyword() {
    use fineprint_core::support::{CardOverride, Change};
    let mut engine = RulesEngine::new();
    let old = bear();
    let hash = old.source.rules_text_hash.clone();
    let _ = engine.register_card_definitions(vec![old]);
    let mut new = bear();
    let grant = anthem(json!({"op": "ADD_KEYWORD", "keyword": "POWER_UP",
        "params": {"cost": free()}}));
    new.faces[0].abilities = serde_json::from_value(json!([grant])).unwrap();
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: "t.bear".into(),
        rules_text_hash: hash,
        override_source: None,
        change: Change::Definition(Box::new(new.seal().unwrap())),
        tests: vec![],
    }]);
    assert!(report.accepted.is_empty(), "{report:?}");
    assert!(report.rejected[0].reason.contains("POWER_UP"), "{report:?}");
}

/// REQ-DSL-014: keywords nested in keywords are searched once, not twice for each level.
#[test]
fn req_dsl_014_nested_keywords_are_searched_in_bounded_time() {
    for (inner, status) in [
        (activated(gain(1)), SupportStatus::AutoParsed),
        (
            keyword("POWER_UP", json!({"cost": free()})),
            SupportStatus::Unsupported,
        ),
    ] {
        let nested = (0..30).fold(inner, |a, _| keyword("SOLVED", json!({"ability": a})));
        let d = card(SUBJECT, "Enchantment", &["Case"], "{0}", json!([nested]));
        let (found, faults) = support(d);
        assert_eq!(found, status, "{faults:?}");
    }
}

/// One counter of `kind` on `on`.
fn mark(kind: &str) -> Value {
    json!([{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": kind,
        "count": {"LITERAL": 1}}])
}
fn mine() -> Value {
    json!({"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}})
}
/// A permanent that counts the cards its controller discards and those they cycle.
fn watcher(id: &str) -> CardDefinitionDSL {
    let abilities = json!([
        on_event("d", "DISCARDED", mine(), mark("discarded")),
        on_event("c", "CYCLED", mine(), mark("cycled")),
    ]);
    card(id, "Artifact", &["Clue"], "{0}", abilities)
}
/// The (discarded, cycled) counts of the watcher.
fn watched(t: &Table) -> (i64, i64) {
    let o = &t.objects("battlefield", "t.watcher")[0];
    let n = |k: &str| o["counters"][k].as_i64().unwrap_or(0);
    (n("discarded"), n("cycled"))
}
/// "When you cycle this card, you gain 3 life."
fn when_cycled() -> Value {
    on_event("w", "CYCLED", json!({"ref": "SELF"}), gain(3))
}
/// The subject with `abilities` in hand, the watcher and `extra` on the battlefield, and a
/// library.
fn cycle_table(abilities: Value, extra: &[CardDefinitionDSL]) -> Table {
    let mut cards = vec![
        (creature("{4}", abilities), 1),
        (watcher("t.watcher"), 1),
        (rock(), 2),
        (mover("t.deck", "Land", "LIBRARY"), 1),
        (card("t.land", "Land", &["Plains"], "", json!([])), 3),
    ];
    cards.extend(extra.iter().map(|d| (d.clone(), 1)));
    let mut t = Table::new(&cards, 2, 0);
    t.act("t.deck", None);
    t.act("t.watcher", None);
    for d in extra
        .iter()
        .filter(|d| d.faces[0].card_types[0] != "Sorcery")
    {
        t.act(&d.card_def_id, None);
    }
    t
}

/// REQ-TRG-001, CR 702.29c, 702.29d, 702.29f: cycling and typecycling are one occurrence that is
/// both a discard and a cycling, and "when you cycle this card" triggers once. A card that names
/// the graveyard as well does not trigger twice.
#[test]
fn req_trg_001_cycling_is_one_discard() {
    let quality = json!({"pred": "HAS_SUBTYPE", "value": {"name": "Plains"}});
    let mut in_graveyard = when_cycled();
    in_graveyard["functionsIn"] = json!(["GRAVEYARD"]);
    for (params, trigger) in [
        (json!({"cost": free()}), when_cycled()),
        (json!({"cost": free()}), in_graveyard),
        (json!({"cost": free(), "quality": quality}), when_cycled()),
    ] {
        let mut t = cycle_table(json!([keyword("CYCLING", params), trigger]), &[]);
        use_it(&mut t);
        assert_eq!(watched(&t), (1, 1));
        assert_eq!(t.life(1), 23);
        assert_eq!(t.count("graveyards", SUBJECT), 1);
        assert_eq!(t.count("hands", "t.land"), 1, "the ability resolved");
    }
}

/// REQ-TRG-001, CR 702.29c, 702.29d: a "cycles or discards" ability and one for a batch each
/// trigger once.
#[test]
fn req_trg_001_batched_discard_triggers_once() {
    let mut batched = on_event("b", "DISCARDED", mine(), gain(5));
    batched["trigger"]["event"]["batch"] = json!("ONE_OR_MORE");
    let extra = card("t.batch", "Artifact", &[], "{0}", json!([batched]));
    let mut t = cycle_table(cost_only("CYCLING"), &[extra]);
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!((t.life(1), watched(&t)), (25, (1, 1)));
}

/// REQ-TRG-001, CR 702.29c: the trigger is put on the stack above the cycling ability, so it
/// resolves first.
#[test]
fn req_trg_001_cycled_trigger_resolves_first() {
    let abilities = json!([keyword("CYCLING", json!({"cost": free()})), when_cycled()]);
    let mut t = cycle_table(abilities, &[]);
    t.begin(SUBJECT, Some("k.k0"));
    for _ in 0..20 {
        if t.life(1) == 23 {
            break;
        }
        t.step();
    }
    assert_eq!(t.life(1), 23);
    assert_eq!(t.count("hands", "t.land"), 0, "nothing drawn yet");
    assert!(!t.view()["zones"]["stack"].as_array().unwrap().is_empty());
}

/// REQ-TRG-001, CR 702.29c: other costs and effects that discard are not cycling, also on a card
/// that has cycling, and neither is discarding another card to pay for a cycling ability.
#[test]
fn req_trg_001_other_discards_are_not_cycling() {
    let discard_self = json!({"cost": "DISCARD", "selector": {"ref": "SELF"},
        "count": {"LITERAL": 1}});
    let own = json!({"kind": "ACTIVATED", "abilityId": "k.own", "functionsIn": ["HAND"],
        "cost": [discard_self], "effect": gain(1)});
    let cycling = keyword("CYCLING", json!({"cost": free()}));
    let mut transmute = keyword("TRANSMUTE", json!({"cost": free()}));
    transmute["abilityId"] = json!("k.t");
    for (ability, id) in [(own, "k.own"), (transmute, "k.t.k0")] {
        let mut t = cycle_table(json!([cycling, ability, when_cycled()]), &[]);
        let before = t.life(1);
        t.act(SUBJECT, Some(id));
        assert_eq!(watched(&t), (1, 0), "{id}");
        assert_eq!(t.life(1) - before, i64::from(id == "k.own"));
    }
    let discard = sorcery(
        "t.discard",
        Value::Null,
        json!([{"op": "DISCARD",
        "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 9}}]),
        &[],
    );
    let mut t = cycle_table(json!([cycling, when_cycled()]), &[discard]);
    t.act("t.discard", None);
    assert_eq!(watched(&t).1, 0);
    assert!(watched(&t).0 >= 1);
    assert_eq!(t.life(1), 20);

    let other = json!({"cost": "DISCARD", "count": {"LITERAL": 1}, "selector": {"zones": ["HAND"],
        "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}});
    let mut t = cycle_table(json!([keyword("CYCLING", json!({"cost": other}))]), &[]);
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!(watched(&t), (2, 1));
}

/// A permanent whose ability replaces the discard of a creature card.
fn bin(replace_with: Value) -> CardDefinitionDSL {
    let r = json!({"kind": "REPLACEMENT", "abilityId": "r", "replaceWith": [replace_with],
        "match": {"event": "ZONE_CHANGE", "affected": {"zones": ["HAND"], "pred": "IS_CREATURE"},
            "filters": {"to": "GRAVEYARD"}}});
    card("t.bin", "Artifact", &[], "{0}", json!([r]))
}

/// REQ-TRG-001, CR 702.29c, 118.11: the abilities trigger from whatever zone the card ends up in,
/// also when an effect did something else instead of the discard.
#[test]
fn req_trg_001_cycled_into_another_zone() {
    let to = |zone: &str| json!({"op": "MODIFY_EVENT", "set": {"to": zone}});
    let instead = |body: Value| json!({"op": "INSTEAD", "instructions": body});
    let away = json!([{"op": "MOVE", "objects": {"zones": ["HAND"], "op": "AND",
        "conditions": [{"pred": "IS_CREATURE"}, mine()]},
        "toZone": "EXILE"}]);
    for (what, zone) in [
        (to("EXILE"), "exile"),
        (to("LIBRARY"), "libraries"),
        (to("HAND"), "hands"),
        (to("BATTLEFIELD"), "battlefield"),
        (instead(away), "exile"),
        (instead(gain(0)), "hands"),
    ] {
        let abilities = json!([keyword("CYCLING", json!({"cost": free()})), when_cycled()]);
        let mut t = cycle_table(abilities, &[bin(what.clone())]);
        t.act(SUBJECT, Some("k.k0"));
        assert_eq!((watched(&t), t.life(1)), ((1, 1), 23), "{what}");
        // The cycling ability may draw the card from the library again.
        let drawn = usize::from(zone == "libraries") * t.count("hands", SUBJECT);
        assert_eq!(t.count(zone, SUBJECT) + drawn, 1, "{what}");
    }
}

/// REQ-CORE-004, REQ-TRG-001, CR 702.29c, 400.2, 602.2a: while the trigger of a cycled card that
/// went to a library waits, is ordered, is on the stack and resolves, no seat learns the id of
/// the card, and nobody knows its position after a shuffle. Which card it is, everybody saw.
#[test]
fn req_core_004_cycled_into_a_library_stays_hidden() {
    let may = |who: Value| json!({"op": "MAY", "player": who, "body": gain(1)});
    let shuffle = json!({"op": "SHUFFLE", "player": {"ref": "CONTROLLER"}});
    let body = json!([
        may(json!({"ref": "CONTROLLER"})),
        shuffle,
        may(json!({"ref": "EACH_OPPONENT"}))
    ]);
    let away = json!([{"op": "MOVE", "objects": {"zones": ["HAND"], "op": "AND",
        "conditions": [{"pred": "IS_CREATURE"}, mine()]}, "toZone": "LIBRARY"}, shuffle]);
    for (optional, shuffled, what) in [
        (
            false,
            false,
            json!({"op": "MODIFY_EVENT", "set": {"to": "LIBRARY"}}),
        ),
        (
            true,
            false,
            json!({"op": "MODIFY_EVENT", "set": {"to": "LIBRARY"}}),
        ),
        (true, true, json!({"op": "INSTEAD", "instructions": away})),
    ] {
        let mut trigger = on_event("w", "CYCLED", json!({"ref": "SELF"}), body.clone());
        trigger["optional"] = json!(optional);
        let cycling = keyword("CYCLING", json!({"cost": free()}));
        let mut t = cycle_table(json!([cycling, trigger]), &[bin(what)]);
        let action = R::Activate {
            object: fineprint_base::ids::ObjectId::new(
                t.objects("hands", SUBJECT)[0]["objectId"].as_str().unwrap()[4..]
                    .parse()
                    .unwrap(),
            ),
            ability_id: "k.k0".into(),
        };
        t.asked.clear();
        t.answer(action);
        let id = t.objects("libraries", SUBJECT)[0]["objectId"].clone();
        let n = &id.as_str().unwrap()[4..];
        let named = [format!("ObjectId({n})"), format!("object {n} ")];
        let (mut events, mut resolved) = (String::new(), false);
        for _ in 0..40 {
            for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
                let view = json!(t.engine.get_player_view(t.session, viewer).unwrap());
                let new = json!(t.engine.get_domain_events(t.session, viewer).unwrap());
                for shown in [&view, &new] {
                    assert!(
                        !shown.to_string().contains(&id.to_string()),
                        "{viewer:?}: {shown}"
                    );
                }
                let library = &view["zones"]["libraries"]["PLAYER_1"];
                let positions = library["knownPositions"].to_string();
                if shuffled || resolved {
                    assert!(!positions.contains(SUBJECT), "{viewer:?}: {library}");
                }
                events += &new.to_string();
            }
            let q = t.request();
            let text = format!("{q:?}");
            assert!(
                !named.iter().any(|n| text.contains(n)),
                "to {:?}: {text}",
                q.chooser
            );
            resolved |=
                q.chooser == P2 && matches!(q.payload, ChoicePayload::ChooseOptionalTrigger { .. });
            if resolved && t.view()["zones"]["stack"] == json!([]) {
                break;
            }
            t.step();
        }
        assert!(resolved, "the trigger resolved: {:?}", t.asked);
        assert!(
            events.contains(
                r#"{"abilityId":null,"announcement":null,"controllerId":"PLAYER_1","sourceId":null,"stackObjectId""#
            ),
            "{events}"
        );
        assert!(format!("{:?}", t.asked).contains("hidden card ability w"));
        assert_eq!(t.life(1), 22);
    }
}

/// REQ-TRG-001, CR 702.29c, 400.7: a card with madness that is cycled goes to exile, triggers
/// there and can be cast.
#[test]
fn req_trg_001_cycled_with_madness() {
    let mut madness = keyword("MADNESS", json!({"cost": [free()]}));
    madness["abilityId"] = json!("m");
    let abilities = json!([
        keyword("CYCLING", json!({"cost": free()})),
        when_cycled(),
        madness
    ]);
    let mut t = cycle_table(abilities, &[]);
    t.begin(SUBJECT, Some("k.k0"));
    while t.view()["zones"]["stack"] != json!([]) || t.request().chooser != P1 {
        if let ChoicePayload::ChooseCostsAndX { .. } = t.request().payload {
            t.answer(R::ConfigureCosts {
                alternative: Some(0),
                additional: vec![],
                x: None,
                symbol_options: vec![],
                harmonize: None,
            });
        } else {
            t.step();
        }
    }
    assert_eq!((watched(&t), t.life(1)), ((1, 1), 23));
    assert_eq!(t.count("battlefield", SUBJECT), 1, "cast for madness");
}

fn level(cmp: &str, n: u32) -> Value {
    json!({"pred": "HAS_COUNTER", "kind": "level", "cmp": cmp, "value": {"LITERAL": n}})
}
/// The printed band {LEVEL min-max} (or {LEVEL min+}) of a leveler with an ability.
fn band(min: u32, max: Option<u32>, size: i64, granted: Value) -> Value {
    let mut conditions = vec![json!({"pred": "SAME_AS", "ref": "SELF"}), level("GE", min)];
    conditions.extend(max.map(|n| level("LE", n)));
    json!({"kind": "STATIC", "abilityId": format!("band{min}"), "effects": [
        layer_6(json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": conditions}),
            json!({"op": "ADD_ABILITY", "ability": granted})),
        {"type": "CHAR", "layer": "7b", "affected": {"sameAsLayer": "6"},
            "modification": {"op": "SET_BASE_PT", "power": size, "toughness": size}}]})
}
fn leveler() -> CardDefinitionDSL {
    let mut first = activated(gain(1));
    first["abilityId"] = json!("k.first");
    let mut second = activated(gain(2));
    second["abilityId"] = json!("k.second");
    let mut d = creature(
        "{0}",
        json!([
            keyword("LEVEL_UP", json!({"cost": free()})),
            band(1, Some(1), 4, first),
            band(2, None, 6, second),
        ]),
    );
    d.layout = LayoutBehavior::Leveler;
    d.seal().unwrap()
}

/// REQ-DSL-014, REQ-ACT-001, CR 711.2a, 711.2b, 711.4, 711.5, 711.6, 613.4b: a level band is a
/// static ability with a selector. The creature has the printed size below the first band and
/// outside the battlefield, and each band's size and ability at its levels only.
#[test]
fn req_dsl_014_level_bands() {
    assert_eq!(support(leveler()), (SupportStatus::AutoParsed, vec![]));
    let mut t = Table::new(&[(leveler(), 2), (bear(), 1)], 2, 0);
    t.act(SUBJECT, None);
    t.act("t.bear", None);
    let look = |t: &Table| {
        let mut offered = offers(t);
        offered.sort();
        (stats(&t.objects("battlefield", SUBJECT)[0]), offered)
    };
    let ids = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(look(&t), ((2, 2), ids(&["k.k0"])));
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!(look(&t), ((4, 4), ids(&["k.first", "k.k0"])));
    t.act(SUBJECT, Some("k.first"));
    assert_eq!(t.life(1), 21);
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!(look(&t), ((6, 6), ids(&["k.k0", "k.second"])));
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!(look(&t), ((6, 6), ids(&["k.k0", "k.second"])), "level 3");
    assert_eq!(stats(&t.objects("hands", SUBJECT)[0]), (2, 2), "in hand");
    assert_eq!(stats(&t.objects("battlefield", "t.bear")[0]), (2, 2));
}

/// REQ-DSL-014, REQ-ING-016. CR 711.2a, 613.4b. A level-counter condition
/// gates the base power and toughness of the permanent with that ability.
#[test]
fn req_dsl_014_conditional_level_bands_follow_the_source_counters() {
    let a = json!({"kind": "STATIC", "abilityId": "band", "condition": level("GE", 1),
        "effects": [{"type": "CHAR", "layer": "7b", "affected": {"ref": "SELF"},
            "modification": {"op": "SET_BASE_PT", "power": 4, "toughness": 4}}]});
    let mut d = creature(
        "{0}",
        json!([keyword("LEVEL_UP", json!({"cost": free()})), a]),
    );
    d.layout = LayoutBehavior::Leveler;
    let d = d.seal().unwrap();
    assert_eq!(support(d.clone()), (SupportStatus::AutoParsed, vec![]));
    let mut t = Table::new(&[(d, 2), (bear(), 1)], 2, 0);
    t.act(SUBJECT, None);
    t.act("t.bear", None);
    assert_eq!(stats(&t.objects("battlefield", SUBJECT)[0]), (2, 2));
    t.act(SUBJECT, Some("k.k0"));
    assert_eq!(stats(&t.objects("battlefield", SUBJECT)[0]), (4, 4));
    assert_eq!(stats(&t.objects("hands", SUBJECT)[0]), (2, 2));
    assert_eq!(stats(&t.objects("battlefield", "t.bear")[0]), (2, 2));
}
