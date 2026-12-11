// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared synthetic inputs and drivers for the loop-detection spec tests (REQ-LOOP-001 items
//! 1, 2, 3 and 5; REQ-NFR-006; REQ-CORE-001; REQ-CORE-006; CR 104.4b, 733.4, 733.5, 733.6).
//! Black-box: written from the work-item brief only, against the public API of
//! `fineprint_core::loops`.
//!
//! Each `spec_loops_*.rs` test file includes this file with `#[path]`; on its own it is an
//! empty test target. Nothing here names a real card (R5): host components are neutral
//! `toy.*` / `c*` names carrying synthetic bytes.
//!
//! Determinism (R3): the only randomness is the tiny integer [`Lcg`] below, seeded by the
//! test; every ordered collection is a `BTreeMap`; no clock, no I/O, no environment.
//!
//! Note on the toy loop component name: the brief's scenario names the toy host component
//! `toy/counter`, but the same brief makes a name containing `/` invalid. These tests use
//! `toy.counter` (docs/DECISIONS.md "#77 FP-075 — Toy loop component name (spec tests)").

#![allow(dead_code)]

use fineprint_base::hash::Digest;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layers::StampReason;
use fineprint_core::loops::{
    AnswerRelation, ChoiceAnswer, LoopComponents, LoopConfig, LoopDetector, LoopVerdict,
    rules_relevant_hash,
};
use fineprint_core::state::{DesignationValue, GameState};

/// The name of the toy engine's cycling host component.
pub const TOY: &str = "toy.counter";

/// Player 1.
pub fn p1() -> PlayerId {
    PlayerId::new(1)
}

/// Player 2.
pub fn p2() -> PlayerId {
    PlayerId::new(2)
}

/// A fresh two-player state at 20 life, seed 7, turn 1, player 1 active and holding priority.
pub fn base_state() -> GameState {
    let mut g = GameState::new(7, 2, 20).expect("two-player state");
    g.set_turn_number(1);
    g.set_active_player(Some(p1())).expect("p1 exists");
    g.set_priority_player(Some(p1())).expect("p1 exists");
    g
}

/// Host components from `(name, payload)` pairs.
pub fn comps(pairs: &[(&str, &[u8])]) -> LoopComponents {
    let mut c = LoopComponents::new();
    for (name, payload) in pairs {
        c.insert((*name).to_owned(), payload.to_vec());
    }
    c
}

/// The toy engine's components in cycle state `v` (the rest of the game is unchanged).
pub fn toy(v: u64) -> LoopComponents {
    let mut c = LoopComponents::new();
    c.insert(TOY.to_owned(), v.to_le_bytes().to_vec());
    c
}

/// The reference loop hash, unwrapped.
pub fn lh(game: &GameState, components: &LoopComponents) -> Digest {
    rules_relevant_hash(game, components).expect("valid components")
}

/// A detector with budget `k`.
pub fn detector(k: u64) -> LoopDetector {
    LoopDetector::new(LoopConfig::new(k).expect("non-zero budget"))
}

/// Observes and unwraps.
pub fn obs(d: &mut LoopDetector, game: &GameState, components: &LoopComponents) -> LoopVerdict {
    d.observe(game, components).expect("valid components")
}

/// A called-for-by-loop answer.
pub fn called(h: Digest) -> ChoiceAnswer {
    ChoiceAnswer {
        resulting_hash: h,
        relation: AnswerRelation::CalledForByLoop,
    }
}

/// An unrelated answer (CR 733.5).
pub fn unrelated(h: Digest) -> ChoiceAnswer {
    ChoiceAnswer {
        resulting_hash: h,
        relation: AnswerRelation::Unrelated,
    }
}

/// The `[B]` of an "[A] unless [B]" (CR 733.6).
pub fn unless_b(h: Digest) -> ChoiceAnswer {
    ChoiceAnswer {
        resulting_hash: h,
        relation: AnswerRelation::UnlessAlternative,
    }
}

/// A deterministic 64-bit LCG (Knuth MMIX constants); the only randomness in these tests (R3).
#[derive(Clone, Debug)]
pub struct Lcg(u64);

impl Lcg {
    /// Seeded generator.
    pub fn new(seed: u64) -> Lcg {
        Lcg(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    /// Next raw value (high bits).
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 17
    }

    /// A value in `0..n` (`n > 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// Short, stable text for a verdict (for determinism comparisons).
pub fn verdict_text(v: &LoopVerdict) -> String {
    match v {
        LoopVerdict::Continue => "continue".to_owned(),
        LoopVerdict::MandatoryLoop(d) => format!(
            "draw:{}:{}:{}",
            d.hash.to_hex(),
            d.first_seen_step,
            d.repeated_at_step
        ),
        LoopVerdict::StepBudgetExceeded(f) => format!("fault:{}:{}", f.kind, f.details),
    }
}

/// One mutation of the incremental-vs-full walk (requirement 4): changes components and the
/// game state. `snapshots` holds earlier states so the walk also returns to shared snapshots.
pub fn random_mutation(
    rng: &mut Lcg,
    game: &mut GameState,
    components: &mut LoopComponents,
    snapshots: &mut Vec<(GameState, LoopComponents)>,
) {
    match rng.below(12) {
        0 | 1 => {
            // add or change a component
            let name = format!("c{}", rng.below(8));
            let len = rng.below(5) as usize;
            let payload: Vec<u8> = (0..len).map(|_| (rng.next_u64() & 0xff) as u8).collect();
            components.insert(name, payload);
        }
        2 => {
            // remove a component (if present)
            let name = format!("c{}", rng.below(8));
            components.remove(&name);
        }
        3 => {
            let who = if rng.below(2) == 0 { p1() } else { p2() };
            let life = rng.below(41) as i64 - 10;
            game.player_mut(who).expect("player").set_life(life);
        }
        4 => {
            let who = if rng.below(2) == 0 { p1() } else { p2() };
            let amount = rng.below(4) as i64;
            game.player_mut(who)
                .expect("player")
                .set_counter("test.counter_a", amount);
        }
        5 => {
            game.set_turn_number(rng.below(6));
        }
        6 => {
            let who = match rng.below(3) {
                0 => None,
                1 => Some(p1()),
                _ => Some(p2()),
            };
            game.set_active_player(who).expect("valid");
            game.set_priority_player(who).expect("valid");
        }
        7 => {
            let _ = game.prng_mut().next_u64();
        }
        8 => {
            let who = if rng.below(2) == 0 { p1() } else { p2() };
            if rng.below(2) == 0 {
                game.player_mut(who)
                    .expect("player")
                    .set_designation("test.mark", DesignationValue::Int(rng.below(3) as i64));
            } else {
                let _ = game
                    .player_mut(who)
                    .expect("player")
                    .clear_designation("test.mark");
            }
        }
        9 => {
            let obj = ObjectId::new(1 + rng.below(3));
            game.stamp_object(obj, StampReason::EntersZone)
                .expect("timestamp");
            let _ = game.issue_object_id().expect("id");
        }
        10 => {
            snapshots.push((game.clone(), components.clone()));
        }
        _ => {
            if !snapshots.is_empty() {
                let at = rng.below(snapshots.len() as u64) as usize;
                let (g, c) = snapshots[at].clone();
                *game = g;
                *components = c;
            }
        }
    }
}

/// Requirement 4 driver: `steps` LCG mutations from `seed`; after each, asserts
/// `hash_of == rules_relevant_hash` and returns the hex digest sequence.
pub fn run_incremental_walk(seed: u64, steps: usize) -> Vec<String> {
    let mut rng = Lcg::new(seed);
    let mut game = base_state();
    let mut components = comps(&[("c0", b"x")]);
    let mut snapshots = Vec::new();
    let mut d = LoopDetector::default();
    let mut out = Vec::with_capacity(steps);
    for step in 0..steps {
        random_mutation(&mut rng, &mut game, &mut components, &mut snapshots);
        let full = lh(&game, &components);
        let inc = d.hash_of(&game, &components).expect("valid components");
        assert_eq!(inc, full, "incremental != full at step {step}");
        out.push(full.to_hex());
    }
    out
}

/// Requirement 5 driver: a toy loop over `n` states after `prefix` distinct pre-loop states;
/// returns the verdict texts of every observe up to and including the draw.
pub fn run_toy_loop(n: u64, prefix: u64) -> Vec<String> {
    let game = base_state();
    let mut d = LoopDetector::default();
    let mut out = Vec::new();
    for p in 0..prefix {
        out.push(verdict_text(&obs(&mut d, &game, &toy(1_000 + p))));
    }
    for i in 0..=n {
        out.push(verdict_text(&obs(&mut d, &game, &toy(i % n))));
    }
    out
}

/// Requirement 6 driver: `len` distinct choice-free steps with the default config.
pub fn run_long_chain(len: u64) -> Vec<String> {
    let game = base_state();
    let mut d = LoopDetector::default();
    let mut out = Vec::new();
    for i in 0..len {
        let v = obs(&mut d, &game, &toy(i));
        if i % 97 == 0 || i + 1 == len {
            out.push(verdict_text(&v));
        }
    }
    out.push(format!("{}:{}", d.steps(), d.visited_len()));
    out
}

/// Requirement 7 driver: budget 5, distinct states, then a fresh window with a repeat.
pub fn run_budget(k: u64) -> Vec<String> {
    let game = base_state();
    let mut d = detector(k);
    let mut out = Vec::new();
    for i in 0..=k {
        out.push(verdict_text(&obs(&mut d, &game, &toy(i))));
    }
    out.push(verdict_text(&obs(&mut d, &game, &toy(0))));
    out.push(verdict_text(&obs(&mut d, &game, &toy(0))));
    out
}

/// Requirement 8 driver: a window h0..h2 and each choice shape; returns the classes, the
/// window sizes and the following verdicts as text.
pub fn run_choices() -> Vec<String> {
    let game = base_state();
    let hs: Vec<Digest> = (0..3).map(|i| lh(&game, &toy(i))).collect();
    let hx = lh(&game, &toy(99));
    let shapes: Vec<(Vec<ChoiceAnswer>, usize)> = vec![
        (vec![called(hs[1]), called(hs[2])], 0),
        (vec![called(hs[1]), called(hx)], 0),
        (vec![called(hs[1]), unrelated(hx)], 0),
        (vec![called(hs[1]), unrelated(hx)], 1),
        (vec![called(hs[1]), unless_b(hx)], 0),
        (vec![called(hs[1]), unless_b(hx)], 1),
        (vec![called(hs[1])], 0),
        (vec![unrelated(hs[1]), unless_b(hs[2])], 0),
    ];
    let mut out = Vec::new();
    for (answers, chosen) in shapes {
        let mut d = LoopDetector::default();
        for i in 0..3 {
            obs(&mut d, &game, &toy(i));
        }
        out.push(format!("{:?}", d.judge_choice(&answers)));
        out.push(format!("{:?}", d.choice_answered(&answers, chosen)));
        out.push(format!("{}:{}", d.steps(), d.visited_len()));
        out.push(verdict_text(&obs(&mut d, &game, &toy(0))));
    }
    out
}
