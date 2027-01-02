// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `cargo xtask guard <headers|card-data|card-branch|all>`: repository guards.
//!
//! Every scanner is a pure function over `(path, content)`; only [`tracked_files`] touches the
//! file system and git. Violations print as `path:line: message` on stderr.
//!
//! # headers (REQ-NFR-012)
//!
//! Every tracked file with extension `.rs .cs .c .cpp .h .ts .js .py .gd .gdshader .gdshaderinc`
//! must contain the MPL-2.0 header sentence within its first 20 lines (after an optional `#!`
//! shebang line). Each line is
//! stripped of a leading comment marker (`//`, `///`, `//!`, `#`, `/*`, `*`, `<!--`) and
//! surrounding whitespace, the lines are joined with single spaces and whitespace is collapsed;
//! the result must contain [`HEADER_SENTENCE`] (case-sensitive containment). Skipped: paths
//! with a `target/`, `node_modules/` or `dist/` directory component. Generated files need the
//! header too.
//!
//! # card-data (REQ-NFR-004, REQ-ARCH-001, REQ-NFR-007)
//!
//! File-name checks apply to every path: a tracked file is rejected when it ends in `.fpdb`,
//! `.fpup` or `.cr.txt`, or its name matches a bulk-data shape (case-insensitive, see `BULK_NAMES`).
//! Content checks are skipped under `docs/` and `.github/ISSUE_TEMPLATE`; elsewhere a file is
//! rejected when it is a `.json` file with a rules text key (including import spellings), or has five or
//! more lines that start with a rules-number shape (three digits, a dot, digits, optional
//! letter, optional dot, a space) followed by prose of at least three words. Content scans
//! apply to valid UTF-8 files; a file of 5 MiB or more outside the exempt directories is an
//! explicit "scan incomplete" violation. A comment such as `// CR 613.8b` does not match.
//!
//! # card-branch (REQ-DSL-013, REQ-ARCH-001)
//!
//! Only `.rs` files under `crates/fineprint-core/` are scanned. After a lexical pass that blanks
//! comments and string contents, a line is rejected when it compares card identity (an
//! member of `CARD_IDENTS`, including `source_id`, `sourceId`, `card_def_id` and `name`,
//! which also covers `.name()` and `.card_def_id()`) with a string literal:
//!
//! - `x.card_def_id == "..."`, `"..." != card.name` (either operand order, raw strings too);
//! - `matches!(card_name.as_str(), "...")`, and `match card.name.as_str() { "..." => .. }`
//!   (the arms are scanned until the closing brace);
//! - `card.name.eq("...")` and `card.name.eq_ignore_ascii_case("...")` (`.as_str() == "..."`
//!   is covered by the first form).
//!
//! Also checks multiline comparisons, method chains and matches, including raw literals.
//! Not caught: names stored in a local alias first, non-literal constants, byte strings, and
//! identifiers hidden by macros. Exempt: files under `crates/fineprint-core/src/support/`, and
//! any line carrying the marker `// guard-allow: card-branch (<reason>)` with a non-empty
//! reason (see [`ALLOW_MARKER`]).

use std::fmt;
use std::process::Command;

/// The sentence every source header must contain after normalisation.
pub const HEADER_SENTENCE: &str = "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.";

/// Extensions that need the header.
const HEADER_EXTS: [&str; 11] = [
    "rs",
    "cs",
    "c",
    "cpp",
    "h",
    "ts",
    "js",
    "py",
    "gd",
    "gdshader",
    "gdshaderinc",
];

/// Directory components whose files are skipped by the header guard.
const HEADER_SKIP_DIRS: [&str; 3] = ["target", "node_modules", "dist"];

/// Path prefixes exempt from card-data.
const CARD_DATA_EXEMPT: [&str; 2] = ["docs/", ".github/ISSUE_TEMPLATE"];

/// Bulk-data file-name shapes (lower-case prefix, lower-case suffix).
const BULK_NAMES: [(&str, &str); 10] = [
    ("scryfall-", ".json"),
    ("oracle-cards-", ".json"),
    ("default-cards-", ".json"),
    ("all-cards-", ".json"),
    ("unique-artwork-", ".json"),
    ("rulings-", ".json"),
    ("atomiccards", ".json"),
    ("allprintings", ".json"),
    ("allidentifiers", ".json"),
    ("", ".fpdb"),
    ("", ".fpup"),
];

/// Largest file whose content is scanned by card-data.
const MAX_SCAN_BYTES: usize = 5 * 1024 * 1024;

/// Number of CR-shaped lines that make a file look like rules text.
const CR_LINE_THRESHOLD: usize = 5;

/// Card-branch scan root.
const CARD_BRANCH_ROOT: &str = "crates/fineprint-core/";

/// Paths exempt from card-branch (keyed maps live here).
pub const CARD_BRANCH_ALLOWED_PATHS: [&str; 1] = ["crates/fineprint-core/src/support/"];

/// Per-line exemption marker; a non-empty reason in parentheses must follow.
pub const ALLOW_MARKER: &str = "// guard-allow: card-branch (";

/// Identifiers that denote card identity.
const CARD_IDENTS: [&str; 13] = [
    "card_def_id",
    "cardDefId",
    "card_name",
    "cardName",
    "cardDefinitionId",
    "card_definition_id",
    "oracle_id",
    "oracleId",
    "source_id",
    "sourceId",
    "name",
    "def_id",
    "definition_id",
];

/// One guard violation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Violation {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// 1-based line, when the violation has one.
    pub line: Option<usize>,
    /// Human-readable message.
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "{}:{}: {}", self.path, l, self.message),
            None => write!(f, "{}: {}", self.path, self.message),
        }
    }
}

/// Which guard to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// License headers.
    Headers,
    /// Committed card data.
    CardData,
    /// Card-specific branches in the engine.
    CardBranch,
}

impl Guard {
    /// Name used on the command line and in the summary.
    pub fn name(self) -> &'static str {
        match self {
            Guard::Headers => "headers",
            Guard::CardData => "card-data",
            Guard::CardBranch => "card-branch",
        }
    }
}

/// A tracked file with its bytes.
#[derive(Debug, Clone)]
pub struct SourceFile {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Raw content.
    pub bytes: Vec<u8>,
}

fn violation(path: &str, line: Option<usize>, message: impl Into<String>) -> Violation {
    Violation {
        path: path.to_string(),
        line,
        message: message.into(),
    }
}

// ---------------------------------------------------------------------------------------------
// headers
// ---------------------------------------------------------------------------------------------

fn strip_comment_markers(line: &str) -> &str {
    let mut s = line.trim();
    loop {
        let before = s;
        for m in ["///", "//!", "//", "/*", "<!--", "#", "*"] {
            if let Some(rest) = s.strip_prefix(m) {
                s = rest.trim_start();
                break;
            }
        }
        if s == before {
            break;
        }
    }
    s.trim_end_matches("*/").trim_end_matches("-->").trim()
}

/// Header text of a file: first 20 lines (after a shebang), comment markers stripped,
/// whitespace collapsed.
fn normalised_head(content: &str) -> String {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut lines = content.lines().peekable();
    if lines.peek().is_some_and(|l| l.starts_with("#!")) {
        lines.next();
    }
    let joined: Vec<&str> = lines.take(20).map(strip_comment_markers).collect();
    joined
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// REQ-NFR-012: report a missing MPL-2.0 header in a source file.
pub fn check_headers(path: &str, content: &str) -> Vec<Violation> {
    let (dirs, file) = match path.rsplit_once('/') {
        Some((d, f)) => (d, f),
        None => ("", path),
    };
    if dirs.split('/').any(|c| HEADER_SKIP_DIRS.contains(&c)) {
        return Vec::new();
    }
    let ext = file.rsplit_once('.').map(|(_, e)| e);
    if !ext.is_some_and(|e| HEADER_EXTS.contains(&e)) {
        return Vec::new();
    }
    if normalised_head(content).contains(HEADER_SENTENCE) {
        Vec::new()
    } else {
        vec![violation(
            path,
            Some(1),
            "missing MPL-2.0 header in the first 20 lines",
        )]
    }
}

// ---------------------------------------------------------------------------------------------
// card-data
// ---------------------------------------------------------------------------------------------

fn card_data_exempt(path: &str) -> bool {
    CARD_DATA_EXEMPT.iter().any(|p| path.starts_with(p))
}

/// REQ-NFR-004: path-only card-data checks (apply to every path, including exempt directories).
pub fn check_card_data_path(path: &str) -> Vec<Violation> {
    let mut out = Vec::new();
    let database = path.ends_with(".fpdb") || path.ends_with(".fpup");
    if database {
        out.push(violation(
            path,
            None,
            "card database artifact must not be committed",
        ));
    }
    if path.ends_with(".cr.txt") {
        out.push(violation(
            path,
            None,
            "Comprehensive Rules text must not be committed",
        ));
    }
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    for (prefix, suffix) in BULK_NAMES {
        if name.starts_with(prefix) && name.ends_with(suffix) && !database {
            out.push(violation(
                path,
                None,
                "file name matches a card bulk-data shape",
            ));
            break;
        }
    }
    out
}

fn line_of(content: &str, byte_idx: usize) -> usize {
    content
        .get(..byte_idx)
        .map_or(0, |s| s.matches('\n').count())
        + 1
}

/// True when `line` starts with a rules-number shape followed by prose.
fn is_cr_line(line: &str) -> bool {
    let b = line.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    if !(at(0).is_ascii_digit()
        && at(1).is_ascii_digit()
        && at(2).is_ascii_digit()
        && at(3) == b'.')
    {
        return false;
    }
    let mut i = 4;
    while at(i).is_ascii_digit() {
        i += 1;
    }
    if i == 4 {
        return false;
    }
    if at(i).is_ascii_lowercase() {
        i += 1;
    }
    if at(i) == b'.' {
        i += 1;
    }
    if at(i) != b' ' {
        return false;
    }
    let rest = line.get(i + 1..).unwrap_or("").trim();
    rest.chars().next().is_some_and(char::is_alphabetic) && rest.split_whitespace().count() >= 3
}

/// REQ-NFR-004: content card-data checks. `content` is `None` when the file is too large or
/// not UTF-8 (the scan is then skipped).
pub fn check_card_data_content(path: &str, content: Option<&str>) -> Vec<Violation> {
    let Some(content) = content else {
        return Vec::new();
    };
    if card_data_exempt(path) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if path.ends_with(".json") {
        let keys = [
            concat!("\"oracle", "_text\""),
            concat!("\"oracle", "Text\""),
            "\"rules_text\"",
            "\"rulesText\"",
        ];
        let mut first: Option<usize> = None;
        for key in keys {
            for (idx, _) in content.match_indices(key) {
                let after = content.get(idx + key.len()..).unwrap_or("");
                if after.trim_start().starts_with(':') {
                    first = Some(first.map_or(idx, |f| f.min(idx)));
                }
            }
        }
        if let Some(idx) = first {
            out.push(violation(
                path,
                Some(line_of(content, idx)),
                "JSON carries a rules text key (card data must not be committed)",
            ));
        }
    }
    let cr: Vec<usize> = content
        .lines()
        .enumerate()
        .filter(|(_, l)| is_cr_line(l))
        .map(|(i, _)| i + 1)
        .collect();
    if cr.len() >= CR_LINE_THRESHOLD {
        out.push(violation(
            path,
            cr.first().copied(),
            format!(
                "{} lines look like numbered rules text (rules text must not be committed)",
                cr.len()
            ),
        ));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// card-branch
// ---------------------------------------------------------------------------------------------

/// Blank `//` and `/* */` comments and replace string-literal contents by `x`, keeping line
/// structure. Returns one string per line.
fn lex_lines(content: &str) -> Vec<String> {
    let c: Vec<char> = content.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let blank = |ch: char| if ch == '\n' { '\n' } else { ' ' };
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let ch = at(i);
        let prev_ident = out
            .chars()
            .last()
            .is_some_and(|p| p.is_alphanumeric() || p == '_');
        if ch == '/' && at(i + 1) == '/' {
            while i < c.len() && at(i) != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if ch == '/' && at(i + 1) == '*' {
            // block comments nest; blank until the depth returns to zero
            out.push_str("  ");
            i += 2;
            let mut depth = 1usize;
            while i < c.len() && depth > 0 {
                if at(i) == '/' && at(i + 1) == '*' {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if at(i) == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                } else {
                    out.push(blank(at(i)));
                    i += 1;
                }
            }
        } else if ch == 'r' && !prev_ident && (at(i + 1) == '"' || at(i + 1) == '#') {
            let mut hashes = 0;
            while at(i + 1 + hashes) == '#' {
                hashes += 1;
            }
            if at(i + 1 + hashes) == '"' {
                out.push('r');
                for _ in 0..hashes {
                    out.push('#');
                }
                out.push('"');
                i += 2 + hashes;
                while i < c.len() {
                    if at(i) == '"' && (0..hashes).all(|k| at(i + 1 + k) == '#') {
                        break;
                    }
                    out.push(if at(i) == '\n' { '\n' } else { 'x' });
                    i += 1;
                }
                if i < c.len() {
                    out.push('"');
                    for _ in 0..hashes {
                        out.push('#');
                    }
                    i += 1 + hashes;
                }
            } else {
                out.push('r');
                i += 1;
            }
        } else if ch == '"' {
            out.push('"');
            i += 1;
            while i < c.len() && at(i) != '"' {
                if at(i) == '\\' {
                    out.push('x');
                    i += 1;
                }
                if i < c.len() {
                    out.push(if at(i) == '\n' { '\n' } else { 'x' });
                    i += 1;
                }
            }
            if i < c.len() {
                out.push('"');
                i += 1;
            }
        } else if ch == '\'' {
            if at(i + 1) == '\\' {
                // escaped char literal: skip to the closing quote (bounded)
                let mut j = i + 2;
                while j < c.len() && j < i + 12 && at(j) != '\'' && at(j) != '\n' {
                    j += 1;
                }
                if at(j) == '\'' {
                    out.push_str("' '");
                    i = j + 1;
                } else {
                    out.push('\'');
                    i += 1;
                }
            } else if at(i + 2) == '\'' && at(i + 1) != '\'' && at(i + 1) != '\n' {
                out.push_str("' '");
                i += 3;
            } else {
                out.push('\'');
                i += 1;
            }
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out.split('\n').map(str::to_string).collect()
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// True when the text mentions one of the card-identity identifiers.
fn has_card_ident(text: &str) -> bool {
    text.split(|c: char| !is_ident_char(c))
        .any(|w| CARD_IDENTS.contains(&w))
}

fn starts_with_literal(s: &str) -> bool {
    let t = s.trim_start();
    if t.starts_with('"') {
        return true;
    }
    t.strip_prefix('r')
        .is_some_and(|r| r.trim_start_matches('#').starts_with('"'))
}

fn ends_with_literal(s: &str) -> bool {
    s.trim_end().trim_end_matches('#').ends_with('"')
}

/// The operand expression ending at the end of `text`.
fn back_operand(text: &str) -> &str {
    let t = text.trim_end();
    let mut depth = 0i32;
    let mut start = t.len();
    for (idx, ch) in t.char_indices().rev() {
        match ch {
            ')' | ']' => {
                depth += 1;
                start = idx;
            }
            '(' | '[' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                start = idx;
            }
            _ if depth > 0 => start = idx,
            c if is_ident_char(c) || matches!(c, '.' | '&' | '*' | ':') => start = idx,
            _ => break,
        }
    }
    t.get(start..).unwrap_or("")
}

/// The operand expression starting at the beginning of `text`.
fn fwd_operand(text: &str) -> &str {
    let t = text.trim_start();
    let mut depth = 0i32;
    let mut end = 0;
    for (idx, ch) in t.char_indices() {
        match ch {
            '(' | '[' => {
                depth += 1;
                end = idx + 1;
            }
            ')' | ']' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                end = idx + 1;
            }
            c if depth > 0 => end = idx + c.len_utf8(),
            c if is_ident_char(c) || matches!(c, '.' | '&' | '*' | ':') => end = idx + c.len_utf8(),
            _ => break,
        }
    }
    t.get(..end).unwrap_or("")
}

/// `==` / `!=` with a string literal on one side and a card identifier on the other.
fn compares_literal(line: &str) -> bool {
    for op in ["==", "!="] {
        for (idx, _) in line.match_indices(op) {
            let left = line.get(..idx).unwrap_or("");
            let right = line.get(idx + 2..).unwrap_or("");
            if starts_with_literal(right) && has_card_ident(back_operand(left)) {
                return true;
            }
            if ends_with_literal(left) && has_card_ident(fwd_operand(right)) {
                return true;
            }
        }
    }
    false
}

/// `matches!(<card expr>, "...")`.
fn matches_macro_literal(line: &str) -> bool {
    for (idx, pat) in line.match_indices("matches!(") {
        let rest = line.get(idx + pat.len()..).unwrap_or("");
        let mut depth = 0i32;
        let mut comma = None;
        for (i, ch) in rest.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                ',' if depth == 0 => {
                    comma = Some(i);
                    break;
                }
                _ => {}
            }
        }
        if let Some(c) = comma {
            let expr = rest.get(..c).unwrap_or("");
            let after = rest.get(c + 1..).unwrap_or("");
            if has_card_ident(expr) && starts_with_literal(after) {
                return true;
            }
        }
    }
    false
}

/// `<card expr>.eq("...")` and `<card expr>.eq_ignore_ascii_case("...")`.
fn eq_method_literal(line: &str) -> bool {
    for pat in [
        ".eq(",
        ".eq_ignore_ascii_case(",
        ".starts_with(",
        ".ends_with(",
        ".contains(",
    ] {
        for (idx, _) in line.match_indices(pat) {
            let recv = back_operand(line.get(..idx).unwrap_or(""));
            let arg = line.get(idx + pat.len()..).unwrap_or("");
            // A bare `name` can be a wire-format validator, or a nested
            // constructor. Require an identity receiver for substring tests.
            let identity = if pat.starts_with(".eq") {
                has_card_ident(recv)
            } else {
                recv.split(['.', '('])
                    .take_while(|s| !s.contains(')'))
                    .any(|word| {
                        CARD_IDENTS.contains(&word) && (word != "name" || recv.contains(".name"))
                    })
            };
            if identity && starts_with_literal(arg) {
                return true;
            }
        }
    }
    false
}

fn brace_delta(s: &str) -> i64 {
    s.chars().fold(0i64, |d, c| match c {
        '{' => d + 1,
        '}' => d - 1,
        _ => d,
    })
}

/// `match <card expr> {` whose arms (until the closing brace) include a string-literal pattern.
fn match_block_literal(lines: &[String], i: usize) -> bool {
    let Some(line) = lines.get(i) else {
        return false;
    };
    for (idx, _) in line.match_indices("match ") {
        let prev_ok = line
            .get(..idx)
            .and_then(|s| s.chars().last())
            .is_none_or(|p| !is_ident_char(p));
        if !prev_ok {
            continue;
        }
        let after = line.get(idx + 6..).unwrap_or("");
        let Some(brace) = after.find('{') else {
            continue;
        };
        if !has_card_ident(after.get(..brace).unwrap_or("")) {
            continue;
        }
        let first_rest = after.get(brace + 1..).unwrap_or("");
        if starts_with_literal(first_rest) && first_rest.contains("=>") {
            return true;
        }
        let mut depth = 1 + brace_delta(first_rest);
        let mut j = i + 1;
        while depth > 0 {
            let Some(l) = lines.get(j) else {
                break;
            };
            if depth == 1 && starts_with_literal(l) && l.contains("=>") {
                return true;
            }
            depth += brace_delta(l);
            j += 1;
        }
    }
    false
}

/// True when the raw line carries `// guard-allow: card-branch (<reason>)` with a reason.
fn allowed_by_marker(raw: &str) -> bool {
    let Some(idx) = raw.find(ALLOW_MARKER) else {
        return false;
    };
    let rest = raw.get(idx + ALLOW_MARKER.len()..).unwrap_or("");
    rest.find(')')
        .and_then(|close| rest.get(..close))
        .is_some_and(|reason| !reason.trim().is_empty())
}

/// The pass-B registry groups effects for all procedures. Only the readers below
/// may select specific kinds (SRS §§14.4.3, 14.6). Macros produce, rather than
/// consume, modifications. Inspection enumerates the entire registry.
fn allows_rule(path: &str, function: &str, kind: &str) -> bool {
    match (path, function) {
        ("layers/post/rules.rs", "procedure") => true,
        ("api/host/extra_turns.rs", "skips_step" | "skips_by_choice") => kind == "Skip",
        // Deck construction (CR 100.2a), which no match reads.
        ("format/validate.rs", "stated_copy_limit" | "deck_rule") => kind == "ZoneRule",
        ("api/host/rules.rs", "night_banned" | "counters_locked" | "note_locked_counters") => {
            kind == "Prohibition"
        }
        ("api/host/rules.rs", "color_word_rule") => kind == "ZoneRule",
        ("api/host/rules.rs", "exile_found_cards" | "note_exiled" | "more_copies") => {
            kind == "ZoneRule"
        }
        ("api/host/damage_rules.rs", "holds_damage" | "firm_recipients") => kind == "DamageRule",
        ("api/host/entry_ban.rs", "without_banned_exiles") => kind == "Prohibition",
        // Only refuses definitions.
        ("api/host/silent_shapes.rs", "combat_number_fault") => matches!(
            kind,
            "AttackAsThough"
                | "BlockCapacity"
                | "BlockRestriction"
                | "BlockRequirement"
                | "AttackRequirement"
                | "DamageAssignment"
                | "TriggerRule"
        ),
        ("api/host/symbols.rs", "x_law_fault") => kind == "TimingPermission",
        ("api/host/past_events.rs", "goaded_fault") => kind == "BlockRestriction",
        // The permanents that the legend rule doesn't apply to (CR 704.5j).
        ("api/host.rs", "run_sba_pass") => kind == "SbaRule",
        // A land played while an instruction resolves (CR 305.2, 608.2g).
        ("api/host/stack.rs", "nested_land") => kind == "PlayPermission",
        ("api/host/rules.rs", "keep_mana") => kind == "ManaRule",
        ("api/host/rules.rs", "life_prohibited") => kind == "LifeRule",
        (
            "api/host/rules.rs",
            "search_prohibited"
            | "control_banned"
            | "monarchy_prohibited"
            | "venture_prohibited"
            | "further_spells_fault",
        ) => kind == "Prohibition",
        ("api/host/rules.rs", "draw_prohibited" | "offers_reveal") => kind == "DrawRule",
        ("api/host/state.rs", "flip_prohibited") => kind == "Prohibition",
        ("api/host/instructions.rs", "prohibited") => kind == "Prohibition",
        // The default players of a rule, by its kind; it reads no effect.
        ("api/host/combat.rs", "unnamed_rule_players") => true,
        // Produces the requirement of an encore token (CR 702.141a).
        ("api/host/activated_keywords.rs", "attack_requirement") => kind == "AttackRequirement",
        ("api/host/rules.rs", "loss_immunity") => kind == "WinLoseRule",
        ("api/host/rules.rs", "damage_floor" | "life_floor_fault") => kind == "LifeRule",
        ("api/host/event_details.rs", "ward_silenced" | "extra_rooms") => kind == "TriggerRule",
        // Recognizes the instruction of an airbend action; it reads no RuleSet.
        ("api/host/event_details.rs", "bent") => kind == "AltCostGrant",
        ("api/host/loyalty_window.rs", "boasts_twice" | "exhausts_again" | "power_up_extras") => {
            kind == "TimingPermission"
        }
        // What lethal damage is measured by (CR 120.6), attacking without tapping, whether a
        // requirement asks a creature to attack, and the cards that a surveil looks at.
        ("api/host/combat.rs", "lethal_by_power") => kind == "SbaRule",
        ("api/host/combat.rs", "attacks_untapped") => kind == "AttackAsThough",
        ("api/host/past_events.rs", "had_to_attack") => kind == "AttackRequirement",
        ("api/host/action_native.rs", "surveil_extras") => kind == "ZoneRule",
        // Prices a spell by what targets it (CR 113.6b).
        ("api/host/cost_laws.rs", "prices_targeting_itself") => {
            matches!(kind, "CostReduction" | "CostIncrease")
        }
        ("api/host/play.rs", "exile_look_fault") => kind == "ZoneRule",
        // Asks what could be played without the permissions that only last.
        ("api/host/outside.rs", "plays_from_exile") => kind == "PlayPermission",
        // The granted way to cast a spell that its player chose, and the costs it states.
        ("api/host/payments.rs", "chosen_grant" | "stated_nodes") => kind == "AltCostGrant",
        ("api/host/rules.rs", "graveyard_abilities_lost")
        | ("layers/post/rules.rs", "removes_graveyard_abilities") => kind == "ZoneRule",
        ("api/host/rules.rs", "station_count") => kind == "StationSubstitute",
        ("api/host/rules.rs", "granted_methods") => kind == "PaymentMethod",
        ("api/host/keywords_payments.rs", "contributors") => kind == "PaymentMethod",
        ("layers/post/rules.rs", "query") | ("casting/announce.rs", "action_prohibitions") => {
            kind == "Prohibition"
        }
        ("layers/post/rules.rs", "hand_limit_from") => kind == "MaxHandSize",
        ("layers/post/rules.rs", "land_plays_allowed") | ("actions/generate.rs", "check_land") => {
            matches!(kind, "PlayPermission" | "AdditionalLandPlay")
        }
        ("actions/generate.rs", "check_cast") => {
            matches!(kind, "CastPermission" | "TimingPermission")
        }
        ("actions/generate.rs", "cast_prohibition" | "activation_prohibition") => {
            kind == "Prohibition"
        }
        ("actions/generate.rs", "check_special_kind") => {
            matches!(kind, "Prohibition" | "TimingPermission")
        }
        ("layers/post/rules.rs", "cost_stages") => matches!(
            kind,
            "AltCostGrant"
                | "AdditionalCostRequire"
                | "CostIncrease"
                | "CostReduction"
                | "CostMinimum"
                | "CostSet"
        ),
        ("casting/cost.rs", "increase") => kind == "CostIncrease",
        ("casting/cost.rs", "reduction_symbols") => kind == "CostReduction",
        ("casting/cost.rs", "apply_total_effect") => matches!(kind, "CostMinimum" | "CostSet"),
        ("casting/announce.rs", "targeting_allows" | "required_targets")
        | ("api/host/resolve.rs", "candidates") => kind == "TargetingRule",
        ("combat/attack.rs", "new" | "restricted" | "barred_from") => matches!(
            kind,
            "AttackAsThough"
                | "AttackRestriction"
                | "AttackRequirement"
                | "AttackCost"
                | "HasteAsThough"
        ),
        // The additional votes of a player (CR 701.38d).
        ("api/host/flow.rs", "extra_votes" | "vote_chooser") => kind == "ZoneRule",
        ("api/host/rules.rs", "draw_along" | "along") => kind == "DrawRule",
        ("api/host/rules.rs", "show_draw" | "shows_first_draw" | "devotion_fault") => {
            kind == "ZoneRule"
        }
        ("api/host/rules.rs", "action_only_fault") => {
            matches!(kind, "DrawRule" | "ZoneRule" | "LifeRule")
        }
        ("api/host/outside.rs", "plays_outside" | "lasting_outside_permits") => {
            kind == "PlayPermission"
        }
        ("api/host/reveal_windows.rs", "shows_hand" | "show_single_cards") => kind == "ZoneRule",
        (
            "api/host/rules.rs",
            "controls_searches" | "note_bottom_draws" | "token_taker" | "more_villainous_choices",
        ) => kind == "ZoneRule",
        // The bans that a player can pay to ignore (CR 116.2d).
        ("api/host/specials.rs", "ban_routes") => kind == "Prohibition",
        // Checks the parameters of a definition; it reads no RuleSet.
        ("api/host/open_zones.rs", "top_card_test") => {
            matches!(kind, "CastPermission" | "PlayPermission" | "ZoneRule")
        }
        ("api/host/rules.rs", "searched_top") => kind == "ZoneRule",
        ("api/host/trigger_keywords.rs", "cascade_lands") => kind == "ZoneRule",
        // The number of copies that a card allows in a deck; it reads no RuleSet.
        // A limit on counters is read by the checks themselves (CR 704.5r).
        ("api/host/loop_reads.rs", "growth_is_read") => kind == "SbaRule",
        // Only refuses definitions.
        ("api/host/silent_shapes.rs", "object_law_fault") => {
            matches!(kind, "Prohibition" | "SbaRule" | "ZoneRule")
        }
        // Checks the parameters of a definition; it reads no RuleSet.
        ("combat/attack.rs", "company_fault") => {
            matches!(kind, "AttackRestriction" | "BlockRestriction")
        }
        // Whether chance decides instead of a declaration, by its member.
        ("combat/block.rs", "piles_at_random") => kind == "BlockRequirement",
        ("combat/block.rs", "new") => matches!(
            kind,
            "Evasion" | "BlockRestriction" | "BlockRequirement" | "BlockCost" | "BlockCapacity"
        ),
        ("api/host/combat.rs", "candidates") => matches!(kind, "HasteAsThough" | "Evasion"),
        ("api/host/combat.rs", "banding_right" | "announce_bands" | "assigned_by_defender") => {
            kind == "DamageAssignment"
        }
        // Bind source and recipient metadata, without consulting a RuleSet.
        ("api/host/action_native.rs", "action_parts") => matches!(
            kind,
            "UntapRule"
                | "Prohibition"
                | "AttackRestriction"
                | "BlockRestriction"
                | "AltCostGrant"
                | "CastPermission"
                | "ZoneRule"
        ),
        ("api/host/combat.rs", "read_live_rules") => matches!(
            kind,
            "AttackCost"
                | "AttackRestriction"
                | "BlockCost"
                | "CostIncrease"
                | "Prohibition"
                | "TriggerRule"
                | "SbaRule"
                | "TargetingRule"
                | "BlockRestriction"
                | "Evasion"
                | "CastPermission"
                | "PlayPermission"
                | "TimingPermission"
                | "AdditionalLandPlay"
                | "MaxHandSize"
                | "BlockCapacity"
                | "AltCostGrant"
                | "PaymentMethod"
                | "CostReduction"
        ),
        ("api/host/combat.rs", "register_stack_prohibitions") => kind == "Prohibition",
        ("api/host/instructions.rs", "attachment_rules_allow") => kind == "SbaRule",
        // All helpers construct CostStages before the cost is locked.
        ("api/host/payments.rs", "spell_stages" | "priced_stages") => {
            matches!(
                kind,
                "CostIncrease" | "CostReduction" | "CostMinimum" | "CostSet" | "AltCostGrant"
            )
        }
        ("api/host/payments.rs", "apply_sacrifice_reduction" | "apply_harmonize_reduction") => {
            kind == "CostReduction"
        }
        ("api/host/trigger_keywords.rs", "cascade") | ("api/host/play.rs", "during_search") => {
            kind == "CastPermission"
        }
        ("api/host/play.rs", "land_candidates" | "limited_land") => kind == "PlayPermission",
        ("api/host/play.rs", "follow_up_fault" | "follow_up_of") => {
            matches!(kind, "CastPermission" | "PlayPermission")
        }
        ("api/host/play.rs", "looks_at_library_top") => {
            matches!(kind, "CastPermission" | "PlayPermission" | "ZoneRule")
        }
        ("api/host/play.rs", "cast_candidates" | "alternative_modes") => {
            matches!(kind, "AltCostGrant" | "CastPermission" | "PlayPermission")
        }
        ("api/host/play.rs", "casts_transformed") => kind == "AltCostGrant",
        ("api/host/payments.rs", "cost_nodes" | "spell_rules") => kind == "AltCostGrant",
        // Read while the cost is being chosen, before it is locked (CR 601.2b).
        ("api/host/awaken.rs", "awaken_instance") => kind == "AltCostGrant",
        ("api/host/payments.rs", "imposed_costs" | "mark_modal_teamwork") => {
            kind == "AdditionalCostRequire"
        }
        ("api/host/payments.rs", "keyword_cost_spec" | "additional_rules") => {
            matches!(kind, "AdditionalCostRequire" | "AltCostGrant")
        }
        // Whether any cost to cast a face has an {X} (CR 107.3f), for registration and matches.
        ("api/host/undefined_x_limits.rs", "casting_cost_has_x") => {
            matches!(kind, "AdditionalCostRequire" | "AltCostGrant")
        }
        // Combat and turn procedures query only their corresponding rules.
        ("api/host/combat.rs", "live_goaders") => kind == "AttackRequirement",
        (
            "api/host/combat.rs",
            "untaps_on_other_step"
            | "can_untap_in_step"
            | "limit_untaps"
            | "may_skip_untap"
            | "counters_instead_of_untap",
        )
        | ("api/host/payments.rs", "mana_instructions" | "stays_tapped") => kind == "UntapRule",
        ("api/host/combat.rs", "combat_selects_in")
        | ("api/host/spell_keywords.rs", "check_ascend") => kind == "SbaRule",
        ("api/host/combat.rs", "protection_effects")
        | ("api/host/play.rs", "cast_window")
        | ("api/host/replacement.rs", "destruction_effects")
        | ("api/host/rules.rs", "counter_placement_allowed") => kind == "Prohibition",
        ("api/host/combat.rs", "prepare_assignment") => kind == "DamageAssignment",
        ("api/host/combat.rs", "pair_matches") => kind == "Evasion",
        ("api/host/flow.rs", "register_rule_effect") => {
            matches!(kind, "AttackCost" | "BlockCost" | "TargetingRule")
        }
        // Announcement, payment, resolution and the grant of permissions.
        (
            "api/host/payments.rs",
            "per_extra_target" | "add_intrinsic_price" | "extra_mana_input",
        ) => kind == "CostIncrease",
        ("api/host/payments.rs", "linked_life" | "unit_price") => kind == "AdditionalCostRequire",
        ("api/host/payments.rs", "stated_rules") => {
            matches!(kind, "AdditionalCostRequire" | "CastPermission")
        }
        ("api/host/payments.rs", "face_rules" | "alternative_grants" | "alternative_usage")
        | (
            "api/host/play.rs",
            "printed_alternative" | "times_itself" | "prices_mode" | "alternative_timing_fault",
        ) => kind == "AltCostGrant",
        (
            "api/host/payments.rs",
            "intrinsic_price" | "applicable_stages" | "keyword_price_fault",
        ) => {
            matches!(kind, "CostIncrease" | "CostReduction")
        }
        ("api/host/payments.rs", "activation_haste" | "facts")
        | ("api/host/play.rs", "own_flash") => kind == "TimingPermission",
        ("api/host/payments.rs", "spending_permissions") => kind == "ManaRule",
        (
            "api/host/play.rs",
            "own_cast_permission" | "limited_cast_route" | "permission_covers",
        ) => kind == "CastPermission",
        // Which cards in exile a player may look at, with or without a permission to play them.
        ("api/host/play.rs", "refresh_rules") => {
            matches!(kind, "CastPermission" | "PlayPermission" | "ZoneRule")
        }
        ("api/host/carnival.rs", "open_supplement")
        | ("api/host/play.rs", "looks_at_exiled")
        | (
            "api/host/offers.rs",
            "offer_fault"
            | "name_fault"
            | "offered_payments"
            | "offer_each_roll"
            | "paid_roll_offers"
            | "next_roll_fault"
            | "next_roll_choosers"
            | "counts_as_named_for"
            | "exile_instead_of_countering"
            | "colorless_fault"
            | "is_colorless_source",
        )
        | ("api/host/rules.rs", "granted_cast_triggers") => kind == "ZoneRule",
        ("api/host/resolve.rs", "filtered_candidates") => kind == "TargetingRule",
        ("api/host/rules.rs", "win_prohibited" | "exempt_players") => kind == "WinLoseRule",
        // Reads the rules from before the move, to see who saw the card in a revealed hand.
        ("api/host/triggers.rs", "observe_logged") => kind == "ZoneRule",
        ("api/host/triggers.rs", "trigger_modifiers" | "check_state_triggers") => {
            kind == "TriggerRule"
        }
        ("layers/statics.rs", "group_parts") => {
            matches!(kind, "PaymentMethod" | "StationSubstitute")
        }
        // Readers and load checks of members that any effect of the kind can have. Each decides by
        // the action or the member that it names, never by the card.
        ("api/host/flow.rs", "consume_spell_prices") => {
            matches!(
                kind,
                "Prohibition" | "PaymentMethod" | "TimingPermission" | "AltCostGrant"
            )
        }
        ("api/host/cast_grants.rs", "next_cast_fault") => {
            matches!(
                kind,
                "ZoneRule" | "PaymentMethod" | "TimingPermission" | "AltCostGrant"
            )
        }
        ("api/host/cast_facts.rs", "is_fact" | "is_choice" | "outlasts")
        | (
            "api/host/cast_grants.rs",
            "cost_grants" | "end_next_cast_triggers" | "cast_grant_fault",
        )
        | (
            "api/host/replacement.rs",
            "is_dying_rule" | "is_entry_rule" | "without_exiled_tokens",
        ) => kind == "ZoneRule",
        ("actions/generate.rs", "land_prohibition")
        | ("api/host/play.rs", "cast_zone_fault" | "land_ban_fault")
        | ("api/host/rules.rs", "cause_prohibited")
        | ("api/host/silent_shapes.rs", "cause_fault") => kind == "Prohibition",
        // Only refuses definitions.
        ("api/host/silent_shapes.rs", "ban_fault") => {
            matches!(
                kind,
                "AttackRestriction"
                    | "Evasion"
                    | "MaxHandSize"
                    | "Prohibition"
                    | "UntapRule"
                    | "ZoneRule"
            )
        }
        ("api/host/combat.rs", "targeting_parts")
        | ("api/host/silent_shapes.rs", "targeting_fault") => kind == "TargetingRule",
        ("api/host/damage_rules.rs", "draw_rule_fault" | "fix_draw_rule" | "draw_rules") => {
            kind == "DrawRule"
        }
        ("api/host/keyword_links.rs", "begin_linked_cost") => kind == "AdditionalCostRequire",
        ("api/host/payments.rs", "alternative_price") => kind == "CostSet",
        ("api/host/payments.rs", "covers") => matches!(
            kind,
            "CastPermission" | "PlayPermission" | "CostReduction" | "CostIncrease"
        ),
        ("api/host/specials.rs", "changed_special" | "special_cost_fault") => {
            matches!(kind, "CostReduction" | "CostIncrease")
        }
        ("api/host/cast_grants.rs", "is_own_grant") => kind == "ZoneRule",
        ("api/host/leader.rs", "tax_fault" | "tax_life") => kind == "ZoneRule",
        (
            "api/host/play.rs",
            "use_limit_fault" | "look_permission_fault" | "link_of_player_fault",
        ) => {
            matches!(kind, "CastPermission" | "PlayPermission")
        }
        ("api/host/past_events.rs", "goaded_by_anybody") => kind == "AttackRequirement",
        ("api/host/replacement.rs", "replacing_rule") => kind == "ZoneRule",
        ("api/host/rules.rs", "banned_for" | "stays_phased_out")
        | ("api/host/symbols.rs", "states_x") => kind == "Prohibition",
        ("api/host/play.rs", "free_exile_fault") => {
            matches!(kind, "CastPermission" | "PlayPermission")
        }
        ("api/host/play.rs", "tapped_permission_fault" | "tapped_by_rule") => {
            kind == "CastPermission"
        }
        ("api/host/rules.rs", "life_rule") => kind == "LifeRule",
        // Refuses the kind on a printed static ability, and recognises the choice of a
        // damage source; neither reads an effect.
        ("api/host/silent_shapes.rs", "in_ability") => matches!(kind, "DamageRule" | "DrawRule"),
        ("effects/flow.rs", "chooses_damage_source") => kind == "DamageRule",
        (
            "api/host/damage_rules.rs",
            // CR 514.2. The last two find the permanents whose damage a rule keeps in cleanup.
            "damage_rule_fault"
            | "fix_damage_rule"
            | "register_damage_rules"
            | "keeps_damage"
            | "damage_kept"
            | "withers"
            | "infects"
            | "leaves_one"
            | "loyalty_loss"
            | "note_wither",
        ) => kind == "DamageRule",
        ("combat/attack.rs", "requirement_fault") | ("api/host/combat.rs", "declaring_player") => {
            matches!(kind, "AttackRequirement" | "BlockRequirement")
        }
        ("api/host/entry_ban.rs", "entry_ban_fault" | "without_banned_entries") => {
            kind == "Prohibition"
        }
        ("api/host/extra_turns.rs", "skipped_turn_fault" | "skips_extra_turns") => kind == "Skip",
        ("api/host/fixed_refs.rs", "fix_hand_size") => kind == "BlockCapacity",
        ("api/host/fixed_refs.rs", "fix_generic_amount") => {
            matches!(
                kind,
                "AttackCost"
                    | "BlockCost"
                    | "AdditionalLandPlay"
                    | "MaxHandSize"
                    | "BlockCapacity"
                    | "ZoneRule"
            )
        }
        (
            "api/host/loyalty_window.rs",
            "loyalty_timing_fault" | "activation_timing" | "loyalty_spent",
        ) => kind == "TimingPermission",
        (
            "api/host/payments.rs",
            "library_price" | "library_price_fault" | "casts_from_library",
        ) => kind == "CastPermission",
        ("api/host/payments.rs", "library_prices") => {
            matches!(kind, "CastPermission" | "AltCostGrant")
        }
        ("api/host/payments.rs", "priced")
        | ("api/host/payments/granted.rs", "gives_alternative" | "is_cost_of" | "stated_grants") => {
            kind == "AltCostGrant"
        }
        ("api/host/payments.rs", "changes") => matches!(
            kind,
            "CostReduction" | "CostIncrease" | "CostMinimum" | "CostSet"
        ),
        ("api/host/payments/land_output.rs", "output_law_fault" | "output_law") => {
            kind == "ManaRule"
        }
        // Load checks and readers of members about costs, mana and cast permissions. Each decides
        // by the action or the member that it names, never by the card.
        ("api/host/cost_laws.rs", "cost_law_fault") => matches!(
            kind,
            "PlayPermission"
                | "AltCostGrant"
                | "CostReduction"
                | "CostIncrease"
                | "ManaRule"
                | "CastPermission"
                | "ZoneRule"
        ),
        // Permissions about the mana cost of one spell, by their member.
        ("api/host/cost_laws.rs", "one_spell_permissions") => kind == "ManaRule",
        ("api/host/cost_laws.rs", "cost_ban_fault" | "cost_banned_for" | "copy_banned") => {
            kind == "Prohibition"
        }
        // The offer to pay to ignore a static ability, by its action.
        ("api/host/specials.rs", "ignore_rule_fault" | "named_routes") => kind == "ZoneRule",
        // Rules about how mana is made, spent or lost, by the action or the member that they name.
        ("api/host/payments/own_mana.rs", "own_mana_fault") => {
            matches!(kind, "CostIncrease" | "ManaRule")
        }
        ("api/host/payments/own_mana.rs", "mana_ability_surcharge") => kind == "CostIncrease",
        (
            "api/host/payments/own_mana.rs",
            "may_tap_anothers" | "colors_for_life" | "lose_life_for_mana",
        ) => kind == "ManaRule",
        ("api/host/cost_laws.rs", "lost_becomes" | "refuses_mana") => kind == "ManaRule",
        (
            "api/host/cost_laws.rs",
            "permissions_with" | "permission_extras" | "permission_price",
        ) => kind == "CastPermission",
        ("api/host/cost_laws.rs", "imposed_sacrifice")
        | ("api/host/play.rs", "add_imposed_items") => kind == "CostIncrease",
        ("api/host/instructions.rs", "echo_cost_fault" | "echo_options")
        | ("api/host/play.rs", "plot_rule_fault" | "plottable_top") => kind == "ZoneRule",
        ("api/host/payments.rs", "tribute") => kind == "AdditionalCostRequire",
        ("api/host/play.rs", "counts_as_own_grave") => kind == "CastPermission",
        ("api/host/play.rs", "limited_land_route") => kind == "PlayPermission",
        // A permanent that says of itself that it can't be beamed up (CR 702.196b).
        ("api/host/environment.rs", "combat_designations") => kind == "ZoneRule",
        // The one use that a permission for lands shares with the one for spells.
        ("api/host/combat.rs", "shared_permission") => {
            matches!(kind, "CastPermission" | "PlayPermission")
        }
        ("api/inspect.rs", "rules") => kind == "ALL",
        _ => false,
    }
}

/// Scan tokens instead of physical lines so imports, qualified names and
/// multiline accesses obey the same constraints. Do not treat fixture setup as
/// a procedure. Reject imports that would hide a variant from this audit.
fn query_violations(path: &str, lines: &[String]) -> Vec<Violation> {
    let Some(module) = path.strip_prefix("crates/fineprint-core/src/") else {
        return vec![];
    };
    if module.starts_with("keywords/")
        || module.contains("tests/")
        || module.ends_with("tests.rs")
        || !lines.iter().any(|l| l.contains("RuleKind"))
    {
        return vec![];
    }
    let mut tokens = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut chars = line.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            if ch.is_whitespace() {
                continue;
            }
            if is_ident_char(ch) {
                while chars.peek().is_some_and(|(_, c)| is_ident_char(*c)) {
                    chars.next();
                }
            }
            let end = chars.peek().map_or(line.len(), |(j, _)| *j);
            tokens.push((&line[start..end], i + 1));
        }
    }
    let token = |i| tokens.get(i).map_or("", |&(s, _)| s);
    let mut out = Vec::new();
    let mut function = "";
    let mut imported = false;
    let mut test_item = false;
    let mut test_depth = 0usize;
    for (i, &(s, line)) in tokens.iter().enumerate() {
        if s == "#"
            && token(i + 1) == "["
            && (token(i + 2) == "test"
                || (token(i + 2) == "cfg" && token(i + 3) == "(" && token(i + 4) == "test"))
        {
            test_item = true;
        }
        if test_item {
            match s {
                "{" => test_depth += 1,
                "}" if test_depth > 0 => {
                    test_depth -= 1;
                    test_item = test_depth != 0;
                }
                ";" if test_depth == 0 => test_item = false,
                _ => {}
            }
            continue;
        }
        match s {
            "use" => imported = true,
            ";" => imported = false,
            "fn" => function = token(i + 1),
            "RuleKind"
                if token(i + 1) == "as"
                    || (token(i + 1) == ":"
                        && token(i + 2) == ":"
                        && (imported || !allows_rule(module, function, token(i + 3)))) =>
            {
                out.push(violation(
                    path,
                    Some(line),
                    format!(
                        "unlisted rule access in {function}: RuleKind::{}",
                        token(i + 3)
                    ),
                ));
            }
            _ => {}
        }
    }
    out
}

/// Join expression continuations, retaining the first source line for diagnostics.
/// Avoid crossing statement boundaries or combining unrelated physical lines.
fn join_card_expressions(lines: &mut [String]) {
    let mut start: Option<usize> = None;
    for i in 0..lines.len() {
        let current = lines[i].trim();
        if current.is_empty() {
            continue;
        }
        if let Some(j) = start {
            let previous: &str = lines[j].trim_end();
            let continues = [
                "==",
                "!=",
                ".",
                ".eq(",
                ".eq_ignore_ascii_case(",
                "matches!(",
                "matches! (",
                "match",
                "=",
                ",",
            ]
            .iter()
            .any(|s| previous.ends_with(s))
                || current.starts_with('.')
                || current.starts_with("==")
                || current.starts_with("!=");
            if continues
                && (has_card_ident(previous)
                    || has_card_ident(current)
                    || previous.contains("matches!")
                    || ends_with_literal(previous))
            {
                let next = std::mem::take(&mut lines[i]);
                lines[j].truncate(lines[j].trim_end().len());
                if !lines[j].ends_with('.') && !next.trim_start().starts_with('.') {
                    lines[j].push(' ');
                }
                lines[j].push_str(next.trim_start());
                continue;
            }
        }
        start = Some(i);
    }
}

/// REQ-DSL-013, REQ-ARCH-001: report card-specific branches in `fineprint-core` sources.
pub fn check_card_branch(path: &str, content: &str) -> Vec<Violation> {
    if !path.starts_with(CARD_BRANCH_ROOT)
        || !path.ends_with(".rs")
        || CARD_BRANCH_ALLOWED_PATHS
            .iter()
            .any(|p| path.starts_with(p))
    {
        return Vec::new();
    }
    let mut code = lex_lines(content);
    let mut out = query_violations(path, &code);
    join_card_expressions(&mut code);
    let raw: Vec<&str> = content.split('\n').collect();
    for (i, line) in code.iter().enumerate() {
        let hit = compares_literal(line)
            || matches_macro_literal(line)
            || eq_method_literal(line)
            || match_block_literal(&code, i);
        if !hit {
            continue;
        }
        let original = raw.get(i).copied().unwrap_or("");
        if allowed_by_marker(original) {
            continue;
        }
        out.push(violation(
            path,
            Some(i + 1),
            format!("card-specific branch: {}", original.trim()),
        ));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// driver
// ---------------------------------------------------------------------------------------------

/// Run one guard over a set of files. Pure; the result is sorted.
pub fn scan(guard: Guard, files: &[SourceFile]) -> Vec<Violation> {
    let mut out = Vec::new();
    for f in files {
        match guard {
            Guard::Headers => {
                out.extend(check_headers(&f.path, &String::from_utf8_lossy(&f.bytes)));
            }
            Guard::CardData => {
                out.extend(check_card_data_path(&f.path));
                let too_large = f.bytes.len() >= MAX_SCAN_BYTES;
                if too_large && !card_data_exempt(&f.path) {
                    out.push(violation(
                        &f.path,
                        None,
                        "file too large for the card-data content scan (limit 5 MiB): scan incomplete",
                    ));
                }
                let text = if too_large {
                    None
                } else {
                    std::str::from_utf8(&f.bytes).ok()
                };
                out.extend(check_card_data_content(&f.path, text));
            }
            Guard::CardBranch => {
                if let Ok(text) = std::str::from_utf8(&f.bytes) {
                    out.extend(check_card_branch(&f.path, text));
                }
            }
        }
    }
    out.sort();
    out
}

/// List tracked files (`git ls-files -z`) and read them; unreadable files are skipped.
pub fn tracked_files() -> Result<Vec<SourceFile>, String> {
    let top = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !top.status.success() {
        return Err("not inside a git repository".to_string());
    }
    let top = String::from_utf8_lossy(&top.stdout).trim().to_string();
    let list = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(&top)
        .output()
        .map_err(|e| format!("cannot run git ls-files: {e}"))?;
    if !list.status.success() {
        return Err("git ls-files failed".to_string());
    }
    let mut paths: Vec<String> = list
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    paths.sort();
    paths.dedup();
    let mut files = Vec::new();
    for p in paths {
        if let Ok(bytes) = std::fs::read(std::path::Path::new(&top).join(&p)) {
            files.push(SourceFile { path: p, bytes });
        }
    }
    Ok(files)
}

/// Entry point for `cargo xtask guard <name>`. Returns the process exit code.
pub fn run(args: &[String]) -> u8 {
    let guards: Vec<Guard> = match args {
        [n] if n == "headers" => vec![Guard::Headers],
        [n] if n == "card-data" => vec![Guard::CardData],
        [n] if n == "card-branch" => vec![Guard::CardBranch],
        [n] if n == "all" => vec![Guard::Headers, Guard::CardData, Guard::CardBranch],
        _ => {
            eprintln!("usage: cargo xtask guard <headers|card-data|card-branch|all>");
            return 2;
        }
    };
    let files = match tracked_files() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("guard: {e}");
            return 2;
        }
    };
    report(&guards, &files)
}

/// Run guards over files, print violations (stderr) or a summary (stdout), return exit code.
pub fn report(guards: &[Guard], files: &[SourceFile]) -> u8 {
    let mut all = Vec::new();
    for g in guards {
        all.extend(scan(*g, files));
    }
    all.sort();
    let names: Vec<&str> = guards.iter().map(|g| g.name()).collect();
    if all.is_empty() {
        println!(
            "guard {}: ok ({} tracked files checked)",
            names.join("+"),
            files.len()
        );
        0
    } else {
        for v in &all {
            eprintln!("{v}");
        }
        eprintln!("guard {}: {} violation(s)", names.join("+"), all.len());
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H1: &str =
        "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.";
    const H2: &str =
        "If a copy of the MPL was not distributed with this file, You can obtain one at";
    const H3: &str = "https://mozilla.org/MPL/2.0/.";

    fn prefixed(p: &str) -> String {
        format!("{p} {H1}\n{p} {H2}\n{p} {H3}\n")
    }

    fn headers_ok(path: &str, content: &str) -> bool {
        check_headers(path, content).is_empty()
    }

    /// REQ-NFR-012: accepted header shapes.
    #[test]
    fn req_nfr_012_headers_clean() {
        assert!(headers_ok(
            "a/x.rs",
            &format!("{}\nfn main() {{}}\n", prefixed("//"))
        ));
        let wrapped = "# This Source Code Form is subject to the terms of the Mozilla Public\n# License, v. 2.0. If a copy of the MPL was not distributed with this\n# file, You can obtain one at https://mozilla.org/MPL/2.0/.\n";
        assert!(headers_ok("x.py", wrapped));
        assert!(headers_ok(
            "x.py",
            &format!("#!/usr/bin/env python3\n{wrapped}")
        ));
        let block = format!("/*\n * {H1}\n * {H2}\n * {H3}\n */\n");
        assert!(headers_ok("x.c", &block));
        assert!(headers_ok("src/x.ts", &prefixed("//")));
        assert!(headers_ok(
            "x.rs",
            &format!("//! {H1}\n//! {H2}\n//! {H3}\n")
        ));
    }

    /// REQ-NFR-012: violations.
    #[test]
    fn req_nfr_012_headers_violations() {
        assert_eq!(check_headers("x.rs", "fn main() {}\n").len(), 1);
        let changed = prefixed("//").replace("Mozilla", "Mozzilla");
        assert_eq!(check_headers("x.rs", &changed).len(), 1);
        let late = format!("{}{}", "\n".repeat(25), prefixed("//"));
        assert_eq!(check_headers("x.rs", &late).len(), 1);
        let v = check_headers("x.rs", "");
        assert_eq!(v.len(), 1);
        assert_eq!(
            v[0].to_string(),
            "x.rs:1: missing MPL-2.0 header in the first 20 lines"
        );
        // header on line 20 is still found; on line 21 it is not
        let edge = format!("{}{}", "\n".repeat(17), prefixed("//"));
        assert!(headers_ok("x.rs", &edge));
    }

    /// REQ-NFR-012: extension filter and skips.
    #[test]
    fn req_nfr_012_headers_filter_and_skips() {
        assert!(headers_ok("README.md", "text"));
        assert!(headers_ok("Cargo.toml", "x = 1"));
        for ext in ["rs", "cs", "c", "cpp", "h", "ts", "js", "py"] {
            assert_eq!(
                check_headers(&format!("d/f.{ext}"), "x\n").len(),
                1,
                "{ext}"
            );
        }
        assert!(headers_ok("target/x.rs", "x"));
        assert!(headers_ok("a/node_modules/x.js", "x"));
        assert!(headers_ok("clients/dist/x.js", "x"));
        // generated files need the header too (no `@generated` exemption)
        assert_eq!(
            check_headers("x.rs", "// @generated by tool\nfn x() {}\n").len(),
            1
        );
        let generated = format!("// @generated by tool\n{}fn x() {{}}\n", prefixed("//"));
        assert!(headers_ok("x.rs", &generated));
        assert_eq!(check_headers("x.rs", "\n\n\n\n\n// @generated\n").len(), 1);
    }

    /// REQ-NFR-012: `.cpp` files are header-checked.
    #[test]
    fn req_nfr_012_headers_cpp() {
        assert_eq!(check_headers("example.cpp", "int main() {}\n").len(), 1);
        let with = format!("{}int main() {{}}\n", prefixed("//"));
        assert!(headers_ok("example.cpp", &with));
    }

    /// REQ-NFR-012: Godot scripts and shaders are header-checked.
    #[test]
    fn req_nfr_012_headers_godot() {
        for (ext, marker) in [("gd", "#"), ("gdshader", "//"), ("gdshaderinc", "//")] {
            let path = format!("clients/game/x.{ext}");
            assert_eq!(check_headers(&path, "x\n").len(), 1, "{ext}");
            assert!(headers_ok(&path, &prefixed(marker)), "{ext}");
        }
        // Files that Godot writes itself have no place for a header.
        assert!(headers_ok("x.gd.uid", "uid://abc\n"));
        assert!(headers_ok("x.tscn", "[gd_scene]\n"));
    }

    fn cr_lines(n: usize) -> String {
        (0..n)
            .map(|i| format!("{}.{} {}", 100 + i, i + 1, "some prose about a rule here"))
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn data_violations(path: &str, content: &str) -> usize {
        let mut v = check_card_data_path(path);
        v.extend(check_card_data_content(path, Some(content)));
        v.len()
    }

    /// REQ-NFR-004, REQ-NFR-007: card-data violations.
    #[test]
    fn req_nfr_004_card_data_violations() {
        assert_eq!(data_violations("x.fpdb", ""), 1);
        assert_eq!(data_violations("x.fpup", ""), 1);
        assert_eq!(data_violations("a/b.cr.txt", ""), 1);
        assert_eq!(
            data_violations(&format!("scryfall-{}-20260101.json", "default-cards"), "{}"),
            1
        );
        assert_eq!(data_violations("AtomicCards.json", "{}"), 1);
        assert_eq!(data_violations("x/AllPrintings.JSON", "{}"), 1);
        for k in ["oracle_text", "oracleText", "rules_text", "rulesText"] {
            let body = format!("{{\n  \"{k}\" : \"x\"\n}}");
            let v = check_card_data_content("data/cards.json", Some(&body));
            assert_eq!(v.len(), 1, "{k}");
            assert_eq!(v[0].line, Some(2));
        }
        let v = check_card_data_content("notes.txt", Some(&cr_lines(5)));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].line, Some(1));
        assert_eq!(
            check_card_data_content("notes.txt", Some(&cr_lines(7))).len(),
            1
        );
    }

    /// REQ-NFR-004: card-data clean samples and skips.
    #[test]
    fn req_nfr_004_card_data_clean() {
        assert_eq!(
            data_violations("data/cards.json", "{\"name\": \"test.alpha\"}"),
            0
        );
        let key = concat!("\"oracle", "_text\"");
        assert_eq!(
            data_violations("data/cards.json", &format!("{{\"x\": {key}}}")),
            0
        );
        assert_eq!(
            data_violations("x.rs", &format!("// CR {}.8b\nfn f() {{}}\n", 613)),
            0
        );
        assert_eq!(data_violations("notes.txt", &cr_lines(4)), 0);
        // exempt directories skip content checks only; file-name checks still apply
        assert_eq!(data_violations("docs/a.fpdb", &cr_lines(9)), 1);
        assert_eq!(data_violations("docs/cards.fpdb", ""), 1);
        assert_eq!(
            check_card_data_path("docs/scryfall-default-cards.json").len(),
            1
        );
        assert_eq!(check_card_data_path("docs/x.cr.txt").len(), 1);
        assert_eq!(check_card_data_path("docs/cards.fpdb").len(), 1);
        assert!(check_card_data_path("docs/notes.md").is_empty());
        assert!(check_card_data_path("docs/SRS.md").is_empty());
        assert_eq!(
            data_violations("docs/x/data.json", &format!("{{{key}: 1}}")),
            0
        );
        assert_eq!(data_violations("docs/notes.txt", &cr_lines(9)), 0);
        assert_eq!(
            data_violations(".github/ISSUE_TEMPLATE/x.json", &format!("{{{key}: 1}}")),
            0
        );
        // prose requirement: a bare numbered list is not rules text
        let short: String = (0..9).map(|i| format!("{}.{} ok\n", 100 + i, i)).collect();
        assert_eq!(data_violations("n.txt", &short), 0);
        // content skipped when absent (too large or not UTF-8) while paths still apply
        assert!(check_card_data_content("a.json", None).is_empty());
        assert_eq!(check_card_data_path("x.fpdb").len(), 1);
    }

    /// REQ-NFR-004: size and UTF-8 handling through `scan`.
    #[test]
    fn req_nfr_004_scan_skips_big_and_binary() {
        let key = concat!("\"oracle", "_text\"");
        let big = format!("{{{key}: 1}}{}", " ".repeat(MAX_SCAN_BYTES));
        let mut bad = format!("{{{key}: 1}}").into_bytes();
        bad.push(0xff);
        // oversized outside exempt dirs: exactly one explicit incomplete-scan violation
        let v = scan(
            Guard::CardData,
            &[SourceFile {
                path: "data/cards.json".to_string(),
                bytes: big.clone().into_bytes(),
            }],
        );
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("scan incomplete"), "{}", v[0]);
        // same content under docs/: no violation
        let v = scan(
            Guard::CardData,
            &[SourceFile {
                path: "docs/cards.json".to_string(),
                bytes: big.into_bytes(),
            }],
        );
        assert!(v.is_empty());
        // one byte under the limit is still content-scanned
        let pad = MAX_SCAN_BYTES - 1 - format!("{{{key}: 1}}").len();
        let near = format!("{{{key}: 1}}{}", " ".repeat(pad));
        assert_eq!(near.len(), MAX_SCAN_BYTES - 1);
        let v = scan(
            Guard::CardData,
            &[SourceFile {
                path: "data/cards.json".to_string(),
                bytes: near.into_bytes(),
            }],
        );
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("rules text key"), "{}", v[0]);
        let files = vec![
            SourceFile {
                path: "bin.json".to_string(),
                bytes: bad,
            },
            SourceFile {
                path: "ok.json".to_string(),
                bytes: format!("{{{key}: 1}}").into_bytes(),
            },
        ];
        let v = scan(Guard::CardData, &files);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].path, "ok.json");
    }

    fn branch(src: &str) -> usize {
        check_card_branch("crates/fineprint-core/src/x.rs", src).len()
    }

    #[test]
    fn req_dsl_013_multiline_identity_branches() {
        for source in [
            "if card.sourceId == \"test.a\" {}",
            "if card.source_id == \"test.a\" {}",
            "if def.card_def_id\n    ==\n  \"test.a\" {}",
            "if \"test.a\" !=\n    card.cardName {}",
            "if matches!(\ncard.oracle_id,\n\"test.a\"\n) {}",
            "if card.name\n.starts_with(\"test.a\") {}",
            "if card.card_definition_id.ends_with(\"test.a\") {}",
            "if card.card_name.contains(\"test.a\") {}",
            "if card.cardDefinitionId\n .eq(\n\"test.a\") {}",
        ] {
            assert_eq!(branch(source), 1, "{source}");
        }
        assert_eq!(branch("if card.name\n == other.name {}"), 0);
    }

    /// REQ-DSL-013, REQ-ARCH-002. Delegation transfers access only to the named reader.
    #[test]
    fn req_dsl_013_delegated_queries_are_scoped() {
        for (module, reader, kind, wrong_reader) in [
            (
                "actions/generate.rs",
                "activation_prohibition",
                "Prohibition",
                "check_activate",
            ),
            (
                "api/host/payments.rs",
                "apply_sacrifice_reduction",
                "CostReduction",
                "pay_cost_item",
            ),
            (
                "api/host/play.rs",
                "land_candidates",
                "PlayPermission",
                "ability_candidates",
            ),
            (
                "api/host/play.rs",
                "cast_candidates",
                "PlayPermission",
                "special_candidates",
            ),
            (
                "api/host/play.rs",
                "casts_transformed",
                "AltCostGrant",
                "spell_face",
            ),
            (
                "api/host/payments.rs",
                "spell_rules",
                "AltCostGrant",
                "cost_rules",
            ),
            (
                "api/host/awaken.rs",
                "awaken_instance",
                "AltCostGrant",
                "note_awaken",
            ),
            (
                "api/host/combat.rs",
                "limit_untaps",
                "UntapRule",
                "protection_effects",
            ),
            (
                "api/host/rules.rs",
                "win_prohibited",
                "WinLoseRule",
                "counter_placement_allowed",
            ),
            (
                "api/host/payments.rs",
                "alternative_usage",
                "AltCostGrant",
                "extra_mana_input",
            ),
            (
                "api/host/play.rs",
                "cast_window",
                "Prohibition",
                "permission_covers",
            ),
            (
                "api/host/resolve.rs",
                "filtered_candidates",
                "TargetingRule",
                "unrelated_resolution",
            ),
            (
                "api/host/payments.rs",
                "imposed_costs",
                "AdditionalCostRequire",
                "chosen_costs",
            ),
            (
                "api/host/undefined_x_limits.rs",
                "casting_cost_has_x",
                "AdditionalCostRequire",
                "check_chosen_x",
            ),
            (
                "api/host/undefined_x_limits.rs",
                "casting_cost_has_x",
                "AltCostGrant",
                "check_chosen_x",
            ),
            (
                "layers/post/rules.rs",
                "hand_limit_from",
                "MaxHandSize",
                "max_hand_size",
            ),
        ] {
            let scan = |path: &str, function: &str, variant: &str| {
                check_card_branch(
                    &format!("crates/fineprint-core/src/{path}"),
                    &format!("fn {function}() {{ rules.entries(RuleKind::{variant}); }}"),
                )
                .len()
            };
            assert_eq!(scan(module, reader, kind), 0, "{reader}");
            assert_eq!(scan(module, reader, "TimingPermission"), 1, "{reader}");
            assert_eq!(scan(module, wrong_reader, kind), 1, "{wrong_reader}");
            assert_eq!(scan("casting/pay.rs", reader, kind), 1, "{reader}");
        }
    }

    #[test]
    fn req_dsl_013_wrong_query_fails_even_in_an_allowed_module() {
        let path = "crates/fineprint-core/src/combat/attack.rs";
        for src in [
            "fn new() { rules.entries(RuleKind::BlockCost); }",
            "fn new() { rules.applying(RuleKind\n ::\n DamageAssignment, player); }",
            "use fineprint_dsl::ability::RuleKind::{AttackCost};",
            "use fineprint_dsl::ability::RuleKind as K;",
            "fn unknown() { rules.entries(RuleKind::AttackCost); }",
        ] {
            assert_eq!(check_card_branch(path, src).len(), 1, "{src}");
        }
        let allowed = "fn new() { rules.entries(RuleKind::AttackCost); }";
        assert!(check_card_branch(path, allowed).is_empty());
        assert_eq!(branch(allowed), 1);
        assert_eq!(
            branch(
                "// RuleKind::BlockCost\n#[cfg(test)] mod test { fn f() { let k=RuleKind::BlockCost; } }"
            ),
            0
        );
    }

    /// REQ-DSL-013, REQ-ARCH-001: card-branch violations.
    #[test]
    fn req_dsl_013_card_branch_violations() {
        assert_eq!(branch("    if def.card_def_id == \"test.alpha\" {\n"), 1);
        assert_eq!(branch("    if \"test.alpha\" != card.name {\n"), 1);
        assert_eq!(
            branch("    let b = matches!(card_name.as_str(), \"test.beta\");\n"),
            1
        );
        assert_eq!(
            branch(
                "    match card.name.as_str() {\n        \"test.gamma\" => 1,\n        _ => 2,\n    }\n"
            ),
            1
        );
        assert_eq!(
            branch("    match card.name.as_str() { \"test.gamma\" => 1, _ => 2 }\n"),
            1
        );
        assert_eq!(
            branch("    if card.name.eq_ignore_ascii_case(\"test.delta\") {}\n"),
            1
        );
        assert_eq!(branch("    if def.name().eq(\"test.eps\") {}\n"), 1);
        assert_eq!(
            branch("    if x.card_def_id.as_str() == r#\"test.zeta\"# {}\n"),
            1
        );
        assert_eq!(branch("    if cardDefId != r\"test.eta\" {}\n"), 1);
        let v = check_card_branch(
            "crates/fineprint-core/src/y.rs",
            "fn f() {\n    if def.card_def_id == \"test.alpha\" {\n    }\n}\n",
        );
        assert_eq!(
            v[0].to_string(),
            "crates/fineprint-core/src/y.rs:2: card-specific branch: if def.card_def_id == \"test.alpha\" {"
        );
    }

    /// REQ-DSL-013: block comments nest in the lexical pass.
    #[test]
    fn req_dsl_013_card_branch_nested_block_comments() {
        let cmp = format!("if def.card_def_id {} \"test.alpha\" {{}}", "==");
        let inside = format!("/* outer /* inner */ {cmp} */\nfn f() {{}}\n");
        assert_eq!(branch(&inside), 0);
        let after = format!("/* outer /* inner */ */ {cmp}\n");
        assert_eq!(branch(&after), 1);
        // unterminated nested comment runs to end of file
        let open = format!("/* a /* b */\n{cmp}\n");
        assert_eq!(branch(&open), 0);
    }

    /// REQ-NFR-008: `tracked_files` lists repository files (run from the xtask directory).
    #[test]
    fn req_nfr_008_tracked_files_lists_repository_files() {
        let files = tracked_files().expect("git repository");
        assert!(files.iter().any(|f| f.path == "xtask/src/guard.rs"));
    }

    /// REQ-DSL-013: card-branch clean samples and exemptions.
    #[test]
    fn req_dsl_013_card_branch_clean() {
        assert_eq!(branch("    if a.card_def_id == b.card_def_id {}\n"), 0);
        assert_eq!(branch("    if phase_label == \"main\" {}\n"), 0);
        assert_eq!(branch("    // if def.card_def_id == \"test.alpha\" {\n"), 0);
        assert_eq!(branch("    /* card.name == \"test.alpha\" */\n"), 0);
        assert_eq!(branch("    let s = \"card.name == x\";\n"), 0);
        assert_eq!(
            branch("    match phase {\n        \"main\" => 1,\n        _ => 2,\n    }\n"),
            0
        );
        assert_eq!(branch("    let c = 'a'; if card.name == other {}\n"), 0);
        let src = "if def.card_def_id == \"test.alpha\" {}\n";
        assert!(check_card_branch("crates/fineprint-core/src/support/map.rs", src).is_empty());
        assert!(check_card_branch("crates/fineprint-base/src/x.rs", src).is_empty());
        assert!(check_card_branch("crates/fineprint-core/src/x.txt", src).is_empty());
        let ok =
            "if def.card_def_id == \"test.alpha\" {} // guard-allow: card-branch (keyed lookup)\n";
        assert_eq!(branch(ok), 0);
        let empty = "if def.card_def_id == \"test.alpha\" {} // guard-allow: card-branch ()\n";
        assert_eq!(branch(empty), 1);
        let blank = "if def.card_def_id == \"test.alpha\" {} // guard-allow: card-branch (  )\n";
        assert_eq!(branch(blank), 1);
    }

    /// REQ-DSL-013, REQ-NFR-004: scanners survive random input (fixed seed).
    #[test]
    fn req_dsl_013_scanners_fuzz_no_panic() {
        let alphabet: Vec<char> =
            "ab_ .=!\"'#r\\/*(){}[]:,\n\t01nameqv\u{e9}matches!(card_def_id match ==!=.eq(=> "
                .chars()
                .collect();
        let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..1000 {
            let mut text = String::new();
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            for _ in 0..(s % 257) {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                text.push(alphabet[(s % alphabet.len() as u64) as usize]);
            }
            let _ = check_card_branch("crates/fineprint-core/src/f.rs", &text);
            let _ = check_card_data_content("a.json", Some(&text));
            let _ = check_card_data_content("a.txt", Some(&text));
            let _ = check_headers("a.rs", &text);
        }
    }

    /// REQ-NFR-012, REQ-NFR-004, REQ-DSL-013: driver sorts, reports and returns exit codes.
    #[test]
    fn req_nfr_012_report_and_exit_codes() {
        let files = vec![
            SourceFile {
                path: "z.rs".to_string(),
                bytes: b"fn x() {}".to_vec(),
            },
            SourceFile {
                path: "a.rs".to_string(),
                bytes: b"fn x() {}".to_vec(),
            },
            SourceFile {
                path: "ok.rs".to_string(),
                bytes: prefixed("//").into_bytes(),
            },
        ];
        let v = scan(Guard::Headers, &files);
        assert_eq!(
            v.iter().map(|x| x.path.as_str()).collect::<Vec<_>>(),
            ["a.rs", "z.rs"]
        );
        assert_eq!(report(&[Guard::Headers], &files), 1);
        assert_eq!(
            report(
                &[Guard::Headers, Guard::CardData, Guard::CardBranch],
                &files[2..]
            ),
            0
        );
        assert_eq!(run(&["bogus".to_string()]), 2);
        assert_eq!(run(&[]), 2);
    }
}
