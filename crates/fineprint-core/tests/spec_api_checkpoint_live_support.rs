// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Pairs of matches for the tests of the trusted match checkpoint (REQ-NFR-006, REQ-CORE-006,
//! REQ-API-005). Black-box: written from the brief of issue #421.
//!
//! Included with `#[path = "spec_api_checkpoint_live_support.rs"] mod live;`.

#![allow(dead_code, unused_imports)]

#[path = "spec_api_hand_support.rs"]
pub mod hand;

pub use fineprint_base::ids::{ObjectId, PlayerId};
pub use fineprint_core::api::{
    ForkOptions, IRulesEngine, MatchSessionId, PlayerAction, RulesEngine,
};
pub use fineprint_core::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceTarget, PendingChoiceRequest,
};
pub use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
pub use fineprint_dsl::card::CardDefinitionDSL;
pub use hand::support::{bytes, cfg, config_with, deck, pending, respond, start};
pub use hand::{P1, P2, Table, card, of_type, sorcery};
pub use serde_json::{Value, json};

use fineprint_core::format::preset;

pub const P3: PlayerId = PlayerId::new(3);
/// The artifact whose free abilities stage a scenario.
pub const CONSOLE: &str = "test.console";

// ---------------------------------------------------------------------------------------------
// DSL.

pub fn lit(n: i64) -> Value {
    json!({ "LITERAL": n })
}
pub fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
pub fn aimed() -> Value {
    json!({"ref": "TARGET", "slot": 0})
}
pub fn everyone() -> Value {
    json!({"players": "ALL_PLAYERS"})
}
pub fn a_player() -> Value {
    json!({"pred": "IS_PLAYER"})
}
pub fn gain_by(player: Value, n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": player, "amount": lit(n)})
}
pub fn gain(n: i64) -> Value {
    gain_by(you(), n)
}
pub fn lose_by(player: Value, n: i64) -> Value {
    json!({"op": "LOSE_LIFE", "player": player, "amount": lit(n)})
}
pub fn may(body: Value) -> Value {
    json!({"op": "MAY", "player": you(), "body": [body]})
}
pub fn native(id: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": 1, "params": params})
}
pub fn turn(id: &str, params: Value) -> Value {
    native(&format!("native.turn.{id}"), params)
}
/// The two modes "`a`" and "`b`".
pub fn modes(a: Value, b: Value) -> Value {
    json!({"min": 1, "max": 1, "modes": [{"id": "a", "effect": a}, {"id": "b", "effect": b}]})
}
/// An instruction that lets its controller choose between the instructions `a` and `b`.
pub fn either(a: Value, b: Value) -> Value {
    let mut op = modes(a, b);
    op["op"] = json!("CHOOSE_MODE");
    op["chooser"] = you();
    op
}
/// One target slot.
pub fn one_target(selector: Value) -> Value {
    json!([{"slot": 0, "min": 1, "max": 1, "selector": selector}])
}
/// A free activated ability.
pub fn button(id: &str, effect: Value) -> Value {
    json!({"kind": "ACTIVATED", "abilityId": id,
        "cost": [{"cost": "PAY_MANA", "mana": "{0}"}], "effect": effect})
}
pub fn aimed_button(id: &str, selector: Value, effect: Value) -> Value {
    let mut a = button(id, effect);
    a["targets"] = one_target(selector);
    a
}
pub fn modal_button(id: &str, a: Value, b: Value) -> Value {
    let mut button = button(id, json!([]));
    button["modes"] = modes(a, b);
    button
}
pub fn triggered(id: &str, trigger: Value, effect: Value) -> Value {
    json!({"kind": "TRIGGERED", "abilityId": id, "trigger": trigger, "effect": effect})
}
pub fn on_event(kind: &str, subject: Value) -> Value {
    json!({"mode": "EVENT", "event": {"kind": kind, "subject": subject}})
}
pub fn at_end() -> Value {
    json!({"mode": "PHASE_STEP", "step": "END", "whose": you()})
}
pub fn delayed(trigger: Value, effect: Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "trigger": trigger, "effect": effect})
}
pub fn console(abilities: Vec<Value>) -> CardDefinitionDSL {
    card(CONSOLE, "Artifact", &[], "{0}", json!(abilities))
}

// ---------------------------------------------------------------------------------------------
// Matches.

/// A match in which every seat has a deck of its own, in the first main phase of player 1.
pub struct Setup {
    pub cards: Vec<CardDefinitionDSL>,
    /// One deck for every seat.
    pub decks: Vec<Vec<(&'static str, u32)>>,
    pub hand: u32,
    pub seed: u64,
    /// A format in which a game can start a subgame.
    pub subgames: bool,
}

impl Setup {
    pub fn open(&self) -> Table {
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(self.cards.clone());
        assert!(report.rejected.is_empty(), "{report:?}");
        let faults: Vec<_> = engine
            .get_card_support_report()
            .into_iter()
            .flat_map(|r| r.faults)
            .collect();
        assert!(faults.is_empty(), "{faults:?}");
        let mut config = if self.decks.len() == 2 {
            cfg()
        } else {
            config_with(preset("multiplayer").unwrap(), vec![])
        };
        config.format.banlist_ref = None;
        config.format.deck.min_main = 1;
        config.format.deck.max_copies = 200;
        config.format.deck.max_main = Some(200);
        config.format.starting_hand_size = self.hand;
        if self.subgames {
            config.format.format_id = "subgame".into();
        }
        config.starting_player = Some(P1);
        config.decks = self.decks.iter().map(|d| deck(d)).collect();
        let session = start(&mut engine, config, self.seed);
        let mut t = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        t.advance_to(1, "MAIN");
        t
    }
}

/// Player 1 has a console with `abilities` on the battlefield and priority in the first main
/// phase; `others` are more cards of every deck, four each.
pub fn staged_with(seats: usize, abilities: Vec<Value>, others: Vec<CardDefinitionDSL>) -> Table {
    let mut cards = vec![(console(abilities), 9)];
    cards.extend(others.into_iter().map(|c| (c, 4)));
    let mut t = Table::new(&cards, seats, 8);
    t.act(CONSOLE, None);
    t
}
pub fn staged(seats: usize, abilities: Vec<Value>) -> Table {
    staged_with(seats, abilities, vec![])
}

pub fn has_priority(t: &Table) -> bool {
    matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
}
pub fn mode(second: bool) -> R {
    R::SelectModes {
        modes: vec![second.into()],
    }
}
pub fn yes_or_no(yes: bool) -> R {
    if yes { R::Yes } else { R::No }
}
pub fn at_player(player: PlayerId) -> R {
    R::SelectTargets {
        targets: vec![vec![ChoiceTarget::Player(player)]],
    }
}
/// The definition of a visible object.
pub fn name_of(t: &Table, id: ObjectId) -> String {
    fn walk(v: &Value, id: &str) -> Option<String> {
        match v {
            Value::Object(m) if m.get("objectId").is_some_and(|o| o == id) => {
                m.get("cardDefId")?.as_str().map(str::to_owned)
            }
            Value::Object(m) => m.values().find_map(|v| walk(v, id)),
            Value::Array(a) => a.iter().find_map(|v| walk(v, id)),
            _ => None,
        }
    }
    walk(&t.view()["zones"], &format!("OBJ_{}", id.get())).unwrap_or_default()
}
/// Starts to cast `name`, or to activate the ability `name`, and leaves the next question open.
pub fn open_action(t: &mut Table, name: &str) {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority: {:?}", t.request())
    };
    let action = actions
        .iter()
        .find(|a| match a {
            R::InitiateCast { object, .. } | R::PlayLand { object, .. } => {
                name_of(t, *object) == name
            }
            R::Activate { ability_id, .. } => ability_id == name,
            _ => false,
        })
        .unwrap_or_else(|| panic!("{name} is not offered: {actions:?}"))
        .clone();
    t.answer(action);
}
/// Plays by the default answers until `answer` fits the open question, and leaves it open.
pub fn until_fits(t: &mut Table, answer: &R) {
    for _ in 0..200 {
        if t.request().validate(answer).is_ok() {
            return;
        }
        t.step();
    }
    panic!("never asked for {answer:?}");
}
/// Plays by the default answers until `answer` fits, and gives it.
pub fn answer_next(t: &mut Table, answer: R) {
    until_fits(t, &answer);
    t.answer(answer);
}
/// Plays by the default answers until a player has priority.
pub fn until_priority(t: &mut Table) {
    for _ in 0..60 {
        if has_priority(t) {
            return;
        }
        t.step();
    }
    panic!("no priority");
}
/// Resolves the stack.
pub fn settle(t: &mut Table) {
    for _ in 0..200 {
        if has_priority(t) && t.stack_len() == 0 {
            return;
        }
        t.step();
    }
    panic!("the stack does not empty: {:?}", t.request());
}
/// Uses the button `name`, giving `answers` when they fit, and resolves the stack.
pub fn press(t: &mut Table, name: &str, answers: &[R]) {
    open_action(t, name);
    for a in answers {
        answer_next(t, a.clone());
    }
    settle(t);
    while t.request().chooser != P1 {
        t.step();
    }
    assert_eq!(t.stack_len(), 0);
}
/// Uses the button `name` and leaves the ability on the stack.
pub fn hold(t: &mut Table, name: &str, answers: &[R]) {
    open_action(t, name);
    for a in answers {
        answer_next(t, a.clone());
    }
    until_priority(t);
    assert!(t.stack_len() > 0, "{name} waits on the stack");
}

pub fn lives(t: &Table) -> Vec<i64> {
    let v = t.view();
    let players = v["players"].as_array().unwrap();
    players
        .iter()
        .map(|p| p["life"].as_i64().unwrap())
        .collect()
}
/// The stack resolves; then the life totals.
pub fn lives_after(t: &mut Table) -> Vec<i64> {
    settle(t);
    lives(t)
}

pub fn checkpoint_of(t: &Table, session: MatchSessionId) -> String {
    t.engine.replay_checkpoint(session).unwrap().unwrap()
}
/// Runs `f` on another session of the engine.
pub fn within<T>(t: &mut Table, session: MatchSessionId, f: impl FnOnce(&mut Table) -> T) -> T {
    let own = std::mem::replace(&mut t.session, session);
    let out = f(t);
    t.session = own;
    out
}
pub fn plain_fork(t: &mut Table) -> MatchSessionId {
    let session = t.session;
    t.engine
        .fork_match(session, ForkOptions::default())
        .unwrap()
}

/// What a match does from here: its checkpoint, and what `future` makes of it. A restored match
/// and a fork without determinization have the same checkpoint and future.
#[track_caller]
pub fn outcome<T: PartialEq + std::fmt::Debug>(
    t: &mut Table,
    future: &impl Fn(&mut Table) -> T,
) -> (String, T) {
    let checkpoint = t.checkpoint();
    let copies = [("restored", t.restored()), ("forked", plain_fork(t))];
    for (how, s) in copies {
        assert_eq!(checkpoint_of(t, s), checkpoint, "{how}: the checkpoint");
    }
    let out = future(t);
    let end = t.checkpoint();
    for (how, s) in copies {
        let (then, late) = within(t, s, |t| (future(t), t.checkpoint()));
        assert_eq!(then, out, "{how}: the future");
        assert_eq!(late, end, "{how}: the checkpoint afterwards");
    }
    (checkpoint, out)
}

/// `build` makes two matches that differ in one point only. They go on differently, so their
/// checkpoints differ; equal play, a save and a fork give equal ones.
#[track_caller]
pub fn assert_covered<T: PartialEq + std::fmt::Debug>(
    build: impl Fn(bool) -> Table,
    future: impl Fn(&mut Table) -> T,
) {
    let first = outcome(&mut build(false), &future);
    let second = outcome(&mut build(true), &future);
    assert_eq!(build(false).checkpoint(), first.0, "equal play");
    assert_eq!(build(true).checkpoint(), second.0, "equal play");
    assert_ne!(
        first.1, second.1,
        "setup: the matches must go on differently"
    );
    assert_ne!(first.0, second.0, "equal checkpoints, different futures");
}
