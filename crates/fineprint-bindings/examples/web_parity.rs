// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-NFR-002/003. Drive exactly the same demo and bot stream as clients/web via the
//! portable dispatch on native Rust. Emit a public test expectation with no hidden inputs.
#![forbid(unsafe_code)]

use fineprint_bindings::Engine;
use serde_json::{Value, json};
use std::{collections::BTreeSet, env, fs, path::Path};

fn load(dir: &Path, database: &str) -> Result<(Engine, Value), String> {
    let read = |name: &str| fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"));
    let pack: Value = serde_json::from_slice(&read("decks.json")?).map_err(|e| e.to_string())?;
    let mut engine = Engine::new();
    let report = engine.bytes("registerCardDatabase", &read(database)?)?;
    if report["rejected"] != json!([]) || report["accepted"].as_array().is_none_or(Vec::is_empty) {
        return Err(format!("{database} did not register: {report}"));
    }
    Ok((engine, pack))
}

fn listings<'a>(pack: &'a Value, mode: &str) -> Result<&'a [Value], String> {
    pack["byFormat"]
        .get(mode)
        .unwrap_or(&pack["decks"])
        .as_array()
        .filter(|decks| decks.len() >= 2)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("invalid {mode} decks"))
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let dir = args.next().ok_or("expected demo directory")?;
    let all = match args.next() {
        None => false,
        Some(flag) if flag == "--matrix" => true,
        _ => return Err("expected --matrix".into()),
    };
    let (mut engine, pack) = load(Path::new(&dir), "demo.fpdb")?;
    let formats = engine.call("getFormats", json!([]))?;
    // No extra path preserves the original packaged-only reference command.
    // Never mix definitions with the same IDs in a single engine.
    let mut imported = if let Some(path) = args.next() {
        let (mut other, data) = load(Path::new(&path), "matrix.fpdb")?;
        if other.call("getFormats", json!([]))? != formats || args.next().is_some() {
            return Err("unexpected format inventory or arguments".into());
        }
        Some((other, data))
    } else {
        None
    };
    let formats = formats.as_array().ok_or("invalid formats")?;
    let mut seen = BTreeSet::new();
    for format in formats {
        let mode = format["formatId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("missing format ID")?;
        if !seen.insert(mode) {
            return Err(format!("duplicate format {mode}"));
        }
    }
    if all
        && (pack["formatId"] != "core-duel"
            || [
                "core-duel",
                "frontier-duel",
                "open-duel",
                "heritage-duel",
                "archive-duel",
                "digital",
                "multiplayer",
                "leader",
                "short-leader",
                "spell-leader",
                "paired-teams",
                "carnival",
                "world-tour",
                "subgame",
                "raid-boss",
                "persona",
                "intrigue",
                "ante",
            ]
            .iter()
            .any(|id| !seen.contains(id)))
    {
        return Err("incomplete format registry".into());
    }
    let mut reference = Value::Null;
    let mut matrix = Vec::new();
    for format in formats {
        let mode = format["formatId"].as_str().ok_or("missing format ID")?;
        let default = format["formatId"] == pack["formatId"];
        if !all && !default {
            continue;
        }
        let original = listings(&pack, mode)?;
        let (host, entries) = match (&mut imported, default) {
            (Some((other, data)), false) => {
                let entries = listings(data, mode)?;
                if data["byFormat"].get(mode).is_some() != pack["byFormat"].get(mode).is_some()
                    || entries.len() != original.len()
                {
                    return Err(format!("mismatched matrix listings for {mode}"));
                }
                (other, entries)
            }
            _ => (&mut engine, original),
        };
        let outcome =
            play(host, format.clone(), entries).map_err(|error| format!("{mode}: {error}"))?;
        if default {
            reference = outcome.clone();
        }
        if all {
            if outcome["result"]["winners"]
                .as_array()
                .is_none_or(Vec::is_empty)
                || outcome["result"]["reason"]
                    .as_str()
                    .is_none_or(str::is_empty)
                || outcome["hash"].as_str().is_none_or(str::is_empty)
            {
                return Err(format!("missing terminal victory for {mode}"));
            }
            matrix.push(json!({"mode":mode,"seats":entries.len(),"game":outcome}));
        }
    }
    if reference.is_null() {
        return Err("missing demo format".into());
    }
    if all {
        reference["matrix"] = Value::Array(matrix);
    }
    println!("{reference}");
    Ok(())
}

fn play(engine: &mut Engine, mut format: Value, listings: &[Value]) -> Result<Value, String> {
    format["banlistRef"] = Value::Null;
    let decks: Vec<_> = listings.iter().map(|entry| &entry["deck"]).collect();
    for deck in &decks {
        let check = engine.call("validateDeck", json!([deck, format]))?;
        if check["valid"] != true {
            return Err(format!("invalid deck: {check}"));
        }
    }
    let seed = 42_u64;
    let config = json!({"format":format,"decks":decks,"startingPlayer":null});
    let id = engine.call("createMatch", json!([config, seed]))?;
    for turn in 1..=100_000 {
        let step = engine.call("demoBotStep", json!([id, seed]))?;
        if !step["gameOver"].is_null() {
            let view = engine.call("getPlayerView", json!([id, "SPECTATOR"]))?;
            let result = json!({"hash":view["stateHash"],"decisions":turn,"result":step["gameOver"],"seed":seed});
            return Ok(result);
        }
    }
    Err("demo did not finish within the web client's decision budget".to_owned())
}
