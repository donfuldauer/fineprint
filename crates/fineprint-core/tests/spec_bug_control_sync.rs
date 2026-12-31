// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-LAYER-001, REQ-DSL-010, REQ-ZONE-001. Control given by a static ability is as real as
//! control given by a resolved effect (CR 302.6, 506.4, 613.1b), and control effects and
//! durations end while a permanent is phased out (CR 611.2b, 702.26f), in live games.

#[path = "spec_api_hand_support.rs"]
mod hand;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::*;
use serde_json::{Value, json};

const C: &str = "test.creature";
const AURA: &str = "test.aura";

fn creature() -> CardDefinitionDSL {
    card(
        C,
        "Creature",
        &["Fish"],
        "{0}",
        json!([{"kind": "ACTIVATED", "abilityId": "tap",
        "cost": [{"cost": "TAP_SOURCE"}],
        "effect": [{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": 1}}]}]),
    )
}
fn aura() -> CardDefinitionDSL {
    card(
        AURA,
        "Enchantment",
        &["Aura"],
        "{0}",
        json!([
        {"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT", "params": {"object": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"name": "Fish"}}}},
        {"kind": "KEYWORD", "abilityId": "flash", "keyword": "FLASH"},
        {"kind": "STATIC", "abilityId": "take", "effects": [{"type": "CHAR", "layer": "2",
            "affected": {"ref": "ENCHANTED"}, "modification": {"op": "SET_SOURCE_CONTROLLER"}}]}]),
    )
}
fn instant(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Instant",
        &[],
        "{0}",
        json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]),
    )
}
fn gain(id: &str, who: &str, d: &str) -> CardDefinitionDSL {
    instant(
        id,
        json!([{"op": "GAIN_CONTROL", "objects": of_type("Creature"),
        "player": {"ref": who}, "duration": {"kind": d}}]),
    )
}
/// P1 gains 1 life for each creature P1 controls (asks the rules, not the view).
fn probe() -> CardDefinitionDSL {
    instant(
        "test.probe",
        json!([{"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"COUNT":
        {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [{"pred": "IS_CREATURE"},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]}}}]),
    )
}
fn wipe() -> CardDefinitionDSL {
    instant(
        "test.wipe",
        json!([{"op": "DESTROY", "objects": of_type("Enchantment")}]),
    )
}
fn phase(kind: &str) -> CardDefinitionDSL {
    instant(
        "test.phase",
        json!([{"op": "PHASE_OUT", "objects": of_type(kind)}]),
    )
}
fn watcher() -> CardDefinitionDSL {
    card(
        "test.watcher",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind": "TRIGGERED", "abilityId": "watch",
        "trigger": {"mode": "EVENT", "event": {"kind": "CONTROL_CHANGED", "subject": of_type("Creature")}},
        "effect": [{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": "charge", "count": {"LITERAL": 1}}]}]),
    )
}

/// A normal game in which player 1 opens with `p1` and player 2 with `p2`.
fn table(cards: Vec<CardDefinitionDSL>, p1: &[&str], p2: &[&str]) -> Table {
    let mut deck: Vec<_> = cards.into_iter().map(|c| (c, 2)).collect();
    deck.push((card("test.blank", "Land", &[], "{0}", json!([])), 4));
    let total: u32 = deck.iter().map(|c| c.1).sum();
    for seed in 1..400 {
        let t = Table::seeded(&deck, 2, total - 6, seed);
        let v = t.view();
        let has = |p: &str, n: &str| {
            v["zones"]["hands"][p]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["cardDefId"] == n)
        };
        if p1.iter().all(|n| has("PLAYER_1", n)) && p2.iter().all(|n| has("PLAYER_2", n)) {
            return t;
        }
    }
    panic!("no seed");
}
fn clear(t: &Table) -> bool {
    matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
        && t.view()["zones"]["stack"] == json!([])
}
/// Whoever has priority plays `name`; it resolves.
fn play(t: &mut Table, name: &str) {
    t.begin(name, None);
    while !clear(t) {
        t.step();
    }
}
fn object(t: &Table, name: &str) -> Value {
    t.objects("battlefield", name)
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("{name} not in play"))
}
fn controller(t: &Table) -> Value {
    object(t, C)["controllerId"].clone()
}
/// Passes to the next request `player` gets with priority.
fn to_player(t: &mut Table, player: fineprint_base::ids::PlayerId) {
    while !(clear(t) && t.request().chooser == player) {
        t.step();
    }
}

/// P1's creature is under P2's Aura; P1 takes it for a turn if `steal`; then the Aura is destroyed.
fn after_aura_left(steal: bool) -> Value {
    let steal_card = gain("test.steal", "CONTROLLER", "UNTIL_END_OF_TURN");
    let mut t = table(
        vec![creature(), aura(), steal_card, wipe()],
        &[C, "test.steal", "test.wipe"],
        &[AURA],
    );
    play(&mut t, C);
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, AURA);
    assert_eq!(controller(&t), "PLAYER_2");
    t.advance_to(3, "PRECOMBAT_MAIN");
    if steal {
        play(&mut t, "test.steal");
        assert_eq!(controller(&t), "PLAYER_1");
    }
    t.advance_to(4, "PRECOMBAT_MAIN");
    assert_eq!(controller(&t), "PLAYER_2");
    to_player(&mut t, P1);
    play(&mut t, "test.wipe");
    assert_eq!(t.count("battlefield", AURA), 0);
    controller(&t)
}

/// CR 611.2a, 613.1b: the end of a control effect leaves the base controller as it was.
#[test]
fn req_layer_001_owner_regains_the_permanent_after_a_steal_ended_under_an_aura() {
    assert_eq!(after_aura_left(false), "PLAYER_1");
    assert_eq!(after_aura_left(true), "PLAYER_1");
}

/// P2's creature since turn 2, taken by P1 on turn 3 with `with`.
fn taken(with: &str) -> Table {
    let steal = gain("test.steal", "CONTROLLER", "PERMANENT");
    let mut t = table(
        vec![creature(), aura(), steal, watcher(), probe()],
        &[with, "test.watcher", "test.probe"],
        &[C],
    );
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, C);
    t.advance_to(3, "PRECOMBAT_MAIN");
    play(&mut t, "test.watcher");
    play(&mut t, with);
    play(&mut t, "test.probe");
    assert_eq!(t.life(1), 21, "P1 controls the creature");
    t
}

/// CR 302.6, 613.1b: the taken creature can't use its tap ability or attack this turn, the change
/// is noticed once, and the views name the new controller.
#[test]
fn req_zone_001_a_creature_taken_by_an_aura_is_new_to_its_controller() {
    for with in ["test.steal", AURA] {
        let mut t = taken(with);
        assert_eq!(controller(&t), "PLAYER_1", "{with}");
        let watcher = object(&t, "test.watcher");
        assert_eq!(watcher["counters"]["charge"], json!(1), "{with}");
        let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
            panic!()
        };
        let tap = |a: &R| matches!(a, R::Activate { ability_id, .. } if ability_id == "tap");
        assert!(!actions.iter().any(tap), "{with}");
        while t.view()["turnInfo"]["turnNumber"] == 3 {
            if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload {
                assert!(attackers.is_empty(), "{with}: {attackers:?}");
            }
            t.step();
        }
        assert_eq!(
            object(&t, "test.watcher")["counters"]["charge"],
            json!(1),
            "{with}"
        );
    }
}

/// P2's creature attacks on turn 4, or blocks P1's on turn 3 if `block`; P1 takes it with `with`.
fn taken_in_combat(with: &str, block: bool) -> Table {
    let mut own = creature();
    own.card_def_id = "test.own".into();
    own.faces[0].name = "test.own".into();
    own.faces[0].subtypes.clear();
    let own = own.seal().unwrap();
    let steal = instant(
        "test.steal",
        json!([{"op": "GAIN_CONTROL", "player": {"ref": "CONTROLLER"},
            "duration": {"kind": "PERMANENT"}, "objects": {"zones": ["BATTLEFIELD"], "op": "AND",
            "conditions": [{"pred": "IS_CREATURE"},
                {"pred": "CONTROLLED_BY", "player": {"ref": "EACH_OPPONENT"}}]}}]),
    );
    let mut hand = vec![with];
    if block {
        hand.push("test.own");
    }
    let mut t = table(vec![creature(), own, aura(), steal], &hand, &[C]);
    if block {
        play(&mut t, "test.own");
    }
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, C);
    t.advance_to(if block { 3 } else { 4 }, "PRECOMBAT_MAIN");
    let mut fighting = false;
    while !fighting {
        match t.request().payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                let (id, targets) = attackers[0].clone();
                t.answer(R::SubmitAttackers {
                    attacks: vec![(id, targets[0])],
                });
                fighting = !block;
            }
            ChoicePayload::DeclareBlockers { blockers, .. } => {
                let (id, attackers, _) = blockers[0].clone();
                t.answer(R::SubmitBlockers {
                    blocks: vec![(id, vec![attackers[0]])],
                });
                fighting = true;
            }
            _ => t.step(),
        }
    }
    to_player(&mut t, P1);
    let state = |t: &Table| object(t, C)["combatState"].clone();
    if block {
        assert_ne!(state(&t)["blocking"], json!([]));
    } else {
        assert_eq!(state(&t)["attacking"], "PLAYER_1");
    }
    t.begin(with, None);
    // The Aura asks for its host.
    while !clear(&t) {
        t.step();
    }
    assert_eq!(controller(&t), "PLAYER_1", "{with}");
    assert_eq!(state(&t)["blocking"], json!([]), "{with}");
    assert_eq!(state(&t)["attacking"], Value::Null, "{with}");
    t
}

/// CR 506.4: a creature that an Aura takes during combat is removed from combat.
#[test]
fn req_layer_001_an_attacker_taken_by_an_aura_leaves_combat() {
    for with in ["test.steal", AURA] {
        let mut t = taken_in_combat(with, false);
        t.advance_to(4, "POSTCOMBAT_MAIN");
        assert_eq!(t.life(1), 20, "{with}");
    }
}
#[test]
fn req_layer_001_a_blocker_taken_by_an_aura_leaves_combat() {
    for with in ["test.steal", AURA] {
        let mut t = taken_in_combat(with, true);
        t.advance_to(3, "POSTCOMBAT_MAIN");
        // CR 506.4: the attacker stays blocked and deals no damage.
        assert_eq!(t.life(2), 20, "{with}");
        assert_eq!(t.count("battlefield", C), 1, "{with}");
    }
}

/// CR 611.3b, 613.1b: destroying the Aura is a control change too, back to the owner.
#[test]
fn req_layer_001_the_end_of_an_aura_is_a_control_change() {
    let mut t = table(
        vec![creature(), aura(), wipe(), watcher()],
        &[AURA, "test.wipe", "test.watcher"],
        &[C],
    );
    t.advance_to(2, "PRECOMBAT_MAIN");
    play(&mut t, C);
    t.advance_to(3, "PRECOMBAT_MAIN");
    play(&mut t, "test.watcher");
    play(&mut t, AURA);
    assert_eq!(controller(&t), "PLAYER_1");
    play(&mut t, "test.wipe");
    assert_eq!(controller(&t), "PLAYER_2");
    assert_eq!(object(&t, "test.watcher")["counters"]["charge"], json!(2));
}

/// CR 611.2a, 702.26f: a control effect that ends while the permanent is phased out no longer
/// affects it once it phases in.
#[test]
fn req_dsl_010_a_control_effect_ends_while_the_permanent_is_phased_out() {
    for phased in [false, true] {
        let steal = gain("test.steal", "CONTROLLER", "UNTIL_END_OF_TURN");
        let mut t = table(
            vec![creature(), steal, phase("Creature")],
            &["test.steal", "test.phase"],
            &[C],
        );
        t.advance_to(2, "PRECOMBAT_MAIN");
        play(&mut t, C);
        t.advance_to(3, "PRECOMBAT_MAIN");
        play(&mut t, "test.steal");
        assert_eq!(controller(&t), "PLAYER_1");
        if phased {
            play(&mut t, "test.phase");
            assert_eq!(object(&t, C)["status"]["phasedOut"], true);
        }
        t.advance_to(5, "PRECOMBAT_MAIN");
        assert_eq!(object(&t, C)["status"]["phasedOut"], false);
        assert_eq!(controller(&t), "PLAYER_2", "phased out: {phased}");
    }
}

fn entering(effect: Value) -> CardDefinitionDSL {
    card(
        "test.source",
        "Artifact",
        &[],
        "{0}",
        json!([{"kind": "TRIGGERED", "abilityId": "arrive",
            "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
            "effect": effect}]),
    )
}
fn weaken(objects: Value) -> Value {
    json!([{"op": "CREATE_CONTINUOUS_EFFECT", "effects": [{"type": "CHAR", "layer": "7c",
        "affected": objects, "modification": {"op": "MODIFY_PT", "power": -2, "toughness": 0}}],
        "duration": {"kind": "WHILE_SOURCE_ON_BATTLEFIELD"}}])
}

/// CR 611.2b, 702.26f: "for as long as the source remains on the battlefield" ends when the
/// source is destroyed or phases out, and does not begin again.
#[test]
fn req_dsl_010_a_duration_that_tracks_the_source_ends_when_it_phases_out() {
    let destroy = json!([{"op": "DESTROY", "objects": of_type("Artifact")}]);
    for end in [instant("test.phase", destroy), phase("Artifact")] {
        let source = entering(weaken(of_type("Creature")));
        let mut t = table(
            vec![creature(), source, end],
            &[C, "test.source", "test.phase"],
            &[],
        );
        let power = |t: &Table| object(t, C)["evaluatedCharacteristics"]["power"].clone();
        play(&mut t, C);
        assert_eq!(power(&t), 2);
        play(&mut t, "test.source");
        assert_eq!(power(&t), 0);
        play(&mut t, "test.phase");
        assert_eq!(power(&t), 2);
        t.advance_to(3, "PRECOMBAT_MAIN");
        assert_eq!(power(&t), 2);
    }
}

/// CR 611.2b: what a permanent does to itself alone lasts until it is another object.
#[test]
fn req_dsl_010_an_effect_on_the_source_alone_survives_phasing() {
    let mut source = entering(weaken(json!({"ref": "SELF"})));
    let face = &mut source.faces[0];
    face.card_types.push("Creature".into());
    face.power = creature().faces[0].power.clone();
    face.toughness = creature().faces[0].toughness.clone();
    let source = source.seal().unwrap();
    let mut t = table(
        vec![source, phase("Artifact")],
        &["test.source", "test.phase"],
        &[],
    );
    let power = |t: &Table| object(t, "test.source")["evaluatedCharacteristics"]["power"].clone();
    play(&mut t, "test.source");
    assert_eq!(power(&t), 0);
    play(&mut t, "test.phase");
    t.advance_to(3, "PRECOMBAT_MAIN");
    assert_eq!(object(&t, "test.source")["status"]["phasedOut"], false);
    assert_eq!(power(&t), 0);
}

/// CR 610.3, 702.26k: a phased-out permanent has not left the battlefield, so what it exiled
/// "until it leaves" stays in exile.
#[test]
fn req_dsl_010_phasing_out_returns_no_exiled_card() {
    let exile = json!([{"op": "EXILE_UNTIL", "objects": of_type("Creature"),
        "duration": {"kind": "WHILE_SOURCE_ON_BATTLEFIELD"}}]);
    let mut t = table(
        vec![creature(), entering(exile), phase("Artifact")],
        &[C, "test.source", "test.phase"],
        &[],
    );
    play(&mut t, C);
    play(&mut t, "test.source");
    assert_eq!(t.count("battlefield", C), 0);
    play(&mut t, "test.phase");
    assert_eq!(object(&t, "test.source")["status"]["phasedOut"], true);
    assert_eq!(t.count("battlefield", C), 0);
    t.advance_to(3, "PRECOMBAT_MAIN");
    assert_eq!(t.count("battlefield", C), 0);
}
