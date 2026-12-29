// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 123.2. A sheet is an indexed collection of stickers, never
//! a spell. Name boundaries must be known before it can be used.
use super::*;
use fineprint_dsl::card::{StatStickerDSL, StickerSheetDSL};

pub(super) fn is_sheet(record: &NormalizedCardRecord) -> bool {
    matches!(record.faces.as_slice(), [face] if face.card_types == ["Stickers"])
}

fn ticketed(s: &str) -> Option<(u8, &str)> {
    let (symbols, body) = s.split_once(" — ")?;
    let n = symbols.matches("{TK}").count();
    if !(1..=32).contains(&n) || symbols.len() != n * 4 || body.trim().is_empty() {
        return None;
    }
    Some((u8::try_from(n).ok()?, body))
}

fn stats(s: &str) -> Option<StatStickerDSL> {
    let (tickets, body) = ticketed(s)?;
    let (power, toughness) = body.split_once('/')?;
    if !body.bytes().all(|c| c == b'/' || c.is_ascii_digit()) {
        return None;
    }
    Some(StatStickerDSL {
        tickets,
        power: power.parse().ok()?,
        toughness: toughness.parse().ok()?,
    })
}

fn names(record: &NormalizedCardRecord) -> Option<[String; 3]> {
    let counts = record.sticker_name_lengths.unwrap_or([1; 3]);
    let mut words = record.name.split_whitespace();
    let names = counts.map(|n| {
        words
            .by_ref()
            .take(usize::from(n))
            .collect::<Vec<_>>()
            .join(" ")
    });
    (names.join(" ") == record.name && names.iter().all(|name| !name.is_empty())).then_some(names)
}

pub(super) fn candidate(
    record: &NormalizedCardRecord,
    meld_ids: &MeldIds<'_>,
    grammar: &Grammar<'_>,
) -> Result<Parsed, String> {
    let face = &record.faces[0];
    let names = names(record).ok_or("ambiguous name stickers; supply stickerNameLengths")?;
    let mut lines = face.rules_text.as_deref().unwrap_or_default().lines();
    let (left, a) = lines
        .next()
        .and_then(ticketed)
        .ok_or("missing first ability sticker")?;
    let (right, b) = lines
        .next()
        .and_then(ticketed)
        .ok_or("missing second ability sticker")?;
    let stats = [
        lines
            .next()
            .and_then(stats)
            .ok_or("invalid first power/toughness sticker")?,
        lines
            .next()
            .and_then(stats)
            .ok_or("invalid second power/toughness sticker")?,
    ];
    if lines.next().is_some() || record.layout != "normal" || face.mana_cost.is_some() {
        return Err("unexpected sheet layout, cost or extra text".into());
    }
    // Parse the two granted abilities through the regular grammar with
    // a fresh envelope for each line. The source fingerprint remains
    // that of the original ticketed text, including both P/T entries.
    let mut host = record.clone();
    host.faces[0].card_types = vec!["Artifact".into()];
    host.faces[0].rules_text = Some(a.into());
    let first = grammar.parse(&host);
    let split = first.abilities[0]
        .iter()
        .map(|row| row.ast.len())
        .sum::<usize>();
    host.faces[0].rules_text = Some(format!("{a}\n{b}"));
    let mut result = super::candidate(&host, meld_ids, grammar)?;
    let d = &mut result.definition;
    d.faces[0].card_types.clone_from(&face.card_types);
    d.source.rules_text_hash = rules_text_hash(&record.faces);
    if d.support_status == SupportStatus::AutoParsed {
        d.sticker_sheet = Some(StickerSheetDSL {
            names,
            // Three art markers on each sheet (Unfinity Mechanics,
            // September 20, 2022). Artwork is never part of a definition.
            art_count: 3,
            ability_split: u8::try_from(split).map_err(|_| "too many sticker abilities")?,
            ability_costs: [left, right],
            stats,
        });
        if !d.valid_sticker_sheet() {
            return Err("unresolved sticker payloads".into());
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{import::normalize::normalize_card, tokenize::TokenizerConfig};
    use fineprint_dsl::vocab::RulesVocabulary;
    use serde_json::json;

    /// REQ-ING-006, REQ-ING-008. CR 123.2. No guessed multiword boundaries
    /// and no dropping extra payloads or accepting arbitrary prices.
    #[test]
    fn req_ing_006_sticker_sheet_word_boundaries_and_ability_spans() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let text = "{TK}{TK} — Flying, vigilance\n{TK}{TK}{TK} — Haste\n{TK} — 1/2\n{TK}{TK} — 3/4";
        let mut raw = json!({"oracle_id":"00000000-0000-0000-0000-000000000093",
            "name":"First Two Words Last","type_line":"Stickers","layout":"normal",
            "mana_cost":"","oracle_text":text});
        let parse = |input: &serde_json::Value| {
            let r = normalize_card(input).unwrap();
            candidate(&r, &MeldIds::new(), &grammar)
        };
        assert!(parse(&raw).is_err());
        for bad in [
            json!(null),
            json!([1, 0, 3]),
            json!([1, 1, 1]),
            json!([2, 2]),
            json!([1, 2, 1, 1]),
        ] {
            raw["stickerNameLengths"] = bad;
            assert!(normalize_card(&raw).is_err());
        }
        raw["stickerNameLengths"] = json!([1, 2, 1]);
        let d = parse(&raw).unwrap().definition;
        let sheet = d.sticker_sheet.as_ref().unwrap();
        assert_eq!(sheet.names[1], "Two Words");
        assert_eq!(sheet.ability_split, 2);
        assert_eq!(sheet.ability_costs, [2, 3]);
        assert_eq!(sheet.stats[1].toughness, 4);
        assert_eq!(d.faces[0].abilities.len(), 3);
        assert!(d.valid_sticker_sheet());
        let catalog = std::collections::BTreeMap::new();
        let mut sealed = d.seal().unwrap();
        crate::tests::verify_with_catalog(&sealed, &catalog).unwrap();
        sealed.sticker_sheet.as_mut().unwrap().ability_split = 0;
        assert!(crate::tests::verify_with_catalog(&sealed, &catalog).is_err());
        if let Ok(invalid) = sealed.seal() {
            assert!(crate::tests::verify_with_catalog(&invalid, &catalog).is_err());
        }
        for invalid in [
            format!("{text}\nExtra"),
            text.replace("1/2", "1/?"),
            text.replace("{TK} — 1", "{R} — 1"),
        ] {
            raw["oracle_text"] = json!(invalid);
            assert!(parse(&raw).is_err());
        }
    }
}
