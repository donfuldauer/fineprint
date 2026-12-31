// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The triggered and static keyword macros (REQ-DSL-014, SRS 14.7): affinity, annihilator,
//! cascade, changeling, devoid, evolve, increment, infect, modular, persist, prowess, storm,
//! toxic, undying and wither. Each expands into generic nodes only: TRIGGERED abilities, STATIC
//! abilities with a `COST_REDUCTION` RULE or a CHAR characteristic-defining effect, a REPLACEMENT
//! for "enters with" counters, or (wither, infect, toxic) the damage-result [`KeywordFacts`]
//! `wither`, `infect` and `toxic` with no ability. Expansion shapes, parameter keys and the seam
//! gaps are listed in `docs/DECISIONS.md`, "#74 FP-072 — Triggered and static keyword macros".
//!
//! # Conventions of the generated nodes
//!
//! - "When you cast this spell" is `CAST` with subject `{"ref":"SELF"}` (CR 601.2i: it triggers
//!   when the spell becomes cast). "Whenever you cast a ... spell" is `CAST` with a filter
//!   subject `CONTROLLED_BY {"ref":"CONTROLLER"}`.
//! - "When this permanent is put into a graveyard from the battlefield" is `DIES` with subject
//!   `{"ref":"SELF"}`; it looks back in time (CR 603.10a), so "it had no ... counters" and "for
//!   each +1/+1 counter on this permanent" read `{"ref":"SOURCE_LKI"}` (the source as it last
//!   existed).
//! - A pump is `CREATE_CONTINUOUS_EFFECT` with one CHAR layer 7c `MODIFY_PT` part and duration
//!   `UNTIL_END_OF_TURN`, as in the combat family.
//! - Counts `N` come from the `n` parameter only (an integer from 1 to 2^53 - 1).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, Affected, CharacteristicEffect, EventKind, EventMatcher, EventSubject, FilterValue,
    Layer, Modification, PtValue, ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind,
    RuleModification, StaticAbilityAST, StaticEffect, TargetSlotAST, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::effect::{DurationAST, Instruction, Position};
use fineprint_dsl::expr::{
    Cmp, Direction, HistoryQuery, MathOp, ObjectAttr, ObjectSelectorAST, OrderKey, Ordering,
    PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter, ValueExpressionAST, WordRef,
    Zone,
};
use serde::Serialize;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};

/// The triggered and static keyword ids, ascending (REQ-DSL-014).
pub const TRIGGER_IDS: &[&str] = &[
    AFFINITY.id,
    ANNIHILATOR.id,
    CASCADE.id,
    CHANGELING.id,
    DEVOID.id,
    EVOLVE.id,
    INCREMENT.id,
    INFECT.id,
    MODULAR.id,
    PERSIST.id,
    PROWESS.id,
    STORM.id,
    TOXIC.id,
    UNDYING.id,
    WITHER.id,
];

/// Registers the fifteen triggered and static macros (REQ-DSL-014) on `r`; it composes with the
/// other families in any order (no family shares an id with it).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_triggers(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        AFFINITY,
        ANNIHILATOR,
        CASCADE,
        CHANGELING,
        DEVOID,
        EVOLVE,
        INCREMENT,
        INFECT,
        MODULAR,
        PERSIST,
        PROWESS,
        STORM,
        TOXIC,
        UNDYING,
        WITHER,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter, key, counter and variable names
// ---------------------------------------------------------------------------------------------

/// The count parameter of annihilator, modular and toxic.
const N: &str = "n";
/// The affinity parameter: the "[text]" of CR 702.41a, one `ObjectSelectorAST`.
const QUALITY: &str = "quality";
/// The RULE param naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE param naming the objects the rule is about.
const OBJECTS: &str = "objects";
/// The COST_REDUCTION param: the generic mana the reduction takes off (as in HARMONIZE, #72).
const GENERIC_AMOUNT: &str = "genericAmount";
/// The RULE param: the zones in which the rule applies to its object.
const FUNCTIONS_IN: &str = "functionsIn";
/// The reserved event field naming the event's subject object (trigger detection's bindings).
const OBJECT: &str = "object";
/// The variable the evolve trigger binds the entering creature to.
const EVOLVE_VAR: &str = "$evolveCreature";
/// The variable the increment trigger binds the cast spell to.
const INCREMENT_VAR: &str = "$incrementSpell";
/// The memory key under which the cascade resolver records the cards it exiled.
const CASCADE_EXILED_KEY: &str = "cascade.exiled";
/// The +1/+1 counter kind.
const PLUS_ONE: &str = "+1/+1";
/// The -1/-1 counter kind.
const MINUS_ONE: &str = "-1/-1";
/// The `op` of the changeling layer 4 modification: "this object is every creature type".
const ALL_CREATURE_TYPES_OP: &str = "ADD_ALL_CREATURE_TYPES";
/// The `op` of the devoid layer 5 modification: the colors become exactly `colors`.
const SET_COLORS_OP: &str = "SET_COLORS";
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

/// The one required `quality` parameter.
const QUALITY_PARAM: &[ParamSpec] = &[ParamSpec {
    name: QUALITY,
    kind: ParamKind::Quality,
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

/// A filter selector over `zones` (if any) and `predicate`.
fn filter_in(zones: Option<Vec<Zone>>, predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// A filter selector over `predicate` (no zones, count or ordering).
fn filter(predicate: PredicateAST) -> ObjectSelectorAST {
    filter_in(None, predicate)
}

/// A filter selector over the battlefield with `predicate`.
fn on_battlefield(predicate: PredicateAST) -> ObjectSelectorAST {
    filter_in(Some(vec![Zone::Battlefield]), predicate)
}

/// `HAS_CARD_TYPE value`.
fn has_card_type(value: &str) -> PredicateAST {
    PredicateAST::HasCardType {
        value: WordRef::Name(value.to_owned()),
    }
}

/// `{"LITERAL": n}`.
const fn literal(n: i64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(n)
}

/// `{"ATTR":{ref members..., "attr": attr}}`.
const fn attr(reference: ReferenceAST, attr: ObjectAttr) -> ValueExpressionAST {
    ValueExpressionAST::Attr { reference, attr }
}

/// `{"pred":"COMPARE","cmp": cmp,"lhs": lhs,"rhs": rhs}`.
fn compare(cmp: Cmp, lhs: ValueExpressionAST, rhs: ValueExpressionAST) -> PredicateAST {
    PredicateAST::Compare {
        cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

/// "This object (SELF) is a creature", as a predicate that holds whatever it is evaluated on:
/// `COMPARE GE (COUNT {"zones":["BATTLEFIELD"],"op":"AND","conditions":[SAME_AS SELF,
/// IS_CREATURE]}) 1`.
fn self_is_creature() -> PredicateAST {
    compare(
        Cmp::Ge,
        ValueExpressionAST::Count(Box::new(on_battlefield(PredicateAST::And(vec![
            PredicateAST::SameAs {
                reference: ReferenceAST::SelfRef,
            },
            PredicateAST::IsCreature,
        ])))),
        literal(1),
    )
}

/// "This permanent as it last existed had no `kind` counters" (CR 603.10a: the trigger looks
/// back in time): `COMPARE EQ {"ATTR":{"ref":"SOURCE_LKI","attr":{"COUNTERS": kind}}} 0`.
fn had_no_counters(kind: &str) -> PredicateAST {
    compare(
        Cmp::Eq,
        attr(
            ReferenceAST::SourceLki,
            ObjectAttr::Counters(kind.to_owned()),
        ),
        literal(0),
    )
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

/// An EVENT trigger on `kind` with `subject`, and optionally `bind`.
fn event(
    kind: EventKind,
    subject: ObjectSelectorAST,
    bind: Option<BTreeMap<String, String>>,
) -> Trigger {
    Trigger::Event(EventMatcher {
        kind,
        subject: Some(EventSubject::Object(subject)),
        filters: None,
        bind,
        batch: None,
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

/// An expansion of the given abilities, with default facts.
fn abilities(abilities: Vec<AbilityAST>) -> Expansion {
    Expansion {
        abilities,
        facts: KeywordFacts::default(),
    }
}

/// An expansion of one TRIGGERED ability.
fn one_trigger(t: TriggeredAbilityAST) -> Expansion {
    abilities(vec![AbilityAST::Triggered(t)])
}

/// An expansion of only `facts` (no ability), as DEATHTOUCH (#70).
fn facts_only(facts: KeywordFacts) -> Expansion {
    Expansion {
        abilities: Vec::new(),
        facts,
    }
}

/// The STATIC ability k0 with one CHAR characteristic-defining effect on SELF in `layer`
/// (CR 604.3; CR 613.3: applied first within its layer).
fn self_cda(a: &KeywordArgs<'_>, layer: Layer, modification: Modification) -> Expansion {
    abilities(vec![AbilityAST::Static(StaticAbilityAST {
        base: a.base(0),
        effects: vec![StaticEffect::Char(CharacteristicEffect {
            layer,
            affected: Affected::Selector(self_ref()),
            modification,
            is_cda: Some(true),
        })],
    })])
}

/// A `CREATE_CONTINUOUS_EFFECT` giving `affected` +`power`/+`toughness` until end of turn: one
/// CHAR part in layer 7c (`MODIFY_PT`), values read once when the effect is created.
fn pump_until_end_of_turn(affected: ObjectSelectorAST, power: i64, toughness: i64) -> Instruction {
    let mut modification = Modification::new("MODIFY_PT");
    modification.power = Some(PtValue::Int(power));
    modification.toughness = Some(PtValue::Int(toughness));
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

/// "Copy this spell `times` times; you may choose new targets for the copies" (CR 707.10,
/// 707.10c): `REPEAT{times, body:[COPY_SPELL_OR_ABILITY{objects:{"ref":"SELF"},
/// newTargets:true}]}`. Shared by every "copy it for each ..." keyword (storm, CR 702.40a;
/// reusable by gravestorm).
pub(super) fn copy_self_times(times: ValueExpressionAST) -> Instruction {
    Instruction::Repeat {
        with_x: None,
        times,
        body: vec![Instruction::CopySpellOrAbility {
            grants: None,
            for_each_target: None,
            objects: self_ref(),
            new_targets: Some(true),
            copier: None,
            except: None,
        }],
    }
}

/// The "when this permanent is put into a graveyard from the battlefield" trigger (CR 603.10a:
/// it looks back in time).
fn dies() -> Trigger {
    event(EventKind::Dies, self_ref(), None)
}

/// "Return it to the battlefield under its owner's control with a `kind` counter on it":
/// `MOVE{objects:{"ref":"SELF"}, toZone: BATTLEFIELD, underControlOf:{"ref":"OWNER"}}` then
/// `PUT_COUNTERS{objects:{"ref":"SELF"}, kind, count:{"LITERAL":1}}` (GAP: the DSL's MOVE has
/// no "with counters" member; the resolver applies the counter as the card enters).
fn return_with_counter(kind: &str) -> Vec<Instruction> {
    vec![
        Instruction::Move {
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
            transformed: None,
            choice: None,
        },
        put_counters(self_ref(), kind, literal(1)),
    ]
}

/// The persist and undying trigger (CR 702.79a, 702.93a): `DIES` of SELF, intervening if
/// (CR 603.4) it had no `kind` counters, effect: return it with a `kind` counter.
fn return_unless_counter(a: &KeywordArgs<'_>, kind: &str) -> Expansion {
    let mut t = triggered(a, 0, dies(), return_with_counter(kind));
    t.intervening_if = Some(had_no_counters(kind));
    one_trigger(t)
}

// ---------------------------------------------------------------------------------------------
// Cast triggers
// ---------------------------------------------------------------------------------------------

// CR 702.40
// CR 702.40a
// CR 702.40b
/// STORM (CR 702.40): TRIGGERED k0 on `CAST` (subject `{"ref":"SELF"}`, CR 601.2i), no
/// intervening if, not optional. Effect: [`copy_self_times`] with `times` = `{"MATH":{"op":
/// "SUB","lhs":{"HISTORY":{"SPELLS_CAST_THIS_TURN":{}}},"rhs":{"LITERAL":1}}}` (every spell cast
/// this turn by any player, minus this one; copies are not cast, CR 707.10). Each instance
/// triggers separately (CR 702.40b).
const STORM: KeywordMacro = KeywordMacro {
    id: "STORM",
    name: "Storm",
    cr_ref: "702.40",
    cr_rules: &["702.40a", "702.40b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_storm,
};

/// CR 702.40a: "copy it for each other spell that was cast before it this turn".
fn expand_storm(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 601.2i: this spell is already cast (and counted) when the trigger is created; CR 707.10:
    // copies are not cast, so the history count excludes them.
    let others_before = ValueExpressionAST::Math {
        op: MathOp::Sub,
        lhs: Box::new(ValueExpressionAST::History(Box::new(
            HistoryQuery::SpellsCastThisTurn {
                player: None,
                condition: None,
            },
        ))),
        rhs: Box::new(literal(1)),
    };
    let cast = event(EventKind::Cast, self_ref(), None);
    Ok(one_trigger(triggered(
        a,
        0,
        cast,
        vec![copy_self_times(others_before)],
    )))
}

// CR 702.85
// CR 702.85a
// CR 702.85b
// CR 702.85c
/// CASCADE (CR 702.85): TRIGGERED k0 on `CAST` (subject `{"ref":"SELF"}`, CR 601.2i), no
/// intervening if, not optional (the "may" is in the effect). Effect, in order, with
/// `LT_THIS` = `MANA_VALUE LT {"ATTR":{"ref":"SOURCE_LKI","attr":"MANA_VALUE"}}` (this spell's
/// mana value as it is on the stack, X as announced, CR 202.3e) and `EXILED` =
/// `SAME_AS {"ref":"REMEMBERED","key":"cascade.exiled"}`:
/// 1. `EXILE_UNTIL{objects:{"zones":["LIBRARY"],"count":{"LITERAL":1},"ordering":{"by":
///    "ZONE_POSITION","direction":"ASC"},"op":"AND","conditions":[OWNED_BY CONTROLLER, NOT
///    IS_LAND, LT_THIS]}, duration: PERMANENT}`: exile from the top until that card is exiled;
/// 2. `CAST_FROM{objects:{"zones":["EXILE"],"op":"AND","conditions":[EXILED, NOT IS_LAND,
///    LT_THIS]}, withoutPaying:true}`: you may cast it without paying its mana cost
///    (CR 608.2g), the resulting spell's mana value strictly less;
/// 3. `MOVE{objects:{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":
///    "cascade.exiled"}, toZone: LIBRARY, position: BOTTOM}`: the rest on the bottom (random
///    order, CR 702.85a).
///
/// Each instance triggers separately (CR 702.85c).
const CASCADE: KeywordMacro = KeywordMacro {
    id: "CASCADE",
    name: "Cascade",
    cr_ref: "702.85",
    cr_rules: &["702.85a", "702.85b", "702.85c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_cascade,
};

/// CR 702.85a, 202.3e, 608.2g.
fn expand_cascade(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 202.3e: this spell's mana value on the stack (X as announced); last known information
    // if it has left the stack.
    let lt_this = || PredicateAST::ManaValue {
        cmp: Cmp::Lt,
        value: Box::new(attr(ReferenceAST::SourceLki, ObjectAttr::ManaValue)),
    };
    let nonland = || PredicateAST::Not(Box::new(PredicateAST::IsLand));
    let exiled = || PredicateAST::SameAs {
        reference: ReferenceAST::Remembered {
            key: CASCADE_EXILED_KEY.to_owned(),
        },
    };
    // CR 702.85a: "exile cards from the top of your library until you exile a nonland card whose
    // mana value is less than this spell's mana value".
    let hit = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Library]),
        count: Some(Box::new(literal(1))),
        ordering: Some(Ordering {
            by: OrderKey::ZonePosition,
            direction: Direction::Asc,
        }),
        predicate: Some(Box::new(PredicateAST::And(vec![
            PredicateAST::OwnedBy {
                player: controller(),
            },
            nonland(),
            lt_this(),
        ]))),
    });
    let exile = Instruction::ExileUntil {
        objects: hit,
        duration: DurationAST::Permanent,
        face_down: None,
        host: None,
    };
    // CR 702.85a, 608.2g: "You may cast that card without paying its mana cost if the resulting
    // spell's mana value is less than this spell's mana value."
    let cast = Instruction::CastFrom {
        caster: None,
        max_spells: None,
        max_mana_value: None,
        offer: None,
        spell_filter: None,
        exile_on_graveyard: None,
        spend_as: None,
        lands: None,
        objects: filter_in(
            Some(vec![Zone::Exile]),
            PredicateAST::And(vec![exiled(), nonland(), lt_this()]),
        ),
        without_paying: Some(true),
        alt_cost: None,
        alt_cost_keyword: None,
        additional_cost: None,
        transformed: None,
    };
    // CR 702.85a: "Then put all cards exiled this way that weren't cast on the bottom of your
    // library in a random order."
    let rest = Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects: filter_in(Some(vec![Zone::Exile]), exiled()),
        to_zone: Zone::Library,
        position: Some(Position::Bottom),
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    };
    let trigger = event(EventKind::Cast, self_ref(), None);
    Ok(one_trigger(triggered(
        a,
        0,
        trigger,
        vec![exile, cast, rest],
    )))
}

// CR 702.108
// CR 702.108a
// CR 702.108b
/// PROWESS (CR 702.108): TRIGGERED k0 on `CAST` with subject `{"op":"AND","conditions":[{"op":
/// "NOT","condition":IS_CREATURE}, CONTROLLED_BY {"ref":"CONTROLLER"}]}` ("a noncreature spell
/// you cast"; an artifact creature spell is a creature spell). Effect: this creature gets +1/+1
/// until end of turn. Each instance triggers separately (CR 702.108b).
const PROWESS: KeywordMacro = KeywordMacro {
    id: "PROWESS",
    name: "Prowess",
    cr_ref: "702.108",
    cr_rules: &["702.108a", "702.108b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_prowess,
};

/// CR 702.108a.
fn expand_prowess(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let noncreature_yours = filter(PredicateAST::And(vec![
        PredicateAST::Not(Box::new(PredicateAST::IsCreature)),
        yours(),
    ]));
    let trigger = event(EventKind::Cast, noncreature_yours, None);
    Ok(one_trigger(triggered(
        a,
        0,
        trigger,
        vec![pump_until_end_of_turn(self_ref(), 1, 1)],
    )))
}

// CR 702.191
// CR 702.191a
// CR 702.191b
/// INCREMENT (CR 702.191; SRS 14.7 row): TRIGGERED k0 on `CAST` with subject `CONTROLLED_BY
/// {"ref":"CONTROLLER"}` (a spell you cast, any type), bind `{"object":"$incrementSpell"}`;
/// intervening if (CR 603.4) `{"op":"AND","conditions":[SELF is a creature, {"op":"OR",
/// "conditions":[COMPARE GT SPENT {"ATTR":{"ref":"SELF","attr":"POWER"}}, COMPARE GT SPENT
/// {"ATTR":{"ref":"SELF","attr":"TOUGHNESS"}}]}]}` with SPENT = `{"HISTORY":
/// {"MANA_SPENT_TO_CAST":{"ref":"BOUND","var":"$incrementSpell"}}}`. Effect: one +1/+1 counter on
/// SELF. Each instance triggers separately (CR 702.191b).
const INCREMENT: KeywordMacro = KeywordMacro {
    id: "INCREMENT",
    name: "Increment",
    cr_ref: "702.191",
    cr_rules: &["702.191a", "702.191b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_increment,
};

/// CR 702.191a, 603.4.
fn expand_increment(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let spent = || {
        ValueExpressionAST::History(Box::new(HistoryQuery::ManaSpentToCast {
            reference: bound(INCREMENT_VAR),
            color: None,
            source: None,
        }))
    };
    let condition = PredicateAST::And(vec![
        self_is_creature(),
        PredicateAST::Or(vec![
            compare(
                Cmp::Gt,
                spent(),
                attr(ReferenceAST::SelfRef, ObjectAttr::Power),
            ),
            compare(
                Cmp::Gt,
                spent(),
                attr(ReferenceAST::SelfRef, ObjectAttr::Toughness),
            ),
        ]),
    ]);
    let trigger = event(
        EventKind::Cast,
        filter(yours()),
        Some(bind_one(OBJECT, INCREMENT_VAR)),
    );
    let mut t = triggered(
        a,
        0,
        trigger,
        vec![put_counters(self_ref(), PLUS_ONE, literal(1))],
    );
    t.intervening_if = Some(condition);
    Ok(one_trigger(t))
}

// ---------------------------------------------------------------------------------------------
// Battlefield triggers
// ---------------------------------------------------------------------------------------------

// CR 702.86
// CR 702.86a
// CR 702.86b
/// ANNIHILATOR N (CR 702.86), parameter `n` (required count, at least 1): TRIGGERED k0 on
/// `ATTACKS` (subject `{"ref":"SELF"}`). Effect: `SACRIFICE{player:{"ref":"DEFENDING_PLAYER"},
/// selector:{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_PERMANENT, CONTROLLED_BY
/// {"ref":"DEFENDING_PLAYER"}]}, count:{"LITERAL":N}}`. Each instance triggers separately
/// (CR 702.86b).
const ANNIHILATOR: KeywordMacro = KeywordMacro {
    id: "ANNIHILATOR",
    name: "Annihilator",
    cr_ref: "702.86",
    cr_rules: &["702.86a", "702.86b"],
    params: N_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_annihilator,
};

/// CR 702.86a.
fn expand_annihilator(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let defending = || PlayerSelectorAST::Ref(ReferenceAST::DefendingPlayer);
    let sacrifice = Instruction::Sacrifice {
        player: defending(),
        selector: on_battlefield(PredicateAST::And(vec![
            PredicateAST::IsPermanent,
            PredicateAST::ControlledBy {
                player: defending(),
            },
        ])),
        count: literal(n),
        choice: None,
    };
    let attacks = event(EventKind::Attacks, self_ref(), None);
    Ok(one_trigger(triggered(a, 0, attacks, vec![sacrifice])))
}

// CR 702.100
// CR 702.100a
// CR 702.100b
// CR 702.100c
// CR 702.100d
/// EVOLVE (CR 702.100): TRIGGERED k0 on `ENTERS` with subject `{"op":"AND","conditions":
/// [IS_CREATURE, CONTROLLED_BY {"ref":"CONTROLLER"}]}` ("a creature you control", CR 603.6a),
/// bind `{"object":"$evolveCreature"}`; intervening if (CR 603.4) `{"op":"OR","conditions":
/// [COMPARE GT {"ATTR":{"ref":"BOUND","var":"$evolveCreature","attr":"POWER"}} {"ATTR":{"ref":
/// "SELF","attr":"POWER"}}, the same with TOUGHNESS]}`. Effect: one +1/+1 counter on SELF (it
/// evolves, CR 702.100b). Each instance triggers separately (CR 702.100d).
const EVOLVE: KeywordMacro = KeywordMacro {
    id: "EVOLVE",
    name: "Evolve",
    cr_ref: "702.100",
    cr_rules: &["702.100a", "702.100b", "702.100c", "702.100d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_evolve,
};

/// CR 702.100a, 603.4, 603.6a.
fn expand_evolve(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let (trigger, effect, condition) = evolving();
    let mut t = triggered(a, 0, trigger, effect);
    t.intervening_if = Some(condition);
    Ok(one_trigger(t))
}

/// Whether `t` is the ability that evolve stands for.
pub(crate) fn is_evolve(t: &TriggeredAbilityAST) -> bool {
    let (trigger, effect, condition) = evolving();
    t.trigger == trigger && t.effect == effect && t.intervening_if.as_ref() == Some(&condition)
}

fn evolving() -> (Trigger, Vec<Instruction>, PredicateAST) {
    let creature_yours = filter(PredicateAST::And(vec![PredicateAST::IsCreature, yours()]));
    let trigger = event(
        EventKind::Enters,
        creature_yours,
        Some(bind_one(OBJECT, EVOLVE_VAR)),
    );
    let greater = |a: ObjectAttr| {
        compare(
            Cmp::Gt,
            attr(bound(EVOLVE_VAR), a.clone()),
            attr(ReferenceAST::SelfRef, a),
        )
    };
    let condition = PredicateAST::Or(vec![
        greater(ObjectAttr::Power),
        greater(ObjectAttr::Toughness),
    ]);
    let effect = vec![put_counters(self_ref(), PLUS_ONE, literal(1))];
    (trigger, effect, condition)
}

// CR 702.43
// CR 702.43a
// CR 702.43b
/// MODULAR N (CR 702.43), parameter `n` (required count, at least 1): k0 REPLACEMENT "this
/// permanent enters with N +1/+1 counters on it" (CR 603.6d: a static ability, its effect part
/// of the event): match `{"event":"ENTERS","affected":{"ref":"SELF"}}`, `replaceWith
/// [MODIFY_EVENT {"counterKind":"+1/+1","counterCount":N}]` (the #72 "enters with" shape); k1
/// TRIGGERED on `DIES` (subject `{"ref":"SELF"}`, CR 603.10a), `optional: true`, target slot 0
/// (min 1, max 1) `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE,
/// HAS_CARD_TYPE Artifact]}`. Effect: `PUT_COUNTERS{objects:{"ref":"TARGET","slot":0},
/// kind:"+1/+1", count:{"ATTR":{"ref":"SOURCE_LKI","attr":{"COUNTERS":"+1/+1"}}}}`. Each
/// instance works separately (CR 702.43b).
const MODULAR: KeywordMacro = KeywordMacro {
    id: "MODULAR",
    name: "Modular",
    cr_ref: "702.43",
    cr_rules: &["702.43a", "702.43b"],
    params: N_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_modular,
};

/// CR 702.43a, 603.6d, 603.10a.
fn expand_modular(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    // CR 603.6d: "enters with" is a static ability whose effect is part of the entering event.
    let set = BTreeMap::from([
        (
            "counterKind".to_owned(),
            FilterValue::Name(PLUS_ONE.to_owned()),
        ),
        ("counterCount".to_owned(), FilterValue::Int(n)),
    ]);
    let enters_with = AbilityAST::Replacement(ReplacementAbilityAST {
        base: a.base(0),
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event: EventKind::Enters,
            filters: None,
            affected: EventSubject::Object(self_ref()),
        },
        replace_with: vec![ReplacementOp::ModifyEvent { set }],
        optional: None,
        overrides_614_5: None,
        shield: None,
    });
    // CR 603.10a: the counters are read from this permanent as it last existed.
    let lki_counters = attr(
        ReferenceAST::SourceLki,
        ObjectAttr::Counters(PLUS_ONE.to_owned()),
    );
    let mut moves = triggered(
        a,
        1,
        dies(),
        vec![put_counters(target0(), PLUS_ONE, lki_counters)],
    );
    moves.optional = Some(true);
    moves.targets = Some(vec![TargetSlotAST {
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
            has_card_type("Artifact"),
        ])),
        min: 1,
        max: 1,
    }]);
    Ok(abilities(vec![enters_with, AbilityAST::Triggered(moves)]))
}

// CR 702.79
// CR 702.79a
/// PERSIST (CR 702.79): TRIGGERED k0 on `DIES` (subject `{"ref":"SELF"}`, CR 603.10a), not
/// optional; intervening if (CR 603.4) `COMPARE EQ {"ATTR":{"ref":"SOURCE_LKI","attr":
/// {"COUNTERS":"-1/-1"}}} {"LITERAL":0}`. Effect: `MOVE{objects:{"ref":"SELF"}, toZone:
/// BATTLEFIELD, underControlOf:{"ref":"OWNER"}}` then `PUT_COUNTERS{objects:{"ref":"SELF"},
/// kind:"-1/-1", count:{"LITERAL":1}}`. Independent (CR 113.2c).
const PERSIST: KeywordMacro = KeywordMacro {
    id: "PERSIST",
    name: "Persist",
    cr_ref: "702.79",
    cr_rules: &["702.79a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_persist,
};

/// CR 702.79a.
fn expand_persist(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(return_unless_counter(a, MINUS_ONE))
}

// CR 702.93
// CR 702.93a
/// UNDYING (CR 702.93): as PERSIST with `"+1/+1"` in place of `"-1/-1"` in both the intervening
/// if and the effect. Independent (CR 113.2c).
const UNDYING: KeywordMacro = KeywordMacro {
    id: "UNDYING",
    name: "Undying",
    cr_ref: "702.93",
    cr_rules: &["702.93a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_undying,
};

/// CR 702.93a.
fn expand_undying(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(return_unless_counter(a, PLUS_ONE))
}

// ---------------------------------------------------------------------------------------------
// Static abilities
// ---------------------------------------------------------------------------------------------

// CR 702.41
// CR 702.41a
// CR 702.41b
/// AFFINITY FOR [quality] (CR 702.41), parameter `quality` (required, one `ObjectSelectorAST`):
/// STATIC k0 with one RULE `COST_REDUCTION` (no `cost` member) with params `keyword`
/// `"AFFINITY"`, `objects` `{"ref":"SELF"}`, `functionsIn` `["STACK"]` (it functions while the
/// spell is on the stack), `quality` (the selector as given) and `genericAmount`
/// `{"COUNT": Q}`, `Q` the quality restricted to what you control (CR 601.2f: {1} less for each).
/// Each instance applies (CR 702.41b): the reductions add.
const AFFINITY: KeywordMacro = KeywordMacro {
    id: "AFFINITY",
    name: "Affinity",
    cr_ref: "702.41",
    cr_rules: &["702.41a", "702.41b"],
    params: QUALITY_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_affinity,
};

/// "Each [quality] you control": the quality selector with `CONTROLLED_BY {"ref":"CONTROLLER"}`
/// added (a filter keeps its zones, default `["BATTLEFIELD"]`, its count and its ordering; a
/// reference `r` becomes `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[SAME_AS r,
/// CONTROLLED_BY CONTROLLER]}`).
fn controlled_by_you(quality: &ObjectSelectorAST) -> ObjectSelectorAST {
    match quality {
        ObjectSelectorAST::Ref(r) => on_battlefield(PredicateAST::And(vec![
            PredicateAST::SameAs {
                reference: r.clone(),
            },
            yours(),
        ])),
        ObjectSelectorAST::Filter(f) => ObjectSelectorAST::Filter(SelectorFilter {
            zones: Some(f.zones.clone().unwrap_or_else(|| vec![Zone::Battlefield])),
            count: f.count.clone(),
            ordering: f.ordering,
            predicate: Some(Box::new(match &f.predicate {
                Some(p) => PredicateAST::And(vec![(**p).clone(), yours()]),
                None => yours(),
            })),
        }),
    }
}

/// CR 702.41a, 601.2f.
fn expand_affinity(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let quality = a.selector(QUALITY)?.ok_or_else(|| a.missing(QUALITY))?;
    // CR 702.41a: "This spell costs {1} less to cast for each [text] you control."
    let amount = ValueExpressionAST::Count(Box::new(controlled_by_you(&quality)));
    let mut m = RuleModification::new(RuleKind::CostReduction);
    let params = [
        (KEYWORD, Value::String(a.keyword().to_owned())),
        (OBJECTS, json(a, OBJECTS, &self_ref())?),
        (FUNCTIONS_IN, json(a, FUNCTIONS_IN, &[Zone::Stack])?),
        (QUALITY, json(a, QUALITY, &quality)?),
        (GENERIC_AMOUNT, json(a, QUALITY, &amount)?),
    ];
    for (k, v) in params {
        m.params.insert(k.to_owned(), v);
    }
    Ok(abilities(vec![AbilityAST::Static(StaticAbilityAST {
        base: a.base(0),
        effects: vec![StaticEffect::Rule(m)],
    })]))
}

// CR 702.73
// CR 702.73a
/// CHANGELING (CR 702.73): STATIC k0 with one CHAR effect, layer `4` (CR 613.1d), affected
/// `{"ref":"SELF"}`, modification `{"op":"ADD_ALL_CREATURE_TYPES"}`, `isCDA: true` (CR 604.3,
/// 613.3). Independent (CR 113.2c).
const CHANGELING: KeywordMacro = KeywordMacro {
    id: "CHANGELING",
    name: "Changeling",
    cr_ref: "702.73",
    cr_rules: &["702.73a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_changeling,
};

/// CR 702.73a: "This object is every creature type"; a characteristic-defining ability
/// (CR 604.3) applied first in layer 4 (CR 613.3, 613.1d).
fn expand_changeling(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(self_cda(
        a,
        Layer::L4,
        Modification::new(ALL_CREATURE_TYPES_OP),
    ))
}

// CR 702.114
// CR 702.114a
/// DEVOID (CR 702.114): STATIC k0 with one CHAR effect, layer `5` (CR 613.1e), affected
/// `{"ref":"SELF"}`, modification `{"op":"SET_COLORS","colors":[]}`, `isCDA: true` (CR 604.3,
/// 613.3). Independent (CR 113.2c).
const DEVOID: KeywordMacro = KeywordMacro {
    id: "DEVOID",
    name: "Devoid",
    cr_ref: "702.114",
    cr_rules: &["702.114a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_devoid,
};

/// CR 702.114a: "This object is colorless"; a characteristic-defining ability (CR 604.3)
/// applied first in layer 5 (CR 613.3, 613.1e).
fn expand_devoid(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut colorless = Modification::new(SET_COLORS_OP);
    colorless
        .params
        .insert("colors".to_owned(), Value::Array(Vec::new()));
    Ok(self_cda(a, Layer::L5, colorless))
}

// CR 702.80
// CR 702.80a
// CR 702.80b
// CR 702.80c
// CR 702.80d
/// WITHER (CR 702.80): the `wither` fact only, no ability (damage to a creature becomes -1/-1
/// counters, CR 120.3d; LKI and any zone, CR 702.80b, 702.80c). Redundant (CR 702.80d).
const WITHER: KeywordMacro = KeywordMacro {
    id: "WITHER",
    name: "Wither",
    cr_ref: "702.80",
    cr_rules: &["702.80a", "702.80b", "702.80c", "702.80d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_wither,
};

/// CR 702.80a: the wither fact.
fn expand_wither(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        wither: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.90
// CR 702.90a
// CR 702.90b
// CR 702.90c
// CR 702.90d
// CR 702.90e
// CR 702.90f
/// INFECT (CR 702.90): the `infect` fact only, no ability (damage to a player becomes poison
/// counters, CR 120.3b; to a creature, -1/-1 counters, CR 120.3d; LKI and any zone,
/// CR 702.90d, 702.90e). Redundant (CR 702.90f).
const INFECT: KeywordMacro = KeywordMacro {
    id: "INFECT",
    name: "Infect",
    cr_ref: "702.90",
    cr_rules: &[
        "702.90a", "702.90b", "702.90c", "702.90d", "702.90e", "702.90f",
    ],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_infect,
};

/// CR 702.90a: the infect fact.
fn expand_infect(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        infect: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.164
// CR 702.164a
// CR 702.164b
// CR 702.164c
/// TOXIC N (CR 702.164), parameter `n` (required count, at least 1): the `toxic` fact `N` only,
/// no ability (combat damage to a player also gives that many poison counters, CR 120.3g). Each
/// instance adds: the facts merge to the total toxic value (CR 702.164b).
const TOXIC: KeywordMacro = KeywordMacro {
    id: "TOXIC",
    name: "Toxic",
    cr_ref: "702.164",
    cr_rules: &["702.164a", "702.164b", "702.164c"],
    params: N_PARAM,
    multiplicity: Multiplicity::Independent,
    expand: expand_toxic,
};

/// CR 702.164a, 702.164b.
fn expand_toxic(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let n = count_n(a)?;
    let toxic = u64::try_from(n).map_err(|e| a.bad(N, e.to_string()))?;
    Ok(facts_only(KeywordFacts {
        toxic,
        ..KeywordFacts::default()
    }))
}
