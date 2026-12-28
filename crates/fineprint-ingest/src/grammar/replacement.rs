// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replacements, entry modifications and damage prevention shields.
use super::semantic::{Rule, Targets, quantity};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

pub(super) fn choice(text: &str) -> Option<Value> {
    let (kind, key) = match text {
        "choose a color" => ("COLOR", "chosenColor"),
        "choose a creature type" => ("CREATURE_TYPE", "chosenType"),
        "choose a card name" | "name a card" => ("CARD_NAME", "chosenName"),
        _ => return None,
    };
    Some(json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":kind},"store":key}))
}

pub(super) fn apply(
    pair: Pair<'_, Rule>,
    envelope: &mut Value,
    vocab: &RulesVocabulary,
) -> Option<()> {
    let replacement = pair.into_inner().next()?;
    let mut matcher = json!({"event":"ENTERS","affected":{"ref":"SELF"}});
    let op = match replacement.as_rule() {
        Rule::as_enters => choice(replacement.into_inner().next()?.as_str())?,
        Rule::enters_tapped => json!({"op":"MODIFY_EVENT","set":{"tapped":true}}),
        Rule::enters_with => {
            let mut parts = replacement.into_inner();
            let n = quantity(parts.next()?.as_str())?;
            let kind = parts.next()?.as_str();
            json!({"op":"MODIFY_EVENT","set":{"counterKind":kind,"counterCount":n}})
        }
        Rule::instead => {
            matcher = json!({"event":"DRAWN","affected":{"ref":"CONTROLLER"}});
            let mut targets = Targets::default();
            let instruction = targets.instruction(vocab, replacement.into_inner().next()?)?;
            if !targets.0.is_empty() {
                return None;
            }
            json!({"op":"INSTEAD","instructions":[instruction]})
        }
        Rule::redirect => {
            let affected = if replacement.as_str().starts_with("if ~ ") {
                json!({"ref":"SELF"})
            } else {
                json!({"pred":"IS_CREATURE"})
            };
            matcher = json!({"event":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"},"affected":affected});
            json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})
        }
        Rule::prevent_always => {
            let who = if replacement.as_str().ends_with("you") {
                "CONTROLLER"
            } else {
                "SELF"
            };
            matcher = json!({"event":"DAMAGE_DEALT","affected":{"ref":who}});
            json!({"op":"PREVENT"})
        }
        _ => return None,
    };
    envelope["kind"] = json!("REPLACEMENT");
    envelope["match"] = matcher;
    envelope["replaceWith"] = json!([op]);
    Some(())
}

pub(super) fn shield(pair: Pair<'_, Rule>, targets: &mut Targets) -> Option<Value> {
    let mut op = json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"}});
    for part in pair.into_inner() {
        match part.as_rule() {
            Rule::number => op["amount"] = json!({"LITERAL":quantity(part.as_str())?}),
            Rule::combat => op["combatOnly"] = json!(true),
            Rule::protected => {
                op["recipients"] = if part.as_str() == "you" {
                    json!({"ref":"CONTROLLER"})
                } else {
                    targets.reference(part.as_str())?
                }
            }
            _ => return None,
        }
    }
    Some(op)
}
