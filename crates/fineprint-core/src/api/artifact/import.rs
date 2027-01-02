// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A database file read and checked in small steps (REQ-ING-013, REQ-ING-014). The caller decides
//! how much each call does, so a client can show progress and stop at any time; no engine changes
//! before the result is registered. A receipt from an earlier complete check of the same bytes by
//! the same engine code leaves out what that check would only repeat.

use super::{
    CardUpdate, CompiledDatabase, Header, MAGIC, MAX_CARDS, MAX_DATABASE_BYTES, MAX_ROW,
    MAX_SIGNATURE, Printings, Row, UpdateSummary, checked, field, follows, reading, take,
};
use crate::api::{CardDatabaseArtifact, RegistrationIssue, RulesEngine};
use crate::support::{CardOverride, Evidence};
use fineprint_base::hash::{Digest, Label, Sha256Stream, leaf_digest};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use fineprint_dsl::lint::LintContext;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Changes with every source file that decides what a check finds (see `build.rs`).
const ENGINE: &str = env!("FINEPRINT_ENGINE_FINGERPRINT");
/// How many bytes of the file count as one card of the budget.
const BYTES_PER_CARD: usize = 4096;
const MAX_THREADS: usize = 64;

/// What an import is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ImportStep {
    /// Comparing the file with its digest; counts bytes.
    Verify,
    /// Reading the definitions; this and the next steps count cards.
    Read,
    /// Checking each definition by itself.
    Check,
    /// Trying out the abilities of each card.
    Try,
    /// Putting the result together.
    Finish,
    /// The database can be registered.
    Done,
}

const ALL_STEPS: &[ImportStep] = &[
    ImportStep::Verify,
    ImportStep::Read,
    ImportStep::Check,
    ImportStep::Try,
    ImportStep::Finish,
    ImportStep::Done,
];
const KNOWN_STEPS: &[ImportStep] = &[
    ImportStep::Verify,
    ImportStep::Read,
    ImportStep::Finish,
    ImportStep::Done,
];

/// How far an import is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportProgress {
    /// The current step.
    pub step: ImportStep,
    /// Bytes or cards done in this step.
    pub done: usize,
    /// Bytes or cards of this step; 0 while unknown.
    pub total: usize,
    /// Every step that this import goes through, in order.
    pub steps: &'static [ImportStep],
}

/// A database that has passed every check, ready to register at once.
#[derive(Clone, Debug)]
pub struct CheckedDatabase {
    pub(in crate::api) sets: Printings,
    pub(in crate::api) cards: Vec<CardDefinitionDSL>,
    pub(in crate::api) evidence: Evidence,
    aside: BTreeMap<String, String>,
}

impl PartialEq for CheckedDatabase {
    fn eq(&self, other: &Self) -> bool {
        self.sets == other.sets && self.cards == other.cards && self.aside == other.aside
    }
}
impl Eq for CheckedDatabase {}

impl CheckedDatabase {
    /// Definitions in increasing cardDefId order, including tokens.
    #[must_use]
    pub fn cards(&self) -> &[CardDefinitionDSL] {
        &self.cards
    }

    /// The cards that this engine can't use as they are in the file, by cardDefId, with the
    /// reason. They have no abilities and are `UNSUPPORTED`.
    #[must_use]
    pub fn set_aside(&self) -> &BTreeMap<String, String> {
        &self.aside
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    engine: String,
    file: String,
    faults: BTreeMap<String, Vec<String>>,
    /// The cards that were set aside.
    #[serde(default)]
    aside: BTreeMap<String, String>,
    /// The cards of an update, which nobody has checked yet.
    #[serde(default)]
    unchecked: BTreeSet<String>,
}

/// The checks that follow reading, one definition at a time.
struct Checks {
    cards: std::vec::IntoIter<CardDefinitionDSL>,
    ctx: LintContext,
    /// The definitions as they were before their evidence, and the hashes to end with.
    bases: Vec<CardDefinitionDSL>,
    hashes: Vec<(String, String)>,
    overrides: Vec<CardOverride>,
    evidence: Vec<CardOverride>,
    tries: std::vec::IntoIter<CardDefinitionDSL>,
    staged: RulesEngine,
    aside: BTreeMap<String, String>,
}

impl Checks {
    fn new(cards: Vec<CardDefinitionDSL>) -> Self {
        Checks {
            ctx: LintContext {
                known_token_ids: Some(cards.iter().map(|d| d.card_def_id.clone()).collect()),
                source: None,
            },
            bases: Vec::with_capacity(cards.len()),
            hashes: Vec::with_capacity(cards.len()),
            cards: cards.into_iter(),
            overrides: Vec::new(),
            evidence: Vec::new(),
            tries: Vec::new().into_iter(),
            staged: RulesEngine::new(),
            aside: BTreeMap::new(),
        }
    }

    /// Takes `cards`, which an earlier import has checked, as they are.
    fn trust(&mut self, cards: Vec<CardDefinitionDSL>, faults: BTreeMap<String, Vec<String>>) {
        if let Some(known) = &mut self.ctx.known_token_ids {
            known.extend(cards.iter().map(|d| d.card_def_id.clone()));
        }
        self.staged.evidence.faults = faults;
        self.staged
            .cards
            .extend(cards.into_iter().map(|d| (d.card_def_id.clone(), d)));
    }

    /// Checks up to `budget` definitions. False when nothing is left to check.
    fn check(
        &mut self,
        header: &Header,
        budget: usize,
        threads: Threads,
    ) -> Result<bool, RegistrationIssue> {
        let cards: Vec<_> = self.cards.by_ref().take(budget).collect();
        if cards.is_empty() {
            let mut bases = std::mem::take(&mut self.bases);
            crate::support::smoke::prepare_batch(&mut bases);
            self.tries = bases.into_iter();
            return Ok(false);
        }
        let ctx = &self.ctx;
        let bases = each(threads, &cards, |card| super::base_of(card, header, ctx));
        for (card, base) in cards.into_iter().zip(bases) {
            let base = match base {
                Ok(base) => base,
                Err(fault) => {
                    let bare = reading::without_abilities(&card).ok_or_else(|| fault.clone())?;
                    self.aside.insert(card.card_def_id, fault.reason);
                    super::Base {
                        definition: bare,
                        replacement: None,
                        tests: None,
                    }
                }
            };
            let d = &base.definition;
            let hash = if self.aside.contains_key(&d.card_def_id) {
                d.definition_hash.clone()
            } else {
                card.definition_hash
            };
            self.hashes.push((d.card_def_id.clone(), hash));
            self.bases.push(base.definition);
            self.overrides.extend(base.replacement);
            self.evidence.extend(base.tests);
        }
        Ok(true)
    }

    /// Tries up to `budget` definitions. False when nothing is left to try.
    fn attempt(&mut self, budget: usize, threads: Threads) -> Result<bool, RegistrationIssue> {
        let cards: Vec<_> = self.tries.by_ref().take(budget).collect();
        // A digital card, or one that copies cards by name, can need cards registered before it.
        let trials = each(threads, &cards, |card| {
            let alone =
                !card.digital_only && (crate::support::smoke::named_cards(card).next()).is_none();
            alone.then(|| crate::support::smoke::run(card))
        });
        let left = !cards.is_empty();
        for (card, trial) in cards.into_iter().zip(trials) {
            self.staged.register_one(card, true, trial)?;
        }
        Ok(left)
    }

    /// Runs the overrides and the behavioral suites. The engine's own findings count, whatever
    /// the file says: a card that no longer works here is set aside.
    fn conclude(mut self) -> Result<(RulesEngine, BTreeMap<String, String>), RegistrationIssue> {
        let refused = self.staged.register_card_overrides(self.overrides).rejected;
        let failed = refused.into_iter().map(|r| (r.card_def_id, r.reason));
        let mut failed: BTreeMap<_, _> = failed.collect();
        self.evidence
            .retain(|change| !failed.contains_key(&change.source_id));
        // A suite that no longer passes only costs the card its VERIFIED.
        self.staged.register_card_overrides(self.evidence);
        for (id, hash) in self.hashes {
            let Some(effective) = self.staged.card_definition(&id) else {
                continue;
            };
            if effective.definition_hash != hash
                && effective.support_status == SupportStatus::Unsupported
            {
                let faults = self.staged.evidence.faults.get(&id);
                let why = faults.and_then(|f| f.first()).cloned();
                failed.entry(id).or_insert(why.unwrap_or_default());
            }
        }
        for (id, why) in failed {
            if let Some(bare) =
                (self.staged.card_definition(&id)).and_then(reading::without_abilities)
            {
                self.staged.evidence.faults.remove(&id);
                self.staged.cards.insert(id.clone(), bare);
                self.aside.insert(id, why);
            }
        }
        Ok((self.staged, self.aside))
    }
}

/// Runs the same work on so many threads at once and returns when all are done. The host brings it,
/// because the engine starts no threads itself (REQ-API-001).
pub type Crew = fn(usize, &(dyn Fn() + Sync));

/// How many threads to use, and who runs them.
#[derive(Clone, Copy)]
struct Threads {
    count: usize,
    crew: Crew,
}

/// Everything on the calling thread.
const ALONE: Threads = Threads {
    count: 1,
    crew: |_, work| work(),
};

/// `f` of every item, in their order, on up to `threads` threads. Each call depends on its item
/// alone, so the result is the same for any number.
fn each<T: Sync, R: Send>(threads: Threads, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = threads.count.min(items.len());
    if workers < 2 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<R>>> = Mutex::new(items.iter().map(|_| None).collect());
    (threads.crew)(workers, &|| {
        let mut found = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                break;
            };
            found.push((i, f(item)));
        }
        let mut results = results.lock().unwrap_or_else(PoisonError::into_inner);
        for (i, result) in found {
            results[i] = Some(result);
        }
    });
    // What a thread left undone is done here.
    let results = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    (items.iter().zip(results))
        .map(|(item, result)| result.unwrap_or_else(|| f(item)))
        .collect()
}

enum Phase {
    Verify(Sha256Stream, usize),
    Read,
    Check(Box<Checks>),
    Try(Box<Checks>),
    Finish(Box<Checks>),
    Known,
    Done(Box<RulesEngine>),
    Failed,
}

/// An import under way. See the module documentation.
pub struct DatabaseImport {
    bytes: Vec<u8>,
    /// Where the next record starts, and where the payload does.
    at: usize,
    digest: [u8; 32],
    receipt: Option<Receipt>,
    header: Header,
    cards: Vec<CardDefinitionDSL>,
    aside: BTreeMap<String, String>,
    leaves: Vec<(Label, Digest)>,
    /// The cardDefId of the record before.
    last: String,
    count: usize,
    phase: Phase,
    threads: Threads,
}

fn broken(reason: String) -> RegistrationIssue {
    RegistrationIssue {
        card_def_id: String::new(),
        reason,
    }
}

impl DatabaseImport {
    /// Starts to import an unsigned file.
    ///
    /// # Errors
    /// Rejects what isn't a database of this version, or is too large.
    pub fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let mut input = bytes.as_slice();
        if input.len() > MAX_DATABASE_BYTES || take(&mut input, MAGIC.len())? != MAGIC {
            return Err("invalid database version or size".into());
        }
        let digest: [u8; 32] = checked(take(&mut input, 32)?.try_into())?;
        if !field(&mut input, MAX_SIGNATURE)?.is_empty() {
            return Err("database digest or signature mismatch".into());
        }
        let at = bytes.len() - input.len();
        Ok(DatabaseImport {
            bytes,
            at,
            digest,
            receipt: None,
            header: Header::default(),
            cards: Vec::new(),
            aside: BTreeMap::new(),
            leaves: Vec::new(),
            last: String::new(),
            count: 0,
            phase: Phase::Verify(Sha256Stream::new(), at),
            threads: ALONE,
        })
    }

    /// Uses the receipt of an earlier import, if it is for these bytes and this engine and the
    /// file isn't being read yet; otherwise nothing changes. A receipt must come from the client's
    /// own storage, never from beside the file.
    pub fn use_receipt(&mut self, receipt: &str) {
        if matches!(self.phase, Phase::Verify(..)) {
            let file = Digest::from_bytes(self.digest).to_hex();
            self.receipt = serde_json::from_str::<Receipt>(receipt)
                .ok()
                .filter(|r| r.engine == ENGINE && r.file == file);
        }
    }

    /// Puts the definitions of a card update into the database, before its first step. The import
    /// goes on with the updated database, and after a receipt it checks only what the update
    /// changed and what depends on that. Without anything to change, the import stays as it is.
    ///
    /// # Errors
    /// Rejects a damaged database, and an import that has begun. The import stays as it is.
    pub fn use_update(&mut self, update: &CardUpdate) -> Result<UpdateSummary, String> {
        if !self.fresh() {
            return Err("the import has begun".into());
        }
        let done = update.apply(&self.bytes)?;
        if let Some((bytes, digest)) = done.database {
            let mut next = Self::new(bytes)?;
            next.threads = self.threads;
            next.receipt = self.receipt.take().map(|mut receipt| {
                receipt.file = digest.to_hex();
                // A card can have been set aside because of one that is new now.
                let aside = std::mem::take(&mut receipt.aside);
                receipt.unchecked.extend(aside.into_keys());
                receipt.unchecked.extend(done.changed);
                receipt
            });
            *self = next;
        }
        Ok(done.summary)
    }

    /// The bytes of the database before the first step, with the update if there was one. The
    /// client keeps them in place of the old file.
    #[must_use]
    pub fn database(&self) -> Option<&[u8]> {
        self.fresh().then_some(&self.bytes)
    }

    /// Whether nothing of the file has been looked at.
    fn fresh(&self) -> bool {
        matches!(self.phase, Phase::Verify(_, at) if at == self.at)
    }

    /// Works on up to `threads` threads of `crew`; one, unless told otherwise. The result is the same for
    /// any number.
    pub fn use_threads(&mut self, threads: usize, crew: Crew) {
        self.threads = Threads {
            count: threads.clamp(1, MAX_THREADS),
            crew,
        };
    }

    /// How far it is.
    #[must_use]
    pub fn progress(&self) -> ImportProgress {
        let start = self.bytes.len();
        let (step, done, total) = match &self.phase {
            Phase::Verify(_, at) => (ImportStep::Verify, *at, start),
            Phase::Read | Phase::Failed => (ImportStep::Read, self.cards.len(), self.count),
            Phase::Check(c) => (ImportStep::Check, c.hashes.len(), self.count),
            Phase::Try(c) => (
                ImportStep::Try,
                self.count.saturating_sub(c.tries.len()),
                self.count,
            ),
            Phase::Finish(_) | Phase::Known => (ImportStep::Finish, 0, self.count),
            Phase::Done(_) => (ImportStep::Done, self.count, self.count),
        };
        ImportProgress {
            step,
            done,
            total,
            steps: if (self.receipt.as_ref()).is_some_and(|r| r.unchecked.is_empty()) {
                KNOWN_STEPS
            } else {
                ALL_STEPS
            },
        }
    }

    /// Goes on with the current step for up to `budget` cards, at least one, and never past its end.
    /// The work of one card can differ a lot.
    ///
    /// # Errors
    /// The first fault of the file. The import is over then.
    pub fn advance(&mut self, budget: usize) -> Result<ImportProgress, RegistrationIssue> {
        match self.run(budget.max(1)) {
            Ok(()) => Ok(self.progress()),
            Err(e) => {
                self.phase = Phase::Failed;
                self.bytes = Vec::new();
                Err(e)
            }
        }
    }

    fn run(&mut self, budget: usize) -> Result<(), RegistrationIssue> {
        self.phase = match std::mem::replace(&mut self.phase, Phase::Failed) {
            Phase::Verify(mut hash, at) => {
                let end = budget
                    .saturating_mul(BYTES_PER_CARD)
                    .saturating_add(at)
                    .min(self.bytes.len());
                hash.update(&self.bytes[at..end]);
                if end < self.bytes.len() {
                    Phase::Verify(hash, end)
                } else if *hash.finish().as_bytes() == self.digest {
                    self.header().map_err(broken)?;
                    Phase::Read
                } else {
                    return Err(broken("database digest or signature mismatch".into()));
                }
            }
            Phase::Read => {
                self.records(budget).map_err(broken)?;
                if self.at < self.bytes.len() {
                    Phase::Read
                } else {
                    self.bytes = Vec::new();
                    self.at = 0;
                    let cards = std::mem::take(&mut self.cards);
                    self.count = cards.len();
                    match &self.receipt {
                        None => {
                            self.header
                                .confirm(&cards, &self.leaves, &self.aside)
                                .map_err(broken)?;
                            self.leaves = Vec::new();
                            Phase::Check(Box::new(Checks::new(cards)))
                        }
                        Some(receipt) if receipt.unchecked.is_empty() => {
                            self.cards = cards;
                            Phase::Known
                        }
                        Some(receipt) => {
                            // What another card does can depend on a changed one.
                            let (new, known): (Vec<_>, _) = cards.into_iter().partition(|d| {
                                receipt.unchecked.contains(&d.card_def_id)
                                    || d.digital_only
                                    || crate::support::smoke::named_cards(d).next().is_some()
                            });
                            self.count = new.len();
                            let mut faults = receipt.faults.clone();
                            new.iter().for_each(|d| {
                                faults.remove(&d.card_def_id);
                            });
                            let mut checks = Checks::new(new);
                            checks.trust(known, faults);
                            Phase::Check(Box::new(checks))
                        }
                    }
                }
            }
            Phase::Check(mut checks) => {
                if checks.check(&self.header, budget, self.threads)? {
                    Phase::Check(checks)
                } else {
                    Phase::Try(checks)
                }
            }
            Phase::Try(mut checks) => {
                if checks.attempt(budget, self.threads)? {
                    Phase::Try(checks)
                } else {
                    Phase::Finish(checks)
                }
            }
            Phase::Finish(checks) => {
                let (engine, aside) = checks.conclude()?;
                self.aside.extend(aside);
                self.count = engine.cards.len();
                Phase::Done(Box::new(engine))
            }
            Phase::Known => {
                let mut engine = RulesEngine::new();
                engine.cards = std::mem::take(&mut self.cards)
                    .into_iter()
                    .map(|d| (d.card_def_id.clone(), d))
                    .collect();
                if let Some(receipt) = &self.receipt {
                    engine.evidence.faults.clone_from(&receipt.faults);
                }
                Phase::Done(Box::new(engine))
            }
            Phase::Done(engine) => Phase::Done(engine),
            Phase::Failed => return Err(broken("the import has ended".into())),
        };
        Ok(())
    }

    fn header(&mut self) -> Result<(), String> {
        let mut input = &self.bytes[self.at..];
        self.header = Header::read(field(&mut input, MAX_DATABASE_BYTES)?)?;
        self.count = checked(usize::try_from(self.header.total()))?.min(MAX_CARDS);
        // Behavioral evidence is always run again.
        if !self.header.tests.is_empty() || !self.header.stale.is_empty() {
            self.receipt = None;
        }
        self.at = self.bytes.len() - input.len();
        Ok(())
    }

    fn records(&mut self, budget: usize) -> Result<(), String> {
        let mut input = &self.bytes[self.at..];
        let mut rows = Vec::new();
        while rows.len() < budget && !input.is_empty() {
            rows.push(field(&mut input, MAX_ROW)?);
        }
        if self.cards.len().saturating_add(rows.len()) > MAX_CARDS {
            return Err("too many definitions".into());
        }
        let receipt = self.receipt.as_ref();
        let found = each(self.threads, &rows, |bytes| {
            let Some(receipt) = receipt else {
                return Ok((Row::read(bytes)?, Some(leaf_digest(bytes))));
            };
            // The digest shows that these are the bytes that passed the check.
            if let Ok(card) = serde_json::from_slice::<CardDefinitionDSL>(bytes)
                && !receipt.aside.contains_key(&card.card_def_id)
                && !receipt.unchecked.contains(&card.card_def_id)
            {
                let row = Row {
                    id: card.card_def_id.clone(),
                    card: Some(card),
                    aside: None,
                };
                return Ok((row, None));
            }
            let row = Row::read(bytes)?;
            Ok::<_, String>(match receipt.aside.get(&row.id) {
                Some(why) => (Row::set_aside(bytes, why.clone())?, None),
                None => (row, None),
            })
        });
        for found in found {
            let (row, leaf) = found?;
            follows(&row.id, &self.last)?;
            if let Some(leaf) = leaf {
                self.leaves.push((Label::name(&row.id), leaf));
            }
            self.last.clone_from(&row.id);
            row.sort_into(&mut self.cards, &mut self.aside);
        }
        self.at = self.bytes.len() - input.len();
        Ok(())
    }

    /// The checked database and the receipt for the next import of the same file, or nothing if
    /// the import isn't done. A file with overrides or behavioral suites gets no receipt.
    #[must_use]
    pub fn finish(self) -> Option<(CardDatabaseArtifact, Option<String>)> {
        let Phase::Done(engine) = self.phase else {
            return None;
        };
        let RulesEngine {
            cards, evidence, ..
        } = *engine;
        let plain = self.header.tests.is_empty()
            && self.header.stale.is_empty()
            && cards
                .values()
                .all(|d| d.source.origin != fineprint_dsl::card::Origin::ClientOverride);
        let receipt = plain.then(|| Receipt {
            engine: ENGINE.to_owned(),
            file: Digest::from_bytes(self.digest).to_hex(),
            faults: evidence.faults.clone(),
            aside: self.aside.clone(),
            unchecked: BTreeSet::new(),
        });
        let mut sets = self.header.sets;
        sets.retain(|id, _| cards.contains_key(id));
        let checked = CheckedDatabase {
            sets,
            cards: cards.into_values().collect(),
            evidence,
            aside: self.aside,
        };
        Some((
            CardDatabaseArtifact::Checked(Box::new(checked)),
            receipt.and_then(|r| serde_json::to_string(&r).ok()),
        ))
    }
}

impl CompiledDatabase {
    /// Every check of [`DatabaseImport`] after reading, in one go.
    pub(in crate::api) fn check(self) -> Result<CheckedDatabase, RegistrationIssue> {
        let header = Header::from(self.manifest);
        let mut aside = self.aside;
        let mut checks = Checks::new(self.cards);
        while checks.check(&header, 256, ALONE)? {}
        while checks.attempt(256, ALONE)? {}
        let (engine, late) = checks.conclude()?;
        aside.extend(late);
        let RulesEngine {
            cards, evidence, ..
        } = engine;
        Ok(CheckedDatabase {
            sets: header.sets,
            cards: cards.into_values().collect(),
            evidence,
            aside,
        })
    }
}
