// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Stages 9–10 (REQ-ING-000, REQ-ING-013, REQ-ING-014). Client-local builds only.
//! Fine Print does not host or distribute the results. Clients redistributing
//! databases are responsible for complying with Scryfall's terms and Wizards'
//! Fan Content Policy where applicable.

use crate::{
    grammar::Grammar,
    import::{
        DEFAULT_CACHE, MAX_INPUT_BYTES, ORACLE_CARDS_FILE, SCRYFALL_DIR, bulk, cli::import_cache,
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
    collections::BTreeMap,
    ffi::OsString,
    io::Write,
    path::{Path, PathBuf},
};
#[cfg(test)]
mod tests;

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
                    .is_some_and(|d| d.source.oracle_text_hash != c.current_hash)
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
pub const USAGE: &str = "build --out <file.fpdb> [--cache <dir>] [--overrides <dir>] [--previous <file.fpdb>] [--report <file.json>]";

fn options(args: &[OsString]) -> Result<BTreeMap<&str, PathBuf>, String> {
    let mut out = BTreeMap::new();
    for pair in args.chunks(2) {
        let key = pair[0].to_str().ok_or(USAGE)?;
        let Some(value) = pair.get(1) else {
            return Err(USAGE.into());
        };
        if !matches!(
            key,
            "--out" | "--cache" | "--overrides" | "--previous" | "--report"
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
    let grammar = Grammar::new(
        RulesVocabulary::bundled().map_err(|_| "invalid vocabulary")?,
        &config,
    );
    let built = status::build(&records, &grammar, &overrides, &previous)
        .map_err(|_| "invalid build inputs")?;
    // The standalone runner exercises the serialized .pzl, separately from
    // the status stage's in-engine checks. Never emit a package whose eligible
    // definitions cannot reproduce their smoke evidence.
    let mut smoke_count = 0u64;
    for card in built.definitions.values() {
        use fineprint_dsl::card::SupportStatus;
        if matches!(
            card.support_status,
            SupportStatus::AutoParsed | SupportStatus::Verified
        ) {
            crate::tests::run_with_catalog(card, &built.definitions)
                .map_err(|_| "generated smoke test failed")?;
            smoke_count += 1;
        }
    }
    let sets = printings(cache, &imported.oracle_cards.sha256, &built)?;
    let bytes = encode(&built, &sets).map_err(|_| "cannot encode database")?;
    let compiled = CompiledDatabase::decode(&bytes).map_err(|_| "cannot validate database")?;
    let manifest = compiled.manifest();
    let report_bytes = if report.is_some() {
        let summary = serde_json::json!({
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
        to_canonical_vec(&summary).map_err(|_| "cannot encode report")?
    } else {
        Vec::new()
    };
    write_atomic(&output, &bytes).map_err(|_| "cannot write database")?;
    if let Some(report) = report {
        if report.exists()
            && same_file::is_same_file(&output, &report).map_err(|_| "cannot check report path")?
        {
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
