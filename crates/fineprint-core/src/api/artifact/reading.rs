// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Reading a database that another version of the engine wrote (REQ-ING-014). The digest and the
//! root show that nothing is damaged. What this engine no longer understands concerns one card,
//! so that card alone is set aside: it stays in the database by name, without abilities and
//! `UNSUPPORTED` (REQ-ING-008), until an update brings a definition that fits.

use super::{Manifest, Printings, StatusCounts, checked};
use fineprint_base::hash::{Digest, Label, node_digest};
use fineprint_dsl::canonical::parse_checked;
use fineprint_dsl::card::{CardDefinitionDSL, DSL_VERSION, SupportStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The known gap of a card that was set aside.
pub(super) const OUTDATED: &str = "This card needs a card update for this version of the engine.";

/// The members of a definition and of a face that a card set aside keeps.
const CARD: [&str; 9] = [
    "cardDefId",
    "colorIdentity",
    "digitalOnly",
    "faces",
    "layout",
    "legalities",
    "meldPartner",
    "relatedTokens",
    "source",
];
const FACE: [&str; 15] = [
    "cardTypes",
    "colorIndicator",
    "defense",
    "faceKind",
    "handModifier",
    "lifeModifier",
    "loyalty",
    "manaCost",
    "name",
    "power",
    "subtypes",
    "supertypes",
    "text",
    "toughness",
    "abilities",
];

/// The parts of a manifest that the rest of the file doesn't give. Members that this version
/// doesn't know are left alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Header {
    pub root: String,
    #[serde(default)]
    pub sets: Printings,
    #[serde(default)]
    pub tests: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub stale: BTreeMap<String, String>,
    /// The number of definitions, for progress only.
    #[serde(default)]
    pub cards: u64,
    #[serde(default, skip_serializing)]
    counts: StatusCounts,
}

impl Header {
    pub fn new(
        sets: Printings,
        tests: BTreeMap<String, Vec<String>>,
        stale: BTreeMap<String, String>,
    ) -> Self {
        Header {
            sets,
            tests,
            stale,
            ..Header::default()
        }
    }

    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        checked(serde_json::from_slice(bytes))
    }

    /// How many definitions the file says it has.
    pub fn total(&self) -> u64 {
        let c = &self.counts;
        [c.verified, c.auto_parsed, c.partial, c.unsupported]
            .into_iter()
            .fold(0, u64::saturating_add)
            .max(self.cards)
    }

    /// Checks the definitions against the root, and the evidence against the definitions. Cards
    /// that were set aside lose theirs.
    pub fn confirm(
        &mut self,
        cards: &[CardDefinitionDSL],
        leaves: &[(Label, Digest)],
        aside: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        if self.root != node_digest(leaves).to_hex() {
            return Err("inconsistent database manifest".into());
        }
        self.sets.retain(|id, _| {
            !aside.contains_key(id) || cards.binary_search_by(|d| d.card_def_id.cmp(id)).is_ok()
        });
        self.tests.retain(|id, _| !aside.contains_key(id));
        self.stale.retain(|id, _| !aside.contains_key(id));
        self.evidence(cards.iter())
    }

    pub fn evidence<'a>(
        &self,
        cards: impl Iterator<Item = &'a CardDefinitionDSL>,
    ) -> Result<(), String> {
        let (tests, stale) = (&self.tests, &self.stale);
        let mut known = BTreeSet::new();
        for card in cards {
            let id = &card.card_def_id;
            known.insert(id);
            if (card.support_status == SupportStatus::Verified) != tests.contains_key(id)
                || tests.get(id).is_some_and(Vec::is_empty)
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
        let mut named = (self.sets.keys()).chain(tests.keys()).chain(stale.keys());
        if named.any(|id| !known.contains(id)) {
            return Err("unknown manifest card".into());
        }
        Ok(())
    }
}

impl From<Manifest> for Header {
    fn from(m: Manifest) -> Self {
        Header {
            root: m.root,
            sets: m.sets,
            tests: m.tests,
            stale: m.stale,
            cards: 0,
            counts: m.counts,
        }
    }
}

/// One record. Without a definition, not even the card's own characteristics could be read.
pub(super) struct Row {
    pub id: String,
    pub card: Option<CardDefinitionDSL>,
    /// Why the card was set aside.
    pub aside: Option<String>,
}

impl Row {
    /// Reads a record, and sets its card aside if it isn't a definition of this version.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        match CardDefinitionDSL::from_canonical_json(bytes) {
            Ok(card) => Ok(Row {
                id: card.card_def_id.clone(),
                card: Some(card),
                aside: None,
            }),
            Err(why) => Self::set_aside(bytes, why.to_string()),
        }
    }

    /// Reads a record whose card is known not to work.
    pub fn set_aside(bytes: &[u8], why: String) -> Result<Self, String> {
        let value = checked(parse_checked(bytes))?;
        let id = value.get("cardDefId").and_then(Value::as_str);
        let id = id
            .filter(|id| !id.is_empty())
            .ok_or("invalid database record")?;
        Ok(Row {
            id: id.to_owned(),
            card: bare(value),
            aside: Some(why),
        })
    }

    pub fn sort_into(
        self,
        cards: &mut Vec<CardDefinitionDSL>,
        aside: &mut BTreeMap<String, String>,
    ) {
        if let Some(why) = self.aside {
            aside.insert(self.id, why);
        }
        cards.extend(self.card);
    }
}

fn keep(fields: &mut Map<String, Value>, names: &[&str]) {
    let all = std::mem::take(fields);
    fields.extend(
        all.into_iter()
            .filter(|(key, _)| names.contains(&key.as_str())),
    );
}

/// The card without its abilities, if at least its printed characteristics can be read.
fn bare(mut value: Value) -> Option<CardDefinitionDSL> {
    let card = value.as_object_mut()?;
    keep(card, &CARD);
    for face in card.get_mut("faces")?.as_array_mut()? {
        let face = face.as_object_mut()?;
        keep(face, &FACE);
        face.insert("abilities".into(), json!([]));
    }
    let source = card.get("source")?;
    card.insert(
        "source".into(),
        json!({
            "origin": "PARSER",
            "rulesTextHash": source.get("rulesTextHash")?,
            "rulesBaseline": source.get("rulesBaseline")?,
        }),
    );
    card.insert("dslVersion".into(), DSL_VERSION.into());
    card.insert("definitionHash".into(), "".into());
    card.insert("supportStatus".into(), json!(SupportStatus::Unsupported));
    card.insert("knownGaps".into(), json!([OUTDATED]));
    let card: CardDefinitionDSL = serde_json::from_value(value).ok()?;
    card.seal().ok()
}

/// `card` as it is when it was set aside.
pub(super) fn without_abilities(card: &CardDefinitionDSL) -> Option<CardDefinitionDSL> {
    bare(serde_json::to_value(card).ok()?)
}
