// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Behavioural spec tests of the targeting keyword macros (HEXPROOF, SHROUD, PROTECTION's
//! targeting part, WARD) through the real casting announce seam (REQ-DSL-014, REQ-CAST-001;
//! CR 702.11b, 702.11d, 702.11f, 702.11h, 702.18a, 702.16b, 702.16g, 702.16j, 702.21a,
//! 702.21b, 113.2c, 603.2e, 603.5, 118.12a, 601.2c). Black-box: written from the #70 FP-068
//! Independent Tester brief.
//!
//! The announce host is the casting spec tests' `Fake` with its rule set replaced by the one
//! built from the macros' real expansions (support `World`: TARGETING_RULE nodes bound to the
//! object they protect, DECISIONS #70 seam gap 1). `source_has_quality` answers for a
//! TARGETING_RULE `"quality"` string by parsing it and evaluating it on the synthetic spell
//! (DECISIONS #70 seam gap 2). Synthetic objects only (R5).

#[path = "spec_keywords_support.rs"]
mod kw;

#[path = "spec_casting_announce_support.rs"]
mod announce;

use fineprint_base::ids::PlayerId;
use fineprint_core::casting::CastRequest;
use fineprint_core::choice::ChoiceTarget;
use fineprint_dsl::ability::RuleKind;
use kw::*;
use serde_json::{Value, json};

/// The spell / ability-source object of the announce fake.
const SPELL: u64 = announce::SPELL_OBJECT;

/// A world with the targets plus the caster's synthetic spell of `colors`.
fn world(caster: PlayerId, colors: &[&str], targets: Vec<Obj>) -> World {
    let mut spell = Obj::thing(SPELL, caster, &["Instant"]);
    for c in colors {
        spell = spell.color(c);
    }
    let mut objs = targets;
    objs.push(spell);
    World::new(objs)
}

/// The announce fake: one optional slot over `targets`, the keyword rule set, the controllers
/// and the spell's qualities as the host evaluates them.
fn fake(w: &World, targets: &[u64]) -> announce::Fake {
    let cands: Vec<ChoiceTarget> = targets.iter().map(|&n| announce::to(n)).collect();
    let mut f = announce::Fake::one_slot(0, targets.len() as u64, &cands);
    f.rules = w.set.clone();
    for &t in targets {
        f.controllers.insert(t, w.obj(t).controller);
    }
    for e in w.set.entries(RuleKind::TargetingRule) {
        if let Some(q) = e.modification.params.get("quality").and_then(Value::as_str) {
            let self_id = e.source.map(|s| s.get());
            if w.select(&quality_json(q), SPELL, self_id) {
                f.qualities.insert(q.to_owned());
            }
        }
    }
    f
}

/// The legal targets of the only slot for a spell and for an ability of `caster` (both must
/// agree); returned as raw ids.
fn legal(caster: PlayerId, colors: &[&str], targets: Vec<Obj>) -> Vec<u64> {
    let ids: Vec<u64> = targets.iter().map(|o| o.id).collect();
    let w = world(caster, colors, targets);
    let f = fake(&w, &ids);
    let reqs: Vec<CastRequest> = announce::both_kinds(caster)
        .into_iter()
        .map(|(_, r)| r)
        .collect();
    let mut out: Option<Vec<u64>> = None;
    for req in reqs {
        let got: Vec<u64> = announce::legal(&f, &req)
            .into_iter()
            .map(|t| match t {
                ChoiceTarget::Object(o) => o.get(),
                ChoiceTarget::Player(p) => 1000 + p.get(),
            })
            .collect();
        if let Some(prev) = &out {
            assert_eq!(prev, &got, "spell and ability agree");
        }
        out = Some(got);
    }
    out.expect("two requests")
}

/// The opponent of P2 (the controller of every target below).
const OPP: PlayerId = KP1;
/// The controller of the targets.
const OWN: PlayerId = KP2;

fn plain(id: u64) -> Obj {
    Obj::creature(id, OWN, 2, 2)
}

// ---------------------------------------------------------------------------------------------
// HEXPROOF
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.11b): a hexproof permanent can't be the target of spells or abilities
/// an opponent controls; its controller's can target it.
#[test]
fn hexproof_bars_opponents_only() {
    // CR 702.11b
    let t = || vec![plain(10).kw(&["HEXPROOF"]), plain(11)];
    assert_eq!(legal(OPP, &[], t()), vec![11]);
    assert_eq!(legal(OWN, &[], t()), vec![10, 11]);
}

/// REQ-DSL-014 (CR 702.11d): hexproof from a quality bars only opponents' spells (and
/// abilities from sources) with that quality.
#[test]
fn hexproof_from_quality_bars_only_that_quality() {
    // CR 702.11d
    let t = || {
        vec![
            plain(10).kwp("HEXPROOF", json!({"from": [q_black()]})),
            plain(11),
        ]
    };
    assert_eq!(legal(OPP, &["black"], t()), vec![11], "black, opponent");
    assert_eq!(legal(OPP, &["red"], t()), vec![10, 11], "red, opponent");
    assert_eq!(legal(OPP, &[], t()), vec![10, 11], "colorless, opponent");
    assert_eq!(
        legal(OWN, &["black"], t()),
        vec![10, 11],
        "black, controller"
    );
    // Hexproof from a quality is not plain hexproof: no quality-less entry.
    let e = expand(&inst("a1", "HEXPROOF", Some(json!({"from": [q_black()]}))));
    let r = rules_of(&e, RuleKind::TargetingRule);
    assert_eq!(r.len(), 1);
    assert!(r[0].params.contains_key("quality"));
}

/// REQ-DSL-014 (CR 702.11f): hexproof from two qualities behaves as two separate hexproof
/// abilities; a repeated quality is redundant (CR 702.11h).
#[test]
fn hexproof_from_two_qualities_is_two_abilities() {
    // CR 702.11f, CR 702.11h
    let t = || {
        vec![
            plain(10).kwp("HEXPROOF", json!({"from": [q_black(), q_red()]})),
            plain(11),
        ]
    };
    assert_eq!(legal(OPP, &["black"], t()), vec![11]);
    assert_eq!(legal(OPP, &["red"], t()), vec![11]);
    assert_eq!(legal(OPP, &["green"], t()), vec![10, 11]);
    let e = expand(&inst(
        "a1",
        "HEXPROOF",
        Some(json!({"from": [q_black(), q_red()]})),
    ));
    assert_eq!(e.abilities.len(), 2, "two separate abilities");
    assert_eq!(rules_of(&e, RuleKind::TargetingRule).len(), 2);
    let dup = expand(&inst(
        "a1",
        "HEXPROOF",
        Some(json!({"from": [q_black(), q_black()]})),
    ));
    let single = expand(&inst("a1", "HEXPROOF", Some(json!({"from": [q_black()]}))));
    assert_eq!(dup, single, "CR 702.11h");
}

// ---------------------------------------------------------------------------------------------
// SHROUD
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.18a): a shroud permanent can't be the target of anyone's spells or
/// abilities, its controller's included.
#[test]
fn shroud_bars_every_player() {
    // CR 702.18a
    let t = || vec![plain(10).kw(&["SHROUD"]), plain(11)];
    assert_eq!(legal(OPP, &[], t()), vec![11]);
    assert_eq!(legal(OWN, &[], t()), vec![11]);
    let e = expand(&bare("SHROUD"));
    let r = rules_of(&e, RuleKind::TargetingRule);
    assert_eq!(r.len(), 1);
    assert!(
        !r[0].params.contains_key("sources"),
        "universal scope (no opponent filter)"
    );
}

// ---------------------------------------------------------------------------------------------
// PROTECTION (targeting)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.16b): protection from a quality: no spell with that quality (and no
/// ability from such a source) can target it, whoever controls the spell; others can.
#[test]
fn protection_cant_be_targeted_by_quality() {
    // CR 702.16b
    let t = || {
        vec![
            plain(10).kwp("PROTECTION", json!({"from": [q_black()]})),
            plain(11),
        ]
    };
    for caster in [OPP, OWN] {
        assert_eq!(legal(caster, &["black"], t()), vec![11], "{caster:?} black");
        assert_eq!(legal(caster, &["red"], t()), vec![10, 11], "{caster:?} red");
    }
}

/// REQ-DSL-014 (CR 702.16j): protection from everything can't be targeted by any spell or
/// ability.
#[test]
fn protection_from_everything_cant_be_targeted() {
    // CR 702.16j
    let t = || {
        vec![
            plain(10).kwp("PROTECTION", json!({"from": "EVERYTHING"})),
            plain(11),
        ]
    };
    for caster in [OPP, OWN] {
        assert_eq!(legal(caster, &[], t()), vec![11]);
        assert_eq!(legal(caster, &["green"], t()), vec![11]);
    }
}

/// REQ-DSL-014 (CR 702.16g, 702.16m): two qualities are two protections; the same quality twice
/// is redundant.
#[test]
fn protection_two_qualities_target() {
    // CR 702.16g, CR 702.16m
    let t = || {
        vec![
            plain(10).kwp("PROTECTION", json!({"from": [q_black(), q_red()]})),
            plain(11),
        ]
    };
    assert_eq!(legal(OPP, &["black"], t()), vec![11]);
    assert_eq!(legal(OPP, &["red"], t()), vec![11]);
    assert_eq!(legal(OPP, &["green"], t()), vec![10, 11]);
    let two = expand(&inst(
        "a1",
        "PROTECTION",
        Some(json!({"from": [q_black(), q_red()]})),
    ));
    assert_eq!(rules_of(&two, RuleKind::TargetingRule).len(), 2);
    let dup = expand(&inst(
        "a1",
        "PROTECTION",
        Some(json!({"from": [q_black(), q_black()]})),
    ));
    let one = expand(&inst(
        "a1",
        "PROTECTION",
        Some(json!({"from": [q_black()]})),
    ));
    assert_eq!(dup, one, "CR 702.16m");
}

/// REQ-DSL-014 (CR 702.16k): protection from a player expands to a TARGETING_RULE carrying
/// that player and blocking/attachment sources "controlled by, or owned and uncontrolled by"
/// that player.
///
/// GAP: the announce seam reads `"source_player"` as an integer id, but a macro expands a
/// definition and can only carry the player selector (DECISIONS #70 seam gap 1); with no
/// instantiation step that resolves it, the targeting bar cannot be driven through the seam.
/// The strongest check is the shape the instantiation step will resolve.
#[test]
fn protection_from_player_shape() {
    // CR 702.16k
    let p = json!({"ref": "EACH_OPPONENT"});
    let e = expand(&inst(
        "a1",
        "PROTECTION",
        Some(json!({"from": [{"player": p}]})),
    ));
    let t = rules_of(&e, RuleKind::TargetingRule);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].params.get("source_player"), Some(&p));
    assert!(!t[0].params.contains_key("quality"));
    let b = rules_of(&e, RuleKind::BlockRestriction);
    assert_eq!(b.len(), 1);
    // Blocking: a creature the opponent controls can't block it; the controller's could.
    let w = World::new(vec![
        Obj::creature(1, KP1, 2, 2).kwp("PROTECTION", json!({"from": [{"player": p}]})),
        Obj::creature(20, KP2, 2, 2),
        Obj::creature(21, KP1, 2, 2),
    ]);
    let entry = &w.set.entries(RuleKind::BlockRestriction)[0];
    assert!(
        w.entry_selects(entry, "blockers", 20),
        "opponent's creature"
    );
    assert!(
        !w.entry_selects(entry, "blockers", 21),
        "controller's creature"
    );
}

// ---------------------------------------------------------------------------------------------
// WARD
// ---------------------------------------------------------------------------------------------

/// The one triggered ability of a ward expansion, as JSON.
fn ward_trigger(cost: Value) -> Value {
    let e = expand(&inst("w1", "WARD", Some(json!({"cost": cost}))));
    assert_eq!(e.abilities.len(), 1, "exactly one ability");
    assert_eq!(e.triggered().len(), 1, "it is TRIGGERED");
    assert!(
        e.rules().is_empty(),
        "no RULE node at all (no TARGETING_RULE)"
    );
    assert_eq!(e.facts, no_facts());
    abilities_json(&e).remove(0)
}

/// REQ-DSL-014 (CR 702.21a, 603.2e, 603.5, 118.12a): ward is exactly one TRIGGERED ability on
/// BECAME_TARGET of this permanent by a spell or ability an opponent controls, countering that
/// spell or ability unless its controller pays the cost; it adds no targeting restriction.
#[test]
fn ward_is_one_trigger_and_no_targeting_rule() {
    // CR 702.21a, CR 603.2e, CR 603.5, CR 118.12a
    let cost = json!([life_cost(2)]);
    let t = ward_trigger(cost.clone());
    assert_eq!(t["kind"], json!("TRIGGERED"));
    assert_eq!(t["abilityId"], json!("w1.k0"));
    let ev = &t["trigger"]["event"];
    assert_eq!(t["trigger"]["mode"], json!("EVENT"));
    assert_eq!(ev["kind"], json!("BECAME_TARGET"));
    assert_eq!(ev["subject"], json!({"ref": "SELF"}), "this permanent");
    let by = ev["filters"]["by"].clone();
    assert_eq!(
        by,
        json!({"pred": "CONTROLLED_BY", "player": {"ref": "EACH_OPPONENT"}}),
        "a spell or ability an opponent controls"
    );
    let var = ev["bind"]["by"]
        .as_str()
        .expect("the targeting object is bound")
        .to_owned();
    let effect = t["effect"].as_array().expect("an effect list");
    assert_eq!(effect.len(), 1);
    assert_eq!(effect[0]["op"], json!("COUNTER_SPELL"));
    assert_eq!(
        effect[0]["objects"],
        json!({"ref": "BOUND", "var": var}),
        "counters that spell or ability"
    );
    assert_eq!(effect[0]["unless"], cost, "unless that player pays [cost]");
    // No targeting restriction: an opponent's spell may still target the ward permanent.
    assert_eq!(
        legal(
            OPP,
            &[],
            vec![plain(10).kwp("WARD", json!({"cost": cost})), plain(11)]
        ),
        vec![10, 11]
    );
    // GAP: no engine step emits a BECAME_TARGET event and COUNTER_SPELL counters spells only
    // (DECISIONS #70 seam gap 8), so the trigger (CR 603.2e, 601.2c) and the pay / don't pay
    // resolution (CR 118.12a) cannot be driven through the trigger and resolution seams. The
    // host-side reading of the generated filter: an opponent's spell matches, the
    // controller's does not.
    let w = World::new(vec![
        plain(10),
        Obj::thing(30, OPP, &["Instant"]),
        Obj::thing(31, OWN, &["Instant"]),
    ]);
    assert!(
        w.select(&by, 30, Some(10)),
        "opponent's spell triggers ward"
    );
    assert!(!w.select(&by, 31, Some(10)), "controller's spell does not");
}

/// REQ-DSL-014 (CR 113.2c): two ward instances (same or different costs) are two independent
/// triggers.
#[test]
fn ward_two_instances_are_two_triggers() {
    // CR 113.2c, CR 702.21a
    let r = registry();
    let same = r
        .expand_all(&[
            inst("w1", "WARD", Some(json!({"cost": [life_cost(2)]}))),
            inst("w1", "WARD", Some(json!({"cost": [life_cost(2)]}))),
        ])
        .expect("expands");
    assert_eq!(same.triggered().len(), 2);
    assert!(same.rules().is_empty());
    let diff = r
        .expand_all(&[
            inst("w1", "WARD", Some(json!({"cost": [life_cost(2)]}))),
            inst("w2", "WARD", Some(json!({"cost": [mana_cost("{1}")]}))),
        ])
        .expect("expands");
    assert_eq!(diff.triggered().len(), 2);
    let unless: Vec<Value> = abilities_json(&diff)
        .iter()
        .map(|a| a["effect"][0]["unless"].clone())
        .collect();
    assert_eq!(
        unless,
        vec![json!([life_cost(2)]), json!([mana_cost("{1}")])]
    );
}

/// REQ-DSL-014 (CR 702.21b): a ward cost with X keeps X unevaluated in the expansion (it is
/// determined when the ability resolves).
#[test]
fn ward_x_cost_is_not_evaluated() {
    // CR 702.21b
    let cost = json!([mana_cost("{X}")]);
    let t = ward_trigger(cost.clone());
    assert_eq!(t["effect"][0]["unless"], cost);
}
