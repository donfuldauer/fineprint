// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Repository automation for Fine Print.
//!
//! Commands: `parser-coverage <cache-dir>`, `coverage [--input <file>]`, `guard <headers|card-data|card-branch|all>`,
//! `cr <fetch|index|check>`, `pzl [--cards <dir>] <path>...` and
//! `golden <record|check> [options]` (replay logs, REQ-API-005).
//! Run as `cargo xtask <command>` (alias in `.cargo/config.toml`).

// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]

mod client_matrix;
mod coverage;
mod coverage_report;
mod cr;
mod demo_db;
mod golden;
mod guard;
mod lumen_db;
mod pzl;

use std::process::ExitCode;

const USAGE: &str = "usage: cargo xtask <command>\n  fuzz <seed> <games> <output-dir>\n  parser-coverage <cache-dir>\n  coverage [--input <llvm-cov-summary.json>]\n  guard <headers|card-data|card-branch|all>\n  cr <fetch|index|check> [options]\n  pzl [--cards <dir>] <path.pzl|dir>...\n  client-matrix\n  demo-acceptance\n  demo-db [--games <count>] [--seed <first>]\n  lumen-db [--games <count> [<format>]]\n  bench <criterion-dir> <output.json> [baseline.json [--gate]]\n  golden record [--cards <dir>] --out <dir> <seed>...\n  golden check [--cards <dir>] [--runs <n>] <path.fpreplay|dir>...";

/// Dispatch a command line (without the program name) and return the exit code.
fn dispatch(args: &[String]) -> u8 {
    match args.split_first() {
        Some((cmd, rest)) if cmd == "fuzz" => demo_db::fuzz::run(rest),
        Some((cmd, [])) if cmd == "demo-acceptance" => {
            demo_db::full_demo_matches_interactive_engine();
            0
        }
        Some((cmd, [])) if cmd == "client-matrix" => client_matrix::run(),
        Some((cmd, rest)) if cmd == "demo-db" => demo_db::run(rest),
        Some((cmd, rest)) if cmd == "lumen-db" => lumen_db::run(rest),
        Some((cmd, rest)) if cmd == "parser-coverage" => coverage_report::run(rest),
        Some((cmd, rest)) if cmd == "coverage" => coverage::run(rest),
        Some((cmd, rest)) if cmd == "guard" => guard::run(rest),
        Some((cmd, rest)) if cmd == "cr" => cr::run(rest),
        Some((cmd, rest)) if cmd == "pzl" => pzl::run(rest),
        Some((cmd, rest)) if cmd == "bench" => demo_db::bench::run(rest),
        Some((cmd, rest)) if cmd == "golden" => golden::run(rest),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(dispatch(&args))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REQ-NFR-008, REQ-TEST-001, REQ-API-005: unknown or missing commands, `pzl` without a path
    /// or with an unreadable path, and `golden` without a valid subcommand, exit 2.
    #[test]
    fn req_nfr_008_dispatch_usage() {
        assert_eq!(dispatch(&[]), 2);
        assert_eq!(dispatch(&["demo-acceptance".into(), "--short".into()]), 2);
        assert_eq!(dispatch(&["nope".to_string()]), 2);
        assert_eq!(dispatch(&["guard".to_string()]), 2);
        assert_eq!(dispatch(&["coverage".to_string(), "--x".to_string()]), 2);
        assert_eq!(dispatch(&["cr".to_string()]), 2);
        assert_eq!(dispatch(&["cr".to_string(), "nope".to_string()]), 2);
        assert_eq!(dispatch(&["pzl".to_string()]), 2);
        assert_eq!(
            dispatch(&["pzl".to_string(), "/nonexistent/xtask-pzl".to_string()]),
            2
        );
        assert_eq!(dispatch(&["golden".to_string()]), 2);
        assert_eq!(dispatch(&["golden".to_string(), "nope".to_string()]), 2);
    }
}
