// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Readings of single lines that the grammar doesn't cover, written once and kept as data outside
//! the repository (REQ-ING-007). A reading stands for one line of one card and counts only while
//! the card prints exactly that line. The grammar always goes first; a reading that doesn't
//! compile, or whose definition fails the usual checks, leaves the line unread.

use super::Grammar;
use crate::import::normalize::NormalizedCardRecord;
use crate::tokenize::{AbilityKind, TokenizedAbility, tokenize_record};
use fineprint_base::hash::sha256;
use fineprint_dsl::canonical::parse_checked;
use fineprint_dsl::card::AbilityAST;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const VERSION: u64 = 1;
const MAX_LINES: usize = 100_000;

#[derive(Clone, Debug)]
enum Reading {
    /// The same instructions in words that the grammar reads.
    Words(String),
    /// Ability nodes; `@` at the start of an ability id stands for the id of the line.
    Abilities(Vec<Value>),
}

/// Card, face, line and the SHA-256 of the normalized printed line.
type Key = (String, usize, usize, String);

/// Readings by the line they stand for.
#[derive(Clone, Debug, Default)]
pub struct Readings(BTreeMap<Key, Reading>);

/// `{sourceId, face, ability, textHash}` with either `words` or `abilities`.
fn entry(mut fields: Map<String, Value>) -> Option<(Key, Reading)> {
    let mut text = |key: &str| match fields.remove(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s),
        _ => None,
    };
    let (id, hash) = (text("sourceId")?, text("textHash")?);
    let mut index = |key: &str| usize::try_from(fields.remove(key)?.as_u64()?).ok();
    let key = (id, index("face")?, index("ability")?, hash);
    let reading = match (fields.remove("words"), fields.remove("abilities")) {
        (Some(Value::String(words)), None) if !words.trim().is_empty() => Reading::Words(words),
        (None, Some(Value::Array(nodes))) if !nodes.is_empty() => Reading::Abilities(nodes),
        _ => return None,
    };
    fields.is_empty().then_some((key, reading))
}

impl Readings {
    /// Reads one document.
    ///
    /// # Errors
    /// Rejects another version, malformed entries and two readings of one line.
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let Value::Object(mut document) =
            parse_checked(bytes).map_err(|_| "invalid readings JSON")?
        else {
            return Err("invalid readings JSON".into());
        };
        let version = document.remove("version").and_then(|v| v.as_u64());
        let (Some(VERSION), Some(Value::Array(lines)), true) =
            (version, document.remove("lines"), document.is_empty())
        else {
            return Err("unsupported readings version or fields".into());
        };
        if lines.len() > MAX_LINES {
            return Err("too many readings".into());
        }
        let mut out = BTreeMap::new();
        for (n, line) in lines.into_iter().enumerate() {
            let entry = match line {
                Value::Object(fields) => entry(fields),
                _ => None,
            };
            let (key, reading) = entry.ok_or_else(|| format!("invalid reading {n}"))?;
            if out.insert(key, reading).is_some() {
                return Err(format!("reading {n} is for a line that has one"));
            }
        }
        Ok(Self(out))
    }

    /// The number of lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The lines whose ability nodes aren't in the definition language, with the reason. Their
    /// lines stay unread.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for ((card, face, ability, _), reading) in &self.0 {
            let Reading::Abilities(nodes) = reading else {
                continue;
            };
            for node in nodes {
                let mut node = node.clone();
                name_ids(&mut node, "f0a0");
                if let Some(fields) = node.as_object_mut() {
                    fields.insert("textSpan".into(), json!([0, 0]));
                }
                if let Err(why) = serde_json::from_value::<AbilityAST>(node) {
                    out.push(format!("{card} face {face} line {ability}: {why}"));
                }
            }
        }
        out
    }

    /// Whether there are no readings.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The token range of a line in its face.
fn span(line: &TokenizedAbility) -> Option<(u32, u32)> {
    let index = |id: &str| id.strip_prefix('t')?.parse::<u32>().ok()?.checked_sub(1);
    let first = line.body.tokens.tokens().first()?;
    let last = match &line.kind {
        AbilityKind::Modal { modes } => modes.last().map_or(&line.body, |m| m),
        _ => &line.body,
    };
    Some((
        index(first.id())?,
        index(last.tokens.tokens().last()?.id())?,
    ))
}

/// Replaces a leading `@` of ability ids by the id of the line.
fn name_ids(node: &mut Value, id: &str) {
    match node {
        Value::Object(map) => {
            for (key, value) in map {
                if let Some(rest) = value.as_str().and_then(|s| s.strip_prefix('@'))
                    && key == "abilityId"
                {
                    *value = json!(format!("{id}{rest}"));
                } else {
                    name_ids(value, id);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| name_ids(v, id)),
        _ => {}
    }
}

/// Leaves out the unsupported keywords whose words stand in `text`, a line with a written reading.
/// Another line that needs one of them stays unread by itself.
pub(super) fn cover_keywords(text: &str, unsupported: &mut BTreeSet<String>) {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let text = words(text);
    unsupported.retain(|name| {
        let name = words(name);
        name.is_empty() || !text.windows(name.len()).any(|part| part == name)
    });
}

impl Grammar<'_> {
    /// Reads the lines that the grammar leaves unread with `readings`.
    pub fn set_readings(&mut self, readings: Readings) {
        self.readings = readings;
    }

    /// Leaves out the readings of `card`, and says whether there were any.
    pub(crate) fn drop_readings(&mut self, card: &str) -> bool {
        let before = self.readings.0.len();
        self.readings.0.retain(|(id, ..), _| id != card);
        self.readings.0.len() < before
    }

    /// The written reading of an unread line, checked against the types of the format.
    pub(super) fn written(
        &self,
        record: &NormalizedCardRecord,
        (f, a): (usize, usize),
        line: &TokenizedAbility,
        mode_costs: &mut BTreeMap<String, fineprint_dsl::ability::CostAST>,
    ) -> Option<Vec<AbilityAST>> {
        if self.readings.is_empty() {
            return None;
        }
        let hash = sha256(line.original.as_bytes()).to_hex();
        let key = (record.card_def_id.clone(), f, a, hash);
        let id = format!("f{f}a{a}");
        let mut nodes = match self.readings.0.get(&key)? {
            Reading::Abilities(nodes) => {
                let mut nodes = nodes.clone();
                nodes.iter_mut().for_each(|n| name_ids(n, &id));
                nodes
            }
            Reading::Words(words) => {
                let mut card = record.clone();
                let mut face = card.faces.get(f)?.clone();
                let printed = (face.power.clone(), face.toughness.clone());
                face.rules_text = Some(words.clone());
                card.faces = vec![face];
                let faces = tokenize_record(&card, self.vocab, self.config);
                let [face] = faces.as_slice() else {
                    return None;
                };
                let [line] = face.abilities.as_slice() else {
                    return None;
                };
                let keywords = self.binder.card(&faces, &[]);
                if !keywords.unsupported.is_empty() {
                    return None;
                }
                let printed = (printed.0.as_deref(), printed.1.as_deref());
                let fragments = keywords.fragments.as_slice();
                let ast = self.compile(line, printed, None, fragments, &id, mode_costs)?;
                // Names, doors and chosen words are bound as in a printed line.
                let ast = super::trigger::bind_doors(ast, record, f)?;
                let ast = super::zones::bind_search_name(ast, line, record.faces.get(f)?)?;
                let ast = if super::flow::scoped_words(&ast, &line.original) {
                    ast
                } else {
                    super::chosen::kept_words(ast, &line.original)?
                };
                ast.iter()
                    .map(serde_json::to_value)
                    .collect::<Result<_, _>>()
                    .ok()?
            }
        };
        let span = span(line)?;
        nodes
            .iter_mut()
            .map(|node| {
                node.as_object_mut()?.insert("textSpan".into(), json!(span));
                serde_json::from_value(node.take()).ok()
            })
            .collect()
    }
}
