// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Sandbox edits and rewinds that leave or enter a subgame (REQ-API-003, REQ-API-005,
//! REQ-CORE-006, REQ-ZONE-002; CR 730.1a, 730.5; issues #453, #479).

#[path = "spec_replay_dropped_definitions_support.rs"]
mod dropped;

use dropped::hand::support::bytes;
use dropped::*;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ForkOptions, MatchSessionId, StepResult};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};

const CHILD: &str = "test.child";
const MAKER: &str = "test.maker";

fn cards() -> Vec<CardDefinitionDSL> {
    vec![
        spell(CHILD, json!([child(), life("GAIN_LIFE", 1)])),
        spell(MAKER, json!([token(1)])),
    ]
}

/// What a decision looks like from outside: the depth, the question and the public game.
#[derive(Clone, Debug, PartialEq)]
struct Moment {
    depth: usize,
    question: Value,
    game: Vec<Value>,
}

fn moment(g: &Game) -> Moment {
    let (q, v) = (g.request(), g.view());
    Moment {
        depth: g.depth(),
        question: json!([
            q.chooser.get(),
            format!("{:?}", q.choice_type),
            q.reason.cr,
            format!("{:?}", q.payload)
        ]),
        game: ["zones", "players", "turnInfo"]
            .map(|k| v[k].clone())
            .to_vec(),
    }
}

/// Runs `f` on `session` instead of the match of `g`. Nothing of it is noted.
fn on<T>(g: &mut Game, session: MatchSessionId, f: impl FnOnce(&mut Game) -> T) -> T {
    let own = std::mem::replace(&mut g.s, session);
    let out = f(g);
    g.s = own;
    out
}
fn restored(g: &mut Game) -> MatchSessionId {
    let saved = bytes(&*g.e, g.s);
    g.e.deserialize_state(&saved).unwrap()
}
fn copy(g: &mut Game) -> MatchSessionId {
    let s = g.s;
    g.e.fork_match(s, ForkOptions::default()).unwrap()
}
fn send(g: &mut Game, command: SandboxCommand, settle: bool) -> StepResult {
    let request = SandboxRequest {
        command,
        run_sba_and_triggers_after: settle,
    };
    g.e.execute_sandbox_command(g.s, &request).unwrap()
}

/// CR 730.5. The players concede every game from here: each concession ends the innermost one only,
/// and that in the main game ends the match.
fn concede_all(g: &mut Game) {
    loop {
        let depth = g.depth();
        let p = g.request().chooser;
        let r = g.e.concede(g.s, p).unwrap();
        assert_eq!(r.game_over.is_some(), depth == 0, "at depth {depth}");
        if depth == 0 {
            return;
        }
        assert_eq!(g.depth(), depth - 1);
    }
}

/// From the decision `now`, goes back to every one of the last `reach` decisions of `past`, in a
/// restored match and in the match itself (a fork of it).
fn check_rewinds(g: &mut Game, past: &[Moment], reach: usize) {
    let now = past.len() - 1;
    for ticks in 0..=reach.min(now) {
        for session in [restored(g), copy(g)] {
            on(g, session, |g| {
                send(g, SandboxCommand::RewindToSnapshot { ticks }, false);
                assert_eq!(moment(g), past[now - ticks], "{ticks} back from {now}");
                // The restored match saves and loads, and each of its games ends by itself.
                let again = restored(g);
                on(g, again, |g| {
                    assert_eq!(
                        moment(g),
                        past[now - ticks],
                        "saved: {ticks} back from {now}"
                    );
                });
                concede_all(g);
            });
        }
    }
}

/// A match that keeps every decision.
struct Kept {
    g: Game,
    past: Vec<Moment>,
}
impl Kept {
    /// One decision before the first subgame starts.
    fn new() -> Kept {
        let mut g = Game::nested_with(&cards(), true);
        g.cast(CHILD);
        let past = vec![moment(&g)];
        Kept { g, past }
    }
    fn step(&mut self) {
        self.g.step();
        self.past.push(moment(&self.g));
    }
    /// Steps until the depth is `depth`.
    fn until(&mut self, depth: usize) {
        for _ in 0..40 {
            if self.g.depth() == depth {
                return;
            }
            self.step();
        }
        panic!("depth {depth} is not reached");
    }
    /// Steps until the chooser may cast `card` with an empty stack, and casts it.
    fn cast(&mut self, card: &str) {
        for _ in 0..40 {
            if self.g.open()
                && let Some(cast) = self.offered(card)
            {
                self.g.answer(cast);
                self.past.push(moment(&self.g));
                return;
            }
            self.step();
        }
        panic!("{card} is never castable");
    }
    fn offered(&self, card: &str) -> Option<R> {
        let q = self.g.request();
        let ChoicePayload::PriorityAction { actions, .. } = q.payload else {
            return None;
        };
        let v = self.g.view();
        let hand = &v["zones"]["hands"][format!("PLAYER_{}", q.chooser.get())];
        let ids: Vec<_> = hand
            .as_array()?
            .iter()
            .filter(|o| o["cardDefId"] == card)
            .map(|o| o["objectId"].clone())
            .collect();
        actions.into_iter().find(|a| {
            matches!(a, R::InitiateCast { object, .. }
                if ids.contains(&json!(format!("OBJ_{}", object.get()))))
        })
    }
    fn end_child(&mut self) {
        self.g.end_child();
        self.past.push(moment(&self.g));
    }
}

/// REQ-API-005, REQ-CORE-006: from the first questions of a child game to before it began, and
/// inside it.
#[test]
fn req_api_005_rewind_out_of_a_child_and_inside_it() {
    let mut k = Kept::new();
    k.until(1);
    check_rewinds(&mut k.g, &k.past, 3);
    for _ in 0..4 {
        k.step();
    }
    check_rewinds(&mut k.g, &k.past, 7);
}

/// REQ-API-005, REQ-CORE-006: over two levels.
#[test]
fn req_api_005_rewind_over_two_levels() {
    let mut k = Kept::new();
    k.until(1);
    let outer = k.past.len() - 1;
    k.cast(CHILD);
    k.until(2);
    k.step();
    let now = k.past.len() - 1;
    assert_eq!(k.g.depth(), 2);
    // To before the inner game, and to before the outer one.
    check_rewinds(&mut k.g, &k.past, 3);
    let to_main = now - outer + 1;
    assert_eq!(k.past[now - to_main].depth, 0);
    for ticks in [to_main - 1, to_main] {
        let session = copy(&mut k.g);
        let past = &k.past;
        on(&mut k.g, session, |g| {
            send(g, SandboxCommand::RewindToSnapshot { ticks }, false);
            assert_eq!(moment(g), past[now - ticks]);
            concede_all(g);
        });
    }
}

/// REQ-API-005, REQ-CORE-006: after the child ended, to a decision after it and back into it.
#[test]
fn req_api_005_rewind_after_the_child_ended() {
    let mut k = Kept::new();
    k.until(1);
    k.step();
    k.end_child();
    k.step();
    assert_eq!(k.g.depth(), 0);
    check_rewinds(&mut k.g, &k.past, 6);
}

/// REQ-API-005: a match that goes on after a rewind over the start of a child game has a log that
/// loads.
#[test]
fn req_api_005_the_log_of_such_a_rewind_loads() {
    let mut g = Game::nested_with(&cards(), true);
    g.enter(CHILD);
    g.rewind();
    assert_eq!(g.depth(), 0);
    g.step();
    assert_eq!(g.depth(), 1, "the child starts again");
    g.step();
    g.end_child();
    g.step();
    g.check();
}

// ---------------------------------------------------------------------------------------------
// An edit that ends the child.

fn life_of(g: &Game, player: usize) -> i64 {
    g.view()["players"][player - 1]["life"].as_i64().unwrap()
}
/// `player` has no life left, and state-based actions follow.
fn kill(g: &mut Game, player: PlayerId) -> StepResult {
    let r = send(
        g,
        SandboxCommand::MutatePlayer {
            player,
            mutations: vec![PlayerMutation::SetLife(0)],
        },
        true,
    );
    g.noted();
    r
}

/// REQ-ZONE-002, REQ-API-003, CR 730.5: the edit ends the child as a concession does. The game
/// around it goes on, now and after a save, and every prefix of the log loads.
#[test]
fn req_zone_002_an_edit_ends_one_child() {
    let mut g = Game::nested(&cards());
    g.enter(CHILD);
    let token = g.make(MAKER);
    let loser = g.request().chooser;
    let twin = copy(&mut g);
    let r = kill(&mut g, loser);
    assert!(r.game_over.is_none(), "only the subgame ends");
    assert!(r.pending.is_some());
    assert_eq!(g.depth(), 0);
    assert_eq!(life_of(&g, 1), 21, "the spell finished, once");
    assert_eq!(g.on_battlefield(), Vec::<String>::new(), "main game");
    let conceded = on(&mut g, twin, |g| {
        g.e.concede(g.s, loser).unwrap();
        moment(g)
    });
    assert_eq!(moment(&g), conceded, "as after a concession");

    let saved = restored(&mut g);
    let now = moment(&g);
    on(&mut g, saved, |g| {
        assert_eq!(moment(g), now);
        concede_all(g);
    });
    g.step();
    g.step();
    let log = g.check();
    assert!(log.header.definition_hashes.contains_key(&token));
}

/// REQ-ZONE-002, REQ-API-003, CR 730.5: with two levels each edit ends one of them.
#[test]
fn req_zone_002_edits_end_two_levels() {
    let mut g = Game::nested(&cards());
    g.enter(CHILD);
    g.enter(CHILD);
    let token = g.make(MAKER);
    for depth in [1, 0] {
        let loser = g.request().chooser;
        let r = kill(&mut g, loser);
        assert!(r.game_over.is_none());
        assert_eq!(g.depth(), depth);
        let saved = restored(&mut g);
        let now = moment(&g);
        on(&mut g, saved, |g| {
            assert_eq!(moment(g), now);
            concede_all(g);
        });
        g.step();
    }
    assert_eq!(life_of(&g, 1), 21);
    let log = g.check();
    assert!(log.header.definition_hashes.contains_key(&token));
    // In the main game the same edit ends the match.
    let loser = g.request().chooser;
    assert!(kill(&mut g, loser).game_over.is_some());
}

/// REQ-API-003, REQ-API-005: a rewind goes back over the edit that ended the child.
#[test]
fn req_api_003_rewind_over_the_edit_that_ended_the_child() {
    let mut g = Game::nested_with(&cards(), true);
    g.enter(CHILD);
    g.step();
    let before = moment(&g);
    let loser = g.request().chooser;
    kill(&mut g, loser);
    assert_eq!(g.depth(), 0);
    g.rewind();
    assert_eq!(moment(&g), before);
    concede_all(&mut g);
}
