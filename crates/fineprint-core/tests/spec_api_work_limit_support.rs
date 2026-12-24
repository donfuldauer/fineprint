// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared part of the `spec_api_work_limit_*` tests: what a live match does when a resolution, an
//! event batch or its triggers exceed a work limit (REQ-API-002, REQ-DSL-010, REQ-EVENT-001,
//! REQ-LOOP-001). Included with `#[path]`; on its own it is an empty test target. Synthetic cards
//! only.

// Each test file uses its own part of this file.
#![allow(dead_code, unused_imports)]

#[path = "spec_api_undefined_x_support.rs"]
mod undefined_x;

pub use fineprint_core::api::{ApiError, IRulesEngine, RulesEngine, StepResult};
pub use fineprint_core::format::PolicyAction;
pub use fineprint_core::sandbox::{PermanentMutation, PlayerMutation, SandboxCommand};
pub use fineprint_core::view::{EngineDomainEvent, Viewer};
pub use undefined_x::*;

/// The most tokens one resolution creates, and the greatest DRAW or REPEAT count.
pub const LIMIT: i64 = 4096;
/// The public fault kind of point 8 of the decision.
pub const KIND: &str = "WORK_LIMIT_EXCEEDED";
/// Every viewer of a two-player match.
pub const VIEWERS: [Viewer; 3] = [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator];

// ---------------------------------------------------------------------------------------------
// Effects.

pub fn math(op: &str, lhs: Value, rhs: Value) -> Value {
    json!({"MATH": {"op": op, "lhs": lhs, "rhs": rhs}})
}
/// X times X.
pub fn squared() -> Value {
    math("MUL", json!("X"), json!("X"))
}
/// 17 times X: 4097, one above the limit, at X = 241.
pub fn seventeen_x() -> Value {
    math("MUL", json!("X"), lit(17))
}
/// "Create `count` Things."
pub fn things(count: Value) -> Value {
    json!({"op": "CREATE_TOKEN", "count": count,
        "inline": {"name": "Thing", "cardTypes": ["Artifact"]}})
}
/// "Create `count` 1/1 creatures."
pub fn bodies(count: Value) -> Value {
    json!({"op": "CREATE_TOKEN", "count": count,
        "inline": {"name": "Body", "cardTypes": ["Creature"], "power": 1, "toughness": 1}})
}
pub fn draw(count: Value) -> Value {
    json!({"op": "DRAW", "player": you(), "count": count})
}
pub fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": body})
}
pub fn repeat(times: Value, body: Value) -> Value {
    json!({"op": "REPEAT", "times": times, "body": body})
}
/// A condition that always has this result.
pub fn always(result: bool) -> Value {
    json!({"pred": "COMPARE", "cmp": "EQ", "lhs": lit(1), "rhs": lit(if result { 1 } else { 2 })})
}

// ---------------------------------------------------------------------------------------------
// The match.

/// [`game`] for definitions that registration refuses: they are in the match as UNSUPPORTED,
/// under `on_unsupported: WARN`. Every fault must contain `reason`.
pub fn refused_game(cards: Vec<CardDefinitionDSL>, reason: &str) -> Table {
    let mut engine = RulesEngine::new();
    let mut all = cards;
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    let report = engine.register_card_definitions(all);
    assert!(report.rejected.is_empty(), "{report:?}");
    let reports = engine.get_card_support_report().into_iter();
    let faults: Vec<String> = reports.flat_map(|r| r.faults).collect();
    assert!(
        faults.iter().all(|f| f.contains(reason)),
        "refused for another reason: {faults:?}"
    );
    let mut config = cfg();
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 1;
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    config.starting_player = Some(P1);
    config.decks = vec![deck(&[(FILLER, 20)]); 2];
    let session = start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "PRECOMBAT_MAIN");
    t
}

/// A match and the faults it has reported to its viewers.
pub struct Live {
    pub t: Table,
    /// The number of work limit faults so far; every viewer has seen exactly these.
    pub faults: usize,
}

/// The faults of the last accepted call, as `viewer` sees them.
pub fn faults_seen(t: &Table, viewer: Viewer) -> Vec<(String, Option<String>)> {
    let events = t.engine.get_domain_events(t.session, viewer).unwrap();
    let faults = events.into_iter().filter_map(|e| match e {
        EngineDomainEvent::EngineFault { kind, details } => Some((kind, details)),
        _ => None,
    });
    faults.collect()
}

impl Live {
    pub fn new(t: Table) -> Live {
        Live { t, faults: 0 }
    }
    /// Notes the faults of the last accepted call: REQ-NET-004, REQ-CORE-004, every viewer is
    /// told the same kinds and never a detail.
    pub fn note(&mut self, r: &StepResult) {
        let seen = VIEWERS.map(|v| faults_seen(&self.t, v));
        for (kind, details) in &seen[0] {
            assert_eq!(kind, KIND);
            assert_eq!(*details, None);
        }
        assert_eq!(seen[0], seen[1]);
        assert_eq!(seen[0], seen[2]);
        assert!(r.game_over.is_some() || r.pending.is_some(), "paused");
        self.faults += seen[0].len();
    }
    /// Answers the pending question.
    pub fn send(&mut self, a: R) -> StepResult {
        let r = submit(&mut self.t, a);
        self.note(&r);
        r
    }
    pub fn timeout(&mut self) -> StepResult {
        let who = self.t.request().chooser;
        let q = self.t.request();
        let r = self
            .t
            .engine
            .submit_timeout(self.t.session, who)
            .unwrap_or_else(|e| panic!("timeout: {e:?}: {q:?}"));
        self.note(&r);
        r
    }
    /// Answers the pending question: passes priority, or takes an offer and the default.
    pub fn advance(&mut self) -> StepResult {
        let a = if has_priority(&self.t) {
            R::PassPriority
        } else {
            reply(&self.t.request(), true)
        };
        self.send(a)
    }
    /// Casts `id` from player 1's hand with X = `x`, if one is given, paying with exactly `mana`
    /// mana, and gives priority with it on the stack.
    pub fn cast(&mut self, id: &str, x: Option<u64>, mana: usize) -> ObjectId {
        pool(&mut self.t, units(mana, &[]));
        let it = in_hand(&mut self.t, id);
        cast(&mut self.t, it, "NORMAL");
        if let Some(x) = x {
            choose_x(&mut self.t, x);
        }
        finish(&mut self.t);
        it
    }
    /// Both players pass once: the top object of the stack resolves, up to its first question.
    pub fn both_pass(&mut self) {
        for _ in 0..2 {
            assert!(has_priority(&self.t), "{:?}", self.t.request());
            self.send(R::PassPriority);
        }
    }
    /// Passes until the stack is empty and a player has priority. Gives the other questions.
    pub fn resolve(&mut self) -> Vec<PendingChoiceRequest> {
        let mut asked = vec![];
        for _ in 0..200 {
            if has_priority(&self.t) {
                if stack(&self.t) == 0 {
                    return asked;
                }
            } else {
                asked.push(self.t.request());
            }
            self.advance();
        }
        panic!("the match does not go on: {asked:?}");
    }
    /// Passes until player `who` has priority with an empty stack in `phase` of `turn`.
    pub fn until(&mut self, turn: u64, phase: &str, who: PlayerId) {
        for _ in 0..400 {
            if has_priority(&self.t) && self.t.request().chooser == who {
                let v = self.t.view();
                let info = &v["turnInfo"];
                if v["zones"]["stack"] == json!([])
                    && info["turnNumber"] == turn
                    && info["phase"] == phase
                {
                    return;
                }
            }
            self.advance();
        }
        panic!("not reached: {}", self.t.view()["turnInfo"]);
    }
    /// The match goes on into the next player's turn, without another fault.
    pub fn goes_on(&mut self) {
        let before = self.faults;
        self.until(2, "PRECOMBAT_MAIN", P2);
        assert_eq!(self.faults, before, "the fault is reported again");
    }
    /// The number of tokens on the battlefield.
    pub fn tokens(&self) -> usize {
        battlefield(&self.t, "test.").1
    }
    pub fn hash(&self) -> String {
        self.t.view()["stateHash"].as_str().unwrap().to_owned()
    }
}

/// How many battlefield objects have a definition id starting with `prefix`, and how many are
/// anything else (the tokens of these tests).
pub fn battlefield(t: &Table, prefix: &str) -> (usize, usize) {
    let v = t.view();
    let all = v["zones"]["battlefield"].as_array().unwrap();
    let cards = all
        .iter()
        .filter(|o| {
            o["cardDefId"]
                .as_str()
                .is_some_and(|d| d.starts_with(prefix))
        })
        .count();
    (cards, all.len() - cards)
}
