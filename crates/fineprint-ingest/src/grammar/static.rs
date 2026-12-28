// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Continuous characteristic changes and rule modifications.
use super::{selection, semantic::Rule, trigger};
use pest::iterators::Pair;
use serde_json::{Value, json};

fn affected(text: &str) -> Option<Value> {
    if text == "enchanted creature" {
        return Some(json!({"ref":"ENCHANTED"}));
    }
    if text == "equipped creature" {
        return Some(json!({"ref":"EQUIPPED"}));
    }
    if text == "~" {
        return Some(json!({"ref":"SELF"}));
    }
    if let Some(rest) = text.strip_prefix("other ") {
        selection::filter(rest, true)
    } else {
        selection::filter(text, false)
    }
}

fn spells(pair: Pair<'_, Rule>, controller: bool) -> Option<Value> {
    if pair.as_str() == "~" {
        return Some(json!({"ref":"SELF"}));
    }
    let mut conditions = Vec::new();
    if let Some(kind) = pair.into_inner().next() {
        // A permanent spell is defined by its card type: nothing on the stack is a permanent.
        conditions.push(if kind.as_str() == "permanent" {
            let types = ["artifact", "battle", "creature", "enchantment", "luminary"]
                .map(selection::permanent);
            json!({"op":"OR","conditions":types})
        } else {
            selection::permanent(kind.as_str())?
        });
    }
    if controller {
        conditions.push(selection::controlled("CONTROLLER"));
    }
    let mut selector = match conditions.len() {
        0 => json!({}),
        1 => conditions.pop()?,
        _ => json!({"op":"AND","conditions":conditions}),
    };
    selector["zones"] = json!(["STACK"]);
    Some(selector)
}

fn modification(pair: Pair<'_, Rule>, id: &str) -> Option<Value> {
    let rule = pair.as_rule();
    let ours = pair.as_str().contains(" you cast ");
    let mut parts = pair.into_inner();
    let first = parts.next()?;
    Some(match rule {
        Rule::restriction_rule => {
            if parts.next()?.as_rule() == Rule::attack {
                json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":affected(first.as_str())?,"rule":"CANT_ATTACK"})
            } else {
                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":affected(first.as_str())?,"rule":"CANT_BLOCK"})
            }
        }
        Rule::permission => json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
            "timing":"INSTANT","objects":spells(first,false)?,"player":{"ref":"CONTROLLER"}}),
        Rule::cost_change => {
            let amount = parts.next()?.as_str().parse::<u32>().ok()?;
            let kind = if parts.next()?.as_str() == "more" {
                "COST_INCREASE"
            } else {
                "COST_REDUCTION"
            };
            let own = first.as_str() == "~";
            let mut rule = json!({"type":"RULE","kind":kind,"objects":spells(first,ours)?,"genericAmount":{"LITERAL":amount}});
            if !ours && !own {
                rule["players"] = json!({"players":"ALL_PLAYERS"});
            }
            rule
        }
        Rule::bonus => {
            let power = parts.next()?.as_str().parse::<i32>().ok()?;
            let toughness = parts.next()?.as_str().parse::<i32>().ok()?;
            json!({"type":"CHAR","layer":"7c","affected":affected(first.as_str())?,
                "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}})
        }
        Rule::grant => {
            let keyword = parts
                .next()?
                .as_str()
                .replace(' ', "_")
                .to_ascii_uppercase();
            json!({"type":"CHAR","layer":"6","affected":affected(first.as_str())?,
                "modification":{"op":"ADD_ABILITY","ability":{"abilityId":format!("{id}.grant"),
                "kind":"KEYWORD","keyword":keyword}}})
        }
        _ => return None,
    })
}

pub(super) fn apply(pair: Pair<'_, Rule>, id: &str, envelope: &mut Value) -> Option<()> {
    let mut parts = pair.into_inner();
    let mut rule = parts.next()?;
    if rule.as_rule() == Rule::gate {
        envelope["condition"] = trigger::condition(rule.into_inner().next()?)?;
        rule = parts.next()?;
    }
    if rule.as_rule() == Rule::cost_change && rule.as_str().starts_with('~') {
        envelope["functionsIn"] = json!(["STACK"]);
    }
    envelope["kind"] = json!("STATIC");
    let mut effects = vec![modification(rule.clone(), id)?];
    if rule.as_rule() == Rule::bonus
        && let Some(keyword) = rule.into_inner().nth(3)
    {
        let keyword = keyword.as_str().replace(' ', "_").to_ascii_uppercase();
        effects.push(
            json!({"type":"CHAR","layer":"6","affected":effects[0]["affected"],
            "modification":{"op":"ADD_ABILITY","ability":{"abilityId":format!("{id}.grant"),
            "kind":"KEYWORD","keyword":keyword}}}),
        );
    }
    envelope["effects"] = Value::Array(effects);
    Some(())
}
