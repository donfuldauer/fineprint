// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::{List, Zone, section};

// Always try the full name first. Punctuation and parenthetical text can be part of a name.
pub(super) fn names(raw: &str) -> Vec<&str> {
    let mut out = vec![raw];
    let mut s = raw;
    if s.starts_with('[')
        && let Some((_, name)) = s.split_once(']')
    {
        s = name.trim();
        out.push(s);
    }
    for sep in [" #", " *", " !", " [", " (", " | ", " <", " {", " // "] {
        if let Some((name, _)) = s.rsplit_once(sep) {
            s = name.trim();
            out.push(s);
        }
    }
    if let Some((name, _)) = s.split_once('|') {
        out.push(name.trim());
    }

    out
}

fn heading(s: &str) -> bool {
    !s.starts_with(|c: char| c.is_ascii_digit())
        && matches!(
            s.trim_matches(|c: char| !c.is_alphabetic())
                .to_lowercase()
                .as_str(),
            "creatures"
                | "artifacts"
                | "instants"
                | "sorceries"
                | "enchantments"
                | "planeswalkers"
                | "lands"
                | "spells"
                | "battles"
                | "other"
                | "noncreatures"
                | "non-creature spells"
                | "noncreature spells"
                | "permanents"
        )
}

/// Whether a category in square brackets is `name`, whatever its options:
/// `[Creature,Maybeboard{noDeck}{noPrice}]`.
fn tagged(row: &str, name: &str) -> bool {
    row.split('[')
        .skip(1)
        .filter_map(|rest| rest.split_once(']'))
        .flat_map(|(tags, _)| tags.split(','))
        .any(|tag| tag.split('{').next().unwrap_or(tag).trim() == name)
}

pub(super) fn lines(input: &str, list: &mut List) {
    let mut zone = Zone::Main;
    let mut blank = false;
    let mut explicit = false;
    let mut about = false;
    for (i, raw) in input.lines().enumerate() {
        let line = i + 1;
        let raw = raw.trim();
        if raw.is_empty() {
            blank = !list.main.is_empty();
            continue;
        }
        let header = raw.trim_start_matches(['/', '#']).trim();
        if let Some(z) = section(header) {
            zone = z;
            blank = false;
            explicit = true;
            about = false;
            continue;
        }
        if heading(header) {
            blank = false;
            explicit = true;
            continue;
        }
        if header.eq_ignore_ascii_case("[metadata]") {
            about = true;
            continue;
        }
        if let Some(name) = header.strip_prefix("Name=") {
            list.name = name.into();
            continue;
        }
        if header.eq_ignore_ascii_case("about") {
            about = true;
            continue;
        }
        if let Some(name) = header
            .strip_prefix("Name ")
            .or_else(|| header.strip_prefix("Name:"))
            .or_else(|| header.strip_prefix("NAME:"))
        {
            list.name = name.trim().into();
            continue;
        }
        // Where a deck editor shows the cards, not cards.
        if raw.starts_with("LAYOUT MAIN:") || raw.starts_with("LAYOUT SIDEBOARD:") {
            continue;
        }
        if raw.starts_with("//")
            || raw.starts_with("#")
            || raw.starts_with(';')
            || (about && raw.contains('='))
        {
            continue;
        }
        if blank && !explicit && zone == Zone::Main {
            zone = Zone::Side;
            list.warnings.insert(
                "Treated the second block after a blank line as sideboard. Check the preview."
                    .into(),
            );
        }
        blank = false;
        let mut dest = zone;
        let mut row = raw;
        if let Some((prefix, rest)) = raw.split_once(':')
            && let Some(z) = section(prefix)
        {
            dest = z;
            row = rest.trim();
        }
        let lower = row.to_ascii_lowercase();
        if lower.contains("*cmdr*") || tagged(&lower, "commander") || lower.contains("#!commander")
        {
            dest = Zone::Leader;
        }
        if lower.contains("*sb*") || tagged(&lower, "sideboard") {
            dest = Zone::Side;
        }
        if lower.contains("*mb*") || tagged(&lower, "maybeboard") {
            dest = Zone::Ignore;
        }
        if let Some((num, rest)) = row.split_once('[')
            && num.trim().parse::<u32>().is_ok()
            && let Some((_, name)) = rest.split_once(']')
        {
            list.printing();
            list.add(dest, num.trim(), name, line);
            continue;
        }
        let (qty, name) = row.split_once(char::is_whitespace).unwrap_or(("", row));
        let number = qty.trim_end_matches(['x', 'X']);
        if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
            list.add(
                dest,
                number,
                name.trim_start().strip_prefix("x ").unwrap_or(name),
                line,
            );
        } else if let Some((name, n)) = row.rsplit_once(" x")
            && n.parse::<u32>().is_ok()
        {
            list.add(dest, n, name, line);
        } else {
            list.add(dest, "1", row, line);
        }
    }
}
