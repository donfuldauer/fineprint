// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-002, REQ-NET-002/003, REQ-NFR-008. Exercise the instrumented CLI binary.
use fineprint_core::format::{ALL_PRESET_IDS, PRESET_IDS, RULES_BASELINE, preset};
use fineprint_ingest::{artifact, status::Build};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

struct Game(PathBuf);

impl Drop for Game {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Game {
    fn setup() -> Self {
        let path = std::env::temp_dir().join(format!("fineprint-terminal-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let game = Self(path);
        let mut build = Build::default();
        let mut decks = vec![];
        for fixture in [
            include_str!("../../../tests/fixtures/cards/demo/basic_mountain.json"),
            include_str!("../../../tests/fixtures/cards/demo/basic_island.json"),
        ] {
            let mut card: serde_json::Value = serde_json::from_str(fixture).unwrap();
            card["source"]["rulesBaseline"] = json!(RULES_BASELINE);
            let id = card["cardDefId"].as_str().unwrap().to_owned();
            let definition = build
                .definitions
                .entry(id.clone())
                .or_insert_with(|| serde_json::from_value(card).unwrap());
            *definition = definition.clone().seal().unwrap();
            decks.push(json!({"deck":{"main":[{"cardDefId":id, "count":60}], "sideboard":[]}}));
        }
        let bytes = artifact::encode(&build, &Default::default()).unwrap();
        fs::write(game.0.join("cards.fpdb"), bytes).unwrap();
        fs::write(
            game.0.join("pack.json"),
            json!({"formatId":"standard","decks":decks}).to_string(),
        )
        .unwrap();
        game
    }

    fn run(&self, args: &[&str], commands: &str) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fineprint-cli"))
            .current_dir(&self.0)
            .args(["--db", "cards.fpdb", "--decks", "pack.json"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(commands.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn success(&self, args: &[&str], commands: &str) -> String {
        let output = self.run(args, commands);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}

#[test]
fn req_api_002_net_002_003_private_terminal_and_replay() {
    let game = Game::setup();
    let modes = game.success(&["--list"], "");
    assert_eq!(
        modes.lines().collect::<Vec<_>>(),
        ALL_PRESET_IDS
            .iter()
            .copied()
            .filter(|id| preset(id).is_some())
            .collect::<Vec<_>>()
    );
    // This fixture contains no commanders, and uses the fixed two-seat object IDs.
    for mode in PRESET_IDS {
        for (seat, other, own_id, hidden_id) in [("1", "2", 121, 128), ("2", "1", 128, 121)] {
            let output = game.success(&["--human",seat,"--format",mode,"--seed","42","--save","game.replay"],
                &format!("inspect x\ninspect {hidden_id}\ninspect OBJ_{own_id}\nexplain-legality 0\nview\n999\n0\nconcede\n"));
            assert!(output.contains("Battlefield (0)") && output.contains("Stack (0)"));
            assert!(output.contains(&format!("PLAYER_{seat} • Your hand")));
            assert!(!output.contains(&format!("PLAYER_{other} • Your hand")));
            assert!(output.contains("Inspection: None") && output.contains("Inspection: Some("));
            assert!(
                output.contains("legal: true") && output.contains("Invalid answer: unknown option")
            );
            assert!(output.contains(&format!(r#""viewerId": "PLAYER_{seat}""#)));
            assert!(output.contains(&format!(
                r#""type":"ChoiceMadeEvent","playerId":"PLAYER_{seat}""#
            )));
            assert!(output.contains(&format!("losers: [PlayerId({seat})], reason: Concede")));
            let saved = game.success(&["--load", "game.replay"], "");
            let result = output.lines().rev().take(2).collect::<Vec<_>>();
            assert!(result[0].starts_with("Hash 0x") && result[1].starts_with("Result "));
            assert_eq!(result, saved.lines().rev().take(2).collect::<Vec<_>>());
        }
    }
    for (args, message) in [
        (&["--players", "3"][..], "invalid player count"),
        (&["--human", "3"][..], "seat out of range"),
        (&["--human", "all"], "interactive terminal"),
        (&["--format", "invalid"], "unknown format"),
        (&["--human", "1"], "input closed"),
        (&["--seed"], "fineprint-cli"),
        (&["--db", "other"], "fineprint-cli"),
    ] {
        let output = game.run(args, "");
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    }
}
