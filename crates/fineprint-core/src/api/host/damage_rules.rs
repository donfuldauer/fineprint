// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Changes to damage (REQ-EVENT-001). CR 614.1a, 615.5: a replacement or prevention ability can
//! hand the amount that it handled to instructions of its own. CR 611.2a, 614.9, 615.7: a resolving
//! spell or ability can create such an ability for a while, as the rule effect `DAMAGE_RULE`:
//!
//! - `ability`: a REPLACEMENT ability on `DAMAGE_DEALT`, read like a printed one;
//! - `uses`: 1 for "the next time";
//! - `pool`: the damage that it handles in all, for "the next N damage".
//!
//! The instructions find the amount in `{"MEMORY":"event.amount"}`, the source of the damage in
//! `$damageSource` and what it would be dealt to in `$damageRecipient`. They run once for each
//! source or recipient that they name, and otherwise once for all of the damage.
use super::{ObjectId, PlayerId, World};
use crate::choice::{ChoiceContext, DefinitionError, Interrupt};
use crate::events::DamageTarget;
use crate::interp::{ChosenValue, EvalContext, Referent, eval_value, resolve_reference};
use crate::layers::{RuleEffect, RuleEntry};
use crate::replacement::{Consequence, Handled, ReplacementRegistry, Shield};
use fineprint_base::ids::EffectId;
use fineprint_dsl::ability::{
    AbilityAST, FilterValue, ReplacementAbilityAST, ReplacementOp, RuleKind, RuleModification,
};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{PredicateAST, ReferenceAST, ValueExpressionAST};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The variable that names the source of the handled damage.
const SOURCE: &str = "$damageSource";
/// The variable that names what the handled damage would have been dealt to.
const RECIPIENT: &str = "$damageRecipient";
/// The parameter of `DAMAGE_RULE` with the replacement ability.
const ABILITY: &str = "ability";
/// How often it applies.
const USES: &str = "uses";
/// How much damage it handles in all.
const POOL: &str = "pool";
/// The largest integer that a DSL literal can hold.
const MAX_LITERAL: i64 = (1 << 53) - 1;

/// What `rule` does with the damage, if its second part is a list of instructions or the healing of
/// earlier damage: whether that happens instead of the damage, and the consequence.
pub(super) fn consequence(rule: &ReplacementAbilityAST, ctx: &EvalContext) -> Option<Consequence> {
    let perform = |instructions: &[Instruction], instead| Consequence::Perform {
        ctx: Box::new(ctx.clone()),
        ability: rule.base.ability_id.clone(),
        instructions: instructions.to_vec(),
        instead,
    };
    match rule.replace_with.as_slice() {
        [ReplacementOp::Instead { instructions }] => Some(perform(instructions, true)),
        [
            ReplacementOp::Prevent { .. },
            ReplacementOp::Instead { instructions },
        ] => Some(perform(instructions, false)),
        [ReplacementOp::ModifyEvent { set }]
            if set.len() == 1 && set.get("healEarlier") == Some(&FilterValue::Bool(true)) =>
        {
            Some(Consequence::HealEarlier)
        }
        _ => None,
    }
}

/// Whether `v` names one of the two variables that only the damage event gives.
fn of_event(v: &Value) -> bool {
    match v {
        Value::String(s) => s == SOURCE || s == RECIPIENT,
        Value::Array(items) => items.iter().any(of_event),
        Value::Object(map) => map.values().any(of_event),
        _ => false,
    }
}

/// Whether a reference in an ability of a resolved effect stays as written: the source and the
/// controller of the effect are stored with it, and the groups stay open (CR 611.2c).
fn stays(r: &ReferenceAST) -> bool {
    matches!(
        r,
        ReferenceAST::SelfRef
            | ReferenceAST::SourceLki
            | ReferenceAST::Controller
            | ReferenceAST::EachOpponent
            | ReferenceAST::ActivePlayer
            | ReferenceAST::DefendingPlayer
    )
}

struct Fixer<'a> {
    world: &'a World,
    ctx: &'a EvalContext,
    lists: Vec<Vec<Referent>>,
    /// The names that the instructions around or before the current one give, as [`given_names`].
    own: BTreeSet<String>,
}

/// The variables and memory keys that the instruction `map` gives to its own body, and those that
/// stay for the instructions after it.
fn given_names(map: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
    let mut inside: Vec<String> = match map.get("captures") {
        Some(Value::Object(named)) => named.keys().cloned().collect(),
        _ => vec![],
    };
    let event = map.get("trigger").and_then(|t| t.get("event"));
    inside.extend(text(event.and_then(|e| e.get("bind"))));
    let Some(op) = map.get("op").and_then(Value::as_str) else {
        return (inside, vec![]);
    };
    for key in [
        "bind",
        "eachChooser",
        "controllerBind",
        "previousBind",
        "unpaidBind",
        "firstPayer",
        "voterBind",
    ] {
        inside.extend(text(map.get(key)));
    }
    let mut after = vec![];
    match op {
        "FOR_EACH" if !map.contains_key("bind") => inside.push("$it".into()),
        "LIBRARY_UNTIL" => {
            inside.extend(["$libraryBatch", "$libraryMatched", "$libraryOther"].map(String::from));
        }
        "REMEMBER" => after.extend(text(map.get("key"))),
        "VOTE" => after.extend(text(map.get("store")).map(|store| format!("{store}.winners"))),
        _ => (),
    }
    (inside, after)
}

impl Fixer<'_> {
    /// CR 608.2h. Replaces every reference that only the resolving object knows by a link to what
    /// it names now.
    fn fix(&mut self, v: &mut Value) {
        match v {
            Value::Array(items) => items.iter_mut().for_each(|v| self.fix(v)),
            Value::Object(map) => {
                // An ability that the instructions create announces its own targets.
                if map.contains_key("targets") || map.contains_key("captures") {
                    let (inside, after) = self.enter(map);
                    self.fix_outer(map);
                    self.leave(inside, after);
                    return;
                }
                if !self.reference(map, false) {
                    self.within(map, Self::fix);
                }
            }
            _ => {}
        }
    }

    /// As [`Fixer::fix`], except for the targets of a nested ability.
    fn fix_outer(&mut self, map: &mut Map<String, Value>) {
        for (key, v) in map.iter_mut() {
            if key != "targets" {
                self.fix_untargeted(v);
            }
        }
    }

    fn fix_untargeted(&mut self, v: &mut Value) {
        match v {
            Value::Array(items) => items.iter_mut().for_each(|v| self.fix_untargeted(v)),
            Value::Object(map) => {
                if !self.reference(map, true) {
                    self.within(map, Self::fix_untargeted);
                }
            }
            _ => {}
        }
    }

    /// Runs `step` on every member of `map`, which knows the names that `map` gives.
    fn within(&mut self, map: &mut Map<String, Value>, step: fn(&mut Self, &mut Value)) {
        let (inside, after) = self.enter(map);
        map.values_mut().for_each(|v| step(self, v));
        self.leave(inside, after);
    }

    fn enter(&mut self, map: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
        let (mut inside, after) = given_names(map);
        inside.retain(|name| self.own.insert(name.clone()));
        (inside, after)
    }

    fn leave(&mut self, inside: Vec<String>, after: Vec<String>) {
        for name in inside {
            self.own.remove(&name);
        }
        self.own.extend(after);
    }

    /// Fixes `map` if it is a reference, alone or as the member of a predicate. Whether it is one.
    fn reference(&mut self, map: &mut Map<String, Value>, own_targets: bool) -> bool {
        let Some(kind) = map.get("ref").and_then(Value::as_str) else {
            return false;
        };
        if matches!(kind, "CONTROLLER_OF" | "OWNER_OF") {
            return false;
        }
        if (own_targets && kind == "TARGET") || map.values().any(of_event) {
            return true;
        }
        let mut bare = map.clone();
        bare.remove("pred");
        let Ok(reference) = serde_json::from_value::<ReferenceAST>(Value::Object(bare.clone()))
        else {
            return true;
        };
        if stays(&reference) {
            return true;
        }
        // CR 608.2h. What the instructions themselves choose or remember is known only then.
        let given = match &reference {
            ReferenceAST::Bound { var } => self.own.contains(var),
            ReferenceAST::Remembered { key } => self.own.contains(key),
            _ => false,
        };
        if given {
            return true;
        }
        let named =
            resolve_reference(self.world, self.ctx, &reference).map_or(vec![], |found| found.items);
        for key in bare.keys() {
            map.remove(key);
        }
        map.insert("ref".into(), "LINKED".into());
        map.insert(
            "linkId".into(),
            format!("fixed:{}", self.lists.len()).into(),
        );
        self.lists.push(named);
        true
    }
}

/// The replacement ability of a `DAMAGE_RULE`.
fn ability_of(rule: &RuleModification) -> Option<ReplacementAbilityAST> {
    let AbilityAST::Replacement(a) =
        serde_json::from_value(rule.params.get(ABILITY)?.clone()).ok()?
    else {
        return None;
    };
    Some(a)
}

/// Whether `rule` keeps the damage on certain permanents during the cleanup step (CR 514.2).
pub(super) fn keeps_damage(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DamageRule
        && rule
            .params
            .get("action")
            .is_some_and(|v| v == "KEEP_DAMAGE")
}

/// Whether `rule` lets every source deal its damage as though it had wither (CR 702.80).
pub(super) fn withers(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DamageRule && rule.params.get("action").is_some_and(|v| v == "AS_WITHER")
}

/// Whether `rule` lets all damage to its players be dealt as though the source had infect
/// (CR 702.90b).
pub(super) fn infects(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DamageRule && rule.params.get("action").is_some_and(|v| v == "AS_INFECT")
}

/// Whether damage that would take every loyalty counter of an object of `rule` leaves one.
pub(super) fn leaves_one(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DamageRule
        && (rule.params.get("action")).is_some_and(|v| v == "LEAVE_ONE_LOYALTY")
}

/// The member of a rule about firm damage that is only about the damage of its own source.
const FROM_SELF: &str = "fromSelf";

/// Whether damage to an object of `rule` can't be prevented or be dealt to something else instead.
pub(super) fn holds_damage(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::DamageRule
        && (rule.params.get("action")).is_some_and(|v| v == "FIRM_DAMAGE")
}

impl World {
    /// CR 615.12. The permanents whose damage in a batch from `sources` no effect prevents or
    /// redirects now.
    pub(super) fn firm_recipients(
        &self,
        rules: &crate::layers::RuleSet,
        sources: &BTreeSet<Option<ObjectId>>,
    ) -> BTreeSet<ObjectId> {
        let mut firm: Vec<_> = rules.entries(RuleKind::DamageRule).iter().collect();
        firm.retain(|e| {
            let own = e.modification.params.contains_key(FROM_SELF);
            holds_damage(&e.modification) && (!own || sources.iter().all(|s| *s == e.source))
        });
        if firm.is_empty() {
            return BTreeSet::new();
        }
        let ids = self.permanents.ids().into_iter();
        ids.filter(|&id| firm.iter().any(|e| self.combat_selects(e, "objects", id)))
            .collect()
    }

    /// CR 120.3c, 614.1. How many loyalty counters damage of `amount` takes from `id`, of which
    /// `left` remain.
    pub(super) fn loyalty_loss(&self, id: ObjectId, left: i64, amount: i64) -> i64 {
        let rules = self.play.rules.entries(RuleKind::DamageRule);
        let kept = amount >= left
            && (rules.iter())
                .any(|e| leaves_one(&e.modification) && self.combat_selects(e, "objects", id));
        if kept { (left - 1).max(0) } else { amount }
    }

    /// CR 702.80, 702.90b, 609.4. Tells the events whether all damage withers now, and to which
    /// players it is dealt as though its source had infect.
    pub(super) fn note_wither(&mut self) {
        let rules = &self.play.rules;
        let mut entries = rules.entries(RuleKind::DamageRule).iter();
        let all = entries.any(|e| withers(&e.modification));
        let infected = (self.zones.players().into_iter())
            .filter(|&p| {
                let mut own = rules.applying(RuleKind::DamageRule, p);
                own.any(|e| infects(&e.modification))
            })
            .collect();
        self.events.set_all_wither(all);
        self.events.set_infected(infected);
    }

    /// CR 514.2. The permanents from which this cleanup step removes no damage.
    pub(super) fn damage_kept(&self) -> BTreeSet<ObjectId> {
        let rules: Vec<_> = self
            .play
            .rules
            .entries(RuleKind::DamageRule)
            .iter()
            .filter(|e| keeps_damage(&e.modification))
            .collect();
        if rules.is_empty() {
            return BTreeSet::new();
        }
        let ids = self.permanents.ids().into_iter();
        ids.filter(|&id| rules.iter().any(|e| self.combat_selects(e, "objects", id)))
            .collect()
    }
}

/// REQ-ING-008. Why play would never apply the rule `rule`, or would apply it too often.
pub(super) fn damage_rule_fault(rule: &RuleModification) -> Option<String> {
    if rule.kind != RuleKind::DamageRule {
        return None;
    }
    if withers(rule) {
        return (rule.params.len() != 1).then(|| "AS_WITHER takes nothing else".into());
    }
    if infects(rule) {
        let known = |k: &String| matches!(k.as_str(), "action" | "players");
        let sound = rule.params.contains_key("players") && rule.params.keys().all(known);
        return (!sound).then(|| "AS_INFECT needs `players` and nothing else".into());
    }
    if keeps_damage(rule) || leaves_one(rule) || holds_damage(rule) {
        let objects = rule.params.get("objects").cloned().unwrap_or_default();
        let sound = rule.params.keys().all(|k| {
            k == "action"
                || k.trim_start_matches("bound:") == "objects"
                || k == FROM_SELF && holds_damage(rule) && rule.params[k] == true
        }) && serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(objects)
            .is_ok();
        return (!sound)
            .then(|| "DAMAGE_RULE: this action needs `objects` and nothing else".into());
    }
    let Some(a) = ability_of(rule) else {
        return Some("DAMAGE_RULE needs a REPLACEMENT ability".into());
    };
    if a.matcher.event != fineprint_dsl::ability::EventKind::DamageDealt {
        return Some("DAMAGE_RULE replaces damage only".into());
    }
    let pool = rule.params.get(POOL);
    if rule
        .params
        .keys()
        .any(|k| !matches!(k.as_str(), ABILITY | USES | POOL) && !k.starts_with("fixed:"))
        || rule.params.get(USES).is_some_and(|n| *n != 1)
        || pool.is_some_and(|v| serde_json::from_value::<ValueExpressionAST>(v.clone()).is_err())
        || (pool.is_some() && rule.params.contains_key(USES))
    {
        return Some("DAMAGE_RULE has a limit that a match doesn't read".into());
    }
    // CR 615.7, 614.9. Only a prevention or a redirection takes a part of the damage.
    let parts = match a.replace_with.as_slice() {
        [ReplacementOp::Prevent { amount: None }, ..] => true,
        [ReplacementOp::ModifyEvent { set }] => set.contains_key("recipient"),
        _ => false,
    };
    (pool.is_some() && !parts)
        .then(|| "DAMAGE_RULE: this change can't be limited to an amount of damage".into())
}

/// REQ-ING-008. Why play would never apply the `DRAW_RULE` `rule` of a resolved effect, or would
/// apply it too often. One with an `ability` replaces draws; `uses` is 1 for "the next time".
pub(super) fn draw_rule_fault(rule: &RuleModification) -> Option<String> {
    if rule.kind != RuleKind::DrawRule
        || !(rule.params.contains_key(ABILITY) || rule.params.contains_key(USES))
    {
        return None;
    }
    let Some(a) = ability_of(rule) else {
        return Some("DRAW_RULE needs a REPLACEMENT ability".into());
    };
    if a.matcher.event != fineprint_dsl::ability::EventKind::Drawn {
        return Some("DRAW_RULE replaces draws only".into());
    }
    if !matches!(
        a.replace_with.as_slice(),
        [ReplacementOp::Skip | ReplacementOp::Instead { .. }]
    ) || a.matcher.filters.as_ref().is_some_and(|f| !f.is_empty())
    {
        return Some("DRAW_RULE: this change isn't supported".into());
    }
    use fineprint_dsl::ability::EventSubject;
    use fineprint_dsl::expr::ObjectSelectorAST;
    // `World::draw_rules` reads these, and what `World::fix_draw_rule` makes a link.
    if !matches!(
        a.matcher.affected,
        EventSubject::Players(_)
            | EventSubject::Object(ObjectSelectorAST::Ref(
                ReferenceAST::Controller
                    | ReferenceAST::EachOpponent
                    | ReferenceAST::ThatPlayer
                    | ReferenceAST::Target { .. }
                    | ReferenceAST::Bound { .. }
                    | ReferenceAST::Remembered { .. }
            ))
    ) {
        return Some("DRAW_RULE: this subject isn't supported".into());
    }
    (rule.params.keys().any(|k| k != ABILITY && k != USES)
        || rule.params.get(USES).is_some_and(|n| *n != 1))
    .then(|| "DRAW_RULE has a limit that a match doesn't read".into())
}

/// CR 107.3. Writes the announced `x` for every X among the numbers of `v`. An ability inside `v`
/// keeps its own.
fn write_x(v: &mut Value, x: i64) {
    match v {
        Value::Array(items) => items.iter_mut().for_each(|v| write_x(v, x)),
        Value::Object(map) if !map.contains_key("abilityId") => {
            for (key, v) in map.iter_mut() {
                if *v == "X" && !matches!(key.as_str(), "name" | "names" | "kind" | "id") {
                    *v = json!({"LITERAL": x.clamp(-MAX_LITERAL, MAX_LITERAL)});
                } else {
                    write_x(v, x);
                }
            }
        }
        _ => {}
    }
}

/// A replacement of draws that a resolved effect made: its effect, whether applying it uses it up,
/// the context with what its references name, and the ability.
pub(super) struct DrawRule {
    pub(super) origin: EffectId,
    pub(super) once: bool,
    pub(super) ctx: EvalContext,
    pub(super) ability: ReplacementAbilityAST,
}

impl World {
    /// CR 608.2h, 611.2a. As [`World::fix_damage_rule`], for a `DRAW_RULE` with an ability.
    pub(super) fn fix_draw_rule(&self, ctx: &EvalContext, rule: &mut RuleModification) -> bool {
        if rule.kind != RuleKind::DrawRule {
            return false;
        }
        let Some(ability) = rule.params.get_mut(ABILITY) else {
            return false;
        };
        if let Some(x) = ctx.x
            && let Some(ops) = ability.get_mut("replaceWith")
        {
            write_x(ops, x);
        }
        let mut fixer = Fixer {
            world: self,
            ctx,
            lists: vec![],
            own: BTreeSet::new(),
        };
        fixer.fix(ability);
        let lists = fixer.lists;
        self.store_references(rule, &lists);
        true
    }

    /// The replacements of draws of `player` that resolved effects made and that are in force.
    /// CR 614.5. Each effect gets an ability id of its own, so two of them both apply.
    pub(super) fn draw_rules(&self, player: PlayerId) -> Vec<DrawRule> {
        let mut found = Vec::new();
        for (origin, effect) in self.play.hooks.flow.post.rule_effects() {
            if effect.modification.kind != RuleKind::DrawRule {
                continue;
            }
            let Some(mut ability) = ability_of(&effect.modification) else {
                continue;
            };
            let ctx = Self::rule_context(&RuleEntry {
                id: origin,
                players: BTreeSet::new(),
                controller: effect.controller,
                source: effect.source,
                timestamp: effect.timestamp,
                modification: effect.modification.clone(),
            });
            // CR 608.2h. Who a target or another reference names was fixed on resolution.
            if let fineprint_dsl::ability::EventSubject::Object(
                fineprint_dsl::expr::ObjectSelectorAST::Ref(r @ ReferenceAST::Linked { .. }),
            ) = &ability.matcher.affected
            {
                if !resolve_reference(self, &ctx, r)
                    .is_ok_and(|named| named.items.contains(&Referent::Player(player)))
                {
                    continue;
                }
                ability.matcher.affected = fineprint_dsl::ability::EventSubject::Players(
                    fineprint_dsl::expr::PlayerGroup::AllPlayers,
                );
            }
            ability.base.ability_id = format!("{}#{}", ability.base.ability_id, origin.get());
            found.push(DrawRule {
                origin,
                once: effect.modification.params.contains_key(USES),
                ctx,
                ability,
            });
        }
        found
    }

    /// CR 608.2h, 611.2a. Fixes what the ability of a `DAMAGE_RULE` refers to, as the effect of
    /// `ctx` is applied. Its filters stay live (CR 611.2c). Returns whether `rule` is one.
    pub(super) fn fix_damage_rule(&self, ctx: &EvalContext, rule: &mut RuleModification) -> bool {
        if rule.kind != RuleKind::DamageRule {
            return false;
        }
        let number = |v: &Value| {
            let expr = serde_json::from_value::<ValueExpressionAST>(v.clone()).ok()?;
            let n = eval_value(self, ctx, &expr).ok()?;
            Some(json!({"LITERAL": n.clamp(-MAX_LITERAL, MAX_LITERAL)}))
        };
        if let Some(pool) = rule.params.get_mut(POOL)
            && let Some(n) = number(pool)
        {
            *pool = n;
        }
        let Some(ability) = rule.params.get_mut(ABILITY) else {
            return true;
        };
        for op in ability
            .get_mut("replaceWith")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for key in ["add", "amount"] {
                if let Some(v) = op.get_mut(key)
                    && let Some(n) = number(v)
                {
                    *v = n;
                }
            }
        }
        let mut fixer = Fixer {
            world: self,
            ctx,
            lists: vec![],
            own: BTreeSet::new(),
        };
        fixer.fix(ability);
        let lists = fixer.lists;
        self.store_references(rule, &lists);
        true
    }

    /// CR 614.1, 615.1, 616.1. Registers, for one proposed batch, the damage rules in force.
    /// Returns the effect of each rule that has a limit, with the effect on the bus.
    pub(super) fn register_damage_rules(
        &mut self,
        damage_sources: &BTreeSet<ObjectId>,
        registry: &mut ReplacementRegistry,
        next: &mut u64,
        registered: &mut Vec<EffectId>,
    ) -> Result<(), Interrupt> {
        let rules: Vec<(EffectId, RuleEffect)> = self
            .play
            .hooks
            .flow
            .post
            .rule_effects()
            .filter(|(_, e)| e.modification.kind == RuleKind::DamageRule)
            .map(|(id, e)| (id, e.clone()))
            .collect();
        for (origin, effect) in rules {
            let Some(ability) = ability_of(&effect.modification) else {
                continue;
            };
            let limit = |key: &str| effect.modification.params.get(key);
            let pool = limit(POOL).and_then(|v| v.get("LITERAL")?.as_i64());
            if limit(POOL).is_some() && pool.is_none_or(|n| n <= 0) {
                continue;
            }
            let once = limit(USES).is_some();
            let mut ctx = Self::rule_context(&RuleEntry {
                id: origin,
                players: BTreeSet::new(),
                controller: effect.controller,
                source: effect.source,
                timestamp: effect.timestamp,
                modification: effect.modification.clone(),
            });
            self.follow_spells(&mut ctx);
            let before = registered.len();
            self.printed_damage_replacements(
                &ctx,
                &[AbilityAST::Replacement(ability)],
                damage_sources,
                registry,
                next,
                registered,
            )?;
            for &key in &registered[before..] {
                if let Some(n) = pool {
                    registry.limit(key, Shield::Pool(n));
                } else if once
                    && registry
                        .damage_sources
                        .get(&key)
                        .map_or(damage_sources, |s| s)
                        .len()
                        > 1
                {
                    // CR 615.8. One source that deals damage at one time uses it up.
                    registry.limit(key, Shield::Uses(1));
                }
                if pool.is_some() || once {
                    registry.damage_rules.insert(key, origin);
                }
            }
        }
        Ok(())
    }

    /// CR 609.7a. A permanent spell that was named stays named as the permanent it became, and not
    /// as any object after that.
    fn follow_spells(&self, ctx: &mut EvalContext) {
        for list in ctx.linked.values_mut() {
            for item in list {
                let Referent::Object(id) = *item else {
                    continue;
                };
                if self.zones.object(id).is_some() {
                    continue;
                }
                let entered = self
                    .events
                    .log()
                    .batches()
                    .iter()
                    .rev()
                    .flat_map(|b| &b.events)
                    .find_map(|e| match e.outcome {
                        crate::events::Outcome::ZoneChange(m) if m.old == id && m.new != id => {
                            Some(m)
                        }
                        _ => None,
                    });
                if let Some(m) = entered
                    && m.from.kind() == crate::zones::ZoneKind::Stack
                    && m.to.kind() == crate::zones::ZoneKind::Battlefield
                {
                    *item = Referent::Object(m.new);
                }
            }
        }
    }

    /// CR 615.7, 615.8. Takes from the damage rules what the batch used of them. `applied` lists the
    /// effects that the bus applied.
    /// Returns the rules that are used up.
    pub(super) fn use_damage_rules(
        &mut self,
        registry: &mut ReplacementRegistry,
        applied: &[EffectId],
    ) -> Result<Vec<EffectId>, Interrupt> {
        let mut spent = Vec::new();
        for (key, origin) in std::mem::take(&mut registry.damage_rules) {
            if !applied.contains(&key) {
                continue;
            }
            let left = registry.get(key).map(|e| (e.shield, e.action.clone()));
            match left {
                Some((Some(Shield::Pool(n)), _)) if n > 0 => {
                    let post = &mut self.play.hooks.flow.post;
                    if let Some(effect) = post.rule_effect(origin) {
                        let mut effect = effect.clone();
                        effect
                            .modification
                            .params
                            .insert(POOL.into(), json!({"LITERAL": n}));
                        post.remove(origin);
                        post.register_rule(origin, effect)
                            .map_err(|e| super::failure(format!("damage rule: {e:?}")))?;
                    }
                }
                // CR 615.12. Damage that can't be prevented doesn't use up the prevention.
                Some((Some(Shield::Uses(n)), _)) if n > 0 => {}
                Some((None, crate::replacement::Action::Prevent { .. }))
                    if registry
                        .handled
                        .get(&key)
                        .is_none_or(|h| h.values().all(|n| *n <= 0)) => {}
                _ => spent.push(origin),
            }
        }
        Ok(spent)
    }

    /// CR 614.6, 615.5. Carries out what the effects of a finished batch do with the damage that
    /// they handled, in the order in which they were registered.
    pub(super) fn follow_damage(
        &mut self,
        before: &World,
        choices: &mut ChoiceContext<'_>,
        consequences: BTreeMap<EffectId, Consequence>,
        handled: BTreeMap<EffectId, Handled>,
    ) -> Result<(), Interrupt> {
        for (key, consequence) in consequences.into_iter().rev() {
            let Some(handled) = handled.get(&key) else {
                continue;
            };
            let Consequence::Perform {
                ctx,
                ability,
                instructions,
                ..
            } = consequence
            else {
                for (_, target) in handled.keys() {
                    self.heal_earlier(before, *target);
                }
                continue;
            };
            let text = serde_json::to_string(&instructions).unwrap_or_default();
            let (by_source, by_recipient) = (text.contains(SOURCE), text.contains(RECIPIENT));
            let mut groups: Handled = BTreeMap::new();
            let first = handled.keys().next().copied();
            for (&(source, target), &n) in handled {
                let Some((s, t)) = first else { continue };
                let group = (
                    if by_source { source } else { s },
                    if by_recipient { target } else { t },
                );
                let sum = groups.entry(group).or_default();
                *sum = sum.saturating_add(n);
            }
            for ((source, target), n) in groups {
                // CR 615.12. Damage that wasn't prevented gives no amount, but the rest happens.
                if n <= 0 && text.contains("event.amount") {
                    continue;
                }
                let mut ctx = (*ctx).clone();
                ctx.chosen
                    .insert(crate::triggers::EVENT_AMOUNT.into(), ChosenValue::Number(n));
                ctx.bindings.insert(
                    SOURCE.into(),
                    source.map(Referent::Object).into_iter().collect(),
                );
                ctx.bindings.insert(
                    RECIPIENT.into(),
                    vec![match target {
                        DamageTarget::Player(p) => Referent::Player(p),
                        DamageTarget::Object(o) => Referent::Object(o),
                    }],
                );
                self.perform_replacement(choices, ctx, &ability, &instructions)?;
            }
        }
        Ok(())
    }

    /// Removes from `target` the damage that was marked on it before the batch.
    fn heal_earlier(&mut self, before: &World, target: DamageTarget) {
        let DamageTarget::Object(id) = target else {
            return;
        };
        let earlier = before.events.markers().damage(id);
        if earlier <= 0 || self.permanents.get(id).is_none() {
            return;
        }
        let left = self.events.markers().damage(id).saturating_sub(earlier);
        if left > 0 {
            self.events.markers_mut().set_damage(id, left);
        } else {
            self.events.markers_mut().heal(id);
        }
    }

    /// The one recipient that a redirection names now, if damage can be dealt to it (CR 614.9).
    pub(super) fn redirected_to(
        &self,
        ctx: &EvalContext,
        predicate: &PredicateAST,
    ) -> Option<DamageTarget> {
        let PredicateAST::SameAs { reference } = predicate else {
            return None;
        };
        let named = resolve_reference(self, ctx, reference).ok()?.items;
        match named.as_slice() {
            [Referent::Player(p)] if !self.has_lost(*p) => Some(DamageTarget::Player(*p)),
            [Referent::Object(o)] => {
                let controller: PlayerId = self.live_controller(*o)?;
                self.influence(ctx.controller, controller)
                    .then_some(DamageTarget::Object(*o))
            }
            _ => None,
        }
    }

    /// The fault of a printed change of damage whose value can't be read.
    pub(super) fn damage_fault(&mut self, id: ObjectId, ability: &str, why: &str) {
        self.report_definition(
            &DefinitionError::new(why)
                .of_ability(ability)
                .of_object(Some(id)),
        );
    }
}
