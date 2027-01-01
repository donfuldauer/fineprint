// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_a (REQ-DSL-014, SRS 14.7): the classic cost, counter and upkeep keywords
//! of CR 702.24 to 702.63 (amplify, bloodthirst, cumulative upkeep, cycling, dredge, echo, epic,
//! fading, forecast, graft, haunt, morph, ninjutsu, offering, phasing, recover, replicate,
//! ripple, soulshift, splice, split second, sunburst, suspend, transmute and vanishing). Each
//! macro expands into generic nodes only (STATIC `RULE` effects, TRIGGERED, ACTIVATED, SPELL and
//! REPLACEMENT abilities); none sets a [`KeywordFacts`] flag. The expansion shapes, parameter
//! keys and seam gaps are recorded in `docs/DECISIONS.md`, "#76 FP-074 — Keyword macros R1
//! (classic cost, counter and upkeep keywords)".
//!
//! # Conventions of the generated nodes
//!
//! - `S` = `{"ref":"SELF"}`; "you" = `{"ref":"CONTROLLER"}`; "you control" = `CONTROLLED_BY
//!   {"ref":"CONTROLLER"}`; every ability takes `a.base(N)`, `N` in expansion order.
//! - A zone restriction ("functions only while ... in a player's hand") is the generated
//!   ability's own `functionsIn`.
//! - "At the beginning of your upkeep" is `PHASE_STEP` `UPKEEP` whose `{"ref":"CONTROLLER"}`.
//! - "Enters with N [kind] counters" is a REPLACEMENT `{"event":"ENTERS","affected":S}` with
//!   `MODIFY_EVENT {"counterKind": kind, "counterCount": N}` (the #72 / #74 shape); a count that
//!   is a multiple of something only the engine knows adds `"counterMultiplier": <name>`.
//! - "Its [keyword] cost was paid" is `COMPARE GE {"MEMORY":"costPaid.<key>"} 1` (the #72
//!   convention, `<key>` the lowercase keyword id); a turn-history fact the DSL has no node for
//!   is `COMPARE GE {"MEMORY":"history.<fact>"} 1` (a seam gap).
//! - "Sacrifice it" is `SACRIFICE{player: CONTROLLER, selector: S, count: 1}`; "sacrifice it
//!   unless you pay" is `UNLESS{payer: CONTROLLER, cost, body}`.
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1); `cost` is one
//!   `CostAST` object.

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationLimit, ActivationTiming, CostAST,
    EventKind, EventMatcher, EventSubject, FilterValue, ReplacementAbilityAST, ReplacementMatch,
    ReplacementOp, RuleKind, RuleModification, SpellAbilityAST, StaticAbilityAST, StaticEffect,
    StepId, TargetSlotAST, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{DurationAST, Instruction, MemoryStore, Position, RememberSource};
use fineprint_dsl::expr::{
    Cmp, Direction, ObjectAttr, ObjectSelectorAST, OrderKey, Ordering, PlayerAttr, PlayerGroup,
    PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef,
    Zone,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::triggers::copy_self_times;
use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The ids of the macros registered by [`register_ext_a`], ascending (REQ-DSL-014).
pub const EXT_A_IDS: &[&str] = &[
    AMPLIFY.id,
    BLOODTHIRST.id,
    CUMULATIVE_UPKEEP.id,
    CYCLING.id,
    DREDGE.id,
    ECHO.id,
    EPIC.id,
    FADING.id,
    FORECAST.id,
    GRAFT.id,
    HAUNT.id,
    MORPH.id,
    NINJUTSU.id,
    OFFERING.id,
    PHASING.id,
    RECOVER.id,
    REPLICATE.id,
    RIPPLE.id,
    SOULSHIFT.id,
    SPLICE.id,
    SPLIT_SECOND.id,
    SUNBURST.id,
    SUSPEND.id,
    TRANSMUTE.id,
    VANISHING.id,
];

/// Registers the twenty-five ext_a keyword macros (REQ-DSL-014) on `r`; it composes with the
/// other families in any order (no family shares an id with it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_ext_a(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        AMPLIFY,
        BLOODTHIRST,
        CUMULATIVE_UPKEEP,
        CYCLING,
        DREDGE,
        ECHO,
        EPIC,
        FADING,
        FORECAST,
        GRAFT,
        HAUNT,
        MORPH,
        NINJUTSU,
        OFFERING,
        PHASING,
        RECOVER,
        REPLICATE,
        RIPPLE,
        SOULSHIFT,
        SPLICE,
        SPLIT_SECOND,
        SUNBURST,
        SUSPEND,
        TRANSMUTE,
        VANISHING,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key, counter and variable names
// ---------------------------------------------------------------------------------------------

/// The cost parameter: one `CostAST` object.
const COST: &str = "cost";
/// The count parameter.
const N: &str = "n";
/// The quality parameter: one `ObjectSelectorAST`.
const QUALITY: &str = "quality";
/// The megamorph flag of morph (CR 702.37b).
const MEGAMORPH: &str = "megamorph";
/// The forecast parameter: one ACTIVATED `AbilityAST` object (CR 702.57a).
const ABILITY: &str = "ability";
/// The RULE param naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE param naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The `MODIFY_EVENT` field: the kind of the counters the object enters with.
const COUNTER_KIND: &str = "counterKind";
/// The `MODIFY_EVENT` field: how many counters the object enters with.
const COUNTER_COUNT: &str = "counterCount";
/// The `MODIFY_EVENT` field: what `counterCount` is multiplied by (engine-supplied).
const COUNTER_MULTIPLIER: &str = "counterMultiplier";
/// The memory key prefix of "the [keyword] cost was paid" counts (the #72 convention).
const COST_PAID_PREFIX: &str = "costPaid.";
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";
/// The age counter kind (CR 702.24a).
const AGE: &str = "age";
/// The fade counter kind (CR 702.32a).
const FADE: &str = "fade";
/// The time counter kind (CR 702.62a, 702.63a).
const TIME: &str = "time";
/// The charge counter kind (CR 702.44a).
const CHARGE: &str = "charge";
/// The memory fact "this permanent came under your control since the beginning of your last
/// upkeep" (CR 702.30a; seam gap).
const ECHO_FACT: &str = "history.cameUnderControlSinceLastUpkeep";
/// The memory fact "an opponent was dealt damage this turn" (CR 702.54a; seam gap).
const BLOODTHIRST_FACT: &str = "history.opponentDealtDamageThisTurn";
/// The choice store of the cards revealed for amplify (CR 702.38a).
const AMPLIFY_REVEALED: &str = "amplify.revealed";
/// The sunburst multiplier: the number of colors of mana spent to cast it (CR 702.44a).
const COLORS_SPENT: &str = "COLORS_SPENT_TO_CAST";
/// The linked-store key of the creature a haunt card haunts (CR 702.55b).
pub(crate) const HAUNTED: &str = "haunt.haunted";
/// The memory key of the cards revealed by ripple (CR 702.60a).
const RIPPLE_REVEALED: &str = "ripple.revealed";
/// The variable the graft trigger binds the entering creature to.
const GRAFT_VAR: &str = "$graftCreature";
/// The variable epic's delayed trigger captures this spell as.
const EPIC_VAR: &str = "$epicSpell";
/// The reserved event field naming the event's subject object.
const OBJECT: &str = "object";
/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

// ---------------------------------------------------------------------------------------------
// Parameter lists
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The required cost parameter.
const COST_PARAM: ParamSpec = ParamSpec {
    name: COST,
    kind: ParamKind::Cost,
    required: true,
};

/// The required `n` parameter.
const N_PARAM: ParamSpec = ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
};

/// The required quality parameter.
const QUALITY_PARAM: ParamSpec = ParamSpec {
    name: QUALITY,
    kind: ParamKind::Quality,
    required: true,
};

/// Only the required cost parameter.
const COST_ONLY: &[ParamSpec] = &[COST_PARAM];

/// Only the required `n` parameter.
const N_ONLY: &[ParamSpec] = &[N_PARAM];

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// `{"ref":"TARGET","slot":0}`.
const fn target0() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 })
}

/// `{"ref":"CONTROLLER"}` as a player selector.
const fn controller() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `CONTROLLED_BY {"ref":"CONTROLLER"}`: "you control".
const fn yours() -> PredicateAST {
    PredicateAST::ControlledBy {
        player: controller(),
    }
}

/// `OWNED_BY {"ref":"CONTROLLER"}`: "your [zone]" for a hand, library or graveyard.
const fn owned_by_you() -> PredicateAST {
    PredicateAST::OwnedBy {
        player: controller(),
    }
}

/// `SAME_AS {"ref":"SELF"}`.
const fn same_as_self() -> PredicateAST {
    PredicateAST::SameAs {
        reference: ReferenceAST::SelfRef,
    }
}

/// `SAME_AS {"ref":"REMEMBERED","key": key}`.
fn remembered(key: &str) -> PredicateAST {
    PredicateAST::SameAs {
        reference: ReferenceAST::Remembered {
            key: key.to_owned(),
        },
    }
}

/// A filter selector over `zones` (if any) with `predicate`.
fn filter_in(zones: Option<Vec<Zone>>, predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A filter selector over `zone` with `predicate`.
fn in_zone(zone: Zone, predicate: PredicateAST) -> ObjectSelectorAST {
    filter_in(Some(vec![zone]), predicate)
}

/// The quality `quality` looked for in `zone`, with `extra` added (both must hold): a filter
/// keeps its predicate, count and ordering and gets `zones: [zone]`; a reference `r` becomes
/// `{"zones":[zone],"op":"AND","conditions":[SAME_AS r, extra]}`.
fn quality_in(quality: &ObjectSelectorAST, zone: Zone, extra: PredicateAST) -> ObjectSelectorAST {
    let (base, count, ordering) = match quality {
        ObjectSelectorAST::Ref(r) => (
            Some(PredicateAST::SameAs {
                reference: r.clone(),
            }),
            None,
            None,
        ),
        ObjectSelectorAST::Filter(f) => {
            (f.predicate.as_deref().cloned(), f.count.clone(), f.ordering)
        }
    };
    let predicate = match base {
        Some(p) => PredicateAST::And(vec![p, extra]),
        None => extra,
    };
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![zone]),
        count,
        ordering,
        predicate: Some(Box::new(predicate)),
    })
}

/// `{"ATTR":{"ref":"SELF","attr":{"COUNTERS": kind}}}`.
fn self_counters(kind: &str) -> ValueExpressionAST {
    ValueExpressionAST::Attr {
        reference: ReferenceAST::SelfRef,
        attr: ObjectAttr::Counters(kind.to_owned()),
    }
}

/// `COMPARE GE value {"LITERAL": n}`.
fn at_least(value: ValueExpressionAST, n: i64) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(value),
        rhs: Box::new(literal(n)),
    }
}

/// "This object is in `zone`": `COMPARE GE {"COUNT":{"zones":[zone],"pred":"SAME_AS","ref":
/// "SELF"}} 1`.
fn self_in(zone: Zone) -> PredicateAST {
    at_least(
        ValueExpressionAST::Count(Box::new(in_zone(zone, same_as_self()))),
        1,
    )
}

/// `COMPARE GE {"MEMORY": key} 1`.
fn memory_flag(key: &str) -> PredicateAST {
    at_least(ValueExpressionAST::Memory(key.to_owned()), 1)
}

/// `{"MEMORY":"costPaid.<key>"}`: how many times the keyword's cost was paid (#72 convention).
fn paid_count(id: &str) -> ValueExpressionAST {
    ValueExpressionAST::Memory(format!("{COST_PAID_PREFIX}{}", id.to_ascii_lowercase()))
}

/// "Its [keyword] cost was paid": `COMPARE GE {"MEMORY":"costPaid.<key>"} 1`.
fn paid(id: &str) -> PredicateAST {
    at_least(paid_count(id), 1)
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize + ?Sized>(
    a: &KeywordArgs<'_>,
    name: &str,
    v: &T,
) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The base of generated ability `n`, functioning only in `zones`.
fn base_in(a: &KeywordArgs<'_>, n: usize, zones: &[Zone]) -> AbilityBase {
    let mut base = a.base(n);
    base.functions_in = Some(zones.to_vec());
    base
}

/// `base` with `pred` added to its condition (an existing condition is kept: both must hold).
fn with_condition(mut base: AbilityBase, pred: PredicateAST) -> AbilityBase {
    base.condition = Some(match base.condition.take() {
        None => pred,
        Some(c) => PredicateAST::And(vec![c, pred]),
    });
    base
}

/// The required cost parameter, decoded (one `CostAST` object; X stays unevaluated).
fn cost_param(a: &KeywordArgs<'_>) -> Result<CostAST, KeywordError> {
    a.cost(COST)?.ok_or_else(|| a.missing(COST))
}

/// The required quality parameter, decoded.
fn quality_param(a: &KeywordArgs<'_>) -> Result<ObjectSelectorAST, KeywordError> {
    a.selector(QUALITY)?.ok_or_else(|| a.missing(QUALITY))
}

/// `n` checked: an integer from 1 to 2^53 - 1 (as BUSHIDO's, #71, and `count_n` of #74).
fn checked_n(a: &KeywordArgs<'_>, n: u64) -> Result<i64, KeywordError> {
    if n == 0 {
        return Err(a.bad(N, "must be at least 1"));
    }
    if n > MAX_N {
        return Err(a.bad(N, "must be at most 2^53 - 1"));
    }
    i64::try_from(n).map_err(|e| a.bad(N, e.to_string()))
}

/// Parameter `n` (required), checked.
fn count_n(a: &KeywordArgs<'_>) -> Result<i64, KeywordError> {
    let n = a.count(N)?.ok_or_else(|| a.missing(N))?;
    checked_n(a, n)
}

/// An expansion of `abilities` with no facts.
fn expansion(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

/// A TRIGGERED ability on `base`: not optional, no limit, targets or modes.
fn triggered(
    base: AbilityBase,
    trigger: Trigger,
    intervening_if: Option<PredicateAST>,
    effect: Vec<Instruction>,
) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base,
        trigger,
        intervening_if,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    }
}

/// "At the beginning of your upkeep": `PHASE_STEP` `UPKEEP` whose `{"ref":"CONTROLLER"}`.
const fn your_upkeep() -> Trigger {
    Trigger::PhaseStep {
        step: StepId::Upkeep,
        whose: controller(),
    }
}

/// An EVENT trigger on `kind` with `subject`, `filters` and `bind`.
fn event(
    kind: EventKind,
    subject: ObjectSelectorAST,
    filters: Option<BTreeMap<String, FilterValue>>,
    bind: Option<BTreeMap<String, String>>,
) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(subject)),
        filters,
        bind,
        batch: None,
        batch_by: None,
        or_kinds: None,
    })
}

/// An EVENT trigger on `kind` of `{"ref":"SELF"}` with `filters`.
fn self_event(kind: EventKind, filters: Option<BTreeMap<String, FilterValue>>) -> Trigger {
    event(kind, self_ref(), filters, None)
}

/// A filter map from `pairs`.
fn filters(pairs: Vec<(&str, FilterValue)>) -> BTreeMap<String, FilterValue> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// "Put into a graveyard during its resolution": `{"from":"STACK","to":"GRAVEYARD",
/// "resolving":true}` (the #72 buyback filters).
fn resolving_to_graveyard() -> BTreeMap<String, FilterValue> {
    filters(vec![
        ("from", FilterValue::Zone(Zone::Stack)),
        ("to", FilterValue::Zone(Zone::Graveyard)),
        ("resolving", FilterValue::Bool(true)),
    ])
}

/// "When the last `kind` counter is removed from this object": `COUNTERS_REMOVED` of SELF with
/// the filters `{"kind": kind, "remaining": 0}`.
fn last_counter_removed(kind: &str) -> Trigger {
    self_event(
        EventKind::CountersRemoved,
        Some(filters(vec![
            ("kind", FilterValue::Name(kind.to_owned())),
            ("remaining", FilterValue::Int(0)),
        ])),
    )
}

/// A REPLACEMENT on `base` matching `event` of SELF with `filters`, doing `ops` instead.
fn self_replacement(
    base: AbilityBase,
    event: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    ops: Vec<ReplacementOp>,
) -> AbilityAST {
    AbilityAST::Replacement(ReplacementAbilityAST {
        base,
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event,
            filters,
            affected: EventSubject::Object(self_ref()),
        },
        replace_with: ops,
        optional: None,
        overrides_614_5: None,
        shield: None,
    })
}

/// `MODIFY_EVENT {"counterKind": kind, "counterCount": count}` plus `extra`.
fn counters_op(kind: &str, count: i64, extra: Vec<(&str, FilterValue)>) -> ReplacementOp {
    let mut set = filters(extra);
    set.insert(COUNTER_KIND.to_owned(), FilterValue::Name(kind.to_owned()));
    set.insert(COUNTER_COUNT.to_owned(), FilterValue::Int(count));
    ReplacementOp::ModifyEvent { set }
}

/// "This permanent enters with `count` `kind` counters on it" (the #72 / #74 shape): REPLACEMENT
/// on `base` matching `ENTERS` of SELF, `MODIFY_EVENT {counterKind, counterCount}`.
fn enters_with(base: AbilityBase, kind: &str, count: i64) -> AbilityAST {
    self_replacement(
        base,
        EventKind::Enters,
        None,
        vec![counters_op(kind, count, vec![])],
    )
}

/// A RULE of `kind` for this keyword: `{"keyword": <ID>, "objects": objects}` plus `extra`, with
/// the typed `cost` member when given.
fn keyword_rule(
    a: &KeywordArgs<'_>,
    kind: RuleKind,
    cost: Option<Vec<CostAST>>,
    objects: &ObjectSelectorAST,
    extra: Vec<(&str, Value)>,
) -> Result<RuleModification, KeywordError> {
    let mut m = RuleModification::new(kind);
    m.cost = cost;
    m.params
        .insert(KEYWORD.to_owned(), Value::String(a.keyword().to_owned()));
    m.params
        .insert(OBJECTS.to_owned(), json(a, OBJECTS, objects)?);
    for (k, v) in extra {
        m.params.insert(k.to_owned(), v);
    }
    Ok(m)
}

/// A STATIC ability on `base` with the RULE effects `rules`.
fn static_rules(base: AbilityBase, rules: Vec<RuleModification>) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: rules.into_iter().map(StaticEffect::Rule).collect(),
    })
}

/// A `specialAction` RULE member (CR 116; a kind of the special-action registry):
/// `{"action", "cost": [cost], "from": [from], "timing"}` plus `extra`.
fn special_action(
    a: &KeywordArgs<'_>,
    action: &str,
    cost: &CostAST,
    from: Zone,
    timing: &str,
    extra: Vec<(&str, Value)>,
) -> Result<Value, KeywordError> {
    let mut m = Map::new();
    m.insert("action".to_owned(), Value::String(action.to_owned()));
    m.insert(COST.to_owned(), json(a, COST, &[cost])?);
    m.insert("from".to_owned(), json(a, COST, &[from])?);
    m.insert("timing".to_owned(), Value::String(timing.to_owned()));
    for (k, v) in extra {
        m.insert(k.to_owned(), v);
    }
    Ok(Value::Object(m))
}

/// "Sacrifice it": `SACRIFICE{player: CONTROLLER, selector: SELF, count: 1}`.
const fn sacrifice_self() -> Instruction {
    Instruction::Sacrifice {
        player: controller(),
        selector: self_ref(),
        count: literal(1),
        choice: None,
    }
}

/// `MOVE{objects, toZone}`.
const fn move_to(objects: ObjectSelectorAST, to_zone: Zone) -> Instruction {
    Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects,
        to_zone,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    }
}

/// `PUT_COUNTERS{objects: SELF, kind, count: 1}`.
fn put_one_on_self(kind: &str) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: self_ref(),
        kind: kind.to_owned(),
        count: literal(1),
    }
}

/// `REMOVE_COUNTERS{objects: SELF, kind, count: 1}`.
fn remove_one_from_self(kind: &str) -> Instruction {
    Instruction::RemoveCounters {
        objects: self_ref(),
        kind: kind.to_owned(),
        count: literal(1),
    }
}

/// "Unless you pay `cost`, `body`": `UNLESS{payer: CONTROLLER, cost: [cost], body}`.
fn unless_you_pay(cost: CostAST, body: Vec<Instruction>) -> Instruction {
    Instruction::Unless {
        mandatory: None,
        first_payer: None,
        cost_x: None,
        cost_times: None,
        unpaid_bind: None,
        mana_cost_of: None,
        mana_cost_less: None,
        if_paid: None,
        payer: controller(),
        cost: vec![cost],
        body,
    }
}

/// "Discard this card" as a cost: `DISCARD{selector: SELF, count: 1}`.
const fn discard_self() -> CostAST {
    CostAST::Discard {
        selector: self_ref(),
        count: literal(1),
        random: None,
    }
}

/// "Search your library for `selector`, put it into your hand, then shuffle":
/// `SEARCH_LIBRARY{player: CONTROLLER, selector, count: 1, toZone: HAND}`, `SHUFFLE{player:
/// CONTROLLER}`.
fn search_to_hand(selector: ObjectSelectorAST) -> Vec<Instruction> {
    vec![
        Instruction::SearchLibrary {
            attached_to: None,
            entry_counters: None,
            face_down: None,
            link_id: None,
            different_names: None,
            shares: None,
            max_total_mana_value: None,
            one_of_each: None,
            named_as_each: None,
            aura_for: None,
            remainder_zone: None,
            split_chooser: None,
            split_count: None,
            remainder_tapped: None,
            shuffle_first: None,
            include_graveyard: None,
            include_hand: None,
            under_control_of: None,
            tapped: None,
            reveal: None,
            player: controller(),
            selector,
            count: literal(1),
            to_zone: Zone::Hand,
            position: None,
            choice: None,
        },
        Instruction::Shuffle {
            player: controller(),
        },
    ]
}

/// An ACTIVATED ability on `base` with `cost`, `timing` and `effect`; no limits or targets.
fn activated(
    base: AbilityBase,
    cost: Vec<CostAST>,
    timing: Option<ActivationTiming>,
    effect: Vec<Instruction>,
) -> AbilityAST {
    AbilityAST::Activated(ActivatedAbilityAST {
        base,
        cost,
        timing,
        limits: None,
        activate_only_if: None,
        activation_price: None,
        activators: None,
        is_loyalty: None,
        targets: None,
        modes: None,
        effect,
    })
}

/// One target slot 0 (min 1, max 1) over `selector`.
fn one_target(selector: ObjectSelectorAST) -> Option<Vec<TargetSlotAST>> {
    Some(vec![TargetSlotAST {
        x_bound: None,
        single_graveyard: None,
        per_opponent: None,
        per_player: None,
        only_as_chosen: None,
        group: None,
        total: None,
        previous: None,
        stack_kind: None,
        chooser: None,
        stack_targets: None,
        if_cost: None,
        random: None,
        slot: 0,
        selector,
        min: 1,
        max: 1,
    }])
}

// ---------------------------------------------------------------------------------------------
// Upkeep and counter keywords
// ---------------------------------------------------------------------------------------------

// CR 702.24
// CR 702.24a
// CR 702.24b
/// CUMULATIVE UPKEEP [cost] (CR 702.24), parameter `cost` (required): k0 TRIGGERED at the
/// beginning of your upkeep, intervening if (CR 603.4) "this permanent is on the battlefield"
/// (`COMPARE GE COUNT({"zones":["BATTLEFIELD"]} SAME_AS SELF) 1`). Effect: `PUT_COUNTERS{S,
/// "age", 1}`, then `UNLESS{payer: CONTROLLER, cost: [cost], costTimes: age counters on S,
/// body: [SACRIFICE S]}`. Each instance triggers separately and counts the total
/// age counters (CR 702.24b): Independent.
const CUMULATIVE_UPKEEP: KeywordMacro = KeywordMacro {
    id: "CUMULATIVE_UPKEEP",
    name: "Cumulative Upkeep",
    cr_ref: "702.24",
    cr_rules: &["702.24a", "702.24b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_cumulative_upkeep,
};

/// CR 702.24a.
fn expand_cumulative_upkeep(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let mut for_each_counter = unless_you_pay(cost, vec![sacrifice_self()]);
    if let Instruction::Unless { cost_times, .. } = &mut for_each_counter {
        *cost_times = Some(self_counters(AGE));
    }
    let t = triggered(
        a.base(0),
        your_upkeep(),
        Some(self_in(Zone::Battlefield)),
        vec![put_one_on_self(AGE), for_each_counter],
    );
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// CR 702.30
// CR 702.30a
/// ECHO [cost] (CR 702.30), parameter `cost` (required): k0 TRIGGERED at the beginning of your
/// upkeep, intervening if (CR 603.4) `COMPARE GE {"MEMORY":
/// "history.cameUnderControlSinceLastUpkeep"} 1` (seam gap 2). Effect: `UNLESS{payer:
/// CONTROLLER, cost: [cost], body: [SACRIFICE S]}`. Independent (CR 113.2c).
const ECHO: KeywordMacro = KeywordMacro {
    id: "ECHO",
    name: "Echo",
    cr_ref: "702.30",
    cr_rules: &["702.30a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_echo,
};

/// CR 702.30a.
fn expand_echo(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let t = triggered(
        a.base(0),
        your_upkeep(),
        Some(memory_flag(ECHO_FACT)),
        vec![unless_you_pay(cost, vec![sacrifice_self()])],
    );
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// CR 702.32
// CR 702.32a
/// FADING N (CR 702.32), parameter `n` (required): k0 REPLACEMENT enters with N "fade"
/// counters; k1 TRIGGERED at the beginning of your upkeep: `IF{cond: COMPARE GE {"ATTR":{S,
/// {"COUNTERS":"fade"}}} 1, then: [REMOVE_COUNTERS{S, "fade", 1}], else: [SACRIFICE S]}` ("remove
/// a fade counter; if you can't, sacrifice"). Independent (CR 113.2c).
const FADING: KeywordMacro = KeywordMacro {
    id: "FADING",
    name: "Fading",
    cr_ref: "702.32",
    cr_rules: &["702.32a"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_fading,
};

/// CR 702.32a.
fn expand_fading(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let remove_or_sacrifice = Instruction::If {
        cond: at_least(self_counters(FADE), 1),
        then: vec![remove_one_from_self(FADE)],
        otherwise: Some(vec![sacrifice_self()]),
    };
    Ok(expansion(vec![
        enters_with(a.base(0), FADE, n),
        AbilityAST::Triggered(triggered(
            a.base(1),
            your_upkeep(),
            None,
            vec![remove_or_sacrifice],
        )),
    ]))
}

// CR 702.63
// CR 702.63a
// CR 702.63b
// CR 702.63c
/// VANISHING [N] (CR 702.63), parameter `n` (optional; absent = vanishing without a number,
/// CR 702.63b): with `n`, k0 REPLACEMENT enters with N "time" counters; then TRIGGERED at the
/// beginning of your upkeep, intervening if (CR 603.4) `COMPARE GE {"ATTR":{S,{"COUNTERS":
/// "time"}}} 1`: `REMOVE_COUNTERS{S, "time", 1}`; then TRIGGERED on `COUNTERS_REMOVED` of S with
/// filters `{"kind":"time","remaining":0}` ("when the last time counter is removed"):
/// `[SACRIFICE S]`. Each instance works separately (CR 702.63c).
const VANISHING: KeywordMacro = KeywordMacro {
    id: "VANISHING",
    name: "Vanishing",
    cr_ref: "702.63",
    cr_rules: &["702.63a", "702.63b", "702.63c"],
    params: &[ParamSpec {
        name: N,
        kind: ParamKind::Count,
        required: false,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_vanishing,
};

/// CR 702.63a, 702.63b.
fn expand_vanishing(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = a.count(N)?.map(|n| checked_n(a, n)).transpose()?;
    let mut abilities = Vec::new();
    if let Some(n) = n {
        abilities.push(enters_with(a.base(0), TIME, n));
    }
    let k = abilities.len();
    abilities.push(AbilityAST::Triggered(triggered(
        a.base(k),
        your_upkeep(),
        Some(at_least(self_counters(TIME), 1)),
        vec![remove_one_from_self(TIME)],
    )));
    abilities.push(AbilityAST::Triggered(triggered(
        a.base(k + 1),
        last_counter_removed(TIME),
        None,
        vec![sacrifice_self()],
    )));
    Ok(expansion(abilities))
}

// CR 702.38
// CR 702.38a
// CR 702.38b
/// AMPLIFY N (CR 702.38), parameter `n` (required): k0 REPLACEMENT on `ENTERS` of S, `replaceWith
/// [CHOOSE{choice: {chooser: CONTROLLER, kind: OBJECTS, candidates: {"zones":["HAND"],"op":"AND",
/// "conditions":[OWNED_BY CONTROLLER, NOT SAME_AS S]}, min: 0, revealTo: ALL_PLAYERS}, store:
/// "amplify.revealed"}, MODIFY_EVENT {"counterKind":"+1/+1","counterCount":N,
/// "counterMultiplier":"amplify.revealed"}]` (N counters for each card revealed; "share a
/// creature type" is seam gap 4). Each instance works separately (CR 702.38b).
const AMPLIFY: KeywordMacro = KeywordMacro {
    id: "AMPLIFY",
    name: "Amplify",
    cr_ref: "702.38",
    cr_rules: &["702.38a", "702.38b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_amplify,
};

/// CR 702.38a.
fn expand_amplify(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    // CR 702.38a: "reveal any number of cards from your hand ... You can't reveal this card".
    let candidates = in_zone(
        Zone::Hand,
        PredicateAST::And(vec![
            owned_by_you(),
            PredicateAST::Not(Box::new(same_as_self())),
        ]),
    );
    let reveal = ReplacementOp::Choose {
        choice: Box::new(ChoiceSpec {
            chooser: controller(),
            kind: ChoiceKind::Objects,
            candidates: Some(ChoiceCandidates::Selector(candidates)),
            min: Some(literal(0)),
            max: None,
            up_to: None,
            hidden: None,
            random: None,
            reveal_to: Some(PlayerSelectorAST::Players(PlayerGroup::AllPlayers)),
            total: None,
        }),
        store: AMPLIFY_REVEALED.to_owned(),
    };
    let counters = counters_op(
        PLUS_ONE,
        n,
        vec![(
            COUNTER_MULTIPLIER,
            FilterValue::Name(AMPLIFY_REVEALED.to_owned()),
        )],
    );
    Ok(expansion(vec![self_replacement(
        a.base(0),
        EventKind::Enters,
        None,
        vec![reveal, counters],
    )]))
}

// CR 702.44
// CR 702.44a
// CR 702.44b
// CR 702.44d
/// SUNBURST (CR 702.44): k0 REPLACEMENT on `ENTERS` of S with filters `{"from":"STACK",
/// "resolving":true,"asCreature":true}` (CR 702.44b: only as a resolving spell),
/// `MODIFY_EVENT {"counterKind":"+1/+1","counterCount":1,"counterMultiplier":
/// "COLORS_SPENT_TO_CAST"}`; k1 the same with `"asCreature":false` and `"counterKind":"charge"`.
/// Each instance works separately (CR 702.44d).
const SUNBURST: KeywordMacro = KeywordMacro {
    id: "SUNBURST",
    name: "Sunburst",
    cr_ref: "702.44",
    cr_rules: &["702.44a", "702.44b", "702.44d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_sunburst,
};

/// CR 702.44a, 702.44b.
fn expand_sunburst(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let one = |n: usize, as_creature: bool, kind: &str| {
        self_replacement(
            a.base(n),
            EventKind::Enters,
            Some(filters(vec![
                ("from", FilterValue::Zone(Zone::Stack)),
                ("resolving", FilterValue::Bool(true)),
                ("asCreature", FilterValue::Bool(as_creature)),
            ])),
            vec![counters_op(
                kind,
                1,
                vec![(
                    COUNTER_MULTIPLIER,
                    FilterValue::Name(COLORS_SPENT.to_owned()),
                )],
            )],
        )
    };
    Ok(expansion(vec![
        one(0, true, PLUS_ONE),
        one(1, false, CHARGE),
    ]))
}

// CR 702.54
// CR 702.54a
// CR 702.54c
/// BLOODTHIRST N (CR 702.54), parameter `n` (required): k0 REPLACEMENT enters with N "+1/+1"
/// counters, its condition `COMPARE GE {"MEMORY":"history.opponentDealtDamageThisTurn"} 1`
/// (seam gap 2). Each instance applies separately (CR 702.54c).
const BLOODTHIRST: KeywordMacro = KeywordMacro {
    id: "BLOODTHIRST",
    name: "Bloodthirst",
    cr_ref: "702.54",
    cr_rules: &["702.54a", "702.54c"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_bloodthirst,
};

/// CR 702.54a.
fn expand_bloodthirst(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    Ok(expansion(vec![enters_with(
        with_condition(a.base(0), memory_flag(BLOODTHIRST_FACT)),
        PLUS_ONE,
        n,
    )]))
}

// CR 702.58
// CR 702.58a
// CR 702.58b
/// GRAFT N (CR 702.58), parameter `n` (required): k0 REPLACEMENT enters with N "+1/+1"
/// counters; k1 TRIGGERED on `ENTERS` with subject `{"op":"AND","conditions":[IS_CREATURE, NOT
/// SAME_AS S]}` ("another creature"), bind `{"object":"$graftCreature"}`, `optional: true`,
/// intervening if (CR 603.4) `COMPARE GE {"ATTR":{S,{"COUNTERS":"+1/+1"}}} 1`. Effect:
/// `MOVE_COUNTERS{from: S, to: {"ref":"BOUND","var":"$graftCreature"}, kind: "+1/+1", count: 1}`.
/// Each instance works separately (CR 702.58b).
const GRAFT: KeywordMacro = KeywordMacro {
    id: "GRAFT",
    name: "Graft",
    cr_ref: "702.58",
    cr_rules: &["702.58a", "702.58b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_graft,
};

/// CR 702.58a.
fn expand_graft(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let another_creature = filter_in(
        None,
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Not(Box::new(same_as_self())),
        ]),
    );
    let trigger = event(
        EventKind::Enters,
        another_creature,
        None,
        Some(BTreeMap::from([(OBJECT.to_owned(), GRAFT_VAR.to_owned())])),
    );
    let mut t = triggered(
        a.base(1),
        trigger,
        Some(at_least(self_counters(PLUS_ONE), 1)),
        vec![Instruction::MoveCounters {
            from: self_ref(),
            to: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                var: GRAFT_VAR.to_owned(),
            }),
            kind: PLUS_ONE.to_owned(),
            count: literal(1),
        }],
    );
    t.optional = Some(true);
    Ok(expansion(vec![
        enters_with(a.base(0), PLUS_ONE, n),
        AbilityAST::Triggered(t),
    ]))
}

// CR 702.26
// CR 702.26a
// CR 702.26p
/// PHASING (CR 702.26): k0 STATIC with one RULE `UNTAP_RULE` `{"keyword":"PHASING","objects":S,
/// "phasing":true}` (it modifies the rules of the untap step: phased-in permanents with phasing
/// the active player controls phase out, before untapping). The phased-out status rules
/// (CR 702.26b to 702.26n) are the engine's (seam gap 3). Redundant (CR 702.26p).
const PHASING: KeywordMacro = KeywordMacro {
    id: "PHASING",
    name: "Phasing",
    cr_ref: "702.26",
    cr_rules: &["702.26a", "702.26p"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_phasing,
};

/// CR 702.26a.
fn expand_phasing(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let rule = keyword_rule(
        a,
        RuleKind::UntapRule,
        None,
        &self_ref(),
        vec![("phasing", Value::Bool(true))],
    )?;
    Ok(expansion(vec![static_rules(a.base(0), vec![rule])]))
}

// ---------------------------------------------------------------------------------------------
// Activated keywords
// ---------------------------------------------------------------------------------------------

// CR 702.29
// CR 702.29a
// CR 702.29b
// CR 702.29e
// CR 702.29f
/// CYCLING [cost] (CR 702.29), parameters `cost` (required) and `quality` (optional; present =
/// typecycling, CR 702.29e): k0 ACTIVATED, `functionsIn: ["HAND"]` (it can be activated only
/// from a hand, though it exists in every zone, CR 702.29b), cost `[cost, DISCARD{selector: S,
/// count: 1}]`. Effect: `[DRAW{player: CONTROLLER, count: 1}]`; with `quality`,
/// `[SEARCH_LIBRARY{player: CONTROLLER, selector: quality (as given: the instruction already
/// searches the library), count: 1, toZone: HAND}, SHUFFLE{player: CONTROLLER}]`. A typecycling ability is a cycling ability (CR 702.29f): the
/// keyword id stays CYCLING. Independent (CR 113.2c).
const CYCLING: KeywordMacro = KeywordMacro {
    id: "CYCLING",
    name: "Cycling",
    cr_ref: "702.29",
    cr_rules: &["702.29a", "702.29b", "702.29e", "702.29f"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: QUALITY,
            kind: ParamKind::Quality,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_cycling,
};

/// CR 702.29a, 702.29e.
fn expand_cycling(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let effect = match a.selector(QUALITY)? {
        None => vec![Instruction::Draw {
            player: controller(),
            count: literal(1),
        }],
        Some(q) => search_to_hand(q),
    };
    Ok(expansion(vec![activated(
        base_in(a, 0, &[Zone::Hand]),
        vec![cost, discard_self()],
        None,
        effect,
    )]))
}

// CR 702.53
// CR 702.53a
// CR 702.53b
/// TRANSMUTE [cost] (CR 702.53), parameter `cost` (required): k0 ACTIVATED, `functionsIn:
/// ["HAND"]` (CR 702.53b), `timing: SORCERY`, cost `[cost, DISCARD{selector: S, count: 1}]`.
/// Effect: `[SEARCH_LIBRARY{player: CONTROLLER, selector: {"zones":["LIBRARY"],"pred":
/// "MANA_VALUE","cmp":"EQ","value":{"ATTR":{"ref":"SOURCE_LKI","attr":"MANA_VALUE"}}}, count: 1,
/// toZone: HAND}, SHUFFLE{player: CONTROLLER}]` (the discarded card's mana value). Independent.
const TRANSMUTE: KeywordMacro = KeywordMacro {
    id: "TRANSMUTE",
    name: "Transmute",
    cr_ref: "702.53",
    cr_rules: &["702.53a", "702.53b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_transmute,
};

/// CR 702.53a.
fn expand_transmute(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let same_mana_value = in_zone(
        Zone::Library,
        PredicateAST::ManaValue {
            cmp: Cmp::Eq,
            value: Box::new(ValueExpressionAST::Attr {
                reference: ReferenceAST::SourceLki,
                attr: ObjectAttr::ManaValue,
            }),
        },
    );
    Ok(expansion(vec![activated(
        base_in(a, 0, &[Zone::Hand]),
        vec![cost, discard_self()],
        Some(ActivationTiming::Sorcery),
        search_to_hand(same_mana_value),
    )]))
}

// CR 702.49
// CR 702.49a
/// NINJUTSU [cost] (CR 702.49), parameter `cost` (required): k0 ACTIVATED, `functionsIn:
/// ["HAND"]`, cost `[cost, REVEAL{selector: S}, RETURN_TO_HAND{selector: {"zones":
/// ["BATTLEFIELD"],"count":{"LITERAL":1},"op":"AND","conditions":[IS_CREATURE, ATTACKING,
/// CONTROLLED_BY CONTROLLER]}}]`. Effect: `[MOVE{objects: S, toZone: BATTLEFIELD, tapped:
/// true}]`. The host returns only unblocked attackers, remembers the defender and reveals the
/// source. The optional leader flag adds the command zone (CR 702.49a–d).
const NINJUTSU: KeywordMacro = KeywordMacro {
    id: "NINJUTSU",
    name: "Ninjutsu",
    cr_ref: "702.49",
    cr_rules: &["702.49a", "702.49b", "702.49c", "702.49d"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: "leader",
            kind: ParamKind::Flag,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_ninjutsu,
};

/// CR 702.49a, 702.49d.
fn expand_ninjutsu(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let zones: &[Zone] = if a.flag("leader")?.unwrap_or(false) {
        &[Zone::Hand, Zone::Command]
    } else {
        &[Zone::Hand]
    };
    let attacker = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: Some(Box::new(literal(1))),
        ordering: None,
        predicate: Some(Box::new(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Attacking,
            yours(),
        ]))),
    });
    let enter = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: self_ref(),
        to_zone: Zone::Battlefield,
        position: None,
        face_down: None,
        tapped: Some(true),
        under_control_of: None,
        transformed: None,
        choice: None,
    };
    Ok(expansion(vec![activated(
        base_in(a, 0, zones),
        vec![
            cost,
            CostAST::Reveal {
                selector: self_ref(),
            },
            CostAST::ReturnToHand { selector: attacker },
        ],
        None,
        vec![enter],
    )]))
}

// CR 702.57
// CR 702.57a
// CR 702.57b
/// FORECAST — [activated ability] (CR 702.57), parameter `ability` (required, one ACTIVATED
/// `AbilityAST` object; nearest kind `Instructions`): k0 that ACTIVATED ability with the
/// instance's base (`abilityId` `"<id>.k0"`), `functionsIn: ["HAND"]` (CR 702.57a), `timing:
/// YOUR_TURN` (the owner's turn; "only during upkeep" and the reveal are seam gap 6) and the
/// limit `{"perTurn":1}` appended (CR 702.57b: only once each turn); its own condition, if any,
/// is kept. An ability with a timing other than INSTANT, or not ACTIVATED, is `BadParam`.
/// Independent (CR 113.2c).
const FORECAST: KeywordMacro = KeywordMacro {
    id: "FORECAST",
    name: "Forecast",
    cr_ref: "702.57",
    cr_rules: &["702.57a", "702.57b"],
    params: &[ParamSpec {
        name: ABILITY,
        kind: ParamKind::Instructions,
        required: true,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_forecast,
};

/// CR 702.57a, 702.57b.
fn expand_forecast(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let raw = a.raw(ABILITY).ok_or_else(|| a.missing(ABILITY))?;
    // R12: the DSL's own strict, depth-bounded decoder, by reference.
    let ability = AbilityAST::deserialize(raw).map_err(|e| a.bad(ABILITY, e.to_string()))?;
    let AbilityAST::Activated(mut act) = ability else {
        return Err(a.bad(ABILITY, "must be an ACTIVATED ability"));
    };
    if !matches!(act.timing, None | Some(ActivationTiming::Instant)) {
        return Err(a.bad(
            ABILITY,
            "forecast fixes the timing: it must be absent or INSTANT",
        ));
    }
    let mut base = base_in(a, 0, &[Zone::Hand]);
    if let Some(c) = act.base.condition.take() {
        base = with_condition(base, c);
    }
    act.base = base;
    act.timing = Some(ActivationTiming::YourTurn);
    let once = ActivationLimit {
        group: None,
        per_turn: Some(1),
        per_game: None,
    };
    let mut limits = act.limits.take().unwrap_or_default();
    limits.push(once);
    act.limits = Some(limits);
    Ok(expansion(vec![AbilityAST::Activated(act)]))
}

// ---------------------------------------------------------------------------------------------
// Casting keywords
// ---------------------------------------------------------------------------------------------

// CR 702.37
// CR 702.37a
// CR 702.37b
// CR 702.37c
// CR 702.37d
// CR 702.37e
/// MORPH [cost] (CR 702.37), parameters `cost` (required, the morph cost) and `megamorph`
/// (optional flag, CR 702.37b): k0 STATIC [ALT_COST_GRANT `{cost: [PAY_MANA {3}], keyword,
/// objects: S, castFaceDown: true, faceDownProfile: "MORPH", specialAction: {"action":
/// "TURN_FACE_UP","cost":[cost],"from":["BATTLEFIELD"],"timing":"INSTANT","megamorph":
/// megamorph}}`] (cast face down for {3}, an alternative cost, CR 702.37c, 702.37d; turned face
/// up by the special action, CR 702.37e). With `megamorph: true`, k1 REPLACEMENT on
/// `TURNED_FACE_UP` of S, condition `COMPARE GE {"MEMORY":"costPaid.megamorph"} 1`,
/// `MODIFY_EVENT {"counterKind":"+1/+1","counterCount":1}`. Independent (CR 113.2c).
const MORPH: KeywordMacro = KeywordMacro {
    id: "MORPH",
    name: "Morph",
    cr_ref: "702.37",
    cr_rules: &["702.37a", "702.37b", "702.37c", "702.37d", "702.37e"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: MEGAMORPH,
            kind: ParamKind::Flag,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_morph,
};

/// CR 702.37a, 702.37b, 702.37c, 702.37e.
fn expand_morph(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let mega = a.flag(MEGAMORPH)?.unwrap_or(false);
    let three = ManaCostDSL::parse("{3}").map_err(|e| a.bad(COST, e.to_string()))?;
    let action = special_action(
        a,
        "TURN_FACE_UP",
        &cost,
        Zone::Battlefield,
        "INSTANT",
        vec![(MEGAMORPH, Value::Bool(mega))],
    )?;
    let grant = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        Some(vec![CostAST::PayMana { mana: three }]),
        &self_ref(),
        vec![
            ("castFaceDown", Value::Bool(true)),
            ("faceDownProfile", Value::String("MORPH".to_owned())),
            ("specialAction", action),
        ],
    )?;
    let mut abilities = vec![static_rules(a.base(0), vec![grant])];
    if mega {
        // CR 702.37b: "put a +1/+1 counter on it if its megamorph cost was paid to turn it face
        // up".
        abilities.push(self_replacement(
            with_condition(a.base(1), paid(MEGAMORPH)),
            EventKind::TurnedFaceUp,
            None,
            vec![counters_op(PLUS_ONE, 1, vec![])],
        ));
    }
    Ok(expansion(abilities))
}

// CR 702.47
// CR 702.47a
// CR 702.47b
/// SPLICE ONTO [quality] [cost] (CR 702.47), parameters `quality` and `cost` (both required):
/// k0 STATIC, `functionsIn: ["HAND"]`, with one RULE `ADDITIONAL_COST_REQUIRE` `{cost: [cost],
/// keyword, objects: the quality in STACK AND CONTROLLED_BY CONTROLLER (a [quality] spell you
/// cast), source: S, optional: true, reveal: true, gainsRulesText: true, oncePerSpell: true}`
/// (CR 702.47a; once per spell, CR 702.47b). The host offers the cost with each such spell and adds
/// the text and its targets. Independent (CR 113.2c).
const SPLICE: KeywordMacro = KeywordMacro {
    id: "SPLICE",
    name: "Splice",
    cr_ref: "702.47",
    cr_rules: &["702.47a", "702.47b"],
    params: &[QUALITY_PARAM, COST_PARAM],
    multiplicity: Multiplicity::Independent,
    expand: expand_splice,
};

/// CR 702.47a.
fn expand_splice(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let quality = quality_param(a)?;
    let cost = cost_param(a)?;
    let spells = quality_in(&quality, Zone::Stack, yours());
    let rule = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        Some(vec![cost]),
        &spells,
        vec![
            ("source", json(a, OBJECTS, &self_ref())?),
            ("optional", Value::Bool(true)),
            ("reveal", Value::Bool(true)),
            ("gainsRulesText", Value::Bool(true)),
            ("oncePerSpell", Value::Bool(true)),
        ],
    )?;
    Ok(expansion(vec![static_rules(
        base_in(a, 0, &[Zone::Hand]),
        vec![rule],
    )]))
}

// CR 702.48
// CR 702.48a
// CR 702.48b
// CR 702.48c
/// [Quality] OFFERING (CR 702.48), parameter `quality` (required): three STATIC abilities, each
/// `functionsIn: ["STACK"]`: k0 RULE `ADDITIONAL_COST_REQUIRE` `{cost: [SACRIFICE{selector: the
/// quality on the BATTLEFIELD AND CONTROLLED_BY CONTROLLER, count: 1}], keyword, objects: S,
/// optional: true}` (chosen at CR 601.2b, sacrificed at 601.2h, CR 702.48b); k1 with condition
/// "offering cost paid", RULE `COST_REDUCTION` `{keyword, objects: S, onlyWithAdditional:
/// "OFFERING", reduceBy: "SACRIFICED_MANA_COST"}` (CR 702.48c; seam gap 8); k2 with the same
/// condition, RULE `TIMING_PERMISSION` `{keyword, objects: S, action: "CAST", timing:
/// "INSTANT"}`. Independent (CR 113.2c).
const OFFERING: KeywordMacro = KeywordMacro {
    id: "OFFERING",
    name: "Offering",
    cr_ref: "702.48",
    cr_rules: &["702.48a", "702.48b", "702.48c"],
    params: &[QUALITY_PARAM],
    multiplicity: Multiplicity::Independent,
    expand: expand_offering,
};

/// CR 702.48a, 702.48c.
fn expand_offering(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let quality = quality_param(a)?;
    let sacrifice = CostAST::Sacrifice {
        selector: quality_in(&quality, Zone::Battlefield, yours()),
        count: literal(1),
    };
    let k0 = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        Some(vec![sacrifice]),
        &self_ref(),
        vec![("optional", Value::Bool(true))],
    )?;
    let k1 = keyword_rule(
        a,
        RuleKind::CostReduction,
        None,
        &self_ref(),
        vec![
            ("onlyWithAdditional", Value::String(a.keyword().to_owned())),
            ("reduceBy", Value::String("SACRIFICED_MANA_COST".to_owned())),
        ],
    )?;
    let k2 = keyword_rule(
        a,
        RuleKind::TimingPermission,
        None,
        &self_ref(),
        vec![
            ("action", Value::String("CAST".to_owned())),
            ("timing", Value::String("INSTANT".to_owned())),
        ],
    )?;
    let stack = [Zone::Stack];
    Ok(expansion(vec![
        static_rules(base_in(a, 0, &stack), vec![k0]),
        static_rules(
            with_condition(base_in(a, 1, &stack), paid(a.keyword())),
            vec![k1],
        ),
        static_rules(
            with_condition(base_in(a, 2, &stack), paid(a.keyword())),
            vec![k2],
        ),
    ]))
}

// CR 702.56
// CR 702.56a
// CR 702.56b
/// REPLICATE [cost] (CR 702.56), parameter `cost` (required): k0 STATIC, `functionsIn:
/// ["STACK"]`, RULE `ADDITIONAL_COST_REQUIRE` `{cost: [cost], keyword, objects: S, optional:
/// true, repeatable: true}` (any number of times); k1 TRIGGERED, `functionsIn: ["STACK"]`, on
/// `CAST` of S, intervening if "replicate cost paid", effect `[REPEAT{times: {"MEMORY":
/// "costPaid.replicate@<k0 id>"}, body: [COPY_SPELL_OR_ABILITY{objects: S, newTargets: true}]}]` (one
/// copy per payment). Each instance is paid separately (CR 702.56b; seam gap 9). Independent.
const REPLICATE: KeywordMacro = KeywordMacro {
    id: "REPLICATE",
    name: "Replicate",
    cr_ref: "702.56",
    cr_rules: &["702.56a", "702.56b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_replicate,
};

/// CR 702.56a.
fn expand_replicate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let key = format!("replicate@{}", a.ability_id(0));
    let times = ValueExpressionAST::Memory(format!("{COST_PAID_PREFIX}{key}"));
    let rule = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        Some(vec![cost]),
        &self_ref(),
        vec![
            ("optional", Value::Bool(true)),
            ("repeatable", Value::Bool(true)),
            ("costInstance", Value::String(key)),
        ],
    )?;
    let copies = triggered(
        base_in(a, 1, &[Zone::Stack]),
        self_event(EventKind::Cast, None),
        Some(at_least(times.clone(), 1)),
        vec![copy_self_times(times)],
    );
    Ok(expansion(vec![
        static_rules(base_in(a, 0, &[Zone::Stack]), vec![rule]),
        AbilityAST::Triggered(copies),
    ]))
}

// CR 702.61
// CR 702.61a
// CR 702.61b
// CR 702.61c
/// SPLIT SECOND (CR 702.61): k0 STATIC, `functionsIn: ["STACK"]`, with two RULE `PROHIBITION`s
/// `{keyword, objects: S, players: {"players":"ALL_PLAYERS"}, action: "CAST"}` and `{...,
/// action: "ACTIVATE", exceptManaAbilities: true}` (mana abilities, special actions and triggers
/// are untouched, CR 702.61b). Redundant (CR 702.61c).
const SPLIT_SECOND: KeywordMacro = KeywordMacro {
    id: "SPLIT_SECOND",
    name: "Split Second",
    cr_ref: "702.61",
    cr_rules: &["702.61a", "702.61b", "702.61c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_split_second,
};

/// CR 702.61a, 702.61b.
fn expand_split_second(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let players = json(
        a,
        OBJECTS,
        &PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
    )?;
    let no_cast = keyword_rule(
        a,
        RuleKind::Prohibition,
        None,
        &self_ref(),
        vec![
            ("players", players.clone()),
            ("action", Value::String("CAST".to_owned())),
        ],
    )?;
    let no_activate = keyword_rule(
        a,
        RuleKind::Prohibition,
        None,
        &self_ref(),
        vec![
            ("players", players),
            ("action", Value::String("ACTIVATE".to_owned())),
            ("exceptManaAbilities", Value::Bool(true)),
        ],
    )?;
    Ok(expansion(vec![static_rules(
        base_in(a, 0, &[Zone::Stack]),
        vec![no_cast, no_activate],
    )]))
}

// CR 702.50
// CR 702.50a
// CR 702.50b
/// EPIC (CR 702.50): two SPELL abilities (CR 702.50a). k0: `[CREATE_CONTINUOUS_EFFECT{effects:
/// [RULE PROHIBITION {keyword, objects: S, players: CONTROLLER, action: "CAST"}], duration:
/// PERMANENT}]` ("for the rest of the game, you can't cast spells"; copies are not cast,
/// CR 702.50b); k1: `[CREATE_DELAYED_TRIGGER{trigger: PHASE_STEP UPKEEP whose CONTROLLER, effect:
/// [COPY_SPELL_OR_ABILITY{objects: {"ref":"BOUND","var":"$epicSpell"}, newTargets: true}],
/// captures: {"$epicSpell": S}, oneShot: false}]` (each of your upkeeps; "except for its epic
/// ability" is done by the match host). Independent (CR 113.2c).
const EPIC: KeywordMacro = KeywordMacro {
    id: "EPIC",
    name: "Epic",
    cr_ref: "702.50",
    cr_rules: &["702.50a", "702.50b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_epic,
};

/// CR 702.50a.
fn expand_epic(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let no_spells = keyword_rule(
        a,
        RuleKind::Prohibition,
        None,
        &self_ref(),
        vec![
            ("players", json(a, OBJECTS, &controller())?),
            ("action", Value::String("CAST".to_owned())),
        ],
    )?;
    let k0 = Instruction::CreateContinuousEffect {
        effects: vec![StaticEffect::Rule(no_spells)],
        duration: DurationAST::Permanent,
        lock_affected_set: None,
    };
    let k1 = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: your_upkeep(),
        effect: vec![Instruction::CopySpellOrAbility {
            grants: None,
            for_each_target: None,
            objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                var: EPIC_VAR.to_owned(),
            }),
            new_targets: Some(true),
            copier: None,
            except: None,
        }],
        captures: Some(BTreeMap::from([(EPIC_VAR.to_owned(), self_ref())])),
        one_shot: false,
        this_turn: None,
        duration: None,
    };
    let spell = |n: usize, i: Instruction| {
        AbilityAST::Spell(SpellAbilityAST {
            base: a.base(n),
            targets: None,
            modes: None,
            effect: vec![i],
        })
    };
    Ok(expansion(vec![spell(0, k0), spell(1, k1)]))
}

// CR 702.62
// CR 702.62a
// CR 702.62b
// CR 702.62c
// CR 702.62d
/// SUSPEND N—[cost] (CR 702.62), parameters `n` and `cost` (both required): k0 STATIC,
/// `functionsIn: ["HAND"]`, RULE `ALT_COST_GRANT` `{keyword, objects: S, withoutMana: true,
/// specialAction: {"action":"SUSPEND","cost":[cost],"from":["HAND"],"timing":"INSTANT",
/// "ifCouldBeginToCast":true,"counterKind":"time","counterCount":N}}` (the PLOT shape; the cast
/// follows the alternative-cost rules, CR 702.62c, 702.62d); k1 TRIGGERED, `functionsIn:
/// ["EXILE"]`, at the beginning of your upkeep, intervening if "it has a time counter" (with the
/// zone: suspended, CR 702.62b): `REMOVE_COUNTERS{S, "time", 1}`; k2 TRIGGERED, `functionsIn:
/// ["EXILE"]`, on `COUNTERS_REMOVED` of S `{"kind":"time","remaining":0}`, intervening if "it is
/// in EXILE": `CAST_FROM{objects: S, withoutPaying: true}`; k3 STATIC with condition "suspend
/// cost paid", RULE `HASTE_AS_THOUGH` `{keyword, objects: S}` (the creature spell cast this way
/// gains haste). Independent (CR 113.2c).
///
/// With `countersOnly: true` and no other parameter it is the suspend that an effect gives a card
/// in exile: k0, the special action from the hand, is left out.
const SUSPEND: KeywordMacro = KeywordMacro {
    id: "SUSPEND",
    name: "Suspend",
    cr_ref: "702.62",
    cr_rules: &["702.62a", "702.62b", "702.62c", "702.62d"],
    params: &[
        N_PARAM,
        COST_PARAM,
        ParamSpec {
            name: "counterCountFromX",
            kind: ParamKind::Flag,
            required: false,
        },
        ParamSpec {
            name: COUNTERS_ONLY,
            kind: ParamKind::Flag,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_suspend,
};

/// The flag of [`SUSPEND`] without its special action. It stands in for the required parameters.
pub(super) const COUNTERS_ONLY: &str = "countersOnly";

/// CR 702.62a, 702.62b, 702.62d.
fn expand_suspend(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut abilities = Vec::new();
    if let Some(only) = a.flag(COUNTERS_ONLY)? {
        if !only
            || a.count(N)?.is_some()
            || a.cost(COST)?.is_some()
            || a.flag("counterCountFromX")?.is_some()
        {
            return Err(a.bad(COUNTERS_ONLY, "must be true and the only parameter"));
        }
    } else {
        abilities.push(suspend_action(a)?);
    }
    let tick = triggered(
        base_in(a, 1, &[Zone::Exile]),
        your_upkeep(),
        Some(at_least(self_counters(TIME), 1)),
        vec![remove_one_from_self(TIME)],
    );
    let mut cast = triggered(
        base_in(a, 2, &[Zone::Exile]),
        last_counter_removed(TIME),
        Some(self_in(Zone::Exile)),
        vec![Instruction::CastFrom {
            caster: None,
            max_spells: None,
            max_mana_value: None,
            offer: None,
            spell_filter: None,
            exile_on_graveyard: None,
            spend_as: None,
            lands: None,
            objects: self_ref(),
            without_paying: Some(true),
            alt_cost: None,
            alt_cost_keyword: None,
            additional_cost: None,
            transformed: None,
        }],
    );
    cast.optional = Some(true);
    let haste = keyword_rule(a, RuleKind::HasteAsThough, None, &self_ref(), vec![])?;
    abilities.extend([
        AbilityAST::Triggered(tick),
        AbilityAST::Triggered(cast),
        static_rules(with_condition(a.base(3), paid(a.keyword())), vec![haste]),
    ]);
    Ok(expansion(abilities))
}

/// The special action of [`SUSPEND`] (CR 702.62a).
fn suspend_action(a: &KeywordArgs<'_>) -> Result<AbilityAST, KeywordError> {
    let n = count_n(a)?;
    let cost = cost_param(a)?;
    // CR 107.3, 702.62a. For a variable count, n is the
    // positive lower bound on the same X paid in the mana cost.
    let count = if a.flag("counterCountFromX")? == Some(true) {
        use fineprint_dsl::mana::{ManaSymbol, Variable};
        if !matches!(&cost, CostAST::PayMana { mana }
            if mana.symbols().contains(&ManaSymbol::Variable(Variable::X)))
        {
            return Err(a.bad(COST, "a variable time count requires an X mana cost"));
        }
        Value::String("X".into())
    } else {
        Value::from(n)
    };
    let mut values = vec![
        ("ifCouldBeginToCast", Value::Bool(true)),
        (COUNTER_KIND, Value::String(TIME.to_owned())),
        (COUNTER_COUNT, count),
    ];
    if a.flag("counterCountFromX")? == Some(true) {
        values.push(("minimumX", Value::from(n)));
    }
    let action = special_action(a, "SUSPEND", &cost, Zone::Hand, "INSTANT", values)?;
    let grant = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        None,
        &self_ref(),
        vec![
            ("withoutMana", Value::Bool(true)),
            ("specialAction", action),
        ],
    )?;
    Ok(static_rules(base_in(a, 0, &[Zone::Hand]), vec![grant]))
}

// ---------------------------------------------------------------------------------------------
// Graveyard, stack and zone-change triggers
// ---------------------------------------------------------------------------------------------

// CR 702.46
// CR 702.46a
// CR 702.46b
/// SOULSHIFT N (CR 702.46), parameter `n` (required): k0 TRIGGERED on `DIES` of S (CR 603.10a),
/// `optional: true`, target slot 0 (min 1, max 1) `{"zones":["GRAVEYARD"],"op":"AND",
/// "conditions":[HAS_SUBTYPE Spirit, MANA_VALUE LE N, OWNED_BY CONTROLLER]}`. Effect:
/// `[MOVE{objects: TARGET 0, toZone: HAND}]`. Each instance triggers separately (CR 702.46b).
const SOULSHIFT: KeywordMacro = KeywordMacro {
    id: "SOULSHIFT",
    name: "Soulshift",
    cr_ref: "702.46",
    cr_rules: &["702.46a", "702.46b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_soulshift,
};

/// CR 702.46a.
fn expand_soulshift(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let spirit = in_zone(
        Zone::Graveyard,
        PredicateAST::And(vec![
            PredicateAST::HasSubtype {
                value: WordRef::Name("Spirit".to_owned()),
            },
            PredicateAST::ManaValue {
                cmp: Cmp::Le,
                value: Box::new(literal(n)),
            },
            owned_by_you(),
        ]),
    );
    let mut t = triggered(
        a.base(0),
        self_event(EventKind::Dies, None),
        None,
        vec![move_to(target0(), Zone::Hand)],
    );
    t.optional = Some(true);
    t.targets = one_target(spirit);
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// CR 702.55
// CR 702.55a
// CR 702.55b
/// HAUNT (CR 702.55): k0 TRIGGERED on `DIES` of S (a permanent); k1 TRIGGERED on `ZONE_CHANGE`
/// of S with filters `{"from":"STACK","to":"GRAVEYARD","resolving":true}` (an instant or sorcery
/// spell), with `functionsIn: ["GRAVEYARD"]`, where the card is once it has triggered. Both
/// target slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}`;
/// effect `[MOVE{objects: S, toZone: EXILE}, REMEMBER{key: "haunt.haunted", into: LINKED,
/// objects: TARGET 0}]` (the card haunts the target, CR 702.55b). Triggers from exile that
/// refer to the haunted creature (CR 702.55c) are seam gap 11. Independent (CR 113.2c).
const HAUNT: KeywordMacro = KeywordMacro {
    id: "HAUNT",
    name: "Haunt",
    cr_ref: "702.55",
    cr_rules: &["702.55a", "702.55b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_haunt,
};

/// CR 702.55a, 702.55b.
fn expand_haunt(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let haunt = |n: usize, trigger: Trigger| {
        let mut t = triggered(
            a.base(n),
            trigger,
            None,
            vec![
                move_to(self_ref(), Zone::Exile),
                Instruction::Remember {
                    key: HAUNTED.to_owned(),
                    into: MemoryStore::Linked,
                    source: RememberSource::Objects(target0()),
                },
            ],
        );
        t.targets = one_target(in_zone(Zone::Battlefield, PredicateAST::IsCreature));
        AbilityAST::Triggered(t)
    };
    let mut spell = haunt(
        1,
        self_event(EventKind::ZoneChange, Some(resolving_to_graveyard())),
    );
    if let AbilityAST::Triggered(t) = &mut spell {
        t.base.functions_in = Some(vec![Zone::Graveyard]);
    }
    Ok(expansion(vec![
        haunt(0, self_event(EventKind::Dies, None)),
        spell,
    ]))
}

// CR 702.52
// CR 702.52a
// CR 702.52b
/// DREDGE N (CR 702.52), parameter `n` (required): k0 REPLACEMENT, `functionsIn: ["GRAVEYARD"]`,
/// condition `COMPARE GE {"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIBRARY_SIZE"}} N`
/// (CR 702.52b), `optional: true`, matching `{"event":"DRAWN","affected":{"ref":"CONTROLLER"}}`,
/// `replaceWith [INSTEAD [MILL{player: CONTROLLER, count: N}, MOVE{objects: S, toZone:
/// HAND}]]`. Independent (CR 113.2c).
const DREDGE: KeywordMacro = KeywordMacro {
    id: "DREDGE",
    name: "Dredge",
    cr_ref: "702.52",
    cr_rules: &["702.52a", "702.52b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_dredge,
};

/// CR 702.52a, 702.52b.
fn expand_dredge(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let library = ValueExpressionAST::PlayerAttr {
        reference: ReferenceAST::Controller,
        attr: PlayerAttr::LibrarySize,
    };
    Ok(expansion(vec![AbilityAST::Replacement(
        ReplacementAbilityAST {
            base: with_condition(base_in(a, 0, &[Zone::Graveyard]), at_least(library, n)),
            is_self_replacement: None,
            tier_hint: None,
            matcher: ReplacementMatch {
                event: EventKind::Drawn,
                filters: None,
                affected: EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller)),
            },
            replace_with: vec![ReplacementOp::Instead {
                instructions: vec![
                    Instruction::Mill {
                        player: controller(),
                        count: literal(n),
                    },
                    move_to(self_ref(), Zone::Hand),
                ],
            }],
            optional: Some(true),
            overrides_614_5: None,
            shield: None,
        },
    )]))
}

// CR 702.59
// CR 702.59a
/// RECOVER [cost] (CR 702.59), parameter `cost` (required): k0 TRIGGERED, `functionsIn:
/// ["GRAVEYARD"]`, on `DIES` with subject `{"op":"AND","conditions":[IS_CREATURE, OWNED_BY
/// CONTROLLER]}` ("a creature is put into your graveyard from the battlefield"). Effect:
/// `[UNLESS{payer: CONTROLLER, cost: [cost], body: [MOVE{S, EXILE}]}, IF{cond: S is in the
/// GRAVEYARD, then: [MOVE{S, HAND}]}]` (paid: still in the graveyard, so returned; not paid:
/// exiled). Independent (CR 113.2c).
const RECOVER: KeywordMacro = KeywordMacro {
    id: "RECOVER",
    name: "Recover",
    cr_ref: "702.59",
    cr_rules: &["702.59a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_recover,
};

/// CR 702.59a.
fn expand_recover(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let your_creature = filter_in(
        None,
        PredicateAST::And(vec![PredicateAST::IsCreature, owned_by_you()]),
    );
    let t = triggered(
        base_in(a, 0, &[Zone::Graveyard]),
        event(EventKind::Dies, your_creature, None, None),
        None,
        vec![
            unless_you_pay(cost, vec![move_to(self_ref(), Zone::Exile)]),
            Instruction::If {
                cond: self_in(Zone::Graveyard),
                then: vec![move_to(self_ref(), Zone::Hand)],
                otherwise: None,
            },
        ],
    );
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// CR 702.60
// CR 702.60a
// CR 702.60b
/// RIPPLE N (CR 702.60), parameter `n` (required): k0 TRIGGERED, `functionsIn: ["STACK"]`, on
/// `CAST` of S, `optional: true` ("you may reveal"). Effect, with `R` = `SAME_AS {"ref":
/// "REMEMBERED","key":"ripple.revealed"}`: `REMEMBER{key: "ripple.revealed", into: MEMORY,
/// objects: {"zones":["LIBRARY"],"count":{"LITERAL":N},"ordering":{"by":"ZONE_POSITION",
/// "direction":"ASC"},"pred":"OWNED_BY","player":CONTROLLER}}` (the top N, or all if fewer),
/// `REVEAL{objects: {"ref":"REMEMBERED","key":"ripple.revealed"}}`, `CAST_FROM{objects:
/// {"zones":["LIBRARY"]} R, withoutPaying: true}` ("with the same name" is seam gap 12),
/// `MOVE{objects: {"zones":["LIBRARY"]} R, toZone: LIBRARY, position: BOTTOM}`. Each instance
/// triggers separately (CR 702.60b).
const RIPPLE: KeywordMacro = KeywordMacro {
    id: "RIPPLE",
    name: "Ripple",
    cr_ref: "702.60",
    cr_rules: &["702.60a", "702.60b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_ripple,
};

/// CR 702.60a.
fn expand_ripple(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let top_n = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Library]),
        count: Some(Box::new(literal(n))),
        ordering: Some(Ordering {
            by: OrderKey::ZonePosition,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(owned_by_you())),
    });
    let revealed_in_library = || in_zone(Zone::Library, remembered(RIPPLE_REVEALED));
    let effect = vec![
        Instruction::Remember {
            key: RIPPLE_REVEALED.to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Objects(top_n),
        },
        Instruction::Reveal {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered {
                key: RIPPLE_REVEALED.to_owned(),
            }),
            to: None,
            choice: None,
        },
        Instruction::CastFrom {
            caster: None,
            max_spells: None,
            max_mana_value: None,
            offer: None,
            spell_filter: None,
            exile_on_graveyard: None,
            spend_as: None,
            lands: None,
            objects: revealed_in_library(),
            without_paying: Some(true),
            alt_cost: None,
            alt_cost_keyword: None,
            additional_cost: None,
            transformed: None,
        },
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: revealed_in_library(),
            to_zone: Zone::Library,
            position: Some(Position::Bottom),
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        },
    ];
    let mut t = triggered(
        base_in(a, 0, &[Zone::Stack]),
        self_event(EventKind::Cast, None),
        None,
        effect,
    );
    t.optional = Some(true);
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}
