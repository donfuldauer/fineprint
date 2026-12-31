// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_d (REQ-DSL-014, SRS 14.7): the keyword macros of CR 702.137 to 702.171
//! (spectacle, companion, mutate, encore, boast, demonstrate, daybound and nightbound, decayed,
//! cleave, remade, reconfigure, enlist, read ahead, ravenous, space sculptor, prototype,
//! living metal, More Than Meets the Eye, Arm Reinforcements, backup, craft, disguise, solved and
//! saddle; visit, CR 702.159, is deferred). Each expands into generic nodes only: STATIC
//! abilities with RULE or CHAR effects, TRIGGERED, ACTIVATED and REPLACEMENT abilities. No macro
//! sets a [`KeywordFacts`] flag. Expansion shapes, parameter keys and the seam gaps are listed
//! in `docs/DECISIONS.md`, "#76 FP-074 — Keyword macros R4".
//!
//! # Conventions of the generated nodes
//!
//! - Every RULE effect carries `"keyword": <ID>` and `"objects": {"ref":"SELF"}`, as in the #72
//!   cost family; an alternative cost is `ALT_COST_GRANT` with the typed `cost` member.
//! - "Its [keyword] cost was paid" is `COMPARE GE {"MEMORY":"costPaid.<key>"} {"LITERAL":1}`,
//!   `<key>` the lowercase keyword id (the #72 key of `record_spell_history`).
//! - A zone restriction of the CR text ("functions on the stack", "while in a graveyard") is the
//!   generated ability's own `functionsIn`.
//! - "This permanent is/has ..." on SELF is `COMPARE GE {"COUNT":{"zones":["BATTLEFIELD"],"op":
//!   "AND","conditions":[SAME_AS SELF, P]}} {"LITERAL":1}`.
//! - The `cost` parameter is one CostAST object (a non-empty CostAST array is accepted too, as
//!   in the #72 family); `n` is an integer from 1 to 2^53 - 1.

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationLimit, ActivationTiming, Affected,
    CharacteristicEffect, CostAST, EventKind, EventMatcher, EventSubject, FilterValue, Layer,
    Modification, PtValue, ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind,
    RuleModification, StaticAbilityAST, StaticEffect, StepId, TargetSlotAST, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{
    DesignationValue, DurationAST, Instruction, NativeEffectAST, TokenSource,
};
use fineprint_dsl::expr::{
    Cmp, HistoryQuery, ObjectAttr, ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST,
    ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef, Zone,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The ids of the macros registered by [`register_ext_d`], ascending (REQ-DSL-014).
pub const EXT_D_IDS: &[&str] = &[
    ARM_REINFORCEMENTS.id,
    BACKUP.id,
    BOAST.id,
    CLEAVE.id,
    COMPANION.id,
    CRAFT.id,
    DAYBOUND_AND_NIGHTBOUND.id,
    DECAYED.id,
    DEMONSTRATE.id,
    DISGUISE.id,
    ENCORE.id,
    ENLIST.id,
    LIVING_METAL.id,
    MORE_THAN_MEETS_THE_EYE.id,
    MUTATE.id,
    PROTOTYPE.id,
    RAVENOUS.id,
    READ_AHEAD.id,
    RECONFIGURE.id,
    REMADE.id,
    SADDLE.id,
    SOLVED.id,
    SPACE_SCULPTOR.id,
    SPECTACLE.id,
];

/// Registers the twenty-four ext_d keyword macros (CR 702.137 to 702.171, REQ-DSL-014) on `r`;
/// it composes with the other families in any order (no family shares an id with it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_ext_d(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        ARM_REINFORCEMENTS,
        BACKUP,
        BOAST,
        CLEAVE,
        COMPANION,
        CRAFT,
        DAYBOUND_AND_NIGHTBOUND,
        DECAYED,
        DEMONSTRATE,
        DISGUISE,
        ENCORE,
        ENLIST,
        LIVING_METAL,
        MORE_THAN_MEETS_THE_EYE,
        MUTATE,
        PROTOTYPE,
        RAVENOUS,
        READ_AHEAD,
        RECONFIGURE,
        REMADE,
        SADDLE,
        SOLVED,
        SPACE_SCULPTOR,
        SPECTACLE,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key, counter and variable names
// ---------------------------------------------------------------------------------------------

/// The cost parameter (one CostAST, or a non-empty CostAST array).
const COST: &str = "cost";
/// The count parameter of backup and saddle.
const N: &str = "n";
/// The companion condition parameter (a non-empty string).
const CONDITION: &str = "condition";
/// The boast effect parameter (a non-empty array of instructions).
const EFFECT: &str = "effect";
/// The ability parameter of backup and solved (one AbilityAST).
const ABILITY: &str = "ability";
/// The prototype power parameter.
const POWER: &str = "power";
/// The prototype toughness parameter.
const TOUGHNESS: &str = "toughness";
/// The craft materials parameter (a quality list).
const MATERIALS: &str = "materials";
/// The RULE member naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE member naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The memory key prefix of "the [keyword] cost was paid" counts (#72).
const COST_PAID_PREFIX: &str = "costPaid.";
/// The reserved event field naming the event's subject object (trigger detection's bindings).
const OBJECT: &str = "object";
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";
/// The loyalty counter kind.
const LOYALTY: &str = "loyalty";
/// The lore counter kind.
const LORE: &str = "lore";
/// The largest count: the DSL's integer bound, 2^53 - 1.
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

/// Only the required cost parameter.
const COST_ONLY: &[ParamSpec] = &[COST_PARAM];

/// The required `n` parameter.
const N_PARAM: ParamSpec = ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
};

// ---------------------------------------------------------------------------------------------
// Parameter decoding (R12: never a panic)
// ---------------------------------------------------------------------------------------------

/// The required cost parameter: one CostAST object or a non-empty CostAST array (X stays
/// unevaluated, CR 107.3a).
fn cost_param(a: &KeywordArgs<'_>) -> Result<Vec<CostAST>, KeywordError> {
    match a.raw(COST) {
        None => Err(a.missing(COST)),
        Some(Value::Array(_)) => a.cost_list(COST)?.ok_or_else(|| a.missing(COST)),
        Some(_) => Ok(vec![a.cost(COST)?.ok_or_else(|| a.missing(COST))?]),
    }
}

/// The required count parameter `name`: an integer from `min` to 2^53 - 1.
fn count_param(a: &KeywordArgs<'_>, name: &str, min: u64) -> Result<i64, KeywordError> {
    let n = a.count(name)?.ok_or_else(|| a.missing(name))?;
    if n < min {
        return Err(a.bad(name, format!("must be at least {min}")));
    }
    if n > MAX_N {
        return Err(a.bad(name, "must be at most 2^53 - 1"));
    }
    i64::try_from(n).map_err(|e| a.bad(name, e.to_string()))
}

/// Parameter `n` (required): an integer from 1 to 2^53 - 1.
fn count_n(a: &KeywordArgs<'_>) -> Result<i64, KeywordError> {
    count_param(a, N, 1)
}

/// The required string parameter `name`: non-empty, no Unicode noncharacter.
fn name_param(a: &KeywordArgs<'_>, name: &str) -> Result<String, KeywordError> {
    match a.raw(name) {
        None => Err(a.missing(name)),
        Some(Value::String(s)) if !s.is_empty() => {
            to_canonical_vec(s).map_err(|e| a.bad(name, e.to_string()))?;
            Ok(s.clone())
        }
        Some(_) => Err(a.bad(name, "must be a non-empty string")),
    }
}

/// Decodes `v` (part of parameter `name`) with the DSL's strict, depth-bounded decoder.
fn decode<T: for<'de> Deserialize<'de>>(
    a: &KeywordArgs<'_>,
    name: &str,
    v: &Value,
) -> Result<T, KeywordError> {
    T::deserialize(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The required instruction-list parameter `name`: a non-empty array of Instruction objects.
fn instructions_param(a: &KeywordArgs<'_>, name: &str) -> Result<Vec<Instruction>, KeywordError> {
    match a.raw(name) {
        None => Err(a.missing(name)),
        Some(Value::Array(items)) if !items.is_empty() => {
            items.iter().map(|i| decode(a, name, i)).collect()
        }
        Some(Value::Array(_)) => Err(a.bad(name, "must not be empty")),
        Some(_) => Err(a.bad(name, "must be a non-empty array of instructions")),
    }
}

/// The ability parameter `name` (if present): one AbilityAST object, not a SPELL ability (a
/// keyword that wraps an ability gives a permanent's static, triggered or activated ability).
fn ability_param(a: &KeywordArgs<'_>, name: &str) -> Result<Option<AbilityAST>, KeywordError> {
    let Some(v) = a.raw(name) else {
        return Ok(None);
    };
    let ability: AbilityAST = decode(a, name, v)?;
    if matches!(ability, AbilityAST::Spell(_)) {
        return Err(a.bad(name, "must not be a SPELL ability"));
    }
    Ok(Some(ability))
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// `{"ref": r}` as an object selector.
const fn reference(r: ReferenceAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(r)
}

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    reference(ReferenceAST::SelfRef)
}

/// `{"ref":"TARGET","slot":0}`.
const fn target0() -> ObjectSelectorAST {
    reference(ReferenceAST::Target { slot: 0 })
}

/// `{"ref":"BOUND","var": var}`.
fn bound(var: &str) -> ReferenceAST {
    ReferenceAST::Bound {
        var: var.to_owned(),
    }
}

/// `{"ref":"REMEMBERED","key": key}`.
fn remembered(key: &str) -> ReferenceAST {
    ReferenceAST::Remembered {
        key: key.to_owned(),
    }
}

/// `{"ref":"CONTROLLER"}` as a player selector.
const fn controller() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

/// `CONTROLLED_BY {"ref":"CONTROLLER"}`: "you control".
const fn yours() -> PredicateAST {
    PredicateAST::ControlledBy {
        player: controller(),
    }
}

/// `NOT p`.
fn not(p: PredicateAST) -> PredicateAST {
    PredicateAST::Not(Box::new(p))
}

/// `SAME_AS {"ref":"SELF"}`.
const fn same_as_self() -> PredicateAST {
    PredicateAST::SameAs {
        reference: ReferenceAST::SelfRef,
    }
}

/// A filter selector over `zones` and `predicate`.
fn filter_in(zones: Vec<Zone>, predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(zones),
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A filter selector over the battlefield with `predicate`.
fn on_battlefield(predicate: PredicateAST) -> ObjectSelectorAST {
    filter_in(vec![Zone::Battlefield], predicate)
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `COMPARE cmp lhs rhs`.
fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// "At least one object `selector` selects": `COMPARE GE {"COUNT": selector} 1`.
fn exists(selector: ObjectSelectorAST) -> PredicateAST {
    compare(
        Cmp::Ge,
        ValueExpressionAST::Count(Box::new(selector)),
        literal(1),
    )
}

/// "This permanent is/has `p`": `COMPARE GE COUNT({"zones":["BATTLEFIELD"],"op":"AND",
/// "conditions":[SAME_AS SELF, p]}) 1`.
fn self_has(p: PredicateAST) -> PredicateAST {
    exists(on_battlefield(PredicateAST::And(vec![same_as_self(), p])))
}

/// `HAS_DESIGNATION kind`.
fn designation(kind: &str) -> PredicateAST {
    PredicateAST::HasDesignation {
        kind: kind.to_owned(),
    }
}

/// The lowercase key of a keyword id (the spell-history key, #72).
fn key_of(id: &str) -> String {
    id.to_ascii_lowercase()
}

/// "Its [keyword] cost was paid": `COMPARE GE {"MEMORY":"costPaid.<key>"} 1` (#72).
fn paid(id: &str) -> PredicateAST {
    compare(
        Cmp::Ge,
        ValueExpressionAST::Memory(format!("{COST_PAID_PREFIX}{}", key_of(id))),
        literal(1),
    )
}

/// `base` with `pred` added to its condition (an existing condition is kept: both must hold).
fn with_condition(mut base: AbilityBase, pred: PredicateAST) -> AbilityBase {
    base.condition = Some(match base.condition.take() {
        None => pred,
        Some(c) => PredicateAST::And(vec![c, pred]),
    });
    base
}

/// `base` functioning only in `zones` (CR 113.6).
fn functioning_in(mut base: AbilityBase, zones: Vec<Zone>) -> AbilityBase {
    base.functions_in = Some(zones);
    base
}

/// A RULE of `kind` for this keyword: `{"keyword": <ID>, "objects": SELF}` plus `extra`, with
/// the typed `cost` member when given.
fn keyword_rule(
    a: &KeywordArgs<'_>,
    kind: RuleKind,
    cost: Option<Vec<CostAST>>,
    extra: Vec<(&str, Value)>,
) -> Result<RuleModification, KeywordError> {
    let mut m = RuleModification::new(kind);
    m.cost = cost;
    m.params
        .insert(KEYWORD.to_owned(), Value::String(a.keyword().to_owned()));
    m.params
        .insert(OBJECTS.to_owned(), json(a, OBJECTS, &self_ref())?);
    for (k, v) in extra {
        m.params.insert(k.to_owned(), v);
    }
    Ok(m)
}

/// A STATIC ability with the single effect `effect`.
fn static_one(base: AbilityBase, effect: StaticEffect) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: vec![effect],
    })
}

/// A STATIC ability with `rule` as its single effect.
fn static_rule(base: AbilityBase, rule: RuleModification) -> AbilityAST {
    static_one(base, StaticEffect::Rule(rule))
}

/// A CHAR effect on `affected` in `layer`.
fn char_effect(
    layer: Layer,
    affected: ObjectSelectorAST,
    modification: Modification,
) -> StaticEffect {
    StaticEffect::Char(CharacteristicEffect {
        layer,
        affected: Affected::Selector(affected),
        modification,
        is_cda: None,
    })
}

/// `Value::String(s)`.
fn text(s: &str) -> Value {
    Value::String(s.to_owned())
}

/// A JSON array of strings.
fn strings(items: &[&str]) -> Value {
    Value::Array(items.iter().map(|s| text(s)).collect())
}

/// A modification `op` with the string-list member `key`.
fn modification_with(op: &str, key: &str, items: &[&str]) -> Modification {
    let mut m = Modification::new(op);
    m.params.insert(key.to_owned(), strings(items));
    m
}

/// "Gains `keyword`": a layer 6 `ADD_KEYWORD` modification.
fn add_keyword(keyword: &str) -> Modification {
    let mut m = Modification::new("ADD_KEYWORD");
    m.params.insert("keyword".to_owned(), text(keyword));
    m
}

/// An EVENT trigger on `kind` with `subject`, optional `filters` and `bind`.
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

/// The TRIGGERED ability `n`: no intervening if, not optional, no limit, targets or modes.
fn triggered(
    a: &KeywordArgs<'_>,
    n: usize,
    trigger: Trigger,
    effect: Vec<Instruction>,
) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base: a.base(n),
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    }
}

/// The ACTIVATED ability with `base`, `cost` and `effect`: instant timing, no limits,
/// restriction, targets or modes.
fn activated(
    base: AbilityBase,
    cost: Vec<CostAST>,
    effect: Vec<Instruction>,
) -> ActivatedAbilityAST {
    ActivatedAbilityAST {
        base,
        cost,
        timing: None,
        limits: None,
        activate_only_if: None,
        activation_price: None,
        activators: None,
        is_loyalty: None,
        targets: None,
        modes: None,
        effect,
    }
}

/// The REPLACEMENT ability with `base` matching `event` of SELF, replaced with `ops`.
fn self_replacement(base: AbilityBase, event: EventKind, ops: Vec<ReplacementOp>) -> AbilityAST {
    AbilityAST::Replacement(ReplacementAbilityAST {
        base,
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event,
            filters: None,
            affected: EventSubject::Object(self_ref()),
        },
        replace_with: ops,
        optional: None,
        overrides_614_5: None,
        shield: None,
    })
}

/// `MODIFY_EVENT{set}`.
fn modify_event(pairs: Vec<(&str, FilterValue)>) -> ReplacementOp {
    ReplacementOp::ModifyEvent {
        set: pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
    }
}

/// `FilterValue::Name(s)` for a fixed, valid name.
fn fname(s: &str) -> FilterValue {
    FilterValue::Name(s.to_owned())
}

/// An expansion of `abilities` with no facts.
fn expansion(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

/// A STATIC [ALT_COST_GRANT] with `base`, the `cost` parameter and `extra`.
fn alt_cost(
    a: &KeywordArgs<'_>,
    base: AbilityBase,
    extra: Vec<(&str, Value)>,
) -> Result<AbilityAST, KeywordError> {
    let cost = cost_param(a)?;
    Ok(static_rule(
        base,
        keyword_rule(a, RuleKind::AltCostGrant, Some(cost), extra)?,
    ))
}

/// `PAY_MANA{mana}` for a fixed mana cost text.
fn pay_mana(a: &KeywordArgs<'_>, mana: &str) -> Result<CostAST, KeywordError> {
    let mana = ManaCostDSL::parse(mana).map_err(|e| a.bad(COST, e.to_string()))?;
    Ok(CostAST::PayMana { mana })
}

/// A special-action description (CR 116): `{"action", "cost", "timing"}` plus `extra`.
fn special_action(
    a: &KeywordArgs<'_>,
    action: &str,
    cost: &[CostAST],
    timing: &str,
    extra: Vec<(&str, Value)>,
) -> Result<Value, KeywordError> {
    let mut m = Map::new();
    m.insert("action".to_owned(), text(action));
    m.insert(COST.to_owned(), json(a, COST, &cost)?);
    m.insert("timing".to_owned(), text(timing));
    for (k, v) in extra {
        m.insert(k.to_owned(), v);
    }
    Ok(Value::Object(m))
}

/// `SACRIFICE{player: CONTROLLER, selector, count}`.
fn sacrifice(selector: ObjectSelectorAST, count: ValueExpressionAST) -> Instruction {
    Instruction::Sacrifice {
        player: controller(),
        selector,
        count,
        choice: None,
    }
}

/// A one-shot `CREATE_DELAYED_TRIGGER` at the beginning of the next `step` of any player,
/// capturing `captured` as `var` (CR 603.7).
fn delayed_at(
    step: StepId,
    var: &str,
    captured: ObjectSelectorAST,
    effect: Vec<Instruction>,
) -> Instruction {
    Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::PhaseStep {
            step,
            whose: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
        },
        effect,
        captures: Some(BTreeMap::from([(var.to_owned(), captured)])),
        one_shot: true,
        this_turn: None,
        duration: None,
    }
}

/// `CREATE_CONTINUOUS_EFFECT{effects, duration}`.
fn continuous(effects: Vec<StaticEffect>, duration: DurationAST) -> Instruction {
    Instruction::CreateContinuousEffect {
        effects,
        duration,
        lock_affected_set: None,
    }
}

/// `{"MEMORY": key}`.
fn memory(key: &str) -> ValueExpressionAST {
    ValueExpressionAST::Memory(key.to_owned())
}

// ---------------------------------------------------------------------------------------------
// Alternative costs and cast modes
// ---------------------------------------------------------------------------------------------

// CR 702.137
// CR 702.137a
/// SPECTACLE [cost] (CR 702.137): k0 STATIC (`functionsIn` `["STACK"]`, condition `COMPARE GE
/// {"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"}}}} 1`) [ALT_COST_GRANT
/// `{cost}`].
const SPECTACLE: KeywordMacro = KeywordMacro {
    id: "SPECTACLE",
    name: "Spectacle",
    cr_ref: "702.137",
    cr_rules: &["702.137a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_spectacle,
};

/// CR 702.137a: "You may pay [cost] rather than pay this spell's mana cost if an opponent lost
/// life this turn"; a static ability that functions on the stack.
fn expand_spectacle(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let lost = ValueExpressionAST::History(Box::new(HistoryQuery::LifeLostThisTurn {
        player: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
    }));
    let base = with_condition(
        functioning_in(a.base(0), vec![Zone::Stack]),
        compare(Cmp::Ge, lost, literal(1)),
    );
    Ok(expansion(vec![alt_cost(a, base, vec![])?]))
}

// CR 702.140
// CR 702.140a
// CR 702.140c
/// MUTATE [cost] (CR 702.140): k0 STATIC (`functionsIn` `["STACK"]`) [ALT_COST_GRANT `{cost,
/// castMode: "MUTATE", target: {"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE,
/// NOT HAS_SUBTYPE Human, OWNED_BY {"ref":"OWNER"}]}}`]; k1 REPLACEMENT (condition "mutate
/// cost paid") on `ENTERS` of SELF: `INSTEAD [MUTATE_MERGE{objects: SELF, onto: TARGET 0}]`
/// (it merges with the target rather than entering).
const MUTATE: KeywordMacro = KeywordMacro {
    id: "MUTATE",
    name: "Mutate",
    cr_ref: "702.140",
    cr_rules: &["702.140a", "702.140c"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_mutate,
};

/// CR 702.140a, 702.140c.
fn expand_mutate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 702.140a: "targets a non-Human creature with the same owner as this spell".
    let target = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        not(PredicateAST::HasSubtype {
            value: WordRef::Name("Human".to_owned()),
        }),
        PredicateAST::OwnedBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Owner),
        },
    ]));
    let k0 = alt_cost(
        a,
        functioning_in(a.base(0), vec![Zone::Stack]),
        vec![
            ("castMode", text("MUTATE")),
            ("target", json(a, COST, &target)?),
        ],
    )?;
    // CR 702.140c: "it doesn't enter the battlefield. Rather, it merges with the target".
    let merge = Instruction::MutateMerge {
        objects: self_ref(),
        onto: target0(),
    };
    let k1 = self_replacement(
        with_condition(a.base(1), paid(a.keyword())),
        EventKind::Enters,
        vec![ReplacementOp::Instead {
            instructions: vec![merge],
        }],
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.148
// CR 702.148a
// CR 702.148b
/// CLEAVE [cost] (CR 702.148): k0 STATIC (`functionsIn` `["STACK"]`) [ALT_COST_GRANT `{cost}`];
/// k1 STATIC (`functionsIn` `["STACK"]`, condition "cleave cost paid") [CHAR layer `3` on SELF
/// `{"op":"REMOVE_BRACKETED_TEXT"}`] (a text-changing effect, CR 612).
const CLEAVE: KeywordMacro = KeywordMacro {
    id: "CLEAVE",
    name: "Cleave",
    cr_ref: "702.148",
    cr_rules: &["702.148a", "702.148b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_cleave,
};

/// CR 702.148a, 702.148b.
fn expand_cleave(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(a, functioning_in(a.base(0), vec![Zone::Stack]), vec![])?;
    // CR 702.148b: the second ability is a text-changing effect (layer 3, CR 613.1c).
    let k1 = static_one(
        with_condition(
            functioning_in(a.base(1), vec![Zone::Stack]),
            paid(a.keyword()),
        ),
        char_effect(
            Layer::L3,
            self_ref(),
            Modification::new("REMOVE_BRACKETED_TEXT"),
        ),
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.160
// CR 702.160a
/// PROTOTYPE [cost] power/toughness (CR 702.160), parameters `cost`, `power` and `toughness`
/// (required integers from 0 to 2^53 - 1): k0 STATIC [CAST_PERMISSION `{cost, castMode:
/// "PROTOTYPED", power, toughness}`] (cast with the alternative set of power, toughness and
/// mana cost; not an alternative cost).
const PROTOTYPE: KeywordMacro = KeywordMacro {
    id: "PROTOTYPE",
    name: "Prototype",
    cr_ref: "702.160",
    cr_rules: &["702.160a"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: POWER,
            kind: ParamKind::Count,
            required: true,
        },
        ParamSpec {
            name: TOUGHNESS,
            kind: ParamKind::Count,
            required: true,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_prototype,
};

/// CR 702.160a.
fn expand_prototype(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let power = count_param(a, POWER, 0)?;
    let toughness = count_param(a, TOUGHNESS, 0)?;
    let rule = keyword_rule(
        a,
        RuleKind::CastPermission,
        Some(cost),
        vec![
            ("castMode", text("PROTOTYPED")),
            (POWER, Value::from(power)),
            (TOUGHNESS, Value::from(toughness)),
        ],
    )?;
    Ok(expansion(vec![static_rule(a.base(0), rule)]))
}

// CR 702.162
// CR 702.162a
/// MORE THAN MEETS THE EYE [cost] (CR 702.162): k0 STATIC [ALT_COST_GRANT `{cost, castMode:
/// "CONVERTED"}`] (no `functionsIn`: any zone the spell may be cast from).
const MORE_THAN_MEETS_THE_EYE: KeywordMacro = KeywordMacro {
    id: "MORE_THAN_MEETS_THE_EYE",
    name: "More Than Meets the Eye",
    cr_ref: "702.162",
    cr_rules: &["702.162a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_more_than_meets_the_eye,
};

/// CR 702.162a: "You may cast this card converted by paying [cost] rather than its mana cost."
fn expand_more_than_meets_the_eye(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![alt_cost(
        a,
        a.base(0),
        vec![("castMode", text("CONVERTED"))],
    )?]))
}

// CR 702.168
// CR 702.168a
// CR 702.168b
// CR 702.168c
// CR 702.168d
/// DISGUISE [cost] (CR 702.168): k0 STATIC [ALT_COST_GRANT `{cost: [PAY_MANA {3}], faceDown:
/// true, profile: "DISGUISE", specialAction: {"action":"TURN_FACE_UP","cost": cost,"timing":
/// "ANY_PRIORITY","usesStack":false}}`] (cast face down as a 2/2 with ward {2}; turn face up
/// for the disguise cost as a special action).
const DISGUISE: KeywordMacro = KeywordMacro {
    id: "DISGUISE",
    name: "Disguise",
    cr_ref: "702.168",
    cr_rules: &["702.168a", "702.168b", "702.168c", "702.168d"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_disguise,
};

/// CR 702.168a, 702.168b, 702.168d.
fn expand_disguise(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let disguise_cost = cost_param(a)?;
    // CR 702.168d: turning it face up is a special action that doesn't use the stack.
    let action = special_action(
        a,
        "TURN_FACE_UP",
        &disguise_cost,
        "ANY_PRIORITY",
        vec![("usesStack", Value::Bool(false))],
    )?;
    // CR 702.168a, 702.168b: pay {3} rather than its mana cost, cast face down.
    let rule = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        Some(vec![pay_mana(a, "{3}")?]),
        vec![
            ("faceDown", Value::Bool(true)),
            ("profile", text("DISGUISE")),
            ("specialAction", action),
        ],
    )?;
    Ok(expansion(vec![static_rule(a.base(0), rule)]))
}

// CR 702.139
// CR 702.139a
// CR 702.139b
/// COMPANION—[condition] (CR 702.139), parameter `condition` (required non-empty string naming
/// the deck-building condition): k0 STATIC [ZONE_RULE `{condition, startingDeck:
/// "AFTER_SIDEBOARD", revealBeforeGame: true, specialAction: {"action":"PUT_INTO_HAND","cost":
/// [PAY_MANA {3}],"timing":"MAIN_PHASE_YOUR_TURN_STACK_EMPTY","from":"OUTSIDE_GAME","to":
/// "HAND","perGame":1,"usesStack":false}}`].
const COMPANION: KeywordMacro = KeywordMacro {
    id: "COMPANION",
    name: "Companion",
    cr_ref: "702.139",
    cr_rules: &["702.139a", "702.139b"],
    params: &[ParamSpec {
        name: CONDITION,
        kind: ParamKind::Name,
        required: true,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_companion,
};

/// CR 702.139a, 702.139b.
fn expand_companion(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let condition = name_param(a, CONDITION)?;
    // CR 702.139a: once during the game, during a main phase of your turn with an empty stack,
    // pay {3} and put that card into your hand; a special action (CR 116.2g).
    let action = special_action(
        a,
        "PUT_INTO_HAND",
        &[pay_mana(a, "{3}")?],
        "MAIN_PHASE_YOUR_TURN_STACK_EMPTY",
        vec![
            ("from", text("OUTSIDE_GAME")),
            ("to", text("HAND")),
            ("perGame", Value::from(1)),
            ("usesStack", Value::Bool(false)),
        ],
    )?;
    let rule = keyword_rule(
        a,
        RuleKind::ZoneRule,
        None,
        vec![
            (CONDITION, Value::String(condition)),
            // CR 702.139b: the starting deck is the deck after sideboard cards are set aside.
            ("startingDeck", text("AFTER_SIDEBOARD")),
            ("revealBeforeGame", Value::Bool(true)),
            ("specialAction", action),
        ],
    )?;
    Ok(expansion(vec![static_rule(a.base(0), rule)]))
}

// ---------------------------------------------------------------------------------------------
// Activated abilities
// ---------------------------------------------------------------------------------------------

// CR 702.141
// CR 702.141a
/// ENCORE [cost] (CR 702.141): k0 ACTIVATED (`functionsIn` `["GRAVEYARD"]`, timing `SORCERY`),
/// cost `[cost..., EXILE_FROM_ZONE{zone: GRAVEYARD, selector: SELF, count: 1}]`. Effect:
/// 1. `FOR_EACH{iterator: {"ref":"EACH_OPPONENT"}, bind: "$encoreOpponent", body:
///    [CREATE_COPY_TOKEN{of: {"ref":"SOURCE_LKI"}, except: {"attacksThisTurnIfAble":
///    {"ref":"BOUND","var":"$encoreOpponent"}, "rememberAs": "encore.tokens", "rememberAppend":
///    true}}]}`;
/// 2. `CREATE_CONTINUOUS_EFFECT{[CHAR 6 ADD_KEYWORD HASTE on REMEMBERED "encore.tokens"],
///    PERMANENT}`;
/// 3. a one-shot delayed trigger at the beginning of the next `END` step capturing them as
///    `$encoreTokens`: `SACRIFICE{player: CONTROLLER, selector: $encoreTokens, count:
///    COUNT($encoreTokens)}`.
const ENCORE: KeywordMacro = KeywordMacro {
    id: "ENCORE",
    name: "Encore",
    cr_ref: "702.141",
    cr_rules: &["702.141a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_encore,
};

/// The memory key under which encore's tokens are remembered.
const ENCORE_TOKENS_KEY: &str = "encore.tokens";

/// CR 702.141a.
fn expand_encore(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    // CR 702.141a: "[Cost], Exile this card from your graveyard".
    cost.push(CostAST::ExileFromZone {
        zone: Zone::Graveyard,
        selector: self_ref(),
        count: Some(literal(1)),
        min_total_mv: None,
    });
    let opponent = "$encoreOpponent";
    let except = BTreeMap::from([
        (
            "attacksThisTurnIfAble".to_owned(),
            json(a, COST, &reference(bound(opponent)))?,
        ),
        ("rememberAs".to_owned(), text(ENCORE_TOKENS_KEY)),
        ("rememberAppend".to_owned(), Value::Bool(true)),
    ]);
    // "For each opponent, create a token that's a copy of this card that attacks that opponent
    // this turn if able."
    let tokens = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(reference(ReferenceAST::EachOpponent)),
        bind: Some(opponent.to_owned()),
        body: vec![Instruction::CreateCopyToken {
            count: None,
            of: reference(ReferenceAST::SourceLki),
            except: Some(except),
        }],
    };
    let remembered_tokens = || reference(remembered(ENCORE_TOKENS_KEY));
    // "The tokens gain haste."
    let haste = continuous(
        vec![char_effect(
            Layer::L6,
            remembered_tokens(),
            add_keyword("HASTE"),
        )],
        DurationAST::Permanent,
    );
    // "Sacrifice them at the beginning of the next end step."
    let var = "$encoreTokens";
    let them = || reference(bound(var));
    let sac = delayed_at(
        StepId::End,
        var,
        remembered_tokens(),
        vec![sacrifice(
            them(),
            ValueExpressionAST::Count(Box::new(them())),
        )],
    );
    let mut k0 = activated(
        functioning_in(a.base(0), vec![Zone::Graveyard]),
        cost,
        vec![tokens, haste, sac],
    );
    // "Activate only as a sorcery."
    k0.timing = Some(ActivationTiming::Sorcery);
    Ok(expansion(vec![AbilityAST::Activated(k0)]))
}

// CR 702.142
// CR 702.142a
/// BOAST — [cost]: [effect] (CR 702.142), parameters `cost` and `effect` (a non-empty array of
/// instructions): k0 ACTIVATED `{cost, limits: [{"perTurn":1}], activateOnlyIf: SELF has the
/// designation "attackedThisTurn", effect}`.
const BOAST: KeywordMacro = KeywordMacro {
    id: "BOAST",
    name: "Boast",
    cr_ref: "702.142",
    cr_rules: &["702.142a"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: EFFECT,
            kind: ParamKind::Instructions,
            required: true,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_boast,
};

/// CR 702.142a: "Activate only if this creature attacked this turn and only once each turn."
fn expand_boast(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let effect = instructions_param(a, EFFECT)?;
    let mut k0 = activated(a.base(0), cost, effect);
    k0.limits = Some(vec![ActivationLimit {
        group: None,
        per_turn: Some(1),
        per_game: None,
    }]);
    k0.activate_only_if = Some(self_has(designation("attackedThisTurn")));
    Ok(expansion(vec![AbilityAST::Activated(k0)]))
}

// CR 702.151
// CR 702.151a
// CR 702.151b
/// RECONFIGURE [cost] (CR 702.151): k0 ACTIVATED (timing `SORCERY`) `{cost, target slot 0
/// {"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE, CONTROLLED_BY CONTROLLER, NOT
/// SAME_AS SELF]}, effect: [ATTACH{SELF, TARGET 0}]}`; k1 ACTIVATED (timing `SORCERY`,
/// `activateOnlyIf` ATTACHED) `{cost, effect: [NATIVE_EFFECT native.permanent.unattach
/// {objects: SELF}]}`; k2 STATIC (condition ATTACHED) [CHAR layer `4` on SELF
/// `{"op":"REMOVE_CARD_TYPES","cardTypes":["Creature"]}`], with ATTACHED = "SELF is attached
/// to a creature" (`COMPARE GE COUNT({"zones":["BATTLEFIELD"],"op":"AND","conditions":
/// [IS_CREATURE, SAME_AS {"ref":"ATTACHED_TO"}]}) 1`).
const RECONFIGURE: KeywordMacro = KeywordMacro {
    id: "RECONFIGURE",
    name: "Reconfigure",
    cr_ref: "702.151",
    cr_rules: &["702.151a", "702.151b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_reconfigure,
};

/// The native effect id of "unattach this permanent" (CR 702.151a; seam gap: not registered).
const UNATTACH_NATIVE: &str = "native.permanent.unattach";

/// CR 702.151a, 702.151b.
fn expand_reconfigure(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let attached = || {
        exists(on_battlefield(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::SameAs {
                reference: ReferenceAST::AttachedTo,
            },
        ])))
    };
    // "[Cost]: Attach this permanent to another target creature you control. Activate only as a
    // sorcery."
    let mut attach = activated(
        a.base(0),
        cost.clone(),
        vec![Instruction::Attach {
            objects: self_ref(),
            to: target0(),
        }],
    );
    attach.timing = Some(ActivationTiming::Sorcery);
    attach.targets = Some(vec![TargetSlotAST {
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
        selector: on_battlefield(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            yours(),
            not(same_as_self()),
        ])),
        min: 1,
        max: 1,
    }]);
    // "[Cost]: Unattach this permanent. Activate only if this permanent is attached to a creature
    // and only as a sorcery."
    let mut unattach_effect = NativeEffectAST::new(UNATTACH_NATIVE, 1);
    unattach_effect
        .params
        .insert(OBJECTS.to_owned(), json(a, OBJECTS, &self_ref())?);
    let mut unattach = activated(
        a.base(1),
        cost,
        vec![Instruction::NativeEffect(unattach_effect)],
    );
    unattach.timing = Some(ActivationTiming::Sorcery);
    unattach.activate_only_if = Some(attached());
    // CR 702.151b: attached to a creature, it stops being a creature (layer 4, CR 613.1d).
    let not_creature = static_one(
        with_condition(a.base(2), attached()),
        char_effect(
            Layer::L4,
            self_ref(),
            modification_with("REMOVE_CARD_TYPES", "cardTypes", &["Creature"]),
        ),
    );
    Ok(expansion(vec![
        AbilityAST::Activated(attach),
        AbilityAST::Activated(unattach),
        not_creature,
    ]))
}

// CR 702.167
// CR 702.167a
// CR 702.167b
/// CRAFT with [materials] [cost] (CR 702.167), parameters `cost` and `materials` (a non-empty
/// quality list, one object per entry): k0 ACTIVATED (`functionsIn` `["BATTLEFIELD"]`, timing
/// `SORCERY`), cost `[cost..., EXILE_FROM_ZONE{zone: BATTLEFIELD, selector: SELF, count: 1},
/// then per material EXILE_FROM_ZONE{zone: GRAVEYARD, selector: {"zones":["BATTLEFIELD",
/// "GRAVEYARD"],"op":"AND","conditions":[M, NOT SAME_AS SELF, {"op":"OR","conditions":
/// [CONTROLLED_BY CONTROLLER, OWNED_BY CONTROLLER]}]}, count: 1}]`. Effect: `MOVE{objects:
/// SELF, toZone: BATTLEFIELD, underControlOf: OWNER, transformed: true}`.
const CRAFT: KeywordMacro = KeywordMacro {
    id: "CRAFT",
    name: "Craft",
    cr_ref: "702.167",
    cr_rules: &["702.167a", "702.167b"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: MATERIALS,
            kind: ParamKind::QualityList,
            required: true,
        },
        ParamSpec {
            name: AT_LEAST,
            kind: ParamKind::Count,
            required: false,
        },
        ParamSpec {
            name: SHARING,
            kind: ParamKind::Count,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_craft,
};

/// The least number of objects of the only material of a CRAFT ability, "N or more". They are
/// counted by an announced X of at least this number (`World::x_law`).
pub(crate) const AT_LEAST: &str = "atLeast";

/// The number of objects of the only material of a CRAFT ability that share a card type.
const SHARING: &str = "sharingCardType";

/// The predicate of one material (CR 702.167b: a permanent you control or a card in your
/// graveyard): a filter keeps its predicate (no count or ordering; zones, if any, only
/// BATTLEFIELD and GRAVEYARD), a reference `r` becomes `SAME_AS r`.
fn material_predicate(
    a: &KeywordArgs<'_>,
    m: ObjectSelectorAST,
) -> Result<Option<PredicateAST>, KeywordError> {
    match m {
        ObjectSelectorAST::Ref(reference) => Ok(Some(PredicateAST::SameAs { reference })),
        ObjectSelectorAST::Filter(f) => {
            if f.count.is_some() || f.ordering.is_some() {
                return Err(a.bad(MATERIALS, "a material must not have a count or an ordering"));
            }
            if f.zones.as_ref().is_some_and(|zs| {
                zs.iter()
                    .any(|z| !matches!(z, Zone::Battlefield | Zone::Graveyard))
            }) {
                return Err(a.bad(
                    MATERIALS,
                    "a material may name only the BATTLEFIELD and GRAVEYARD zones",
                ));
            }
            Ok(f.predicate.map(|p| *p))
        }
    }
}

/// CR 702.167a, 702.167b.
fn expand_craft(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    let materials = a
        .quality_list(MATERIALS)?
        .ok_or_else(|| a.missing(MATERIALS))?;
    let number = match a.count(AT_LEAST)? {
        None => literal(1),
        Some(0) => return Err(a.bad(AT_LEAST, "must be at least 1")),
        Some(n) if n >= 1 << 53 => {
            return Err(a.bad(AT_LEAST, "must be at most 2^53 - 1"));
        }
        Some(_) if materials.len() != 1 => {
            return Err(a.bad(AT_LEAST, "needs exactly one material"));
        }
        Some(_) => {
            let text = json(a, COST, &cost)?.to_string();
            if text.contains("{X}") || text.contains("\"X\"") {
                return Err(a.bad(AT_LEAST, "the cost must not have an X of its own"));
            }
            ValueExpressionAST::X
        }
    };
    let sharing = a.count(SHARING)?;
    if sharing.is_some_and(|n| n < 2 || materials.len() != 1 || a.raw(AT_LEAST).is_some()) {
        return Err(a.bad(
            SHARING,
            "needs 2 or more objects of one material, without atLeast",
        ));
    }
    let number = match sharing {
        Some(n) => literal(i64::try_from(n).unwrap_or(i64::MAX)),
        None => number,
    };
    // CR 702.167a: "[Cost], Exile this permanent, Exile [materials] from among permanents you
    // control and/or cards in your graveyard".
    cost.push(CostAST::ExileFromZone {
        zone: Zone::Battlefield,
        selector: self_ref(),
        count: Some(literal(1)),
        min_total_mv: None,
    });
    for m in materials {
        let mut conditions: Vec<PredicateAST> = material_predicate(a, m)?.into_iter().collect();
        conditions.push(not(same_as_self()));
        conditions.push(PredicateAST::Or(vec![
            yours(),
            PredicateAST::OwnedBy {
                player: controller(),
            },
        ]));
        let exile = CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: filter_in(
                vec![Zone::Battlefield, Zone::Graveyard],
                PredicateAST::And(conditions),
            ),
            count: Some(number.clone()),
            min_total_mv: None,
        };
        cost.push(if sharing.is_some() {
            CostAST::Grouped {
                group: fineprint_dsl::ability::CostGroup::SharesCardType,
                cost: Box::new(exile),
            }
        } else {
            exile
        });
    }
    // "Return this card to the battlefield transformed under its owner's control."
    let back = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: self_ref(),
        to_zone: Zone::Battlefield,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: Some(PlayerSelectorAST::Ref(ReferenceAST::Owner)),
        transformed: Some(true),
        choice: None,
    };
    let mut k0 = activated(
        functioning_in(a.base(0), vec![Zone::Battlefield]),
        cost,
        vec![back],
    );
    // "Activate only as a sorcery."
    k0.timing = Some(ActivationTiming::Sorcery);
    Ok(expansion(vec![AbilityAST::Activated(k0)]))
}

// CR 702.171
// CR 702.171a
// CR 702.171b
/// SADDLE N (CR 702.171), parameter `n` (required count, at least 1): k0 ACTIVATED (timing
/// `SORCERY`, `activateOnlyIf` `COMPARE GE {"MEMORY":"saddle.tappedPower"} N`), cost
/// `[TAP_OBJECTS{selector: {"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE,
/// UNTAPPED, CONTROLLED_BY CONTROLLER, NOT SAME_AS SELF]}, count: "X"}]`. Effect:
/// `SET_DESIGNATION{kind: "saddled", value: true, to: SELF}`.
const SADDLE: KeywordMacro = KeywordMacro {
    id: "SADDLE",
    name: "Saddle",
    cr_ref: "702.171",
    cr_rules: &["702.171a", "702.171b"],
    params: &[N_PARAM],
    multiplicity: Multiplicity::Independent,
    expand: expand_saddle,
};

/// The memory key of the total power of the creatures tapped for saddle (as harmonize's, #72).
const SADDLE_POWER_KEY: &str = "saddle.tappedPower";

/// CR 702.171a, 702.171b.
fn expand_saddle(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    // CR 702.171a: "Tap any number of other untapped creatures you control with total power N
    // or greater".
    let others = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Untapped,
        yours(),
        not(same_as_self()),
    ]));
    let tap = CostAST::TapObjects {
        selector: others,
        count: ValueExpressionAST::X,
    };
    // "This permanent becomes saddled until end of turn"; CR 702.171b: the designation lasts
    // until the end of the turn or until it leaves the battlefield.
    let saddled = Instruction::SetDesignation {
        kind: "saddled".to_owned(),
        value: DesignationValue::Flag(true),
        to: Some(EventSubject::Object(self_ref())),
    };
    let mut k0 = activated(a.base(0), vec![tap], vec![saddled]);
    k0.timing = Some(ActivationTiming::Sorcery);
    k0.activate_only_if = Some(compare(Cmp::Ge, memory(SADDLE_POWER_KEY), literal(n)));
    Ok(expansion(vec![AbilityAST::Activated(k0)]))
}

// ---------------------------------------------------------------------------------------------
// Triggered abilities
// ---------------------------------------------------------------------------------------------

// CR 702.144
// CR 702.144a
/// DEMONSTRATE (CR 702.144): k0 TRIGGERED on `CAST` (subject `{"ref":"SELF"}`, CR 601.2i).
/// Effect: `MAY{player: CONTROLLER, body: [COPY_SPELL_OR_ABILITY{SELF, newTargets: true},
/// CHOOSE_FROM{one PLAYER of EACH_OPPONENT, bind: "$demonstrate", body:
/// [COPY_SPELL_OR_ABILITY{SELF, newTargets: true, copier: $demonstrate}]}]}`.
const DEMONSTRATE: KeywordMacro = KeywordMacro {
    id: "DEMONSTRATE",
    name: "Demonstrate",
    cr_ref: "702.144",
    cr_rules: &["702.144a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_demonstrate,
};

/// CR 702.144a.
fn expand_demonstrate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    const OPPONENT: &str = "$demonstrate";
    let copy = |copier| Instruction::CopySpellOrAbility {
        grants: None,
        for_each_target: None,
        objects: self_ref(),
        new_targets: Some(true),
        copier,
        except: None,
    };
    // "you may copy it ... If you copy the spell, choose an opponent. That player copies the
    // spell and may choose new targets for that copy."
    let theirs = Instruction::ChooseFrom {
        each_chooser: None,
        also_choose: None,
        start_with_controller: None,
        each: false,
        pile_chooser: None,
        choice: ChoiceSpec {
            chooser: controller(),
            kind: ChoiceKind::Player,
            candidates: Some(ChoiceCandidates::Players(PlayerSelectorAST::Ref(
                ReferenceAST::EachOpponent,
            ))),
            min: Some(literal(1)),
            max: Some(literal(1)),
            up_to: None,
            hidden: None,
            random: None,
            reveal_to: None,
            total: None,
        },
        bind: OPPONENT.to_owned(),
        body: vec![copy(Some(PlayerSelectorAST::Ref(ReferenceAST::Bound {
            var: OPPONENT.to_owned(),
        })))],
    };
    let body = Instruction::May {
        bind: None,
        player: controller(),
        body: vec![copy(None), theirs],
    };
    let cast = event(EventKind::Cast, self_ref(), None, None);
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        cast,
        vec![body],
    ))]))
}

// CR 702.163
// CR 702.163a
/// ARM REINFORCEMENTS (CR 702.163): k0 TRIGGERED on `ENTERS` (subject `{"ref":"SELF"}`). Effect:
/// `CREATE_TOKEN{inline: {cardTypes:["Creature"], subtypes:["Rebel"], colors:["red"], power: 2,
/// toughness: 2}, count: 1, modifiers: {"rememberAs":"armReinforcements.token"}}`, then
/// `ATTACH{objects: SELF, to: {"ref":"REMEMBERED","key":"armReinforcements.token"}}`.
const ARM_REINFORCEMENTS: KeywordMacro = KeywordMacro {
    id: "ARM_REINFORCEMENTS",
    name: "Arm Reinforcements",
    cr_ref: "702.163",
    cr_rules: &["702.163a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_arm_reinforcements,
};

/// The memory key of the token Arm Reinforcements creates.
const ARM_REINFORCEMENTS_TOKEN_KEY: &str = "armReinforcements.token";

/// CR 702.163a: "create a 2/2 red Rebel creature token, then attach this Equipment to it".
fn expand_arm_reinforcements(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let token = Instruction::CreateToken {
        token: TokenSource::Inline(BTreeMap::from([
            ("cardTypes".to_owned(), strings(&["Creature"])),
            ("subtypes".to_owned(), strings(&["Rebel"])),
            ("colors".to_owned(), strings(&["red"])),
            ("power".to_owned(), Value::from(2)),
            ("toughness".to_owned(), Value::from(2)),
        ])),
        count: literal(1),
        modifiers: Some(BTreeMap::from([(
            "rememberAs".to_owned(),
            text(ARM_REINFORCEMENTS_TOKEN_KEY),
        )])),
        controller: None,
    };
    let attach = Instruction::Attach {
        objects: self_ref(),
        to: reference(remembered(ARM_REINFORCEMENTS_TOKEN_KEY)),
    };
    let enters = event(EventKind::Enters, self_ref(), None, None);
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        enters,
        vec![token, attach],
    ))]))
}

// CR 702.165
// CR 702.165a
// CR 702.165c
/// BACKUP N (CR 702.165), parameters `n` (required count, at least 1) and `ability` (optional
/// AbilityAST, the ability printed below backup that it grants): k0 TRIGGERED on `ENTERS`
/// (subject `{"ref":"SELF"}`), target slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],
/// "pred":"IS_CREATURE"}`. Effect: `PUT_COUNTERS{TARGET 0, "+1/+1", N}`; with `ability`, then
/// `IF{cond: COMPARE EQ COUNT({"zones":["BATTLEFIELD"],"op":"AND","conditions":[SAME_AS TARGET
/// 0, SAME_AS SELF]}) 0, then: [CREATE_CONTINUOUS_EFFECT{[CHAR 6 {"op":"ADD_ABILITIES",
/// "abilities":[ability]} on TARGET 0], UNTIL_END_OF_TURN}]}`.
const BACKUP: KeywordMacro = KeywordMacro {
    id: "BACKUP",
    name: "Backup",
    cr_ref: "702.165",
    cr_rules: &["702.165a", "702.165c"],
    params: &[
        N_PARAM,
        ParamSpec {
            name: ABILITY,
            kind: ParamKind::Instructions,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_backup,
};

/// CR 702.165a, 702.165c.
fn expand_backup(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let ability = ability_param(a, ABILITY)?;
    let mut effect = vec![Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: target0(),
        kind: PLUS_ONE.to_owned(),
        count: literal(n),
    }];
    if let Some(ability) = ability {
        // CR 702.165a: "If that's another creature, it also gains the non-backup abilities of
        // this creature printed below this one until end of turn"; CR 702.165c: only printed
        // abilities (the parameter is the printed ability).
        let mut grant = Modification::new("ADD_ABILITIES");
        grant.params.insert(
            "abilities".to_owned(),
            Value::Array(vec![json(a, ABILITY, &ability)?]),
        );
        let another = compare(
            Cmp::Eq,
            ValueExpressionAST::Count(Box::new(on_battlefield(PredicateAST::And(vec![
                PredicateAST::SameAs {
                    reference: ReferenceAST::Target { slot: 0 },
                },
                same_as_self(),
            ])))),
            literal(0),
        );
        effect.push(Instruction::If {
            cond: another,
            then: vec![continuous(
                vec![char_effect(Layer::L6, target0(), grant)],
                DurationAST::UntilEndOfTurn,
            )],
            otherwise: None,
        });
    }
    let enters = event(EventKind::Enters, self_ref(), None, None);
    let mut t = triggered(a, 0, enters, effect);
    t.targets = Some(vec![TargetSlotAST {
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
        selector: on_battlefield(PredicateAST::IsCreature),
        min: 1,
        max: 1,
    }]);
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// ---------------------------------------------------------------------------------------------
// Static abilities, replacement effects and combinations
// ---------------------------------------------------------------------------------------------

// CR 702.145
// CR 702.145a
// CR 702.145b
// CR 702.145c
// CR 702.145d
// CR 702.145e
// CR 702.145f
// CR 702.145g
/// DAYBOUND AND NIGHTBOUND (CR 702.145), on both faces of a double-faced card (CR 702.145a);
/// with FRONT = "SELF does not have the designation TRANSFORMED" and BACK its negation:
/// - k0 REPLACEMENT (condition `HAS_DESIGNATION "dayNight.NIGHT"`) on `ENTERS` of SELF:
///   `MODIFY_EVENT {"transformed": true}` (if it is night, it enters transformed);
/// - k1 STATIC (condition FRONT) [SBA_RULE `{face:"FRONT", transformWhen:"NIGHT",
///   becomeIfNeither:"DAY", stateBased:false}`];
/// - k2 STATIC (condition FRONT) [PROHIBITION `{action:"TRANSFORM", exceptBy:"DAYBOUND"}`];
/// - k3 STATIC (condition BACK) [SBA_RULE `{face:"BACK", transformWhen:"DAY",
///   becomeIfNeither:"NIGHT", onlyIfNoDaybound:true, stateBased:false}`];
/// - k4 STATIC (condition BACK) [PROHIBITION `{action:"TRANSFORM", exceptBy:"NIGHTBOUND"}`].
const DAYBOUND_AND_NIGHTBOUND: KeywordMacro = KeywordMacro {
    id: "DAYBOUND_AND_NIGHTBOUND",
    name: "Daybound and Nightbound",
    cr_ref: "702.145",
    cr_rules: &[
        "702.145a", "702.145b", "702.145c", "702.145d", "702.145e", "702.145f", "702.145g",
    ],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_daybound_and_nightbound,
};

/// CR 702.145b-g.
fn expand_daybound_and_nightbound(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let back = || self_has(designation("TRANSFORMED"));
    let front = || not(back());
    // CR 702.145b: "If it is night and this permanent is represented by a double-faced card, it
    // enters transformed".
    let k0 = self_replacement(
        with_condition(a.base(0), designation("dayNight.NIGHT")),
        EventKind::Enters,
        vec![modify_event(vec![("transformed", FilterValue::Bool(true))])],
    );
    let check = |face: &str, when: &str, neither: &str, extra: Vec<(&str, Value)>| {
        let mut params = vec![
            ("face", text(face)),
            ("transformWhen", text(when)),
            ("becomeIfNeither", text(neither)),
            ("stateBased", Value::Bool(false)),
        ];
        params.extend(extra);
        keyword_rule(a, RuleKind::SbaRule, None, params)
    };
    let only_by = |keyword: &str| {
        keyword_rule(
            a,
            RuleKind::Prohibition,
            None,
            vec![("action", text("TRANSFORM")), ("exceptBy", text(keyword))],
        )
    };
    // CR 702.145b, 702.145c, 702.145d: as it becomes night, a front-face-up daybound permanent
    // transforms, immediately and not as a state-based action; with neither day nor night, it
    // becomes day.
    let k1 = static_rule(
        with_condition(a.base(1), front()),
        check("FRONT", "NIGHT", "DAY", vec![])?,
    );
    // CR 702.145b: "This permanent can't transform except due to its daybound ability."
    let k2 = static_rule(with_condition(a.base(2), front()), only_by("DAYBOUND")?);
    // CR 702.145e, 702.145f, 702.145g: the nightbound counterparts; it becomes night only if
    // there are no permanents with daybound on the battlefield.
    let k3 = static_rule(
        with_condition(a.base(3), back()),
        check(
            "BACK",
            "DAY",
            "NIGHT",
            vec![("onlyIfNoDaybound", Value::Bool(true))],
        )?,
    );
    // CR 702.145e: "This permanent can't transform except due to its nightbound ability."
    let k4 = static_rule(with_condition(a.base(4), back()), only_by("NIGHTBOUND")?);
    Ok(expansion(vec![k0, k1, k2, k3, k4]))
}

// CR 702.147
// CR 702.147a
/// DECAYED (CR 702.147): k0 STATIC [BLOCK_RESTRICTION `{blockers: SELF}`] ("can't block"); k1
/// TRIGGERED on `ATTACKS` (subject `{"ref":"SELF"}`): a one-shot delayed trigger at the
/// beginning of the next `END_OF_COMBAT` step capturing SELF as `$decayed`, effect
/// `SACRIFICE{player: CONTROLLER, selector: {"ref":"BOUND","var":"$decayed"}, count: 1}`.
const DECAYED: KeywordMacro = KeywordMacro {
    id: "DECAYED",
    name: "Decayed",
    cr_ref: "702.147",
    cr_rules: &["702.147a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_decayed,
};

/// CR 702.147a: "This creature can't block" and "When this creature attacks, sacrifice it at
/// end of combat."
fn expand_decayed(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = static_rule(
        a.base(0),
        keyword_rule(
            a,
            RuleKind::BlockRestriction,
            None,
            vec![("blockers", json(a, OBJECTS, &self_ref())?)],
        )?,
    );
    let var = "$decayed";
    let sac = delayed_at(
        StepId::EndOfCombat,
        var,
        self_ref(),
        vec![sacrifice(reference(bound(var)), literal(1))],
    );
    let attacks = event(EventKind::Attacks, self_ref(), None, None);
    let k1 = AbilityAST::Triggered(triggered(a, 1, attacks, vec![sac]));
    Ok(expansion(vec![k0, k1]))
}

// CR 702.150
// CR 702.150a
/// REMADE (CR 702.150): k0 REPLACEMENT (condition `COMPARE GE {"MEMORY":
/// "lifePayment"} 1`) on `ENTERS` of SELF: `MODIFY_EVENT {"counterKind":"loyalty",
/// "counterReductionPerSymbol":2,"perSymbolMemory":"lifePayment"}` (it enters with that
/// many loyalty counters minus two for each LifePaid mana symbol paid with life).
const REMADE: KeywordMacro = KeywordMacro {
    id: "REMADE",
    name: "Remade",
    cr_ref: "702.150",
    cr_rules: &["702.150a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_remade,
};

/// The memory key of the number of LifePaid mana symbols paid with life.
const LIFE_PAYMENT_KEY: &str = "lifePayment";

/// CR 702.150a.
fn expand_remade(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = self_replacement(
        with_condition(
            a.base(0),
            compare(Cmp::Ge, memory(LIFE_PAYMENT_KEY), literal(1)),
        ),
        EventKind::Enters,
        vec![modify_event(vec![
            ("counterKind", fname(LOYALTY)),
            ("counterReductionPerSymbol", FilterValue::Int(2)),
            ("perSymbolMemory", fname(LIFE_PAYMENT_KEY)),
        ])],
    );
    Ok(expansion(vec![k0]))
}

// CR 702.154
// CR 702.154a
// CR 702.154b
// CR 702.154c
// CR 702.154d
/// ENLIST (CR 702.154), with LINK = `"<instance ability id>.enlist"` in the `linkIds` of both
/// abilities (CR 607.2h): k0 STATIC [ATTACK_COST `{cost: [TAP_OBJECTS{selector: E, count: 1}],
/// optional: true, linkId: LINK}`] with E = `{"zones":["BATTLEFIELD"],"op":"AND","conditions":
/// [IS_CREATURE, UNTAPPED, CONTROLLED_BY CONTROLLER, NOT SAME_AS SELF, NOT ATTACKING, {"op":
/// "OR","conditions":[HAS_KEYWORD HASTE, NOT ENTERED_THIS_TURN]}]}`; k1 TRIGGERED on `TAPPED`
/// (subject `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE, CONTROLLED_BY
/// CONTROLLER]}`, filters `{"paidCost": LINK}`, bind `{"object":"$enlisted"}`). Effect: SELF
/// gets +X/+0 until end of turn, X = `{"ATTR":{"ref":"BOUND","var":"$enlisted","attr":
/// "POWER"}}`.
const ENLIST: KeywordMacro = KeywordMacro {
    id: "ENLIST",
    name: "Enlist",
    cr_ref: "702.154",
    cr_rules: &["702.154a", "702.154b", "702.154c", "702.154d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_enlist,
};

/// The variable the enlist trigger binds the tapped creature to.
const ENLIST_VAR: &str = "$enlisted";

/// CR 702.154a-d.
fn expand_enlist(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 702.154d: each instance's trigger is linked only to its own cost.
    let link = format!("{}.enlist", a.instance.base.ability_id);
    let link_value = FilterValue::name(link.as_str()).map_err(|e| a.bad("abilityId", e))?;
    let linked = |mut base: AbilityBase| {
        base.link_ids = Some(vec![link.clone()]);
        base
    };
    // CR 702.154a, 702.154c: "tap up to one untapped creature you control that you didn't choose
    // to attack with and that either has haste or has been under your control continuously
    // since this turn began" (not itself).
    let enlistable = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Untapped,
        yours(),
        not(same_as_self()),
        not(PredicateAST::Attacking),
        PredicateAST::Or(vec![
            PredicateAST::HasKeyword {
                keyword: "HASTE".to_owned(),
            },
            not(PredicateAST::EnteredThisTurn),
        ]),
    ]));
    // CR 702.154b: an optional cost to attack (CR 508.1g).
    let k0 = static_rule(
        linked(a.base(0)),
        keyword_rule(
            a,
            RuleKind::AttackCost,
            Some(vec![CostAST::TapObjects {
                selector: enlistable,
                count: literal(1),
            }]),
            vec![
                // Only this creature's own attack may pay it.
                ("attackers", json(a, OBJECTS, &self_ref())?),
                ("optional", Value::Bool(true)),
                ("linkId", Value::String(link.clone())),
            ],
        )?,
    );
    // "When you do, this creature gets +X/+0 until end of turn, where X is the tapped creature's
    // power."
    let trigger = event(
        EventKind::Tapped,
        on_battlefield(PredicateAST::And(vec![PredicateAST::IsCreature, yours()])),
        Some(BTreeMap::from([
            ("paidCost".to_owned(), link_value),
            // Another creature's enlist cost may have the same link id.
            ("paidFor".to_owned(), FilterValue::Predicate(same_as_self())),
        ])),
        Some(BTreeMap::from([(OBJECT.to_owned(), ENLIST_VAR.to_owned())])),
    );
    let mut pump = Modification::new("MODIFY_PT");
    pump.power = Some(PtValue::Expr(ValueExpressionAST::Attr {
        reference: bound(ENLIST_VAR),
        attr: ObjectAttr::Power,
    }));
    pump.toughness = Some(PtValue::Int(0));
    let mut k1 = triggered(
        a,
        1,
        trigger,
        vec![continuous(
            vec![char_effect(Layer::L7c, self_ref(), pump)],
            DurationAST::UntilEndOfTurn,
        )],
    );
    k1.base = linked(k1.base);
    Ok(expansion(vec![k0, AbilityAST::Triggered(k1)]))
}

// CR 702.155
// CR 702.155a
// CR 702.155b
// CR 702.155c
/// READ AHEAD (CR 702.155): k0 STATIC [PROHIBITION `{action:"CHAPTER_TRIGGER",
/// whenEnteredThisTurn:true, unlessLoreEquals:"CHAPTER_NUMBER"}`]; k1 REPLACEMENT on `ENTERS`
/// of SELF: `MODIFY_EVENT {"counterKind":"lore","counterCountFrom":"CHOSEN_CHAPTER","choose":
/// "ONE_TO_FINAL_CHAPTER"}`. Redundant (CR 702.155c).
const READ_AHEAD: KeywordMacro = KeywordMacro {
    id: "READ_AHEAD",
    name: "Read Ahead",
    cr_ref: "702.155",
    cr_rules: &["702.155a", "702.155b", "702.155c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_read_ahead,
};

/// CR 702.155a, 702.155b.
fn expand_read_ahead(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 702.155a: chapter abilities can't trigger the turn it entered unless it has exactly the
    // number of lore counters of that chapter.
    let k0 = static_rule(
        a.base(0),
        keyword_rule(
            a,
            RuleKind::Prohibition,
            None,
            vec![
                ("action", text("CHAPTER_TRIGGER")),
                ("whenEnteredThisTurn", Value::Bool(true)),
                ("unlessLoreEquals", text("CHAPTER_NUMBER")),
            ],
        )?,
    );
    // CR 702.155b: "As this Saga enters, choose a number between one and this Saga's final
    // chapter number" and "This Saga enters with the chosen number of lore counters on it."
    let k1 = self_replacement(
        a.base(1),
        EventKind::Enters,
        vec![modify_event(vec![
            ("counterKind", fname(LORE)),
            ("counterCountFrom", fname("CHOSEN_CHAPTER")),
            ("choose", fname("ONE_TO_FINAL_CHAPTER")),
        ])],
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.156
// CR 702.156a
/// RAVENOUS (CR 702.156): k0 REPLACEMENT on `ENTERS` of SELF: `MODIFY_EVENT {"counterKind":
/// "+1/+1","counterCountFrom":"X"}`; k1 TRIGGERED on `ENTERS` (subject `{"ref":"SELF"}`),
/// intervening if (CR 603.4) `COMPARE GE "X" 5` (X as for the spell, CR 107.3m). Effect:
/// `DRAW{player: CONTROLLER, count: 1}`.
const RAVENOUS: KeywordMacro = KeywordMacro {
    id: "RAVENOUS",
    name: "Ravenous",
    cr_ref: "702.156",
    cr_rules: &["702.156a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_ravenous,
};

/// CR 702.156a, 107.3m.
fn expand_ravenous(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // "This permanent enters with X +1/+1 counters on it".
    let k0 = self_replacement(
        a.base(0),
        EventKind::Enters,
        vec![modify_event(vec![
            ("counterKind", fname(PLUS_ONE)),
            ("counterCountFrom", fname("X")),
        ])],
    );
    // "When this permanent enters, if X is 5 or more, draw a card."
    let enters = event(EventKind::Enters, self_ref(), None, None);
    let mut k1 = triggered(
        a,
        1,
        enters,
        vec![Instruction::Draw {
            player: controller(),
            count: literal(1),
        }],
    );
    k1.intervening_if = Some(compare(Cmp::Ge, ValueExpressionAST::X, literal(5)));
    Ok(expansion(vec![k0, AbilityAST::Triggered(k1)]))
}

// CR 702.158
// CR 702.158b
// CR 702.158c
/// SPACE SCULPTOR (CR 702.158): k0 STATIC [SBA_RULE `{designation:"sector", values:["alpha",
/// "beta","gamma"], creatures: {"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE,
/// NOT HAS_DESIGNATION "sector"]}, chooserOrder: "NON_SCULPTOR_CONTROLLERS_FIRST",
/// keepWhileSculptorControlled: true, copiable: false}`] (CR 704.5u).
const SPACE_SCULPTOR: KeywordMacro = KeywordMacro {
    id: "SPACE_SCULPTOR",
    name: "Space Sculptor",
    cr_ref: "702.158",
    cr_rules: &["702.158b", "702.158c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_space_sculptor,
};

/// CR 702.158b, 702.158c, 704.5u.
fn expand_space_sculptor(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let unsectored = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        not(designation("sector")),
    ]));
    let rule = keyword_rule(
        a,
        RuleKind::SbaRule,
        None,
        vec![
            ("designation", text("sector")),
            ("values", strings(&["alpha", "beta", "gamma"])),
            ("creatures", json(a, OBJECTS, &unsectored)?),
            ("chooserOrder", text("NON_SCULPTOR_CONTROLLERS_FIRST")),
            // CR 702.158b: kept until no player controls a permanent with space sculptor; not a
            // copiable value.
            ("keepWhileSculptorControlled", Value::Bool(true)),
            ("copiable", Value::Bool(false)),
        ],
    )?;
    Ok(expansion(vec![static_rule(a.base(0), rule)]))
}

// CR 702.161
// CR 702.161a
/// LIVING METAL (CR 702.161): k0 STATIC (condition "during your turn": `COMPARE GE COUNT(
/// {"zones":["BATTLEFIELD"],"op":"AND","conditions":[SAME_AS SELF, CONTROLLED_BY {"ref":
/// "ACTIVE_PLAYER"}]}) 1`) [CHAR layer `4` on SELF `{"op":"ADD_TYPES","cardTypes":["Artifact",
/// "Creature"]}`].
const LIVING_METAL: KeywordMacro = KeywordMacro {
    id: "LIVING_METAL",
    name: "Living Metal",
    cr_ref: "702.161",
    cr_rules: &["702.161a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_living_metal,
};

/// CR 702.161a: "During your turn, this permanent is an artifact creature in addition to its
/// other types" (layer 4, CR 613.1d).
fn expand_living_metal(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // A fact about the turn is settled before layer 4, whatever the effect changes.
    let your_turn = compare(
        Cmp::Eq,
        ValueExpressionAST::Memory("turn.controllerActive".into()),
        literal(1),
    );
    Ok(expansion(vec![static_one(
        with_condition(a.base(0), your_turn),
        char_effect(
            Layer::L4,
            self_ref(),
            modification_with("ADD_TYPES", "cardTypes", &["Artifact", "Creature"]),
        ),
    )]))
}

// CR 702.169
// CR 702.169a
// CR 702.169b
// CR 702.169c
// CR 702.169d
/// SOLVED — [ability] (CR 702.169), parameter `ability` (required AbilityAST, not SPELL): the
/// ability, with ability id k0 (its own `functionsIn`, `linkIds`, `abilityWord`, `textSpan` and
/// `isManaAbility` kept), gated by SOLVED = `COMPARE GE COUNT({"zones":["BATTLEFIELD"],"op":
/// "AND","conditions":[SAME_AS SELF, HAS_DESIGNATION "solved"]}) 1`: an ACTIVATED ability gets
/// SOLVED in `activateOnlyIf` (CR 702.169d); every other kind gets it in its condition
/// (CR 702.169b "as long as", 702.169c "triggers only if").
const SOLVED: KeywordMacro = KeywordMacro {
    id: "SOLVED",
    name: "Solved",
    cr_ref: "702.169",
    cr_rules: &["702.169a", "702.169b", "702.169c", "702.169d"],
    params: &[ParamSpec {
        name: ABILITY,
        kind: ParamKind::Instructions,
        required: true,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_solved,
};

/// `a.base(0)` with the members of the wrapped ability's base kept (its condition AND the
/// instance's).
fn wrapped_base(a: &KeywordArgs<'_>, inner: &AbilityBase) -> AbilityBase {
    let mut base = a.base(0);
    if inner.functions_in.is_some() {
        base.functions_in.clone_from(&inner.functions_in);
    }
    if inner.text_span.is_some() {
        base.text_span = inner.text_span;
    }
    if inner.link_ids.is_some() {
        base.link_ids.clone_from(&inner.link_ids);
    }
    if inner.ability_word.is_some() {
        base.ability_word.clone_from(&inner.ability_word);
    }
    if inner.is_mana_ability.is_some() {
        base.is_mana_ability = inner.is_mana_ability;
    }
    match inner.condition.clone() {
        Some(c) => with_condition(base, c),
        None => base,
    }
}

/// CR 702.169a-d.
fn expand_solved(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let ability = ability_param(a, ABILITY)?.ok_or_else(|| a.missing(ABILITY))?;
    let solved = self_has(designation("solved"));
    let gated = match ability {
        // CR 702.169d: "Activate only if this Case is solved."
        AbilityAST::Activated(mut x) => {
            x.base = wrapped_base(a, &x.base);
            x.activate_only_if = Some(match x.activate_only_if.take() {
                None => solved,
                Some(c) => PredicateAST::And(vec![c, solved]),
            });
            AbilityAST::Activated(x)
        }
        // CR 702.169c: "This ability triggers only if this Case is solved."
        AbilityAST::Triggered(mut t) => {
            t.base = with_condition(wrapped_base(a, &t.base), solved);
            AbilityAST::Triggered(t)
        }
        // CR 702.169b: "As long as this Case is solved, [ability text]."
        AbilityAST::Static(mut s) => {
            s.base = with_condition(wrapped_base(a, &s.base), solved);
            AbilityAST::Static(s)
        }
        AbilityAST::Replacement(mut r) => {
            r.base = with_condition(wrapped_base(a, &r.base), solved);
            AbilityAST::Replacement(r)
        }
        AbilityAST::Keyword(mut k) => {
            k.base = with_condition(wrapped_base(a, &k.base), solved);
            AbilityAST::Keyword(k)
        }
        AbilityAST::Spell(_) => return Err(a.bad(ABILITY, "must not be a SPELL ability")),
    };
    Ok(expansion(vec![gated]))
}
