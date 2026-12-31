// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared pieces of the ability schema (REQ-DSL-005, REQ-DSL-010): opaque JSON
//! values, flat parameter maps, target slots and mode
//! sets, plus the small validity helpers the other submodules reuse.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::{Map, Value};

use crate::canonical::MAX_DEPTH;
use crate::effect::Instruction;
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, array_of, check_free_str, check_int,
    deserialize_via_from_json, free_str, is_noncharacter, ser_check, u32_of,
};
use crate::expr::{ObjectSelectorAST, PredicateAST};

/// Validity of an opaque JSON value (the brief's OPAQUE rule): no `null` anywhere, integers only
/// and within ±(2^53 − 1), no noncharacter in any string or member name, and nesting within
/// [`MAX_DEPTH`] counting from `depth` (the depth of the container holding `v`).
pub(crate) fn check_opaque(v: &Value, depth: usize, what: &str) -> JResult<()> {
    match v {
        Value::Null => Err(format!("{what} must not contain null")),
        Value::Bool(_) => Ok(()),
        Value::Number(n) => match n.as_i64() {
            Some(i) => check_int(i, what),
            None => Err(format!("{what} holds a non-integer or unsafe number {n}")),
        },
        Value::String(s) => check_chars(s, what),
        Value::Array(items) => {
            check_depth(depth, what)?;
            items
                .iter()
                .try_for_each(|i| check_opaque(i, depth + 1, what))
        }
        Value::Object(map) => {
            check_depth(depth, what)?;
            map.iter().try_for_each(|(k, i)| {
                check_chars(k, what)?;
                check_opaque(i, depth + 1, what)
            })
        }
    }
}

/// Fails when a container at `depth` would exceed [`MAX_DEPTH`].
fn check_depth(depth: usize, what: &str) -> JResult<()> {
    if depth > MAX_DEPTH {
        Err(format!(
            "{what} is nested deeper than {MAX_DEPTH} arrays and objects"
        ))
    } else {
        Ok(())
    }
}

/// Rejects a string holding a noncharacter.
fn check_chars(s: &str, what: &str) -> JResult<()> {
    if s.chars().any(is_noncharacter) {
        Err(format!(
            "{what}: string {s:?} contains a Unicode noncharacter"
        ))
    } else {
        Ok(())
    }
}

/// Rule E5 (REQ-DSL-006, SRS §14.4.1 "Look-back flag (§8.2)"): the engine derives the look-back
/// flag from kind and filters (603.10a–g), so no definition may name one. A key is refused when
/// its lower-cased form with every `_` and `-` removed starts with `lookback`.
pub(crate) fn check_no_lookback(key: &str, what: &str) -> JResult<()> {
    let folded: String = key
        .to_lowercase()
        .chars()
        .filter(|c| *c != '_' && *c != '-')
        .collect();
    if folded.starts_with("lookback") {
        Err(format!(
            "{what} key {key:?} would set a look-back flag, which the engine derives \
             (603.10a-g) and a definition must not set"
        ))
    } else {
        Ok(())
    }
}

/// Validity of an operation or keyword name: `[A-Z][A-Z0-9_]*`.
pub(crate) fn check_upper_name(s: &str, what: &str) -> JResult<()> {
    let mut bytes = s.bytes();
    let ok = bytes.next().is_some_and(|b| b.is_ascii_uppercase())
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(format!("{what} {s:?} must match [A-Z][A-Z0-9_]*"))
    }
}

/// Validity of one flat parameter: a non-empty name that is not reserved, and an opaque value.
/// Rule E5 does not apply here: flat parameters are opaque by contract (docs/DECISIONS.md,
/// "#13 FP-012 — Rule E5 covers filters and bind keys only").
pub(crate) fn check_param(key: &str, value: &Value, reserved: &[&str], what: &str) -> JResult<()> {
    check_free_str(key, what)?;
    if reserved.contains(&key) {
        return Err(format!("{what} parameter may not be named {key:?}"));
    }
    check_opaque(value, 2, what)
}

/// Validity of a parameter map (see [`check_param`]).
pub(crate) fn check_params(
    params: &BTreeMap<String, Value>,
    reserved: &[&str],
    what: &str,
) -> JResult<()> {
    params
        .iter()
        .try_for_each(|(k, v)| check_param(k, v, reserved, what))
}

/// Collects every member of `map` whose name is not in `known` as a flat parameter, checking
/// each with [`check_param`] (`known` names are also the reserved ones).
pub(crate) fn rest_params(
    map: &Map<String, Value>,
    known: &[&str],
    what: &str,
) -> JResult<BTreeMap<String, Value>> {
    let mut out = BTreeMap::new();
    for (k, v) in map {
        if known.contains(&k.as_str()) {
            continue;
        }
        if v.is_null() {
            return Err(format!(
                "{what} member {k:?} must be omitted rather than null"
            ));
        }
        check_param(k, v, known, what)?;
        out.insert(k.clone(), v.clone());
    }
    Ok(out)
}

/// The object map of `v`.
pub(crate) fn object_of<'a>(v: &'a Value, what: &str) -> JResult<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| format!("{what} must be an object"))
}

/// Writes every parameter as a member.
pub(crate) fn write_params<M: SerializeMap>(
    params: &BTreeMap<String, Value>,
    m: &mut M,
) -> Result<(), M::Error> {
    for (k, v) in params {
        m.serialize_entry(k, v)?;
    }
    Ok(())
}

/// Validity of a list of strings that must be non-empty, distinct and non-empty each.
pub(crate) fn check_distinct_strs(items: &[String], what: &str) -> JResult<()> {
    if items.is_empty() {
        return Err(format!("{what} must not be empty"));
    }
    let mut seen = BTreeSet::new();
    for item in items {
        check_free_str(item, what)?;
        if !seen.insert(item.as_str()) {
            return Err(format!("{what} {item:?} is listed twice"));
        }
    }
    Ok(())
}

/// Decodes an array whose elements are converted with `T::from_json`; `non_empty` requires at
/// least one element.
pub(crate) fn vec_of<T: FromJson>(v: &Value, what: &str, non_empty: bool) -> JResult<Vec<T>> {
    let items = array_of(v, what)?;
    if non_empty && items.is_empty() {
        return Err(format!("{what} must not be empty"));
    }
    items.iter().map(T::from_json).collect()
}

/// Fails when `non_empty` holds and `items` is empty.
pub(crate) fn check_non_empty<T>(items: &[T], what: &str) -> JResult<()> {
    if items.is_empty() {
        Err(format!("{what} must not be empty"))
    } else {
        Ok(())
    }
}

/// Decodes the optional boolean member `key`.
pub(crate) fn opt_bool(o: &mut Obj<'_>, key: &'static str) -> JResult<Option<bool>> {
    o.opt(key)?
        .map(|b| crate::expr::json::bool_of(b, key))
        .transpose()
}

/// Writes `key: value` when `value` is present.
pub(crate) fn put_opt<M: SerializeMap, T: Serialize + ?Sized>(
    m: &mut M,
    key: &'static str,
    value: Option<&T>,
) -> Result<(), M::Error> {
    match value {
        Some(v) => m.serialize_entry(key, v),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------
// TargetSlotAST, ModeSetAST, ModeAST

crate::expr::json::wire_enum! {
    /// Which announcement makes a spell target active (REQ-DSL-005, CR 601.2b–c).
    TargetCostCondition {
        /// At least one kicker was announced.
        Kicked => "KICKED",
        /// No kicker was announced.
        NotKicked => "NOT_KICKED",
        /// A gift was promised.
        Gift => "GIFT",
        /// No gift was promised.
        NotGift => "NOT_GIFT",
        /// Bargain was announced.
        Bargained => "BARGAINED",
        /// Bargain was not announced.
        NotBargained => "NOT_BARGAINED",
        /// Teamwork was announced (CR 702.194c).
        Teamwork => "TEAMWORK",
        /// Teamwork was not announced.
        NotTeamwork => "NOT_TEAMWORK",
        /// The spell is cast for its cleave cost (CR 702.148).
        Cleaved => "CLEAVED",
        /// The spell isn't cast for its cleave cost.
        NotCleaved => "NOT_CLEAVED",
    }
}

impl TargetCostCondition {
    /// The keyword owning the relevant optional cost.
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Kicked | Self::NotKicked => "KICKER",
            Self::Gift | Self::NotGift => "GIFT",
            Self::Bargained | Self::NotBargained => "BARGAIN",
            Self::Teamwork | Self::NotTeamwork => "TEAMWORK",
            Self::Cleaved | Self::NotCleaved => "CLEAVE",
        }
    }

    /// Whether selecting this payment activates the target.
    #[must_use]
    pub fn requires_payment(self) -> bool {
        matches!(
            self,
            Self::Kicked | Self::Gift | Self::Bargained | Self::Teamwork | Self::Cleaved
        )
    }
}

crate::expr::json::wire_enum! {
    /// Stack instances permitted for a slot (REQ-DSL-005, CR 113.9).
    StackTargetKind {
        /// Only spells, including for copying and changing targets.
        Spell => "SPELL",
        /// Only activated abilities.
        Activated => "ACTIVATED",
        /// Only triggered abilities.
        Triggered => "TRIGGERED",
        /// Either kind of ability.
        Ability => "ABILITY",
        /// A spell or either kind of ability.
        SpellOrAbility => "SPELL_OR_ABILITY",
    }
}

/// How X limits a target slot (REQ-DSL-005, CR 601.2b–c).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XBound {
    /// `"EXACT"`: exactly the announced X distinct targets.
    Exact,
    /// `"UP_TO"`: from zero through the announced X distinct targets.
    UpTo,
    /// `{"upTo": V}`: from zero through a number that the text defines (CR 107.3i). It is
    /// determined as the targets are chosen.
    UpToValue(Box<crate::expr::ValueExpressionAST>),
    /// `{"exact": V}`: exactly as many targets as a number that the text defines.
    ExactValue(Box<crate::expr::ValueExpressionAST>),
}

impl FromJson for XBound {
    fn from_json(v: &Value) -> JResult<Self> {
        match v.as_str() {
            Some("EXACT") => return Ok(XBound::Exact),
            Some("UP_TO") => return Ok(XBound::UpTo),
            _ => (),
        }
        let mut o = Obj::new(v, "xBound")?;
        if let Some(value) = o.opt("exact")? {
            let value = crate::expr::ValueExpressionAST::from_json(value)?;
            o.finish()?;
            return Ok(XBound::ExactValue(Box::new(value)));
        }
        let value = crate::expr::ValueExpressionAST::from_json(o.req("upTo")?)?;
        o.finish()?;
        Ok(XBound::UpToValue(Box::new(value)))
    }
}

impl Serialize for XBound {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            XBound::Exact => s.serialize_str("EXACT"),
            XBound::UpTo => s.serialize_str("UP_TO"),
            XBound::UpToValue(value) => {
                let mut m = s.serialize_map(Some(1))?;
                m.serialize_entry("upTo", value)?;
                m.end()
            }
            XBound::ExactValue(value) => {
                let mut m = s.serialize_map(Some(1))?;
                m.serialize_entry("exact", value)?;
                m.end()
            }
        }
    }
}

/// Relationship to the immediately preceding, required singleton slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PreviousTarget {
    /// `DIFFERENT`: every choice differs from the earlier target.
    Different,
    /// `OWNED_BY`: the earlier target is the owner of each chosen object.
    OwnedBy,
    /// `CONTROLLED_BY`: the earlier target controls each chosen object.
    ControlledBy,
    /// `SAME_CONTROLLER`: the earlier target, a player or a permanent, or its controller controls
    /// each chosen object.
    SameController,
    /// An object with one test, and `"different": true` if the same object can't be chosen again.
    Related {
        /// How each chosen object compares with the earlier target.
        test: PreviousTest,
        /// Whether each choice also differs from the earlier target.
        different: bool,
    },
}

/// How a chosen object compares with the object that is the earlier target (CR 601.2c).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PreviousTest {
    /// `{"power":"LE"}`, also `toughness` and `manaValue`: the number of the chosen object stands
    /// in this relation to that of the earlier target.
    Number(TargetMetric, crate::expr::Cmp),
    /// `{"shares":"CARD_TYPE"}`: both have such a quality in common.
    Shares(PreviousShare),
    /// `{"attachedTo":true}`: the chosen object is attached to the earlier target.
    AttachedTo,
    /// `{"blockedByIt":true}`: the earlier target blocked the chosen object this turn (CR 509.1g).
    BlockedByIt,
    /// `{"sameController":true}`, only with `different`: alone it is `SAME_CONTROLLER`.
    SameController,
    /// `{"opponentControls":true}`: an opponent of the earlier target player, or of the controller
    /// of the earlier target, controls the chosen object.
    OpponentControls,
}

crate::expr::json::wire_enum! {
    /// A quality that two targets have in common.
    PreviousShare {
        /// A card type.
        CardType => "CARD_TYPE",
        /// A creature type.
        CreatureType => "CREATURE_TYPE",
        /// A color.
        Color => "COLOR",
        /// A name (CR 201.2a).
        Name => "NAME",
        /// The opposite of `CREATURE_TYPE`: no creature type is in both.
        NoCreatureType => "NO_CREATURE_TYPE",
        /// One of the card types artifact and creature.
        ArtifactOrCreature => "ARTIFACT_OR_CREATURE",
        /// One of the card types artifact, creature and land.
        ArtifactCreatureOrLand => "ARTIFACT_CREATURE_OR_LAND",
    }
}

impl PreviousTarget {
    /// The relations that are a single word, with it.
    const WORDS: [(PreviousTarget, &'static str); 4] = [
        (PreviousTarget::Different, "DIFFERENT"),
        (PreviousTarget::OwnedBy, "OWNED_BY"),
        (PreviousTarget::ControlledBy, "CONTROLLED_BY"),
        (PreviousTarget::SameController, "SAME_CONTROLLER"),
    ];
}

impl FromJson for PreviousTarget {
    fn from_json(v: &Value) -> JResult<Self> {
        if let Value::String(word) = v {
            return Self::WORDS
                .into_iter()
                .find_map(|(link, text)| (text == word).then_some(link))
                .ok_or_else(|| format!("unknown PreviousTarget {word:?}"));
        }
        let mut o = Obj::new(v, "previous")?;
        let mut tests = Vec::new();
        for (key, metric) in [
            ("power", TargetMetric::Power),
            ("toughness", TargetMetric::Toughness),
            ("manaValue", TargetMetric::ManaValue),
        ] {
            if let Some(cmp) = o.opt(key)? {
                tests.push(PreviousTest::Number(
                    metric,
                    crate::expr::Cmp::from_json(cmp)?,
                ));
            }
        }
        if let Some(what) = o.opt("shares")? {
            tests.push(PreviousTest::Shares(PreviousShare::from_json(what)?));
        }
        let attached = opt_bool(&mut o, "attachedTo")?;
        let blocked = opt_bool(&mut o, "blockedByIt")?;
        let controller = opt_bool(&mut o, "sameController")?;
        let opponent = opt_bool(&mut o, "opponentControls")?;
        let different = opt_bool(&mut o, "different")?;
        o.finish()?;
        if [attached, blocked, controller, opponent, different].contains(&Some(false)) {
            return Err("a member of `previous` is true or absent".into());
        }
        tests.extend(attached.map(|_| PreviousTest::AttachedTo));
        tests.extend(blocked.map(|_| PreviousTest::BlockedByIt));
        tests.extend(controller.map(|_| PreviousTest::SameController));
        tests.extend(opponent.map(|_| PreviousTest::OpponentControls));
        let [test] = tests[..] else {
            return Err("`previous` needs exactly one test".into());
        };
        let different = different.is_some();
        if test == PreviousTest::SameController && !different {
            return Err("`sameController` alone is SAME_CONTROLLER".into());
        }
        if matches!(
            test,
            PreviousTest::AttachedTo | PreviousTest::BlockedByIt | PreviousTest::OpponentControls
        ) && different
        {
            return Err("what is attached or blocked always differs".into());
        }
        Ok(Self::Related { test, different })
    }
}

impl Serialize for PreviousTarget {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let Self::Related { test, different } = self else {
            let word = Self::WORDS.iter().find(|(link, _)| link == self);
            return s.serialize_str(word.map_or("", |(_, text)| text));
        };
        let mut m = s.serialize_map(None)?;
        match test {
            PreviousTest::Number(metric, cmp) => {
                let key = match metric {
                    TargetMetric::Power => "power",
                    TargetMetric::Toughness => "toughness",
                    TargetMetric::ManaValue => "manaValue",
                };
                m.serialize_entry(key, cmp)?;
            }
            PreviousTest::Shares(what) => m.serialize_entry("shares", what)?,
            PreviousTest::AttachedTo => m.serialize_entry("attachedTo", &true)?,
            PreviousTest::BlockedByIt => m.serialize_entry("blockedByIt", &true)?,
            PreviousTest::SameController => m.serialize_entry("sameController", &true)?,
            PreviousTest::OpponentControls => m.serialize_entry("opponentControls", &true)?,
        }
        if *different {
            m.serialize_entry("different", &true)?;
        }
        m.end()
    }
}

/// Restrictions on targets (CR 115.9) or ability sources (CR 113.7a).
/// Counts concern occurrences, while only concerns distinct targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StackTargets {
    /// The source of the ability matches a predicate, using last known
    /// information if it has left its zone. The target is still the ability.
    Source(Box<crate::expr::PredicateAST>),
    /// Count every occurrence, even if no longer legal.
    Count(u32),
    /// At least one current target matches the predicate.
    Matches(Box<crate::expr::PredicateAST>),
    /// All occurrences name the same matching target.
    Only(Box<crate::expr::PredicateAST>),
}

impl FromJson for StackTargets {
    fn from_json(v: &Value) -> JResult<Self> {
        use crate::expr::PredicateAST;
        let mut o = Obj::new(v, "stack targets")?;
        let out = if let Some(source) = o.opt("source")? {
            Self::Source(Box::new(PredicateAST::from_json(source)?))
        } else if let Some(count) = o.opt("count")? {
            Self::Count(u32_of(count, "count")?)
        } else if let Some(test) = o.opt("matches")? {
            Self::Matches(Box::new(PredicateAST::from_json(test)?))
        } else {
            Self::Only(Box::new(PredicateAST::from_json(o.req("only")?)?))
        };
        o.finish()?;
        Ok(out)
    }
}

impl Serialize for StackTargets {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(1))?;
        match self {
            Self::Source(test) => m.serialize_entry("source", test)?,
            Self::Count(n) => m.serialize_entry("count", n)?,
            Self::Matches(test) => m.serialize_entry("matches", test)?,
            Self::Only(test) => m.serialize_entry("only", test)?,
        }
        m.end()
    }
}

crate::expr::json::wire_enum! {
    /// Shared or distinct characteristics within one set of targets (CR 601.2c).
    TargetGroup {
        /// A common card type, including nonpermanent types.
        SharedCardType => "SHARED_CARD_TYPE",
        /// A common permanent card type.
        SharedPermanentType => "SHARED_PERMANENT_TYPE",
        /// A common creature type.
        SharedCreatureType => "SHARED_CREATURE_TYPE",
        /// A common color. Colorless objects have none.
        SharedColor => "SHARED_COLOR",
        /// At least one name in common (CR 201.2a).
        SharedName => "SHARED_NAME",
        /// All have the same power.
        EqualPower => "EQUAL_POWER",
        /// All have the same toughness.
        EqualToughness => "EQUAL_TOUGHNESS",
        /// All have the same mana value.
        EqualManaValue => "EQUAL_MANA_VALUE",
        /// No two have the same mana value.
        DifferentManaValues => "DIFFERENT_MANA_VALUES",
        /// All have names, and no two have a name in common (CR 201.2b).
        DifferentNames => "DIFFERENT_NAMES",
        /// No two have the same controller.
        DifferentControllers => "DIFFERENT_CONTROLLERS",
        /// All have the same controller.
        SameController => "SAME_CONTROLLER",
    }
}

crate::expr::json::wire_enum! {
    /// Numeric property to total across all selected targets (CR 601.2c).
    TargetMetric {
        /// Mana value (CR 202.3).
        ManaValue => "MANA_VALUE",
        /// Power, including negative values.
        Power => "POWER",
        /// Toughness, including negative values.
        Toughness => "TOUGHNESS",
    }
}

/// An inclusive cap on a sum of numeric characteristics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TargetTotal {
    /// The property each object contributes.
    pub metric: TargetMetric,
    /// A nonnegative literal or X.
    pub max: crate::expr::ValueExpressionAST,
}

impl FromJson for TargetTotal {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "target total")?;
        let total = Self {
            metric: TargetMetric::from_json(o.req("metric")?)?,
            max: crate::expr::ValueExpressionAST::from_json(o.req("max")?)?,
        };
        o.finish()?;
        Ok(total)
    }
}

/// One target slot of a spell or ability (REQ-DSL-005): `{"slot","selector","min","max"}`, all
/// required, `min <= max`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetSlotAST {
    /// Slot index, referenced by `{"ref":"TARGET","slot":n}`.
    pub slot: u32,
    /// The player who chooses these targets; absent: the controller. The selector can name that
    /// player as `{"ref":"BOUND","var":"$chooser"}`. Of several players the controller picks one.
    pub chooser: Option<crate::expr::ReferenceAST>,
    /// What may be targeted.
    pub selector: ObjectSelectorAST,
    /// Least number of targets.
    pub min: u32,
    /// Greatest number of targets.
    pub max: u32,
    /// Derive the number of targets from X before making the choice.
    pub x_bound: Option<XBound>,
    /// Restrict all chosen cards in this slot to the same graveyard.
    pub single_graveyard: Option<bool>,
    /// One permanent per opponent (optional when min is zero).
    pub per_opponent: Option<bool>,
    /// One permanent or card for each player who has one that can be targeted (optional when min
    /// is zero). Only `true`, and not beside `perOpponent`.
    pub per_player: Option<bool>,
    /// Shared or distinct characteristics within the selected set.
    pub group: Option<TargetGroup>,
    /// Upper limit on the sum of one characteristic.
    pub total: Option<TargetTotal>,
    /// A relation to the preceding singleton slot (CR 115.3, 601.2c).
    pub previous: Option<PreviousTarget>,
    /// Explicit stack instance kind, including noncard abilities.
    pub stack_kind: Option<StackTargetKind>,
    /// Check the targets of the stack object itself (CR 115.9).
    pub stack_targets: Option<StackTargets>,
    /// Active only for this announcement of a spell's additional cost.
    pub if_cost: Option<TargetCostCondition>,
    /// The game picks these targets at random as the ability is put on the stack. Only
    /// `true`, and only for the single slot of a triggered or activated ability without modes.
    pub random: Option<bool>,
    /// What else a target has to be as it is chosen. It is not tested again as the spell or
    /// ability resolves.
    pub only_as_chosen: Option<PredicateAST>,
}

/// The variable that names the player who chooses the targets of a slot. The engine writes the
/// chosen player's number after it.
const CHOOSER: &str = "$chooser";

impl TargetSlotAST {
    /// The number of the player who was asked for these targets, once that is settled.
    #[must_use]
    pub fn settled_chooser(&self) -> Option<u64> {
        let Some(crate::expr::ReferenceAST::Bound { var }) = &self.chooser else {
            return None;
        };
        var.strip_prefix(CHOOSER)?.strip_prefix('_')?.parse().ok()
    }

    /// Records who chooses these targets, for later checks of the selector.
    pub fn settle_chooser(&mut self, player: u64) {
        let var = format!("{CHOOSER}_{player}");
        self.chooser = Some(crate::expr::ReferenceAST::Bound { var });
    }

    /// CR 601.2c. A slot of another chooser is asked for on its own, so no relation to another
    /// slot, to a cost or to each opponent goes with it.
    fn check_chooser(&self) -> JResult<()> {
        use crate::expr::ReferenceAST as R;
        let Some(chooser) = &self.chooser else {
            return Ok(());
        };
        let names_player = match chooser {
            R::Owner
            | R::ActivePlayer
            | R::DefendingPlayer
            | R::ThatPlayer
            | R::EachOpponent
            | R::Bound { .. }
            | R::ControllerOf { .. }
            | R::OwnerOf { .. } => true,
            R::Target { slot } => *slot < self.slot,
            _ => false,
        };
        if !names_player {
            return Err("chooser needs a reference to a player other than CONTROLLER".into());
        }
        if self.previous.is_some() || self.if_cost.is_some() || self.per_seat() {
            return Err("chooser excludes previous, ifCost and perOpponent".into());
        }
        Ok(())
    }

    /// Whether each opponent or each player gets a target of their own.
    #[must_use]
    pub fn per_seat(&self) -> bool {
        self.per_opponent == Some(true) || self.per_player == Some(true)
    }

    /// Does a selection require distinct groups instead of a common group?
    #[must_use]
    pub fn distinct_groups(&self) -> bool {
        self.per_seat()
            || matches!(
                self.group,
                Some(
                    TargetGroup::DifferentManaValues
                        | TargetGroup::DifferentControllers
                        | TargetGroup::DifferentNames
                )
            )
    }

    /// Whether a second slot can refer to this one (CR 115.3).
    #[must_use]
    pub fn is_anchor(&self) -> bool {
        self.previous.is_none()
            && self.min == 1
            && self.max == 1
            && self.x_bound.is_none()
            && self.if_cost.is_none()
            && !self.per_seat()
            && self.chooser.is_none()
    }

    /// Whether a slot with the relation `next` can follow this one. A slot that differs from its
    /// predecessors can itself be a predecessor of another such slot (CR 115.3).
    fn is_link(&self, next: PreviousTarget) -> bool {
        let mut slot = self.clone();
        if next == PreviousTarget::Different && self.previous == Some(PreviousTarget::Different) {
            slot.previous = None;
            // An "up to one" slot between them can be left without a target.
            slot.min = 1;
        }
        slot.is_anchor()
    }

    /// Target bounds at announcement, including spells cast without an X
    /// payment. Callers cap these bounds by candidates and divisions next.
    #[must_use]
    pub fn bounds(&self, x: Option<i64>) -> (u32, u32) {
        let n = u32::try_from(x.unwrap_or_default().max(0)).unwrap_or(u32::MAX);
        match &self.x_bound {
            Some(XBound::Exact) => (n, n),
            Some(XBound::UpTo) => (0, n),
            // The host puts the value in.
            Some(XBound::UpToValue(_) | XBound::ExactValue(_)) | None => (self.min, self.max),
        }
    }

    /// Checks the slot's structural bounds.
    fn check(&self) -> JResult<()> {
        self.check_chooser()?;
        if self.per_player.is_some()
            && (self.per_player != Some(true) || self.per_opponent.is_some())
        {
            return Err("perPlayer is true or absent and excludes perOpponent".into());
        }
        if self.random.is_some()
            && (self.random != Some(true)
                || self.min == 0
                || self.min != self.max
                || self.x_bound.is_some()
                || self.chooser.is_some()
                || self.group.is_some()
                || self.previous.is_some()
                || self.if_cost.is_some()
                || self.per_opponent.is_some()
                || self.per_player.is_some()
                || self.single_graveyard.is_some())
        {
            return Err("random is true or absent and needs a fixed number of targets".into());
        }
        if self.only_as_chosen.is_some()
            && !matches!(&self.selector, ObjectSelectorAST::Filter(f)
                if f.count.is_none() && f.ordering.is_none())
        {
            return Err("onlyAsChosen requires a selector that is a filter".into());
        }
        if self.x_bound.is_some() && (self.min != 0 || self.max != u32::MAX) {
            return Err("xBound requires the full target range".into());
        }
        if self.stack_targets.is_some()
            && !matches!(&self.selector, ObjectSelectorAST::Filter(f)
            if f.zones.as_deref() == Some(&[crate::expr::Zone::Stack]) && f.count.is_none() && f.ordering.is_none())
        {
            return Err("stackTargets requires a stack-only selector".into());
        }
        if matches!(self.stack_targets, Some(StackTargets::Source(_)))
            && !matches!(
                self.stack_kind,
                Some(
                    StackTargetKind::Activated
                        | StackTargetKind::Triggered
                        | StackTargetKind::Ability
                )
            )
        {
            return Err("stackTargets.source requires an ability target".into());
        }
        if self.stack_kind.is_some() {
            use crate::expr::{PredicateAST, Zone};
            if !matches!(&self.selector,ObjectSelectorAST::Filter(f)
                if f.zones.as_deref()==Some(&[Zone::Stack]) && f.count.is_none() && f.ordering.is_none()
                && matches!(f.predicate.as_deref(),None|Some(PredicateAST::ControlledBy{..})))
            {
                return Err(
                    "stackKind requires a stack-only selector with optional controller".into(),
                );
            }
        }
        if let Some(total) = &self.total {
            use crate::expr::ValueExpressionAST as V;
            if self.min != 0
                || self.group.is_some()
                // CR 601.2c. "Up to X target cards with total mana value X or less".
                || self.x_bound.as_ref().is_some_and(|bound| *bound != XBound::UpTo)
                || !matches!(total.max, V::Literal(0..) | V::X)
            {
                return Err(
                    "total needs an optional selection with an inclusive nonnegative or X cap"
                        .into(),
                );
            }
        }
        if self.group.is_some() || self.total.is_some() {
            use crate::expr::Zone;
            if self.previous.is_some()
                || self.per_seat()
                || self.single_graveyard == Some(true)
                || self.max < 2
                || !matches!(&self.selector, ObjectSelectorAST::Filter(f)
                    if matches!(f.zones.as_deref(), Some([Zone::Battlefield] | [Zone::Graveyard]))
                    && f.count.is_none() && f.ordering.is_none())
            {
                return Err(
                    "group or total needs a battlefield or graveyard set with no other group restriction"
                        .into(),
                );
            }
        }
        if self.previous.is_some()
            && (self.slot == 0
                // CR 107.3a. X is known before the targets are chosen.
                || self.x_bound.is_some()
                    && if self.previous == Some(PreviousTarget::Different) {
                        !matches!(self.x_bound, Some(XBound::UpTo | XBound::UpToValue(_)))
                    } else {
                        self.x_bound != Some(XBound::Exact)
                    }
                || self.single_graveyard == Some(true)
                || self.per_seat()
                || self.if_cost.is_some() && self.previous != Some(PreviousTarget::Different))
        {
            return Err(
                "previous needs fixed bounds or xBound EXACT, for DIFFERENT an \"up to\" xBound, \
                 and allows ifCost only for DIFFERENT"
                    .into(),
            );
        }
        if self.per_seat()
            && (self.min > 1
                || self.max != u32::MAX
                || self.x_bound.is_some()
                || self.single_graveyard == Some(true)
                || self.stack_kind.is_some()
                || !matches!(&self.selector,
                    ObjectSelectorAST::Filter(f) if matches!(f.zones.as_deref(), Some([crate::expr::Zone::Battlefield | crate::expr::Zone::Graveyard]))))
        {
            return Err("perOpponent requires a battlefield or graveyard filter and a zero or one minimum with an unbounded maximum".into());
        }
        if self.single_graveyard == Some(true)
            && !matches!(&self.selector,
            ObjectSelectorAST::Filter(f) if f.zones.as_deref()==Some(&[crate::expr::Zone::Graveyard]))
        {
            return Err("singleGraveyard requires a graveyard-only target selector".into());
        }
        if self.min > self.max {
            Err(format!(
                "target slot {}: min {} is greater than max {}",
                self.slot, self.min, self.max
            ))
        } else {
            Ok(())
        }
    }
}

impl FromJson for TargetSlotAST {
    fn from_json(v: &Value) -> JResult<Self> {
        crate::expr::check_no_target_test(v, "a target slot")?;
        let mut o = Obj::new(v, "target slot")?;
        let out = TargetSlotAST {
            x_bound: o.opt("xBound")?.map(XBound::from_json).transpose()?,
            single_graveyard: opt_bool(&mut o, "singleGraveyard")?,
            random: opt_bool(&mut o, "random")?,
            per_opponent: opt_bool(&mut o, "perOpponent")?,
            per_player: opt_bool(&mut o, "perPlayer")?,
            only_as_chosen: o
                .opt("onlyAsChosen")?
                .map(PredicateAST::from_json)
                .transpose()?,
            group: o.opt("group")?.map(TargetGroup::from_json).transpose()?,
            total: o.opt("total")?.map(TargetTotal::from_json).transpose()?,
            previous: o
                .opt("previous")?
                .map(PreviousTarget::from_json)
                .transpose()?,
            if_cost: o
                .opt("ifCost")?
                .map(TargetCostCondition::from_json)
                .transpose()?,
            stack_targets: o
                .opt("stackTargets")?
                .map(StackTargets::from_json)
                .transpose()?,
            stack_kind: o
                .opt("stackKind")?
                .map(StackTargetKind::from_json)
                .transpose()?,
            slot: u32_of(o.req("slot")?, "slot")?,
            chooser: o
                .opt("chooser")?
                .map(crate::expr::ReferenceAST::from_json)
                .transpose()?,
            selector: ObjectSelectorAST::from_json(o.req("selector")?)?,
            min: u32_of(o.req("min")?, "min")?,
            max: u32_of(o.req("max")?, "max")?,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for TargetSlotAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("slot", &self.slot)?;
        put_opt(m, "chooser", self.chooser.as_ref())?;
        m.serialize_entry("selector", &self.selector)?;
        put_opt(m, "xBound", self.x_bound.as_ref())?;
        put_opt(m, "singleGraveyard", self.single_graveyard.as_ref())?;
        put_opt(m, "perOpponent", self.per_opponent.as_ref())?;
        put_opt(m, "perPlayer", self.per_player.as_ref())?;
        put_opt(m, "group", self.group.as_ref())?;
        put_opt(m, "total", self.total.as_ref())?;
        put_opt(m, "previous", self.previous.as_ref())?;
        put_opt(m, "stackKind", self.stack_kind.as_ref())?;
        put_opt(m, "stackTargets", self.stack_targets.as_ref())?;
        put_opt(m, "ifCost", self.if_cost.as_ref())?;
        put_opt(m, "random", self.random.as_ref())?;
        put_opt(m, "onlyAsChosen", self.only_as_chosen.as_ref())?;
        m.serialize_entry("min", &self.min)?;
        m.serialize_entry("max", &self.max)
    }
}

impl Serialize for TargetSlotAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// Validity of a `targets` array: non-empty, slots distinct, each slot valid.
pub(crate) fn check_targets(targets: &[TargetSlotAST]) -> JResult<()> {
    check_non_empty(targets, "targets")?;
    let mut seen = BTreeSet::new();
    for (i, t) in targets.iter().enumerate() {
        t.check()?;
        if let Some(link) = t.previous
            && (i == 0 || !targets[i - 1].is_link(link))
        {
            return Err("previous requires a preceding unconditional singleton slot".into());
        }
        if t.random.is_some() && targets.len() > 1 {
            return Err("random requires a single target slot".into());
        }
        if !seen.insert(t.slot) {
            return Err(format!("target slot {} is listed twice", t.slot));
        }
    }
    Ok(())
}

/// Decodes the optional `targets` member of what isn't a triggered or activated ability.
pub(crate) fn opt_targets(o: &mut Obj<'_>) -> JResult<Option<Vec<TargetSlotAST>>> {
    let targets = opt_trigger_targets(o)?;
    if targets.iter().flatten().any(|slot| slot.random.is_some()) {
        return Err("random targets need a triggered or activated ability without modes".into());
    }
    Ok(targets)
}

/// Decodes the optional `targets` member of a triggered or activated ability, whose targets can be
/// random.
pub(crate) fn opt_trigger_targets(o: &mut Obj<'_>) -> JResult<Option<Vec<TargetSlotAST>>> {
    o.opt("targets")?
        .map(|t| {
            let targets = vec_of::<TargetSlotAST>(t, "targets", true)?;
            check_targets(&targets)?;
            Ok(targets)
        })
        .transpose()
}

/// Writes the optional `targets` member after checking it.
pub(crate) fn put_targets<M: SerializeMap>(
    m: &mut M,
    targets: Option<&Vec<TargetSlotAST>>,
) -> Result<(), M::Error> {
    if let Some(t) = targets {
        ser_check(check_targets(t))?;
        m.serialize_entry("targets", t)?;
    }
    Ok(())
}

/// One mode of a modal spell or ability (REQ-DSL-005): `{"id","cost"?,"targets"?,"effect"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeAST {
    /// Mode id (non-empty, distinct within the mode set).
    pub id: String,
    /// Additional costs paid for each selection of this mode (CR-051).
    pub cost: Option<Vec<super::CostAST>>,
    /// The mode's own target slots (non-empty when present, slots distinct).
    pub targets: Option<Vec<TargetSlotAST>>,
    /// The mode's instructions (may be empty).
    pub effect: Vec<Instruction>,
}

impl FromJson for ModeAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "mode")?;
        let out = ModeAST {
            id: free_str(o.req("id")?, "mode id")?,
            cost: o
                .opt("cost")?
                .map(|v| {
                    super::cost::costs_from(v, "mode cost").and_then(|costs| {
                        super::CostAST::ordinary(&costs, "mode cost")?;
                        Ok(costs)
                    })
                })
                .transpose()?,
            targets: opt_targets(&mut o)?,
            effect: vec_of(o.req("effect")?, "effect", false)?,
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for ModeAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(check_free_str(&self.id, "mode id"))?;
        m.serialize_entry("id", &self.id)?;
        if let Some(cost) = &self.cost {
            ser_check(super::CostAST::ordinary(cost, "mode cost"))?;
            m.serialize_entry("cost", cost)?;
        }
        put_targets(m, self.targets.as_ref())?;
        m.serialize_entry("effect", &self.effect)
    }
}

impl Serialize for ModeAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

crate::expr::json::wire_enum! {
    /// How often each mode of a triggered or an activated ability can be chosen.
    ModePeriod {
        /// Once per turn for this instance of the source.
        Turn => "TURN",
        /// Once during this instance of the source's existence.
        Object => "OBJECT",
        /// Not a mode of the latest choice for this instance of the source. For an ability that
        /// triggers in each combat of its controller, that is the choice of their last combat.
        LastCombat => "LAST_COMBAT",
    }
}

/// Replacement mode bounds checked while a spell is announced, before
/// targets and costs are chosen (CR 601.2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeBounds {
    /// Condition evaluated against the caster.
    pub when: crate::expr::PredicateAST,
    /// Least number of modes chosen if the condition holds.
    pub min: u32,
    /// Greatest number of modes chosen if the condition holds.
    pub max: u32,
}

impl FromJson for ModeBounds {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "conditional mode bounds")?;
        let out = Self {
            when: crate::expr::PredicateAST::from_json(o.req("when")?)?,
            min: u32_of(o.req("min")?, "min")?,
            max: u32_of(o.req("max")?, "max")?,
        };
        o.finish()?;
        Ok(out)
    }
}

impl Serialize for ModeBounds {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(Some(3))?;
        m.serialize_entry("when", &self.when)?;
        m.serialize_entry("min", &self.min)?;
        m.serialize_entry("max", &self.max)?;
        m.end()
    }
}

/// The modes of a modal spell or ability (REQ-DSL-005): `{"min","max","modes"}`, all required;
/// modes non-empty with distinct ids. Repetition can allow more
/// selections than there are distinct printed modes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeSetAST {
    /// Least number of modes chosen.
    pub min: u32,
    /// Greatest number of modes chosen.
    pub max: u32,
    /// Once per mode, per source, per period. Only on triggered abilities.
    pub once_per: Option<ModePeriod>,
    /// All mode sets of a source with this name share what `oncePer` remembers (JSON `onceGroup`):
    /// "choose one that hasn't been chosen" of one ability with several trigger events.
    pub once_group: Option<String>,
    /// Alternate bounds if the condition holds: as a spell is announced, or as a triggered ability
    /// is put onto the stack (CR 603.3c). Not on activated abilities.
    pub conditional: Option<ModeBounds>,
    /// `"EXACT"` or `"UP_TO"`: X modes, or up to X. `max` is then only a cap.
    pub x_bound: Option<XBound>,
    /// Up to this many modes, worked out as the triggered ability is put onto the stack (JSON
    /// `maxValue`); `max` is then only a cap. With `min` 0 and no other rule about the number.
    pub max_value: Option<crate::expr::ValueExpressionAST>,
    /// The modes are picked at random as the triggered ability is put onto the stack.
    pub random: Option<bool>,
    /// Every chosen mode needs a target of its own that no other chosen mode has. Only `true`, for
    /// a triggered ability whose modes each have one required target.
    pub different_targets: Option<bool>,
    /// "You may choose two": no mode at all, or from `min` to `max` of them. Only `true`, for a
    /// triggered ability with a `min` of 2 or more (JSON `orNone`).
    pub or_none: Option<bool>,
    /// Each selection is an independent occurrence (CR 700.2d).
    pub repeats_allowed: Option<bool>,
    /// The modes, in printed order.
    pub modes: Vec<ModeAST>,
}

impl ModeSetAST {
    /// Checks the mode-set rules.
    fn check(&self) -> JResult<()> {
        check_non_empty(&self.modes, "modes")?;
        let mut seen = BTreeSet::new();
        for mode in &self.modes {
            check_free_str(&mode.id, "mode id")?;
            if !seen.insert(mode.id.as_str()) {
                return Err(format!("mode id {:?} is listed twice", mode.id));
            }
        }
        if let Some(group) = &self.once_group {
            check_free_str(group, "onceGroup")?;
            if self.once_per.is_none() {
                return Err("onceGroup needs oncePer".into());
            }
        }
        if self.min > self.max {
            return Err(format!(
                "mode set: min {} is greater than max {}",
                self.min, self.max
            ));
        }
        if let Some(bounds) = &self.conditional
            && (bounds.min > bounds.max
                || u64::from(bounds.max) > self.modes.len() as u64
                || self.once_per.is_some())
        {
            return Err("invalid conditional mode bounds".into());
        }
        if let Some(bound) = &self.x_bound
            && (!matches!(bound, XBound::Exact | XBound::UpTo)
                || self.min != 0
                || self.max == 0
                || self.modes.iter().any(|m| m.cost.is_some())
                || self.once_per.is_some()
                || self.conditional.is_some())
        {
            return Err(
                "xBound of modes is EXACT or UP_TO and needs min 0 and nothing else".into(),
            );
        }
        if self.max_value.is_some()
            && (self.min != 0
                || self.max == 0
                || self.x_bound.is_some()
                || self.random.is_some()
                || self.repeats_allowed == Some(true)
                || self.conditional.is_some())
        {
            return Err("maxValue of modes needs min 0 and no other bound".into());
        }
        if self.random.is_some()
            && (self.random != Some(true)
                || self.min == 0
                || self.min != self.max
                || self.modes.len() > 20
                || self.repeats_allowed == Some(true)
                || self.x_bound.is_some()
                || self.conditional.is_some())
        {
            return Err("random modes need random: true and one fixed number of modes".into());
        }
        if self.or_none.is_some()
            && (self.or_none != Some(true)
                || self.min < 2
                || self.random.is_some()
                || self.repeats_allowed == Some(true)
                || self.conditional.is_some())
        {
            return Err("orNone of modes is true and needs a fixed min of 2 or more".into());
        }
        if self.different_targets.is_some()
            && (self.different_targets != Some(true)
                || self.max < 2
                || self.repeats_allowed == Some(true)
                || self.modes.iter().any(|m| {
                    !matches!(m.targets.as_deref(), Some([slot])
                        if slot.is_anchor() && slot.random.is_none())
                }))
        {
            return Err("differentTargets needs modes with one required target each".into());
        }
        if self.repeats_allowed == Some(true) {
            if self.max > 4096 || self.once_per.is_some() || self.conditional.is_some() {
                return Err("invalid repeated mode bounds".into());
            }
            let highest = self
                .modes
                .iter()
                .flat_map(|mode| mode.targets.iter().flatten())
                .map(|s| s.slot)
                .max()
                .unwrap_or(0);
            if highest
                .checked_add(1)
                .and_then(|n| n.checked_mul(self.max))
                .is_none()
            {
                return Err("repeated mode target slot range overflows".into());
            }
        } else if u64::from(self.max) > self.modes.len() as u64 {
            return Err(format!(
                "mode set: max {} exceeds the {} modes",
                self.max,
                self.modes.len()
            ));
        }
        Ok(())
    }
}

impl FromJson for ModeSetAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "mode set")?;
        let out = ModeSetAST {
            min: u32_of(o.req("min")?, "min")?,
            max: u32_of(o.req("max")?, "max")?,
            repeats_allowed: opt_bool(&mut o, "repeatsAllowed")?,
            once_per: o.opt("oncePer")?.map(ModePeriod::from_json).transpose()?,
            once_group: (o.opt("onceGroup")?)
                .map(|v| crate::expr::json::str_of(v, "onceGroup").map(str::to_owned))
                .transpose()?,
            conditional: o
                .opt("conditional")?
                .map(ModeBounds::from_json)
                .transpose()?,
            x_bound: o.opt("xBound")?.map(XBound::from_json).transpose()?,
            max_value: (o.opt("maxValue")?)
                .map(crate::expr::ValueExpressionAST::from_json)
                .transpose()?,
            random: opt_bool(&mut o, "random")?,
            different_targets: opt_bool(&mut o, "differentTargets")?,
            or_none: opt_bool(&mut o, "orNone")?,
            modes: vec_of(o.req("modes")?, "modes", true)?,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for ModeSetAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("min", &self.min)?;
        m.serialize_entry("max", &self.max)?;
        put_opt(m, "oncePer", self.once_per.as_ref())?;
        put_opt(m, "onceGroup", self.once_group.as_ref())?;
        put_opt(m, "conditional", self.conditional.as_ref())?;
        put_opt(m, "repeatsAllowed", self.repeats_allowed.as_ref())?;
        put_opt(m, "xBound", self.x_bound.as_ref())?;
        put_opt(m, "maxValue", self.max_value.as_ref())?;
        put_opt(m, "random", self.random.as_ref())?;
        put_opt(m, "differentTargets", self.different_targets.as_ref())?;
        put_opt(m, "orNone", self.or_none.as_ref())?;
        m.serialize_entry("modes", &self.modes)
    }
}

impl Serialize for ModeSetAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(StackTargets, TargetSlotAST, ModeAST, ModeSetAST);
