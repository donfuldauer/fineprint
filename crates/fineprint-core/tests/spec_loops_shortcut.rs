// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for the optional-loop shortcut protocol, the mandatory different choice after a
//! shortened shortcut, fragmented loops, fast-forwarding and the tournament loop overlay
//! (REQ-LOOP-001 items 4 and 6; REQ-NET-003 `SHORTCUT_RESPONSE`; REQ-CORE-001; R12;
//! CR 733.1b, 733.1c, 733.2a, 733.2b, 733.2c, 733.3). Black-box: written from the work-item
//! brief only, against the public API of `fineprint_core::loops`.
//!
//! Nothing here names a real card (R5): choices are neutral `test.*` strings. Determinism
//! (R3): the only randomness is the fixed-seed integer [`Lcg`] below; every map is a
//! `BTreeMap`; no clock, no I/O, no environment.
//!
//! Nesting depth convention used here: a proposal "of depth d" is a single step wrapped in d
//! nested `Repeat` items (a flat list of steps has depth 0).

use fineprint_base::ids::PlayerId;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_core::loops::{
    FastForwardError, MAX_NESTING_DEPTH, PolicyViolation, RoundStatus, ShortcutCursor,
    ShortcutError, ShortcutItem, ShortcutOutcome, ShortcutProposal, ShortcutResponse,
    ShortcutRound, ShortcutStep, StateDelta, TournamentLoopPolicy, check_different_choice,
    fast_forward_iterative, fast_forward_linear, fragmented_loop_chooser, propose_shortcut,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// A fixed-seed 64-bit linear congruential generator (R3: tests' only randomness).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    /// Uniform-ish in `0..n` (n > 0).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// Uniform-ish in `lo..=hi`.
    fn range_i64(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
        let v = u128::from(self.next()) % span;
        (i128::from(lo) + v as i128) as i64
    }
}

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

/// Players 1..=n in turn order (player 1 is the active player).
fn players(n: u64) -> Vec<PlayerId> {
    (1..=n).map(p).collect()
}

fn step(player: PlayerId, choice: &str) -> ShortcutStep {
    ShortcutStep {
        player,
        choice: choice.to_owned(),
    }
}

fn st(player: PlayerId, choice: &str) -> ShortcutItem {
    ShortcutItem::Step(step(player, choice))
}

fn rep(count: u64, body: Vec<ShortcutItem>) -> ShortcutItem {
    ShortcutItem::Repeat { count, body }
}

fn cond(d: &str) -> ShortcutItem {
    ShortcutItem::Conditional {
        description: d.to_owned(),
    }
}

/// A single step wrapped in `depth` nested repeats (count 1 each).
fn nested(depth: usize) -> Vec<ShortcutItem> {
    let mut items = vec![st(p(1), "test.core")];
    for _ in 0..depth {
        items = vec![rep(1, items)];
    }
    items
}

/// Naive reference expansion (small cases only).
fn expand(items: &[ShortcutItem]) -> Vec<ShortcutStep> {
    let mut out = Vec::new();
    for it in items {
        match it {
            ShortcutItem::Step(s) => out.push(s.clone()),
            ShortcutItem::Repeat { count, body } => {
                let inner = expand(body);
                for _ in 0..*count {
                    out.extend(inner.iter().cloned());
                }
            }
            ShortcutItem::Conditional { .. } => panic!("reference expansion of a conditional"),
        }
    }
    out
}

/// A flat proposal of `len` steps whose owners cycle through `turn_order` (index i belongs to
/// `turn_order[i % len]`), choice text `test.c<i>`.
fn alternating(proposer: PlayerId, turn_order: &[PlayerId], len: u64) -> ShortcutProposal {
    let items = (0..len)
        .map(|i| {
            let who = turn_order[(i % turn_order.len() as u64) as usize];
            st(who, &format!("test.c{i}"))
        })
        .collect();
    propose_shortcut(proposer, items, None).expect("valid alternating proposal")
}

/// The responders expected for `proposer` in `turn_order`: the others, starting after the
/// proposer, wrapping (CR 733.2b).
fn expected_responders(turn_order: &[PlayerId], proposer: PlayerId) -> Vec<PlayerId> {
    let seat = turn_order.iter().position(|x| *x == proposer).unwrap();
    (1..turn_order.len())
        .map(|k| turn_order[(seat + k) % turn_order.len()])
        .collect()
}

/// Drives a round where the responder at position `who` answers with `resp` and everyone else
/// accepts; returns the outcome.
fn run_round(
    proposal: ShortcutProposal,
    turn_order: &[PlayerId],
    responses: &[ShortcutResponse],
) -> ShortcutOutcome {
    let proposer = proposal.proposer();
    let order = expected_responders(turn_order, proposer);
    let mut round = ShortcutRound::new(proposal, turn_order.to_vec()).expect("round");
    assert_eq!(order.len(), responses.len());
    let mut outcome = None;
    for (i, (who, resp)) in order.iter().zip(responses).enumerate() {
        assert_eq!(round.next_responder(), Some(*who));
        let status = round.respond(*who, dup(resp)).expect("valid response");
        if i + 1 < order.len() {
            assert_eq!(
                status,
                RoundStatus::Pending {
                    next_responder: order[i + 1]
                }
            );
        } else {
            match status {
                RoundStatus::Agreed(o) => outcome = Some(o),
                other => panic!("expected Agreed, got {other:?}"),
            }
        }
    }
    assert_eq!(round.next_responder(), None);
    outcome.expect("agreed")
}

/// A copy of a response built field by field (independent of whether the type is `Copy`).
fn dup(r: &ShortcutResponse) -> ShortcutResponse {
    match r {
        ShortcutResponse::Accept => ShortcutResponse::Accept,
        ShortcutResponse::Shorten { at_index } => ShortcutResponse::Shorten {
            at_index: *at_index,
        },
    }
}

fn map(pairs: &[(&str, i64)]) -> StateDelta {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

/// Applies `delta` to `state` once with checked addition over the union of keys.
fn apply_once(state: &StateDelta, delta: &StateDelta) -> Result<StateDelta, String> {
    let mut out = state.clone();
    for (k, d) in delta {
        let cur = out.get(k).copied().unwrap_or(0);
        let v = cur.checked_add(*d).ok_or_else(|| k.clone())?;
        out.insert(k.clone(), v);
    }
    Ok(out)
}

/// The union-of-keys start (missing = 0), i.e. the documented result for n = 0.
fn union_start(start: &StateDelta, delta: &StateDelta) -> StateDelta {
    let mut out = start.clone();
    for k in delta.keys() {
        out.entry(k.clone()).or_insert(0);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// 1. Proposal validation (REQ-LOOP-001 item 4; CR 733.2a)
// ---------------------------------------------------------------------------------------------

fn check_against_reference(items: Vec<ShortcutItem>) {
    let reference = expand(&items);
    let prop = propose_shortcut(p(1), items, None).expect("valid proposal");
    assert_eq!(prop.proposer(), p(1));
    assert_eq!(prop.total_len(), reference.len() as u64);
    for (i, s) in reference.iter().enumerate() {
        assert_eq!(prop.step_at(i as u64).as_ref(), Some(s), "index {i}");
    }
    assert_eq!(prop.step_at(reference.len() as u64), None);
    assert_eq!(prop.step_at(reference.len() as u64 + 1), None);
    assert_eq!(prop.step_at(u64::MAX), None);
}

/// REQ-LOOP-001 item 4, CR 733.2a: plain sequences, a loop repeated N times, multiple loops,
/// nested loops and a sequence crossing several turns expand exactly as a naive reference.
#[test]
fn proposal_shapes_match_reference_req_loop_001() {
    // CR 733.2a: a non-repetitive series of choices.
    check_against_reference(vec![
        st(p(1), "test.a"),
        st(p(2), "test.b"),
        st(p(1), "test.c"),
    ]);
    // CR 733.2a: a loop that repeats a specified number of times.
    check_against_reference(vec![rep(
        4,
        vec![st(p(1), "test.loop_a"), st(p(2), "test.loop_b")],
    )]);
    // CR 733.2a: multiple loops, with plain steps around them.
    check_against_reference(vec![
        st(p(1), "test.pre"),
        rep(3, vec![st(p(1), "test.x")]),
        st(p(2), "test.mid"),
        rep(2, vec![st(p(2), "test.y"), st(p(1), "test.z")]),
        st(p(1), "test.post"),
    ]);
    // CR 733.2a: nested loops.
    check_against_reference(vec![rep(
        3,
        vec![
            st(p(1), "test.outer"),
            rep(
                2,
                vec![st(p(2), "test.inner"), rep(2, vec![st(p(1), "test.deep")])],
            ),
            st(p(2), "test.outer_end"),
        ],
    )]);
    // CR 733.2a: a sequence that crosses multiple turns (3 turns x 10 steps).
    let mut turns = Vec::new();
    for t in 0..3u64 {
        let owner = p(1 + t % 2);
        let mut body = Vec::new();
        for s in 0..10u64 {
            let who = if s.is_multiple_of(2) {
                owner
            } else {
                p(2 - t % 2)
            };
            body.push(st(who, &format!("test.turn{t}.step{s}")));
        }
        turns.extend(body);
    }
    check_against_reference(turns.clone());
    // The same three turns expressed with a repeat per turn.
    check_against_reference(vec![
        rep(1, turns[0..10].to_vec()),
        rep(1, turns[10..20].to_vec()),
        rep(1, turns[20..30].to_vec()),
    ]);
    // The items are kept as proposed.
    let prop = propose_shortcut(p(2), vec![st(p(2), "test.a"), st(p(1), "test.b")], None).unwrap();
    assert_eq!(prop.proposer(), p(2));
    assert_eq!(prop.items().len(), 2);
}

/// REQ-LOOP-001 item 4, CR 733.2a: `Repeat { count: 0 }` contributes zero steps and is allowed
/// next to real steps; a sequence with zero expanded steps is `EmptySequence`.
#[test]
fn zero_repeats_and_empty_sequences_req_loop_001() {
    // CR 733.2a
    check_against_reference(vec![
        rep(0, vec![st(p(1), "test.never")]),
        st(p(1), "test.a"),
        rep(0, vec![st(p(2), "test.never2")]),
        rep(
            2,
            vec![rep(0, vec![st(p(1), "test.never3")]), st(p(2), "test.b")],
        ),
        rep(0, vec![]),
    ]);
    assert_eq!(
        propose_shortcut(p(1), vec![], None).err(),
        Some(ShortcutError::EmptySequence)
    );
    assert_eq!(
        propose_shortcut(p(1), vec![rep(0, vec![st(p(1), "test.a")])], None).err(),
        Some(ShortcutError::EmptySequence)
    );
    assert_eq!(
        propose_shortcut(p(1), vec![rep(5, vec![])], None).err(),
        Some(ShortcutError::EmptySequence)
    );
    assert_eq!(
        propose_shortcut(
            p(1),
            vec![rep(3, vec![rep(0, vec![st(p(1), "test.a")])])],
            None
        )
        .err(),
        Some(ShortcutError::EmptySequence)
    );
}

/// REQ-LOOP-001 item 4, CR 733.1b, CR 733.2a: a huge repeat answers `total_len` and `step_at`
/// arithmetically, without expanding the loop.
#[test]
fn huge_repeat_is_not_expanded_req_loop_001() {
    // CR 733.1b: the number of repetitions is determined without performing them.
    let items = vec![
        st(p(1), "test.start"),
        rep(
            1_000_000_000_000,
            vec![rep(1_000, vec![st(p(1), "test.a"), st(p(2), "test.b")])],
        ),
        st(p(2), "test.end"),
    ];
    let prop = propose_shortcut(p(1), items, None).unwrap();
    let total = 2 + 2 * 1_000u64 * 1_000_000_000_000;
    assert_eq!(prop.total_len(), total);
    assert_eq!(prop.step_at(0), Some(step(p(1), "test.start")));
    assert_eq!(prop.step_at(1), Some(step(p(1), "test.a")));
    assert_eq!(prop.step_at(2), Some(step(p(2), "test.b")));
    assert_eq!(prop.step_at(total - 2), Some(step(p(2), "test.b")));
    assert_eq!(prop.step_at(total - 3), Some(step(p(1), "test.a")));
    assert_eq!(prop.step_at(total - 1), Some(step(p(2), "test.end")));
    assert_eq!(prop.step_at(total), None);
    // A middle index: 1 + 2k is "a", 2 + 2k is "b".
    assert_eq!(
        prop.step_at(1 + 2 * 777_777_777_777),
        Some(step(p(1), "test.a"))
    );
    assert_eq!(
        prop.step_at(2 + 2 * 777_777_777_777),
        Some(step(p(2), "test.b"))
    );
    // u64::MAX steps fit exactly.
    let prop = propose_shortcut(p(1), vec![rep(u64::MAX, vec![st(p(1), "test.a")])], None).unwrap();
    assert_eq!(prop.total_len(), u64::MAX);
    assert_eq!(prop.step_at(u64::MAX - 1), Some(step(p(1), "test.a")));
    assert_eq!(prop.step_at(u64::MAX), None);
}

/// REQ-LOOP-001 item 4, CR 733.2a: an expanded length that does not fit u64 is
/// `LengthOverflow`, detected arithmetically.
#[test]
fn length_overflow_req_loop_001() {
    // CR 733.2a
    let cases = vec![
        vec![rep(u64::MAX, vec![st(p(1), "test.a"), st(p(2), "test.b")])],
        vec![rep(2, vec![rep(u64::MAX, vec![st(p(1), "test.a")])])],
        vec![
            rep(u64::MAX, vec![st(p(1), "test.a")]),
            rep(u64::MAX, vec![st(p(2), "test.b")]),
        ],
        vec![rep(u64::MAX, vec![st(p(1), "test.a")]), st(p(2), "test.b")],
        vec![rep(1 << 32, vec![rep(1 << 32, vec![st(p(1), "test.a")])])],
    ];
    for items in cases {
        assert_eq!(
            propose_shortcut(p(1), items, None).err(),
            Some(ShortcutError::LengthOverflow)
        );
    }
}

/// REQ-LOOP-001 item 4, CR 733.2a: a conditional action is rejected at every nesting position.
#[test]
fn conditional_actions_rejected_everywhere_req_loop_001() {
    // CR 733.2a: "It can't include conditional actions".
    let c = || cond("test.if_drawn_then_x");
    let cases: Vec<Vec<ShortcutItem>> = vec![
        vec![c()],
        vec![c(), st(p(1), "test.a")],
        vec![st(p(1), "test.a"), c()],
        vec![st(p(1), "test.a"), c(), st(p(2), "test.b")],
        vec![rep(3, vec![c()])],
        vec![rep(3, vec![st(p(1), "test.a"), c()])],
        vec![rep(0, vec![c()])],
        vec![rep(
            2,
            vec![rep(2, vec![rep(2, vec![st(p(1), "test.a"), c()])])],
        )],
        vec![
            st(p(1), "test.a"),
            rep(2, vec![st(p(2), "test.b")]),
            rep(4, vec![rep(1, vec![c()])]),
        ],
        vec![rep(
            u64::MAX,
            vec![st(p(1), "test.a"), st(p(1), "test.b"), c()],
        )],
    ];
    for (i, items) in cases.into_iter().enumerate() {
        assert_eq!(
            propose_shortcut(p(1), items, None).err(),
            Some(ShortcutError::ConditionalAction),
            "case {i}"
        );
    }
    // A conditional at each depth 0..=10 of a nest.
    for depth in 0..=10 {
        let mut items = vec![st(p(1), "test.a"), c()];
        for _ in 0..depth {
            items = vec![st(p(2), "test.b"), rep(2, items)];
        }
        assert_eq!(
            propose_shortcut(p(1), items, None).err(),
            Some(ShortcutError::ConditionalAction),
            "depth {depth}"
        );
    }
}

/// REQ-LOOP-001 item 4, CR 733.2a: nesting depth 64 is accepted, 65 is `NestingTooDeep`, and
/// a 10 000-deep nest returns an error without overflowing the stack.
#[test]
fn nesting_depth_limit_req_loop_001() {
    // CR 733.2a: nested loops are allowed up to the documented depth.
    assert_eq!(MAX_NESTING_DEPTH, 64);
    let ok = propose_shortcut(p(1), nested(64), None).unwrap();
    assert_eq!(ok.total_len(), 1);
    assert_eq!(ok.step_at(0), Some(step(p(1), "test.core")));
    assert_eq!(
        propose_shortcut(p(1), nested(65), None).err(),
        Some(ShortcutError::NestingTooDeep)
    );
    let deep = propose_shortcut(p(1), nested(10_000), None);
    assert!(deep.is_err());
    // A disabled policy does not change the engine limit.
    let lax = TournamentLoopPolicy::default();
    assert_eq!(
        propose_shortcut(p(1), nested(65), Some(&lax)).err(),
        Some(ShortcutError::NestingTooDeep)
    );
}

// ---------------------------------------------------------------------------------------------
// 2. Round in turn order (CR 733.2b, CR 733.2c; REQ-NET-003)
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b, CR 733.2c: for 2, 3 and 4 players and every
/// proposer seat, responders come in turn order after the proposer, and all accepting takes
/// the whole sequence.
#[test]
fn all_accept_every_seat_req_loop_001_req_net_003() {
    for n in 2..=4u64 {
        let order = players(n);
        for &proposer in &order {
            let prop = alternating(proposer, &order, 12);
            let expected = expected_responders(&order, proposer);
            // CR 733.2b: each other player, in turn order starting after the proposer.
            let mut round = ShortcutRound::new(prop, order.clone()).unwrap();
            let mut seen = Vec::new();
            while let Some(who) = round.next_responder() {
                seen.push(who);
                round.respond(who, ShortcutResponse::Accept).unwrap();
            }
            assert_eq!(seen, expected, "n={n} proposer={proposer:?}");
            assert!(!seen.contains(&proposer));
            // CR 733.2c: the shortcut is taken to the last proposed ending point.
            let outcome = run_round(
                alternating(proposer, &order, 12),
                &order,
                &vec![ShortcutResponse::Accept; (n - 1) as usize],
            );
            assert_eq!(outcome.end_index, 12);
            assert!(!outcome.shortened);
            assert_eq!(outcome.must_differ, None);
            assert_eq!(outcome.steps_to_take(), 12);
            assert_eq!(outcome.forbidden_choice(), None);
        }
    }
}

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b, CR 733.2c: a single Shorten by each possible
/// responder, for every player count and proposer seat.
#[test]
fn single_shorten_by_each_responder_req_loop_001_req_net_003() {
    for n in 2..=4u64 {
        let order = players(n);
        for &proposer in &order {
            let responders = expected_responders(&order, proposer);
            for (r, &responder) in responders.iter().enumerate() {
                for at in 0..12u64 {
                    let mut resps = vec![ShortcutResponse::Accept; responders.len()];
                    resps[r] = ShortcutResponse::Shorten { at_index: at };
                    let prop = alternating(proposer, &order, 12);
                    let expected_step = prop.step_at(at).unwrap();
                    if expected_step.player != responder {
                        let mut round = ShortcutRound::new(prop, order.clone()).unwrap();
                        for &earlier in &responders[..r] {
                            round.respond(earlier, ShortcutResponse::Accept).unwrap();
                        }
                        assert_eq!(
                            round.respond(responder, dup(&resps[r])),
                            Err(ShortcutError::WrongPlayer)
                        );
                        assert_eq!(round.next_responder(), Some(responder));
                        assert_eq!(round.current_end(), 12);
                        continue;
                    }
                    let outcome = run_round(prop, &order, &resps);
                    // CR 733.2b: the named place becomes the new ending point.
                    assert_eq!(outcome.end_index, at);
                    assert!(outcome.shortened);
                    assert_eq!(outcome.steps_to_take(), at);
                    // CR 733.2c: the player who now has priority must choose differently.
                    let md = outcome.must_differ.clone().expect("must differ");
                    assert_eq!(md.index, at);
                    assert_eq!(md.proposed, expected_step);
                    assert_eq!(md.player, expected_step.player);
                    assert_eq!(md.player, order[(at % n) as usize]);
                }
            }
        }
    }
}

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b: later responders can shorten further; a
/// Shorten that is not earlier than the current end is rejected and changes nothing.
#[test]
fn two_shortenings_req_loop_001_req_net_003() {
    let order = players(3);
    // First at 7 then at 2 -> end 2 (CR 733.2b: smallest ending point wins).
    let outcome = run_round(
        alternating(p(1), &order, 12),
        &order,
        &[
            ShortcutResponse::Shorten { at_index: 7 },
            ShortcutResponse::Shorten { at_index: 2 },
        ],
    );
    assert_eq!(outcome.end_index, 2);
    assert!(outcome.shortened);
    assert_eq!(outcome.must_differ.as_ref().unwrap().index, 2);

    // First at 4, then a Shorten at 8 is rejected; the round is unchanged.
    for proposer in order.clone() {
        let rs = expected_responders(&order, proposer);
        let actors = [proposer, rs[0], rs[1]];
        let mut round =
            ShortcutRound::new(alternating(proposer, &actors, 12), order.clone()).unwrap();
        assert_eq!(
            round
                .respond(rs[0], ShortcutResponse::Shorten { at_index: 4 })
                .unwrap(),
            RoundStatus::Pending {
                next_responder: rs[1]
            }
        );
        assert_eq!(
            round.respond(rs[1], ShortcutResponse::Shorten { at_index: 8 }),
            Err(ShortcutError::ShortenNotEarlier {
                at_index: 8,
                current_end: 4
            })
        );
        // Equal to the current end is not earlier either.
        assert_eq!(
            round.respond(rs[1], ShortcutResponse::Shorten { at_index: 4 }),
            Err(ShortcutError::ShortenNotEarlier {
                at_index: 4,
                current_end: 4
            })
        );
        assert_eq!(round.next_responder(), Some(rs[1]));
        // The same player can still respond validly.
        let prop = alternating(proposer, &actors, 12);
        match round.respond(rs[1], ShortcutResponse::Accept).unwrap() {
            RoundStatus::Agreed(o) => {
                assert_eq!(o.end_index, 4);
                assert!(o.shortened);
                let md = o.must_differ.unwrap();
                assert_eq!(md.index, 4);
                assert_eq!(md.proposed, prop.step_at(4).unwrap());
            }
            other => panic!("expected Agreed, got {other:?}"),
        }
    }
}

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b: reject out-of-bounds indices and the proposer’s initial decision.
#[test]
fn shorten_bounds_req_loop_001_req_net_003() {
    let order = players(2);
    let mut round = ShortcutRound::new(alternating(p(1), &order, 12), order.clone()).unwrap();
    assert_eq!(
        round.respond(p(2), ShortcutResponse::Shorten { at_index: 12 }),
        Err(ShortcutError::ShortenNotEarlier {
            at_index: 12,
            current_end: 12
        })
    );
    assert_eq!(
        round.respond(p(2), ShortcutResponse::Shorten { at_index: u64::MAX }),
        Err(ShortcutError::ShortenNotEarlier {
            at_index: u64::MAX,
            current_end: 12
        })
    );
    assert_eq!(round.next_responder(), Some(p(2)));
    assert_eq!(
        round.respond(p(2), ShortcutResponse::Shorten { at_index: 0 }),
        Err(ShortcutError::WrongPlayer)
    );
    assert_eq!(round.next_responder(), Some(p(2)));
    assert_eq!(round.current_end(), 12);
    match round
        .respond(p(2), ShortcutResponse::Shorten { at_index: 1 })
        .unwrap()
    {
        RoundStatus::Agreed(o) => {
            assert_eq!(o.end_index, 1);
            assert!(o.shortened);
            assert_eq!(o.steps_to_take(), 1);
            let md = o.must_differ.unwrap();
            assert_eq!(md.index, 1);
            assert_eq!(md.player, p(2));
            assert_eq!(md.proposed, step(p(2), "test.c1"));
        }
        other => panic!("expected Agreed, got {other:?}"),
    }
}

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b: out-of-turn, double responses and responses
/// after agreement are rejected without changing the round.
#[test]
fn rejected_responses_change_nothing_req_loop_001_req_net_003() {
    let order = players(4);
    let mut round = ShortcutRound::new(alternating(p(3), &order, 12), order.clone()).unwrap();
    // Responders: p4, p1, p2.
    assert_eq!(round.next_responder(), Some(p(4)));
    for wrong in [p(3), p(1), p(2)] {
        assert_eq!(
            round.respond(wrong, ShortcutResponse::Accept),
            Err(ShortcutError::OutOfTurn)
        );
        assert_eq!(
            round.respond(wrong, ShortcutResponse::Shorten { at_index: 1 }),
            Err(ShortcutError::OutOfTurn)
        );
    }
    assert!(round.respond(p(9), ShortcutResponse::Accept).is_err());
    assert_eq!(round.next_responder(), Some(p(4)));
    round.respond(p(4), ShortcutResponse::Accept).unwrap();
    // Double response by p4.
    assert_eq!(
        round.respond(p(4), ShortcutResponse::Shorten { at_index: 2 }),
        Err(ShortcutError::OutOfTurn)
    );
    assert_eq!(round.next_responder(), Some(p(1)));
    round
        .respond(p(1), ShortcutResponse::Shorten { at_index: 8 })
        .unwrap();
    // A rejected out-of-turn Shorten does not lower the end.
    assert_eq!(
        round.respond(p(3), ShortcutResponse::Shorten { at_index: 1 }),
        Err(ShortcutError::OutOfTurn)
    );
    let outcome = match round.respond(p(2), ShortcutResponse::Accept).unwrap() {
        RoundStatus::Agreed(o) => o,
        other => panic!("expected Agreed, got {other:?}"),
    };
    assert_eq!(outcome.end_index, 8);
    assert_eq!(round.next_responder(), None);
    // After agreement.
    for who in [p(1), p(2), p(3), p(4)] {
        assert_eq!(
            round.respond(who, ShortcutResponse::Accept),
            Err(ShortcutError::RoundFinished)
        );
        assert_eq!(
            round.respond(who, ShortcutResponse::Shorten { at_index: 0 }),
            Err(ShortcutError::RoundFinished)
        );
    }
    assert_eq!(round.next_responder(), None);

    // Two players: the single responder answers once, then the round is finished.
    let order = players(2);
    let mut round = ShortcutRound::new(alternating(p(2), &order, 4), order).unwrap();
    assert_eq!(round.next_responder(), Some(p(1)));
    assert!(matches!(
        round.respond(p(1), ShortcutResponse::Accept).unwrap(),
        RoundStatus::Agreed(_)
    ));
    assert_eq!(
        round.respond(p(1), ShortcutResponse::Accept),
        Err(ShortcutError::RoundFinished)
    );
}

/// REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b: `ShortcutRound::new` validates the turn order.
#[test]
fn round_construction_errors_req_loop_001_req_net_003() {
    let mk = |proposer| alternating(proposer, &players(3), 6);
    assert_eq!(
        ShortcutRound::new(mk(p(1)), vec![p(2), p(3)]).err(),
        Some(ShortcutError::ProposerNotInTurnOrder)
    );
    assert_eq!(
        ShortcutRound::new(mk(p(1)), vec![p(1), p(2), p(2)]).err(),
        Some(ShortcutError::DuplicatePlayer)
    );
    assert_eq!(
        ShortcutRound::new(mk(p(1)), vec![p(1)]).err(),
        Some(ShortcutError::TooFewPlayers)
    );
    assert!(ShortcutRound::new(mk(p(1)), vec![]).is_err());
    assert!(ShortcutRound::new(mk(p(1)), vec![p(1), p(2)]).is_ok());
}

// ---------------------------------------------------------------------------------------------
// 3. Mandatory different choice (CR 733.2c)
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 item 4, CR 733.2b, CR 733.2c (acceptance "Shortened shortcut forces a
/// different choice"; SRS 12.2 "an optional loop shortcut that an opponent shortens"), with
/// the proposer as the active player and as a non-active player.
#[test]
fn shortened_shortcut_forces_different_choice_req_loop_001() {
    let order = players(3);
    for proposer in order.clone() {
        let responders = expected_responders(&order, proposer);
        for (pos, &shortener) in responders.iter().enumerate() {
            let mut resps = vec![ShortcutResponse::Accept; responders.len()];
            let at_index = 4 + pos as u64;
            let actors = [proposer, responders[0], responders[1]];
            resps[pos] = ShortcutResponse::Shorten { at_index };
            let outcome = run_round(alternating(proposer, &actors, 12), &order, &resps);
            let md = outcome.must_differ.as_ref().expect("shortened");
            let proposed = step(shortener, &format!("test.c{at_index}"));
            assert_eq!(md.player, shortener);
            assert_eq!(md.index, at_index);
            assert_eq!(md.proposed, proposed);
            assert_eq!(outcome.forbidden_choice(), Some(&proposed));
            assert_eq!(
                outcome.check_choice(&proposed),
                Err(ShortcutError::SameChoiceAsProposed)
            );
            for choice in ["test.other", "test.c3"] {
                assert_eq!(outcome.check_choice(&step(shortener, choice)), Ok(()));
            }
            for &other in &order {
                if other != shortener {
                    assert_eq!(
                        outcome.check_choice(&step(other, "test.other")),
                        Err(ShortcutError::WrongPlayer)
                    );
                    assert_eq!(
                        outcome.check_choice(&step(other, &proposed.choice)),
                        Err(ShortcutError::WrongPlayer)
                    );
                }
            }
        }
    }
    // Two players, opponent shortens, both seat orders.
    let two = players(2);
    for proposer in [p(1), p(2)] {
        let opponent = expected_responders(&two, proposer)[0];
        assert_ne!(opponent, proposer);
        let outcome = run_round(
            alternating(proposer, &[proposer, opponent], 10),
            &two,
            &[ShortcutResponse::Shorten { at_index: 5 }],
        );
        let md = outcome.must_differ.clone().unwrap();
        assert_eq!(md.player, opponent);
        assert_eq!(
            outcome.check_choice(&step(opponent, "test.c5")),
            Err(ShortcutError::SameChoiceAsProposed)
        );
        assert_eq!(
            outcome.check_choice(&step(opponent, "test.break_loop")),
            Ok(())
        );
        assert_eq!(
            outcome.check_choice(&step(proposer, "test.break_loop")),
            Err(ShortcutError::WrongPlayer)
        );
    }
}

/// REQ-LOOP-001 item 4, CR 733.2c: an unshortened outcome forbids nothing.
#[test]
fn unshortened_outcome_accepts_any_choice_req_loop_001() {
    let order = players(3);
    let outcome = run_round(
        alternating(p(2), &order, 9),
        &order,
        &[ShortcutResponse::Accept, ShortcutResponse::Accept],
    );
    assert!(!outcome.shortened);
    assert_eq!(outcome.forbidden_choice(), None);
    for who in [p(1), p(2), p(3), p(7)] {
        for c in ["test.c0", "test.c8", "test.c9", "test.anything"] {
            assert_eq!(outcome.check_choice(&step(who, c)), Ok(()));
        }
    }
}

/// REQ-LOOP-001 item 4, CR 733.3: the fragmented-loop different-choice check.
#[test]
fn fragmented_different_choice_req_loop_001() {
    let prev = step(p(2), "test.untap_loop_a");
    assert_eq!(
        check_different_choice(&prev, &step(p(2), "test.untap_loop_a")),
        Err(ShortcutError::SameChoiceAsProposed)
    );
    assert_eq!(
        check_different_choice(&prev, &step(p(2), "test.pass")),
        Ok(())
    );
    assert_eq!(
        check_different_choice(&prev, &step(p(1), "test.pass")),
        Err(ShortcutError::WrongPlayer)
    );
    assert_eq!(
        check_different_choice(&prev, &step(p(1), "test.untap_loop_a")),
        Err(ShortcutError::WrongPlayer)
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Cursor (CR 733.2c)
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 item 4, CR 733.2c: the cursor yields exactly the agreed steps, in order.
#[test]
fn cursor_yields_agreed_steps_req_loop_001() {
    let order = players(3);
    for resps in [
        vec![ShortcutResponse::Accept, ShortcutResponse::Accept],
        vec![
            ShortcutResponse::Shorten { at_index: 5 },
            ShortcutResponse::Accept,
        ],
        vec![
            ShortcutResponse::Accept,
            ShortcutResponse::Shorten { at_index: 2 },
        ],
    ] {
        let items = vec![
            st(p(1), "test.pre"),
            rep(3, vec![st(p(2), "test.x"), st(p(3), "test.y")]),
            rep(2, vec![rep(2, vec![st(p(1), "test.z")])]),
        ];
        let reference = expand(&items);
        let prop = propose_shortcut(p(1), items.clone(), None).unwrap();
        let outcome = run_round(propose_shortcut(p(1), items, None).unwrap(), &order, &resps);
        let mut cur = ShortcutCursor::new(&prop, &outcome);
        assert_eq!(cur.position(), 0);
        let mut got = Vec::new();
        while let Some(s) = cur.next_step() {
            got.push(s);
            assert_eq!(cur.position(), got.len() as u64);
        }
        assert_eq!(got.len() as u64, outcome.end_index);
        assert_eq!(got, reference[..outcome.end_index as usize].to_vec());
        for (i, s) in got.iter().enumerate() {
            assert_eq!(prop.step_at(i as u64).as_ref(), Some(s));
        }
        assert_eq!(cur.next_step(), None);
        assert_eq!(cur.next_step(), None);
        assert_eq!(cur.position(), outcome.end_index);
        // CR 733.2c: a shortened cursor never yields the step at the end index (the choice
        // there is the player's to make differently).
        if outcome.shortened {
            assert_eq!(
                got.len() as u64,
                outcome.must_differ.as_ref().unwrap().index
            );
        }
    }
}

/// REQ-LOOP-001 item 4, CR 733.2c: `interrupt` stops at the current position.
#[test]
fn cursor_interrupt_req_loop_001() {
    let order = players(2);
    let prop = alternating(p(1), &order, 10);
    let outcome = run_round(
        alternating(p(1), &order, 10),
        &order,
        &[ShortcutResponse::Accept],
    );
    let mut cur = ShortcutCursor::new(&prop, &outcome);
    assert_eq!(cur.next_step(), Some(step(p(1), "test.c0")));
    assert_eq!(cur.next_step(), Some(step(p(2), "test.c1")));
    assert_eq!(cur.next_step(), Some(step(p(1), "test.c2")));
    assert_eq!(cur.interrupt(), 3);
    assert_eq!(cur.next_step(), None);
    assert_eq!(cur.next_step(), None);
    // Interrupt before any step.
    let mut cur = ShortcutCursor::new(&prop, &outcome);
    assert_eq!(cur.interrupt(), 0);
    assert_eq!(cur.next_step(), None);
}

/// REQ-LOOP-001 item 4, CR 733.1b, CR 733.2c: a cursor over a 10^12-step proposal can be
/// advanced and interrupted without expanding the loop.
#[test]
fn cursor_over_huge_proposal_req_loop_001() {
    let order = players(2);
    let mk = || {
        propose_shortcut(
            p(1),
            vec![rep(
                500_000_000_000,
                vec![st(p(1), "test.a"), st(p(2), "test.b")],
            )],
            None,
        )
        .unwrap()
    };
    let prop = mk();
    assert_eq!(prop.total_len(), 1_000_000_000_000);
    let outcome = run_round(mk(), &order, &[ShortcutResponse::Accept]);
    assert_eq!(outcome.end_index, 1_000_000_000_000);
    let mut cur = ShortcutCursor::new(&prop, &outcome);
    for i in 0..5u64 {
        let s = cur.next_step().unwrap();
        assert_eq!(Some(s), prop.step_at(i));
    }
    assert_eq!(cur.position(), 5);
    assert_eq!(cur.interrupt(), 5);
    assert_eq!(cur.next_step(), None);
    // Shortened near the end: the cursor still starts at 0.
    let outcome = run_round(
        mk(),
        &order,
        &[ShortcutResponse::Shorten {
            at_index: 999_999_999_999,
        }],
    );
    assert_eq!(
        outcome.must_differ.as_ref().unwrap().proposed,
        step(p(2), "test.b")
    );
    let mut cur = ShortcutCursor::new(&prop, &outcome);
    assert_eq!(cur.next_step(), Some(step(p(1), "test.a")));
    assert_eq!(cur.interrupt(), 1);
}

// ---------------------------------------------------------------------------------------------
// 5. ChoiceResponse mapping (REQ-NET-003; CR 733.2b)
// ---------------------------------------------------------------------------------------------

/// REQ-NET-003, CR 733.2b: `ACCEPT` / `SHORTEN{atIndex}` map both ways; other responses are
/// not shortcut responses.
#[test]
fn choice_response_mapping_req_net_003() {
    for at in [0u64, 1, 7, u64::MAX] {
        let s = ShortcutResponse::Shorten { at_index: at };
        let c: ChoiceResponse = dup(&s).into();
        assert_eq!(c, ChoiceResponse::Shorten { at_index: at });
        assert_eq!(ShortcutResponse::try_from(&c), Ok(s));
    }
    let c: ChoiceResponse = ShortcutResponse::Accept.into();
    assert_eq!(c, ChoiceResponse::Accept);
    assert_eq!(
        ShortcutResponse::try_from(&ChoiceResponse::Accept),
        Ok(ShortcutResponse::Accept)
    );
    for other in [
        ChoiceResponse::TakeMulligan,
        ChoiceResponse::KeepHand { bottom: vec![] },
        ChoiceResponse::PassPriority,
        ChoiceResponse::Yes,
        ChoiceResponse::No,
        ChoiceResponse::DeclineOptionalPayment,
        ChoiceResponse::CancelAndRollback,
        ChoiceResponse::SelectModes { modes: vec![0] },
    ] {
        assert_eq!(
            ShortcutResponse::try_from(&other),
            Err(ShortcutError::NotAShortcutResponse),
            "{other:?}"
        );
    }
}

/// REQ-NET-003, CR 733.2b: the `SHORTCUT_RESPONSE` payload is the proposed sequence, one
/// entry per expanded step in order; too long a sequence is `SequenceTooLong`.
#[test]
fn shortcut_payload_req_net_003() {
    let items = vec![
        st(p(1), "test.pre"),
        rep(
            2,
            vec![st(p(2), "test.x"), rep(2, vec![st(p(1), "test.y")])],
        ),
        st(p(2), "test.post"),
    ];
    let reference = expand(&items);
    let prop = propose_shortcut(p(1), items, None).unwrap();
    assert_eq!(reference.len(), 8);
    for limit in [8usize, 9, 1000] {
        match prop.to_payload(limit).unwrap() {
            ChoicePayload::ShortcutResponse { sequence, .. } => {
                assert_eq!(sequence.len(), reference.len());
                for (entry, s) in sequence.iter().zip(&reference) {
                    assert!(entry.contains(&s.choice), "{entry} lacks {}", s.choice);
                }
                // Order: entries for different choices differ in the right places.
                assert!(sequence[0].contains("test.pre"));
                assert!(sequence[1].contains("test.x"));
                assert!(sequence[2].contains("test.y"));
                assert!(sequence[7].contains("test.post"));
                // Entries for the same step are identical; different players differ.
                assert_eq!(sequence[2], sequence[3]);
                assert_eq!(sequence[1], sequence[4]);
            }
            other => panic!("expected ShortcutResponse payload, got {other:?}"),
        }
    }
    assert_eq!(
        prop.to_payload(7).err(),
        Some(ShortcutError::SequenceTooLong { len: 8, limit: 7 })
    );
    assert_eq!(
        prop.to_payload(0).err(),
        Some(ShortcutError::SequenceTooLong { len: 8, limit: 0 })
    );
    let huge = propose_shortcut(p(1), vec![rep(u64::MAX, vec![st(p(1), "test.a")])], None).unwrap();
    assert_eq!(
        huge.to_payload(1_000_000).err(),
        Some(ShortcutError::SequenceTooLong {
            len: u64::MAX,
            limit: 1_000_000
        })
    );
    // Same choice text for two players: entries differ (player is part of the entry).
    let prop = propose_shortcut(
        p(1),
        vec![st(p(1), "test.same"), st(p(2), "test.same")],
        None,
    )
    .unwrap();
    match prop.to_payload(2).unwrap() {
        ChoicePayload::ShortcutResponse { sequence, .. } => {
            assert_eq!(sequence.len(), 2);
            assert_ne!(sequence[0], sequence[1]);
        }
        other => panic!("unexpected {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// 6. Fragmented loop chooser (CR 733.3)
// ---------------------------------------------------------------------------------------------

/// REQ-LOOP-001 item 4, CR 733.3: the active player if involved, otherwise the first involved
/// player in turn order from the active player.
#[test]
fn fragmented_chooser_req_loop_001() {
    // Brute-force reference over every active seat and every non-empty involved subset.
    for n in 3..=4u64 {
        let order = players(n);
        for a in 0..n as usize {
            let active = order[a];
            for mask in 1u32..(1 << n) {
                let involved: Vec<PlayerId> = (0..n as usize)
                    .filter(|i| mask & (1 << i) != 0)
                    .map(|i| order[i])
                    .collect();
                let expected = (0..n as usize)
                    .map(|k| order[(a + k) % n as usize])
                    .find(|x| involved.contains(x))
                    .unwrap();
                // CR 733.3
                assert_eq!(
                    fragmented_loop_chooser(&order, active, &involved),
                    Ok(expected),
                    "n={n} active={active:?} involved={involved:?}"
                );
                let mut rev = involved.clone();
                rev.reverse();
                assert_eq!(fragmented_loop_chooser(&order, active, &rev), Ok(expected));
            }
        }
    }
    let order = players(4);
    // Explicit cases: active involved.
    assert_eq!(
        fragmented_loop_chooser(&order, p(2), &[p(4), p(2)]),
        Ok(p(2))
    );
    // Active not involved: next in turn order, with wrap.
    assert_eq!(
        fragmented_loop_chooser(&order, p(3), &[p(1), p(2)]),
        Ok(p(1))
    );
    assert_eq!(
        fragmented_loop_chooser(&order, p(4), &[p(3), p(2)]),
        Ok(p(2))
    );
    assert_eq!(
        fragmented_loop_chooser(&order, p(1), &[p(4), p(3)]),
        Ok(p(3))
    );
    // Only one involved player.
    assert_eq!(fragmented_loop_chooser(&order, p(2), &[p(1)]), Ok(p(1)));
    // Turn order not starting at player 1.
    let rotated = vec![p(3), p(4), p(1), p(2)];
    assert_eq!(
        fragmented_loop_chooser(&rotated, p(4), &[p(3), p(2)]),
        Ok(p(2))
    );
    // Errors.
    assert_eq!(
        fragmented_loop_chooser(&order, p(1), &[]),
        Err(ShortcutError::NoInvolvedPlayer)
    );
    assert_eq!(
        fragmented_loop_chooser(&order, p(1), &[p(9), p(8)]),
        Err(ShortcutError::NoInvolvedPlayer)
    );
    assert_eq!(
        fragmented_loop_chooser(&order, p(9), &[p(1)]),
        Err(ShortcutError::ActiveNotInTurnOrder)
    );
}

// ---------------------------------------------------------------------------------------------
// 7. Fast-forward equivalence (REQ-LOOP-001 item 4)
// ---------------------------------------------------------------------------------------------

const KEYS: [&str; 6] = [
    "life.p1",
    "life.p2",
    "counter.a",
    "counter.b",
    "tokens.p1",
    "mana.pool",
];

fn random_map(rng: &mut Lcg, lo: i64, hi: i64) -> StateDelta {
    let mut m = StateDelta::new();
    for k in KEYS {
        if rng.below(2) == 0 {
            let v = match rng.below(4) {
                0 => 0,
                _ => rng.range_i64(lo, hi),
            };
            m.insert(k.to_owned(), v);
        }
    }
    m
}

/// REQ-LOOP-001 item 4 (acceptance "Fast-forward result equals step-by-step result"):
/// generated start/delta pairs give the same result in closed form, iteratively and
/// step-by-step.
#[test]
fn fast_forward_equals_step_by_step_req_loop_001() {
    let mut rng = Lcg(0x5eed_0076);
    for case in 0..600 {
        let start = random_map(&mut rng, -1_000_000, 1_000_000);
        let delta = random_map(&mut rng, -1_000, 1_000);
        let n = rng.below(200);
        let mut manual = union_start(&start, &delta);
        for _ in 0..n {
            manual = apply_once(&manual, &delta).expect("no overflow in small range");
        }
        let linear = fast_forward_linear(&start, &delta, n).expect("linear");
        assert_eq!(linear, manual, "case {case}");
        let mut steps = 0u64;
        let iter = fast_forward_iterative(start.clone(), n, n + rng.below(3), |s: &StateDelta| {
            steps += 1;
            apply_once(s, &delta)
        })
        .expect("iterative");
        assert_eq!(steps, n);
        // The iterative state starts from `start` (not the union), so compare per union key.
        for (k, v) in &linear {
            assert_eq!(iter.get(k).copied().unwrap_or(0), *v, "case {case} key {k}");
        }
        if n > 0 {
            assert_eq!(iter, linear, "case {case}");
        }
        // n = 0 returns the start over the union of keys.
        assert_eq!(
            fast_forward_linear(&start, &delta, 0).unwrap(),
            union_start(&start, &delta)
        );
    }
}

/// REQ-LOOP-001 item 4: n = 0, n = u64::MAX with a zero delta, and intermediates beyond i64.
#[test]
fn fast_forward_edges_req_loop_001() {
    let start = map(&[("life.p1", 20), ("counter.a", -5)]);
    let delta = map(&[("life.p1", -1), ("tokens.p1", 2)]);
    assert_eq!(
        fast_forward_linear(&start, &delta, 0).unwrap(),
        map(&[("life.p1", 20), ("counter.a", -5), ("tokens.p1", 0)])
    );
    assert_eq!(
        fast_forward_linear(&start, &delta, 3).unwrap(),
        map(&[("life.p1", 17), ("counter.a", -5), ("tokens.p1", 6)])
    );
    let zero = map(&[("life.p1", 0), ("counter.b", 0)]);
    let extreme = map(&[("life.p1", i64::MAX), ("counter.a", i64::MIN)]);
    assert_eq!(
        fast_forward_linear(&extreme, &zero, u64::MAX).unwrap(),
        map(&[
            ("life.p1", i64::MAX),
            ("counter.a", i64::MIN),
            ("counter.b", 0)
        ])
    );
    assert_eq!(
        fast_forward_linear(&StateDelta::new(), &StateDelta::new(), u64::MAX).unwrap(),
        StateDelta::new()
    );
    // n * delta exceeds i64 although the result fits: MAX - (2^63 + 1) = -2.
    let top = map(&[("k", i64::MAX)]);
    assert_eq!(
        fast_forward_linear(&top, &map(&[("k", -1)]), (1u64 << 63) + 1).unwrap(),
        map(&[("k", -2)])
    );
    assert_eq!(
        fast_forward_linear(&top, &map(&[("k", -1)]), 1u64 << 63).unwrap(),
        map(&[("k", -1)])
    );
    // MIN + u64::MAX * 1 = 2^63 - 1 = MAX.
    assert_eq!(
        fast_forward_linear(&map(&[("k", i64::MIN)]), &map(&[("k", 1)]), u64::MAX).unwrap(),
        map(&[("k", i64::MAX)])
    );
    // Overflows with huge products: no panic, Overflow on the key.
    for (s, d, n) in [
        (0i64, 1i64, u64::MAX),
        (0, -1, u64::MAX),
        (i64::MAX, i64::MAX, u64::MAX),
        (i64::MIN, i64::MIN, u64::MAX),
        (1, i64::MAX, 2),
        (-1, i64::MIN, 2),
    ] {
        assert_eq!(
            fast_forward_linear(&map(&[("k", s)]), &map(&[("k", d)]), n),
            Err(ShortcutError::Overflow {
                key: "k".to_owned()
            }),
            "s={s} d={d} n={n}"
        );
    }
}

/// REQ-LOOP-001 item 4: the closed form overflows exactly when a step-by-step run would, and
/// names a key that overflows.
#[test]
fn fast_forward_overflow_matches_step_by_step_req_loop_001() {
    let mut rng = Lcg(0x0bad_cafe);
    let mut overflowed = 0;
    let mut fine = 0;
    for case in 0..800 {
        let mut start = StateDelta::new();
        let mut delta = StateDelta::new();
        for k in KEYS.iter().take(1 + rng.below(4) as usize) {
            let s = match rng.below(4) {
                0 => i64::MAX - rng.below(50) as i64,
                1 => i64::MIN + rng.below(50) as i64,
                2 => rng.range_i64(-100, 100),
                _ => {
                    if rng.below(2) == 0 {
                        i64::MAX / 2
                    } else {
                        i64::MIN / 2
                    }
                }
            };
            let d = match rng.below(5) {
                0 => rng.range_i64(-10, 10),
                1 => i64::MAX / (1 + rng.below(8) as i64),
                2 => i64::MIN / (1 + rng.below(8) as i64),
                3 => 0,
                _ => rng.range_i64(-1_000, 1_000),
            };
            if rng.below(5) != 0 {
                start.insert((*k).to_owned(), s);
            }
            delta.insert((*k).to_owned(), d);
        }
        let n = rng.below(20);
        // Step-by-step reference: which keys overflow at some step?
        let mut cur = union_start(&start, &delta);
        let mut bad_keys = Vec::new();
        for (k, d) in &delta {
            let mut v = cur[k];
            for _ in 0..n {
                match v.checked_add(*d) {
                    Some(x) => v = x,
                    None => {
                        bad_keys.push(k.clone());
                        break;
                    }
                }
            }
            cur.insert(k.clone(), v);
        }
        let got = fast_forward_linear(&start, &delta, n);
        if bad_keys.is_empty() {
            fine += 1;
            assert_eq!(got, Ok(cur), "case {case}");
        } else {
            overflowed += 1;
            match got {
                Err(ShortcutError::Overflow { key }) => {
                    assert!(
                        bad_keys.contains(&key),
                        "case {case}: {key} not in {bad_keys:?}"
                    );
                }
                other => panic!("case {case}: expected Overflow, got {other:?}"),
            }
        }
    }
    assert!(overflowed > 50 && fine > 50, "{overflowed} / {fine}");
}

/// REQ-LOOP-001 item 4 ("iterating with a time limit", a deterministic step limit): the limit
/// is checked before any step; a failing step stops the run.
#[test]
fn fast_forward_iterative_limits_and_errors_req_loop_001() {
    // n > step_limit: no step runs.
    for (n, limit) in [(1u64, 0u64), (11, 10), (u64::MAX, u64::MAX - 1)] {
        let mut steps = 0u64;
        let r = fast_forward_iterative(0u64, n, limit, |s: &u64| -> Result<u64, String> {
            steps += 1;
            Ok(s + 1)
        });
        assert_eq!(steps, 0);
        assert!(matches!(
            r,
            Err(FastForwardError::StepLimitExceeded { needed, limit: l }) if needed == n && l == limit
        ));
    }
    // n <= step_limit: exactly n steps.
    for (n, limit) in [(0u64, 0u64), (0, 5), (10, 10), (7, 100)] {
        let mut steps = 0u64;
        let r = fast_forward_iterative(100u64, n, limit, |s: &u64| -> Result<u64, String> {
            steps += 1;
            Ok(s + 2)
        });
        assert_eq!(steps, n);
        assert!(matches!(r, Ok(v) if v == 100 + 2 * n));
    }
    // A failing step is propagated as Step(e) and stops the run there.
    for fail_at in [1u64, 4, 10] {
        let mut steps = 0u64;
        let r = fast_forward_iterative(0u64, 10, 10, |s: &u64| -> Result<u64, String> {
            steps += 1;
            if steps == fail_at {
                Err(format!("test.fail{steps}"))
            } else {
                Ok(s + 1)
            }
        });
        assert_eq!(steps, fail_at);
        match r {
            Err(FastForwardError::Step(e)) => assert_eq!(e, format!("test.fail{fail_at}")),
            _ => panic!("expected Step error at {fail_at}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 8. Tournament overlay (REQ-LOOP-001 item 6; CR 733.1c)
// ---------------------------------------------------------------------------------------------

fn large_items() -> Vec<ShortcutItem> {
    vec![rep(
        1_000_000_000_000,
        vec![rep(
            1_000,
            vec![rep(50, vec![st(p(1), "test.a"), st(p(2), "test.b")])],
        )],
    )]
}

/// REQ-LOOP-001 item 6, CR 733.1c: no policy, the default policy and a disabled policy with
/// tiny limits restrict nothing; an enabled policy with no limits restricts nothing.
#[test]
fn tournament_policy_inactive_req_loop_001() {
    let default = TournamentLoopPolicy::default();
    assert!(!default.enabled);
    assert_eq!(default.max_expanded_steps, None);
    assert_eq!(default.max_repeat_count, None);
    assert_eq!(default.max_nesting_depth, None);
    let disabled_tiny = TournamentLoopPolicy {
        enabled: false,
        max_expanded_steps: Some(1),
        max_repeat_count: Some(1),
        max_nesting_depth: Some(1),
    };
    let enabled_open = TournamentLoopPolicy {
        enabled: true,
        max_expanded_steps: None,
        max_repeat_count: None,
        max_nesting_depth: None,
    };
    let expected = 2 * 50 * 1_000 * 1_000_000_000_000u64;
    for policy in [
        None,
        Some(&default),
        Some(&disabled_tiny),
        Some(&enabled_open),
    ] {
        let prop = propose_shortcut(p(1), large_items(), policy).unwrap();
        assert_eq!(prop.total_len(), expected);
        // Engine-level checks still apply under any policy.
        assert_eq!(
            propose_shortcut(p(1), vec![cond("test.if")], policy).err(),
            Some(ShortcutError::ConditionalAction)
        );
        assert_eq!(
            propose_shortcut(p(1), vec![], policy).err(),
            Some(ShortcutError::EmptySequence)
        );
        assert!(propose_shortcut(p(1), nested(64), policy).is_ok());
    }
}

/// REQ-LOOP-001 item 6, CR 733.1c: each enabled limit accepts at the limit and rejects one
/// above it with the matching `PolicyViolation`.
#[test]
fn tournament_policy_limits_req_loop_001() {
    let only = |steps, count, depth| TournamentLoopPolicy {
        enabled: true,
        max_expanded_steps: steps,
        max_repeat_count: count,
        max_nesting_depth: depth,
    };
    // Expanded steps.
    let pol = only(Some(10), None, None);
    let ten = vec![rep(5, vec![st(p(1), "test.a"), st(p(2), "test.b")])];
    assert_eq!(
        propose_shortcut(p(1), ten, Some(&pol)).unwrap().total_len(),
        10
    );
    let eleven = vec![
        rep(5, vec![st(p(1), "test.a"), st(p(2), "test.b")]),
        st(p(1), "test.c"),
    ];
    assert_eq!(
        propose_shortcut(p(1), eleven, Some(&pol)).err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::ExpandedStepsExceeded { len: 11, max: 10 }
        ))
    );
    let big = only(Some(1_000_000_000_000), None, None);
    assert!(
        propose_shortcut(
            p(1),
            vec![rep(1_000_000_000_000, vec![st(p(1), "test.a")])],
            Some(&big)
        )
        .is_ok()
    );
    assert_eq!(
        propose_shortcut(
            p(1),
            vec![rep(1_000_000_000_001, vec![st(p(1), "test.a")])],
            Some(&big)
        )
        .err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::ExpandedStepsExceeded {
                len: 1_000_000_000_001,
                max: 1_000_000_000_000
            }
        ))
    );

    // Repeat count, also inside a nest.
    let pol = only(None, Some(5), None);
    assert!(propose_shortcut(p(1), vec![rep(5, vec![st(p(1), "test.a")])], Some(&pol)).is_ok());
    assert!(
        propose_shortcut(
            p(1),
            vec![
                rep(5, vec![rep(5, vec![st(p(1), "test.a")])]),
                rep(0, vec![st(p(1), "test.b")])
            ],
            Some(&pol)
        )
        .is_ok()
    );
    assert_eq!(
        propose_shortcut(p(1), vec![rep(6, vec![st(p(1), "test.a")])], Some(&pol)).err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::RepeatCountExceeded { count: 6, max: 5 }
        ))
    );
    assert_eq!(
        propose_shortcut(
            p(1),
            vec![
                st(p(2), "test.x"),
                rep(2, vec![rep(6, vec![st(p(1), "test.a")])])
            ],
            Some(&pol)
        )
        .err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::RepeatCountExceeded { count: 6, max: 5 }
        ))
    );

    // Nesting depth.
    let pol = only(None, None, Some(3));
    assert!(propose_shortcut(p(1), nested(3), Some(&pol)).is_ok());
    assert!(propose_shortcut(p(1), nested(0), Some(&pol)).is_ok());
    assert_eq!(
        propose_shortcut(p(1), nested(4), Some(&pol)).err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::NestingTooDeep { depth: 4, max: 3 }
        ))
    );
    // A policy cap of 0 allows flat sequences only.
    let flat = only(None, None, Some(0));
    assert!(
        propose_shortcut(
            p(1),
            vec![st(p(1), "test.a"), st(p(2), "test.b")],
            Some(&flat)
        )
        .is_ok()
    );
    assert_eq!(
        propose_shortcut(p(1), nested(1), Some(&flat)).err(),
        Some(ShortcutError::PolicyViolation(
            PolicyViolation::NestingTooDeep { depth: 1, max: 0 }
        ))
    );
}

// ---------------------------------------------------------------------------------------------
// 9. Determinism (REQ-CORE-001)
// ---------------------------------------------------------------------------------------------

/// REQ-CORE-001, REQ-LOOP-001 item 4, REQ-NET-003, CR 733.2b: the same proposal and the same
/// responses give the same outcome; fast-forward ignores map insertion order.
#[test]
fn determinism_req_core_001_req_loop_001() {
    let order = players(4);
    let resps = [
        ShortcutResponse::Accept,
        ShortcutResponse::Shorten { at_index: 15 },
        ShortcutResponse::Shorten { at_index: 8 },
    ];
    let build = || {
        propose_shortcut(
            p(2),
            vec![
                st(p(2), "test.pre"),
                rep(
                    4,
                    vec![
                        st(p(3), "test.x"),
                        rep(2, vec![st(p(4), "test.y")]),
                        st(p(1), "test.z"),
                    ],
                ),
            ],
            None,
        )
        .unwrap()
    };
    let a = run_round(build(), &order, &resps);
    let b = run_round(build(), &order, &resps);
    assert_eq!(a, b);
    assert_eq!(a.end_index, 8);
    let (pa, pb) = (build(), build());
    let (mut ca, mut cb) = (ShortcutCursor::new(&pa, &a), ShortcutCursor::new(&pb, &b));
    loop {
        let (x, y) = (ca.next_step(), cb.next_step());
        assert_eq!(x, y);
        if x.is_none() {
            break;
        }
    }
    assert_eq!(pa.to_payload(100).unwrap(), pb.to_payload(100).unwrap());

    // BTreeMap insertion order does not matter.
    let pairs_s = [
        ("life.p1", 20i64),
        ("counter.a", -3),
        ("tokens.p1", 0),
        ("life.p2", 7),
    ];
    let pairs_d = [("counter.b", 4i64), ("life.p1", -2), ("counter.a", 1)];
    let mut s1 = StateDelta::new();
    let mut s2 = StateDelta::new();
    for (k, v) in pairs_s {
        s1.insert(k.to_owned(), v);
    }
    for (k, v) in pairs_s.iter().rev() {
        s2.insert((*k).to_owned(), *v);
    }
    let mut d1 = StateDelta::new();
    let mut d2 = StateDelta::new();
    for (k, v) in pairs_d {
        d1.insert(k.to_owned(), v);
    }
    for (k, v) in pairs_d.iter().rev() {
        d2.insert((*k).to_owned(), *v);
    }
    for n in [0u64, 1, 9, 1_000_000] {
        assert_eq!(
            fast_forward_linear(&s1, &d1, n),
            fast_forward_linear(&s2, &d2, n)
        );
    }
    let r1 = fast_forward_iterative(s1, 9, 9, |s: &StateDelta| apply_once(s, &d1)).unwrap();
    let r2 = fast_forward_iterative(s2, 9, 9, |s: &StateDelta| apply_once(s, &d2)).unwrap();
    assert_eq!(r1, r2);
}

// ---------------------------------------------------------------------------------------------
// 10. Robustness (R12)
// ---------------------------------------------------------------------------------------------

fn random_count(rng: &mut Lcg) -> u64 {
    match rng.below(10) {
        0 => 0,
        1 => 1,
        2 => u64::MAX,
        3 => u64::MAX - rng.below(4),
        4 => (1u64 << 32) + rng.below(3),
        5 => u64::MAX / (2 + rng.below(3)),
        _ => rng.below(5),
    }
}

/// A random item tree; `budget` caps the total number of nodes.
fn random_items(rng: &mut Lcg, depth_left: u32, budget: &mut u32) -> Vec<ShortcutItem> {
    let len = rng.below(4);
    let mut out = Vec::new();
    for _ in 0..len {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let kind = rng.below(20);
        let item = if kind < 2 {
            cond("test.cond")
        } else if kind < 11 && depth_left > 0 {
            let count = random_count(rng);
            let body = random_items(rng, depth_left - 1, budget);
            rep(count, body)
        } else {
            st(p(1 + rng.below(3)), &format!("test.r{}", rng.below(4)))
        };
        out.push(item);
    }
    out
}

/// A chain of nested repeats `depth` deep with random siblings (to reach depths near 64-80).
fn random_deep(rng: &mut Lcg, depth: u32) -> Vec<ShortcutItem> {
    let mut items = vec![st(p(1 + rng.below(3)), "test.core")];
    for _ in 0..depth {
        let mut body = items;
        if rng.below(4) == 0 {
            body.push(st(p(1 + rng.below(3)), "test.side"));
        }
        if rng.below(50) == 0 {
            body.push(cond("test.cond"));
        }
        items = vec![rep(random_count(rng).min(3), body)];
    }
    items
}

/// R12, REQ-LOOP-001 items 4 and 6, REQ-NET-003, CR 733.2a, CR 733.2b: arbitrary item trees
/// never panic, and accepted proposals answer `step_at` consistently with `total_len` through
/// a round and the cursor.
#[test]
fn robustness_random_trees_req_loop_001_req_net_003() {
    let mut rng = Lcg(0x7e57_0078);
    let order = players(3);
    let mut accepted = 0u32;
    let mut rejected = 0u32;
    for case in 0..3_000u32 {
        let items = if rng.below(4) == 0 {
            let depth = rng.below(81) as u32;
            random_deep(&mut rng, depth)
        } else {
            let mut budget = 60;
            let depth = rng.below(81) as u32;
            random_items(&mut rng, depth, &mut budget)
        };
        let policy = match rng.below(3) {
            0 => None,
            _ => Some(TournamentLoopPolicy {
                enabled: rng.below(2) == 0,
                max_expanded_steps: if rng.below(2) == 0 {
                    Some(rng.below(1_000))
                } else {
                    None
                },
                max_repeat_count: if rng.below(2) == 0 {
                    Some(rng.below(10))
                } else {
                    None
                },
                max_nesting_depth: if rng.below(2) == 0 {
                    Some(rng.below(70) as u32)
                } else {
                    None
                },
            }),
        };
        let proposer = p(1 + rng.below(3));
        let prop = match propose_shortcut(proposer, items.clone(), policy.as_ref()) {
            Ok(prop) => prop,
            Err(_) => {
                rejected += 1;
                continue;
            }
        };
        accepted += 1;
        let total = prop.total_len();
        assert!(total > 0, "case {case}");
        for i in [
            0,
            1,
            total / 3,
            total / 2,
            total - 1,
            total.saturating_sub(2),
        ] {
            if i < total {
                assert!(prop.step_at(i).is_some(), "case {case} index {i}");
            }
        }
        for _ in 0..4 {
            let i = rng.next() % total;
            assert!(prop.step_at(i).is_some(), "case {case} index {i}");
        }
        assert_eq!(prop.step_at(total), None);
        assert_eq!(prop.step_at(u64::MAX), None);
        let _ = prop.to_payload(64);

        // Through a round with random responses (some invalid), then the cursor.
        let prop2 = propose_shortcut(proposer, items, policy.as_ref()).unwrap();
        let mut round = ShortcutRound::new(prop2, order.clone()).unwrap();
        let mut outcome = None;
        let mut guard = 0;
        while let Some(who) = round.next_responder() {
            guard += 1;
            assert!(guard < 50, "case {case}: round does not progress");
            let resp = match rng.below(3) {
                0 => ShortcutResponse::Accept,
                1 => ShortcutResponse::Shorten {
                    at_index: rng.next() % total,
                },
                _ => ShortcutResponse::Shorten {
                    at_index: rng.next(),
                },
            };
            // CR 733.2b: a shortening is legal only at an earlier choice of this responder.
            let end = round.current_end();
            let valid = match &resp {
                ShortcutResponse::Accept => true,
                ShortcutResponse::Shorten { at_index } => {
                    *at_index < end && prop.step_at(*at_index).unwrap().player == who
                }
            };
            let result = round.respond(who, resp);
            assert_eq!(result.is_ok(), valid, "case {case}");
            if !valid {
                assert_eq!(round.next_responder(), Some(who));
                assert_eq!(round.current_end(), end);
            }
            if let Ok(RoundStatus::Agreed(o)) = result {
                outcome = Some(o);
            }
        }
        let outcome = outcome.expect("round agreed");
        assert!(outcome.end_index <= total);
        assert_eq!(outcome.shortened, outcome.must_differ.is_some());
        if let Some(md) = &outcome.must_differ {
            assert_eq!(md.index, outcome.end_index);
            assert_eq!(Some(md.proposed.clone()), prop.step_at(md.index));
            assert_eq!(md.player, md.proposed.player);
        }
        let mut cur = ShortcutCursor::new(&prop, &outcome);
        for k in 0..outcome.end_index.min(5) {
            assert_eq!(cur.next_step(), prop.step_at(k));
        }
        let pos = cur.interrupt();
        assert_eq!(pos, outcome.end_index.min(5));
        assert_eq!(cur.next_step(), None);
    }
    assert!(accepted > 200 && rejected > 200, "{accepted} / {rejected}");
}
