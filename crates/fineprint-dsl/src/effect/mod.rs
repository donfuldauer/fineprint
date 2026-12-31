// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Effect instructions of the card DSL (REQ-DSL-010, REQ-DSL-015, SRS §14.4.5, §14.8): the
//! closed [`Instruction`] set a resolving spell or ability runs, the [`DurationAST`] of its
//! effects and the [`NativeEffectAST`] escape hatch.
//!
//! The JSON form of every type is the FP-013 wire contract (docs/DECISIONS.md, "#14 FP-013 —
//! Wire catalogue as implemented"), built on the FP-011 rules: camelCase members; required
//! members present; optional members omitted when absent (a present `null` is an error, an
//! explicit `false` is kept); every unknown member is an error; and every `Deserialize` buffers
//! strictly first (duplicate members, non-integer or unsafe numbers, noncharacters and nesting
//! deeper than [`crate::canonical::MAX_DEPTH`] are errors). An instruction is an object whose
//! required `op` member (one of [`Instruction::NAMES`], exactly) selects the variant. Every
//! instruction list is non-empty wherever it appears.
//!
//! Caveat: duplicate-member rejection is available only when the effect type is deserialized
//! directly from bytes, a string or a reader (for example `serde_json::from_slice::<Instruction>`).
//! A caller that first parses into a `serde_json::Value` has already lost duplicates (they
//! collapse to one entry), and the `from_json(&Value)` entry points cannot detect them. Same
//! wording as `crate::expr::json`.
//!
//! `Serialize` writes directly and re-checks the value-level invariants a hand-built value
//! could break, so for every value nested within the depth budget `decode(encode(x)) == x` and
//! the RFC 8785 form of a decoded document is the canonical form of the value. Nesting depth is
//! not re-checked on write: use [`crate::canonical::to_canonical_vec`] for output that must
//! reload.
//!
//! Loop safety: [`Instruction::RepeatWhile`] holds its iteration bound as a
//! [`std::num::NonZeroU32`], so no value and no document without `maxIter` exists.
//!
//! Nothing here is evaluated; the interpreter and the toolchain checks are other units.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use crate::ability::{CostAST, EventSubject, StaticEffect, TargetSlotAST, Trigger};
use crate::choice::ChoiceSpec;
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, check_free_str, deserialize_via_from_json, free_str,
    ser_check, wire_enum,
};
use crate::expr::{ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ValueExpressionAST, Zone};

mod decode;
mod duration;
mod encode;
mod entry;
mod native;
mod util;

#[cfg(test)]
mod tests;

pub use self::duration::DurationAST;
pub use self::entry::{EnterAs, EnterAttacking, FaceDownAs};
pub use self::native::{ManaProduction, NativeEffectAST};

use self::util::{check_opaque_map, opaque_map, put_opt};

wire_enum! {
    /// CR 123.1. Which printed stickers a placement may use.
    StickerKind {
        /// A name sticker.
        Name => "NAME",
        /// An art sticker.
        Art => "ART",
        /// An ability sticker.
        Ability => "ABILITY",
        /// A power and toughness sticker.
        PowerToughness => "POWER_TOUGHNESS",
    }
}

wire_enum! {
    /// The caster's choices during resolution (CR 608.2g).
    CastOffer {
        /// Decline or cast one spell.
        One => "ONE",
        /// Choose and cast one at a time in any order, or stop.
        Any => "ANY",
    }
}

wire_enum! {
    /// CR 118.14, 609.4b. How mana can be spent for one spell.
    SpendAs {
        /// Colored requirements may use any mana type.
        AnyColor => "ANY_COLOR",
        /// Colored and colorless requirements may use any mana type.
        AnyType => "ANY_TYPE",
        /// Colored requirements may use colorless mana.
        ColorlessAsAnyColor => "COLORLESS_AS_ANY_COLOR",
        /// Colored requirements may use any mana from a snow source.
        SnowAsAnyColor => "SNOW_AS_ANY_COLOR",
    }
}

wire_enum! {
    /// Where in a library an object goes (REQ-DSL-010): `TOP` or `BOTTOM`.
    Position {
        /// `TOP`.
        Top => "TOP",
        /// `BOTTOM`.
        Bottom => "BOTTOM",
    }
}

wire_enum! {
    /// A direct destination for a countered spell instead of its owner's graveyard.
    CounterDestination {
        /// Exile.
        Exile => "EXILE",
        /// Owner's hand.
        Hand => "HAND",
        /// Top of the owner's library.
        LibraryTop => "LIBRARY_TOP",
        /// Bottom of the owner's library.
        LibraryBottom => "LIBRARY_BOTTOM",
        /// The battlefield, under the control of the controller of the effect.
        Battlefield => "BATTLEFIELD",
    }
}

/// What `COUNTER_SPELL.abilities` says about abilities on the stack: a boolean or `"ONLY"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterAbilities {
    /// `true`: abilities as well as spells. `false`: spells alone, as without the member.
    Also(bool),
    /// `"ONLY"`: abilities but no spells.
    Only,
}

impl FromJson for CounterAbilities {
    fn from_json(v: &Value) -> JResult<Self> {
        match v {
            Value::Bool(also) => Ok(Self::Also(*also)),
            Value::String(only) if only == "ONLY" => Ok(Self::Only),
            _ => Err("abilities must be a boolean or \"ONLY\"".into()),
        }
    }
}

impl Serialize for CounterAbilities {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Also(also) => s.serialize_bool(*also),
            Self::Only => s.serialize_str("ONLY"),
        }
    }
}

wire_enum! {
    /// Which of several dice gives the result of a `RANDOM_TRIAL`.
    TrialKeep {
        /// `HIGHEST`: the others are ignored.
        Highest => "HIGHEST",
        /// `LOWEST`: the others are ignored.
        Lowest => "LOWEST",
        /// `CHOSEN`: the player chooses one of two results; the other one is `trial.other`.
        Chosen => "CHOSEN",
    }
}

wire_enum! {
    /// Which random procedure the resolving player performs.
    TrialAction {
        /// Roll a numerical die (CR 706).
        RollDie => "ROLL_DIE",
        /// Call and flip a coin (CR 705).
        FlipCoin => "FLIP_COIN",
    }
}

wire_enum! {
    /// What `TAP_OR_UNTAP` does (REQ-DSL-010): `TAP` or `UNTAP`.
    TapAction {
        /// `TAP`.
        Tap => "TAP",
        /// `UNTAP`.
        Untap => "UNTAP",
    }
}

wire_enum! {
    /// Where `REMEMBER` writes (REQ-DSL-010, SRS §14.4.5): the resolution `MEMORY` or the
    /// `LINKED` store.
    MemoryStore {
        /// `MEMORY`.
        Memory => "MEMORY",
        /// `LINKED`: the Linked Store.
        Linked => "LINKED",
    }
}

// ---------------------------------------------------------------------------------------------
// Auxiliary types

/// What `CREATE_TOKEN` creates (REQ-DSL-010): exactly one of the members `tokenDef` (a token
/// definition id, STR) and `inline` (an opaque object, may be empty). Standalone JSON:
/// `{"tokenDef":"…"}` or `{"inline":{…}}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenSource {
    /// `tokenDef`: a token definition id.
    Def(String),
    /// `inline`: an inline token definition, opaque here.
    Inline(BTreeMap<String, Value>),
}

impl TokenSource {
    /// Checks the member rules (non-empty id; opaque inline object).
    fn check(&self) -> JResult<()> {
        match self {
            TokenSource::Def(d) => check_free_str(d, "tokenDef"),
            TokenSource::Inline(map) => check_opaque_map(map, false, "inline token"),
        }
    }

    /// Consumes exactly one of `tokenDef` and `inline` from `o`.
    fn take_from(o: &mut Obj<'_>) -> JResult<Self> {
        match (o.opt("tokenDef")?, o.opt("inline")?) {
            (Some(d), None) => Ok(TokenSource::Def(free_str(d, "tokenDef")?)),
            (None, Some(i)) => Ok(TokenSource::Inline(opaque_map(i, false, "inline token")?)),
            _ => Err("CREATE_TOKEN needs exactly one of tokenDef and inline".to_owned()),
        }
    }
}

impl FromJson for TokenSource {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "token source")?;
        let out = TokenSource::take_from(&mut o)?;
        o.finish()?;
        Ok(out)
    }
}

impl Members for TokenSource {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        match self {
            TokenSource::Def(d) => m.serialize_entry("tokenDef", d),
            TokenSource::Inline(i) => m.serialize_entry("inline", i),
        }
    }
}

/// What `REMEMBER` stores (REQ-DSL-010): exactly one of the members `value` (a value
/// expression) and `objects` (an object selector). Standalone JSON: `{"value":…}` or
/// `{"objects":…}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RememberSource {
    /// `value`: an integer.
    Value(ValueExpressionAST),
    /// `objects`: a set of objects.
    Objects(ObjectSelectorAST),
}

impl RememberSource {
    /// Consumes exactly one of `value` and `objects` from `o`.
    fn take_from(o: &mut Obj<'_>) -> JResult<Self> {
        match (o.opt("value")?, o.opt("objects")?) {
            (Some(v), None) => Ok(RememberSource::Value(ValueExpressionAST::from_json(v)?)),
            (None, Some(s)) => Ok(RememberSource::Objects(ObjectSelectorAST::from_json(s)?)),
            _ => Err("REMEMBER needs exactly one of value and objects".to_owned()),
        }
    }
}

impl FromJson for RememberSource {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "remember source")?;
        let out = RememberSource::take_from(&mut o)?;
        o.finish()?;
        Ok(out)
    }
}

impl Members for RememberSource {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            RememberSource::Value(v) => m.serialize_entry("value", v),
            RememberSource::Objects(s) => m.serialize_entry("objects", s),
        }
    }
}

/// The value `SET_DESIGNATION` sets (REQ-DSL-010): a JSON boolean ([`DesignationValue::Flag`])
/// or a non-empty string ([`DesignationValue::Name`]); the JSON type decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignationValue {
    /// A boolean designation (e.g. gained or lost).
    Flag(bool),
    /// A named value (STR).
    Name(String),
}

impl DesignationValue {
    /// Checks the string form.
    fn check(&self) -> JResult<()> {
        match self {
            DesignationValue::Flag(_) => Ok(()),
            DesignationValue::Name(n) => check_free_str(n, "designation value"),
        }
    }
}

impl FromJson for DesignationValue {
    fn from_json(v: &Value) -> JResult<Self> {
        match v {
            Value::Bool(b) => Ok(DesignationValue::Flag(*b)),
            Value::String(_) => Ok(DesignationValue::Name(free_str(v, "designation value")?)),
            _ => Err("designation value must be a boolean or a non-empty string".to_owned()),
        }
    }
}

impl Serialize for DesignationValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        ser_check(self.check())?;
        match self {
            DesignationValue::Flag(b) => s.serialize_bool(*b),
            DesignationValue::Name(n) => s.serialize_str(n),
        }
    }
}

/// One mode of `CHOOSE_MODE` (REQ-DSL-010): `{"id":STR,"targets"?:[SLOT,…],"effect":INSTRS}`;
/// `targets` non-empty with distinct slots when present; `effect` non-empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionMode {
    /// Mode id (non-empty; distinct within its `CHOOSE_MODE`).
    pub id: String,
    /// The mode's own target slots.
    pub targets: Option<Vec<TargetSlotAST>>,
    /// The mode can be chosen only if this holds as the choice is made.
    pub condition: Option<crate::expr::PredicateAST>,
    /// The mode's instructions (non-empty).
    pub effect: Vec<Instruction>,
}

/// Rejects `lockAffectedSet:false` when any effect is a CHAR effect: the set of objects a
/// characteristic- or control-changing part affects is determined when the effect begins and
/// does not change (CR 611.2c). PLAYER and RULE parts do not lock.
fn check_lock_in(effects: &[StaticEffect], lock: Option<bool>) -> JResult<()> {
    if lock == Some(false) && effects.iter().any(|e| matches!(e, StaticEffect::Char(_))) {
        return Err(
            "lockAffectedSet must not be false when an effect is CHAR: a CHAR \
                    effect's affected set is fixed when the effect begins (CR 611.2c)"
                .to_owned(),
        );
    }
    Ok(())
}

impl InstructionMode {
    /// Checks the mode rules (id, targets, non-empty effect).
    fn check(&self) -> JResult<()> {
        check_free_str(&self.id, "mode id")?;
        if let Some(t) = &self.targets {
            util::check_non_empty(t, "mode targets")?;
            let mut seen = std::collections::BTreeSet::new();
            for slot in t {
                if !seen.insert(slot.slot) {
                    return Err(format!("target slot {} is listed twice", slot.slot));
                }
            }
        }
        util::check_non_empty(&self.effect, "mode effect")
    }
}

impl FromJson for InstructionMode {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "mode")?;
        let out = InstructionMode {
            id: free_str(o.req("id")?, "mode id")?,
            targets: o
                .opt("targets")?
                .map(|t| util::non_empty_vec(t, "mode targets"))
                .transpose()?,
            condition: util::opt(&mut o, "condition")?,
            effect: instr_list(o.req("effect")?, "mode effect")?,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for InstructionMode {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("id", &self.id)?;
        put_opt(m, "targets", self.targets.as_ref())?;
        put_opt(m, "condition", self.condition.as_ref())?;
        m.serialize_entry("effect", &self.effect)
    }
}

/// Decodes a non-empty instruction list (rule A4). A plain loop keeps the per-level stack cost
/// of deep instruction trees small.
fn instr_list(v: &Value, what: &str) -> JResult<Vec<Instruction>> {
    let items = crate::expr::json::array_of(v, what)?;
    if items.is_empty() {
        return Err(format!("{what} must not be empty"));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(Instruction::from_json(item)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Instruction

/// What a delayed triggered ability can state besides its event and its end (CR 603.7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DelayedTerms {
    /// It triggers this many times, two or more, and is then gone (JSON `uses`).
    pub uses: Option<u32>,
    /// Who controls it; each of several players gets one. Absent: the controller of the effect.
    pub player: Option<PlayerSelectorAST>,
    /// Its intervening "if" (CR 603.4, JSON `interveningIf`). While it is false no use is spent.
    pub intervening_if: Option<PredicateAST>,
    /// If true, nothing in the turn in which it is created triggers it (JSON `notThisTurn`).
    pub not_this_turn: Option<bool>,
    /// If true, it is a boon of its controller (docs/EXT-DIGITAL.md).
    pub boon: Option<bool>,
    /// Other events that trigger it as well (JSON `orTriggers`): "when A or B happens". One with
    /// `oneShot` triggers for the first of all of them only (CR 603.7b).
    pub or_triggers: Option<Vec<crate::ability::Trigger>>,
}

/// One effect instruction (REQ-DSL-010, SRS §14.4.5): a closed set of 87 operations, one
/// variant per `op` (see [`Instruction::NAMES`]). The set grows only by a DSL minor version.
/// Every instruction that involves a decision carries an optional `choice` ([`ChoiceSpec`],
/// REQ-DSL-011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Instruction {
    // --- Zones ---
    /// `DRAW{player, count}`.
    Draw {
        /// Who draws.
        player: PlayerSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `MILL{player, count}`.
    Mill {
        /// Who mills.
        player: PlayerSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `DISCARD{player, count, choice?}`.
    Discard {
        /// Who discards.
        player: PlayerSelectorAST,
        /// How many.
        count: ValueExpressionAST,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `MOVE{objects, toZone, position?, faceDown?, tapped?, underControlOf?, transformed?,
    /// entryCounters?, attacking?, attachedTo?, choice?}`.
    Move {
        /// One specified permanent for the attachment on entry (JSON `attachedTo`).
        attached_to: Option<ObjectSelectorAST>,
        /// Additional counters on entry, by nonempty kind (JSON `entryCounters`).
        entry_counters: Option<BTreeMap<String, ValueExpressionAST>>,
        /// Enter attacking without being declared as an attacker (CR 508.4).
        attacking: Option<EnterAttacking>,
        /// What moves.
        objects: ObjectSelectorAST,
        /// Destination zone (JSON `toZone`).
        to_zone: Zone,
        /// Library position.
        position: Option<Position>,
        /// Enters face down (JSON `faceDown`).
        face_down: Option<bool>,
        /// The characteristics that it has face down (JSON `faceDownAs`, CR 708.2).
        face_down_as: Option<FaceDownAs>,
        /// What it is from its entry on (JSON `enterAs`, CR 614.12).
        enter_as: Option<EnterAs>,
        /// Enters tapped.
        tapped: Option<bool>,
        /// Enters under this player's control (JSON `underControlOf`).
        under_control_of: Option<PlayerSelectorAST>,
        /// Enters transformed.
        transformed: Option<bool>,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `SEARCH_LIBRARY{player, selector, count, toZone, position?, choice?, tapped?, reveal?, shuffleFirst?, includeGraveyard?, includeHand?, linkId?,
    /// attachedTo?, entryCounters?, faceDown?}`.
    SearchLibrary {
        /// The permanent or player to which the found card enters attached (JSON `attachedTo`).
        attached_to: Option<ObjectSelectorAST>,
        /// Counters with which the found cards enter (JSON `entryCounters`).
        entry_counters: Option<BTreeMap<String, ValueExpressionAST>>,
        /// `Some(true)`: the found cards are exiled face down (JSON `faceDown`).
        face_down: Option<bool>,
        /// The link that names the cards which the search exiled (JSON `linkId`, CR 607.2a).
        link_id: Option<String>,
        /// Require pairwise disjoint nonempty names (CR 201.2b).
        different_names: Option<bool>,
        /// The found cards have a subtype of this kind in common: `LAND_TYPE` or `CREATURE_TYPE`.
        shares: Option<String>,
        /// The most that the mana values of the found cards add up to (JSON `maxTotalManaValue`).
        max_total_mana_value: Option<ValueExpressionAST>,
        /// For each of these filters in order, up to one card that fits it (JSON `oneOfEach`).
        one_of_each: Option<Vec<PredicateAST>>,
        /// For each of these objects, up to one card with a name of it (JSON `namedAsEach`).
        named_as_each: Option<ObjectSelectorAST>,
        /// Only Auras that could enchant this object, also as it last existed (JSON `auraFor`).
        aura_for: Option<ObjectSelectorAST>,
        /// Move one found card to toZone, the other found cards here.
        remainder_zone: Option<Zone>,
        /// Who decides which single card goes to toZone after revealing.
        split_chooser: Option<PlayerSelectorAST>,
        /// How many of the found cards the split puts in `toZone`; absent, one.
        split_count: Option<u32>,
        /// `Some(true)`: the rest enters the battlefield tapped.
        remainder_tapped: Option<bool>,
        /// Shuffle the rest before putting the found cards on top (CR 701.24b).
        shuffle_first: Option<bool>,
        /// Include matching cards in that player's graveyard in the same decision.
        include_graveyard: Option<bool>,
        /// Also include that player's hand in the same hidden search (CR 701.23b).
        include_hand: Option<bool>,
        /// Controller of the objects entering the battlefield (CR 110.2a).
        under_control_of: Option<PlayerSelectorAST>,
        /// Whether the found permanents enter tapped.
        tapped: Option<bool>,
        /// Whether the chosen cards are revealed to all players.
        reveal: Option<bool>,
        /// Who searches.
        player: PlayerSelectorAST,
        /// What may be found.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
        /// Where the found objects go (JSON `toZone`).
        to_zone: Zone,
        /// Library position.
        position: Option<Position>,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `SHUFFLE{player}`.
    Shuffle {
        /// Whose library.
        player: PlayerSelectorAST,
    },
    /// `REVEAL{objects, to?, choice?}`.
    Reveal {
        /// What is revealed.
        objects: ObjectSelectorAST,
        /// Revealed to (default: all players).
        to: Option<PlayerSelectorAST>,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `LOOK_AT{objects, player}`.
    LookAt {
        /// What is looked at.
        objects: ObjectSelectorAST,
        /// Who looks.
        player: PlayerSelectorAST,
    },
    /// `PUT_ON_TOP_OR_BOTTOM{objects, player, choice?}`.
    PutOnTopOrBottom {
        /// What is put.
        objects: ObjectSelectorAST,
        /// Who decides.
        player: PlayerSelectorAST,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `EXILE_UNTIL{objects, duration, faceDown?, whileOnBattlefield?}`.
    ExileUntil {
        /// What is exiled.
        objects: ObjectSelectorAST,
        /// Until when.
        duration: DurationAST,
        /// Exiled face down (JSON `faceDown`).
        face_down: Option<bool>,
        /// With the duration `WHILE_SOURCE_ON_BATTLEFIELD`: the permanent that has to stay there
        /// instead of the source (JSON `whileOnBattlefield`; CR 610.3).
        host: Option<crate::expr::ReferenceAST>,
    },
    /// `PLAY_PERMISSION_GRANT{objects, duration, who, alsoAs?, exileOnGraveyard?, limit?,
    /// untilNextGrant?, entersTapped?, onlyIf?}`.
    PlayPermissionGrant {
        /// How many of the objects each player may play in all; without it, any number.
        limit: Option<NonZeroU32>,
        /// `Some(true)`: the next such permission of the same source ends this one.
        until_next_grant: Option<bool>,
        /// `Some(true)`: a permanent played with this permission enters tapped.
        enters_tapped: Option<bool>,
        /// The permission can be used only while this is true of its player (JSON `onlyIf`).
        only_if: Option<Box<PredicateAST>>,
        /// Replace stack-to-graveyard moves only for spells cast using this permission.
        exile_on_graveyard: Option<bool>,
        /// What may be played.
        objects: ObjectSelectorAST,
        /// For how long.
        duration: DurationAST,
        /// Who may play them.
        who: PlayerSelectorAST,
        /// "As though it were …" (JSON `alsoAs`, STR).
        also_as: Option<String>,
    },

    // --- Damage and life ---
    /// `DEAL_DAMAGE{source, recipients, amount, divided?, excessTo?, choice?}`.
    DealDamage {
        /// The damage source.
        source: ObjectSelectorAST,
        /// Who is dealt damage.
        recipients: EventSubject,
        /// How much.
        amount: ValueExpressionAST,
        /// Only this assignment cannot be prevented (CR 615.12).
        unpreventable: Option<bool>,
        /// Divided as the controller chooses.
        divided: Option<bool>,
        /// Who is dealt the excess damage instead of the permanent (JSON member `excessTo`). Only
        /// for damage that is not divided.
        excess_to: Option<EventSubject>,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `FIGHT{first, second}`.
    Fight {
        /// One fighter.
        first: ObjectSelectorAST,
        /// The other fighter.
        second: ObjectSelectorAST,
    },
    /// `BITE{source, target}`.
    Bite {
        /// Deals the damage.
        source: ObjectSelectorAST,
        /// Is dealt the damage.
        target: ObjectSelectorAST,
    },
    /// `GAIN_LIFE{player, amount}`.
    GainLife {
        /// Who gains.
        player: PlayerSelectorAST,
        /// How much.
        amount: ValueExpressionAST,
    },
    /// `LOSE_LIFE{player, amount}`.
    LoseLife {
        /// Who loses.
        player: PlayerSelectorAST,
        /// How much.
        amount: ValueExpressionAST,
    },
    /// `SET_LIFE{player, amount}`.
    SetLife {
        /// Whose life total.
        player: PlayerSelectorAST,
        /// The new total.
        amount: ValueExpressionAST,
    },
    /// `PREVENT{duration, source?, recipients?, amount?, combatOnly?}`.
    Prevent {
        /// How long the prevention lasts.
        duration: DurationAST,
        /// Damage from this source only.
        source: Option<ObjectSelectorAST>,
        /// Damage to these only.
        recipients: Option<EventSubject>,
        /// Prevent this much (absent: all).
        amount: Option<ValueExpressionAST>,
        /// Combat damage only (JSON `combatOnly`).
        combat_only: Option<bool>,
        /// Choose the damage source at resolution (CR 609.7a).
        choose_source: Option<bool>,
        /// Consume the prevention on the next matching damage event.
        next_time: Option<bool>,
        /// Recheck source and recipient group filters at damage time (CR 611.2c).
        live_groups: Option<bool>,
        /// Also protect the resolving controller alongside a live recipient group.
        include_controller: Option<bool>,
        /// CR 615.5. The resolving ability's controller gains the
        /// amount actually prevented by this shield.
        gain_prevented_life: Option<bool>,
        /// CR 601.2d. `amount` is divided among the targets as the spell or ability is
        /// announced; each gets its own share.
        divided: Option<bool>,
    },
    /// `DESTROY{objects, noRegeneration?}`.
    Destroy {
        /// What is destroyed.
        objects: ObjectSelectorAST,
        /// "It can't be regenerated" (JSON `noRegeneration`).
        no_regeneration: Option<bool>,
    },
    /// `SACRIFICE{player, selector, count, choice?}`.
    Sacrifice {
        /// Who sacrifices.
        player: PlayerSelectorAST,
        /// What may be sacrificed.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// CR 701.12a,c. Exchange two players' life totals if both can change.
    ExchangeLife {
        /// One participant or the shared target slot.
        first: PlayerSelectorAST,
        /// The other participant or the same shared target slot.
        second: PlayerSelectorAST,
    },
    /// CR 614.9. Change a damage recipient. No damage is prevented.
    RedirectDamage {
        /// Exactly one original recipient.
        from: EventSubject,
        /// Exactly one replacement recipient.
        to: EventSubject,
        /// Expiry of this redirection.
        duration: DurationAST,
        /// Total amount that can be redirected over its lifetime.
        amount: Option<ValueExpressionAST>,
        /// `from` is a filter of permanents, read again for each damage (JSON `liveGroup`, `true`
        /// when given).
        live_group: bool,
        /// The controller is asked for each damage (JSON `optional`, `true` when given). Only with
        /// `liveGroup`.
        optional: bool,
    },
    /// CR 506.4. Remove attackers or blockers without clearing damage.
    RemoveFromCombat {
        /// The selected permanents.
        objects: ObjectSelectorAST,
        /// Attackers that only one of them blocked this combat become unblocked (`true` only).
        unblocks: bool,
    },
    /// CR 509.3c. Make unblocked attackers blocked without declaring a blocker.
    BecomeBlocked {
        /// The selected attackers.
        objects: ObjectSelectorAST,
        /// The creatures that block them from now on.
        by: Option<ObjectSelectorAST>,
    },
    /// CR 123.3. The controller places one available sticker on an owned object.
    PutSticker {
        /// Eligible recipients from which to choose one.
        objects: ObjectSelectorAST,
        /// Restrict to this kind, or allow every kind if absent.
        kind: Option<StickerKind>,
    },
    /// `REGENERATE{objects, then?}`.
    Regenerate {
        /// What gets a regeneration shield.
        objects: ObjectSelectorAST,
        /// What a triggered ability does each time an object regenerates this way (non-empty).
        /// `$copied` is that object.
        then: Option<Vec<Instruction>>,
    },
    /// Counter spells and, when specified, abilities on the stack.
    CounterSpell {
        /// Also, or only, remove activated or triggered abilities: targeted ones or, with a filter
        /// of the STACK, all that fit.
        abilities: Option<CounterAbilities>,
        /// Countered spells go directly here instead of the graveyard.
        destination: Option<CounterDestination>,
        /// Computed generic mana payment, mutually exclusive with `unless`.
        generic_unless: Option<ValueExpressionAST>,
        /// What is countered.
        objects: ObjectSelectorAST,
        /// "… unless its controller pays …" (non-empty when present).
        unless: Option<Vec<CostAST>>,
        /// Key under which the permanents whose abilities this counters are remembered; only with
        /// `abilities`.
        remember_sources: Option<String>,
    },

    // --- Counters and tokens ---
    /// `PUT_COUNTERS{objects, kind, count, divided?}`.
    PutCounters {
        /// Remaining capacity limits this placement even after replacements.
        maximum_total: Option<u32>,
        /// Divide the total among recipients instead of giving it to each.
        divided: Option<bool>,
        /// The controller may divide a smaller number (JSON `upTo`). Only when divided among
        /// targets.
        up_to: bool,
        /// Where the counters go.
        objects: ObjectSelectorAST,
        /// Counter kind (STR).
        kind: String,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `REMOVE_COUNTERS{objects, kind, count}`.
    RemoveCounters {
        /// Whose counters.
        objects: ObjectSelectorAST,
        /// Counter kind (STR).
        kind: String,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `MOVE_COUNTERS{from, to, kind, count}`.
    MoveCounters {
        /// Taken from.
        from: ObjectSelectorAST,
        /// Put on.
        to: ObjectSelectorAST,
        /// Counter kind (STR).
        kind: String,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `PROLIFERATE{choice?}`.
    Proliferate {
        /// The decision.
        choice: Option<ChoiceSpec>,
    },
    /// `CREATE_TOKEN{tokenDef | inline, count, modifiers?, controller?}`.
    CreateToken {
        /// Exactly one of `tokenDef` and `inline`.
        token: TokenSource,
        /// How many.
        count: ValueExpressionAST,
        /// Modifiers (a non-empty opaque object).
        modifiers: Option<BTreeMap<String, Value>>,
        /// Created under this player's control.
        controller: Option<PlayerSelectorAST>,
    },
    /// CR 114. Put a new emblem in the command zone for each recipient.
    CreateEmblem {
        /// The owner and controller of each new emblem.
        player: PlayerSelectorAST,
        /// The emblem's own abilities, active in the command zone.
        abilities: Vec<crate::ability::AbilityAST>,
        /// It is there only this turn (JSON `untilEndOfTurn`): an effect that lets a player do
        /// something for that long.
        until_end_of_turn: bool,
        /// Its abilities also read the links of the source of the effect (JSON
        /// `linkedToSource`, CR 607.2a), after that has left too.
        linked_to_source: bool,
    },
    /// `CREATE_PREDEFINED_TOKEN{kind, count?}`.
    CreatePredefinedToken {
        /// The predefined token kind (STR).
        kind: String,
        /// How many (absent: one).
        count: Option<ValueExpressionAST>,
    },
    /// `CREATE_COPY_TOKEN{of, count?, except?}`.
    CreateCopyToken {
        /// Copies of each selected object (one when omitted).
        count: Option<ValueExpressionAST>,
        /// What is copied.
        of: ObjectSelectorAST,
        /// Copy exceptions (a non-empty opaque object).
        except: Option<BTreeMap<String, Value>>,
    },
    /// `POPULATE`.
    Populate,
    /// `AMASS{n,subtype?,rememberAs?,player?}` (CR 701.47a, 701.47d).
    Amass {
        /// Who amasses, instead of the controller of the effect.
        player: Option<PlayerSelectorAST>,
        /// The amount.
        n: ValueExpressionAST,
        /// Canonical creature subtype. Defaults to Zombie when absent.
        subtype: Option<String>,
        /// The memory key under which the source keeps the amassed Army (JSON `rememberAs`).
        remember_as: Option<String>,
    },
    /// `INCUBATE{n}`.
    Incubate {
        /// The amount.
        n: ValueExpressionAST,
    },

    // --- Stack ---
    /// `COPY_SPELL_OR_ABILITY{objects, newTargets?, forEachTarget?, copier?, except?}`.
    CopySpellOrAbility {
        /// What is copied.
        objects: ObjectSelectorAST,
        /// "You may choose new targets" (JSON `newTargets`).
        new_targets: Option<bool>,
        /// One copy for each of these objects and players that the original could target but
        /// doesn't, with that target (CR 707.10e). Excludes `newTargets`.
        for_each_target: Option<ObjectSelectorAST>,
        /// CR 707.10. Defaults to the controller of the instruction.
        copier: Option<PlayerSelectorAST>,
        /// CR 707.9. What the copy of a spell has different (a non-empty opaque object).
        except: Option<BTreeMap<String, Value>>,
        /// Abilities that the copy of a spell and the token it becomes gain. They are no copiable
        /// values.
        grants: Option<Vec<crate::ability::AbilityAST>>,
    },
    /// `CHANGE_TARGETS{objects, choice?, newTarget? | to?}`.
    ChangeTargets {
        /// Whose targets change.
        objects: ObjectSelectorAST,
        /// The decision.
        choice: Option<ChoiceSpec>,
        /// What a new target must be beside a legal one.
        new_target: Option<Box<crate::expr::PredicateAST>>,
        /// One target changes to this object, if that is legal (CR 115.7b).
        to: Option<ObjectSelectorAST>,
    },
    /// `CAST_FROM{objects, withoutPaying?, altCost?, altCostKeyword?, additionalCost?, transformed?, exileOnGraveyard?, spendAs?, offer?, spellFilter?, maxSpells?, maxManaValue?, lands?, caster?}`.
    CastFrom {
        /// Who casts, if it isn't the controller of the effect.
        caster: Option<PlayerSelectorAST>,
        /// "Play" instead of "cast": a land card among the objects may be played too (CR 701.18b).
        lands: Option<bool>,
        /// Maximum number of spells cast (JSON `maxSpells`).
        max_spells: Option<ValueExpressionAST>,
        /// Aggregate mana value limit (JSON `maxManaValue`).
        max_mana_value: Option<ValueExpressionAST>,
        /// Optional ordered casting choices (JSON `offer`).
        offer: Option<CastOffer>,
        /// Restrict prospective spell faces (JSON `spellFilter`).
        spell_filter: Option<PredicateAST>,
        /// Replace the resulting spell's trip from the stack to a graveyard with exile.
        exile_on_graveyard: Option<bool>,
        /// A spending permission limited to this cast (JSON `spendAs`).
        spend_as: Option<SpendAs>,
        /// What may be cast.
        objects: ObjectSelectorAST,
        /// Without paying its mana cost (JSON `withoutPaying`).
        without_paying: Option<bool>,
        /// An alternative cost (JSON `altCost`, non-empty when present).
        alt_cost: Option<Vec<CostAST>>,
        /// The cost of this keyword of the spell, rather than its mana cost (JSON
        /// `altCostKeyword`). A spell without that keyword can't be cast this way.
        alt_cost_keyword: Option<String>,
        /// What is paid in addition to the other costs (JSON `additionalCost`, non-empty when
        /// present).
        additional_cost: Option<Vec<CostAST>>,
        /// Cast "transformed" or "converted", with the back face up (CR 712.8a). Absent means
        /// the front face, the default of CR 712.8.
        transformed: Option<bool>,
    },

    // --- State and designations ---
    /// `TAP_OR_UNTAP{objects, action}`.
    TapOrUntap {
        /// What is tapped or untapped.
        objects: ObjectSelectorAST,
        /// Tap or untap.
        action: TapAction,
    },
    /// `TRANSFORM{objects}`.
    Transform {
        /// What transforms.
        objects: ObjectSelectorAST,
    },
    /// `CONVERT{objects}`.
    Convert {
        /// What converts.
        objects: ObjectSelectorAST,
    },
    /// `TURN_FACE_UP{objects, profile?}`.
    TurnFaceUp {
        /// What is turned.
        objects: ObjectSelectorAST,
        /// The face-down profile (STR).
        profile: Option<String>,
    },
    /// `TURN_FACE_DOWN{objects, profile?}`.
    TurnFaceDown {
        /// What is turned.
        objects: ObjectSelectorAST,
        /// The face-down profile (STR).
        profile: Option<String>,
    },
    /// `PHASE_OUT{objects}`.
    PhaseOut {
        /// What phases out.
        objects: ObjectSelectorAST,
        /// `"until":"SOURCE_LEAVES"`: they phase in only when the source leaves the battlefield.
        until_source_leaves: bool,
        /// `"until":"SOURCE_LEAVES_OR_UNTAPS"`: they phase in also when the source becomes untapped.
        until_source_untaps: bool,
        /// `"untilVisitRoll":n`, not with `until`: they phase in only when the controller rolls n or
        /// less while rolling to visit venues.
        until_visit_roll: Option<i64>,
        /// `"tapOnPhaseIn":true`, only with `until`: they phase in tapped.
        tap_on_phase_in: bool,
    },
    /// `ATTACH{objects, to}`.
    Attach {
        /// What is attached.
        objects: ObjectSelectorAST,
        /// Attached to.
        to: ObjectSelectorAST,
    },
    /// `GAIN_CONTROL{objects, duration, player?}`.
    GainControl {
        /// What changes control.
        objects: ObjectSelectorAST,
        /// For how long.
        duration: DurationAST,
        /// The new controller (absent: the resolving object's controller).
        player: Option<PlayerSelectorAST>,
    },
    /// `EXCHANGE_CONTROL{first, second}`.
    ExchangeControl {
        /// One side.
        first: ObjectSelectorAST,
        /// The other side.
        second: ObjectSelectorAST,
    },
    /// `GOAD{objects, ends?}`.
    Goad {
        /// What is goaded.
        objects: ObjectSelectorAST,
        /// The objects are no longer goaded instead (JSON `ends`, only `true`).
        ends: bool,
    },
    /// `SET_DESIGNATION{kind, value, to?}` (monarch, initiative, day/night, …).
    SetDesignation {
        /// The designation (STR).
        kind: String,
        /// Its value.
        value: DesignationValue,
        /// Who or what receives it.
        to: Option<EventSubject>,
    },
    /// `CHAOS_ENSUES` for the current plane (CR 311.7).
    ChaosEnsues,
    /// `VENTURE`.
    Venture,
    /// `RING_TEMPTS`.
    RingTempts,
    /// `INCREASE_SPEED{player, amount?}`.
    IncreaseSpeed {
        /// Whose speed.
        player: PlayerSelectorAST,
        /// By how much (absent: one).
        amount: Option<ValueExpressionAST>,
    },
    /// `EMPOWER_ALLY{n}`.
    EmpowerAlly {
        /// The amount.
        n: ValueExpressionAST,
    },
    /// `MELD{objects}`.
    Meld {
        /// What melds.
        objects: ObjectSelectorAST,
    },
    /// `MUTATE_MERGE{objects, onto}`.
    MutateMerge {
        /// What merges.
        objects: ObjectSelectorAST,
        /// Merged onto.
        onto: ObjectSelectorAST,
    },
    /// `MANIFEST{objects, player?, shuffled?, tapped?}`.
    Manifest {
        /// Who manifests; absent: the controller of the effect.
        player: Option<PlayerSelectorAST>,
        /// What is manifested.
        objects: ObjectSelectorAST,
        /// They are a face-down pile that is shuffled first.
        shuffled: bool,
        /// They enter tapped.
        tapped: bool,
    },
    /// `CLOAK{objects, player?, shuffled?, tapped?}`.
    Cloak {
        /// Who cloaks; absent: the controller of the effect.
        player: Option<PlayerSelectorAST>,
        /// What is cloaked.
        objects: ObjectSelectorAST,
        /// They are a face-down pile that is shuffled first.
        shuffled: bool,
        /// They enter tapped.
        tapped: bool,
    },
    /// `EXPLORE{objects}`.
    Explore {
        /// What explores.
        objects: ObjectSelectorAST,
    },
    /// `CONNIVE{objects, n?}`.
    Connive {
        /// What connives.
        objects: ObjectSelectorAST,
        /// How many cards are drawn and discarded; one if absent.
        n: Option<ValueExpressionAST>,
    },
    /// `DISCOVER{n}`.
    Discover {
        /// The amount.
        n: ValueExpressionAST,
    },
    /// `BLIGHT{n,player?}`.
    Blight {
        /// Who blights; the controller if absent.
        player: Option<PlayerSelectorAST>,
        /// The amount.
        n: ValueExpressionAST,
    },
    /// `WATERBEND{cost}`.
    Waterbend {
        /// The cost (non-empty).
        cost: Vec<CostAST>,
    },

    // --- Continuous effects ---
    /// `CREATE_CONTINUOUS_EFFECT{effects, duration, lockAffectedSet?}`. An absent
    /// `lockAffectedSet` means true. `false` is rejected whenever any effect is a CHAR effect
    /// (layer 2 control included), because the set of objects such a part affects is determined
    /// when the effect begins and does not change (CR 611.2c). Lock status is per part, so
    /// `false` is accepted only when no part modifies characteristics or changes control (RULE
    /// and PLAYER effects only). Absent, true and false are three distinct values (see
    /// [`Instruction::locks_affected_set`]).
    CreateContinuousEffect {
        /// The effects (non-empty).
        effects: Vec<StaticEffect>,
        /// How long they last.
        duration: DurationAST,
        /// Whether the affected set is fixed when the effect begins (JSON `lockAffectedSet`).
        lock_affected_set: Option<bool>,
    },

    // --- Delayed and reflexive triggers ---
    /// `CREATE_DELAYED_TRIGGER{trigger, effect, captures?, oneShot, targets?, thisTurn?, duration?,
    /// uses?, player?, interveningIf?, notThisTurn?, boon?}` (CR 603.7).
    CreateDelayedTrigger {
        /// Targets chosen as this triggered ability goes onto the stack.
        targets: Option<Vec<TargetSlotAST>>,
        /// When it triggers.
        trigger: Trigger,
        /// What it does (non-empty).
        effect: Vec<Instruction>,
        /// Objects captured now and bound to `$` variables (non-empty when present).
        captures: Option<BTreeMap<String, ObjectSelectorAST>>,
        /// Whether it triggers only once (JSON `oneShot`).
        one_shot: bool,
        /// If true, expire before the next turn starts (JSON `thisTurn`).
        this_turn: Option<bool>,
        /// An explicit end of combat, cleanup, or next-turn boundary.
        duration: Option<DurationAST>,
        /// The rarer members, which stand next to the others in JSON. Never empty.
        terms: Option<Box<DelayedTerms>>,
    },
    /// `REFLEXIVE_TRIGGER{ifActionTaken|payment, effect, targets?}` (CR 603.12).
    ReflexiveTrigger {
        /// Targets chosen as this triggered ability goes onto the stack.
        targets: Option<Vec<TargetSlotAST>>,
        /// An optional cost offered once. Non-empty and exclusive with `ifActionTaken`.
        payment: Option<Vec<CostAST>>,
        /// The actions whose performance triggers it (JSON `ifActionTaken`).
        /// Empty internally, absent on the wire, only when `payment` is present.
        if_action_taken: Vec<Instruction>,
        /// What it does: non-empty, or empty and absent on the wire when `modes` is present.
        effect: Vec<Instruction>,
        /// The modes that are chosen as it goes onto the stack (CR 603.3c, 700.2b).
        modes: Option<Box<crate::ability::ModeSetAST>>,
    },

    // --- Control flow ---
    /// `IF{cond, then, else?}`.
    If {
        /// The condition.
        cond: PredicateAST,
        /// Run when it holds (non-empty).
        then: Vec<Instruction>,
        /// Run otherwise (JSON `else`, non-empty when present).
        otherwise: Option<Vec<Instruction>>,
    },
    /// `FOR_EACH{iterator, bind?, includeGone?, body}`.
    ForEach {
        /// What is iterated.
        iterator: EventSubject,
        /// The variable bound to each element (`$name`).
        bind: Option<String>,
        /// Run per element (non-empty).
        body: Vec<Instruction>,
        /// The body also runs for the objects that are gone by then, as they last existed (JSON
        /// `includeGone`). Only for an iterator that is a reference to objects.
        include_gone: bool,
    },
    /// `REPEAT{times, body, withX?}`.
    Repeat {
        /// Evaluate once in the caller's context and use as X throughout the body.
        with_x: Option<ValueExpressionAST>,
        /// How many times.
        times: ValueExpressionAST,
        /// Run each time (non-empty).
        body: Vec<Instruction>,
    },
    /// `REPEAT_WHILE{cond, maxIter, body}`: exceeding `max_iter` is an engine fault, never a
    /// silent truncation.
    RepeatWhile {
        /// Loop while this holds.
        cond: PredicateAST,
        /// The iteration bound (JSON `maxIter`, 1..=4294967295; required).
        max_iter: NonZeroU32,
        /// Run each time (non-empty).
        body: Vec<Instruction>,
    },
    /// `MAY{player, bind?, body}`.
    May {
        /// Who decides.
        player: PlayerSelectorAST,
        /// Collect independent decisions before running the body for those who agree.
        bind: Option<String>,
        /// Run if they do (non-empty).
        body: Vec<Instruction>,
    },
    /// `UNLESS{payer, cost, body, ifPaid?, mandatory?, unpaidBind?}`: "\[A\] unless \[B\]" counts as mandatory for loop
    /// detection only if no player chooses to pay B (CR 733.6).
    Unless {
        /// Attempt one required nonmana payment during resolution (CR 118.12).
        mandatory: Option<bool>,
        /// Ask each selected payer and bind all nonpayers to one shared body.
        unpaid_bind: Option<String>,
        /// Offer the cost in APNAP order until one player pays. Bind that player in ifPaid.
        first_payer: Option<String>,
        /// X defined by the payment instruction, scoped to this cost and either outcome.
        cost_x: Option<ValueExpressionAST>,
        /// The whole cost is paid this many times, all at once or not at all (CR 702.24a).
        cost_times: Option<ValueExpressionAST>,
        /// The cost is the mana cost of this object (CR 118.6); `cost` is then empty.
        mana_cost_of: Option<crate::expr::ReferenceAST>,
        /// How much less generic mana than that is paid (JSON `reduceGeneric`, CR 118.7a).
        mana_cost_less: Option<u32>,
        /// Who pays.
        payer: PlayerSelectorAST,
        /// The cost (non-empty).
        cost: Vec<CostAST>,
        /// Run when the cost is paid (non-empty if present).
        if_paid: Option<Vec<Instruction>>,
        /// Run unless the cost is paid (non-empty unless `ifPaid` is present).
        body: Vec<Instruction>,
    },
    /// `CHOOSE_MODE{chooser, min, max, modes, hidden?}`.
    ChooseMode {
        /// If true, only the chooser sees the question and the answer.
        hidden: Option<bool>,
        /// If true, chance picks the modes and nobody is asked. Not beside `hidden`.
        random: Option<bool>,
        /// Who chooses.
        chooser: PlayerSelectorAST,
        /// Least number of modes.
        min: u32,
        /// Greatest number of modes (`min <= max <= modes.len()`).
        max: u32,
        /// The modes (non-empty, distinct ids).
        modes: Vec<InstructionMode>,
    },
    /// `VOTE{voters, voterBind?, choice, store, controllerFirst?}`.
    Vote {
        /// Begin with the controller instead of the active player (CR 701.38a).
        controller_first: Option<bool>,
        /// Who votes.
        voters: PlayerSelectorAST,
        /// The variable of the voter whose candidates are read (`$name`).
        voter_bind: Option<String>,
        /// What each voter chooses.
        choice: ChoiceSpec,
        /// Where the result is stored (STR).
        store: String,
    },
    /// `REMEMBER{key, into, value | objects}`.
    Remember {
        /// Storage key (STR).
        key: String,
        /// Memory or the Linked Store.
        into: MemoryStore,
        /// Exactly one of `value` and `objects`.
        source: RememberSource,
    },

    /// `CHOOSE_FROM{choice, bind, body, pileChooser?}`. CR 608.2d. A single resolution
    /// choice binds selected objects, one player or one chosen word.
    ChooseFrom {
        /// CR 101.4. Evaluate each player's choices before running the
        /// body once with their combined selection. Local player binding.
        each_chooser: Option<String>,
        /// Additional selections per player, each using the same bounds.
        also_choose: Option<Vec<ObjectSelectorAST>>,
        /// Begin in the controller's seat instead of the active player's.
        start_with_controller: Option<bool>,
        /// CR 122.1. Not one kind is chosen: the body runs once for each kind of counter (JSON
        /// `each`). Only for COUNTER_KIND.
        each: bool,
        /// A second player who chooses between the selected pile
        /// and its complement (CR 700.3). With hidden true only
        /// the selected subset becomes public before that decision.
        pile_chooser: Option<PlayerSelectorAST>,
        /// Bounded OBJECTS with SELECTOR candidates, one PLAYER from PLAYERS,
        /// a bounded public NUMBER, or a public COLOR, CREATURE_TYPE or CARD_NAME decision.
        choice: ChoiceSpec,
        /// The variable bound to the selection for this body only.
        bind: String,
        /// Performed once, including when zero objects are chosen.
        body: Vec<Instruction>,
    },

    /// `DEAL_DAMAGE_GROUP{body}` (CR 120.2b, 608.2h).
    DealDamageGroup {
        /// Two or more simultaneous, nondivided DEAL_DAMAGE assignments.
        body: Vec<Instruction>,
    },

    /// `REMOVE_SELECTED_COUNTERS{objects, kind?, count?, upTo?}`.
    RemoveSelectedCounters {
        /// Which objects or players to remove counters from.
        objects: ObjectSelectorAST,
        /// Restrict the available counters to a particular kind.
        kind: Option<String>,
        /// Number per recipient. Omit to remove all matching counters.
        count: Option<ValueExpressionAST>,
        /// The controller may choose fewer counters, including none.
        up_to: Option<bool>,
    },
    /// `COPY_COUNTERS{from?, objects, kind?, each?, orRemove?}` (CR 122.8, 608.2h).
    CopyCounters {
        /// One object, using its last known information if it departed.
        /// When omitted, use each recipient's own counters.
        from: Option<ObjectSelectorAST>,
        /// The recipient objects or players.
        objects: ObjectSelectorAST,
        /// A counter kind to copy. When omitted, copy every kind.
        kind: Option<String>,
        /// This many of each kind that is there, instead of as many as are there.
        each: Option<u32>,
        /// `orRemove`: the controller chooses for each kind whether they are put or removed.
        or_remove: bool,
    },

    /// `LIBRARY_UNTIL{player,filter,count?,exile?,combined?,body}`. CR 701.13a, 701.20a-b.
    LibraryUntil {
        /// Execute the body once on the union of every player's results.
        combined: Option<bool>,
        /// The owner of the library.
        player: PlayerSelectorAST,
        /// The condition on each processed card.
        filter: PredicateAST,
        /// Number of matching cards to find. Absent means one.
        count: Option<ValueExpressionAST>,
        /// Exile the cards face up instead of revealing them in place.
        exile: Option<bool>,
        /// One scope with $libraryBatch, $libraryMatched, $libraryOther.
        body: Vec<Instruction>,
    },

    /// `RANDOM_TRIAL{player,action,count?,untilLoss?,uncalled?,sides?,keep?,modifier?,body?}`
    /// (CR 705–706).
    RandomTrial {
        /// Player performing the procedure.
        player: PlayerSelectorAST,
        /// Roll a die or call a coin flip.
        action: TrialAction,
        /// Die sides, numbered from one. Defaults to six for a die.
        sides: Option<NonZeroU32>,
        /// How many dice or coins there are, 1 if absent. The continuation runs once for all of
        /// them and reads `trial.total`, `trial.distinct`, `trial.even`, `trial.odd`,
        /// `trial.highest`, `trial.wins`, `trial.losses`, `trial.heads` or `trial.tails`.
        count: Option<ValueExpressionAST>,
        /// Flip until a flip is lost.
        until_loss: Option<bool>,
        /// The coins are not called, so nobody wins or loses a flip.
        uncalled: Option<bool>,
        /// Which one of several dice gives `trial.result`.
        keep: Option<TrialKeep>,
        /// Add this amount to the die result.
        modifier: Option<ValueExpressionAST>,
        /// A scoped continuation reading `trial.result` (one for a win or for uncalled heads,
        /// zero for a lost flip or for uncalled tails). Empty means no continuation.
        body: Vec<Instruction>,
    },

    /// `FOLLOW_MOVE{bind, body, before?, controllerBind?, previousBind?, arrivedIn?, everyPlayer?}`. The first action moves cards, also inside a single choice, permission or condition. The
    /// rest of the sequence can use their new public identities.
    FollowMove {
        /// Test the permanent immediately before the movement.
        before: Option<PredicateAST>,
        /// Group successful departures by former controller, binding this player.
        controller_bind: Option<String>,
        /// Original battlefield object identities for last known information.
        previous_bind: Option<String>,
        /// Variable bound over the remaining instructions.
        bind: String,
        /// If true, bind also the cards that arrived in a hidden zone (JSON `bindHidden`). For
        /// changes that belong to the physical card, which only its owner sees there.
        bind_hidden: Option<bool>,
        /// Only the departures that ended in this zone (JSON `arrivedIn`, CR 614.6).
        arrived_in: Option<Zone>,
        /// With `controller_bind`: also for the players without a departure (JSON `everyPlayer`).
        every_player: bool,
        /// A movement followed by one or more instructions.
        body: Vec<Instruction>,
    },

    /// `FOLLOW_DAMAGE{bind, body, players?}`. Bind the distinct permanent recipients
    /// of the first damage action for the remaining instructions (CR 120.8).
    FollowDamage {
        /// Bind the players who were dealt damage instead.
        players: bool,
        /// Object binding in scope only for the remaining instructions.
        bind: String,
        /// One damage action followed by one or more instructions.
        body: Vec<Instruction>,
    },

    // --- Native ---
    /// `NATIVE_EFFECT` (REQ-DSL-015): members flat beside `op`.
    NativeEffect(NativeEffectAST),
}

impl Instruction {
    /// Every `op` string, in catalogue order (REQ-DSL-010).
    pub const NAMES: [&'static str; 87] = [
        "DRAW",
        "MILL",
        "DISCARD",
        "MOVE",
        "SEARCH_LIBRARY",
        "SHUFFLE",
        "REVEAL",
        "LOOK_AT",
        "PUT_ON_TOP_OR_BOTTOM",
        "EXILE_UNTIL",
        "PLAY_PERMISSION_GRANT",
        "DEAL_DAMAGE",
        "FIGHT",
        "BITE",
        "GAIN_LIFE",
        "LOSE_LIFE",
        "SET_LIFE",
        "PREVENT",
        "DESTROY",
        "SACRIFICE",
        "REGENERATE",
        "COUNTER_SPELL",
        "PUT_COUNTERS",
        "REMOVE_COUNTERS",
        "MOVE_COUNTERS",
        "PROLIFERATE",
        "CREATE_TOKEN",
        "CREATE_PREDEFINED_TOKEN",
        "CREATE_COPY_TOKEN",
        "POPULATE",
        "AMASS",
        "INCUBATE",
        "COPY_SPELL_OR_ABILITY",
        "CHANGE_TARGETS",
        "CAST_FROM",
        "TAP_OR_UNTAP",
        "TRANSFORM",
        "CONVERT",
        "TURN_FACE_UP",
        "TURN_FACE_DOWN",
        "PHASE_OUT",
        "ATTACH",
        "GAIN_CONTROL",
        "EXCHANGE_CONTROL",
        "GOAD",
        "SET_DESIGNATION",
        "VENTURE",
        "RING_TEMPTS",
        "INCREASE_SPEED",
        "EMPOWER_ALLY",
        "MELD",
        "MUTATE_MERGE",
        "MANIFEST",
        "CLOAK",
        "EXPLORE",
        "CONNIVE",
        "DISCOVER",
        "BLIGHT",
        "WATERBEND",
        "CREATE_CONTINUOUS_EFFECT",
        "CREATE_DELAYED_TRIGGER",
        "REFLEXIVE_TRIGGER",
        "IF",
        "FOR_EACH",
        "REPEAT",
        "REPEAT_WHILE",
        "MAY",
        "UNLESS",
        "CHOOSE_MODE",
        "VOTE",
        "REMEMBER",
        "NATIVE_EFFECT",
        "CHOOSE_FROM",
        "DEAL_DAMAGE_GROUP",
        "COPY_COUNTERS",
        "LIBRARY_UNTIL",
        "RANDOM_TRIAL",
        "CHAOS_ENSUES",
        "REMOVE_SELECTED_COUNTERS",
        "FOLLOW_MOVE",
        "REMOVE_FROM_COMBAT",
        "EXCHANGE_LIFE",
        "REDIRECT_DAMAGE",
        "CREATE_EMBLEM",
        "FOLLOW_DAMAGE",
        "BECOME_BLOCKED",
        "PUT_STICKER",
    ];

    /// The `op` string of this instruction, e.g. `"DEAL_DAMAGE"` (REQ-DSL-010).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Instruction::Draw { .. } => "DRAW",
            Instruction::Mill { .. } => "MILL",
            Instruction::Discard { .. } => "DISCARD",
            Instruction::Move { .. } => "MOVE",
            Instruction::SearchLibrary { .. } => "SEARCH_LIBRARY",
            Instruction::Shuffle { .. } => "SHUFFLE",
            Instruction::Reveal { .. } => "REVEAL",
            Instruction::LookAt { .. } => "LOOK_AT",
            Instruction::PutOnTopOrBottom { .. } => "PUT_ON_TOP_OR_BOTTOM",
            Instruction::ExileUntil { .. } => "EXILE_UNTIL",
            Instruction::PlayPermissionGrant { .. } => "PLAY_PERMISSION_GRANT",
            Instruction::DealDamage { .. } => "DEAL_DAMAGE",
            Instruction::Fight { .. } => "FIGHT",
            Instruction::Bite { .. } => "BITE",
            Instruction::GainLife { .. } => "GAIN_LIFE",
            Instruction::LoseLife { .. } => "LOSE_LIFE",
            Instruction::SetLife { .. } => "SET_LIFE",
            Instruction::RedirectDamage { .. } => "REDIRECT_DAMAGE",
            Instruction::ExchangeLife { .. } => "EXCHANGE_LIFE",
            Instruction::Prevent { .. } => "PREVENT",
            Instruction::Destroy { .. } => "DESTROY",
            Instruction::Sacrifice { .. } => "SACRIFICE",
            Instruction::BecomeBlocked { .. } => "BECOME_BLOCKED",
            Instruction::Regenerate { .. } => "REGENERATE",
            Instruction::PutSticker { .. } => "PUT_STICKER",
            Instruction::RemoveFromCombat { .. } => "REMOVE_FROM_COMBAT",
            Instruction::CounterSpell { .. } => "COUNTER_SPELL",
            Instruction::PutCounters { .. } => "PUT_COUNTERS",
            Instruction::RemoveCounters { .. } => "REMOVE_COUNTERS",
            Instruction::MoveCounters { .. } => "MOVE_COUNTERS",
            Instruction::Proliferate { .. } => "PROLIFERATE",
            Instruction::CreateToken { .. } => "CREATE_TOKEN",
            Instruction::CreatePredefinedToken { .. } => "CREATE_PREDEFINED_TOKEN",
            Instruction::CreateCopyToken { .. } => "CREATE_COPY_TOKEN",
            Instruction::CreateEmblem { .. } => "CREATE_EMBLEM",
            Instruction::Populate => "POPULATE",
            Instruction::Amass { .. } => "AMASS",
            Instruction::Incubate { .. } => "INCUBATE",
            Instruction::CopySpellOrAbility { .. } => "COPY_SPELL_OR_ABILITY",
            Instruction::ChangeTargets { .. } => "CHANGE_TARGETS",
            Instruction::CastFrom { .. } => "CAST_FROM",
            Instruction::TapOrUntap { .. } => "TAP_OR_UNTAP",
            Instruction::Transform { .. } => "TRANSFORM",
            Instruction::Convert { .. } => "CONVERT",
            Instruction::TurnFaceUp { .. } => "TURN_FACE_UP",
            Instruction::TurnFaceDown { .. } => "TURN_FACE_DOWN",
            Instruction::PhaseOut { .. } => "PHASE_OUT",
            Instruction::Attach { .. } => "ATTACH",
            Instruction::GainControl { .. } => "GAIN_CONTROL",
            Instruction::ExchangeControl { .. } => "EXCHANGE_CONTROL",
            Instruction::Goad { .. } => "GOAD",
            Instruction::SetDesignation { .. } => "SET_DESIGNATION",
            Instruction::ChaosEnsues => "CHAOS_ENSUES",
            Instruction::RemoveSelectedCounters { .. } => "REMOVE_SELECTED_COUNTERS",
            Instruction::Venture => "VENTURE",
            Instruction::RingTempts => "RING_TEMPTS",
            Instruction::IncreaseSpeed { .. } => "INCREASE_SPEED",
            Instruction::EmpowerAlly { .. } => "EMPOWER_ALLY",
            Instruction::Meld { .. } => "MELD",
            Instruction::MutateMerge { .. } => "MUTATE_MERGE",
            Instruction::Manifest { .. } => "MANIFEST",
            Instruction::Cloak { .. } => "CLOAK",
            Instruction::Explore { .. } => "EXPLORE",
            Instruction::Connive { .. } => "CONNIVE",
            Instruction::Discover { .. } => "DISCOVER",
            Instruction::Blight { .. } => "BLIGHT",
            Instruction::Waterbend { .. } => "WATERBEND",
            Instruction::CreateContinuousEffect { .. } => "CREATE_CONTINUOUS_EFFECT",
            Instruction::CreateDelayedTrigger { .. } => "CREATE_DELAYED_TRIGGER",
            Instruction::ReflexiveTrigger { .. } => "REFLEXIVE_TRIGGER",
            Instruction::If { .. } => "IF",
            Instruction::ForEach { .. } => "FOR_EACH",
            Instruction::Repeat { .. } => "REPEAT",
            Instruction::RepeatWhile { .. } => "REPEAT_WHILE",
            Instruction::May { .. } => "MAY",
            Instruction::Unless { .. } => "UNLESS",
            Instruction::ChooseMode { .. } => "CHOOSE_MODE",
            Instruction::Vote { .. } => "VOTE",
            Instruction::Remember { .. } => "REMEMBER",
            Instruction::NativeEffect(_) => "NATIVE_EFFECT",
            Instruction::ChooseFrom { .. } => "CHOOSE_FROM",
            Instruction::FollowMove { .. } => "FOLLOW_MOVE",
            Instruction::FollowDamage { .. } => "FOLLOW_DAMAGE",
            Instruction::DealDamageGroup { .. } => "DEAL_DAMAGE_GROUP",
            Instruction::CopyCounters { .. } => "COPY_COUNTERS",
            Instruction::LibraryUntil { .. } => "LIBRARY_UNTIL",
            Instruction::RandomTrial { .. } => "RANDOM_TRIAL",
        }
    }

    /// Whether this instruction fixes the set of objects its continuous effect affects when the
    /// effect begins (REQ-DSL-010, REQ-LAYER-003, CR 611.2c): for `CREATE_CONTINUOUS_EFFECT`,
    /// `true` when `lockAffectedSet` is absent or `true`, or when any effect is a CHAR effect
    /// (layer 2 control included; `false` is rejected for those at decode and encode); `false`
    /// only for a RULE/PLAYER-only instruction with `lockAffectedSet:false`. Every other
    /// instruction creates no continuous effect and returns `false`.
    #[must_use]
    pub fn locks_affected_set(&self) -> bool {
        match self {
            Instruction::CreateContinuousEffect {
                effects,
                lock_affected_set,
                ..
            } => {
                if !matches!(lock_affected_set, Some(false)) {
                    return true;
                }
                effects.iter().any(|e| matches!(e, StaticEffect::Char(_)))
            }
            _ => false,
        }
    }
}

impl Serialize for Instruction {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

impl Serialize for TokenSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

impl Serialize for RememberSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

impl Serialize for InstructionMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(
    Instruction,
    TokenSource,
    RememberSource,
    DesignationValue,
    InstructionMode,
);
