// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Responses on the stack. Spell characteristics and stack instance kinds
//! are separate constraints (CR 112, 113.9, 115.5, 405.4).
use super::{
    activated, amounts, selection,
    semantic::{Rule, Targets},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::{Pair, Pairs};
use serde_json::{Value, json};

impl Targets {
    fn stack_reference(&mut self, subject: Pair<'_, Rule>, copying: bool) -> Option<Value> {
        if subject.as_rule() != Rule::stack_ability {
            let reference = self.reference(subject.as_str())?;
            // Existing hand-authored retarget instructions without a
            // predicate address all stack instances. Printed "spell"
            // narrows even a completely unqualified target.
            if copying && subject.as_str() == "target spell" {
                let slot = self.slots.last_mut()?;
                slot["selector"] = json!({"zones":["STACK"]});
                slot["stackKind"] = json!("SPELL");
            }
            return Some(reference);
        }
        let mut words = subject.into_inner();
        let kind = match words.next()?.as_str() {
            "activated ability" => "ACTIVATED",
            "triggered ability" => "TRIGGERED",
            "activated or triggered ability" => "ABILITY",
            "spell or ability" | "spell, activated ability, or triggered ability" => {
                "SPELL_OR_ABILITY"
            }
            _ => return None,
        };
        let mut selector = if let Some(controller) = words.next() {
            selection::controlled(match controller.as_str() {
                " you control" => "CONTROLLER",
                " an opponent controls" | " your opponents control" | " opponents control" => {
                    "EACH_OPPONENT"
                }
                " defending player controls" => "DEFENDING_PLAYER",
                _ => return None,
            })
        } else {
            json!({})
        };
        selector["zones"] = json!(["STACK"]);
        let slot = self.slots.len();
        self.slots
            .push(json!({"slot":slot,"min":1,"max":1,"selector":selector,"stackKind":kind}));
        Some(json!({"ref":"TARGET","slot":slot}))
    }

    // CR 115.9a-c. The number of target occurrences, the existence of
    // a matching target and a single distinct target are different tests.
    fn stack_filter(&mut self, part: Pair<'_, Rule>) -> Option<()> {
        let slot = self.slots.last_mut()?;
        let text = part.as_str();
        if let Some(noun) = text
            .strip_prefix(" from a ")
            .or_else(|| text.strip_prefix(" from an "))
        {
            if !matches!(
                slot["stackKind"].as_str(),
                Some("ACTIVATED" | "TRIGGERED" | "ABILITY")
            ) {
                return None;
            }
            let kind = noun.strip_suffix(" source")?;
            let filter = selection::typed_card(kind)?;
            slot["stackTargets"] = json!({"source":filter});
            return Some(());
        }
        if text.starts_with(" with ") {
            let n = if text == " with a single target" {
                1
            } else {
                super::semantic::quantity(part.into_inner().next()?.as_str())?
            };
            slot["stackTargets"] = json!({"count":n});
            return Some(());
        }
        let text = text.strip_prefix(" that targets ")?;
        let (key, text) = text
            .strip_prefix("only ")
            .map_or(("matches", text), |rest| ("only", rest));
        let own = json!({"pred":"SAME_AS","ref":"CONTROLLER"});
        let filter = match text {
            "you" => own,
            "~" => json!({"pred":"SAME_AS","ref":"SELF"}),
            "a player" => json!({"pred":"IS_PLAYER"}),
            "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
            _ => {
                let subject = part.into_inner().next()?.as_str();
                let term = subject
                    .strip_prefix("a ")
                    .or_else(|| subject.strip_prefix("an "))?;
                let mut test =
                    selection::live_filter(term.strip_prefix("single ").unwrap_or(term), false)?;
                test.as_object_mut()?.remove("zones");
                let permanent = json!({"op":"AND","conditions":[{"pred":"IS_PERMANENT"},test]});
                if text.starts_with("you or ") {
                    json!({"op":"OR","conditions":[own,permanent]})
                } else {
                    permanent
                }
            }
        };
        slot["stackTargets"] = json!({key:filter});
        Some(())
    }

    pub(super) fn stack_action(
        &mut self,
        vocab: &RulesVocabulary,
        rule: Rule,
        source: &str,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let target = parts.next()?;
        let event = target.as_rule() == Rule::stack_counter_event;
        let ability = target.as_rule() == Rule::stack_ability || event && target.as_str() != "it";
        if ability && source.contains(" unless that spell's controller pays ") {
            return None;
        }
        if source.contains(" unless that ability's controller pays ")
            && (!ability || target.as_str().contains("spell"))
        {
            return None;
        }
        let singular = event
            || target.as_str().starts_with("target ")
            || matches!(target.as_str(), "that spell" | "it");
        let objects = if event || target.as_rule() == Rule::copy_pronoun {
            // The event binder verifies the spell or stack activation.
            // Do not substitute a target from a preceding effect.
            if !self.event || self.recent_object.is_some() || self.declared_object.is_some() {
                return None;
            }
            self.reference("that spell")?
        } else {
            self.stack_reference(target, rule == Rule::stack_action)?
        };
        if let Some(filter) = parts.next_if(|p| p.as_rule() == Rule::stack_filter) {
            if !singular || objects["ref"] != "TARGET" {
                return None;
            }
            self.stack_filter(filter)?;
        }
        if rule == Rule::stack_action {
            if source.starts_with("change the target of ") {
                if self.slots.last()?["stackTargets"]["count"] != 1 {
                    return None;
                }
                return Some(json!({"op":"CHANGE_TARGETS","objects":objects,
                    "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
                        "min":{"LITERAL":1},"max":{"LITERAL":1}}}));
            }
            if source.starts_with("copy ") {
                let mut action = json!({"op":"COPY_SPELL_OR_ABILITY","objects":objects});
                let times = parts.next_if(|p| p.as_rule() == Rule::copy_count);
                let guard = parts.next_if(|p| p.as_rule() == Rule::copy_condition);
                if let Some(allowed) = parts.next() {
                    if !singular
                        || allowed.as_rule() != Rule::new_targets
                        || allowed.as_str().ends_with("copies") != times.is_some()
                    {
                        return None;
                    }
                    action["newTargets"] = json!(true);
                }
                if let Some(count) = times {
                    if !singular {
                        return None;
                    }
                    let n = if count.as_str() == " twice" {
                        json!({"LITERAL":2})
                    } else {
                        let value = count.into_inner().next()?;
                        if value.as_rule() == Rule::multiplier {
                            self.recipient_scale(json!({"LITERAL":1}), Some(value), None)?
                        } else {
                            super::semantic::literal(value)?
                        }
                    };
                    action = json!({"op":"REPEAT","times":n,"body":[action]});
                }
                if let Some(qualified) = guard {
                    let before = self.slots.len();
                    let cond = super::trigger::resolution_condition(
                        qualified.into_inner().next()?,
                        false,
                        |name| self.reference(name),
                    )?;
                    if self.slots.len() != before {
                        return None;
                    }
                    action = json!({"op":"IF","cond":cond,"then":[action]});
                }
                return Some(action);
            }
            // CR 115.7d. New targets may include unchanged legal targets.
            return Some(json!({"op":"CHANGE_TARGETS","objects":objects,
                "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"upTo":true,"max":{"LITERAL":u32::MAX}}}));
        }
        let mut op = json!({"op":"COUNTER_SPELL","objects":objects});
        if ability {
            op["abilities"] = json!(true);
        }
        let mut prior = None;
        let mut event_payer = false;
        if let Some(tax) = parts.next_if(|p| p.as_rule() == Rule::counter_tax) {
            if !singular {
                return None;
            }
            event_payer = tax.as_str().starts_with(" unless that player pays ");
            if event_payer && (!self.event || objects["var"] != "$triggerSubject") {
                return None;
            }
            prior = counter_price(&mut op, tax)?;
        }
        let follow = parts.next_if(|p| p.as_rule() == Rule::counter_paid);
        if let Some(suffix) = parts.next() {
            if ability || !singular || suffix.as_rule() != Rule::counter_redirect {
                return None;
            }
            op["destination"] = json!(match suffix.into_inner().next()?.as_str() {
                "exile it" => "EXILE",
                "put it into its owner's hand" => "HAND",
                "put it on top of its owner's library" => "LIBRARY_TOP",
                "put it on the bottom of its owner's library" => "LIBRARY_BOTTOM",
                _ => return None,
            });
        }
        if event_payer || follow.is_some() || prior.is_some() {
            // CR 118.12a. A payment branch is decided by the choice,
            // not by checking the spell's zone after the counter attempt.
            // Restrict CONTROLLER_OF here to a live spell object. Stack
            // abilities have a controller but no zone card.
            if ability || !singular || objects["ref"] != "TARGET" && !event_payer {
                return None;
            }
            let payer = if event_payer {
                json!({"ref":"THAT_PLAYER"})
            } else {
                json!({"ref":"CONTROLLER_OF","of":objects})
            };
            let cost = op.as_object_mut()?.remove("unless")?;
            let mut choice = json!({"op":"UNLESS","payer":payer,"cost":cost,"body":[op]});
            if let Some(follow) = follow {
                if prior.is_some() {
                    return None;
                }
                choice["ifPaid"] = json!(self.sequence(vocab, follow.into_inner().next()?)?);
            }
            if let Some(first) = prior {
                choice = json!({"op":"UNLESS","payer":payer,"cost":[first],"body":[choice]});
            }
            return Some(choice);
        }
        Some(op)
    }
}

fn generic(mana: &Pair<'_, Rule>) -> Option<u32> {
    mana.as_str()
        .strip_prefix('{')?
        .strip_suffix('}')?
        .parse()
        .ok()
}

fn life_cost(life: Pair<'_, Rule>) -> Option<Value> {
    let n = super::semantic::literal(life.into_inner().next()?)?;
    Some(json!({"cost":"PAY_LIFE","amount":n}))
}

// CR 118.12a, 608.2d. Preserve a combined fee in a single payment.
// A second exclusive fee instead becomes a fallback after declining
// the first. Computed generic amounts read the resolving spell context.
fn counter_price(op: &mut Value, tax: Pair<'_, Rule>) -> Option<Option<Value>> {
    let mut terms = tax.into_inner();
    let fee = terms.next()?;
    match fee.as_rule() {
        Rule::counter_zone => {
            let discard = fee.as_str().starts_with("discards ");
            let zone = if discard { "HAND" } else { "GRAVEYARD" };
            let group = json!({"zones":[zone],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            let mut item = json!({"cost":"DISCARD","selector":group,"count":{"COUNT":group}});
            if !discard {
                item["cost"] = json!("EXILE_FROM_ZONE");
                item["zone"] = json!(zone);
            }
            op["unless"] = json!([item]);
        }
        Rule::counter_twice => {
            op["genericUnless"] = json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},"rhs":"X"}})
        }
        Rule::extra_life => op["unless"] = json!([life_cost(fee)?]),
        Rule::mana => match terms.next() {
            None if fee.as_str() == "{x}" => op["genericUnless"] = json!("X"),
            None => op["unless"] = json!([activated::cost(fee)?]),
            Some(term) => match term.as_rule() {
                Rule::counter_second => {
                    op["unless"] = json!([activated::cost(term.into_inner().next()?)?]);
                    return Some(Some(activated::cost(fee)?));
                }
                Rule::extra_life => op["unless"] = json!([activated::cost(fee)?, life_cost(term)?]),
                Rule::counter_value if fee.as_str() == "{x}" && op["abilities"] != true => {
                    let mut object = op["objects"].clone();
                    object["attr"] = json!("MANA_VALUE");
                    op["genericUnless"] = json!({"ATTR":object});
                }
                Rule::multiplier => {
                    op["genericUnless"] =
                        amounts::per(json!({"LITERAL":generic(&fee)?}), Some(term))?
                }
                Rule::counter_additive => {
                    let mut extra = term.into_inner();
                    let n = generic(&extra.next()?)?;
                    let rhs = amounts::per(json!({"LITERAL":n}), Some(extra.next()?))?;
                    op["genericUnless"] =
                        json!({"MATH":{"op":"ADD","lhs":{"LITERAL":generic(&fee)?},"rhs":rhs}});
                }
                _ => return None,
            },
        },
        _ => return None,
    }
    Some(None)
}
