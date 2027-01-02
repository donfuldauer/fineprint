// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Godot extension of the native Lumen client: it hosts matches of the rules engine on a thread
//! of its own. GDScript gets frames for the current viewer and nothing else of the engine.

// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]

mod ahead;
mod bot;
mod convert;
mod host;
mod splash;
#[cfg(test)]
mod tests;

use ahead::{Answered, Call};
use convert::{from_godot, match_request, preferences, to_godot};
use godot::{
    builtin::{AnyArray, AnyDictionary, Signal},
    classes::{INode, Node, node::ProcessMode},
    prelude::*,
};
use host::{Reply, Request, list};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::{Builder, JoinHandle},
    time::Duration,
};

struct Lumen;

#[gdextension]
unsafe impl ExtensionLibrary for Lumen {
    /// Long before Godot opens its window.
    fn min_level() -> InitLevel {
        InitLevel::Core
    }
    fn on_stage_init(stage: InitStage) {
        if stage == InitStage::Core {
            splash::show();
        }
    }
    fn on_stage_deinit(_stage: InitStage) {
        splash::hide();
    }
}

/// The engine recurses through nested card text, so it gets more room than threads usually do.
const STACK: usize = 32 << 20;

/// The thread that owns the engine. Dropping it stops the thread.
struct Worker {
    calls: Option<Sender<Call>>,
    answers: Receiver<Answered>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn start() -> Result<Self, String> {
        let (calls, inbox) = channel();
        let (outbox, answers) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = Builder::new()
            .name("lumen-host".into())
            .stack_size(STACK)
            .spawn(move || ahead::work(&inbox, &outbox, flag))
            .map_err(|e| format!("The rules engine could not start: {e}"))?;
        Ok(Self {
            calls: Some(calls),
            answers,
            stop,
            thread: Some(thread),
        })
    }
    fn send(&self, call: Call) -> Result<(), String> {
        let sent = self.calls.as_ref().map(|calls| calls.send(call));
        match sent {
            Some(Ok(())) => Ok(()),
            _ => Err("The rules engine is not running.".into()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.calls = None;
        // The library may be unloaded next, so the thread has to be gone. It stops after the
        // decision or the piece of an import that it is working on.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The answer to one request of a [`LumenHost`].
#[derive(GodotClass)]
#[class(init, base = RefCounted)]
struct LumenReply {
    base: Base<RefCounted>,
    /// The id that the request returned.
    #[var(no_set)]
    id: i64,
    /// Empty when all went well.
    #[var(no_set)]
    error: GString,
    /// What the request asks for. Null after an error.
    #[var(no_set)]
    value: Variant,
}

#[godot_api]
impl LumenReply {
    #[signal]
    fn done(reply: Gd<LumenReply>);

    #[func]
    fn ok(&self) -> bool {
        self.error.is_empty()
    }
}

/// Hosts matches of the rules engine on a thread of its own.
///
/// Add it to the tree, then call it. Every request returns its id at once. The answer arrives on
/// the main thread with the signal [`replied`](#signal.replied), or can be awaited:
///
/// ```gdscript
/// var reply: LumenReply = await host.wait(host.next())
/// if reply.ok(): show_frame(reply.value)
/// ```
///
/// Requests are answered in order. A frame holds only what its viewer may see (REQ-CORE-004).
#[derive(GodotClass)]
#[class(init, base = Node)]
struct LumenHost {
    base: Base<Node>,
    worker: Option<Worker>,
    last: i64,
    /// Requests without an answer yet.
    open: BTreeMap<i64, Option<Gd<LumenReply>>>,
    /// Answers that never went to the worker.
    early: Vec<Answered>,
    /// Awaited, although no answer will come.
    stray: Vec<Gd<LumenReply>>,
}

#[godot_api]
impl INode for LumenHost {
    fn ready(&mut self) {
        // Matches go on while a menu pauses the tree.
        self.base_mut().set_process_mode(ProcessMode::ALWAYS);
    }

    /// Hands out what the worker finished. Nothing is borrowed while others run, so a listener
    /// may send the next request at once.
    #[func(gd_self)]
    fn process(mut this: Gd<Self>, _delta: f64) {
        let (finished, stray) = {
            let mut host = this.bind_mut();
            (host.finished(), std::mem::take(&mut host.stray))
        };
        for reply in stray {
            reply.signals().done().emit(&reply);
        }
        for (id, result) in finished {
            if !this.is_instance_valid() || this.is_queued_for_deletion() {
                return;
            }
            let (value, error) = match result {
                Ok(reply) => (reply_value(reply), GString::new()),
                Err(e) => (Variant::nil(), GString::from(&e)),
            };
            let waiting = this.bind_mut().open.remove(&id).flatten();
            this.signals().replied().emit(id, &value, &error);
            if let Some(mut reply) = waiting {
                {
                    let mut r = reply.bind_mut();
                    r.value = value;
                    r.error = error;
                }
                reply.signals().done().emit(&reply);
            }
        }
    }
}

#[godot_api]
impl LumenHost {
    /// `error` is empty when all went well, and `value` is null otherwise.
    #[signal]
    fn replied(id: i64, value: Variant, error: GString);

    /// A signal to await the answer to a request with. It passes a LumenReply.
    #[func]
    fn wait(&mut self, id: i64) -> Signal {
        let make = || {
            let mut reply = LumenReply::new_gd();
            reply.bind_mut().id = id;
            reply
        };
        let reply = match self.open.get_mut(&id) {
            Some(slot) => slot.get_or_insert_with(make).clone(),
            None => {
                // Waiting for ever would hide the mistake.
                let mut reply = make();
                reply.bind_mut().error = "No answer is on its way for this request.".into();
                self.stray.push(reply.clone());
                reply
            }
        };
        Signal::from_object_signal(&reply, "done")
    }

    /// The game draws its own picture now, so the splash window of the system can go.
    #[func]
    fn hide_splash() {
        splash::hide();
    }

    /// Reads a compiled card database at once. Answers what the last
    /// [`work_database`](Self::work_database) does.
    #[func]
    fn load_database(&mut self, bytes: PackedByteArray) -> i64 {
        self.send(Ok(Request::Load(bytes.to_vec())))
    }

    /// Starts to read a compiled card database. `receipt` is what the last import of these bytes
    /// answered, or "". It must come from the game's own storage. Answers the first
    /// `{ step, done, total, steps }`.
    #[func]
    fn begin_database(&mut self, bytes: PackedByteArray, receipt: GString) -> i64 {
        self.send(Ok(Request::Begin {
            database: bytes.to_vec(),
            receipt: receipt.to_string(),
        }))
    }

    /// Puts a card update into the database that [`begin_database`](Self::begin_database) has just
    /// taken. Also answers `update: { replaced, added, current, kept }`, which count cards.
    #[func]
    fn update_database(&mut self, update: PackedByteArray) -> i64 {
        self.send(Ok(Request::Update(update.to_vec())))
    }

    /// The bytes of that database with its update, to keep in place of the old ones.
    #[func]
    fn pending_database(&mut self) -> i64 {
        self.send(Ok(Request::Pending))
    }

    /// Goes on reading for about that long. Answers `{ step, done, total, steps }`, and at the end
    /// also `formats: [{ id, min, max }]`, `receipt` (or null) and `aside`, the number of cards that
    /// need an update before this engine can use them. Until then the earlier cards stay
    /// in use. To give up, free this node.
    #[func]
    fn work_database(&mut self, milliseconds: i64) -> i64 {
        let time = u64::try_from(milliseconds).unwrap_or_default();
        self.send(Ok(Request::Work(Duration::from_millis(time))))
    }

    /// What the engine doesn't know yet about these cards, by card id:
    /// `{ status, knownGaps, residue, faults }`. A card that it fully knows is left out.
    #[func]
    fn card_gaps(&mut self, ids: PackedStringArray) -> i64 {
        let ids = ids.as_slice().iter().map(GString::to_string).collect();
        self.send(Ok(Request::Gaps(ids)))
    }

    /// The printed words of subtypes that the engine knows by other names, by the engine's name. Takes
    /// the printed subtypes of some cards by card id.
    #[func]
    fn card_kinds(&mut self, printed: AnyDictionary) -> i64 {
        let printed = from_godot(&printed.to_variant())
            .and_then(|p| serde_json::from_value(p).map_err(|e| e.to_string()));
        self.send(printed.map(Request::Kinds))
    }

    /// `{ formats, cards }` of the whole database. A card has one letter per format, `L` legal, `B`
    /// banned, `R` restricted or `N` not legal, and then `F`, `P` or `U`: fully, partly or not read.
    #[func]
    fn card_catalog(&mut self) -> i64 {
        self.send(Ok(Request::Catalog))
    }

    /// Import a deck against the local catalog without touching match state.
    #[func]
    fn parse_deck_list(&self, text: GString, catalog_json: GString) -> Variant {
        match lumen_decklist::parse(&text.to_string(), &catalog_json.to_string()) {
            Ok(v) => to_godot(&v),
            Err(message) => to_godot(&serde_json::json!({"error":message})),
        }
    }

    /// Full validation report for one draft: `{ valid, errors, warnings, gaps }`. Every issue has
    /// `code`, `severity`, `cardDefId` and `message`. `gaps` tells by card id what the engine doesn't
    /// know yet: `{ status, knownGaps, residue, faults }`.
    #[func]
    fn inspect_deck(&mut self, format: GString, deck: AnyDictionary) -> i64 {
        self.send(
            from_godot(&deck.to_variant()).map(|deck| Request::InspectDeck {
                format: format.to_string(),
                deck,
            }),
        )
    }

    /// Would the engine accept these decks, one per seat? Answers a bool.
    #[func]
    fn valid(&mut self, format: GString, decks: AnyArray) -> i64 {
        self.send(from_godot(&decks.to_variant()).map(|decks| Request::Valid {
            format: format.to_string(),
            decks: list(&decks).to_vec(),
        }))
    }

    /// Starts a match with `{ format, seed, decks, seats: [{ human, difficulty }],
    /// preferences }`, see [`preferences`](Self::preferences). Answers the first frame.
    #[func]
    fn create(&mut self, request: AnyDictionary) -> i64 {
        self.send(
            from_godot(&request.to_variant())
                .and_then(|v| match_request(&v))
                .map(Request::Create),
        )
    }

    /// Plays on after a frame with mode "auto". Answers a frame.
    #[func]
    fn next(&mut self) -> i64 {
        self.send(Ok(Request::Next))
    }

    /// Answers the pending request of a frame with mode "human". Answers a frame.
    #[func]
    fn answer(&mut self, response: Variant) -> i64 {
        self.send(from_godot(&response).map(Request::Answer))
    }

    /// Takes back the spell that is being announced. Answers a frame, with `notCancelled` if that
    /// was not possible any more.
    #[func]
    fn cancel(&mut self) -> i64 {
        self.send(Ok(Request::Cancel))
    }

    /// Proposes that everyone passes until the end of the turn, after a frame with `canPassTurn`.
    /// Answers a frame.
    #[func]
    fn pass_turn(&mut self) -> i64 {
        self.send(Ok(Request::PassTurn))
    }

    /// Confirms after a frame with mode "handoff" that the right person looks. Answers a frame.
    #[func]
    fn reveal(&mut self) -> i64 {
        self.send(Ok(Request::Reveal))
    }

    /// The current person leaves the match. Answers a frame.
    #[func]
    fn concede(&mut self) -> i64 {
        self.send(Ok(Request::Concede))
    }

    /// Dry run of an answer. Answers `{ legal, failures, redacted, invalidChoice }`, with the failures
    /// as the engine words them.
    #[func]
    fn legal(&mut self, response: Variant) -> i64 {
        self.send(from_godot(&response).map(Request::Legal))
    }

    /// Changes `{ autoPass, autoTap, orderGraveyard, stopOwnSpell, stopEndStep }` from the next
    /// decision on. Answers null.
    #[func]
    fn preferences(&mut self, preferences: AnyDictionary) -> i64 {
        self.send(
            from_godot(&preferences.to_variant())
                .map(|v| Request::Preferences(crate::preferences(&v))),
        )
    }

    /// The replay log of the match. Answers a PackedByteArray.
    #[func]
    fn replay(&mut self) -> i64 {
        self.send(Ok(Request::Replay))
    }
}

impl LumenHost {
    fn send(&mut self, request: Result<Request, String>) -> i64 {
        self.last += 1;
        let id = self.last;
        self.open.insert(id, None);
        if let Err(e) = request.and_then(|request| self.deliver(id, request)) {
            self.early.push((id, Err(e)));
        }
        id
    }

    /// The thread starts with the first request: the editor makes instances that never work.
    fn deliver(&mut self, id: i64, request: Request) -> Result<(), String> {
        let worker = match &mut self.worker {
            Some(worker) => worker,
            none => none.insert(Worker::start()?),
        };
        worker.send((id, request))
    }

    fn finished(&mut self) -> Vec<Answered> {
        let mut out = std::mem::take(&mut self.early);
        if let Some(worker) = &self.worker {
            out.extend(worker.answers.try_iter());
        }
        out
    }
}

fn reply_value(reply: Reply) -> Variant {
    match reply {
        Reply::Nothing => Variant::nil(),
        Reply::Flag(yes) => yes.to_variant(),
        Reply::Data(value) => to_godot(&value),
        Reply::Bytes(bytes) => PackedByteArray::from(bytes).to_variant(),
        Reply::Frame(frame) => to_godot(&frame.into_value()),
    }
}
