// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How many items one cost of a definition can have (REQ-ING-008, REQ-NFR-006, R12).

use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use serde_json::Value;

/// The most items that one cost can have. Each can ask for a pick, every answer replays the payment
/// from its start, and every question looks at what is left of the cost, so the work grows with the
/// third power of their number. Definitions are untrusted, and the limit is far above what a
/// printed card needs. One item with a large count is one question and isn't limited.
pub(crate) const MAX_COST_ITEMS: usize = 64;

/// The items of the costs in `list`, with those inside COMPOSITE and PAY_ONE_OF. Counts no further
/// than one above the limit.
fn items<'a>(list: impl IntoIterator<Item = &'a Value>) -> usize {
    let mut open: Vec<&Value> = list.into_iter().collect();
    let mut found = 0;
    while let Some(v) = open.pop() {
        let inner = match v.get("cost").and_then(Value::as_str) {
            Some("COMPOSITE") => v.get("costs"),
            Some("PAY_ONE_OF") => v.get("options"),
            Some(_) => {
                found += 1;
                None
            }
            None => None,
        };
        if found > MAX_COST_ITEMS {
            break;
        }
        open.extend(inner.and_then(Value::as_array).into_iter().flatten());
    }
    found
}

fn has_too_long_cost(a: &AbilityAST) -> bool {
    // Its holder is refused for an ability that can't be written.
    let Ok(whole) = serde_json::to_value(a) else {
        return false;
    };
    let mut open = vec![&whole];
    while let Some(v) = open.pop() {
        let count = match v {
            Value::Array(list) => {
                open.extend(list);
                items(list)
            }
            Value::Object(map) => {
                open.extend(map.values());
                items([v])
            }
            _ => 0,
        };
        if count > MAX_COST_ITEMS {
            return true;
        }
    }
    false
}

/// REQ-ING-008, REQ-NFR-006, R12. Refuses a definition with a cost of more than [`MAX_COST_ITEMS`]
/// items, wherever it is stated, so no offer, preview or payment ever sees one.
pub(crate) fn check_cost_sizes(d: &CardDefinitionDSL) -> Result<(), String> {
    let mut abilities = d.faces.iter().flat_map(|f| &f.abilities);
    abilities
        .find(|a| has_too_long_cost(a))
        .map_or(Ok(()), |a| {
            let id = &a.base().ability_id;
            Err(format!(
                "{id}: {} ability {id}: a cost has more than {MAX_COST_ITEMS} items",
                a.kind()
            ))
        })
}
