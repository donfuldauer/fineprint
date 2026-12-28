// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trusted in-process match host (REQ-NET-001). It alone talks to the rules engine, answers for
//! the computer players, and hands out frames that hold only what the current viewer may see.
//! The logic is that of `clients/lumen/src/host/host.ts`, and `tools/parity.mjs` compares them.

use crate::bot::{Bot, Difficulty};
use fineprint_bindings::Engine;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Events worth a moment on stage. Anything else is folded into the next one.
const VISIBLE: [&str; 21] = [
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
];
const LIMIT: u64 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub auto_pass: bool,
    pub auto_tap: bool,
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
    pub preferences: Preferences,
}

/// What a person or the page may ask for.
#[derive(Debug)]
pub enum Request {
    Load(Vec<u8>),
    Valid { format: String, decks: Vec<Value> },
    InspectDeck { format: String, deck: Value },
    Create(MatchRequest),
    Next,
    Answer(Value),
    Cancel,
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
    /// `{ formats: [{ id, min, max }] }`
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
}

impl Frame {
    /// Same names and shapes as `Frame` in `clients/lumen/src/host/protocol.ts`.
    pub fn into_value(self) -> Value {
        json!({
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
        })
    }
}

struct Casting {
    object: String,
    chooser: u64,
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
    pending: Value,
    casting: Option<Casting>,
    /// Several people share this device, for the whole match.
    shared: bool,
    events: Vec<Value>,
    /// The same moments as a spectator sees them.
    public: Vec<Value>,
    /// Longest time that one `next` keeps looking for something to show.
    pub(crate) budget: Duration,
    /// Set when nobody waits for an answer any more.
    stop: Arc<AtomicBool>,
}

pub(crate) fn seat_id(player: u64) -> String {
    format!("PLAYER_{player}")
}
pub(crate) fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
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
            prefs: Preferences {
                auto_pass: true,
                auto_tap: true,
            },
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
            stop,
        }
    }

    pub fn run(&mut self, request: Request) -> Result<Reply, String> {
        let frame = |f: Frame| Reply::Frame(Box::new(f));
        match request {
            Request::Load(bytes) => self.load(&bytes).map(Reply::Data),
            Request::Valid { format, decks } => self.valid(&format, &decks).map(Reply::Flag),
            Request::InspectDeck { format, deck } => {
                let preset = self
                    .preset(&format)?
                    .ok_or_else(|| format!("Unknown format {format}"))?;
                self.call("validateDeck", json!([deck, preset]))
                    .map(Reply::Data)
            }
            Request::Create(request) => self.create(request).map(frame),
            Request::Next => self.next().map(frame),
            Request::Answer(response) => self.answer(response).map(frame),
            Request::Cancel => self.cancel().map(frame),
            Request::Reveal => self.reveal().map(frame),
            Request::Concede => self.concede().map(frame),
            Request::Legal(response) => self.legal(response).map(Reply::Flag),
            Request::Preferences(prefs) => {
                self.prefs = prefs;
                Ok(Reply::Nothing)
            }
            Request::Replay => self.replay().map(Reply::Bytes),
        }
    }

    pub fn load(&mut self, database: &[u8]) -> Result<Value, String> {
        let mut engine = Engine::new();
        let report = engine.bytes("registerCardDatabase", database)?;
        if let Some(first) = list(&report["rejected"]).first() {
            let text = |key: &str| first[key].as_str().unwrap_or_default();
            return Err(format!("{}: {}", text("cardDefId"), text("reason")));
        }
        let formats: Vec<_> = list(&engine.call("getFormats", json!([]))?)
            .iter()
            .map(|f| {
                json!({ "id": f["formatId"], "min": f["players"]["min"], "max": f["players"]["max"] })
            })
            .collect();
        // Sessions belong to the engine that made them.
        *self = Self {
            engine: Some(engine),
            prefs: self.prefs,
            budget: self.budget,
            ..Self::new(self.stop.clone())
        };
        Ok(json!({ "formats": formats }))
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
        let config = json!({ "format": format, "decks": request.decks, "startingPlayer": null });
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
    fn obvious(&mut self, q: &Value) -> Result<Option<Value>, String> {
        let payload = &q["payload"];
        let idle = |key: &str| list(&payload[key]).iter().all(|e| list(&e[1]).is_empty());
        let kind = q["choiceType"].as_str().unwrap_or_default();
        if kind == "DECLARE_ATTACKERS" && idle("attackers") {
            return Ok(Some(json!({ "submitAttackers": { "attacks": [] } })));
        }
        if kind == "DECLARE_BLOCKERS" && idle("blockers") {
            return Ok(Some(json!({ "submitBlockers": { "blocks": [] } })));
        }
        if kind != "PRIORITY_ACTION" || !self.prefs.auto_pass || payload["canPass"] != true {
            return Ok(None);
        }
        let pass = Ok(Some(json!("passPriority")));
        let advice = self.advice(q)?;
        if matches!(advice["passWindow"].as_str(), Some("empty" | "mana")) {
            return pass;
        }
        let view = self.call("getPlayerView", json!([self.session, q["chooser"]]))?;
        let me = seat_id(chooser(q)?);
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
        self.submit(&q, &response)?;
        if let Some(cast) = response.get("initiateCast")
            && !self.pending.is_null()
        {
            self.casting = Some(Casting {
                object: format!("OBJ_{}", cast["object"]),
                chooser: seat,
            });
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
            let payment = self.advice(&q)?["payment"].take();
            if payment.is_null() {
                break;
            }
            self.submit(&q, &payment)?;
        }
        Ok(())
    }

    /// Takes back an announced spell (CR 734.1). The engine rolls back at the payment step, so
    /// open questions are answered with anything legal first. Nothing of the detour is shown.
    pub fn cancel(&mut self) -> Result<Frame, String> {
        let seat = self.casting.as_ref().ok_or("Nothing to cancel.")?.chooser;
        let (shown, open) = (self.events.len(), self.public.len());
        for _ in 0..12 {
            let q = self.pending.clone();
            if q.is_null() || q["chooser"] != seat {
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
                return Err("This spell can no longer be taken back.".into());
            }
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

    pub fn legal(&mut self, response: Value) -> Result<bool, String> {
        let Some(q) = self.mine() else {
            return Ok(false);
        };
        let action = json!({ "requestId": q["requestId"], "response": response });
        let report = self.call(
            "explainLegality",
            json!([self.session, q["chooser"], action]),
        )?;
        Ok(report["legal"] == true)
    }

    pub fn replay(&self) -> Result<Vec<u8>, String> {
        self.playing()?;
        self.engine
            .as_ref()
            .ok_or("No card database is loaded.")?
            .export("exportReplayLog", self.session)
    }

    fn frame(&mut self) -> Result<Frame, String> {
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
        Ok(Frame {
            seq: self.seq,
            view: self.call("getPlayerView", audience.clone())?,
            stack: self.call("demoStack", audience)?,
            events,
            mode,
            chooser: q["chooser"].as_u64().map(seat_id),
            advice: if human { self.advice(&q)? } else { Value::Null },
            pending: if human { q } else { Value::Null },
            over: self.over.clone(),
            casting: self.casting.as_ref().map(|c| c.object.clone()),
            can_cancel: self.casting.is_some() && human,
            decisions: self.decisions,
        })
    }
}
