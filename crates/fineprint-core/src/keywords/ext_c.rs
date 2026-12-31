// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family ext_c (REQ-DSL-014, SRS 14.7): the keyword abilities of CR 702.101 to
//! 702.136 (afterlife, aftermath, ascend, awaken, crew, dethrone, embalm, emerge, eternalize,
//! exploit, extort, fabricate, fuse, ingest, jump-start, melee, myriad, outlast, renown, riot,
//! surge, tribute and undaunted; hidden agenda and partner are deferred). Each expands into
//! generic nodes only: TRIGGERED, ACTIVATED, SPELL and REPLACEMENT abilities and STATIC abilities
//! with RULE (`ALT_COST_GRANT`, `ADDITIONAL_COST_REQUIRE`, `CAST_PERMISSION`, `COST_REDUCTION`,
//! `PROHIBITION`, `SBA_RULE`) or CHAR effects. No macro sets a [`super::KeywordFacts`] flag.
//! Expansion shapes, parameter keys and the seam gaps are listed in `docs/DECISIONS.md`, "#76
//! FP-074 — Keyword macros R3".
//!
//! # Conventions of the generated nodes
//!
//! - `S` = `{"ref":"SELF"}`; "you control" is `CONTROLLED_BY {"ref":"CONTROLLER"}`.
//! - The `cost` parameter is one `CostAST` object (a non-empty array of them is also accepted,
//!   as in the earlier cost families); a cost with X stays unevaluated.
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1).
//! - Zone restrictions the CR states ("functions while ... on the stack / in a graveyard / in a
//!   player's hand") are the generated ability's own `functionsIn`.
//! - "Its [keyword] cost was paid" is `COMPARE GE {"MEMORY":"costPaid.<key>"} 1`, `<key>` the
//!   lowercase keyword id, as in the cost family (#72).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, ActivationLimit, ActivationTiming, Affected,
    CharacteristicEffect, CostAST, EventKind, EventMatcher, EventSubject, FilterValue, Layer,
    Modification, PtValue, ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind,
    RuleModification, SpellAbilityAST, StaticAbilityAST, StaticEffect, StepId, TargetSlotAST,
    Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::effect::{
    DesignationValue, DurationAST, Instruction, InstructionMode, MemoryStore, RememberSource,
    TokenSource,
};
use fineprint_dsl::expr::{
    Cmp, Direction, HistoryQuery, MathOp, ObjectSelectorAST, OrderKey, Ordering, PlayerGroup,
    PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, Zone,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde::Serialize;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The ids of the macros registered by [`register_ext_c`], ascending (REQ-DSL-014).
pub const EXT_C_IDS: &[&str] = &[
    AFTERLIFE.id,
    AFTERMATH.id,
    ASCEND.id,
    AWAKEN.id,
    CREW.id,
    DETHRONE.id,
    EMBALM.id,
    EMERGE.id,
    ETERNALIZE.id,
    EXPLOIT.id,
    EXTORT.id,
    FABRICATE.id,
    FUSE.id,
    INGEST.id,
    JUMP_START.id,
    MELEE.id,
    MYRIAD.id,
    OUTLAST.id,
    RENOWN.id,
    RIOT.id,
    SURGE.id,
    TRIBUTE.id,
    UNDAUNTED.id,
];

/// Registers the twenty-three ext_c keyword macros (CR 702.101 to 702.136; REQ-DSL-014) on `r`;
/// it composes with the other families in any order (no family shares an id with it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_ext_c(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        AFTERLIFE, AFTERMATH, ASCEND, AWAKEN, CREW, DETHRONE, EMBALM, EMERGE, ETERNALIZE, EXPLOIT,
        EXTORT, FABRICATE, FUSE, INGEST, JUMP_START, MELEE, MYRIAD, OUTLAST, RENOWN, RIOT, SURGE,
        TRIBUTE, UNDAUNTED,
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
/// The cost parameter (one CostAST object, or a non-empty array of them).
const COST: &str = "cost";
/// The quality parameter of "emerge from [quality]" (CR 702.119b).
const QUALITY: &str = "quality";
/// The RULE member naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE member naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The RULE member naming the zones a card may be cast from.
const FROM: &str = "from";
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";
/// The memory key prefix of "the [keyword] cost was paid" counts (as the cost family, #72).
const COST_PAID_PREFIX: &str = "costPaid.";
/// The resolution-memory flag extort sets when its payment is declined (CR 702.101a).
const EXTORT_DECLINED_KEY: &str = "extort.declined";
/// The resolution-memory key holding the total life lost by extort's LOSE_LIFE.
const EXTORT_LOST_KEY: &str = "resolution.lifeLostThisWay";
/// The variable the melee trigger binds the number of opponents attacked to (CR 702.121a). The
/// trigger's X is its value.
const MELEE_VAR: &str = "$meleeOpponents";
/// The memory key of the sacrificed permanent's mana value (emerge, CR 702.119a).
const EMERGE_MV_KEY: &str = "emerge.sacrificedManaValue";
/// The memory key of the total power of the creatures tapped to crew (CR 702.122a).
const CREW_POWER_KEY: &str = "crew.tappedPower";
/// The memory key of the tokens myriad created (CR 702.116a).
const MYRIAD_TOKENS_KEY: &str = "myriad.tokens";
/// The memory key under which tribute records that the opponent paid it (CR 702.104b).
const TRIBUTE_PAID_KEY: &str = "tribute.paid";
/// The memory key prefix of "this riot instance's counter was chosen" (CR 702.136a).
const RIOT_PREFIX: &str = "riot.counter.";
/// The variable ingest binds the damaged player to.
const INGEST_VAR: &str = "$ingestPlayer";
/// The variable myriad binds each opponent to.
const MYRIAD_VAR: &str = "$myriadOpponent";
/// The variable myriad's delayed trigger captures the tokens in.
const MYRIAD_TOKENS_VAR: &str = "$myriadTokens";
/// The renowned designation (CR 702.112b).
const RENOWNED: &str = "Renowned";
/// The city's blessing designation (CR 702.131c; `designations::CITYS_BLESSING`).
const CITYS_BLESSING: &str = "citysBlessing";
/// The number of permanents ascend needs (CR 702.131a, 702.131b).
const ASCEND_THRESHOLD: i64 = 10;
/// The optional parameter of crew: how often it can be activated each turn.
const PER_TURN: &str = "perTurn";

/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

// ---------------------------------------------------------------------------------------------
// Parameter lists
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The required `n` parameter.
const N_SPEC: ParamSpec = ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
};

/// The required `cost` parameter.
const COST_SPEC: ParamSpec = ParamSpec {
    name: COST,
    kind: ParamKind::Cost,
    required: true,
};

/// Only `n`.
const N_ONLY: &[ParamSpec] = &[N_SPEC];

/// Only `cost`.
const COST_ONLY: &[ParamSpec] = &[COST_SPEC];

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

/// `{"MEMORY": key}`.
fn memory(key: &str) -> ValueExpressionAST {
    ValueExpressionAST::Memory(key.to_owned())
}

/// `{"pred":"COMPARE","cmp": cmp,"lhs": lhs,"rhs": rhs}`.
fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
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

/// A JSON array of strings.
fn strings(items: &[&str]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|s| Value::String((*s).to_owned()))
            .collect(),
    )
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// Parameter `n` (required): an integer from 1 to 2^53 - 1 (as `count_n` of the trigger family).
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

/// Parameter `cost` (required): one `CostAST` object, or a non-empty array of them (the form
/// the earlier cost families take). Decoded by the DSL's depth-bounded decoder (R12).
fn cost_param(a: &KeywordArgs<'_>) -> Result<Vec<CostAST>, KeywordError> {
    match a.raw(COST) {
        None => Err(a.missing(COST)),
        Some(Value::Array(_)) => a.cost_list(COST)?.ok_or_else(|| a.missing(COST)),
        Some(_) => Ok(vec![a.cost(COST)?.ok_or_else(|| a.missing(COST))?]),
    }
}

/// The base of the `n`-th generated ability, functioning only in `zones` (CR 113.6).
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

/// "Its [keyword] cost was paid": `COMPARE GE {"MEMORY":"costPaid.<key>"} 1` (the #72 key).
fn paid(id: &str) -> PredicateAST {
    compare(
        Cmp::Ge,
        memory(&format!("{COST_PAID_PREFIX}{}", id.to_ascii_lowercase())),
        literal(1),
    )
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

/// A STATIC ability on `base` with `rule` as its single effect.
fn static_rule(base: AbilityBase, rule: RuleModification) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base,
        effects: vec![StaticEffect::Rule(rule)],
    })
}

/// An EVENT trigger on `kind` with subject `{"ref":"SELF"}`, `filters` and `bind`.
fn self_event(
    kind: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    bind: Option<BTreeMap<String, String>>,
) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(self_ref())),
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

/// The ACTIVATED ability on `base` with `cost`, `timing` and `effect` (no limits, targets or
/// modes).
fn activated(
    base: AbilityBase,
    cost: Vec<CostAST>,
    timing: Option<ActivationTiming>,
    effect: Vec<Instruction>,
) -> ActivatedAbilityAST {
    ActivatedAbilityAST {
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
    }
}

/// An expansion of `abilities` with no facts.
fn expansion(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

/// `PUT_COUNTERS{objects, kind:"+1/+1", count}`.
fn plus_counters(objects: ObjectSelectorAST, count: ValueExpressionAST) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects,
        kind: PLUS_ONE.to_owned(),
        count,
    }
}

/// `{field: value}` event filters.
fn fields(pairs: Vec<(&str, FilterValue)>) -> BTreeMap<String, FilterValue> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

/// "Deals combat damage to a player": `{"combat": true, "recipient": IS_PLAYER}`.
fn combat_damage_to_player() -> BTreeMap<String, FilterValue> {
    fields(vec![
        ("combat", FilterValue::Bool(true)),
        ("recipient", FilterValue::Predicate(PredicateAST::IsPlayer)),
    ])
}

/// A REPLACEMENT ability on `base` matching `event` of `{"ref":"SELF"}` with `filters`, setting
/// the event fields `set` instead (CR 614.1a), `optional` when the player may choose.
fn self_replacement(
    base: AbilityBase,
    event: EventKind,
    filters: Option<BTreeMap<String, FilterValue>>,
    set: BTreeMap<String, FilterValue>,
    optional: Option<bool>,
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
        optional,
        overrides_614_5: None,
        shield: None,
    })
}

/// "Exile it instead of putting it anywhere else any time it would leave the stack": a
/// REPLACEMENT on `base` matching `ZONE_CHANGE` of SELF from `STACK` (plus `extra` filters),
/// `to` set to `EXILE`.
fn leave_stack_exile(base: AbilityBase, extra: Vec<(&str, FilterValue)>) -> AbilityAST {
    let mut filters = fields(vec![("from", FilterValue::Zone(Zone::Stack))]);
    filters.extend(fields(extra));
    self_replacement(
        base,
        EventKind::ZoneChange,
        Some(filters),
        fields(vec![("to", FilterValue::Zone(Zone::Exile))]),
        None,
    )
}

/// The "enters with `count` +1/+1 counters" event fields (the #72 shape) plus `extra`.
fn enters_with_set(count: i64, extra: Vec<(&str, FilterValue)>) -> BTreeMap<String, FilterValue> {
    let mut set = fields(vec![
        ("counterKind", FilterValue::Name(PLUS_ONE.to_owned())),
        ("counterCount", FilterValue::Int(count)),
    ]);
    set.extend(fields(extra));
    set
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

/// `{"op":"ADD_TYPES","cardTypes": card_types,"subtypes"?: subtypes}` (the #75 layer 4 op).
fn add_types(card_types: &[&str], subtypes: &[&str]) -> Modification {
    let mut m = Modification::new("ADD_TYPES");
    m.params.insert("cardTypes".to_owned(), strings(card_types));
    if !subtypes.is_empty() {
        m.params.insert("subtypes".to_owned(), strings(subtypes));
    }
    m
}

/// `{"op":"ADD_KEYWORD","keyword":"HASTE"}` (the #75 layer 6 op).
fn add_haste() -> Modification {
    let mut m = Modification::new("ADD_KEYWORD");
    m.params
        .insert("keyword".to_owned(), Value::String("HASTE".to_owned()));
    m
}

/// `CREATE_CONTINUOUS_EFFECT{effects, duration}` (`lockAffectedSet` absent: locked).
fn continuous(effects: Vec<StaticEffect>, duration: DurationAST) -> Instruction {
    Instruction::CreateContinuousEffect {
        effects,
        duration,
        lock_affected_set: None,
    }
}

/// `REMEMBER{key, into: MEMORY, value}`.
fn remember_value(key: &str, value: ValueExpressionAST) -> Instruction {
    Instruction::Remember {
        key: key.to_owned(),
        into: MemoryStore::Memory,
        source: RememberSource::Value(value),
    }
}

/// `MOVE{objects, toZone}` with no other member.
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

/// An inline 1/1 token definition (the keys the token resolver reads, CR 111.3).
fn inline_token(
    card_types: &[&str],
    subtypes: &[&str],
    colors: &[&str],
    abilities: &[&str],
) -> TokenSource {
    let mut m = BTreeMap::from([
        ("cardTypes".to_owned(), strings(card_types)),
        ("subtypes".to_owned(), strings(subtypes)),
        ("colors".to_owned(), strings(colors)),
        ("power".to_owned(), Value::from(1)),
        ("toughness".to_owned(), Value::from(1)),
    ]);
    if !abilities.is_empty() {
        m.insert("abilities".to_owned(), strings(abilities));
    }
    TokenSource::Inline(m)
}

/// `CREATE_TOKEN{inline, count}` under the default controller.
const fn create_tokens(token: TokenSource, count: ValueExpressionAST) -> Instruction {
    Instruction::CreateToken {
        token,
        count,
        modifiers: None,
        controller: None,
    }
}

// ---------------------------------------------------------------------------------------------
// Triggered abilities
// ---------------------------------------------------------------------------------------------

// CR 702.101
// CR 702.101a
// CR 702.101b
/// EXTORT (CR 702.101): TRIGGERED k0 on `CAST` with subject `CONTROLLED_BY {"ref":"CONTROLLER"}`
/// ("whenever you cast a spell"). Effect ("you may pay {W/B}. If you do, ..."), with `D` =
/// `{"MEMORY":"extort.declined"}`: `REMEMBER{"extort.declined", 0}`, `UNLESS{payer: CONTROLLER,
/// cost: [PAY_MANA {W/B}], body: [REMEMBER{"extort.declined", 1}]}`, `IF{COMPARE EQ D 0, then:
/// [LOSE_LIFE{EACH_OPPONENT, 1}, GAIN_LIFE{CONTROLLER, {"MEMORY":"resolution.lifeLostThisWay"}}]}`. Each
/// instance triggers separately (CR 702.101b).
const EXTORT: KeywordMacro = KeywordMacro {
    id: "EXTORT",
    name: "Extort",
    cr_ref: "702.101",
    cr_rules: &["702.101a", "702.101b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_extort,
};

/// CR 702.101a.
fn expand_extort(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 702.101a: "you may pay {W/B}" is an optional payment on resolution, not a cost of the
    // keyword. The payment is UNLESS inverted: declining sets the resolution flag.
    let hybrid = ManaCostDSL::parse("{W/B}").map_err(|e| a.bad(COST, e.to_string()))?;
    let effect = vec![
        remember_value(EXTORT_DECLINED_KEY, literal(0)),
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
            cost: vec![CostAST::PayMana { mana: hybrid }],
            body: vec![remember_value(EXTORT_DECLINED_KEY, literal(1))],
        },
        Instruction::If {
            cond: compare(Cmp::Eq, memory(EXTORT_DECLINED_KEY), literal(0)),
            then: vec![
                Instruction::LoseLife {
                    player: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
                    amount: literal(1),
                },
                Instruction::GainLife {
                    player: controller(),
                    amount: memory(EXTORT_LOST_KEY),
                },
            ],
            otherwise: None,
        },
    ];
    let cast = Trigger::Event(EventMatcher {
        kind: EventKind::Cast,
        subject: Some(EventSubject::Object(ObjectSelectorAST::Filter(
            SelectorFilter {
                zones: None,
                count: None,
                ordering: None,
                predicate: Some(Box::new(yours())),
            },
        ))),
        filters: None,
        bind: None,
        batch: None,
        batch_by: None,
        or_kinds: None,
    });
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a, 0, cast, effect,
    ))]))
}

// CR 702.105
// CR 702.105a
// CR 702.105b
/// DETHRONE (CR 702.105): TRIGGERED k0 on `ATTACKS` (subject S) with filters `{"defender":
/// IS_PLAYER, "defenderHasMostLife": true}` ("attacks the player with the most life or tied for
/// most life"). Effect: `PUT_COUNTERS{S, "+1/+1", 1}`. Each instance triggers separately
/// (CR 702.105b).
const DETHRONE: KeywordMacro = KeywordMacro {
    id: "DETHRONE",
    name: "Dethrone",
    cr_ref: "702.105",
    cr_rules: &["702.105a", "702.105b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_dethrone,
};

/// CR 702.105a.
fn expand_dethrone(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let filters = fields(vec![
        ("defender", FilterValue::Predicate(PredicateAST::IsPlayer)),
        ("defenderHasMostLife", FilterValue::Bool(true)),
    ]);
    let trigger = self_event(EventKind::Attacks, Some(filters), None);
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        trigger,
        vec![plus_counters(self_ref(), literal(1))],
    ))]))
}

// CR 702.110
// CR 702.110a
/// EXPLOIT (CR 702.110): TRIGGERED k0 on `ENTERS` (subject S). Effect: `MAY{player:
/// CONTROLLER, body: [SACRIFICE{player: CONTROLLER, selector: {"zones":["BATTLEFIELD"],"op":
/// "AND","conditions":[IS_CREATURE, CONTROLLED_BY CONTROLLER]}, count: 1}]}` (any creature you
/// control, this one included). Independent (CR 113.2c).
const EXPLOIT: KeywordMacro = KeywordMacro {
    id: "EXPLOIT",
    name: "Exploit",
    cr_ref: "702.110",
    cr_rules: &["702.110a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_exploit,
};

/// CR 702.110a.
fn expand_exploit(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let sacrifice = Instruction::Sacrifice {
        player: controller(),
        selector: on_battlefield(PredicateAST::And(vec![PredicateAST::IsCreature, yours()])),
        count: literal(1),
        choice: None,
    };
    let effect = vec![Instruction::May {
        bind: None,
        player: controller(),
        body: vec![sacrifice],
    }];
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(EventKind::Enters, None, None),
        effect,
    ))]))
}

// CR 702.112
// CR 702.112a
// CR 702.112b
// CR 702.112c
/// RENOWN N (CR 702.112), parameter `n` (required count, at least 1): TRIGGERED k0 on
/// `DAMAGE_DEALT` (subject S, filters `{"combat": true, "recipient": IS_PLAYER}`); intervening
/// if (CR 603.4) "it isn't renowned": `COMPARE EQ {"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
/// "conditions":[SAME_AS SELF, HAS_DESIGNATION Renowned]}} 0`. Effect: `PUT_COUNTERS{S,
/// "+1/+1", N}`, `SET_DESIGNATION{"Renowned", true, to: S}` (CR 702.112b). Each instance
/// triggers separately; later ones do nothing (CR 702.112c).
const RENOWN: KeywordMacro = KeywordMacro {
    id: "RENOWN",
    name: "Renown",
    cr_ref: "702.112",
    cr_rules: &["702.112a", "702.112b", "702.112c"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_renown,
};

/// CR 702.112a, 702.112b, 603.4.
fn expand_renown(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let renowned = on_battlefield(PredicateAST::And(vec![
        PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        },
        PredicateAST::HasDesignation {
            kind: RENOWNED.to_owned(),
        },
    ]));
    let mut t = triggered(
        a,
        0,
        self_event(
            EventKind::DamageDealt,
            Some(combat_damage_to_player()),
            None,
        ),
        vec![
            plus_counters(self_ref(), literal(n)),
            Instruction::SetDesignation {
                kind: RENOWNED.to_owned(),
                value: DesignationValue::Flag(true),
                to: Some(EventSubject::Object(self_ref())),
            },
        ],
    );
    t.intervening_if = Some(compare(
        Cmp::Eq,
        ValueExpressionAST::Count(Box::new(renowned)),
        literal(0),
    ));
    Ok(expansion(vec![AbilityAST::Triggered(t)]))
}

// CR 702.115
// CR 702.115a
// CR 702.115b
/// INGEST (CR 702.115): TRIGGERED k0 on `DAMAGE_DEALT` (subject S, filters `{"combat": true,
/// "recipient": IS_PLAYER}`, bind `{"recipient":"$ingestPlayer"}`). Effect: `MOVE{objects:
/// {"zones":["LIBRARY"],"count":{"LITERAL":1},"ordering":{"by":"ZONE_POSITION","direction":
/// "ASC"},"pred":"OWNED_BY","player":{"ref":"BOUND","var":"$ingestPlayer"}}, toZone: EXILE}`
/// (that player exiles the top card of their library). Each instance triggers separately
/// (CR 702.115b).
const INGEST: KeywordMacro = KeywordMacro {
    id: "INGEST",
    name: "Ingest",
    cr_ref: "702.115",
    cr_rules: &["702.115a", "702.115b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_ingest,
};

/// CR 702.115a.
fn expand_ingest(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let bind = BTreeMap::from([("recipient".to_owned(), INGEST_VAR.to_owned())]);
    let top = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Library]),
        count: Some(Box::new(literal(1))),
        ordering: Some(Ordering {
            by: OrderKey::ZonePosition,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(PredicateAST::OwnedBy {
            player: PlayerSelectorAST::Ref(bound(INGEST_VAR)),
        })),
    });
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(
            EventKind::DamageDealt,
            Some(combat_damage_to_player()),
            Some(bind),
        ),
        vec![move_to(top, Zone::Exile)],
    ))]))
}

// CR 702.116
// CR 702.116a
// CR 702.116b
/// MYRIAD (CR 702.116): TRIGGERED k0 on `ATTACKS` (subject S). Effect: `FOR_EACH{iterator:
/// {"ref":"EACH_OPPONENT"}, bind: "$myriadOpponent", body: [MAY{CONTROLLER, [CREATE_COPY_TOKEN{
/// of: S, except: {"tapped": true, "attacking": "$myriadOpponent", "exceptDefendingPlayer":
/// true, "rememberAs": "myriad.tokens", "rememberAppend": true}}]}]}`, then `IF{COMPARE GE COUNT({"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":
/// "REMEMBERED","key":"myriad.tokens"}) 1, then: [CREATE_DELAYED_TRIGGER{PHASE_STEP
/// END_OF_COMBAT of any player, effect: [MOVE{{"ref":"BOUND","var":"$myriadTokens"}, EXILE}],
/// captures: {"$myriadTokens": {"ref":"REMEMBERED","key":"myriad.tokens"}}, oneShot: true}]}`,
/// then a REMEMBER of nothing under the key, so that a later resolution starts afresh.
/// Each instance triggers separately (CR 702.116b).
const MYRIAD: KeywordMacro = KeywordMacro {
    id: "MYRIAD",
    name: "Myriad",
    cr_ref: "702.116",
    cr_rules: &["702.116a", "702.116b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_myriad,
};

/// CR 702.116a, 603.7.
fn expand_myriad(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let token = Instruction::CreateCopyToken {
        count: None,
        of: self_ref(),
        except: Some(BTreeMap::from([
            ("tapped".to_owned(), Value::Bool(true)),
            ("attacking".to_owned(), Value::String(MYRIAD_VAR.to_owned())),
            ("exceptDefendingPlayer".to_owned(), Value::Bool(true)),
            (
                "rememberAs".to_owned(),
                Value::String(MYRIAD_TOKENS_KEY.to_owned()),
            ),
            ("rememberAppend".to_owned(), Value::Bool(true)),
        ])),
    };
    let per_opponent = Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::EachOpponent)),
        bind: Some(MYRIAD_VAR.to_owned()),
        body: vec![Instruction::May {
            bind: None,
            player: controller(),
            body: vec![token],
        }],
    };
    let created = filter_in(
        vec![Zone::Battlefield],
        PredicateAST::SameAs {
            reference: remembered(MYRIAD_TOKENS_KEY),
        },
    );
    // CR 702.116a: "If one or more tokens are created this way, exile the tokens at end of
    // combat." A one-shot delayed trigger (CR 603.7) capturing the tokens now.
    let exile_later = Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::PhaseStep {
            step: StepId::EndOfCombat,
            whose: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
        },
        effect: vec![move_to(
            ObjectSelectorAST::Ref(bound(MYRIAD_TOKENS_VAR)),
            Zone::Exile,
        )],
        captures: Some(BTreeMap::from([(
            MYRIAD_TOKENS_VAR.to_owned(),
            ObjectSelectorAST::Ref(remembered(MYRIAD_TOKENS_KEY)),
        )])),
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    let if_any = Instruction::If {
        cond: compare(
            Cmp::Ge,
            ValueExpressionAST::Count(Box::new(created)),
            literal(1),
        ),
        then: vec![exile_later],
        otherwise: None,
    };
    let this = || PredicateAST::SameAs {
        reference: ReferenceAST::SelfRef,
    };
    let forget = Instruction::Remember {
        key: MYRIAD_TOKENS_KEY.to_owned(),
        into: MemoryStore::Memory,
        source: RememberSource::Objects(filter_in(
            vec![Zone::Battlefield],
            PredicateAST::And(vec![this(), PredicateAST::Not(Box::new(this()))]),
        )),
    };
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(EventKind::Attacks, None, None),
        vec![per_opponent, if_any, forget],
    ))]))
}

// CR 702.121
// CR 702.121a
// CR 702.121b
/// MELEE (CR 702.121): TRIGGERED k0 on `ATTACKS` (subject S), binding the event's
/// `opponentsAttacked` to `$meleeOpponents`, which is this trigger's X. Effect:
/// `CREATE_CONTINUOUS_EFFECT{[CHAR 7c MODIFY_PT power = toughness = X + 0 on S],
/// UNTIL_END_OF_TURN}` (+1/+1 for each opponent you attacked with a creature this combat).
/// Each instance triggers separately (CR 702.121b).
const MELEE: KeywordMacro = KeywordMacro {
    id: "MELEE",
    name: "Melee",
    cr_ref: "702.121",
    cr_rules: &["702.121a", "702.121b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_melee,
};

/// CR 702.121a.
fn expand_melee(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut pump = Modification::new("MODIFY_PT");
    // X + 0: a power or toughness is encoded as a number or an object, never as the bare "X".
    let bonus = ValueExpressionAST::Math {
        op: MathOp::Add,
        lhs: Box::new(ValueExpressionAST::X),
        rhs: Box::new(ValueExpressionAST::Literal(0)),
    };
    pump.power = Some(PtValue::Expr(bonus.clone()));
    pump.toughness = Some(PtValue::Expr(bonus));
    let effect = continuous(
        vec![char_effect(Layer::L7c, self_ref(), pump)],
        DurationAST::UntilEndOfTurn,
    );
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(
            EventKind::Attacks,
            None,
            Some(BTreeMap::from([(
                "opponentsAttacked".to_owned(),
                MELEE_VAR.to_owned(),
            )])),
        ),
        vec![effect],
    ))]))
}

// CR 702.123
// CR 702.123a
// CR 702.123b
/// FABRICATE N (CR 702.123), parameter `n` (required count, at least 1): TRIGGERED k0 on
/// `ENTERS` (subject S). Effect: `CHOOSE_MODE{chooser: CONTROLLER, min 1, max 1, modes:
/// [{"id":"counters", effect: [PUT_COUNTERS{S, "+1/+1", N}]}, {"id":"servos", effect:
/// [CREATE_TOKEN{inline {"cardTypes":["Artifact","Creature"],"subtypes":["Servo"],"colors":[],
/// "power":1,"toughness":1}, count: N}]}]}`, or only the tokens if S has left the battlefield. Each
/// instance triggers separately (CR 702.123b).
const FABRICATE: KeywordMacro = KeywordMacro {
    id: "FABRICATE",
    name: "Fabricate",
    cr_ref: "702.123",
    cr_rules: &["702.123a", "702.123b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_fabricate,
};

/// CR 702.123a: "you may put N +1/+1 counters on it. If you don't, create N 1/1 colorless Servo
/// artifact creature tokens." Nobody can put counters on a creature that is gone, so then the
/// tokens are created without a question.
fn expand_fabricate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let servo = inline_token(&["Artifact", "Creature"], &["Servo"], &[], &[]);
    let servos = vec![create_tokens(servo, literal(n))];
    let choose = Instruction::ChooseMode {
        random: None,
        hidden: None,
        chooser: controller(),
        min: 1,
        max: 1,
        modes: vec![
            InstructionMode {
                id: "counters".to_owned(),
                condition: None,
                targets: None,
                effect: vec![plus_counters(self_ref(), literal(n))],
            },
            InstructionMode {
                id: "servos".to_owned(),
                condition: None,
                targets: None,
                effect: servos.clone(),
            },
        ],
    };
    let present = on_battlefield(PredicateAST::SameAs {
        reference: ReferenceAST::SelfRef,
    });
    let choose = Instruction::If {
        cond: compare(
            Cmp::Gt,
            ValueExpressionAST::Count(Box::new(present)),
            literal(0),
        ),
        then: vec![choose],
        otherwise: Some(servos),
    };
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(EventKind::Enters, None, None),
        vec![choose],
    ))]))
}

// CR 702.135
// CR 702.135a
// CR 702.135b
/// AFTERLIFE N (CR 702.135), parameter `n` (required count, at least 1): TRIGGERED k0 on `DIES`
/// (subject S; a leaves-the-battlefield trigger, it looks back in time, CR 603.10a). Effect:
/// `CREATE_TOKEN{inline {"cardTypes":["Creature"],"subtypes":["Spirit"],"colors":["white",
/// "black"],"power":1,"toughness":1,"abilities":["FLYING"]}, count: N}`. Each instance triggers
/// separately (CR 702.135b).
const AFTERLIFE: KeywordMacro = KeywordMacro {
    id: "AFTERLIFE",
    name: "Afterlife",
    cr_ref: "702.135",
    cr_rules: &["702.135a", "702.135b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_afterlife,
};

/// CR 702.135a.
fn expand_afterlife(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let spirit = inline_token(&["Creature"], &["Spirit"], &["white", "black"], &["FLYING"]);
    Ok(expansion(vec![AbilityAST::Triggered(triggered(
        a,
        0,
        self_event(EventKind::Dies, None, None),
        vec![create_tokens(spirit, literal(n))],
    ))]))
}

// ---------------------------------------------------------------------------------------------
// Activated abilities
// ---------------------------------------------------------------------------------------------

// CR 702.107
// CR 702.107a
/// OUTLAST [cost] (CR 702.107), parameter `cost` (required): ACTIVATED k0 with cost `[cost...,
/// TAP_SOURCE]`, timing `SORCERY` ("Activate only as a sorcery"). Effect: `PUT_COUNTERS{S,
/// "+1/+1", 1}`. Independent (CR 113.2c).
const OUTLAST: KeywordMacro = KeywordMacro {
    id: "OUTLAST",
    name: "Outlast",
    cr_ref: "702.107",
    cr_rules: &["702.107a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_outlast,
};

/// CR 702.107a: "[Cost], {T}: Put a +1/+1 counter on this creature. Activate only as a sorcery."
fn expand_outlast(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    cost.push(CostAST::TapSource);
    Ok(expansion(vec![AbilityAST::Activated(activated(
        a.base(0),
        cost,
        Some(ActivationTiming::Sorcery),
        vec![plus_counters(self_ref(), literal(1))],
    ))]))
}

// CR 702.122
// CR 702.122a
/// CREW N (CR 702.122), parameter `n` (required count, at least 1): ACTIVATED k0, timing absent
/// (instant speed), cost `[TAP_OBJECTS{selector: {"zones":["BATTLEFIELD"],"op":"AND",
/// "conditions":[IS_CREATURE, UNTAPPED, CONTROLLED_BY CONTROLLER, NOT SAME_AS SELF]}, count:
/// "X"}]` (any number of other untapped creatures you control; not the {T} symbol), with
/// `activateOnlyIf` `COMPARE GE {"MEMORY":"crew.tappedPower"} {"LITERAL":N}` (their total power
/// is N or greater). Effect: `CREATE_CONTINUOUS_EFFECT{[CHAR 4 ADD_TYPES {"cardTypes":
/// ["Artifact","Creature"]} on S], UNTIL_END_OF_TURN}`. Independent (CR 113.2c).
const CREW: KeywordMacro = KeywordMacro {
    id: "CREW",
    name: "Crew",
    cr_ref: "702.122",
    cr_rules: &["702.122a"],
    params: &[
        N_SPEC,
        ParamSpec {
            name: PER_TURN,
            kind: ParamKind::Count,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_crew,
};

/// CR 702.122a.
fn expand_crew(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let others = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Untapped,
        yours(),
        PredicateAST::Not(Box::new(PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        })),
    ]));
    let cost = vec![CostAST::TapObjects {
        selector: others,
        count: ValueExpressionAST::X,
    }];
    let becomes = continuous(
        vec![char_effect(
            Layer::L4,
            self_ref(),
            add_types(&["Artifact", "Creature"], &[]),
        )],
        DurationAST::UntilEndOfTurn,
    );
    let mut crew = activated(a.base(0), cost, None, vec![becomes]);
    crew.activate_only_if = Some(compare(Cmp::Ge, memory(CREW_POWER_KEY), literal(n)));
    // CR 602.5b. "Activate only once each turn."
    if let Some(times) = a.count(PER_TURN)? {
        let times = u32::try_from(times).ok().filter(|t| *t > 0);
        crew.limits = Some(vec![ActivationLimit {
            group: None,
            per_turn: Some(times.ok_or_else(|| a.bad(PER_TURN, "must be at least 1"))?),
            per_game: None,
        }]);
    }
    Ok(expansion(vec![AbilityAST::Activated(crew)]))
}

/// The embalm and eternalize ability (CR 702.128a, 702.129a): ACTIVATED k0 functioning in the
/// GRAVEYARD, cost `[cost..., EXILE_FROM_ZONE{GRAVEYARD, S, count 1}]`, timing `SORCERY`, effect
/// `CREATE_COPY_TOKEN{of: {"ref":"SOURCE_LKI"}, except}` (the card as it last existed).
fn graveyard_token_copy(
    a: &KeywordArgs<'_>,
    except: BTreeMap<String, Value>,
) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    cost.push(CostAST::ExileFromZone {
        zone: Zone::Graveyard,
        selector: self_ref(),
        count: Some(literal(1)),
        min_total_mv: None,
    });
    let token = Instruction::CreateCopyToken {
        count: None,
        of: ObjectSelectorAST::Ref(ReferenceAST::SourceLki),
        except: Some(except),
    };
    Ok(expansion(vec![AbilityAST::Activated(activated(
        base_in(a, 0, &[Zone::Graveyard]),
        cost,
        Some(ActivationTiming::Sorcery),
        vec![token],
    ))]))
}

// CR 702.128
// CR 702.128a
/// EMBALM [cost] (CR 702.128), parameter `cost` (required): ACTIVATED k0, `functionsIn`
/// `["GRAVEYARD"]`, cost `[cost..., EXILE_FROM_ZONE{"zone":"GRAVEYARD","selector":S,"count":
/// {"LITERAL":1}}]`, timing `SORCERY`. Effect: `CREATE_COPY_TOKEN{of: SOURCE_LKI, except:
/// {"colors":["white"],"noManaCost":true,"addSubtypes":["Zombie"]}}`. Independent (CR 113.2c).
const EMBALM: KeywordMacro = KeywordMacro {
    id: "EMBALM",
    name: "Embalm",
    cr_ref: "702.128",
    cr_rules: &["702.128a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_embalm,
};

/// CR 702.128a: "except it's white, it has no mana cost, and it's a Zombie in addition to its
/// other types".
fn expand_embalm(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    graveyard_token_copy(
        a,
        BTreeMap::from([
            ("colors".to_owned(), strings(&["white"])),
            ("noManaCost".to_owned(), Value::Bool(true)),
            ("addSubtypes".to_owned(), strings(&["Zombie"])),
        ]),
    )
}

// CR 702.129
// CR 702.129a
/// ETERNALIZE [cost] (CR 702.129), parameter `cost` (required): as EMBALM with `except`
/// `{"colors":["black"],"power":4,"toughness":4,"noManaCost":true,"addSubtypes":["Zombie"]}`.
/// Independent (CR 113.2c).
const ETERNALIZE: KeywordMacro = KeywordMacro {
    id: "ETERNALIZE",
    name: "Eternalize",
    cr_ref: "702.129",
    cr_rules: &["702.129a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_eternalize,
};

/// CR 702.129a: "except it's black, it's 4/4, it has no mana cost, and it's a Zombie in
/// addition to its other types".
fn expand_eternalize(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    graveyard_token_copy(
        a,
        BTreeMap::from([
            ("colors".to_owned(), strings(&["black"])),
            ("power".to_owned(), Value::from(4)),
            ("toughness".to_owned(), Value::from(4)),
            ("noManaCost".to_owned(), Value::Bool(true)),
            ("addSubtypes".to_owned(), strings(&["Zombie"])),
        ]),
    )
}

// ---------------------------------------------------------------------------------------------
// Static abilities: costs and casting
// ---------------------------------------------------------------------------------------------

// CR 702.113
// CR 702.113a
// CR 702.113b
/// AWAKEN N—[cost] (CR 702.113), parameters `n` and `cost` (both required): k0 STATIC,
/// `functionsIn` `["STACK"]`, [RULE `ALT_COST_GRANT` `{cost, keyword, objects: S}`]; k1 SPELL
/// with condition "awaken cost paid" (CR 702.113b: the target is chosen only then), target slot
/// 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_LAND, CONTROLLED_BY
/// CONTROLLER]}`, effect `PUT_COUNTERS{TARGET 0, "+1/+1", N}`, `CREATE_CONTINUOUS_EFFECT{[CHAR 4
/// ADD_TYPES {"cardTypes":["Creature"],"subtypes":["Elemental"]}, CHAR 6 ADD_KEYWORD HASTE, CHAR
/// 7b SET_BASE_PT 0/0] on TARGET 0, PERMANENT}` (still a land). Independent (CR 113.2c).
const AWAKEN: KeywordMacro = KeywordMacro {
    id: "AWAKEN",
    name: "Awaken",
    cr_ref: "702.113",
    cr_rules: &["702.113a", "702.113b"],
    params: &[N_SPEC, COST_SPEC],
    multiplicity: Multiplicity::Independent,
    expand: expand_awaken,
};

/// CR 702.113a, 702.113b, 601.2b, 601.2f-h.
fn expand_awaken(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let cost = cost_param(a)?;
    let alt = static_rule(
        base_in(a, 0, &[Zone::Stack]),
        keyword_rule(a, RuleKind::AltCostGrant, Some(cost), vec![])?,
    );
    let mut zero = Modification::new("SET_BASE_PT");
    zero.power = Some(PtValue::Int(0));
    zero.toughness = Some(PtValue::Int(0));
    let becomes = continuous(
        vec![
            char_effect(
                Layer::L4,
                target0(),
                add_types(&["Creature"], &["Elemental"]),
            ),
            char_effect(Layer::L6, target0(), add_haste()),
            char_effect(Layer::L7b, target0(), zero),
        ],
        DurationAST::Permanent,
    );
    let spell = AbilityAST::Spell(SpellAbilityAST {
        base: with_condition(a.base(1), paid(a.keyword())),
        targets: Some(vec![TargetSlotAST {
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
            selector: on_battlefield(PredicateAST::And(vec![PredicateAST::IsLand, yours()])),
            min: 1,
            max: 1,
        }]),
        modes: None,
        effect: vec![plus_counters(target0(), literal(n)), becomes],
    });
    Ok(expansion(vec![alt, spell]))
}

// CR 702.117
// CR 702.117a
/// SURGE [cost] (CR 702.117), parameter `cost` (required): STATIC k0, `functionsIn` `["STACK"]`,
/// condition `{"op":"OR","conditions":[COMPARE GE {"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":
/// {"ref":"CONTROLLER"}}}} 1, COMPARE GE {"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":
/// {"players":"TEAMMATES"}}}} 1]}` (you or a teammate cast another spell this turn), [RULE
/// `ALT_COST_GRANT` `{cost, keyword, objects: S}`]. Independent (CR 113.2c).
const SURGE: KeywordMacro = KeywordMacro {
    id: "SURGE",
    name: "Surge",
    cr_ref: "702.117",
    cr_rules: &["702.117a"],
    params: COST_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_surge,
};

/// CR 702.117a, 601.2b, 601.2f-h.
fn expand_surge(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = cost_param(a)?;
    let cast_by = |player: PlayerSelectorAST| {
        compare(
            Cmp::Ge,
            ValueExpressionAST::History(Box::new(HistoryQuery::SpellsCastThisTurn {
                player: Some(player),
                condition: None,
            })),
            literal(1),
        )
    };
    // CR 601.2b: the alternative cost is chosen while this spell is on the stack but not yet
    // cast (CR 601.2i), so any spell cast this turn is another spell.
    let condition = PredicateAST::Or(vec![
        cast_by(controller()),
        cast_by(PlayerSelectorAST::Players(PlayerGroup::Teammates)),
    ]);
    Ok(expansion(vec![static_rule(
        with_condition(base_in(a, 0, &[Zone::Stack]), condition),
        keyword_rule(a, RuleKind::AltCostGrant, Some(cost), vec![])?,
    )]))
}

/// The predicate of an emerge quality: a reference `r` is `SAME_AS r`; a filter selector gives
/// its predicate (no count, no ordering, no zone but the battlefield).
fn quality_predicate(
    a: &KeywordArgs<'_>,
    sel: ObjectSelectorAST,
) -> Result<PredicateAST, KeywordError> {
    match sel {
        ObjectSelectorAST::Ref(r) => Ok(PredicateAST::SameAs { reference: r }),
        ObjectSelectorAST::Filter(f) => {
            if f.count.is_some() || f.ordering.is_some() {
                return Err(a.bad(QUALITY, "must not have a count or an ordering"));
            }
            if f.zones
                .as_ref()
                .is_some_and(|z| z.as_slice() != [Zone::Battlefield])
            {
                return Err(a.bad(QUALITY, "may name only the BATTLEFIELD zone"));
            }
            f.predicate
                .map(|p| *p)
                .ok_or_else(|| a.bad(QUALITY, "must have a predicate"))
        }
    }
}

// CR 702.119
// CR 702.119a
// CR 702.119b
// CR 702.119c
/// EMERGE [cost] (CR 702.119), parameters `cost` (required) and `quality` (optional, "emerge
/// from [quality]", CR 702.119b; an `ObjectSelectorAST`): k0 STATIC, `functionsIn`
/// `["STACK"]`, [RULE `ALT_COST_GRANT` with cost `[cost..., SACRIFICE{selector: {"zones":
/// ["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE (or IS_PERMANENT, Q), CONTROLLED_BY
/// CONTROLLER]}, count: 1}]`]; k1 STATIC, `functionsIn` `["STACK"]`, [RULE `COST_REDUCTION`
/// `{keyword, objects: S, onlyWithAlternative: "EMERGE", genericAmount: {"MEMORY":
/// "emerge.sacrificedManaValue"}}`] (the sacrificed permanent's mana value). Independent
/// (CR 113.2c).
const EMERGE: KeywordMacro = KeywordMacro {
    id: "EMERGE",
    name: "Emerge",
    cr_ref: "702.119",
    cr_rules: &["702.119a", "702.119b", "702.119c"],
    params: &[
        COST_SPEC,
        ParamSpec {
            name: QUALITY,
            kind: ParamKind::Quality,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_emerge,
};

/// CR 702.119a, 702.119b, 702.119c, 601.2b, 601.2f-h.
fn expand_emerge(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut cost = cost_param(a)?;
    let quality = a
        .selector(QUALITY)?
        .map(|q| quality_predicate(a, q))
        .transpose()?;
    // CR 702.119a: "sacrificing a creature"; CR 702.119b: "sacrificing a [quality] permanent".
    let mut conditions = match quality {
        None => vec![PredicateAST::IsCreature],
        Some(q) => vec![PredicateAST::IsPermanent, q],
    };
    conditions.push(yours());
    // CR 702.119c: chosen as the emerge cost is chosen (601.2b), sacrificed as the total cost
    // is paid (601.2h): it is part of the alternative cost.
    cost.push(CostAST::Sacrifice {
        selector: on_battlefield(PredicateAST::And(conditions)),
        count: literal(1),
    });
    let alt = static_rule(
        base_in(a, 0, &[Zone::Stack]),
        keyword_rule(a, RuleKind::AltCostGrant, Some(cost), vec![])?,
    );
    let reduction = static_rule(
        base_in(a, 1, &[Zone::Stack]),
        keyword_rule(
            a,
            RuleKind::CostReduction,
            None,
            vec![
                ("onlyWithAlternative", Value::String(a.keyword().to_owned())),
                ("genericAmount", json(a, COST, &memory(EMERGE_MV_KEY))?),
            ],
        )?,
    );
    Ok(expansion(vec![alt, reduction]))
}

// CR 702.125
// CR 702.125a
// CR 702.125b
// CR 702.125c
/// UNDAUNTED (CR 702.125): STATIC k0, `functionsIn` `["STACK"]`, [RULE `COST_REDUCTION`
/// `{keyword, objects: S, genericPerOpponent: 1}`] ({1} less for each opponent; players who
/// left the game are not counted, CR 702.125b). Each instance applies (CR 702.125c): the
/// reductions add.
const UNDAUNTED: KeywordMacro = KeywordMacro {
    id: "UNDAUNTED",
    name: "Undaunted",
    cr_ref: "702.125",
    cr_rules: &["702.125a", "702.125b", "702.125c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_undaunted,
};

/// CR 702.125a, 702.125b.
fn expand_undaunted(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![static_rule(
        base_in(a, 0, &[Zone::Stack]),
        keyword_rule(
            a,
            RuleKind::CostReduction,
            None,
            vec![("genericPerOpponent", Value::from(1))],
        )?,
    )]))
}

// CR 702.102
// CR 702.102a
// CR 702.102b
// CR 702.102c
// CR 702.102d
/// FUSE (CR 702.102): STATIC k0, `functionsIn` `["HAND"]`, [RULE `CAST_PERMISSION` `{keyword,
/// objects: S, from: ["HAND"], castMode: "FUSED", combinedCost: true, resolveOrder: ["LEFT",
/// "RIGHT"]}`]: cast both halves from hand (CR 702.102a), the combined characteristics
/// (CR 702.102b), the total cost includes both mana costs (CR 702.102c), left then right
/// (CR 702.102d). Independent (CR 113.2c).
const FUSE: KeywordMacro = KeywordMacro {
    id: "FUSE",
    name: "Fuse",
    cr_ref: "702.102",
    cr_rules: &["702.102a", "702.102b", "702.102c", "702.102d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_fuse,
};

/// CR 702.102a-d.
fn expand_fuse(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(expansion(vec![static_rule(
        base_in(a, 0, &[Zone::Hand]),
        keyword_rule(
            a,
            RuleKind::CastPermission,
            None,
            vec![
                (FROM, json(a, FROM, &[Zone::Hand])?),
                ("castMode", Value::String("FUSED".to_owned())),
                ("combinedCost", Value::Bool(true)),
                ("resolveOrder", strings(&["LEFT", "RIGHT"])),
            ],
        )?,
    )]))
}

// CR 702.127
// CR 702.127a
/// AFTERMATH (CR 702.127): three abilities. k0 STATIC, `functionsIn` `["GRAVEYARD"]`, [RULE
/// `CAST_PERMISSION` `{keyword, objects: S, from: ["GRAVEYARD"]}`]; k1 STATIC [RULE
/// `PROHIBITION` `{keyword, objects: S, action: "CAST", exceptFrom: ["GRAVEYARD"]}`]; k2
/// REPLACEMENT, `functionsIn` `["STACK"]`: `ZONE_CHANGE` of S with filters `{"from": "STACK",
/// "castFrom": "GRAVEYARD"}`, `to` set to `EXILE`. Independent (CR 113.2c).
const AFTERMATH: KeywordMacro = KeywordMacro {
    id: "AFTERMATH",
    name: "Aftermath",
    cr_ref: "702.127",
    cr_rules: &["702.127a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_aftermath,
};

/// CR 702.127a.
fn expand_aftermath(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let graveyard = json(a, FROM, &[Zone::Graveyard])?;
    let permission = static_rule(
        base_in(a, 0, &[Zone::Graveyard]),
        keyword_rule(
            a,
            RuleKind::CastPermission,
            None,
            vec![(FROM, graveyard.clone())],
        )?,
    );
    let prohibition = static_rule(
        a.base(1),
        keyword_rule(
            a,
            RuleKind::Prohibition,
            None,
            vec![
                ("action", Value::String("CAST".to_owned())),
                ("exceptFrom", graveyard),
            ],
        )?,
    );
    let exile = leave_stack_exile(
        base_in(a, 2, &[Zone::Stack]),
        vec![("castFrom", FilterValue::Zone(Zone::Graveyard))],
    );
    Ok(expansion(vec![permission, prohibition, exile]))
}

// CR 702.133
// CR 702.133a
/// JUMP-START (CR 702.133): k0 STATIC, `functionsIn` `["GRAVEYARD"]`, [RULE `CAST_PERMISSION`
/// `{keyword, objects: S, from: ["GRAVEYARD"], spellTypes: ["Instant","Sorcery"]}`]; k1 STATIC,
/// `functionsIn` `["STACK"]`, [RULE `ADDITIONAL_COST_REQUIRE` with cost `[DISCARD{selector:
/// {"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}, count: 1}]`,
/// `{keyword, objects: S, onlyWithPermission: "JUMP_START"}`]; k2 REPLACEMENT, `functionsIn`
/// `["STACK"]`, condition "jump-start cost paid": `ZONE_CHANGE` of S from `STACK`, `to` set to
/// `EXILE`. Independent (CR 113.2c).
const JUMP_START: KeywordMacro = KeywordMacro {
    id: "JUMP_START",
    name: "Jump-Start",
    cr_ref: "702.133",
    cr_rules: &["702.133a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_jump_start,
};

/// CR 702.133a, 601.2b, 601.2f-h.
fn expand_jump_start(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let permission = static_rule(
        base_in(a, 0, &[Zone::Graveyard]),
        keyword_rule(
            a,
            RuleKind::CastPermission,
            None,
            vec![
                (FROM, json(a, FROM, &[Zone::Graveyard])?),
                ("spellTypes", strings(&["Instant", "Sorcery"])),
            ],
        )?,
    );
    let discard = CostAST::Discard {
        selector: filter_in(
            vec![Zone::Hand],
            PredicateAST::OwnedBy {
                player: controller(),
            },
        ),
        count: literal(1),
        random: None,
    };
    let additional = static_rule(
        base_in(a, 1, &[Zone::Stack]),
        keyword_rule(
            a,
            RuleKind::AdditionalCostRequire,
            Some(vec![discard]),
            vec![("onlyWithPermission", Value::String(a.keyword().to_owned()))],
        )?,
    );
    let exile = leave_stack_exile(
        with_condition(base_in(a, 2, &[Zone::Stack]), paid(a.keyword())),
        vec![],
    );
    Ok(expansion(vec![permission, additional, exile]))
}

// ---------------------------------------------------------------------------------------------
// Static abilities: entering the battlefield and designations
// ---------------------------------------------------------------------------------------------

// CR 702.104
// CR 702.104a
// CR 702.104b
/// TRIBUTE N (CR 702.104), parameter `n` (required count, at least 1): REPLACEMENT k0 "as this
/// creature enters" (the #72 "enters with" shape), `optional: true`: match `{"event":"ENTERS",
/// "affected": S}`, `replaceWith [MODIFY_EVENT {"counterKind":"+1/+1","counterCount":N,
/// "chooseOpponent":true,"decidedBy":"CHOSEN_OPPONENT","remember":"tribute.paid"}]` (an opponent
/// is chosen and that player decides; the memory key is what "if tribute wasn't paid" reads,
/// CR 702.104b). Independent (CR 113.2c).
const TRIBUTE: KeywordMacro = KeywordMacro {
    id: "TRIBUTE",
    name: "Tribute",
    cr_ref: "702.104",
    cr_rules: &["702.104a", "702.104b"],
    params: N_ONLY,
    multiplicity: Multiplicity::Independent,
    expand: expand_tribute,
};

/// CR 702.104a, 702.104b.
fn expand_tribute(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let set = enters_with_set(
        n,
        vec![
            ("chooseOpponent", FilterValue::Bool(true)),
            ("decidedBy", FilterValue::Name("CHOSEN_OPPONENT".to_owned())),
            ("remember", FilterValue::Name(TRIBUTE_PAID_KEY.to_owned())),
        ],
    );
    Ok(expansion(vec![self_replacement(
        a.base(0),
        EventKind::Enters,
        None,
        set,
        Some(true),
    )]))
}

// CR 702.136
// CR 702.136a
// CR 702.136b
/// RIOT (CR 702.136): k0 REPLACEMENT, `optional: true`: match `{"event":"ENTERS","affected":
/// S}`, `replaceWith [MODIFY_EVENT {"counterKind":"+1/+1","counterCount":1,"remember":
/// "riot.counter.<k0 id>"}]`; k1 STATIC with condition `COMPARE EQ {"MEMORY":
/// "riot.counter.<k0 id>"} 0` ("if you don't"): [CHAR 6 `ADD_KEYWORD` HASTE on S]. Each
/// instance works separately (CR 702.136b): the memory key carries the instance's own k0 id.
const RIOT: KeywordMacro = KeywordMacro {
    id: "RIOT",
    name: "Riot",
    cr_ref: "702.136",
    cr_rules: &["702.136a", "702.136b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_riot,
};

/// CR 702.136a, 702.136b.
fn expand_riot(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let key = format!("{RIOT_PREFIX}{}", a.ability_id(0));
    let counter = self_replacement(
        a.base(0),
        EventKind::Enters,
        None,
        enters_with_set(1, vec![("remember", FilterValue::Name(key.clone()))]),
        Some(true),
    );
    let gains = AbilityAST::Static(StaticAbilityAST {
        base: with_condition(a.base(1), compare(Cmp::Eq, memory(&key), literal(0))),
        effects: vec![char_effect(Layer::L6, self_ref(), add_haste())],
    });
    Ok(expansion(vec![counter, gains]))
}

// CR 702.131
// CR 702.131a
// CR 702.131b
// CR 702.131c
/// ASCEND (CR 702.131): k0 SPELL (on an instant or sorcery, CR 702.131a): `IF{COMPARE GE
/// {"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_PERMANENT, CONTROLLED_BY
/// CONTROLLER]}} 10, then: [SET_DESIGNATION{"citysBlessing", true, to: {"ref":"CONTROLLER"}}]}`;
/// k1 STATIC (on a permanent, CR 702.131b), `functionsIn` `["BATTLEFIELD"]`, [RULE `SBA_RULE`
/// `{keyword, objects: S, rule: "ASCEND", designation: "citysBlessing", player: CONTROLLER,
/// threshold: 10}`]. The city's blessing is a designation (CR 702.131c). Independent
/// (CR 113.2c).
const ASCEND: KeywordMacro = KeywordMacro {
    id: "ASCEND",
    name: "Ascend",
    cr_ref: "702.131",
    cr_rules: &["702.131a", "702.131b", "702.131c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_ascend,
};

/// CR 702.131a, 702.131b, 702.131c.
fn expand_ascend(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let ten_permanents = compare(
        Cmp::Ge,
        ValueExpressionAST::Count(Box::new(on_battlefield(PredicateAST::And(vec![
            PredicateAST::IsPermanent,
            yours(),
        ])))),
        literal(ASCEND_THRESHOLD),
    );
    let spell = AbilityAST::Spell(SpellAbilityAST {
        base: a.base(0),
        targets: None,
        modes: None,
        effect: vec![Instruction::If {
            cond: ten_permanents,
            then: vec![Instruction::SetDesignation {
                kind: CITYS_BLESSING.to_owned(),
                value: DesignationValue::Flag(true),
                to: Some(EventSubject::Object(ObjectSelectorAST::Ref(
                    ReferenceAST::Controller,
                ))),
            }],
            otherwise: None,
        }],
    });
    let permanent = static_rule(
        base_in(a, 1, &[Zone::Battlefield]),
        keyword_rule(
            a,
            RuleKind::SbaRule,
            None,
            vec![
                ("rule", Value::String(a.keyword().to_owned())),
                ("designation", Value::String(CITYS_BLESSING.to_owned())),
                ("player", json(a, OBJECTS, &controller())?),
                ("threshold", Value::from(ASCEND_THRESHOLD)),
            ],
        )?,
    );
    Ok(expansion(vec![spell, permanent]))
}
