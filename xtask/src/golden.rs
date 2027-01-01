// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `cargo xtask golden record|check`: the golden-replay harness (REQ-API-005).
//!
//! ```text
//! cargo xtask golden corpus --out <dir>
//! cargo xtask golden matrix --out <dir>
//! cargo xtask golden record [--cards <dir>] --out <dir> <seed>...
//! cargo xtask golden check  [--cards <dir>] [--runs <n>] <path.fpreplay|dir>...
//! ```
//!
//! The card library (`--cards`, default `tests/fixtures/cards` under the workspace root:
//! `git rev-parse --show-toplevel`, else the current directory) is every `*.json` under it,
//! sorted by path; every definition must pass the strict loader. `record` plays the scripted
//! pass-only game of `fineprint_core::replay::record_scripted_game` for each seed and writes
//! `<out>/pass_seed_<seed>.fpreplay` (creating `<out>`), printing `WROTE <file>`. `check`
//! takes `.fpreplay` files or directories (searched recursively, sorted by path), replays each
//! `--runs` times (default 10) on fresh engines with `fineprint_core::replay::check_golden`, and
//! prints `PASS <file>` or `FAIL <file>` on stdout (for a failure, `<file>: <error>` on stderr),
//! then a summary line.
//!
//! Exit codes: 0 every file passed (or every replay was written); 1 a file failed (malformed,
//! drift, diverged) or a recording failed; 2 usage or I/O error (no subcommand, an unknown
//! option, no seed or no path, a seed that is not a `u64`, `--runs` not a positive integer, an
//! unreadable path, a path holding no `.fpreplay`, an unreadable or invalid card library, an
//! unwritable `--out`).

mod modes;

use std::io::Read;
use std::path::{Path, PathBuf};

use fineprint_core::replay::{
    FILE_EXTENSION, MAX_REPLAY_BYTES, ReplayError, check_golden, record_scripted_game,
};
use fineprint_core::scenario::StateHost;

const USAGE: &str = "usage: cargo xtask golden record [--cards <dir>] --out <dir> <seed>...\n       cargo xtask golden check [--cards <dir>] [--runs <n>] <path.fpreplay|dir>...";

/// The default number of replay runs per file.
const DEFAULT_RUNS: usize = 10;

/// Runs the `golden` command; returns the exit code.
pub fn run(args: &[String]) -> u8 {
    match args.split_first() {
        Some((cmd, [flag, out]))
            if matches!(cmd.as_str(), "corpus" | "matrix") && flag == "--out" =>
        {
            let generate = if cmd == "corpus" {
                corpus
            } else {
                modes::record
            };
            match generate(Path::new(out)) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("golden corpus: {e}");
                    1
                }
            }
        }
        Some((cmd, rest)) if cmd == "record" => record(rest),
        Some((cmd, rest)) if cmd == "check" => check(rest),
        _ => {
            eprintln!("golden: a subcommand is needed\n{USAGE}");
            2
        }
    }
}

/// REQ-CORE-006 / REQ-NFR-003 / REQ-TEST-001. Produce one shared input for all
/// bindings. The logs contain the expected hash after every accepted decision.
fn corpus(out: &Path) -> Result<(), String> {
    use fineprint_bot::RandomLegal;
    use fineprint_core::{
        api::{IRulesEngine, MatchConfig, RulesEngine},
        format::{DeckEntry, DeckSubmission, TimeoutPolicy, preset},
        replay::ReplayRecorder,
    };
    use fineprint_dsl::card::CardDefinitionDSL;
    use serde_json::{Value, json};
    use std::fs;
    let dir = out.join("cards");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut definitions = Vec::new();
    let mut cards = Vec::new();
    let mut main = Vec::new();
    for (i, name) in ["demo/basic_plains", "creatures/vanilla_white_1_1"]
        .iter()
        .enumerate()
    {
        let bytes = fs::read(workspace_root().join(format!("tests/fixtures/cards/{name}.json")))
            .map_err(|e| e.to_string())?;
        let def = CardDefinitionDSL::from_json(&bytes).map_err(|e| e.to_string())?;
        main.push(DeckEntry {
            card_def_id: def.card_def_id.clone(),
            count: 3,
        });
        definitions.push(def);
        cards.push(serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string())?);
        fs::write(dir.join(format!("{i}.json")), bytes).map_err(|e| e.to_string())?;
    }
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main,
        sideboard: Vec::new(),
    };
    let mut format = preset("core-duel").ok_or("missing format")?;
    format.deck.min_main = 6;
    format.starting_hand_size = 4;
    format.banlist_ref = None;
    format.timeout_policy = TimeoutPolicy::AutoPassThenDefaultChoice;
    let config = MatchConfig {
        format,
        decks: vec![deck; 2],
        starting_player: None,
    };
    let mut cases = Vec::new();
    for (name, seed) in [
        ("bot", 42_u64),
        ("bot-max", u64::MAX),
        ("timeout-concede", 7),
        ("timeout-deckout", 11),
    ] {
        let mut engine = ReplayRecorder::new(RulesEngine::new());
        if !engine
            .register_card_definitions(definitions.clone())
            .rejected
            .is_empty()
        {
            return Err("synthetic definitions rejected".into());
        }
        let session = engine
            .create_match(config.clone(), seed)
            .map_err(|e| e.to_string())?;
        if name.starts_with("bot") {
            RandomLegal::new(!seed)
                .play(&mut engine, session, 512)
                .map_err(|e| format!("{name}: {e:?}"))?;
        } else {
            // Regression scripts exercise both the timeout and concession replay tags.
            let mut ended = false;
            for i in 0..512 {
                let q = engine
                    .get_pending_choice(session)
                    .map_err(|e| e.to_string())?
                    .ok_or("missing decision")?;
                let step = if name == "timeout-concede" && i == 3 {
                    engine.concede(session, q.chooser)
                } else {
                    engine.submit_timeout(session, q.chooser)
                }
                .map_err(|e| e.to_string())?;
                if step.game_over.is_some() {
                    ended = true;
                    break;
                }
            }
            if !ended {
                return Err(format!("{name} exceeded decision budget"));
            }
        }
        let log = engine
            .export_replay_log(session)
            .map_err(|e| e.to_string())?;
        let bytes = log.encode().map_err(|e| e.to_string())?;
        fs::write(out.join(format!("{name}.fpreplay")), bytes).map_err(|e| e.to_string())?;
        cases.push(json!({"name":name,"actions":log.actions.len(),"hash":log.final_state_hash()}));
    }
    fs::write(
        out.join("manifest.json"),
        json!({"cards":cards,"cases":cases}).to_string(),
    )
    .map_err(|e| e.to_string())
}

/// The parsed options of a subcommand.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    cards: Option<PathBuf>,
    out: Option<PathBuf>,
    runs: Option<usize>,
    positional: Vec<String>,
}

/// Parses `args`; `allowed` names the options taking a value (`--cards`, `--out`, `--runs`).
fn parse(args: &[String], allowed: &[&str]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.starts_with("--") {
            if !allowed.contains(&a.as_str()) {
                return Err(format!("unknown option {a}"));
            }
            let value = match it.next() {
                Some(v) if !v.starts_with("--") => v,
                _ => return Err(format!("{a} needs a value")),
            };
            match a.as_str() {
                "--cards" => o.cards = Some(PathBuf::from(value)),
                "--out" => o.out = Some(PathBuf::from(value)),
                _ => match value.parse::<usize>() {
                    Ok(n) if n > 0 => o.runs = Some(n),
                    _ => return Err(format!("--runs needs a positive integer, not {value:?}")),
                },
            }
        } else {
            o.positional.push(a.clone());
        }
    }
    Ok(o)
}

/// `golden record`.
fn record(args: &[String]) -> u8 {
    let o = match parse(args, &["--cards", "--out"]) {
        Ok(o) => o,
        Err(e) => return usage(&e),
    };
    let Some(out) = o.out else {
        return usage("record needs --out <dir>");
    };
    if o.positional.is_empty() {
        return usage("record needs at least one seed");
    }
    let mut seeds = Vec::new();
    for s in &o.positional {
        match s.parse::<u64>() {
            Ok(seed) => seeds.push(seed),
            Err(_) => return usage(&format!("the seed {s:?} is not a u64")),
        }
    }
    let library = match library(o.cards) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("golden: {e}");
            return 2;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("golden: cannot create {}: {e}", out.display());
        return 2;
    }
    let cards: Vec<&[u8]> = library.iter().map(Vec::as_slice).collect();
    for seed in seeds {
        let bytes = match record_scripted_game(&cards, seed) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("golden: recording seed {seed} failed: {e}");
                return 1;
            }
        };
        let file = out.join(format!("pass_seed_{seed}.{FILE_EXTENSION}"));
        if let Err(e) = std::fs::write(&file, bytes) {
            eprintln!("golden: cannot write {}: {e}", file.display());
            return 2;
        }
        println!("WROTE {}", file.display());
    }
    0
}

/// `golden check`.
fn check(args: &[String]) -> u8 {
    let o = match parse(args, &["--cards", "--runs"]) {
        Ok(o) => o,
        Err(e) => return usage(&e),
    };
    if o.positional.is_empty() {
        return usage("check needs at least one .fpreplay path");
    }
    let paths: Vec<PathBuf> = o.positional.iter().map(PathBuf::from).collect();
    let files = match discover(&paths) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("golden: {e}");
            return 2;
        }
    };
    let library = match library(o.cards) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("golden: {e}");
            return 2;
        }
    };
    let cards: Vec<&[u8]> = library.iter().map(Vec::as_slice).collect();
    let runs = o.runs.unwrap_or(DEFAULT_RUNS);
    let mut failed = 0usize;
    for file in &files {
        let bytes = match read_bounded(file) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("golden: cannot read {}: {e}", file.display());
                return 2;
            }
        };
        match check_golden(&bytes, &cards, runs) {
            Ok(_) => println!("PASS {}", file.display()),
            Err(ReplayError::CardDefinition(e)) => {
                eprintln!("golden: invalid card library: {e}");
                return 2;
            }
            Err(e) => {
                failed += 1;
                println!("FAIL {}", file.display());
                eprintln!("{}: {e}", file.display());
            }
        }
    }
    if failed == 0 {
        let noun = if files.len() == 1 {
            "replay"
        } else {
            "replays"
        };
        println!("golden: {} {noun} passed ({runs} runs each)", files.len());
        0
    } else {
        eprintln!("golden: {failed} of {} replays failed", files.len());
        1
    }
}

fn usage(message: &str) -> u8 {
    eprintln!("golden: {message}\n{USAGE}");
    2
}

/// Reads `file`, at most `MAX_REPLAY_BYTES + 1` bytes, so a huge file is refused as
/// `TooLarge` without being held in memory (R12).
fn read_bounded(file: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(MAX_REPLAY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Workspace root: `git rev-parse --show-toplevel`, else the current directory.
fn workspace_root() -> PathBuf {
    std::process::Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The bytes of every card definition of the library (`cards`, else the default), sorted by
/// path; every definition must pass the strict loader (R11).
fn library(cards: Option<PathBuf>) -> Result<Vec<Vec<u8>>, String> {
    let dir = cards.unwrap_or_else(|| workspace_root().join("tests/fixtures/cards"));
    let meta = std::fs::metadata(&dir)
        .map_err(|e| format!("cannot read the card library {}: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!(
            "the card library {} is not a directory",
            dir.display()
        ));
    }
    let mut files = Vec::new();
    walk(&dir, "json", &mut files)?;
    files.sort();
    if files.is_empty() {
        return Err(format!(
            "the card library {} holds no .json file",
            dir.display()
        ));
    }
    let mut host = StateHost::new();
    let mut out = Vec::new();
    for f in files {
        let bytes = std::fs::read(&f).map_err(|e| format!("cannot read {}: {e}", f.display()))?;
        host.add_card_json(&bytes)
            .map_err(|e| format!("card library {}: {e}", f.display()))?;
        out.push(bytes);
    }
    Ok(out)
}

/// Every `.fpreplay` file named by `paths`, each directory's files sorted; an error for an
/// unreadable path or a path that holds no `.fpreplay` file.
fn discover(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for p in paths {
        let meta = std::fs::metadata(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        let mut found = Vec::new();
        if meta.is_dir() {
            walk(p, FILE_EXTENSION, &mut found)?;
            found.sort();
        } else if is_ext(p, FILE_EXTENSION) {
            found.push(p.clone());
        }
        if found.is_empty() {
            return Err(format!("{} holds no .{FILE_EXTENSION} file", p.display()));
        }
        out.extend(found);
    }
    Ok(out)
}

fn is_ext(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e == ext)
}

/// Collects the files with extension `ext` under `dir` (not following directory symlinks).
fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        paths.push(entry.path());
    }
    paths.sort();
    for p in paths {
        let meta = std::fs::symlink_metadata(&p)
            .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        if meta.is_dir() {
            walk(&p, ext, out)?;
        } else if is_ext(&p, ext) {
            out.push(p);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    fn cards() -> String {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/fixtures/cards")
            .display()
            .to_string()
    }

    /// A fresh, unique temporary directory.
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fineprint-xtask-golden-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// One synthetic card of the repository library, in its own directory.
    fn one_card_library(name: &str) -> PathBuf {
        let dir = temp(name);
        std::fs::copy(
            PathBuf::from(cards()).join("creatures/vanilla_green_2_2.json"),
            dir.join("card.json"),
        )
        .expect("copy");
        dir
    }

    /// REQ-API-005, REQ-NFR-008: argument parsing.
    #[test]
    fn req_api_005_parse() {
        let o = parse(
            &s(&["--cards", "c", "--runs", "3", "a", "b"]),
            &["--cards", "--runs"],
        )
        .expect("parses");
        assert_eq!(
            o,
            Options {
                cards: Some(PathBuf::from("c")),
                out: None,
                runs: Some(3),
                positional: s(&["a", "b"]),
            }
        );
        assert!(parse(&s(&["--out", "o"]), &["--cards", "--runs"]).is_err());
        assert!(parse(&s(&["--runs"]), &["--runs"]).is_err());
        assert!(parse(&s(&["--runs", "--cards"]), &["--runs", "--cards"]).is_err());
        assert!(parse(&s(&["--runs", "0"]), &["--runs"]).is_err());
        assert!(parse(&s(&["--runs", "-1"]), &["--runs"]).is_err());
        assert!(parse(&s(&["--runs", "x"]), &["--runs"]).is_err());
    }

    /// REQ-API-005, REQ-NFR-008: usage and I/O errors exit 2.
    #[test]
    fn req_api_005_usage_errors_exit_2() {
        let out = temp("usage");
        let o = out.display().to_string();
        let c = cards();
        for args in [
            vec![],
            vec!["nope"],
            vec!["record"],
            vec!["record", "1"],
            vec!["record", "--out", &o],
            vec!["record", "--out", &o, "x"],
            vec!["record", "--out", &o, "-1"],
            vec!["record", "--bogus", "1", "--out", &o, "1"],
            vec![
                "record",
                "--cards",
                "/nonexistent/fineprint-cards",
                "--out",
                &o,
                "1",
            ],
            vec!["check"],
            vec!["check", "--runs", "0", &o],
            vec!["check", "--runs", "many", &o],
            vec!["check", "--out", &o, &o],
            vec!["check", "/nonexistent/fineprint-golden"],
            vec!["check", &o],
            vec!["check", "--cards", &o, &c],
        ] {
            assert_eq!(run(&s(&args)), 2, "{args:?}");
        }
        // A card library that is a file, or holds an invalid definition.
        let bad = temp("badlib");
        std::fs::write(bad.join("x.json"), b"{}").expect("write");
        let replay = bad.join("r.fpreplay");
        std::fs::write(&replay, b"junk").expect("write");
        let r = replay.display().to_string();
        assert_eq!(
            run(&s(&["check", "--cards", &bad.display().to_string(), &r])),
            2
        );
        assert_eq!(run(&s(&["check", "--cards", &r, &r])), 2);
        // An --out that cannot be created (a file is in the way).
        let blocked = bad.join("x.json").join("sub").display().to_string();
        let lib = one_card_library("blocked");
        assert_eq!(
            run(&s(&[
                "record",
                "--cards",
                &lib.display().to_string(),
                "--out",
                &blocked,
                "1"
            ])),
            2
        );
        let _ = std::fs::remove_dir_all(&out);
        let _ = std::fs::remove_dir_all(&bad);
        let _ = std::fs::remove_dir_all(&lib);
    }

    /// REQ-API-005: record writes the replays, check passes them (exit 0) and fails a tampered
    /// or a drifted one (exit 1).
    #[test]
    fn req_api_005_record_then_check() {
        let lib = one_card_library("lib");
        let l = lib.display().to_string();
        let out = temp("out").join("nested");
        let o = out.display().to_string();
        assert_eq!(
            run(&s(&["record", "--cards", &l, "--out", &o, "1", "2"])),
            0
        );
        let one = out.join("pass_seed_1.fpreplay");
        let two = out.join("pass_seed_2.fpreplay");
        assert!(one.is_file() && two.is_file());
        assert_eq!(run(&s(&["check", "--cards", &l, "--runs", "1", &o])), 0);
        assert_eq!(
            run(&s(&[
                "check",
                "--cards",
                &l,
                "--runs",
                "1",
                &one.display().to_string()
            ])),
            0
        );
        // A tampered file fails.
        let bad = out.join("bad.fpreplay");
        let mut bytes = std::fs::read(&one).expect("read");
        bytes[10] ^= 0x01;
        std::fs::write(&bad, bytes).expect("write");
        assert_eq!(run(&s(&["check", "--cards", &l, "--runs", "1", &o])), 1);
        std::fs::remove_file(&bad).expect("remove");
        // Another card library: the replay's card is missing (drift).
        let other = temp("other");
        std::fs::copy(
            PathBuf::from(cards()).join("creatures/vanilla_red_3_1.json"),
            other.join("card.json"),
        )
        .expect("copy");
        assert_eq!(
            run(&s(&[
                "check",
                "--cards",
                &other.display().to_string(),
                "--runs",
                "1",
                &one.display().to_string()
            ])),
            1
        );
        let _ = std::fs::remove_dir_all(lib);
        let _ = std::fs::remove_dir_all(other);
        let _ = std::fs::remove_dir_all(out.parent().expect("parent"));
    }

    /// REQ-CORE-006, REQ-TEST-001, REQ-NFR-003: full manifest and rejection of drift.
    #[test]
    fn req_core_006_shared_corpus() {
        let dir = temp("matrix");
        let out = dir.to_str().unwrap();
        assert_eq!(run(&s(&["corpus", "--out", out])), 0);
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        let cases = manifest["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 4);
        let defs = library(Some(dir.join("cards"))).unwrap();
        let cards: Vec<_> = defs.iter().map(Vec::as_slice).collect();
        for case in cases {
            let path = dir.join(format!("{}.fpreplay", case["name"].as_str().unwrap()));
            let bytes = std::fs::read(path).unwrap();
            let mut log = fineprint_core::replay::ReplayLog::decode(&bytes).unwrap();
            assert_eq!(case["actions"], log.actions.len());
            assert_eq!(case["hash"], log.final_state_hash());
            assert!(!log.actions.is_empty());
            log.state_hashes[1] = format!("0x{}", "0".repeat(64));
            let corrupted = log.encode().unwrap();
            assert!(matches!(
                check_golden(&corrupted, &cards, 1),
                Err(ReplayError::Diverged { applied: 1, .. })
            ));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// REQ-API-005: the default card library is the repository's.
    #[test]
    fn req_api_005_default_library() {
        let lib = library(None).expect("the repository card library loads");
        assert!(!lib.is_empty());
        assert_eq!(library(Some(PathBuf::from(cards()))).expect("loads"), lib);
    }
}
