// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for venturing into the dungeon (`fineprint_core::designations::venture`;
//! REQ-SUB-003, REQ-CORE-006), written from the #62 FP-060 brief only: branches (a) enter,
//! (b) move and (c) complete-and-re-enter, with and without questions, the quality filter,
//! untrusted layouts (R12) and invalid answers. Dungeon and room ids are synthetic (R5).

mod spec_designations_support;

use spec_designations_support::*;

const BAD: &str = "test.dungeon_bad";

fn s(x: &str) -> String {
    x.to_owned()
}

fn entered(p: PlayerId, d: &str, r: &str) -> Call {
    Call::Record(DesignationChange::DungeonEntered {
        player: p,
        dungeon: s(d),
        room: s(r),
    })
}

fn venture_rec(p: PlayerId) -> Call {
    Call::Record(DesignationChange::Venture { player: p })
}

fn completed(p: PlayerId, d: &str) -> Call {
    Call::Record(DesignationChange::DungeonCompleted {
        player: p,
        dungeon: s(d),
    })
}

/// The request asks `chooser` to pick one of `cands` (ascending).
fn assert_string_request(req: &PendingChoiceRequest, chooser: PlayerId, cands: &[&str]) {
    assert_eq!(req.chooser, chooser);
    assert_eq!(
        string_candidates(req),
        cands.iter().map(|c| s(c)).collect::<Vec<_>>()
    );
    assert_eq!((req.min, req.max), (1, 1));
}

/// A host where P1 owns only `BAD` outside the game, laid out as `layout`.
fn bad_host(layout: Vec<(String, Vec<String>)>) -> DHost {
    let mut h = DHost::default().with_outside(P1, &[BAD]);
    h.layouts.insert(s(BAD), layout);
    h
}

/// The run failed with an `Interrupt::Error` and the game state is unchanged; the only log
/// entry allowed is the `Venture` record the brief says comes first (docs/DECISIONS.md
/// "#62 FP-060 tester - Nothing changed on a venture error").
fn assert_error_nothing_changed(r: &Run<()>, p: PlayerId) {
    assert!(r.out.is_err(), "expected an error, got {:?}", r.out);
    assert_eq!(r.after.world(), r.before.world(), "the host state changed");
    for c in r.calls() {
        assert_eq!(c, venture_rec(p), "unexpected change on error");
    }
}

// ----- (a) no dungeon in the command zone -----------------------------------------------------

// REQ-SUB-003, CR 701.49a, CR 309.2a, CR 309.4a: several dungeons outside: the venturing
// player chooses (ascending candidates); the marker goes on the topmost room. Both answers.
#[test]
fn req_sub_003_venture_enter_asks_among_several_both_answers() {
    for pick in [DUNGEON_A, UNDERCITY_LIKE] {
        let r = venture_run(DHost::default(), P1, None, &[text(pick)]);
        r.value();
        assert_eq!(r.requests.len(), 1);
        assert_string_request(&r.requests[0], P1, &[DUNGEON_A, UNDERCITY_LIKE]);
        assert_eq!(
            r.calls(),
            vec![
                venture_rec(P1),
                Call::PutDungeon(P1, s(pick), s("room_1")),
                entered(P1, pick, "room_1"),
            ]
        );
        assert_eq!(r.after.progress.get(&P1), Some(&(s(pick), s("room_1"))));
        assert_eq!(r.queries(), vec![(P1, None)]);
    }
}

// REQ-SUB-003, CR 701.49a: exactly one dungeon outside: no question.
#[test]
fn req_sub_003_venture_enter_single_candidate_no_ask() {
    let h = DHost::default().with_outside(P2, &[UNDERCITY_LIKE]);
    let r = venture_run(h, P2, None, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P2),
            Call::PutDungeon(P2, s(UNDERCITY_LIKE), s("room_1")),
            entered(P2, UNDERCITY_LIKE, "room_1"),
        ]
    );
}

// REQ-SUB-003, CR 701.49a: no dungeon outside: nothing more happens, no error.
#[test]
fn req_sub_003_venture_enter_none_available() {
    let h = DHost::default().with_outside(P1, &[]);
    let r = venture_run(h, P1, None, &[]);
    r.value();
    assert_eq!(r.calls(), vec![venture_rec(P1)]);
    assert_eq!(r.after.world(), r.before.world());
}

// REQ-SUB-003, CR 701.49d: venture into [quality] only offers dungeons with that quality (the
// filter string reaches the host); one match: no question.
#[test]
fn req_sub_003_venture_quality_filter() {
    let r = venture_run(DHost::default(), P1, Some("Undercity"), &[]);
    r.value();
    assert_eq!(r.queries(), vec![(P1, Some(s("Undercity")))]);
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::PutDungeon(P1, s(UNDERCITY_LIKE), s("room_1")),
            entered(P1, UNDERCITY_LIKE, "room_1"),
        ]
    );
}

// REQ-SUB-003, CR 701.49d: no dungeon with the quality: nothing more happens, no error.
#[test]
fn req_sub_003_venture_quality_none_matching() {
    let h = DHost::default().with_outside(P1, &[DUNGEON_A]);
    let r = venture_run(h, P1, Some("Undercity"), &[]);
    r.value();
    assert_eq!(r.calls(), vec![venture_rec(P1)]);
}

// REQ-SUB-003, CR 701.49d: a dungeon already in the command zone is ventured through normally
// whatever the quality (701.49b-c): the quality does not stop the move.
#[test]
fn req_sub_003_venture_quality_with_dungeon_in_command_zone_moves_normally() {
    let h = DHost::default().at(P1, DUNGEON_A, "room_2");
    let r = venture_run(h, P1, Some("Undercity"), &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::MoveMarker(P1, s("room_4")),
            entered(P1, DUNGEON_A, "room_4"),
        ]
    );
}

// ----- (b) marker not on the bottommost room --------------------------------------------------

// REQ-SUB-003, CR 701.49b, CR 309.5a: several arrows: the player chooses one (ascending room
// ids); both answers move the marker one room.
#[test]
fn req_sub_003_venture_fork_both_answers() {
    for pick in ["room_2", "room_3"] {
        let h = DHost::default().at(P1, DUNGEON_A, "room_1");
        let r = venture_run(h, P1, None, &[text(pick)]);
        r.value();
        assert_string_request(&r.requests[0], P1, &["room_2", "room_3"]);
        assert_eq!(
            r.calls(),
            vec![
                venture_rec(P1),
                Call::MoveMarker(P1, s(pick)),
                entered(P1, DUNGEON_A, pick),
            ]
        );
        assert_eq!(r.after.progress.get(&P1), Some(&(s(DUNGEON_A), s(pick))));
    }
}

// REQ-SUB-003, CR 701.49b: a single arrow: no question.
#[test]
fn req_sub_003_venture_single_exit_no_ask() {
    let h = DHost::default().at(P2, DUNGEON_A, "room_3");
    let r = venture_run(h, P2, None, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P2),
            Call::MoveMarker(P2, s("room_4")),
            entered(P2, DUNGEON_A, "room_4"),
        ]
    );
}

// ----- (c) marker on the bottommost room ------------------------------------------------------

// REQ-SUB-003, CR 701.49c, CR 309.5b, CR 309.7: on the bottommost room the dungeon is removed
// (completed), then the player chooses again and may choose the same dungeon.
#[test]
fn req_sub_003_venture_complete_then_rechoose_same_dungeon_with_ask() {
    let h = DHost::default().at(P1, DUNGEON_A, "room_4");
    let r = venture_run(h, P1, None, &[text(DUNGEON_A)]);
    r.value();
    assert_string_request(&r.requests[0], P1, &[DUNGEON_A, UNDERCITY_LIKE]);
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::RemoveDungeon(P1),
            completed(P1, DUNGEON_A),
            Call::PutDungeon(P1, s(DUNGEON_A), s("room_1")),
            entered(P1, DUNGEON_A, "room_1"),
        ]
    );
}

// REQ-SUB-003, CR 701.49c: completing with one dungeon left to choose: no question.
#[test]
fn req_sub_003_venture_complete_then_reenter_without_ask() {
    let h = DHost::default()
        .with_outside(P1, &[])
        .at(P1, DUNGEON_A, "room_4");
    let r = venture_run(h, P1, None, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::RemoveDungeon(P1),
            completed(P1, DUNGEON_A),
            Call::PutDungeon(P1, s(DUNGEON_A), s("room_1")),
            entered(P1, DUNGEON_A, "room_1"),
        ]
    );
}

// REQ-SUB-003, CR 701.49c, CR 701.49d: completion re-chooses with the SAME quality filter.
#[test]
fn req_sub_003_venture_complete_keeps_quality() {
    let h = DHost::default().at(P1, UNDERCITY_LIKE, "room_2");
    let r = venture_run(h, P1, Some("Undercity"), &[]);
    r.value();
    assert!(
        r.queries()
            .iter()
            .all(|(p, q)| *p == P1 && q.as_deref() == Some("Undercity")),
        "queries {:?}",
        r.queries()
    );
    assert!(!r.queries().is_empty());
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::RemoveDungeon(P1),
            completed(P1, UNDERCITY_LIKE),
            Call::PutDungeon(P1, s(UNDERCITY_LIKE), s("room_1")),
            entered(P1, UNDERCITY_LIKE, "room_1"),
        ]
    );
}

// REQ-SUB-003, CR 701.49c: completing with nothing left outside: the dungeon is completed and
// nothing more happens (the host returns it outside in this model, so restrict the outside
// list by a quality nothing has).
#[test]
fn req_sub_003_venture_complete_then_nothing_to_choose() {
    let mut h = DHost::default()
        .with_outside(P1, &[])
        .at(P1, DUNGEON_A, "room_4");
    h.qualities
        .insert(s(DUNGEON_A), [s("test.quality_q")].into_iter().collect());
    // At the bottom of DUNGEON_A, venture into a quality nothing has: complete, then none.
    let r = venture_run(h, P1, Some("test.quality_none"), &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::RemoveDungeon(P1),
            completed(P1, DUNGEON_A)
        ]
    );
    assert_eq!(r.after.progress.get(&P1), None);
}

// ----- a whole walk --------------------------------------------------------------------------

// REQ-SUB-003, REQ-CORE-006, CR 701.49a-c, CR 309.4a, CR 309.5a-b, CR 309.7: one room per
// venture through a four-room layout with a fork, completion and re-entry; the exact log.
#[test]
fn req_sub_003_venture_walk_one_room_per_step() {
    let mut h = DHost::default().with_outside(P1, &[DUNGEON_A]);
    let steps: [&[Ans]; 4] = [&[], &[Ans::Text(s("room_3"))], &[], &[]];
    for answers in steps {
        let r = venture_run(h, P1, None, answers);
        r.value();
        h = r.after;
    }
    assert_eq!(
        h.log,
        vec![
            venture_rec(P1),
            Call::PutDungeon(P1, s(DUNGEON_A), s("room_1")),
            entered(P1, DUNGEON_A, "room_1"),
            venture_rec(P1),
            Call::MoveMarker(P1, s("room_3")),
            entered(P1, DUNGEON_A, "room_3"),
            venture_rec(P1),
            Call::MoveMarker(P1, s("room_4")),
            entered(P1, DUNGEON_A, "room_4"),
            venture_rec(P1),
            Call::RemoveDungeon(P1),
            completed(P1, DUNGEON_A),
            Call::PutDungeon(P1, s(DUNGEON_A), s("room_1")),
            entered(P1, DUNGEON_A, "room_1"),
        ]
    );
}

// REQ-SUB-003, REQ-CORE-006: the same walk run twice gives identical logs.
#[test]
fn req_sub_003_venture_walk_deterministic() {
    let walk = || {
        let mut h = DHost::default();
        let steps: [&[Ans]; 5] = [
            &[Ans::Text(s(DUNGEON_A))],
            &[Ans::Text(s("room_2"))],
            &[],
            &[Ans::Text(s(UNDERCITY_LIKE))],
            &[],
        ];
        for answers in steps {
            let r = venture_run(h, P2, None, answers);
            r.value();
            h = r.after;
        }
        h.log
    };
    assert_eq!(walk(), walk());
}

// ----- untrusted layouts (R12) ---------------------------------------------------------------

// REQ-SUB-003, R12, CR 309.4a: a layout with no rooms is an error; nothing changes.
#[test]
fn req_sub_003_venture_invalid_layout_empty() {
    let r = venture_run(bad_host(Vec::new()), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
}

// REQ-SUB-003, R12: two rooms without exits (no unique bottommost room) is an error, both on
// entering and on moving.
#[test]
fn req_sub_003_venture_invalid_layout_two_bottommost() {
    let layout = rooms(&[
        ("room_1", &["room_2", "room_3"]),
        ("room_2", &[]),
        ("room_3", &[]),
    ]);
    let r = venture_run(bad_host(layout.clone()), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
    let r = venture_run(bad_host(layout).at(P1, BAD, "room_1"), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
}

// REQ-SUB-003, R12: an exit naming a missing room is an error.
#[test]
fn req_sub_003_venture_invalid_layout_dangling_exit() {
    let layout = rooms(&[("room_1", &["room_9"]), ("room_2", &[])]);
    let r = venture_run(bad_host(layout.clone()), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
    let r = venture_run(bad_host(layout).at(P1, BAD, "room_1"), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
}

// REQ-SUB-003, R12: a cycle with no exit-less room has no bottommost room: an error.
#[test]
fn req_sub_003_venture_invalid_layout_cycle_without_bottom() {
    let layout = rooms(&[("room_1", &["room_2"]), ("room_2", &["room_1"])]);
    let r = venture_run(bad_host(layout.clone()), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
    let r = venture_run(bad_host(layout).at(P1, BAD, "room_2"), P1, None, &[]);
    assert_error_nothing_changed(&r, P1);
}

// REQ-SUB-003, R12, CR 701.49b: a cycle that still has a unique exit-less room is a valid
// layout: entering and stepping (including back along the cycle) work normally.
#[test]
fn req_sub_003_venture_cycle_with_unique_bottom_steps_normally() {
    let layout = rooms(&[
        ("room_1", &["room_2"]),
        ("room_2", &["room_1", "room_3"]),
        ("room_3", &[]),
    ]);
    let r = venture_run(bad_host(layout.clone()), P1, None, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::PutDungeon(P1, s(BAD), s("room_1")),
            entered(P1, BAD, "room_1"),
        ]
    );
    let r = venture_run(
        bad_host(layout).at(P1, BAD, "room_2"),
        P1,
        None,
        &[text("room_1")],
    );
    r.value();
    assert_string_request(&r.requests[0], P1, &["room_1", "room_3"]);
    assert_eq!(
        r.calls(),
        vec![
            venture_rec(P1),
            Call::MoveMarker(P1, s("room_1")),
            entered(P1, BAD, "room_1"),
        ]
    );
}

// ----- invalid answers ------------------------------------------------------------------------

fn venture_proc(
    player: PlayerId,
) -> impl Fn(&mut DHost, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    move |h: &mut DHost, c: &mut ChoiceContext<'_>| {
        dz::venture(h, c, &EvalContext::new(player), player, None)
    }
}

// REQ-SUB-003: a room answer that is not a candidate is an error (a ChoiceError), not a panic,
// and changes nothing.
#[test]
fn req_sub_003_venture_invalid_room_answer() {
    let base = DHost::default().at(P1, DUNGEON_A, "room_1");
    // Find the request's form first, then answer with a string that is not offered.
    let probe = submit_bad(
        base.clone(),
        venture_proc(P1),
        &[],
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(s("room_9")),
        },
    );
    assert!(probe.is_error());
    if let Some((_, state)) = &probe.done {
        assert_eq!(state.world(), base.world());
    }
    let probe = submit_bad(
        base.clone(),
        venture_proc(P1),
        &[],
        ChoiceResponse::SelectModes { modes: vec![7] },
    );
    assert!(probe.is_error());
    if let Some((_, state)) = &probe.done {
        assert_eq!(state.world(), base.world());
    }
    let probe = submit_bad(
        base.clone(),
        venture_proc(P1),
        &[],
        ChoiceResponse::SubmitObjectSelection {
            objects: vec![oid(1)],
        },
    );
    assert!(probe.is_error());
}

// REQ-SUB-003: a dungeon answer that is not a candidate is an error, not a panic.
#[test]
fn req_sub_003_venture_invalid_dungeon_answer() {
    let base = DHost::default();
    for bad in [
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(s("test.dungeon_missing")),
        },
        ChoiceResponse::SelectModes { modes: vec![2] },
        ChoiceResponse::SelectModes { modes: vec![0, 1] },
    ] {
        let probe = submit_bad(base.clone(), venture_proc(P1), &[], bad);
        assert!(probe.is_error());
        if let Some((_, state)) = &probe.done {
            assert_eq!(state.world(), base.world());
        }
    }
}

// REQ-SUB-003, CR 701.49c: the completion re-choice also rejects a non-candidate.
#[test]
fn req_sub_003_venture_invalid_answer_after_completion() {
    let base = DHost::default().at(P1, DUNGEON_A, "room_4");
    let probe = submit_bad(
        base,
        venture_proc(P1),
        &[],
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(s("room_1")),
        },
    );
    assert!(probe.is_error());
}

// ----- DungeonLayout -------------------------------------------------------------------------

fn layout(dungeon: &str, spec: Vec<(String, Vec<String>)>) -> DungeonLayout {
    DungeonLayout {
        dungeon: dungeon.to_owned(),
        rooms: spec
            .into_iter()
            .map(|(id, exits)| DungeonRoom { id, exits })
            .collect(),
    }
}

// REQ-SUB-003, CR 309.4a, CR 309.5b, R12: rooms[0] is the topmost room; the bottommost room is
// the unique room with no exits (None unless exactly one); rooms are found by id.
#[test]
fn req_sub_003_dungeon_layout_methods() {
    let a = layout(DUNGEON_A, layout_a());
    assert_eq!(a.topmost().map(|r| r.id.as_str()), Some("room_1"));
    assert_eq!(a.bottommost().map(|r| r.id.as_str()), Some("room_4"));
    assert_eq!(
        a.room("room_1").map(|r| r.exits.clone()),
        Some(vec![s("room_2"), s("room_3")])
    );
    assert_eq!(a.room("room_3").map(|r| r.id.as_str()), Some("room_3"));
    assert!(a.room("room_9").is_none());

    let empty = layout(BAD, Vec::new());
    assert!(empty.topmost().is_none());
    assert!(empty.bottommost().is_none());
    assert!(empty.room("room_1").is_none());

    let two = layout(
        BAD,
        rooms(&[("room_1", &["room_2"]), ("room_2", &[]), ("room_3", &[])]),
    );
    assert_eq!(two.topmost().map(|r| r.id.as_str()), Some("room_1"));
    assert!(two.bottommost().is_none());

    let cycle = layout(
        BAD,
        rooms(&[("room_1", &["room_2"]), ("room_2", &["room_1"])]),
    );
    assert!(cycle.bottommost().is_none());

    let cycle_ok = layout(
        BAD,
        rooms(&[
            ("room_1", &["room_2"]),
            ("room_2", &["room_1", "room_3"]),
            ("room_3", &[]),
        ]),
    );
    assert_eq!(cycle_ok.bottommost().map(|r| r.id.as_str()), Some("room_3"));
}
