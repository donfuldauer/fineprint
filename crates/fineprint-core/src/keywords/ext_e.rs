// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_e (REQ-DSL-014, SRS 14.7): the keyword abilities of CR 702.177 to
//! 702.196 that no earlier family registers: exhaust, max speed, start your engines!, mobilize,
//! job select, tiered, station, ∞ (infinity), mayhem, web-slinging, firebending, sneak,
//! paradigm, power-up, teamwork, storied and beam me up. Each expands into generic nodes only:
//! ACTIVATED, TRIGGERED, SPELL, STATIC (`RULE` and layer 6 `CHAR` effects) and REPLACEMENT
//! abilities. No macro sets a [`KeywordFacts`] flag. The expansion shapes, parameter keys and
//! the seam gaps are listed in `docs/DECISIONS.md`, "#76 FP-074 — Keyword macros R5 (keywords
//! 702.177 to 702.196)".
//!
//! # Conventions of the generated nodes
//!
//! - `cost` is one `CostAST` object, copied verbatim into the generated cost list; `n` is an
//!   integer from 1 to 2^53 - 1; `effect` is a non-empty array of `Instruction` objects;
//!   `ability` is one `AbilityAST` object. Every value is decoded with the DSL's own strict,
//!   depth-bounded decoder, and every generated ability is re-encoded and decoded before it is
//!   returned (a failure is [`KeywordError::BadParam`], never a panic; R12).
//! - A static ability that the CR says "functions while" the card is in a zone carries that
//!   zone in its `functionsIn` (CR 113.6). Every `RULE` effect carries `"keyword": <ID>` and
//!   `"objects": {"ref":"SELF"}`, as in the cost family (#72).
//! - "Its [keyword] cost was paid" is `COMPARE GE {"MEMORY":"costPaid.<key>"} 1`, `<key>` the
//!   lowercase keyword id (the key `record_spell_history` writes, #72).
//! - "Activate only once" is the activation limit `{"perGame": 1}`.
//! - "This object has [ability]" is a layer 6 `CHAR` effect on `{"ref":"SELF"}` with the
//!   modification `{"op":"ADD_ABILITY","ability": <ability>}`.

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationLimit, ActivationTiming, Affected,
    CharacteristicEffect, CostAST, EventKind, EventMatcher, EventSubject, FilterValue, Layer,
    Modification, ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind,
    RuleModification, SpellAbilityAST, StaticAbilityAST, StaticEffect, StepId, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::effect::{Instruction, NativeEffectAST, TokenSource};
use fineprint_dsl::expr::{
    Cmp, ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
    SelectorFilter, ValueExpressionAST, WordRef, Zone,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The ids of the macros registered by [`register_ext_e`], ascending (REQ-DSL-014).
pub const EXT_E_IDS: &[&str] = &[
    BEAM_ME_UP.id,
    EXHAUST.id,
    FIREBENDING.id,
    INFINITY.id,
    JOB_SELECT.id,
    MAX_SPEED.id,
    MAYHEM.id,
    MOBILIZE.id,
    PARADIGM.id,
    POWER_UP.id,
    SNEAK.id,
    START_YOUR_ENGINES.id,
    STATION.id,
    STORIED.id,
    TEAMWORK.id,
    TIERED.id,
    WEB_SLINGING.id,
];

/// Registers the seventeen ext_e keyword macros (CR 702.177 to 702.196; REQ-DSL-014) on `r`; it
/// composes with the other families in any order (no family shares an id with it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_ext_e(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        BEAM_ME_UP,
        EXHAUST,
        FIREBENDING,
        INFINITY,
        JOB_SELECT,
        MAX_SPEED,
        MAYHEM,
        MOBILIZE,
        PARADIGM,
        POWER_UP,
        SNEAK,
        START_YOUR_ENGINES,
        STATION,
        STORIED,
        TEAMWORK,
        TIERED,
        WEB_SLINGING,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key and variable names
// ---------------------------------------------------------------------------------------------

/// The cost parameter (one `CostAST` object).
const COST: &str = "cost";
/// The count parameter.
const N: &str = "n";
/// The instructions parameter of exhaust.
const EFFECT: &str = "effect";
/// The ability parameter of max speed and ∞ (one `AbilityAST` object).
const ABILITY: &str = "ability";
/// The RULE member naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE member naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The RULE member naming the zones a card may be cast or played from.
const FROM: &str = "from";
/// The RULE member naming a player.
const PLAYER: &str = "player";
/// The memory key prefix of "the [keyword] cost was paid" counts (#72).
const COST_PAID_PREFIX: &str = "costPaid.";
/// The charge counter kind (CR 702.184a).
const CHARGE: &str = "charge";
/// The memory key of the number of charge counters a station ability puts: the tapped
/// creature's power, or the characteristic a `STATION_SUBSTITUTE` rule names (CR 702.184c).
const STATION_AMOUNT_KEY: &str = "station.counterAmount";
/// The memory key under which the mobilize tokens are remembered.
const MOBILIZE_TOKENS_KEY: &str = "mobilize.tokens";
/// The variable the mobilize delayed trigger captures the tokens in.
const MOBILIZE_VAR: &str = "$mobilizeTokens";
/// The memory key under which the job select token is remembered.
const JOB_SELECT_TOKEN_KEY: &str = "jobSelect.token";
/// The memory key under which the paradigm copy is remembered.
const PARADIGM_COPY_KEY: &str = "paradigm.copy";
/// The memory key of how many spells with this spell's name its controller controlled that
/// resolved earlier this game (CR 702.192a: "the first time").
const PARADIGM_RESOLVED_KEY: &str = "paradigm.sameNameResolvedBefore";
/// The variable the paradigm delayed trigger captures the spell in.
const PARADIGM_VAR: &str = "$paradigmObject";
/// The native effect id of "add mana" (no DSL instruction adds mana; #17 FP-016).
const ADD_MANA_NATIVE: &str = "native.mana.add";
/// The `requires` value of "you discarded this card this turn" (CR 702.187b, 702.187c).
const DISCARDED_THIS_TURN: &str = "DISCARDED_THIS_TURN";
/// The harnessed designation (CR 701.64b), spelt as the HARNESS action writes it (#75).
const HARNESSED: &str = "Harnessed";
/// The enduring story designation (CR 702.195b).
const ENDURING_STORY: &str = "EnduringStory";
/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

// ---------------------------------------------------------------------------------------------
// Parameter lists
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The required cost parameter.
const COST_REQ: ParamSpec = ParamSpec {
    name: COST,
    kind: ParamKind::Cost,
    required: true,
};

/// Only the required cost parameter.
const COST_ONLY: &[ParamSpec] = &[COST_REQ];

/// Only the optional cost parameter (mayhem, CR 702.187b, 702.187c).
const COST_OPT: &[ParamSpec] = &[ParamSpec {
    name: COST,
    kind: ParamKind::Cost,
    required: false,
}];

/// Only the required `n` parameter.
const N_ONLY: &[ParamSpec] = &[ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
}];

/// Only the required `ability` parameter. `ParamKind` has no ability kind; `Instructions` (rules
/// text that does something) is the nearest.
const ABILITY_ONLY: &[ParamSpec] = &[ParamSpec {
    name: ABILITY,
    kind: ParamKind::Instructions,
    required: true,
}];

/// The required cost and effect parameters (exhaust).
const COST_AND_EFFECT: &[ParamSpec] = &[
    COST_REQ,
    ParamSpec {
        name: EFFECT,
        kind: ParamKind::Instructions,
        required: true,
    },
];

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

/// `CONTROLLED_BY {"ref":"CONTROLLER"}`: "you control".
const fn yours() -> PredicateAST {
    PredicateAST::ControlledBy {
        player: controller(),
    }
}

/// `{"ref":"REMEMBERED","key": key}`.
fn remembered(key: &str) -> ReferenceAST {
    ReferenceAST::Remembered {
        key: key.to_owned(),
    }
}

/// `{"ref":"BOUND","var": var}` as an object selector.
fn bound(var: &str) -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::Bound {
        var: var.to_owned(),
    })
}

/// A filter selector over `zone` with `predicate`, picking `count` objects when given.
fn filter_in(zone: Zone, count: Option<i64>, predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![zone]),
        count: count.map(|c| Box::new(literal(c))),
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// The objects in `zone` that are the object remembered under `key`.
fn remembered_in(zone: Zone, key: &str) -> ObjectSelectorAST {
    filter_in(
        zone,
        None,
        PredicateAST::SameAs {
            reference: remembered(key),
        },
    )
}

/// `{"pred":"COMPARE","cmp": cmp,"lhs": lhs,"rhs": rhs}`.
fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// "This permanent (SELF) is on the battlefield and `pred` holds for it":
/// `COMPARE GE (COUNT {"zones":["BATTLEFIELD"],"op":"AND","conditions":[SAME_AS SELF, pred]}) 1`.
fn self_on_battlefield_and(pred: PredicateAST) -> PredicateAST {
    compare(
        Cmp::Ge,
        ValueExpressionAST::Count(Box::new(filter_in(
            Zone::Battlefield,
            None,
            PredicateAST::And(vec![
                PredicateAST::SameAs {
                    reference: ReferenceAST::SelfRef,
                },
                pred,
            ]),
        ))),
        literal(1),
    )
}

/// "Its [keyword] cost was paid": `COMPARE GE {"MEMORY":"costPaid.<key>"} 1` (#72).
fn paid(id: &str) -> PredicateAST {
    compare(
        Cmp::Ge,
        ValueExpressionAST::Memory(format!("{COST_PAID_PREFIX}{}", id.to_ascii_lowercase())),
        literal(1),
    )
}

/// `HAS_CARD_TYPE value`.
fn has_card_type(value: &str) -> PredicateAST {
    PredicateAST::HasCardType {
        value: WordRef::Name(value.to_owned()),
    }
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The JSON array of zone wire names.
fn zones(a: &KeywordArgs<'_>, zs: &[Zone]) -> Result<Value, KeywordError> {
    json(a, FROM, &zs)
}

/// `base` with its `functionsIn` set to `zones` (CR 113.6: the zones the ability functions in).
fn functioning_in(mut base: AbilityBase, zones: &[Zone]) -> AbilityBase {
    base.functions_in = Some(zones.to_vec());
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

/// A STATIC ability with `base` and `rule` as its single effect.
fn static_rule(base: AbilityBase, rule: RuleModification) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: vec![StaticEffect::Rule(rule)],
    })
}

/// A STATIC ability with `base` granting `ability` to SELF: one layer 6 CHAR effect
/// `{"op":"ADD_ABILITY","ability": <ability>}` (CR 613.1f).
fn grant_ability(
    a: &KeywordArgs<'_>,
    base: AbilityBase,
    ability: &AbilityAST,
) -> Result<AbilityAST, KeywordError> {
    let mut m = Modification::new("ADD_ABILITY");
    m.params
        .insert(ABILITY.to_owned(), json(a, ABILITY, ability)?);
    Ok(AbilityAST::Static(StaticAbilityAST {
        base,
        effects: vec![StaticEffect::Char(CharacteristicEffect {
            layer: Layer::L6,
            affected: Affected::Selector(self_ref()),
            modification: m,
            is_cda: None,
        })],
    }))
}

/// The TRIGGERED ability `n` on `trigger` with `effect`: no intervening if, not optional, no
/// limit, targets or modes.
fn triggered(
    a: &KeywordArgs<'_>,
    n: usize,
    trigger: Trigger,
    effect: Vec<Instruction>,
) -> AbilityAST {
    AbilityAST::Triggered(TriggeredAbilityAST {
        base: a.base(n),
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect,
    })
}

/// An EVENT trigger on `kind` with subject `{"ref":"SELF"}`.
fn self_event(kind: EventKind) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(self_ref())),
        filters: None,
        bind: None,
        batch: None,
        batch_by: None,
        or_kinds: None,
    })
}

/// The ACTIVATED ability `n` with `cost`, `timing`, `limits` and `effect`; no condition,
/// targets or modes.
fn activated(
    a: &KeywordArgs<'_>,
    n: usize,
    cost: Vec<CostAST>,
    timing: Option<ActivationTiming>,
    limits: Option<Vec<ActivationLimit>>,
    effect: Vec<Instruction>,
) -> AbilityAST {
    AbilityAST::Activated(ActivatedAbilityAST {
        base: a.base(n),
        cost,
        timing,
        limits,
        activate_only_if: None,
        activation_price: None,
        activators: None,
        is_loyalty: None,
        targets: None,
        modes: None,
        effect,
    })
}

/// "Activate only once": `[{"perGame": 1}]`.
fn once() -> Option<Vec<ActivationLimit>> {
    Some(vec![ActivationLimit {
        group: None,
        per_turn: None,
        per_game: Some(1),
    }])
}

/// `{field: value}` event fields.
fn fields(pairs: Vec<(&str, FilterValue)>) -> BTreeMap<String, FilterValue> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// A REPLACEMENT ability with `base`, matching `event` of `{"ref":"SELF"}` with `filters` and
/// setting the event fields `set` instead (CR 614.1a).
fn replacement(
    base: AbilityBase,
    event: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    set: BTreeMap<String, FilterValue>,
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
        replace_with: vec![ReplacementOp::ModifyEvent { set }],
        optional: None,
        overrides_614_5: None,
        shield: None,
    })
}

/// An inline creature token definition: `colors`, one creature type, `p`/`t`.
fn inline_creature(colors: &[&str], subtype: &str, p: i64, t: i64) -> TokenSource {
    TokenSource::Inline(BTreeMap::from([
        ("cardTypes".to_owned(), Value::from(vec!["Creature"])),
        ("subtypes".to_owned(), Value::from(vec![subtype])),
        ("colors".to_owned(), Value::from(colors.to_vec())),
        ("power".to_owned(), Value::from(p)),
        ("toughness".to_owned(), Value::from(t)),
    ]))
}

/// The required cost parameter, decoded (one CostAST object; X stays unevaluated).
fn cost_req(a: &KeywordArgs<'_>) -> Result<CostAST, KeywordError> {
    a.cost(COST)?.ok_or_else(|| a.missing(COST))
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

/// Parameter `effect` (required): a non-empty JSON array of `Instruction` objects, each decoded
/// with the DSL's decoder.
fn effect_req(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let v = a.raw(EFFECT).ok_or_else(|| a.missing(EFFECT))?;
    let Value::Array(items) = v else {
        return Err(a.bad(EFFECT, "must be a non-empty array of instructions"));
    };
    if items.is_empty() {
        return Err(a.bad(EFFECT, "must not be empty"));
    }
    items
        .iter()
        .map(|i| Instruction::deserialize(i).map_err(|e| a.bad(EFFECT, e.to_string())))
        .collect()
}

/// Parameter `ability` (required): one `AbilityAST` object, decoded with the DSL's decoder.
fn ability_req(a: &KeywordArgs<'_>) -> Result<AbilityAST, KeywordError> {
    let v = a.raw(ABILITY).ok_or_else(|| a.missing(ABILITY))?;
    AbilityAST::deserialize(v).map_err(|e| a.bad(ABILITY, e.to_string()))
}

/// The expansion of `abilities` (no facts), after checking that each one encodes and decodes
/// back equal (R12: an accepted parameter can never yield an ability the DSL refuses, e.g. a
/// granted ability nested too deep). A failure is [`KeywordError::BadParam`] on the first
/// parameter present (by name).
fn checked(a: &KeywordArgs<'_>, abilities: Vec<AbilityAST>) -> Result<Expansion, KeywordError> {
    let param = a
        .instance
        .params
        .as_ref()
        .and_then(|p| p.keys().next().cloned())
        .unwrap_or_default();
    for ab in &abilities {
        let v = serde_json::to_value(ab).map_err(|e| a.bad(&param, e.to_string()))?;
        let back = AbilityAST::deserialize(&v).map_err(|e| a.bad(&param, e.to_string()))?;
        if &back != ab {
            return Err(a.bad(&param, "the expansion does not round-trip"));
        }
    }
    Ok(Expansion {
        abilities,
        facts: KeywordFacts::default(),
    })
}

// ---------------------------------------------------------------------------------------------
// Activated abilities
// ---------------------------------------------------------------------------------------------

// CR 702.177
// CR 702.177a
/// EXHAUST — [cost]: [effect] (CR 702.177), parameters `cost` and `effect`: k0 ACTIVATED
/// `{cost: [cost], limits: [{"perGame": 1}], effect}` ("[Cost]: [Effect]. Activate only once.").
const EXHAUST: KeywordMacro = KeywordMacro {
    id: "EXHAUST",
    name: "Exhaust",
    cr_ref: "702.177",
    cr_rules: &["702.177a"],
    params: COST_AND_EFFECT,
    multiplicity: Multiplicity::Independent,
    expand: expand_exhaust,
};

/// CR 702.177a. GAP: 702.177b (other effects asking whether an exhaust ability was begun this
/// turn) needs the activation history to know which abilities are exhaust abilities.
fn expand_exhaust(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_req(a)?;
    let effect = effect_req(a)?;
    checked(a, vec![activated(a, 0, vec![cost], None, once(), effect)])
}

// CR 702.193
// CR 702.193a
// CR 702.193b
/// POWER-UP — [cost] (CR 702.193), parameter `cost`: k0 ACTIVATED `{cost: [cost], limits:
/// [{"perGame": 1}], effect: []}`; k1 STATIC [COST_REDUCTION `{ability: <k0 id>,
/// reduceByManaCostOf: {"ref":"SELF"}}`] with condition "this permanent entered this turn"
/// (`ENTERED_THIS_TURN` of SELF on the battlefield). The optional `effect` is that of k0, as for
/// EXHAUST (#387). CR-127: the optional `ability` supplies the complete activation instead, with
/// targets, modes or timing. Legacy cost-only instances retain an empty k0 and are rejected by
/// the live host.
const POWER_UP: KeywordMacro = KeywordMacro {
    id: "POWER_UP",
    name: "Power-up",
    cr_ref: "702.193",
    cr_rules: &["702.193a", "702.193b"],
    params: &[
        COST_REQ,
        ParamSpec {
            name: EFFECT,
            kind: ParamKind::Instructions,
            required: false,
        },
        ParamSpec {
            name: ABILITY,
            kind: ParamKind::Instructions,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_power_up,
};

/// CR 702.193a: "If this permanent entered this turn, this ability's cost is reduced by this
/// permanent's mana cost. Activate this ability only once." CR 702.193b: the reduction follows
/// the mana types (the cost calculator's job, keyed by `reduceByManaCostOf`).
fn expand_power_up(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_req(a)?;
    let k0 = if a.raw(EFFECT).is_some() {
        if a.raw(ABILITY).is_some() {
            return Err(a.bad(EFFECT, "power-up takes an effect or an ability, not both"));
        }
        if !matches!(cost, CostAST::PayMana { .. }) {
            return Err(a.bad(COST, "power-up needs one mana cost"));
        }
        activated(a, 0, vec![cost], None, once(), effect_req(a)?)
    } else if a.raw(ABILITY).is_some() {
        let AbilityAST::Activated(mut activation) = ability_req(a)? else {
            return Err(a.bad(ABILITY, "expected an activated ability"));
        };
        if !matches!(cost, CostAST::PayMana { .. })
            || activation.cost.as_slice() != std::slice::from_ref(&cost)
            || activation.limits.is_some()
            || activation.base.functions_in.is_some()
            || activation.base.is_mana_ability == Some(true)
            || activation.is_loyalty == Some(true)
            || activation.effect.is_empty()
        {
            return Err(a.bad(
                ABILITY,
                "power-up needs one matching mana cost and a nonempty battlefield activation",
            ));
        }
        let condition = activation.base.condition.take();
        activation.base = a.base(0);
        activation.base.condition = condition;
        activation.limits = once();
        AbilityAST::Activated(activation)
    } else {
        activated(a, 0, vec![cost], None, once(), Vec::new())
    };
    let reduction = keyword_rule(
        a,
        RuleKind::CostReduction,
        None,
        vec![
            (ABILITY, Value::String(a.ability_id(0))),
            ("reduceByManaCostOf", json(a, COST, &self_ref())?),
        ],
    )?;
    let k1 = static_rule(
        with_condition(
            a.base(1),
            self_on_battlefield_and(PredicateAST::EnteredThisTurn),
        ),
        reduction,
    );
    checked(a, vec![k0, k1])
}

// CR 702.184
// CR 702.184a
// CR 702.184c
/// STATION (CR 702.184): k0 ACTIVATED `{cost: [TAP_OBJECTS{selector: another untapped creature
/// you control, count: 1}], timing: SORCERY, effect: [PUT_COUNTERS{objects: SELF, kind:
/// "charge", count: {"MEMORY":"station.counterAmount"}}]}`. The memory value is the tapped
/// creature's power, or the characteristic a `STATION_SUBSTITUTE` rule names (CR 702.184c).
const STATION: KeywordMacro = KeywordMacro {
    id: "STATION",
    name: "Station",
    cr_ref: "702.184",
    cr_rules: &["702.184a", "702.184c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_station,
};

/// CR 702.184a: "Tap another untapped creature you control: Put a number of charge counters on
/// this permanent equal to the tapped creature's power. Activate only as a sorcery."
fn expand_station(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let another_untapped_creature = filter_in(
        Zone::Battlefield,
        None,
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Untapped,
            yours(),
            PredicateAST::Not(Box::new(PredicateAST::SameAs {
                reference: ReferenceAST::SelfRef,
            })),
        ]),
    );
    let tap = CostAST::TapObjects {
        selector: another_untapped_creature,
        count: literal(1),
    };
    let counters = Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: self_ref(),
        kind: CHARGE.to_owned(),
        count: ValueExpressionAST::Memory(STATION_AMOUNT_KEY.to_owned()),
    };
    checked(
        a,
        vec![activated(
            a,
            0,
            vec![tap],
            Some(ActivationTiming::Sorcery),
            None,
            vec![counters],
        )],
    )
}

// ---------------------------------------------------------------------------------------------
// Ability-granting statics
// ---------------------------------------------------------------------------------------------

// CR 702.178
// CR 702.178a
// CR 702.178b
/// MAX SPEED — [ability] (CR 702.178), parameter `ability`: k0 STATIC with condition
/// `PLAYER_HAS_MAX_SPEED {"ref":"CONTROLLER"}` ("as long as your speed is 4", CR 702.179e):
/// layer 6 CHAR `ADD_ABILITY` of the ability on SELF. When the granted ability states the
/// zones it functions in, k0's `functionsIn` is those zones (CR 702.178b).
const MAX_SPEED: KeywordMacro = KeywordMacro {
    id: "MAX_SPEED",
    name: "Max Speed",
    cr_ref: "702.178",
    cr_rules: &["702.178a", "702.178b"],
    params: ABILITY_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_max_speed,
};

/// CR 702.178a, 702.178b.
fn expand_max_speed(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let ability = ability_req(a)?;
    let mut base = with_condition(
        a.base(0),
        PredicateAST::PlayerHasMaxSpeed {
            player: controller(),
        },
    );
    if let Some(zs) = &ability.base().functions_in {
        base = functioning_in(base, zs);
    }
    let k0 = grant_ability(a, base, &ability)?;
    checked(a, vec![k0])
}

// CR 702.186
// CR 702.186a
// CR 702.186b
/// ∞ — [ability] (CR 702.186), parameter `ability`: k0 STATIC with condition "this permanent is
/// harnessed" (`HAS_DESIGNATION Harnessed` of SELF on the battlefield, CR 701.64b): layer 6
/// CHAR `ADD_ABILITY` of the ability on SELF.
const INFINITY: KeywordMacro = KeywordMacro {
    id: "INFINITY",
    name: "∞ (Infinity)",
    cr_ref: "702.186",
    cr_rules: &["702.186a", "702.186b"],
    params: ABILITY_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_infinity,
};

/// CR 702.186b: "As long as this permanent is harnessed, it has [ability]."
fn expand_infinity(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let ability = ability_req(a)?;
    let base = with_condition(
        a.base(0),
        self_on_battlefield_and(PredicateAST::HasDesignation {
            kind: HARNESSED.to_owned(),
        }),
    );
    let k0 = grant_ability(a, base, &ability)?;
    checked(a, vec![k0])
}

// ---------------------------------------------------------------------------------------------
// Rule statics
// ---------------------------------------------------------------------------------------------

// CR 702.179
// CR 702.179a
// CR 702.179b
/// START YOUR ENGINES! (CR 702.179): k0 STATIC [SBA_RULE `{player: {"ref":"CONTROLLER"},
/// ifNoSpeed: true, setSpeed: 1}`] ("if a player controls a permanent with start your engines!
/// and that player has no speed, their speed becomes 1. This is a state-based action.").
const START_YOUR_ENGINES: KeywordMacro = KeywordMacro {
    id: "START_YOUR_ENGINES",
    name: "Start Your Engines!",
    cr_ref: "702.179",
    cr_rules: &["702.179a", "702.179b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_start_your_engines,
};

/// CR 702.179a, 702.179b (a player has no speed until something sets it).
fn expand_start_your_engines(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let rule = keyword_rule(
        a,
        RuleKind::SbaRule,
        None,
        vec![
            (PLAYER, json(a, PLAYER, &controller())?),
            ("ifNoSpeed", Value::Bool(true)),
            ("setSpeed", Value::from(1)),
        ],
    )?;
    checked(a, vec![static_rule(a.base(0), rule)])
}

// CR 702.183
// CR 702.183a
/// TIERED (CR 702.183): k0 STATIC with `functionsIn: ["STACK"]`: [ADDITIONAL_COST_REQUIRE
/// `{optional: false, modeCosts: true, chooseModes: 1}`] ("Choose one. As an additional cost to
/// cast this spell, pay the cost associated with that mode."; no cost member: the chosen mode's
/// own cost is the additional cost, as SPREE, #72).
const TIERED: KeywordMacro = KeywordMacro {
    id: "TIERED",
    name: "Tiered",
    cr_ref: "702.183",
    cr_rules: &["702.183a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_tiered,
};

/// CR 702.183a.
fn expand_tiered(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let rule = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        None,
        vec![
            ("optional", Value::Bool(false)),
            ("modeCosts", Value::Bool(true)),
            ("chooseModes", Value::from(1)),
        ],
    )?;
    checked(
        a,
        vec![static_rule(functioning_in(a.base(0), &[Zone::Stack]), rule)],
    )
}

// CR 702.194
// CR 702.194a
// CR 702.194b
/// TEAMWORK N (CR 702.194), parameter `n`: k0 STATIC with `functionsIn: ["STACK"]`:
/// [ADDITIONAL_COST_REQUIRE `{optional: true, tapCreatures: <untapped creatures you control>,
/// minTotalPower: N}`] ("As an additional cost to cast this spell, you may tap any number of
/// creatures you control with total power N or more."). Whether teamwork was used is the
/// spell history `costPaid.teamwork` (CR 702.194b).
const TEAMWORK: KeywordMacro = KeywordMacro {
    id: "TEAMWORK",
    name: "Teamwork",
    cr_ref: "702.194",
    cr_rules: &["702.194a", "702.194b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_teamwork,
};

/// CR 702.194a, 702.194b. GAP: no CostAST taps creatures by total power; 702.194c (targets
/// chosen only if teamwork was used) is the casting procedure's job.
fn expand_teamwork(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let creatures = filter_in(
        Zone::Battlefield,
        None,
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Untapped,
            yours(),
        ]),
    );
    let rule = keyword_rule(
        a,
        RuleKind::AdditionalCostRequire,
        None,
        vec![
            ("optional", Value::Bool(true)),
            ("tapCreatures", json(a, N, &creatures)?),
            ("minTotalPower", Value::from(n)),
        ],
    )?;
    checked(
        a,
        vec![static_rule(functioning_in(a.base(0), &[Zone::Stack]), rule)],
    )
}

// CR 702.195
// CR 702.195a
// CR 702.195b
// CR 702.195c
/// STORIED (CR 702.195): k0 STATIC with condition "you control three or more permanents that
/// are artifacts, Sagas and/or legendary" (`COUNT` of those `GE 3`): [SBA_RULE `{player:
/// {"ref":"CONTROLLER"}, unlessPlayerHas: "EnduringStory", setsDesignation: "EnduringStory",
/// forRestOfGame: true, reapplyBeforeTriggers: true}`].
const STORIED: KeywordMacro = KeywordMacro {
    id: "STORIED",
    name: "Storied",
    cr_ref: "702.195",
    cr_rules: &["702.195a", "702.195b", "702.195c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_storied,
};

/// CR 702.195a (the check and the designation for the rest of the game), 702.195b (a player
/// designation any number of players may have), 702.195c (continuous effects are reapplied
/// before triggers are checked).
fn expand_storied(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let qualifying = filter_in(
        Zone::Battlefield,
        None,
        PredicateAST::And(vec![
            PredicateAST::IsPermanent,
            yours(),
            PredicateAST::Or(vec![
                has_card_type("Artifact"),
                PredicateAST::HasSubtype {
                    value: WordRef::Name("Saga".to_owned()),
                },
                PredicateAST::HasSupertype {
                    value: WordRef::Name("Legendary".to_owned()),
                },
            ]),
        ]),
    );
    let three_or_more = compare(
        Cmp::Ge,
        ValueExpressionAST::Count(Box::new(qualifying)),
        literal(3),
    );
    let designation = || Value::String(ENDURING_STORY.to_owned());
    let rule = keyword_rule(
        a,
        RuleKind::SbaRule,
        None,
        vec![
            (PLAYER, json(a, PLAYER, &controller())?),
            ("unlessPlayerHas", designation()),
            ("setsDesignation", designation()),
            ("forRestOfGame", Value::Bool(true)),
            ("reapplyBeforeTriggers", Value::Bool(true)),
        ],
    )?;
    checked(
        a,
        vec![static_rule(with_condition(a.base(0), three_or_more), rule)],
    )
}

// ---------------------------------------------------------------------------------------------
// Alternative costs and permissions
// ---------------------------------------------------------------------------------------------

// CR 702.187
// CR 702.187a
// CR 702.187b
// CR 702.187c
/// MAYHEM [cost] (CR 702.187), optional parameter `cost`: k0 STATIC with `functionsIn:
/// ["GRAVEYARD"]` (CR 702.187a). With `cost`: [ALT_COST_GRANT `{cost: [cost], from:
/// ["GRAVEYARD"], requires: "DISCARDED_THIS_TURN"}`] (CR 702.187b); without: [PLAY_PERMISSION
/// `{from: ["GRAVEYARD"], requires: "DISCARDED_THIS_TURN"}`] (CR 702.187c).
const MAYHEM: KeywordMacro = KeywordMacro {
    id: "MAYHEM",
    name: "Mayhem",
    cr_ref: "702.187",
    cr_rules: &["702.187a", "702.187b", "702.187c"],
    params: COST_OPT,
    multiplicity: Multiplicity::Independent,
    expand: expand_mayhem,
};

/// CR 702.187a, 702.187b, 702.187c.
fn expand_mayhem(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = a.cost(COST)?;
    let extra = vec![
        (FROM, zones(a, &[Zone::Graveyard])?),
        ("requires", Value::String(DISCARDED_THIS_TURN.to_owned())),
    ];
    let rule = match cost {
        Some(c) => keyword_rule(a, RuleKind::AltCostGrant, Some(vec![c]), extra)?,
        None => keyword_rule(a, RuleKind::PlayPermission, None, extra)?,
    };
    checked(
        a,
        vec![static_rule(
            functioning_in(a.base(0), &[Zone::Graveyard]),
            rule,
        )],
    )
}

// CR 702.188
// CR 702.188a
/// WEB-SLINGING [cost] (CR 702.188), parameter `cost`: k0 STATIC with `functionsIn:
/// ["STACK"]`: [ALT_COST_GRANT `{cost: [cost, RETURN_TO_HAND{selector: a tapped creature you
/// control}]}`] (no `from`: any zone it can be cast from).
const WEB_SLINGING: KeywordMacro = KeywordMacro {
    id: "WEB_SLINGING",
    name: "Web-slinging",
    cr_ref: "702.188",
    cr_rules: &["702.188a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_web_slinging,
};

/// CR 702.188a: "You may cast this spell by paying [cost] and returning a tapped creature you
/// control to its owner's hand rather than paying its mana cost."
fn expand_web_slinging(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_req(a)?;
    let tapped_creature = filter_in(
        Zone::Battlefield,
        Some(1),
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Tapped,
            yours(),
        ]),
    );
    let costs = vec![
        cost,
        CostAST::ReturnToHand {
            selector: tapped_creature,
        },
    ];
    let rule = keyword_rule(a, RuleKind::AltCostGrant, Some(costs), vec![])?;
    checked(
        a,
        vec![static_rule(functioning_in(a.base(0), &[Zone::Stack]), rule)],
    )
}

// CR 702.190
// CR 702.190a
// CR 702.190b
/// SNEAK [cost] (CR 702.190), parameter `cost`: k0 STATIC with `functionsIn: ["STACK"]`:
/// [ALT_COST_GRANT `{cost: [cost, RETURN_TO_HAND{selector: an attacking creature you control}],
/// timing: "INSTANT", step: "DECLARE_BLOCKERS", turn: "YOURS", returnedUnblocked: true}`]; k1
/// REPLACEMENT with condition "sneak cost paid": `ENTERS` of SELF, the event fields `tapped`
/// set to true and `attacking` to `"SAME_AS_RETURNED"` (CR 702.190b).
const SNEAK: KeywordMacro = KeywordMacro {
    id: "SNEAK",
    name: "Sneak",
    cr_ref: "702.190",
    cr_rules: &["702.190a", "702.190b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_sneak,
};

/// CR 702.190a, 702.190b. GAP: the DSL has no "unblocked" predicate, so the returned creature's
/// selector says "attacking" and `returnedUnblocked: true` asks the cost payer for unblocked.
fn expand_sneak(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_req(a)?;
    let attacking_creature = filter_in(
        Zone::Battlefield,
        Some(1),
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Attacking,
            yours(),
        ]),
    );
    let costs = vec![
        cost,
        CostAST::ReturnToHand {
            selector: attacking_creature,
        },
    ];
    let rule = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        Some(costs),
        vec![
            ("timing", Value::String("INSTANT".to_owned())),
            ("step", Value::String("DECLARE_BLOCKERS".to_owned())),
            ("turn", Value::String("YOURS".to_owned())),
            ("returnedUnblocked", Value::Bool(true)),
        ],
    )?;
    let k0 = static_rule(functioning_in(a.base(0), &[Zone::Stack]), rule);
    let k1 = replacement(
        with_condition(a.base(1), paid(a.keyword())),
        EventKind::Enters,
        None,
        fields(vec![
            ("tapped", FilterValue::Bool(true)),
            (
                "attacking",
                FilterValue::Name("SAME_AS_RETURNED".to_owned()),
            ),
        ]),
    );
    checked(a, vec![k0, k1])
}

/// The designation of a permanent that can't be returned for a beam me up cost.
pub(crate) const CANT_BE_BEAMED_UP: &str = "cantBeBeamedUp";

// CR 702.196
// CR 702.196a
// CR 702.196b
/// BEAM ME UP [cost] (CR 702.196), parameter `cost`: k0 STATIC with `functionsIn:
/// ["GRAVEYARD"]`: [ALT_COST_GRANT `{cost: [cost, RETURN_TO_HAND{selector: a creature you
/// control}], from: ["GRAVEYARD"], spellTypes: ["Instant","Sorcery"], excludeCantBeBeamedUp:
/// true}`]; k1 REPLACEMENT with `functionsIn: ["STACK"]` and condition "beam me up cost paid":
/// `ZONE_CHANGE` of SELF from `STACK`, `to` set to `EXILE` (exile instead of leaving the stack
/// any other way).
const BEAM_ME_UP: KeywordMacro = KeywordMacro {
    id: "BEAM_ME_UP",
    name: "Beam me up",
    cr_ref: "702.196",
    cr_rules: &["702.196a", "702.196b"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_beam_me_up,
};

/// CR 702.196a (the two static abilities), 702.196b (a creature that can't be beamed up can't
/// be returned to pay the cost).
fn expand_beam_me_up(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_req(a)?;
    let creature = filter_in(
        Zone::Battlefield,
        Some(1),
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            yours(),
            PredicateAST::Not(Box::new(PredicateAST::HasDesignation {
                kind: CANT_BE_BEAMED_UP.into(),
            })),
        ]),
    );
    let costs = vec![cost, CostAST::ReturnToHand { selector: creature }];
    let rule = keyword_rule(
        a,
        RuleKind::AltCostGrant,
        Some(costs),
        vec![
            (FROM, zones(a, &[Zone::Graveyard])?),
            ("spellTypes", Value::from(vec!["Instant", "Sorcery"])),
            ("excludeCantBeBeamedUp", Value::Bool(true)),
        ],
    )?;
    let k0 = static_rule(functioning_in(a.base(0), &[Zone::Graveyard]), rule);
    let k1 = replacement(
        with_condition(functioning_in(a.base(1), &[Zone::Stack]), paid(a.keyword())),
        EventKind::ZoneChange,
        Some(fields(vec![("from", FilterValue::Zone(Zone::Stack))])),
        fields(vec![("to", FilterValue::Zone(Zone::Exile))]),
    );
    checked(a, vec![k0, k1])
}

// ---------------------------------------------------------------------------------------------
// Triggered abilities
// ---------------------------------------------------------------------------------------------

// CR 702.181
// CR 702.181a
/// MOBILIZE N (CR 702.181), parameter `n`: k0 TRIGGERED on `ATTACKS` of SELF:
/// `CREATE_TOKEN{inline 1/1 red Warrior creature, count: N, modifiers: {tapped: true,
/// attacking: true, rememberAs: "mobilize.tokens"}}`, then a one-shot delayed trigger at the
/// beginning of the next end step capturing those tokens: `SACRIFICE{player: CONTROLLER,
/// selector: the tokens, count: their number}`.
const MOBILIZE: KeywordMacro = KeywordMacro {
    id: "MOBILIZE",
    name: "Mobilize",
    cr_ref: "702.181",
    cr_rules: &["702.181a"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_mobilize,
};

/// CR 702.181a: "Whenever this creature attacks, create N 1/1 red Warrior creature tokens.
/// Those tokens enter tapped and attacking. Sacrifice them at the beginning of the next end
/// step."
fn expand_mobilize(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let create = Instruction::CreateToken {
        token: inline_creature(&["red"], "Warrior", 1, 1),
        count: literal(n),
        modifiers: Some(BTreeMap::from([
            ("tapped".to_owned(), Value::Bool(true)),
            ("attacking".to_owned(), Value::Bool(true)),
            (
                "rememberAs".to_owned(),
                Value::String(MOBILIZE_TOKENS_KEY.to_owned()),
            ),
        ])),
        controller: None,
    };
    let sacrifice = Instruction::Sacrifice {
        player: controller(),
        selector: bound(MOBILIZE_VAR),
        count: ValueExpressionAST::Count(Box::new(bound(MOBILIZE_VAR))),
        choice: None,
    };
    let delayed = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::PhaseStep {
            step: StepId::End,
            whose: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
        },
        effect: vec![sacrifice],
        captures: Some(BTreeMap::from([(
            MOBILIZE_VAR.to_owned(),
            remembered_in(Zone::Battlefield, MOBILIZE_TOKENS_KEY),
        )])),
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    checked(
        a,
        vec![triggered(
            a,
            0,
            self_event(EventKind::Attacks),
            vec![create, delayed],
        )],
    )
}

// CR 702.182
// CR 702.182a
/// JOB SELECT (CR 702.182): k0 TRIGGERED on `ENTERS` of SELF: `CREATE_TOKEN{inline 1/1
/// colorless Hero creature, count: 1, modifiers: {rememberAs: "jobSelect.token"}}`, then
/// `ATTACH{objects: SELF, to: that token}`.
const JOB_SELECT: KeywordMacro = KeywordMacro {
    id: "JOB_SELECT",
    name: "Job Select",
    cr_ref: "702.182",
    cr_rules: &["702.182a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_job_select,
};

/// CR 702.182a: "When this Equipment enters, create a 1/1 colorless Hero creature token, then
/// attach this Equipment to it."
fn expand_job_select(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let create = Instruction::CreateToken {
        token: inline_creature(&[], "Hero", 1, 1),
        count: literal(1),
        modifiers: Some(BTreeMap::from([(
            "rememberAs".to_owned(),
            Value::String(JOB_SELECT_TOKEN_KEY.to_owned()),
        )])),
        controller: None,
    };
    let attach = Instruction::Attach {
        objects: self_ref(),
        to: remembered_in(Zone::Battlefield, JOB_SELECT_TOKEN_KEY),
    };
    checked(
        a,
        vec![triggered(
            a,
            0,
            self_event(EventKind::Enters),
            vec![create, attach],
        )],
    )
}

// CR 702.189
// CR 702.189a
// CR 702.189b
/// FIREBENDING N (CR 702.189), parameter `n`: k0 TRIGGERED on `ATTACKS` of SELF:
/// `NATIVE_EFFECT{id: "native.mana.add", version: 1, params: {player: CONTROLLER, mana: "{R}",
/// amount: N, keepUntil: "END_OF_COMBAT", firebends: true}}` (add N {R}; until end of combat the
/// mana is not lost as steps and phases end; its resolution is a "player firebends" event,
/// CR 702.189b).
const FIREBENDING: KeywordMacro = KeywordMacro {
    id: "FIREBENDING",
    name: "Firebending",
    cr_ref: "702.189",
    cr_rules: &["702.189a", "702.189b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_firebending,
};

/// CR 702.189a, 702.189b. GAP: no native effect is registered under `native.mana.add` yet.
fn expand_firebending(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let add = Instruction::NativeEffect(NativeEffectAST {
        id: ADD_MANA_NATIVE.to_owned(),
        version: 1,
        params: BTreeMap::from([
            (PLAYER.to_owned(), json(a, N, &controller())?),
            ("mana".to_owned(), Value::String("{R}".to_owned())),
            ("amount".to_owned(), Value::from(n)),
            (
                "keepUntil".to_owned(),
                Value::String("END_OF_COMBAT".to_owned()),
            ),
            ("firebends".to_owned(), Value::Bool(true)),
        ]),
        layers: None,
        rule_kinds: None,
    });
    checked(
        a,
        vec![triggered(a, 0, self_event(EventKind::Attacks), vec![add])],
    )
}

// ---------------------------------------------------------------------------------------------
// Spell abilities
// ---------------------------------------------------------------------------------------------

// CR 702.192
// CR 702.192a
/// PARADIGM (CR 702.192): two SPELL abilities. k0: `IF{cond: {"MEMORY":
/// "paradigm.sameNameResolvedBefore"} EQ 0, then: [CREATE_DELAYED_TRIGGER{trigger: PHASE_STEP
/// PRECOMBAT_MAIN of CONTROLLER, oneShot: false, captures: {"$paradigmObject": SELF}, effect:
/// [CREATE_COPY_TOKEN{of: the captured object, except: {zone: "EXILE", rememberAs:
/// "paradigm.copy"}}, MAY{player: CONTROLLER, body: [CAST_FROM{objects: that copy in exile,
/// withoutPaying: true}]}]}]}`; k1: `MOVE{objects: SELF, toZone: EXILE}` ("Exile this spell.").
const PARADIGM: KeywordMacro = KeywordMacro {
    id: "PARADIGM",
    name: "Paradigm",
    cr_ref: "702.192",
    cr_rules: &["702.192a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_paradigm,
};

/// CR 702.192a: "If this is the first time a spell you control with this spell's name has
/// resolved this game, at the beginning of each of your precombat main phases for the rest of
/// the game, create a copy of this object in exile. You may cast the copy without paying its
/// mana cost" and "Exile this spell."
fn expand_paradigm(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let copy = Instruction::CreateCopyToken {
        count: None,
        of: bound(PARADIGM_VAR),
        except: Some(BTreeMap::from([
            ("zone".to_owned(), json(a, PARADIGM_VAR, &Zone::Exile)?),
            (
                "rememberAs".to_owned(),
                Value::String(PARADIGM_COPY_KEY.to_owned()),
            ),
        ])),
    };
    let cast = Instruction::May {
        bind: None,
        player: controller(),
        body: vec![Instruction::CastFrom {
            caster: None,
            max_spells: None,
            max_mana_value: None,
            offer: None,
            spell_filter: None,
            exile_on_graveyard: None,
            spend_as: None,
            lands: None,
            objects: remembered_in(Zone::Exile, PARADIGM_COPY_KEY),
            without_paying: Some(true),
            alt_cost: None,
            alt_cost_keyword: None,
            additional_cost: None,
            transformed: None,
        }],
    };
    let delayed = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::PhaseStep {
            step: StepId::PrecombatMain,
            whose: controller(),
        },
        effect: vec![copy, cast],
        captures: Some(BTreeMap::from([(PARADIGM_VAR.to_owned(), self_ref())])),
        one_shot: false,
        this_turn: None,
        duration: None,
    };
    let first_time = compare(
        Cmp::Eq,
        ValueExpressionAST::Memory(PARADIGM_RESOLVED_KEY.to_owned()),
        literal(0),
    );
    let k0 = AbilityAST::Spell(SpellAbilityAST {
        base: a.base(0),
        targets: None,
        modes: None,
        effect: vec![Instruction::If {
            cond: first_time,
            then: vec![delayed],
            otherwise: None,
        }],
    });
    let k1 = AbilityAST::Spell(SpellAbilityAST {
        base: a.base(1),
        targets: None,
        modes: None,
        effect: vec![Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: self_ref(),
            to_zone: Zone::Exile,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        }],
    });
    checked(a, vec![k0, k1])
}
