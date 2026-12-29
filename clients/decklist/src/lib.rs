// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Local deck import shared by both Lumen clients.
#![forbid(unsafe_code)]

/// Parse a player-supplied list against the selected local catalog.
pub fn parse(text: &str, catalog: &str) -> Result<serde_json::Value, String> {
    if text.len() > 2 * 1024 * 1024 || catalog.len() > 32 * 1024 * 1024 {
        return Err("Deck or collection exceeds the import limit.".into());
    }
    let cards: serde_json::Value = serde_json::from_str(catalog).map_err(|_| "Invalid catalog.")?;
    import(text.trim_start_matches('\u{feff}').trim(), &cards)
}

mod files;
mod text;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, PartialEq)]
enum Zone {
    #[default]
    Main,
    Side,
    Companion,
    Leader,
    Ignore,
}

fn section(raw: &str) -> Option<Zone> {
    if raw.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let s = raw
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_ascii_lowercase();
    Some(match s.as_str() {
        "deck" | "cards" | "decklist" | "main" | "mainboard" | "main deck" | "maindeck"
        | "main deck cards" | "mainboards" | "decklist main" | "library" | "md" => Zone::Main,
        "sideboard" | "sideboards" | "side" | "side board" | "sb" => Zone::Side,
        "companion" | "companions" => Zone::Companion,
        "commander" | "commanders" | "command zone" | "commandzone" | "commander(s"
        | "signature spell" | "oathbreaker" | "cmdr" | "cm" => Zone::Leader,
        "considering" | "maybeboard" | "maybe" | "tokens" | "token" | "acquireboard"
        | "attractions" | "stickers" | "extras" | "consideringboard" => Zone::Ignore,
        _ => return None,
    })
}

fn normalized(s: &str) -> String {
    s.replace(['’', '‘'], "'")
        .replace('／', "/")
        .replace(" // ", "//")
        .replace(" / ", "//")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Default)]
struct Catalog {
    exact: BTreeMap<String, BTreeSet<String>>,
    names: BTreeMap<String, BTreeSet<String>>,
    ids: BTreeSet<String>,
}
impl Catalog {
    fn new(data: &Value) -> Result<Self, String> {
        let mut out = Self::default();
        let cards = data.as_object().ok_or("Select a card collection first.")?;
        for (id, m) in cards {
            if m["token"] == true
                || m["typeLine"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("Token "))
            {
                continue;
            }
            out.ids.insert(id.clone());
            let mut alias = |s: String| {
                out.names.entry(s).or_default().insert(id.clone());
            };
            if let Some(name) = m["name"].as_str() {
                out.exact
                    .entry(normalized(name))
                    .or_default()
                    .insert(id.clone());
                if let Some((front, _)) = name.split_once("//") {
                    alias(normalized(front));
                }
            }
            for (key, kind) in [
                ("mtgoId", "mtgo"),
                ("mtgo_id", "mtgo"),
                ("arenaId", "arena"),
                ("scryfallId", "scryfall"),
            ] {
                if let Some(v) = m.get(key).filter(|v| v.is_number() || v.is_string()) {
                    alias(format!(
                        "{kind}:{}",
                        v.as_str().map_or_else(|| v.to_string(), str::to_owned)
                    ));
                }
            }
        }
        Ok(out)
    }
    fn find(&self, raw: &str) -> Result<Option<String>, String> {
        if self.ids.contains(raw) {
            return Ok(Some(raw.into()));
        }
        let key = normalized(raw);
        let Some(ids) = self.exact.get(&key).or_else(|| self.names.get(&key)) else {
            return Ok(None);
        };
        if ids.len() != 1 {
            return Err(format!(
                "Ambiguous card ‘{raw}’. Specify its collection ID."
            ));
        }
        Ok(ids.first().cloned())
    }
}

#[derive(Default)]
struct List {
    name: String,
    main: BTreeMap<String, u32>,
    side: BTreeMap<String, u32>,
    companions: BTreeSet<String>,
    leaders: Vec<String>,
    warnings: BTreeSet<String>,
    errors: Vec<String>,
    catalog: Catalog,
}
impl List {
    fn problem(&mut self, msg: String) {
        if self.errors.len() < 12 {
            self.errors.push(msg.chars().take(200).collect());
        }
    }
    fn add(&mut self, zone: Zone, qty: &str, raw: &str, line: usize) {
        if zone == Zone::Ignore {
            self.warnings
                .insert("Skipped non-playing sections such as tokens or the maybeboard.".into());
            return;
        }
        let Ok(count) = qty.trim().parse::<u32>() else {
            return self.problem(format!("Entry {line}: invalid count ‘{qty}’."));
        };
        if !(1..=1000).contains(&count)
            || (matches!(zone, Zone::Leader | Zone::Companion) && count != 1)
        {
            return self.problem(format!("Entry {line}: invalid quantity {count} for {raw}."));
        }
        let raw = raw.trim();
        let mut found = None;
        for (index, candidate) in text::names(raw).into_iter().enumerate() {
            match self.catalog.find(candidate) {
                Err(msg) => return self.problem(format!("Entry {line}: {msg}")),
                Ok(Some(id)) => {
                    if index != 0 {
                        self.printing();
                    }
                    found = Some(id);
                    break;
                }
                _ => {}
            }
        }
        let Some(id) = found else {
            return self.problem(format!(
                "Entry {line}: ‘{raw}’ is missing from this collection."
            ));
        };
        if zone == Zone::Companion {
            self.companions.insert(id);
            return;
        }
        if zone == Zone::Leader {
            if self.leaders.len() >= 1000 {
                return self.problem("Too many command-zone cards.".into());
            }
            if self.leaders.contains(&id) {
                return self.problem(format!("Repeated commander ‘{raw}’."));
            }
            self.leaders.push(id.clone());
        }
        let board = if zone == Zone::Side {
            &mut self.side
        } else {
            &mut self.main
        };
        let n = board.entry(id).or_default();
        *n = n.saturating_add(count);
        if *n > 1000 || board.len() > 1000 {
            self.problem("Deck exceeds the 1,000-entry or copy limit.".into());
        }
    }
    fn printing(&mut self) {
        self.warnings.insert(
            "Matched cards to local definitions. Printing, finish and edition details may differ."
                .into(),
        );
    }
    fn finish(mut self) -> Result<Value, String> {
        // Arena can repeat the designated companion in its full sideboard.
        // Use that count when present, independent of section order.
        for id in self.companions {
            self.side.entry(id).or_insert(1);
        }
        if self.side.len() > 1000 {
            return Err("Deck exceeds the 1,000-entry or copy limit.".into());
        }
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n"));
        }
        if self.main.is_empty() {
            return Err("No main-deck cards found. Include quantities and names.".into());
        }
        let entries = |map: BTreeMap<String, u32>| {
            map.into_iter()
                .map(|(id, n)| json!({"cardDefId":id,"count":n}))
                .collect::<Vec<_>>()
        };
        Ok(
            json!({"name":if self.name.trim().is_empty(){"Imported deck".into()}else{self.name.trim().chars().take(80).collect::<String>()},
            "deck":{"main":entries(self.main),"sideboard":entries(self.side),"commandZone":self.leaders},"warnings":self.warnings}),
        )
    }
}
fn import(text: &str, cards: &Value) -> Result<Value, String> {
    let mut list = List {
        catalog: Catalog::new(cards)?,
        ..List::default()
    };
    if text.starts_with('<') {
        files::xml(text, &mut list)?;
    } else if text.starts_with('{')
        || text
            .strip_prefix('[')
            .is_some_and(|rest| rest.trim_start().starts_with(['{', '"', ']']))
    {
        files::json_list(text, &mut list)?;
    } else if let Some(delimiter) = files::delimiter(text) {
        files::table(text, delimiter, &mut list)?;
    } else {
        text::lines(text, &mut list);
    }
    list.finish()
}

#[cfg(test)]
mod tests;
