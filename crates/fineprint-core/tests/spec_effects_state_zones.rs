// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the zone-moving and keyword-action items of the state family of
//! `fineprint_core::effects` (`execute_state_instruction`; REQ-DSL-010, REQ-DSL-011,
//! REQ-EVENT-001, REQ-CORE-006), written from the #61 FP-059 brief only: S12-S19
//! (MUTATE_MERGE, MANIFEST, CLOAK, EXPLORE, CONNIVE, DISCOVER, BLIGHT, WATERBEND). No `.pzl`
//! scenarios (docs/DECISIONS.md): every test drives the entry point directly through the real
//! replacement bus in a synthetic host.

mod spec_effects_state_support;

use std::collections::BTreeSet;

use fineprint_base::ids::{CardId, ObjectId, PlayerId};
use spec_effects_state_support::*;

fn plus(o: ObjectId) -> GameEvent {
    add_counters(o, PLUS, 1)
}

fn zc(object: ObjectId, request: MoveRequest, cause: ZoneChangeCause) -> GameEvent {
    GameEvent::ZoneChange {
        object,
        request,
        cause,
    }
}

fn to(kind: ZoneKind) -> MoveRequest {
    MoveRequest::new(kind)
}

fn objects_req(req: &PendingChoiceRequest, chooser: PlayerId, min: u64, max: u64) {
    assert_eq!(
        req.choice_type,
        ChoiceType::SelectObjectsFromZone,
        "{req:?}"
    );
    assert_eq!(req.chooser, chooser, "chooser");
    assert_eq!((req.min, req.max), (min, max), "min/max");
}

// ---------------------------------------------------------------------------------------------
// S12 MUTATE_MERGE
// ---------------------------------------------------------------------------------------------

fn mutate() -> Instruction {
    Instruction::MutateMerge {
        objects: x(),
        onto: sel("t"),
    }
}

/// A creature spell owned and controlled by P1 on the stack.
fn spell(h: &mut SHost) -> ObjectId {
    h.card_in(ZoneKind::Stack, P1, Card::Creature(3, 3))
}

fn mctx(spells: &[ObjectId], onto: &[ObjectId]) -> EvalContext {
    bind(cx(P1, spells), "t", ro(onto))
}

/// S12 (REQ-DSL-010, REQ-DSL-011, CR 702.140c, CR 702.140d, CR 731.2b): a legal target: the
/// controller is asked YES_NO "on top?", then `merge`, then `Mutated` with merge's id; no
/// ZoneChange.
#[test]
fn s12_mutate_legal_target_merges_req_dsl_010_req_dsl_011_cr_702_140c_cr_731_2b() {
    for (answer, on_top) in [(yes(), true), (no(), false)] {
        let mut h = SHost::new();
        let t = h.creature(P1);
        let s = spell(&mut h);
        let r = srun_with(h, &mctx(&[s], &[t]), &mutate(), &[answer]).ok();
        assert!(is_yes_no(&r.requests[0]));
        assert_eq!(r.requests[0].chooser, P1);
        let fresh = ObjectId::new(FRESH_BASE);
        assert_eq!(
            r.calls(),
            vec![
                Call::Merge(s, t, on_top, fresh),
                Call::Action(KeywordAction::Mutated { object: fresh }),
            ]
        );
        assert!(
            zcs(&r.events()).is_empty(),
            "CR 731.2b: a merge is not entering"
        );
    }
}

/// S12 (REQ-DSL-010, CR 702.140b): an illegal target (gone, off the battlefield, not a
/// creature, a Human, a different owner, phased out) or no target: no choice, no merge, and
/// the spell is put onto the battlefield under its controller's control.
#[test]
fn s12_mutate_illegal_target_enters_as_creature_req_dsl_010_cr_702_140b() {
    type Setup = fn(&mut SHost) -> Vec<ObjectId>;
    let cases: Vec<(&str, Setup)> = vec![
        ("gone", |h| {
            let t = h.creature(P1);
            h.kill(t, ZoneKind::Graveyard);
            vec![t]
        }),
        ("graveyard", |h| {
            vec![h.card_in(ZoneKind::Graveyard, P1, Card::Creature(2, 2))]
        }),
        ("not a creature", |h| vec![h.perm(P1, Card::Artifact)]),
        ("human", |h| {
            let t = h.creature(P1);
            h.add_subtype(t, "Human");
            vec![t]
        }),
        ("different owner", |h| {
            vec![h.perm_ctl(P2, P1, Card::Creature(2, 2))]
        }),
        ("phased out", |h| {
            let t = h.creature(P1);
            h.phased.insert(t);
            vec![t]
        }),
        ("no target", |_| vec![]),
    ];
    for (what, setup) in cases {
        let mut h = SHost::new();
        let onto = setup(&mut h);
        let s = spell(&mut h);
        let r = srun(h, &mctx(&[s], &onto), &mutate()).ok();
        assert_eq!(
            r.batches(),
            vec![vec![zc(s, bf_req(false, P1), ZoneChangeCause::Other)]],
            "{what}"
        );
        assert!(
            !r.calls().iter().any(|c| matches!(
                c,
                Call::Merge(..) | Call::Action(KeywordAction::Mutated { .. })
            )),
            "{what}: {:?}",
            r.calls()
        );
        assert_eq!(
            r.after.zone_kind_of(s),
            Some(ZoneKind::Battlefield),
            "{what}"
        );
    }
}

/// S12 (REQ-DSL-010, CR 609.3): `objects` selecting nothing or two objects: nothing happens.
#[test]
fn s12_mutate_needs_exactly_one_spell_req_dsl_010_cr_609_3() {
    let mut h = SHost::new();
    let t = h.creature(P1);
    let s1 = spell(&mut h);
    let s2 = spell(&mut h);
    for spells in [vec![], vec![s1, s2]] {
        let r = srun(h.clone(), &mctx(&spells, &[t]), &mutate()).ok();
        r.assert_nothing_done();
    }
}

// ---------------------------------------------------------------------------------------------
// S13 MANIFEST / CLOAK
// ---------------------------------------------------------------------------------------------

/// The three keyword-specific parts of MANIFEST and CLOAK.
fn manifest_kinds() -> [(Instruction, &'static str, bool); 2] {
    [
        (
            Instruction::Manifest {
                shuffled: false,
                tapped: false,
                objects: x(),
                player: None,
            },
            "MANIFEST",
            false,
        ),
        (
            Instruction::Cloak {
                player: None,
                shuffled: false,
                tapped: false,
                objects: x(),
            },
            "CLOAK",
            true,
        ),
    ]
}

fn noted(cloak: bool, object: ObjectId, player: PlayerId) -> Call {
    Call::Action(if cloak {
        KeywordAction::Cloaked { object, player }
    } else {
        KeywordAction::Manifested { object, player }
    })
}

/// S13 (REQ-DSL-010, REQ-OBJ-003, CR 701.40a, CR 701.40e, CR 701.58a, CR 701.58e): one
/// face-down battlefield ZoneChange batch per card, in selector order; after each, the profile
/// and the keyword action on the new id.
#[test]
fn s13_manifest_and_cloak_one_at_a_time_req_dsl_010_req_obj_003_cr_701_40e_cr_701_58e() {
    for (i, profile, cloak) in manifest_kinds() {
        let mut h = SHost::new();
        let lib =
            h.h.library(P1, &[Card::Creature(2, 2), Card::Land, Card::Artifact]);
        let (c1, c2) = (lib[0], lib[1]);
        let r = srun(h, &cx(P1, &[c1, c2]), &i).ok();
        let bf = bf_req(true, P1);
        assert_eq!(
            r.batches(),
            vec![
                vec![zc(c1, bf, ZoneChangeCause::Other)],
                vec![zc(c2, bf, ZoneChangeCause::Other)],
            ],
            "{profile}"
        );
        let n1 = r.after.now(c1).expect("c1");
        let n2 = r.after.now(c2).expect("c2");
        assert_eq!(r.after.zone_kind_of(c1), Some(ZoneKind::Battlefield));
        assert!(r.after.is_face_down(n1) && r.after.is_face_down(n2));
        assert_eq!(
            r.calls(),
            vec![
                Call::Profile(n1, profile.to_string()),
                noted(cloak, n1, P1),
                Call::Profile(n2, profile.to_string()),
                noted(cloak, n2, P1),
            ],
            "{profile}"
        );
        assert_eq!(
            r.batch_positions(),
            vec![0, 2],
            "{profile}: one card at a time"
        );
    }
}

/// S13 (REQ-DSL-010, CR 701.40f, CR 701.58f): a card kept from entering stays in its zone,
/// gets no profile and no action; the next card is still done.
#[test]
fn s13_manifest_prohibited_card_stays_req_dsl_010_cr_701_40f_cr_701_58f() {
    for (i, profile, cloak) in manifest_kinds() {
        let mut h = SHost::new();
        let lib = h.h.library(P1, &[Card::Creature(2, 2), Card::Land]);
        let (c1, c2) = (lib[0], lib[1]);
        let matcher = EventMatcher {
            affected_object: Some(c1),
            ..m(BusEventKind::ZoneChange)
        };
        h.h.register(fx(1, matcher, Action::Skip));
        let r = srun(h, &cx(P1, &[c1, c2]), &i).ok();
        assert_eq!(
            r.after.zone_kind_of(c1),
            Some(ZoneKind::Library),
            "{profile}"
        );
        assert_eq!(r.after.now(c1), Some(c1));
        assert!(
            !r.after.is_face_down(c1),
            "CR 701.40f: characteristics unmodified"
        );
        let n2 = r.after.now(c2).expect("c2");
        assert_eq!(r.after.zone_kind_of(c2), Some(ZoneKind::Battlefield));
        assert_eq!(
            r.calls(),
            vec![Call::Profile(n2, profile.to_string()), noted(cloak, n2, P1)],
            "{profile}"
        );
    }
}

/// S13 (REQ-DSL-010, CR 609.3): nothing selected (an empty library), or cards already on the
/// battlefield or the stack: no event, no call.
#[test]
fn s13_manifest_nothing_or_wrong_zone_req_dsl_010_cr_609_3() {
    for (i, profile, _) in manifest_kinds() {
        let mut h = SHost::new();
        let bf = h.creature(P1);
        let st = h.card_in(ZoneKind::Stack, P1, Card::Creature(2, 2));
        let r = srun(h.clone(), &cx(P1, &[]), &i).ok();
        r.assert_nothing_done();
        let r = srun(h, &cx(P1, &[bf, st]), &i).ok();
        assert!(r.batches().is_empty(), "{profile}");
        assert!(r.calls().is_empty(), "{profile}: {:?}", r.calls());
    }
}

// ---------------------------------------------------------------------------------------------
// S14 / S15 EXPLORE
// ---------------------------------------------------------------------------------------------

fn explore() -> Instruction {
    Instruction::Explore { objects: x() }
}

fn explored(object: ObjectId, controller: PlayerId) -> KeywordAction {
    KeywordAction::Explored { object, controller }
}

fn connived(object: ObjectId, controller: PlayerId) -> KeywordAction {
    KeywordAction::Connived { object, controller }
}

/// The APNAP board: A and C controlled by P1, B by P2; both libraries hold lands only.
fn apnap_board(active: PlayerId) -> (SHost, ObjectId, ObjectId, ObjectId) {
    let mut h = SHost::two(active, 0xA9A9);
    h.h.library(P1, &[Card::Land, Card::Land, Card::Land]);
    h.h.library(P2, &[Card::Land, Card::Land, Card::Land]);
    let a = h.creature(P1);
    let b = h.creature(P2);
    let c = h.creature(P1);
    (h, a, b, c)
}

/// Drives `i` over A, B, C: the order question (candidates A and C) is answered with
/// `first`; any other OBJECTS question with its first candidate; YES_NO with no.
fn apnap_run(h: SHost, i: &Instruction, objs: [ObjectId; 3], first: ObjectId) -> SRun {
    let [a, _, c] = objs;
    let mut order_questions = 0;
    let r = sdrive(h, &cx(P1, &objs), i, |_, req| {
        if is_yes_no(req) {
            return no();
        }
        let cands = candidates(req);
        if cands == vec![a, c] {
            order_questions += 1;
            objects_req(req, P1, 1, 1);
            pick(&[first])
        } else {
            pick(&cands[..1])
        }
    });
    assert_eq!(
        order_questions, 1,
        "exactly one order question (P1's two permanents)"
    );
    r.ok()
}

/// S14 (REQ-DSL-010, REQ-DSL-011, CR 701.44d): P2 active: B explores first; then P1 chooses
/// between A and C; the other explores last with no question. Both choices.
#[test]
fn s14_explore_apnap_p2_active_req_dsl_010_req_dsl_011_cr_701_44d() {
    for pick_first in [0, 1] {
        let (h, a, b, c) = apnap_board(P2);
        let (first, second) = if pick_first == 0 { (a, c) } else { (c, a) };
        let r = apnap_run(h, &explore(), [a, b, c], first);
        assert_eq!(r.requests.len(), 1, "only the order question");
        assert_eq!(
            r.actions(),
            vec![explored(b, P2), explored(first, P1), explored(second, P1)]
        );
    }
}

/// S14 (REQ-DSL-010, REQ-DSL-011, CR 701.44d): P1 active: P1 chooses first; B explores last.
#[test]
fn s14_explore_apnap_p1_active_req_dsl_010_req_dsl_011_cr_701_44d() {
    for pick_first in [0, 1] {
        let (h, a, b, c) = apnap_board(P1);
        let (first, second) = if pick_first == 0 { (a, c) } else { (c, a) };
        let r = apnap_run(h, &explore(), [a, b, c], first);
        assert_eq!(
            r.actions(),
            vec![explored(first, P1), explored(second, P1), explored(b, P2)]
        );
        // Each explore puts its land into its controller's hand.
        let hands: Vec<ZoneKind> = zcs(&r.events()).iter().map(|(_, q, _)| q.to).collect();
        assert_eq!(hands, vec![ZoneKind::Hand; 3]);
    }
}

/// S14 (REQ-DSL-011, CR 701.44d): a player with exactly one explorer is not asked.
#[test]
fn s14_explore_single_explorer_per_player_not_asked_req_dsl_011_cr_701_44d() {
    let (h, a, b, _) = apnap_board(P2);
    let r = srun(h, &cx(P1, &[a, b]), &explore()).ok();
    assert_eq!(r.actions(), vec![explored(b, P2), explored(a, P1)]);
}

/// One explorer A of P1 over a library `lib` (top first); returns host, A, library ids.
fn explore_board(lib: &[Card]) -> (SHost, ObjectId, Vec<ObjectId>) {
    let mut h = SHost::new();
    let ids = h.h.library(P1, lib);
    let a = h.creature(P1);
    (h, a, ids)
}

/// S15 (REQ-DSL-010, REQ-EVENT-001, CR 701.44a, CR 701.44b): a land on top is revealed to all
/// and put into the hand; no counter; `Explored` last. The next card stays unrevealed (R12).
#[test]
fn s15_explore_land_req_dsl_010_req_event_001_cr_701_44a_cr_701_44b() {
    let (h, a, lib) = explore_board(&[Card::Land, Card::Creature(1, 1)]);
    let r = srun(h, &cx(P1, &[a]), &explore()).ok();
    assert_eq!(
        r.events(),
        vec![zc(lib[0], to(ZoneKind::Hand), ZoneChangeCause::Other)]
    );
    let land = r.after.now(lib[0]).expect("land");
    assert_eq!(r.after.zone_kind_of(lib[0]), Some(ZoneKind::Hand));
    assert_eq!(
        r.after.known_to(land),
        BTreeSet::from([P1, P2]),
        "revealed to all"
    );
    assert!(r.after.known_to(lib[1]).is_empty(), "R12: not revealed");
    assert_eq!(r.after.counter(a, PLUS), 0);
    r.assert_action_last(&explored(a, P1));
}

/// S15 (REQ-DSL-010, REQ-DSL-011, CR 701.44a): a nonland: the counter first, then YES_NO by
/// P1: yes puts it into the graveyard, no leaves it on top (revealed).
#[test]
fn s15_explore_nonland_graveyard_or_keep_req_dsl_010_req_dsl_011_cr_701_44a() {
    // yes: graveyard.
    let (h, a, lib) = explore_board(&[Card::Creature(1, 1), Card::Land]);
    let r = sdrive(h, &cx(P1, &[a]), &explore(), |_, req| {
        assert!(is_yes_no(req));
        assert_eq!(req.chooser, P1);
        yes()
    })
    .ok();
    assert_eq!(r.requests.len(), 1);
    assert_eq!(
        r.events(),
        vec![
            plus(a),
            zc(lib[0], to(ZoneKind::Graveyard), ZoneChangeCause::Other)
        ]
    );
    assert_eq!(r.after.counter(a, PLUS), 1);
    assert_eq!(r.after.zone_kind_of(lib[0]), Some(ZoneKind::Graveyard));
    r.assert_action_last(&explored(a, P1));
    // no: stays on top, revealed.
    let (h, a, lib) = explore_board(&[Card::Creature(1, 1), Card::Land]);
    let r = srun_with(h, &cx(P1, &[a]), &explore(), &[no()]).ok();
    assert_eq!(r.events(), vec![plus(a)]);
    assert_eq!(
        r.after.contents(ZoneId::Library(P1))[0],
        lib[0],
        "still on top"
    );
    assert_eq!(r.after.known_to(lib[0]), BTreeSet::from([P1, P2]));
    assert!(r.after.known_to(lib[1]).is_empty(), "R12");
    r.assert_action_last(&explored(a, P1));
}

/// S15 (REQ-DSL-010, CR 701.44a, CR 701.44b): an empty library: nothing revealed, the counter
/// is still added, no question; `Explored` last.
#[test]
fn s15_explore_empty_library_req_dsl_010_cr_701_44a_cr_701_44b() {
    let (h, a, _) = explore_board(&[]);
    let r = srun(h, &cx(P1, &[a]), &explore()).ok();
    assert_eq!(r.events(), vec![plus(a)]);
    r.assert_action_last(&explored(a, P1));
}

/// S15 (REQ-DSL-010, CR 701.44c, CR 701.44b): the explorer is gone: last known information
/// names it and its controller; no counter; the reveal and zone parts still happen.
#[test]
fn s15_explore_gone_explorer_req_dsl_010_cr_701_44c_cr_701_44b() {
    // land
    let (mut h, a, lib) = explore_board(&[Card::Land]);
    h.kill(a, ZoneKind::Graveyard);
    let r = srun(h, &cx(P1, &[a]), &explore()).ok();
    assert_eq!(
        r.events(),
        vec![zc(lib[0], to(ZoneKind::Hand), ZoneChangeCause::Other)]
    );
    r.assert_action_last(&explored(a, P1));
    // nonland: yes -> graveyard, no counter.
    let (mut h, a, lib) = explore_board(&[Card::Creature(1, 1)]);
    h.kill(a, ZoneKind::Graveyard);
    let r = srun_with(h.clone(), &cx(P1, &[a]), &explore(), &[yes()]).ok();
    assert_eq!(
        r.events(),
        vec![zc(lib[0], to(ZoneKind::Graveyard), ZoneChangeCause::Other)]
    );
    r.assert_action_last(&explored(a, P1));
    // nonland: no -> stays, no event at all.
    let r = srun_with(h, &cx(P1, &[a]), &explore(), &[no()]).ok();
    assert!(r.events().is_empty());
    assert_eq!(r.after.known_to(lib[0]), BTreeSet::from([P1, P2]));
    r.assert_action_last(&explored(a, P1));
}

// ---------------------------------------------------------------------------------------------
// S16 CONNIVE
// ---------------------------------------------------------------------------------------------

fn connive() -> Instruction {
    Instruction::Connive {
        n: None,
        objects: x(),
    }
}

/// S16 (REQ-DSL-010, REQ-DSL-011, CR 701.50c): several connivers in APNAP order, both active
/// players, both choices for P1.
#[test]
fn s16_connive_apnap_both_seats_req_dsl_010_req_dsl_011_cr_701_50c() {
    for active in [P1, P2] {
        for pick_first in [0, 1] {
            let (h, a, b, c) = apnap_board(active);
            let (first, second) = if pick_first == 0 { (a, c) } else { (c, a) };
            let r = apnap_run(h, &connive(), [a, b, c], first);
            let want = if active == P2 {
                vec![connived(b, P2), connived(first, P1), connived(second, P1)]
            } else {
                vec![connived(first, P1), connived(second, P1), connived(b, P2)]
            };
            assert_eq!(r.actions(), want, "active {active:?}");
            let draws: Vec<PlayerId> = r
                .events()
                .iter()
                .filter_map(|e| match e {
                    GameEvent::Draw { player } => Some(*player),
                    _ => None,
                })
                .collect();
            let want_draws = if active == P2 {
                vec![P2, P1, P1]
            } else {
                vec![P1, P1, P2]
            };
            assert_eq!(draws, want_draws);
        }
    }
}

/// One conniver A of P1 over a library `lib` (top first); P1's hand holds one `held` card
/// (so the discard after the draw is a real choice between two cards).
fn connive_board(lib: &[Card], held: Card) -> (SHost, ObjectId, Vec<ObjectId>, ObjectId) {
    let (mut h, a, ids) = explore_board(lib);
    let kept = h.card_in(ZoneKind::Hand, P1, held);
    (h, a, ids, kept)
}

/// Runs one connive, discarding the card drawn from `drawn` (its library id); checks the
/// question's shape (OBJECTS, min 1, max 1, chooser P1, candidates = the whole hand). Returns
/// the run and the drawn card's hand id.
fn connive_one(h: SHost, a: ObjectId, drawn: ObjectId, kept: ObjectId) -> (SRun, ObjectId) {
    let card = h.h.card_of(drawn);
    let mut hid = None;
    let r = sdrive(h, &cx(P1, &[a]), &connive(), |_, req| {
        objects_req(req, P1, 1, 1);
        let cands = candidates(req);
        assert_eq!(cands.len(), 2, "the whole hand: {cands:?}");
        assert!(cands.contains(&kept));
        let d = *cands.iter().find(|o| **o != kept).expect("drawn card");
        hid = Some(d);
        pick(&[d])
    })
    .ok();
    let hid = hid.expect("the discard question was asked");
    assert_eq!(
        r.after.h.card_of(hid),
        card,
        "the candidate is the drawn card"
    );
    (r, hid)
}

/// S16 (REQ-DSL-010, REQ-DSL-011, CR 701.50a, CR 701.50f): draw (one-event batch), discard
/// choice over the hand, discard (cause Discard), a nonland gives a counter; `Connived` last.
#[test]
fn s16_connive_nonland_discard_counter_req_dsl_010_req_dsl_011_cr_701_50a_cr_701_50f() {
    let (h, a, lib, kept) = connive_board(&[Card::Creature(1, 1)], Card::Land);
    let (r, hid) = connive_one(h, a, lib[0], kept);
    assert_eq!(r.requests.len(), 1);
    assert_eq!(r.batches()[0], vec![GameEvent::Draw { player: P1 }]);
    assert_eq!(
        r.events()[1..].to_vec(),
        vec![
            zc(hid, to(ZoneKind::Graveyard), ZoneChangeCause::Discard),
            plus(a)
        ]
    );
    assert_eq!(r.after.counter(a, PLUS), 1);
    assert_eq!(r.after.zone_kind_of(kept), Some(ZoneKind::Hand));
    r.assert_action_last(&connived(a, P1));
}

/// S16 (REQ-DSL-010, CR 701.50a): a land discard gives no counter.
#[test]
fn s16_connive_land_discard_no_counter_req_dsl_010_cr_701_50a() {
    let (h, a, lib, kept) = connive_board(&[Card::Land], Card::Creature(1, 1));
    let (r, hid) = connive_one(h, a, lib[0], kept);
    assert_eq!(
        r.events(),
        vec![
            GameEvent::Draw { player: P1 },
            zc(hid, to(ZoneKind::Graveyard), ZoneChangeCause::Discard)
        ]
    );
    assert_eq!(r.after.counter(a, PLUS), 0);
    r.assert_action_last(&connived(a, P1));
}

/// S16 (REQ-DSL-010, CR 608.2d, CR 701.50f): an empty library and hand: the draw is still
/// attempted; no question, no discard, no counter; `Connived` still noted.
#[test]
fn s16_connive_empty_hand_req_dsl_010_cr_608_2d_cr_701_50f() {
    let (h, a, _) = explore_board(&[]);
    let r = srun(h, &cx(P1, &[a]), &connive()).ok();
    assert_eq!(r.batches(), vec![vec![GameEvent::Draw { player: P1 }]]);
    assert_eq!(r.after.counter(a, PLUS), 0);
    r.assert_action_last(&connived(a, P1));
}

/// S16 (REQ-DSL-010, CR 701.50b, CR 701.50f): a gone conniver: the draw and the discard still
/// happen; no counter.
#[test]
fn s16_connive_gone_conniver_req_dsl_010_cr_701_50b_cr_701_50f() {
    let (mut h, a, lib, kept) = connive_board(&[Card::Creature(1, 1)], Card::Land);
    h.kill(a, ZoneKind::Graveyard);
    let (r, hid) = connive_one(h, a, lib[0], kept);
    assert_eq!(
        r.events(),
        vec![
            GameEvent::Draw { player: P1 },
            zc(hid, to(ZoneKind::Graveyard), ZoneChangeCause::Discard)
        ]
    );
    r.assert_action_last(&connived(a, P1));
}

/// S16 (REQ-DSL-010, CR 701.50a): with one card in hand after the draw there is nothing to
/// choose: it is discarded without a question (the sibling DISCARD convention; DECISIONS).
#[test]
fn s16_connive_single_card_hand_discards_it_req_dsl_010_cr_701_50a() {
    let (h, a, lib) = explore_board(&[Card::Creature(1, 1)]);
    let r = srun(h, &cx(P1, &[a]), &connive()).ok();
    let evs = r.events();
    assert_eq!(evs[0], GameEvent::Draw { player: P1 });
    let moves = zcs(&evs);
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].2, ZoneChangeCause::Discard);
    assert_eq!(r.after.h.card_of(moves[0].0), r.after.h.card_of(lib[0]));
    assert_eq!(evs.last(), Some(&plus(a)));
    r.assert_action_last(&connived(a, P1));
}

// ---------------------------------------------------------------------------------------------
// S17 DISCOVER
// ---------------------------------------------------------------------------------------------

fn discover(n: i64) -> Instruction {
    Instruction::Discover { n: lit(n) }
}

fn nonland(mv: i64) -> (Card, i64) {
    (Card::Creature(1, 1), mv)
}

const LAND: (Card, i64) = (Card::Land, 0);

/// The cards of every ZoneChange to the library bottom in `r`, in order; checks each is a
/// one-event batch.
fn bottom_moves(r: &SRun) -> Vec<CardId> {
    let mut out = Vec::new();
    for b in r.batches() {
        let bottoms: Vec<_> = zcs(&b)
            .into_iter()
            .filter(|(_, q, _)| q.to == ZoneKind::Library && q.position == ZPos::Bottom)
            .collect();
        if !bottoms.is_empty() {
            assert_eq!(b.len(), 1, "one ZoneChange per bottom batch: {b:?}");
            out.push(r.after.h.card_of(bottoms[0].0));
        }
    }
    out
}

/// The exile batches of `r`: each a one-event ZoneChange to exile with cause Exile; returns
/// the cards in order.
fn exile_moves(r: &SRun) -> Vec<CardId> {
    let mut out = Vec::new();
    for b in r.batches() {
        let ex: Vec<_> = zcs(&b)
            .into_iter()
            .filter(|(_, q, _)| q.to == ZoneKind::Exile)
            .collect();
        if !ex.is_empty() {
            assert_eq!(b.len(), 1, "one exile per batch: {b:?}");
            assert_eq!(ex[0].2, ZoneChangeCause::Exile);
            out.push(r.after.h.card_of(ex[0].0));
        }
    }
    out
}

fn cards(h: &SHost, ids: &[ObjectId]) -> Vec<CardId> {
    ids.iter().map(|o| h.h.card_of(*o)).collect()
}

/// The S17 library: [land, nonland MV 5, nonland MV 2, land, nonland MV 1].
fn s17_board(seed: u64) -> (SHost, Vec<ObjectId>) {
    let mut h = SHost::two(P1, seed);
    let lib = h.library_mv(P1, &[LAND, nonland(5), nonland(2), LAND, nonland(1)]);
    (h, lib)
}

/// The `Discovered` action of `r`, which must be the last call.
fn discovered_card(r: &SRun) -> Option<CardId> {
    match r.calls().last() {
        Some(Call::Action(KeywordAction::Discovered { player, discovered })) => {
            assert_eq!(*player, P1);
            assert!(
                r.batch_positions().iter().all(|p| *p < r.calls().len()),
                "Discovered after every batch"
            );
            discovered.map(|o| r.after.h.card_of(o))
        }
        other => panic!("expected Discovered last, got {other:?}"),
    }
}

/// S17 (REQ-DSL-010, REQ-DSL-011, CR 701.57a, CR 701.57c): exile one at a time until the MV 2
/// card; yes and a successful free cast: the hit is not put into the hand; the other two go to
/// the bottom in PRNG order; `Discovered` with the hit last.
#[test]
fn s17_discover_cast_req_dsl_010_req_dsl_011_cr_701_57a_cr_701_57c() {
    let (h, lib) = s17_board(0xD15C);
    let r = sdrive(h.clone(), &ctx(P1), &discover(3), |_, req| {
        assert!(is_yes_no(req));
        assert_eq!(req.chooser, P1);
        yes()
    })
    .ok();
    assert_eq!(r.requests.len(), 1);
    assert_eq!(exile_moves(&r), cards(&h, &lib[..3]));
    let hit = r.after.now(lib[2]).expect("hit");
    assert_eq!(r.after.zone_kind_of(lib[2]), Some(ZoneKind::Exile));
    assert!(r.calls().contains(&Call::Cast(P1, hit, 3)));
    assert!(
        !zcs(&r.events())
            .iter()
            .any(|(_, q, _)| q.to == ZoneKind::Hand),
        "a cast hit is not put into the hand"
    );
    let bottoms = bottom_moves(&r);
    let mut sorted = bottoms.clone();
    sorted.sort();
    let mut want = cards(&h, &[lib[0], lib[1]]);
    want.sort();
    assert_eq!(
        sorted, want,
        "every other exiled card exactly once, not the hit"
    );
    assert!(
        r.after.h.random_calls.len() > h.h.random_calls.len(),
        "the order comes from the host PRNG"
    );
    assert_eq!(discovered_card(&r), Some(h.h.card_of(lib[2])));
    // Same seed, same order.
    let r2 = sdrive(h, &ctx(P1), &discover(3), |_, _| yes()).ok();
    assert_eq!(bottom_moves(&r2), bottoms);
    assert_eq!(r2.batches(), r.batches());
}

/// S17 (REQ-DSL-010, CR 701.57a): a failed free cast or a "no": the hit goes to the hand
/// (cause Other), before the bottom moves.
#[test]
fn s17_discover_not_cast_goes_to_hand_req_dsl_010_cr_701_57a() {
    for (answer, cast_ok, cast_called) in [(yes(), false, true), (no(), true, false)] {
        let (mut h, lib) = s17_board(0xD15D);
        h.cast_ok = cast_ok;
        let r = srun_with(h.clone(), &ctx(P1), &discover(3), &[answer]).ok();
        assert_eq!(exile_moves(&r), cards(&h, &lib[..3]));
        let casts: Vec<Call> = r
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Cast(..)))
            .collect();
        assert_eq!(casts.len(), usize::from(cast_called));
        let evs = r.events();
        let moves = zcs(&evs);
        let hand_at = moves
            .iter()
            .position(|(_, q, c)| q.to == ZoneKind::Hand && *c == ZoneChangeCause::Other)
            .expect("the hit goes to the hand");
        assert_eq!(r.after.h.card_of(moves[hand_at].0), h.h.card_of(lib[2]));
        let first_bottom = moves
            .iter()
            .position(|(_, q, _)| q.position == ZPos::Bottom && q.to == ZoneKind::Library)
            .expect("bottom moves");
        assert!(hand_at < first_bottom, "hand before the bottom moves");
        assert_eq!(r.after.zone_kind_of(lib[2]), Some(ZoneKind::Hand));
        assert_eq!(bottom_moves(&r).len(), 2);
        assert_eq!(discovered_card(&r), Some(h.h.card_of(lib[2])));
    }
}

/// S17 (REQ-DSL-010, CR 701.57a, CR 701.57b, CR 701.57c): no hit: the whole library is
/// exiled one at a time, no question, no cast, everything goes to the bottom; `Discovered`
/// with None.
#[test]
fn s17_discover_no_hit_req_dsl_010_cr_701_57a_cr_701_57b_cr_701_57c() {
    let mut h = SHost::two(P1, 0xD15E);
    let lib = h.library_mv(P1, &[LAND, nonland(5), LAND, nonland(4)]);
    let r = srun(h.clone(), &ctx(P1), &discover(3)).ok();
    assert_eq!(exile_moves(&r), cards(&h, &lib));
    assert!(!r.calls().iter().any(|c| matches!(c, Call::Cast(..))));
    assert!(
        !zcs(&r.events())
            .iter()
            .any(|(_, q, _)| q.to == ZoneKind::Hand)
    );
    let mut b = bottom_moves(&r);
    b.sort();
    let mut want = cards(&h, &lib);
    want.sort();
    assert_eq!(b, want);
    assert_eq!(discovered_card(&r), None);
}

/// S17 (REQ-DSL-010, CR 701.57a): N = 0 with a nonland MV 0 on top: it is the hit; nothing
/// remains for the bottom.
#[test]
fn s17_discover_zero_req_dsl_010_cr_701_57a() {
    let mut h = SHost::two(P1, 0xD15F);
    let lib = h.library_mv(P1, &[nonland(0), LAND]);
    let r = srun_with(h.clone(), &ctx(P1), &discover(0), &[no()]).ok();
    assert_eq!(exile_moves(&r), cards(&h, &lib[..1]));
    assert!(bottom_moves(&r).is_empty());
    assert_eq!(r.after.zone_kind_of(lib[0]), Some(ZoneKind::Hand));
    assert_eq!(r.after.zone_kind_of(lib[1]), Some(ZoneKind::Library));
    assert_eq!(discovered_card(&r), Some(h.h.card_of(lib[0])));
}

// ---------------------------------------------------------------------------------------------
// S18 BLIGHT
// ---------------------------------------------------------------------------------------------

/// S18 (REQ-DSL-010, REQ-DSL-011, CR 701.68a, CR 701.68c, CR 701.68d): one OBJECTS question
/// over P1's phased-in creatures; N -1/-1 counters on the chosen one; `Blighted` with it.
#[test]
fn s18_blight_req_dsl_010_req_dsl_011_cr_701_68a_cr_701_68d() {
    let mut h = SHost::new();
    let xx = h.creature(P1);
    let y = h.creature(P1);
    let z = h.creature(P1);
    h.phased.insert(z);
    h.creature(P2);
    h.perm(P1, Card::Artifact);
    for chosen in [xx, y] {
        let r = srun_with(
            h.clone(),
            &ctx(P1),
            &Instruction::Blight {
                n: lit(2),
                player: None,
            },
            &[pick(&[chosen])],
        )
        .ok();
        objects_req(&r.requests[0], P1, 1, 1);
        assert_eq!(candidates(&r.requests[0]), vec![xx, y]);
        assert_eq!(r.events(), vec![add_counters(chosen, MINUS, 2)]);
        assert_eq!(r.after.counter(chosen, MINUS), 2);
        r.assert_action_last(&KeywordAction::Blighted {
            player: P1,
            creature: Some(chosen),
        });
    }
}

/// S18 (REQ-DSL-010, CR 701.68b, CR 701.68d): no creature, or N <= 0: no question, no
/// counters; `Blighted` with None.
#[test]
fn s18_blight_impossible_req_dsl_010_cr_701_68b_cr_701_68d() {
    let mut none = SHost::new();
    none.creature(P2);
    let ph = none.creature(P1);
    none.phased.insert(ph);
    let mut some = SHost::new();
    some.creature(P1);
    for (h, n) in [(none, 2), (some.clone(), 0), (some, -1)] {
        let r = srun(
            h,
            &ctx(P1),
            &Instruction::Blight {
                n: lit(n),
                player: None,
            },
        )
        .ok();
        assert!(r.batches().is_empty());
        assert_eq!(
            r.calls(),
            vec![Call::Action(KeywordAction::Blighted {
                player: P1,
                creature: None
            })]
        );
    }
}

// ---------------------------------------------------------------------------------------------
// S19 WATERBEND
// ---------------------------------------------------------------------------------------------

fn wcost() -> Vec<CostAST> {
    vec![CostAST::PayLife { amount: lit(1) }]
}

fn waterbend() -> Instruction {
    Instruction::Waterbend { cost: wcost() }
}

/// P1: untapped creature a, untapped artifact b, untapped artifact g; tapped creature, phased
/// creature, untapped land; P2: creature.
fn water_board(generic: u32) -> (SHost, [ObjectId; 3]) {
    let mut h = SHost::new();
    let a = h.creature(P1);
    let b = h.perm(P1, Card::Artifact);
    let t = h.creature(P1);
    h.tap(t);
    let ph = h.creature(P1);
    h.phased.insert(ph);
    h.perm(P1, Card::Land);
    h.creature(P2);
    let g = h.perm(P1, Card::Artifact);
    h.generic = generic;
    (h, [a, b, g])
}

/// S19 (REQ-DSL-010, REQ-DSL-011, CR 701.67a, CR 701.67c, CR 701.26a): one OBJECTS question
/// (min 0, max G) over P1's untapped phased-in artifacts and creatures; the cost is paid once
/// with k tapped; then one Tap batch and `Waterbended`.
#[test]
fn s19_waterbend_tap_for_generic_req_dsl_010_req_dsl_011_cr_701_67a_cr_701_67c() {
    let (h, [a, b, g]) = water_board(2);
    let r = srun_with(h, &ctx(P1), &waterbend(), &[pick(&[a, b])]).ok();
    objects_req(&r.requests[0], P1, 0, 2);
    assert_eq!(candidates(&r.requests[0]), vec![a, b, g]);
    assert_eq!(
        r.batches(),
        vec![vec![
            GameEvent::Tap { object: a },
            GameEvent::Tap { object: b }
        ]]
    );
    let pay = r
        .call_index(|c| matches!(c, Call::Pay(..)))
        .expect("pay called");
    assert_eq!(r.calls()[pay], Call::Pay(P1, wcost(), 2));
    assert_eq!(
        r.calls()
            .iter()
            .filter(|c| matches!(c, Call::Pay(..)))
            .count(),
        1
    );
    assert!(r.batch_positions()[0] > pay, "paid before tapping");
    r.assert_action_last(&KeywordAction::Waterbended { player: P1 });
    assert!(r.after.tapped(a) && r.after.tapped(b) && !r.after.tapped(g));
}

/// S19 (REQ-DSL-010, CR 701.67a): the payment fails: no Tap event, no action.
#[test]
fn s19_waterbend_payment_fails_req_dsl_010_cr_701_67a() {
    let (mut h, [a, ..]) = water_board(2);
    h.pay_ok = false;
    let r = srun_with(h, &ctx(P1), &waterbend(), &[pick(&[a])]).ok();
    assert!(r.batches().is_empty());
    assert_eq!(r.calls(), vec![Call::Pay(P1, wcost(), 1)]);
    assert!(!r.after.tapped(a));
}

/// S19 (REQ-DSL-010, CR 701.67a, CR 701.67c): answering with no objects: paid with 0 tapped,
/// no Tap event; the waterbend still happened.
#[test]
fn s19_waterbend_zero_chosen_req_dsl_010_cr_701_67a_cr_701_67c() {
    let (h, _) = water_board(2);
    let r = srun_with(h, &ctx(P1), &waterbend(), &[pick(&[])]).ok();
    assert!(r.batches().is_empty());
    assert_eq!(r.non_action_calls(), vec![Call::Pay(P1, wcost(), 0)]);
    assert_eq!(r.actions(), vec![KeywordAction::Waterbended { player: P1 }]);
}

/// S19 (REQ-DSL-010, REQ-DSL-011, CR 701.67a): G == 0, or no candidates: no question.
#[test]
fn s19_waterbend_no_question_req_dsl_010_req_dsl_011_cr_701_67a() {
    let (h, _) = water_board(0);
    let r = srun(h, &ctx(P1), &waterbend()).ok();
    assert!(r.batches().is_empty());
    assert_eq!(r.non_action_calls(), vec![Call::Pay(P1, wcost(), 0)]);
    let mut h = SHost::new();
    h.creature(P2);
    h.generic = 3;
    let r = srun(h, &ctx(P1), &waterbend()).ok();
    assert!(r.batches().is_empty());
    assert_eq!(r.non_action_calls(), vec![Call::Pay(P1, wcost(), 0)]);
}
