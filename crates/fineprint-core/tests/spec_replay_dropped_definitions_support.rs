// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A recorded match that is exported after every action, for the
//! `spec_replay_dropped_definitions*` tests (REQ-API-005; issue #437). Black-box: public API and
//! DSL JSON only; synthetic cards. On its own it is an empty test target.

// Each test file uses its own part of this file.
#![allow(dead_code)]

#[path = "spec_api_hand_support.rs"]
pub mod hand;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine, StepResult};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, PendingChoiceRequest};
use fineprint_core::format::{FormatConfig, preset};
use fineprint_core::replay::{ReplayError, ReplayLoadResult, ReplayLog, load_replay_log};
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{Rng, cfg, deck, pending, respond, scripted_answer, start};
use hand::{P1, sorcery};
use serde_json::{Value, json};

pub type Pins = BTreeMap<String, String>;

// ---------------------------------------------------------------------------------------------
// DSL.

/// Creates one creature token whose definition only its power tells apart.
pub fn token(power: i64) -> Value {
    json!({"op": "CREATE_TOKEN", "count": {"LITERAL": 1}, "inline":
        {"cardTypes": ["Creature"], "colors": ["green"], "power": power, "toughness": 3}})
}
pub fn child() -> Value {
    json!({"op": "NATIVE_EFFECT", "id": "native.subgame.start", "version": 1, "params": {}})
}
pub fn restart() -> Value {
    json!({"op": "NATIVE_EFFECT", "id": "native.turn.restart_game", "version": 1, "params": {}})
}
pub fn digital(params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": "native.digital", "version": 1, "params": params})
}
pub fn life(op: &str, amount: i64) -> Value {
    json!({"op": op, "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": amount}})
}
/// "You may gain 1 life."
pub fn may() -> Value {
    json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [life("GAIN_LIFE", 1)]})
}
/// A free sorcery with this effect.
pub fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    sorcery(id, Value::Null, effect, &[])
}

// ---------------------------------------------------------------------------------------------
// The match.

/// A match that notes, after every accepted call, the exported pins and every definition id that
/// the omniscient view shows.
pub struct Game {
    pub e: Box<dyn IRulesEngine>,
    pub s: MatchSessionId,
    pub defs: Vec<CardDefinitionDSL>,
    /// Entry `k`: the pins exported after `k` actions.
    pub pins: Vec<Pins>,
    /// Entry `k`: the subgame depth after `k` actions.
    pub depths: Vec<usize>,
    /// Entry `k`: the permanents of the current game after `k` actions.
    pub boards: Vec<Vec<String>>,
    pub seen: BTreeSet<String>,
}

pub fn subgame_format() -> FormatConfig {
    let mut f = cfg().format;
    f.format_id = "subgame".into();
    f
}
pub fn digital_format() -> FormatConfig {
    preset("digital").expect("digital preset")
}

impl Game {
    /// Both seats play `copies` of each of the first `in_deck` definitions and draw `hand`.
    /// The other definitions are only registered.
    pub fn new(
        mut format: FormatConfig,
        defs: &[CardDefinitionDSL],
        in_deck: usize,
        copies: u32,
        hand: u32,
    ) -> Game {
        format.banlist_ref = None;
        format.deck.min_main = 1;
        format.deck.max_copies = 200;
        format.deck.max_main = Some(200);
        format.starting_hand_size = hand;
        let mut probe = RulesEngine::new();
        probe.register_card_definitions(defs.to_vec());
        let support = probe.get_card_support_report().into_iter();
        let faults: Vec<_> = support.flat_map(|r| r.faults).collect();
        assert!(faults.is_empty(), "{faults:?}");
        Game::on(Box::new(RulesEngine::new()), format, defs, in_deck, copies)
    }
    pub fn on(
        mut e: Box<dyn IRulesEngine>,
        format: FormatConfig,
        defs: &[CardDefinitionDSL],
        in_deck: usize,
        copies: u32,
    ) -> Game {
        let report = e.register_card_definitions(defs.to_vec());
        assert!(report.rejected.is_empty(), "{report:?}");
        let list: Vec<_> = defs[..in_deck]
            .iter()
            .map(|d| (d.card_def_id.as_str(), copies))
            .collect();
        let mut config = cfg();
        config.format = format;
        config.starting_player = Some(P1);
        config.decks = vec![deck(&list); 2];
        let s = start(&mut *e, config, 7);
        let mut g = Game {
            e,
            s,
            defs: defs.to_vec(),
            pins: vec![],
            depths: vec![],
            boards: vec![],
            seen: BTreeSet::new(),
        };
        g.note();
        g
    }
    /// A subgame match over `defs`: 60 or more cards, so that three levels have opening hands.
    pub fn nested(defs: &[CardDefinitionDSL]) -> Game {
        Game::nested_with(defs, false)
    }
    pub fn nested_with(defs: &[CardDefinitionDSL], undo: bool) -> Game {
        let mut f = subgame_format();
        f.allow_engine_undo = undo;
        let copies = 80_u32.div_ceil(u32::try_from(defs.len()).unwrap());
        Game::new(f, defs, defs.len(), copies, 14)
    }

    /// Notes a call made on the engine directly.
    pub fn noted(&mut self) {
        self.note();
    }
    fn note(&mut self) {
        let log = self.export();
        self.pins.push(log.header.definition_hashes);
        assert_eq!(
            log.actions.len() + 1,
            self.pins.len(),
            "one action per call"
        );
        self.depths.push(self.depth());
        self.boards.push(self.on_battlefield());
        collect_ids(&self.view(), &mut self.seen);
    }
    pub fn actions(&self) -> usize {
        self.pins.len() - 1
    }
    pub fn export(&self) -> ReplayLog {
        self.e.export_replay_log(self.s).expect("export")
    }
    pub fn view(&self) -> Value {
        json!(self.e.get_omniscient_state(self.s).unwrap())
    }
    pub fn request(&self) -> PendingChoiceRequest {
        pending(&*self.e, self.s).expect("the match goes on")
    }
    /// 0 in the main game, 1 in a subgame, 2 in a subgame of that.
    pub fn depth(&self) -> usize {
        depth_of(&*self.e, self.s)
    }
    pub fn answer(&mut self, a: R) -> StepResult {
        let q = self.request();
        let r = respond(&mut *self.e, self.s, q.chooser, q.request_id, a.clone())
            .unwrap_or_else(|e| panic!("{e:?}: {a:?} to {q:?}"));
        self.note();
        r
    }
    pub fn step(&mut self) -> StepResult {
        let q = self.request();
        self.answer(scripted_answer(&q))
    }
    pub fn try_sandbox(&mut self, command: SandboxCommand) -> Result<StepResult, ApiError> {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        };
        let r = self.e.execute_sandbox_command(self.s, &request);
        if r.is_ok() {
            self.note();
        }
        r
    }
    pub fn rewind(&mut self) {
        self.try_sandbox(SandboxCommand::RewindToSnapshot { ticks: 1 })
            .expect("rewind");
    }
    /// The chooser concedes the innermost subgame.
    pub fn end_child(&mut self) {
        let before = self.depth();
        assert!(before > 0, "in a subgame");
        let p = self.request().chooser;
        let r = self.e.concede(self.s, p).expect("concede");
        self.note();
        assert!(r.game_over.is_none(), "only the subgame ends");
        assert_eq!(self.depth(), before - 1, "one subgame has ended");
    }
    /// A priority decision with an empty stack.
    pub fn open(&self) -> bool {
        matches!(self.request().payload, ChoicePayload::PriorityAction { .. })
            && self.view()["zones"]["stack"] == json!([])
    }
    /// Passes until a player may cast `card` with an empty stack, and casts it.
    pub fn cast(&mut self, card: &str) {
        let depth = self.depth();
        for _ in 0..120 {
            if self.open()
                && let ChoicePayload::PriorityAction { actions, .. } = self.request().payload
            {
                let ids = objects_of(&self.view()["zones"], card);
                let cast = actions.into_iter().find(|a| {
                    matches!(a, R::InitiateCast { object, .. }
                        if ids.contains(&format!("OBJ_{}", object.get())))
                });
                if let Some(a) = cast {
                    self.answer(a);
                    return;
                }
            }
            self.step();
            assert_eq!(self.depth(), depth, "the game ended before {card} was cast");
        }
        panic!("{card} is never castable");
    }
    /// Answers until the stack is empty, or a subgame has started or ended.
    pub fn settle(&mut self) {
        let depth = self.depth();
        for _ in 0..60 {
            if self.depth() != depth || self.open() {
                return;
            }
            self.step();
        }
        panic!("the stack does not empty");
    }
    pub fn play(&mut self, card: &str) {
        self.cast(card);
        self.settle();
    }
    /// Plays a card that starts a subgame.
    pub fn enter(&mut self, card: &str) {
        let depth = self.depth();
        self.play(card);
        assert_eq!(self.depth(), depth + 1, "{card} starts a subgame");
    }
    /// Plays a card that makes one token, and gives the token's definition id.
    pub fn make(&mut self, card: &str) -> String {
        let before = self.on_battlefield();
        self.play(card);
        let mut made = self.on_battlefield();
        for id in &before {
            made.remove(made.iter().position(|m| m == id).expect("nothing left"));
        }
        assert_eq!(made.len(), 1, "one token was made: {made:?}");
        assert!(is_derived(&made[0]), "{made:?}");
        made.remove(0)
    }
    /// The definition ids of the permanents of the current game.
    pub fn on_battlefield(&self) -> Vec<String> {
        let v = self.view();
        let b = v["zones"]["battlefield"].as_array().unwrap().iter();
        b.map(|o| o["cardDefId"].as_str().unwrap().to_owned())
            .collect()
    }

    // -----------------------------------------------------------------------------------------
    // Checks.

    /// Contract a, b and the loads: every definition ever seen is pinned, the pins only grow,
    /// and every prefix loads without a remark on a missing pin.
    pub fn check(&self) -> ReplayLog {
        self.check_prefixes(|_| true)
    }
    /// [`Game::check`] with the loads of the chosen prefixes and of the whole log.
    pub fn check_prefixes(&self, chosen: impl Fn(usize) -> bool) -> ReplayLog {
        let log = self.export();
        let pins = &log.header.definition_hashes;
        for id in &self.seen {
            assert!(pins.contains_key(id), "{id} was instantiated: {pins:?}");
        }
        for (k, two) in self.pins.windows(2).enumerate() {
            for (id, hash) in &two[0] {
                assert_eq!(two[1].get(id), Some(hash), "{id} after {} actions", k + 1);
            }
        }
        assert_eq!(self.pins.last(), Some(pins));
        let log = roundtrip(&log);
        for n in (0..=log.actions.len()).filter(|&n| chosen(n)) {
            let (e, s, r) = self.loaded(&log, Some(n));
            assert_eq!(r.unpinned_definitions, Vec::<String>::new(), "prefix {n}");
            let unmade: Vec<_> = pins
                .keys()
                .filter(|id| is_derived(id) && !self.pins[n].contains_key(*id))
                .cloned()
                .collect();
            assert_eq!(r.unconfirmed_definitions, unmade, "prefix {n}");
            let again = e.export_replay_log(s).expect("export of a loaded match");
            assert_eq!(again.header.definition_hashes, self.pins[n], "prefix {n}");
        }
        let (e, s, r) = self.loaded(&log, None);
        assert_eq!(r.unpinned_definitions, Vec::<String>::new());
        assert_eq!(r.unconfirmed_definitions, Vec::<String>::new());
        assert_eq!(e.export_replay_log(s).unwrap(), log);
        log
    }
    /// A load that succeeds.
    pub fn loaded(
        &self,
        log: &ReplayLog,
        up_to: Option<usize>,
    ) -> (RulesEngine, MatchSessionId, ReplayLoadResult) {
        let (e, r) = load(log, &self.defs, up_to);
        let r = r.unwrap_or_else(|e| panic!("prefix {up_to:?}: {e}"));
        assert!(r.drift.is_empty(), "prefix {up_to:?}: {}", r.drift);
        let n = up_to.unwrap_or(log.actions.len());
        assert_eq!(r.applied_actions, n);
        assert_eq!(r.state_hash.as_ref(), Some(&log.state_hashes[n]));
        let s = r.session.expect("a session");
        assert_eq!(depth_of(&e, s), self.depths[n], "prefix {n}");
        (e, s, r)
    }
    /// The loads of an old log: `log` without the pins of `dropped`. Whether prefix `n` loads
    /// follows from `current(n)`, the dropped ids that the match still has after `n` actions.
    /// Gives the number of refused prefixes.
    pub fn check_old(
        &self,
        log: &ReplayLog,
        dropped: &[String],
        current: impl Fn(usize) -> Vec<String>,
    ) -> usize {
        let old = roundtrip(&without(log, dropped));
        let mut want = dropped.to_vec();
        want.sort();
        let (_, _, whole) = self.loaded(&old, None);
        assert_eq!(whole.unpinned_definitions, want, "the whole log");
        assert_eq!(whole.unconfirmed_definitions, Vec::<String>::new());
        let mut refused = 0;
        for n in 0..=old.actions.len() {
            let held = current(n);
            if held.is_empty() {
                let (_, _, r) = self.loaded(&old, Some(n));
                let gone: Vec<_> = want
                    .iter()
                    .filter(|id| self.pins[n].contains_key(*id))
                    .cloned()
                    .collect();
                assert_eq!(r.unpinned_definitions, gone, "prefix {n}");
            } else {
                refused += 1;
                let (e, r) = load(&old, &self.defs, Some(n));
                let Err(ReplayError::Malformed(text)) = &r else {
                    panic!("prefix {n} lacks the pins of {held:?}: {r:?}");
                };
                assert!(held.iter().any(|id| text.contains(id)), "{n}: {text}");
                assert_untouched(&e);
            }
        }
        refused
    }
}

fn depth_of(e: &dyn IRulesEngine, s: MatchSessionId) -> usize {
    let Some(q) = pending(e, s) else { return 0 };
    let Some(rest) = q.reason.cr.strip_prefix("Subgame ") else {
        return 0;
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().expect("a subgame depth")
}

fn collect_ids(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            if let Some(id) = m.get("cardDefId").and_then(Value::as_str) {
                out.insert(id.to_owned());
            }
            m.values().for_each(|v| collect_ids(v, out));
        }
        Value::Array(a) => a.iter().for_each(|v| collect_ids(v, out)),
        _ => {}
    }
}

fn objects_of(v: &Value, card: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match v {
        Value::Object(m) => {
            if m.get("cardDefId").is_some_and(|c| c == card) {
                out.extend(m["objectId"].as_str().map(str::to_owned));
            }
            m.values().for_each(|v| out.extend(objects_of(v, card)));
        }
        Value::Array(a) => a.iter().for_each(|v| out.extend(objects_of(v, card))),
        _ => {}
    }
    out
}

pub fn is_derived(id: &str) -> bool {
    id.strip_prefix("inline.").is_some_and(|h| h.len() == 64)
}
pub fn derived(log: &ReplayLog) -> Vec<String> {
    let ids = log.header.definition_hashes.keys();
    ids.filter(|id| is_derived(id)).cloned().collect()
}
pub fn load(
    log: &ReplayLog,
    defs: &[CardDefinitionDSL],
    up_to: Option<usize>,
) -> (RulesEngine, Result<ReplayLoadResult, ReplayError>) {
    let mut e = RulesEngine::new();
    let r = load_replay_log(&mut e, log, defs, up_to);
    (e, r)
}
pub fn roundtrip(log: &ReplayLog) -> ReplayLog {
    let bytes = log.encode().expect("encode");
    let back = ReplayLog::decode(&bytes).expect("decode");
    assert_eq!(&back, log);
    assert_eq!(back.encode().expect("encode"), bytes);
    back
}
pub fn without(log: &ReplayLog, ids: &[String]) -> ReplayLog {
    let mut l = log.clone();
    for id in ids {
        let pin = l.header.definition_hashes.remove(id);
        assert!(pin.is_some(), "the new header pins {id}");
    }
    l
}
/// `log` with a wrong hash for `id`, which it pins.
pub fn with_wrong_hash(log: &ReplayLog, id: &str) -> ReplayLog {
    let mut l = log.clone();
    let pin = l.header.definition_hashes.get_mut(id);
    let hash = pin.unwrap_or_else(|| panic!("the new header pins {id}"));
    let last = hash.pop().unwrap();
    hash.push(if last == '0' { '1' } else { '0' });
    l
}
pub fn assert_untouched(e: &RulesEngine) {
    assert_eq!(e.coverage().cards_total, 0, "engine untouched");
    assert_eq!(
        e.get_pending_choice(MatchSessionId(1)),
        Err(ApiError::UnknownSession)
    );
}
/// The load is refused, by an error or by a drift report, and leaves nothing behind.
pub fn assert_refused(log: &ReplayLog, defs: &[CardDefinitionDSL], up_to: Option<usize>) {
    let (e, r) = load(log, defs, up_to);
    match r {
        Err(ReplayError::Malformed(_)) => {}
        Ok(r) => {
            assert!(!r.drift.is_empty(), "accepted: {r:?}");
            assert_eq!(r.session, None);
            assert_eq!(r.applied_actions, 0);
            assert_eq!(r.state_hash, None);
            assert_eq!(r.unpinned_definitions, Vec::<String>::new());
            assert_eq!(r.unconfirmed_definitions, Vec::<String>::new());
        }
        Err(e) => panic!("{e:?}"),
    }
    assert_untouched(&e);
}

/// Plays `steps` random calls: casts, passes, concessions of subgames and, if `undo`, rewinds.
/// A subgame of a subgame casts none of `starters`, which keeps the replays quick. Stops early
/// when the main game is over.
pub fn wander(g: &mut Game, seed: u64, steps: usize, undo: bool, starters: &[&str]) {
    let mut rng = Rng::new(seed);
    for _ in 0..steps {
        let Some(q) = pending(&*g.e, g.s) else { return };
        if undo && rng.below(12) == 0 && g.actions() > 4 {
            // Refused when there is nothing recorded to go back to.
            let _ = g.try_sandbox(SandboxCommand::RewindToSnapshot {
                ticks: usize::try_from(rng.below(4)).unwrap(),
            });
            continue;
        }
        if g.depth() > 0 && rng.below(14) == 0 {
            // The spell that started it may start another one in the same call.
            g.e.concede(g.s, q.chooser).expect("concede");
            g.note();
            continue;
        }
        let mut a = scripted_answer(&q);
        let zones = g.view()["zones"].clone();
        let barred: BTreeSet<_> = starters
            .iter()
            .filter(|_| g.depth() > 1)
            .flat_map(|card| objects_of(&zones, card))
            .collect();
        let mut actions = match &q.payload {
            ChoicePayload::PriorityAction { actions, .. } if g.open() => actions.clone(),
            _ => vec![],
        };
        actions.retain(|a| {
            !matches!(a, R::InitiateCast { object, .. }
                if barred.contains(&format!("OBJ_{}", object.get())))
        });
        if !actions.is_empty() && rng.below(4) > 0 {
            a = actions[usize::try_from(rng.below(actions.len() as u64)).unwrap()].clone();
        }
        g.answer(a);
    }
}

pub fn other(p: PlayerId) -> PlayerId {
    PlayerId::new(3 - p.get())
}
