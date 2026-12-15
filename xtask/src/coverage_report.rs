// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Aggregate-only CI output (REQ-ING-013, REQ-NFR-004). The local artifact
//! report includes source data and must never be routed to the job summary.

use fineprint_core::api::artifact::StatusCounts;
use fineprint_dsl::{card::SupportStatus, vocab::RulesVocabulary};
use fineprint_ingest::{
    grammar::Grammar,
    import::cli::import_cache,
    status::{self, Overrides},
    tokenize::TokenizerConfig,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::Path,
};

const TOP: usize = 20;

// Only constant grammar categories cross the publication boundary. Even a
// single-word name or an unexpected Unicode token cannot be copied through.
fn pattern(gap: &str) -> String {
    let body = gap
        .split_once(": ")
        .filter(|(prefix, _)| prefix.starts_with('f') && prefix.contains('a'))
        .map_or(gap, |(_, body)| body);
    body.split_whitespace()
        .take(10)
        .map(|word| {
            let token = word.trim_matches(|c: char| c.is_ascii_punctuation());
            match token.to_ascii_lowercase().as_str() {
                "when" | "whenever" | "at" => "TRG",
                "if" | "unless" => "COND",
                "until" | "during" => "DUR",
                "target" | "targets" => "TGT",
                "draw" | "draws" => "DRAW_OP",
                "destroy" | "exile" | "return" => "MOVE",
                "damage" | "deals" => "DMG",
                "counter" | "counters" => "CTR",
                "token" | "tokens" => "TOK",
                "enters" | "dies" | "leaves" => "EVT",
                "creature" | "permanent" | "card" | "spell" => "OBJ",
                "you" | "player" | "opponent" => "PLY",
                "one" | "two" | "three" | "x" => "#",
                _ if word.chars().any(char::is_numeric) => "#",
                _ if word.starts_with('{') => "SYM",
                _ => "_",
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default)]
struct Summary {
    counts: StatusCounts,
    patterns: BTreeMap<String, usize>,
}

impl Summary {
    fn add(&mut self, status: SupportStatus, gaps: &[String]) {
        match status {
            SupportStatus::Verified => self.counts.verified += 1,
            SupportStatus::AutoParsed => self.counts.auto_parsed += 1,
            SupportStatus::Partial => self.counts.partial += 1,
            SupportStatus::Unsupported => self.counts.unsupported += 1,
        }
        if matches!(status, SupportStatus::Partial | SupportStatus::Unsupported) {
            let distinct: BTreeSet<_> = gaps.iter().map(|g| pattern(g)).collect();
            for p in distinct.into_iter().filter(|p| !p.is_empty()) {
                *self.patterns.entry(p).or_default() += 1;
            }
        }
    }

    fn render(self, rejected: usize, skipped: usize) -> String {
        let c = self.counts;
        let mut out = format!(
            "## Parser coverage

| Status | Cards |
| --- | ---: |
| VERIFIED | {} |
| AUTO_PARSED | {} |
| PARTIAL | {} |
| UNSUPPORTED | {} |

Import rejections: {rejected}. Records without definitions: {skipped}.

### Top residue patterns

First ten tokens. `_` masks unknown words and `#` masks quantities.

| Pattern | Cards blocked |
| --- | ---: |
",
            c.verified, c.auto_parsed, c.partial, c.unsupported
        );
        let mut ranked: Vec<_> = self.patterns.into_iter().collect();
        ranked.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        for (p, n) in ranked.into_iter().take(TOP) {
            writeln!(out, "| `{p}` | {n} |").unwrap();
        }
        out
    }
}

fn measure(path: &Path) -> Option<String> {
    let imported = import_cache(path).ok()?;
    let records = imported.oracle.records.into_values().collect::<Vec<_>>();
    if records.is_empty() {
        return None;
    }
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().ok()?, &config);
    let build = status::build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).ok()?;
    let mut summary = Summary::default();
    for card in build.definitions.values() {
        summary.add(
            card.support_status,
            card.known_gaps.as_deref().unwrap_or_default(),
        );
    }
    Some(summary.render(
        imported.oracle.rejected.len(),
        records.len() - build.definitions.len(),
    ))
}

/// Print the aggregate Markdown to stdout. Diagnostics never include inputs.
pub fn run(args: &[String]) -> u8 {
    let [cache] = args else {
        eprintln!("usage: cargo xtask parser-coverage <cache-dir>");
        return 2;
    };
    let Some(report) = measure(Path::new(cache)) else {
        eprintln!("Cannot measure parser coverage from cache");
        return 1;
    };
    print!("{report}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ-ING-013, REQ-NFR-004. Exercise the real importer and grammar offline.
    #[test]
    fn synthetic_cache_does_not_disclose_source() {
        use fineprint_ingest::import::{ORACLE_CARDS_FILE, SCRYFALL_DIR};
        use std::fs;
        let base = std::env::temp_dir().join(format!("fp-coverage-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let dir = base.join(SCRYFALL_DIR);
        fs::create_dir(&dir).unwrap();
        let text = "Whenever Fizzlër Xylo meets named nimbulus, ~ gains 987654 fraggle.";
        let id = "00000000-0000-0000-0000-000000000100";
        let data = serde_json::json!([{"oracle_id":id,"name":"Fizzlër Xylo","layout":"normal","type_line":"Creature","mana_cost":"{2}","power":"2","toughness":"2","oracle_text":text}]);
        fs::write(dir.join(ORACLE_CARDS_FILE), data.to_string()).unwrap();
        let args = [base.to_string_lossy().into_owned()];
        assert_eq!(run(&args), 0);
        let result = measure(&base);
        fs::remove_dir_all(base).unwrap();
        assert_eq!(run(&args), 1);
        let report = result.unwrap();
        assert!(report.contains("TRG _ _ _ _ _ _ _ # _"), "{report}");
        for private in [
            id, text, "Fizzlër", "Xylo", "nimbulus", "~", "987654", "fraggle",
        ] {
            assert!(!report.to_lowercase().contains(&private.to_lowercase()));
        }
    }

    // REQ-ING-013, REQ-NFR-004. No fallback copies unrecognized text.
    #[test]
    fn grammar_categories_only() {
        assert_eq!(
            pattern("Until damage, exile counters tokens enters spell you one {W}"),
            "DUR DMG MOVE CTR TOK EVT OBJ PLY # SYM"
        );
        assert_eq!(pattern("::warning:: <tag> `secret` +１２/−３"), "_ _ _ #");
    }

    // REQ-ING-013, REQ-NFR-004. Rank after masking and deduplicate per definition.
    #[test]
    fn counts_and_bounded_patterns() {
        let mut summary = Summary::default();
        let gaps = ["f0a1: if ~ 765".into(), "f0a2: If zyx 112".into()];
        for status in [
            SupportStatus::Verified,
            SupportStatus::AutoParsed,
            SupportStatus::Partial,
            SupportStatus::Unsupported,
        ] {
            summary.add(status, &gaps);
        }
        for i in 0..=TOP {
            let gap = (0..10)
                .map(|bit| {
                    if i & (1 << bit) == 0 {
                        "target "
                    } else {
                        "if "
                    }
                })
                .collect::<String>();
            summary.add(SupportStatus::Partial, &[gap]);
        }
        let report = summary.render(3, 4);
        for status in ["VERIFIED", "AUTO_PARSED", "UNSUPPORTED"] {
            assert!(report.contains(&format!("| {status} | 1 |")));
        }
        assert!(report.contains("| PARTIAL | 22 |"));
        let mut rows = report.lines().filter(|l| l.starts_with("| `"));
        assert_eq!(rows.next(), Some("| `COND _ #` | 2 |"));
        assert_eq!(rows.count(), TOP - 1);
        assert_eq!(pattern(&"draw ".repeat(200)).len(), 79);
        assert_eq!(run(&[]), 2);
    }
}
