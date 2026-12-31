// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the state and designations family of `fineprint_core::effects`
//! (`execute_state_instruction`; REQ-DSL-010, REQ-DSL-011, REQ-OBJ-002, REQ-OBJ-003,
//! REQ-ZONE-001, REQ-EVENT-001, REQ-CORE-006), written from the #61 FP-059 brief only:
//! common items C1-C4 and the permanent-state items S1-S11 (TAP_OR_UNTAP, TRANSFORM, CONVERT,
//! TURN_FACE_DOWN/UP, PHASE_OUT, ATTACH, GAIN_CONTROL, EXCHANGE_CONTROL, GOAD, MELD). The
//! zone-moving items S12-S19 are in `spec_effects_state_zones.rs`, the property tests in
//! `spec_effects_state_property.rs`. No `.pzl` scenarios: the reference scenario host cannot
//! resolve these instructions yet, so every test drives the entry point directly through the
//! real replacement bus in a synthetic host (docs/DECISIONS.md).

mod spec_effects_state_support;

use fineprint_base::ids::{ObjectId, PlayerId};
use spec_effects_state_support::*;

fn tap_i(action: TapAction) -> Instruction {
    Instruction::TapOrUntap {
        objects: x(),
        action,
    }
}

fn transform() -> Instruction {
    Instruction::Transform { objects: x() }
}

fn convert() -> Instruction {
    Instruction::Convert { objects: x() }
}

fn face_down_i(profile: Option<&str>) -> Instruction {
    Instruction::TurnFaceDown {
        objects: x(),
        profile: profile.map(str::to_string),
    }
}

fn face_up_i(profile: Option<&str>) -> Instruction {
    Instruction::TurnFaceUp {
        objects: x(),
        profile: profile.map(str::to_string),
    }
}

fn phase_out() -> Instruction {
    Instruction::PhaseOut {
        until_visit_roll: None,
        objects: x(),
        until_source_leaves: false,
        until_source_untaps: false,
        tap_on_phase_in: false,
    }
}

fn tap(o: ObjectId) -> GameEvent {
    GameEvent::Tap { object: o }
}

fn untap(o: ObjectId) -> GameEvent {
    GameEvent::Untap { object: o }
}

// ---------------------------------------------------------------------------------------------
// C1-C4 common
// ---------------------------------------------------------------------------------------------

/// C1 (REQ-DSL-010): an instruction of another family is rejected with the pinned message.
#[test]
fn c1_non_state_instruction_is_wrong_family_req_dsl_010() {
    let h = SHost::new();
    let i = Instruction::GainLife {
        player: you(),
        amount: lit(1),
    };
    let r = srun(h, &ctx(P1), &i);
    let msg = r.procedure_error();
    assert!(msg.contains("wrong instruction family"), "{msg}");
    assert_eq!(
        msg,
        "wrong instruction family: GAIN_LIFE is not a state instruction"
    );
    r.assert_nothing_done();
    let h = SHost::new();
    let i = Instruction::Draw {
        player: you(),
        count: lit(1),
    };
    let r = srun(h, &ctx(P1), &i);
    assert!(r.procedure_error().contains("wrong instruction family"));
    r.assert_nothing_done();
}

/// C1 (REQ-DSL-010): SET_DESIGNATION, VENTURE, RING_TEMPTS, INCREASE_SPEED and EMPOWER_ALLY
/// are not in this unit: they do not panic and return an error.
#[test]
fn c1_out_of_unit_state_ops_return_an_error_req_dsl_010() {
    use fineprint_dsl::effect::DesignationValue;
    let ops = vec![
        Instruction::SetDesignation {
            kind: "test.designation".to_string(),
            value: DesignationValue::Flag(true),
            to: None,
        },
        Instruction::Venture,
        Instruction::RingTempts,
        Instruction::IncreaseSpeed {
            player: you(),
            amount: None,
        },
        Instruction::EmpowerAlly { n: lit(1) },
    ];
    for i in ops {
        let r = srun(SHost::new(), &ctx(P1), &i);
        assert!(
            r.out.is_err(),
            "{i:?} must return an error, got {:?}",
            r.out
        );
        r.assert_nothing_done();
    }
}

/// C2 (REQ-DSL-010, CR 609.3): gone, off-battlefield and phased-out objects are ignored, the
/// rest is done, in ascending id order whatever the selector order.
#[test]
fn c2_impossible_parts_ignored_rest_done_ascending_req_dsl_010_cr_609_3() {
    let mut h = SHost::new();
    let a = h.creature(P1);
    let gy = h.card_in(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
    let hand = h.card_in(ZoneKind::Hand, P1, Card::Creature(2, 2));
    let b = h.creature(P2);
    let gone0 = h.creature(P1);
    h.kill(gone0, ZoneKind::Graveyard);
    let ph = h.creature(P1);
    h.phased.insert(ph);
    let c = h.creature(P1);
    let r = srun(
        h,
        &cx(P1, &[c, ph, gone0, b, hand, gy, a]),
        &tap_i(TapAction::Tap),
    )
    .ok();
    assert_eq!(r.batches(), vec![vec![tap(a), tap(b), tap(c)]]);
    assert!(r.after.tapped(a) && r.after.tapped(b) && r.after.tapped(c));
    assert!(!r.after.tapped(ph));
}

/// C3 (REQ-DSL-011, REQ-CORE-006): an OBJECTS decision (BLIGHT) suspended and re-run with the
/// recorded answers gives identical events and calls.
#[test]
fn c3_objects_choice_replays_identically_req_dsl_011_req_core_006() {
    let mut h = SHost::new();
    let xx = h.creature(P1);
    let y = h.creature(P1);
    let i = Instruction::Blight {
        n: lit(2),
        player: None,
    };
    let r = sreplay_check(h, &ctx(P1), &i, &[pick(&[y])]);
    assert_eq!(r.requests[0].chooser, P1);
    assert_eq!(candidates(&r.requests[0]), vec![xx, y]);
    assert_eq!(r.events(), vec![add_counters(y, MINUS, 2)]);
}

/// C3 (REQ-DSL-011, REQ-CORE-006): a YES_NO decision (MUTATE_MERGE on top?) suspended and
/// re-run with the recorded answers gives identical events and calls.
#[test]
fn c3_yes_no_choice_replays_identically_req_dsl_011_req_core_006() {
    let mut h = SHost::new();
    let t = h.creature(P1);
    let spell = h.card_in(ZoneKind::Stack, P1, Card::Creature(3, 3));
    let c = bind(cx(P1, &[spell]), "t", ro(&[t]));
    let i = Instruction::MutateMerge {
        objects: x(),
        onto: sel("t"),
    };
    for answer in [yes(), no()] {
        let r = sreplay_check(h.clone(), &c, &i, std::slice::from_ref(&answer));
        assert!(is_yes_no(&r.requests[0]));
        assert!(
            r.non_action_calls()
                .iter()
                .any(|c| matches!(c, Call::Merge(..)))
        );
    }
}

/// C4 (REQ-CORE-006, R3): identical hosts (same seed) give identical events and call logs.
#[test]
fn c4_identical_hosts_identical_results_req_core_006() {
    let build = || {
        let mut h = SHost::two(P1, 0xC4C4);
        h.library_mv(
            P1,
            &[
                (Card::Land, 0),
                (Card::Creature(1, 1), 6),
                (Card::Land, 0),
                (Card::Creature(1, 1), 4),
                (Card::Creature(1, 1), 1),
            ],
        );
        let a = h.creature(P1);
        let b = h.creature(P1);
        (h, a, b)
    };
    let (h1, a, b) = build();
    let (h2, _, _) = build();
    assert_eq!(h1.hash(), h2.hash());
    let i = Instruction::Discover { n: lit(2) };
    let r1 = sdrive(h1.clone(), &ctx(P1), &i, |_, _| no());
    let r2 = sdrive(h2.clone(), &ctx(P1), &i, |_, _| no());
    assert_eq!(r1.batches(), r2.batches());
    assert_eq!(r1.calls(), r2.calls());
    assert_eq!(r1.hash, r2.hash);
    let e = Instruction::Explore { objects: x() };
    let pick_first = |_: usize, req: &PendingChoiceRequest| {
        if is_yes_no(req) {
            yes()
        } else {
            pick(&candidates(req)[..1])
        }
    };
    let r1 = sdrive(h1, &cx(P1, &[a, b]), &e, pick_first);
    let r2 = sdrive(h2, &cx(P1, &[a, b]), &e, pick_first);
    assert_eq!(r1.batches(), r2.batches());
    assert_eq!(r1.calls(), r2.calls());
    assert_eq!(r1.hash, r2.hash);
}

// ---------------------------------------------------------------------------------------------
// S1 TAP_OR_UNTAP
// ---------------------------------------------------------------------------------------------

/// {untapped A, tapped B, untapped C, phased-out D, gone E}; `d_tapped` sets D's status.
fn s1_board(d_tapped: bool) -> (SHost, [ObjectId; 5]) {
    let mut h = SHost::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    h.tap(b);
    let c = h.creature(P1);
    let d = h.creature(P1);
    if d_tapped {
        h.tap(d);
    }
    h.phased.insert(d);
    let e = h.creature(P1);
    h.kill(e, ZoneKind::Graveyard);
    (h, [a, b, c, d, e])
}

/// S1 (REQ-DSL-010, REQ-EVENT-001, CR 701.26a, CR 609.3): one batch Tap(A), Tap(C) ascending.
#[test]
fn s1_tap_only_untapped_one_batch_ascending_req_dsl_010_req_event_001_cr_701_26a() {
    let (h, [a, b, c, d, e]) = s1_board(false);
    let r = srun(h, &cx(P1, &[e, d, c, b, a]), &tap_i(TapAction::Tap)).ok();
    assert_eq!(r.batches(), vec![vec![tap(a), tap(c)]]);
    assert!(r.after.tapped(a) && r.after.tapped(c) && r.after.tapped(b));
    assert!(!r.after.tapped(d));
    assert!(r.calls().is_empty());
}

/// S1 (REQ-DSL-010, REQ-EVENT-001, CR 701.26b): untap over the same set: Untap(B) only (a
/// tapped phased-out D is not untapped).
#[test]
fn s1_untap_only_tapped_req_dsl_010_req_event_001_cr_701_26b() {
    let (h, [a, b, c, d, e]) = s1_board(true);
    let r = srun(h, &cx(P1, &[e, d, c, b, a]), &tap_i(TapAction::Untap)).ok();
    assert_eq!(r.batches(), vec![vec![untap(b)]]);
    assert!(!r.after.tapped(b));
    assert!(r.after.tapped(d));
}

/// S1 (REQ-DSL-010, CR 701.26a, CR 701.26b): nothing eligible: no batch at all.
#[test]
fn s1_nothing_eligible_no_batch_req_dsl_010_cr_701_26a_cr_701_26b() {
    let (h, [a, b, _c, d, e]) = s1_board(true);
    let r = srun(h.clone(), &cx(P1, &[b, d, e]), &tap_i(TapAction::Tap)).ok();
    r.assert_nothing_done();
    let r = srun(h.clone(), &cx(P1, &[a, e]), &tap_i(TapAction::Untap)).ok();
    r.assert_nothing_done();
    let r = srun(h, &cx(P1, &[]), &tap_i(TapAction::Tap)).ok();
    r.assert_nothing_done();
}

// ---------------------------------------------------------------------------------------------
// S2 / S3 TRANSFORM and CONVERT
// ---------------------------------------------------------------------------------------------

/// A host with a face-up DFC creature A that may flip.
fn dfc_host() -> (SHost, ObjectId) {
    let mut h = SHost::new();
    let a = h.creature(P1);
    h.dfc.insert(a, false);
    (h, a)
}

fn both() -> [(Instruction, bool); 2] {
    [(transform(), false), (convert(), true)]
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 701.27a, CR 701.28a, CR 701.27c): a face-up DFC on the
/// battlefield flips; `convert` is false for TRANSFORM, true for CONVERT; no GameEvent.
#[test]
fn s2_dfc_flips_without_event_req_dsl_010_req_obj_002_cr_701_27a_cr_701_28a() {
    for (i, conv) in both() {
        let (h, a) = dfc_host();
        let r = srun(h, &cx(P1, &[a]), &i).ok();
        assert_eq!(r.calls(), vec![Call::Flip(a, conv)]);
        assert!(r.batches().is_empty(), "no GameEvent for {i:?}");
        assert!(r.after.back_up.contains(&a));
    }
}

/// Runs both instructions over the object `setup` returns and checks no flip happened.
fn assert_no_flip(what: &str, setup: impl Fn(&mut SHost) -> ObjectId) {
    for (i, _) in both() {
        let (mut h, _) = dfc_host();
        let o = setup(&mut h);
        let r = srun(h, &cx(P1, &[o]), &i).ok();
        assert!(
            r.calls().is_empty(),
            "{what}: no flip for {i:?}, got {:?}",
            r.calls()
        );
        assert!(r.batches().is_empty(), "{what}: no event");
    }
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 701.27d, CR 701.28d): a non-DFC permanent: nothing.
#[test]
fn s2_skips_non_dfc_req_dsl_010_req_obj_002_cr_701_27d_cr_701_28d() {
    assert_no_flip("non-DFC", |h| h.creature(P1));
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 713.1c): a meld card (the host answers `double_faced`
/// None): the instruction is ignored.
#[test]
fn s2_skips_meld_card_req_dsl_010_req_obj_002_cr_713_1c() {
    assert_no_flip("meld card", |h| {
        let m = h.perm(P1, Card::Creature(4, 4));
        h.dfc.remove(&m);
        m
    });
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 712.12a): a face-down DFC can't transform or convert.
#[test]
fn s2_skips_face_down_dfc_req_dsl_010_req_obj_002_cr_712_12a() {
    assert_no_flip("face-down DFC", |h| {
        let o = h.creature(P1);
        h.dfc.insert(o, false);
        h.face_down(o);
        assert!(h.is_face_down(o));
        o
    });
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 701.27e, CR 701.28e): the other face is an instant or
/// sorcery face: nothing happens.
#[test]
fn s2_skips_instant_or_sorcery_face_req_dsl_010_req_obj_002_cr_701_27e_cr_701_28e() {
    assert_no_flip("instant/sorcery face", |h| {
        let o = h.creature(P1);
        h.dfc.insert(o, true);
        o
    });
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 701.27g, CR 701.28f): blocked by the once rule.
#[test]
fn s2_skips_once_rule_blocked_req_dsl_010_req_obj_002_cr_701_27g_cr_701_28f() {
    assert_no_flip("once rule", |h| {
        let o = h.creature(P1);
        h.dfc.insert(o, false);
        h.once_blocked.insert(o);
        o
    });
}

/// S2 (REQ-DSL-010, CR 702.26b): a phased-out DFC is treated as though it does not exist.
#[test]
fn s2_skips_phased_out_req_dsl_010_cr_702_26b() {
    assert_no_flip("phased out", |h| {
        let o = h.creature(P1);
        h.dfc.insert(o, false);
        h.phased.insert(o);
        o
    });
}

/// S2 (REQ-DSL-010, CR 701.27a, CR 609.3): a gone object (binding to its old id) and a DFC
/// card in a graveyard are not permanents and can't transform.
#[test]
fn s2_skips_gone_and_graveyard_req_dsl_010_cr_701_27a_cr_609_3() {
    assert_no_flip("gone", |h| {
        let o = h.creature(P1);
        h.dfc.insert(o, false);
        let new = h.kill(o, ZoneKind::Graveyard);
        h.dfc.insert(new, false);
        o
    });
    assert_no_flip("graveyard", |h| {
        let o = h.card_in(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
        h.dfc.insert(o, false);
        o
    });
}

/// S2 (REQ-DSL-010, REQ-OBJ-002, CR 701.27d, CR 701.27g, CR 609.3): a mixed selection: the
/// eligible objects flip in ascending order; a once-rule flag on one object does not affect
/// another.
#[test]
fn s2_mixed_selection_flag_is_per_object_req_dsl_010_req_obj_002_cr_701_27g() {
    for (i, conv) in both() {
        let (mut h, a) = dfc_host();
        let non = h.creature(P1);
        let blocked = h.creature(P1);
        h.dfc.insert(blocked, false);
        h.once_blocked.insert(blocked);
        let d = h.creature(P1);
        h.dfc.insert(d, false);
        let r = srun(h, &cx(P1, &[d, blocked, non, a]), &i).ok();
        assert_eq!(r.calls(), vec![Call::Flip(a, conv), Call::Flip(d, conv)]);
        assert!(r.batches().is_empty());
    }
}

/// The S3 board: DFC A with the source-sensitive once rule, and a spell S on the stack.
fn s3_board() -> (SHost, ObjectId, ObjectId) {
    let (mut h, a) = dfc_host();
    h.once_rule_by_source = true;
    let s = h.card_in(ZoneKind::Stack, P1, Card::Instant);
    (h, a, s)
}

/// One step of an S3 sequence: runs `i` with `ctx.source = source` on `h`; returns the host
/// after and the flips made.
fn s3_step(h: SHost, source: ObjectId, a: ObjectId, i: &Instruction) -> (SHost, Vec<Call>) {
    let r = srun(h, &cx_src(P1, source, &[a]), i).ok();
    assert!(r.batches().is_empty());
    let calls = r.calls();
    (r.after, calls)
}

/// S3 (REQ-OBJ-002, REQ-DSL-010, CR 701.27g): ability transform, then spell transform: the
/// spell is not blocked; a second ability transform is ignored.
#[test]
fn s3_ability_then_spell_transform_req_obj_002_req_dsl_010_cr_701_27g() {
    let (h, a, s) = s3_board();
    let (h, c1) = s3_step(h, a, a, &transform());
    assert_eq!(c1, vec![Call::Flip(a, false)]);
    let (h, c2) = s3_step(h, s, a, &transform());
    assert_eq!(c2, vec![Call::Flip(a, false)], "a spell is not blocked");
    let (_, c3) = s3_step(h, a, a, &transform());
    assert!(c3.is_empty(), "the permanent's own ability is ignored");
}

/// S3 (REQ-OBJ-002, REQ-DSL-010, CR 701.27g): spell transform, then ability transform: the
/// engine applies the host's answer for `ctx.source` (blocked), then a spell flips again.
#[test]
fn s3_spell_then_ability_transform_req_obj_002_req_dsl_010_cr_701_27g() {
    let (h, a, s) = s3_board();
    let (h, c1) = s3_step(h, s, a, &transform());
    assert_eq!(c1, vec![Call::Flip(a, false)]);
    let (h, c2) = s3_step(h, a, a, &transform());
    assert!(
        c2.is_empty(),
        "the ability of the flipped permanent is ignored"
    );
    let (_, c3) = s3_step(h, s, a, &transform());
    assert_eq!(c3, vec![Call::Flip(a, false)]);
}

/// S3 (REQ-OBJ-002, REQ-DSL-010, CR 701.27g, CR 701.28f): TRANSFORM then CONVERT by the same
/// ability source: the convert is ignored; another source still converts.
#[test]
fn s3_transform_then_convert_req_obj_002_req_dsl_010_cr_701_27g_cr_701_28f() {
    let (h, a, s) = s3_board();
    let (h, c1) = s3_step(h, a, a, &transform());
    assert_eq!(c1, vec![Call::Flip(a, false)]);
    let (h, c2) = s3_step(h, a, a, &convert());
    assert!(c2.is_empty());
    let (_, c3) = s3_step(h, s, a, &convert());
    assert_eq!(c3, vec![Call::Flip(a, true)]);
}

/// S3 (REQ-OBJ-002, REQ-DSL-010, CR 701.28f, CR 701.27g): CONVERT then TRANSFORM by the same
/// ability source: the transform is ignored; another source still transforms.
#[test]
fn s3_convert_then_transform_req_obj_002_req_dsl_010_cr_701_28f_cr_701_27g() {
    let (h, a, s) = s3_board();
    let (h, c1) = s3_step(h, a, a, &convert());
    assert_eq!(c1, vec![Call::Flip(a, true)]);
    let (h, c2) = s3_step(h, a, a, &transform());
    assert!(c2.is_empty());
    let (_, c3) = s3_step(h, s, a, &transform());
    assert_eq!(c3, vec![Call::Flip(a, false)]);
}

// ---------------------------------------------------------------------------------------------
// S4 / S5 TURN_FACE_DOWN / TURN_FACE_UP
// ---------------------------------------------------------------------------------------------

/// {face-up A, B that can't be turned face down, face-down C, phased-out D, graveyard E}.
fn s4_board() -> (SHost, [ObjectId; 5]) {
    let mut h = SHost::new();
    let a = h.creature(P1);
    let b = h.creature(P1);
    h.no_face_down.insert(b);
    let c = h.creature(P1);
    h.face_down(c);
    let d = h.creature(P1);
    h.phased.insert(d);
    let e = h.card_in(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
    (h, [a, b, c, d, e])
}

/// S4 (REQ-DSL-010, REQ-OBJ-003, REQ-EVENT-001, CR 708.2a, CR 708.2b, CR 712.13): one batch
/// TurnFaceDown(A); then the DEFAULT profile.
#[test]
fn s4_turn_face_down_default_profile_req_dsl_010_req_obj_003_cr_708_2a_cr_708_2b_cr_712_13() {
    let (h, [a, b, c, d, e]) = s4_board();
    let r = srun(h, &cx(P1, &[e, d, c, b, a]), &face_down_i(None)).ok();
    assert_eq!(
        r.batches(),
        vec![vec![GameEvent::TurnFaceDown { object: a }]]
    );
    assert_eq!(r.calls(), vec![Call::Profile(a, "DEFAULT".to_string())]);
    assert!(r.after.is_face_down(a));
    assert!(!r.after.is_face_down(b));
    assert_eq!(
        r.batch_positions(),
        vec![0],
        "the profile is set after the event"
    );
}

/// S4 (REQ-DSL-010, REQ-OBJ-003, CR 708.2a): a given profile is passed unchanged.
#[test]
fn s4_turn_face_down_given_profile_req_dsl_010_req_obj_003_cr_708_2a() {
    let (h, [a, b, c, d, e]) = s4_board();
    let r = srun(
        h,
        &cx(P1, &[a, b, c, d, e]),
        &face_down_i(Some("test.profile_ward")),
    )
    .ok();
    assert_eq!(
        r.batches(),
        vec![vec![GameEvent::TurnFaceDown { object: a }]]
    );
    assert_eq!(
        r.calls(),
        vec![Call::Profile(a, "test.profile_ward".to_string())]
    );
}

/// S4 (REQ-DSL-010, REQ-EVENT-001, CR 708.2a): a replacement stops the TurnFaceDown event:
/// A stays face up and no profile is set.
#[test]
fn s4_replaced_turn_face_down_sets_no_profile_req_dsl_010_req_event_001_cr_708_2a() {
    let (mut h, [a, ..]) = s4_board();
    h.h.register(fx(1, m(BusEventKind::TurnFaceDown), Action::Skip));
    let r = srun(h, &cx(P1, &[a]), &face_down_i(None)).ok();
    assert_eq!(
        r.batches(),
        vec![vec![GameEvent::TurnFaceDown { object: a }]]
    );
    assert!(!r.after.is_face_down(a));
    assert!(r.calls().is_empty(), "no profile: {:?}", r.calls());
}

/// S5 (REQ-DSL-010, REQ-OBJ-003, REQ-EVENT-001, CR 708.8, CR 701.40g, CR 701.58g): one batch
/// TurnFaceUp(A); the face-down instant/sorcery card stays face down with no event; the
/// profile argument changes nothing.
#[test]
fn s5_turn_face_up_req_dsl_010_req_obj_003_cr_708_8_cr_701_40g_cr_701_58g() {
    let mut h = SHost::new();
    let a = h.creature(P1);
    h.face_down(a);
    let b = h.creature(P1);
    let c = h.creature(P1);
    h.face_down(c);
    h.fd_instant.insert(c);
    let d = h.creature(P1);
    h.face_down(d);
    h.phased.insert(d);
    let c_ = cx(P1, &[d, c, b, a]);
    let r = srun(h.clone(), &c_, &face_up_i(None)).ok();
    assert_eq!(r.batches(), vec![vec![GameEvent::TurnFaceUp { object: a }]]);
    assert!(!r.after.is_face_down(a));
    assert!(r.after.is_face_down(c), "CR 701.40g: it stays face down");
    assert!(r.after.is_face_down(d));
    assert!(!r.calls().iter().any(|c| matches!(c, Call::Profile(..))));
    let r2 = srun(h, &c_, &face_up_i(Some("test.profile_other"))).ok();
    assert_eq!(r2.batches(), r.batches());
    assert_eq!(r2.calls(), r.calls());
}

// ---------------------------------------------------------------------------------------------
// S6 PHASE_OUT
// ---------------------------------------------------------------------------------------------

/// S6 (REQ-DSL-010, REQ-ZONE-001, CR 702.26g, CR 702.26d, CR 702.26j): indirect attachments
/// first (ascending), then direct objects (ascending); no bus event.
#[test]
fn s6_phase_out_indirect_first_then_direct_req_dsl_010_req_zone_001_cr_702_26g_cr_702_26d() {
    let mut h = SHost::new();
    let w = h.creature(P1);
    let xx = h.creature(P1);
    let y = h.perm(P1, Card::Artifact);
    let z = h.perm(P1, Card::Artifact);
    h.attach(y, xx);
    h.attach(z, xx);
    let r = srun(h, &cx(P1, &[xx, w]), &phase_out()).ok();
    assert_eq!(
        r.calls(),
        vec![
            Call::PhaseOut(y, true),
            Call::PhaseOut(z, true),
            Call::PhaseOut(w, false),
            Call::PhaseOut(xx, false),
        ]
    );
    assert!(r.batches().is_empty(), "CR 702.26d, 702.26j: no event");
}

/// S6 (REQ-DSL-010, CR 702.26g): an Aura attached to an attached Aura is also indirect.
#[test]
fn s6_phase_out_nested_attachments_indirect_req_dsl_010_cr_702_26g() {
    let mut h = SHost::new();
    let xx = h.creature(P1);
    let y = h.perm(P1, Card::Artifact);
    let v = h.perm(P1, Card::Artifact);
    h.attach(y, xx);
    h.attach(v, y);
    let r = srun(h, &cx(P1, &[xx]), &phase_out()).ok();
    assert_eq!(
        r.calls(),
        vec![
            Call::PhaseOut(y, true),
            Call::PhaseOut(v, true),
            Call::PhaseOut(xx, false),
        ]
    );
    assert!(r.batches().is_empty());
}

/// S6 (REQ-DSL-010, CR 702.26h): an object that would phase out directly and indirectly
/// phases out only indirectly.
#[test]
fn s6_phase_out_direct_and_indirect_is_indirect_req_dsl_010_cr_702_26h() {
    let mut h = SHost::new();
    let xx = h.creature(P1);
    let y = h.perm(P1, Card::Artifact);
    h.attach(y, xx);
    let r = srun(h, &cx(P1, &[y, xx]), &phase_out()).ok();
    assert_eq!(
        r.calls(),
        vec![Call::PhaseOut(y, true), Call::PhaseOut(xx, false)]
    );
    assert!(!r.calls().contains(&Call::PhaseOut(y, false)));
}

/// S6 (REQ-DSL-010, CR 702.26b, CR 609.3): an attachment already phased out is not phased out
/// again; a phased-out or gone selected object is skipped.
#[test]
fn s6_phase_out_skips_phased_and_gone_req_dsl_010_cr_702_26b_cr_609_3() {
    let mut h = SHost::new();
    let xx = h.creature(P1);
    let y = h.perm(P1, Card::Artifact);
    let z = h.perm(P1, Card::Artifact);
    h.attach(y, xx);
    h.attach(z, xx);
    h.phased.insert(z);
    let ph = h.creature(P1);
    h.phased.insert(ph);
    let gone = h.creature(P1);
    h.kill(gone, ZoneKind::Graveyard);
    let r = srun(h, &cx(P1, &[gone, ph, xx]), &phase_out()).ok();
    assert_eq!(
        r.calls(),
        vec![Call::PhaseOut(y, true), Call::PhaseOut(xx, false)]
    );
    assert!(r.batches().is_empty());
}

// ---------------------------------------------------------------------------------------------
// S7 ATTACH
// ---------------------------------------------------------------------------------------------

/// S7 (REQ-DSL-010, REQ-EVENT-001, CR 701.3a, CR 701.3b, CR 701.3d): one batch of Attach
/// events for the legal, moving attachments, ascending; illegal, already attached,
/// off-battlefield and phased-out ones are skipped.
#[test]
fn s7_attach_legal_moving_attachments_req_dsl_010_req_event_001_cr_701_3a_cr_701_3b_cr_701_3d() {
    let mut h = SHost::new();
    let t = h.creature(P1);
    let t0 = h.creature(P1);
    let e1 = h.perm(P1, Card::Artifact);
    let e2 = h.perm(P1, Card::Artifact);
    let e3 = h.perm(P1, Card::Artifact);
    h.attach(e3, t0);
    let e4 = h.perm(P1, Card::Artifact);
    h.attach(e4, t);
    let e5 = h.perm(P1, Card::Artifact);
    let e6 = h.perm(P1, Card::Artifact);
    h.phased.insert(e6);
    let e7 = h.card_in(ZoneKind::Graveyard, P1, Card::Artifact);
    for e in [e1, e2, e3, e4, e6, e7] {
        h.attachable.insert((e, t));
    }
    let c = bind(cx(P1, &[e7, e6, e5, e4, e3, e2, e1]), "t", ro(&[t]));
    let i = Instruction::Attach {
        objects: x(),
        to: sel("t"),
    };
    let r = srun(h, &c, &i).ok();
    let at = |e| GameEvent::Attach {
        attachment: e,
        target: AttachTarget::Permanent(t),
    };
    assert_eq!(r.batches(), vec![vec![at(e1), at(e2), at(e3)]]);
    for e in [e1, e2, e3, e4] {
        assert_eq!(
            r.after.h.permanents.attached_to(e),
            Some(AttachTarget::Permanent(t))
        );
    }
    assert_eq!(r.after.h.permanents.attached_to(e5), None);
}

/// S7 (REQ-DSL-010, CR 701.3b): `to` selecting no object or two objects: no event at all.
#[test]
fn s7_attach_to_none_or_two_does_nothing_req_dsl_010_cr_701_3b() {
    let mut h = SHost::new();
    let t = h.creature(P1);
    let t2 = h.creature(P1);
    let e1 = h.perm(P1, Card::Artifact);
    h.attachable.insert((e1, t));
    h.attachable.insert((e1, t2));
    let i = Instruction::Attach {
        objects: x(),
        to: sel("t"),
    };
    for targets in [vec![], vec![t, t2]] {
        let c = bind(cx(P1, &[e1]), "t", ro(&targets));
        let r = srun(h.clone(), &c, &i).ok();
        r.assert_nothing_done();
    }
}

// ---------------------------------------------------------------------------------------------
// S8 / S9 GAIN_CONTROL / EXCHANGE_CONTROL
// ---------------------------------------------------------------------------------------------

/// S8 (REQ-DSL-010, REQ-ZONE-001, CR 613.1b, CR 611.2c, CR 302.6): one change_control call
/// for the selected permanents, ascending, those `ctx.controller` already controls included
/// (CR 611.2a, CR 613.7b: this effect has its own duration and timestamp).
#[test]
fn s8_gain_control_one_call_req_dsl_010_req_zone_001_cr_613_1b_cr_611_2c() {
    let mut h = SHost::new();
    let src = h.creature(P1);
    let a = h.creature(P2);
    let b = h.creature(P1);
    let c = h.creature(P2);
    let d = h.creature(P2);
    h.phased.insert(d);
    let e = h.creature(P2);
    h.kill(e, ZoneKind::Graveyard);
    let dur = DurationAST::UntilEndOfTurn;
    let i = Instruction::GainControl {
        objects: x(),
        duration: dur.clone(),
        player: None,
    };
    let r = srun(h.clone(), &cx_src(P1, src, &[e, d, c, b, a]), &i).ok();
    assert_eq!(
        r.calls(),
        vec![Call::Control(
            vec![(a, P1), (b, P1), (c, P1)],
            dur.clone(),
            Some(src)
        )]
    );
    // Everything already theirs: the effect still applies.
    let r = srun(h, &cx_src(P1, src, &[b, src]), &i).ok();
    assert_eq!(
        r.calls(),
        vec![Call::Control(vec![(src, P1), (b, P1)], dur, Some(src))]
    );
}

/// S8 (REQ-DSL-010, CR 613.1b): `player: Some(..)`: the first named player gains control.
#[test]
fn s8_gain_control_named_player_req_dsl_010_cr_613_1b() {
    let mut h = SHost::new();
    let src = h.creature(P1);
    let a = h.creature(P1);
    let b = h.creature(P1);
    let dur = DurationAST::Permanent;
    let i = Instruction::GainControl {
        objects: x(),
        duration: dur.clone(),
        player: Some(psel("p")),
    };
    let c = bind(cx_src(P1, src, &[b, a]), "p", rp(&[P2, P1]));
    let r = srun(h, &c, &i).ok();
    assert_eq!(
        r.calls(),
        vec![Call::Control(vec![(a, P2), (b, P2)], dur, Some(src))]
    );
}

/// S8 (REQ-DSL-010, CR 611.2a): a duration that has already ended: no call.
#[test]
fn s8_gain_control_ended_duration_no_call_req_dsl_010_cr_611_2a() {
    let mut h = SHost::new();
    let src = h.creature(P1);
    let a = h.creature(P2);
    h.duration_ended = true;
    let i = Instruction::GainControl {
        objects: x(),
        duration: DurationAST::UntilYourNextTurn,
        player: None,
    };
    let r = srun(h, &cx_src(P1, src, &[a]), &i).ok();
    assert!(r.calls().is_empty());
    assert!(r.batches().is_empty());
}

fn exchange() -> Instruction {
    Instruction::ExchangeControl {
        first: sel("f"),
        second: sel("s"),
    }
}

fn ex_ctx(src: ObjectId, first: &[ObjectId], second: &[ObjectId]) -> EvalContext {
    let mut c = bind(bind(ctx(P1), "f", ro(first)), "s", ro(second));
    c.source = Some(src);
    c
}

/// S9 (REQ-DSL-010, CR 701.12b, CR 613.1b): A (P1) and B (P2): one call exchanging them for
/// the rest of the game.
#[test]
fn s9_exchange_control_req_dsl_010_cr_701_12b_cr_613_1b() {
    let mut h = SHost::new();
    let src = h.creature(P1);
    let a = h.creature(P1);
    let b = h.creature(P2);
    let r = srun(h, &ex_ctx(src, &[a], &[b]), &exchange()).ok();
    assert_eq!(
        r.calls(),
        vec![Call::Control(
            vec![(a, P2), (b, P1)],
            DurationAST::Permanent,
            Some(src)
        )]
    );
}

/// S9 (REQ-DSL-010, CR 701.12a, CR 701.12b): same controller, zero or two on a side, a side
/// off the battlefield or phased out: no call at all.
#[test]
fn s9_exchange_incomplete_does_nothing_req_dsl_010_cr_701_12a_cr_701_12b() {
    let mut h = SHost::new();
    let src = h.creature(P1);
    let a = h.creature(P1);
    let a2 = h.creature(P1);
    let b = h.creature(P2);
    let ph = h.creature(P2);
    h.phased.insert(ph);
    let gy = h.card_in(ZoneKind::Graveyard, P2, Card::Creature(2, 2));
    let gone = h.creature(P2);
    h.kill(gone, ZoneKind::Exile);
    let cases: Vec<(&str, Vec<ObjectId>, Vec<ObjectId>)> = vec![
        ("same controller", vec![a], vec![a2]),
        ("first empty", vec![], vec![b]),
        ("second empty", vec![a], vec![]),
        ("first two", vec![a, a2], vec![b]),
        ("phased out", vec![a], vec![ph]),
        ("graveyard", vec![a], vec![gy]),
        ("gone", vec![gone], vec![a]),
    ];
    for (what, f, s) in cases {
        let r = srun(h.clone(), &ex_ctx(src, &f, &s), &exchange()).ok();
        assert!(r.calls().is_empty(), "{what}: {:?}", r.calls());
        assert!(r.batches().is_empty(), "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// S10 GOAD
// ---------------------------------------------------------------------------------------------

/// S10 (REQ-DSL-010, REQ-ZONE-001, CR 701.15a, CR 701.15c, CR 701.15d): goad A and C (goaded
/// by another player) only; B (already goaded by this player), a non-creature and a
/// phased-out creature get no call.
#[test]
fn s10_goad_req_dsl_010_req_zone_001_cr_701_15a_cr_701_15c_cr_701_15d() {
    let mut h = SHost::wrap(Host::three(P1));
    let a = h.creature(P2);
    let b = h.creature(P2);
    h.set_goaded(b, P1);
    let c = h.creature(P3);
    h.set_goaded(c, P3);
    let d = h.perm(P2, Card::Artifact);
    let e = h.creature(P2);
    h.phased.insert(e);
    let r = srun(
        h,
        &cx(P1, &[e, d, c, b, a]),
        &Instruction::Goad {
            objects: x(),
            ends: false,
        },
    )
    .ok();
    assert_eq!(r.calls(), vec![Call::Goad(a, P1), Call::Goad(c, P1)]);
    let by: Vec<PlayerId> = r.after.goaded_by(c).into_iter().collect();
    assert_eq!(
        by,
        vec![P1, P3],
        "CR 701.15c: still goaded by the other player"
    );
    assert!(r.batches().is_empty());
}

// ---------------------------------------------------------------------------------------------
// S11 MELD
// ---------------------------------------------------------------------------------------------

/// S11 (REQ-DSL-010, REQ-OBJ-002, CR 701.42a): `meld(a, b)` once, then `Melded` with the
/// returned id; no bus event.
#[test]
fn s11_meld_req_dsl_010_req_obj_002_cr_701_42a() {
    let mut h = SHost::new();
    let a = h.perm(P1, Card::Creature(3, 3));
    let b = h.perm(P1, Card::Creature(3, 3));
    h.meldable.insert((a, b));
    let r = srun(h, &cx(P1, &[a, b]), &Instruction::Meld { objects: x() }).ok();
    let fresh = ObjectId::new(FRESH_BASE);
    assert_eq!(
        r.calls(),
        vec![
            Call::Meld(a, b, fresh),
            Call::Action(KeywordAction::Melded { object: fresh })
        ]
    );
    assert!(r.batches().is_empty());
}

/// S11 (REQ-DSL-010, CR 701.42b, CR 701.42c): objects that can't be melded, or one or three
/// objects: no meld, no action, nothing moves.
#[test]
fn s11_meld_impossible_does_nothing_req_dsl_010_cr_701_42b_cr_701_42c() {
    let mut h = SHost::new();
    let a = h.perm(P1, Card::Creature(3, 3));
    let b = h.perm(P1, Card::Creature(3, 3));
    let c = h.perm(P1, Card::Creature(3, 3));
    h.meldable.insert((a, b));
    let i = Instruction::Meld { objects: x() };
    for sel_ in [vec![a, c], vec![a], vec![a, b, c]] {
        let r = srun(h.clone(), &cx(P1, &sel_), &i).ok();
        r.assert_nothing_done();
    }
}
