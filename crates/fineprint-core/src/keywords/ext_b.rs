// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_b (REQ-DSL-014, SRS 14.7): the keyword abilities of CR 702.64 to 702.99
//! (absorb, aura swap, fortify, frenzy, gravestorm, poisonous, transfigure, champion, hideaway,
//! prowl, reinforce, conspire, retrace, devour, unearth, level up, rebound, umbra armor, battle
//! cry, living weapon, miracle, soulbond, scavenge, unleash and cipher). Each expands into
//! generic DSL nodes only (ACTIVATED, TRIGGERED, STATIC, REPLACEMENT and SPELL abilities); no
//! macro sets a [`KeywordFacts`] flag. Expansion shapes, parameter keys and the seam gaps are
//! listed in `docs/DECISIONS.md`, "#76 FP-074 — Keyword macros R2 (keywords 702.64 to 702.99)".
//!
//! # Conventions of the generated nodes
//!
//! - `{"ref":"SELF"}` is this object, `CONTROLLED_BY {"ref":"CONTROLLER"}` is "you control",
//!   `{"ref":"SOURCE_LKI"}` is this object as it last existed (CR 603.10a).
//! - A zone the CR names for an ability ("functions on the stack", "while ... in a graveyard",
//!   "only while ... in a player's hand", "in the exile zone") is the ability's own
//!   `functionsIn` (CR 113.6).
//! - The `cost` parameter is one `CostAST` object; the generated cost list is `[cost]`, followed
//!   by the extra components the CR names ("Sacrifice this permanent", "Discard this card",
//!   "Exile this card from your graveyard").
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1).
//! - Linked abilities (CR 607) share the link id `"<instance ability id>.link"` in `linkIds`,
//!   and the linked object is `{"ref":"LINKED","linkId": ...}`.

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationTiming, Affected, CharacteristicEffect,
    CostAST, EventKind, EventMatcher, EventSubject, FilterValue, Layer, Modification, PtValue,
    ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind, RuleModification,
    SpellAbilityAST, StaticAbilityAST, StaticEffect, StepId, TargetSlotAST, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{
    DesignationValue, DurationAST, Instruction, MemoryStore, NativeEffectAST, Position,
    RememberSource, TokenSource,
};
use fineprint_dsl::expr::{
    Cmp, Direction, HistoryQuery, ObjectAttr, ObjectSelectorAST, OrderKey, Ordering, PlayerGroup,
    PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef,
    Zone,
};
use fineprint_dsl::vocab::COLOR_WORDS;
use serde::Serialize;
use serde_json::Value;

use super::triggers::copy_self_times;
use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The ids of the macros registered by [`register_ext_b`], ascending (REQ-DSL-014).
pub const EXT_B_IDS: &[&str] = &[
    ABSORB.id,
    AURA_SWAP.id,
    BATTLE_CRY.id,
    CHAMPION.id,
    CIPHER.id,
    CONSPIRE.id,
    DEVOUR.id,
    FORTIFY.id,
    FRENZY.id,
    GRAVESTORM.id,
    HIDEAWAY.id,
    LEVEL_UP.id,
    LIVING_WEAPON.id,
    MIRACLE.id,
    POISONOUS.id,
    PROWL.id,
    REBOUND.id,
    REINFORCE.id,
    RETRACE.id,
    SCAVENGE.id,
    SOULBOND.id,
    TRANSFIGURE.id,
    UMBRA_ARMOR.id,
    UNEARTH.id,
    UNLEASH.id,
];

/// Registers the twenty-five ext_b keyword macros (CR 702.64 to 702.99) into `r`
/// (REQ-DSL-014); it composes with the other families in any order (no family shares an id with
/// it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_ext_b(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        ABSORB,
        AURA_SWAP,
        BATTLE_CRY,
        CHAMPION,
        CIPHER,
        CONSPIRE,
        DEVOUR,
        FORTIFY,
        FRENZY,
        GRAVESTORM,
        HIDEAWAY,
        LEVEL_UP,
        LIVING_WEAPON,
        MIRACLE,
        POISONOUS,
        PROWL,
        REBOUND,
        REINFORCE,
        RETRACE,
        SCAVENGE,
        SOULBOND,
        TRANSFIGURE,
        UMBRA_ARMOR,
        UNEARTH,
        UNLEASH,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key, counter and variable names
// ---------------------------------------------------------------------------------------------

/// The count parameter.
const N: &str = "n";
/// The cost parameter (one `CostAST` object).
const COST: &str = "cost";
/// The quality parameter (one `ObjectSelectorAST`).
const QUALITY: &str = "quality";
/// The RULE param naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE param naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The RULE param naming the zones a card may be cast from.
const FROM: &str = "from";
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";
/// The level counter kind (CR 702.87a).
const LEVEL: &str = "level";
/// The poison counter kind (CR 702.70a).
const POISON: &str = "poison";
/// The designation of a paired creature (CR 702.95b).
const PAIRED: &str = "PAIRED";
/// The memory key of the cards hideaway looks at.
const HIDEAWAY_LOOKED_KEY: &str = "hideaway.looked";
/// The memory key a returned unearth card carries (its leave-the-battlefield replacement).
const UNEARTH_KEY: &str = "unearth.returned";
/// The memory key of prowl's condition (CR 702.76a), computed by the casting seam.
const PROWL_KEY: &str = "prowl.dealtCombatDamage";
/// The choice key of the permanents devoured (CR 702.82b).
const DEVOUR_KEY: &str = "devour.devoured";
/// The memory key under which the living weapon token is remembered.
const GERM_KEY: &str = "livingWeapon.germ";
/// The memory key prefix of "the [keyword] cost was paid" counts (as the cost family).
const COST_PAID_PREFIX: &str = "costPaid.";
/// The variable an unearth delayed trigger binds the returned permanent to.
const UNEARTH_VAR: &str = "$unearthed";
/// The variable a rebound delayed trigger binds the exiled card to.
const REBOUND_VAR: &str = "$reboundCard";
/// The variable the second soulbond trigger binds the entering creature to.
const SOULBOND_VAR: &str = "$soulbondOther";
/// The native effect removing all damage marked on a permanent (umbra armor, CR 702.89a).
const REMOVE_DAMAGE_NATIVE: &str = "native.damage.remove_all";
/// The native effect copying a card and offering to cast the copy (cipher, CR 702.99a).
const CAST_COPY_NATIVE: &str = "native.copy.cast_copy_of_card";
/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

// ---------------------------------------------------------------------------------------------
// Parameter lists
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The required `n` parameter.
const N_PARAM: ParamSpec = ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
};

/// The required `cost` parameter.
const COST_PARAM: ParamSpec = ParamSpec {
    name: COST,
    kind: ParamKind::Cost,
    required: true,
};

/// Only the required `n` parameter.
const N_ONLY: &[ParamSpec] = &[N_PARAM];

/// Only the required `cost` parameter.
const COST_ONLY: &[ParamSpec] = &[COST_PARAM];

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// `SAME_AS {"ref":"SELF"}`.
const fn is_self() -> PredicateAST {
    PredicateAST::SameAs {
        reference: ReferenceAST::SelfRef,
    }
}

/// `NOT SAME_AS {"ref":"SELF"}`: "another".
fn not_self() -> PredicateAST {
    PredicateAST::Not(Box::new(is_self()))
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

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `{"ref":"BOUND","var": var}`.
fn bound(var: &str) -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: var.to_owned(),
    })
}

/// `{"ref":"REMEMBERED","key": key}` as a reference.
fn remembered(key: &str) -> ReferenceAST {
    ReferenceAST::Remembered {
        key: key.to_owned(),
    }
}

/// `{"ref":"LINKED","linkId": link}` as a reference.
fn linked(link: &str) -> ReferenceAST {
    ReferenceAST::Linked {
        link_id: link.to_owned(),
    }
}

/// A filter selector over `zones` and `predicate`, with an optional `count`.
fn select(zones: &[Zone], count: Option<i64>, predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(zones.to_vec()),
        count: count.map(|n| Box::new(literal(n))),
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A battlefield filter selector over `predicate`.
fn on_battlefield(predicate: PredicateAST) -> ObjectSelectorAST {
    select(&[Zone::Battlefield], None, predicate)
}

/// A filter selector over `predicate` with no zones, count or ordering.
fn filter(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// Every object in every zone (a damage source of any kind).
fn any_object() -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(Zone::ALL.to_vec()),
        count: None,
        ordering: None,
        predicate: None,
    })
}

/// "At least one object `sel` selects exists": `COMPARE GE {"COUNT": sel} {"LITERAL":1}`.
fn exists(sel: ObjectSelectorAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(ValueExpressionAST::Count(Box::new(sel))),
        rhs: Box::new(literal(1)),
    }
}

/// `{"ATTR":{ref members..., "attr": attr}}`.
const fn attr(reference: ReferenceAST, attr: ObjectAttr) -> ValueExpressionAST {
    ValueExpressionAST::Attr { reference, attr }
}

/// `HAS_SUBTYPE value`.
fn has_subtype(value: &str) -> PredicateAST {
    PredicateAST::HasSubtype {
        value: WordRef::Name(value.to_owned()),
    }
}

/// `HAS_COLOR value`.
fn has_color(value: &str) -> PredicateAST {
    PredicateAST::HasColor {
        value: WordRef::Name(value.to_owned()),
    }
}

/// "It is unpaired" (CR 702.95b): `NOT HAS_DESIGNATION PAIRED`.
fn unpaired() -> PredicateAST {
    PredicateAST::Not(Box::new(PredicateAST::HasDesignation {
        kind: PAIRED.to_owned(),
    }))
}

/// "Its [keyword] cost was paid" (the cost family's key): `COMPARE GE {"MEMORY":
/// "costPaid.<lowercase id>"} {"LITERAL":1}`.
fn paid(id: &str) -> PredicateAST {
    remembered_at_least_one(&format!("{COST_PAID_PREFIX}{id}"))
}

/// `COMPARE GE {"MEMORY": key} {"LITERAL":1}`.
fn remembered_at_least_one(key: &str) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(ValueExpressionAST::Memory(key.to_owned())),
        rhs: Box::new(literal(1)),
    }
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// Parameter `n` (required): an integer from 1 to 2^53 - 1 (as BUSHIDO's, #71).
fn count_n(a: &KeywordArgs<'_>) -> Result<i64, KeywordError> {
    let n = a.count(N)?.ok_or_else(|| a.missing(N))?;
    if n == 0 {
        return Err(a.bad(N, "must be at least 1"));
    }
    if n > MAX_N {
        return Err(a.bad(N, "must be at most 2^53 - 1"));
    }
    i64::try_from(n).map_err(|e| a.bad(N, e.to_string()))
}

/// Parameter `cost` (required), decoded as one `CostAST` (X stays unevaluated), as a cost list.
fn cost_param(a: &KeywordArgs<'_>) -> Result<Vec<CostAST>, KeywordError> {
    Ok(vec![a.cost(COST)?.ok_or_else(|| a.missing(COST))?])
}

/// The predicate of a quality parameter: a reference `r` is `SAME_AS r`; a filter selector
/// gives its predicate (none: any object). A quality is a description, so a count or an
/// ordering is refused.
fn quality_predicate(
    a: &KeywordArgs<'_>,
    sel: ObjectSelectorAST,
) -> Result<Option<PredicateAST>, KeywordError> {
    match sel {
        ObjectSelectorAST::Ref(reference) => Ok(Some(PredicateAST::SameAs { reference })),
        ObjectSelectorAST::Filter(f) => {
            if f.count.is_some() || f.ordering.is_some() {
                return Err(a.bad(QUALITY, "a quality must not have a count or an ordering"));
            }
            Ok(f.predicate.map(|p| *p))
        }
    }
}

/// The link id shared by the linked abilities of one instance (CR 607).
fn link_id(a: &KeywordArgs<'_>) -> String {
    format!("{}.link", a.instance.base.ability_id)
}

/// `base` with `functionsIn` set to `zones` (CR 113.6).
fn in_zones(mut base: AbilityBase, zones: &[Zone]) -> AbilityBase {
    base.functions_in = Some(zones.to_vec());
    base
}

/// `base` with `linkIds` set to `[link]` (CR 607).
fn with_link(mut base: AbilityBase, link: &str) -> AbilityBase {
    base.link_ids = Some(vec![link.to_owned()]);
    base
}

/// `base` with `pred` added to its condition (the instance's own condition, if any, is kept:
/// both must hold).
fn with_condition(mut base: AbilityBase, pred: PredicateAST) -> AbilityBase {
    base.condition = Some(match base.condition.take() {
        None => pred,
        Some(c) => PredicateAST::And(vec![c, pred]),
    });
    base
}

/// An EVENT trigger on `kind` with `subject` and optional `filters` and `bind`.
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

/// An EVENT trigger on `kind` of `{"ref":"SELF"}`.
fn self_event(kind: EventKind) -> Trigger {
    event(kind, self_ref(), None, None)
}

/// "Whenever `subject` deals combat damage to a player": `DAMAGE_DEALT` with the filters
/// `combat: true` and `recipient: IS_PLAYER` ("that player" is `{"ref":"THAT_PLAYER"}`).
fn combat_damage_to_player(subject: ObjectSelectorAST) -> Trigger {
    let filters = BTreeMap::from([
        ("combat".to_owned(), FilterValue::Bool(true)),
        (
            "recipient".to_owned(),
            FilterValue::Predicate(PredicateAST::IsPlayer),
        ),
    ]);
    event(EventKind::DamageDealt, subject, Some(filters), None)
}

/// A TRIGGERED ability on `base`: no intervening if, not optional, no limit, targets or modes.
fn triggered(base: AbilityBase, trigger: Trigger, effect: Vec<Instruction>) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base,
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    }
}

/// An ACTIVATED ability on `base` with `cost`, `timing`, optional `targets` and `effect`; no
/// limits, activate-only-if condition or modes.
fn activated(
    base: AbilityBase,
    cost: Vec<CostAST>,
    timing: Option<ActivationTiming>,
    targets: Option<Vec<TargetSlotAST>>,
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
        targets,
        modes: None,
        effect,
    })
}

/// Target slot 0 (min 1, max 1): `{"zones":["BATTLEFIELD"]}` plus `predicate`.
fn target0(predicate: PredicateAST) -> Option<Vec<TargetSlotAST>> {
    Some(vec![TargetSlotAST {
        x_bound: None,
        single_graveyard: None,
        per_opponent: None,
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
        selector: on_battlefield(predicate),
        min: 1,
        max: 1,
    }])
}

/// `{"ref":"TARGET","slot":0}`.
const fn the_target() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 })
}

/// A REPLACEMENT ability on `base` matching `event` of `affected` with `filters`, doing `ops`
/// instead (CR 614.1); `optional` for "you may".
fn replacement(
    base: AbilityBase,
    event: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    affected: ObjectSelectorAST,
    ops: Vec<ReplacementOp>,
    optional: Option<bool>,
) -> AbilityAST {
    AbilityAST::Replacement(ReplacementAbilityAST {
        base,
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event,
            filters,
            affected: EventSubject::Object(affected),
        },
        replace_with: ops,
        optional,
        overrides_614_5: None,
        shield: None,
    })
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

/// A STATIC ability on `base` with `rules` as its RULE effects.
fn static_rules(base: AbilityBase, rules: Vec<RuleModification>) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: rules.into_iter().map(StaticEffect::Rule).collect(),
    })
}

/// The JSON array of zone wire names, as the RULE param `from`.
fn zones(a: &KeywordArgs<'_>, zs: &[Zone]) -> Result<Value, KeywordError> {
    json(a, FROM, &zs)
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

/// `PUT_COUNTERS{objects, kind, count}`.
fn put_counters(objects: ObjectSelectorAST, kind: &str, count: ValueExpressionAST) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        divided: None,
        objects,
        kind: kind.to_owned(),
        count,
    }
}

/// `MAY{player: CONTROLLER, body}`: "you may".
fn you_may(body: Vec<Instruction>) -> Instruction {
    Instruction::May {
        bind: None,
        player: controller(),
        body,
    }
}

/// A CHAR effect in `layer` on `affected` doing `modification` (not a CDA).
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

/// A `CREATE_CONTINUOUS_EFFECT` giving `affected` +`power`/+`toughness` until end of turn: one
/// CHAR part in layer 7c (`MODIFY_PT`, CR 613.4c), the affected set fixed when the effect begins
/// (CR 611.2c).
fn pump_until_end_of_turn(affected: ObjectSelectorAST, power: i64, toughness: i64) -> Instruction {
    let mut modification = Modification::new("MODIFY_PT");
    modification.power = Some(PtValue::Int(power));
    modification.toughness = Some(PtValue::Int(toughness));
    Instruction::CreateContinuousEffect {
        effects: vec![char_effect(Layer::L7c, affected, modification)],
        duration: DurationAST::UntilEndOfTurn,
        lock_affected_set: None,
    }
}

/// `CREATE_DELAYED_TRIGGER` (CR 603.7) on `trigger`, one-shot, capturing SELF as `var`; the
/// effect gets `{"ref":"BOUND","var": var}`.
fn delayed_on_self(
    trigger: Trigger,
    var: &str,
    then: impl FnOnce(ObjectSelectorAST) -> Instruction,
) -> Instruction {
    Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger,
        effect: vec![then(bound(var))],
        captures: Some(BTreeMap::from([(var.to_owned(), self_ref())])),
        one_shot: true,
        this_turn: None,
        duration: None,
    }
}

/// A `NATIVE_EFFECT` call of `id` version 1 on `objects` (REQ-DSL-015), with `extra` params.
fn native(
    a: &KeywordArgs<'_>,
    id: &str,
    objects: &ObjectSelectorAST,
    extra: Vec<(&str, Value)>,
) -> Result<Instruction, KeywordError> {
    let mut params = BTreeMap::from([(OBJECTS.to_owned(), json(a, OBJECTS, objects)?)]);
    for (k, v) in extra {
        params.insert(k.to_owned(), v);
    }
    Ok(Instruction::NativeEffect(NativeEffectAST {
        id: id.to_owned(),
        version: 1,
        params,
        layers: None,
        rule_kinds: None,
    }))
}

/// "Enters with `count` +1/+1 counters" (CR 614.1c): `MODIFY_EVENT {"counterKind":"+1/+1",
/// "counterCount": count}` (the #72 "enters with" shape).
fn enters_with_plus_one(count: i64) -> ReplacementOp {
    ReplacementOp::ModifyEvent {
        set: BTreeMap::from([
            (
                "counterKind".to_owned(),
                FilterValue::Name(PLUS_ONE.to_owned()),
            ),
            ("counterCount".to_owned(), FilterValue::Int(count)),
        ]),
    }
}

/// An expansion of `abilities` with no facts.
fn expansion(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

// ---------------------------------------------------------------------------------------------
// Static and replacement abilities
// ---------------------------------------------------------------------------------------------

// CR 702.64
// CR 702.64a
// CR 702.64b
// CR 702.64c
/// ABSORB N (CR 702.64), parameter `n` (required count, at least 1): k0 REPLACEMENT (a
/// prevention effect, CR 615.1) matching `DAMAGE_DEALT` from any source (`affected`: every
/// object in every zone) with the filter `recipient: SAME_AS SELF`, `replaceWith
/// [PREVENT{amount:{"LITERAL":N}}]`. It applies to each damage event of one source separately
/// (CR 702.64b); each instance applies separately (CR 702.64c).
const ABSORB: KeywordMacro = KeywordMacro {
    id: "ABSORB",
    name: "Absorb",
    cr_ref: "702.64",
    cr_rules: &["702.64a", "702.64b", "702.64c"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_absorb,
};

/// CR 702.64a: "If a source would deal damage to this creature, prevent N of that damage."
fn expand_absorb(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let filters = BTreeMap::from([("recipient".to_owned(), FilterValue::Predicate(is_self()))]);
    Ok(expansion(vec![replacement(
        a.base(0),
        EventKind::DamageDealt,
        Some(filters),
        any_object(),
        vec![ReplacementOp::Prevent {
            amount: Some(literal(n)),
        }],
        None,
    )]))
}

// CR 702.76
// CR 702.76a
/// PROWL [cost] (CR 702.76), parameter `cost` (required, one CostAST): k0 STATIC with
/// `functionsIn: ["STACK"]` and condition `COMPARE GE {"MEMORY":"prowl.dealtCombatDamage"} 1`
/// (a player was dealt combat damage this turn by a source you controlled with one of this
/// spell's creature types; the casting seam computes it): RULE `ALT_COST_GRANT` `{cost: [cost],
/// keyword, objects: SELF}` (CR 601.2b, 601.2f).
const PROWL: KeywordMacro = KeywordMacro {
    id: "PROWL",
    name: "Prowl",
    cr_ref: "702.76",
    cr_rules: &["702.76a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_prowl,
};

/// CR 702.76a.
fn expand_prowl(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let base = with_condition(
        in_zones(a.base(0), &[Zone::Stack]),
        remembered_at_least_one(PROWL_KEY),
    );
    Ok(expansion(vec![static_rules(
        base,
        vec![keyword_rule(a, RuleKind::AltCostGrant, Some(cost), vec![])?],
    )]))
}

// CR 702.81
// CR 702.81a
/// RETRACE (CR 702.81): k0 STATIC with `functionsIn: ["GRAVEYARD"]` and two RULE effects:
/// `CAST_PERMISSION {keyword, objects: SELF, from: ["GRAVEYARD"]}` (you may cast this card from
/// your graveyard) and `ADDITIONAL_COST_REQUIRE {cost: [DISCARD{selector:{"zones":["HAND"],
/// "pred":"IS_LAND"}, count: 1}], keyword, objects: SELF, from: ["GRAVEYARD"], optional: false}`
/// (discarding a land card as an additional cost when cast this way, CR 601.2b, 601.2f).
const RETRACE: KeywordMacro = KeywordMacro {
    id: "RETRACE",
    name: "Retrace",
    cr_ref: "702.81",
    cr_rules: &["702.81a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_retrace,
};

/// CR 702.81a.
fn expand_retrace(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let discard_land = CostAST::Discard {
        selector: select(&[Zone::Hand], None, PredicateAST::IsLand),
        count: literal(1),
        random: None,
    };
    let permission = keyword_rule(
        a,
        RuleKind::CastPermission,
        None,
        vec![(FROM, zones(a, &[Zone::Graveyard])?)],
    )?;
    let additional = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        Some(vec![discard_land]),
        vec![
            (FROM, zones(a, &[Zone::Graveyard])?),
            ("optional", Value::Bool(false)),
        ],
    )?;
    Ok(expansion(vec![static_rules(
        in_zones(a.base(0), &[Zone::Graveyard]),
        vec![permission, additional],
    )]))
}

// CR 702.82
// CR 702.82a
// CR 702.82b
// CR 702.82c
/// DEVOUR N (CR 702.82), parameters `n` (required count, at least 1) and `quality` (optional
/// `ObjectSelectorAST`, "Devour [quality] N", CR 702.82c): k0 REPLACEMENT "as this object
/// enters" (CR 614.1c) matching `ENTERS` of SELF, `replaceWith [CHOOSE{choice: {chooser:
/// CONTROLLER, kind: OBJECTS, candidates: {"zones":["BATTLEFIELD"]} P, min: 0}, store:
/// "devour.devoured"}, MODIFY_EVENT {"counterKind":"+1/+1","counterCount":N,"counterMultiplier":
/// "devour.devoured","sacrifice":"devour.devoured"}]` with `P` = `AND[IS_CREATURE, CONTROLLED_BY
/// CONTROLLER]` (or `AND[IS_PERMANENT, quality, CONTROLLED_BY CONTROLLER]`): you choose any
/// number of those, they are sacrificed as it enters and it enters with N +1/+1 counters for
/// each (the amplify shape of this issue); the stored choice is what "it devoured" reads
/// (CR 702.82b).
const DEVOUR: KeywordMacro = KeywordMacro {
    id: "DEVOUR",
    name: "Devour",
    cr_ref: "702.82",
    cr_rules: &["702.82a", "702.82b", "702.82c"],
    params: &[
        N_PARAM,
        ParamSpec {
            name: QUALITY,
            kind: ParamKind::Quality,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_devour,
};

/// CR 702.82a, 702.82b, 702.82c, 614.1c.
fn expand_devour(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let devoured = match a.selector(QUALITY)? {
        None => vec![PredicateAST::IsCreature, yours()],
        Some(sel) => {
            let mut parts = vec![PredicateAST::IsPermanent];
            parts.extend(quality_predicate(a, sel)?);
            parts.push(yours());
            parts
        }
    };
    // CR 702.82a: "you may sacrifice any number of creatures" (zero or more, chosen as it
    // enters).
    let choose = ReplacementOp::Choose {
        choice: Box::new(ChoiceSpec {
            chooser: controller(),
            kind: ChoiceKind::Objects,
            candidates: Some(ChoiceCandidates::Selector(on_battlefield(
                PredicateAST::And(devoured),
            ))),
            min: Some(literal(0)),
            max: None,
            up_to: None,
            hidden: None,
            random: None,
            reveal_to: None,
        }),
        store: DEVOUR_KEY.to_owned(),
    };
    // CR 702.82a: "This permanent enters with N +1/+1 counters on it for each creature
    // sacrificed this way."
    let set = BTreeMap::from([
        (
            "counterKind".to_owned(),
            FilterValue::Name(PLUS_ONE.to_owned()),
        ),
        ("counterCount".to_owned(), FilterValue::Int(n)),
        (
            "counterMultiplier".to_owned(),
            FilterValue::Name(DEVOUR_KEY.to_owned()),
        ),
        (
            "sacrifice".to_owned(),
            FilterValue::Name(DEVOUR_KEY.to_owned()),
        ),
    ]);
    Ok(expansion(vec![replacement(
        a.base(0),
        EventKind::Enters,
        None,
        self_ref(),
        vec![choose, ReplacementOp::ModifyEvent { set }],
        None,
    )]))
}

// CR 702.89
// CR 702.89a
/// UMBRA ARMOR (CR 702.89): k0 REPLACEMENT matching `DESTROYED` of `{"ref":"ENCHANTED"}`,
/// `replaceWith [INSTEAD [NATIVE_EFFECT{"id":"native.damage.remove_all","version":1,"objects":
/// {"ref":"ENCHANTED"}}, DESTROY{objects: SELF}]]`: instead remove all damage marked on it and
/// destroy this Aura (no DSL instruction removes damage, so a native effect does).
const UMBRA_ARMOR: KeywordMacro = KeywordMacro {
    id: "UMBRA_ARMOR",
    name: "Umbra Armor",
    cr_ref: "702.89",
    cr_rules: &["702.89a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_umbra_armor,
};

/// CR 702.89a: "If enchanted permanent would be destroyed, instead remove all damage marked on
/// it and destroy this Aura."
fn expand_umbra_armor(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let enchanted = ObjectSelectorAST::Ref(ReferenceAST::Enchanted);
    let instead = vec![
        native(a, REMOVE_DAMAGE_NATIVE, &enchanted, vec![])?,
        Instruction::Destroy {
            objects: self_ref(),
            no_regeneration: None,
        },
    ];
    Ok(expansion(vec![replacement(
        a.base(0),
        EventKind::Destroyed,
        None,
        enchanted,
        vec![ReplacementOp::Instead {
            instructions: instead,
        }],
        None,
    )]))
}

// CR 702.98
// CR 702.98a
/// UNLEASH (CR 702.98): k0 REPLACEMENT matching `ENTERS` of SELF, `optional: true` ("you may
/// have"), `replaceWith [MODIFY_EVENT {"counterKind":"+1/+1","counterCount":1}]` (CR 614.1c);
/// k1 STATIC with condition `COMPARE GE {"ATTR":{"ref":"SELF","attr":{"COUNTERS":"+1/+1"}}} 1`:
/// RULE `BLOCK_RESTRICTION {keyword, objects: SELF, blockers: SELF}` (it can't block, read by the
/// block solver, CR 509.1b).
const UNLEASH: KeywordMacro = KeywordMacro {
    id: "UNLEASH",
    name: "Unleash",
    cr_ref: "702.98",
    cr_rules: &["702.98a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_unleash,
};

/// CR 702.98a, 614.1c.
fn expand_unleash(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = replacement(
        a.base(0),
        EventKind::Enters,
        None,
        self_ref(),
        vec![enters_with_plus_one(1)],
        Some(true),
    );
    let has_counter = PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(attr(
            ReferenceAST::SelfRef,
            ObjectAttr::Counters(PLUS_ONE.to_owned()),
        )),
        rhs: Box::new(literal(1)),
    };
    let cant_block = keyword_rule(
        a,
        RuleKind::BlockRestriction,
        None,
        vec![("blockers", json(a, OBJECTS, &self_ref())?)],
    )?;
    let k1 = static_rules(with_condition(a.base(1), has_counter), vec![cant_block]);
    Ok(expansion(vec![k0, k1]))
}

// ---------------------------------------------------------------------------------------------
// Activated abilities
// ---------------------------------------------------------------------------------------------

// CR 702.65
// CR 702.65a
// CR 702.65b
/// AURA SWAP [cost] (CR 702.65), parameter `cost` (required, one CostAST): k0 ACTIVATED, cost
/// `[cost]`, instant timing. Effect: `IF{cond: AND[SELF is on the battlefield and owned by
/// CONTROLLER, an Aura card is in CONTROLLER's hand], then: [MAY{CONTROLLER, [MOVE{objects:
/// {"zones":["HAND"],"count":{"LITERAL":1}} AND[HAS_SUBTYPE Aura, OWNED_BY CONTROLLER],
/// toZone: BATTLEFIELD}, MOVE{objects: SELF, toZone: HAND}]}]}` (exchange; if either half can't
/// be completed, nothing happens, CR 702.65b).
const AURA_SWAP: KeywordMacro = KeywordMacro {
    id: "AURA_SWAP",
    name: "Aura Swap",
    cr_ref: "702.65",
    cr_rules: &["702.65a", "702.65b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_aura_swap,
};

/// CR 702.65a, 702.65b.
fn expand_aura_swap(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let aura_card = || {
        PredicateAST::And(vec![
            has_subtype("Aura"),
            PredicateAST::OwnedBy {
                player: controller(),
            },
        ])
    };
    // CR 702.65b: both halves must be possible (this permanent is yours to return to your hand,
    // and an Aura card is in your hand).
    let both_halves = PredicateAST::And(vec![
        exists(on_battlefield(PredicateAST::And(vec![
            is_self(),
            PredicateAST::OwnedBy {
                player: controller(),
            },
        ]))),
        exists(select(&[Zone::Hand], None, aura_card())),
    ]);
    let swap = Instruction::If {
        cond: both_halves,
        then: vec![you_may(vec![
            move_to(
                select(&[Zone::Hand], Some(1), aura_card()),
                Zone::Battlefield,
            ),
            move_to(self_ref(), Zone::Hand),
        ])],
        otherwise: None,
    };
    Ok(expansion(vec![activated(
        a.base(0),
        cost,
        None,
        None,
        vec![swap],
    )]))
}

// CR 702.67
// CR 702.67a
// CR 702.67c
/// FORTIFY [cost] (CR 702.67), parameter `cost` (required, one CostAST): k0 ACTIVATED, cost
/// `[cost]`, timing `SORCERY`, target slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],"op":
/// "AND","conditions":[IS_LAND, CONTROLLED_BY CONTROLLER]}`, effect `ATTACH{objects: SELF, to:
/// TARGET 0}`. Any instance may be used (CR 702.67c).
const FORTIFY: KeywordMacro = KeywordMacro {
    id: "FORTIFY",
    name: "Fortify",
    cr_ref: "702.67",
    cr_rules: &["702.67a", "702.67c"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_fortify,
};

/// CR 702.67a: "Attach this Fortification to target land you control. Activate only as a
/// sorcery."
fn expand_fortify(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    Ok(expansion(vec![activated(
        a.base(0),
        cost,
        Some(ActivationTiming::Sorcery),
        target0(PredicateAST::And(vec![PredicateAST::IsLand, yours()])),
        vec![Instruction::Attach {
            objects: self_ref(),
            to: the_target(),
        }],
    )]))
}

// CR 702.71
// CR 702.71a
/// TRANSFIGURE [cost] (CR 702.71), parameter `cost` (required, one CostAST): k0 ACTIVATED, cost
/// `[cost, SACRIFICE{selector: SELF, count: 1}]`, timing `SORCERY`. Effect:
/// `SEARCH_LIBRARY{player: CONTROLLER, selector: {"zones":["LIBRARY"],"op":"AND","conditions":
/// [IS_CREATURE, MANA_VALUE EQ {"ATTR":{"ref":"SOURCE_LKI","attr":"MANA_VALUE"}}]}, count: 1,
/// toZone: BATTLEFIELD}` then `SHUFFLE{player: CONTROLLER}`.
const TRANSFIGURE: KeywordMacro = KeywordMacro {
    id: "TRANSFIGURE",
    name: "Transfigure",
    cr_ref: "702.71",
    cr_rules: &["702.71a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_transfigure,
};

/// CR 702.71a.
fn expand_transfigure(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    cost.push(CostAST::Sacrifice {
        selector: self_ref(),
        count: literal(1),
    });
    // The permanent was sacrificed as a cost: its mana value is read as it last existed.
    let same_mv = PredicateAST::ManaValue {
        cmp: Cmp::Eq,
        value: Box::new(attr(ReferenceAST::SourceLki, ObjectAttr::ManaValue)),
    };
    let search = Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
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
        selector: select(
            &[Zone::Library],
            None,
            PredicateAST::And(vec![PredicateAST::IsCreature, same_mv]),
        ),
        count: literal(1),
        to_zone: Zone::Battlefield,
        position: None,
        choice: None,
    };
    let shuffle = Instruction::Shuffle {
        player: controller(),
    };
    Ok(expansion(vec![activated(
        a.base(0),
        cost,
        Some(ActivationTiming::Sorcery),
        None,
        vec![search, shuffle],
    )]))
}

// CR 702.77
// CR 702.77a
// CR 702.77b
/// REINFORCE N—[cost] (CR 702.77), parameters `n` (required count, at least 1) and `cost`
/// (required, one CostAST): k0 ACTIVATED with `functionsIn: ["HAND"]` (it can be activated only
/// from a hand; the ability still exists in every zone, CR 702.77b), cost `[cost,
/// DISCARD{selector: SELF, count: 1}]`, instant timing, target slot 0 (min 1, max 1)
/// `{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}`, effect `PUT_COUNTERS{objects: TARGET 0,
/// kind: "+1/+1", count: {"LITERAL":N}}`.
const REINFORCE: KeywordMacro = KeywordMacro {
    id: "REINFORCE",
    name: "Reinforce",
    cr_ref: "702.77",
    cr_rules: &["702.77a", "702.77b"],
    params: &[N_PARAM, COST_PARAM],
    multiplicity: Multiplicity::Independent,
    expand: expand_reinforce,
};

/// CR 702.77a, 702.77b.
fn expand_reinforce(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let mut cost = cost_param(a)?;
    cost.push(CostAST::Discard {
        selector: self_ref(),
        count: literal(1),
        random: None,
    });
    Ok(expansion(vec![activated(
        in_zones(a.base(0), &[Zone::Hand]),
        cost,
        None,
        target0(PredicateAST::IsCreature),
        vec![put_counters(the_target(), PLUS_ONE, literal(n))],
    )]))
}

// CR 702.84
// CR 702.84a
/// UNEARTH [cost] (CR 702.84), parameter `cost` (required, one CostAST): k0 ACTIVATED with
/// `functionsIn: ["GRAVEYARD"]`, cost `[cost]`, timing `SORCERY`. Effect: `MOVE{objects: SELF,
/// toZone: BATTLEFIELD}`; `REMEMBER{key: "unearth.returned", into: MEMORY, value: 1}`;
/// `CREATE_CONTINUOUS_EFFECT{[CHAR layer 6 on SELF {"op":"ADD_KEYWORD","keyword":"HASTE"}],
/// PERMANENT}` (it gains haste, CR 613.1f); `CREATE_DELAYED_TRIGGER{PHASE_STEP END of any
/// player, oneShot, captures {"$unearthed": SELF}, [MOVE{objects: $unearthed, toZone: EXILE}]}`
/// (CR 603.7). k1 REPLACEMENT with condition `COMPARE GE {"MEMORY":"unearth.returned"} 1`:
/// `ZONE_CHANGE` of SELF from `BATTLEFIELD`, `to` set to `EXILE` (if it would leave the
/// battlefield, exile it instead).
const UNEARTH: KeywordMacro = KeywordMacro {
    id: "UNEARTH",
    name: "Unearth",
    cr_ref: "702.84",
    cr_rules: &["702.84a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_unearth,
};

/// CR 702.84a, 603.7, 613.1f.
fn expand_unearth(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let mut haste = Modification::new("ADD_KEYWORD");
    haste
        .params
        .insert(KEYWORD.to_owned(), Value::String("HASTE".to_owned()));
    let effect = vec![
        move_to(self_ref(), Zone::Battlefield),
        Instruction::Remember {
            key: UNEARTH_KEY.to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(literal(1)),
        },
        Instruction::CreateContinuousEffect {
            effects: vec![char_effect(Layer::L6, self_ref(), haste)],
            duration: DurationAST::Permanent,
            lock_affected_set: None,
        },
        delayed_on_self(
            Trigger::PhaseStep {
                step: StepId::End,
                whose: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
            },
            UNEARTH_VAR,
            |p| move_to(p, Zone::Exile),
        ),
    ];
    let k0 = activated(
        in_zones(a.base(0), &[Zone::Graveyard]),
        cost,
        Some(ActivationTiming::Sorcery),
        None,
        effect,
    );
    let k1 = replacement(
        with_condition(a.base(1), remembered_at_least_one(UNEARTH_KEY)),
        EventKind::ZoneChange,
        Some(BTreeMap::from([(
            "from".to_owned(),
            FilterValue::Zone(Zone::Battlefield),
        )])),
        self_ref(),
        vec![ReplacementOp::ModifyEvent {
            set: BTreeMap::from([("to".to_owned(), FilterValue::Zone(Zone::Exile))]),
        }],
        None,
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.87
// CR 702.87a
/// LEVEL UP [cost] (CR 702.87), parameter `cost` (required, one CostAST): k0 ACTIVATED, cost
/// `[cost]`, timing `SORCERY`, effect `PUT_COUNTERS{objects: SELF, kind: "level", count:
/// {"LITERAL":1}}`.
const LEVEL_UP: KeywordMacro = KeywordMacro {
    id: "LEVEL_UP",
    name: "Level Up",
    cr_ref: "702.87",
    cr_rules: &["702.87a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_level_up,
};

/// CR 702.87a: "Put a level counter on this permanent. Activate only as a sorcery."
fn expand_level_up(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    Ok(expansion(vec![activated(
        a.base(0),
        cost,
        Some(ActivationTiming::Sorcery),
        None,
        vec![put_counters(self_ref(), LEVEL, literal(1))],
    )]))
}

// CR 702.97
// CR 702.97a
/// SCAVENGE [cost] (CR 702.97), parameter `cost` (required, one CostAST): k0 ACTIVATED with
/// `functionsIn: ["GRAVEYARD"]`, cost `[cost, EXILE_FROM_ZONE{zone: GRAVEYARD, selector: SELF,
/// count: 1}]`, timing `SORCERY`, target slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],
/// "pred":"IS_CREATURE"}`, effect `PUT_COUNTERS{objects: TARGET 0, kind: "+1/+1", count:
/// {"ATTR":{"ref":"SOURCE_LKI","attr":"POWER"}}}` (the power of the exiled card).
const SCAVENGE: KeywordMacro = KeywordMacro {
    id: "SCAVENGE",
    name: "Scavenge",
    cr_ref: "702.97",
    cr_rules: &["702.97a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_scavenge,
};

/// CR 702.97a.
fn expand_scavenge(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    cost.push(CostAST::ExileFromZone {
        zone: Zone::Graveyard,
        selector: self_ref(),
        count: Some(literal(1)),
        min_total_mv: None,
    });
    Ok(expansion(vec![activated(
        in_zones(a.base(0), &[Zone::Graveyard]),
        cost,
        Some(ActivationTiming::Sorcery),
        target0(PredicateAST::IsCreature),
        vec![put_counters(
            the_target(),
            PLUS_ONE,
            attr(ReferenceAST::SourceLki, ObjectAttr::Power),
        )],
    )]))
}

// ---------------------------------------------------------------------------------------------
// Triggered abilities
// ---------------------------------------------------------------------------------------------

// CR 702.68
// CR 702.68a
// CR 702.68b
/// FRENZY N (CR 702.68), parameter `n` (required count, at least 1): k0 TRIGGERED on
/// `ATTACKER_UNBLOCKED` of SELF ("attacks and isn't blocked"). Effect: this creature gets
/// +N/+0 until end of turn (`CREATE_CONTINUOUS_EFFECT`, CHAR 7c `MODIFY_PT`). Each instance
/// triggers separately (CR 702.68b).
const FRENZY: KeywordMacro = KeywordMacro {
    id: "FRENZY",
    name: "Frenzy",
    cr_ref: "702.68",
    cr_rules: &["702.68a", "702.68b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_frenzy,
};

/// CR 702.68a.
fn expand_frenzy(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a.base(0),
        self_event(EventKind::AttackerUnblocked),
        vec![pump_until_end_of_turn(self_ref(), n, 0)],
    ))]))
}

// CR 702.69
// CR 702.69a
// CR 702.69b
/// GRAVESTORM (CR 702.69): k0 TRIGGERED with `functionsIn: ["STACK"]` on `CAST` of SELF. Effect:
/// `REPEAT{times: {"HISTORY":{"CREATURES_DIED_THIS_TURN":{}}}, body: [COPY_SPELL_OR_ABILITY
/// {objects: SELF, newTargets: true}]}` (storm's [`copy_self_times`]; the nearest history query
/// to "each permanent that was put into a graveyard from the battlefield this turn", see the seam
/// gaps). Copies are not cast (CR 707.10); new targets may be chosen (CR 707.10c). Each instance
/// triggers separately (CR 702.69b).
const GRAVESTORM: KeywordMacro = KeywordMacro {
    id: "GRAVESTORM",
    name: "Gravestorm",
    cr_ref: "702.69",
    cr_rules: &["702.69a", "702.69b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_gravestorm,
};

/// CR 702.69a.
fn expand_gravestorm(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let count = ValueExpressionAST::History(Box::new(HistoryQuery::CreaturesDiedThisTurn {
        condition: None,
    }));
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        in_zones(a.base(0), &[Zone::Stack]),
        self_event(EventKind::Cast),
        vec![copy_self_times(count)],
    ))]))
}

// CR 702.70
// CR 702.70a
// CR 702.70b
/// POISONOUS N (CR 702.70), parameter `n` (required count, at least 1): k0 TRIGGERED on
/// `DAMAGE_DEALT` of SELF with the filters `combat: true` and `recipient: IS_PLAYER`. Effect:
/// `PUT_COUNTERS{objects: {"ref":"THAT_PLAYER"}, kind: "poison", count: {"LITERAL":N}}`
/// (CR 104.3d). Each instance triggers separately (CR 702.70b).
const POISONOUS: KeywordMacro = KeywordMacro {
    id: "POISONOUS",
    name: "Poisonous",
    cr_ref: "702.70",
    cr_rules: &["702.70a", "702.70b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_poisonous,
};

/// CR 702.70a.
fn expand_poisonous(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a.base(0),
        combat_damage_to_player(self_ref()),
        vec![put_counters(
            ObjectSelectorAST::Ref(ReferenceAST::ThatPlayer),
            POISON,
            literal(n),
        )],
    ))]))
}

// CR 702.72
// CR 702.72a
// CR 702.72b
// CR 702.72c
/// CHAMPION AN [object] (CR 702.72), parameter `quality` (required `ObjectSelectorAST`; a
/// reference `r` means `SAME_AS r`; a filter's predicate is used, a count or ordering is
/// refused): two linked TRIGGERED abilities (CR 702.72b, 607) sharing `linkIds:
/// ["<id>.link"]`. k0 on `ENTERS` of SELF: `UNLESS{payer: CONTROLLER, cost: [EXILE_FROM_ZONE
/// {zone: BATTLEFIELD, selector: {"zones":["BATTLEFIELD"]} AND[quality, NOT SAME_AS SELF,
/// CONTROLLED_BY CONTROLLER], count: 1}], body: [SACRIFICE{player: CONTROLLER, selector: SELF,
/// count: 1}]}` (the exiled permanent is championed, CR 702.72c). k1 on `LEAVES_BATTLEFIELD` of
/// SELF: `MOVE{objects: {"ref":"LINKED","linkId":"<id>.link"}, toZone: BATTLEFIELD,
/// underControlOf: {"ref":"OWNER"}}`.
const CHAMPION: KeywordMacro = KeywordMacro {
    id: "CHAMPION",
    name: "Champion",
    cr_ref: "702.72",
    cr_rules: &["702.72a", "702.72b", "702.72c"],
    params: &[ParamSpec {
        name: QUALITY,
        kind: ParamKind::Quality,
        required: true,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_champion,
};

/// CR 702.72a, 702.72b, 702.72c, 607.
fn expand_champion(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let sel = a.selector(QUALITY)?.ok_or_else(|| a.missing(QUALITY))?;
    let mut parts: Vec<PredicateAST> = quality_predicate(a, sel)?.into_iter().collect();
    parts.push(not_self());
    parts.push(yours());
    let link = link_id(a);
    let exile_another = CostAST::ExileFromZone {
        zone: Zone::Battlefield,
        selector: on_battlefield(PredicateAST::And(parts)),
        count: Some(literal(1)),
        min_total_mv: None,
    };
    let k0 = triggered(
        with_link(a.base(0), &link),
        self_event(EventKind::Enters),
        vec![Instruction::Unless {
            mandatory: None,
            first_payer: None,
            cost_x: None,
            cost_times: None,
            unpaid_bind: None,
            mana_cost_of: None,
            mana_cost_less: None,
            if_paid: None,
            payer: controller(),
            cost: vec![exile_another],
            body: vec![Instruction::Sacrifice {
                player: controller(),
                selector: self_ref(),
                count: literal(1),
                choice: None,
            }],
        }],
    );
    let k1 = triggered(
        with_link(a.base(1), &link),
        self_event(EventKind::LeavesBattlefield),
        vec![Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: ObjectSelectorAST::Ref(linked(&link)),
            to_zone: Zone::Battlefield,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: Some(PlayerSelectorAST::Ref(ReferenceAST::Owner)),
            transformed: None,
            choice: None,
        }],
    );
    Ok(expansion(vec![
        AbilityAST::Triggered(k0),
        AbilityAST::Triggered(k1),
    ]))
}

// CR 702.75
// CR 702.75a
/// HIDEAWAY N (CR 702.75), parameter `n` (required count, at least 1): k0 TRIGGERED on `ENTERS`
/// of SELF, `linkIds: ["<id>.link"]`. Effect, with `LOOKED` = `SAME_AS {"ref":"REMEMBERED",
/// "key":"hideaway.looked"}`:
/// 1. `REMEMBER{key: "hideaway.looked", into: MEMORY, objects: {"zones":["LIBRARY"],"count":
///    {"LITERAL":N},"ordering":{"by":"ZONE_POSITION","direction":"ASC"},"pred":"OWNED_BY",
///    "player":CONTROLLER}}` (the top N cards of your library);
/// 2. `LOOK_AT{objects: {"ref":"REMEMBERED","key":"hideaway.looked"}, player: CONTROLLER}`;
/// 3. `MOVE{objects: {"zones":["LIBRARY"],"count":{"LITERAL":1}} + LOOKED, toZone: EXILE,
///    faceDown: true}` (exile one of them face down);
/// 4. `REMEMBER{key: "<id>.link", into: LINKED, objects: {"zones":["EXILE"]} AND[LOOKED,
///    FACE_DOWN]}` (the exiled card, for the linked abilities);
/// 5. `MOVE{objects: {"zones":["LIBRARY"]} + LOOKED, toZone: LIBRARY, position: BOTTOM}` (the
///    rest on the bottom in a random order).
const HIDEAWAY: KeywordMacro = KeywordMacro {
    id: "HIDEAWAY",
    name: "Hideaway",
    cr_ref: "702.75",
    cr_rules: &["702.75a"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_hideaway,
};

/// CR 702.75a.
fn expand_hideaway(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let link = link_id(a);
    let top_n = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Library]),
        count: Some(Box::new(literal(n))),
        ordering: Some(Ordering {
            by: OrderKey::ZonePosition,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(PredicateAST::OwnedBy {
            player: controller(),
        })),
    });
    let looked = || PredicateAST::SameAs {
        reference: remembered(HIDEAWAY_LOOKED_KEY),
    };
    let effect = vec![
        Instruction::Remember {
            key: HIDEAWAY_LOOKED_KEY.to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Objects(top_n),
        },
        Instruction::LookAt {
            objects: ObjectSelectorAST::Ref(remembered(HIDEAWAY_LOOKED_KEY)),
            player: controller(),
        },
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: select(&[Zone::Library], Some(1), looked()),
            to_zone: Zone::Exile,
            position: None,
            face_down: Some(true),
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        },
        Instruction::Remember {
            key: link.clone(),
            into: MemoryStore::Linked,
            source: RememberSource::Objects(select(
                &[Zone::Exile],
                None,
                PredicateAST::And(vec![looked(), PredicateAST::FaceDown]),
            )),
        },
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: select(&[Zone::Library], None, looked()),
            to_zone: Zone::Library,
            position: Some(Position::Bottom),
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        },
    ];
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        with_link(a.base(0), &link),
        self_event(EventKind::Enters),
        effect,
    ))]))
}

// CR 702.78
// CR 702.78a
// CR 702.78b
/// CONSPIRE (CR 702.78): k0 STATIC with `functionsIn: ["STACK"]`: RULE `ADDITIONAL_COST_REQUIRE
/// {cost: [TAP_OBJECTS{selector: {"zones":["BATTLEFIELD"]} AND[IS_CREATURE, UNTAPPED,
/// CONTROLLED_BY CONTROLLER, SHARES], count: {"LITERAL":2}}], keyword, objects: SELF, optional:
/// true}` with `SHARES` = `OR` over the five color words C of `AND[HAS_COLOR C, COMPARE GE (COUNT
/// {"zones":["STACK"]} AND[SAME_AS SELF, HAS_COLOR C]) 1]` (shares a color with this spell);
/// k1 TRIGGERED with `functionsIn: ["STACK"]` on `CAST` of SELF, intervening if (CR 603.4)
/// "its conspire cost was paid" (`COMPARE GE {"MEMORY":"costPaid.conspire@<k0 id>"} 1`), effect
/// `COPY_SPELL_OR_ABILITY{objects: SELF, newTargets: true}` (CR 707.10c). Each instance is paid
/// and triggers separately (CR 702.78b).
const CONSPIRE: KeywordMacro = KeywordMacro {
    id: "CONSPIRE",
    name: "Conspire",
    cr_ref: "702.78",
    cr_rules: &["702.78a", "702.78b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_conspire,
};

/// CR 702.78a, 603.4, 707.10c.
fn expand_conspire(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let key = format!("conspire@{}", a.ability_id(0));
    let shares = PredicateAST::Or(
        COLOR_WORDS
            .iter()
            .map(|c| {
                PredicateAST::And(vec![
                    has_color(c),
                    exists(select(
                        &[Zone::Stack],
                        None,
                        PredicateAST::And(vec![is_self(), has_color(c)]),
                    )),
                ])
            })
            .collect(),
    );
    let tap_two = CostAST::TapObjects {
        selector: on_battlefield(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Untapped,
            yours(),
            shares,
        ])),
        count: literal(2),
    };
    let k0 = static_rules(
        in_zones(a.base(0), &[Zone::Stack]),
        vec![keyword_rule(
            a,
            RuleKind::AdditionalCostRequire,
            Some(vec![tap_two]),
            vec![
                ("optional", Value::Bool(true)),
                ("costInstance", Value::String(key.clone())),
            ],
        )?],
    );
    let mut k1 = triggered(
        in_zones(a.base(1), &[Zone::Stack]),
        self_event(EventKind::Cast),
        vec![Instruction::CopySpellOrAbility {
            grants: None,
            for_each_target: None,
            objects: self_ref(),
            new_targets: Some(true),
            copier: None,
            except: None,
        }],
    );
    k1.intervening_if = Some(paid(&key));
    Ok(expansion(vec![k0, AbilityAST::Triggered(k1)]))
}

// CR 702.88
// CR 702.88a
// CR 702.88b
// CR 702.88c
/// REBOUND (CR 702.88): k0 REPLACEMENT with `functionsIn: ["STACK"]` matching `ZONE_CHANGE` of
/// SELF with the filters `from: STACK`, `to: GRAVEYARD`, `resolving: true` and `castFrom: HAND`
/// ("if this spell was cast from your hand, instead of putting it into your graveyard as it
/// resolves"), `replaceWith [INSTEAD [MOVE{objects: SELF, toZone: EXILE},
/// CREATE_DELAYED_TRIGGER{PHASE_STEP UPKEEP of CONTROLLER, oneShot, captures {"$reboundCard":
/// SELF}, [MAY{CONTROLLER, [CAST_FROM{objects: $reboundCard, withoutPaying: true}]}]}]]`
/// (CR 603.7; the cast follows the alternative-cost rules, CR 702.88b). Redundant
/// (CR 702.88c).
const REBOUND: KeywordMacro = KeywordMacro {
    id: "REBOUND",
    name: "Rebound",
    cr_ref: "702.88",
    cr_rules: &["702.88a", "702.88b", "702.88c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_rebound,
};

/// CR 702.88a, 702.88b, 603.7.
fn expand_rebound(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let filters = BTreeMap::from([
        ("from".to_owned(), FilterValue::Zone(Zone::Stack)),
        ("to".to_owned(), FilterValue::Zone(Zone::Graveyard)),
        ("resolving".to_owned(), FilterValue::Bool(true)),
        ("castFrom".to_owned(), FilterValue::Zone(Zone::Hand)),
    ]);
    let recast = delayed_on_self(
        Trigger::PhaseStep {
            step: StepId::Upkeep,
            whose: controller(),
        },
        REBOUND_VAR,
        |card| {
            you_may(vec![Instruction::CastFrom {
                caster: None,
                max_spells: None,
                max_mana_value: None,
                offer: None,
                spell_filter: None,
                exile_on_graveyard: None,
                spend_as: None,
                lands: None,
                objects: card,
                without_paying: Some(true),
                alt_cost: None,
                transformed: None,
            }])
        },
    );
    Ok(expansion(vec![replacement(
        in_zones(a.base(0), &[Zone::Stack]),
        EventKind::ZoneChange,
        Some(filters),
        self_ref(),
        vec![ReplacementOp::Instead {
            instructions: vec![move_to(self_ref(), Zone::Exile), recast],
        }],
        None,
    )]))
}

// CR 702.91
// CR 702.91a
// CR 702.91b
/// BATTLE CRY (CR 702.91): k0 TRIGGERED on `ATTACKS` of SELF. Effect: each other attacking
/// creature gets +1/+0 until end of turn (`CREATE_CONTINUOUS_EFFECT`, CHAR 7c `MODIFY_PT` on
/// `{"zones":["BATTLEFIELD"]} AND[IS_CREATURE, ATTACKING, NOT SAME_AS SELF]`, the set fixed when
/// the effect begins, CR 611.2c). Each instance triggers separately (CR 702.91b).
const BATTLE_CRY: KeywordMacro = KeywordMacro {
    id: "BATTLE_CRY",
    name: "Battle Cry",
    cr_ref: "702.91",
    cr_rules: &["702.91a", "702.91b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_battle_cry,
};

/// CR 702.91a.
fn expand_battle_cry(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let others = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Attacking,
        not_self(),
    ]));
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a.base(0),
        self_event(EventKind::Attacks),
        vec![pump_until_end_of_turn(others, 1, 0)],
    ))]))
}

// CR 702.92
// CR 702.92a
/// LIVING WEAPON (CR 702.92): k0 TRIGGERED on `ENTERS` of SELF. Effect: `CREATE_TOKEN{inline:
/// {"cardTypes":["Creature"],"subtypes":["Augmented","Germ"],"colors":["black"],"power":0,
/// "toughness":0}, count: 1, modifiers: {"rememberAs":"livingWeapon.germ"}, controller:
/// CONTROLLER}` then `ATTACH{objects: SELF, to: {"ref":"REMEMBERED","key":
/// "livingWeapon.germ"}}`.
const LIVING_WEAPON: KeywordMacro = KeywordMacro {
    id: "LIVING_WEAPON",
    name: "Living Weapon",
    cr_ref: "702.92",
    cr_rules: &["702.92a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_living_weapon,
};

/// CR 702.92a: "create a 0/0 black Augmented Germ creature token, then attach this Equipment to
/// it."
fn expand_living_weapon(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let germ = TokenSource::Inline(BTreeMap::from([
        ("cardTypes".to_owned(), Value::from(vec!["Creature"])),
        (
            "subtypes".to_owned(),
            Value::from(vec!["Augmented", "Germ"]),
        ),
        ("colors".to_owned(), Value::from(vec!["black"])),
        ("power".to_owned(), Value::from(0)),
        ("toughness".to_owned(), Value::from(0)),
    ]));
    let effect = vec![
        Instruction::CreateToken {
            token: germ,
            count: literal(1),
            modifiers: Some(BTreeMap::from([(
                "rememberAs".to_owned(),
                Value::String(GERM_KEY.to_owned()),
            )])),
            controller: Some(controller()),
        },
        Instruction::Attach {
            objects: self_ref(),
            to: ObjectSelectorAST::Ref(remembered(GERM_KEY)),
        },
    ];
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a.base(0),
        self_event(EventKind::Enters),
        effect,
    ))]))
}

// CR 702.94
// CR 702.94a
// CR 702.94b
/// MIRACLE [cost] (CR 702.94), parameter `cost` (required, one CostAST): a static ability linked
/// to a triggered ability (CR 603.11, 607), both with `functionsIn: ["HAND"]` and `linkIds:
/// ["<id>.link"]`. k0 STATIC: RULE `DRAW_RULE {cost: [cost], keyword, objects: SELF, reveal:
/// "MAY", firstDrawThisTurn: true}` (you may reveal this card as you draw it if it is the first
/// card you drew this turn; the draw event then carries `miracle: true`, and the card stays
/// revealed, CR 702.94b). k1 TRIGGERED on `DRAWN` of SELF with the filter `miracle: true` ("when
/// you reveal this card this way"): `MAY{CONTROLLER, [CAST_FROM{objects: SELF, altCost:
/// [cost]}]}`.
///
/// A grant can have `costFromMana: true` in place of `cost`, with `reduce: n`: the mana cost of the
/// card, less n generic mana. The host puts that cost in for a card ([`own_miracle`]) before it
/// expands the keyword, which gives nothing without one.
const MIRACLE: KeywordMacro = KeywordMacro {
    id: "MIRACLE",
    name: "Miracle",
    cr_ref: "702.94",
    cr_rules: &["702.94a", "702.94b"],
    params: MIRACLE_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_miracle,
};

const MIRACLE_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        required: false,
        ..COST_PARAM
    },
    ParamSpec {
        name: "costFromMana",
        kind: ParamKind::Flag,
        required: false,
    },
    ParamSpec {
        name: "reduce",
        kind: ParamKind::Count,
        required: false,
    },
];

/// CR 118.7, 702.94a. The miracle keyword `k` with the cost that it has for a card with the mana
/// cost `mana`. `None` for a computed cost of a card without a mana cost (CR 118.6).
pub(crate) fn own_miracle(
    k: &fineprint_dsl::ability::KeywordInstanceAST,
    mana: Option<&fineprint_dsl::mana::ManaCostDSL>,
) -> Option<fineprint_dsl::ability::KeywordInstanceAST> {
    use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
    let mut out = k.clone();
    let Some(params) = &mut out.params else {
        return Some(out);
    };
    if params.remove("costFromMana").is_none() {
        return Some(out);
    }
    let mut off = params
        .remove("reduce")
        .and_then(|n| u32::try_from(n.as_u64()?).ok())
        .unwrap_or(0);
    let symbols = mana?.symbols().iter().map(|s| match s {
        ManaSymbol::Generic(n) => {
            let less = off.min(*n);
            off -= less;
            ManaSymbol::Generic(*n - less)
        }
        other => *other,
    });
    let mana = ManaCostDSL::new(symbols.collect::<Vec<_>>()).ok()?;
    let cost = serde_json::to_value(CostAST::PayMana { mana }).ok()?;
    params.insert(COST.to_owned(), cost);
    Some(out)
}

/// CR 702.94a, 702.94b.
fn expand_miracle(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let reduced = a.count("reduce")?.is_some();
    let cost = match (a.raw(COST).is_some(), a.flag("costFromMana")?) {
        (true, None) if !reduced => cost_param(a)?,
        (false, Some(true)) => return Ok(expansion(vec![])),
        (false, None) if !reduced => return Err(a.missing(COST)),
        _ => return Err(a.bad("costFromMana", "expected true in place of cost")),
    };
    let link = link_id(a);
    let reveal = keyword_rule(
        a,
        RuleKind::DrawRule,
        Some(cost.clone()),
        vec![
            ("reveal", Value::String("MAY".to_owned())),
            ("firstDrawThisTurn", Value::Bool(true)),
        ],
    )?;
    let k0 = static_rules(
        with_link(in_zones(a.base(0), &[Zone::Hand]), &link),
        vec![reveal],
    );
    let revealed = BTreeMap::from([("miracle".to_owned(), FilterValue::Bool(true))]);
    let k1 = triggered(
        with_link(in_zones(a.base(1), &[Zone::Hand]), &link),
        event(EventKind::Drawn, self_ref(), Some(revealed), None),
        vec![you_may(vec![Instruction::CastFrom {
            caster: None,
            max_spells: None,
            max_mana_value: None,
            offer: None,
            spell_filter: None,
            exile_on_graveyard: None,
            spend_as: None,
            lands: None,
            objects: self_ref(),
            without_paying: None,
            alt_cost: Some(cost),
            transformed: None,
        }])],
    );
    Ok(expansion(vec![k0, AbilityAST::Triggered(k1)]))
}

// CR 702.95
// CR 702.95a
// CR 702.95b
// CR 702.95c
// CR 702.95d
/// SOULBOND (CR 702.95): two TRIGGERED abilities, both `optional: true` ("you may pair"), with
/// `U` = `AND[IS_CREATURE, CONTROLLED_BY CONTROLLER, NOT HAS_DESIGNATION PAIRED]` (an unpaired
/// creature you control, CR 702.95b, 702.95d) and `E(p)` = `COMPARE GE (COUNT
/// {"zones":["BATTLEFIELD"]} p) 1`:
/// - k0 on `ENTERS` of SELF, intervening if (CR 603.4, 702.95c) `AND[E(AND[SAME_AS SELF, U]),
///   E(AND[NOT SAME_AS SELF, U])]`: `SET_DESIGNATION{kind: "PAIRED", value: true, to:
///   {"zones":["BATTLEFIELD"],"count":{"LITERAL":1}} AND[NOT SAME_AS SELF, U]}`;
/// - k1 on `ENTERS` of `AND[IS_CREATURE, CONTROLLED_BY CONTROLLER, NOT SAME_AS SELF]` ("another
///   creature you control"), bind `{"object":"$soulbondOther"}`, intervening if `AND[E(AND[
///   SAME_AS SELF, U]), E(AND[SAME_AS $soulbondOther, U])]`: `SET_DESIGNATION{kind: "PAIRED",
///   value: true, to: {"ref":"BOUND","var":"$soulbondOther"}}`.
///
/// The designation pairs `to` with this creature (the ability's source).
const SOULBOND: KeywordMacro = KeywordMacro {
    id: "SOULBOND",
    name: "Soulbond",
    cr_ref: "702.95",
    cr_rules: &["702.95a", "702.95b", "702.95c", "702.95d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_soulbond,
};

/// CR 702.95a, 702.95b, 702.95c, 702.95d, 603.4.
fn expand_soulbond(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let unpaired_yours = |who: PredicateAST| {
        on_battlefield(PredicateAST::And(vec![
            who,
            PredicateAST::IsCreature,
            yours(),
            unpaired(),
        ]))
    };
    let pair = |to: ObjectSelectorAST| Instruction::SetDesignation {
        kind: PAIRED.to_owned(),
        value: DesignationValue::Flag(true),
        to: Some(EventSubject::Object(to)),
    };
    let other_bound = || PredicateAST::SameAs {
        reference: ReferenceAST::Bound {
            var: SOULBOND_VAR.to_owned(),
        },
    };
    let partner = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: Some(Box::new(literal(1))),
        ordering: None,
        predicate: Some(Box::new(PredicateAST::And(vec![
            not_self(),
            PredicateAST::IsCreature,
            yours(),
            unpaired(),
        ]))),
    });
    let mut k0 = triggered(
        a.base(0),
        self_event(EventKind::Enters),
        vec![pair(partner)],
    );
    k0.intervening_if = Some(PredicateAST::And(vec![
        exists(unpaired_yours(is_self())),
        exists(unpaired_yours(not_self())),
    ]));
    k0.optional = Some(true);
    let another = filter(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        yours(),
        not_self(),
    ]));
    let mut k1 = triggered(
        a.base(1),
        event(
            EventKind::Enters,
            another,
            None,
            Some(BTreeMap::from([(
                "object".to_owned(),
                SOULBOND_VAR.to_owned(),
            )])),
        ),
        vec![pair(bound(SOULBOND_VAR))],
    );
    k1.intervening_if = Some(PredicateAST::And(vec![
        exists(unpaired_yours(is_self())),
        exists(unpaired_yours(other_bound())),
    ]));
    k1.optional = Some(true);
    Ok(expansion(vec![
        AbilityAST::Triggered(k0),
        AbilityAST::Triggered(k1),
    ]))
}

// ---------------------------------------------------------------------------------------------
// Spell abilities
// ---------------------------------------------------------------------------------------------

// CR 702.99
// CR 702.99a
// CR 702.99b
// CR 702.99c
/// CIPHER (CR 702.99): two linked abilities sharing `linkIds: ["<id>.link"]`.
/// - k0 SPELL with `functionsIn: ["STACK"]`: `IF{cond: COMPARE GE (COUNT {"zones":["STACK"]}
///   AND[SAME_AS SELF, IS_CARD_OR_TOKEN]) 1 (this spell is represented by a card), then:
///   [MAY{CONTROLLER, [REMEMBER{key: "<id>.link", into: LINKED, objects: {"zones":
///   ["BATTLEFIELD"],"count":{"LITERAL":1}} AND[IS_CREATURE, CONTROLLED_BY CONTROLLER]},
///   MOVE{objects: SELF, toZone: EXILE}]}]}` (exile this card encoded on a creature you
///   control, CR 702.99b).
/// - k1 STATIC with `functionsIn: ["EXILE"]` and condition `COMPARE GE (COUNT
///   {"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"LINKED","linkId":"<id>.link"}) 1` (it stays
///   encoded while that creature is on the battlefield, CR 702.99c): CHAR layer 6 on
///   `{"ref":"LINKED","linkId":"<id>.link"}`, `{"op":"ADD_ABILITY","ability": T}` with `T` a
///   TRIGGERED ability on `DAMAGE_DEALT` of SELF (the creature) with the filters `combat: true`
///   and `recipient: IS_PLAYER`: `MAY{CONTROLLER, [NATIVE_EFFECT{"id":
///   "native.copy.cast_copy_of_card","version":1,"objects":{"ref":"LINKED","linkId":
///   "<id>.link"},"withoutPaying":true}]}` (copy the encoded card and cast the copy without
///   paying its mana cost; no DSL instruction casts a copy of a card).
const CIPHER: KeywordMacro = KeywordMacro {
    id: "CIPHER",
    name: "Cipher",
    cr_ref: "702.99",
    cr_rules: &["702.99a", "702.99b", "702.99c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_cipher,
};

/// CR 702.99a, 702.99b, 702.99c, 607, 613.1f.
fn expand_cipher(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let link = link_id(a);
    let encoded_on = ObjectSelectorAST::Ref(linked(&link));
    let is_card = exists(select(
        &[Zone::Stack],
        None,
        PredicateAST::And(vec![is_self(), PredicateAST::IsCardOrToken]),
    ));
    let encode = Instruction::If {
        cond: is_card,
        then: vec![you_may(vec![
            Instruction::Remember {
                key: link.clone(),
                into: MemoryStore::Linked,
                source: RememberSource::Objects(select(
                    &[Zone::Battlefield],
                    Some(1),
                    PredicateAST::And(vec![PredicateAST::IsCreature, yours()]),
                )),
            },
            move_to(self_ref(), Zone::Exile),
        ])],
        otherwise: None,
    };
    let k0 = AbilityAST::Spell(SpellAbilityAST {
        base: with_link(in_zones(a.base(0), &[Zone::Stack]), &link),
        targets: None,
        modes: None,
        effect: vec![encode],
    });
    let cast_copy = native(
        a,
        CAST_COPY_NATIVE,
        &encoded_on,
        vec![("withoutPaying", Value::Bool(true))],
    )?;
    let granted = AbilityAST::Triggered(triggered(
        AbilityBase::new(format!("{}.granted", a.ability_id(1))),
        combat_damage_to_player(self_ref()),
        vec![you_may(vec![cast_copy])],
    ));
    let mut grant = Modification::new("ADD_ABILITY");
    grant
        .params
        .insert("ability".to_owned(), json(a, "ability", &granted)?);
    let still_encoded = exists(on_battlefield(PredicateAST::SameAs {
        reference: linked(&link),
    }));
    let k1 = AbilityAST::Static(StaticAbilityAST {
        base: with_condition(
            with_link(in_zones(a.base(1), &[Zone::Exile]), &link),
            still_encoded,
        ),
        effects: vec![char_effect(Layer::L6, encoded_on, grant)],
    });
    Ok(expansion(vec![k0, k1]))
}
