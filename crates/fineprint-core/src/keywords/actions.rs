// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The keyword actions (REQ-DSL-014, SRS 14.4.5, 14.7; CR 701.1): every keyword action of the
//! bundled RulesVocabulary resolves to exactly one implementation, either an existing DSL
//! [`Instruction`] ([`ActionImpl::Instruction`]) or a keyword-action macro
//! ([`ActionImpl::Macro`], an [`ActionMacro`]) that expands into existing instructions. No
//! instruction is added to the DSL (its set is closed at [`Instruction::NAMES`]).
//!
//! # Conventions of the generated nodes
//!
//! - Params are untrusted JSON (R12): every value is decoded by reference with the DSL's own
//!   depth-bounded decoders, and every failure is a [`KeywordError`]; nothing panics.
//! - An absent optional player is `{"ref":"CONTROLLER"}`; an absent optional `objects` is
//!   `{"ref":"SELF"}`. Every `n` is an integer from 1 to 2^53 - 1.
//! - "The top N cards of a player's library" is the filter selector `{"zones":["LIBRARY"],
//!   "count":{"LITERAL":N},"ordering":{"by":"ZONE_POSITION","direction":"ASC"},
//!   "pred":"OWNED_BY","player":P}`.
//! - Objects that must be identified across several instructions of one expansion are stored
//!   with `REMEMBER{into:"MEMORY"}` under an `action.<macro>.<what>` key and read back with
//!   `{"ref":"REMEMBERED","key":...}`.
//! - Every expansion is serialized to canonical JSON and decoded again before it is returned,
//!   so an `Ok` result always round-trips (R3).
//! - The NATIVE group emits one `NATIVE_EFFECT` named `native.action.<lower-case id>`, version
//!   1, with no `layers` and no `ruleKinds`; the host registers those ids.
//!
//! The expansion shapes and the seam gaps (CR clauses that no existing instruction expresses
//! exactly) are listed in `docs/DECISIONS.md`, "#75 FP-073 — Keyword actions".

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    Affected, CharacteristicEffect, CostAST, EventKind, EventMatcher, EventSubject, FilterValue,
    KeywordInstanceAST, Layer, Modification, PtValue, RuleKind, RuleModification, StaticEffect,
    Trigger,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
use fineprint_dsl::effect::{
    DesignationValue, DurationAST, Instruction, InstructionMode, MemoryStore, NativeEffectAST,
    RememberSource, TokenSource,
};
use fineprint_dsl::expr::{
    Cmp, Direction, MathOp, ObjectAttr, ObjectSelectorAST, OrderKey, Ordering, PlayerAttr,
    PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef,
    Zone,
};
use fineprint_dsl::mana::ManaCostDSL;
use serde::Deserialize;
use serde_json::Value;

use super::{KeywordArgs, KeywordError, ParamKind, ParamSpec};

// ---------------------------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------------------------

/// The 71 keyword-action ids of the bundled RulesVocabulary (CR 701.2 to 701.72), ascending
/// byte order (REQ-DSL-014).
pub const ACTION_IDS: &[&str] = &[
    "ABANDON",
    "ACTIVATE",
    "ADAPT",
    "AIRBEND",
    "AMASS",
    "ASSEMBLE",
    "ASSIMILATE",
    "ATTACH",
    "BEHOLD",
    "BLIGHT",
    "BOLSTER",
    "CAST",
    "CLASH",
    "CLOAK",
    "COLLECT_EVIDENCE",
    "CONNIVE",
    "CONVERT",
    "COUNTER",
    "CREATE",
    "DESTROY",
    "DETAIN",
    "DISCARD",
    "DISCOVER",
    "DOUBLE",
    "EARTHBEND",
    "EMPOWER_ALLY",
    "ENDURE",
    "EXCHANGE",
    "EXERT",
    "EXILE",
    "EXPLORE",
    "FACE_A_VILLAINOUS_CHOICE",
    "FATESEAL",
    "FIGHT",
    "FORAGE",
    "GOAD",
    "HARNESS",
    "HEAL",
    "INCUBATE",
    "INVESTIGATE",
    "LEARN",
    "MANIFEST",
    "MANIFEST_DREAD",
    "MELD",
    "MILL",
    "MONSTROSITY",
    "OPEN_A_VENUE",
    "PLAY",
    "POPULATE",
    "PROLIFERATE",
    "RECRUIT",
    "REGENERATE",
    "REVEAL",
    "ROLL_TO_VISIT_YOUR_VENUES",
    "SACRIFICE",
    "SCRY",
    "SEARCH",
    "SET_IN_MOTION",
    "SHUFFLE",
    "SUPPORT",
    "SURVEIL",
    "SUSPECT",
    "TAP_AND_UNTAP",
    "THE_RING_TEMPTS_YOU",
    "TIME_TRAVEL",
    "TRANSFORM",
    "TRAVEL",
    "TRIPLE",
    "VENTURE_INTO_THE_DUNGEON",
    "VOTE",
    "WATERBEND",
];

/// The 35 keyword-action macro ids, ascending (REQ-DSL-014).
pub const ACTION_MACRO_IDS: &[&str] = &[
    ABANDON.id,
    ACTIVATE.id,
    ADAPT.id,
    AIRBEND.id,
    ASSEMBLE.id,
    ASSIMILATE.id,
    BEHOLD.id,
    BOLSTER.id,
    CLASH.id,
    COLLECT_EVIDENCE.id,
    DETAIN.id,
    DOUBLE.id,
    EARTHBEND.id,
    ENDURE.id,
    EXERT.id,
    FACE_A_VILLAINOUS_CHOICE.id,
    FATESEAL.id,
    FORAGE.id,
    HARNESS.id,
    HEAL.id,
    INVESTIGATE.id,
    LEARN.id,
    MANIFEST_DREAD.id,
    MONSTROSITY.id,
    OPEN_A_VENUE.id,
    RECRUIT.id,
    ROLL_TO_VISIT_YOUR_VENUES.id,
    SCRY.id,
    SET_IN_MOTION.id,
    SUPPORT.id,
    SURVEIL.id,
    SUSPECT.id,
    TIME_TRAVEL.id,
    TRAVEL.id,
    TRIPLE.id,
];

/// The one implementation of a keyword action (REQ-DSL-014, SRS 14.4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionImpl {
    /// An existing DSL instruction: the `op`, an element of [`Instruction::NAMES`].
    Instruction(&'static str),
    /// A keyword-action macro: its id, an element of [`ACTION_MACRO_IDS`].
    Macro(&'static str),
}

/// A keyword-action macro (REQ-DSL-014, SRS 14.7): defined once, with its CR reference, its
/// parameters and its expansion into existing instructions.
#[derive(Clone, Copy, Debug)]
pub struct ActionMacro {
    /// The vocabulary keyword-action id, e.g. `"SCRY"`.
    pub id: &'static str,
    /// The vocabulary name, e.g. `"Scry"`.
    pub name: &'static str,
    /// The CR heading rule (the vocabulary `ruleRef`), e.g. `"701.22"`.
    pub cr_ref: &'static str,
    /// Every sub-rule the macro implements, each `"<cr_ref><letter>"`, e.g. `["701.22a"]`.
    pub cr_rules: &'static [&'static str],
    /// The parameters.
    pub params: &'static [ParamSpec],
    /// The expansion. [`expand_action`] has already refused unknown and missing parameters;
    /// the function decodes them and refuses bad values.
    pub expand: fn(&KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError>,
}

/// The implementation of keyword action `id` (REQ-DSL-014): `Some` for each of the 71
/// vocabulary keyword actions, `None` for anything else (keyword abilities, the empty string,
/// lower-case ids).
#[must_use]
pub fn action_impl(id: &str) -> Option<ActionImpl> {
    if let Some(m) = action_macro(id) {
        return Some(ActionImpl::Macro(m.id));
    }
    DIRECT
        .iter()
        .find(|(action, _)| *action == id)
        .map(|(_, op)| ActionImpl::Instruction(op))
}

/// The keyword-action macro `id` (REQ-DSL-014): `Some` exactly when [`action_impl`] gives
/// [`ActionImpl::Macro`].
#[must_use]
pub fn action_macro(id: &str) -> Option<&'static ActionMacro> {
    MACROS.iter().find(|m| m.id == id)
}

/// Expands one keyword-action instance (REQ-DSL-014): `k.keyword` is the action id. Checks, in
/// order: a macro exists under the id; no unknown parameter (ascending name) and no missing
/// required parameter (declaration order); then the macro's expansion. The result is
/// deterministic (R3) and every instruction serializes and re-decodes to an equal value with
/// identical canonical bytes.
///
/// # Errors
/// [`KeywordError::UnknownKeyword`] when no macro has the id (an unknown id, or an action that
/// maps directly to an instruction); [`KeywordError::UnknownParam`],
/// [`KeywordError::MissingParam`] and [`KeywordError::BadParam`] for the parameters. Never
/// panics, whatever `params` holds (R12).
pub fn expand_action(k: &KeywordInstanceAST) -> Result<Vec<Instruction>, KeywordError> {
    let m =
        action_macro(&k.keyword).ok_or_else(|| KeywordError::UnknownKeyword(k.keyword.clone()))?;
    check_declared(m, k)?;
    let a = KeywordArgs::new(k);
    let out = (m.expand)(&a)?;
    for i in &out {
        reload(&a, m, i)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Checks shared by every macro
// ---------------------------------------------------------------------------------------------

/// Refuses unknown parameters (ascending name), then missing required ones (declaration order),
/// exactly as the keyword-ability registry does.
fn check_declared(m: &ActionMacro, k: &KeywordInstanceAST) -> Result<(), KeywordError> {
    if let Some(params) = &k.params
        && let Some(extra) = params
            .keys()
            .find(|name| !m.params.iter().any(|p| p.name == name.as_str()))
    {
        return Err(KeywordError::UnknownParam {
            keyword: k.keyword.clone(),
            param: extra.clone(),
        });
    }
    for p in m.params.iter().filter(|p| p.required) {
        if !k.params.as_ref().is_some_and(|ps| ps.contains_key(p.name)) {
            return Err(KeywordError::MissingParam {
                keyword: k.keyword.clone(),
                param: p.name.to_owned(),
            });
        }
    }
    Ok(())
}

/// Checks that `i` writes canonical JSON that decodes to an equal value (a param nested close
/// to the depth budget can fit alone and overflow inside the instruction). A failure is a
/// `BadParam` naming the first non-count parameter present, in declaration order.
fn reload(a: &KeywordArgs<'_>, m: &ActionMacro, i: &Instruction) -> Result<(), KeywordError> {
    let blame = m
        .params
        .iter()
        .find(|p| p.kind != ParamKind::Count && a.raw(p.name).is_some())
        .map_or("params", |p| p.name);
    let bytes = to_canonical_vec(i).map_err(|e| a.bad(blame, e.to_string()))?;
    let back: Instruction =
        serde_json::from_slice(&bytes).map_err(|e| a.bad(blame, e.to_string()))?;
    if &back == i {
        Ok(())
    } else {
        Err(a.bad(blame, "the expansion does not round-trip"))
    }
}

// ---------------------------------------------------------------------------------------------
// Direct mappings
// ---------------------------------------------------------------------------------------------

/// The 36 keyword actions that are exactly one existing instruction (CR 701.1: the vocabulary
/// rule of each is its own heading; the partial fits are listed as seam gaps in
/// docs/DECISIONS.md). Ascending action id.
const DIRECT: &[(&str, &str)] = &[
    ("AMASS", "AMASS"),
    ("ATTACH", "ATTACH"),
    ("BLIGHT", "BLIGHT"),
    ("CAST", "CAST_FROM"),
    ("CLOAK", "CLOAK"),
    ("CONNIVE", "CONNIVE"),
    ("CONVERT", "CONVERT"),
    ("COUNTER", "COUNTER_SPELL"),
    ("CREATE", "CREATE_TOKEN"),
    ("DESTROY", "DESTROY"),
    ("DISCARD", "DISCARD"),
    ("DISCOVER", "DISCOVER"),
    ("EMPOWER_ALLY", "EMPOWER_ALLY"),
    ("EXCHANGE", "EXCHANGE_CONTROL"),
    ("EXILE", "MOVE"),
    ("EXPLORE", "EXPLORE"),
    ("FIGHT", "FIGHT"),
    ("GOAD", "GOAD"),
    ("INCUBATE", "INCUBATE"),
    ("MANIFEST", "MANIFEST"),
    ("MELD", "MELD"),
    ("MILL", "MILL"),
    ("PLAY", "PLAY_PERMISSION_GRANT"),
    ("POPULATE", "POPULATE"),
    ("PROLIFERATE", "PROLIFERATE"),
    ("REGENERATE", "REGENERATE"),
    ("REVEAL", "REVEAL"),
    ("SACRIFICE", "SACRIFICE"),
    ("SEARCH", "SEARCH_LIBRARY"),
    ("SHUFFLE", "SHUFFLE"),
    ("TAP_AND_UNTAP", "TAP_OR_UNTAP"),
    ("THE_RING_TEMPTS_YOU", "RING_TEMPTS"),
    ("TRANSFORM", "TRANSFORM"),
    ("VENTURE_INTO_THE_DUNGEON", "VENTURE"),
    ("VOTE", "VOTE"),
    ("WATERBEND", "WATERBEND"),
];

/// The 35 macros, ascending id (the order of [`ACTION_MACRO_IDS`]).
const MACROS: &[ActionMacro] = &[
    ABANDON,
    ACTIVATE,
    ADAPT,
    AIRBEND,
    ASSEMBLE,
    ASSIMILATE,
    BEHOLD,
    BOLSTER,
    CLASH,
    COLLECT_EVIDENCE,
    DETAIN,
    DOUBLE,
    EARTHBEND,
    ENDURE,
    EXERT,
    FACE_A_VILLAINOUS_CHOICE,
    FATESEAL,
    FORAGE,
    HARNESS,
    HEAL,
    INVESTIGATE,
    LEARN,
    MANIFEST_DREAD,
    MONSTROSITY,
    OPEN_A_VENUE,
    RECRUIT,
    ROLL_TO_VISIT_YOUR_VENUES,
    SCRY,
    SET_IN_MOTION,
    SUPPORT,
    SURVEIL,
    SUSPECT,
    TIME_TRAVEL,
    TRAVEL,
    TRIPLE,
];

// ---------------------------------------------------------------------------------------------
// Parameter names and parameter lists
// ---------------------------------------------------------------------------------------------

/// The count parameter.
const N: &str = "n";
/// The player parameter.
const PLAYER: &str = "player";
/// The opponent parameter (fateseal, clash).
const OPPONENT: &str = "opponent";
/// The objects parameter.
const OBJECTS: &str = "objects";
/// The quality parameter (behold).
const QUALITY: &str = "quality";
/// What double or triple acts on.
const WHAT: &str = "what";
/// The counter kind (double counters).
const KIND: &str = "kind";
/// The duration of a doubled or tripled power and toughness.
const DURATION: &str = "duration";
/// The first option of a villainous choice.
const OPTION_A: &str = "optionA";
/// The second option of a villainous choice.
const OPTION_B: &str = "optionB";
/// The largest `n` (2^53 - 1, the largest safe integer of the wire format).
const MAX_N: u64 = (1 << 53) - 1;
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";

/// A parameter spec.
const fn spec(name: &'static str, kind: ParamKind, required: bool) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        required,
    }
}

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];
/// `n` (required).
const N_ONLY: &[ParamSpec] = &[spec(N, ParamKind::Count, true)];
/// `n` (required) and `player` (optional).
const N_PLAYER: &[ParamSpec] = &[
    spec(N, ParamKind::Count, true),
    spec(PLAYER, ParamKind::Player, false),
];
/// `objects` (required).
const OBJECTS_REQ: &[ParamSpec] = &[spec(OBJECTS, ParamKind::Selector, true)];
/// `objects` (optional).
const OBJECTS_OPT: &[ParamSpec] = &[spec(OBJECTS, ParamKind::Selector, false)];
/// `n` and `objects` (both required).
const N_OBJECTS_REQ: &[ParamSpec] = &[
    spec(N, ParamKind::Count, true),
    spec(OBJECTS, ParamKind::Selector, true),
];

// ---------------------------------------------------------------------------------------------
// Builders
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// `{"ref":"CONTROLLER"}`.
const fn controller() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::Controller)
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `{"ref":"REMEMBERED","key":key}`.
fn remembered(key: &str) -> ReferenceAST {
    ReferenceAST::Remembered {
        key: key.to_owned(),
    }
}

/// `{"ref":"BOUND","var":var}`.
fn bound(var: &str) -> ReferenceAST {
    ReferenceAST::Bound {
        var: var.to_owned(),
    }
}

/// The objects in `zones` that pass `predicate`.
fn filter(zones: &[Zone], predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(zones.to_vec()),
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// The remembered objects still in `zone`.
fn remembered_in(zone: Zone, key: &str) -> ObjectSelectorAST {
    filter(
        &[zone],
        PredicateAST::SameAs {
            reference: remembered(key),
        },
    )
}

/// The top `n` cards of `owner`'s library, by zone position.
fn top_of_library(owner: &PlayerSelectorAST, n: i64) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Library]),
        count: Some(Box::new(literal(n))),
        ordering: Some(Ordering {
            by: OrderKey::ZonePosition,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(PredicateAST::OwnedBy {
            player: owner.clone(),
        })),
    })
}

/// `REMEMBER{key, into:"MEMORY", objects}`.
fn remember(key: &str, objects: ObjectSelectorAST) -> Instruction {
    Instruction::Remember {
        key: key.to_owned(),
        into: MemoryStore::Memory,
        source: RememberSource::Objects(objects),
    }
}

/// `PUT_COUNTERS{objects, kind, count}`.
fn put_counters(objects: ObjectSelectorAST, kind: &str, count: ValueExpressionAST) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects,
        kind: kind.to_owned(),
        count,
    }
}

/// `SET_DESIGNATION{kind, value:true, to}`.
fn designate(kind: &str, to: ObjectSelectorAST) -> Instruction {
    Instruction::SetDesignation {
        kind: kind.to_owned(),
        value: DesignationValue::Flag(true),
        to: Some(EventSubject::Object(to)),
    }
}

/// `COMPARE{cmp, lhs, rhs}`.
fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// "The permanent `r` does not have designation `kind`": no battlefield object that is `r` and
/// has it.
fn lacks_designation(r: ReferenceAST, kind: &str) -> PredicateAST {
    let holders = filter(
        &[Zone::Battlefield],
        PredicateAST::And(vec![
            PredicateAST::SameAs { reference: r },
            PredicateAST::HasDesignation {
                kind: kind.to_owned(),
            },
        ]),
    );
    compare(
        Cmp::Eq,
        ValueExpressionAST::Count(Box::new(holders)),
        literal(0),
    )
}

/// `FOR_EACH{iterator: objects, bind: var, body}`.
fn for_each(objects: ObjectSelectorAST, var: &str, body: Vec<Instruction>) -> Instruction {
    Instruction::ForEach {
        include_gone: false,
        iterator: EventSubject::Object(objects),
        bind: Some(var.to_owned()),
        body,
    }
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

/// A RULE effect of `kind` with `params`.
fn rule(kind: RuleKind, params: Vec<(&str, Value)>) -> StaticEffect {
    let mut m = RuleModification::new(kind);
    m.params = params
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect::<BTreeMap<_, _>>();
    StaticEffect::Rule(m)
}

/// `CREATE_CONTINUOUS_EFFECT{effects, duration}` (`lockAffectedSet` absent: the
/// affected set is locked).
fn continuous(effects: Vec<StaticEffect>, duration: DurationAST) -> Instruction {
    Instruction::CreateContinuousEffect {
        effects,
        duration,
        lock_affected_set: None,
    }
}

/// The JSON of a DSL value, for a RULE or native param.
fn json<T: serde::Serialize>(
    a: &KeywordArgs<'_>,
    name: &str,
    v: &T,
) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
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

/// An inline creature token definition: `colors`, `subtypes`, `p`/`t`.
fn inline_creature(
    colors: &[&str],
    subtypes: &[&str],
    p: ValueExpressionAST,
    t: ValueExpressionAST,
    a: &KeywordArgs<'_>,
) -> Result<TokenSource, KeywordError> {
    Ok(TokenSource::Inline(BTreeMap::from([
        ("cardTypes".to_owned(), strings(&["Creature"])),
        ("subtypes".to_owned(), strings(subtypes)),
        ("colors".to_owned(), strings(colors)),
        ("power".to_owned(), json(a, N, &p)?),
        ("toughness".to_owned(), json(a, N, &t)?),
    ])))
}

/// `CREATE_TOKEN{inline, count:1}` under the default controller.
fn create_one(token: TokenSource) -> Instruction {
    Instruction::CreateToken {
        token,
        count: literal(1),
        modifiers: None,
        controller: None,
    }
}

/// A `CHOOSE_MODE{chooser, min:1, max:1, modes}` over `(id, effect)` modes.
fn choose_one(chooser: PlayerSelectorAST, modes: Vec<(&str, Vec<Instruction>)>) -> Instruction {
    Instruction::ChooseMode {
        random: None,
        hidden: None,
        chooser,
        min: 1,
        max: 1,
        modes: modes
            .into_iter()
            .map(|(id, effect)| InstructionMode {
                id: id.to_owned(),
                condition: None,
                targets: None,
                effect,
            })
            .collect(),
    }
}

/// An `OBJECTS` choice by `chooser` among `candidates`, between `min` and `max` of them.
fn choose_objects(
    chooser: PlayerSelectorAST,
    candidates: ObjectSelectorAST,
    min: ValueExpressionAST,
    max: ValueExpressionAST,
) -> ChoiceSpec {
    let mut c = ChoiceSpec::new(chooser, ChoiceKind::Objects);
    c.candidates = Some(ChoiceCandidates::Selector(candidates));
    c.min = Some(min);
    c.max = Some(max);
    c
}

/// The `{2}` mana cost.
fn two_generic(a: &KeywordArgs<'_>, name: &str) -> Result<CostAST, KeywordError> {
    let two = ManaCostDSL::parse("{2}").map_err(|e| a.bad(name, e.to_string()))?;
    Ok(CostAST::PayMana { mana: two })
}

// ---------------------------------------------------------------------------------------------
// Parameter decoders
// ---------------------------------------------------------------------------------------------

/// `n`: an integer from 1 to 2^53 - 1 (as in the triggered and static family, #74 FP-072).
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

/// Parameter `name` as a [`ParamKind::Player`] (a `PlayerSelectorAST`), if present.
fn player_opt(a: &KeywordArgs<'_>, name: &str) -> Result<Option<PlayerSelectorAST>, KeywordError> {
    a.raw(name)
        .map(|v| a.player_selector_of(name, v))
        .transpose()
}

/// Parameter `name` as a player; absent is `{"ref":"CONTROLLER"}`.
fn player_or_controller(
    a: &KeywordArgs<'_>,
    name: &str,
) -> Result<PlayerSelectorAST, KeywordError> {
    Ok(player_opt(a, name)?.unwrap_or_else(controller))
}

/// Parameter `name` as a required player.
fn player_req(a: &KeywordArgs<'_>, name: &str) -> Result<PlayerSelectorAST, KeywordError> {
    player_opt(a, name)?.ok_or_else(|| a.missing(name))
}

/// `objects`, required.
fn objects_req(a: &KeywordArgs<'_>) -> Result<ObjectSelectorAST, KeywordError> {
    a.selector(OBJECTS)?.ok_or_else(|| a.missing(OBJECTS))
}

/// `objects`; absent is `{"ref":"SELF"}`.
fn objects_or_self(a: &KeywordArgs<'_>) -> Result<ObjectSelectorAST, KeywordError> {
    Ok(a.selector(OBJECTS)?.unwrap_or_else(self_ref))
}

/// Parameter `name` as a [`ParamKind::Name`]: a non-empty string without noncharacters (the
/// DSL's own string check).
fn name_of(a: &KeywordArgs<'_>, name: &str) -> Result<Option<String>, KeywordError> {
    let Some(v) = a.raw(name) else {
        return Ok(None);
    };
    if !v.is_string() {
        return Err(a.bad(name, "must be a non-empty string"));
    }
    match DesignationValue::deserialize(v).map_err(|e| a.bad(name, e.to_string()))? {
        DesignationValue::Name(s) => Ok(Some(s)),
        DesignationValue::Flag(_) => Err(a.bad(name, "must be a non-empty string")),
    }
}

/// Parameter `name` as a [`ParamKind::Duration`] (a `DurationAST`), if present.
fn duration_opt(a: &KeywordArgs<'_>, name: &str) -> Result<Option<DurationAST>, KeywordError> {
    a.raw(name)
        .map(|v| DurationAST::deserialize(v).map_err(|e| a.bad(name, e.to_string())))
        .transpose()
}

/// Parameter `name` as a [`ParamKind::Instructions`]: a non-empty JSON array of `Instruction`
/// objects, each decoded with the DSL's decoder.
fn instructions_req(a: &KeywordArgs<'_>, name: &str) -> Result<Vec<Instruction>, KeywordError> {
    let v = a.raw(name).ok_or_else(|| a.missing(name))?;
    let Value::Array(items) = v else {
        return Err(a.bad(name, "must be a non-empty array of instructions"));
    };
    if items.is_empty() {
        return Err(a.bad(name, "must not be empty"));
    }
    items
        .iter()
        .map(|i| Instruction::deserialize(i).map_err(|e| a.bad(name, e.to_string())))
        .collect()
}

/// Refuses parameter `name` when present (a parameter the chosen form does not take).
fn refuse(a: &KeywordArgs<'_>, name: &str, form: &str) -> Result<(), KeywordError> {
    if a.raw(name).is_some() {
        return Err(a.bad(name, format!("not taken by the {form} form")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The NATIVE group
// ---------------------------------------------------------------------------------------------

/// One `NATIVE_EFFECT` named `native.action.<lower-case id>`, version 1, with `params` and no
/// layers or RuleSet kinds (SRS 14.8). The host registers the id.
fn native(a: &KeywordArgs<'_>, params: BTreeMap<String, Value>) -> Vec<Instruction> {
    let mut n = NativeEffectAST::new(
        format!("native.action.{}", a.keyword().to_ascii_lowercase()),
        1,
    );
    n.params = params;
    vec![Instruction::NativeEffect(n)]
}

/// A NATIVE macro without parameters: params `{}`.
fn expand_native_plain(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    Ok(native(a, BTreeMap::new()))
}

/// A NATIVE macro whose params are the given parameters, as given, after they decoded with
/// `check`.
fn native_passing(
    a: &KeywordArgs<'_>,
    names: &[&str],
    check: fn(&KeywordArgs<'_>) -> Result<(), KeywordError>,
) -> Result<Vec<Instruction>, KeywordError> {
    check(a)?;
    let params = names
        .iter()
        .filter_map(|name| a.raw(name).map(|v| ((*name).to_owned(), v.clone())))
        .collect::<BTreeMap<_, _>>();
    Ok(native(a, params))
}

// CR 701.2
// CR 701.2a
/// ACTIVATE (CR 701.2a): putting an activated ability onto the stack and paying its costs is
/// the activation procedure's, so the action is the native `native.action.activate`.
const ACTIVATE: ActionMacro = ActionMacro {
    id: "ACTIVATE",
    name: "Activate",
    cr_ref: "701.2",
    cr_rules: &["701.2a"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.33
// CR 701.33b
/// ABANDON (CR 701.33b): a scheme-deck operation (RaidBoss), native.
const ABANDON: ActionMacro = ActionMacro {
    id: "ABANDON",
    name: "Abandon",
    cr_ref: "701.33",
    cr_rules: &["701.33b"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.45
// CR 701.45a
/// ASSEMBLE (CR 701.45a): not covered by these rules, native.
const ASSEMBLE: ActionMacro = ActionMacro {
    id: "ASSEMBLE",
    name: "Assemble",
    cr_ref: "701.45",
    cr_rules: &["701.45a"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.48
// CR 701.48a
/// LEARN (CR 701.48a): reads cards outside the game (Lesson cards), native.
const LEARN: ActionMacro = ActionMacro {
    id: "LEARN",
    name: "Learn",
    cr_ref: "701.48",
    cr_rules: &["701.48a"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.51
// CR 701.51b
/// OPEN_A_VENUE (CR 701.51b): a Venue-deck operation, native.
const OPEN_A_VENUE: ActionMacro = ActionMacro {
    id: "OPEN_A_VENUE",
    name: "Open a Venue",
    cr_ref: "701.51",
    cr_rules: &["701.51b"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.31
// CR 701.31b
/// TRAVEL (CR 701.31b): a planar-deck operation (WorldTour), native.
const TRAVEL: ActionMacro = ActionMacro {
    id: "TRAVEL",
    name: "Travel",
    cr_ref: "701.31",
    cr_rules: &["701.31b"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.52
// CR 701.52a
/// ROLL_TO_VISIT_YOUR_VENUES (CR 701.52a): a die roll and Venue visits, native.
const ROLL_TO_VISIT_YOUR_VENUES: ActionMacro = ActionMacro {
    id: "ROLL_TO_VISIT_YOUR_VENUES",
    name: "Roll to Visit Your Venues",
    cr_ref: "701.52",
    cr_rules: &["701.52a"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.32
// CR 701.32b
// CR 701.32c
/// SET_IN_MOTION (CR 701.32b, 701.32c): a scheme-deck operation (RaidBoss), native.
const SET_IN_MOTION: ActionMacro = ActionMacro {
    id: "SET_IN_MOTION",
    name: "Set in Motion",
    cr_ref: "701.32",
    cr_rules: &["701.32b", "701.32c"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.56
// CR 701.56a
/// TIME_TRAVEL (CR 701.56a): a per-object add-or-remove choice over permanents and suspended
/// cards, native.
const TIME_TRAVEL: ActionMacro = ActionMacro {
    id: "TIME_TRAVEL",
    name: "Time Travel",
    cr_ref: "701.56",
    cr_rules: &["701.56a"],
    params: NO_PARAMS,
    expand: expand_native_plain,
};

// CR 701.4
// CR 701.4a
// CR 701.4b
/// BEHOLD (CR 701.4a, 701.4b): `quality` (required, an `ObjectSelectorAST`); native params
/// `{"quality": <as given>}`. The reveal-or-choose decision and the "was beheld" record are the
/// native's.
const BEHOLD: ActionMacro = ActionMacro {
    id: "BEHOLD",
    name: "Behold",
    cr_ref: "701.4",
    cr_rules: &["701.4a", "701.4b"],
    params: &[spec(QUALITY, ParamKind::Quality, true)],
    expand: expand_behold,
};

/// CR 701.4a.
fn expand_behold(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    native_passing(a, &[QUALITY], |a| {
        a.selector(QUALITY)?.ok_or_else(|| a.missing(QUALITY))?;
        Ok(())
    })
}

// CR 701.30
// CR 701.30a
// CR 701.30b
// CR 701.30c
// CR 701.30d
/// CLASH (CR 701.30a to 701.30d): `opponent` (optional `PlayerSelectorAST`, "clash with an
/// opponent"); native params `{}` or `{"opponent": <as given>}`. The simultaneous reveal, the
/// APNAP decisions and the winner are the native's.
const CLASH: ActionMacro = ActionMacro {
    id: "CLASH",
    name: "Clash",
    cr_ref: "701.30",
    cr_rules: &["701.30a", "701.30b", "701.30c", "701.30d"],
    params: &[spec(OPPONENT, ParamKind::Player, false)],
    expand: expand_clash,
};

/// CR 701.30a, 701.30b.
fn expand_clash(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    native_passing(a, &[OPPONENT], |a| player_opt(a, OPPONENT).map(|_| ()))
}

// CR 701.69
// CR 701.69a
/// HEAL (CR 701.69a): `objects` (required); native params `{"objects": <as given>}` (removing
/// marked damage has no instruction).
const HEAL: ActionMacro = ActionMacro {
    id: "HEAL",
    name: "Heal",
    cr_ref: "701.69",
    cr_rules: &["701.69a"],
    params: OBJECTS_REQ,
    expand: expand_heal,
};

/// CR 701.69a.
fn expand_heal(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    native_passing(a, &[OBJECTS], |a| objects_req(a).map(|_| ()))
}

// ---------------------------------------------------------------------------------------------
// The COMPOSED group: library manipulation
// ---------------------------------------------------------------------------------------------

// CR 701.16
// CR 701.16a
/// INVESTIGATE (CR 701.16a, 111.10f): `CREATE_PREDEFINED_TOKEN{kind:"Clue"}`.
const INVESTIGATE: ActionMacro = ActionMacro {
    id: "INVESTIGATE",
    name: "Investigate",
    cr_ref: "701.16",
    cr_rules: &["701.16a"],
    params: NO_PARAMS,
    expand: expand_investigate,
};

/// CR 701.16a: "Create a Clue token."
fn expand_investigate(_a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    Ok(vec![Instruction::CreatePredefinedToken {
        kind: "Clue".to_owned(),
        count: None,
    }])
}

// CR 701.22
// CR 701.22a
/// SCRY (CR 701.22a): `n`, `player` (default CONTROLLER): REMEMBER the top N cards of the
/// player's library, LOOK_AT them, PUT_ON_TOP_OR_BOTTOM them (the player decides).
const SCRY: ActionMacro = ActionMacro {
    id: "SCRY",
    name: "Scry",
    cr_ref: "701.22",
    cr_rules: &["701.22a"],
    params: N_PLAYER,
    expand: expand_scry,
};

/// The memory key of the cards looked at by scry.
const SCRY_KEY: &str = "action.scry.looked";

/// CR 701.22a: look at the top N cards of your library, then put any number on the bottom in
/// any order and the rest on top in any order.
fn expand_scry(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let p = player_or_controller(a, PLAYER)?;
    Ok(look_then_top_or_bottom(&p, &p, n, SCRY_KEY))
}

/// "`looker` looks at the top `n` cards of `owner`'s library, then puts any number of them on
/// the bottom and the rest on top, each in any order" (CR 701.22a, 701.29a).
fn look_then_top_or_bottom(
    looker: &PlayerSelectorAST,
    owner: &PlayerSelectorAST,
    n: i64,
    key: &str,
) -> Vec<Instruction> {
    vec![
        remember(key, top_of_library(owner, n)),
        Instruction::LookAt {
            objects: remembered_in(Zone::Library, key),
            player: looker.clone(),
        },
        Instruction::PutOnTopOrBottom {
            objects: remembered_in(Zone::Library, key),
            player: looker.clone(),
            choice: None,
        },
    ]
}

// CR 701.25
// CR 701.25a
/// SURVEIL (CR 701.25a): `n`, `player` (default CONTROLLER): REMEMBER the top N cards, LOOK_AT
/// them, MOVE any number of them (an OBJECTS choice, 0 to N) to the GRAVEYARD, then
/// PUT_ON_TOP_OR_BOTTOM the rest (a nearest node: only the top is meant).
const SURVEIL: ActionMacro = ActionMacro {
    id: "SURVEIL",
    name: "Surveil",
    cr_ref: "701.25",
    cr_rules: &["701.25a"],
    params: N_PLAYER,
    expand: expand_surveil,
};

/// The memory key of the cards looked at by surveil.
const SURVEIL_KEY: &str = "action.surveil.looked";

/// CR 701.25a: look at the top N cards of your library, then put any number of them into your
/// graveyard and the rest on top of your library in any order.
fn expand_surveil(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let p = player_or_controller(a, PLAYER)?;
    let looked = || remembered_in(Zone::Library, SURVEIL_KEY);
    Ok(vec![
        remember(SURVEIL_KEY, top_of_library(&p, n)),
        Instruction::LookAt {
            objects: looked(),
            player: p.clone(),
        },
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: looked(),
            to_zone: Zone::Graveyard,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: Some(choose_objects(p.clone(), looked(), literal(0), literal(n))),
        },
        // CR 701.25a. No cards may be put on the bottom.
        Instruction::PutOnTopOrBottom {
            objects: looked(),
            player: p.clone(),
            choice: Some(choose_objects(p, looked(), literal(0), literal(0))),
        },
    ])
}

// CR 701.29
// CR 701.29a
/// FATESEAL (CR 701.29a): `n`, `opponent` (required): the controller looks at the top N cards
/// of the opponent's library and puts them on the bottom or top of that library.
const FATESEAL: ActionMacro = ActionMacro {
    id: "FATESEAL",
    name: "Fateseal",
    cr_ref: "701.29",
    cr_rules: &["701.29a"],
    params: &[
        spec(N, ParamKind::Count, true),
        spec(OPPONENT, ParamKind::Player, true),
    ],
    expand: expand_fateseal,
};

/// The memory key of the cards looked at by fateseal.
const FATESEAL_KEY: &str = "action.fateseal.looked";

/// CR 701.29a: look at the top N cards of an opponent's library, then put any number of them on
/// the bottom of that library and the rest on top, each in any order.
fn expand_fateseal(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let opponent = player_req(a, OPPONENT)?;
    Ok(look_then_top_or_bottom(
        &controller(),
        &opponent,
        n,
        FATESEAL_KEY,
    ))
}

// CR 701.62
// CR 701.62a
/// MANIFEST_DREAD (CR 701.62a): REMEMBER the top two cards of the controller's library,
/// LOOK_AT them, CHOOSE_MODE which one to MANIFEST (the upper or the lower), then MOVE the
/// looked-at cards still in the library to the GRAVEYARD.
const MANIFEST_DREAD: ActionMacro = ActionMacro {
    id: "MANIFEST_DREAD",
    name: "Manifest Dread",
    cr_ref: "701.62",
    cr_rules: &["701.62a"],
    params: NO_PARAMS,
    expand: expand_manifest_dread,
};

/// The memory key of the cards looked at by manifest dread.
const DREAD_KEY: &str = "action.manifestDread.looked";

/// CR 701.62a: look at the top two cards of your library, manifest one of them, then put the
/// cards you looked at that were not manifested into your graveyard.
fn expand_manifest_dread(_a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let one_of = |direction| {
        ObjectSelectorAST::Filter(SelectorFilter {
            zones: Some(vec![Zone::Library]),
            count: Some(Box::new(literal(1))),
            ordering: Some(Ordering {
                by: OrderKey::ZonePosition,
                direction,
            }),
            predicate: Some(Box::new(PredicateAST::SameAs {
                reference: remembered(DREAD_KEY),
            })),
        })
    };
    let manifest = |direction| {
        vec![Instruction::Manifest {
            shuffled: false,
            tapped: false,
            player: None,
            objects: one_of(direction),
        }]
    };
    Ok(vec![
        remember(DREAD_KEY, top_of_library(&controller(), 2)),
        Instruction::LookAt {
            objects: remembered_in(Zone::Library, DREAD_KEY),
            player: controller(),
        },
        choose_one(
            controller(),
            vec![
                ("upper", manifest(Direction::Asc)),
                ("lower", manifest(Direction::Desc)),
            ],
        ),
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: remembered_in(Zone::Library, DREAD_KEY),
            to_zone: Zone::Graveyard,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        },
    ])
}

// ---------------------------------------------------------------------------------------------
// The COMPOSED group: double and triple
// ---------------------------------------------------------------------------------------------

/// The variable bound to each doubled or tripled creature.
const PT_VAR: &str = "$ptObject";
/// The variable bound to each player whose life total doubles.
const LIFE_VAR: &str = "$lifePlayer";
/// The variable bound to each object whose counters double.
const COUNTER_VAR: &str = "$counterObject";

// CR 701.10
// CR 701.10a
// CR 701.10b
// CR 701.10c
// CR 701.10d
// CR 701.10e
/// DOUBLE (CR 701.10a to 701.10e): `what` is `POWER`, `TOUGHNESS`, `POWER_AND_TOUGHNESS`,
/// `LIFE` or `COUNTERS`; see [`expand_double`].
const DOUBLE: ActionMacro = ActionMacro {
    id: "DOUBLE",
    name: "Double",
    cr_ref: "701.10",
    cr_rules: &["701.10a", "701.10b", "701.10c", "701.10d", "701.10e"],
    params: &[
        spec(WHAT, ParamKind::Name, true),
        spec(OBJECTS, ParamKind::Selector, false),
        spec(PLAYER, ParamKind::Player, false),
        spec(KIND, ParamKind::Name, false),
        spec(DURATION, ParamKind::Duration, false),
    ],
    expand: expand_double,
};

// CR 701.11
// CR 701.11a
// CR 701.11b
// CR 701.11c
/// TRIPLE (CR 701.11a to 701.11c): `what` is `POWER`, `TOUGHNESS` or `POWER_AND_TOUGHNESS`;
/// see [`expand_triple`].
const TRIPLE: ActionMacro = ActionMacro {
    id: "TRIPLE",
    name: "Triple",
    cr_ref: "701.11",
    cr_rules: &["701.11a", "701.11b", "701.11c"],
    params: &[
        spec(WHAT, ParamKind::Name, true),
        spec(OBJECTS, ParamKind::Selector, false),
        spec(DURATION, ParamKind::Duration, false),
    ],
    expand: expand_triple,
};

/// Which characteristics a double or triple changes.
#[derive(Clone, Copy)]
struct PtPart {
    /// Power changes.
    power: bool,
    /// Toughness changes.
    toughness: bool,
}

/// The P/T part named by `what`, if it names one.
fn pt_part(what: &str) -> Option<PtPart> {
    match what {
        "POWER" => Some(PtPart {
            power: true,
            toughness: false,
        }),
        "TOUGHNESS" => Some(PtPart {
            power: false,
            toughness: true,
        }),
        "POWER_AND_TOUGHNESS" => Some(PtPart {
            power: true,
            toughness: true,
        }),
        _ => None,
    }
}

/// `what` as a string (any other JSON type is `BadParam{what}`).
fn what_of(a: &KeywordArgs<'_>) -> Result<String, KeywordError> {
    match a.raw(WHAT) {
        None => Err(a.missing(WHAT)),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(a.bad(WHAT, "must be a string")),
    }
}

/// CR 701.10b, 701.10c (factor 1) and 701.11b, 701.11c (factor 2): for each creature,
/// `CREATE_CONTINUOUS_EFFECT{CHAR 7c MODIFY_PT +X/+Y}` where X is `factor` times its power as
/// the effect is created (and Y likewise), so a negative value gives the negative change. The
/// duration defaults to `UNTIL_END_OF_TURN`.
fn multiply_pt(
    a: &KeywordArgs<'_>,
    part: PtPart,
    factor: i64,
) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_req(a)?;
    let duration = duration_opt(a, DURATION)?.unwrap_or(DurationAST::UntilEndOfTurn);
    let amount = |on: bool, attr: ObjectAttr| {
        if !on {
            return PtValue::Int(0);
        }
        let value = ValueExpressionAST::Attr {
            reference: bound(PT_VAR),
            attr,
        };
        PtValue::Expr(if factor == 1 {
            value
        } else {
            ValueExpressionAST::Math {
                op: MathOp::Mul,
                lhs: Box::new(literal(factor)),
                rhs: Box::new(value),
            }
        })
    };
    let mut modification = Modification::new("MODIFY_PT");
    modification.power = Some(amount(part.power, ObjectAttr::Power));
    modification.toughness = Some(amount(part.toughness, ObjectAttr::Toughness));
    let effect = continuous(
        vec![char_effect(
            Layer::L7c,
            ObjectSelectorAST::Ref(bound(PT_VAR)),
            modification,
        )],
        duration,
    );
    Ok(vec![for_each(objects, PT_VAR, vec![effect])])
}

/// The P/T form takes `objects` (required) and `duration`; `kind` and `player` are refused.
fn pt_form(
    a: &KeywordArgs<'_>,
    part: PtPart,
    factor: i64,
) -> Result<Vec<Instruction>, KeywordError> {
    refuse(a, PLAYER, "power and toughness")?;
    refuse(a, KIND, "power and toughness")?;
    multiply_pt(a, part, factor)
}

/// CR 701.10.
fn expand_double(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let what = what_of(a)?;
    if let Some(part) = pt_part(&what) {
        return pt_form(a, part, 1);
    }
    match what.as_str() {
        "LIFE" => double_life(a),
        "COUNTERS" => double_counters(a),
        // GAP: 701.10f (mana) and 701.10g (damage, a replacement effect) are not this macro's.
        _ => Err(a.bad(
            WHAT,
            "must be POWER, TOUGHNESS, POWER_AND_TOUGHNESS, LIFE or COUNTERS",
        )),
    }
}

/// CR 701.11.
fn expand_triple(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let what = what_of(a)?;
    match pt_part(&what) {
        Some(part) => pt_form(a, part, 2),
        None => Err(a.bad(WHAT, "must be POWER, TOUGHNESS or POWER_AND_TOUGHNESS")),
    }
}

/// CR 701.10d: the player gains (a total of 0 or more) or loses (a negative total) an amount of
/// life equal to their current total: `IF{life >= 0, then: GAIN_LIFE life}` then `IF{life < 0,
/// then: LOSE_LIFE (0 - life)}`, per player of `player` (default CONTROLLER).
fn double_life(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    refuse(a, OBJECTS, "life")?;
    refuse(a, KIND, "life")?;
    refuse(a, DURATION, "life")?;
    let p = player_or_controller(a, PLAYER)?;
    let (reference, wrap) = match &p {
        PlayerSelectorAST::Ref(
            r @ (ReferenceAST::EachOpponent
            | ReferenceAST::Linked { .. }
            | ReferenceAST::Bound { .. }
            | ReferenceAST::Remembered { .. }),
        ) => (
            bound(LIFE_VAR),
            Some(EventSubject::Object(ObjectSelectorAST::Ref(r.clone()))),
        ),
        PlayerSelectorAST::Ref(r) => (r.clone(), None),
        PlayerSelectorAST::Players(g) => (bound(LIFE_VAR), Some(EventSubject::Players(*g))),
    };
    let life = || ValueExpressionAST::PlayerAttr {
        reference: reference.clone(),
        attr: PlayerAttr::Life,
    };
    let who = PlayerSelectorAST::Ref(reference.clone());
    // Two IFs in sequence (not then/else): gaining keeps the total at 0 or more, so at most one
    // of them acts, and GAIN_LIFE precedes LOSE_LIFE in every serialization order.
    let steps = vec![
        Instruction::If {
            cond: compare(Cmp::Ge, life(), literal(0)),
            then: vec![Instruction::GainLife {
                player: who.clone(),
                amount: life(),
            }],
            otherwise: None,
        },
        Instruction::If {
            cond: compare(Cmp::Lt, life(), literal(0)),
            then: vec![Instruction::LoseLife {
                player: who,
                amount: ValueExpressionAST::Math {
                    op: MathOp::Sub,
                    lhs: Box::new(literal(0)),
                    rhs: Box::new(life()),
                },
            }],
            otherwise: None,
        },
    ];
    Ok(match wrap {
        None => steps,
        Some(iterator) => vec![Instruction::ForEach {
            include_gone: false,
            iterator,
            bind: Some(LIFE_VAR.to_owned()),
            body: steps,
        }],
    })
}

/// CR 701.10e: each object gets as many counters of `kind` as it already has.
fn double_counters(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    refuse(a, PLAYER, "counters")?;
    refuse(a, DURATION, "counters")?;
    let objects = objects_req(a)?;
    let kind = name_of(a, KIND)?.ok_or_else(|| a.missing(KIND))?;
    let count = ValueExpressionAST::Attr {
        reference: bound(COUNTER_VAR),
        attr: ObjectAttr::Counters(kind.clone()),
    };
    Ok(vec![for_each(
        objects,
        COUNTER_VAR,
        vec![put_counters(
            ObjectSelectorAST::Ref(bound(COUNTER_VAR)),
            &kind,
            count,
        )],
    )])
}

// ---------------------------------------------------------------------------------------------
// The COMPOSED group: counters and designations
// ---------------------------------------------------------------------------------------------

// CR 701.37
// CR 701.37a
// CR 701.37b
/// MONSTROSITY (CR 701.37a, 701.37b): `n`: `IF{this permanent isn't monstrous, then:
/// [PUT_COUNTERS +1/+1 N, SET_DESIGNATION Monstrous]}`.
const MONSTROSITY: ActionMacro = ActionMacro {
    id: "MONSTROSITY",
    name: "Monstrosity",
    cr_ref: "701.37",
    cr_rules: &["701.37a", "701.37b", "701.37c"],
    params: N_ONLY,
    expand: expand_monstrosity,
};

/// CR 701.37a: "If this permanent isn't monstrous, put N +1/+1 counters on it and it becomes
/// monstrous."
fn expand_monstrosity(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let variable = a.raw(N).is_some_and(|v| v == "X");
    let n = if variable {
        ValueExpressionAST::X
    } else {
        literal(count_n(a)?)
    };
    Ok(vec![Instruction::If {
        cond: lacks_designation(ReferenceAST::SelfRef, "Monstrous"),
        then: vec![
            put_counters(self_ref(), PLUS_ONE, n),
            // CR 701.37c. Only a variable instruction retains X.
            if variable {
                Instruction::SetDesignation {
                    kind: "Monstrous".into(),
                    value: DesignationValue::Name("X".into()),
                    to: Some(EventSubject::Object(self_ref())),
                }
            } else {
                designate("Monstrous", self_ref())
            },
        ],
        otherwise: None,
    }])
}

// CR 701.46
// CR 701.46a
/// ADAPT (CR 701.46a): `n`: `IF{this permanent has no +1/+1 counters, then: PUT_COUNTERS +1/+1
/// N}`.
const ADAPT: ActionMacro = ActionMacro {
    id: "ADAPT",
    name: "Adapt",
    cr_ref: "701.46",
    cr_rules: &["701.46a"],
    params: N_ONLY,
    expand: expand_adapt,
};

/// CR 701.46a: "If this permanent has no +1/+1 counters on it, put N +1/+1 counters on it."
fn expand_adapt(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let on_it = ValueExpressionAST::Attr {
        reference: ReferenceAST::SelfRef,
        attr: ObjectAttr::Counters(PLUS_ONE.to_owned()),
    };
    Ok(vec![Instruction::If {
        cond: compare(Cmp::Eq, on_it, literal(0)),
        then: vec![put_counters(self_ref(), PLUS_ONE, literal(n))],
        otherwise: None,
    }])
}

// CR 701.39
// CR 701.39a
/// BOLSTER (CR 701.39a): `n`: PUT_COUNTERS +1/+1 N on the creature you control first in
/// ascending TOUGHNESS order (count 1).
const BOLSTER: ActionMacro = ActionMacro {
    id: "BOLSTER",
    name: "Bolster",
    cr_ref: "701.39",
    cr_rules: &["701.39a"],
    params: N_ONLY,
    expand: expand_bolster,
};

/// CR 701.39a: choose a creature you control with the least toughness, put N +1/+1 counters on
/// it. The counter procedure lets the controller break ties.
fn expand_bolster(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let least = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: Some(Box::new(literal(1))),
        ordering: Some(Ordering {
            by: OrderKey::Toughness,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::ControlledBy {
                player: controller(),
            },
        ]))),
    });
    Ok(vec![put_counters(least, PLUS_ONE, literal(n))])
}

// CR 701.41
// CR 701.41a
/// SUPPORT (CR 701.41a): `n`: PUT_COUNTERS +1/+1 1 on up to N creatures other than this
/// object (a spell is never a creature on the battlefield, so the same node serves both forms).
const SUPPORT: ActionMacro = ActionMacro {
    id: "SUPPORT",
    name: "Support",
    cr_ref: "701.41",
    cr_rules: &["701.41a"],
    params: N_ONLY,
    expand: expand_support,
};

/// CR 701.41a: a +1/+1 counter on each of up to N other target creatures. GAP: the targets are
/// the enclosing ability's target slots; the macro selects up to N other creatures.
fn expand_support(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let others = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: Some(Box::new(literal(n))),
        ordering: None,
        predicate: Some(Box::new(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Not(Box::new(PredicateAST::SameAs {
                reference: ReferenceAST::SelfRef,
            })),
        ]))),
    });
    Ok(vec![put_counters(others, PLUS_ONE, literal(1))])
}

// CR 701.63
// CR 701.63a
/// ENDURE (CR 701.63a): `n`, `objects` (default SELF): CHOOSE_MODE (the controller, one of two):
/// `counters` PUT_COUNTERS +1/+1 N on the objects, or `spirit` CREATE_TOKEN an N/N white
/// Spirit creature token; only the Spirit if the permanent has left the battlefield.
const ENDURE: ActionMacro = ActionMacro {
    id: "ENDURE",
    name: "Endure",
    cr_ref: "701.63",
    cr_rules: &["701.63a"],
    params: &[
        spec(N, ParamKind::Count, true),
        spec(OBJECTS, ParamKind::Selector, false),
    ],
    expand: expand_endure,
};

/// CR 701.63a: the controller creates an N/N white Spirit creature token unless they put N
/// +1/+1 counters on the permanent. For a permanent that is gone, its last controller creates the
/// Spirit (CR 608.2h); a target that is gone is no target any more (CR 608.2b).
fn expand_endure(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let objects = objects_or_self(a)?;
    let spirit = inline_creature(&["white"], &["Spirit"], literal(n), literal(n), a)?;
    let endure = |object: ReferenceAST| {
        // CR 701.63a. Resolve control per permanent, not from the spell or
        // trigger. Use the same bound player for the choice and the token.
        let player = "$endurePlayer";
        let chooser = PlayerSelectorAST::Ref(bound(player));
        let present = filter(
            &[Zone::Battlefield],
            PredicateAST::SameAs {
                reference: object.clone(),
            },
        );
        let create = vec![Instruction::CreateToken {
            token: spirit.clone(),
            count: literal(1),
            modifiers: None,
            controller: Some(chooser.clone()),
        }];
        let counters = put_counters(ObjectSelectorAST::Ref(object.clone()), PLUS_ONE, literal(n));
        let choice = choose_one(
            chooser,
            vec![("counters", vec![counters]), ("spirit", create.clone())],
        );
        let test = Instruction::If {
            cond: compare(
                Cmp::Eq,
                ValueExpressionAST::Count(Box::new(present)),
                literal(0),
            ),
            then: create,
            otherwise: Some(vec![choice]),
        };
        let controller = ReferenceAST::ControllerOf {
            of: Box::new(object),
        };
        for_each(ObjectSelectorAST::Ref(controller), player, vec![test])
    };
    Ok(vec![match objects {
        ObjectSelectorAST::Ref(object @ (ReferenceAST::SelfRef | ReferenceAST::Bound { .. })) => {
            endure(object)
        }
        objects => {
            let id = "$endureObject";
            for_each(objects, id, vec![endure(bound(id))])
        }
    }])
}

/// The variable bound to each object to harness.
const HARNESS_VAR: &str = "$harnessObject";

// CR 701.64
// CR 701.64a
// CR 701.64b
/// HARNESS (CR 701.64a, 701.64b): `objects` (default SELF): for each, `IF{it isn't harnessed,
/// then: SET_DESIGNATION Harnessed}`.
const HARNESS: ActionMacro = ActionMacro {
    id: "HARNESS",
    name: "Harness",
    cr_ref: "701.64",
    cr_rules: &["701.64a", "701.64b"],
    params: OBJECTS_OPT,
    expand: expand_harness,
};

/// CR 701.64a: "If this permanent isn't harnessed, it becomes harnessed."
fn expand_harness(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_or_self(a)?;
    Ok(vec![for_each(
        objects,
        HARNESS_VAR,
        vec![Instruction::If {
            cond: lacks_designation(bound(HARNESS_VAR), "Harnessed"),
            then: vec![designate(
                "Harnessed",
                ObjectSelectorAST::Ref(bound(HARNESS_VAR)),
            )],
            otherwise: None,
        }],
    )])
}

// CR 701.60
// CR 701.60a
// CR 701.60b
// CR 701.60d
/// SUSPECT (CR 701.60a, 701.60b, 701.60d): `objects` (required): SET_DESIGNATION Suspected
/// (a boolean designation, so setting it again changes nothing, 701.60d).
const SUSPECT: ActionMacro = ActionMacro {
    id: "SUSPECT",
    name: "Suspect",
    cr_ref: "701.60",
    cr_rules: &["701.60a", "701.60b", "701.60d"],
    params: OBJECTS_REQ,
    expand: expand_suspect,
};

/// CR 701.60a. GAP: 701.60c (menace and "can't block" while suspected) is a seam reading the
/// designation.
fn expand_suspect(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    Ok(vec![designate("Suspected", objects_req(a)?)])
}

// CR 701.35
// CR 701.35a
/// DETAIN (CR 701.35a): `objects` (required): CREATE_CONTINUOUS_EFFECT until your next turn
/// with RULE ATTACK_RESTRICTION `{attackers}`, BLOCK_RESTRICTION `{blockers}` and PROHIBITION
/// `{action:"ACTIVATE", sources}`.
const DETAIN: ActionMacro = ActionMacro {
    id: "DETAIN",
    name: "Detain",
    cr_ref: "701.35",
    cr_rules: &["701.35a"],
    params: OBJECTS_REQ,
    expand: expand_detain,
};

/// CR 701.35a: until your next turn, the permanent can't attack or block and its activated
/// abilities can't be activated.
fn expand_detain(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_req(a)?;
    let sel = json(a, OBJECTS, &objects)?;
    Ok(vec![continuous(
        vec![
            rule(
                RuleKind::AttackRestriction,
                vec![("attackers", sel.clone())],
            ),
            rule(RuleKind::BlockRestriction, vec![("blockers", sel.clone())]),
            rule(
                RuleKind::Prohibition,
                vec![
                    ("action", Value::String("ACTIVATE".to_owned())),
                    ("sources", sel),
                ],
            ),
        ],
        DurationAST::UntilYourNextTurn,
    )])
}

// CR 701.43
// CR 701.43a
// CR 701.43b
/// EXERT (CR 701.43a, 701.43b): `objects` (default SELF): CREATE_CONTINUOUS_EFFECT with RULE
/// UNTAP_RULE `{objects, untaps:false, exert:true}` until the UPKEEP of the controller's next turn (so it
/// covers exactly that untap step; several exerts expire together).
const EXERT: ActionMacro = ActionMacro {
    id: "EXERT",
    name: "Exert",
    cr_ref: "701.43",
    cr_rules: &["701.43a", "701.43b"],
    params: OBJECTS_OPT,
    expand: expand_exert,
};

/// CR 701.43a: the permanent doesn't untap during your next untap step.
fn expand_exert(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_or_self(a)?;
    Ok(vec![continuous(
        vec![rule(
            RuleKind::UntapRule,
            vec![
                (OBJECTS, json(a, OBJECTS, &objects)?),
                ("exert", Value::Bool(true)),
                ("untaps", Value::Bool(false)),
            ],
        )],
        DurationAST::Until {
            step: fineprint_dsl::ability::StepId::Upkeep,
            whose: controller(),
        },
    )])
}

// CR 701.72
// CR 701.72a
/// ASSIMILATE (CR 701.72a): `objects` (required): GAIN_CONTROL (permanently), PUT_COUNTERS
/// +1/+1 1, and a permanent CHAR layer 4 `ADD_TYPES` (Artifact Creature, subtype Kin013).
const ASSIMILATE: ActionMacro = ActionMacro {
    id: "ASSIMILATE",
    name: "Assimilate",
    cr_ref: "701.72",
    cr_rules: &["701.72a"],
    params: OBJECTS_REQ,
    expand: expand_assimilate,
};

/// CR 701.72a: gain control of it and put a +1/+1 counter on it; it becomes a Kin013 artifact
/// creature. GAP: 701.72b (a card in another zone) and the 701.72c link.
fn expand_assimilate(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_req(a)?;
    let mut types = Modification::new("ADD_TYPES");
    types
        .params
        .insert("cardTypes".to_owned(), strings(&["Artifact", "Creature"]));
    types
        .params
        .insert("subtypes".to_owned(), strings(&["Kin013"]));
    Ok(vec![
        Instruction::GainControl {
            objects: objects.clone(),
            duration: DurationAST::Permanent,
            player: None,
        },
        put_counters(objects.clone(), PLUS_ONE, literal(1)),
        continuous(
            vec![char_effect(Layer::L4, objects, types)],
            DurationAST::Permanent,
        ),
    ])
}

// ---------------------------------------------------------------------------------------------
// The COMPOSED group: zones and tokens
// ---------------------------------------------------------------------------------------------

// CR 701.70
// CR 701.70a
/// RECRUIT (CR 701.70a): DRAW 1, DISCARD 1, then `IF{the discarded card (memory
/// "action.recruit.discarded") is a nonland card in a graveyard, then: CREATE_TOKEN a 1/1
/// white Human Soldier creature token}`.
const RECRUIT: ActionMacro = ActionMacro {
    id: "RECRUIT",
    name: "Recruit",
    cr_ref: "701.70",
    cr_rules: &["701.70a"],
    params: NO_PARAMS,
    expand: expand_recruit,
};

/// The memory key the host writes the card discarded by recruit to (GAP: DISCARD has no output
/// binding).
const RECRUIT_KEY: &str = "action.recruit.discarded";

/// CR 701.70a: draw a card, then discard a card; if you discarded a nonland card this way,
/// create a 1/1 white Human Soldier creature token.
fn expand_recruit(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let nonland_discarded = filter(
        &[Zone::Graveyard],
        PredicateAST::And(vec![
            PredicateAST::SameAs {
                reference: remembered(RECRUIT_KEY),
            },
            PredicateAST::Not(Box::new(PredicateAST::IsLand)),
        ]),
    );
    let token = inline_creature(&["white"], &["Human", "Soldier"], literal(1), literal(1), a)?;
    Ok(vec![
        Instruction::Draw {
            player: controller(),
            count: literal(1),
        },
        Instruction::Remember {
            key: "action.recruit.count".into(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(literal(1)),
        },
        Instruction::Discard {
            player: controller(),
            count: ValueExpressionAST::Memory("action.recruit.count".into()),
            choice: None,
        },
        Instruction::If {
            cond: compare(
                Cmp::Gt,
                ValueExpressionAST::Count(Box::new(nonland_discarded)),
                literal(0),
            ),
            then: vec![create_one(token)],
            otherwise: None,
        },
    ])
}

// CR 701.65
// CR 701.65a
/// AIRBEND (CR 701.65a): `objects` (required): REMEMBER them, MOVE them to EXILE, then a
/// permanent CREATE_CONTINUOUS_EFFECT whose RULE ALT_COST_GRANT (cost `{2}`, `from:["EXILE"]`,
/// `who:"OWNER"`) and CAST_PERMISSION apply to the remembered cards still in exile.
const AIRBEND: ActionMacro = ActionMacro {
    id: "AIRBEND",
    name: "Airbend",
    cr_ref: "701.65",
    cr_rules: &["701.65a"],
    params: OBJECTS_REQ,
    expand: expand_airbend,
};

/// The memory key of the airbent objects.
pub(crate) const AIRBEND_KEY: &str = "action.airbend.exiled";

/// CR 701.65a: exile the objects; for each card exiled this way, for as long as it remains
/// exiled, its owner may cast it by paying {2} rather than its mana cost.
fn expand_airbend(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let objects = objects_req(a)?;
    let exiled = json(a, OBJECTS, &remembered_in(Zone::Exile, AIRBEND_KEY))?;
    let from = || strings(&["EXILE"]);
    let owner = || Value::String("OWNER".to_owned());
    let mut grant = RuleModification::new(RuleKind::AltCostGrant);
    grant.cost = Some(vec![two_generic(a, OBJECTS)?]);
    grant.params = BTreeMap::from([
        (OBJECTS.to_owned(), exiled.clone()),
        ("from".to_owned(), from()),
        ("who".to_owned(), owner()),
    ]);
    Ok(vec![
        remember(AIRBEND_KEY, objects),
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: ObjectSelectorAST::Ref(remembered(AIRBEND_KEY)),
            to_zone: Zone::Exile,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: None,
        },
        continuous(
            vec![
                StaticEffect::Rule(grant),
                rule(
                    RuleKind::CastPermission,
                    vec![(OBJECTS, exiled), ("from", from()), ("who", owner())],
                ),
            ],
            DurationAST::Permanent,
        ),
    ])
}

// CR 701.66
// CR 701.66a
/// EARTHBEND (CR 701.66a): `n`, `objects` (required, the target land): a permanent
/// CREATE_CONTINUOUS_EFFECT (layer 4 `ADD_TYPES` Creature, layer 6 `ADD_KEYWORD` HASTE, layer
/// 7b `SET_BASE_PT` 0/0), PUT_COUNTERS +1/+1 N, then two one-shot CREATE_DELAYED_TRIGGERs
/// (DIES, EXILED from the battlefield) that return it to the battlefield tapped under your
/// control.
const EARTHBEND: ActionMacro = ActionMacro {
    id: "EARTHBEND",
    name: "Earthbend",
    cr_ref: "701.66",
    cr_rules: &["701.66a"],
    params: N_OBJECTS_REQ,
    expand: expand_earthbend,
};

/// The capture variable of the earthbent land.
pub(crate) const EARTHBEND_VAR: &str = "$earthbent";

/// CR 701.66a: the land becomes a 0/0 land creature with haste, gets N +1/+1 counters, and
/// "when that land dies or is put into exile, return it to the battlefield tapped under your
/// control".
fn expand_earthbend(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let objects = objects_req(a)?;
    let mut types = Modification::new("ADD_TYPES");
    types
        .params
        .insert("cardTypes".to_owned(), strings(&["Creature"]));
    let mut haste = Modification::new("ADD_KEYWORD");
    haste
        .params
        .insert("keyword".to_owned(), Value::String("HASTE".to_owned()));
    let mut base = Modification::new("SET_BASE_PT");
    base.power = Some(PtValue::Int(0));
    base.toughness = Some(PtValue::Int(0));
    let land = || ObjectSelectorAST::Ref(bound(EARTHBEND_VAR));
    let back = |kind, filters| Instruction::CreateDelayedTrigger {
        terms: None,
        targets: None,
        trigger: Trigger::Event(EventMatcher {
            kind,
            subject: Some(EventSubject::Object(land())),
            filters,
            bind: None,
            batch: None,
            batch_by: None,
            or_kinds: None,
        }),
        effect: vec![Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: land(),
            to_zone: Zone::Battlefield,
            position: None,
            face_down: None,
            tapped: Some(true),
            under_control_of: Some(controller()),
            transformed: None,
            choice: None,
        }],
        captures: Some(BTreeMap::from([(
            EARTHBEND_VAR.to_owned(),
            objects.clone(),
        )])),
        one_shot: true,
        this_turn: None,
        duration: None,
    };
    Ok(vec![
        continuous(
            vec![
                char_effect(Layer::L4, objects.clone(), types),
                char_effect(Layer::L6, objects.clone(), haste),
                char_effect(Layer::L7b, objects.clone(), base),
            ],
            DurationAST::Permanent,
        ),
        put_counters(objects.clone(), PLUS_ONE, literal(n)),
        back(EventKind::Dies, None),
        // CR 603.10a. The captured land is the permanent, so the trigger looks back.
        back(
            EventKind::Exiled,
            Some(BTreeMap::from([(
                "from".to_owned(),
                FilterValue::Zone(Zone::Battlefield),
            )])),
        ),
    ])
}

// CR 701.59
// CR 701.59a
/// COLLECT_EVIDENCE (CR 701.59a): `n`: REMEMBER the required total N (memory
/// `action.collectEvidence.total`), then MOVE the cards the controller chooses from their
/// GRAVEYARD to EXILE.
const COLLECT_EVIDENCE: ActionMacro = ActionMacro {
    id: "COLLECT_EVIDENCE",
    name: "Collect Evidence",
    cr_ref: "701.59",
    cr_rules: &["701.59a"],
    params: N_ONLY,
    expand: expand_collect_evidence,
};

/// The memory key of the total mana value collect evidence needs.
const EVIDENCE_KEY: &str = "action.collectEvidence.total";

/// CR 701.59a: exile any number of cards from your graveyard with total mana value N or
/// greater. GAP: the total-mana-value constraint on the choice (and 701.59b) is the host's,
/// read from the remembered total.
fn expand_collect_evidence(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let n = count_n(a)?;
    let graveyard = filter(
        &[Zone::Graveyard],
        PredicateAST::OwnedBy {
            player: controller(),
        },
    );
    let mut choice = ChoiceSpec::new(controller(), ChoiceKind::Objects);
    choice.candidates = Some(ChoiceCandidates::Selector(graveyard.clone()));
    Ok(vec![
        Instruction::Remember {
            key: EVIDENCE_KEY.to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(literal(n)),
        },
        Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None,
            face_down_as: None,
            enter_as: None,
            objects: graveyard,
            to_zone: Zone::Exile,
            position: None,
            face_down: None,
            tapped: None,
            under_control_of: None,
            transformed: None,
            choice: Some(choice),
        },
        Instruction::Remember {
            key: EVIDENCE_KEY.to_owned(),
            into: MemoryStore::Memory,
            source: RememberSource::Value(literal(0)),
        },
    ])
}

// CR 701.61
// CR 701.61a
/// FORAGE (CR 701.61a): CHOOSE_MODE (the controller, one of two): `exile` MOVE three chosen
/// cards from your GRAVEYARD to EXILE, or `food` SACRIFICE a Food.
const FORAGE: ActionMacro = ActionMacro {
    id: "FORAGE",
    name: "Forage",
    cr_ref: "701.61",
    cr_rules: &["701.61a"],
    params: NO_PARAMS,
    expand: expand_forage,
};

/// Whether `i` is the whole of the keyword action forage, which has no instruction of its own.
pub(crate) fn is_forage(i: &Instruction) -> bool {
    matches!(forage().as_slice(), [whole] if whole == i)
}

/// Whether `i` is the whole of the keyword action adapt (CR 701.46a), which has no instruction of
/// its own.
pub(crate) fn is_adapt(i: &Instruction) -> bool {
    let Instruction::If {
        cond:
            PredicateAST::Compare {
                lhs,
                cmp: Cmp::Eq,
                rhs,
            },
        then,
        otherwise: None,
    } = i
    else {
        return false;
    };
    let own = matches!(
        lhs.as_ref(),
        ValueExpressionAST::Attr {
            reference: ReferenceAST::SelfRef,
            attr: ObjectAttr::Counters(kind),
        } if kind == PLUS_ONE
    );
    let puts = matches!(
        then.as_slice(),
        [Instruction::PutCounters { objects, kind, divided: None, .. }]
            if *objects == self_ref() && kind == PLUS_ONE
    );
    own && puts && **rhs == literal(0)
}

/// CR 701.61a: "Exile three cards from your graveyard or sacrifice a Food."
fn expand_forage(_a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    Ok(forage())
}

fn forage() -> Vec<Instruction> {
    let graveyard = filter(
        &[Zone::Graveyard],
        PredicateAST::OwnedBy {
            player: controller(),
        },
    );
    let food = filter(
        &[Zone::Battlefield],
        PredicateAST::And(vec![
            PredicateAST::HasSubtype {
                value: WordRef::Name("Food".to_owned()),
            },
            PredicateAST::ControlledBy {
                player: controller(),
            },
        ]),
    );
    let count = |objects: ObjectSelectorAST| ValueExpressionAST::Count(Box::new(objects));
    let can_exile = compare(Cmp::Ge, count(graveyard.clone()), literal(3));
    let can_sacrifice = compare(Cmp::Gt, count(food.clone()), literal(0));
    let exile = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: graveyard.clone(),
        to_zone: Zone::Exile,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: Some(choose_objects(
            controller(),
            graveyard,
            literal(3),
            literal(3),
        )),
    };
    let sacrifice = Instruction::Sacrifice {
        player: controller(),
        selector: food,
        count: literal(1),
        choice: None,
    };
    // CR 701.61a. Never clamp a three-card payment down to one or two.
    let both = choose_one(
        controller(),
        vec![
            ("exile", vec![exile.clone()]),
            ("food", vec![sacrifice.clone()]),
        ],
    );
    vec![Instruction::If {
        cond: can_exile,
        then: vec![Instruction::If {
            cond: can_sacrifice.clone(),
            then: vec![both],
            otherwise: Some(vec![exile]),
        }],
        otherwise: Some(vec![Instruction::If {
            cond: can_sacrifice,
            then: vec![sacrifice],
            otherwise: None,
        }]),
    }]
}

// CR 701.55
// CR 701.55a
// CR 701.55b
/// The id of the first mode of a villainous choice, by which play knows one.
pub(crate) const VILLAINOUS_A: &str = "villainous.A";

/// FACE_A_VILLAINOUS_CHOICE (CR 701.55a, 701.55b): `optionA`, `optionB` (non-empty instruction
/// arrays), `player` (default CONTROLLER): `CHOOSE_MODE{chooser: player, min:1, max:1, modes:
/// [A, B]}`. 701.55b (an impossible option may be chosen) is the interpreter's
/// "as much as possible".
const FACE_A_VILLAINOUS_CHOICE: ActionMacro = ActionMacro {
    id: "FACE_A_VILLAINOUS_CHOICE",
    name: "Face a Villainous Choice",
    cr_ref: "701.55",
    cr_rules: &["701.55a", "701.55b", "701.55c", "701.55d"],
    params: &[
        spec(OPTION_A, ParamKind::Instructions, true),
        spec(OPTION_B, ParamKind::Instructions, true),
        spec(N, ParamKind::Count, false),
        spec(PLAYER, ParamKind::Player, false),
    ],
    expand: expand_villainous_choice,
};

/// CR 701.55a: the player chooses option A or option B, then all actions in the chosen option
/// are performed.
fn expand_villainous_choice(a: &KeywordArgs<'_>) -> Result<Vec<Instruction>, KeywordError> {
    let option_a = instructions_req(a, OPTION_A)?;
    let option_b = instructions_req(a, OPTION_B)?;
    let p = player_or_controller(a, PLAYER)?;
    // CR 701.55c, 701.55d: each player finishes every repetition,
    // including the chosen actions, before the next player chooses.
    let key = "$villainPlayer";
    let iterator = match &p {
        PlayerSelectorAST::Players(g) => Some(EventSubject::Players(*g)),
        PlayerSelectorAST::Ref(
            r @ (ReferenceAST::EachOpponent
            | ReferenceAST::Linked { .. }
            | ReferenceAST::Bound { .. }
            | ReferenceAST::Remembered { .. }),
        ) => Some(EventSubject::Object(ObjectSelectorAST::Ref(r.clone()))),
        _ => None,
    };
    let chooser = if iterator.is_some() {
        PlayerSelectorAST::Ref(bound(key))
    } else {
        p
    };
    let options = vec![(VILLAINOUS_A, option_a), ("B", option_b)];
    let mut body = vec![choose_one(chooser, options)];
    if a.raw(N).is_some() {
        body = vec![Instruction::Repeat {
            with_x: None,
            times: literal(count_n(a)?),
            body,
        }];
    }
    if let Some(iterator) = iterator {
        body = vec![Instruction::ForEach {
            include_gone: false,
            iterator,
            bind: Some(key.into()),
            body,
        }];
    }
    Ok(body)
}
