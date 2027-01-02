// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Stages 9–10 (REQ-ING-000, REQ-ING-013, REQ-ING-014). Client-local builds only.
//! Fine Print does not host or distribute the results. Clients redistributing
//! databases are responsible for complying with Scryfall's terms and Wizards'
//! Fan Content Policy where applicable.

use crate::{
    grammar::{Grammar, Readings},
    import::{
        DEFAULT_CACHE, MAX_INPUT_BYTES, ORACLE_CARDS_FILE, SCRYFALL_DIR, bulk,
        cli::{import_cache, report_aliases_records},
        read_capped,
    },
    status::{self, Build, Overrides},
    tokenize::TokenizerConfig,
    vocab::cli::write_atomic,
};
use fineprint_base::hash::sha256;
pub use fineprint_core::api::artifact::Printings;
use fineprint_core::api::artifact::{CompiledDatabase, MAX_DATABASE_BYTES};
use fineprint_dsl::{canonical::to_canonical_vec, vocab::RulesVocabulary};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
#[cfg(test)]
mod tests;
mod update;
pub use update::run_update;

/// Encode an unsigned database including tokens, tests, vocabulary and coverage.
///
/// # Errors
/// Rejects invalid, unsealed or oversized inputs.
pub fn encode(build: &Build, sets: &Printings) -> Result<Vec<u8>, String> {
    encode_signed(build, sets, |_| Ok(Vec::new()))
}

/// Encode a database using a client signer on the 32-byte SHA-256 payload
/// digest. An empty signature explicitly requests unsigned output.
///
/// # Errors
/// Propagates signer failures as well as format and validation errors.
pub fn encode_signed(
    build: &Build,
    sets: &Printings,
    sign: impl FnOnce(&[u8; 32]) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let stale = build
        .changes
        .iter()
        .filter(|(key, c)| {
            c.stale_override
                && build
                    .definitions
                    .get(*key)
                    .is_some_and(|d| d.source.rules_text_hash != c.current_hash)
        })
        .map(|(id, c)| (id.clone(), c.current_hash.clone()))
        .collect();
    CompiledDatabase::encode(
        &build.definitions,
        sets,
        &build.behavioral_tests,
        stale,
        sign,
    )
}

/// Usage for the offline build subcommand.
pub const USAGE: &str = "build --out <file.fpdb> [--cache <dir>] [--overrides <dir>] [--readings <file.json>] [--previous <file.fpdb>] [--spellbooks <AtomicCards.json>] [--report <file.json>]";

fn options(args: &[OsString]) -> Result<BTreeMap<&str, PathBuf>, String> {
    let mut out = BTreeMap::new();
    for pair in args.chunks(2) {
        let key = pair[0].to_str().ok_or(USAGE)?;
        let Some(value) = pair.get(1) else {
            return Err(USAGE.into());
        };
        if !matches!(
            key,
            "--out"
                | "--cache"
                | "--overrides"
                | "--readings"
                | "--previous"
                | "--spellbooks"
                | "--report"
        ) || value.is_empty()
            || value.to_string_lossy().starts_with("--")
            || out.insert(key, PathBuf::from(value)).is_some()
        {
            return Err(USAGE.into());
        }
    }
    if !out.contains_key("--out") {
        return Err(USAGE.into());
    }
    Ok(out)
}

// Read printing metadata from exactly the imported source, including on a cache refresh.
fn printings(cache: &Path, expected: &str, build: &Build) -> Result<Printings, String> {
    let input = read_capped(
        &cache.join(SCRYFALL_DIR).join(ORACLE_CARDS_FILE),
        MAX_INPUT_BYTES,
    )
    .map_err(|_| "cannot read cached set metadata")?;
    if sha256(&input).to_hex() != expected {
        return Err("cached input changed during build".into());
    }
    let mut sets = Printings::new();
    bulk::visit(&input, |_, value| {
        if let Some(v) = value
            && let Some(id) = v.get("oracle_id").and_then(|id| id.as_str())
            && build.definitions.contains_key(id)
            && let Some(set) = v
                .get("set")
                .and_then(|s| s.as_str())
                .filter(|s| !s.is_empty())
        {
            sets.entry(id.to_owned())
                .or_default()
                .insert(set.to_owned());
        }
    })
    .map_err(|_| "invalid printing metadata")?;
    Ok(sets)
}

fn target(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent
        .canonicalize()
        .map_err(|_| "invalid output directory")?
        .join(path.file_name().ok_or("invalid output name")?))
}

/// Runs the smoke test of every complete definition. `failed` gets the definitions that don't pass.
fn verify_generated(
    built: &Build,
    workers: usize,
    failed: &Mutex<BTreeSet<String>>,
) -> Result<usize, String> {
    use fineprint_dsl::card::SupportStatus;
    let eligible: Vec<_> = built
        .definitions
        .values()
        .filter(|card| {
            matches!(
                card.support_status,
                SupportStatus::AutoParsed | SupportStatus::Verified
            )
        })
        .collect();
    check_ordered(&eligible, workers, |card| {
        crate::tests::verify_with_catalog(card, &built.definitions).map_err(|why| {
            let reason = why.chars().take(512).collect::<String>();
            let id = card.card_def_id.chars().take(128).collect::<String>();
            if let Ok(mut failed) = failed.lock() {
                failed.insert(card.card_def_id.clone());
            }
            format!("generated smoke test failed for {id:?}: {reason:?}")
        })
    })
}

// Each runner owns its world. No game or artifact state depends on scheduling.
// Keep diagnostics bounded and in the same definition order on every machine.
fn check_ordered<T: Sync>(
    jobs: &[T],
    workers: usize,
    check: impl Fn(&T) -> Result<(), String> + Sync,
) -> Result<usize, String> {
    const SAMPLE: usize = 8;
    let chunk = |items: &[T]| {
        let mut failures = 0;
        let mut reasons = Vec::new();
        for item in items {
            if let Err(why) = check(item) {
                failures += 1;
                if reasons.len() < SAMPLE {
                    reasons.push(why);
                }
            }
        }
        (failures, reasons)
    };
    let workers = workers.clamp(1, 4);
    let results = if workers == 1 || jobs.len() < 64 || cfg!(target_family = "wasm") {
        vec![chunk(jobs)]
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .chunks(jobs.len().div_ceil(workers))
                .map(|items| {
                    (
                        items,
                        std::thread::Builder::new()
                            .stack_size(8 * 1024 * 1024)
                            .spawn_scoped(scope, || chunk(items)),
                    )
                })
                .collect();
            handles
                .into_iter()
                .map(|(items, handle)| match handle {
                    Ok(h) => h.join().map_err(|_| "generated smoke worker failed"),
                    Err(_) => Ok(chunk(items)),
                })
                .collect::<Result<Vec<_>, _>>()
        })?
    };
    let total = results.iter().map(|(n, _)| n).sum::<usize>();
    if total == 0 {
        return Ok(jobs.len());
    }
    let sample = results
        .into_iter()
        .flat_map(|(_, v)| v)
        .take(SAMPLE)
        .collect::<Vec<_>>();
    Err(format!(
        "{total} failure(s) in {} generated smoke tests: {}",
        jobs.len(),
        sample.join(" | ")
    ))
}

fn run(args: &[OsString]) -> Result<String, String> {
    let args = options(args)?;
    let output = target(&args["--out"])?;
    let report = args.get("--report").map(|p| target(p)).transpose()?;
    if report.as_ref() == Some(&output) {
        return Err("database and report paths conflict".into());
    }
    let cache = args
        .get("--cache")
        .map_or_else(|| Path::new(DEFAULT_CACHE), PathBuf::as_path);
    let previous = if let Some(path) = args.get("--previous") {
        let bytes = read_capped(path, MAX_DATABASE_BYTES as u64)
            .map_err(|_| "cannot read previous database")?;
        CompiledDatabase::decode(&bytes)
            .map_err(|_| "invalid previous database")?
            .cards()
            .iter()
            .map(|d| (d.card_def_id.clone(), d.clone()))
            .collect()
    } else {
        BTreeMap::new()
    };
    let overrides = args
        .get("--overrides")
        .map(|path| Overrides::load(path))
        .transpose()
        .map_err(|_| "invalid override directory")?
        .unwrap_or_default();
    let imported = import_cache(cache).map_err(|_| "cannot import cached inputs")?;
    let records = imported.oracle.records.into_values().collect::<Vec<_>>();
    let config = TokenizerConfig::default();
    let mut grammar = Grammar::new(
        RulesVocabulary::bundled().map_err(|_| "invalid vocabulary")?,
        &config,
    );
    let spellbooks = if let Some(path) = args.get("--spellbooks") {
        if report_aliases_records(path, &output)
            || report
                .as_ref()
                .is_some_and(|r| report_aliases_records(path, r))
        {
            return Err("spellbooks input and output paths conflict".into());
        }
        let bytes = read_capped(path, MAX_INPUT_BYTES).map_err(|_| "cannot read spellbooks")?;
        let atomic =
            crate::import::mtgjson::parse_atomic(&bytes).map_err(|_| "invalid spellbooks input")?;
        let pools = grammar.load_spellbooks(&atomic, &records);
        Some(
            serde_json::json!({"sha256":sha256(&bytes).to_hex(),"bytes":bytes.len(),"pools":pools}),
        )
    } else {
        None
    };
    let readings = match args.get("--readings") {
        Some(path) => {
            if report_aliases_records(path, &output)
                || report
                    .as_ref()
                    .is_some_and(|r| report_aliases_records(path, r))
            {
                return Err("readings input and output paths conflict".into());
            }
            let bytes = read_capped(path, MAX_INPUT_BYTES).map_err(|_| "cannot read readings")?;
            Readings::from_json(&bytes)?
        }
        None => Readings::default(),
    };
    let mut problems = readings.problems();
    grammar.set_readings(readings);
    let mut built = status::build(&records, &grammar, &overrides, &previous)
        .map_err(|_| "invalid build inputs")?;
    // The standalone runner exercises the serialized .pzl, separately from
    // the status stage's in-engine checks. Never emit a package whose eligible
    // definitions cannot reproduce their smoke evidence.
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let failed = Mutex::default();
    let smoke_count = match verify_generated(&built, workers, &failed) {
        Ok(count) => count,
        Err(why) => {
            // A written reading that doesn't work leaves its own card unread, not the whole
            // database unbuilt. Any other failure is one of the parser.
            let failed = failed.into_inner().map_err(|_| "smoke tests failed")?;
            for card in &failed {
                if !grammar.drop_readings(card) {
                    return Err(why);
                }
                problems.push(format!("{card}: the smoke test of its readings failed"));
            }
            built = status::build(&records, &grammar, &overrides, &previous)
                .map_err(|_| "invalid build inputs")?;
            verify_generated(&built, workers, &Mutex::default())?
        }
    };
    let sets = printings(cache, &imported.oracle_cards.sha256, &built)?;
    let bytes = encode(&built, &sets).map_err(|_| "cannot encode database")?;
    let compiled = CompiledDatabase::decode(&bytes).map_err(|_| "cannot validate database")?;
    let manifest = compiled.manifest();
    let report_bytes = if report.is_some() {
        let mut summary = serde_json::json!({
            "root":manifest.root, "counts":manifest.counts, "coverage":manifest.coverage,
            "sources":{
                "oracleCards":imported.oracle_cards.to_json_value(),
                "rulings":imported.rulings_source.map(|s|s.to_json_value())
            },
            "issues":built.issues,
            "rejected":imported.oracle.rejected.len(),
            "smokeTestsPassed":smoke_count,
            "rulingCandidates":crate::tests::triage(&imported.rulings)
        });
        if !problems.is_empty() {
            summary["readingProblems"] = serde_json::json!(problems);
        }
        if let Some(details) = spellbooks {
            summary["sources"]["spellbooks"] = details;
        }
        to_canonical_vec(&summary).map_err(|_| "cannot encode report")?
    } else {
        Vec::new()
    };
    write_atomic(&output, &bytes).map_err(|_| "cannot write database")?;
    if let Some(report) = report {
        if report_aliases_records(&output, &report) {
            return Err("database and report paths conflict".into());
        }
        write_atomic(&report, &report_bytes).map_err(|_| "cannot write report")?;
    }
    Ok(format!(
        "database built: {} definitions, {} tokens, {} import rejections, {} records without definitions, root {}",
        compiled.cards().len(),
        manifest.tokens.len(),
        imported.oracle.rejected.len(),
        records.len().saturating_sub(compiled.cards().len()),
        manifest.root
    ))
}

/// Run the offline command. No source names, behavioral scripts or rule text
/// are printed to stdout or stderr.
pub fn run_build(args: &[OsString], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    match run(args) {
        Ok(summary) => {
            if writeln!(stdout, "{summary}").is_ok() {
                0
            } else {
                2
            }
        }
        Err(msg) => {
            let _ = writeln!(stderr, "build: {msg}");
            2
        }
    }
}
