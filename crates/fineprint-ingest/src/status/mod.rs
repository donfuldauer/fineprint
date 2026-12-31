// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Stages 6–8. Reparse every import, compare source fingerprints and run
//! engine-owned smoke and behavioral tests against the effective database.

mod directory;
mod parse;
#[cfg(test)]
mod tests;

use crate::{
    grammar::Grammar,
    import::{
        normalize::{NormalizedCardRecord, face_hash, rules_text_hash},
        recompute::cost_mana_value,
    },
};
pub use directory::Overrides;
use directory::{Entry, Payload, Selector};
use fineprint_core::{
    api::{IRulesEngine, RegistrationReport, RulesEngine},
    support::{CardOverride, Change},
};
use fineprint_dsl::{
    card::{CardDefinitionDSL, Origin, SupportStatus},
    lint::{LintContext, SourceCharacteristics, SourceFaceCharacteristics, lint_definition},
};
use std::collections::BTreeMap;

/// Source delta for an earlier parser definition or stale override.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeDiff {
    /// Source hash of the invalidated definition.
    pub previous_hash: String,
    /// Source hash of the current import.
    pub current_hash: String,
    /// Current per-face fingerprints in layout order.
    pub face_hashes: Vec<String>,
    /// Which face characteristics changed, when the previous definition is available.
    pub fields: Vec<String>,
    /// The client submission needs review.
    pub stale_override: bool,
}

/// Deterministic build output in source ID order.
#[derive(Default, Debug)]
pub struct Build {
    /// Effective definitions after validation and engine execution.
    pub definitions: BTreeMap<String, CardDefinitionDSL>,
    /// Per-record import, lint, override, smoke and behavioral diagnostics.
    pub issues: BTreeMap<String, Vec<String>>,
    /// Source changes with both fingerprints.
    pub changes: BTreeMap<String, ChangeDiff>,
    /// Passing suites for reproducing verification.
    pub behavioral_tests: BTreeMap<String, Vec<Vec<u8>>>,
}

impl Build {
    fn issue(&mut self, id: &str, message: String) {
        self.issues.entry(id.into()).or_default().push(message);
    }
    fn rejected(&mut self, report: RegistrationReport) {
        for err in report.rejected {
            self.issue(&err.card_def_id, err.reason);
        }
    }

    fn compare(
        &mut self,
        record: &NormalizedCardRecord,
        new: &CardDefinitionDSL,
        old: Option<&CardDefinitionDSL>,
        entry: Option<&Entry>,
    ) {
        let id = &new.card_def_id;
        let current = &new.source.rules_text_hash;
        let stale = entry.filter(|e| e.hash != *current && !matches!(e.payload, Payload::Tests));
        let earlier = stale
            .map(|e| &e.hash)
            .or_else(|| old.map(|d| &d.source.rules_text_hash));
        let Some(earlier) = earlier.filter(|h| *h != current) else {
            return;
        };
        let mut fields = vec![];
        if let Some(old) = old.filter(|d| d.source.rules_text_hash == *earlier) {
            if old.faces.len() != new.faces.len() {
                fields.push("faces".into());
            }
            for (i, (a, b)) in old.faces.iter().zip(&new.faces).enumerate() {
                for (field, changed) in [
                    ("rules_text", a.text != b.text),
                    ("mana_cost", a.mana_cost != b.mana_cost),
                    (
                        "type_line",
                        a.card_types != b.card_types
                            || a.supertypes != b.supertypes
                            || a.subtypes != b.subtypes,
                    ),
                    ("power", a.power != b.power),
                    ("toughness", a.toughness != b.toughness),
                    ("loyalty", a.loyalty != b.loyalty),
                    ("defense", a.defense != b.defense),
                ] {
                    if changed {
                        fields.push(format!("faces[{i}].{field}"));
                    }
                }
            }
        }
        self.changes.insert(
            id.clone(),
            ChangeDiff {
                previous_hash: earlier.clone(),
                current_hash: current.clone(),
                stale_override: stale.is_some(),
                fields,
                face_hashes: record.faces.iter().map(|f| face_hash(f).to_hex()).collect(),
            },
        );
        self.issue(
            id,
            format!(
                "{}: {earlier} -> {current}",
                if stale.is_some() {
                    "stale override"
                } else {
                    "reparsed"
                }
            ),
        );
    }
}

fn lint(d: &CardDefinitionDSL, ctx: &LintContext) -> Result<(), String> {
    let report = lint_definition(d, ctx);
    if !report.has_errors() {
        return Ok(());
    }
    Err(report
        .errors()
        .map(|e| format!("{} {}: {}", e.id, e.location.path, e.message))
        .collect::<Vec<_>>()
        .join(", "))
}

fn replacement(
    parsed: &parse::Parsed,
    entry: &Entry,
    ctx: &LintContext,
) -> Result<CardOverride, String> {
    let base = &parsed.definition;
    let stale = entry.hash != base.source.rules_text_hash;
    if parsed.unknown_keyword {
        return Err("keyword macro required".into());
    }
    let mut candidate = match &entry.payload {
        Payload::Tests => return Err("expected a definition or ability".into()),
        Payload::Full(d) => {
            d.verify_hash().map_err(|e| e.to_string())?;
            if !stale && d.color_identity != base.color_identity {
                return Err("FPL-COLOR-IDENTITY: override differs from source identity".into());
            }
            if !stale
                && (d.faces.len() != base.faces.len()
                    || d.faces
                        .iter()
                        .zip(&base.faces)
                        .any(|(a, b)| a.text != b.text))
            {
                return Err("override must cover the source token stream".into());
            }
            d.as_ref().clone()
        }
        Payload::Ability(selector, ability) => {
            let mut d = base.clone();
            if stale {
                // A stale span cannot safely index the current text. Retain the
                // parser output and the client's key for manual reconciliation.
                d.known_gaps
                    .get_or_insert_default()
                    .push("stale ability override".into());
            } else {
                let mut matches = d
                    .faces
                    .iter_mut()
                    .enumerate()
                    .flat_map(|(i, f)| f.abilities.iter_mut().map(move |a| (i, a)))
                    .filter(|(i, a)| match selector {
                        Selector::Id(id) => a.base().ability_id == *id,
                        Selector::Span(face, span) => {
                            face == i && a.base().text_span == Some(*span)
                        }
                    });
                if let Some((_, slot)) = matches.next() {
                    if matches.next().is_some() {
                        return Err("ambiguous ability".into());
                    }
                    *slot = ability.as_ref().clone();
                } else if let Selector::Span(i, span) = selector {
                    let (_, _, gap) = parsed
                        .missing
                        .iter()
                        .find(|(face, bounds, _)| i == face && span == bounds)
                        .ok_or("unknown ability span")?;
                    if ability.base().text_span != Some(*span) {
                        return Err("replacement span mismatch".into());
                    }
                    let nodes = &mut d.faces[*i].abilities;
                    let pos = nodes.partition_point(|a| a.base().text_span < Some(*span));
                    nodes.insert(pos, ability.as_ref().clone());
                    if let Some(gaps) = &mut d.known_gaps {
                        gaps.retain(|g| g != gap);
                        if gaps.is_empty() {
                            d.known_gaps = None;
                        }
                    }
                } else {
                    return Err("unknown ability id".into());
                }
            }
            d
        }
    };
    candidate.source.rules_text_hash = entry.hash.clone();
    candidate.source.origin = Origin::ClientOverride;
    candidate.source.override_source = entry.source.clone();
    candidate.source.parser_version = None;
    candidate.source.verified_by = None;
    candidate.support_status =
        if stale || candidate.known_gaps.as_ref().is_some_and(|g| !g.is_empty()) {
            SupportStatus::Partial
        } else {
            SupportStatus::AutoParsed
        };
    let candidate = candidate.seal().map_err(|e| e.to_string())?;
    if !stale {
        lint(&candidate, ctx)?;
    }
    Ok(CardOverride {
        source_id: base.card_def_id.clone(),
        rules_text_hash: entry.hash.clone(),
        override_source: entry.source.clone(),
        change: Change::Definition(Box::new(candidate)),
        tests: vec![],
    })
}

/// Build the effective database. Previous definitions are never trusted as
/// evidence. An explicit submission supersedes a retained client definition.
/// Tests run only after all accepted overrides are visible to interactions.
///
/// # Errors
/// Rejects duplicate source IDs, ambiguous stale submissions and sealing failures.
/// Per-card validation failures are recorded in [`Build::issues`].
pub fn build(
    records: &[NormalizedCardRecord],
    grammar: &Grammar<'_>,
    overrides: &Overrides,
    previous: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<Build, String> {
    let sorted = records
        .iter()
        .map(|r| (r.card_def_id.clone(), r))
        .collect::<BTreeMap<_, _>>();
    if sorted.len() != records.len() {
        return Err("duplicate source_id".into());
    }
    let meld_ids = parse::meld_ids(records);
    let grammar = grammar.with_catalog(records);
    let mut out = Build::default();
    let mut ctx = LintContext {
        known_token_ids: Some(sorted.keys().cloned().collect()),
        source: None,
    };
    let mut definitions = vec![];
    let mut changes = vec![];
    let mut tests = vec![];
    for (id, record) in &sorted {
        let mut parsed = match parse::candidate(record, &meld_ids, &grammar) {
            Ok(p) => p,
            Err(reason) => {
                out.issue(id, reason);
                continue;
            }
        };
        parse::attach_meld_result(&mut parsed, record, records, &meld_ids, &grammar);
        let old = previous.get(id);
        let hash = &parsed.definition.source.rules_text_hash;
        let explicit = overrides.lookup(id, hash)?;
        let retained = old
            .filter(|d| d.source.origin == Origin::ClientOverride && d.card_def_id == *id)
            .filter(|_| {
                explicit.is_none_or(|e| matches!(e.payload, Payload::Tests) || e.hash != *hash)
            })
            .filter(|d| {
                explicit.is_none_or(|e| {
                    matches!(e.payload, Payload::Tests) || d.source.rules_text_hash == *hash
                })
            })
            .map(|d| Entry {
                hash: d.source.rules_text_hash.clone(),
                source: d.source.override_source.clone(),
                payload: Payload::Full(Box::new(d.clone())),
                tests: vec![],
            });
        let entry = retained.as_ref().or(explicit);
        out.compare(
            record,
            &parsed.definition,
            old.or_else(|| match &entry?.payload {
                Payload::Full(d) => Some(d.as_ref()),
                _ => None,
            }),
            entry,
        );
        ctx.source = Some(SourceCharacteristics {
            faces: record
                .faces
                .iter()
                .map(|f| SourceFaceCharacteristics {
                    // Compare in the same zone as the characteristics lint. Split
                    // halves share the sum, transform and flip share the front cost.
                    mana_value: u32::try_from(match record.layout.as_str() {
                        "split" | "transform" | "flip" => record.mana_value,
                        _ => cost_mana_value(f.mana_cost.as_ref()),
                    })
                    .ok(),
                    colors: f.colors,
                })
                .collect(),
            color_identity: record.source_color_identity,
        });
        let mut valid = true;
        if let Some(e) = entry.filter(|e| !matches!(e.payload, Payload::Tests)) {
            match replacement(&parsed, e, &ctx) {
                Ok(change) => changes.push(change),
                Err(reason) => {
                    valid = false;
                    out.issue(id, reason);
                }
            }
        }
        if let Some(e) = explicit.filter(|e| valid && !e.tests.is_empty()) {
            tests.push(CardOverride {
                source_id: id.clone(),
                rules_text_hash: e.hash.clone(),
                override_source: None,
                change: Change::TestsOnly,
                tests: e.tests.clone(),
            });
        }
        if let Err(reason) = lint(&parsed.definition, &ctx) {
            parsed.definition.support_status = SupportStatus::Unsupported;
            out.issue(id, reason);
        }
        let mut bare = parsed.definition.clone();
        definitions.push(match parsed.definition.seal() {
            Ok(definition) => definition,
            // REQ-ING-008. A card whose abilities can't be stored is set aside alone, without them.
            Err(reason) => {
                out.issue(id, reason.to_string());
                bare.faces.iter_mut().for_each(|f| f.abilities.clear());
                bare.support_status = SupportStatus::Unsupported;
                bare.seal().map_err(|e| e.to_string())?
            }
        });
    }
    let mut engine = RulesEngine::new();
    out.rejected(engine.register_card_definitions(definitions));
    let results = engine.register_card_overrides(changes);
    let refused = results
        .rejected
        .iter()
        .map(|r| r.card_def_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    tests.retain(|t| !refused.contains(t.source_id.as_str()));
    out.rejected(results);
    out.rejected(engine.register_card_overrides(tests));
    for entry in engine.get_card_support_report() {
        for reason in entry.faults {
            out.issue(&entry.card_def_id, reason);
        }
    }
    for id in sorted.keys() {
        if let Some(d) = engine.card_definition(id) {
            if d.support_status == SupportStatus::Verified
                && let Some(e) = overrides.lookup(id, &d.source.rules_text_hash)?
            {
                out.behavioral_tests.insert(id.clone(), e.tests.clone());
            }
            out.definitions.insert(id.clone(), d.clone());
        }
    }
    Ok(out)
}
