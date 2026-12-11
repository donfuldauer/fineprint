// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Guard test: the engine core performs no I/O and reads no clock or environment
//! (REQ-API-001, SRS 13.1 "No internal I/O", "Clocks are host-side"). Black-box: written from
//! the FP-077 brief only.
//!
//! A source scan of `crates/fineprint-core/src/**/*.rs` (test-only files skipped, `//`
//! comments stripped). The test itself reads files; the engine may not.

use std::path::{Path, PathBuf};

/// Tokens that indicate I/O, clock, environment, process, thread or OS-randomness access.
const FORBIDDEN: [&str; 12] = [
    "std::fs",
    "std::env",
    "std::time",
    "SystemTime",
    "Instant::now",
    "std::net",
    "std::process",
    "std::thread",
    "std::io::stdin",
    "println!",
    "eprintln!",
    "getrandom",
];

/// Exact file names of test-only helpers, skipped by the scan.
const TEST_ONLY_NAMES: [&str; 4] = [
    "tests.rs",
    "test_support.rs",
    "test_host.rs",
    "test_helpers.rs",
];

/// Whether a source file is test-only (skipped by the scan).
fn is_test_only(path: &Path) -> bool {
    let file = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let by_name = file.ends_with("_tests.rs")
        || TEST_ONLY_NAMES.contains(&file)
        || file.starts_with("tests_");
    // Files inside a `tests/` directory of `src` are unit-test modules.
    let in_tests_dir = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        == Some("tests");
    by_name || in_tests_dir
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// The line without its `//` comment (a plain cut at the first `//`).
fn strip_comment(line: &str) -> &str {
    match line.find("//") {
        Some(i) => &line[..i],
        None => line,
    }
}

/// REQ-API-001: no I/O, clock or environment access anywhere in the engine core sources,
/// including the API facade.
#[test]
fn engine_core_has_no_io_clock_or_environment_access() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let api = src.join("api");
    assert!(api.is_dir(), "the API facade lives in src/api/");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let scanned: Vec<&PathBuf> = files.iter().filter(|p| !is_test_only(p)).collect();
    assert!(
        scanned.iter().any(|p| p.starts_with(&api)),
        "at least one src/api/ file is scanned"
    );
    assert!(scanned.iter().any(|p| p.ends_with("lib.rs")));
    let mut hits = Vec::new();
    for path in scanned {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        for (n, line) in text.lines().enumerate() {
            let code = strip_comment(line);
            for tok in FORBIDDEN {
                if code.contains(tok) {
                    hits.push(format!("{}:{}: {tok}", path.display(), n + 1));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "forbidden I/O, clock or environment access:\n{}",
        hits.join("\n")
    );
}

/// REQ-API-001: the scan itself detects each forbidden token (it is not vacuous) and ignores
/// comments.
#[test]
fn scanner_detects_tokens_and_ignores_comments() {
    for tok in FORBIDDEN {
        let line = format!("let x = {tok};");
        assert!(strip_comment(&line).contains(tok));
        let commented = format!("let x = 1; // {tok}");
        assert!(!strip_comment(&commented).contains(tok));
    }
    assert!(is_test_only(Path::new("src/a/b_tests.rs")));
    assert!(is_test_only(Path::new("src/a/tests.rs")));
    assert!(is_test_only(Path::new("src/a/test_host.rs")));
    assert!(!is_test_only(Path::new("src/api/mod.rs")));
}
