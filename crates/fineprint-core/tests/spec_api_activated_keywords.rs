// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keywords that stand for activated abilities, played in a live match (REQ-DSL-014,
//! REQ-ACT-001).

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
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

/// REQ-DSL-014: a keyword that the host cannot play makes the card unsupported, itself or inside
/// another keyword.
#[test]
fn req_dsl_014_unplayable_activated_keywords_are_unsupported() {
    let power_up = keyword("POWER_UP", json!({"cost": free()}));
    for (k, kind, subtypes) in [
        (
            keyword("AURA_SWAP", json!({"cost": free()})),
            "Enchantment",
            vec!["Aura"],
        ),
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
