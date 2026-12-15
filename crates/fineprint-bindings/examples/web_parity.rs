// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-NFR-002/003. Drive exactly the same demo and bot stream as clients/web via the
//! portable dispatch on native Rust. Emit a public test expectation with no hidden inputs.
#![forbid(unsafe_code)]

use fineprint_bindings::Engine;
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), String> {
    let dir = PathBuf::from(env::args_os().nth(1).ok_or("expected demo directory")?);
    let read = |name: &str| fs::read(dir.join(name)).map_err(|e| e.to_string());
    let pack: Value = serde_json::from_slice(&read("decks.json")?).map_err(|e| e.to_string())?;
    let mut engine = Engine::new();
    let report = engine.bytes("registerCardDatabase", &read("demo.fpdb")?)?;
    if report["rejected"] != json!([]) {
        return Err("demo database did not register".to_owned());
    }
    let formats = engine.call("getFormats", json!([]))?;
    let all = env::args_os().nth(2).is_some_and(|v| v == "--matrix");
    let mut reference = Value::Null;
    let mut matrix = Vec::new();
    for format in formats.as_array().ok_or("invalid formats")? {
        let mode = format["formatId"].as_str().ok_or("missing format ID")?;
        let default = format["formatId"] == pack["formatId"];
        if !all && !default {
            continue;
        }
        let listings = pack["byFormat"].get(mode).unwrap_or(&pack["decks"]);
        let outcome = play(&mut engine, format.clone(), listings)
            .map_err(|error| format!("{mode}: {error}"))?;
        if default {
            reference = outcome.clone();
        }
        if all {
            matrix.push(
                json!({"mode":mode,"seats":listings.as_array().map(Vec::len),"game":outcome}),
            );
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

fn play(engine: &mut Engine, mut format: Value, listings: &Value) -> Result<Value, String> {
    format["banlistRef"] = Value::Null;
    let decks: Vec<_> = listings
        .as_array()
        .ok_or("missing decks")?
        .iter()
        .map(|entry| &entry["deck"])
        .collect();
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
