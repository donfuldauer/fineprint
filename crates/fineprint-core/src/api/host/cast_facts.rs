// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `ZONE_RULE` `REMEMBER_AT_CAST`: a number that a spell fixes as it is cast and reads later with
//! `{"MEMORY":"cast.fact.<name>"}` (REQ-DSL-010, REQ-DSL-014). A copy of the spell and the
//! permanent that the spell becomes keep it.

use super::environment::context;
use super::*;
use crate::memory::{CAST_FACT, ChoiceValue};
use fineprint_dsl::ability::{
    AbilityAST, RuleKind, RuleModification, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};

const REMEMBER_AT_CAST: &str = "REMEMBER_AT_CAST";

/// The action of a `ZONE_RULE` by which something is chosen for a spell as it is cast. A creature
/// type is kept as `chosenType`. An opponent that the caster picks is kept as `chosenPlayer`, and
/// the number of the option that this player takes under `key`.
const CHOOSE_AT_CAST: &str = "CHOOSE_AT_CAST";

/// A choice of a `CHOOSE_AT_CAST` rule.
enum CastChoice<'a> {
    CreatureType,
    /// An opponent chooses the modes of the spell, as it is announced.
    OpponentModes,
    OpponentOption {
        key: &'a str,
        options: i64,
    },
}

fn is_choice(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && (rule.params.get("action")).is_some_and(|v| v == CHOOSE_AT_CAST)
}

/// What a sound `CHOOSE_AT_CAST` rule asks for.
fn cast_choice(rule: &RuleModification) -> Option<CastChoice<'_>> {
    let params = &rule.params;
    if !is_choice(rule) || rule.cost.is_some() {
        return None;
    }
    let kind = params.get("choose")?;
    if kind == "CREATURE_TYPE" {
        return (params.len() == 2).then_some(CastChoice::CreatureType);
    }
    if kind == "OPPONENT_MODES" {
        return (params.len() == 2).then_some(CastChoice::OpponentModes);
    }
    let key = params.get("key")?.as_str()?;
    let options = params.get("options")?.as_i64()?;
    let sound = kind == "OPPONENT_OPTION"
        && params.len() == 4
        && fact_name(key).is_some()
        && (2..=10).contains(&options);
    sound.then_some(CastChoice::OpponentOption { key, options })
}

fn is_fact(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == REMEMBER_AT_CAST)
}

/// The action of a `ZONE_RULE` by which the other effects of the same static ability go on until end
/// of turn after the permanent has left the battlefield (CR 611.3b is the rule without it).
const OUTLASTS_SOURCE: &str = "OUTLASTS_SOURCE";

fn outlasts(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && (rule.params.get("action")).is_some_and(|v| v == OUTLASTS_SOURCE)
}

/// What goes on of `a` once its source has left.
fn outlasting(a: &StaticAbilityAST) -> Option<StaticAbilityAST> {
    let mut rest = a.clone();
    rest.effects
        .retain(|e| !matches!(e, StaticEffect::Rule(rule) if outlasts(rule)));
    // CR 114.4. An emblem carries it.
    rest.base.functions_in = Some(vec![Zone::Command]);
    (rest.effects.len() < a.effects.len() && !rest.effects.is_empty()).then_some(rest)
}

/// Whether nothing in `v` names the source of the ability, which is gone when it goes on.
fn sourceless(v: &serde_json::Value) -> bool {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            map.get("ref")
                .is_none_or(|r| r == "AFFECTED" || r == "CONTROLLER")
                && map.values().all(sourceless)
        }
        Value::Array(items) => items.iter().all(sourceless),
        _ => true,
    }
}

/// The key and the value of a sound rule.
fn fact(rule: &RuleModification) -> Option<(&str, ValueExpressionAST)> {
    let known = |k: &String| matches!(k.as_str(), "action" | "key" | "value");
    if !is_fact(rule) || !rule.params.keys().all(known) {
        return None;
    }
    let key = rule.params.get("key")?.as_str()?;
    fact_name(key)?;
    let value = serde_json::from_value(rule.params.get("value")?.clone()).ok()?;
    Some((key, value))
}

/// The name in a sound key of a fact.
fn fact_name(key: &str) -> Option<&str> {
    let name = key.strip_prefix(CAST_FACT)?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())).then_some(name)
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
    let choosable = |rule: &RuleModification| {
        a.base.functions_in.as_deref() == Some(&[Zone::Stack])
            && a.base.condition.is_none()
            && cast_choice(rule).is_some()
    };
    if (a.effects.iter())
        .any(|e| matches!(e, StaticEffect::Rule(rule) if is_choice(rule) && !choosable(rule)))
    {
        return Some(
            "ZONE_RULE CHOOSE_AT_CAST: it needs functionsIn STACK, no condition, and choose \
             CREATURE_TYPE, OPPONENT_MODES, or OPPONENT_OPTION with a key cast.fact.<name> and 2 to 10 options"
                .into(),
        );
    }
    let marks = |e: &StaticEffect| matches!(e, StaticEffect::Rule(rule) if outlasts(rule));
    if a.effects.iter().any(marks) {
        let bare = |e: &StaticEffect| {
            !marks(e)
                || matches!(e, StaticEffect::Rule(rule)
                    if rule.params.len() == 1 && rule.cost.is_none())
        };
        let sound = a.base.functions_in.is_none()
            && a.base.condition.is_none()
            && a.effects.iter().all(bare)
            && outlasting(a).is_some_and(|rest| {
                rest.effects
                    .iter()
                    .all(|e| matches!(e, StaticEffect::Char(_)))
                    && serde_json::to_value(&rest.effects).is_ok_and(|v| sourceless(&v))
            });
        if !sound {
            return Some(
                "ZONE_RULE OUTLASTS_SOURCE: it stands alone beside CHAR effects that don't name \
                 the source, without functionsIn and condition"
                    .into(),
            );
        }
    }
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
    /// CR 611.2a. Static abilities that go on until end of turn after their source has left the
    /// battlefield. An object in the command zone carries them until the cleanup step, so that they
    /// still apply to whatever they describe.
    pub(super) fn keep_outlasting(
        &mut self,
        before: &World,
        events: &[crate::triggers::TriggerEvent],
    ) -> Result<(), Interrupt> {
        if !self.asks_for(&[OUTLASTS_SOURCE]) {
            return Ok(());
        }
        // One object can be in several events of the same change.
        let gone: std::collections::BTreeSet<ObjectId> = (events.iter())
            .filter_map(|event| event.subject_pre)
            .filter(|&id| before.permanents.get(id).is_some())
            .filter(|&id| self.permanents.get(id).is_none())
            .collect();
        for id in gone {
            let view = crate::interp::InterpEnv::object(before, id);
            let Some((view, player)) = view.and_then(|v| v.controller.map(|p| (v, p))) else {
                continue;
            };
            let kept: Vec<AbilityAST> = (view.characteristics.abilities.iter())
                .filter_map(|a| match a {
                    AbilityAST::Static(a) => outlasting(a).map(AbilityAST::Static),
                    _ => None,
                })
                .collect();
            if kept.is_empty() || self.has_lost(player) {
                continue;
            }
            for id in self.give_emblems(&[player], &kept)? {
                let memory = self.memories.get_mut_or_default(id);
                memory.set_choice(super::tokens::BRIEF_EMBLEM, ChoiceValue::Number(1));
            }
        }
        Ok(())
    }

    /// CR 601.2b, 601.2h. Asks for what `CHOOSE_AT_CAST` rules of the spell `id` have chosen as `p`
    /// casts it.
    pub(super) fn make_cast_choices(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        if self.zones.object(id).is_none_or(|o| o.face_down) {
            return Ok(());
        }
        let rules: Vec<RuleModification> = (self.face(id).into_iter())
            .flat_map(|face| &face.abilities)
            .filter_map(|a| match a {
                fineprint_dsl::ability::AbilityAST::Static(a) => Some(&a.effects),
                _ => None,
            })
            .flatten()
            .filter_map(|e| match e {
                StaticEffect::Rule(rule) if is_choice(rule) => Some(rule.clone()),
                _ => None,
            })
            .collect();
        for rule in &rules {
            match cast_choice(rule) {
                Some(CastChoice::CreatureType) => {
                    let words = self.vocabulary.subtypes_of("Creature");
                    let mut types: Vec<String> = words.map(str::to_owned).collect();
                    types.sort_unstable();
                    types.dedup();
                    let name = super::replacement::text(choices, p, id, "CREATURE_TYPE", types)?;
                    (self.memories.get_mut_or_default(id))
                        .set_choice("chosenType", ChoiceValue::CreatureType(name));
                }
                Some(CastChoice::OpponentOption { key, options }) => {
                    let Some(chooser) = self.pick_opponent(choices, p, id)? else {
                        continue;
                    };
                    let words: Vec<String> = (1..=options).map(|n| n.to_string()).collect();
                    let taken = super::replacement::text(
                        choices,
                        chooser,
                        id,
                        "ANCHOR_WORD",
                        words.clone(),
                    )?;
                    let at = words.iter().position(|w| *w == taken);
                    let n = at.and_then(|at| i64::try_from(at + 1).ok()).unwrap_or(1);
                    let memory = self.memories.get_mut_or_default(id);
                    memory.set_choice("chosenPlayer", ChoiceValue::Player(chooser));
                    memory.set_choice(key, ChoiceValue::Number(n));
                }
                Some(CastChoice::OpponentModes) | None => {}
            }
        }
        Ok(())
    }

    /// CR 601.2b, 700.2e. Who chooses the modes of the spell `id`. An opponent that does is picked
    /// by the caster and kept as `chosenPlayer`.
    pub(super) fn pick_mode_chooser(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        req: &crate::casting::CastRequest,
        id: ObjectId,
    ) -> Result<PlayerId, Interrupt> {
        let own = |a: &fineprint_dsl::ability::AbilityAST| {
            matches!(a, fineprint_dsl::ability::AbilityAST::Static(a)
                if a.effects.iter().any(|e| matches!(e, StaticEffect::Rule(rule)
                    if matches!(cast_choice(rule), Some(CastChoice::OpponentModes)))))
        };
        if !matches!(req.kind, crate::casting::CastKind::Spell { .. })
            || self.zones.object(id).is_none_or(|o| o.face_down)
            || !(self.face(id)).is_some_and(|face| face.abilities.iter().any(own))
        {
            return Ok(req.caster);
        }
        let Some(chooser) = self.pick_opponent(choices, req.caster, id)? else {
            return Ok(req.caster);
        };
        // The targets are looked up as those of the card that is being cast (CR 601.2c).
        for id in [id, req.object] {
            let memory = self.memories.get_mut_or_default(id);
            memory.set_choice("chosenPlayer", ChoiceValue::Player(chooser));
        }
        Ok(chooser)
    }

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
