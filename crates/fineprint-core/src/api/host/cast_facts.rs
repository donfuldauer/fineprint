// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `ZONE_RULE` `REMEMBER_AT_CAST`: a number that a spell fixes as it is cast and reads later with
//! `{"MEMORY":"cast.fact.<name>"}` (REQ-DSL-010, REQ-DSL-014). A copy of the spell and the
//! permanent that the spell becomes keep it.

use super::environment::context;
use super::*;
use crate::memory::{CAST_FACT, ChoiceValue};
use fineprint_dsl::ability::{RuleKind, RuleModification, StaticAbilityAST, StaticEffect};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};

const REMEMBER_AT_CAST: &str = "REMEMBER_AT_CAST";

fn is_fact(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == REMEMBER_AT_CAST)
}

/// The key and the value of a sound rule.
fn fact(rule: &RuleModification) -> Option<(&str, ValueExpressionAST)> {
    let known = |k: &String| matches!(k.as_str(), "action" | "key" | "value");
    if !is_fact(rule) || !rule.params.keys().all(known) {
        return None;
    }
    let key = rule.params.get("key")?.as_str()?;
    let name = key.strip_prefix(CAST_FACT)?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let value = serde_json::from_value(rule.params.get("value")?.clone()).ok()?;
    Some((key, value))
}

/// Whether `v` names a target, or looks at cards that not every player can see. The number is
/// public, as every number that a spell remembers.
fn private_or_targeted(v: &serde_json::Value) -> bool {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            let hidden = |zones: &Value| {
                zones
                    .as_array()
                    .is_some_and(|z| z.iter().any(|z| z == "HAND" || z == "LIBRARY"))
            };
            map.get("ref").is_some_and(|r| r == "TARGET")
                || map.get("zones").is_some_and(hidden)
                || map.values().any(private_or_targeted)
        }
        Value::Array(items) => items.iter().any(private_or_targeted),
        _ => false,
    }
}

/// REQ-ING-008. What keeps a `REMEMBER_AT_CAST` rule of `a` from being carried out.
pub(super) fn cast_fact_fault(a: &StaticAbilityAST) -> Option<String> {
    let sound = |rule: &RuleModification| {
        a.base.functions_in.as_deref() == Some(&[Zone::Stack])
            && a.base.condition.is_none()
            && fact(rule).is_some()
            && !rule.params.get("value").is_some_and(private_or_targeted)
    };
    a.effects
        .iter()
        .any(|e| matches!(e, StaticEffect::Rule(rule) if is_fact(rule) && !sound(rule)))
        .then(|| {
            "ZONE_RULE REMEMBER_AT_CAST: it needs functionsIn STACK, no condition, a key \
             cast.fact.<name> and a value without targets, hands and libraries"
                .into()
        })
}

impl World {
    /// Fixes the facts that the spell `id` remembers, once its costs are paid.
    pub(super) fn record_cast_facts(&mut self, p: PlayerId, id: ObjectId) {
        if self.zones.object(id).is_none_or(|o| o.face_down) {
            return;
        }
        let facts: Vec<(String, ValueExpressionAST)> = self
            .face(id)
            .into_iter()
            .flat_map(|face| &face.abilities)
            .filter_map(|a| match a {
                fineprint_dsl::ability::AbilityAST::Static(a) => Some(&a.effects),
                _ => None,
            })
            .flatten()
            .filter_map(|e| match e {
                StaticEffect::Rule(rule) => fact(rule).map(|(k, v)| (k.to_owned(), v)),
                _ => None,
            })
            .collect();
        if facts.is_empty() {
            return;
        }
        let mut ctx = context(p, id);
        if let Some(memory) = self.memories.get(id) {
            ctx.x = memory.spell_history().and_then(|h| h.x_value);
            for (key, choice) in memory.choices() {
                if key.starts_with("cost.object.")
                    && let ChoiceValue::Number(n) = choice
                {
                    ctx.chosen
                        .insert(key.to_owned(), crate::interp::ChosenValue::Number(*n));
                }
            }
        }
        // CR 702.51c. The creatures that were tapped for its convoke.
        ctx.chosen.insert(
            super::payments::CONVOKED.to_owned(),
            crate::interp::ChosenValue::Number(self.convoker_count(id)),
        );
        for (key, value) in facts {
            let n = crate::interp::eval_value(self, &ctx, &value).unwrap_or_default();
            self.memories
                .get_mut_or_default(id)
                .set_choice(&key, ChoiceValue::Number(n));
        }
    }
}
