// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The cost and cast-modifying keyword macros (REQ-DSL-014, SRS 14.7): bargain, bestow, blitz,
//! buyback, casualty, dash, disturb, entwine, escalate, escape, evoke, flashback, foretell,
//! freerunning, gift, harmonize, impending, kicker (and multikicker), madness, offspring,
//! overload, plot, spree, squad and warp. Each expands into generic nodes only: `ALT_COST_GRANT`,
//! `ADDITIONAL_COST_REQUIRE`, `CAST_PERMISSION`, `COST_REDUCTION` and `HASTE_AS_THOUGH` RULE
//! effects of STATIC abilities, TRIGGERED abilities and REPLACEMENT abilities. No macro sets a
//! [`KeywordFacts`] flag. The exact expansions, parameter keys and the seam gaps are listed in
//! `docs/DECISIONS.md`, "#72 FP-070 — Cost keyword macros".
//!
//! The module also holds the casting-side checks the macros cannot express as nodes:
//! [`check_cost_choice`] (at most one alternative cost, CR 118.9a, 601.2b; any number of
//! additional costs, CR 118.8a) and [`record_spell_history`] (the costs paid, recorded in the
//! spell history at CR 601.2i so the permanent can see them, CR 400.7d, 607.2i).
//!
//! # Conventions
//!
//! - Every RULE effect carries `"keyword": <ID>` and `"objects": {"ref":"SELF"}`; the macro's
//!   `cost` parameter (a non-empty CostAST list) is the RULE's typed `cost` member, copied
//!   verbatim (a cost with X stays unevaluated, CR 107.3a).
//! - "Its [keyword] cost was paid" is the predicate `{"pred":"COMPARE","cmp":"GE","lhs":
//!   {"MEMORY":"costPaid.<key>"},"rhs":{"LITERAL":1}}` and "the number of times it was paid" is
//!   `{"MEMORY":"costPaid.<key>"}`, `<key>` the lowercase keyword id (the key
//!   [`record_spell_history`] uses). It is an intervening "if" (CR 603.4) on triggers and the
//!   ability `condition` on static and replacement abilities.
//! - Delayed triggers "at the beginning of the next end step" are `CREATE_DELAYED_TRIGGER` with
//!   a `PHASE_STEP` `END` trigger of any player, `oneShot: true`, capturing `{"ref":"SELF"}`.
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, Affected, CharacteristicEffect, CostAST, EventKind, EventMatcher,
    EventSubject, FilterValue, Layer, Modification, ReplacementAbilityAST, ReplacementMatch,
    ReplacementOp, RuleKind, RuleModification, StaticAbilityAST, StaticEffect, StepId, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::effect::{Instruction, NativeEffectAST, TokenSource};
use fineprint_dsl::expr::{
    Cmp, MathOp, ObjectAttr, ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST,
    ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef, Zone,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};
use crate::memory::SpellHistory;

/// The cost and cast-modifying keyword ids, ascending (REQ-DSL-014).
pub const COST_IDS: &[&str] = &[
    BARGAIN.id,
    BESTOW.id,
    BLITZ.id,
    BUYBACK.id,
    CASUALTY.id,
    DASH.id,
    DISTURB.id,
    ENTWINE.id,
    ESCALATE.id,
    ESCAPE.id,
    EVOKE.id,
    FLASHBACK.id,
    FORETELL.id,
    FREERUNNING.id,
    GIFT.id,
    HARMONIZE.id,
    IMPENDING.id,
    KICKER.id,
    MADNESS.id,
    OFFSPRING.id,
    OVERLOAD.id,
    PLOT.id,
    SPREE.id,
    SQUAD.id,
    WARP.id,
];

/// Registers the twenty-five cost and cast-modifying macros (REQ-DSL-014) on `r`; it composes
/// with [`super::register_evergreen`] and [`super::register_combat`] in any order (the families
/// share no id).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_costs(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        BARGAIN,
        BESTOW,
        BLITZ,
        BUYBACK,
        CASUALTY,
        DASH,
        DISTURB,
        ENTWINE,
        ESCALATE,
        ESCAPE,
        EVOKE,
        FLASHBACK,
        FORETELL,
        FREERUNNING,
        GIFT,
        HARMONIZE,
        IMPENDING,
        KICKER,
        MADNESS,
        OFFSPRING,
        OVERLOAD,
        PLOT,
        SPREE,
        SQUAD,
        WARP,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Cost choices and spell history (CR 118.8a, 118.9a, 601.2b, 601.2i, 400.7d, 607.2i)
// ---------------------------------------------------------------------------------------------

/// How a cost keyword's cost is announced and paid (REQ-DSL-014; CR 601.2b, 601.2f).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CostKind {
    /// An alternative cost, paid rather than the mana cost (CR 118.9); at most one per spell
    /// (CR 118.9a).
    Alternative,
    /// An additional cost the player announces the intention to pay (CR 118.8, 118.8a).
    Additional,
    /// A cost that prices the chosen modes (escalate, spree): an additional cost under
    /// CR 601.2f-h that is not announced as an optional cost.
    ModeCost,
}

/// The [`CostKind`] of a cost keyword id (REQ-DSL-014), including the extended families.
#[must_use]
pub fn cost_kind(keyword: &str) -> Option<CostKind> {
    match keyword {
        "BESTOW"
        | "BLITZ"
        | "DASH"
        | "DISTURB"
        | "ESCAPE"
        | "EVOKE"
        | "FLASHBACK"
        | "FORETELL"
        | "FREERUNNING"
        | "HARMONIZE"
        | "IMPENDING"
        | "MADNESS"
        | "OVERLOAD"
        | "PLOT"
        | "WARP"
        | "AWAKEN"
        | "SURGE"
        | "EMERGE"
        | "PROWL"
        | "SPECTACLE"
        | "MUTATE"
        | "CLEAVE"
        | "MORE_THAN_MEETS_THE_EYE"
        | "DISGUISE"
        | "WEB_SLINGING"
        | "SNEAK"
        | "BEAM_ME_UP"
        | "MAYHEM" => Some(CostKind::Alternative),
        "BARGAIN" | "BUYBACK" | "CASUALTY" | "ENTWINE" | "GIFT" | "KICKER" | "OFFSPRING"
        | "SQUAD" | "OFFERING" | "JUMP_START" | "CONSPIRE" | "SPLICE" | "REPLICATE"
        | "TEAMWORK" => Some(CostKind::Additional),
        "ESCALATE" | "SPREE" | "TIERED" => Some(CostKind::ModeCost),
        _ => None,
    }
}

/// Whether one payment entry of `keyword` may be made more than once: multikicker
/// (CR 702.33c-d), squad (CR 702.157a), escalate (once per extra mode, CR 702.120a) and spree
/// (once per chosen mode, CR 702.172a). Casualty and offspring instances are each paid
/// separately (CR 702.153b, 702.175b): one entry per instance, so not repeatable.
fn repeatable(keyword: &str) -> bool {
    matches!(
        keyword,
        "KICKER" | "SQUAD" | "ESCALATE" | "SPREE" | "REPLICATE"
    )
}

/// Why a set of announced cost keywords is not a legal choice (REQ-DSL-014; CR 118.9a, 601.2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CostChoiceError {
    /// The id is not a recognized cost keyword.
    UnknownKeyword(String),
    /// Listed as the alternative cost, but its [`cost_kind`] is not [`CostKind::Alternative`].
    NotAlternative(String),
    /// Listed as an additional cost, but its [`cost_kind`] is [`CostKind::Alternative`].
    NotAdditional(String),
    /// Two or more alternative costs (CR 118.9a, 601.2b); every id, in input order.
    MultipleAlternatives(Vec<String>),
    /// `times` > 1 for an additional cost that is paid at most once per entry.
    NotRepeatable {
        /// The keyword id.
        keyword: String,
        /// The number of times announced.
        times: u64,
    },
    /// An additional payment announced zero times.
    ZeroTimes(String),
}

/// One announced additional (or mode) cost payment (REQ-DSL-014; CR 118.8a, 601.2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdditionalPayment {
    /// The keyword id, e.g. `"KICKER"`.
    pub keyword: String,
    /// How many times it is paid (multikicker, squad, escalate and spree may exceed 1).
    pub times: u64,
}

/// Checks the cost keywords announced for one spell (REQ-DSL-014; CR 601.2b, 118.8a, 118.9a,
/// 118.9d): at most one alternative cost and any number of additional costs. The checks run in
/// this order, each over the whole input before the next: unknown ids (alternatives first),
/// non-alternative ids among `alternative`, more than one alternative, alternative ids among
/// `additional`, zero `times`, then `times` > 1 for a non-repeatable keyword.
///
/// # Errors
/// The first failing check's [`CostChoiceError`].
pub fn check_cost_choice(
    alternative: &[&str],
    additional: &[AdditionalPayment],
) -> Result<(), CostChoiceError> {
    // Unknown ids first, alternatives then additional costs.
    if let Some(id) = alternative
        .iter()
        .copied()
        .chain(additional.iter().map(|p| p.keyword.as_str()))
        .find(|id| cost_kind(id).is_none())
    {
        return Err(CostChoiceError::UnknownKeyword(id.to_owned()));
    }
    if let Some(id) = alternative
        .iter()
        .find(|id| cost_kind(id) != Some(CostKind::Alternative))
    {
        return Err(CostChoiceError::NotAlternative((*id).to_owned()));
    }
    // CR 118.9a, 601.2b: only one alternative cost can be applied to a spell; two instances of
    // one keyword still count as two (CR 702.152b).
    if alternative.len() > 1 {
        return Err(CostChoiceError::MultipleAlternatives(
            alternative.iter().map(|s| (*s).to_owned()).collect(),
        ));
    }
    if let Some(p) = additional
        .iter()
        .find(|p| cost_kind(&p.keyword) == Some(CostKind::Alternative))
    {
        return Err(CostChoiceError::NotAdditional(p.keyword.clone()));
    }
    if let Some(p) = additional.iter().find(|p| p.times == 0) {
        return Err(CostChoiceError::ZeroTimes(p.keyword.clone()));
    }
    if let Some(p) = additional
        .iter()
        .find(|p| p.times > 1 && !repeatable(&p.keyword))
    {
        return Err(CostChoiceError::NotRepeatable {
            keyword: p.keyword.clone(),
            times: p.times,
        });
    }
    // CR 118.8a, 118.9d: any number of additional costs, with or without the alternative cost.
    Ok(())
}

/// Records the cost keywords paid for a spell in its spell history (REQ-DSL-014, REQ-CORE-007;
/// CR 601.2i, 400.7d, 607.2i). `key` is the lowercase keyword id. The alternative cost pushes
/// `key` once onto `costs_paid` (it is not an additional cost, so `additional_costs` is not
/// touched) and, for bestow and disturb, whose casts change the spell's characteristics or
/// face, sets `cast_face` to `key`. Each additional payment sets `additional_costs[key] = true`
/// (CR 607.2i: the intent to pay was declared) and pushes `key` onto `costs_paid` `times`
/// times. `x_value` and `mana_spent` are never touched. Calling twice appends twice (it is the
/// caller's single 601.2i call).
pub fn record_spell_history(
    h: &mut SpellHistory,
    alternative: Option<&str>,
    additional: &[AdditionalPayment],
) {
    if let Some(alt) = alternative {
        let key = alt.to_ascii_lowercase();
        // CR 702.103a, 702.146a: cast bestowed / cast transformed.
        if alt.eq_ignore_ascii_case(BESTOW.id) || alt.eq_ignore_ascii_case(DISTURB.id) {
            h.cast_face = Some(key.clone());
        }
        h.costs_paid.push(key);
    }
    for p in additional {
        let key = p.keyword.to_ascii_lowercase();
        h.additional_costs.insert(key.clone(), true);
        for _ in 0..p.times {
            h.costs_paid.push(key.clone());
        }
    }
}

/// How many times the cost keyword `keyword` (lowercase key) was paid: its occurrences in
/// `costs_paid` (REQ-DSL-014; CR 400.7d, 607.2j).
#[must_use]
pub fn paid_times(h: &SpellHistory, keyword: &str) -> u64 {
    let n = h
        .costs_paid
        .iter()
        .filter(|k| k.as_str() == keyword)
        .count();
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// Whether the spell was cast with the cost keyword `keyword` (lowercase key): it was paid, or
/// the intent to pay it was declared (REQ-DSL-014; CR 400.7d, 607.2i).
#[must_use]
pub fn was_cast_with(h: &SpellHistory, keyword: &str) -> bool {
    paid_times(h, keyword) > 0 || h.additional_costs.get(keyword) == Some(&true)
}

// ---------------------------------------------------------------------------------------------
// Parameter and key names
// ---------------------------------------------------------------------------------------------

/// The cost parameter (a non-empty CostAST list).
const COST: &str = "cost";
/// The count parameter of casualty and impending.
const N: &str = "n";
/// The multikicker flag of kicker (CR 702.33c).
const MULTI: &str = "multi";
/// The gift kind (CR 702.174d-i).
const KIND: &str = "kind";
/// The gift flag: the card is a permanent card (CR 702.174b).
const PERMANENT: &str = "permanent";
/// The escape-with counters (CR 702.138c).
const COUNTERS: &str = "counters";
/// The RULE member naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE member naming the objects.
const OBJECTS: &str = "objects";
/// The RULE member naming the zones a card may be cast from.
const FROM: &str = "from";
/// The memory key prefix of "the [keyword] cost was paid" counts.
const COST_PAID_PREFIX: &str = "costPaid.";
/// The memory key of the power of the creature tapped for harmonize (CR 702.180b).
const HARMONIZE_POWER_KEY: &str = "harmonize.tappedPower";
/// The choice key of the opponent chosen for gift (CR 702.174a).
const GIFT_CHOICE_KEY: &str = "gift";
/// The time counter kind (impending, CR 702.176a).
const TIME: &str = "time";
/// The native effect id of "takes an extra turn" (CR 702.174g).
const EXTRA_TURN_NATIVE: &str = "native.turn.extra_turn";
/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

/// The kind of a gift that is a token written out in [`GIFT_EFFECT`].
const GIFT_TOKEN: &str = "TOKEN";
/// The parameter with the instruction that makes the token of a [`GIFT_TOKEN`].
const GIFT_EFFECT: &str = "effect";

/// The six gift kinds (CR 702.174d-i), in rule order.
const GIFT_KINDS: [&str; 6] = [
    "FOOD",
    "CARD",
    "TAPPED_FISH",
    "EXTRA_TURN",
    "TREASURE",
    "OCTOPUS",
];

// ---------------------------------------------------------------------------------------------
// Parameter lists
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The required cost parameter.
const COST_PARAM: ParamSpec = ParamSpec {
    name: COST,
    kind: ParamKind::CostList,
    required: true,
};

/// The required `n` parameter.
const N_PARAM: ParamSpec = ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
};

/// Only the required cost parameter.
const COST_ONLY: &[ParamSpec] = &[COST_PARAM];

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// `{"ref":"CONTROLLER"}` as a player selector.
const fn controller() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// The lowercase key of a keyword id (the spell-history key).
fn key_of(id: &str) -> String {
    id.to_ascii_lowercase()
}

/// `{"MEMORY":"costPaid.<key>"}`: how many times the keyword's cost was paid.
fn paid_count(id: &str) -> ValueExpressionAST {
    ValueExpressionAST::Memory(format!("{COST_PAID_PREFIX}{}", key_of(id)))
}

/// "Its [keyword] cost was paid": `COMPARE GE {"MEMORY":"costPaid.<key>"} 1`.
fn paid(id: &str) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(paid_count(id)),
        rhs: Box::new(literal(1)),
    }
}

/// "It has a time counter on it": `COMPARE GE {"ATTR":{"ref":"SELF","attr":{"COUNTERS":
/// "time"}}} 1`.
fn has_time_counter() -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(ValueExpressionAST::Attr {
            reference: ReferenceAST::SelfRef,
            attr: ObjectAttr::Counters(TIME.to_owned()),
        }),
        rhs: Box::new(literal(1)),
    }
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

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The JSON array of zone wire names.
fn zones(a: &KeywordArgs<'_>, zs: &[Zone]) -> Result<Value, KeywordError> {
    json(a, FROM, &zs)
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

/// The STATIC ability `n` with `rule` as its single effect.
fn static_rule(base: AbilityBase, rule: RuleModification) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: vec![StaticEffect::Rule(rule)],
    })
}

/// The required cost parameter, decoded (CostAST wire form; X stays unevaluated).
fn cost_param(a: &KeywordArgs<'_>) -> Result<Vec<CostAST>, KeywordError> {
    a.cost_list(COST)?.ok_or_else(|| a.missing(COST))
}

/// Parameter `n` (required): an integer from 1 to 2^53 - 1.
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

/// An expansion of `abilities` with no facts.
fn expansion(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

/// k0: STATIC [ADDITIONAL_COST_REQUIRE] with `cost` and `extra`.
fn additional_cost(
    a: &KeywordArgs<'_>,
    cost: Option<Vec<CostAST>>,
    extra: Vec<(&str, Value)>,
) -> Result<AbilityAST, KeywordError> {
    Ok(static_rule(
        a.base(0),
        keyword_rule(a, RuleKind::AdditionalCostRequire, cost, extra)?,
    ))
}

/// k0: STATIC [ALT_COST_GRANT] with the `cost` parameter and `extra`.
fn alt_cost(a: &KeywordArgs<'_>, extra: Vec<(&str, Value)>) -> Result<AbilityAST, KeywordError> {
    let cost = cost_param(a)?;
    Ok(static_rule(
        a.base(0),
        keyword_rule(a, RuleKind::AltCostGrant, Some(cost), extra)?,
    ))
}

/// An EVENT trigger on `kind` with subject `{"ref":"SELF"}` and optional `filters`.
fn self_event(kind: EventKind, filters: Option<BTreeMap<String, FilterValue>>) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(self_ref())),
        filters,
        bind: None,
        batch: None,
        batch_by: None,
        or_kinds: None,
    })
}

/// The TRIGGERED ability `n` with an optional intervening "if" (CR 603.4); not optional, no
/// limit, targets or modes.
fn triggered(
    a: &KeywordArgs<'_>,
    n: usize,
    trigger: Trigger,
    intervening_if: Option<PredicateAST>,
    effect: Vec<Instruction>,
) -> AbilityAST {
    AbilityAST::Triggered(TriggeredAbilityAST {
        base: a.base(n),
        trigger,
        intervening_if,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    })
}

/// TRIGGERED `n`: "When this permanent enters, if its [keyword] cost was paid, `effect`".
fn enters_if_paid(a: &KeywordArgs<'_>, n: usize, effect: Vec<Instruction>) -> AbilityAST {
    triggered(
        a,
        n,
        self_event(EventKind::Enters, None),
        Some(paid(a.keyword())),
        effect,
    )
}

/// `{field: zone}` filters.
fn zone_filters(pairs: &[(&str, Zone)]) -> BTreeMap<String, FilterValue> {
    pairs
        .iter()
        .map(|(k, z)| ((*k).to_owned(), FilterValue::Zone(*z)))
        .collect()
}

/// A REPLACEMENT ability `n` gated by `condition`, matching `event` of `{"ref":"SELF"}` with
/// `filters` and setting the event fields `set` instead (CR 614.1a).
fn replacement(
    a: &KeywordArgs<'_>,
    n: usize,
    condition: Option<PredicateAST>,
    event: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    set: BTreeMap<String, FilterValue>,
) -> AbilityAST {
    let base = match condition {
        Some(c) => with_condition(a.base(n), c),
        None => a.base(n),
    };
    AbilityAST::Replacement(ReplacementAbilityAST {
        base,
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event,
            filters,
            affected: EventSubject::Object(self_ref()),
        },
        replace_with: vec![ReplacementOp::ModifyEvent { set }],
        optional: None,
        overrides_614_5: None,
        shield: None,
    })
}

/// REPLACEMENT `n`: "If the [keyword] cost was paid, exile this card instead of putting it
/// anywhere else any time it would leave the stack" (CR 702.34a, 702.180a): `ZONE_CHANGE` from
/// `STACK`, `to` set to `EXILE`.
fn leave_stack_exile(a: &KeywordArgs<'_>, n: usize) -> AbilityAST {
    replacement(
        a,
        n,
        Some(paid(a.keyword())),
        EventKind::ZoneChange,
        Some(zone_filters(&[("from", Zone::Stack)])),
        zone_filters(&[("to", Zone::Exile)]),
    )
}

/// REPLACEMENT `n`: "If [this permanent's keyword cost was paid], it enters with `count`
/// counters of `kind`" (CR 614.1c): `ENTERS` of SELF, the event fields `counterKind` and
/// `counterCount` set.
fn enters_with_counters(a: &KeywordArgs<'_>, n: usize, kind: &str, count: i64) -> AbilityAST {
    let set = BTreeMap::from([
        ("counterKind".to_owned(), FilterValue::Name(kind.to_owned())),
        ("counterCount".to_owned(), FilterValue::Int(count)),
    ]);
    replacement(a, n, Some(paid(a.keyword())), EventKind::Enters, None, set)
}

/// `CREATE_DELAYED_TRIGGER` "at the beginning of the next end step, `then` the permanent"
/// (CR 603.7, 608.3g): a one-shot `PHASE_STEP` `END` trigger of any player, capturing SELF as
/// `var`; `then` gets `{"ref":"BOUND","var": var}`.
fn at_next_end_step(var: &str, then: impl FnOnce(ObjectSelectorAST) -> Instruction) -> Instruction {
    let bound = ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: var.to_owned(),
    });
    Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::PhaseStep {
            step: StepId::End,
            whose: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
        },
        effect: vec![then(bound)],
        captures: Some(BTreeMap::from([(var.to_owned(), self_ref())])),
        one_shot: true,
        this_turn: None,
        duration: None,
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

/// `SACRIFICE{player: CONTROLLER, selector, count: 1}`.
fn sacrifice(selector: ObjectSelectorAST) -> Instruction {
    Instruction::Sacrifice {
        player: controller(),
        selector,
        count: literal(1),
        choice: None,
    }
}

/// STATIC `n`: layer 6 `ADD_KEYWORD HASTE` on SELF while the keyword's cost was paid
/// (CR 702.109a, 702.152a).
fn haste_while_paid(a: &KeywordArgs<'_>, n: usize) -> AbilityAST {
    let mut haste = Modification::new("ADD_KEYWORD");
    haste
        .params
        .insert(KEYWORD.to_owned(), Value::String("HASTE".to_owned()));
    AbilityAST::Static(StaticAbilityAST {
        base: with_condition(a.base(n), paid(a.keyword())),
        effects: vec![StaticEffect::Char(CharacteristicEffect {
            layer: Layer::L6,
            affected: Affected::Selector(self_ref()),
            modification: haste,
            is_cda: None,
        })],
    })
}

/// A battlefield filter selector over `predicate`.
fn on_battlefield(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A `SACRIFICE` cost of one object `selector` selects.
fn sacrifice_cost(selector: ObjectSelectorAST) -> CostAST {
    CostAST::Sacrifice {
        selector,
        count: literal(1),
    }
}

/// `HAS_CARD_TYPE value`.
fn has_card_type(value: &str) -> PredicateAST {
    PredicateAST::HasCardType {
        value: WordRef::Name(value.to_owned()),
    }
}

/// A `specialAction` RULE member (CR 116): `{"action", "cost", "from", "timing"}` plus `extra`.
fn special_action(
    a: &KeywordArgs<'_>,
    action: &str,
    cost: &[CostAST],
    timing: &str,
    extra: Vec<(&str, Value)>,
) -> Result<Value, KeywordError> {
    let mut m = Map::new();
    m.insert("action".to_owned(), Value::String(action.to_owned()));
    m.insert(COST.to_owned(), json(a, COST, &cost)?);
    m.insert(FROM.to_owned(), zones(a, &[Zone::Hand])?);
    m.insert("timing".to_owned(), Value::String(timing.to_owned()));
    for (k, v) in extra {
        m.insert(k.to_owned(), v);
    }
    Ok(Value::Object(m))
}

// ---------------------------------------------------------------------------------------------
// Additional costs
// ---------------------------------------------------------------------------------------------

// CR 702.27
// CR 702.27a
/// BUYBACK [cost] (CR 702.27): k0 STATIC [ADDITIONAL_COST_REQUIRE `{cost, optional: true}`];
/// k1 REPLACEMENT with condition "buyback cost paid": `ZONE_CHANGE` of SELF from `STACK` to
/// `GRAVEYARD` while `resolving` is true, `to` set to `HAND` (its owner's hand instead of the
/// graveyard as it resolves).
const BUYBACK: KeywordMacro = KeywordMacro {
    id: "BUYBACK",
    name: "Buyback",
    cr_ref: "702.27",
    cr_rules: &["702.27a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_buyback,
};

/// CR 702.27a.
fn expand_buyback(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let k0 = additional_cost(a, Some(cost), vec![("optional", Value::Bool(true))])?;
    let mut filters = zone_filters(&[("from", Zone::Stack), ("to", Zone::Graveyard)]);
    filters.insert("resolving".to_owned(), FilterValue::Bool(true));
    let k1 = replacement(
        a,
        1,
        Some(paid(a.keyword())),
        EventKind::ZoneChange,
        Some(filters),
        zone_filters(&[("to", Zone::Hand)]),
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.33
// CR 702.33a
// CR 702.33b
// CR 702.33c
// CR 702.33d
/// KICKER [cost] (CR 702.33), with `multi: true` multikicker (CR 702.33c): k0 STATIC
/// [ADDITIONAL_COST_REQUIRE `{cost, optional: true, repeatable: multi}`]. "Kicker [cost 1]
/// and/or [cost 2]" is two instances (CR 702.33b). Whether and how many times it was kicked is
/// the spell history (CR 702.33d, [`record_spell_history`]).
const KICKER: KeywordMacro = KeywordMacro {
    id: "KICKER",
    name: "Kicker",
    cr_ref: "702.33",
    cr_rules: &["702.33a", "702.33b", "702.33c", "702.33d"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: MULTI,
            kind: ParamKind::Flag,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_kicker,
};

/// CR 702.33a, 702.33c.
fn expand_kicker(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let multi = a.flag(MULTI)?.unwrap_or(false);
    Ok(expansion(vec![additional_cost(
        a,
        Some(cost),
        vec![
            ("optional", Value::Bool(true)),
            ("repeatable", Value::Bool(multi)),
        ],
    )?]))
}

// CR 702.153
// CR 702.153a
// CR 702.153b
/// CASUALTY N (CR 702.153): k0 STATIC [ADDITIONAL_COST_REQUIRE `{optional: true, cost:
/// [SACRIFICE{selector: {"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE, POWER GE
/// N]}, count: 1}]}`]; k1 TRIGGERED on `CAST` of SELF, intervening if "casualty cost paid":
/// `COPY_SPELL_OR_ABILITY{objects: SELF, newTargets: true, except}`. Each instance is paid separately
/// (CR 702.153b).
const CASUALTY: KeywordMacro = KeywordMacro {
    id: "CASUALTY",
    name: "Casualty",
    cr_ref: "702.153",
    cr_rules: &["702.153a", "702.153b"],
    params: &[
        N_PARAM,
        ParamSpec {
            name: EXCEPT,
            kind: ParamKind::Name,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_casualty,
};

/// The copy exceptions of a casualty ability whose copy is changed (CR 707.9).
const EXCEPT: &str = "except";

/// CR 702.153a. With `n` "X" the creature can have any power from 0; X is that power.
fn expand_casualty(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = if a.raw(N).is_some_and(|n| n == "X") {
        0
    } else {
        count_n(a)?
    };
    let except = match a.raw(EXCEPT) {
        None => None,
        Some(Value::Object(map)) if !map.is_empty() => {
            Some(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        Some(_) => return Err(a.bad(EXCEPT, "must be an object of copy exceptions")),
    };
    let creature = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Power {
            cmp: Cmp::Ge,
            value: Box::new(literal(n)),
        },
    ]));
    let k0 = additional_cost(
        a,
        Some(vec![sacrifice_cost(creature)]),
        vec![("optional", Value::Bool(true))],
    )?;
    let copy = Instruction::CopySpellOrAbility {
        grants: None,
        for_each_target: None,
        objects: self_ref(),
        new_targets: Some(true),
        copier: None,
        except,
    };
    let k1 = triggered(
        a,
        1,
        self_event(EventKind::Cast, None),
        Some(paid(a.keyword())),
        vec![copy],
    );
    Ok(expansion(vec![k0, k1]))
}

// CR 702.157
// CR 702.157a
// CR 702.157b
/// SQUAD [cost] (CR 702.157): k0 STATIC [ADDITIONAL_COST_REQUIRE `{cost, optional: true,
/// repeatable: true}`]; k1 TRIGGERED on `ENTERS` of SELF, intervening if "squad cost paid":
/// `REPEAT{times: {"MEMORY":"costPaid.squad"}, body: [CREATE_COPY_TOKEN{of: SELF}]}` (one token
/// copy per payment).
const SQUAD: KeywordMacro = KeywordMacro {
    id: "SQUAD",
    name: "Squad",
    cr_ref: "702.157",
    cr_rules: &["702.157a", "702.157b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_squad,
};

/// CR 702.157a.
fn expand_squad(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let k0 = additional_cost(
        a,
        Some(cost),
        vec![
            ("optional", Value::Bool(true)),
            ("repeatable", Value::Bool(true)),
        ],
    )?;
    let copies = Instruction::Repeat {
        with_x: None,
        times: paid_count(a.keyword()),
        body: vec![Instruction::CreateCopyToken {
            count: None,
            of: self_ref(),
            except: None,
        }],
    };
    Ok(expansion(vec![k0, enters_if_paid(a, 1, vec![copies])]))
}

// CR 702.166
// CR 702.166a
// CR 702.166b
/// BARGAIN (CR 702.166): k0 STATIC [ADDITIONAL_COST_REQUIRE `{optional: true, cost:
/// [SACRIFICE{selector: {"zones":["BATTLEFIELD"],"op":"OR","conditions":[HAS_CARD_TYPE
/// Artifact, HAS_CARD_TYPE Enchantment, IS_TOKEN]}, count: 1}]}`]. "Bargained" is the spell
/// history (CR 702.166b).
const BARGAIN: KeywordMacro = KeywordMacro {
    id: "BARGAIN",
    name: "Bargain",
    cr_ref: "702.166",
    cr_rules: &["702.166a", "702.166b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_bargain,
};

/// CR 702.166a.
fn expand_bargain(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let fodder = on_battlefield(PredicateAST::Or(vec![
        has_card_type("Artifact"),
        has_card_type("Enchantment"),
        PredicateAST::IsToken,
    ]));
    Ok(expansion(vec![additional_cost(
        a,
        Some(vec![sacrifice_cost(fodder)]),
        vec![("optional", Value::Bool(true))],
    )?]))
}

// CR 702.174
// CR 702.174a
// CR 702.174b
// CR 702.174d
// CR 702.174e
// CR 702.174f
// CR 702.174g
// CR 702.174h
// CR 702.174i
// CR 702.174k
/// GIFT (CR 702.174), parameters `kind` (required: `"FOOD"`, `"CARD"`, `"TAPPED_FISH"`,
/// `"EXTRA_TURN"`, `"TREASURE"` or `"OCTOPUS"`, CR 702.174d-i) and `permanent` (optional flag,
/// default false: the card is a permanent card). k0 STATIC [ADDITIONAL_COST_REQUIRE `{optional:
/// true, chooseOpponent: true, gift: kind}`] (no cost; the chosen opponent is the choice
/// `"gift"`). With `permanent`: k1 TRIGGERED on `ENTERS` of SELF, intervening if "gift cost
/// paid" (the gift was promised, CR 702.174k), the gift effect for the chosen player
/// (`{"ref":"CHOSEN","key":"gift"}`). On an instant or sorcery the effect is a spell ability
/// that happens first (CR 702.174j): no node (seam gap 5). The kind `"TOKEN"` is any other
/// token: `effect` is then the one CREATE_TOKEN for the chosen player that makes it.
const GIFT: KeywordMacro = KeywordMacro {
    id: "GIFT",
    name: "Gift",
    cr_ref: "702.174",
    cr_rules: &[
        "702.174a", "702.174b", "702.174d", "702.174e", "702.174f", "702.174g", "702.174h",
        "702.174i", "702.174k",
    ],
    params: &[
        ParamSpec {
            name: KIND,
            kind: ParamKind::Quality,
            required: true,
        },
        ParamSpec {
            name: PERMANENT,
            kind: ParamKind::Flag,
            required: false,
        },
        ParamSpec {
            name: GIFT_EFFECT,
            kind: ParamKind::Instructions,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_gift,
};

/// An inline creature token definition: one color, one creature type, `p`/`t`.
fn inline_creature(color: &str, subtype: &str, p: i64, t: i64) -> TokenSource {
    TokenSource::Inline(BTreeMap::from([
        ("cardTypes".to_owned(), Value::from(vec!["Creature"])),
        ("subtypes".to_owned(), Value::from(vec![subtype])),
        ("colors".to_owned(), Value::from(vec![color])),
        ("power".to_owned(), Value::from(p)),
        ("toughness".to_owned(), Value::from(t)),
    ]))
}

/// The gift effect of `kind` for the chosen player (CR 702.174d-i).
pub(crate) fn gift_effect(a: &KeywordArgs<'_>, kind: &str) -> Result<Instruction, KeywordError> {
    let chosen = PlayerSelectorAST::Ref(ReferenceAST::Chosen {
        key: GIFT_CHOICE_KEY.to_owned(),
    });
    let creature_token = |source: TokenSource, tapped: bool| Instruction::CreateToken {
        token: source,
        count: literal(1),
        modifiers: tapped.then(|| BTreeMap::from([("tapped".to_owned(), Value::Bool(true))])),
        controller: Some(chosen.clone()),
    };
    Ok(match kind {
        // CR 702.174d.
        "FOOD" => Instruction::CreatePredefinedToken {
            kind: "Food".to_owned(),
            count: None,
        },
        // CR 702.174e.
        "CARD" => Instruction::Draw {
            player: chosen.clone(),
            count: literal(1),
        },
        // CR 702.174f.
        "TAPPED_FISH" => creature_token(inline_creature("blue", "Fish", 1, 1), true),
        // CR 702.174g. GAP: no native effect is registered under this id yet (seam gap 8).
        "EXTRA_TURN" => Instruction::NativeEffect(NativeEffectAST {
            id: EXTRA_TURN_NATIVE.to_owned(),
            version: 1,
            params: BTreeMap::from([("player".to_owned(), json(a, KIND, &chosen)?)]),
            layers: None,
            rule_kinds: None,
        }),
        // CR 702.174h.
        "TREASURE" => Instruction::CreatePredefinedToken {
            kind: "Treasure".to_owned(),
            count: None,
        },
        // CR 702.174i.
        "OCTOPUS" => creature_token(inline_creature("blue", "Octopus", 8, 8), false),
        GIFT_TOKEN => gift_token(a, &chosen)?,
        _ => return Err(a.bad(KIND, gift_kind_reason())),
    })
}

/// The one CREATE_TOKEN of a gift that is written out. Its controller is the chosen player.
fn gift_token(
    a: &KeywordArgs<'_>,
    chosen: &PlayerSelectorAST,
) -> Result<Instruction, KeywordError> {
    let raw = a.raw(GIFT_EFFECT).ok_or_else(|| a.missing(GIFT_EFFECT))?;
    let mut steps: Vec<Instruction> = a.decode(GIFT_EFFECT, raw)?;
    match (steps.pop(), steps.is_empty()) {
        (Some(token), true)
            if matches!(&token, Instruction::CreateToken { controller, .. }
            if controller.as_ref() == Some(chosen)) =>
        {
            Ok(token)
        }
        _ => Err(a.bad(
            GIFT_EFFECT,
            "must be one CREATE_TOKEN for the CHOSEN player gift",
        )),
    }
}

/// The reason of a bad gift kind.
fn gift_kind_reason() -> String {
    format!("must be one of {}, {GIFT_TOKEN}", GIFT_KINDS.join(", "))
}

/// CR 702.174a, 702.174b.
fn expand_gift(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let kind = match a.raw(KIND) {
        None => return Err(a.missing(KIND)),
        Some(Value::String(s)) if s == GIFT_TOKEN || GIFT_KINDS.contains(&s.as_str()) => s.as_str(),
        Some(_) => return Err(a.bad(KIND, gift_kind_reason())),
    };
    if kind != GIFT_TOKEN && a.raw(GIFT_EFFECT).is_some() {
        return Err(a.bad(GIFT_EFFECT, "belongs to the kind TOKEN"));
    }
    let permanent = a.flag(PERMANENT)?.unwrap_or(false);
    let effect = gift_effect(a, kind)?;
    let mut abilities = vec![additional_cost(
        a,
        None,
        vec![
            ("optional", Value::Bool(true)),
            ("chooseOpponent", Value::Bool(true)),
            ("gift", Value::String(kind.to_owned())),
        ],
    )?];
    if permanent {
        abilities.push(enters_if_paid(a, 1, vec![effect]));
    }
    Ok(expansion(abilities))
}

// CR 702.175
// CR 702.175a
// CR 702.175b
/// OFFSPRING [cost] (CR 702.175): k0 STATIC [ADDITIONAL_COST_REQUIRE `{cost, optional: true}`];
/// k1 TRIGGERED on `ENTERS` of SELF, intervening if "offspring cost paid":
/// `CREATE_COPY_TOKEN{of: SELF, except: {"power": 1, "toughness": 1}}`.
const OFFSPRING: KeywordMacro = KeywordMacro {
    id: "OFFSPRING",
    name: "Offspring",
    cr_ref: "702.175",
    cr_rules: &["702.175a", "702.175b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_offspring,
};

/// CR 702.175a.
fn expand_offspring(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let k0 = additional_cost(a, Some(cost), vec![("optional", Value::Bool(true))])?;
    let token = Instruction::CreateCopyToken {
        count: None,
        of: self_ref(),
        except: Some(BTreeMap::from([
            ("power".to_owned(), Value::from(1)),
            ("toughness".to_owned(), Value::from(1)),
        ])),
    };
    Ok(expansion(vec![k0, enters_if_paid(a, 1, vec![token])]))
}

// ---------------------------------------------------------------------------------------------
// Mode costs
// ---------------------------------------------------------------------------------------------

// CR 702.42
// CR 702.42a
// CR 702.42b
/// ENTWINE [cost] (CR 702.42): k0 STATIC [ADDITIONAL_COST_REQUIRE `{cost, optional: true,
/// allModes: true}`]: choose all modes and pay the cost (each mode then followed in written
/// order, CR 702.42b).
const ENTWINE: KeywordMacro = KeywordMacro {
    id: "ENTWINE",
    name: "Entwine",
    cr_ref: "702.42",
    cr_rules: &["702.42a", "702.42b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_entwine,
};

/// CR 702.42a.
fn expand_entwine(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    Ok(expansion(vec![additional_cost(
        a,
        Some(cost),
        vec![
            ("optional", Value::Bool(true)),
            ("allModes", Value::Bool(true)),
        ],
    )?]))
}

// CR 702.120
// CR 702.120a
/// ESCALATE [cost] (CR 702.120): k0 STATIC [ADDITIONAL_COST_REQUIRE `{cost, optional: false,
/// perExtraMode: true}`]: the cost once for each mode beyond the first.
const ESCALATE: KeywordMacro = KeywordMacro {
    id: "ESCALATE",
    name: "Escalate",
    cr_ref: "702.120",
    cr_rules: &["702.120a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_escalate,
};

/// CR 702.120a.
fn expand_escalate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    Ok(expansion(vec![additional_cost(
        a,
        Some(cost),
        vec![
            ("optional", Value::Bool(false)),
            ("perExtraMode", Value::Bool(true)),
        ],
    )?]))
}

// CR 702.172
// CR 702.172a
/// SPREE (CR 702.172): k0 STATIC [ADDITIONAL_COST_REQUIRE `{optional: false, modeCosts:
/// true}`] (no cost: each chosen mode's own cost is the additional cost).
const SPREE: KeywordMacro = KeywordMacro {
    id: "SPREE",
    name: "Spree",
    cr_ref: "702.172",
    cr_rules: &["702.172a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_spree,
};

/// CR 702.172a.
fn expand_spree(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![additional_cost(
        a,
        None,
        vec![
            ("optional", Value::Bool(false)),
            ("modeCosts", Value::Bool(true)),
        ],
    )?]))
}

// ---------------------------------------------------------------------------------------------
// Alternative costs
// ---------------------------------------------------------------------------------------------

// CR 702.34
// CR 702.34a
/// FLASHBACK [cost] (CR 702.34): k0 STATIC [ALT_COST_GRANT `{cost, from: ["GRAVEYARD"],
/// spellTypes: ["Instant","Sorcery"]}`]; k1 REPLACEMENT with condition "flashback cost paid":
/// `ZONE_CHANGE` of SELF from `STACK`, `to` set to `EXILE` (exile instead of leaving the stack
/// any other way).
const FLASHBACK: KeywordMacro = KeywordMacro {
    id: "FLASHBACK",
    name: "Flashback",
    cr_ref: "702.34",
    cr_rules: &["702.34a"],
    params: &[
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
            name: "discountByGreatestManaValue",
            kind: ParamKind::Selector,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_flashback,
};

/// CR 702.34a.
fn expand_flashback(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 118.6, 702.34a. A granted price equal to the mana cost
    // is determined from the proposed face. No mana cost is unpayable.
    let cost = a.cost_list(COST)?;
    let mut extra = vec![
        (FROM, zones(a, &[Zone::Graveyard])?),
        ("spellTypes", Value::from(vec!["Instant", "Sorcery"])),
    ];
    match (cost.is_some(), a.flag("costFromMana")?) {
        (true, None) => {}
        (false, Some(true)) => extra.push(("costFromMana", Value::Bool(true))),
        (false, None) => return Err(a.missing(COST)),
        _ => return Err(a.bad("costFromMana", "expected true in place of cost")),
    }
    let key = "discountByGreatestManaValue";
    if let Some(selector) = a.selector(key)? {
        if !matches!(&selector, ObjectSelectorAST::Filter(f)
            if f.count.is_none() && f.ordering.is_none()
            && f.zones.as_ref().is_some_and(|zones| zones.iter().all(|zone|
                matches!(zone, Zone::Battlefield | Zone::Command | Zone::Graveyard))))
        {
            return Err(a.bad(key, "expected an unrestricted set in public zones"));
        }
        extra.push((key, json(a, key, &selector)?));
    }
    let k0 = static_rule(
        a.base(0),
        keyword_rule(a, RuleKind::AltCostGrant, cost, extra)?,
    );
    Ok(expansion(vec![k0, leave_stack_exile(a, 1)]))
}

// CR 702.35
// CR 702.35a
// CR 702.35b
/// MADNESS [cost] (CR 702.35): k0 STATIC [ALT_COST_GRANT `{cost, from: ["EXILE"]}`]; k1
/// REPLACEMENT: `DISCARDED` of SELF, the event fields `to` set to `EXILE` and `madness` to true
/// (discarded, but exiled instead of put into the graveyard); k2 TRIGGERED on `EXILED` of SELF
/// with filter `madness: true` ("when this card is exiled this way"): `MAY{player: OWNER,
/// body: [CAST_FROM{objects: SELF, altCost: cost}]}`, then `IF{cond: SELF is still in exile,
/// then: [MOVE{objects: SELF, toZone: GRAVEYARD}]}`.
const MADNESS: KeywordMacro = KeywordMacro {
    id: "MADNESS",
    name: "Madness",
    cr_ref: "702.35",
    cr_rules: &["702.35a", "702.35b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_madness,
};

/// CR 702.35a, 702.35b.
fn expand_madness(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let k0 = alt_cost(a, vec![(FROM, zones(a, &[Zone::Exile])?)])?;
    let mut set = zone_filters(&[("to", Zone::Exile)]);
    set.insert("madness".to_owned(), FilterValue::Bool(true));
    let k1 = replacement(a, 1, None, EventKind::Discarded, None, set);
    let exiled_this_way = BTreeMap::from([("madness".to_owned(), FilterValue::Bool(true))]);
    let still_exiled = PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(ValueExpressionAST::Count(Box::new(
            ObjectSelectorAST::Filter(SelectorFilter {
                zones: Some(vec![Zone::Exile]),
                count: None,
                ordering: None,
                predicate: Some(Box::new(PredicateAST::SameAs {
                    reference: ReferenceAST::SelfRef,
                })),
            }),
        ))),
        rhs: Box::new(literal(1)),
    };
    let k2 = triggered(
        a,
        2,
        self_event(EventKind::Exiled, Some(exiled_this_way)),
        None,
        vec![
            Instruction::May {
                bind: None,
                player: PlayerSelectorAST::Ref(ReferenceAST::Owner),
                body: vec![Instruction::CastFrom {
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
                    alt_cost_keyword: None,
                    additional_cost: None,
                    transformed: None,
                }],
            },
            Instruction::If {
                cond: still_exiled,
                then: vec![move_to(self_ref(), Zone::Graveyard)],
                otherwise: None,
            },
        ],
    );
    Ok(expansion(vec![k0, k1, k2]))
}

// CR 702.74
// CR 702.74a
/// EVOKE [cost] (CR 702.74): k0 STATIC [ALT_COST_GRANT `{cost}`] (no `from`: any zone it can be
/// cast from); k1 TRIGGERED on `ENTERS` of SELF, intervening if "evoke cost paid":
/// `SACRIFICE{player: CONTROLLER, selector: SELF, count: 1}`.
const EVOKE: KeywordMacro = KeywordMacro {
    id: "EVOKE",
    name: "Evoke",
    cr_ref: "702.74",
    cr_rules: &["702.74a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_evoke,
};

/// CR 702.74a.
fn expand_evoke(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(a, vec![])?;
    Ok(expansion(vec![
        k0,
        enters_if_paid(a, 1, vec![sacrifice(self_ref())]),
    ]))
}

// CR 702.96
// CR 702.96a
// CR 702.96b
/// OVERLOAD [cost] (CR 702.96): k0 STATIC [ALT_COST_GRANT `{cost, noTargets: true}`]. The text
/// change "target" to "each" (CR 702.96c) is seam gap 4.
const OVERLOAD: KeywordMacro = KeywordMacro {
    id: "OVERLOAD",
    name: "Overload",
    cr_ref: "702.96",
    cr_rules: &["702.96a", "702.96b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_overload,
};

/// CR 702.96a, 702.96b.
fn expand_overload(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![alt_cost(
        a,
        vec![("noTargets", Value::Bool(true))],
    )?]))
}

// CR 702.103
// CR 702.103a
/// BESTOW [cost] (CR 702.103): k0 STATIC [ALT_COST_GRANT `{cost, castMode: "BESTOW"}`]. The
/// Aura characteristics and ceasing to be bestowed (CR 702.103b-g) are seam gap 6.
const BESTOW: KeywordMacro = KeywordMacro {
    id: "BESTOW",
    name: "Bestow",
    cr_ref: "702.103",
    cr_rules: &["702.103a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_bestow,
};

/// CR 702.103a.
fn expand_bestow(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![alt_cost(
        a,
        vec![("castMode", Value::String("BESTOW".to_owned()))],
    )?]))
}

// CR 702.109
// CR 702.109a
/// DASH [cost] (CR 702.109): k0 STATIC [ALT_COST_GRANT `{cost}`]; k1 TRIGGERED on `ENTERS` of
/// SELF, intervening if "dash cost paid": a delayed trigger at the beginning of the next end
/// step returning the permanent to its owner's hand (`MOVE{toZone: HAND}`, CR 608.3g); k2
/// STATIC [layer 6 `ADD_KEYWORD HASTE` on SELF] with condition "dash cost paid".
const DASH: KeywordMacro = KeywordMacro {
    id: "DASH",
    name: "Dash",
    cr_ref: "702.109",
    cr_rules: &["702.109a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_dash,
};

/// CR 702.109a.
fn expand_dash(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(a, vec![])?;
    let back = at_next_end_step("$dashPermanent", |p| move_to(p, Zone::Hand));
    Ok(expansion(vec![
        k0,
        enters_if_paid(a, 1, vec![back]),
        haste_while_paid(a, 2),
    ]))
}

// CR 702.152
// CR 702.152a
// CR 702.152b
/// BLITZ [cost] (CR 702.152): k0 STATIC [ALT_COST_GRANT `{cost}`]; k1 TRIGGERED on `ENTERS` of
/// SELF, intervening if "blitz cost paid": a delayed trigger at the beginning of the next end
/// step sacrificing the permanent (CR 608.3g); k2 STATIC [layer 6 `ADD_KEYWORD HASTE` on SELF] with condition
/// "blitz cost paid"; k3 TRIGGERED on `PUT_INTO_GRAVEYARD` of SELF from `BATTLEFIELD`, with
/// condition "blitz cost paid" (it has the ability while the cost was paid): `DRAW{player:
/// CONTROLLER, count: 1}`.
const BLITZ: KeywordMacro = KeywordMacro {
    id: "BLITZ",
    name: "Blitz",
    cr_ref: "702.152",
    cr_rules: &["702.152a", "702.152b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_blitz,
};

/// CR 702.152a.
fn expand_blitz(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(a, vec![])?;
    let sac = at_next_end_step("$blitzPermanent", sacrifice);
    let draw = Instruction::Draw {
        player: controller(),
        count: literal(1),
    };
    let mut k3 = triggered(
        a,
        3,
        self_event(
            EventKind::PutIntoGraveyard,
            Some(zone_filters(&[("from", Zone::Battlefield)])),
        ),
        None,
        vec![draw],
    );
    if let AbilityAST::Triggered(t) = &mut k3 {
        t.base = with_condition(t.base.clone(), paid(a.keyword()));
    }
    Ok(expansion(vec![
        k0,
        enters_if_paid(a, 1, vec![sac]),
        haste_while_paid(a, 2),
        k3,
    ]))
}

// CR 702.138
// CR 702.138a
// CR 702.138b
// CR 702.138c
/// ESCAPE [cost] (CR 702.138), optional `counters` `{"kind": <non-empty counter kind>,
/// "count": <1..=2^53-1>}` ("escapes with", CR 702.138c): k0 STATIC [ALT_COST_GRANT `{cost,
/// from: ["GRAVEYARD"]}`]; with `counters`, k1 REPLACEMENT with condition "escape cost paid"
/// (it escaped, CR 702.138b): `ENTERS` of SELF, `counterKind`/`counterCount` set (CR 614.1c).
/// No exile rider: the baseline CR has none.
const ESCAPE: KeywordMacro = KeywordMacro {
    id: "ESCAPE",
    name: "Escape",
    cr_ref: "702.138",
    cr_rules: &["702.138a", "702.138b", "702.138c"],
    params: &[
        COST_PARAM,
        ParamSpec {
            name: "costFromMana",
            kind: ParamKind::Flag,
            required: false,
        },
        ParamSpec {
            name: COUNTERS,
            kind: ParamKind::Quality,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_escape,
};

/// Parameter `counters`: `{"kind": <non-empty string>, "count": <1..=2^53-1>}`, nothing else.
pub(crate) fn escape_counters(a: &KeywordArgs<'_>) -> Result<Option<(String, i64)>, KeywordError> {
    let Some(v) = a.raw(COUNTERS) else {
        return Ok(None);
    };
    let Value::Object(m) = v else {
        return Err(a.bad(COUNTERS, "must be an object {\"kind\", \"count\"}"));
    };
    if let Some(extra) = m.keys().find(|k| !matches!(k.as_str(), "kind" | "count")) {
        return Err(a.bad(COUNTERS, format!("unknown member {extra:?}")));
    }
    let kind = match m.get("kind") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err(a.bad(COUNTERS, "\"kind\" must be a non-empty string")),
    };
    // The kind must be a valid DSL name (e.g. no noncharacter).
    FilterValue::name(kind.as_str()).map_err(|e| a.bad(COUNTERS, e))?;
    let count = m
        .get("count")
        .and_then(Value::as_u64)
        .filter(|c| (1..=MAX_N).contains(c))
        .ok_or_else(|| a.bad(COUNTERS, "\"count\" must be an integer from 1 to 2^53 - 1"))?;
    let count = i64::try_from(count).map_err(|e| a.bad(COUNTERS, e.to_string()))?;
    Ok(Some((kind, count)))
}

/// CR 702.138a, 702.138c.
fn expand_escape(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let counters = escape_counters(a)?;
    let mut extra = vec![(FROM, zones(a, &[Zone::Graveyard])?)];
    // CR 702.138a. The mana cost of the card is added to `cost` for the proposed face.
    match a.flag("costFromMana")? {
        None => {}
        Some(true) => {
            let cost = a.cost_list(COST)?.unwrap_or_default();
            if cost.iter().any(|c| matches!(c, CostAST::PayMana { .. })) {
                return Err(a.bad(COST, "the mana part is the mana cost of the card"));
            }
            extra.push(("costFromMana", Value::Bool(true)));
        }
        Some(false) => return Err(a.bad("costFromMana", "expected true")),
    }
    let mut abilities = vec![alt_cost(a, extra)?];
    if let Some((kind, count)) = counters {
        abilities.push(enters_with_counters(a, 1, &kind, count));
    }
    Ok(expansion(abilities))
}

// CR 702.143
// CR 702.143a
// CR 702.143b
// CR 702.143c
/// FORETELL [cost] (CR 702.143): k0 STATIC [ALT_COST_GRANT `{cost, from: ["EXILE"], requires:
/// "FORETOLD", afterTurnForetold: true, specialAction: {"action":"FORETELL","cost":[PAY_MANA
/// {2}],"from":["HAND"],"timing":"YOUR_TURN","faceDown":true}}`]. The special action (CR 116,
/// 702.143b) has no node kind of its own: seam gap 3.
const FORETELL: KeywordMacro = KeywordMacro {
    id: "FORETELL",
    name: "Foretell",
    cr_ref: "702.143",
    cr_rules: &["702.143a", "702.143b", "702.143c"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_foretell,
};

/// CR 702.143a, 702.143b.
fn expand_foretell(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let two = ManaCostDSL::parse("{2}").map_err(|e| a.bad(COST, e.to_string()))?;
    let action = special_action(
        a,
        "FORETELL",
        &[CostAST::PayMana { mana: two }],
        "YOUR_TURN",
        vec![("faceDown", Value::Bool(true))],
    )?;
    Ok(expansion(vec![alt_cost(
        a,
        vec![
            (FROM, zones(a, &[Zone::Exile])?),
            ("requires", Value::String("FORETOLD".to_owned())),
            ("afterTurnForetold", Value::Bool(true)),
            ("specialAction", action),
        ],
    )?]))
}

// CR 702.146
// CR 702.146a
/// DISTURB [cost] (CR 702.146): k0 STATIC [ALT_COST_GRANT `{cost, from: ["GRAVEYARD"],
/// castMode: "TRANSFORMED"}`]. No exile rider: the baseline CR has none.
const DISTURB: KeywordMacro = KeywordMacro {
    id: "DISTURB",
    name: "Disturb",
    cr_ref: "702.146",
    cr_rules: &["702.146a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_disturb,
};

/// CR 702.146a.
fn expand_disturb(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![alt_cost(
        a,
        vec![
            (FROM, zones(a, &[Zone::Graveyard])?),
            ("castMode", Value::String("TRANSFORMED".to_owned())),
        ],
    )?]))
}

// CR 702.173
// CR 702.173a
/// FREERUNNING [cost] (CR 702.173): k0 STATIC [ALT_COST_GRANT `{cost, requires:
/// "COMBAT_DAMAGE_BY_ASSASSIN_OR_LEADER"}`].
const FREERUNNING: KeywordMacro = KeywordMacro {
    id: "FREERUNNING",
    name: "Freerunning",
    cr_ref: "702.173",
    cr_rules: &["702.173a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_freerunning,
};

/// CR 702.173a.
fn expand_freerunning(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![alt_cost(
        a,
        vec![(
            "requires",
            Value::String("COMBAT_DAMAGE_BY_ASSASSIN_OR_LEADER".to_owned()),
        )],
    )?]))
}

// CR 702.176
// CR 702.176a
/// IMPENDING N—[cost] (CR 702.176), parameters `n` and `cost`: k0 STATIC [ALT_COST_GRANT
/// `{cost}`]; k1 REPLACEMENT with condition "impending cost paid": `ENTERS` of SELF with
/// `counterKind: "time"`, `counterCount: N`; k2 STATIC [CHAR layer 4 `{"op":"REMOVE_CARD_TYPES",
/// "cardTypes":["Creature"]}` on SELF] with condition "impending cost paid AND it has a time
/// counter"; k3 TRIGGERED at the beginning of your end step (`PHASE_STEP` `END` of CONTROLLER),
/// intervening if the same: `REMOVE_COUNTERS{objects: SELF, kind: "time", count: 1}`.
const IMPENDING: KeywordMacro = KeywordMacro {
    id: "IMPENDING",
    name: "Impending",
    cr_ref: "702.176",
    cr_rules: &["702.176a"],
    params: &[N_PARAM, COST_PARAM],
    multiplicity: Multiplicity::Independent,
    expand: expand_impending,
};

/// CR 702.176a.
fn expand_impending(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let k0 = alt_cost(a, vec![])?;
    let k1 = enters_with_counters(a, 1, TIME, n);
    let while_impending = PredicateAST::And(vec![paid(a.keyword()), has_time_counter()]);
    let mut not_creature = Modification::new("REMOVE_CARD_TYPES");
    not_creature
        .params
        .insert("cardTypes".to_owned(), Value::from(vec!["Creature"]));
    let k2 = AbilityAST::Static(StaticAbilityAST {
        base: with_condition(a.base(2), while_impending.clone()),
        effects: vec![StaticEffect::Char(CharacteristicEffect {
            layer: Layer::L4,
            affected: Affected::Selector(self_ref()),
            modification: not_creature,
            is_cda: None,
        })],
    });
    let k3 = triggered(
        a,
        3,
        Trigger::PhaseStep {
            step: StepId::End,
            whose: controller(),
        },
        Some(while_impending),
        vec![Instruction::RemoveCounters {
            objects: self_ref(),
            kind: TIME.to_owned(),
            count: literal(1),
        }],
    );
    Ok(expansion(vec![k0, k1, k2, k3]))
}

// CR 702.180
// CR 702.180a
// CR 702.180b
/// HARMONIZE [cost] (CR 702.180): k0 STATIC [ALT_COST_GRANT `{cost, from: ["GRAVEYARD"],
/// tapUpToOneCreature: true}`]; k1 STATIC [COST_REDUCTION `{onlyWithAlternative: "HARMONIZE",
/// genericAmount: {"MATH":{"op":"MAX","lhs":{"MEMORY":"harmonize.tappedPower"},"rhs":
/// {"LITERAL":0}}}}`] (generic mana equal to the tapped creature's power; 0 when no creature is
/// tapped, "up to one"); k2 REPLACEMENT with condition "harmonize cost paid": exile instead of
/// leaving the stack.
const HARMONIZE: KeywordMacro = KeywordMacro {
    id: "HARMONIZE",
    name: "Harmonize",
    cr_ref: "702.180",
    cr_rules: &["702.180a", "702.180b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_harmonize,
};

/// CR 702.180a, 702.180b.
fn expand_harmonize(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(
        a,
        vec![
            (FROM, zones(a, &[Zone::Graveyard])?),
            ("tapUpToOneCreature", Value::Bool(true)),
        ],
    )?;
    let amount = ValueExpressionAST::Math {
        op: MathOp::Max,
        lhs: Box::new(ValueExpressionAST::Memory(HARMONIZE_POWER_KEY.to_owned())),
        rhs: Box::new(literal(0)),
    };
    let reduction = keyword_rule(
        a,
        RuleKind::CostReduction,
        None,
        vec![
            ("onlyWithAlternative", Value::String(a.keyword().to_owned())),
            ("genericAmount", json(a, COST, &amount)?),
        ],
    )?;
    Ok(expansion(vec![
        k0,
        static_rule(a.base(1), reduction),
        leave_stack_exile(a, 2),
    ]))
}

// CR 702.185
// CR 702.185a
// CR 702.185b
/// WARP [cost] (CR 702.185): k0 STATIC [ALT_COST_GRANT `{cost, from: ["HAND"]}`]; k1 TRIGGERED
/// on `ENTERS` of SELF, intervening if "warp cost paid": a delayed trigger at the beginning of
/// the next end step exiling the permanent (`MOVE{toZone: EXILE}`, CR 608.3g); k2 STATIC
/// [CAST_PERMISSION `{from: ["EXILE"], afterTurnEnded: true, requires: "WARPED"}`] (its owner
/// may cast the warped card, paying its costs normally, after the turn it was exiled).
const WARP: KeywordMacro = KeywordMacro {
    id: "WARP",
    name: "Warp",
    cr_ref: "702.185",
    cr_rules: &["702.185a", "702.185b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_warp,
};

/// CR 702.185a, 702.185b.
fn expand_warp(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let k0 = alt_cost(a, vec![(FROM, zones(a, &[Zone::Hand])?)])?;
    let exile = at_next_end_step("$warpPermanent", |p| move_to(p, Zone::Exile));
    let permission = keyword_rule(
        a,
        RuleKind::CastPermission,
        None,
        vec![
            (FROM, zones(a, &[Zone::Exile])?),
            ("afterTurnEnded", Value::Bool(true)),
            ("requires", Value::String("WARPED".to_owned())),
        ],
    )?;
    Ok(expansion(vec![
        k0,
        enters_if_paid(a, 1, vec![exile]),
        static_rule(a.base(2), permission),
    ]))
}

// CR 702.170
// CR 702.170a
// CR 702.170b
// CR 702.170d
/// PLOT [cost] (CR 702.170), `cost` the special-action cost: k0 STATIC [ALT_COST_GRANT
/// `{withoutMana: true, from: ["EXILE"], requires: "PLOTTED", specialAction: {"action":"PLOT",
/// "cost": cost,"from":["HAND"],"timing":"SORCERY"}}`] (no `cost` member: it is cast without
/// paying its mana cost, and a RULE `cost` cannot be empty); k1 STATIC [CAST_PERMISSION `{from:
/// ["EXILE"], timing: "SORCERY", afterTurnBecamePlotted: true, requires: "PLOTTED"}`].
const PLOT: KeywordMacro = KeywordMacro {
    id: "PLOT",
    name: "Plot",
    cr_ref: "702.170",
    cr_rules: &["702.170a", "702.170b", "702.170d"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_plot,
};

/// CR 702.170a, 702.170d.
fn expand_plot(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let action = special_action(a, "PLOT", &cost, "SORCERY", vec![])?;
    let plotted = || Value::String("PLOTTED".to_owned());
    let grant = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        None,
        vec![
            ("withoutMana", Value::Bool(true)),
            (FROM, zones(a, &[Zone::Exile])?),
            ("requires", plotted()),
            ("specialAction", action),
        ],
    )?;
    let permission = keyword_rule(
        a,
        RuleKind::CastPermission,
        None,
        vec![
            (FROM, zones(a, &[Zone::Exile])?),
            ("timing", Value::String("SORCERY".to_owned())),
            ("afterTurnBecamePlotted", Value::Bool(true)),
            ("requires", plotted()),
        ],
    )?;
    Ok(expansion(vec![
        static_rule(a.base(0), grant),
        static_rule(a.base(1), permission),
    ]))
}
