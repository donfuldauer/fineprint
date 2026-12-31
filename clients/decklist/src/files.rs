// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::{List, Zone, section};
use serde_json::Value;

pub(super) fn xml(text: &str, list: &mut List) -> Result<(), String> {
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            nodes_limit: 50_000,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Invalid deck XML: {e}"))?;
    for (i, node) in doc.descendants().filter(|n| n.is_element()).enumerate() {
        let tag = node.tag_name().name();
        if tag == "deckname" || tag == "DeckName" {
            list.name = node.text().unwrap_or_default().into();
        }
        let attr = |names: &[&str]| {
            node.attributes()
                .find(|a| names.iter().any(|s| a.name().eq_ignore_ascii_case(s)))
                .map(|a| a.value())
        };
        if !matches!(tag, "Cards" | "Card" | "card" | "cards" | "item")
            || node.children().any(|c| c.is_element())
        {
            continue;
        }
        let mut zone = node
            .ancestors()
            .skip(1)
            .find_map(|n| section(n.attribute("name").unwrap_or(n.tag_name().name())))
            .unwrap_or_default();
        if attr(&["Sideboard", "IsSideboard"])
            .is_some_and(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        {
            zone = Zone::Side;
        }
        let qty = attr(&["Quantity", "Number", "Count", "Qty"]).unwrap_or("1");
        let id = attr(&["CatID", "mtgo_id"]).map(|v| format!("mtgo:{v}"));
        let name = attr(&["Name", "CardName"])
            .or(id.as_deref())
            .or_else(|| node.text())
            .unwrap_or("");
        if id.is_some() {
            list.printing();
        }
        list.add(zone, qty, name, i);
    }
    Ok(())
}

const NAMES: &[&str] = &[
    "name",
    "card",
    "cardname",
    "card name",
    "card_name",
    "card name (english)",
    "english name",
    "card name (front)",
    "oracle name",
    "scryfall id",
    "scryfall_id",
    "mtgo id",
    "mtgo_id",
];
const COUNTS: &[&str] = &[
    "count",
    "quantity",
    "qty",
    "amount",
    "number owned",
    "card count",
    "qty.",
    "number of cards",
    "total quantity",
    "total",
    "copies",
    "quantity owned",
];
pub(super) fn delimiter(text: &str) -> Option<u8> {
    let header = text.lines().next()?.to_ascii_lowercase();
    b",;\t".iter().copied().find(|d| {
        let cols: Vec<_> = header
            .split(char::from(*d))
            .map(|s| s.trim().trim_matches('"'))
            .collect();
        cols.len() > 1 && cols.iter().any(|s| NAMES.contains(s))
    })
}
pub(super) fn table(text: &str, delimiter: u8, list: &mut List) -> Result<(), String> {
    let mut rows = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());
    let header = rows
        .headers()
        .map_err(|e| e.to_string())?
        .iter()
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    let col = |choices: &[&str]| {
        choices
            .iter()
            .find_map(|c| header.iter().position(|s| s == c))
    };
    let name = col(NAMES).ok_or("Missing card name column.")?;
    let count = col(COUNTS);
    let board = col(&[
        "board",
        "section",
        "zone",
        "sideboard",
        "is sideboard",
        "is_sideboard",
        "issideboard",
        "category",
        "categories",
    ]);
    if col(&["set", "edition", "set code", "printing", "collector number"]).is_some() {
        list.printing();
    }
    for (i, r) in rows.records().enumerate() {
        let row = r.map_err(|e| e.to_string())?;
        let where_ = board.map(|j| &row[j]).unwrap_or_default();
        let zone = match where_.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => Zone::Side,
            "acquire" => Zone::Ignore,
            _ => where_
                .split([',', ';', '|'])
                .find_map(section)
                .unwrap_or_default(),
        };
        let mut card = row[name].to_string();
        if header[name].starts_with("mtgo") {
            card = format!("mtgo:{card}");
        }
        if header[name].starts_with("scryfall") {
            card = format!("scryfall:{card}");
        }
        list.add(zone, count.map(|j| &row[j]).unwrap_or("1"), &card, i + 2);
    }
    Ok(())
}

fn items(list: &mut List, v: &Value, zone: Zone) -> Result<(), String> {
    let add = |list: &mut List, i: usize, key: &str, entry: &Value| {
        let zone = entry["board"]
            .as_str()
            .and_then(section)
            .or_else(|| {
                entry["sideboard"]
                    .as_bool()
                    .filter(|b| *b)
                    .map(|_| Zone::Side)
            })
            .or_else(|| {
                entry["categories"]
                    .as_array()?
                    .iter()
                    .find_map(|s| section(s.as_str()?))
            })
            .unwrap_or(zone);
        let name = [
            &entry["cardDefId"],
            &entry["card"]["oracleCard"]["name"],
            &entry["card"]["name"],
            &entry["name"],
            &entry["cardName"],
            &entry["card"],
            entry,
        ]
        .into_iter()
        .find_map(Value::as_str)
        .unwrap_or(key);
        let count = entry
            .get("count")
            .or_else(|| entry.get("quantity"))
            .or_else(|| entry.get("qty"))
            .or_else(|| entry.is_number().then_some(entry));
        let qty = count
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .unwrap_or_else(|| "1".into());
        list.add(zone, &qty, name, i + 1);
    };
    if let Some(rows) = v.as_array() {
        for (i, row) in rows.iter().enumerate() {
            add(list, i, "", row);
        }
    } else if let Some(map) = v.as_object() {
        for (i, (name, row)) in map.iter().enumerate() {
            add(list, i, name, row);
        }
    } else {
        return Err("Invalid JSON card section.".into());
    }
    Ok(())
}
pub(super) fn json_list(text: &str, list: &mut List) -> Result<(), String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("Invalid deck JSON: {e}"))?;
    let mut v = &value;
    if let Some(decks) = v["decks"].as_array() {
        if decks.len() != 1 {
            return Err("Choose a JSON file containing one deck.".into());
        }
        v = &decks[0];
    }
    list.name = v["name"].as_str().unwrap_or_default().to_string();
    if let Some(data) = v.get("data").filter(|d| d.get("mainBoard").is_some()) {
        v = data;
        list.name = v["name"].as_str().unwrap_or_default().to_string();
    }
    let local = v.get("deck").filter(|d| d.is_object()).unwrap_or(v);
    let boards = local.get("boards").unwrap_or(local);
    if boards.is_array() {
        return items(list, boards, Zone::Main);
    }
    for (key, entries) in boards.as_object().ok_or("Missing deck boards.")? {
        if let Some(zone) = section(key) {
            if key == "commandZone" && boards.get("main").is_some() {
                for id in entries.as_array().ok_or("Invalid command zone.")? {
                    let id = id.as_str().ok_or("Invalid commander ID.")?.to_string();
                    if list.leaders.len() >= 1000 || list.leaders.contains(&id) {
                        return Err("Duplicate or excess command-zone entry.".into());
                    }
                    list.leaders.push(id);
                }
            } else if zone == Zone::Ignore {
                if !entries.is_null() && entries.as_array().is_none_or(|a| !a.is_empty()) {
                    list.warnings.insert(
                        "Skipped non-playing sections such as tokens or the maybeboard.".into(),
                    );
                }
            } else {
                items(list, entries.get("cards").unwrap_or(entries), zone)?;
            }
        }
    }
    if list.leaders.len() > 1000 || list.leaders.iter().any(|id| !list.main.contains_key(id)) {
        return Err("Command-zone cards must also be present in the main deck.".into());
    }
    Ok(())
}
