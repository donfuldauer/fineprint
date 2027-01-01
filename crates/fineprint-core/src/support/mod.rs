// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Engine-owned evidence for client overrides (REQ-ING-007, 008, 010, 016).
//! Tests pin the sealed definition *before* promotion. This avoids a cycle between the
//! definition hash, scenario bytes and the hashes in `verifiedBy`.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::sha256;
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL, Origin, SupportStatus};
use fineprint_dsl::lint::{LintContext, LintId, LintReport, lint_definition};
use fineprint_dsl::text::TextToken;
use serde::{Deserialize, Serialize};

use crate::api::{RegistrationIssue, RegistrationReport, RulesEngine};
use crate::format::RULES_BASELINE;
use crate::scenario::{Assertion, CharacteristicsExpect, StateHost, parse_scenario, run_scenario};

pub mod smoke;
#[cfg(test)]
mod tests;

/// Which ability of the registered definition to replace.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Selector {
    /// Unique ability id.
    Id(String),
    /// Face index and inclusive token interval.
    Span(usize, (u32, u32)),
}

/// Override payload. Tests can also be submitted without changing the card.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Change {
    /// A complete sealed replacement.
    Definition(Box<CardDefinitionDSL>),
    /// Replace exactly one existing ability, keeping all others.
    Ability(Selector, Box<AbilityAST>),
    /// Replace all prior behavioral evidence for the current definition.
    TestsOnly,
}

/// An untrusted client submission keyed by the source id and the source text hash.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardOverride {
    /// The registered cardDefId (= source_id).
    pub source_id: String,
    /// The hash the client worked against.
    pub rules_text_hash: String,
    /// Optional client provenance.
    pub override_source: Option<String>,
    /// Changes to apply before testing.
    pub change: Change,
    /// Complete replacement suite of raw UTF-8 .pzl documents.
    pub tests: Vec<Vec<u8>>,
}

/// Uncovered tokens in one face.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Residue {
    /// Zero-based face.
    pub face: usize,
    /// Inclusive token interval.
    pub text_span: (u32, u32),
    /// The uncovered text tokens.
    pub tokens: Vec<TextToken>,
    /// Zero-based line of the face on which the span starts.
    pub line: usize,
    /// The whole printed lines that the span touches, joined by line breaks, with the face's own
    /// name. Reminder text isn't included.
    pub text: String,
}

/// A support gap. Join with deck issues on `cardDefId`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportEntry {
    /// Registered source id.
    pub card_def_id: String,
    /// Engine-assigned status.
    pub status: SupportStatus,
    /// Missing clauses.
    pub known_gaps: Vec<String>,
    /// Uncovered token spans.
    pub residue: Vec<Residue>,
    /// Lint ids and locations.
    pub lints: Vec<String>,
    /// Smoke-test or behavioral failure messages.
    pub faults: Vec<String>,
    /// An override targets an earlier rules text hash.
    pub stale: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Evidence {
    // The unpromoted definitions used by behavioral scenarios.
    bases: BTreeMap<String, CardDefinitionDSL>,
    dependencies: BTreeMap<String, BTreeSet<String>>,
    pub(crate) faults: BTreeMap<String, Vec<String>>,
    stale: BTreeMap<String, String>,
}

fn lint_context(cards: &BTreeMap<String, CardDefinitionDSL>) -> LintContext {
    LintContext {
        known_token_ids: Some(cards.keys().cloned().collect()),
        source: None,
    }
}

/// The lints of a definition, with the uncovered text of an unsupported one too.
fn gaps(d: &CardDefinitionDSL, ctx: &LintContext) -> LintReport {
    if d.support_status != SupportStatus::Unsupported {
        return lint_definition(d, ctx);
    }
    let mut check = d.clone();
    check.support_status = SupportStatus::Partial;
    lint_definition(&check, ctx)
}

fn residue(d: &CardDefinitionDSL, report: &LintReport) -> Vec<Residue> {
    report
        .with_id(LintId::TEXT_COVERAGE)
        .filter_map(|l| {
            let face = l.location.face_index?;
            let text_span = l.location.text_span?;
            let printed = d.faces.get(face)?;
            let (first, last) = (text_span.0 as usize, text_span.1 as usize);
            let tokens = printed.text.tokens().get(first..=last)?.to_vec();
            let lines = printed.text.lines();
            let line = lines.iter().position(|l| l.contains(&first))?;
            let text: Vec<_> = lines[line..]
                .iter()
                .take_while(|l| l.start <= last)
                .map(|l| printed.text.render(l.clone(), &printed.name))
                .collect();
            Some(Residue {
                face,
                text_span,
                tokens,
                line,
                text: text.join("\n"),
            })
        })
        .collect()
}

/// The first printed line that no ability of the definition covers.
pub(crate) fn unread_line(d: &CardDefinitionDSL) -> Option<String> {
    let first = residue(d, &gaps(d, &LintContext::default()))
        .into_iter()
        .next()?;
    first.text.lines().next().map(str::to_owned)
}

// Subjects with rules text must have an assertion about their abilities.
// A vanilla subject can instead be tested via its evaluated printed characteristics.
fn tests_subject(def: &CardDefinitionDSL, expect: &CharacteristicsExpect) -> bool {
    if def.faces.iter().any(|f| !f.abilities.is_empty()) {
        return expect
            .abilities
            .as_ref()
            .is_some_and(|keys| !keys.is_empty());
    }
    expect.power.is_some()
        || expect.toughness.is_some()
        || expect.types.is_some()
        || expect.mana_value.is_some()
        || expect.colors.is_some()
        || expect.subtypes.is_some()
        || expect.supertypes.is_some()
}

impl RulesEngine {
    /// Preserve a client override across parser imports. A different text hash
    /// invalidates every old test, including interaction scenarios.
    pub(crate) fn refresh_override(&mut self, parsed: &CardDefinitionDSL) -> Result<(), String> {
        let id = &parsed.card_def_id;
        let old = self.cards.get(id).ok_or("unknown override")?;
        let hash = &parsed.source.rules_text_hash;
        if old.source.rules_text_hash == *hash && !self.evidence.stale.contains_key(id) {
            return Ok(());
        }
        let mut current = old.clone();
        current.support_status = SupportStatus::Partial;
        current.source.verified_by = None;
        let current = current.seal().map_err(|e| e.to_string())?;
        self.invalidate_dependents(id);
        self.evidence.stale.insert(id.clone(), hash.clone());
        self.evidence.dependencies.remove(id);
        self.evidence.bases.insert(id.clone(), current.clone());
        self.cards.insert(id.clone(), current);
        Ok(())
    }

    /// A parser definition with a failed smoke test stays visible to the client,
    /// but cannot enter a normal deck.
    pub(crate) fn register_parsed(
        &mut self,
        mut d: CardDefinitionDSL,
        trial: Option<Result<(), String>>,
    ) -> Result<(), String> {
        let trial = trial.unwrap_or_else(|| smoke::run_with_registry(&d, &self.cards));
        if let Err(reason) = trial {
            d.support_status = SupportStatus::Unsupported;
            d = d.seal().map_err(|e| e.to_string())?;
            self.evidence
                .faults
                .insert(d.card_def_id.clone(), vec![reason]);
        }
        self.cards.insert(d.card_def_id.clone(), d);
        Ok(())
    }

    /// The current effective definition, including the engine's evidence.
    #[must_use]
    pub fn card_definition(&self, id: &str) -> Option<&CardDefinitionDSL> {
        self.cards.get(id)
    }

    /// All current effective definitions in cardDefId order.
    pub fn card_definitions(&self) -> impl Iterator<Item = &CardDefinitionDSL> {
        self.cards.values()
    }

    /// `getCardSupportReport`: all non-VERIFIED cards in cardDefId order.
    #[must_use]
    pub fn get_card_support_report(&self) -> Vec<SupportEntry> {
        let ctx = lint_context(&self.cards);
        self.cards
            .values()
            .filter_map(|d| self.support_entry(d, &ctx))
            .collect()
    }

    /// The entry of one card in [`RulesEngine::get_card_support_report`].
    #[must_use]
    pub fn card_support(&self, id: &str) -> Option<SupportEntry> {
        self.support_entry(self.cards.get(id)?, &lint_context(&self.cards))
    }

    fn support_entry(&self, d: &CardDefinitionDSL, ctx: &LintContext) -> Option<SupportEntry> {
        if d.support_status == SupportStatus::Verified {
            return None;
        }
        let id = &d.card_def_id;
        let report = gaps(d, ctx);
        Some(SupportEntry {
            card_def_id: id.clone(),
            status: d.support_status,
            known_gaps: d.known_gaps.clone().unwrap_or_default(),
            residue: residue(d, &report),
            lints: report
                .errors()
                .map(|l| format!("{} {}", l.id, l.location.path))
                .collect(),
            faults: self.evidence.faults.get(id).cloned().unwrap_or_default(),
            stale: self.evidence.stale.contains_key(id),
        })
    }

    /// `registerCardOverrides`. Submissions are applied in order. A rejected change
    /// preserves the old definition. Failing behavioral tests revoke promotion but do
    /// not discard an otherwise valid override.
    pub fn register_card_overrides(&mut self, changes: Vec<CardOverride>) -> RegistrationReport {
        let mut accepted = Vec::new();
        let mut rejected = Vec::new();
        let ctx = lint_context(&self.cards);
        for change in changes {
            let id = change.source_id.clone();
            match self.submit_override(change, &ctx) {
                Ok(()) => accepted.push(id),
                Err(reason) => rejected.push(RegistrationIssue {
                    card_def_id: id,
                    reason,
                }),
            }
        }
        RegistrationReport {
            accepted,
            rejected,
            coverage: self.coverage(),
        }
    }

    fn submit_override(&mut self, change: CardOverride, ctx: &LintContext) -> Result<(), String> {
        let id = change.source_id;
        let current = self.cards.get(&id).ok_or("unknown source_id")?;
        if change.rules_text_hash.len() != 64
            || !change
                .rules_text_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid rulesTextHash".into());
        }
        let current_hash = self
            .evidence
            .stale
            .get(&id)
            .unwrap_or(&current.source.rules_text_hash)
            .clone();
        let stale = change.rules_text_hash != current_hash;
        let tests_only = matches!(change.change, Change::TestsOnly);
        if tests_only
            && (stale
                || self.evidence.stale.contains_key(&id)
                || current.support_status == SupportStatus::Unsupported)
        {
            return Err("tests require a current usable definition".into());
        }
        let mut candidate = match change.change {
            Change::Definition(def) => {
                def.verify_for_registration()
                    .map_err(|e| format!("FPL-SCHEMA: {e}"))?;
                if def.card_def_id != id || def.source.rules_text_hash != change.rules_text_hash {
                    return Err("override key mismatch".into());
                }
                *def
            }
            Change::Ability(selector, replacement) => {
                let mut d = current.clone();
                let mut matches = d
                    .faces
                    .iter_mut()
                    .enumerate()
                    .flat_map(|(i, f)| f.abilities.iter_mut().map(move |a| (i, a)))
                    .filter(|(i, a)| match &selector {
                        Selector::Id(key) => a.base().ability_id == *key,
                        Selector::Span(face, span) => {
                            i == face && a.base().text_span == Some(*span)
                        }
                    });
                let (_, slot) = matches.next().ok_or("ability not found")?;
                if matches.next().is_some() {
                    return Err("ambiguous ability".into());
                }
                *slot = *replacement;
                d
            }
            Change::TestsOnly => self.evidence.bases.get(&id).unwrap_or(current).clone(),
        };
        if !tests_only {
            candidate.source.origin = Origin::ClientOverride;
            candidate.source.override_source = change.override_source;
            candidate.source.parser_version = None;
            candidate.source.rules_text_hash = change.rules_text_hash;
            candidate.support_status =
                if stale || candidate.known_gaps.as_ref().is_some_and(|g| !g.is_empty()) {
                    SupportStatus::Partial
                } else {
                    SupportStatus::AutoParsed
                };
        }
        candidate.source.verified_by = None;
        candidate.source.rules_baseline = RULES_BASELINE.into();
        let candidate = candidate.seal().map_err(|e| format!("FPL-SCHEMA: {e}"))?;
        let report = lint_definition(&candidate, ctx);
        if report.has_errors() {
            return Err(report
                .errors()
                .map(|l| format!("{} {}: {}", l.id, l.location.path, l.message))
                .collect::<Vec<_>>()
                .join(", "));
        }
        smoke::run_with_registry(&candidate, &self.cards)?;
        let mut effective = candidate.clone();
        let mut faults = Vec::new();
        let mut dependencies = BTreeSet::new();
        if candidate.support_status == SupportStatus::AutoParsed && !change.tests.is_empty() {
            match self.run_tests(&candidate, &change.tests, &mut dependencies) {
                Ok(hashes) => {
                    effective.support_status = SupportStatus::Verified;
                    effective.source.verified_by = Some(hashes);
                    effective = effective.seal().map_err(|e| e.to_string())?;
                }
                Err(reason) => faults.push(reason),
            }
        }
        if self
            .evidence
            .bases
            .get(&id)
            .unwrap_or(current)
            .definition_hash
            != candidate.definition_hash
        {
            self.invalidate_dependents(&id);
        }
        if stale {
            self.evidence.stale.insert(id.clone(), current_hash);
        } else {
            self.evidence.stale.remove(&id);
        }
        self.evidence.faults.insert(id.clone(), faults);
        self.evidence.dependencies.insert(id.clone(), dependencies);
        self.evidence.bases.insert(id.clone(), candidate);
        self.cards.insert(id, effective);
        Ok(())
    }

    fn invalidate_dependents(&mut self, id: &str) {
        for (other, refs) in &self.evidence.dependencies {
            if refs.contains(id)
                && let Some(base) = self.evidence.bases.get(other)
            {
                self.cards.insert(other.clone(), base.clone());
                self.evidence.faults.insert(
                    other.clone(),
                    vec!["interaction card changed; resubmit tests".into()],
                );
            }
        }
    }

    fn run_tests(
        &self,
        d: &CardDefinitionDSL,
        tests: &[Vec<u8>],
        dependencies: &mut BTreeSet<String>,
    ) -> Result<Vec<String>, String> {
        if tests.len() > 256 {
            return Err("too many behavioral tests".into());
        }
        let mut hashes = BTreeSet::new();
        for bytes in tests {
            let s = parse_scenario(bytes).map_err(|e| e.to_string())?;
            if s.setup.format == smoke::FORMAT {
                return Err(
                    "generated smoke scenarios cannot establish behavioral evidence".into(),
                );
            }
            if s.setup.rules_baseline != RULES_BASELINE {
                return Err("wrong rules baseline".into());
            }
            // A spell must change an observed result. Run the script again with
            // identical setup, targets and routing, suppressing only the subject's
            // instructions. A passing control exposes vacuous assertions.
            let spell = d
                .faces
                .iter()
                .flat_map(|f| &f.abilities)
                .any(|a| matches!(a, AbilityAST::Spell(_)));
            if spell && !matches!(&s.setup.stack[..],[entry] if entry.card==d.card_def_id) {
                return Err("put the subject spell alone on the stack".into());
            }
            let mut host = if spell {
                StateHost::for_spell_test(false)
            } else {
                StateHost::new()
            };
            let mut control = spell.then(|| StateHost::for_spell_test(true));
            for id in s.setup.card_database.definition_hashes.keys() {
                let card = if id == &d.card_def_id {
                    d
                } else {
                    dependencies.insert(id.clone());
                    self.evidence
                        .bases
                        .get(id)
                        .or_else(|| self.cards.get(id))
                        .ok_or("unknown interaction card")?
                };
                host.add_card(card.clone())?;
                if let Some(other) = &mut control {
                    other.add_card(card.clone())?;
                }
            }
            let objects = s.setup.objects();
            // An unrelated assertion, an empty expectation or a setup-only property
            // (e.g. controller) is not behavioral evidence for the subject.
            let subjects: BTreeSet<_> = objects
                .iter()
                .filter(|o| o.card == d.card_def_id)
                .map(|o| o.id.as_str())
                .collect();
            if !spell
                && !s.assertions.iter().any(|a| {
                    matches!(a,Assertion::Characteristics{object,expect,..}
                if subjects.contains(object.as_str()) && tests_subject(d,expect))
                })
            {
                return Err("missing subject-specific assertion".into());
            }
            let report = run_scenario(&s, &mut host);
            if !report.passed {
                return Err(report.to_text());
            }
            if let Some(mut other) = control {
                let baseline = run_scenario(&s, &mut other);
                if baseline.script_error.is_some() || baseline.outcomes.iter().all(|a| a.passed) {
                    return Err("no assertion distinguishes the spell effect from resolving without instructions".into());
                }
            }
            hashes.insert(sha256(bytes).to_hex());
        }
        Ok(hashes.into_iter().collect())
    }
}

/// CR 103.6b, 603.7. The same validation applies in registration
/// and in pregame. Legacy reveal-only markers carry no action.
pub(crate) fn opening_reveal(
    marker: &fineprint_dsl::ability::KeywordInstanceAST,
) -> Result<Option<fineprint_dsl::ability::TriggeredAbilityAST>, String> {
    use fineprint_dsl::ability::{StepId, Trigger};
    use fineprint_dsl::expr::{PlayerGroup, PlayerSelectorAST as Player, ReferenceAST};
    let Some(parameters) = marker.params.as_ref().filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let per_opponent = opening_per_opponent(marker);
    if parameters.len() != 1 + usize::from(per_opponent) {
        return Err("unsupported opening reveal parameters".into());
    }
    let value = parameters.get("delayed").ok_or("missing opening action")?;
    let AbilityAST::Triggered(mut t) =
        AbilityAST::deserialize(value).map_err(|error| format!("opening reveal: {error}"))?
    else {
        return Err("expected delayed opening trigger".into());
    };
    if t.targets.is_some()
        || t.modes.is_some()
        || t.limit.is_some()
        || t.intervening_if.is_some()
        || t.base.condition.is_some()
        || t.base.link_ids.is_some()
        || t.effect.is_empty()
        || !per_opponent
            && !matches!(
                &t.trigger,
                Trigger::PhaseStep {
                    step: StepId::Upkeep | StepId::PrecombatMain,
                    whose: Player::Ref(ReferenceAST::Controller)
                } | Trigger::PhaseStep {
                    step: StepId::Upkeep,
                    whose: Player::Players(PlayerGroup::AllPlayers)
                }
            )
    {
        return Err("unsupported opening trigger".into());
    }
    if per_opponent {
        // The subject is every opponent on the card, and the one opponent of each trigger here.
        let mut trigger = serde_json::to_value(&t.trigger).map_err(|e| e.to_string())?;
        let event = &mut trigger["event"];
        if event["kind"] != "CAST"
            || event["subject"] != serde_json::json!({"ref":"EACH_OPPONENT"})
            || event.get("filters").is_some_and(|f| !f.is_null())
        {
            return Err("unsupported opening trigger".into());
        }
        event["subject"] = serde_json::json!({"ref":"BOUND","var":OPENING_PLAYER});
        t.trigger = serde_json::from_value(trigger).map_err(|e| e.to_string())?;
    }
    Ok(Some(t))
}

/// The binding that holds the opponent of a trigger with `perOpponent`.
pub(crate) const OPENING_PLAYER: &str = "$openingPlayer";

/// Whether a revealed card creates one delayed trigger for each opponent.
pub(crate) fn opening_per_opponent(marker: &fineprint_dsl::ability::KeywordInstanceAST) -> bool {
    marker
        .params
        .as_ref()
        .and_then(|p| p.get("perOpponent"))
        .is_some_and(|v| *v == true)
}

/// CR 103.6a. The terms on which a card begins the game on the battlefield.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpeningEntry {
    /// The kind of the counter it enters with.
    pub counter: Option<String>,
    /// Whether its owner then exiles a card from their hand.
    pub exile: bool,
    /// Whether the starting player may not do it.
    pub not_starting: bool,
}

/// The parameters of `BEGIN_ON_BATTLEFIELD`: `counter`, `exileFromHand` and `notStarting`.
pub(crate) fn opening_entry(
    marker: &fineprint_dsl::ability::KeywordInstanceAST,
) -> Result<OpeningEntry, String> {
    let mut terms = OpeningEntry::default();
    for (key, value) in marker.params.iter().flatten() {
        match (key.as_str(), value.as_str(), value.as_bool()) {
            ("counter", Some(kind), _) if !kind.is_empty() => terms.counter = Some(kind.into()),
            ("exileFromHand", _, Some(yes)) => terms.exile = yes,
            ("notStarting", _, Some(yes)) => terms.not_starting = yes,
            _ => return Err(format!("unsupported opening action parameter {key}")),
        }
    }
    Ok(terms)
}
