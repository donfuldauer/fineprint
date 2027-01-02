// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Card updates (REQ-ING-017): a small file with the definitions that differ between databases. It
//! names the definitions that it replaces by their hashes, so it fits every database it was made
//! from, in any order, and never puts an older definition in the place of a newer one.

use super::{
    Header, MAGIC, MAX_CARDS, MAX_DATABASE_BYTES, MAX_ROW, MAX_SIGNATURE, append, checked, field,
    follows, take,
};
use fineprint_base::hash::{Digest, Label, leaf_digest, node_digest, sha256};
use fineprint_dsl::canonical::to_canonical_vec;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const UPDATE: &[u8] = b"FPUP\x01";

/// What an update did to a database.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSummary {
    /// Definitions that took the place of an older one.
    pub replaced: usize,
    /// Cards that the database didn't have.
    pub added: usize,
    /// Definitions that the database had already.
    pub current: usize,
    /// Cards that keep a definition that the update doesn't know, such as a newer one.
    pub kept: usize,
}

/// The two members of a record that an update goes by.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Name {
    card_def_id: String,
    definition_hash: String,
}

/// Members that this version doesn't know are left alone.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Contents {
    /// By cardDefId, the hashes of the definitions that the new one replaces.
    replaces: BTreeMap<String, BTreeSet<String>>,
    /// What the new database's manifest says about these cards.
    #[serde(default)]
    evidence: Header,
}

/// A card update that has been read, but whose definitions haven't been checked.
#[derive(Debug)]
pub struct CardUpdate {
    contents: Contents,
    rows: BTreeMap<String, (String, Vec<u8>)>,
}

/// The records of a database by cardDefId, with the hash of each definition.
type Rows<'a> = BTreeMap<String, (String, &'a [u8])>;

fn rows(mut input: &[u8]) -> Result<Rows<'_>, String> {
    let mut out = Rows::new();
    let mut last = String::new();
    while !input.is_empty() {
        if out.len() >= MAX_CARDS {
            return Err("too many definitions".into());
        }
        let bytes = field(&mut input, MAX_ROW)?;
        let name: Name = checked(serde_json::from_slice(bytes))?;
        follows(&name.card_def_id, &last)?;
        last.clone_from(&name.card_def_id);
        out.insert(name.card_def_id, (name.definition_hash, bytes));
    }
    Ok(out)
}

/// The payload of an unsigned file, after comparing it with its digest.
fn payload<'a>(mut input: &'a [u8], magic: &[u8], what: &str) -> Result<&'a [u8], String> {
    if input.len() > MAX_DATABASE_BYTES || take(&mut input, magic.len()).ok() != Some(magic) {
        return Err(format!("not a {what} of this version"));
    }
    let digest = take(&mut input, 32)?;
    if magic == MAGIC && !field(&mut input, MAX_SIGNATURE)?.is_empty() {
        return Err("a signed database can't be updated".into());
    }
    if digest != sha256(input).as_bytes() {
        return Err(format!("the {what} is damaged"));
    }
    Ok(input)
}

fn open(bytes: &[u8]) -> Result<(Header, Rows<'_>), String> {
    let mut input = payload(bytes, MAGIC, "card database")?;
    let header = Header::read(field(&mut input, MAX_DATABASE_BYTES)?)?;
    Ok((header, rows(input)?))
}

/// A complete file: magic, digest, what stands before the contents, contents and records.
fn file<'a>(
    magic: &[u8],
    between: &[u8],
    contents: &impl Serialize,
    records: impl Iterator<Item = &'a [u8]>,
) -> Result<(Vec<u8>, Digest), String> {
    let start = magic.len() + 32 + between.len();
    let mut out = vec![0; start];
    append(
        &mut out,
        &checked(to_canonical_vec(contents))?,
        MAX_DATABASE_BYTES,
    )?;
    for record in records {
        append(&mut out, record, MAX_ROW)?;
    }
    let digest = sha256(&out[start..]);
    out[..start].copy_from_slice(&[magic, digest.as_bytes(), between].concat());
    Ok((out, digest))
}

impl CardUpdate {
    /// The update file that turns each of the databases `old` into `new`, apart from cards that
    /// only an old one has. Nothing if `new` has no other definition than they do.
    ///
    /// # Errors
    /// Rejects damaged and signed databases.
    pub fn between(new: &[u8], old: &[&[u8]]) -> Result<Option<Vec<u8>>, String> {
        let (mut evidence, new) = open(new)?;
        let old = old
            .iter()
            .map(|bytes| Ok(open(bytes)?.1))
            .collect::<Result<Vec<_>, String>>()?;
        let mut replaces = BTreeMap::new();
        for (id, (hash, _)) in &new {
            let before: Vec<_> = old
                .iter()
                .map(|o| o.get(id).map(|(hash, _)| hash))
                .collect();
            if before.iter().any(|h| *h != Some(hash)) {
                let before = before.into_iter().flatten().filter(|h| *h != hash);
                replaces.insert(id.clone(), before.cloned().collect());
            }
        }
        if replaces.is_empty() {
            return Ok(None);
        }
        evidence.sets.retain(|id, _| replaces.contains_key(id));
        evidence.tests.retain(|id, _| replaces.contains_key(id));
        evidence.stale.retain(|id, _| replaces.contains_key(id));
        evidence.cards = 0;
        let records = new.iter().filter(|(id, _)| replaces.contains_key(*id));
        let records: Vec<_> = records.map(|(_, (_, bytes))| *bytes).collect();
        let contents = Contents { replaces, evidence };
        Ok(Some(file(UPDATE, &[], &contents, records.into_iter())?.0))
    }

    /// Reads an update file. Its definitions are checked like those of any other database when
    /// the updated one is imported.
    ///
    /// # Errors
    /// Rejects anything that isn't an undamaged update of this version.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut input = payload(bytes, UPDATE, "card update")?;
        let contents: Contents = checked(serde_json::from_slice(field(
            &mut input,
            MAX_DATABASE_BYTES,
        )?))?;
        let rows: BTreeMap<_, _> = rows(input)?
            .into_iter()
            .map(|(id, (hash, bytes))| (id, (hash, bytes.to_vec())))
            .collect();
        let e = &contents.evidence;
        let named = (e.sets.keys()).chain(e.tests.keys()).chain(e.stale.keys());
        if rows.is_empty()
            || !rows.keys().eq(contents.replaces.keys())
            || named.into_iter().any(|id| !rows.contains_key(id))
        {
            return Err("inconsistent card update".into());
        }
        Ok(CardUpdate { contents, rows })
    }

    /// The number of definitions in the file.
    #[must_use]
    #[allow(clippy::len_without_is_empty)] // `read` refuses an empty one.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// The database with this update, its digest, the cards that are new in it and a summary;
    /// no database if there is nothing to change.
    pub(super) fn apply(&self, database: &[u8]) -> Result<Applied, String> {
        let (mut header, mut rows) = open(database)?;
        let mut summary = UpdateSummary::default();
        let mut changed = BTreeSet::new();
        for (id, (hash, bytes)) in &self.rows {
            match rows.get(id) {
                None => summary.added += 1,
                Some((old, _)) if old == hash => {
                    summary.current += 1;
                    continue;
                }
                Some((old, _)) if self.contents.replaces[id].contains(old) => summary.replaced += 1,
                Some(_) => {
                    summary.kept += 1;
                    continue;
                }
            }
            rows.insert(id.clone(), (hash.clone(), bytes));
            changed.insert(id.clone());
            let e = &self.contents.evidence;
            exchange(&mut header.sets, &e.sets, id);
            exchange(&mut header.tests, &e.tests, id);
            exchange(&mut header.stale, &e.stale, id);
        }
        if changed.is_empty() {
            return Ok(Applied {
                database: None,
                changed,
                summary,
            });
        }
        let leaves: Vec<_> = rows
            .iter()
            .map(|(id, (_, bytes))| (Label::name(id), leaf_digest(bytes)))
            .collect();
        header.root = node_digest(&leaves).to_hex();
        header.cards = checked(u64::try_from(rows.len()))?;
        let records = rows.values().map(|(_, bytes)| *bytes);
        Ok(Applied {
            database: Some(file(MAGIC, &[0; 4], &header, records)?),
            changed,
            summary,
        })
    }
}

pub(super) struct Applied {
    pub database: Option<(Vec<u8>, Digest)>,
    pub changed: BTreeSet<String>,
    pub summary: UpdateSummary,
}

fn exchange<T: Clone>(all: &mut BTreeMap<String, T>, new: &BTreeMap<String, T>, id: &str) {
    match new.get(id) {
        Some(value) => all.insert(id.to_owned(), value.clone()),
        None => all.remove(id),
    };
}
