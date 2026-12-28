// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Activated abilities and the non-modal cost grammar.
use super::{
    selection,
    semantic::{Rule, quantity},
    trigger,
};
use fineprint_dsl::mana::ManaCostDSL;
use pest::iterators::Pair;
use serde_json::{Value, json};

pub(super) fn cost(p: Pair<'_, Rule>) -> Option<Value> {
    let one = json!({"LITERAL":1});
    Some(match p.as_rule() {
        Rule::tap => json!({"cost":"TAP_SOURCE"}),
        Rule::untap => json!({"cost":"UNTAP_SOURCE"}),
        Rule::loyalty => {
            json!({"cost":"LOYALTY","delta":{"LITERAL":p.as_str().parse::<i32>().ok()?}})
        }
        Rule::life_payment => {
            json!({"cost":"PAY_LIFE","amount":{"LITERAL": quantity(p.into_inner().next()?.as_str())?}})
        }
        Rule::discard => json!({"cost":"DISCARD","selector":{"zones":["HAND"]},"count":one}),
        Rule::sacrifice => {
            let mut pieces = p.into_inner();
            let selector = if let Some(article) = pieces.next() {
                selection::filter(pieces.next()?.as_str(), article.as_str() == "another ")?
            } else {
                json!({"ref":"SELF"})
            };
            json!({"cost":"SACRIFICE","selector":selector,"count":one})
        }
        Rule::mana => {
            let mana = ManaCostDSL::parse(&p.as_str().to_ascii_uppercase()).ok()?;
            json!({"cost":"PAY_MANA","mana":mana})
        }
        _ => return None,
    })
}

pub(super) fn activation<'a>(pair: Pair<'a, Rule>, envelope: &mut Value) -> Option<Pair<'a, Rule>> {
    let mut parts = pair.into_inner();
    let costs = parts.next()?;
    envelope["kind"] = json!("ACTIVATED");
    let loyalty = costs.as_rule() == Rule::loyalty;
    envelope["cost"] = if loyalty {
        envelope["isLoyalty"] = json!(true);
        json!([cost(costs)?])
    } else {
        Value::Array(costs.into_inner().map(cost).collect::<Option<Vec<_>>>()?)
    };
    let body = parts.next()?;
    for suffix in parts {
        let restriction = suffix.into_inner().next()?;
        let (key, value) = match restriction.as_rule() {
            Rule::timing => {
                let timing = match restriction.as_str() {
                    "only as a sorcery" => "SORCERY",
                    "only during your turn" => "YOUR_TURN",
                    "only during combat" => "COMBAT_ONLY",
                    _ => return None,
                };
                ("timing", json!(timing))
            }
            Rule::limit => (
                "limits",
                if restriction.as_str().ends_with("game") {
                    json!([{"perGame":1}])
                } else {
                    json!([{"perTurn":1}])
                },
            ),
            Rule::activate_if => (
                "activateOnlyIf",
                trigger::condition(restriction.into_inner().next()?)?,
            ),
            _ => return None,
        };
        if envelope.get(key).is_some() {
            return None;
        }
        envelope[key] = value;
    }
    if body.as_rule() == Rule::add_mana {
        // Preserve the existing native.mana.add v1 shape used for basic land abilities.
        envelope["isManaAbility"] = json!(!loyalty);
        let mana = body.as_str().strip_prefix("add ")?.to_ascii_uppercase();
        envelope["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":mana,"player":{"ref":"CONTROLLER"},"amount":1}}]);
    }
    Some(body)
}

/// A printed choice of output is a set of mutually exclusive actions on the same
/// source. Only expand simple tap abilities. Limits, conditional output and
/// spending restrictions need shared state and must keep their residue.
pub(super) fn tap_outputs(text: &str) -> Option<Vec<&str>> {
    const COLORS: [&str; 5] = ["{w}", "{u}", "{b}", "{r}", "{g}"];
    let output = text
        .strip_suffix('.')
        .unwrap_or(text)
        .strip_prefix("{t}: add ")?;
    if output == "one mana of any color" {
        return Some(COLORS.to_vec());
    }
    let (head, last) = output.rsplit_once(" or ")?;
    let mut choices = if let Some(list) = head.strip_suffix(',') {
        let list = list.split(", ").collect::<Vec<_>>();
        if list.len() < 2 {
            return None;
        }
        list
    } else {
        vec![head]
    };
    choices.push(last);
    let mut seen = std::collections::BTreeSet::new();
    choices
        .iter()
        .all(|s| (*s == "{c}" || COLORS.contains(s)) && seen.insert(*s))
        .then_some(choices)
}
