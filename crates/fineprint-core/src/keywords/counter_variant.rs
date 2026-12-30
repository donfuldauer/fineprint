// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword counters of a variant of a keyword, such as "hexproof from red" (CR 122.1b, 702.11d;
//! REQ-DSL-014). The layer system gives the object a keyword named after the whole counter
//! ([`crate::layers::keyword_counter_ability`]), so that an effect can remove that variant alone.
//! No macro has such a name: here the counter is written out as the keyword that a card prints.

use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use crate::layers::keyword_id;

const COLORS: [&str; 5] = ["white", "blue", "black", "red", "green"];

/// The printed keyword that `k` stands for, if a counter of a keyword variant gives it. `None` for
/// every other instance, and for a variant whose words the engine can't read.
pub(super) fn printed_form(k: &KeywordInstanceAST) -> Option<KeywordInstanceAST> {
    let kind = k.base.ability_id.strip_prefix("counter:")?;
    if k.params.is_some() || k.keyword != keyword_id(kind) {
        return None;
    }
    let (keyword, name, value) = if kind == "trample over luminaries" {
        // CR 702.19c.
        ("TRAMPLE", "overLuminaries", json!(true))
    } else {
        let text = kind.strip_prefix("hexproof from ")?;
        if text == "activated and triggered abilities" {
            ("HEXPROOF", "abilitiesOnly", json!(true))
        } else {
            ("HEXPROOF", "from", qualities(text)?)
        }
    };
    let mut printed = KeywordInstanceAST::new(k.base.clone(), keyword);
    printed.params = Some([(name.to_owned(), value)].into());
    Some(printed)
}

/// CR 702.11d, 702.11f. "red", "red and from blue" or "each color" as the list of qualities that
/// the hexproof macro takes.
fn qualities(text: &str) -> Option<Value> {
    if text == "each color" {
        return Some(COLORS.iter().map(|c| has_color(c)).collect());
    }
    text.split(" and from ").map(quality).collect()
}

fn has_color(name: &str) -> Value {
    json!({"pred": "HAS_COLOR", "value": {"name": name}})
}

/// One quality: a color, a number of colors, a card type, a supertype or a subtype, in the
/// singular or with a regular plural.
fn quality(word: &str) -> Option<Value> {
    if COLORS.contains(&word) {
        return Some(has_color(word));
    }
    match word {
        "colorless" => return Some(json!({"pred": "IS_COLORLESS"})),
        "multicolored" => return Some(json!({"pred": "IS_MULTICOLORED"})),
        "monocolored" => {
            return Some(
                json!({"op": "NOT", "condition": {"op": "OR", "conditions": [
                {"pred": "IS_COLORLESS"}, {"pred": "IS_MULTICOLORED"}]}}),
            );
        }
        _ => {}
    }
    let singular = match word {
        "sorceries" => "sorcery",
        "luminaries" => "luminary",
        _ => word.strip_suffix('s').unwrap_or(word),
    };
    let vocabulary = RulesVocabulary::bundled().ok()?;
    let is = |n: &&String| n.eq_ignore_ascii_case(word) || n.eq_ignore_ascii_case(singular);
    let has = |pred: &str, name: &str| json!({"pred": pred, "value": {"name": name}});
    if let Some(name) = vocabulary.card_types.iter().find(is) {
        return Some(has("HAS_CARD_TYPE", name));
    }
    if let Some(name) = vocabulary.supertypes.iter().find(is) {
        return Some(has("HAS_SUPERTYPE", name));
    }
    let mut subtypes = vocabulary.subtype_groups.iter().flat_map(|g| &g.subtypes);
    subtypes.find(is).map(|name| has("HAS_SUBTYPE", name))
}

#[cfg(test)]
mod tests {
    use super::super::ALL_KEYWORDS;
    use super::*;
    use crate::layers::keyword_counter_ability;
    use fineprint_dsl::ability::AbilityBase;
    use fineprint_dsl::card::AbilityAST;

    fn counter(kind: &str) -> KeywordInstanceAST {
        let AbilityAST::Keyword(k) = keyword_counter_ability(kind) else {
            panic!("{kind}");
        };
        k
    }

    /// REQ-DSL-014; CR 122.1b, 702.11d, 702.11f, 702.19c: a counter of a keyword variant expands
    /// exactly as the printed keyword with the same words does.
    #[test]
    fn req_dsl_014_variant_counters_expand_as_the_printed_keyword() {
        let red = || has_color("red");
        let kinds = [
            ("hexproof from red", "HEXPROOF", json!({"from": [red()]})),
            (
                "hexproof from red and from blue",
                "HEXPROOF",
                json!({"from": [red(), has_color("blue")]}),
            ),
            (
                "hexproof from each color",
                "HEXPROOF",
                json!({"from": COLORS.map(has_color)}),
            ),
            (
                "hexproof from artifacts",
                "HEXPROOF",
                json!({"from": [{"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}]}),
            ),
            (
                "hexproof from activated and triggered abilities",
                "HEXPROOF",
                json!({"abilitiesOnly": true}),
            ),
            (
                "trample over luminaries",
                "TRAMPLE",
                json!({"overLuminaries": true}),
            ),
        ];
        for (kind, keyword, params) in kinds {
            let base = AbilityBase::new(format!("counter:{kind}"));
            let mut printed = KeywordInstanceAST::new(base, keyword);
            printed.params = serde_json::from_value(params).unwrap();
            let expected = ALL_KEYWORDS.expand(&printed).expect(kind);
            assert_eq!(ALL_KEYWORDS.expand(&counter(kind)), Ok(expected), "{kind}");
        }
    }

    /// REQ-DSL-014, REQ-ING-008: every quality of a number of colors or in the plural is a selector that the macro
    /// reads, words without a meaning stay unknown, and a keyword that no counter gives isn't
    /// written out.
    #[test]
    fn req_dsl_014_only_readable_counters_are_written_out() {
        for quality in ["colorless", "monocolored", "multicolored", "sorceries"] {
            let kind = format!("hexproof from {quality}");
            assert!(ALL_KEYWORDS.expand(&counter(&kind)).is_ok(), "{kind}");
        }
        for kind in ["hexproof from nonsense", "flying from red"] {
            assert_eq!(printed_form(&counter(kind)), None, "{kind}");
            assert!(ALL_KEYWORDS.expand(&counter(kind)).is_err(), "{kind}");
        }
        assert_eq!(printed_form(&counter("hexproof")), None);
        let grant = AbilityBase::new("grant.HEXPROOF_FROM_RED");
        let grant = KeywordInstanceAST::new(grant, "HEXPROOF_FROM_RED");
        assert_eq!(printed_form(&grant), None);
    }
}
