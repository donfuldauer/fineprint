// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Matches stopped at a question inside a resolution, and ways to copy or edit them there
//! (REQ-API-004, REQ-CORE-001, REQ-API-003).
//!
//! Included with `#[path = "spec_api_fork_inside_resolution_support.rs"] mod inside;`.

#![allow(dead_code)]

#[path = "spec_api_hand_support.rs"]
pub mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{ApiError, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{
    ChoicePayload, ChoiceResponse as R, ChoiceType, PendingChoiceRequest,
};
use fineprint_core::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{LAND_GREEN, bytes, def, pending, scripted_answer};
use hand::*;
use serde_json::{Value, json};

pub const DISCOVER: &str = "CR 701.57a";
/// The window for actions taken "as you cascade".
pub const CASCADE: &str = "CR 702.85b";
/// The question whether to cast the last card cascade exiled, asked after that window.
pub const CASCADE_HIT: &str = "CR 702.85a";
pub const SEARCH: &str = "CR 734.1";
/// The "may" question of a `MAY` instruction.
pub const MAY: &str = "CR 608.2d";

pub const SPELL: &str = "test.inside_spell";
pub const COSTLY: &str = "test.costly";
const FOUND: [&str; 3] = ["test.found_a", "test.found_b", "test.found_c"];
const LAND: &str = "test.mana_land_green";
/// The life total an edit gives player 2.
pub const EDITED_LIFE: i64 = 33;

// ---------------------------------------------------------------------------------------------
// Synthetic cards.

pub fn native(effect: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": format!("native.turn.{effect}"), "version": 1,
        "params": params})
}
pub fn extra_turn() -> Value {
    native("extra_turn", json!({}))
}
pub fn gain(n: i64) -> Value {
    json!({"op": "GAIN_LIFE", "player": {"ref": "CONTROLLER"}, "amount": {"LITERAL": n}})
}
pub fn may(body: &Value) -> Value {
    json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [body]})
}
fn discover() -> Value {
    json!({"op": "DISCOVER", "n": {"LITERAL": 1}})
}
fn search() -> Value {
    json!({"op": "SEARCH_LIBRARY", "player": {"ref": "CONTROLLER"},
        "selector": {"zones": ["LIBRARY"]}, "count": {"LITERAL": 1}, "toZone": "HAND"})
}
/// Free sorceries that gain 1, 2 and 4 life, so that the life total tells which resolved and how
/// often.
fn found(effect: impl Fn(i64) -> Value, extra: &[Value]) -> Vec<(CardDefinitionDSL, u32)> {
    FOUND
        .iter()
        .zip([1, 2, 4])
        .map(|(id, n)| (sorcery(id, Value::Null, effect(n), extra), 3))
        .collect()
}

/// What the resolving effect adds to the turn structure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    Turn,
    Phase,
    Step,
}
pub const ADDED: [Added; 3] = [Added::Turn, Added::Phase, Added::Step];

impl Added {
    /// From a precombat main phase, each addition still occurs and can be told apart.
    fn effect(self) -> Value {
        match self {
            Added::Turn => extra_turn(),
            Added::Phase => native(
                "extra_phase",
                json!({"after": "PrecombatMain", "phase": "PostcombatMain"}),
            ),
            Added::Step => native(
                "extra_step",
                json!({"after": "BeginningOfCombat", "step": "EndOfCombat"}),
            ),
        }
    }
    /// How often `run`, begun in the main phase of turn 1, shows the added part, not counting
    /// the part each turn has anyway.
    pub fn times(self, run: &Run) -> usize {
        let first = |what: &str| {
            let of = |m: &&Moment| m.turn == 1 && (m.phase == what || m.step == what);
            run.trace.iter().filter(of).count()
        };
        match self {
            Added::Turn => run.own_turns() - 1,
            Added::Phase => first("POSTCOMBAT_MAIN") - 1,
            Added::Step => first("END_OF_COMBAT") - 1,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Scenarios.

/// A deck and the question at which player 1's play stops.
pub struct Scenario {
    pub cards: Vec<(CardDefinitionDSL, u32)>,
    pub window: &'static str,
    pub seats: usize,
    seed: u64,
}

impl Scenario {
    /// The first shuffle in which player 1 holds the spell, has none in the library, and is
    /// asked the question; a cast from exile must first pass over a card that cannot be cast.
    fn new(cards: Vec<(CardDefinitionDSL, u32)>, window: &'static str, seats: usize) -> Self {
        let mut s = Scenario {
            cards,
            window,
            seats,
            seed: 0,
        };
        for seed in 1..400 {
            s.seed = seed;
            let mut t = Table::seeded(&s.cards, seats, 5, seed);
            let top = library(&t.view())[0].clone();
            if (window != SEARCH && FOUND.contains(&top.as_str()))
                || (window == SEARCH && castable(&t).is_empty())
                || t.count("hands", SPELL) == 0
                || t.count("libraries", SPELL) > 0
                || (s.needs_land() && t.count("hands", LAND) == 0)
            {
                continue;
            }
            s.cast(&mut t);
            if s.run_to(&mut t) {
                return s;
            }
        }
        panic!("no shuffle reaches {window}");
    }
    fn needs_land(&self) -> bool {
        self.window == CASCADE
    }
    fn cast(&self, t: &mut Table) {
        if self.needs_land() {
            t.begin(LAND, None);
            t.begin(LAND, Some("a0"));
        }
        t.begin(SPELL, None);
    }
    /// Passes until the window, or until the stack is empty (`false`).
    fn run_to(&self, t: &mut Table) -> bool {
        for _ in 0..40 {
            let q = t.request();
            if q.reason.cr == self.window && q.choice_type == ChoiceType::PriorityAction {
                return true;
            }
            if t.stack_len() == 0 {
                return false;
            }
            t.step();
        }
        false
    }
    /// The match at the window.
    pub fn stop(&self) -> Table {
        let mut t = Table::seeded(&self.cards, self.seats, 5, self.seed);
        self.cast(&mut t);
        assert!(self.run_to(&mut t), "{} is asked", self.window);
        let q = t.request();
        assert_eq!(q.chooser, P1);
        assert_eq!(q.choice_type, ChoiceType::PriorityAction);
        assert!(!offered(&t, t.session).is_empty(), "a card is offered");
        assert!(t.stack_len() > 0, "the effect is still resolving");
        t
    }
    /// The match at the "may" question after the window was answered.
    pub fn stop_later(&self, cast: bool) -> Table {
        self.stop_at(MAY, cast)
    }
    /// The match at the question `cr` after the window was answered.
    pub fn stop_at(&self, cr: &str, cast: bool) -> Table {
        let mut t = self.stop();
        let mut casts = usize::from(cast);
        for _ in 0..40 {
            let q = t.request();
            if q.reason.cr == cr {
                assert_eq!(casts, 0, "the card was cast");
                assert!(t.stack_len() > 0, "the effect is still resolving");
                return t;
            }
            let a = policy(&q, &mut casts);
            t.answer(a);
        }
        panic!("the later question is not asked");
    }
    /// The prior of a determinized fork: more than enough of each card.
    pub fn prior(&self) -> Vec<(&str, u32)> {
        self.cards
            .iter()
            .map(|(c, _)| (c.card_def_id.as_str(), 60))
            .collect()
    }
    pub fn definitions(&self) -> Vec<CardDefinitionDSL> {
        self.cards.iter().map(|c| c.0.clone()).collect()
    }
}

/// A sorcery that adds something, discovers, and then lets its controller gain 10 life.
pub fn discovering(added: Added, seats: usize) -> Scenario {
    let effect = json!([added.effect(), discover(), may(&gain(10))]);
    let mut cards = vec![(sorcery(SPELL, Value::Null, effect, &[]), 2)];
    cards.extend(found(|n| json!([gain(n)]), &[]));
    cards.push((card(COSTLY, "Sorcery", &[], "{5}", json!([])), 5));
    Scenario::new(cards, DISCOVER, seats)
}

/// A cascading sorcery. The turn is added by the sorcery itself, or by the card it finds,
/// which then asks its "may" question. The cards of the library can be cast "as you cascade".
pub fn cascading(found_adds: bool, seats: usize) -> Scenario {
    let keyword = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "CASCADE"});
    let own = if found_adds { gain(20) } else { extra_turn() };
    let spell = card(
        SPELL,
        "Sorcery",
        &[],
        "{G}",
        json!([{"kind": "SPELL", "abilityId": "run", "effect": [own]}, keyword]),
    );
    let as_you_cascade = json!({"kind": "STATIC", "abilityId": "cast.cascade", "effects": [
        {"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST", "from": ["EXILE"],
         "asYouCascade": true}]});
    let mut cards = vec![(spell, 2), (def(LAND_GREEN), 5)];
    cards.extend(found(
        |n| {
            if found_adds {
                json!([extra_turn(), gain(n), may(&gain(10))])
            } else {
                json!([gain(n)])
            }
        },
        &[as_you_cascade],
    ));
    Scenario::new(cards, CASCADE, seats)
}

/// A sorcery that adds something and searches; the cards of the library can be cast meanwhile.
pub fn searching(added: Added, seats: usize) -> Scenario {
    let effect = json!([added.effect(), search(), may(&gain(10))]);
    let permission = json!({"kind": "STATIC", "abilityId": "cast.search", "effects": [
        {"type": "RULE", "kind": "CAST_PERMISSION", "action": "CAST", "from": ["LIBRARY"],
         "duringSearch": true}]});
    let mut cards = vec![(sorcery(SPELL, Value::Null, effect, &[]), 2)];
    cards.extend(found(|n| json!([gain(n)]), &[permission]));
    cards.push((card(COSTLY, "Sorcery", &[], "{5}", json!([])), 5));
    Scenario::new(cards, SEARCH, seats)
}

// ---------------------------------------------------------------------------------------------
// Reading a match.

pub fn omniscient(t: &Table, s: MatchSessionId) -> Value {
    json!(t.engine.get_omniscient_state(s).unwrap())
}
pub fn question(t: &Table, s: MatchSessionId) -> PendingChoiceRequest {
    pending(&t.engine, s).expect("a question")
}
/// The object of the view with this id.
pub fn object(view: &Value, id: ObjectId) -> Option<&Value> {
    fn walk<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
        match v {
            Value::Object(m) if m.get("objectId").is_some_and(|o| o == id) => Some(v),
            Value::Object(m) => m.values().find_map(|v| walk(v, id)),
            Value::Array(a) => a.iter().find_map(|v| walk(v, id)),
            _ => None,
        }
    }
    walk(&view["zones"], &format!("OBJ_{}", id.get()))
}
fn name(o: &Value) -> String {
    o["cardDefId"].as_str().unwrap_or_default().to_owned()
}
/// Player 1's library, from the top.
fn library(view: &Value) -> Vec<String> {
    let cards = view["zones"]["libraries"]["PLAYER_1"].as_array().unwrap();
    cards.iter().map(name).collect()
}
/// The cards in player 1's library that can be found.
fn castable(t: &Table) -> Vec<String> {
    let mut v = library(&t.view());
    v.retain(|c| FOUND.contains(&c.as_str()));
    v
}
/// The card a match stopped at a window has found (views do not show the unfinished
/// resolution, so the library is the one from before it), and the life it gains.
pub fn found_card(t: &Table) -> (String, i64) {
    let card = castable(t).swap_remove(0);
    let worth = [1, 2, 4][FOUND.iter().position(|c| *c == card).unwrap()];
    (card, worth)
}
/// The cards the pending question offers to cast, sorted. A card that moved in the unfinished
/// resolution is not in the view, so it has no name here.
pub fn offered(t: &Table, s: MatchSessionId) -> Vec<String> {
    let view = omniscient(t, s);
    let ChoicePayload::PriorityAction { actions, .. } = question(t, s).payload else {
        return vec![];
    };
    let mut v: Vec<_> = actions
        .iter()
        .filter_map(|a| match a {
            R::InitiateCast { object: id, .. } => {
                Some(object(&view, *id).map(name).unwrap_or_default())
            }
            _ => None,
        })
        .collect();
    v.sort();
    v
}
/// Who is asked what, why, and about which cards.
pub type Asked = (PlayerId, ChoiceType, String, Vec<String>);
pub fn asked(t: &Table, s: MatchSessionId) -> Asked {
    let q = question(t, s);
    (q.chooser, q.choice_type, q.reason.cr, offered(t, s))
}

// ---------------------------------------------------------------------------------------------
// Playing on.

/// A place in the turn structure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    pub turn: u64,
    pub active: String,
    pub phase: String,
    pub step: String,
}

/// Everything after a question, up to the start of the next turn of another player.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub trace: Vec<Moment>,
    pub life: Vec<i64>,
    /// The zones and players at the end.
    pub zones: Value,
    pub players: Value,
}

impl Run {
    /// The turns of player 1 before the next turn of another player, the current one included.
    pub fn own_turns(&self) -> usize {
        let mut own: Vec<_> = self
            .trace
            .iter()
            .take_while(|m| m.active == "PLAYER_1")
            .map(|m| m.turn)
            .collect();
        own.dedup();
        own.len()
    }
}

fn moment(t: &Table) -> Moment {
    let i = json!(t.engine.get_omniscient_state(t.session).unwrap().turn_info);
    let text = |k: &str| i[k].as_str().unwrap_or_default().to_owned();
    Moment {
        turn: i["turnNumber"].as_u64().unwrap(),
        active: text("activePlayerId"),
        phase: text("phase"),
        step: text("step"),
    }
}

/// Accepts every "may" offer, takes the first card of a search, casts from a window `casts` times and
/// otherwise passes.
pub fn policy(q: &PendingChoiceRequest, casts: &mut usize) -> R {
    if q.validate(&R::Yes).is_ok() {
        if q.reason.cr == CASCADE_HIT {
            let cast = *casts > 0;
            *casts = casts.saturating_sub(1);
            return if cast { R::Yes } else { R::No };
        }
        return R::Yes;
    }
    match &q.payload {
        ChoicePayload::PriorityAction { actions, .. }
            if *casts > 0 && [DISCOVER, CASCADE, SEARCH].contains(&q.reason.cr.as_str()) =>
        {
            let cast = |a: &&R| matches!(a, R::InitiateCast { .. });
            let action = actions.iter().find(cast).expect("a card is offered");
            *casts -= 1;
            action.clone()
        }
        ChoicePayload::SelectObjectsFromZone { candidates } if q.reason.cr == "CR 701.23a" => {
            R::SubmitObjectSelection {
                objects: candidates.iter().take(1).copied().collect(),
            }
        }
        _ => scripted_answer(q),
    }
}

/// What a match shows of its state: everything but the sandboxed flag, which an attempted
/// command sets even when it is refused.
pub fn state(t: &Table, s: MatchSessionId) -> (Value, PendingChoiceRequest) {
    let v = omniscient(t, s);
    let shown = ["zones", "players", "turnInfo", "stateHash"].map(|k| v[k].clone());
    (json!(shown), question(t, s))
}

/// Plays session `s` on; the table's own session is untouched.
pub fn play(t: &mut Table, s: MatchSessionId, cast: bool) -> Run {
    let own = std::mem::replace(&mut t.session, s);
    let mut casts = usize::from(cast);
    let mut trace: Vec<Moment> = vec![];
    for _ in 0..250 {
        let now = moment(t);
        let other = now.active != "PLAYER_1";
        if trace.last() != Some(&now) {
            trace.push(now);
        }
        if other {
            let view = t.view();
            t.session = own;
            let players = view["players"].as_array().unwrap();
            return Run {
                trace,
                life: players
                    .iter()
                    .map(|p| p["life"].as_i64().unwrap())
                    .collect(),
                zones: view["zones"].clone(),
                players: view["players"].clone(),
            };
        }
        let a = policy(&t.request(), &mut casts);
        t.answer(a);
    }
    panic!("the game does not go on: {trace:?}");
}

// ---------------------------------------------------------------------------------------------
// Copies and edits.

/// Sets player 2's life total.
pub fn edit(
    t: &mut Table,
    s: MatchSessionId,
    run_sba_and_triggers_after: bool,
) -> Result<(), ApiError> {
    let request = SandboxRequest {
        command: SandboxCommand::MutatePlayer {
            player: P2,
            mutations: vec![PlayerMutation::SetLife(EDITED_LIFE)],
        },
        run_sba_and_triggers_after,
    };
    t.engine.execute_sandbox_command(s, &request).map(|r| {
        assert_eq!(
            r.pending,
            pending(&t.engine, s),
            "the result names the question"
        );
    })
}

/// A way to get a match that should go on like the original.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Fork,
    Determinized(PlayerId, u64),
    Restored,
    Edited(bool),
    ForkEdited(bool),
    DeterminizedEdited(PlayerId, bool),
    EditedFork(bool),
}

pub const WAYS: [Way; 14] = [
    Way::Fork,
    Way::Determinized(P1, 1),
    Way::Determinized(P2, 1),
    Way::Restored,
    Way::Edited(true),
    Way::Edited(false),
    Way::ForkEdited(true),
    Way::ForkEdited(false),
    Way::DeterminizedEdited(P1, true),
    Way::DeterminizedEdited(P1, false),
    Way::DeterminizedEdited(P2, true),
    Way::DeterminizedEdited(P2, false),
    Way::EditedFork(true),
    Way::EditedFork(false),
];

impl Way {
    pub fn edits(self) -> bool {
        !matches!(self, Way::Fork | Way::Determinized(..) | Way::Restored)
    }
    /// The player whose hidden information was replaced.
    pub fn viewer(self) -> Option<PlayerId> {
        match self {
            Way::Determinized(p, _) | Way::DeterminizedEdited(p, _) => Some(p),
            _ => None,
        }
    }
    /// The resulting session. A copy leaves the original exactly as it was.
    pub fn apply(self, t: &mut Table, prior: &[(&str, u32)]) -> MatchSessionId {
        let parent = t.session;
        let before = bytes(&t.engine, parent);
        let must_edit = |t: &mut Table, s, sba| {
            edit(t, s, sba).unwrap_or_else(|e| panic!("{self:?}: {e}"));
        };
        let s = match self {
            Way::Fork => t.fork(None, prior),
            Way::Determinized(p, salt) => t.salted_fork(Some(p), prior, salt),
            Way::Restored => t.restored(),
            Way::Edited(sba) => {
                must_edit(t, parent, sba);
                return parent;
            }
            Way::ForkEdited(sba) => {
                let s = t.fork(None, prior);
                must_edit(t, s, sba);
                s
            }
            Way::DeterminizedEdited(p, sba) => {
                let s = t.fork(Some(p), prior);
                must_edit(t, s, sba);
                s
            }
            Way::EditedFork(sba) => {
                must_edit(t, parent, sba);
                return t.fork(None, prior);
            }
        };
        assert_ne!(s, parent);
        assert_eq!(
            bytes(&t.engine, parent),
            before,
            "{self:?} changes the match"
        );
        s
    }
}

/// `run` is what `reference` became by `way`: the same turn structure and results.
pub fn assert_same_run(run: &Run, reference: &Run, way: Way, what: &str) {
    assert_eq!(run.trace, reference.trace, "{what} {way:?}: turn structure");
    let mut life = reference.life.clone();
    if way.edits() {
        life[1] = EDITED_LIFE;
    }
    assert_eq!(run.life, life, "{what} {way:?}: life totals");
    if way.viewer().is_none() {
        assert_eq!(run.zones, reference.zones, "{what} {way:?}: zones");
    }
}

/// A new engine that holds the replayed match of `t`, which is verified against it.
pub fn replayed(t: &Table, cards: &[CardDefinitionDSL], up_to: Option<usize>) -> Table {
    let log = t.engine.export_replay_log(t.session).expect("the log");
    let mut engine = RulesEngine::new();
    let r = engine
        .load_replay_log(&log, cards, up_to)
        .expect("the log loads");
    assert!(r.drift.is_empty(), "{:?}", r.drift);
    let session = r.session.expect("a session");
    assert_eq!(
        r.state_hash,
        Some(engine.get_omniscient_state(session).unwrap().state_hash)
    );
    Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    }
}

/// The two matches show the same state and ask the same question.
pub fn assert_same_match(a: &Table, b: &Table, what: &str) {
    assert!(state(a, a.session) == state(b, b.session), "{what}");
}
