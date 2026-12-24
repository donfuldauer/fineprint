// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Repository checkout contracts. Hosted branch protection and review outcomes
//! require separate evidence from GitHub at the milestone gate.

use std::{fs, path::Path};

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// Match complete configuration entries inside the named indentation block.
// Commented examples and keys from adjacent jobs must not satisfy a check.
fn block<'a>(text: &'a str, heading: &str) -> &'a str {
    let mut lines = text.split_inclusive('\n');
    let mut offset = 0;
    loop {
        let line = lines.next().unwrap_or_else(|| panic!("missing {heading}"));
        offset += line.len();
        if line.trim_end() == heading {
            break;
        }
    }
    let indent = heading.len() - heading.trim_start().len();
    let mut end = offset;
    for line in lines {
        let key = line.trim_start();
        if !key.is_empty() && !key.starts_with('#') && line.len() - key.len() <= indent {
            break;
        }
        end += line.len();
    }
    &text[offset..end]
}

fn require(text: &str, lines: &[&str]) {
    for expected in lines {
        assert!(
            text.lines().any(|line| line.trim() == *expected),
            "missing {expected}"
        );
    }
}

/// REQ-ARCH-003 — Check the published spellings at each language boundary.
#[test]
fn req_arch_003_package_and_binding_names() {
    for name in ["fineprint-core", "fineprint-ingest"] {
        let manifest = read(&format!("crates/{name}/Cargo.toml"));
        require(
            manifest
                .split("[package]")
                .nth(1)
                .unwrap()
                .split('[')
                .next()
                .unwrap(),
            &[&format!("name = \"{name}\"")],
        );
    }
    require(
        &read("include/fineprint.h"),
        &[
            "struct FpEngine *fp_engine_new(void);",
            "void fp_engine_free(struct FpEngine *engine);",
        ],
    );
    require(
        &read("bindings/dotnet/FinePrint.Core/FinePrint.Core.csproj"),
        &[
            "<RootNamespace>FinePrint</RootNamespace>",
            "<PackageId>FinePrint.Core</PackageId>",
        ],
    );
    require(
        &read("bindings/dotnet/FinePrint.Core/RulesEngine.cs"),
        &[
            "namespace FinePrint;",
            "public interface IRulesEngine : IDisposable",
            "public sealed class RulesEngine : IRulesEngine",
        ],
    );
    let wasm: serde_json::Value =
        serde_json::from_str(&read("bindings/wasm-js/package.json")).unwrap();
    assert_eq!(wasm["name"], "@fineprint/wasm");
    assert_eq!(wasm["exports"]["./fineprint.wasm"], "./dist/fineprint.wasm");
}

/// REQ-NFR-009 — The comparator's boundary fixtures live in xtask's
/// req_nfr_009_req_layer_005_medians_and_directions. Here check that the
/// hosted gate actually runs it with both measurements and propagates failure.
#[test]
fn req_nfr_009_phase_gate_uses_stored_baseline() {
    let workflow = read(".github/workflows/bench.yml");
    let events = block(&workflow, "on:");
    require(block(events, "  push:"), &["tags: [\"phase-*-green\"]"]);
    require(
        block(events, "  pull_request:"),
        &["- \"crates/**\"", "- \"xtask/**\""],
    );
    let job = block(&workflow, "  trend:");
    require(job, &["runs-on: ubuntu-latest", "if-no-files-found: error"]);
    require(
        block(job, "    env:"),
        &[
            r"PHASE_GATE: ${{ inputs.gate || startsWith(github.base_ref, 'review-base/') || startsWith(github.head_ref, 'gate/') || contains(github.event.pull_request.labels.*.name, 'review:gate') }}",
        ],
    );
    let compare = block(job, "      - name: Compare medians");
    require(
        block(compare, "        run: |"),
        &[
            "set -euo pipefail",
            r#"args+=("$RUNNER_TEMP/prior/medians.json")"#,
            r#"if [[ "$PHASE_GATE" == true ]]; then args+=(--gate); fi"#,
            r#"cargo run --release --locked -p xtask -- bench "$CRITERION_HOME" "$RUNNER_TEMP/medians.json" "${args[@]}" | tee -a "$GITHUB_STEP_SUMMARY""#,
        ],
    );
}

/// REQ-NFR-011 — Validate the CI inputs to the merge and main-status checks.
#[test]
fn req_nfr_011_ci_and_review_gates() {
    require(
        &read("Cargo.toml"),
        &["repository = \"https://github.com/donfuldauer/fineprint\""],
    );
    let workflow = read(".github/workflows/ci.yml");
    let events = block(&workflow, "on:");
    require(events, &["pull_request:"]);
    require(block(events, "  push:"), &["branches: [main]"]);
    let jobs = block(&workflow, "jobs:");
    let test = block(jobs, "  test:");
    require(
        test,
        &[
            "os: [ubuntu-latest, windows-latest, macos-latest]",
            "run: cargo test --workspace --locked",
            "run: cargo xtask coverage --input target/llvm-cov-summary.json",
        ],
    );
    require(
        block(
            test,
            "      - name: cargo test under coverage (measure line coverage)",
        ),
        &[
            "CARGO_PROFILE_DEV_OPT_LEVEL: \"1\"",
            "cargo llvm-cov --workspace --locked --all-targets",
        ],
    );
    require(
        block(test, "      - name: cargo test"),
        &["CARGO_PROFILE_DEV_OPT_LEVEL: \"1\""],
    );
    require(block(jobs, "  guards:"), &["run: cargo xtask guard all"]);
    require(
        block(jobs, "  differential:"),
        &[
            "name: differential (ubuntu-latest)",
            "CARGO_PROFILE_DEV_DEBUG: \"0\"",
            "CARGO_PROFILE_DEV_OPT_LEVEL: \"1\"",
            "run: cargo test --workspace --locked --features fineprint-core/full-recompute",
            "run: cargo test --workspace --locked --test spec_layers_cache_diff --test spec_layers_cache_diff_state",
            "run: cargo test --workspace --locked --features fineprint-core/full-recompute --test spec_layers_cache_diff --test spec_layers_cache_diff_state",
            "FINEPRINT_DIFF_DIR: ${{ github.workspace }}/target/differential/cached",
            "FINEPRINT_DIFF_DIR: ${{ github.workspace }}/target/differential/full",
            "if ! diff -r \"$cached\" \"$full\" > /dev/null; then",
        ],
    );
    let status = block(jobs, "  main-status:");
    require(
        status,
        &["if: always() && github.event_name != 'pull_request' && github.ref == 'refs/heads/main'"],
    );
    let needs = status
        .lines()
        .find_map(|l| l.trim().strip_prefix("needs: [")?.strip_suffix(']'))
        .unwrap();
    for name in [
        "fmt",
        "clippy",
        "test",
        "guards",
        "req-coverage",
        "pzl",
        "differential",
        "golden",
        "wasm",
        "dotnet",
        "c-abi",
    ] {
        assert!(
            needs.split(',').any(|v| v.trim() == name),
            "{name} absent from main status"
        );
        assert!(
            !block(jobs, &format!("  {name}:"))
                .lines()
                .any(|l| l.trim() == "continue-on-error: true")
        );
    }
    let rabbit = read(".coderabbit.yaml");
    let review = block(&rabbit, "reviews:");
    require(review, &["request_changes_workflow: true"]);
    require(block(review, "  auto_review:"), &["- \"^review-base/.*\""]);
}

/// REQ-ARCH-001, REQ-NFR-001, REQ-NFR-004 and REQ-NFR-005.
/// Both sides use the shared Rust DSL, while the offline compiler and grammar
/// stay out of the engine dependency set. Client data belongs outside the tree.
#[test]
fn req_arch_001_compiler_boundary() {
    let channel = read("rust-toolchain.toml");
    let version = channel
        .lines()
        .find_map(|l| l.strip_prefix("channel = \"")?.strip_suffix('"'))
        .unwrap();
    let parts: Vec<_> = version.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|s| s.parse::<u32>().is_ok()));
    let workspace = read("Cargo.toml");
    for name in ["core", "dsl", "ingest"] {
        require(&workspace, &[&format!("\"crates/fineprint-{name}\",")]);
    }
    let engine = read("crates/fineprint-core/Cargo.toml");
    let compiler = read("crates/fineprint-ingest/Cargo.toml");
    require(&engine, &["fineprint-dsl.workspace = true"]);
    require(
        &compiler,
        &[
            "fineprint-dsl.workspace = true",
            "pest.workspace = true",
            "pest_derive.workspace = true",
        ],
    );
    for line in engine.lines().filter(|l| !l.trim_start().starts_with('#')) {
        for offline in ["fineprint-ingest", "pest", "pest_derive"] {
            assert!(
                !line.split([' ', '.', '"', '=']).any(|word| word == offline),
                "{line}"
            );
        }
    }
    require(
        &read(".gitignore"),
        &["ingest-cache/", "*.fpdb", "scryfall-*.json"],
    );
}

/// REQ-NFR-007. CI fetches the baseline into an ignored directory and
/// checks the committed digests. Empty entries are reserved for exclusions.
#[test]
fn req_nfr_007_citation_index_and_fetch() {
    require(&read(".gitignore"), &["cr-cache/"]);
    require(
        &read(".github/workflows/cr.yml"),
        &[
            "path: cr-cache",
            "run: cargo xtask cr fetch",
            "run: cargo xtask cr fetch --force",
            "run: cargo xtask cr check",
        ],
    );
    let index: serde_json::Value = serde_json::from_str(&read("docs/cr-citations.json")).unwrap();
    assert_eq!(index["hashAlgorithm"], "sha256-normalized-v1");
    let citations = index["citations"].as_object().unwrap();
    assert!(!citations.is_empty());
    for (id, entry) in citations {
        let digest = entry["sha256"]
            .as_str()
            .unwrap_or_else(|| panic!("no digest for {id}"));
        assert_eq!(digest.len(), 64, "{id}");
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
        assert!(!entry["locations"].as_array().unwrap().is_empty(), "{id}");
    }
}

/// REQ-NFR-012. All distribution manifests expose the same SPDX license.
#[test]
fn req_nfr_012_distribution_licenses() {
    require(&read("LICENSE"), &["Mozilla Public License Version 2.0"]);
    let manifest = read("Cargo.toml");
    let members = manifest
        .split_once("members = [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0;
    let mut count = 0;
    for member in members
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.strip_suffix("\","))
    {
        require(
            &read(&format!("{member}/Cargo.toml")),
            &["license = \"MPL-2.0\""],
        );
        count += 1;
    }
    assert!(count > 0);
    require(
        &read("bindings/dotnet/FinePrint.Core/FinePrint.Core.csproj"),
        &["<PackageLicenseExpression>MPL-2.0</PackageLicenseExpression>"],
    );
    let wasm: serde_json::Value =
        serde_json::from_str(&read("bindings/wasm-js/package.json")).unwrap();
    assert_eq!(wasm["license"], "MPL-2.0");
}
