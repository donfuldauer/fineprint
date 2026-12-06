// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for `fineprint_core::designations::execute_designation_instruction`
//! (REQ-SUB-003, REQ-DSL-010), written from the #62 FP-060 brief only: VENTURE, RING_TEMPTS,
//! INCREASE_SPEED and every SET_DESIGNATION kind, error cases, empty target sets, target order
//! and defaults, and the wrong-family error.

mod spec_designations_support;

use spec_designations_support::*;

fn err_of(r: &Run<()>) -> &ChoiceError {
    match &r.out {
        Err(e) => e,
        Ok(()) => panic!("expected an error"),
    }
}

fn other_player(p: PlayerId, key: &str, value: Option<DesignationValue>) -> Vec<Call> {
    vec![
        Call::SetPlayerDesignation(p, key.to_owned(), value.clone()),
        Call::Record(DesignationChange::Other {
            subject: DesignationSubject::Player(p),
            key: key.to_owned(),
            value,
        }),
    ]
}

fn other_object(o: ObjectId, key: &str, value: Option<DesignationValue>) -> Vec<Call> {
    vec![
        Call::SetObjectDesignation(o, key.to_owned(), value.clone()),
        Call::Record(DesignationChange::Other {
            subject: DesignationSubject::Object(o),
            key: key.to_owned(),
            value,
        }),
    ]
}

/// A two-player host whose active player is P2 (so APNAP order is P2, P1).
fn p2_active() -> DHost {
    let mut h = DHost::new(&[P1, P2]);
    h.active = Some(P2);
    h
}

// ----- VENTURE, RING_TEMPTS, INCREASE_SPEED -------------------------------------------------

// REQ-SUB-003, CR 701.49a: VENTURE ventures for the ability's controller with no quality.
#[test]
fn req_sub_003_instruction_venture() {
    let h = DHost::default().with_outside(P2, &[DUNGEON_A]);
    let r = instr_run(h, &EvalContext::new(P2), &Instruction::Venture, &[]);
    r.value();
    assert_eq!(r.queries(), vec![(P2, None)]);
    assert_eq!(
        r.calls(),
        vec![
            Call::Record(DesignationChange::Venture { player: P2 }),
            Call::PutDungeon(P2, DUNGEON_A.to_owned(), "room_1".to_owned()),
            Call::Record(DesignationChange::DungeonEntered {
                player: P2,
                dungeon: DUNGEON_A.to_owned(),
                room: "room_1".to_owned(),
            }),
        ]
    );
}

// REQ-SUB-003, CR 701.49a: VENTURE asks the controller when several dungeons are available.
#[test]
fn req_sub_003_instruction_venture_asks_controller() {
    let r = instr_run(
        DHost::default(),
        &EvalContext::new(P1),
        &Instruction::Venture,
        &[text(UNDERCITY_LIKE)],
    );
    r.value();
    assert_eq!(r.requests[0].chooser, P1);
    assert_eq!(
        r.after.progress.get(&P1),
        Some(&(UNDERCITY_LIKE.to_owned(), "room_1".to_owned()))
    );
}

// REQ-SUB-003, CR 701.54a: RING_TEMPTS tempts the ability's controller.
#[test]
fn req_sub_003_instruction_ring_tempts() {
    let mut h = DHost::new(&[P1, P2]);
    let c = h.add_creature(9, P2);
    let r = instr_run(h, &EvalContext::new(P2), &Instruction::RingTempts, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            Call::GiveEmblem(P2),
            Call::SetRingBearer(P2, Some(c)),
            Call::Record(DesignationChange::RingBearer {
                player: P2,
                object: c
            }),
            Call::SetRingCount(P2, 1),
            Call::Record(DesignationChange::RingTempted {
                player: P2,
                count: 1
            }),
        ]
    );
}

// REQ-SUB-003, CR 702.179c, CR 101.4: INCREASE_SPEED for every player in APNAP order; an absent
// amount is 1.
#[test]
fn req_sub_003_instruction_increase_speed_apnap_default_amount() {
    let i = increase_speed_i(PlayerSelectorAST::Players(PlayerGroup::AllPlayers), None);
    let r = instr_run(p2_active(), &EvalContext::new(P1), &i, &[]);
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            Call::SetSpeed(P2, Some(1)),
            Call::Record(DesignationChange::SpeedChanged {
                player: P2,
                from: None,
                to: 1
            }),
            Call::SetSpeed(P1, Some(1)),
            Call::Record(DesignationChange::SpeedChanged {
                player: P1,
                from: None,
                to: 1
            }),
        ]
    );
    assert_eq!(r.after.holders(SourcelessKind::Speed), vec![P1, P2]);
}

// REQ-SUB-003, CR 702.179c: INCREASE_SPEED with an amount, through a reference (CONTROLLER).
#[test]
fn req_sub_003_instruction_increase_speed_amount() {
    let i = increase_speed_i(PlayerSelectorAST::Ref(ReferenceAST::Controller), Some(3));
    let r = instr_run(DHost::default(), &EvalContext::new(P2), &i, &[]);
    r.value();
    assert_eq!(r.after.speed.get(&P2), Some(&3));
    assert_eq!(r.after.speed.get(&P1), None);
    let r = instr_run(r.after, &EvalContext::new(P2), &i, &[]);
    assert_eq!(r.after.speed.get(&P2), Some(&4), "capped");
    let i0 = increase_speed_i(PlayerSelectorAST::Ref(ReferenceAST::Controller), Some(0));
    let r = instr_run(DHost::default(), &EvalContext::new(P2), &i0, &[]);
    r.value();
    assert!(r.calls().is_empty());
}

// ----- SET_DESIGNATION monarch ----------------------------------------------------------------

// REQ-SUB-003, CR 726.1, CR 726.3: "monarch" true with no `to` makes the controller the monarch;
// again is a no-op.
#[test]
fn req_sub_003_set_designation_monarch_default_controller() {
    let i = set_designation("monarch", flag(true), None);
    let r = instr_run(DHost::default(), &EvalContext::new(P2), &i, &[]);
    r.value();
    assert_eq!(r.after.monarch, Some(P2));
    assert_eq!(r.after.holders(SourcelessKind::Monarch), vec![P2]);
    assert_eq!(
        r.after.records(),
        vec![DesignationChange::Monarch { from: None, to: P2 }]
    );
    let r = instr_run(r.after, &EvalContext::new(P2), &i, &[]);
    r.value();
    assert!(r.calls().is_empty());
}

// REQ-SUB-003, CR 726.3: exactly one player target (a one-player group) is fine.
#[test]
fn req_sub_003_set_designation_monarch_single_group_member() {
    let i = set_designation("monarch", flag(true), all_players());
    let r = instr_run(DHost::new(&[P3]), &EvalContext::new(P3), &i, &[]);
    r.value();
    assert_eq!(r.after.monarch, Some(P3));
}

// REQ-SUB-003, CR 726.3: only one monarch at a time: more than one player is an error;
// false and a name are errors; an empty target set does nothing.
#[test]
fn req_sub_003_set_designation_monarch_errors_and_empty() {
    let ctx = EvalContext::new(P1);
    for i in [
        set_designation("monarch", flag(true), all_players()),
        set_designation("monarch", flag(false), None),
        set_designation("monarch", name("test.value"), None),
    ] {
        let r = instr_run(DHost::default(), &ctx, &i, &[]);
        let _ = err_of(&r);
        assert_eq!(r.after.monarch, None, "{i:?}");
    }
    let r = instr_run(
        DHost::default(),
        &ctx,
        &set_designation("monarch", flag(true), teammates()),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
    assert_eq!(r.after.monarch, None);
}

// ----- SET_DESIGNATION initiative ---------------------------------------------------------------

// REQ-SUB-003, CR 727.1, CR 727.5: "initiative" true takes the initiative for the controller; a
// retake records InitiativeTaken again.
#[test]
fn req_sub_003_set_designation_initiative_and_retake() {
    let i = set_designation("initiative", flag(true), None);
    let ctx = EvalContext::new(P1);
    let r = instr_run(DHost::default(), &ctx, &i, &[]);
    r.value();
    assert_eq!(r.after.initiative, Some(P1));
    assert_eq!(r.after.holders(SourcelessKind::Initiative), vec![P1]);
    let r = instr_run(r.after, &ctx, &i, &[]);
    r.value();
    assert_eq!(
        r.after.records(),
        vec![
            DesignationChange::InitiativeTaken { from: None, to: P1 },
            DesignationChange::InitiativeTaken {
                from: Some(P1),
                to: P1
            },
        ]
    );
    assert_eq!(r.after.holders(SourcelessKind::Initiative), vec![P1]);
}

// REQ-SUB-003, CR 727.3: more than one player, false and a name are errors; empty does nothing.
#[test]
fn req_sub_003_set_designation_initiative_errors_and_empty() {
    let ctx = EvalContext::new(P1);
    for i in [
        set_designation("initiative", flag(true), all_players()),
        set_designation("initiative", flag(false), None),
        set_designation("initiative", name("test.value"), None),
    ] {
        let r = instr_run(DHost::default(), &ctx, &i, &[]);
        let _ = err_of(&r);
        assert_eq!(r.after.initiative, None, "{i:?}");
    }
    let r = instr_run(
        DHost::default(),
        &ctx,
        &set_designation("initiative", flag(true), teammates()),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
}

// ----- SET_DESIGNATION dayNight -----------------------------------------------------------------

// REQ-SUB-003, CR 732.1: "dayNight" DAY / NIGHT set the game designation (no `to` needed).
#[test]
fn req_sub_003_set_designation_day_night() {
    let ctx = EvalContext::new(P1);
    let r = instr_run(
        DHost::default(),
        &ctx,
        &set_designation("dayNight", name("DAY"), None),
        &[],
    );
    r.value();
    assert_eq!(r.after.day_night, DayNight::Day);
    let r = instr_run(
        r.after,
        &ctx,
        &set_designation("dayNight", name("NIGHT"), None),
        &[],
    );
    r.value();
    assert_eq!(r.after.day_night, DayNight::Night);
    assert_eq!(
        r.after.records(),
        vec![
            DesignationChange::DayNight {
                from: DayNight::Neither,
                to: DayNight::Day
            },
            DesignationChange::DayNight {
                from: DayNight::Day,
                to: DayNight::Night
            },
        ]
    );
    // Same value again: no change.
    let r = instr_run(
        r.after,
        &ctx,
        &set_designation("dayNight", name("NIGHT"), None),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
}

// REQ-SUB-003, CR 732.1: NEITHER, a flag or any other name is an error.
#[test]
fn req_sub_003_set_designation_day_night_errors() {
    let ctx = EvalContext::new(P1);
    for v in [
        name("NEITHER"),
        name("day"),
        name("test.value"),
        flag(true),
        flag(false),
    ] {
        let mut h = DHost::new(&[P1, P2]);
        h.day_night = DayNight::Day;
        let r = instr_run(h, &ctx, &set_designation("dayNight", v.clone(), None), &[]);
        let _ = err_of(&r);
        assert_eq!(r.after.day_night, DayNight::Day, "{v:?}");
    }
}

// ----- SET_DESIGNATION citysBlessing ------------------------------------------------------------

// REQ-SUB-003, CR 702.131c: "citysBlessing" true gives every player target the blessing without
// the permanent count, in APNAP order; an already blessed player is unchanged.
#[test]
fn req_sub_003_set_designation_citys_blessing_players() {
    let mut h = p2_active();
    h.blessed.insert(P1);
    let r = instr_run(
        h,
        &EvalContext::new(P1),
        &set_designation("citysBlessing", flag(true), all_players()),
        &[],
    );
    r.value();
    assert_eq!(
        r.calls(),
        vec![
            Call::SetBlessing(P2),
            Call::Record(DesignationChange::CitysBlessing { player: P2 }),
        ]
    );
    let r = instr_run(
        p2_active(),
        &EvalContext::new(P1),
        &set_designation("citysBlessing", flag(true), all_players()),
        &[],
    );
    assert_eq!(
        r.calls(),
        vec![
            Call::SetBlessing(P2),
            Call::Record(DesignationChange::CitysBlessing { player: P2 }),
            Call::SetBlessing(P1),
            Call::Record(DesignationChange::CitysBlessing { player: P1 }),
        ]
    );
}

// REQ-SUB-003, CR 702.131c: false or a name is an error; an empty target set does nothing.
#[test]
fn req_sub_003_set_designation_citys_blessing_errors_and_empty() {
    let ctx = EvalContext::new(P1);
    for v in [flag(false), name("test.value")] {
        let r = instr_run(
            DHost::default(),
            &ctx,
            &set_designation("citysBlessing", v, None),
            &[],
        );
        let _ = err_of(&r);
        assert!(r.after.blessed.is_empty());
    }
    let r = instr_run(
        DHost::default(),
        &ctx,
        &set_designation("citysBlessing", flag(true), teammates()),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
}

// ----- SET_DESIGNATION ringBearer / ringTemptCount ----------------------------------------------

// REQ-SUB-003, CR 701.54a: the Ring's designations are set only by "the Ring tempts you": an
// error for any value.
#[test]
fn req_sub_003_set_designation_ring_kinds_are_errors() {
    let mut h = DHost::new(&[P1, P2]);
    let c = h.add_creature(1, P1);
    for kind in ["ringBearer", "ringTemptCount"] {
        for (v, to) in [
            (flag(true), None),
            (flag(false), None),
            (name("test.value"), None),
            (flag(true), bound_x()),
        ] {
            let r = instr_run(
                h.clone(),
                &ctx_x(P1, &[c]),
                &set_designation(kind, v, to),
                &[],
            );
            let _ = err_of(&r);
            assert!(r.after.bearer.is_empty());
            assert!(r.after.ring_count.is_empty());
        }
    }
}

// ----- SET_DESIGNATION other kinds --------------------------------------------------------------

// REQ-SUB-003, REQ-DSL-010: any other kind on player targets sets a player designation (true:
// Flag; false: removed; a name: Text) and records Other, players in APNAP order.
#[test]
fn req_sub_003_set_designation_other_kind_players() {
    let key = "test.marked";
    let ctx = EvalContext::new(P1);
    let r = instr_run(
        p2_active(),
        &ctx,
        &set_designation(key, flag(true), all_players()),
        &[],
    );
    r.value();
    let mut want = other_player(P2, key, Some(DesignationValue::Flag));
    want.extend(other_player(P1, key, Some(DesignationValue::Flag)));
    assert_eq!(r.calls(), want);
    assert_eq!(
        r.after.player_designations.get(&(P1, key.to_owned())),
        Some(&DesignationValue::Flag)
    );

    let r = instr_run(
        r.after,
        &ctx,
        &set_designation(key, flag(false), all_players()),
        &[],
    );
    r.value();
    let mut want = other_player(P2, key, None);
    want.extend(other_player(P1, key, None));
    assert_eq!(r.calls(), want);
    assert!(r.after.player_designations.is_empty());

    let r = instr_run(
        DHost::default(),
        &ctx,
        &set_designation(key, name("test.value"), None),
        &[],
    );
    r.value();
    assert_eq!(
        r.calls(),
        other_player(
            P1,
            key,
            Some(DesignationValue::Text("test.value".to_owned()))
        )
    );
}

// REQ-SUB-003: kinds are case-sensitive: "Monarch" is an ordinary designation, not the monarch.
#[test]
fn req_sub_003_set_designation_kind_case_sensitive() {
    let r = instr_run(
        DHost::default(),
        &EvalContext::new(P2),
        &set_designation("Monarch", flag(true), None),
        &[],
    );
    r.value();
    assert_eq!(r.after.monarch, None);
    assert_eq!(
        r.calls(),
        other_player(P2, "Monarch", Some(DesignationValue::Flag))
    );
}

// REQ-SUB-003: any other kind on object targets sets object designations, objects ascending.
#[test]
fn req_sub_003_set_designation_other_kind_objects_ascending() {
    let mut h = DHost::new(&[P1, P2]);
    let o1 = h.add_creature(1, P1);
    let o3 = h.add_creature(3, P2);
    let key = "test.flagged";
    let r = instr_run(
        h.clone(),
        &ctx_x(P1, &[o3, o1]),
        &set_designation(key, flag(true), bound_x()),
        &[],
    );
    r.value();
    let mut want = other_object(o1, key, Some(DesignationValue::Flag));
    want.extend(other_object(o3, key, Some(DesignationValue::Flag)));
    assert_eq!(r.calls(), want);

    let r = instr_run(
        h,
        &ctx_x(P1, &[o3, o1]),
        &set_designation(key, name("test.word"), bound_x()),
        &[],
    );
    r.value();
    let text = Some(DesignationValue::Text("test.word".to_owned()));
    let mut want = other_object(o1, key, text.clone());
    want.extend(other_object(o3, key, text));
    assert_eq!(r.calls(), want);
}

// REQ-SUB-003: an empty target set does nothing, for an ordinary kind too.
#[test]
fn req_sub_003_set_designation_other_kind_empty_targets() {
    let r = instr_run(
        DHost::default(),
        &EvalContext::new(P1),
        &set_designation("test.marked", flag(true), teammates()),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
    let r = instr_run(
        DHost::default(),
        &ctx_x(P1, &[]),
        &set_designation("test.marked", flag(true), bound_x()),
        &[],
    );
    r.value();
    assert!(r.calls().is_empty());
}

// ----- wrong family -----------------------------------------------------------------------------

// REQ-SUB-003: an instruction outside the designation family is a procedure error naming the op.
#[test]
fn req_sub_003_wrong_family_error_text() {
    for (i, op) in [
        (
            Instruction::EmpowerJace {
                n: ValueExpressionAST::Literal(1),
            },
            "EMPOWER_JACE",
        ),
        (
            Instruction::Draw {
                player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                count: ValueExpressionAST::Literal(1),
            },
            "DRAW",
        ),
        (Instruction::Populate, "POPULATE"),
    ] {
        assert_eq!(i.name(), op);
        let r = instr_run(DHost::default(), &EvalContext::new(P1), &i, &[]);
        assert_eq!(
            procedure_error(&r.out),
            format!("wrong instruction family: {op} is not a designation instruction")
        );
        assert!(r.calls().is_empty());
    }
}
