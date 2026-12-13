// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Semantic actions for core.pest. The DSL's strict decoder checks every constructed
//! envelope, including opaque-field and selector constraints, before it can escape.

use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

#[derive(pest_derive::Parser)]
#[grammar = "grammar/core.pest"]
struct Core;

fn quantity(s: &str) -> Option<u32> {
    match s {
        "a" | "an" | "one" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        _ => s.parse().ok(),
    }
}

fn literal(p: Pair<'_, Rule>) -> Option<Value> {
    Some(json!({"LITERAL":quantity(p.as_str())?}))
}

fn card_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE", "value":{"name":name}})
}

/// Accumulate target slots in instruction order. Reuse the same reference
/// constructor for player selectors, object selectors and event subjects.
#[derive(Default)]
struct Targets(Vec<Value>);

impl Targets {
    // CR 115.2, 115.4, 109.2. A player is not in a zone. Restrict just the
    // object arm of the mixed selector to permanents.
    fn reference(&mut self, target: &str) -> Option<Value> {
        let mut selector = match target {
            "~" => return Some(json!({"ref":"SELF"})),
            "target player" => json!({"pred":"IS_PLAYER"}),
            "target creature" => json!({"pred":"IS_CREATURE"}),
            "target permanent" => json!({"pred":"IS_PERMANENT"}),
            "target land" => card_type("Land"),
            "target artifact" => card_type("Artifact"),
            "target enchantment" => card_type("Enchantment"),
            "target planeswalker" => card_type("Planeswalker"),
            "target battle" => card_type("Battle"),
            "any target" => json!({"op":"OR", "conditions":[
                {"pred":"IS_PLAYER"}, {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
                {"op":"OR","conditions":[{"pred":"IS_CREATURE"}, card_type("Planeswalker"), card_type("Battle")]}]}
            ]}),
            _ => return None,
        };
        if !matches!(target, "target player" | "any target") {
            selector["zones"] = json!(["BATTLEFIELD"]);
        }
        let slot = self.0.len();
        self.0
            .push(json!({"slot":slot,"selector":selector,"min":1,"max":1}));
        Some(json!({"ref":"TARGET","slot":slot}))
    }

    fn instruction(&mut self, vocab: &RulesVocabulary, pair: Pair<'_, Rule>) -> Option<Value> {
        let rule = pair.as_rule();
        let mut parts = pair.into_inner().peekable();
        Some(match rule {
            Rule::draw | Rule::life => {
                let player = if parts.peek()?.as_rule() == Rule::player {
                    self.reference(parts.next()?.as_str())?
                } else {
                    json!({"ref":"CONTROLLER"})
                };
                if rule == Rule::draw {
                    json!({"op":"DRAW","player":player,"count":literal(parts.next()?)?})
                } else {
                    let op = if parts.next()?.as_rule() == Rule::gain {
                        "GAIN_LIFE"
                    } else {
                        "LOSE_LIFE"
                    };
                    json!({"op":op,"player":player,"amount":literal(parts.next()?)?})
                }
            }
            Rule::damage => {
                let amount = literal(parts.next()?)?;
                let recipients = self.reference(parts.next()?.as_str())?;
                json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":recipients,"amount":amount})
            }
            Rule::exile | Rule::destroy => {
                let objects = self.reference(parts.next()?.as_str())?;
                if rule == Rule::exile {
                    json!({"op":"MOVE","objects":objects,"toZone":"EXILE"})
                } else {
                    json!({"op":"DESTROY","objects":objects})
                }
            }
            Rule::put | Rule::remove => {
                let op = if rule == Rule::put {
                    "PUT_COUNTERS"
                } else {
                    "REMOVE_COUNTERS"
                };
                let count = literal(parts.next()?)?;
                let kind = parts.next()?.as_str();
                let objects = self.reference(parts.next()?.as_str())?;
                json!({"op":op,"objects":objects,"kind":kind,"count":count})
            }
            Rule::pump => {
                let affected = self.reference(parts.next()?.as_str())?;
                let power = parts.next()?.as_str().parse::<i32>().ok()?;
                let toughness = parts.next()?.as_str().parse::<i32>().ok()?;
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"CHAR","layer":"7c","affected":affected,
                        "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}}]})
            }
            Rule::token => {
                let count = literal(parts.next()?)?;
                let token = parts.next()?;
                if token.as_rule() == Rule::word {
                    let kind = &vocab
                        .predefined_tokens
                        .iter()
                        .find(|t| t.name.eq_ignore_ascii_case(token.as_str()))?
                        .name;
                    json!({"op":"CREATE_PREDEFINED_TOKEN","kind":kind,"count":count})
                } else {
                    json!({"op":"CREATE_TOKEN","inline":inline(vocab, token)?,"count":count})
                }
            }
            _ => return None,
        })
    }
}

fn inline(vocab: &RulesVocabulary, token: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = token.into_inner();
    let power = quantity(parts.next()?.as_str())?;
    let toughness = quantity(parts.next()?.as_str())?;
    let mut inline = json!({"cardTypes":["Creature"],"power":power,"toughness":toughness});
    for part in parts {
        match part.as_rule() {
            Rule::color if part.as_str() == "colorless" => inline["colors"] = json!([]),
            Rule::color => inline["colors"] = json!([part.as_str()]),
            Rule::word => {
                let subtype = vocab
                    .subtypes_of("Creature")
                    .find(|s| s.eq_ignore_ascii_case(part.as_str()))?;
                inline["subtypes"] = json!([subtype]);
            }
            _ => return None,
        }
    }
    Some(inline)
}

pub(super) fn compile(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    anchor: Option<&str>,
    text: &str,
) -> Option<AbilityAST> {
    let line = Core::parse(Rule::ability, text).ok()?.next()?;
    let mut envelope = json!({"abilityId":id,"kind":"SPELL","textSpan":span});
    if let Some(word) = anchor {
        envelope["abilityWord"] = json!(word);
    }
    let mut targets = Targets::default();
    let mut effect = Vec::new();
    for pair in line.into_inner() {
        match pair.as_rule() {
            Rule::EOI => break,
            Rule::trigger => {
                let kind = match pair.into_inner().next()?.as_rule() {
                    Rule::enters => "ENTERS",
                    Rule::dies => "DIES",
                    _ => return None,
                };
                envelope["kind"] = json!("TRIGGERED");
                envelope["functionsIn"] = json!(["BATTLEFIELD"]);
                envelope["trigger"] =
                    json!({"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}});
            }
            _ => effect.push(targets.instruction(vocab, pair)?),
        }
    }
    if !targets.0.is_empty() {
        envelope["targets"] = Value::Array(targets.0);
    }
    envelope["effect"] = Value::Array(effect);
    serde_json::from_value(envelope).ok()
}
