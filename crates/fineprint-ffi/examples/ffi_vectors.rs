// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Generate a native transcript for the C conformance test. No client data.
//! REQ-API-001, REQ-NFR-002, REQ-CORE-006.

use fineprint_bindings::Engine;
use serde_json::{Value, json};
use std::io::Write;

/// The stack of the C caller on Windows too (`/STACK` in the `c-abi` job). An unoptimised build
/// moves whole matches through its frames: `forkMatch` needs over 1 MiB, which is all that the
/// main thread has on Windows. Nothing recurses there: a few large frames are the whole need.
const STACK: usize = 16 << 20;

struct Transcript {
    file: std::fs::File,
    engine: Engine,
}

impl Transcript {
    fn ok(&mut self, method: &str, args: Value) -> Value {
        let value = self.engine.call(method, args.clone()).unwrap();
        writeln!(self.file, "{method}\t{args}\t{value}").unwrap();
        value
    }

    fn rejected(&mut self, method: &str, args: Value) {
        assert!(self.engine.call(method, args.clone()).is_err());
        writeln!(self.file, "{method}\t{args}\t!").unwrap();
    }
}

fn main() {
    let path = std::env::args_os().nth(1).expect("transcript output path");
    let run = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || generate(path))
        .expect("transcript thread");
    // The thread has already reported its panic.
    if run.join().is_err() {
        std::process::exit(1);
    }
}

fn generate(path: std::ffi::OsString) {
    let mut t = Transcript {
        file: std::fs::File::create(path).unwrap(),
        engine: Engine::new(),
    };
    t.ok("getEngineInfo", json!([]));
    t.rejected("registerCardDatabase", json!([[0, 1, 2]]));
    let cards = [
        include_str!("../../../tests/fixtures/cards/lands/mana_land_green.json"),
        include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"),
    ]
    .map(|text| serde_json::from_str::<Value>(text).unwrap());
    assert_eq!(
        t.ok("registerCardDefinitions", json!([cards]))["accepted"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    t.ok("registerCardOverrides", json!([[]]));
    t.ok("getCardSupportReport", json!([]));
    let mut format = t.ok("getFormats", json!([]))[0].clone();
    format["banlistRef"] = Value::Null;
    format["deck"]["minMain"] = json!(8);
    format["startingHandSize"] = json!(5);
    format["startingLife"] = json!(2);
    let deck = json!({"main":cards.iter().map(|c|json!({"cardDefId":c["cardDefId"],"count":4})).collect::<Vec<_>>(),"sideboard":[]});
    assert_eq!(t.ok("validateDeck", json!([deck, format]))["valid"], true);
    let cfg = json!({"format":format,"decks":[deck,deck],"startingPlayer":null});
    let seed = u64::MAX;
    let id = t.ok("createMatch", json!([cfg, seed]));
    let player = t.ok("getPlayers", json!([id]))[0].clone();
    let pending = t.ok("getPendingChoice", json!([id]));
    let chooser = &pending["chooser"];
    let view = t.ok("getPlayerView", json!([id, chooser]));
    t.ok("getDomainEvents", json!([id, chooser]));
    let object = &view["zones"]["hands"][view["viewerId"].as_str().unwrap()][0]["objectId"];
    t.ok("getOmniscientState", json!([id]));
    t.ok("inspectObject", json!([id, object, chooser]));
    t.ok("previewAutoTap", json!([id,chooser,{"generic":1}]));
    let action =
        json!({"requestId": pending["requestId"], "response": pending["defaultOnTimeout"]});
    assert_eq!(
        t.ok("explainLegality", json!([id, chooser, action]))["legal"],
        true
    );
    t.ok(
        "setPlayerYields",
        json!([id,chooser,{"autoPassUntil":null}]),
    );
    let fork = t.ok("forkMatch", json!([id]));
    let bytes = t.ok("serializeState", json!([fork]));
    let copy = t.ok("deserializeState", json!([bytes]));
    t.ok("submitTimeout", json!([copy, chooser]));
    t.ok("concede", json!([fork, player]));
    t.ok("submitAction", json!([id, chooser, action]));
    for _ in 0..512 {
        if !t.ok("botStep", json!([id, seed]))["gameOver"].is_null() {
            break;
        }
    }
    assert!(t.ok("getGameOver", json!([id])).is_object());
    let replay = t.ok("exportReplayLog", json!([id]));
    let loaded = t.ok("loadReplayLog", json!([replay]));
    assert_eq!(
        loaded["stateHash"],
        t.ok("getPlayerView", json!([id, "SPECTATOR"]))["stateHash"]
    );
    // Deliberately incomplete positional argument lists exercise error propagation.
    t.rejected("proposeShortcut", json!([]));
    t.rejected("executeSandboxCommand", json!([]));
}
