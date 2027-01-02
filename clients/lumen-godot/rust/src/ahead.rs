// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The worker. While the scene animates one moment, the next one is already played, unless a
//! person has to answer. The scene still receives every moment once and in order.

use crate::host::{Frame, MatchHost, Mode, Reply, Request};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError},
    },
};

pub type Call = (i64, Request);
pub type Answered = (i64, Result<Reply, String>);

/// What `Ahead` needs from a match host. Tests put a scripted one in its place.
pub trait Host {
    fn run(&mut self, request: Request) -> Result<Reply, String>;
    /// Starts over after a crash. The match is lost, the card database is not.
    fn recover(&mut self);
}

/// A match host that remembers its card database.
pub struct Durable {
    host: MatchHost,
    pub(crate) database: Vec<u8>,
    receipt: String,
    /// The database that is being read.
    coming: Vec<u8>,
    stop: Arc<AtomicBool>,
}

impl Durable {
    pub fn new(stop: Arc<AtomicBool>) -> Self {
        Self {
            host: MatchHost::new(stop.clone()),
            database: Vec::new(),
            receipt: String::new(),
            coming: Vec::new(),
            stop,
        }
    }
}

impl Host for Durable {
    fn run(&mut self, request: Request) -> Result<Reply, String> {
        let now = match request {
            Request::Load(database) => {
                let done = self.host.load(&database)?;
                self.coming = database;
                done
            }
            Request::Begin { database, receipt } => {
                let first = self.host.begin(&database, &receipt)?;
                self.coming = database;
                first
            }
            Request::Update(update) => {
                let now = self.host.update(&update)?;
                self.coming = self.host.pending()?;
                now
            }
            Request::Work(time) => self.host.work(time)?,
            other => return self.host.run(other),
        };
        if now.get("formats").is_some() {
            self.database = std::mem::take(&mut self.coming);
            self.receipt = now["receipt"].as_str().unwrap_or_default().to_owned();
        }
        Ok(Reply::Data(now))
    }
    fn recover(&mut self) {
        self.host = MatchHost::new(self.stop.clone());
        // It loaded before. If it no longer does, the next request says that none is loaded.
        let _ = self.host.fill(&self.database, &self.receipt);
    }
}

pub struct Ahead<H> {
    host: H,
    held: Option<Result<Box<Frame>, String>>,
    planned: bool,
}

impl<H: Host> Ahead<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            held: None,
            planned: false,
        }
    }

    /// The next moment should be played as soon as no request waits.
    pub fn planned(&self) -> bool {
        self.planned
    }

    pub fn handle(&mut self, request: Request) -> Result<Reply, String> {
        // These requests change nothing in the match.
        if !matches!(
            request,
            Request::Load(_)
                | Request::Begin { .. }
                | Request::Update(_)
                | Request::Pending
                | Request::Work(_)
                | Request::Gaps(_)
                | Request::Kinds(_)
                | Request::Catalog
                | Request::Legal(_)
                | Request::Preferences(_)
                | Request::Valid { .. }
                | Request::InspectDeck { .. }
                | Request::Replay
        ) {
            // This request moves the match itself. A moment planned before it would repeat an old one.
            self.planned = false;
            if let (Some(held), Request::Next) = (self.held.take(), &request) {
                return held.map(|frame| self.plan(Reply::Frame(frame)));
            }
        }
        let reply = self.run(request)?;
        // New cards are in use, and the match ended with the old ones.
        if let Reply::Data(now) = &reply
            && now.get("formats").is_some()
        {
            self.planned = false;
            self.held = None;
        }
        Ok(self.plan(reply))
    }

    /// Plays the planned moment.
    pub fn play(&mut self) {
        self.planned = false;
        self.held = match self.run(Request::Next) {
            Ok(Reply::Frame(frame)) => Some(Ok(frame)),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        };
    }

    fn plan(&mut self, reply: Reply) -> Reply {
        if let Reply::Frame(frame) = &reply {
            self.planned = frame.mode == Mode::Auto;
        }
        reply
    }

    /// A panic of the engine becomes an error, never a crash of the game.
    fn run(&mut self, request: Request) -> Result<Reply, String> {
        catch_unwind(AssertUnwindSafe(|| self.host.run(request))).unwrap_or_else(|panic| {
            self.host.recover();
            let text = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("unknown reason");
            Err(format!("The rules engine stopped: {text}"))
        })
    }
}

/// Answers requests until the other end hangs up or `stop` is set.
pub fn work(calls: &Receiver<Call>, answers: &Sender<Answered>, stop: Arc<AtomicBool>) {
    let mut ahead = Ahead::new(Durable::new(stop.clone()));
    loop {
        let call = if ahead.planned() {
            calls.try_recv()
        } else {
            calls.recv().map_err(|_| TryRecvError::Disconnected)
        };
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match call {
            Ok((id, request)) => {
                if answers.send((id, ahead.handle(request))).is_err() {
                    return;
                }
            }
            Err(TryRecvError::Empty) => ahead.play(),
            Err(TryRecvError::Disconnected) => return,
        }
    }
}
