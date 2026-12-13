// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Strict, bounded client override import. Never follow an override-file symlink.
use crate::import::{is_uuid_shape, read_capped};
use fineprint_dsl::{
    ability::AbilityAST,
    canonical::{parse_checked, to_canonical_vec},
    card::CardDefinitionDSL,
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fs, path::Path};

const FILES: usize = 4096;
const FILE_BYTES: u64 = 4 * 1024 * 1024;
const TOTAL_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) enum Selector {
    Id(String),
    Span(usize, (u32, u32)),
}

#[derive(Clone, Debug)]
pub(super) enum Payload {
    Full(Box<CardDefinitionDSL>),
    Ability(Selector, Box<AbilityAST>),
    Tests,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub hash: String,
    pub source: Option<String>,
    pub payload: Payload,
    pub tests: Vec<Vec<u8>>,
}

/// One submission per (oracle_id, oracleTextHash). Exact matches take precedence
/// over stale versions. More than one stale version without a match is ambiguous.
#[derive(Clone, Debug, Default)]
pub struct Overrides(BTreeMap<String, BTreeMap<String, Entry>>);

fn string(fields: &mut Map<String, Value>, key: &str) -> Result<String, String> {
    match fields.remove(key) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s),
        _ => Err(format!("missing or invalid {key}")),
    }
}

fn decode(bytes: &[u8]) -> Result<(String, Entry), String> {
    let Value::Object(mut fields) = parse_checked(bytes).map_err(|_| "invalid override JSON")?
    else {
        return Err("expected override object".into());
    };
    let id = string(&mut fields, "oracle_id")?;
    let hash = string(&mut fields, "oracleTextHash")?;
    if !is_uuid_shape(&id)
        || hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("invalid override key".into());
    }
    let source = if fields.contains_key("overrideSource") {
        Some(string(&mut fields, "overrideSource")?)
    } else {
        None
    };
    let tests = match fields.remove("tests") {
        None => vec![],
        Some(Value::Array(tests)) if tests.len() <= 256 => tests
            .into_iter()
            .map(|v| match v {
                Value::Object(_) => to_canonical_vec(&v).map_err(|_| "invalid test JSON"),
                Value::String(raw) => Ok(raw.into_bytes()),
                _ => Err("expected a .pzl document"),
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err("expected at most 256 tests".into()),
    };
    let payload = if let Some(value) = fields.remove("definition") {
        let definition = CardDefinitionDSL::from_json(
            &to_canonical_vec(&value).map_err(|_| "invalid definition")?,
        )
        .map_err(|_| "invalid definition or definitionHash")?;
        if definition.card_def_id != id || definition.source.oracle_text_hash != hash {
            return Err("override key mismatch".into());
        }
        Payload::Full(Box::new(definition))
    } else if let Some(value) = fields.remove("ability") {
        let ability = serde_json::from_value(value).map_err(|_| "invalid ability")?;
        let selector = if fields.contains_key("abilityId") {
            Selector::Id(string(&mut fields, "abilityId")?)
        } else {
            let face = fields
                .remove("face")
                .and_then(|f| usize::try_from(f.as_u64()?).ok())
                .ok_or("expected face index")?;
            let span: (u32, u32) =
                serde_json::from_value(fields.remove("textSpan").ok_or("expected textSpan")?)
                    .map_err(|_| "invalid textSpan")?;
            if span.0 > span.1 {
                return Err("reversed textSpan".into());
            }
            Selector::Span(face, span)
        };
        Payload::Ability(selector, Box::new(ability))
    } else if !tests.is_empty() {
        Payload::Tests
    } else {
        return Err("empty override".into());
    };
    if !fields.is_empty() {
        return Err("unexpected override field".into());
    }
    Ok((
        id,
        Entry {
            hash,
            source,
            payload,
            tests,
        },
    ))
}

impl Overrides {
    /// Load a flat directory containing only regular JSON files. Each document
    /// carries `oracle_id`, `oracleTextHash`, optional `overrideSource`, optional
    /// `tests` (raw .pzl strings or JSON objects), and either a sealed `definition`
    /// or an `ability` with `abilityId` or `face` plus inclusive `textSpan`.
    /// Tests alone submit behavioral evidence for a parser-generated definition.
    ///
    /// # Errors
    /// Fails atomically on I/O, schema, size, symlink, or duplicate-key errors.
    /// Limits: 4,096 files, 4 MiB per file, 64 MiB total, 256 tests per document.
    pub fn load(dir: &Path) -> Result<Self, String> {
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("expected an override directory".into());
        }
        let mut paths = Vec::new();
        for file in fs::read_dir(dir).map_err(|_| "unreadable override directory")? {
            let file = file.map_err(|_| "unreadable override entry")?;
            if paths.len() >= FILES {
                return Err("too many override files".into());
            }
            if !file.file_type().is_ok_and(|t| t.is_file())
                || !file.path().extension().is_some_and(|e| e == "json")
            {
                return Err("expected regular .json override files".into());
            }
            paths.push(file.path());
        }
        paths.sort();
        let mut entries = Self::default();
        let mut remaining = TOTAL_BYTES;
        for (i, path) in paths.iter().enumerate() {
            let bytes = read_capped(path, remaining.min(FILE_BYTES))
                .map_err(|_| format!("override {i}: unreadable or too large"))?;
            remaining -= bytes.len() as u64;
            let (id, entry) = decode(&bytes).map_err(|reason| format!("override {i}: {reason}"))?;
            if entries
                .0
                .entry(id)
                .or_default()
                .insert(entry.hash.clone(), entry)
                .is_some()
            {
                return Err(format!("override {i}: duplicate override key"));
            }
        }
        Ok(entries)
    }

    pub(super) fn lookup(&self, id: &str, hash: &str) -> Result<Option<&Entry>, String> {
        let Some(entries) = self.0.get(id) else {
            return Ok(None);
        };
        if let Some(entry) = entries.get(hash) {
            return Ok(Some(entry));
        }
        if entries.len() != 1 {
            return Err("multiple stale overrides".into());
        }
        Ok(entries.values().next())
    }
}
