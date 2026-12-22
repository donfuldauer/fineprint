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
#[grammar = "grammar/targets.pest"]
#[grammar = "grammar/triggers.pest"]
#[grammar = "grammar/activated.pest"]
#[grammar = "grammar/static.pest"]
#[grammar = "grammar/replacement.pest"]
#[grammar = "grammar/modal.pest"]
pub(super) struct Core;

pub(super) fn quantity(s: &str) -> Option<u32> {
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
    if p.as_str() == "x" {
        return Some(json!("X"));
    }
    Some(json!({"LITERAL":quantity(p.as_str())?}))
}

/// Accumulate target slots in instruction order. Reuse the same reference
/// constructor for player selectors, object selectors and event subjects.
#[derive(Default)]
pub(super) struct Targets(pub(super) Vec<Value>);

impl Targets {
    pub(super) fn instruction(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let rule = pair.as_rule();
        if rule == Rule::prevent_turn {
            return super::replacement::shield(pair, self);
        }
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
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":super::modal::duration(parts.next()?)?,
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

/// The condition under which `[action]` in "You may [action]. If you do, ..." can be chosen
/// (CR 118.3, 118.12, 608.2d): `Some(None)` when it always can. It is tested before the
/// question, because the "if you do" clause checks the choice and not the resulting events.
/// None leaves the line as residue: no condition states whether every member of a group can
/// be acted on.
fn possible(action: &Value) -> Option<Option<Value>> {
    let Some(objects) = action.get("objects") else {
        return Some(None);
    };
    let reference = objects.get("ref")?;
    if action["op"] != "REMOVE_COUNTERS" {
        return Some(None);
    }
    Some(Some(json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"ATTR":{"ref":reference,"attr":{"COUNTERS":action["kind"]}}},
        "rhs":action["count"]})))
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
    let mut fields = line.into_inner();
    let first = fields.next()?;
    let body = match first.as_rule() {
        Rule::choose_word => {
            // The general choice instruction has no wire opcode yet. Preserve
            // its typed choice and key, gated on an explicit native binding.
            let mut choice = super::replacement::choice(first.as_str())?;
            choice.as_object_mut()?.remove("op");
            envelope["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.choice.store",
                "version":1,"params":choice}]);
            return serde_json::from_value(envelope).ok();
        }
        Rule::optional_pair => {
            let actions = first
                .into_inner()
                .map(|p| targets.instruction(vocab, p))
                .collect::<Option<Vec<_>>>()?;
            if !targets.0.is_empty() {
                return None;
            }
            let possible = possible(actions.first()?)?;
            let mut effect = json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":actions});
            if let Some(cond) = possible {
                effect = json!({"op":"IF","cond":cond,"then":[effect]});
            }
            envelope["effect"] = json!([effect]);
            return serde_json::from_value(envelope).ok();
        }
        Rule::replacement => {
            super::replacement::apply(first, &mut envelope, vocab)?;
            return serde_json::from_value(envelope).ok();
        }
        Rule::static_ability => {
            super::statics::apply(first, id, &mut envelope)?;
            return serde_json::from_value(envelope).ok();
        }
        Rule::activated => super::activated::activation(first, &mut envelope)?,
        Rule::trigger => {
            super::trigger::apply(first, &mut envelope)?;
            fields.next()?
        }
        _ => first,
    };
    if body.as_rule() == Rule::add_mana {
        return serde_json::from_value(envelope).ok();
    }
    for pair in body.into_inner() {
        match pair.as_rule() {
            Rule::delayed => {
                let mut nested = Targets::default();
                let body = nested.instruction(vocab, pair.into_inner().next()?)?;
                // Targets chosen at trigger time cannot be hoisted onto this spell.
                if !nested.0.is_empty() {
                    return None;
                }
                effect.push(json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                    "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
                    "effect":[body]}));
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
