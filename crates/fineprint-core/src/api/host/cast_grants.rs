// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `ZONE_RULE` `GRANT_CAST_TRIGGER` for the keywords with an optional additional cost: casualty,
//! conspire and replicate that a rule gives to spells (REQ-DSL-014, REQ-CAST-001; CR 702.56,
//! 702.78, 702.153). The cost is one of the spell while it is announced, and the triggered ability
//! is found when the spell has been cast, if the rule still applies.

use super::*;
use crate::casting::{CastKind, CastRequest};
use crate::layers::{RuleEntry, RuleSet};
use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, KeywordInstanceAST, RuleKind, RuleModification, TriggeredAbilityAST,
};
use fineprint_dsl::expr::{Cmp, ObjectSelectorAST, PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

const GRANT: &str = "GRANT_CAST_TRIGGER";
/// The keyword's parameters, as a KEYWORD ability has them.
const PARAMS: &str = "params";
/// In [`PARAMS`]: "the replicate cost is equal to its mana cost".
const COST_IS_MANA_COST: &str = "costIsManaCost";

/// The keywords that only trigger when the spell is cast.
pub(super) fn free_keyword(keyword: &str) -> bool {
    matches!(keyword, "STORM" | "CASCADE" | "GRAVESTORM" | "DEMONSTRATE")
}

/// The keyword that triggers when the permanent enters that the spell becomes (CR 702.175a).
const OFFSPRING: &str = "OFFSPRING";

fn cost_keyword(keyword: &str) -> bool {
    matches!(keyword, "CASUALTY" | "CONSPIRE" | "REPLICATE" | OFFSPRING)
}

/// The keyword that `rule` gives, as an ability `id` of a spell with the mana cost `mana`.
fn instance(
    rule: &RuleModification,
    id: String,
    mana: Option<&ManaCostDSL>,
) -> Option<KeywordInstanceAST> {
    let keyword = rule.params.get("keyword")?.as_str()?;
    let mut params: BTreeMap<String, Value> = match rule.params.get(PARAMS) {
        Some(given) => serde_json::from_value(given.clone()).ok()?,
        None => BTreeMap::new(),
    };
    if let Some(flag) = params.remove(COST_IS_MANA_COST) {
        if flag != true || keyword != "REPLICATE" || params.contains_key("cost") {
            return None;
        }
        // CR 118.6. A spell without a mana cost has no cost to pay here.
        params.insert(
            "cost".into(),
            json!({"cost":"PAY_MANA","mana":mana?.to_string()}),
        );
    }
    let mut k = KeywordInstanceAST::new(AbilityBase::new(id), keyword);
    k.params = (!params.is_empty()).then_some(params);
    Some(k)
}

/// The cost and the triggered ability of `k`, which only a payment of that very cost lets trigger.
fn halves(k: &KeywordInstanceAST) -> Option<(Vec<RuleModification>, Vec<TriggeredAbilityAST>)> {
    let e = crate::keywords::ALL_KEYWORDS.expand(k).ok()?;
    let mut rules: Vec<_> = e.rules().into_iter().cloned().collect();
    let mut triggers: Vec<_> = e.triggered().into_iter().cloned().collect();
    if k.keyword == "CASUALTY" || k.keyword == OFFSPRING {
        // CR 702.153b, 702.175b. The printed keyword counts the payments of all its instances together.
        let key = payment_key(k);
        for rule in &mut rules {
            rule.params
                .insert("costInstance".into(), key.clone().into());
        }
        for t in &mut triggers {
            t.intervening_if = Some(PredicateAST::Compare {
                cmp: Cmp::Ge,
                lhs: Box::new(ValueExpressionAST::Memory(format!("costPaid.{key}"))),
                rhs: Box::new(ValueExpressionAST::Literal(1)),
            });
        }
    }
    Some((rules, triggers))
}

/// The name under which the history of the spell has the payments for `k`.
fn payment_key(k: &KeywordInstanceAST) -> String {
    format!(
        "{}@{}.k0",
        k.keyword.to_ascii_lowercase(),
        k.base.ability_id
    )
}

/// The rules that give `player`'s spells one of these keywords, each with the id of the ability.
/// The id stays the same while the cost is announced and paid, whatever else comes or goes.
fn cost_grants(rules: &RuleSet, player: PlayerId) -> Vec<(&RuleEntry, String)> {
    let mut seen = BTreeMap::new();
    rules
        .applying(RuleKind::ZoneRule, player)
        .filter(|e| {
            e.action() == Some(GRANT)
                && e.modification
                    .params
                    .get("keyword")
                    .and_then(Value::as_str)
                    .is_some_and(cost_keyword)
        })
        .map(|e| {
            let n = seen.entry(e.timestamp).or_insert(0u32);
            let id = format!("cast.grant.{}.{n}", e.timestamp.get());
            *n += 1;
            (e, id)
        })
        .collect()
}

impl World {
    /// CR 601.2i, 611.2. The resolved rules that give the next spell of `player` something by
    /// `action`, if the spell `id` is that spell.
    pub(super) fn next_cast_grants(
        &self,
        rules: &RuleSet,
        (kind, action): (RuleKind, &str),
        player: PlayerId,
        id: ObjectId,
    ) -> Vec<fineprint_base::ids::EffectId> {
        let Some(view) = crate::interp::InterpEnv::object(self, id) else {
            return vec![];
        };
        rules
            .applying(kind, player)
            .filter(|e| {
                e.action() == Some(action)
                    && e.modification
                        .params
                        .get("nextCast")
                        .is_some_and(|v| *v == true)
                    && self.matches_spell_view(e, player, view.clone())
            })
            .filter_map(|e| {
                let origin = e.modification.params.get("resolvedPriceId")?.as_u64()?;
                Some(fineprint_base::ids::EffectId::new(origin))
            })
            .collect()
    }

    /// CR 601.2i. The keywords given to the next spell have triggered for the spell `id`, so the
    /// rules that gave them end.
    pub(super) fn end_next_cast_triggers(
        &mut self,
        player: PlayerId,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let given = (RuleKind::ZoneRule, GRANT);
        let ended = self.next_cast_grants(&self.live_rules()?, given, player, id);
        if !ended.is_empty() {
            self.expire_flow_with(None, ended)?;
            self.play.rules = self.live_rules()?;
        }
        Ok(())
    }

    /// CR 601.2b. The optional additional costs of the keywords that rules give to the spell of
    /// `req`, and the splice costs of the cards in hand.
    pub(super) fn granted_cast_costs(&self, req: &CastRequest) -> Vec<RuleModification> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return vec![];
        };
        let mut spliced = self.splice_costs(req);
        let grants = cost_grants(&self.play.rules, req.caster);
        // CR 708.4. A face-down spell is described as it is on the stack, like any other.
        if grants.is_empty() || super::resolve::face_down_cast(req).is_some() {
            return spliced;
        }
        let Some(view) = self.proposed_view(req.caster, req.object, *face_index, cast_mode) else {
            return spliced;
        };
        let mana = view.characteristics.mana_cost.as_ref();
        let mut out: Vec<_> = grants
            .into_iter()
            .filter(|(entry, _)| self.matches_spell_view(entry, req.caster, view.clone()))
            .filter_map(|(entry, id)| halves(&instance(&entry.modification, id, mana)?))
            .flat_map(|(rules, _)| rules)
            .collect();
        out.append(&mut spliced);
        out
    }

    /// CR 702.175a, 400.7a. The spell `id` of `player` gets the triggered ability of each offspring
    /// keyword that a rule gave it and whose cost was paid. The permanent that it becomes keeps it.
    pub(super) fn give_paid_keywords(&mut self, player: PlayerId, id: ObjectId) {
        let nothing = ManaCostDSL::parse("{0}").ok();
        let Some(history) = self.memories.get(id).and_then(|m| m.spell_history()) else {
            return;
        };
        let given: Vec<_> = cost_grants(&self.play.rules, player)
            .into_iter()
            .filter_map(|(entry, name)| {
                let source = entry.source.unwrap_or(id);
                let k = instance(&entry.modification, name, nothing.as_ref())?;
                let paid = k.keyword == OFFSPRING
                    && crate::keywords::paid_times(history, &payment_key(&k)) > 0;
                paid.then(|| Some((source, halves(&k)?.1))).flatten()
            })
            .collect();
        for (source, triggers) in given {
            for t in triggers {
                let ability = AbilityAST::Triggered(t);
                if let Err(e) = self.give_spell_ability(player, source, id, ability) {
                    self.play.error = Some(e);
                }
            }
        }
    }

    /// CR 601.2i, 603.4. The triggered abilities of those keywords whose cost was paid for the
    /// spell `id`. The payment tells that the rule applied to the spell when it was announced.
    pub(super) fn granted_cost_triggers(
        &self,
        rules: &RuleSet,
        id: ObjectId,
        controller: PlayerId,
    ) -> Vec<AbilityAST> {
        let Some(history) = self.memories.get(id).and_then(|m| m.spell_history()) else {
            return vec![];
        };
        let nothing = ManaCostDSL::parse("{0}").ok();
        cost_grants(rules, controller)
            .into_iter()
            .filter_map(|(entry, name)| instance(&entry.modification, name, nothing.as_ref()))
            .filter(|k| k.keyword != OFFSPRING)
            .filter(|k| crate::keywords::paid_times(history, &payment_key(k)) > 0)
            .filter_map(|k| halves(&k))
            .flat_map(|(_, triggers)| triggers)
            .map(AbilityAST::Triggered)
            .collect()
    }
}

/// REQ-ING-008. What keeps `nextCast` from being carried out: only a resolved rule that gives a
/// keyword to spells ends with the next one. Prices and the ban on countering have their own checks.
pub(super) fn next_cast_fault(rule: &RuleModification, resolved: bool) -> Option<String> {
    let next = rule.params.get("nextCast")?;
    let action = rule.params.get("action").and_then(Value::as_str);
    let grant = rule.kind == RuleKind::ZoneRule && action == Some(GRANT)
        || rule.kind == RuleKind::PaymentMethod && action == Some("GRANT_SPELL_METHOD")
        || rule.kind == RuleKind::AltCostGrant;
    if rule.kind == RuleKind::TimingPermission {
        let sound = resolved && *next == true && action == Some("CAST");
        return (!sound).then(|| {
            "nextCast: a TIMING_PERMISSION needs a resolved effect and the action CAST".into()
        });
    }
    let sound = !grant || resolved && *next == true && rule.params.contains_key("spells");
    (!sound).then(|| "nextCast: it needs a resolved effect with `spells`, and is `true`".into())
}

/// Whether `rule` gives the keyword to the very spell that has it: `spells` is SELF, in a static
/// ability that functions on the stack.
pub(super) fn is_own_grant(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::ZoneRule
        && rule.params.get("action").is_some_and(|v| v == GRANT)
        && rule.params.get("spells") == Some(&json!({"ref":"SELF"}))
}

/// REQ-ING-008. What keeps a `GRANT_CAST_TRIGGER` rule from being carried out.
pub(super) fn cast_grant_fault(rule: &RuleModification) -> Option<String> {
    if rule.kind != RuleKind::ZoneRule || rule.params.get("action").is_none_or(|v| v != GRANT) {
        return None;
    }
    let sound = || {
        let params = &rule.params;
        let keyword = params.get("keyword")?.as_str()?;
        if is_own_grant(rule) {
            return (params.len() == 3 && free_keyword(keyword) && rule.cost.is_none())
                .then_some(());
        }
        let known = params.keys().all(|k| {
            matches!(
                k.as_str(),
                "action"
                    | "keyword"
                    | "players"
                    | "spells"
                    | "castOrigin"
                    | "castOrdinal"
                    | "manaFrom"
                    | "count"
                    | "nextCast"
                    | PARAMS
            ) || k.starts_with("fixed:")
                || k.starts_with("bound:")
        });
        let spells = matches!(
            serde_json::from_value(params.get("spells")?.clone()),
            Ok(ObjectSelectorAST::Filter(_))
        );
        let origin = params.get("castOrigin").is_none_or(|v| {
            matches!(
                v.as_str(),
                Some("HAND" | "NOT_HAND" | "GRAVEYARD" | "EXILE")
            )
        });
        let next = params.get("nextCast").is_none_or(|v| *v == true)
            // The costs are paid when the keyword's trigger is looked for, not when its own cost
            // is announced.
            && params.get("manaFrom").is_none_or(|v| {
                free_keyword(keyword)
                    && v.as_str().is_some_and(super::past_events::activation_quality)
            });
        let ordinal = params
            .get("castOrdinal")
            .is_none_or(|v| matches!(v.as_u64(), Some(1 | 2)));
        let fits = if free_keyword(keyword) {
            !params.contains_key(PARAMS) && params.get("count").is_none_or(|n| *n == 2)
        } else {
            let mana = ManaCostDSL::parse("{1}").ok();
            cost_keyword(keyword)
                && !params.contains_key("count")
                && instance(rule, "grant".into(), mana.as_ref())
                    .is_some_and(|k| halves(&k).is_some())
        };
        (known && spells && origin && next && ordinal && fits && rule.cost.is_none()).then_some(())
    };
    sound().is_none().then(|| {
        "ZONE_RULE GRANT_CAST_TRIGGER: it needs `spells` and a keyword that spells can be given, \
         with the parameters of that keyword"
            .into()
    })
}
