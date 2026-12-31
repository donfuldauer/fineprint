// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What the references inside a selector of a resolved rule effect name (REQ-DSL-010).
//!
//! CR 608.2h: what an effect refers to is determined once, when it is applied. CR 611.2c: a rule
//! effect can still affect objects that it did not affect when it began, so its filter stays
//! live. The references nested in the filter become links to a list that is stored with the
//! effect, and the numbers read through a reference or X become literals.
use super::World;
use crate::interp::{
    EvalContext, InterpError, Referent, eval_value, information_sources, resolve_players,
    resolve_reference,
};
use crate::layers::{PlayerAffected, RuleEntry};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification, StaticEffect};
use fineprint_dsl::expr::{
    HistoryQuery, ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    ValueExpressionAST,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

/// The parameter with one list of referents per link `fixed:<index>`.
const REFERENCES: &str = "fixed:references";
/// The largest integer that a DSL literal can hold.
const MAX_LITERAL: i64 = (1 << 53) - 1;

/// Whether a rule parameter holds what the engine found when it applied the effect. Card data
/// never supplies one (R12).
fn engine_key(key: &str) -> bool {
    ["bound:", "boundPlayers:", "fixed:"]
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

/// Removes the parameters of a card's rule that only the engine may write (R12).
pub(super) fn strip_engine_keys(rule: &mut RuleModification) {
    rule.params.retain(|key, _| !engine_key(key));
}

/// The parts of a card's effect without the parameters that only the engine may write (R12).
pub(super) fn card_parts(parts: &[StaticEffect]) -> Vec<StaticEffect> {
    let mut parts = parts.to_vec();
    for part in &mut parts {
        if let StaticEffect::Rule(rule) = part {
            strip_engine_keys(rule);
        }
    }
    parts
}

/// Whether `r` names a group that stays open (CR 611.2c), like `ALL_PLAYERS`.
fn open_group(r: &ReferenceAST) -> bool {
    // The object or player that a test is about is another one each time.
    matches!(r, ReferenceAST::EachOpponent | ReferenceAST::Affected)
}

/// Why the `players` of a rule can't be evaluated ([`World::rule_players`]).
#[derive(Debug)]
pub(super) enum RulePlayersError {
    /// It is no player selector.
    Malformed,
    /// The interpreter can't evaluate the selector.
    Unevaluated(InterpError),
}

/// The reference that the member `ref` of `map` and its parameters spell.
fn named_reference(map: &serde_json::Map<String, Value>) -> serde_json::Result<ReferenceAST> {
    let keys = ["ref", "var", "slot", "key"];
    let own = map.iter().filter(|(k, _)| keys.contains(&k.as_str()));
    serde_json::from_value(own.map(|(k, v)| (k.clone(), v.clone())).collect())
}

struct Fixing<'a> {
    world: &'a World,
    ctx: &'a EvalContext,
    lists: Vec<Vec<Referent>>,
}

impl Fixing<'_> {
    fn reference(&mut self, r: &mut ReferenceAST) {
        // A reference that names nothing now names nothing later: its list is empty.
        let (world, ctx) = (self.world, self.ctx);
        self.link(r, |r| {
            resolve_reference(world, ctx, r).map_or(vec![], |found| found.items)
        });
    }

    /// CR 608.2h. As [`Fixing::reference`], where only information about the object is asked for:
    /// one that has gone still gives its last known information.
    fn information(&mut self, r: &mut ReferenceAST) {
        let (world, ctx) = (self.world, self.ctx);
        self.link(r, |r| {
            information_sources(world, ctx, r).unwrap_or_default()
        });
    }

    fn link(&mut self, r: &mut ReferenceAST, named: impl FnOnce(&ReferenceAST) -> Vec<Referent>) {
        // The rule keeps its source and its controller, so these name the same ones later.
        if open_group(r)
            || matches!(
                r,
                ReferenceAST::SelfRef | ReferenceAST::SourceLki | ReferenceAST::Controller
            )
        {
            return;
        }
        let named = named(&*r);
        *r = ReferenceAST::Linked {
            link_id: format!("fixed:{}", self.lists.len()),
        };
        self.lists.push(named);
    }

    fn players(&mut self, s: &mut PlayerSelectorAST) {
        if let PlayerSelectorAST::Ref(r) = s {
            self.reference(r);
        }
    }

    fn selector(&mut self, s: &mut ObjectSelectorAST) {
        match s {
            ObjectSelectorAST::Ref(r) => self.reference(r),
            ObjectSelectorAST::Filter(f) => self.filter(f),
        }
    }

    fn filter(&mut self, f: &mut SelectorFilter) {
        if let Some(p) = &mut f.predicate {
            self.predicate(p);
        }
        if let Some(count) = &mut f.count {
            self.value(count);
        }
    }

    fn predicate(&mut self, p: &mut PredicateAST) {
        match p {
            PredicateAST::And(all) | PredicateAST::Or(all) => {
                all.iter_mut().for_each(|p| self.predicate(p));
            }
            PredicateAST::Not(p) => self.predicate(p),
            // A word chosen while the effect was made stays what it is.
            PredicateAST::HasCounter {
                kind,
                compare: None,
            } => {
                if let Some(word) = self.ctx.counter_kind(kind) {
                    *kind = word.to_owned();
                }
            }
            PredicateAST::HasName { value }
            | PredicateAST::HasColor { value }
            | PredicateAST::HasSubtype { value }
            | PredicateAST::HasCardType { value } => {
                if let fineprint_dsl::expr::WordRef::Chosen(key) = value
                    && let Some(crate::interp::ChosenValue::Word(word)) = self.ctx.chosen.get(key)
                {
                    *value = fineprint_dsl::expr::WordRef::Name(word.clone());
                }
            }
            PredicateAST::HasCounter {
                kind,
                compare: Some((_, value)),
            } => {
                if let Some(word) = self.ctx.counter_kind(kind) {
                    *kind = word.to_owned();
                }
                self.value(value);
            }
            PredicateAST::ZonePosition { value, .. }
            | PredicateAST::ManaValue { value, .. }
            | PredicateAST::Power { value, .. }
            | PredicateAST::Toughness { value, .. }
            | PredicateAST::BasePower { value, .. }
            | PredicateAST::BaseToughness { value, .. } => self.value(value),
            PredicateAST::AttackingPlayer { player }
            | PredicateAST::AttackingLuminary { player }
            | PredicateAST::ControlledBy { player }
            | PredicateAST::ExiledBy { player, .. }
            | PredicateAST::OwnedBy { player }
            | PredicateAST::PlayerHasMaxSpeed { player }
            | PredicateAST::ProtectedBy { player }
            | PredicateAST::DrawnThisTurn { player }
            | PredicateAST::AttackedLastTurn { defender: player }
            | PredicateAST::AttackedThisTurn {
                defender: player, ..
            }
            | PredicateAST::CountersPutThisTurn {
                by: Some(player), ..
            } => self.players(player),
            PredicateAST::BlockPairThisTurn {
                with: Some(with), ..
            } => self.predicate(with),
            PredicateAST::Targets {
                of: Some(reference),
                matches,
                ..
            } => {
                self.reference(reference);
                self.predicate(matches);
            }
            PredicateAST::Targets { matches, .. }
            | PredicateAST::HadAttached { matches }
            | PredicateAST::TargetedBy { matches }
            | PredicateAST::ControllerMatches { matches } => self.predicate(matches),
            // The source of the damage keeps its last known information.
            PredicateAST::DamagedThisGame { by, .. } => match &mut **by {
                PredicateAST::SameAs { reference } => self.information(reference),
                by => self.predicate(by),
            },
            PredicateAST::CastFromZone {
                player: Some(player),
                ..
            } => self.players(player),
            PredicateAST::SameAs { reference }
            | PredicateAST::CouldBeTargetOf { reference }
            | PredicateAST::CouldBeEnchantedBy { reference }
            | PredicateAST::BandedWith { reference }
            | PredicateAST::AttackedBy { reference, .. }
            | PredicateAST::PairedWith { reference }
            | PredicateAST::ExploitedBy { reference }
            | PredicateAST::CrewedThisTurn { reference } => self.reference(reference),
            PredicateAST::Shares {
                with: reference, ..
            }
            | PredicateAST::WasAttachedTo { reference } => self.information(reference),
            PredicateAST::AttachedTo { to: selector }
            | PredicateAST::HasAttached { selector }
            | PredicateAST::SharesAny {
                with_any: selector, ..
            } => {
                self.selector(selector);
            }
            PredicateAST::Controls { selector, player } => {
                self.selector(selector);
                if let Some(player) = player {
                    self.players(player);
                }
            }
            PredicateAST::Compare { lhs, rhs, .. } => {
                self.value(lhs);
                self.value(rhs);
            }
            _ => {}
        }
    }

    fn value(&mut self, v: &mut ValueExpressionAST) {
        let of_players =
            |s: &PlayerSelectorAST| matches!(s, PlayerSelectorAST::Ref(r) if !open_group(r));
        let fixed = match v {
            ValueExpressionAST::Literal(_) => false,
            ValueExpressionAST::X | ValueExpressionAST::Memory(_) => true,
            // Each tested object's own number, whenever it is tested.
            ValueExpressionAST::Attr {
                reference: ReferenceAST::Affected,
                ..
            } => false,
            ValueExpressionAST::Attr { reference, .. }
            | ValueExpressionAST::PlayerAttr { reference, .. } => !open_group(reference),
            ValueExpressionAST::Aggregate { selector: s, .. }
            | ValueExpressionAST::Count(s)
            | ValueExpressionAST::Distinct { selector: s, .. } => match &mut **s {
                ObjectSelectorAST::Ref(_) => true,
                ObjectSelectorAST::Filter(f) => {
                    self.filter(f);
                    false
                }
            },
            ValueExpressionAST::Math { lhs, rhs, .. } => {
                self.value(lhs);
                self.value(rhs);
                false
            }
            ValueExpressionAST::History(query) => match &mut **query {
                HistoryQuery::ManaSpentToCast { .. } => true,
                HistoryQuery::LifeLostThisTurn { player }
                | HistoryQuery::LifeGainedThisTurn { player }
                | HistoryQuery::CardsDrawnThisTurn { player }
                | HistoryQuery::SearchedLibraryThisTurn { player, .. }
                | HistoryQuery::LandsTappedForManaThisTurn { player }
                | HistoryQuery::CardsDiscardedThisTurn { player }
                | HistoryQuery::ScriedOrSurveilledThisTurn { player, .. } => of_players(player),
                HistoryQuery::CountersPutThisTurn { by, condition, .. } => {
                    if let Some(by) = by {
                        self.players(by);
                    }
                    if let Some(p) = condition {
                        self.predicate(p);
                    }
                    false
                }
                HistoryQuery::SpellsCastThisTurn {
                    player: Some(player),
                    ..
                } if of_players(player) => true,
                HistoryQuery::SpellsCastSinceYourLastTurn { .. } => true,
                HistoryQuery::SpellsCastThisTurn { condition, .. }
                | HistoryQuery::PermanentsSacrificedThisTurn { condition }
                | HistoryQuery::PermanentsEnteredThisTurn { condition, .. }
                | HistoryQuery::ZoneChangesThisTurn { condition, .. }
                | HistoryQuery::CreaturesDiedThisTurn { condition } => {
                    if let Some(p) = condition {
                        self.predicate(p);
                    }
                    false
                }
                HistoryQuery::DamageThisTurn(query) => {
                    for p in [&mut query.source, &mut query.recipient]
                        .into_iter()
                        .flatten()
                    {
                        self.predicate(p);
                    }
                    false
                }
            },
        };
        // CR 107.2. An X that nothing defines is 0 and is fixed as 0 (docs/DECISIONS.md "#394 — X
        // that no cost announces"). A number whose evaluation fails for another reason, such as an
        // unbound variable, stays as written, and its predicate matches nothing.
        if fixed && let Ok(n) = eval_value(self.world, self.ctx, v) {
            *v = ValueExpressionAST::Literal(n.clamp(-MAX_LITERAL, MAX_LITERAL));
        }
    }
}

impl World {
    /// CR 608.2h, 611.2c. Replaces each reference to objects of the resolving effect in the
    /// parameters of a keyword that it gives by those objects. One that names nothing now names
    /// nothing later. The rest of the parameters is read when the keyword is used.
    pub(super) fn fix_keyword_objects(&self, ctx: &EvalContext, value: &mut Value) {
        match value {
            Value::Object(map) => {
                if map.contains_key("ref")
                    && let Ok(reference) = named_reference(map)
                    && let Some(found) = self.fixed_objects(ctx, &reference)
                {
                    for key in ["ref", "var", "slot", "key"] {
                        map.remove(key);
                    }
                    let grant = |id: Option<&ObjectId>| match id {
                        Some(id) => json!({"ref": "GRANT_SOURCE", "grantObject": id.get()}),
                        None => json!({"ref": "GRANT_SOURCE"}),
                    };
                    if found.len() > 1 && map.get("pred").is_some_and(|p| p == "SAME_AS") {
                        map.remove("pred");
                        let any = found.iter().map(|id| {
                            let mut one = grant(Some(id));
                            one["pred"] = json!("SAME_AS");
                            one
                        });
                        map.insert("op".into(), json!("OR"));
                        map.insert("conditions".into(), any.collect());
                    } else if let Value::Object(one) = grant(found.first()) {
                        map.extend(one);
                    }
                    return;
                }
                for v in map.values_mut() {
                    self.fix_keyword_objects(ctx, v);
                }
            }
            Value::Array(items) => {
                for v in items {
                    self.fix_keyword_objects(ctx, v);
                }
            }
            _ => {}
        }
    }

    /// The objects that `reference` names now, if it is one that only the resolving effect knows.
    fn fixed_objects(&self, ctx: &EvalContext, reference: &ReferenceAST) -> Option<Vec<ObjectId>> {
        if !matches!(
            reference,
            ReferenceAST::Bound { .. }
                | ReferenceAST::Target { .. }
                | ReferenceAST::Remembered { .. }
                | ReferenceAST::Chosen { .. }
        ) {
            return None;
        }
        let found = resolve_reference(self, ctx, reference).ok()?;
        let objects = found.items.into_iter().map(|r| match r {
            Referent::Object(id) => Some(id),
            Referent::Player(_) => None,
        });
        objects.collect()
    }

    /// The players that the rule effect `rule` applies to, as the effect of `ctx` is applied. A
    /// resolved printed effect and an injected one both ask here (REQ-DSL-010, REQ-API-003).
    ///
    /// # Errors
    /// The `players` member is malformed or can't be evaluated.
    pub(super) fn rule_players(
        &self,
        ctx: &EvalContext,
        rule: &RuleModification,
    ) -> Result<PlayerAffected, RulePlayersError> {
        let Some(raw) = rule.params.get("players") else {
            return Ok(self.unnamed_rule_players(rule.kind, ctx.controller));
        };
        let selector = serde_json::from_value::<PlayerSelectorAST>(raw.clone())
            .map_err(|_| RulePlayersError::Malformed)?;
        let open = match &selector {
            PlayerSelectorAST::Players(_) => true,
            PlayerSelectorAST::Ref(r) => open_group(r),
        };
        // CR 611.2c. A group stays open.
        if open {
            return Ok(PlayerAffected::Selector(selector));
        }
        // CR 608.2h. Who any other reference names is known only now.
        let named = resolve_players(self, ctx, &selector).map_err(RulePlayersError::Unevaluated)?;
        Ok(PlayerAffected::Fixed(named.items.into_iter().collect()))
    }

    /// CR 608.2h, 611.2a. Works out the `genericAmount` of the cost effect `rule` once, as the
    /// effect of `ctx` is applied, and stores the number: it may read an announced X, a target or
    /// the board of now, and a later spell must not supply its own. A price with `amountFor` is
    /// about each later payer, so it stays live. The cost effects of static abilities don't come
    /// here.
    ///
    /// # Errors
    /// The amount is malformed or can't be evaluated.
    pub(super) fn fix_generic_amount(
        &self,
        ctx: &EvalContext,
        rule: &mut RuleModification,
    ) -> Result<(), String> {
        // CR 305.2, 608.2h. So is a number of additional land plays.
        if rule.kind == RuleKind::AdditionalLandPlay
            && let Some(count) = rule.params.get_mut("count")
            && !count.is_number()
        {
            let expr: ValueExpressionAST =
                serde_json::from_value(count.clone()).map_err(|e| format!("{e:?}"))?;
            let n = eval_value(self, ctx, &expr).map_err(|e| format!("{e:?}"))?;
            *count = json!(n.clamp(0, MAX_LITERAL));
        }
        // CR 608.2h, 614.1c. And a number of counters that something enters with.
        if rule.kind == RuleKind::ZoneRule
            && rule.params.get("action") == Some(&json!("ENTER_WITH_COUNTERS"))
            && let Some(count) = rule.params.get_mut("count")
            && !count.is_number()
        {
            let expr: ValueExpressionAST =
                serde_json::from_value(count.clone()).map_err(|e| format!("{e:?}"))?;
            let n = eval_value(self, ctx, &expr).map_err(|e| format!("{e:?}"))?;
            *count = json!(n.clamp(0, MAX_LITERAL));
        }
        if matches!(rule.kind, RuleKind::MaxHandSize | RuleKind::BlockCapacity) {
            return self.fix_hand_size(ctx, rule);
        }
        if rule.params.contains_key("amountFor") {
            return Ok(());
        }
        let Some(amount) = rule.params.get_mut("genericAmount") else {
            return Ok(());
        };
        let expr: ValueExpressionAST =
            serde_json::from_value(amount.clone()).map_err(|e| format!("{e:?}"))?;
        let value = eval_value(self, ctx, &expr).map_err(|e| format!("{e:?}"))?;
        if matches!(rule.kind, RuleKind::AttackCost | RuleKind::BlockCost) {
            // CR 608.2h, 611.2c. The set of charged creatures stays open until the declaration.
            rule.params.remove("genericAmount");
            if value > 0 {
                let mana =
                    ManaCostDSL::parse(&format!("{{{value}}}")).map_err(|e| format!("{e:?}"))?;
                rule.cost
                    .get_or_insert_with(Vec::new)
                    .push(CostAST::PayMana { mana });
            }
        } else {
            *amount = json!({"LITERAL": value.clamp(0, MAX_LITERAL)});
        }
        Ok(())
    }

    /// CR 402.2, 509.1a. Writes the number that the value of a MAX_HAND_SIZE or BLOCK_CAPACITY
    /// rule has now.
    ///
    /// # Errors
    /// The value is malformed or can't be evaluated.
    pub(super) fn fix_hand_size(
        &self,
        ctx: &EvalContext,
        rule: &mut RuleModification,
    ) -> Result<(), String> {
        let blocks = rule.kind == RuleKind::BlockCapacity;
        let keys: &[&str] = if blocks {
            &["additional"]
        } else {
            &["set", "delta"]
        };
        for key in keys {
            if let Some(value) = rule.params.get_mut(*key)
                && !value.is_number()
            {
                let expr: ValueExpressionAST =
                    serde_json::from_value(value.clone()).map_err(|e| format!("{e:?}"))?;
                let n = eval_value(self, ctx, &expr).map_err(|e| format!("{e:?}"))?;
                let least = if blocks { 0 } else { -MAX_LITERAL };
                *value = json!(n.clamp(least, MAX_LITERAL));
            }
        }
        Ok(())
    }

    /// CR 608.2h. Fixes what the references in the parameters of `rule` name, as the effect of
    /// `ctx` is applied: those inside filters ([`World::fix_references`]), and each parameter
    /// that is itself a reference, as `bound:<key>` and `boundPlayers:<key>`.
    pub(super) fn bind_rule_references(&self, ctx: &EvalContext, rule: &mut RuleModification) {
        if self.fix_damage_rule(ctx, rule) || self.fix_draw_rule(ctx, rule) {
            return;
        }
        self.fix_references(ctx, rule);
        for (key, value) in rule.params.clone() {
            let Ok(ObjectSelectorAST::Ref(reference)) = serde_json::from_value(value) else {
                continue;
            };
            // CR 611.2. What the resolving effect refers to is known only now.
            let bound = match &reference {
                ReferenceAST::Target { .. }
                | ReferenceAST::ControllerOf { .. }
                | ReferenceAST::AttackTargetOf { .. }
                | ReferenceAST::DefendingPlayerOf { .. }
                | ReferenceAST::GrantSource { .. }
                | ReferenceAST::OwnerOf { .. }
                | ReferenceAST::Bound { .. }
                | ReferenceAST::Remembered { .. }
                | ReferenceAST::Linked { .. }
                | ReferenceAST::Chosen { .. }
                | ReferenceAST::Enchanted
                | ReferenceAST::Equipped
                | ReferenceAST::AttachedTo => {
                    let Ok(found) = resolve_reference(self, ctx, &reference) else {
                        continue;
                    };
                    let players: Vec<u64> = found
                        .items
                        .iter()
                        .filter_map(|r| match r {
                            Referent::Player(p) => Some(p.get()),
                            Referent::Object(_) => None,
                        })
                        .collect();
                    if !players.is_empty() {
                        rule.params
                            .insert(format!("boundPlayers:{key}"), players.into());
                    }
                    let ids: Vec<u64> = found
                        .items
                        .iter()
                        .filter_map(|r| match r {
                            Referent::Object(id) => Some(id.get()),
                            Referent::Player(_) => None,
                        })
                        .collect();
                    // CR 608.2h. A source attached to nothing names nothing, now or later.
                    let unattached = found.items.is_empty()
                        && matches!(
                            reference,
                            ReferenceAST::Enchanted
                                | ReferenceAST::Equipped
                                | ReferenceAST::AttachedTo
                        );
                    if ids.is_empty() && !unattached {
                        continue;
                    }
                    // Preserve the scalar representation of single targets in saved games.
                    if matches!(reference, ReferenceAST::Target { .. }) && ids.len() == 1 {
                        ids[0].into()
                    } else {
                        ids.into()
                    }
                }
                _ => continue,
            };
            rule.params.insert(format!("bound:{key}"), bound);
        }
    }

    /// CR 608.2h, 611.2c. Fixes what the references and numbers inside the filters of `rule` name,
    /// as the effect of `ctx` is applied. The filters themselves stay live.
    pub(super) fn fix_references(&self, ctx: &EvalContext, rule: &mut RuleModification) {
        let mut fixing = Fixing {
            world: self,
            ctx,
            lists: vec![],
        };
        for value in rule.params.values_mut() {
            let Ok(ObjectSelectorAST::Filter(filter)) = serde_json::from_value(value.clone())
            else {
                continue;
            };
            let mut fixed = filter.clone();
            fixing.filter(&mut fixed);
            if fixed != filter
                && let Ok(json) = serde_json::to_value(ObjectSelectorAST::Filter(fixed))
            {
                *value = json;
            }
        }
        self.store_references(rule, &fixing.lists);
    }

    /// Stores what the links `fixed:<index>` of `rule` name.
    pub(super) fn store_references(&self, rule: &mut RuleModification, lists: &[Vec<Referent>]) {
        if !lists.is_empty() {
            let item = |r: &Referent| match r {
                Referent::Object(id) => json!({"object": id.get()}),
                Referent::Player(p) => json!({"player": p.get()}),
            };
            let lists: Vec<Vec<Value>> = lists
                .iter()
                .map(|list| list.iter().map(item).collect())
                .collect();
            rule.params.insert(REFERENCES.into(), json!(lists));
        }
    }

    /// The context in which the selectors of a rule in force are read, with what
    /// [`World::fix_references`] stored.
    pub(super) fn rule_context(entry: &RuleEntry) -> EvalContext {
        let mut ctx = EvalContext::new(entry.controller);
        ctx.source = entry.source;
        let item = |v: &Value| {
            let id = |key| v.get(key).and_then(Value::as_u64);
            id("object")
                .map(|n| Referent::Object(ObjectId::new(n)))
                .or_else(|| Some(Referent::Player(PlayerId::new(id("player")?))))
        };
        let lists = entry.modification.params.get(REFERENCES);
        for (index, list) in lists
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let items = list.as_array().into_iter().flatten().filter_map(item);
            let link = format!("fixed:{index}");
            // CR 608.2h. What the effect named keeps its last known information.
            ctx.bindings
                .insert(crate::interp::last_known_key(&link), vec![]);
            ctx.linked.insert(link, items.collect());
        }
        ctx
    }
}
