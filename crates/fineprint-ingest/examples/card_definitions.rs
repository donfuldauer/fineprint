// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The engine side of the `define-cards` skill (REQ-ING-007): what the grammar reads, what it
//! leaves unread, and whether cards work with a file of written definitions. It reads a local
//! cache and prints JSON Lines. The output is card data and stays outside the repository.
//!
//! - `lines`: standard input holds one `{"type","text"}` per line, with `"digital":true` for the
//!   text of a digital card; prints what the grammar makes of each text.
//! - `cards <cache> [<readings.json>]`: prints every line of every card, read or not.
//! - `check <cache> <readings.json>`: builds the cards of the cache and prints the state of those
//!   that the file names.

use fineprint_base::hash::sha256;
use fineprint_dsl::vocab::RulesVocabulary;
use fineprint_ingest::grammar::{Grammar, ParsedCard, Readings};
use fineprint_ingest::import::cli::import_cache;
use fineprint_ingest::import::normalize::{NormalizedCardRecord, normalize_card};
use fineprint_ingest::status::{Overrides, build};
use fineprint_ingest::tokenize::TokenizerConfig;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::Path;

type Failure = Box<dyn std::error::Error>;

const USAGE: &str =
    "card_definitions lines | cards <cache> [<readings>] | check <cache> <readings>";
/// The stack that a build of nested abilities needs in an unoptimised program.
const STACK: usize = 64 << 20;

fn records(cache: &str) -> Result<Vec<NormalizedCardRecord>, Failure> {
    let imported = import_cache(Path::new(cache))?;
    Ok(imported.oracle.records.into_values().collect())
}

fn written(path: &str) -> Result<Readings, Failure> {
    Ok(Readings::from_json(&std::fs::read(path)?)?)
}

/// Every line of a card with its key, and its ability nodes where it is read.
fn lines(card: &ParsedCard, id: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for (f, (face, read)) in card.faces.iter().zip(&card.abilities).enumerate() {
        for (a, (line, read)) in face.abilities.iter().zip(read).enumerate() {
            let known = read.residue.is_empty() && !read.ast.is_empty();
            out.push(json!({"sourceId":id,"face":f,"ability":a,
                "textHash":sha256(line.original.as_bytes()).to_hex(),"line":line.original,
                "ast":known.then_some(&read.ast)}));
        }
    }
    out
}

fn read_lines(grammar: &Grammar<'_>, out: &mut impl Write) -> Result<(), Failure> {
    for row in std::io::stdin().lock().lines() {
        let row: Value = serde_json::from_str(&row?)?;
        let (Some(types), Some(text)) = (row["type"].as_str(), row["text"].as_str()) else {
            return Err("a row needs type and text".into());
        };
        let mut card = json!({"oracle_id":"00000000-0000-0000-0000-000000000091","name":"Zyxqwv",
            "set":"demo","layout":"normal","type_line":types,"mana_cost":"{2}",
            "oracle_text":text.replace('~', "Zyxqwv"),"legalities":{}});
        if row["digital"] == true {
            card["digital"] = true.into();
        }
        if types.contains("Creature") || types.contains("Vehicle") {
            card["power"] = "2".into();
            card["toughness"] = "2".into();
        }
        if types.contains("Luminary") {
            card["loyalty"] = "3".into();
        }
        let card = normalize_card(&card).map_err(|_| "a text can't be on a card")?;
        let read = grammar.parse(&card);
        let rows = lines(&read, "");
        writeln!(
            out,
            "{}",
            json!({"ast":rows.iter().map(|r| r["ast"].clone()).collect::<Vec<_>>(),
                "unsupported":read.keywords.unsupported})
        )?;
    }
    Ok(())
}

fn card(grammar: &Grammar<'_>, card: &NormalizedCardRecord) -> String {
    let read = grammar.parse(card);
    let faces: Vec<_> = card
        .faces
        .iter()
        .map(|f| {
            json!({"name":f.name,"cost":f.mana_cost_text,"text":f.rules_text,
                "types":[f.supertypes,f.card_types,f.subtypes],
                "stats":[f.power,f.toughness,f.loyalty]})
        })
        .collect();
    json!({"id":card.card_def_id,"name":card.name,"layout":card.layout,"faces":faces,
        "complete":read.fully_parsed(),"unsupported":read.keywords.unsupported,
        "lines":lines(&read, &card.card_def_id)})
    .to_string()
}

fn cards(grammar: &Grammar<'_>, cache: &str, out: &mut impl Write) -> Result<(), Failure> {
    let records = records(cache)?;
    let grammar = &grammar.with_catalog(&records);
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let part = records.len().div_ceil(workers).max(1);
    let read = std::thread::scope(|scope| {
        let parts: Vec<_> = records
            .chunks(part)
            .map(|part| {
                std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn_scoped(scope, move || {
                        part.iter().map(|c| card(grammar, c)).collect::<Vec<_>>()
                    })
            })
            .collect();
        parts
            .into_iter()
            .map(|p| p?.join().map_err(|_| "a worker failed".into()))
            .collect::<Result<Vec<_>, Failure>>()
    })?;
    for row in read.iter().flatten() {
        writeln!(out, "{row}")?;
    }
    Ok(())
}

fn check(
    grammar: &mut Grammar<'_>,
    cache: &str,
    path: &str,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let document: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let ids: BTreeSet<String> = document["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| Some(l["sourceId"].as_str()?.to_owned()))
        .collect();
    let readings = written(path)?;
    let problems = readings.problems();
    grammar.set_readings(readings);
    let built = build(
        &records(cache)?,
        grammar,
        &Overrides::default(),
        &BTreeMap::new(),
    )
    .map_err(|_| "the cards can't be built")?;
    for id in &ids {
        let card = built.definitions.get(id);
        let mut why: Vec<&String> = built.issues.get(id).into_iter().flatten().collect();
        why.extend(problems.iter().filter(|p| p.starts_with(id.as_str())));
        writeln!(
            out,
            "{}",
            json!({"id":id,"status":card.map(|c| format!("{:?}", c.support_status)),
                "gaps":card.and_then(|c| c.known_gaps.as_ref()),"issues":why})
        )?;
    }
    Ok(())
}

fn run() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let config = TokenizerConfig::default();
    let vocabulary = RulesVocabulary::bundled().map_err(|_| "invalid vocabulary")?;
    let mut grammar = Grammar::new(vocabulary, &config);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match args.as_slice() {
        ["lines"] => read_lines(&grammar, &mut out)?,
        ["cards", cache] => cards(&grammar, cache, &mut out)?,
        ["cards", cache, readings] => {
            grammar.set_readings(written(readings)?);
            cards(&grammar, cache, &mut out)?;
        }
        ["check", cache, readings] => check(&mut grammar, cache, readings, &mut out)?,
        _ => return Err(USAGE.into()),
    }
    Ok(out.flush()?)
}

fn main() -> Result<(), String> {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(|| run().map_err(|e| e.to_string()))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the program failed".to_owned())?
}
