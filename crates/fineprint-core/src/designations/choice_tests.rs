// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of venture, the Ring tempting you and the designation instructions, through a
//! choice session (REQ-SUB-003, REQ-NET-003).

use fineprint_dsl::ability::EventSubject;
use fineprint_dsl::effect::{DesignationValue as DslValue, Instruction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST, Zone,
};

use super::test_host::{Host, dungeon, o, p, run};
use super::*;
use crate::choice::{ChoiceContext, ChoicePayload, ChoiceResponse, ChoiceType, ChoiceValue};
use crate::interp::{EvalContext, Referent};

fn text(s: &str) -> ChoiceResponse {
    ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(s.to_owned()),
    }
}

fn pick(id: u64) -> ChoiceResponse {
    ChoiceResponse::SubmitObjectSelection {
        objects: vec![o(id)],
    }
}

fn ctx1() -> EvalContext {
    EvalContext::new(p(1))
}

/// The option type of a pending `CHOOSE_OPTION_OR_VALUE` request.
fn option_type(r: &crate::choice::PendingChoiceRequest) -> String {
    match &r.payload {
        ChoicePayload::ChooseOptionOrValue { option_type, .. } => option_type.clone(),
        other => panic!("unexpected payload {other:?}"),
    }
}

/// A host where player 1 owns three synthetic dungeons outside the game.
fn dungeons_host() -> Host {
    let mut h = Host::new();
    h.own_outside(
        p(1),
        &[
            ("test.dungeon_a", &[]),
            ("test.dungeon_b", &["test.quality"]),
            ("test.dungeon_c", &["test.quality"]),
        ],
    );
    h.layout(dungeon(
        "test.dungeon_a",
        &[
            ("a1", &["a2"]),
            ("a2", &["a4", "a3"]),
            ("a3", &["a5"]),
            ("a4", &["a5"]),
            ("a5", &[]),
        ],
    ));
    h.layout(dungeon("test.dungeon_b", &[("b1", &["b2"]), ("b2", &[])]));
    h.layout(dungeon("test.dungeon_c", &[("c1", &[])]));
    h
}

fn venture_proc(
    quality: Option<&'static str>,
) -> impl Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    move |h, ch| venture(h, ch, &ctx1(), p(1), quality)
}

fn entered(dungeon: &str, room: &str) -> DesignationChange {
    DesignationChange::DungeonEntered {
        player: p(1),
        dungeon: dungeon.to_owned(),
        room: room.to_owned(),
    }
}

// ---------------------------------------------------------------------------------------------
// Venture (CR 309, CR 701.49)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 701.49a, CR 309.2a, CR 309.4a: one candidate is taken without asking; the
/// marker goes on the topmost room, which counts as entering it.
#[test]
fn venture_single_candidate() {
    let mut h = dungeons_host();
    h.own_outside(p(1), &[("test.dungeon_b", &[])]);
    let h2 = run(&h, &[], venture_proc(None)).done();
    assert_eq!(h2.progress[&p(1)].dungeon, "test.dungeon_b");
    assert_eq!(h2.progress[&p(1)].room, "b1");
    assert_eq!(
        h2.log,
        vec![
            DesignationChange::Venture { player: p(1) },
            entered("test.dungeon_b", "b1")
        ]
    );
}

/// REQ-SUB-003, REQ-NET-003, CR 701.49a: several candidates are asked of the venturer, in
/// ascending order; the answer is taken.
#[test]
fn venture_several_candidates_asks() {
    let h = dungeons_host();
    let req = run(&h, &[], venture_proc(None)).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.reason.cr, "CR 701.49a");
    assert_eq!(req.choice_type, ChoiceType::ChooseOptionOrValue);
    assert_eq!(option_type(&req), "DUNGEON");
    let h2 = run(&h, &[text("test.dungeon_c")], venture_proc(None)).done();
    assert_eq!(h2.progress[&p(1)].dungeon, "test.dungeon_c");
    assert_eq!(h2.log[1], entered("test.dungeon_c", "c1"));
}

/// REQ-SUB-003, CR 609.3: with no dungeon to choose, only the venture is recorded.
#[test]
fn venture_no_candidate() {
    let h = Host::new();
    let h2 = run(&h, &[], venture_proc(None)).done();
    assert!(h2.progress.is_empty());
    assert_eq!(h2.log, vec![DesignationChange::Venture { player: p(1) }]);
}

/// REQ-SUB-003, CR 701.49d: venture into a quality only offers dungeons with it.
#[test]
fn venture_quality_filter() {
    let h = dungeons_host();
    let req = run(&h, &[], venture_proc(Some("test.quality"))).pending();
    assert!(format!("{:?}", req.payload).contains("test.dungeon_b"));
    assert!(!format!("{:?}", req.payload).contains("test.dungeon_a"));
    let only_missing = run(&h, &[], venture_proc(Some("test.none"))).done();
    assert!(only_missing.progress.is_empty());
}

/// REQ-SUB-003, CR 701.49b, CR 309.5a: a single exit is followed without asking.
#[test]
fn venture_linear_step() {
    let mut h = dungeons_host();
    h.progress.insert(
        p(1),
        DungeonProgress {
            dungeon: "test.dungeon_a".into(),
            room: "a1".into(),
        },
    );
    let h2 = run(&h, &[], venture_proc(None)).done();
    assert_eq!(h2.progress[&p(1)].room, "a2");
    assert_eq!(
        h2.log,
        vec![
            DesignationChange::Venture { player: p(1) },
            entered("test.dungeon_a", "a2")
        ]
    );
}

/// REQ-SUB-003, CR 701.49b, CR 309.5a: a branch asks the venturer; both answers work.
#[test]
fn venture_branch_both_answers() {
    let mut h = dungeons_host();
    h.progress.insert(
        p(1),
        DungeonProgress {
            dungeon: "test.dungeon_a".into(),
            room: "a2".into(),
        },
    );
    let req = run(&h, &[], venture_proc(None)).pending();
    assert_eq!(req.reason.cr, "CR 701.49b");
    assert_eq!(option_type(&req), "ROOM");
    // Ascending order of the candidates.
    let shown = format!("{:?}", req.payload);
    assert!(shown.find("a3") < shown.find("a4"));
    for room in ["a3", "a4"] {
        let h2 = run(&h, &[text(room)], venture_proc(None)).done();
        assert_eq!(h2.progress[&p(1)].room, room);
        assert_eq!(h2.log[1], entered("test.dungeon_a", room));
    }
}

/// REQ-SUB-003, REQ-NET-003: an answer that is not a candidate is rejected.
#[test]
fn venture_invalid_answer() {
    let mut h = dungeons_host();
    h.progress.insert(
        p(1),
        DungeonProgress {
            dungeon: "test.dungeon_a".into(),
            room: "a2".into(),
        },
    );
    let e = run(&h, &[text("a5")], venture_proc(None)).failed();
    assert!(e.contains("rejected"), "{e}");
    let e = run(&h, &[pick(1)], venture_proc(None)).failed();
    assert!(e.contains("rejected"), "{e}");
}

/// REQ-SUB-003, CR 701.49c, CR 309.5b, CR 309.7: on the bottommost room the dungeon is completed,
/// then a dungeon is chosen again; the completed one may be chosen again.
#[test]
fn venture_completion_then_rechoose_same() {
    let mut h = dungeons_host();
    h.own_outside(p(1), &[]);
    h.progress.insert(
        p(1),
        DungeonProgress {
            dungeon: "test.dungeon_b".into(),
            room: "b2".into(),
        },
    );
    let h2 = run(&h, &[], venture_proc(None)).done();
    assert_eq!(
        h2.log,
        vec![
            DesignationChange::Venture { player: p(1) },
            DesignationChange::DungeonCompleted {
                player: p(1),
                dungeon: "test.dungeon_b".into()
            },
            entered("test.dungeon_b", "b1"),
        ]
    );
    let remove = h2
        .calls
        .iter()
        .position(|c| c.starts_with("remove_dungeon"));
    let put = h2.calls.iter().position(|c| c.starts_with("put_dungeon"));
    assert!(remove < put);
}

/// REQ-SUB-003, CR 701.49c, CR 701.49d: after completion the same quality filter applies, and
/// several candidates are asked.
#[test]
fn venture_completion_with_quality_asks() {
    let mut h = dungeons_host();
    h.own_outside(
        p(1),
        &[("test.dungeon_a", &[]), ("test.dungeon_c", &[UNDERCITY])],
    );
    h.progress.insert(
        p(1),
        DungeonProgress {
            dungeon: "test.dungeon_b".into(),
            room: "b2".into(),
        },
    );
    // The host returns the completed dungeon outside with the Undercity quality.
    let req = run(&h, &[], venture_proc(Some(UNDERCITY))).pending();
    let shown = format!("{:?}", req.payload);
    assert!(shown.contains("test.dungeon_b") && shown.contains("test.dungeon_c"));
    assert!(!shown.contains("test.dungeon_a"));
    let h2 = run(&h, &[text("test.dungeon_c")], venture_proc(Some(UNDERCITY))).done();
    assert_eq!(h2.progress[&p(1)].dungeon, "test.dungeon_c");
    // No dungeon left to choose: completion only.
    h.own_outside(p(1), &[]);
    h.completed_returns_outside = false;
    let h3 = run(&h, &[], venture_proc(None)).done();
    assert!(h3.progress.is_empty());
    assert_eq!(h3.log.len(), 2);
}

/// REQ-SUB-003, R12: unknown or malformed layouts and a marker on a missing room are errors,
/// and nothing is changed.
#[test]
fn venture_invalid_layouts() {
    let mut h = dungeons_host();
    h.layout(dungeon(
        "test.dungeon_bad",
        &[("x", &["missing"]), ("y", &[])],
    ));
    let cases = [
        ("test.dungeon_bad", "x"),
        ("test.dungeon_unknown", "x"),
        ("test.dungeon_a", "nowhere"),
    ];
    for (d, room) in cases {
        let mut g = h.clone();
        g.progress.insert(
            p(1),
            DungeonProgress {
                dungeon: d.into(),
                room: room.into(),
            },
        );
        let before = g.clone();
        let mut ch = ChoiceContext::auto_default();
        let r = venture(&mut g, &mut ch, &ctx1(), p(1), None);
        assert!(r.is_err(), "{d}");
        assert_eq!(g, before);
    }
    // A malformed layout of the dungeon being chosen.
    let mut g = Host::new();
    g.own_outside(p(1), &[("test.dungeon_bad", &[])]);
    g.layout(dungeon("test.dungeon_bad", &[]));
    let before = g.clone();
    let mut ch = ChoiceContext::auto_default();
    assert!(venture(&mut g, &mut ch, &ctx1(), p(1), None).is_err());
    assert_eq!(g, before);
}

// ---------------------------------------------------------------------------------------------
// The Ring (CR 701.54)
// ---------------------------------------------------------------------------------------------

fn tempt() -> impl Fn(&mut Host, &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    |h, ch| ring_tempts(h, ch, &ctx1(), p(1))
}

/// REQ-SUB-003, CR 701.54a, CR 701.54c, CR 701.54d: the emblem comes first; a single creature
/// becomes the Ring-bearer; the count goes up.
#[test]
fn ring_emblem_first_single_creature() {
    let mut h = Host::new();
    h.creature(10, p(1));
    h.creature(20, p(2));
    let h2 = run(&h, &[], tempt()).done();
    assert!(h2.emblems.contains(&p(1)));
    assert_eq!(h2.bearers.get(&p(1)), Some(&o(10)));
    assert_eq!(h2.ring_count[&p(1)], 1);
    assert_eq!(h2.calls[0], format!("give_ring_emblem {:?}", p(1)));
    assert_eq!(
        h2.log,
        vec![
            DesignationChange::RingBearer {
                player: p(1),
                object: o(10)
            },
            DesignationChange::RingTempted {
                player: p(1),
                count: 1
            },
        ]
    );
    // A second temptation does not give a second emblem.
    let h3 = run(&h2, &[], tempt()).done();
    assert_eq!(
        h3.calls
            .iter()
            .filter(|c| c.starts_with("give_ring_emblem"))
            .count(),
        1
    );
    assert_eq!(h3.ring_count[&p(1)], 2);
}

/// REQ-SUB-003, CR 701.54a: among several creatures the player chooses; a new bearer replaces
/// the old.
#[test]
fn ring_bearer_choice_replaces() {
    let mut h = Host::new();
    h.creature(10, p(1));
    h.creature(11, p(1));
    h.bearers.insert(p(1), o(10));
    let req = run(&h, &[], tempt()).pending();
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.reason.cr, "CR 701.54a");
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    let h2 = run(&h, &[pick(11)], tempt()).done();
    assert_eq!(h2.bearers.get(&p(1)), Some(&o(11)));
    let e = run(&h, &[pick(99)], tempt()).failed();
    assert!(e.contains("rejected"), "{e}");
}

/// REQ-SUB-003, CR 701.54a: a creature that was another player's Ring-bearer stops being it.
#[test]
fn ring_bearer_stolen_from_other_player() {
    let mut h = Host::new();
    h.creature(10, p(1));
    h.bearers.insert(p(2), o(10));
    let h2 = run(&h, &[], tempt()).done();
    assert_eq!(h2.bearers.get(&p(1)), Some(&o(10)));
    assert_eq!(h2.bearers.get(&p(2)), None);
}

/// REQ-SUB-003, CR 701.54d: with no creature the Ring still tempts: the count goes up.
#[test]
fn ring_no_creature_still_tempts() {
    let mut h = Host::new();
    h.artifact(30, p(1));
    let h2 = run(&h, &[], tempt()).done();
    assert!(h2.bearers.is_empty());
    assert!(h2.emblems.contains(&p(1)));
    assert_eq!(
        h2.log,
        vec![DesignationChange::RingTempted {
            player: p(1),
            count: 1
        }]
    );
}

/// REQ-SUB-003, CR 701.54c: the unlocked abilities by count.
#[test]
fn ring_unlocked_by_count() {
    let got: Vec<u8> = (-1..=5).map(ring_abilities_unlocked).collect();
    assert_eq!(got, vec![0, 0, 1, 2, 3, 4, 4]);
    assert_eq!(ring_abilities_unlocked(i64::MAX), 4);
    assert_eq!(ring_abilities_unlocked(i64::MIN), 0);
}

/// REQ-SUB-003, CR 701.54e: "is your Ring-bearer" needs the designation and the creature on the
/// battlefield under your control.
#[test]
fn ring_is_bearer_checks_battlefield_and_control() {
    let mut h = Host::new();
    h.creature(10, p(1));
    h.bearers.insert(p(1), o(10));
    assert!(is_ring_bearer(&h, p(1), o(10)));
    assert!(!is_ring_bearer(&h, p(2), o(10)));
    assert!(!is_ring_bearer(&h, p(1), o(11)));
    // Another player gained control of it.
    let mut g = h.clone();
    if let Some(v) = g.objects.get_mut(&o(10)) {
        v.controller = Some(p(2));
    }
    assert!(!is_ring_bearer(&g, p(1), o(10)));
    // It left the battlefield.
    let mut g = h.clone();
    if let Some(v) = g.objects.get_mut(&o(10)) {
        v.zone = Zone::Graveyard;
    }
    assert!(!is_ring_bearer(&g, p(1), o(10)));
    h.objects.clear();
    assert!(!is_ring_bearer(&h, p(1), o(10)));
}

// ---------------------------------------------------------------------------------------------
// Instructions (SRS §14)
// ---------------------------------------------------------------------------------------------

fn set(kind: &str, value: DslValue, to: Option<EventSubject>) -> Instruction {
    Instruction::SetDesignation {
        kind: kind.to_owned(),
        value,
        to,
    }
}

fn all_players() -> Option<EventSubject> {
    Some(EventSubject::Players(PlayerGroup::AllPlayers))
}

fn exec(h: &mut Host, ctx: &EvalContext, ins: &Instruction) -> Result<(), Interrupt> {
    let mut ch = ChoiceContext::auto_default();
    execute_designation_instruction(h, &mut ch, ctx, ins)
}

fn err_text(r: Result<(), Interrupt>) -> String {
    match r {
        Err(Interrupt::Error(e)) => e.to_string(),
        other => panic!("expected an error, got {other:?}"),
    }
}

/// REQ-SUB-003, CR 726.3: SET_DESIGNATION monarch.
#[test]
fn instr_monarch() {
    let mut h = Host::new();
    exec(&mut h, &ctx1(), &set(MONARCH, DslValue::Flag(true), None)).unwrap();
    assert_eq!(h.monarch, Some(p(1)));
    let to_p2 = Some(EventSubject::Object(ObjectSelectorAST::Ref(
        ReferenceAST::EachOpponent,
    )));
    exec(&mut h, &ctx1(), &set(MONARCH, DslValue::Flag(true), to_p2)).unwrap();
    assert_eq!(h.monarch, Some(p(2)));
    let e = err_text(exec(
        &mut h,
        &ctx1(),
        &set(MONARCH, DslValue::Flag(true), all_players()),
    ));
    assert!(e.contains("only one player"), "{e}");
    assert!(exec(&mut h, &ctx1(), &set(MONARCH, DslValue::Flag(false), None)).is_err());
    assert!(
        exec(
            &mut h,
            &ctx1(),
            &set(MONARCH, DslValue::Name("x".into()), None)
        )
        .is_err()
    );
    assert_eq!(h.monarch, Some(p(2)));
}

/// REQ-SUB-003, CR 727.3, CR 727.5: SET_DESIGNATION initiative, including a retake.
#[test]
fn instr_initiative() {
    let mut h = Host::new();
    exec(
        &mut h,
        &ctx1(),
        &set(INITIATIVE, DslValue::Flag(true), None),
    )
    .unwrap();
    exec(
        &mut h,
        &ctx1(),
        &set(INITIATIVE, DslValue::Flag(true), None),
    )
    .unwrap();
    assert_eq!(h.initiative, Some(p(1)));
    assert_eq!(h.log.len(), 2);
    assert!(
        exec(
            &mut h,
            &ctx1(),
            &set(INITIATIVE, DslValue::Flag(false), None)
        )
        .is_err()
    );
    assert!(
        exec(
            &mut h,
            &ctx1(),
            &set(INITIATIVE, DslValue::Flag(true), all_players())
        )
        .is_err()
    );
}

/// REQ-SUB-003, CR 732.1: SET_DESIGNATION dayNight.
#[test]
fn instr_day_night() {
    let mut h = Host::new();
    exec(
        &mut h,
        &ctx1(),
        &set(DAY_NIGHT, DslValue::Name("NIGHT".into()), all_players()),
    )
    .unwrap();
    assert_eq!(h.day_night, DayNight::Night);
    exec(
        &mut h,
        &ctx1(),
        &set(DAY_NIGHT, DslValue::Name("DAY".into()), None),
    )
    .unwrap();
    assert_eq!(h.day_night, DayNight::Day);
    for bad in [
        DslValue::Name("day".into()),
        DslValue::Name("NEITHER".into()),
        DslValue::Flag(true),
    ] {
        assert!(exec(&mut h, &ctx1(), &set(DAY_NIGHT, bad, None)).is_err());
    }
}

/// REQ-SUB-003, CR 702.131c: an effect gives the city's blessing without the permanent count.
#[test]
fn instr_citys_blessing() {
    let mut h = Host::new();
    exec(
        &mut h,
        &ctx1(),
        &set(CITYS_BLESSING, DslValue::Flag(true), all_players()),
    )
    .unwrap();
    assert!(h.blessed.contains(&p(1)) && h.blessed.contains(&p(2)));
    exec(
        &mut h,
        &ctx1(),
        &set(CITYS_BLESSING, DslValue::Flag(true), None),
    )
    .unwrap();
    assert_eq!(h.log.len(), 2);
    assert!(
        exec(
            &mut h,
            &ctx1(),
            &set(CITYS_BLESSING, DslValue::Flag(false), None)
        )
        .is_err()
    );
}

/// REQ-SUB-003: the Ring designations and speed are not set by SET_DESIGNATION.
#[test]
fn instr_reserved_kinds() {
    let mut h = Host::new();
    for kind in [RING_BEARER, RING_TEMPT_COUNT, crate::sba::SPEED] {
        assert!(exec(&mut h, &ctx1(), &set(kind, DslValue::Flag(true), None)).is_err());
    }
    assert!(h.log.is_empty());
}

/// REQ-SUB-003, SRS §3.1, CR 101.4: the open registry on players (APNAP order) and objects
/// (ascending); false removes; a name sets a text value.
#[test]
fn instr_generic_registry() {
    let mut h = Host::new();
    h.active = Some(p(2));
    h.creature(11, p(1));
    h.creature(10, p(2));
    exec(
        &mut h,
        &ctx1(),
        &set("test.marked", DslValue::Flag(true), all_players()),
    )
    .unwrap();
    let subjects: Vec<_> = h
        .log
        .iter()
        .map(|c| match c {
            DesignationChange::Other { subject, .. } => *subject,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        subjects,
        vec![
            DesignationSubject::Player(p(2)),
            DesignationSubject::Player(p(1))
        ]
    );
    let every = Some(EventSubject::Object(ObjectSelectorAST::Filter(
        SelectorFilter {
            zones: None,
            count: None,
            ordering: None,
            predicate: None,
        },
    )));
    h.log.clear();
    exec(
        &mut h,
        &ctx1(),
        &set("test.label", DslValue::Name("x".into()), every),
    )
    .unwrap();
    assert_eq!(
        h.log,
        vec![
            DesignationChange::Other {
                subject: DesignationSubject::Object(o(10)),
                key: "test.label".into(),
                value: Some(crate::state::DesignationValue::Text("x".into()))
            },
            DesignationChange::Other {
                subject: DesignationSubject::Object(o(11)),
                key: "test.label".into(),
                value: Some(crate::state::DesignationValue::Text("x".into()))
            },
        ]
    );
    exec(
        &mut h,
        &ctx1(),
        &set("test.marked", DslValue::Flag(false), None),
    )
    .unwrap();
    assert!(
        !h.player_designations
            .contains_key(&(p(1), "test.marked".into()))
    );
    assert!(
        h.player_designations
            .contains_key(&(p(2), "test.marked".into()))
    );
    assert_eq!(h.object_designations.len(), 2);
}

/// REQ-SUB-003, CR 609.3: a reference naming players and objects; an empty target set does
/// nothing.
#[test]
fn instr_reference_targets_and_empty() {
    let mut h = Host::new();
    h.creature(10, p(1));
    let mut ctx = ctx1();
    ctx.bindings.insert(
        "$them".into(),
        vec![Referent::Object(o(10)), Referent::Player(p(2))],
    );
    ctx.bindings.insert("$none".into(), Vec::new());
    let bound = |v: &str| {
        Some(EventSubject::Object(ObjectSelectorAST::Ref(
            ReferenceAST::Bound { var: v.to_owned() },
        )))
    };
    exec(
        &mut h,
        &ctx,
        &set("test.marked", DslValue::Flag(true), bound("$them")),
    )
    .unwrap();
    assert!(
        h.player_designations
            .contains_key(&(p(2), "test.marked".into()))
    );
    assert!(
        h.object_designations
            .contains_key(&(o(10), "test.marked".into()))
    );
    h.log.clear();
    for kind in ["test.marked", MONARCH, INITIATIVE, CITYS_BLESSING] {
        exec(
            &mut h,
            &ctx,
            &set(kind, DslValue::Flag(true), bound("$none")),
        )
        .unwrap();
    }
    assert!(h.log.is_empty());
    // A malformed reference is an interpreter error.
    let e = err_text(exec(
        &mut h,
        &ctx,
        &set("test.marked", DslValue::Flag(true), bound("$nope")),
    ));
    assert!(e.contains("interpreter"), "{e}");
}

/// REQ-SUB-003, CR 701.49, CR 701.54a: VENTURE and RING_TEMPTS act for the controller.
#[test]
fn instr_venture_and_ring() {
    let mut h = Host::new();
    h.own_outside(p(1), &[("test.dungeon_c", &[])]);
    h.layout(dungeon("test.dungeon_c", &[("c1", &[])]));
    h.creature(10, p(1));
    exec(&mut h, &ctx1(), &Instruction::Venture).unwrap();
    assert_eq!(h.progress[&p(1)].room, "c1");
    exec(&mut h, &ctx1(), &Instruction::RingTempts).unwrap();
    assert_eq!(h.bearers.get(&p(1)), Some(&o(10)));
}

/// REQ-SUB-003, CR 702.179c, CR 101.4: INCREASE_SPEED for each named player; amount default 1.
#[test]
fn instr_increase_speed() {
    let mut h = Host::new();
    h.active = Some(p(2));
    let all = PlayerSelectorAST::Players(PlayerGroup::AllPlayers);
    exec(
        &mut h,
        &ctx1(),
        &Instruction::IncreaseSpeed {
            player: all.clone(),
            amount: Some(ValueExpressionAST::Literal(2)),
        },
    )
    .unwrap();
    assert_eq!(
        h.log,
        vec![
            DesignationChange::SpeedChanged {
                player: p(2),
                from: None,
                to: 2
            },
            DesignationChange::SpeedChanged {
                player: p(1),
                from: None,
                to: 2
            },
        ]
    );
    exec(
        &mut h,
        &ctx1(),
        &Instruction::IncreaseSpeed {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            amount: None,
        },
    )
    .unwrap();
    assert_eq!(h.speed[&p(1)], 3);
    let e = err_text(exec(
        &mut h,
        &ctx1(),
        &Instruction::IncreaseSpeed {
            player: all,
            amount: Some(ValueExpressionAST::X),
        },
    ));
    assert!(e.contains("interpreter"), "{e}");
}

/// REQ-SUB-003: other instructions are rejected with the wrong-family text.
#[test]
fn instr_wrong_family() {
    let mut h = Host::new();
    let e = err_text(exec(
        &mut h,
        &ctx1(),
        &Instruction::EmpowerJace {
            n: ValueExpressionAST::Literal(1),
        },
    ));
    assert_eq!(
        e,
        "procedure error: wrong instruction family: EMPOWER_JACE is not a designation instruction"
    );
}
