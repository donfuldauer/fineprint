// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Behavioural spec tests of the timing and activation keyword macros (FLASH, HASTE's
//! tap-symbol part, EQUIP) through the real legal-action seam (REQ-DSL-014, REQ-DSL-013;
//! CR 702.8a, 307.1, 702.10c, 302.6, 702.6a, 702.6c, 702.6d, 702.6e, 602.5d). Black-box:
//! written from the #70 FP-068 Independent Tester brief.
//!
//! The action host is the legal-action spec tests' `FakeHost`; each candidate's
//! keyword-dependent field is computed from the macros' real expansions: `instant_timing` from
//! the `flash` fact, `summoning_sick` from the HASTE_AS_THOUGH node, an equip ability's timing,
//! cost, targets and effect from the generated ACTIVATED ability. Synthetic objects only (R5).

#[path = "spec_keywords_support.rs"]
mod kw;

#[path = "spec_actions_support.rs"]
mod act;

use fineprint_core::actions::{AbilityCandidate, Reason, TimingRequirement};
use fineprint_dsl::ability::{ActivatedAbilityAST, RuleKind};
use fineprint_dsl::expr::Zone;
use kw::*;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// FLASH
// ---------------------------------------------------------------------------------------------

/// A non-instant cast candidate whose `instant_timing` is the host's "instant or has flash"
/// (CR 702.8a), read from the expansion's `flash` fact.
fn cast_candidate(n: u64, keywords: &[&str]) -> fineprint_core::actions::CastCandidate {
    let w = World::new(vec![Obj::creature(n, KP1, 2, 2).kw(keywords)]);
    let mut c = act::cast(n, Zone::Hand);
    c.instant_timing = w.facts(n).flash;
    c
}

/// REQ-DSL-014 (CR 702.8a, 307.1): a permanent card with flash can be cast any time its
/// controller could cast an instant (opponent's turn, non-empty stack); one without flash only
/// at sorcery timing.
#[test]
fn flash_permanent_card_can_be_cast_at_instant_timing() {
    // CR 702.8a, CR 307.1
    let flash = cast_candidate(1, &["FLASH"]);
    let slow = cast_candidate(2, &["FLYING"]);
    assert!(flash.instant_timing && !slow.instant_timing);
    let mut opp_turn = act::FakeHost::new().active(Some(act::P2));
    opp_turn.casts = vec![flash.clone(), slow.clone()];
    assert!(act::is_offered(&opp_turn, act::P1, &act::cast_resp(&flash)));
    act::assert_illegal(
        &opp_turn,
        act::P1,
        &act::cast_resp(&slow),
        &[Reason::Timing(TimingRequirement::SorceryTiming)],
    );
    let mut busy = act::FakeHost::new().stack(false);
    busy.casts = vec![flash.clone(), slow.clone()];
    assert!(act::is_offered(&busy, act::P1, &act::cast_resp(&flash)));
    assert!(!act::is_offered(&busy, act::P1, &act::cast_resp(&slow)));
    let mut main = act::FakeHost::new();
    main.casts = vec![flash.clone(), slow.clone()];
    assert!(act::is_offered(&main, act::P1, &act::cast_resp(&flash)));
    assert!(act::is_offered(&main, act::P1, &act::cast_resp(&slow)));
    let e = expand(&bare("FLASH"));
    assert!(e.abilities.is_empty());
}

// ---------------------------------------------------------------------------------------------
// HASTE (tap-symbol abilities)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014 (CR 702.10c, 302.6): a creature not controlled continuously since its
/// controller's turn began can activate a tap-symbol ability only if it has haste.
#[test]
fn haste_allows_tap_abilities_without_continuous_control() {
    // CR 702.10c, CR 302.6
    let w = World::new(vec![
        Obj::creature(1, KP1, 1, 1).kw(&["HASTE"]),
        Obj::creature(2, KP1, 1, 1),
    ]);
    let tap = |n: u64| {
        let mut c = act::ability(n, "test.tap_ping");
        c.requires_tap_symbol = true;
        // Not controlled since the turn began; the host's "without haste" part.
        c.summoning_sick = !w.any_entry_selects(RuleKind::HasteAsThough, "objects", n);
        c
    };
    let mut h = act::FakeHost::new();
    h.abilities = vec![tap(1), tap(2)];
    assert!(act::is_offered(&h, act::P1, &act::ability_resp(&tap(1))));
    act::assert_illegal(
        &h,
        act::P1,
        &act::ability_resp(&tap(2)),
        &[Reason::SummoningSick],
    );
}

// ---------------------------------------------------------------------------------------------
// EQUIP
// ---------------------------------------------------------------------------------------------

const EQ: u64 = 50;

/// The generated equip abilities of an Equipment with these equip params.
fn equip_abilities(params: &[Value]) -> (World, Vec<ActivatedAbilityAST>) {
    let mut eq = Obj::thing(EQ, KP1, &["Artifact", "Equipment"]);
    for p in params {
        eq = eq.kwp("EQUIP", p.clone());
    }
    let w = World::new(vec![
        eq,
        Obj::creature(1, KP1, 2, 2).color("red"),
        Obj::creature(2, KP1, 2, 2).color("green"),
        Obj::creature(3, KP2, 2, 2).color("red"),
        Obj::thing(4, KP1, &["Artifact"]),
        Obj::thing(5, KP1, &["Planeswalker"]),
        Obj::thing(6, KP2, &["Planeswalker"]),
    ]);
    let acts: Vec<ActivatedAbilityAST> = w.exp(EQ).activated().into_iter().cloned().collect();
    (w, acts)
}

/// The legal targets of slot 0 of `a`, by the host evaluating its selector.
fn equip_targets(w: &World, a: &ActivatedAbilityAST) -> Vec<u64> {
    let v = serde_json::to_value(fineprint_dsl::ability::AbilityAST::Activated(a.clone()))
        .expect("serializes");
    let slots = v["targets"].as_array().expect("target slots").clone();
    assert_eq!(slots.len(), 1, "one target");
    assert_eq!(slots[0]["min"], json!(1));
    assert_eq!(slots[0]["max"], json!(1));
    let sel = &slots[0]["selector"];
    [1, 2, 3, 4, 5, 6]
        .into_iter()
        .filter(|&n| w.select(sel, n, Some(EQ)))
        .collect()
}

/// The action candidate of an equip ability (timing from the AST).
fn candidate(a: &ActivatedAbilityAST) -> AbilityCandidate {
    let mut c = act::ability(EQ, &a.base.ability_id);
    c.timing = a.timing;
    c
}

/// REQ-DSL-014 (CR 702.6a, 602.5d): "Equip [cost]" is "[Cost]: Attach this permanent to target
/// creature you control. Activate only as a sorcery."
#[test]
fn equip_is_sorcery_speed_attach_to_target_creature_you_control() {
    // CR 702.6a, CR 602.5d
    let cost = json!([mana_cost("{2}")]);
    let (w, acts) = equip_abilities(&[json!({"cost": cost})]);
    assert_eq!(acts.len(), 1);
    let a = &acts[0];
    let v = serde_json::to_value(fineprint_dsl::ability::AbilityAST::Activated(a.clone()))
        .expect("serializes");
    assert_eq!(v["cost"], cost, "the cost");
    assert_eq!(
        v["effect"],
        json!([{"op": "ATTACH", "objects": {"ref": "SELF"}, "to": {"ref": "TARGET", "slot": 0}}]),
        "attach this permanent to the target"
    );
    assert_eq!(
        equip_targets(&w, a),
        vec![1, 2],
        "creatures you control only"
    );
    // Activate only as a sorcery.
    let c = candidate(a);
    let mut main = act::FakeHost::new();
    main.abilities = vec![c.clone()];
    assert!(act::is_offered(&main, act::P1, &act::ability_resp(&c)));
    let mut busy = act::FakeHost::new().stack(false);
    busy.abilities = vec![c.clone()];
    act::assert_illegal(
        &busy,
        act::P1,
        &act::ability_resp(&c),
        &[Reason::Timing(TimingRequirement::SorceryTiming)],
    );
    let mut opp = act::FakeHost::new().active(Some(act::P2));
    opp.abilities = vec![c.clone()];
    assert!(!act::is_offered(&opp, act::P1, &act::ability_resp(&c)));
    assert!(w.exp(EQ).rules().is_empty());
}

/// REQ-DSL-014 (CR 702.6c): an equip restriction narrows the legal targets to creatures you
/// control with the quality.
#[test]
fn equip_restriction_narrows_targets() {
    // CR 702.6c
    let (w, acts) = equip_abilities(&[json!({
        "cost": [mana_cost("{1}")],
        "restriction": q_red(),
    })]);
    assert_eq!(acts.len(), 1);
    assert_eq!(equip_targets(&w, &acts[0]), vec![1]);
    // "Additional restrictions for an equip ability don't restrict what the Equipment may be
    // attached to": no attachment-legality (or any other) RULE node is generated.
    assert!(w.exp(EQ).rules().is_empty());
    assert!(w.exp(EQ).replacements().is_empty());
}

/// REQ-DSL-014 (CR 702.6e): "Equip planeswalker" targets a planeswalker you control instead.
#[test]
fn equip_planeswalker_variant() {
    // CR 702.6e
    let (w, acts) = equip_abilities(&[json!({
        "cost": [mana_cost("{1}")],
        "planeswalker": true,
    })]);
    assert_eq!(acts.len(), 1);
    assert_eq!(equip_targets(&w, &acts[0]), vec![5]);
    assert_eq!(
        acts[0].timing,
        equip_abilities(&[json!({"cost": [mana_cost("{1}")]})]).1[0].timing,
        "same sorcery timing"
    );
}

/// REQ-DSL-014 (CR 702.6d, 113.2c): with two equip abilities either can be activated.
#[test]
fn equip_two_abilities_both_usable() {
    // CR 702.6d, CR 113.2c
    let (w, acts) = equip_abilities(&[
        json!({"cost": [mana_cost("{3}")]}),
        json!({"cost": [mana_cost("{1}")], "restriction": q_red()}),
    ]);
    assert_eq!(acts.len(), 2, "both instances expand");
    assert_ne!(acts[0].base.ability_id, acts[1].base.ability_id);
    let cands: Vec<AbilityCandidate> = acts.iter().map(candidate).collect();
    let mut h = act::FakeHost::new();
    h.abilities = cands.clone();
    for c in &cands {
        assert!(act::is_offered(&h, act::P1, &act::ability_resp(c)));
    }
    assert_eq!(equip_targets(&w, &acts[0]), vec![1, 2]);
    assert_eq!(equip_targets(&w, &acts[1]), vec![1]);
    // The same equip twice is still two abilities (Independent).
    let (_, same) = equip_abilities(&[
        json!({"cost": [mana_cost("{2}")]}),
        json!({"cost": [mana_cost("{2}")]}),
    ]);
    assert_eq!(same.len(), 2);
}
