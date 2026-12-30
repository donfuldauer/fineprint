// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Immutable client database interchange (REQ-ING-013/014). A digest covers
//! the complete payload, including both auxiliary evidence and the independent
//! Merkle root of the sorted definitions. No file access or signing keys here.

use fineprint_base::hash::{Digest, Label, leaf_digest, node_digest, sha256};
use fineprint_dsl::{
    canonical::to_canonical_vec,
    card::{CardDefinitionDSL, LayoutBehavior, Legality, SupportStatus},
    vocab::RulesVocabulary,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MAGIC: &[u8] = b"FPDB\x02";
/// Upper bound for v2 database input (bytes).
pub const MAX_DATABASE_BYTES: usize = 512 * 1024 * 1024;
const MAX_CARDS: usize = 200_000;
const MAX_ROW: usize = 4 * 1024 * 1024;
const MAX_SIGNATURE: usize = 8192;

/// Distinct set codes by cardDefId. A reprint is counted once per set.
pub type Printings = BTreeMap<String, BTreeSet<String>>;

/// Counts at each support level for a group of definitions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatusCounts {
    /// Cards with passing behavioral suites.
    pub verified: u64,
    /// Fully parsed and smoke-tested cards.
    pub auto_parsed: u64,
    /// Partly supported cards.
    pub partial: u64,
    /// Cards unavailable for ordinary play.
    pub unsupported: u64,
}

impl StatusCounts {
    fn add(&mut self, status: SupportStatus) {
        let bucket = match status {
            SupportStatus::Verified => &mut self.verified,
            SupportStatus::AutoParsed => &mut self.auto_parsed,
            SupportStatus::Partial => &mut self.partial,
            SupportStatus::Unsupported => &mut self.unsupported,
        };
        *bucket += 1;
    }
}

/// Additional native statistics (REQ-ING-013). The exact share is
/// `native_cards / definitions_scanned`; no floating point rounding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NativeBreakdown {
    /// Effective definitions examined.
    pub definitions_scanned: u64,
    /// Number of uses of each id@version, including repeated instructions.
    pub by_key: BTreeMap<String, u64>,
    /// Whether fewer than one in two hundred definitions use natives.
    pub meets_target: bool,
}

/// Deterministic client-local coverage. Contains card identifiers and gaps,
/// so this is *not* the aggregate-only report suitable for CI publication.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Breakdown {
    /// Status counts by format and legality.
    pub by_format: BTreeMap<String, BTreeMap<Legality, StatusCounts>>,
    /// Status counts by printing set.
    pub by_set: BTreeMap<String, StatusCounts>,
    /// Native instructions in the effective definitions.
    pub native_effects: u64,
    /// Number of definitions using at least one native instruction.
    pub native_cards: u64,
    /// Absent only on legacy manifests before coverage is recomputed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_usage: Option<NativeBreakdown>,
    /// The top 100 patterns and distinct blocked-card counts, highest first.
    pub residue: Vec<(String, u64)>,
    /// Known gaps by partially supported card.
    pub partial_cards: BTreeMap<String, Vec<String>>,
}

// Count the typed opcode at all instruction nesting levels. Native parameters
// are opaque and cannot themselves introduce more opcodes.
fn count_natives(v: &Value, usage: &mut crate::native::NativeUsage) {
    let mut pending = vec![v];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(a) => pending.extend(a),
            Value::Object(m) if m.get("op").and_then(Value::as_str) == Some("NATIVE_EFFECT") => {
                if let (Some(id), Some(version)) = (
                    m.get("id").and_then(Value::as_str),
                    m.get("version")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok()),
                ) {
                    usage.add(crate::native::NativeKey::new(id, version));
                }
            }
            Value::Object(m) => pending.extend(m.values()),
            _ => {}
        }
    }
}

fn pattern(gap: &str) -> String {
    let body = gap
        .split_once(": ")
        .filter(|(k, _)| k.starts_with('f') && k.contains('a'))
        .map_or(gap, |(_, b)| b);
    let mut out = String::new();
    let mut number = false;
    for c in body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
    {
        if c.is_ascii_digit() {
            if !number {
                out.push('#');
            }
            number = true;
        } else {
            number = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

impl Breakdown {
    /// Group the effective definitions, counting repeated gaps once per card.
    pub fn compute<'a>(
        cards: impl IntoIterator<Item = &'a CardDefinitionDSL>,
        sets: &Printings,
    ) -> Self {
        let mut out = Self::default();
        let mut natives = crate::native::NativeUsageSummary::default();
        let mut patterns = BTreeMap::<String, u64>::new();
        for card in cards {
            let id = &card.card_def_id;
            for (format, legality) in &card.legalities {
                out.by_format
                    .entry(format.clone())
                    .or_default()
                    .entry(*legality)
                    .or_default()
                    .add(card.support_status);
            }
            for set in sets.get(id).into_iter().flatten() {
                out.by_set
                    .entry(set.clone())
                    .or_default()
                    .add(card.support_status);
            }
            let mut usage = crate::native::NativeUsage::new();
            for face in &card.faces {
                if let Ok(json) = serde_json::to_value(&face.abilities) {
                    count_natives(&json, &mut usage);
                }
            }
            natives.record(&usage);
            let gaps = card.known_gaps.as_deref().unwrap_or_default();
            if card.support_status == SupportStatus::Partial {
                out.partial_cards.insert(id.clone(), gaps.to_vec());
            }
            if matches!(
                card.support_status,
                SupportStatus::Partial | SupportStatus::Unsupported
            ) {
                let distinct: BTreeSet<_> = gaps.iter().map(|s| pattern(s)).collect();
                for p in distinct.into_iter().filter(|p| !p.is_empty()) {
                    *patterns.entry(p).or_default() += 1;
                }
            }
        }
        out.native_effects = natives.uses().total();
        out.native_cards = natives.definitions_with_native();
        out.native_usage = Some(NativeBreakdown {
            definitions_scanned: natives.definitions_scanned(),
            by_key: natives
                .uses()
                .iter()
                .map(|(key, n)| (key.to_string(), n))
                .collect(),
            meets_target: natives.meets_target(),
        });
        out.residue = patterns.into_iter().collect();
        out.residue
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out.residue.truncate(100);
        out
    }
}

/// Versioned metadata for a compiled database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Lowercase SHA-256 Merkle root over all definitions.
    pub root: String,
    /// Vocabulary used to interpret the definitions.
    pub vocabulary: RulesVocabulary,
    /// Card ids identifying token definitions in the sorted record stream.
    pub tokens: Vec<String>,
    /// Printing metadata.
    pub sets: Printings,
    /// UTF-8 client behavioral evidence keyed by card id.
    pub tests: BTreeMap<String, Vec<String>>,
    /// Current source hashes for stale overrides.
    pub stale: BTreeMap<String, String>,
    /// Count of definitions at each support level.
    pub counts: StatusCounts,
    /// Detailed coverage.
    pub coverage: Breakdown,
}

fn checked<T>(r: Result<T, impl std::fmt::Display>) -> Result<T, String> {
    r.map_err(|e| e.to_string())
}

fn append(out: &mut Vec<u8>, bytes: &[u8], limit: usize) -> Result<(), String> {
    if bytes.len() > limit
        || out.len().saturating_add(bytes.len()).saturating_add(4) > MAX_DATABASE_BYTES
    {
        return Err("database field exceeds size bound".into());
    }
    out.extend(checked(u32::try_from(bytes.len()))?.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn take<'a>(input: &mut &'a [u8], size: usize) -> Result<&'a [u8], String> {
    let (bytes, tail) = input.split_at_checked(size).ok_or("truncated database")?;
    *input = tail;
    Ok(bytes)
}

fn field<'a>(input: &mut &'a [u8], limit: usize) -> Result<&'a [u8], String> {
    let n = u32::from_le_bytes(checked(take(input, 4)?.try_into())?) as usize;
    if n > limit {
        return Err("database field exceeds size bound".into());
    }
    take(input, n)
}

/// Immutable, structurally checked payload. Constructed by parsing a complete
/// artifact. Verification of card support happens later at engine registration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledDatabase {
    pub(super) manifest: Manifest,
    pub(super) cards: Vec<CardDefinitionDSL>,
}

impl CompiledDatabase {
    /// Borrow the validated coverage, tokens, vocabulary and evidence.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Definitions in increasing cardDefId order, including tokens.
    #[must_use]
    pub fn cards(&self) -> &[CardDefinitionDSL] {
        &self.cards
    }

    /// Build the unique v2 representation. The client may return a signature
    /// over the 32-byte payload digest, or an empty vector for unsigned output.
    ///
    /// # Errors
    /// Rejects invalid records, orphan evidence and oversized fields.
    pub fn encode(
        cards: &BTreeMap<String, CardDefinitionDSL>,
        sets: &Printings,
        tests: &BTreeMap<String, Vec<Vec<u8>>>,
        stale: BTreeMap<String, String>,
        sign: impl FnOnce(&[u8; 32]) -> Result<Vec<u8>, String>,
    ) -> Result<Vec<u8>, String> {
        if cards.len() > MAX_CARDS {
            return Err("too many definitions".into());
        }
        let mut records = Vec::new();
        let mut leaves = Vec::new();
        for (key, d) in cards {
            if *key != d.card_def_id || key.is_empty() {
                return Err("invalid definition key".into());
            }
            let bytes = checked(d.to_canonical_json())?;
            checked(CardDefinitionDSL::from_json(&bytes))?;
            leaves.push((Label::name(key), leaf_digest(&bytes)));
            append(&mut records, &bytes, MAX_ROW)?;
        }
        let tests = tests
            .iter()
            .map(|(id, suite)| {
                let texts = suite
                    .iter()
                    .map(|doc| checked(String::from_utf8(doc.clone())))
                    .collect::<Result<Vec<_>, String>>()?;
                Ok((id.clone(), texts))
            })
            .collect::<Result<_, String>>()?;
        let manifest = Manifest::assemble(cards.values(), &leaves, sets.clone(), tests, stale)?;
        let mut payload = Vec::new();
        append(
            &mut payload,
            &checked(to_canonical_vec(&manifest))?,
            MAX_DATABASE_BYTES,
        )?;
        if payload.len() + records.len() > MAX_DATABASE_BYTES {
            return Err("database too large".into());
        }
        payload.append(&mut records);
        let digest = sha256(&payload);
        let signature = sign(digest.as_bytes())?;
        let mut out = MAGIC.to_vec();
        out.extend(digest.as_bytes());
        append(&mut out, &signature, MAX_SIGNATURE)?;
        if out.len() + payload.len() > MAX_DATABASE_BYTES {
            return Err("database too large".into());
        }
        out.append(&mut payload);
        Ok(out)
    }

    /// Parse an unsigned artifact. Signed files require an explicit verifier.
    ///
    /// # Errors
    /// Rejects oversized, malformed, corrupt or incompatible input.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        Self::parse(bytes, |_, sig| sig.is_empty())
    }

    /// Parse a signed artifact with a client-supplied trusted verifier.
    ///
    /// # Errors
    /// Also rejects absent or invalid signatures.
    pub fn decode_signed(
        bytes: &[u8],
        verify: impl FnOnce(&[u8; 32], &[u8]) -> bool,
    ) -> Result<Self, String> {
        Self::parse(bytes, |digest, sig| !sig.is_empty() && verify(digest, sig))
    }

    fn parse(
        mut input: &[u8],
        verify: impl FnOnce(&[u8; 32], &[u8]) -> bool,
    ) -> Result<Self, String> {
        if input.len() > MAX_DATABASE_BYTES || take(&mut input, MAGIC.len())? != MAGIC {
            return Err("invalid database version or size".into());
        }
        let checksum = take(&mut input, 32)?;
        let signature = field(&mut input, MAX_SIGNATURE)?;
        let digest = sha256(input);
        if checksum != digest.as_bytes() || !verify(digest.as_bytes(), signature) {
            return Err("database digest or signature mismatch".into());
        }
        let header = field(&mut input, MAX_DATABASE_BYTES)?;
        let mut manifest: Manifest = checked(serde_json::from_slice(header))?;
        if checked(to_canonical_vec(&manifest))? != header {
            return Err("noncanonical manifest".into());
        }
        let mut cards: Vec<CardDefinitionDSL> = vec![];
        let mut leaves = vec![];
        while !input.is_empty() {
            if cards.len() >= MAX_CARDS {
                return Err("too many definitions".into());
            }
            let bytes = field(&mut input, MAX_ROW)?;
            let card = checked(CardDefinitionDSL::from_canonical_json(bytes))?;
            if card.card_def_id.is_empty()
                || cards
                    .last()
                    .is_some_and(|prev| prev.card_def_id >= card.card_def_id)
            {
                return Err("noncanonical database record".into());
            }
            leaves.push((Label::name(&card.card_def_id), leaf_digest(bytes)));
            cards.push(card);
        }
        let expected = Manifest::assemble(
            cards.iter(),
            &leaves,
            manifest.sets.clone(),
            manifest.tests.clone(),
            manifest.stale.clone(),
        )?;
        // Signed headers can omit the native breakdown. Fill
        // only the missing extension, after verifying the original bytes.
        if manifest.coverage.native_usage.is_none() {
            manifest
                .coverage
                .native_usage
                .clone_from(&expected.coverage.native_usage);
        }
        if manifest != expected {
            return Err("inconsistent database manifest".into());
        }
        Ok(Self { manifest, cards })
    }
}

impl Manifest {
    fn assemble<'a>(
        cards: impl Iterator<Item = &'a CardDefinitionDSL> + Clone,
        leaves: &[(Label, Digest)],
        sets: Printings,
        tests: BTreeMap<String, Vec<String>>,
        stale: BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let mut tokens = vec![];
        let mut counts = StatusCounts::default();
        let mut known = BTreeSet::new();
        for card in cards.clone() {
            let id = &card.card_def_id;
            known.insert(id);
            counts.add(card.support_status);
            if matches!(
                card.layout,
                LayoutBehavior::Token | LayoutBehavior::DfcToken
            ) {
                tokens.push(id.clone());
            }
            if card.source.rules_baseline != crate::format::RULES_BASELINE {
                return Err("incompatible rules baseline".into());
            }
            if (card.support_status == SupportStatus::Verified) != tests.contains_key(id)
                || tests.get(id).is_some_and(|s| s.is_empty())
                || stale.get(id).is_some_and(|hash| {
                    card.support_status != SupportStatus::Partial
                        || hash.len() != 64
                        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                        || *hash == card.source.rules_text_hash
                })
            {
                return Err("inconsistent card evidence".into());
            }
        }
        if sets
            .keys()
            .chain(tests.keys())
            .chain(stale.keys())
            .any(|id| !known.contains(id))
        {
            return Err("unknown manifest card".into());
        }
        Ok(Self {
            root: node_digest(leaves).to_hex(),
            vocabulary: checked(RulesVocabulary::bundled())?.clone(),
            tokens,
            counts,
            coverage: Breakdown::compute(cards, &sets),
            sets,
            tests,
            stale,
        })
    }
}

// The decoder authenticates bytes, never support claims. Recreate the
// pre-verification definitions first, install all overrides, then execute
// behavioral suites against that exact catalog before accepting any results.
impl CompiledDatabase {
    pub(super) fn stage(&self) -> Result<super::RulesEngine, super::RegistrationIssue> {
        use super::{IRulesEngine, RegistrationIssue, RulesEngine};
        use crate::support::{CardOverride, Change};
        use fineprint_dsl::{
            card::Origin,
            lint::{LintContext, lint_definition},
        };
        let mut staged = RulesEngine::new();
        let mut parser = Vec::new();
        let mut overrides = Vec::new();
        let mut evidence = Vec::new();
        let ctx = LintContext {
            known_token_ids: Some(self.cards.iter().map(|d| d.card_def_id.clone()).collect()),
            source: None,
        };
        for card in &self.cards {
            let id = &card.card_def_id;
            let invalid = |reason: &str| RegistrationIssue {
                card_def_id: id.clone(),
                reason: reason.into(),
            };
            let mut base = card.clone();
            if base.support_status == SupportStatus::Verified {
                base.support_status = SupportStatus::AutoParsed;
                evidence.push(CardOverride {
                    source_id: id.clone(),
                    rules_text_hash: base.source.rules_text_hash.clone(),
                    override_source: None,
                    change: Change::TestsOnly,
                    tests: self
                        .manifest
                        .tests
                        .get(id)
                        .ok_or_else(|| invalid("missing behavioral tests"))?
                        .iter()
                        .map(|s| s.as_bytes().to_vec())
                        .collect(),
                });
            }
            base.source.verified_by = None;
            if base.support_status != SupportStatus::Unsupported
                && lint_definition(&base, &ctx).has_errors()
            {
                return Err(invalid("artifact definition failed validation"));
            }
            if base.source.origin == Origin::ClientOverride {
                overrides.push(CardOverride {
                    source_id: id.clone(),
                    rules_text_hash: base.source.rules_text_hash.clone(),
                    override_source: base.source.override_source.clone(),
                    change: Change::Definition(Box::new(card.clone())),
                    tests: Vec::new(),
                });
                // The seed is never externally visible. Only the revalidated
                // override is eligible to survive the equality check below.
                base.source.origin = Origin::Parser;
                base.source.override_source = None;
                if let Some(current) = self.manifest.stale.get(id) {
                    base.source.rules_text_hash = current.clone();
                }
            } else if self.manifest.stale.contains_key(id) {
                return Err(invalid("non-override marked stale"));
            }
            // Reading the record checked the hash of a definition that nothing changed here.
            parser.push(if base == *card {
                base
            } else {
                base.seal()
                    .map_err(|_| invalid("invalid artifact definition"))?
            });
        }
        if let Some(e) = staged
            .register_definitions(parser, true)
            .rejected
            .into_iter()
            .next()
        {
            return Err(e);
        }
        for changes in [overrides, evidence] {
            if !changes.is_empty()
                && let Some(e) = staged
                    .register_card_overrides(changes)
                    .rejected
                    .into_iter()
                    .next()
            {
                return Err(e);
            }
        }
        for card in &self.cards {
            if staged.card_definition(&card.card_def_id) != Some(card) {
                return Err(RegistrationIssue {
                    card_def_id: card.card_def_id.clone(),
                    reason: "artifact support evidence did not reproduce".into(),
                });
            }
        }
        Ok(staged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn req_ing_014_database_rejects_incompatible_versions() {
        let mut bytes = CompiledDatabase::encode(
            &BTreeMap::new(),
            &Printings::default(),
            &BTreeMap::new(),
            BTreeMap::new(),
            |_| Ok(Vec::new()),
        )
        .unwrap();
        assert_eq!(&bytes[..5], b"FPDB\x02");
        CompiledDatabase::decode(&bytes).unwrap();
        for incompatible in [1, 3] {
            bytes[4] = incompatible;
            assert!(matches!(CompiledDatabase::decode(&bytes),
                Err(message) if message == "invalid database version or size"));
        }
    }
}
