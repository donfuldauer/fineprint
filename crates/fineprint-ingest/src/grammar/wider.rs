// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of wider.pest (REQ-ING-005, REQ-DSL-013, REQ-DSL-015). `clauses.rs` hands its pairs
//! over, as it does for extras.pest.

use super::{
    clauses::{child, texts},
    selection,
    semantic::{Rule, Targets, quantity},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// Whether `rule` is one of the whole-clause instructions of wider.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::outside_offer
            | Rule::outside_put
            | Rule::outside_split
            | Rule::outside_search
            | Rule::outside_play
            | Rule::outside_cast
    )
}

fn native(id: &str, params: &Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// What a card must be, without its zones. `None` inside: any card.
fn described(card: &Pair<'_, Rule>) -> Option<Option<Value>> {
    let kind = texts(card, Rule::hand_filter).first().copied();
    let mut filter = match kind {
        Some(kind) => Some(super::zones::inspected_card(kind, "")?),
        None => None,
    };
    if child(card, Rule::outside_self).is_some() {
        // `bind_search_name` puts the printed name in.
        let name = json!({"pred":"HAS_NAME","value":{"name":"~"}});
        filter = Some(match filter {
            Some(kind) => json!({"op":"AND","conditions":[kind,name]}),
            None => name,
        });
    }
    if let Some(fields) = filter.as_mut().and_then(Value::as_object_mut) {
        fields.remove("zones");
    }
    Some(filter)
}

fn amount(text: &str) -> Option<u32> {
    quantity(text).filter(|n| *n > 0)
}

impl Targets {
    /// The instructions of one whole-clause rule of wider.pest.
    pub(super) fn wider(
        &mut self,
        _vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let numbers = || {
            texts(pair, Rule::number)
                .into_iter()
                .map(amount)
                .collect::<Option<Vec<_>>>()
        };
        let mut params = json!({});
        if let Some(card) = child(pair, Rule::outside_card)
            && let Some(filter) = described(&card)?
        {
            params["filter"] = filter;
        }
        Some(vec![match pair.as_rule() {
            Rule::outside_offer => {
                params["reveal"] = json!(true);
                if let Some(exiled) = child(pair, Rule::outside_exiled) {
                    // One list for both places, so both must describe the same cards.
                    if described(&exiled)?.unwrap_or_default() != params["filter"] {
                        return None;
                    }
                    params["also"] = json!(["EXILE"]);
                }
                native("native.outside.take", &params)
            }
            Rule::outside_put => {
                if text.starts_with("shuffle ") {
                    let [most] = numbers()?[..] else { return None };
                    params = json!({"count":{"LITERAL":most},"to":"LIBRARY_SHUFFLED"});
                } else {
                    if text.ends_with(" library") {
                        params["to"] = json!("LIBRARY_TOP");
                    }
                    // CR 400.11a. A card of a stated kind may be missing, any card may not.
                    if !text.starts_with("you may ") {
                        params["mandatory"] = json!(true);
                    }
                }
                native("native.outside.take", &params)
            }
            Rule::outside_split | Rule::outside_search if !numbers()?.is_empty() => {
                let [all, some] = numbers()?[..] else {
                    return None;
                };
                if some >= all
                    || text.ends_with("that card into your hand") != (some == 1)
                        && pair.as_rule() == Rule::outside_split
                {
                    return None;
                }
                params = json!({"count":{"LITERAL":all},"exactly":true,"differentNames":true,
                    "opponentChooses":some});
                if pair.as_rule() == Rule::outside_search {
                    params["filter"] =
                        selection::typed_card(texts(pair, Rule::hand_filter).first()?)?;
                    params["also"] = json!(["LIBRARY"]);
                    params["restToLibrary"] = json!(true);
                }
                native("native.outside.take", &params)
            }
            Rule::outside_search => {
                params["also"] = json!(["LIBRARY", "GRAVEYARD"]);
                params["reveal"] = json!(true);
                native("native.outside.take", &params)
            }
            Rule::outside_play => native("native.outside.permit", &params),
            Rule::outside_cast => {
                if let Some(kind) = texts(pair, Rule::hand_filter).first() {
                    params["filter"] = selection::typed_card(kind)?;
                }
                native("native.outside.cast", &params)
            }
            _ => return None,
        }])
    }
}
