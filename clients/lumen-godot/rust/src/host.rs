// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trusted in-process match host (REQ-NET-001). It alone talks to the rules engine, answers for
//! the computer players, and hands out frames that hold only what the current viewer may see.
//! The logic is that of `clients/lumen/src/host/host.ts`, and `tools/parity.mjs` compares them.

use crate::bot::{Bot, Difficulty};
use fineprint_bindings::Engine;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Events worth a moment on stage. Anything else is folded into the next one.
const VISIBLE: [&str; 24] = [
    "ZoneChangedEvent",
    "TokenCreatedEvent",
    "SpellCastEvent",
    "StackResolvedEvent",
    "AttackDeclaredEvent",
    "BlockDeclaredEvent",
    "DamageDealtEvent",
    "LifeChangedEvent",
    "CountersChangedEvent",
    "TriggerPutOnStackEvent",
    "TriggerRemovedEvent",
    "TransformEvent",
    "ControlChangedEvent",
    "AttachmentChangedEvent",
    "CardsDrawnEvent",
    "PlayerLeftGameEvent",
    "CardRevealedEvent",
    "MergeEvent",
    "MeldEvent",
    "FaceDownRevealedEvent",
    "ShortcutAppliedEvent",
    "DieRolledEvent",
    "CoinFlippedEvent",
    "VoteCastEvent",
];
const LIMIT: u64 = 100_000;
/// Rounds of passes in a proposal. The engine drops those that the turn has no use for.
const ROUNDS: usize = 16;
const LONGEST_PROPOSAL: usize = 256;
const IDLE: &str = "No card database is being read.";
/// Time that one call of an import should take, so that it can stop soon.
const PIECE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one switch each in the settings
pub struct Preferences {
    pub auto_pass: bool,
    pub auto_tap: bool,
    /// Ask for the order of cards that go to a graveyard together.
    pub order_graveyard: bool,
    pub stop_own_spell: bool,
    pub stop_end_step: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto_pass: true,
            auto_tap: true,
            order_graveyard: false,
            stop_own_spell: false,
            stop_end_step: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Seat {
    pub human: bool,
    pub difficulty: Difficulty,
}

#[derive(Clone, Debug)]
pub struct MatchRequest {
    pub format: String,
    pub seed: u64,
    /// As the engine takes them, one per seat.
    pub decks: Vec<Value>,
    pub seats: Vec<Seat>,
    /// Seat that starts, from 0. Left to chance without it.
    pub first: Option<u64>,
    pub preferences: Preferences,
}

/// What a person or the page may ask for.
#[derive(Debug)]
pub enum Request {
    Load(Vec<u8>),
    /// Starts to read a database. `receipt` is that of its last import, or empty.
    Begin {
        database: Vec<u8>,
        receipt: String,
    },
    /// Puts a card update into the database, before the first work on it.
    Update(Vec<u8>),
    /// The database with its update, before the first work on it.
    Pending,
    /// Goes on reading for about this long.
    Work(Duration),
    /// What the engine doesn't know yet about these cards.
    Gaps(Vec<String>),
    /// What the cards print for subtypes that the engine knows by other names.
    Kinds(BTreeMap<String, Vec<String>>),
    /// Legality and status of every card.
    Catalog,
    Valid {
        format: String,
        decks: Vec<Value>,
    },
    InspectDeck {
        format: String,
        deck: Value,
    },
    Create(MatchRequest),
    Next,
    Answer(Value),
    Cancel,
    PassTurn,
    Reveal,
    Concede,
    Legal(Value),
    Preferences(Preferences),
    Replay,
}

#[derive(Debug)]
pub enum Reply {
    Nothing,
    Flag(bool),
    /// A step of an import, a deck check, the gaps of cards or a legality report
    Data(Value),
    Bytes(Vec<u8>),
    Frame(Box<Frame>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `pending` waits for an answer.
    Human,
    /// Ask for the next frame.
    Auto,
    /// Another person must confirm with `reveal` before anything of theirs is shown.
    Handoff,
    Over,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Human => "human",
            Mode::Auto => "auto",
            Mode::Handoff => "handoff",
            Mode::Over => "over",
        }
    }
}

/// One moment of the match as the current viewer may see it. It never holds another seat's
/// view, request or events, so nothing private reaches the scene (REQ-CORE-004).
#[derive(Clone, Debug)]
pub struct Frame {
    pub seq: u64,
    pub view: Value,
    pub events: Vec<Value>,
    pub stack: Value,
    pub mode: Mode,
    /// Seat that must act.
    pub chooser: Option<String>,
    pub pending: Value,
    pub advice: Value,
    pub over: Value,
    /// The spell a person is announcing, and whether it can still be taken back.
    pub casting: Option<String>,
    pub can_cancel: bool,
    pub decisions: u64,
    /// Cards that the pending choice lets the person look at, by object id. The view doesn't name
    /// them.
    pub revealed: Map<String, Value>,
    /// Those of `revealed` that lie beside the candidates but can't be chosen.
    pub beside: Vec<Value>,
    /// For a choice of modes: the place of each in the printed list, and the length of that list.
    pub mode_places: Vec<(usize, usize)>,
    /// A payment by hand that the engine would accept: `{ answer, sources }`.
    pub payment_preview: Option<Value>,
    /// Chosen modes of stack objects: the place of each in its list, and the length of the list.
    pub modes: Map<String, Value>,
    /// The person may propose with `PassTurn` that everyone passes until the end of their turn.
    pub can_pass_turn: bool,
    /// The last request was a cancel, but the spell could not be taken back.
    pub not_cancelled: bool,
}

/// Every mode list in a part of a card definition, as the ids of its modes.
fn mode_lists<'a>(value: &'a Value, into: &mut Vec<Vec<&'a str>>) {
    match value {
        Value::Array(all) => all.iter().for_each(|v| mode_lists(v, into)),
        Value::Object(o) => {
            if let Some(Value::Array(modes)) = o.get("modes") {
                let ids: Option<Vec<&str>> = modes.iter().map(|m| m["id"].as_str()).collect();
                into.extend(ids.filter(|ids| !ids.is_empty()));
            }
            o.values().for_each(|v| mode_lists(v, into));
        }
        _ => {}
    }
}

/// The first part of a definition with this id.
fn part_of<'a>(value: &'a Value, id: &str) -> Option<&'a Value> {
    match value {
        Value::Array(all) => all.iter().find_map(|v| part_of(v, id)),
        Value::Object(o)
            if ["id", "abilityId"]
                .iter()
                .any(|key| o.get(*key).and_then(Value::as_str) == Some(id)) =>
        {
            Some(value)
        }
        Value::Object(o) => o.values().find_map(|v| part_of(v, id)),
        _ => None,
    }
}

/// Where the chosen modes stand in their list. Mode ids are opaque, and only unique within one list.
pub(crate) fn mode_places(
    definition: &Value,
    ability: Option<&str>,
    chosen: &[&str],
) -> Vec<(usize, usize)> {
    let part = ability.and_then(|id| part_of(definition, id));
    let mut lists = Vec::new();
    mode_lists(part.unwrap_or(definition), &mut lists);
    lists.retain(|ids| chosen.iter().all(|id| ids.contains(id)));
    let [ids] = lists.as_slice() else {
        return Vec::new();
    };
    let place = |id: &&str| ids.iter().position(|x| x == id).map(|at| (at, ids.len()));
    chosen.iter().filter_map(place).collect()
}

/// Everything an effect does is to add mana. Damage or a gift to the spell is more than that.
fn only_mana(effect: &Value) -> bool {
    let steps = list(effect);
    !steps.is_empty()
        && steps.iter().all(|step| match step["op"].as_str() {
            Some("NATIVE_EFFECT") => {
                step["id"] == "native.mana.add" && step["params"]["spellBenefit"].is_null()
            }
            Some("CHOOSE_MODE") => {
                let modes = list(&step["modes"]);
                !modes.is_empty() && modes.iter().all(|m| only_mana(&m["effect"]))
            }
            _ => false,
        })
}

/// An ability that costs nothing but the tap, by the id that the engine offers it under.
pub(crate) fn free_tap(definition: &Value, offered: &str) -> bool {
    if offered.starts_with("intrinsic:") {
        return true;
    }
    // One ability with several results is offered once for each: "a1.mana.r".
    let base = offered.split(".mana.").next().unwrap_or(offered);
    let found = part_of(definition, offered).or_else(|| part_of(definition, base));
    found.is_some_and(|a| {
        list(&a["cost"]).len() == 1
            && a["cost"][0]["cost"] == "TAP_SOURCE"
            && only_mana(&a["effect"])
    })
}

/// A choice of triggers with only one outcome: the same ability of copies of one card, about
/// nothing else. A label reads "object 5 ability a1".
pub(crate) fn same_triggers(labels: &[Value], battlefield: &[Value]) -> bool {
    let read = |label: &Value| {
        let words: Vec<&str> = label.as_str()?.split(' ').collect();
        let ["object", number, "ability", ability] = words[..] else {
            return None;
        };
        let id = format!("OBJ_{number}");
        let card = battlefield
            .iter()
            .find(|c| c["objectId"] == id && c["status"]["faceDown"] != true)?;
        Some((card["cardDefId"].as_str()?.to_owned(), ability.to_owned()))
    };
    let mut all = labels.iter().map(read);
    let Some(Some(first)) = all.next() else {
        return false;
    };
    all.all(|other| other.as_ref() == Some(&first))
}

/// Parts of one sentence about how a card enters. They don't meddle with each other, so their order
/// decides nothing.
fn same_entry(event: &Value, labels: &[Value]) -> bool {
    // "141:f0a0.entry.1" is a part of "141:f0a0".
    let sentence = |label: &Value| {
        let whole = label.as_str()?.split('.').next()?.to_owned();
        let (object, ability) = whole.split_once(':')?;
        let numbers = ability.strip_prefix('f')?.split_once('a')?;
        [object, numbers.0, numbers.1]
            .iter()
            .all(|n| n.parse::<u64>().is_ok())
            .then_some(whole)
    };
    let mut all = labels.iter().map(sentence);
    let Some(Some(first)) = all.next() else {
        return false;
    };
    event == "ZONE_CHANGE" && all.all(|other| other.as_ref() == Some(&first))
}

/// The answer to a question that offers a single one.
fn single(q: &Value) -> Option<Value> {
    let payload = &q["payload"];
    let one = |key: &str| list(&payload[key]).len() == 1 && q["min"] == 1;
    let none = |key: &str| list(&payload[key]).is_empty();
    match q["choiceType"].as_str()? {
        // A card was asked for, and there is none.
        "CHOOSE_OPTIONAL_TRIGGER" => (q["max"] == 0).then(|| json!("no")),
        "CHOOSE_MODES" => {
            let costs = payload["modeCosts"][0].as_str().unwrap_or_default();
            (one("labels") && q["max"] == 1 && costs.is_empty())
                .then(|| json!({ "selectModes": { "modes": [0] } }))
        }
        "CHOOSE_PLAYER" => {
            one("players").then(|| json!({ "submitPlayer": { "player": payload["players"][0] } }))
        }
        "CHOOSE_REPLACEMENT_EFFECT" => same_entry(&payload["event"], list(&payload["effects"]))
            .then(|| json!({ "selectReplacement": { "index": 0 } })),
        // The way to cast the spell was picked with the action, and nothing else is open.
        "CHOOSE_COSTS_AND_X" => {
            let own = &q["defaultOnTimeout"];
            (list(&payload["alternativeCosts"]).len() == 1
                && none("additionalCosts")
                && payload["xRange"].is_null()
                && none("symbolSlots")
                && none("harmonizeCandidates")
                && own["configureCosts"]["alternative"].is_u64())
            .then(|| own.clone())
        }
        _ => None,
    }
}

/// Only in the person's own turn with an empty stack, so that nobody gives up a turn or an answer
/// by it.
fn can_pass_turn(q: &Value, view: &Value) -> bool {
    q["choiceType"] == "PRIORITY_ACTION"
        && q["payload"]["canPass"] == true
        && q["payload"]["canProposeShortcut"] == true
        && q["chooser"].as_u64().map(seat_id).as_deref()
            == view["turnInfo"]["activePlayerId"].as_str()
        && list(&view["zones"]["stack"]).is_empty()
}

/// Cards that lie where the candidates do but can't be chosen, such as the rest of a hand the
/// person looks at.
pub(crate) fn beside(q: &Value, shown: &Value) -> Vec<Value> {
    if q["choiceType"] != "SELECT_OBJECTS_FROM_ZONE" {
        return Vec::new();
    }
    let candidates = list(&q["payload"]["candidates"]).iter();
    let asked: Vec<String> = candidates.map(|n| format!("OBJ_{n}")).collect();
    let is_asked = |s: &Value| asked.iter().any(|id| s["card"]["objectId"] == *id);
    let place = |s: &Value| (s["zone"].clone(), s["card"]["ownerId"].clone());
    let places: Vec<_> = list(shown)
        .iter()
        .filter(|s| is_asked(s))
        .map(place)
        .collect();
    list(shown)
        .iter()
        .filter(|s| !is_asked(s) && places.contains(&place(s)))
        .map(|s| s["card"]["objectId"].clone())
        .collect()
}

impl Frame {
    /// Same names and shapes as `Frame` in `clients/lumen/src/host/protocol.ts`.
    pub fn into_value(self) -> Value {
        let mut out = json!({
            "seq": self.seq,
            "view": self.view,
            "events": self.events,
            "stack": self.stack,
            "mode": self.mode.name(),
            "chooser": self.chooser,
            "pending": self.pending,
            "advice": self.advice,
            "over": self.over,
            "casting": self.casting,
            "canCancel": self.can_cancel,
            "decisions": self.decisions,
        });
        // These are left out when there is nothing to say.
        if !self.revealed.is_empty() {
            out["revealed"] = self.revealed.into();
        }
        if !self.beside.is_empty() {
            out["beside"] = self.beside.into();
        }
        if !self.mode_places.is_empty() {
            out["modePlaces"] = json!(self.mode_places);
        }
        if let Some(preview) = self.payment_preview {
            out["paymentPreview"] = preview;
        }
        if !self.modes.is_empty() {
            out["modes"] = self.modes.into();
        }
        if self.can_pass_turn {
            out["canPassTurn"] = json!(true);
        }
        if self.not_cancelled {
            out["notCancelled"] = json!(true);
        }
        out
    }
}

pub(crate) struct Casting {
    object: String,
    chooser: u64,
    pub(crate) before: Footing,
}

/// What an announced spell changes. A real take-back restores it.
#[derive(Clone)]
pub(crate) struct Footing {
    stack: usize,
    pub(crate) hand: usize,
    pool: Value,
}

impl Footing {
    /// From the view of the player `me`.
    fn of(view: &Value, me: &str) -> Self {
        Self {
            stack: list(&view["zones"]["stack"]).len(),
            hand: list(&view["zones"]["hands"][me]).len(),
            pool: pool(view, me).clone(),
        }
    }
}

/// A new engine that is being filled, while the current one stays in use.
struct Import {
    engine: Engine,
    step: Value,
    /// Cards of the next call.
    budget: u64,
}

pub struct MatchHost {
    pub(crate) engine: Option<Engine>,
    pub(crate) session: u64,
    players: Vec<u64>,
    bots: BTreeMap<u64, Bot>,
    humans: BTreeSet<u64>,
    viewer: Option<u64>,
    prefs: Preferences,
    seed: u64,
    seq: u64,
    decisions: u64,
    over: Value,
    pub(crate) pending: Value,
    pub(crate) casting: Option<Casting>,
    /// Several people share this device, for the whole match.
    shared: bool,
    events: Vec<Value>,
    /// The same moments as a spectator sees them.
    public: Vec<Value>,
    /// Longest time that one `next` keeps looking for something to show.
    pub(crate) budget: Duration,
    import: Option<Import>,
    /// Set when nobody waits for an answer any more.
    stop: Arc<AtomicBool>,
}

pub(crate) fn seat_id(player: u64) -> String {
    format!("PLAYER_{player}")
}
pub(crate) fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
/// Mana of a player in a view.
fn pool<'a>(view: &'a Value, seat: &str) -> &'a Value {
    list(&view["players"])
        .iter()
        .find(|p| p["playerId"] == seat)
        .map_or(&Value::Null, |p| &p["manaPool"])
}
/// Every object id that a part of a view names.
fn named<'a>(value: &'a Value, out: &mut BTreeSet<&'a str>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| named(v, out)),
        Value::Object(map) => {
            out.extend(map.get("objectId").and_then(Value::as_str));
            map.values().for_each(|v| named(v, out));
        }
        _ => {}
    }
}
/// The mana of a locked cost as `previewAutoTap` takes it. `None` without mana or with a symbol
/// that has no fixed amount.
pub(crate) fn mana(cost: &str) -> Option<Value> {
    let mut out = BTreeMap::<&str, u64>::new();
    let mut rest = cost;
    while let Some((_, after)) = rest.split_once('{') {
        let (symbol, after) = after.split_once('}')?;
        rest = after;
        let (key, amount) = match symbol {
            "W" => ("white", 1),
            "U" => ("blue", 1),
            "B" => ("black", 1),
            "R" => ("red", 1),
            "G" => ("green", 1),
            "C" => ("colorless", 1),
            "S" => ("snow", 1),
            n if n.bytes().all(|b| b.is_ascii_digit()) => ("generic", n.parse().ok()?),
            _ => return None,
        };
        let sum = out.entry(key).or_default();
        *sum = sum.checked_add(amount)?;
    }
    out.retain(|_, n| *n > 0);
    (!out.is_empty()).then(|| json!(out))
}
/// What a client may know of a step of an import.
fn progress(now: &Value) -> Value {
    json!({ "step": now["step"], "done": now["done"], "total": now["total"], "steps": now["steps"] })
}
/// How many cards the next call takes, when the last ones took so long.
pub(crate) fn pace(budget: u64, spent: Duration) -> u64 {
    let fits = u128::from(budget) * PIECE.as_micros() / spent.as_micros().max(1);
    u64::try_from(fits)
        .unwrap_or(u64::MAX)
        .clamp(1, budget.saturating_mul(4))
}
fn chooser(q: &Value) -> Result<u64, String> {
    q["chooser"]
        .as_u64()
        .ok_or_else(|| "The engine asked nobody.".to_owned())
}
/// JavaScript prints integers past 2^53 of an error as strings.
fn describe(value: &Value) -> Value {
    match value {
        Value::Number(n)
            if n.as_i64()
                .is_none_or(|n| n.unsigned_abs() > 9_007_199_254_740_991) =>
        {
            json!(n.to_string())
        }
        Value::Array(items) => items.iter().map(describe).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| (k.clone(), describe(v)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        _ => value.clone(),
    }
}

impl MatchHost {
    pub fn new(stop: Arc<AtomicBool>) -> Self {
        Self {
            engine: None,
            session: 0,
            players: Vec::new(),
            bots: BTreeMap::new(),
            humans: BTreeSet::new(),
            viewer: None,
            prefs: Preferences::default(),
            seed: 0,
            seq: 0,
            decisions: 0,
            over: Value::Null,
            pending: Value::Null,
            casting: None,
            shared: false,
            events: Vec::new(),
            public: Vec::new(),
            budget: Duration::from_millis(400),
            import: None,
            stop,
        }
    }

    pub fn run(&mut self, request: Request) -> Result<Reply, String> {
        let frame = |f: Frame| Reply::Frame(Box::new(f));
        match request {
            Request::Load(bytes) => self.load(&bytes).map(Reply::Data),
            Request::Begin { database, receipt } => {
                self.begin(&database, &receipt).map(Reply::Data)
            }
            Request::Update(update) => self.update(&update).map(Reply::Data),
            Request::Pending => self.pending().map(Reply::Bytes),
            Request::Work(time) => self.work(time).map(Reply::Data),
            Request::Gaps(ids) => self
                .gaps(ids.iter().map(String::as_str))
                .map(|gaps| Reply::Data(gaps.into())),
            Request::Kinds(printed) => Ok(Reply::Data(self.kinds(&printed).into())),
            Request::Catalog => self.call("getCardCatalog", json!([])).map(Reply::Data),
            Request::Valid { format, decks } => self.valid(&format, &decks).map(Reply::Flag),
            Request::InspectDeck { format, deck } => {
                self.inspect_deck(&format, &deck).map(Reply::Data)
            }
            Request::Create(request) => self.create(request).map(frame),
            Request::Next => self.next().map(frame),
            Request::Answer(response) => self.answer(response).map(frame),
            Request::Cancel => self.cancel().map(frame),
            Request::PassTurn => self.pass_turn().map(frame),
            Request::Reveal => self.reveal().map(frame),
            Request::Concede => self.concede().map(frame),
            Request::Legal(response) => self.legal(response).map(Reply::Data),
            Request::Preferences(prefs) => {
                self.prefs = prefs;
                Ok(Reply::Nothing)
            }
            Request::Replay => self.replay().map(Reply::Bytes),
        }
    }

    /// A whole import at once.
    pub fn load(&mut self, database: &[u8]) -> Result<Value, String> {
        self.fill(database, "")
    }

    pub fn fill(&mut self, database: &[u8], receipt: &str) -> Result<Value, String> {
        self.begin(database, receipt)?;
        self.work(Duration::MAX)
    }

    /// Starts to read a database into a new engine. Answers the first `{ step, done, total, steps }`.
    pub fn begin(&mut self, database: &[u8], receipt: &str) -> Result<Value, String> {
        self.import = None;
        let mut engine = Engine::new();
        engine.bytes("beginCardDatabase", database)?;
        let mut options = json!({ "omitAccepted": true });
        if !receipt.is_empty() {
            options["receipt"] = receipt.into();
        }
        let now = engine.call("configureCardDatabase", json!([options]))?;
        self.import = Some(Import {
            engine,
            step: now["step"].clone(),
            budget: 1,
        });
        Ok(progress(&now))
    }

    /// Puts a card update into a database that [`begin`](Self::begin) has just taken. The answer also
    /// has `update: { replaced, added, current, kept }`, which count cards.
    pub fn update(&mut self, update: &[u8]) -> Result<Value, String> {
        let import = self.import.as_mut().ok_or(IDLE)?;
        let now = import.engine.bytes("updateCardDatabase", update)?;
        import.step = now["step"].clone();
        let mut out = progress(&now);
        out["update"] = now["update"].clone();
        Ok(out)
    }

    /// The updated database, which the client keeps in place of the old one.
    pub fn pending(&mut self) -> Result<Vec<u8>, String> {
        let import = self.import.as_ref().ok_or(IDLE)?;
        import.engine.export("cardDatabase", 0)
    }

    /// Goes on reading until the time is up. The last answer also has `formats: [{ id, min, max }]`,
    /// `receipt` and `aside`, the number of cards that need an update before this engine can use
    /// them. Only then the new cards are in use.
    pub fn work(&mut self, time: Duration) -> Result<Value, String> {
        let mut import = self.import.take().ok_or(IDLE)?;
        let start = Instant::now();
        loop {
            let before = Instant::now();
            let budget = json!([import.budget]);
            let now = import.engine.call("continueCardDatabase", budget)?;
            if now["step"] == "DONE" {
                return self.adopt(import.engine, &now);
            }
            // The cards of another step take another time.
            import.budget = if import.step == now["step"] {
                pace(import.budget, before.elapsed())
            } else {
                1
            };
            import.step = now["step"].clone();
            if self.stop.load(Ordering::Relaxed) || start.elapsed() >= time {
                self.import = Some(import);
                return Ok(progress(&now));
            }
        }
    }

    fn adopt(&mut self, mut engine: Engine, done: &Value) -> Result<Value, String> {
        if let Some(first) = list(&done["report"]["rejected"]).first() {
            let text = |key: &str| first[key].as_str().unwrap_or_default();
            return Err(format!("{}: {}", text("cardDefId"), text("reason")));
        }
        let formats: Vec<_> = list(&engine.call("getFormats", json!([]))?)
            .iter()
            .map(|f| {
                json!({
                    "id": f["formatId"],
                    "min": f["players"]["min"],
                    "max": f["players"]["max"],
                    "size": f["deck"]["minMain"],
                })
            })
            .collect();
        // Sessions belong to the engine that made them.
        *self = Self {
            engine: Some(engine),
            prefs: self.prefs,
            budget: self.budget,
            ..Self::new(self.stop.clone())
        };
        let mut out = progress(done);
        out["formats"] = formats.into();
        out["receipt"] = done["receipt"].clone();
        out["aside"] = list(&done["setAside"]).len().into();
        Ok(out)
    }

    /// Would the engine accept these decks, one per seat?
    pub fn valid(&mut self, format: &str, decks: &[Value]) -> Result<bool, String> {
        let Some(preset) = self.preset(format)? else {
            return Ok(false);
        };
        for deck in decks {
            match self.call("validateDeck", json!([deck, preset])) {
                Ok(result) if result["valid"] == true => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Everything the engine has to say about one deck, and what it doesn't know yet about the
    /// cards: `{ valid, errors, warnings, gaps }`.
    pub fn inspect_deck(&mut self, format: &str, deck: &Value) -> Result<Value, String> {
        let preset = self
            .preset(format)?
            .ok_or_else(|| format!("Unknown format {format}"))?;
        let result = self.call("validateDeck", json!([deck, preset]))?;
        let listed = ["main", "sideboard"]
            .into_iter()
            .flat_map(|part| list(&deck[part]))
            .map(|entry| &entry["cardDefId"]);
        let issues = ["errors", "warnings"]
            .into_iter()
            .flat_map(|part| list(&result[part]))
            .map(|issue| &issue["cardDefId"]);
        let ids = listed.chain(list(&deck["commandZone"])).chain(issues);
        let gaps = self.gaps(ids.filter_map(Value::as_str))?;
        Ok(json!({
            "valid": result["valid"] == true,
            "errors": result["errors"],
            "warnings": result["warnings"],
            "gaps": gaps,
        }))
    }

    /// `{ status, knownGaps, residue, faults }` of those cards that the engine doesn't fully know,
    /// by definition id.
    pub fn gaps<'a>(
        &mut self,
        ids: impl Iterator<Item = &'a str>,
    ) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        for id in ids.collect::<BTreeSet<_>>() {
            let rows = self.call("getCardSupportReport", json!([{ "cardDefId": id }]))?;
            for row in list(&rows) {
                if matches!(row["status"].as_str(), Some("UNSUPPORTED" | "PARTIAL")) {
                    let gap = json!({
                        "status": row["status"],
                        "knownGaps": row["knownGaps"],
                        "residue": row["residue"],
                        "faults": row["faults"],
                    });
                    out.insert(id.to_owned(), gap);
                }
            }
        }
        Ok(out)
    }

    /// The printed words of subtypes, by the engine's name. Takes the printed subtypes of some cards
    /// by card id.
    pub fn kinds(&mut self, printed: &BTreeMap<String, Vec<String>>) -> Map<String, Value> {
        let mut out = Map::new();
        for (id, words) in printed {
            // A card that only the deck file has teaches nothing.
            let Ok(card) = self.call("getCardDefinition", json!([id])) else {
                continue;
            };
            let known = list(&card["faces"][0]["subtypes"]);
            let mut ours = known
                .iter()
                .filter_map(Value::as_str)
                .filter(|k| !words.iter().any(|w| w == k));
            let mut theirs = words.iter().filter(|w| !known.iter().any(|k| k == *w));
            // Two of them could be meant either way.
            if let (Some(ours), None, Some(theirs), None) =
                (ours.next(), ours.next(), theirs.next(), theirs.next())
            {
                out.entry(ours).or_insert_with(|| json!(theirs));
            }
        }
        out
    }

    pub fn create(&mut self, request: MatchRequest) -> Result<Frame, String> {
        let format = self
            .preset(&request.format)?
            .ok_or_else(|| format!("Unknown format {}", request.format))?;
        for (i, deck) in request.decks.iter().enumerate() {
            let result = self.call("validateDeck", json!([deck, format]))?;
            if result["valid"] != true {
                return Err(format!(
                    "The deck of player {} is not legal here: {}",
                    i + 1,
                    describe(&result["errors"][0])
                ));
            }
        }
        if request.seats.len() != request.decks.len() {
            return Err("Every deck needs a seat.".into());
        }
        let first = request.first.map(|seat| seat + 1);
        let config = json!({ "format": format, "decks": request.decks, "startingPlayer": first });
        self.session = self
            .call("createMatch", json!([config, request.seed]))?
            .as_u64()
            .ok_or("The engine made no match.")?;
        self.players = list(&self.call("getPlayers", json!([self.session]))?)
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        self.seed = request.seed;
        self.prefs = request.preferences;
        self.bots.clear();
        self.humans.clear();
        for ((i, &player), seat) in (0_u32..).zip(&self.players).zip(&request.seats) {
            if seat.human {
                self.humans.insert(player);
            } else {
                // The lowest 32 bits of the seed, as in the web version.
                let seed = (request.seed as u32).wrapping_add(i.wrapping_mul(977));
                self.bots
                    .insert(player, Bot::new(player, seat.difficulty, seed));
            }
        }
        self.shared = self.humans.len() > 1;
        self.viewer = match self.humans.first() {
            Some(&only) if self.humans.len() == 1 => Some(only),
            _ => None,
        };
        self.over = Value::Null;
        self.casting = None;
        self.events.clear();
        self.public.clear();
        self.seq = 0;
        self.decisions = 0;
        self.pending = self.call("getPendingChoice", json!([self.session]))?;
        self.frame()
    }

    pub(crate) fn call(&mut self, method: &str, args: Value) -> Result<Value, String> {
        self.engine
            .as_mut()
            .ok_or("No card database is loaded.")?
            .call(method, args)
    }
    /// Local decks come without an external ban list.
    fn preset(&mut self, format: &str) -> Result<Option<Value>, String> {
        let formats = self.call("getFormats", json!([]))?;
        let mut found = list(&formats)
            .iter()
            .find(|f| f["formatId"] == format)
            .cloned();
        if let Some(preset) = &mut found {
            preset["banlistRef"] = Value::Null;
        }
        Ok(found)
    }
    fn playing(&self) -> Result<(), String> {
        if self.players.is_empty() {
            return Err("No match is running.".into());
        }
        Ok(())
    }
    fn audience(&self) -> Value {
        self.viewer.map_or(json!("SPECTATOR"), |p| json!(p))
    }
    /// The person who must act now.
    fn person(&self) -> Option<u64> {
        self.pending["chooser"]
            .as_u64()
            .filter(|p| self.humans.contains(p))
    }
    /// The request that the current viewer has to answer.
    fn mine(&self) -> Option<Value> {
        let person = self.person()?;
        (self.viewer == Some(person)).then(|| self.pending.clone())
    }
    fn advice(&mut self, q: &Value) -> Result<Value, String> {
        self.call(
            "choiceAdvice",
            json!([self.session, q["chooser"], q["requestId"]]),
        )
    }

    fn view(&mut self, seat: u64) -> Result<Value, String> {
        self.call("getPlayerView", json!([self.session, seat]))
    }
    fn explain(&mut self, q: &Value, response: &Value) -> Result<Value, String> {
        let action = json!({ "requestId": q["requestId"], "response": response });
        self.call(
            "explainLegality",
            json!([self.session, q["chooser"], action]),
        )
    }

    fn submit(&mut self, q: &Value, response: &Value) -> Result<(), String> {
        self.decisions += 1;
        if self.decisions > LIMIT {
            return Err(format!(
                "The match passed the safety limit of {LIMIT} decisions."
            ));
        }
        let action = json!({ "requestId": q["requestId"], "response": response });
        let step = self.call("submitAction", json!([self.session, q["chooser"], action]))?;
        self.accept(step)
    }
    fn accept(&mut self, mut step: Value) -> Result<(), String> {
        let seen = |audience: Value, host: &mut Self| -> Result<Vec<Value>, String> {
            let mut events = host.call("getDomainEvents", json!([host.session, audience]))?;
            let mut events = events
                .as_array_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            // Only debug builds of the engine explain themselves. Frames don't depend on the build.
            events.retain(|e| e["type"] != "RulesTraceEvent");
            Ok(events)
        };
        let events = seen(self.audience(), self)?;
        self.events.extend(events);
        if self.shared {
            let events = seen(json!("SPECTATOR"), self)?;
            self.public.extend(events);
        }
        self.pending = step["pending"].take();
        self.over = step["gameOver"].take();
        if let Some(casting) = &self.casting
            && (!self.over.is_null()
                || self.pending.is_null()
                || self.pending["choiceType"] == "PRIORITY_ACTION"
                || self.pending["chooser"] != casting.chooser)
        {
            self.casting = None;
        }
        Ok(())
    }

    /// One automatic decision. Returns false when a person must act.
    fn auto(&mut self) -> Result<bool, String> {
        if self.pending.is_null() || !self.over.is_null() {
            return Ok(false);
        }
        let q = self.pending.clone();
        let seat = chooser(&q)?;
        if let (Some(bot), Some(engine)) = (self.bots.get_mut(&seat), self.engine.as_mut()) {
            for answer in bot.answers(engine, self.session, &q)? {
                // The engine is the judge. A refusal falls through to a plainer answer.
                if self.submit(&q, &answer).is_ok() {
                    return Ok(true);
                }
            }
            let step = self.call("demoBotStep", json!([self.session, !self.seed]))?;
            self.decisions += 1;
            self.accept(step)?;
            return Ok(true);
        }
        let Some(answer) = self.obvious(&q)? else {
            return Ok(false);
        };
        self.submit(&q, &answer)?;
        Ok(true)
    }

    /// Decisions that hold no choice, and passes the player asked to skip.
    pub(crate) fn obvious(&mut self, q: &Value) -> Result<Option<Value>, String> {
        let payload = &q["payload"];
        let idle = |key: &str| list(&payload[key]).iter().all(|e| list(&e[1]).is_empty());
        let kind = q["choiceType"].as_str().unwrap_or_default();
        if kind == "DECLARE_ATTACKERS" && idle("attackers") {
            return Ok(Some(json!({ "submitAttackers": { "attacks": [] } })));
        }
        if kind == "DECLARE_BLOCKERS" && idle("blockers") {
            return Ok(Some(json!({ "submitBlockers": { "blocks": [] } })));
        }
        if kind == "ORDER_CARDS"
            && !self.prefs.order_graveyard
            && payload["destinations"] == json!(["Graveyard"])
        {
            return Ok(Some(q["defaultOnTimeout"].clone()));
        }
        // Nothing fits, and nothing has to.
        let nothing = |slot: &Value| {
            list(&slot["legal"]).is_empty() && list(&slot["current"]).is_empty() && slot["min"] == 0
        };
        if kind == "CHOOSE_TARGETS" && list(&payload["slots"]).iter().all(nothing) {
            let targets = vec![json!([]); list(&payload["slots"]).len()];
            return Ok(Some(json!({ "selectTargets": { "targets": targets } })));
        }
        if kind == "SELECT_OBJECTS_FROM_ZONE"
            && list(&payload["candidates"]).is_empty()
            && q["min"] == 0
        {
            return Ok(Some(json!({ "submitObjectSelection": { "objects": [] } })));
        }
        if kind == "ORDER_SIMULTANEOUS_TRIGGERS" {
            let view = self.view(chooser(q)?)?;
            let labels = list(&payload["triggers"]);
            let order: Vec<usize> = (0..labels.len()).collect();
            return Ok(same_triggers(labels, list(&view["zones"]["battlefield"]))
                .then(|| json!({ "orderTriggers": { "order": order } })));
        }
        // All that there is has to be a target. A spell shows it, since it can still be taken back.
        if let ("CHOOSE_TARGETS", None, [slot]) = (kind, &self.casting, list(&payload["slots"])) {
            let count = list(&slot["legal"]).len();
            if count > 0
                && payload["mayKeepIllegal"] != true
                && slot["min"] == count
                && slot["max"] == count
            {
                let targets = json!([slot["legal"]]);
                return Ok(Some(json!({ "selectTargets": { "targets": targets } })));
            }
        }
        if let Some(only) = single(q) {
            return Ok(Some(only));
        }
        if kind != "PRIORITY_ACTION" || !self.prefs.auto_pass || payload["canPass"] != true {
            return Ok(None);
        }
        let pass = Ok(Some(json!("passPriority")));
        let seat = chooser(q)?;
        let (me, view) = (seat_id(seat), self.view(seat)?);
        // Passing would lose the mana.
        if list(pool(&view, &me))
            .iter()
            .any(|m| m["amount"].as_u64().is_some_and(|n| n > 0))
        {
            return Ok(None);
        }
        let own = |top: &Value| top["controllerId"] == me;
        if self.prefs.stop_own_spell && list(&view["zones"]["stack"]).first().is_some_and(own)
            || self.prefs.stop_end_step && view["turnInfo"]["step"] == "END"
        {
            return Ok(None);
        }
        let advice = self.advice(q)?;
        if matches!(advice["passWindow"].as_str(), Some("empty" | "mana")) {
            return pass;
        }
        // Let my own spell resolve. Anything of an opponent is worth a pause.
        if let Some(top) = list(&view["zones"]["stack"]).first() {
            return if top["controllerId"] == me {
                pass
            } else {
                Ok(None)
            };
        }
        let turn = &view["turnInfo"];
        let (step, phase) = (turn["step"].as_str(), turn["phase"].as_str());
        let combat = list(&view["zones"]["battlefield"])
            .iter()
            .any(|c| c["combatState"]["attacking"].is_string());
        let pause = if turn["activePlayerId"] == me {
            matches!(phase, Some("PRECOMBAT_MAIN" | "POSTCOMBAT_MAIN"))
                || (step == Some("DECLARE_BLOCKERS") && combat)
        } else {
            (step == Some("DECLARE_ATTACKERS") && combat) || step == Some("END")
        };
        if pause { Ok(None) } else { pass }
    }

    pub fn next(&mut self) -> Result<Frame, String> {
        self.playing()?;
        let start = Instant::now();
        for _ in 0..64 {
            if self.stop.load(Ordering::Relaxed) || !self.auto()? {
                break;
            }
            let visible = |e: &Value| e["type"].as_str().is_some_and(|t| VISIBLE.contains(&t));
            if self.events.iter().any(visible) || start.elapsed() > self.budget {
                break;
            }
        }
        self.frame()
    }

    pub fn answer(&mut self, response: Value) -> Result<Frame, String> {
        let q = self.mine().ok_or("No decision is waiting for you.")?;
        let seat = chooser(&q)?;
        let casting = match response.get("initiateCast") {
            Some(cast) => Some(Casting {
                object: format!("OBJ_{}", cast["object"]),
                chooser: seat,
                before: Footing::of(&self.view(seat)?, &seat_id(seat)),
            }),
            None => None,
        };
        self.submit(&q, &response)?;
        if casting.is_some() && !self.pending.is_null() {
            self.casting = casting;
        }
        self.settle_payment(seat)?;
        self.frame()
    }

    // REQ-CAST-001. The engine proposes at most one round of taps and one payment for a
    // spell. Anything it cannot plan stays with the player.
    fn settle_payment(&mut self, seat: u64) -> Result<(), String> {
        if !self.prefs.auto_tap {
            return Ok(());
        }
        for _ in 0..3 {
            let q = self.pending.clone();
            if q["choiceType"] != "PAY_MANA_AND_COSTS"
                || q["chooser"] != seat
                || q["payload"]["optional"] == true
            {
                break;
            }
            let mut payment = self.advice(&q)?["payment"].take();
            if payment.is_null() {
                payment = self.land_payment(&q)?;
            }
            if payment.is_null() {
                break;
            }
            self.submit(&q, &payment)?;
        }
        Ok(())
    }

    /// The taps of a payment when all of them are lands that cost nothing else, or null. Anything
    /// with a price stays with the player.
    fn land_payment(&mut self, q: &Value) -> Result<Value, String> {
        let payload = &q["payload"];
        if !list(&payload["methods"]).is_empty() || payload["cancellable"] != true {
            return Ok(Value::Null);
        }
        let Some(mut plan) = self.payment_preview(q, &Value::Null) else {
            return Ok(Value::Null);
        };
        let view = self.view(chooser(q)?)?;
        for tap in list(&plan["answer"]["payCosts"]["mana_abilities"]) {
            let id = format!("OBJ_{}", tap[0]);
            let card = list(&view["zones"]["battlefield"])
                .iter()
                .find(|c| c["objectId"] == id);
            let (Some(card), Some(ability)) = (card, tap[1].as_str()) else {
                return Ok(Value::Null);
            };
            let types = list(&card["evaluatedCharacteristics"]["cardTypes"]);
            let is = |kind: &str| types.iter().any(|t| *t == kind);
            // A creature that taps can't attack or block, so that is the player's choice.
            if card["cardDefId"].is_null() || !is("LAND") || is("CREATURE") {
                return Ok(Value::Null);
            }
            let definition = if ability.starts_with("intrinsic:") {
                Value::Null
            } else {
                self.call("getCardDefinition", json!([card["cardDefId"]]))?
            };
            if !free_tap(&definition, ability) {
                return Ok(Value::Null);
            }
        }
        Ok(plan["answer"].take())
    }

    /// Takes back an announced spell (CR 734.1). The engine rolls back at the payment step, so
    /// open questions are answered with anything legal first. Nothing of the detour is shown.
    /// If the spell is still there afterwards, the frame says so and shows what happened.
    pub fn cancel(&mut self) -> Result<Frame, String> {
        let casting = self.casting.as_ref().ok_or("Nothing to cancel.")?;
        let (seat, before) = (casting.chooser, casting.before.clone());
        let (shown, open) = (self.events.len(), self.public.len());
        for _ in 0..12 {
            let q = self.pending.clone();
            // With priority there is nothing left to roll back, and the default would pass.
            if q.is_null() || q["chooser"] != seat || q["choiceType"] == "PRIORITY_ACTION" {
                break;
            }
            if q["choiceType"] == "PAY_MANA_AND_COSTS" && q["payload"]["cancellable"] == true {
                self.submit(&q, &json!("cancelAndRollback"))?;
                break;
            }
            let mut options = vec![q["defaultOnTimeout"].clone()];
            if q["choiceType"] == "CHOOSE_TARGETS" {
                let targets: Vec<_> = list(&q["payload"]["slots"])
                    .iter()
                    .map(|slot| {
                        let min = slot["min"].as_u64().unwrap_or(0);
                        let min = usize::try_from(min).unwrap_or(usize::MAX);
                        list(&slot["legal"]).iter().take(min).collect::<Vec<_>>()
                    })
                    .collect();
                options.insert(0, json!({ "selectTargets": { "targets": targets } }));
            }
            if !options.iter().any(|answer| self.submit(&q, answer).is_ok()) {
                break;
            }
        }
        let now = Footing::of(&self.view(seat)?, &seat_id(seat));
        let priority =
            self.pending["choiceType"] == "PRIORITY_ACTION" && self.pending["chooser"] == seat;
        let back = (now.stack, now.hand) == (before.stack, before.hand)
            && (priority || now.pool == before.pool);
        if !back {
            let mut frame = self.frame()?;
            frame.not_cancelled = true;
            return Ok(frame);
        }
        self.events.truncate(shown);
        self.public.truncate(open);
        self.casting = None;
        self.frame()
    }

    pub fn reveal(&mut self) -> Result<Frame, String> {
        self.playing()?;
        if let Some(person) = self.person() {
            self.viewer = Some(person);
        }
        self.frame()
    }

    /// Proposes that everyone passes until the turn ends. The other players accept it or stop it
    /// earlier.
    pub fn pass_turn(&mut self) -> Result<Frame, String> {
        let q = self.mine().ok_or("No decision is waiting for you.")?;
        let seat = chooser(&q)?;
        let view = self.view(seat)?;
        if !can_pass_turn(&q, &view) {
            return Err("The rest of the turn can't be passed now.".into());
        }
        let mut round: Vec<u64> = list(&view["players"])
            .iter()
            .filter(|p| p["inGame"] == true)
            .filter_map(|p| {
                p["playerId"]
                    .as_str()?
                    .strip_prefix("PLAYER_")?
                    .parse()
                    .ok()
            })
            .collect();
        let at = round.iter().position(|p| *p == seat).unwrap_or(0);
        round.rotate_left(at);
        let rounds = ROUNDS.min(LONGEST_PROPOSAL / round.len().max(1));
        let sequence: Vec<_> = std::iter::repeat_n(&round, rounds)
            .flatten()
            .map(|p| json!({ "player": p, "response": "passPriority" }))
            .collect();
        let proposal = json!({ "sequence": sequence, "until": "END_OF_TURN" });
        let step = self.call("proposeShortcut", json!([self.session, seat, proposal]))?;
        self.decisions += 1;
        self.accept(step)?;
        self.frame()
    }

    pub fn concede(&mut self) -> Result<Frame, String> {
        self.playing()?;
        let seat = self
            .viewer
            .or_else(|| self.person())
            .ok_or("Only a seated player can concede.")?;
        let mut step = self.call("concede", json!([self.session, seat]))?;
        self.humans.remove(&seat);
        // A shared table goes on without the seat, which only watches from here.
        self.viewer = None;
        self.casting = None;
        if step["pending"].is_null() {
            step["pending"] = self.call("getPendingChoice", json!([self.session]))?;
        }
        self.accept(step)?;
        self.frame()
    }

    /// Dry run of an answer: `{ legal, failures, redacted, invalidChoice }`.
    pub fn legal(&mut self, response: Value) -> Result<Value, String> {
        let report = match self.mine() {
            Some(q) => self.explain(&q, &response)?,
            None => Value::Null,
        };
        Ok(json!({
            "legal": report["legal"] == true,
            "failures": list(&report["failures"]),
            "redacted": report["redacted"] == true,
            "invalidChoice": report["invalidChoice"] == true,
        }))
    }

    /// Cards that a person has to choose from or put in order and that the view does not name.
    /// `shown` comes from the engine, which tells the chooser only what they may know. Of a
    /// library, everything that is not clearly such a card stays hidden (REQ-CORE-004).
    pub(crate) fn revealed(
        &mut self,
        q: &Value,
        view: &Value,
        shown: &Value,
    ) -> Result<Map<String, Value>, String> {
        let mut out: Map<String, Value> = list(shown)
            .iter()
            .filter_map(|s| Some((s["card"]["objectId"].as_str()?.into(), s["card"].clone())))
            .collect();
        let order = q["choiceType"] == "ORDER_CARDS";
        let asked = match q["choiceType"].as_str() {
            Some("SELECT_OBJECTS_FROM_ZONE") => list(&q["payload"]["candidates"]),
            Some("ORDER_CARDS") => list(&q["payload"]["cards"]),
            _ => &[],
        };
        let mut seen = BTreeSet::new();
        named(view, &mut seen);
        let asked: Vec<_> = asked
            .iter()
            .filter_map(Value::as_u64)
            .map(|n| format!("OBJ_{n}"))
            .filter(|id| !seen.contains(id.as_str()) && !out.contains_key(id))
            .collect();
        if asked.is_empty() {
            return Ok(out);
        }
        let all = self.call("getOmniscientState", json!([self.session]))?;
        let Some(libraries) = all["zones"]["libraries"].as_object() else {
            return Ok(out);
        };
        // The same card twice may be known only once, so every use takes one copy away.
        let mut known: BTreeMap<_, _> = libraries
            .keys()
            .map(|owner| {
                let known = &view["zones"]["libraries"][owner]["knownContents"];
                (owner, list(known).to_vec())
            })
            .collect();
        for id in asked {
            let found = libraries.iter().find_map(|(owner, cards)| {
                let card = list(cards).iter().find(|c| c["objectId"] == id)?;
                Some((owner, card))
            });
            let Some((owner, card)) = found else { continue };
            if out.contains_key(&id) || card["status"]["faceDown"] != false {
                continue;
            }
            if order {
                let copies = known.entry(owner).or_default();
                let Some(at) = copies
                    .iter()
                    .position(|k| k.is_string() && *k == card["cardDefId"])
                else {
                    continue;
                };
                copies.remove(at);
            }
            out.insert(id, card.clone());
        }
        Ok(out)
    }

    /// Where the offered modes stand on their card. The engine names them by id and leaves out
    /// those that can't be chosen.
    fn offered_modes(&mut self, q: &Value, view: &Value) -> Result<Vec<(usize, usize)>, String> {
        if q["choiceType"] != "CHOOSE_MODES" {
            return Ok(Vec::new());
        }
        let zones = &view["zones"];
        let source = q["reason"]["source"].as_u64().map(|n| format!("OBJ_{n}"));
        let casting = self.casting.as_ref().map(|c| c.object.clone());
        let card = casting.into_iter().chain(source).find_map(|id| {
            let piles = ["graveyards", "hands"]
                .iter()
                .filter_map(|zone| zones[*zone].as_object());
            ["stack", "battlefield", "command", "exile"]
                .iter()
                .flat_map(|zone| list(&zones[*zone]))
                .chain(piles.flat_map(Map::values).flat_map(list))
                .find(|c| c["objectId"] == id)
                .and_then(|c| c["cardDefId"].as_str())
        });
        let Some(card) = card else {
            return Ok(Vec::new());
        };
        let definition = self.call("getCardDefinition", json!([card]))?;
        let labels = list(&q["payload"]["labels"]);
        let ids: Vec<&str> = labels.iter().filter_map(Value::as_str).collect();
        Ok(mode_places(&definition, None, &ids))
    }

    /// Taps that would pay a cost for which the engine suggests nothing itself. The person
    /// decides, unless every tap is free (`land_payment`, REQ-CAST-001).
    pub(crate) fn payment_preview(&mut self, q: &Value, advice: &Value) -> Option<Value> {
        if q["choiceType"] != "PAY_MANA_AND_COSTS" || !advice["payment"].is_null() {
            return None;
        }
        let cost = mana(q["payload"]["lockedTotal"].as_str()?)?;
        // Without a plan there is just no preview.
        let plans = self
            .call("previewAutoTap", json!([self.session, q["chooser"], cost]))
            .ok()?;
        for plan in list(&plans) {
            let taps = list(&plan["activations"]);
            if taps.is_empty() {
                continue;
            }
            let abilities: Vec<_> = taps
                .iter()
                .map(|t| json!([t["source"], t["abilityId"]]))
                .collect();
            let answer = json!({ "payCosts": {
                "auto_pay": q["payload"]["autoPay"],
                "methods": [],
                "mana_abilities": abilities,
            } });
            let report = self.explain(q, &answer);
            if !report.is_ok_and(|r| r["legal"] == true) {
                continue;
            }
            let mut sources = Vec::new();
            for tap in taps {
                let id = format!("OBJ_{}", tap["source"]);
                if !sources.contains(&id) {
                    sources.push(id);
                }
            }
            return Some(json!({ "answer": answer, "sources": sources }));
        }
        None
    }

    pub fn replay(&self) -> Result<Vec<u8>, String> {
        self.playing()?;
        self.engine
            .as_ref()
            .ok_or("No card database is loaded.")?
            .export("exportReplayLog", self.session)
    }

    /// What the view tells about chosen modes, as places in the lists of their cards.
    fn modes(&mut self, view: &Value, stack: &Value) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        let zones = &view["zones"];
        for (i, entry) in list(&zones["stack"]).iter().enumerate() {
            let told = &entry["announcement"];
            let chosen: Vec<&str> = list(&told["modes"])
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if chosen.is_empty() {
                continue;
            }
            let source = &stack[i]["source"];
            let card = entry["cardDefId"].as_str().or_else(|| {
                let graves = zones["graveyards"].as_object();
                ["battlefield", "command", "exile"]
                    .iter()
                    .flat_map(|zone| list(&zones[*zone]))
                    .chain(graves.into_iter().flat_map(Map::values).flat_map(list))
                    .find(|c| source.is_string() && c["objectId"] == *source)
                    .and_then(|c| c["cardDefId"].as_str())
            });
            let Some(card) = card else { continue };
            let definition = self.call("getCardDefinition", json!([card]))?;
            let places = mode_places(&definition, told["abilityId"].as_str(), &chosen);
            if let (false, Some(id)) = (places.is_empty(), entry["objectId"].as_str()) {
                out.insert(id.into(), json!(places));
            }
        }
        Ok(out)
    }

    pub(crate) fn frame(&mut self) -> Result<Frame, String> {
        let over = !self.over.is_null();
        let q = if over {
            Value::Null
        } else {
            self.pending.clone()
        };
        let mut mode = if over { Mode::Over } else { Mode::Auto };
        if !q.is_null()
            && let Some(person) = self.person()
            && self.obvious(&q)?.is_none()
        {
            // A shared screen never shows a hand before its owner confirms (REQ-CORE-004).
            if self.viewer == Some(person) {
                mode = Mode::Human;
            } else {
                self.viewer = None;
                mode = Mode::Handoff;
            }
        }
        if over && self.shared {
            self.viewer = None;
        }
        // The next person at a shared screen gets the public events only.
        let (own, public) = (
            std::mem::take(&mut self.events),
            std::mem::take(&mut self.public),
        );
        let events = if self.shared && self.viewer.is_none() {
            public
        } else {
            own
        };
        self.seq += 1;
        let human = mode == Mode::Human;
        let audience = json!([self.session, self.audience()]);
        let view = self.call("getPlayerView", audience.clone())?;
        let advice = if human { self.advice(&q)? } else { Value::Null };
        // Only for the person who decides and looks (REQ-CORE-004).
        let (revealed, payment_preview, mode_places) = if human {
            (
                self.revealed(&q, &view, &advice["shown"])?,
                self.payment_preview(&q, &advice),
                self.offered_modes(&q, &view)?,
            )
        } else {
            (Map::new(), None, Vec::new())
        };
        let beside = if human {
            beside(&q, &advice["shown"])
        } else {
            Vec::new()
        };
        let can_pass_turn = human && can_pass_turn(&q, &view);
        let stack = self.call("demoStack", audience)?;
        let modes = self.modes(&view, &stack)?;
        Ok(Frame {
            seq: self.seq,
            view,
            stack,
            events,
            mode,
            chooser: q["chooser"].as_u64().map(seat_id),
            advice,
            pending: if human { q } else { Value::Null },
            over: self.over.clone(),
            casting: self.casting.as_ref().map(|c| c.object.clone()),
            can_cancel: self.casting.is_some() && human,
            decisions: self.decisions,
            revealed,
            beside,
            mode_places,
            payment_preview,
            modes,
            can_pass_turn,
            not_cancelled: false,
        })
    }
}
