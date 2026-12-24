// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Property: small sequences of token, repeat and life instructions around the work limits agree
//! with a model of the decision (REQ-DSL-010, REQ-LOOP-001, REQ-CORE-006; CR 608.2c). The seed is
//! fixed. Public API only; synthetic cards only.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use support::*;

/// A xorshift generator with a literal seed.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).unwrap()).unwrap()
    }
    fn pick(&mut self, from: &[i64]) -> i64 {
        from[self.below(from.len())]
    }
}

#[derive(Clone, Debug)]
enum Step {
    Tokens(i64),
    Gain(i64),
    Repeat(i64, Vec<Step>),
}
/// Most token counts are above the limit, so that few tokens are made.
fn steps(rng: &mut Rng, depth: usize) -> Vec<Step> {
    let n = 1 + rng.below(3);
    (0..n)
        .map(|_| match rng.below(if depth == 0 { 3 } else { 5 }) {
            0 => Step::Tokens(rng.pick(&[4097, 4098, 5000, 65_025, 1_000_000])),
            1 => Step::Tokens(rng.pick(&[0, 1, 2, 3, 4097])),
            2 => Step::Gain(rng.pick(&[1, 2, 5])),
            _ => {
                let times = rng.pick(&[0, 1, 2, 3, 4097, 65_025]);
                Step::Repeat(times, steps(rng, depth - 1))
            }
        })
        .collect()
}
fn effect(all: &[Step]) -> Value {
    let one = |s: &Step| match s {
        Step::Tokens(n) => things(lit(*n)),
        Step::Gain(n) => gain(*n),
        Step::Repeat(n, body) => repeat(lit(*n), effect(body)),
    };
    all.iter().map(one).collect()
}

/// Points 1 and 4 of the decision.
#[derive(Default)]
struct Model {
    tokens: i64,
    gained: i64,
    exceeded: bool,
}
impl Model {
    fn run(&mut self, all: &[Step]) {
        for s in all {
            match s {
                Step::Tokens(n) if self.tokens + n > LIMIT => self.exceeded = true,
                Step::Tokens(n) => self.tokens += n,
                Step::Gain(n) => self.gained += n,
                Step::Repeat(n, _) if *n > LIMIT => self.exceeded = true,
                Step::Repeat(n, body) => (0..*n).for_each(|_| self.run(body)),
            }
        }
    }
}

/// REQ-DSL-010, REQ-LOOP-001, REQ-CORE-006, CR 608.2c: tokens, life and faults are those of the
/// model, for every sequence.
#[test]
fn req_dsl_010_sequences_agree_with_the_model() {
    let mut rng = Rng(0x0409_5eed);
    let (mut above, mut within) = (0, 0);
    for case in 0..60 {
        let all = steps(&mut rng, 2);
        let mut model = Model::default();
        model.run(&all);
        if model.exceeded {
            above += 1;
        } else {
            within += 1;
        }
        // Registration refuses the certain overruns.
        let mut l = Live::new(refused_game(vec![plain("{0}", effect(&all))], ""));
        l.cast(SPELL, None, 0);
        l.both_pass();
        let seen = (l.tokens(), l.t.life(1), l.faults);
        let expected = (
            usize::try_from(model.tokens).unwrap(),
            20 + model.gained,
            usize::from(model.exceeded),
        );
        assert_eq!(seen, expected, "case {case}: {all:?}");
        assert_eq!((stack(&l.t), has_priority(&l.t)), (0, true));
        l.send(R::PassPriority);
        assert_eq!(l.faults, expected.2, "case {case}: told again");
    }
    assert!(above > 20 && within > 5, "{above} above, {within} within");
}
