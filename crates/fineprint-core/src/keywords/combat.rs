// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The combat and evasion keyword macros (REQ-DSL-014, SRS 14.7): afflict, banding, bushido,
//! exalted, fear, flanking, horsemanship, intimidate, landwalk, mentor, provoke, rampage, shadow,
//! skulk and training. Each expands into generic nodes only: `EVASION`, `BLOCK_RESTRICTION` and
//! `DAMAGE_ASSIGNMENT` RULE effects of a STATIC ability, and TRIGGERED abilities. No macro adds a
//! [`KeywordFacts`] flag. Expansion shapes, parameter keys and the seam gaps are listed in
//! `docs/DECISIONS.md`, "#71 FP-069 — Combat keyword macros".
//!
//! # Conventions of the generated triggers
//!
//! - "Becomes blocked" (CR 509.3c: once per combat even if blocked by several creatures) is
//!   `BECOMES_BLOCKED` with subject `{"ref":"SELF"}` and batch `ONE_OR_MORE`; "becomes blocked by
//!   a creature" (CR 509.3d: once per blocking creature) is `BECOMES_BLOCKED` with batch `EACH`
//!   and a filter on the event field `"by"` (the blocking creature), as WARD reads `"by"` on
//!   `BECAME_TARGET`. "Blocks" (CR 509.3a: once per combat even if it blocks several) is `BLOCKS`
//!   with batch `ONE_OR_MORE`.
//! - A pump is `CREATE_CONTINUOUS_EFFECT` with one CHAR layer 7c `MODIFY_PT` part and duration
//!   `UNTIL_END_OF_TURN`; its values are read once, when the effect is created (so the layer
//!   system orders it by timestamp).
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, Affected, CharacteristicEffect, EventBatch, EventKind, EventMatcher, EventSubject,
    FilterValue, Layer, Modification, PtValue, RuleKind, RuleModification, StaticAbilityAST,
    StaticEffect, TargetSlotAST, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::effect::{DurationAST, Instruction, TapAction};
use fineprint_dsl::expr::{
    Cmp, MathOp, ObjectAttr, ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST,
    SelectorFilter, ValueExpressionAST, WordRef, Zone,
};
use fineprint_dsl::vocab::COLOR_WORDS;
use serde::Serialize;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The combat and evasion keyword ids, ascending (REQ-DSL-014).
pub const COMBAT_IDS: &[&str] = &[
    AFFLICT.id,
    BANDING.id,
    BUSHIDO.id,
    EXALTED.id,
    FEAR.id,
    FLANKING.id,
    HORSEMANSHIP.id,
    INTIMIDATE.id,
    LANDWALK.id,
    MENTOR.id,
    PROVOKE.id,
    RAMPAGE.id,
    SHADOW.id,
    SKULK.id,
    TRAINING.id,
];

/// Registers the fifteen combat and evasion macros (REQ-DSL-014) on `r`; it composes with
/// [`super::register_evergreen`] (the two families share no id).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_combat(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        AFFLICT,
        BANDING,
        BUSHIDO,
        EXALTED,
        FEAR,
        FLANKING,
        HORSEMANSHIP,
        INTIMIDATE,
        LANDWALK,
        MENTOR,
        PROVOKE,
        RAMPAGE,
        SHADOW,
        SKULK,
        TRAINING,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key and variable names (the block solver fixes the RULE param keys; see the module
// docs of combat::block)
// ---------------------------------------------------------------------------------------------

/// `"attackers"`: the block solver's attacker selector.
const ATTACKERS: &str = "attackers";
/// `"blockers"`: the block solver's blocker selector.
const BLOCKERS: &str = "blockers";
/// `"blockedOnlyBy"`: the block solver's EVASION pair selector.
const BLOCKED_ONLY_BY: &str = "blockedOnlyBy";
/// `"objects"`: the objects a DAMAGE_ASSIGNMENT rule is about.
const OBJECTS: &str = "objects";
/// `"assignment"`: the DAMAGE_ASSIGNMENT variant.
const ASSIGNMENT: &str = "assignment";
/// `"quality"`: the "bands with other" quality (canonical JSON text).
const QUALITY: &str = "quality";
/// The count parameter of rampage, bushido and afflict.
const N: &str = "n";
/// The expression that stands for `n`.
const VALUE: &str = "value";
/// The banding parameter "bands with other [quality]".
pub(crate) const BANDS_WITH_OTHER: &str = "bandsWithOther";
/// The landwalk parameter: the type words of the landwalk.
const TYPES: &str = "types";
/// The event field naming the blocking creature of a "becomes blocked by a creature" event.
const BY: &str = "by";
/// The reserved event field naming the event's subject object (trigger detection's bindings).
const OBJECT: &str = "object";
/// The variable the flanking trigger binds the blocking creature to.
const FLANKING_VAR: &str = "$flankingBlocker";
/// The variable the rampage trigger binds the blocking creatures to.
const RAMPAGE_VAR: &str = "$rampageBlockers";
/// The variable the exalted trigger binds the creature attacking alone to.
const EXALTED_VAR: &str = "$exaltedAttacker";
/// The counter kind of mentor and training.
const PLUS_ONE: &str = "+1/+1";
/// The largest `n`: the DSL's integer bound, 2^53 - 1.
const MAX_N: u64 = (1 << 53) - 1;

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// The one required `n` parameter.
const N_PARAM: &[ParamSpec] = &[ParamSpec {
    name: N,
    kind: ParamKind::Count,
    required: true,
}];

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

/// `{"ref":"DEFENDING_PLAYER"}` as a player selector.
const fn defending_player() -> PlayerSelectorAST {
    PlayerSelectorAST::Ref(ReferenceAST::DefendingPlayer)
}

/// A filter selector over `predicate` (no zones, count or ordering).
fn filter(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A filter selector over the battlefield with `predicate`.
fn on_battlefield(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// `HAS_KEYWORD keyword`.
fn has_keyword(keyword: &str) -> PredicateAST {
    PredicateAST::HasKeyword {
        keyword: keyword.to_owned(),
    }
}

/// `HAS_CARD_TYPE value`.
fn has_card_type(value: &str) -> PredicateAST {
    PredicateAST::HasCardType {
        value: WordRef::Name(value.to_owned()),
    }
}

/// `HAS_COLOR value`.
fn has_color(value: &str) -> PredicateAST {
    PredicateAST::HasColor {
        value: WordRef::Name(value.to_owned()),
    }
}

/// `{"ATTR":{"ref":"SELF","attr":"POWER"}}`: this creature's power.
fn self_power() -> ValueExpressionAST {
    ValueExpressionAST::Attr {
        reference: ReferenceAST::SelfRef,
        attr: ObjectAttr::Power,
    }
}

/// `POWER cmp (this creature's power)`.
fn power_vs_self(cmp: Cmp) -> PredicateAST {
    PredicateAST::Power {
        cmp,
        value: Box::new(self_power()),
    }
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `{"MATH":{"op": op, "lhs": lhs, "rhs": rhs}}`.
fn math(op: MathOp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> ValueExpressionAST {
    ValueExpressionAST::Math {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// An artifact creature (CR 702.13b, 702.36b).
fn artifact_creature() -> PredicateAST {
    PredicateAST::And(vec![PredicateAST::IsCreature, has_card_type("Artifact")])
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The RFC 8785 canonical JSON text of a DSL value (one spelling per value, R3).
fn canonical<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<String, KeywordError> {
    let bytes = to_canonical_vec(v).map_err(|e| a.bad(name, e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| a.bad(name, e.to_string()))
}

/// A rule modification of `kind` with `params`.
fn rule(kind: RuleKind, params: Vec<(&str, Value)>) -> RuleModification {
    let mut m = RuleModification::new(kind);
    m.params = params
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect::<BTreeMap<_, _>>();
    m
}

/// An expansion of one STATIC ability (k0) with `rules` as its effects.
fn static_rules(a: &KeywordArgs<'_>, rules: Vec<RuleModification>) -> Expansion {
    Expansion {
        abilities: vec![AbilityAST::Static(StaticAbilityAST {
            base: a.base(0),
            effects: rules.into_iter().map(StaticEffect::Rule).collect(),
        })],
        facts: KeywordFacts::default(),
    }
}

/// The EVASION rule "the attackers `attackers` select can be blocked only by blockers
/// `only_by` selects" (CR 509.1b; read by the block solver).
fn evasion(
    a: &KeywordArgs<'_>,
    attackers: &ObjectSelectorAST,
    only_by: &ObjectSelectorAST,
) -> Result<RuleModification, KeywordError> {
    Ok(rule(
        RuleKind::Evasion,
        vec![
            (ATTACKERS, json(a, ATTACKERS, attackers)?),
            (BLOCKED_ONLY_BY, json(a, BLOCKED_ONLY_BY, only_by)?),
        ],
    ))
}

/// One STATIC ability (k0) with the EVASION rule "this creature can be blocked only by blockers
/// `only_by` selects".
fn self_evasion(a: &KeywordArgs<'_>, only_by: &PredicateAST) -> Result<Expansion, KeywordError> {
    Ok(static_rules(
        a,
        vec![evasion(a, &self_ref(), &filter(only_by.clone()))?],
    ))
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

/// A `CREATE_CONTINUOUS_EFFECT` giving `affected` +`power`/+`toughness` until end of turn: one
/// CHAR part in layer 7c (`MODIFY_PT`), values read once when the effect is created.
fn pump_until_end_of_turn(
    affected: ObjectSelectorAST,
    power: PtValue,
    toughness: PtValue,
) -> Instruction {
    let mut modification = Modification::new("MODIFY_PT");
    modification.power = Some(power);
    modification.toughness = Some(toughness);
    Instruction::CreateContinuousEffect {
        effects: vec![StaticEffect::Char(CharacteristicEffect {
            layer: Layer::L7c,
            affected: Affected::Selector(affected),
            modification,
            is_cda: None,
        })],
        duration: DurationAST::UntilEndOfTurn,
        lock_affected_set: None,
    }
}

/// `PUT_COUNTERS{objects, kind:"+1/+1", count:{"LITERAL":1}}`.
fn one_plus_one_counter(objects: ObjectSelectorAST) -> Instruction {
    Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects,
        kind: PLUS_ONE.to_owned(),
        count: literal(1),
    }
}

/// An EVENT trigger on `kind` with `subject`, and optionally `filters`, `bind` and `batch`.
fn event(
    kind: EventKind,
    subject: ObjectSelectorAST,
    filters: Option<BTreeMap<String, FilterValue>>,
    bind: Option<BTreeMap<String, String>>,
    batch: Option<EventBatch>,
) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(subject)),
        filters,
        bind,
        batch,
        batch_by: None,
        or_kinds: None,
    })
}

/// `{key: var}`.
fn bind_one(key: &str, var: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(key.to_owned(), var.to_owned())])
}

/// The TRIGGERED ability `n` of the expansion: no intervening if, not optional, no limit, no
/// targets, no modes.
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

/// An expansion of the given TRIGGERED abilities.
fn triggers(abilities: Vec<TriggeredAbilityAST>) -> Expansion {
    Expansion {
        abilities: abilities.into_iter().map(AbilityAST::Triggered).collect(),
        facts: KeywordFacts::default(),
    }
}

/// The "becomes blocked" trigger of this creature (CR 509.3c: once per combat even if it is
/// blocked by several creatures).
fn becomes_blocked(bind: Option<BTreeMap<String, String>>) -> Trigger {
    event(
        EventKind::BecomesBlocked,
        self_ref(),
        None,
        bind,
        Some(EventBatch::OneOrMore),
    )
}

/// The "whenever this creature attacks" trigger (CR 508.2a: on declaration only).
fn attacks() -> Trigger {
    event(EventKind::Attacks, self_ref(), None, None, None)
}

// ---------------------------------------------------------------------------------------------
// Evasion
// ---------------------------------------------------------------------------------------------

// CR 702.28
// CR 702.28a
// CR 702.28b
// CR 702.28c
/// SHADOW (CR 702.28): STATIC k0 with two RULE effects, both read by the block solver
/// (CR 509.1b):
///
/// - `EVASION` `{"attackers":{"ref":"SELF"},"blockedOnlyBy":HAS_KEYWORD SHADOW}`: a creature with
///   shadow can't be blocked by creatures without shadow;
/// - `BLOCK_RESTRICTION` `{"attackers":NOT HAS_KEYWORD SHADOW,"blockers":HAS_KEYWORD SHADOW}`: a
///   creature without shadow can't be blocked by creatures with shadow. A `BLOCK_RESTRICTION`
///   without `"notAlone"` is a pair restriction ("the selected blockers can't block the selected
///   attackers"), which is exactly the second sentence of CR 702.28b.
const SHADOW: KeywordMacro = KeywordMacro {
    id: "SHADOW",
    name: "Shadow",
    cr_ref: "702.28",
    cr_rules: &["702.28a", "702.28b", "702.28c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_shadow,
};

/// CR 702.28b: both directions.
fn expand_shadow(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let shadow = has_keyword(SHADOW.id);
    let only_by = evasion(a, &self_ref(), &filter(shadow.clone()))?;
    let no_shadow = filter(PredicateAST::Not(Box::new(shadow.clone())));
    let restriction = rule(
        RuleKind::BlockRestriction,
        vec![
            (ATTACKERS, json(a, ATTACKERS, &no_shadow)?),
            (BLOCKERS, json(a, BLOCKERS, &filter(shadow))?),
        ],
    );
    Ok(static_rules(a, vec![only_by, restriction]))
}

// CR 702.31
// CR 702.31a
// CR 702.31b
// CR 702.31c
/// HORSEMANSHIP (CR 702.31): STATIC k0 [RULE `EVASION` `{"attackers":{"ref":"SELF"},
/// "blockedOnlyBy":HAS_KEYWORD HORSEMANSHIP}`], read by the block solver (CR 509.1b). One
/// direction only: a creature with horsemanship can block any creature (CR 702.31b).
const HORSEMANSHIP: KeywordMacro = KeywordMacro {
    id: "HORSEMANSHIP",
    name: "Horsemanship",
    cr_ref: "702.31",
    cr_rules: &["702.31a", "702.31b", "702.31c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_horsemanship,
};

/// CR 702.31b: can't be blocked by creatures without horsemanship.
fn expand_horsemanship(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    self_evasion(a, &has_keyword(HORSEMANSHIP.id))
}

// CR 702.36
// CR 702.36a
// CR 702.36b
// CR 702.36c
/// FEAR (CR 702.36): STATIC k0 [RULE `EVASION` `{"attackers":{"ref":"SELF"},
/// "blockedOnlyBy":{"op":"OR","conditions":[artifact creature, black creature]}}`], read by the
/// block solver (CR 509.1b).
const FEAR: KeywordMacro = KeywordMacro {
    id: "FEAR",
    name: "Fear",
    cr_ref: "702.36",
    cr_rules: &["702.36a", "702.36b", "702.36c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_fear,
};

/// CR 702.36b: can't be blocked except by artifact creatures and/or black creatures.
fn expand_fear(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let black_creature = PredicateAST::And(vec![PredicateAST::IsCreature, has_color("black")]);
    self_evasion(
        a,
        &PredicateAST::Or(vec![artifact_creature(), black_creature]),
    )
}

// CR 702.13
// CR 702.13a
// CR 702.13b
// CR 702.13c
/// INTIMIDATE (CR 702.13): STATIC k0 [RULE `EVASION` `{"attackers":{"ref":"SELF"},
/// "blockedOnlyBy":{"op":"OR","conditions":[artifact creature, shares color 1, ..., shares color
/// 5]}}`], read by the block solver (CR 509.1b). "Shares color C with it" is `{"op":"AND",
/// "conditions":[IS_CREATURE, HAS_COLOR C, COMPARE GE (COUNT of the battlefield objects that are
/// SAME_AS SELF and HAS_COLOR C) 1]}`, one per color word of the vocabulary, in WUBRG order:
/// the blocker has color C and so does the attacker (`SELF`, the source of the evasion entry).
/// A colorless attacker shares no color, so only artifact creatures can block it.
const INTIMIDATE: KeywordMacro = KeywordMacro {
    id: "INTIMIDATE",
    name: "Intimidate",
    cr_ref: "702.13",
    cr_rules: &["702.13a", "702.13b", "702.13c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_intimidate,
};

/// "This creature (SELF) has color `color`", as a predicate that holds whatever it is
/// evaluated on.
fn self_has_color(color: &str) -> PredicateAST {
    PredicateAST::Compare {
        cmp: Cmp::Ge,
        lhs: Box::new(ValueExpressionAST::Count(Box::new(on_battlefield(
            PredicateAST::And(vec![
                PredicateAST::SameAs {
                    reference: ReferenceAST::SelfRef,
                },
                has_color(color),
            ]),
        )))),
        rhs: Box::new(literal(1)),
    }
}

/// CR 702.13b: can't be blocked except by artifact creatures and/or creatures that share a
/// color with it.
fn expand_intimidate(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut allowed = vec![artifact_creature()];
    allowed.extend(COLOR_WORDS.iter().map(|c| {
        PredicateAST::And(vec![
            PredicateAST::IsCreature,
            has_color(c),
            self_has_color(c),
        ])
    }));
    self_evasion(a, &PredicateAST::Or(allowed))
}

// CR 702.118
// CR 702.118a
// CR 702.118b
// CR 702.118c
/// SKULK (CR 702.118): STATIC k0 [RULE `EVASION` `{"attackers":{"ref":"SELF"},
/// "blockedOnlyBy":{"pred":"POWER","cmp":"LE","value":{"ATTR":{"ref":"SELF","attr":"POWER"}}}}`],
/// read by the block solver when blockers are declared (CR 509.1b): the blocker's power is at
/// most this creature's power.
const SKULK: KeywordMacro = KeywordMacro {
    id: "SKULK",
    name: "Skulk",
    cr_ref: "702.118",
    cr_rules: &["702.118a", "702.118b", "702.118c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_skulk,
};

/// CR 702.118b: can't be blocked by creatures with greater power.
fn expand_skulk(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    self_evasion(a, &power_vs_self(Cmp::Le))
}

// CR 702.14
// CR 702.14a
// CR 702.14b
// CR 702.14c
// CR 702.14d
// CR 702.14e
/// LANDWALK (CR 702.14), parameter `types` (required): a non-empty array of the landwalk's type
/// words. Each word is a string (a land subtype, as in "islandwalk") or an object
/// `{"kind":"SUBTYPE"|"TYPE"|"SUPERTYPE","value":word,"not":bool?}` (`"not": true` is "without",
/// as in "nonbasic landwalk"). All words describe ONE land (CR 702.14c: "snow swampwalk" is a
/// land that is both snow and a Swamp).
///
/// Expansion: STATIC k0 [RULE `EVASION` `{"attackers":{"zones":["BATTLEFIELD"],"op":"AND",
/// "conditions":[{"pred":"SAME_AS","ref":"SELF"},{"pred":"CONTROLS","selector":{"zones":
/// ["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_LAND"}, word predicates...]},"player":
/// {"ref":"DEFENDING_PLAYER"}}]},"blockedOnlyBy":{"op":"AND","conditions":[{"pred":
/// "IS_CREATURE"},{"op":"NOT","condition":{"pred":"IS_CREATURE"}}]}}`]: while the defending
/// player controls a matching land the entry selects this creature, and no blocker satisfies
/// the contradiction, so it can't be blocked (read by the block solver, CR 509.1b). Nothing
/// reads landwalk on the blockers (CR 702.14d: landwalk abilities don't cancel). Redundant
/// (CR 702.14e): equal instances add nothing; different `types` are different kinds.
const LANDWALK: KeywordMacro = KeywordMacro {
    id: "LANDWALK",
    name: "Landwalk",
    cr_ref: "702.14",
    cr_rules: &["702.14a", "702.14b", "702.14c", "702.14d", "702.14e"],
    params: &[ParamSpec {
        name: TYPES,
        kind: ParamKind::QualityList,
        required: true,
    }],
    multiplicity: Multiplicity::Redundant,
    expand: expand_landwalk,
};

/// One type word of a landwalk as a predicate on the land (CR 702.14a, 702.14c).
fn landwalk_word(a: &KeywordArgs<'_>, v: &Value) -> Result<PredicateAST, KeywordError> {
    let text = |s: &str| -> Result<WordRef, KeywordError> {
        if s.is_empty() {
            Err(a.bad(TYPES, "a type word must not be empty"))
        } else {
            Ok(WordRef::Name(s.to_owned()))
        }
    };
    match v {
        // A bare word is a land type (a subtype), as in "islandwalk".
        Value::String(s) => Ok(PredicateAST::HasSubtype { value: text(s)? }),
        Value::Object(m) => {
            if let Some(extra) = m
                .keys()
                .find(|k| !matches!(k.as_str(), "kind" | "value" | "not"))
            {
                return Err(a.bad(TYPES, format!("unknown member {extra:?} of a type word")));
            }
            let Some(Value::String(word)) = m.get("value") else {
                return Err(a.bad(TYPES, "a type word needs a string \"value\""));
            };
            let value = text(word)?;
            let pred = match m.get("kind").and_then(Value::as_str) {
                Some("SUBTYPE") => PredicateAST::HasSubtype { value },
                Some("TYPE") => PredicateAST::HasCardType { value },
                Some("SUPERTYPE") => PredicateAST::HasSupertype { value },
                _ => {
                    return Err(a.bad(
                        TYPES,
                        "a type word's \"kind\" must be \"SUBTYPE\", \"TYPE\" or \"SUPERTYPE\"",
                    ));
                }
            };
            match m.get("not") {
                None | Some(Value::Bool(false)) => Ok(pred),
                // CR 702.14c: "without the specified type or supertype".
                Some(Value::Bool(true)) => Ok(PredicateAST::Not(Box::new(pred))),
                Some(_) => Err(a.bad(TYPES, "a type word's \"not\" must be a boolean")),
            }
        }
        _ => Err(a.bad(TYPES, "a type word must be a string or an object")),
    }
}

/// CR 702.14c: can't be blocked as long as the defending player controls at least one land
/// with the specified types.
fn expand_landwalk(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let v = a.raw(TYPES).ok_or_else(|| a.missing(TYPES))?;
    let Value::Array(items) = v else {
        return Err(a.bad(TYPES, "must be a non-empty array of type words"));
    };
    if items.is_empty() {
        return Err(a.bad(TYPES, "must not be empty"));
    }
    let mut land = vec![PredicateAST::IsLand];
    for item in items {
        land.push(landwalk_word(a, item)?);
    }
    let attackers = on_battlefield(PredicateAST::And(vec![
        PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        },
        PredicateAST::Controls {
            selector: Box::new(on_battlefield(PredicateAST::And(land))),
            player: Some(defending_player()),
        },
    ]));
    // A word that is not a valid DSL word (e.g. a noncharacter) is refused as `types`.
    json(a, TYPES, &attackers)?;
    // No creature satisfies a contradiction: while the condition holds, nothing can block it.
    let nothing = filter(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Not(Box::new(PredicateAST::IsCreature)),
    ]));
    Ok(static_rules(a, vec![evasion(a, &attackers, &nothing)?]))
}

// ---------------------------------------------------------------------------------------------
// Banding
// ---------------------------------------------------------------------------------------------

// CR 702.22
// CR 702.22a
// CR 702.22b
// CR 702.22j
// CR 702.22k
// CR 702.22m
/// BANDING (CR 702.22), parameter `bandsWithOther` (optional quality: an `ObjectSelectorAST`,
/// "bands with other [quality]", CR 702.22b): STATIC k0 [RULE `DAMAGE_ASSIGNMENT`
/// `{"objects":{"ref":"SELF"},"assignment":"BANDING"}`], or with the quality
/// `{"objects":{"ref":"SELF"},"assignment":"BANDS_WITH_OTHER","quality":<RFC 8785 canonical JSON
/// text of the quality>}`. The combat damage step reads who chooses each division from its host
/// (`DamageHost::banding_chooser`, CR 702.22j; `DamageHost::blocks_banding`, CR 702.22k), which
/// derives it from these nodes. Only the chooser changes (CR 702.22j and 702.22k are exceptions
/// to CR 510.1c and 510.1d); the macro sets no lethal floor and no trample rule. No facts.
/// Redundant (CR 702.22m): an equal instance adds nothing; a different quality is a different
/// kind.
///
const BANDING: KeywordMacro = KeywordMacro {
    id: "BANDING",
    name: "Banding",
    cr_ref: "702.22",
    cr_rules: &["702.22a", "702.22b", "702.22j", "702.22k", "702.22m"],
    params: &[ParamSpec {
        name: BANDS_WITH_OTHER,
        kind: ParamKind::Quality,
        required: false,
    }],
    multiplicity: Multiplicity::Redundant,
    expand: expand_banding,
};

/// CR 702.22a, 702.22b, 702.22j, 702.22k.
fn expand_banding(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut params = vec![(OBJECTS, json(a, OBJECTS, &self_ref())?)];
    match a.selector(BANDS_WITH_OTHER)? {
        None => params.push((ASSIGNMENT, Value::String("BANDING".to_owned()))),
        Some(q) => {
            params.push((ASSIGNMENT, Value::String("BANDS_WITH_OTHER".to_owned())));
            params.push((QUALITY, Value::String(canonical(a, BANDS_WITH_OTHER, &q)?)));
        }
    }
    Ok(static_rules(
        a,
        vec![rule(RuleKind::DamageAssignment, params)],
    ))
}

// ---------------------------------------------------------------------------------------------
// Triggered
// ---------------------------------------------------------------------------------------------

// CR 702.23
// CR 702.23a
// CR 702.23b
// CR 702.23c
/// RAMPAGE N (CR 702.23), parameter `n` (required count, at least 1): TRIGGERED k0 on
/// `BECOMES_BLOCKED` (subject `{"ref":"SELF"}`, batch `ONE_OR_MORE`, CR 509.3c), binding the
/// event field `"by"` to `$rampageBlockers`. Effect: this creature gets +X/+X until end of turn,
/// X = `MUL(N, MAX(SUB(COUNT(blockers), 1), 0))` where the blockers are
/// `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE, BLOCKING, SAME_AS
/// {"ref":"BOUND","var":"$rampageBlockers"}]}`: N for each creature blocking it beyond the
/// first. X is read once, when the effect is created on resolution (CR 702.23b). Each instance
/// triggers separately (CR 702.23c).
///
const RAMPAGE: KeywordMacro = KeywordMacro {
    id: "RAMPAGE",
    name: "Rampage",
    cr_ref: "702.23",
    cr_rules: &["702.23a", "702.23b", "702.23c"],
    params: N_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_rampage,
};

/// CR 702.23a, 702.23b.
fn expand_rampage(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let blockers = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Blocking,
        PredicateAST::SameAs {
            reference: bound(RAMPAGE_VAR),
        },
    ]));
    let beyond_first = math(
        MathOp::Max,
        math(
            MathOp::Sub,
            ValueExpressionAST::Count(Box::new(blockers)),
            literal(1),
        ),
        literal(0),
    );
    let bonus = math(MathOp::Mul, literal(n), beyond_first);
    let pump = pump_until_end_of_turn(
        self_ref(),
        PtValue::Expr(bonus.clone()),
        PtValue::Expr(bonus),
    );
    Ok(triggers(vec![triggered(
        a,
        0,
        becomes_blocked(Some(bind_one(BY, RAMPAGE_VAR))),
        vec![pump],
    )]))
}

// CR 702.25
// CR 702.25a
// CR 702.25b
/// FLANKING (CR 702.25): TRIGGERED k0 on `BECOMES_BLOCKED` (subject `{"ref":"SELF"}`, batch
/// `EACH`: one trigger per blocking creature, CR 509.3d), filter `"by"`: `{"op":"NOT",
/// "condition":{"pred":"HAS_KEYWORD","keyword":"FLANKING"}}` (the blocker has no flanking when it
/// becomes a blocker, CR 509.3f), bind `{"by":"$flankingBlocker"}`. Effect: the blocking creature
/// (`{"ref":"BOUND","var":"$flankingBlocker"}`) gets -1/-1 until end of turn. Each instance
/// triggers separately (CR 702.25b).
const FLANKING: KeywordMacro = KeywordMacro {
    id: "FLANKING",
    name: "Flanking",
    cr_ref: "702.25",
    cr_rules: &["702.25a", "702.25b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_flanking,
};

/// CR 702.25a.
fn expand_flanking(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let filters = BTreeMap::from([(
        BY.to_owned(),
        FilterValue::Predicate(PredicateAST::Not(Box::new(has_keyword(FLANKING.id)))),
    )]);
    let trigger = event(
        EventKind::BecomesBlocked,
        self_ref(),
        Some(filters),
        Some(bind_one(BY, FLANKING_VAR)),
        Some(EventBatch::Each),
    );
    let shrink = pump_until_end_of_turn(
        reference(bound(FLANKING_VAR)),
        PtValue::Int(-1),
        PtValue::Int(-1),
    );
    Ok(triggers(vec![triggered(a, 0, trigger, vec![shrink])]))
}

// CR 702.45
// CR 702.45a
// CR 702.45b
/// BUSHIDO N (CR 702.45), parameter `n` (required count, at least 1): two TRIGGERED abilities,
/// each giving this creature +N/+N until end of turn: k0 on `BLOCKS` (subject `{"ref":"SELF"}`,
/// batch `ONE_OR_MORE`: once per combat even if it blocks several creatures, CR 509.3a) and k1
/// on `BECOMES_BLOCKED` (subject `{"ref":"SELF"}`, batch `ONE_OR_MORE`, CR 509.3c). A creature
/// that blocks and becomes blocked in one combat triggers both. Each instance triggers
/// separately (CR 702.45b).
const BUSHIDO: KeywordMacro = KeywordMacro {
    id: "BUSHIDO",
    name: "Bushido",
    cr_ref: "702.45",
    cr_rules: &["702.45a", "702.45b"],
    params: BUSHIDO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_bushido,
};

/// `n`, or the expression `value` in its place ("bushido X, where X is ...").
const BUSHIDO_PARAMS: &[ParamSpec] = &[
    ParamSpec {
        name: N,
        kind: ParamKind::Count,
        required: false,
    },
    ParamSpec {
        name: VALUE,
        kind: ParamKind::Value,
        required: false,
    },
];

/// Whether `value` has an X of its own.
fn names_x(value: &ValueExpressionAST) -> bool {
    match value {
        ValueExpressionAST::X => true,
        ValueExpressionAST::Math { lhs, rhs, .. } => names_x(lhs) || names_x(rhs),
        _ => false,
    }
}

/// CR 702.45a.
fn expand_bushido(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = match a.value(VALUE)? {
        // The text says what this X is; nobody chooses it.
        Some(value) if a.raw(N).is_none() && !names_x(&value) => PtValue::Expr(value),
        Some(_) if a.raw(N).is_none() => return Err(a.bad(VALUE, "says what X is")),
        Some(_) => return Err(a.bad(VALUE, "can't stand beside n")),
        None => PtValue::Int(count_n(a)?),
    };
    let pump = || pump_until_end_of_turn(self_ref(), n.clone(), n.clone());
    let blocks = event(
        EventKind::Blocks,
        self_ref(),
        None,
        None,
        Some(EventBatch::OneOrMore),
    );
    Ok(triggers(vec![
        triggered(a, 0, blocks, vec![pump()]),
        triggered(a, 1, becomes_blocked(None), vec![pump()]),
    ]))
}

// CR 702.83
// CR 702.83a
// CR 702.83b
/// EXALTED (CR 702.83): TRIGGERED k0 on `ATTACKS_ALONE` (CR 702.83b: the only creature declared
/// as an attacker) with subject `{"op":"AND","conditions":[IS_CREATURE, CONTROLLED_BY
/// {"ref":"CONTROLLER"}]}` ("a creature you control"), bind `{"object":"$exaltedAttacker"}`.
/// Effect: that creature (`{"ref":"BOUND","var":"$exaltedAttacker"}`), not the exalted
/// permanent unless it is the attacker, gets +1/+1 until end of turn. Independent: each
/// instance on each permanent triggers.
const EXALTED: KeywordMacro = KeywordMacro {
    id: "EXALTED",
    name: "Exalted",
    cr_ref: "702.83",
    cr_rules: &["702.83a", "702.83b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_exalted,
};

/// CR 702.83a, 702.83b.
fn expand_exalted(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let yours = filter(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        },
    ]));
    let trigger = event(
        EventKind::AttacksAlone,
        yours,
        None,
        Some(bind_one(OBJECT, EXALTED_VAR)),
        None,
    );
    let pump = pump_until_end_of_turn(
        reference(bound(EXALTED_VAR)),
        PtValue::Int(1),
        PtValue::Int(1),
    );
    Ok(triggers(vec![triggered(a, 0, trigger, vec![pump])]))
}

// CR 702.130
// CR 702.130a
// CR 702.130b
/// AFFLICT N (CR 702.130), parameter `n` (required count, at least 1): TRIGGERED k0 on
/// `BECOMES_BLOCKED` (subject `{"ref":"SELF"}`, batch `ONE_OR_MORE`, CR 509.3c). Effect:
/// `LOSE_LIFE{player:{"ref":"DEFENDING_PLAYER"}, amount:{"LITERAL":N}}`. Each instance triggers
/// separately (CR 702.130b).
const AFFLICT: KeywordMacro = KeywordMacro {
    id: "AFFLICT",
    name: "Afflict",
    cr_ref: "702.130",
    cr_rules: &["702.130a", "702.130b"],
    params: N_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_afflict,
};

/// CR 702.130a.
fn expand_afflict(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let lose = Instruction::LoseLife {
        player: defending_player(),
        amount: literal(n),
    };
    Ok(triggers(vec![triggered(
        a,
        0,
        becomes_blocked(None),
        vec![lose],
    )]))
}

// CR 702.39
// CR 702.39a
// CR 702.39b
/// PROVOKE (CR 702.39): TRIGGERED k0 on `ATTACKS` (subject `{"ref":"SELF"}`, CR 508.2a),
/// `optional: true` ("you may"), target slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],
/// "op":"AND","conditions":[IS_CREATURE, CONTROLLED_BY {"ref":"DEFENDING_PLAYER"}]}`. Effect:
/// `CREATE_CONTINUOUS_EFFECT{effects:[RULE BLOCK_REQUIREMENT {"blockers":{"ref":"TARGET",
/// "slot":0},"attackers":{"ref":"SELF"}}], duration: UNTIL_END_OF_COMBAT}` (it blocks this
/// creature this combat if able; read by the block solver) then
/// `TAP_OR_UNTAP{objects:{"ref":"TARGET","slot":0}, action: UNTAP}`. Each instance triggers
/// separately (CR 702.39b).
///
const PROVOKE: KeywordMacro = KeywordMacro {
    id: "PROVOKE",
    name: "Provoke",
    cr_ref: "702.39",
    cr_rules: &["702.39a", "702.39b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_provoke,
};

/// CR 702.39a.
fn expand_provoke(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let target = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::ControlledBy {
            player: defending_player(),
        },
    ]));
    let requirement = rule(
        RuleKind::BlockRequirement,
        vec![
            (BLOCKERS, json(a, BLOCKERS, &target0())?),
            (ATTACKERS, json(a, ATTACKERS, &self_ref())?),
        ],
    );
    let must_block = Instruction::CreateContinuousEffect {
        effects: vec![StaticEffect::Rule(requirement)],
        duration: DurationAST::UntilEndOfCombat,
        lock_affected_set: None,
    };
    let untap = Instruction::TapOrUntap {
        objects: target0(),
        action: TapAction::Untap,
    };
    let mut provoke = triggered(a, 0, attacks(), vec![must_block, untap]);
    provoke.optional = Some(true);
    provoke.targets = Some(vec![TargetSlotAST {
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
        selector: target,
        min: 1,
        max: 1,
    }]);
    Ok(triggers(vec![provoke]))
}

// CR 702.134
// CR 702.134a
// CR 702.134b
/// MENTOR (CR 702.134): TRIGGERED k0 on `ATTACKS` (subject `{"ref":"SELF"}`, CR 508.2a), target
/// slot 0 (min 1, max 1) `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE,
/// ATTACKING, POWER LT {"ATTR":{"ref":"SELF","attr":"POWER"}}]}`. Effect:
/// `PUT_COUNTERS{objects:{"ref":"TARGET","slot":0}, kind:"+1/+1", count:{"LITERAL":1}}`. Each
/// instance triggers separately (CR 702.134b).
const MENTOR: KeywordMacro = KeywordMacro {
    id: "MENTOR",
    name: "Mentor",
    cr_ref: "702.134",
    cr_rules: &["702.134a", "702.134b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_mentor,
};

/// CR 702.134a.
fn expand_mentor(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let target = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Attacking,
        power_vs_self(Cmp::Lt),
    ]));
    let mut mentor = triggered(a, 0, attacks(), vec![one_plus_one_counter(target0())]);
    mentor.targets = Some(vec![TargetSlotAST {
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
        selector: target,
        min: 1,
        max: 1,
    }]);
    Ok(triggers(vec![mentor]))
}

// CR 702.149
// CR 702.149a
// CR 702.149b
/// TRAINING (CR 702.149): TRIGGERED k0 on `ATTACKS` with subject `{"op":"AND","conditions":
/// [{"pred":"SAME_AS","ref":"SELF"}, COMPARE GE (COUNT {"zones":["BATTLEFIELD"],"op":"AND",
/// "conditions":[IS_CREATURE, ATTACKING, NOT SAME_AS SELF, POWER GT {"ATTR":{"ref":"SELF",
/// "attr":"POWER"}}]}) 1]}`: this creature attacks and at least one other attacking creature has
/// greater power. The condition is part of the trigger event, checked when attackers are
/// declared (CR 508.2a), not an intervening "if". Effect: `PUT_COUNTERS{objects:{"ref":"SELF"},
/// kind:"+1/+1", count:{"LITERAL":1}}`. Each instance triggers separately (CR 702.149b).
const TRAINING: KeywordMacro = KeywordMacro {
    id: "TRAINING",
    name: "Training",
    cr_ref: "702.149",
    cr_rules: &["702.149a", "702.149b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_training,
};

/// CR 702.149a.
fn expand_training(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let (trigger, effect) = training();
    Ok(triggers(vec![triggered(a, 0, trigger, effect)]))
}

/// Whether `t` is an ability of the keyword training (CR 702.149).
pub(crate) fn is_training(t: &TriggeredAbilityAST) -> bool {
    let (trigger, effect) = training();
    t.trigger == trigger && t.effect == effect
}

fn training() -> (Trigger, Vec<Instruction>) {
    let bigger_other_attacker = on_battlefield(PredicateAST::And(vec![
        PredicateAST::IsCreature,
        PredicateAST::Attacking,
        PredicateAST::Not(Box::new(PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        })),
        power_vs_self(Cmp::Gt),
    ]));
    let subject = filter(PredicateAST::And(vec![
        PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        },
        PredicateAST::Compare {
            cmp: Cmp::Ge,
            lhs: Box::new(ValueExpressionAST::Count(Box::new(bigger_other_attacker))),
            rhs: Box::new(literal(1)),
        },
    ]));
    let trigger = event(EventKind::Attacks, subject, None, None, None);
    (trigger, vec![one_plus_one_counter(self_ref())])
}
