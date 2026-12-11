// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `cargo xtask golden record|check` (REQ-API-005, gate REQ-NFR-008): runs the built binary and
//! checks stdout, stderr and exit codes. Black-box; the temporary directories live under
//! `std::env::temp_dir()` and are removed at the end of each test.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A unique temporary directory, removed on drop.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("fp_golden_cli_{}_{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
        Tmp(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn sub(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(root())
        .arg("golden")
        .args(args)
        .output()
        .expect("run xtask")
}

fn run_raw(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .current_dir(root())
        .args(args)
        .output()
        .expect("run xtask")
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn s(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

fn lines_with<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    text.lines().filter(|l| l.starts_with(prefix)).collect()
}

/// Records seeds 1 2 3 into `dir` and returns the three file paths.
fn record(dir: &Path) -> Vec<PathBuf> {
    let o = run(&["record", "--out", s(dir), "1", "2", "3"]);
    assert_eq!(code(&o), 0, "record failed: {}", err(&o));
    (1..=3)
        .map(|n| dir.join(format!("pass_seed_{n}.fpreplay")))
        .collect()
}

/// REQ-API-005: `record` writes `pass_seed_<seed>.fpreplay` per seed and prints `WROTE` lines.
#[test]
fn req_api_005_record_writes_files() {
    let t = Tmp::new();
    let o = run(&["record", "--out", s(t.path()), "1", "2", "3"]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    let stdout = out(&o);
    assert_eq!(lines_with(&stdout, "WROTE").len(), 3, "stdout: {stdout}");
    for n in 1..=3 {
        let f = t.path().join(format!("pass_seed_{n}.fpreplay"));
        assert!(f.is_file(), "{f:?} written");
        assert!(fs::metadata(&f).unwrap().len() > 33);
        assert!(
            stdout.contains(&format!("pass_seed_{n}.fpreplay")),
            "WROTE names the file"
        );
    }
    let count = fs::read_dir(t.path()).unwrap().count();
    assert_eq!(count, 3, "only the three files");
    // Creates the output directory when it does not exist yet.
    let nested = t.sub("nested_out");
    let o = run(&["record", "--out", s(&nested), "9"]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    assert!(nested.join("pass_seed_9.fpreplay").is_file());
}

/// REQ-API-005: recording twice into two directories gives byte-identical files.
#[test]
fn req_api_005_record_is_deterministic() {
    let a = Tmp::new();
    let b = Tmp::new();
    let fa = record(a.path());
    let fb = record(b.path());
    for (x, y) in fa.iter().zip(fb.iter()) {
        assert_eq!(fs::read(x).unwrap(), fs::read(y).unwrap(), "{x:?}");
    }
    let one = fs::read(&fa[0]).unwrap();
    let two = fs::read(&fa[1]).unwrap();
    assert_ne!(one, two, "different seeds differ");
}

/// REQ-API-005: `check` passes on a directory, a file, with `--runs 3`, and with several paths.
#[test]
fn req_api_005_check_passes() {
    let t = Tmp::new();
    let files = record(t.path());
    let o = run(&["check", "--runs", "1", s(t.path())]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    let stdout = out(&o);
    assert_eq!(lines_with(&stdout, "PASS").len(), 3, "stdout: {stdout}");
    assert!(lines_with(&stdout, "FAIL").is_empty());
    assert!(
        stdout.lines().count() >= 4,
        "a summary line follows: {stdout}"
    );
    // Sorted by path.
    let order: Vec<usize> = (1..=3)
        .map(|n| stdout.find(&format!("pass_seed_{n}.fpreplay")).unwrap())
        .collect();
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "sorted by path: {stdout}"
    );

    // The default (10 runs) on one file, `--runs 3` on another (debug-build games are slow, so
    // the directory checks use `--runs 1`).
    let o = run(&["check", s(&files[0])]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    assert_eq!(lines_with(&out(&o), "PASS").len(), 1);

    let o = run(&["check", "--runs", "3", s(&files[1])]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    assert_eq!(lines_with(&out(&o), "PASS").len(), 1);

    let o = run(&["check", "--runs", "1", s(&files[2]), s(&files[0])]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    assert_eq!(lines_with(&out(&o), "PASS").len(), 2);

    // Recursive: a nested directory and a non-replay file are handled.
    let nest = t.sub("deeper");
    fs::create_dir_all(&nest).unwrap();
    fs::copy(&files[1], nest.join("copy.fpreplay")).unwrap();
    fs::write(t.sub("notes.txt"), b"not a replay").unwrap();
    let o = run(&["check", "--runs", "1", s(t.path())]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    assert_eq!(lines_with(&out(&o), "PASS").len(), 4);
}

/// REQ-API-005: a corrupted file fails with exit 1, `FAIL <file>` on stdout and an error line
/// naming the file on stderr; the other files still pass.
#[test]
fn req_api_005_check_fails_on_a_flipped_byte() {
    let t = Tmp::new();
    let files = record(t.path());
    let mut bytes = fs::read(&files[1]).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x01;
    fs::write(&files[1], &bytes).unwrap();
    let o = run(&["check", "--runs", "1", s(t.path())]);
    assert_eq!(code(&o), 1, "stdout: {}", out(&o));
    let stdout = out(&o);
    let fails = lines_with(&stdout, "FAIL");
    assert_eq!(fails.len(), 1, "stdout: {stdout}");
    assert!(fails[0].contains("pass_seed_2.fpreplay"));
    assert_eq!(lines_with(&stdout, "PASS").len(), 2);
    assert!(
        err(&o).contains("pass_seed_2.fpreplay"),
        "stderr: {}",
        err(&o)
    );
    // Checking the file directly.
    let o = run(&["check", "--runs", "1", s(&files[1])]);
    assert_eq!(code(&o), 1);
    assert!(out(&o).contains("FAIL"));
    // A truncated file and a garbage file.
    fs::write(&files[1], &bytes[..10]).unwrap();
    assert_eq!(code(&run(&["check", s(&files[1])])), 1);
    fs::write(&files[1], b"").unwrap();
    assert_eq!(code(&run(&["check", s(&files[1])])), 1);
}

/// REQ-API-005: a card library lacking a used card is drift: exit 1.
#[test]
fn req_api_005_check_with_missing_card_fails() {
    let t = Tmp::new();
    let files = record(t.path());
    let cards = t.sub("cards");
    fs::create_dir_all(&cards).unwrap();
    fs::copy(
        root().join("tests/fixtures/cards/lands/mana_land_black.json"),
        cards.join("mana_land_black.json"),
    )
    .unwrap();
    let o = run(&["check", "--cards", s(&cards), s(&files[0])]);
    assert_eq!(code(&o), 1, "stdout: {} stderr: {}", out(&o), err(&o));
    assert!(out(&o).contains("FAIL"));
    assert!(err(&o).contains("pass_seed_1.fpreplay"));
}

/// REQ-API-005: `--cards` selects the library for recording and checking; extra cards are not
/// drift.
#[test]
fn req_api_005_cards_option() {
    let t = Tmp::new();
    let cards = t.sub("cards");
    fs::create_dir_all(&cards).unwrap();
    for f in [
        "creatures/vanilla_green_2_2.json",
        "creatures/vanilla_red_3_1.json",
        "creatures/vanilla_blue_1_3.json",
    ] {
        let name = Path::new(f).file_name().unwrap();
        fs::copy(
            root().join("tests/fixtures/cards").join(f),
            cards.join(name),
        )
        .unwrap();
    }
    let outdir = t.sub("out");
    let o = run(&["record", "--cards", s(&cards), "--out", s(&outdir), "5"]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    let file = outdir.join("pass_seed_5.fpreplay");
    assert!(file.is_file());
    let o = run(&["check", "--runs", "1", "--cards", s(&cards), s(&file)]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    // The default (larger) library contains the same definitions plus more.
    let o = run(&["check", "--runs", "1", s(&file)]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
    // The options may come in either order.
    let o = run(&["check", s(&file), "--runs", "1", "--cards", s(&cards)]);
    assert_eq!(code(&o), 0, "stderr: {}", err(&o));
}

/// REQ-API-005: usage and I/O errors exit 2.
#[test]
fn req_api_005_usage_errors_exit_2() {
    let t = Tmp::new();
    let files = record(t.path());
    let empty = t.sub("empty");
    fs::create_dir_all(&empty).unwrap();
    let missing = t.sub("does_not_exist");
    let outdir = t.sub("o");
    let f0 = s(&files[0]).to_string();
    let td = s(t.path()).to_string();
    let od = s(&outdir).to_string();
    let ms = s(&missing).to_string();
    let em = s(&empty).to_string();
    let a_file_as_dir = format!("{f0}/sub");

    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("no subcommand", vec![]),
        ("unknown subcommand", vec!["nope"]),
        ("record without seeds", vec!["record", "--out", &od]),
        ("record without --out", vec!["record", "1"]),
        ("record --out without value", vec!["record", "1", "--out"]),
        ("seed not a number", vec!["record", "--out", &od, "abc"]),
        ("seed negative", vec!["record", "--out", &od, "-1"]),
        (
            "seed too large",
            vec!["record", "--out", &od, "99999999999999999999999"],
        ),
        (
            "seed one bad of several",
            vec!["record", "--out", &od, "1", "x"],
        ),
        ("check without a path", vec!["check"]),
        ("check --runs 0", vec!["check", "--runs", "0", &td]),
        ("check --runs x", vec!["check", "--runs", "x", &td]),
        ("check --runs negative", vec!["check", "--runs", "-3", &td]),
        ("check --runs without value", vec!["check", &td, "--runs"]),
        ("check unknown flag", vec!["check", "--flag", &td]),
        (
            "record unknown flag",
            vec!["record", "--flag", "--out", &od, "1"],
        ),
        ("check nonexistent path", vec!["check", &ms]),
        ("check empty directory", vec!["check", &em]),
        ("check --cards missing", vec!["check", "--cards", &ms, &f0]),
        (
            "record --cards missing",
            vec!["record", "--cards", &ms, "--out", &od, "1"],
        ),
        (
            "record unwritable --out",
            vec!["record", "--out", &a_file_as_dir, "1"],
        ),
    ];
    for (name, args) in cases {
        let o = run(&args);
        assert_eq!(code(&o), 2, "{name}: stdout {} stderr {}", out(&o), err(&o));
        assert!(
            !err(&o).is_empty(),
            "{name}: a usage/error message on stderr"
        );
    }
    // A usage error writes no file.
    assert!(!outdir.exists() || fs::read_dir(&outdir).unwrap().count() == 0);
    // An invalid card library (garbage JSON) is an error, not a pass.
    let bad = t.sub("badcards");
    fs::create_dir_all(&bad).unwrap();
    fs::write(bad.join("broken.json"), b"{ not json").unwrap();
    let o = run(&["check", "--cards", s(&bad), &f0]);
    assert_eq!(code(&o), 2, "stdout {} stderr {}", out(&o), err(&o));
    let o = run(&["record", "--cards", s(&bad), "--out", &od, "1"]);
    assert_eq!(code(&o), 2, "stdout {} stderr {}", out(&o), err(&o));
    // A directory without any card file at all.
    let o = run(&["check", "--cards", &em, &f0]);
    assert!(
        matches!(code(&o), 1 | 2),
        "an empty card library cannot satisfy the replay (stdout {})",
        out(&o)
    );
    // Not a golden command: the other commands are unaffected.
    assert_eq!(code(&run_raw(&["nonexistent-command"])), 2);
}
