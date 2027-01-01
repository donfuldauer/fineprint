// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! References, selectors, predicates and integer value expressions of the card DSL
//! (REQ-DSL-003, REQ-CORE-006, SRS §14.4.0).
//!
//! The JSON form of every type is the FP-011 wire contract (docs/DECISIONS.md, "#12 FP-011 —
//! Wire catalogue"). Decoding is strict: unknown and missing members, a present `null` on an
//! optional member, unknown identifier strings, empty free-form strings, non-integer numbers and
//! input nested deeper than [`crate::canonical::MAX_DEPTH`] are all errors, never panics. Every
//! value has exactly one JSON spelling, so, for every value nested within
//! [`crate::canonical::MAX_DEPTH`], `decode(encode(x)) == x`, and the RFC 8785 form of a decoded
//! document is the canonical form of the value.
//!
//! Serialisation re-checks the invariants a hand-built value could break (empty strings,
//! duplicate zones, an empty `AND`, a filter selector with neither zones nor a predicate) and
//! fails instead of writing JSON that would not decode because of those value-level invariants.
//! Nesting depth is the exception: these re-checks are value-level only and do not check it. A hand-built value nested deeper than
//! [`crate::canonical::MAX_DEPTH`] (127 open containers) can be written by a plain
//! `serde_json::to_vec`/`to_string` but will not decode. Callers who need output that is
//! guaranteed to reload must use [`crate::canonical::to_canonical_vec`], which checks depth.
//!
//! Everything numeric is an `i64` within ±(2^53 − 1) or a `u32` slot; nothing here is evaluated
//! (the interpreter is another unit).

use serde::ser::{SerializeMap, Serializer};
use serde::{Serialize, ser};
use serde_json::Value;

use self::json::{
    AsMap, FromJson, JResult, Members, Obj, array_of, check_bound_var, check_free_str, check_int,
    deserialize_via_from_json, free_str, int_of, ser_check, single_member, str_of, tagged, u32_of,
    wire_enum,
};

pub(crate) mod json;

#[cfg(test)]
pub(crate) mod tests;

wire_enum! {
    /// A game zone (REQ-DSL-003).
    Zone {
        /// `LIBRARY`.
        Library => "LIBRARY",
        /// `HAND`.
        Hand => "HAND",
        /// `BATTLEFIELD`.
        Battlefield => "BATTLEFIELD",
        /// `GRAVEYARD`.
        Graveyard => "GRAVEYARD",
        /// `STACK`.
        Stack => "STACK",
        /// `EXILE`.
        Exile => "EXILE",
        /// `COMMAND`.
        Command => "COMMAND",
        /// `ANTE`.
        Ante => "ANTE",
        /// `OUTSIDE_GAME`.
        OutsideGame => "OUTSIDE_GAME",
    }
}

wire_enum! {
    /// An integer comparison operator (REQ-DSL-003).
    Cmp {
        /// `EQ`: equal.
        Eq => "EQ",
        /// `NE`: not equal.
        Ne => "NE",
        /// `LT`: less than.
        Lt => "LT",
        /// `LE`: less than or equal.
        Le => "LE",
        /// `GT`: greater than.
        Gt => "GT",
        /// `GE`: greater than or equal.
        Ge => "GE",
    }
}

wire_enum! {
    /// An integer operator of `MATH` (REQ-DSL-003, REQ-CORE-006).
    MathOp {
        /// `ADD`.
        Add => "ADD",
        /// `SUB`.
        Sub => "SUB",
        /// `MUL`.
        Mul => "MUL",
        /// `DIV_FLOOR`: division rounded toward negative infinity.
        DivFloor => "DIV_FLOOR",
        /// `DIV_CEIL`: division rounded toward positive infinity.
        DivCeil => "DIV_CEIL",
        /// `MIN`.
        Min => "MIN",
        /// `MAX`.
        Max => "MAX",
    }
}

wire_enum! {
    /// Reduction over the defined values of one characteristic (REQ-DSL-003).
    AggregateOp {
        /// Sum the values.
        Sum => "SUM",
        /// Greatest value.
        Max => "MAX",
        /// Least value.
        Min => "MIN",
    }
}

wire_enum! {
    /// Numeric characteristic read by `AGGREGATE` (REQ-DSL-003).
    AggregateAttr {
        /// Symbols of one color in the mana cost, before devotion modifiers.
        ManaSymbols => "MANA_SYMBOLS",
        /// Per-object counter total, optionally restricted by counterKind.
        Counters => "COUNTERS",
        /// Object power.
        Power => "POWER",
        /// Object toughness.
        Toughness => "TOUGHNESS",
        /// Object mana value.
        ManaValue => "MANA_VALUE",
    }
}

wire_enum! {
    /// A characteristic counted by `DISTINCT` (REQ-DSL-003).
    DistinctAttr {
        /// `CARD_TYPE`.
        CardType => "CARD_TYPE",
        /// `SUBTYPE`.
        Subtype => "SUBTYPE",
        /// `SUPERTYPE`.
        Supertype => "SUPERTYPE",
        /// `COLOR`.
        Color => "COLOR",
        /// `NAME`.
        Name => "NAME",
        /// `MANA_VALUE`.
        ManaValue => "MANA_VALUE",
        /// `POWER`.
        Power => "POWER",
        /// `TOUGHNESS`.
        Toughness => "TOUGHNESS",
        /// `CREATURE_TYPE`: the subtypes that are creature types.
        CreatureType => "CREATURE_TYPE",
        /// `COUNTER_KIND`: the kinds of the counters on the objects.
        CounterKind => "COUNTER_KIND",
        /// `MANA_COST`: the symbols of the mana cost; an object without one has none.
        ManaCost => "MANA_COST",
    }
}

wire_enum! {
    /// The key a selector's `ordering` sorts by (REQ-DSL-003).
    OrderKey {
        /// `TIMESTAMP`.
        Timestamp => "TIMESTAMP",
        /// `MANA_VALUE`.
        ManaValue => "MANA_VALUE",
        /// `POWER`.
        Power => "POWER",
        /// `TOUGHNESS`.
        Toughness => "TOUGHNESS",
        /// `ZONE_POSITION`.
        ZonePosition => "ZONE_POSITION",
    }
}

wire_enum! {
    /// Sort direction of a selector's `ordering` (REQ-DSL-003).
    Direction {
        /// `ASC`: ascending.
        Asc => "ASC",
        /// `DESC`: descending.
        Desc => "DESC",
    }
}

wire_enum! {
    /// A group of players named without a reference (REQ-DSL-003).
    PlayerGroup {
        /// `ALL_PLAYERS`.
        AllPlayers => "ALL_PLAYERS",
        /// Every player other than the controller, including teammates.
        OtherPlayers => "OTHER_PLAYERS",
        /// The controller and the controller's teammates.
        YourTeam => "YOUR_TEAM",
        /// The controller's teammates, excluding the controller.
        Teammates => "TEAMMATES",
        /// Next seated player clockwise from the controller (CR 103.1).
        PlayerOnLeft => "PLAYER_ON_LEFT",
        /// Previous seated player clockwise from the controller.
        PlayerOnRight => "PLAYER_ON_RIGHT",
        /// Every player whom an attacking creature attacks, directly or through a permanent
        /// (CR 508.5), whatever the source of the ability is.
        DefendingPlayers => "DEFENDING_PLAYERS",
    }
}

/// A word an AST node depends on (REQ-DSL-003, REQ-DSL-012, SRS §14.5): either a rewritable text
/// token of the face, by id (`{"textToken":"t14"}`), a scoped choice, or a fixed name (`{"name":"..."}`). Names
/// are not checked against any vocabulary here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WordRef {
    /// `{"textToken": id}`: reads the current value of a text token (rewritable by
    /// text-changing effects, CR 612).
    TextToken(String),
    /// `{"chosen": var}`: the word chosen by an enclosing CHOOSE_FROM.
    Chosen(String),
    /// `{"name": word}`: a fixed word.
    Name(String),
}

/// A player or object named relative to the ability (REQ-DSL-003, SRS §14.4.0). JSON:
/// `{"ref":NAME}` plus the variant's parameter member, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceAST {
    /// `SELF`: the object the ability belongs to.
    SelfRef,
    /// `GRANT_SOURCE`: the specific object that granted this ability (CR 201.5).
    GrantSource {
        /// Set only by the engine. Printed templates omit this member.
        object: Option<u64>,
    },
    /// `AFFECTED`: each object that a power or toughness change applies to, on its own. Only the
    /// `power` and `toughness` of a `MODIFY_PT` or `SET_BASE_PT` can name it. In a COMPARE that
    /// tests a player, it is that player.
    Affected,
    /// `SOURCE_LKI`: the source as it last existed.
    SourceLki,
    /// `CONTROLLER`.
    Controller,
    /// `OWNER`.
    Owner,
    /// `ACTIVE_PLAYER`.
    ActivePlayer,
    /// `LEFT_OPPONENT`: the first opponent after the controller in turn order.
    LeftOpponent,
    /// `DEFENDING_PLAYER`.
    DefendingPlayer,
    /// `ENCHANTED`.
    Enchanted,
    /// `EQUIPPED`.
    Equipped,
    /// `ATTACHED_TO`.
    AttachedTo,
    /// `THAT_PLAYER`.
    ThatPlayer,
    /// `EACH_OPPONENT`.
    EachOpponent,
    /// `DESIGNATED_PLAYER` with member `kind`: the player who is the monarch or has the initiative,
    /// nobody while no player does.
    DesignatedPlayer {
        /// One of [`PLAYER_DESIGNATIONS`].
        kind: String,
    },
    /// `TARGET` with member `slot`: the target in that slot.
    Target {
        /// Target slot index.
        slot: u32,
    },
    /// `CHOSEN` with member `key`: a value chosen earlier.
    Chosen {
        /// Choice key (non-empty).
        key: String,
    },
    /// `BOUND` with member `var`: a bound variable (`$` then `A-Z a-z 0-9 _`).
    Bound {
        /// Variable name including the `$`.
        var: String,
    },
    /// `LINKED` with member `linkId`: the object a linked ability refers to.
    Linked {
        /// Link id (non-empty).
        link_id: String,
    },
    /// `REMEMBERED` with member `key`.
    Remembered {
        /// Memory key (non-empty).
        key: String,
    },
    /// `CONTROLLER_OF` an object, including a prior target.
    ControllerOf {
        /// The object whose controller is requested.
        of: Box<ReferenceAST>,
    },
    /// `DEFENDING_PLAYER_OF` an attacker: the player it attacks, directly or through a permanent
    /// (CR 508.5).
    DefendingPlayerOf {
        /// The attacking creature.
        of: Box<ReferenceAST>,
    },
    /// `ATTACK_TARGET_OF` a current attacker (CR 508.7a).
    AttackTargetOf {
        /// The attacking object.
        of: Box<ReferenceAST>,
    },
    /// `OWNER_OF` an object, including a prior target.
    OwnerOf {
        /// The object whose owner is requested.
        of: Box<ReferenceAST>,
    },
}

/// The designations that `DESIGNATED_PLAYER` can ask for (REQ-DSL-003): one player has each.
pub const PLAYER_DESIGNATIONS: [&str; 3] = ["monarch", "initiative", "defending"];

fn check_player_designation(kind: &str) -> JResult<()> {
    if PLAYER_DESIGNATIONS.contains(&kind) {
        Ok(())
    } else {
        Err(format!("no single player has the designation {kind:?}"))
    }
}

/// Selects players (REQ-DSL-003): a reference (`{"ref":...}`) or a group
/// (`{"players":"ALL_PLAYERS"}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerSelectorAST {
    /// A reference; whether it names a player is the toolchain's check.
    Ref(ReferenceAST),
    /// A group of players.
    Players(PlayerGroup),
}

/// A selector's sort order (REQ-DSL-003): `{"by": OrderKey, "direction": Direction}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Ordering {
    /// Sort key.
    pub by: OrderKey,
    /// Sort direction.
    pub direction: Direction,
}

/// The filter form of an [`ObjectSelectorAST`] (REQ-DSL-003): at least one of `zones` and
/// `predicate`; the predicate's members are written flat in the selector object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorFilter {
    /// Zones searched (non-empty, distinct, order kept); `None` means the toolchain default.
    pub zones: Option<Vec<Zone>>,
    /// How many objects are picked.
    pub count: Option<Box<ValueExpressionAST>>,
    /// Sort order of the candidates.
    pub ordering: Option<Ordering>,
    /// The test each object must pass.
    pub predicate: Option<Box<PredicateAST>>,
}

/// Picks objects (REQ-DSL-003, SRS §14.4.0): a reference, or zones plus a predicate tree with an
/// optional `count` and `ordering`, e.g. `{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectSelectorAST {
    /// Reference form: the object is exactly a [`ReferenceAST`].
    Ref(ReferenceAST),
    /// Filter form.
    Filter(SelectorFilter),
}

wire_enum! {
    /// Characteristic compared by `SHARES` (REQ-DSL-003).
    SharedAttr {
        /// A common name.
        Name => "NAME",
        /// At least one common color.
        Color => "COLOR",
        /// Any card type.
        CardType => "CARD_TYPE",
        /// Any permanent type.
        PermanentType => "PERMANENT_TYPE",
        /// A subtype in the creature vocabulary.
        CreatureType => "CREATURE_TYPE",
        /// A subtype in the land vocabulary.
        LandType => "LAND_TYPE",
    }
}

wire_enum! {
    /// A kind of ability that `HAS_ABILITY` asks for (REQ-DSL-003).
    AbilityKindWanted {
        /// A mana ability, those of the basic land types included (CR 605.1a, 605.1b).
        Mana => "MANA",
        /// An activated ability that isn't a mana ability, also one that a keyword stands for.
        NonmanaActivated => "NONMANA_ACTIVATED",
        /// An exhaust ability.
        Exhaust => "EXHAUST",
        /// An activated ability with {T} in its cost, mana abilities included (CR 602.1).
        TapCost => "TAP_COST",
    }
}

/// Refuses the predicate `COULD_BE_TARGET_OF` in `v`. What a target, a keyword or a rule is about
/// is read to find the legal targets, so there the predicate would ask about itself.
pub(crate) fn check_no_target_test(v: &Value, what: &str) -> JResult<()> {
    fn found(v: &Value) -> bool {
        match v {
            Value::Object(map) => {
                map.get("pred")
                    .is_some_and(|p| p == "COULD_BE_TARGET_OF" || p == "COULD_BE_ENCHANTED_BY")
                    || map.values().any(found)
            }
            Value::Array(items) => items.iter().any(found),
            _ => false,
        }
    }
    if found(v) {
        return Err(format!(
            "COULD_BE_TARGET_OF and COULD_BE_ENCHANTED_BY can't stand in {what}"
        ));
    }
    Ok(())
}

wire_enum! {
    /// The candidate's relationship to an executed damage event (REQ-DSL-003).
    DamageRole {
        /// The candidate dealt damage.
        Dealt => "DEALT",
        /// The candidate was dealt damage.
        Received => "RECEIVED",
        /// The candidate dealt damage to the controller of this effect.
        DealtToController => "DEALT_TO_CONTROLLER",
        /// The candidate dealt damage to an opponent of this effect's controller.
        DealtToOpponent => "DEALT_TO_OPPONENT",
        /// The candidate dealt damage to a player.
        DealtToPlayer => "DEALT_TO_PLAYER",
        /// The candidate dealt damage to a creature.
        DealtToCreature => "DEALT_TO_CREATURE",
        /// The candidate dealt damage to the source of this effect.
        DealtToSource => "DEALT_TO_SOURCE",
        /// The candidate was dealt damage by the source of this effect.
        ReceivedFromSource => "RECEIVED_FROM_SOURCE",
    }
}

wire_enum! {
    /// Why a card was put into its zone, for `PUT_INTO_ZONE_THIS_TURN` (REQ-DSL-003).
    PutCause {
        /// It was discarded.
        Discard => "DISCARD",
        /// It was milled.
        Mill => "MILL",
        /// It was sacrificed.
        Sacrifice => "SACRIFICE",
        /// It was put into the graveyard as a player surveilled.
        Surveil => "SURVEIL",
    }
}

wire_enum! {
    /// The candidate's part in a block, for `BLOCK_PAIR_THIS_TURN` (REQ-DSL-003).
    BlockRole {
        /// The candidate blocked the other creature.
        Blocked => "BLOCKED",
        /// The candidate was blocked by the other creature.
        BlockedBy => "BLOCKED_BY",
        /// Either of them.
        Either => "EITHER",
    }
}

wire_enum! {
    /// Whose damage `DAMAGE_THIS_TURN` adds up separately (REQ-DSL-003).
    DamagePer {
        /// Each source.
        Source => "SOURCE",
        /// Each recipient.
        Recipient => "RECIPIENT",
        /// Each source with each recipient: what one source dealt to one recipient.
        Pair => "PAIR",
    }
}

wire_enum! {
    /// The turns that `DAMAGE_THIS_TURN` looks at instead of this one (REQ-DSL-003).
    DamageTurns {
        /// Only the turn before this one.
        LastTurn => "LAST_TURN",
        /// Every turn after the last ended turn of the controller of the effect, with this one; all
        /// turns of the game if there was none.
        SinceYourLastTurn => "SINCE_YOUR_LAST_TURN",
    }
}

wire_enum! {
    /// Whose numbers a history query keeps apart: it gives the greatest one (REQ-DSL-003).
    HistoryPer {
        /// Each opponent of the controller of the effect.
        Opponent => "OPPONENT",
        /// Not a player: the sum of the power of the objects, as they last were on the battlefield.
        /// Only for `ZONE_CHANGES_THIS_TURN`.
        Power => "POWER",
    }
}

wire_enum! {
    /// What a player did, for `SCRIED_OR_SURVEILLED_THIS_TURN` (REQ-DSL-003).
    LibraryLook {
        /// Scried.
        Scry => "SCRY",
        /// Surveilled.
        Surveil => "SURVEIL",
    }
}

wire_enum! {
    /// What `DAMAGE_THIS_TURN` counts instead of damage (REQ-DSL-003).
    DamageCount {
        /// The different sources.
        Sources => "SOURCES",
        /// The different recipients.
        Recipients => "RECIPIENTS",
    }
}

/// The body of the `DAMAGE_THIS_TURN` history query (REQ-DSL-003). Every member is optional; `per`
/// and `count` exclude each other.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageHistory {
    /// Only damage from an object that this describes.
    pub source: Option<Box<PredicateAST>>,
    /// Only damage to an object or player that this describes.
    pub recipient: Option<Box<PredicateAST>>,
    /// Only combat damage (true) or only noncombat damage (false).
    pub combat: Option<bool>,
    /// Look at the excess damage instead of all damage.
    pub excess: bool,
    /// The greatest total of one source or recipient instead of the sum.
    pub per: Option<DamagePer>,
    /// The number of sources or recipients instead of damage.
    pub count: Option<DamageCount>,
    /// Other turns than this one.
    pub turns: Option<DamageTurns>,
}

/// The most names that one `HAS_NAME` can list, enough for those first printed in one expansion.
pub const MAX_NAMES: usize = 1000;

fn check_name_list(names: &std::collections::BTreeSet<String>) -> JResult<()> {
    if names.is_empty() || names.len() > MAX_NAMES {
        return Err(format!("names holds 1 to {MAX_NAMES} names"));
    }
    names.iter().try_for_each(|n| check_free_str(n, "a name"))
}

/// The `names` of `HAS_NAME`: different ones, in order, so that one set has one form.
fn name_list(v: &Value) -> JResult<std::collections::BTreeSet<String>> {
    let listed = array_of(v, "names")?.iter().map(|n| free_str(n, "a name"));
    let listed = listed.collect::<JResult<Vec<_>>>()?;
    if !listed.is_sorted_by(|a, b| a < b) {
        return Err("names are in ascending order, each once".into());
    }
    let names = listed.into_iter().collect();
    check_name_list(&names)?;
    Ok(names)
}

/// A test on an object or player (REQ-DSL-003, SRS §14.4.0): a boolean `op` node or a `pred`
/// node with the members its name requires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PredicateAST {
    /// `{"op":"AND","conditions":[...]}` (at least one).
    And(Vec<PredicateAST>),
    /// `{"op":"OR","conditions":[...]}` (at least one).
    Or(Vec<PredicateAST>),
    /// `{"op":"NOT","condition":P}`.
    Not(Box<PredicateAST>),
    /// `IS_CREATURE`.
    IsCreature,
    /// `IS_LAND`.
    IsLand,
    /// `IS_PERMANENT`.
    IsPermanent,
    /// `IS_PLAYER`.
    IsPlayer,
    /// `IS_CARD_OR_TOKEN`.
    IsCardOrToken,
    /// `IS_TOKEN`.
    IsToken,
    /// `IS_COLORLESS`.
    IsColorless,
    /// `HAS_ADVENTURE`: the card has an Adventure, whatever it is now (CR 715.2a).
    HasAdventure,
    /// `IS_DOUBLE_FACED`: the card or token has a face on each side, a meld card not.
    IsDoubleFaced,
    /// `HAS_ABILITY` with `kind`: the object has an ability of that kind.
    HasAbility {
        /// The kind.
        kind: AbilityKindWanted,
    },
    /// `COULD_PRODUCE` with `mana`: the land could produce mana of that type (CR 106.7).
    CouldProduce {
        /// One of {W}, {U}, {B}, {R}, {G} and {C}.
        mana: crate::mana::ManaSymbol,
    },
    /// `COULD_BE_TARGET_OF` with a reference written flat: the spell or ability that the reference
    /// names could have this object as the target of each of its slots, and doesn't target it.
    CouldBeTargetOf {
        /// The spell or ability on the stack.
        reference: ReferenceAST,
    },
    /// `TARGETS` with `matches`: the spell or ability on the stack has a target for which the
    /// predicate holds, a player or an object (CR 115.1).
    Targets {
        /// The test of one target.
        matches: Box<PredicateAST>,
        /// Every target is the same player or object (JSON `only`, true or absent; CR 115.9b).
        only: bool,
        /// The spell or ability on the stack that is asked about instead of the tested object, for
        /// a condition of an effect.
        of: Option<ReferenceAST>,
    },
    /// `TARGETED_BY` with `matches`: the object is a target of an ability on the stack whose source
    /// satisfies the predicate. Spells don't count.
    TargetedBy {
        /// The test of the source, as it is or last was.
        matches: Box<PredicateAST>,
    },
    /// `CONTROLLER_MATCHES` with `matches`: the predicate holds for the player who controls the
    /// object. `AFFECTED` names that player in a comparison.
    ControllerMatches {
        /// The test of the player.
        matches: Box<PredicateAST>,
    },
    /// `IS_MULTICOLORED`.
    IsMulticolored,
    /// `FACE_UP`.
    FaceUp,
    /// `FACE_DOWN`.
    FaceDown,
    /// `TAPPED`.
    Tapped,
    /// `UNTAPPED`.
    Untapped,
    /// `ATTACKING`.
    Attacking,
    /// `BLOCKING`.
    Blocking,
    /// `BLOCKED` (CR 509.1h).
    Blocked,
    /// `UNBLOCKED` (CR 509.1h).
    Unblocked,
    /// `BLOCKS` (CR 509.1g).
    Blocks {
        /// The attacker this creature is blocking.
        reference: ReferenceAST,
    },
    /// `BLOCKED_BY` (CR 509.1g).
    BlockedBy {
        /// The blocker assigned to this attacker.
        reference: ReferenceAST,
    },
    /// `ENTERED_THIS_TURN`.
    EnteredThisTurn,
    /// `ENTERED_SINCE_YOUR_LAST_TURN`: after the last ended turn of the controller of the effect.
    EnteredSinceYourLastTurn,
    /// `DAMAGE_THIS_TURN`, using the identity of this incarnation.
    DamageThisTurn {
        /// The candidate's role in the damage event.
        role: DamageRole,
        /// Restrict to combat (true) or noncombat (false) damage when supplied.
        combat: Option<bool>,
    },
    /// `PUT_INTO_ZONE_THIS_TURN`: the card came to the zone it is in this turn (CR 400.7).
    PutIntoZoneThisTurn {
        /// The zone it came from.
        from: Option<Zone>,
        /// A zone it did not come from (JSON member `notFrom`).
        not_from: Option<Zone>,
        /// Why it was put there.
        cause: Option<PutCause>,
        /// Only during the present combat phase (JSON member `thisCombat`, always `true`).
        this_combat: bool,
    },
    /// `BLOCK_PAIR_THIS_TURN`: the creature blocked or was blocked by another one this turn.
    BlockPairThisTurn {
        /// The candidate's part in the block.
        role: BlockRole,
        /// The other creature, as it was then.
        with: Option<Box<PredicateAST>>,
        /// Only blocks of the present combat phase (JSON member `thisCombat`, always `true`).
        this_combat: bool,
    },
    /// `ATTACKED_BY`: the player was attacked directly by that creature (CR 508.1b).
    AttackedBy {
        /// The creature.
        reference: ReferenceAST,
        /// In the last combat in which the controller of the effect declared attackers, instead of
        /// this turn (JSON member `lastCombat`, always `true`).
        last_combat: bool,
    },
    /// `WAS_ATTACHED_TO`: the permanent was attached to that object as the object left the
    /// battlefield, or is attached to it now (CR 608.2h). In another zone it is asked of the card
    /// that the attached permanent became.
    WasAttachedTo {
        /// The object.
        reference: ReferenceAST,
    },
    /// `HAD_ATTACHED`: an object that `matches` describes is attached to the permanent, or was as it
    /// left the battlefield (CR 608.2h).
    HadAttached {
        /// The test of the attached object, as it is or as it last was.
        matches: Box<PredicateAST>,
    },
    /// `DAMAGED_THIS_GAME`: the player or object was dealt damage in any turn of the game by an
    /// object that `by` describes, as it is or as it last was.
    DamagedThisGame {
        /// The source of the damage.
        by: Box<PredicateAST>,
        /// Only combat damage (true) or only noncombat damage (false).
        combat: Option<bool>,
        /// Only damage of this turn (JSON member `thisTurn`, always `true`).
        this_turn: bool,
    },
    /// `HAS_ABILITY_ID`: the object has an ability with this `abilityId`, its own or granted.
    HasAbilityId {
        /// The identifier.
        id: String,
    },
    /// `CREWED_THIS_TURN`: the creature was tapped to crew or saddle that permanent this turn.
    CrewedThisTurn {
        /// The permanent whose crew or saddle ability it was tapped for.
        reference: ReferenceAST,
    },
    /// `COUNTERS_PUT_THIS_TURN`: a counter was put on this very object this turn.
    CountersPutThisTurn {
        /// Only counters of this kind.
        kind: Option<String>,
        /// Only counters that one of these players put.
        by: Option<PlayerSelectorAST>,
    },
    /// `ATTACKED_LAST_TURN`: the player attacked one of these players directly during the last
    /// turn that the player had.
    AttackedLastTurn {
        /// Who was attacked.
        defender: PlayerSelectorAST,
    },
    /// `ATTACKED_THIS_TURN`: the creature, or a creature of the player, was declared as an attacker
    /// of one of these players this turn.
    AttackedThisTurn {
        /// Who was attacked.
        defender: PlayerSelectorAST,
        /// `includeControlledLuminaries`: an attack on a luminary of the player counts too.
        luminaries: bool,
    },
    /// `COULD_BE_ENCHANTED_BY` with a reference written flat: the Aura that the reference names
    /// could be attached to this object or player.
    CouldBeEnchantedBy {
        /// The Aura, in any public zone.
        reference: ReferenceAST,
    },
    /// `CONTROLLED_SINCE_TURN_BEGAN`: the permanent's controller has controlled it continuously
    /// since the current turn began.
    ControlledSinceTurnBegan,
    /// `CAST_FROM_ZONE`: the spell, or the spell that became the permanent, was cast from there.
    CastFromZone {
        /// The zone it was cast from.
        zone: Zone,
        /// Whose hand, library or graveyard it was.
        player: Option<PlayerSelectorAST>,
    },
    /// `WAS_CAST`.
    WasCast,
    /// Exact mana symbol, independent of mana value and color.
    HasManaSymbol {
        /// A single canonical symbol.
        symbol: crate::mana::ManaSymbol,
    },
    /// `HAS_NAME` with `value` (CR 201.2a).
    HasName {
        /// One of the object's names.
        value: WordRef,
    },
    /// `HAS_NAME` with `names` (CR 201.2a): one of the object's names is one of these.
    HasNameIn {
        /// The names, at most [`MAX_NAMES`].
        names: std::sync::Arc<std::collections::BTreeSet<String>>,
    },
    /// `HAS_CARD_TYPE` with `value`.
    HasCardType {
        /// The card type.
        value: WordRef,
    },
    /// `HAS_SUBTYPE` with `value`.
    HasSubtype {
        /// The subtype.
        value: WordRef,
    },
    /// `HAS_SUPERTYPE` with `value`.
    HasSupertype {
        /// The supertype.
        value: WordRef,
    },
    /// `HAS_COLOR` with `value`.
    HasColor {
        /// The color.
        value: WordRef,
    },
    /// `HAS_KEYWORD` with `keyword`.
    HasKeyword {
        /// The keyword (non-empty).
        keyword: String,
    },
    /// `HAS_DESIGNATION` with `kind`.
    HasDesignation {
        /// The designation (non-empty).
        kind: String,
    },
    /// `HAS_COUNTER` with `kind` and optionally both `cmp` and `value` (the count of those
    /// counters compared with the value); without them, "has at least one".
    HasCounter {
        /// Counter kind (non-empty).
        kind: String,
        /// Optional `(cmp, value)` comparison of the counter count.
        compare: Option<(Cmp, Box<ValueExpressionAST>)>,
    },
    /// The attack is directed at a player in this selection.
    AttackingPlayer {
        /// The player being attacked directly.
        player: PlayerSelectorAST,
    },
    /// The attack is directed at a Luminary controlled by a selected player.
    AttackingLuminary {
        /// The controller of the attacked Luminary.
        player: PlayerSelectorAST,
    },
    /// `CONTROLLED_BY` with `player`.
    ControlledBy {
        /// The controller.
        player: PlayerSelectorAST,
    },
    /// `OWNED_BY` with `player`.
    OwnedBy {
        /// The owner.
        player: PlayerSelectorAST,
    },
    /// `ZONE_POSITION` in a library or graveyard, from the top (zero-based).
    ZonePosition {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `MANA_VALUE` with `cmp` and `value`.
    ManaValue {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `POWER` with `cmp` and `value`.
    Power {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `TOUGHNESS` with `cmp` and `value`.
    Toughness {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `BASE_POWER` with `cmp` and `value`: the power that the object has without counters and
    /// effects that only change it (CR 613.4b).
    BasePower {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `BASE_TOUGHNESS` with `cmp` and `value`.
    BaseToughness {
        /// Comparison.
        cmp: Cmp,
        /// Right-hand side.
        value: Box<ValueExpressionAST>,
    },
    /// `NO_ABILITIES`: the object has no ability.
    NoAbilities,
    /// `PROTECTED_BY`: the battle has one of these players as its protector (CR 310.9).
    ProtectedBy {
        /// Who protects it.
        player: PlayerSelectorAST,
    },
    /// `HAS_MOST`: the value, worked out with the tested player as `AFFECTED`, is greater than for
    /// each other player.
    HasMost {
        /// What is compared.
        value: Box<ValueExpressionAST>,
    },
    /// `ENCHANTS`: the object has an enchant ability that asks for this card type (CR 702.5).
    Enchants {
        /// The card type.
        value: WordRef,
    },
    /// `BANDED_WITH`: the attacking creature is in a band with that other one (CR 702.22).
    BandedWith {
        /// The other creature.
        reference: ReferenceAST,
    },
    /// `PAIRED_WITH`: the creature is paired with that one (CR 702.95).
    PairedWith {
        /// The other creature.
        reference: ReferenceAST,
    },
    /// `EXPLOITED_BY`: the creature was sacrificed this turn to the exploit ability of that one
    /// (CR 702.110).
    ExploitedBy {
        /// The creature with exploit.
        reference: ReferenceAST,
    },
    /// `EXILED_BY`: a spell or ability of one of these players, or a cost that they paid, exiled the
    /// card, which is still in exile.
    ExiledBy {
        /// Who exiled it.
        player: PlayerSelectorAST,
        /// Only by an ability, not by a spell or a cost (JSON `byAbility`, `true` or absent).
        by_ability: bool,
    },
    /// `DRAWN_THIS_TURN`: one of these players drew the card this turn. A spell counts as the card
    /// that was cast.
    DrawnThisTurn {
        /// Who drew it.
        player: PlayerSelectorAST,
    },
    /// `CONTROLLED_SINCE_YOUR_TURN_BEGAN`: the permanent's controller has controlled it
    /// continuously since the most recent turn of the controller of the effect began.
    ControlledSinceYourTurnBegan,
    /// `SAME_AS` with a reference written flat (`{"pred":"SAME_AS","ref":"TARGET","slot":0}`).
    SameAs {
        /// The reference.
        reference: ReferenceAST,
    },
    /// `ATTACHED_TO`: the subject is a permanent attached to the object or player that `to` names
    /// (CR 301.5, 303.4).
    AttachedTo {
        /// What the subject is attached to: a reference, or a selector of possible hosts.
        to: Box<ObjectSelectorAST>,
    },
    /// `HAS_ATTACHED`: an object that `selector` finds is attached to the subject, which is a
    /// permanent or a player (CR 301.5, 303.4).
    HasAttached {
        /// Finds the attached objects.
        selector: Box<ObjectSelectorAST>,
    },
    /// `SHARES`: the subject has a characteristic in common with another object.
    Shares {
        /// The property to compare.
        attr: SharedAttr,
        /// Reference to the comparison object.
        with: ReferenceAST,
    },
    /// `SHARES` with `withAny`: the subject has a characteristic in common with at least one
    /// other object that the selector matches.
    SharesAny {
        /// The property to compare.
        attr: SharedAttr,
        /// The comparison objects (JSON `withAny`).
        with_any: Box<ObjectSelectorAST>,
        /// The subject has instead one of the creature types or colors that the most of the
        /// comparison objects have (JSON `mostCommon`, only with `CREATURE_TYPE` and `COLOR`).
        most_common: bool,
    },
    /// `CONTROLS` with `selector` and optionally `player`.
    Controls {
        /// What must be controlled.
        selector: Box<ObjectSelectorAST>,
        /// Who must control it.
        player: Option<PlayerSelectorAST>,
    },
    /// `PLAYER_HAS_MAX_SPEED` with `player`.
    PlayerHasMaxSpeed {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `COMPARE` with `cmp`, `lhs` and `rhs`.
    Compare {
        /// Comparison.
        cmp: Cmp,
        /// Left-hand side.
        lhs: Box<ValueExpressionAST>,
        /// Right-hand side.
        rhs: Box<ValueExpressionAST>,
    },
    /// `TEXT_TOKEN_MATCH` with `textToken` and `value` (SRS §14.5): the token's current value
    /// equals `value`.
    TextTokenMatch {
        /// Text token id (non-empty).
        text_token: String,
        /// Expected value (non-empty).
        value: String,
    },
}

/// A characteristic of an object read by `ATTR` (REQ-DSL-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectAttr {
    /// `"POWER"`.
    Power,
    /// `"TOUGHNESS"`.
    Toughness,
    /// `"BASE_POWER"`: the power without counters and effects that only change it.
    BasePower,
    /// `"BASE_TOUGHNESS"`.
    BaseToughness,
    /// `"MANA_VALUE"`.
    ManaValue,
    /// `"LOYALTY"`.
    Loyalty,
    /// `"DEFENSE"`.
    Defense,
    /// `"COLOR_COUNT"`.
    ColorCount,
    /// `"BLOCKER_COUNT"`: creatures currently blocking this object.
    BlockerCount,
    /// `"ATTACKS_THIS_TURN"`: how often it was declared as an attacker this turn.
    AttacksThisTurn,
    /// `"ZONE_POSITION"`: the place of a card in its library or graveyard, 0 for the top.
    ZonePosition,
    /// `"NOTED_TYPES"`: how many creature types were noted for it.
    NotedTypes,
    /// `{"COUNTERS": kind}`: the number of counters of that kind.
    Counters(String),
    /// `{"ATTACHED": subtype}`: the number of permanents with that subtype attached to the object.
    Attached(String),
    /// `{"KEYWORD_SUM": keyword}`: the sum of the numbers `n` of all its abilities of that keyword.
    KeywordSum(String),
    /// `{"IS_TYPE": card type}`: 1 if the object has that card type, else 0. For an object that has
    /// left, as it last was.
    IsType(String),
}

/// A property of a player read by `PLAYER_ATTR` (REQ-DSL-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerAttr {
    /// `"LIFE"`.
    Life,
    /// `"SPEED"`.
    Speed,
    /// `"HAND_SIZE"`.
    HandSize,
    /// `"LIBRARY_SIZE"`.
    LibrarySize,
    /// `"GRAVEYARD_SIZE"`.
    GraveyardSize,
    /// `{"COUNTERS": kind}`.
    Counters(String),
    /// `{"DEVOTION": [color, ...]}` (at least one).
    Devotion(Vec<WordRef>),
    /// `"COMMAND_CASTS"`: how often the player cast a leader from the command zone this game.
    CommandCasts,
    /// `"LIFE_AT_TURN_START"`: the life total as the current turn began.
    LifeAtTurnStart,
    /// `"UNSPENT_MANA"`, or `{"UNSPENT_MANA": letter}` for one of W, U, B, R, G and C.
    UnspentMana(Option<String>),
}

/// Reads a counter kind: a string, or `{"chosen": "$var"}` for the kind that a choice bound. The
/// chosen form is kept as its variable, so a plain kind can't start with `$`.
pub(crate) fn counter_kind(v: &Value) -> JResult<String> {
    if v.is_object() {
        let ("chosen", var) = single_member(v, "counter kind")? else {
            return Err("a counter kind is a string or {\"chosen\": var}".to_owned());
        };
        let var = free_str(var, "chosen")?;
        return if var.len() > 1 && var.starts_with('$') {
            Ok(var)
        } else {
            Err(format!("chosen counter kind {var:?} is no $ variable"))
        };
    }
    let kind = free_str(v, "kind")?;
    if kind.starts_with('$') {
        return Err(format!("counter kind {kind:?} needs the chosen form"));
    }
    Ok(kind)
}

/// Writes the member `kind` as [`counter_kind`] reads it.
pub(crate) fn put_counter_kind<M: ser::SerializeMap>(
    m: &mut M,
    kind: &str,
) -> Result<(), M::Error> {
    if kind.starts_with('$') {
        m.serialize_entry(
            "kind",
            &std::collections::BTreeMap::from([("chosen", kind)]),
        )
    } else {
        m.serialize_entry("kind", kind)
    }
}

/// Reads the letter of one type of mana.
fn mana_letter(v: &Value) -> JResult<String> {
    let letter = free_str(v, "UNSPENT_MANA")?;
    if ["W", "U", "B", "R", "G", "C"].contains(&letter.as_str()) {
        Ok(letter)
    } else {
        Err(format!("UNSPENT_MANA has no mana type {letter:?}"))
    }
}

/// A question about what happened earlier (REQ-DSL-003): externally tagged, one key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryQuery {
    /// `SPELLS_CAST_THIS_TURN` with optional `player` and `where`.
    SpellsCastThisTurn {
        /// Whose spells; `None` means every player's.
        player: Option<PlayerSelectorAST>,
        /// Which spells (JSON member `where`).
        condition: Option<PredicateAST>,
    },
    /// `SPELLS_CAST_SINCE_YOUR_LAST_TURN` with required `player` and optional `where`: from the
    /// beginning of the last turn that the controller of the effect had before this one.
    SpellsCastSinceYourLastTurn {
        /// Who cast them.
        player: PlayerSelectorAST,
        /// Which spells (JSON member `where`), as each is now or as it last was on the stack.
        condition: Option<PredicateAST>,
    },
    /// `LIFE_LOST_THIS_TURN` with required `player`.
    LifeLostThisTurn {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `LIFE_GAINED_THIS_TURN` with required `player`.
    LifeGainedThisTurn {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `CARDS_DRAWN_THIS_TURN` with required `player`.
    CardsDrawnThisTurn {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `CARDS_DISCARDED_THIS_TURN` with required `player`.
    CardsDiscardedThisTurn {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `PERMANENTS_SACRIFICED_THIS_TURN` with optional `where`.
    PermanentsSacrificedThisTurn {
        /// Predicate on each permanent just before sacrifice (JSON member `where`).
        condition: Option<PredicateAST>,
    },
    /// `PERMANENTS_ENTERED_THIS_TURN` with optional `where`.
    PermanentsEnteredThisTurn {
        /// Predicate on each permanent as it entered (JSON member `where`).
        condition: Option<PredicateAST>,
        /// The greatest number under one player's control instead of the sum.
        per: Option<HistoryPer>,
        /// The turn before this one instead of this one (only `LAST_TURN`).
        turns: Option<DamageTurns>,
    },
    /// `COUNTERS_PUT_THIS_TURN` with optional `kind`, `by` and `where`: the number of counters.
    CountersPutThisTurn {
        /// Only counters of this kind.
        kind: Option<String>,
        /// Only counters that one of these players put.
        by: Option<PlayerSelectorAST>,
        /// On which objects (JSON member `where`), as each is now or as it last was.
        condition: Option<PredicateAST>,
    },
    /// `SCRIED_OR_SURVEILLED_THIS_TURN` with required `player` and optional `action`: how often.
    ScriedOrSurveilledThisTurn {
        /// The player.
        player: PlayerSelectorAST,
        /// Only one of the two.
        action: Option<LibraryLook>,
    },
    /// `SEARCHED_LIBRARY_THIS_TURN` with required `player` and optional `ownLibrary`: how often.
    SearchedLibraryThisTurn {
        /// Who searched.
        player: PlayerSelectorAST,
        /// Only searches of the player's own library (`true`) or of another one (`false`).
        own_library: Option<bool>,
    },
    /// `LANDS_TAPPED_FOR_MANA_THIS_TURN` with required `player`: how often the player tapped a land
    /// for mana.
    LandsTappedForManaThisTurn {
        /// The player.
        player: PlayerSelectorAST,
    },
    /// `CREATURES_DIED_THIS_TURN` with optional `where`.
    CreaturesDiedThisTurn {
        /// Which creatures (JSON member `where`).
        condition: Option<PredicateAST>,
    },
    /// `ZONE_CHANGES_THIS_TURN` with optional `from`, `to` and `where`.
    ZoneChangesThisTurn {
        /// The zone that was left.
        from: Option<Zone>,
        /// The zone that was entered.
        to: Option<Zone>,
        /// `as`: `ARRIVED`: `where` asks about the object in its new zone. A move to a hidden zone
        /// doesn't count then.
        arrived: bool,
        /// Which objects (JSON member `where`): a permanent as it left the battlefield, any other
        /// object as it arrived.
        condition: Option<PredicateAST>,
        /// The greatest number of one player instead of the sum: of the controller for a
        /// permanent that left the battlefield, else of the owner.
        per: Option<HistoryPer>,
    },
    /// `DAMAGE_THIS_TURN`.
    DamageThisTurn(DamageHistory),
    /// `MANA_SPENT_TO_CAST` with a flat reference and optional `color` or `source`.
    ManaSpentToCast {
        /// The spell or permanent.
        reference: ReferenceAST,
        /// Only mana of this color.
        color: Option<WordRef>,
        /// Only mana from sources of this quality, one of [`MANA_SOURCES`], or `"this"` for mana
        /// that the source of the ability made (never with `color`).
        source: Option<String>,
    },
}

/// The qualities of a source of mana that `MANA_SPENT_TO_CAST` can ask for (JSON member
/// `source`, CR 106.3).
pub const MANA_SOURCES: [&str; 7] = [
    "snow",
    "treasure",
    "creature",
    "artifact",
    "desert",
    "cave",
    SNOW_OF_ITS_COLORS,
];

/// The one of [`MANA_SOURCES`] for mana from snow sources of a color that the spell or permanent
/// has.
pub const SNOW_OF_ITS_COLORS: &str = "snowOfItsColors";

/// An integer-valued expression (REQ-DSL-003, REQ-CORE-006, SRS §14.4.0): externally tagged with
/// one key, except `X`, which is the bare string `"X"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueExpressionAST {
    /// `{"LITERAL": n}` with `n` within ±(2^53 − 1).
    Literal(i64),
    /// `"X"`.
    X,
    /// `{"COUNT": selector}`.
    Count(Box<ObjectSelectorAST>),
    /// `{"ATTR": {ref members..., "attr": ObjectAttr}}`.
    Attr {
        /// Whose characteristic.
        reference: ReferenceAST,
        /// Which characteristic.
        attr: ObjectAttr,
    },
    /// `{"PLAYER_ATTR": {ref members..., "attr": PlayerAttr}}`.
    PlayerAttr {
        /// Which player.
        reference: ReferenceAST,
        /// Which property.
        attr: PlayerAttr,
    },
    /// `{"MATH": {"op": MathOp, "lhs": V, "rhs": V}}`.
    Math {
        /// Operator.
        op: MathOp,
        /// Left operand.
        lhs: Box<ValueExpressionAST>,
        /// Right operand.
        rhs: Box<ValueExpressionAST>,
    },
    /// `{"AGGREGATE": {"op": operation, "attr": characteristic, "selector": selector}}`.
    Aggregate {
        /// How to combine the defined values.
        op: AggregateOp,
        /// Characteristic to read.
        attr: AggregateAttr,
        /// The color of the symbols for MANA_SYMBOLS (absent: any color), omitted otherwise.
        color: Option<WordRef>,
        /// For COUNTERS only. Omission sums every kind on each object.
        counter_kind: Option<String>,
        /// Objects to examine.
        selector: Box<ObjectSelectorAST>,
    },
    /// `{"DISTINCT": {"attr": DistinctAttr, "selector": selector, "largest": true?}}`.
    Distinct {
        /// What is counted.
        attr: DistinctAttr,
        /// Among which objects.
        selector: Box<ObjectSelectorAST>,
        /// Instead of the values, count the objects of the most common one. Only `true`, and not
        /// for POWER or TOUGHNESS.
        largest: Option<bool>,
    },
    /// `{"HISTORY": HistoryQuery}`.
    History(Box<HistoryQuery>),
    /// `{"MEMORY": key}`.
    Memory(String),
}

// ---------------------------------------------------------------------------------------------
// WordRef

impl FromJson for WordRef {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "word reference")?;
        let out = if o.has("textToken") {
            WordRef::TextToken(free_str(o.req("textToken")?, "textToken")?)
        } else if o.has("chosen") {
            let var = str_of(o.req("chosen")?, "chosen")?;
            check_bound_var(var)?;
            WordRef::Chosen(var.to_owned())
        } else {
            WordRef::Name(free_str(o.req("name")?, "name")?)
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for WordRef {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        let (key, s) = match self {
            WordRef::TextToken(s) => ("textToken", s),
            WordRef::Chosen(s) => {
                ser_check(check_bound_var(s))?;
                ("chosen", s)
            }
            WordRef::Name(s) => ("name", s),
        };
        ser_check(check_free_str(s, key))?;
        m.serialize_entry(key, s)
    }
}

impl Serialize for WordRef {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

// ---------------------------------------------------------------------------------------------
// ReferenceAST

impl ReferenceAST {
    /// The `ref` name of this reference, e.g. `"TARGET"` (REQ-DSL-003).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            ReferenceAST::SelfRef => "SELF",
            ReferenceAST::GrantSource { .. } => "GRANT_SOURCE",
            ReferenceAST::Affected => "AFFECTED",
            ReferenceAST::SourceLki => "SOURCE_LKI",
            ReferenceAST::Controller => "CONTROLLER",
            ReferenceAST::Owner => "OWNER",
            ReferenceAST::ActivePlayer => "ACTIVE_PLAYER",
            ReferenceAST::LeftOpponent => "LEFT_OPPONENT",
            ReferenceAST::DefendingPlayer => "DEFENDING_PLAYER",
            ReferenceAST::Enchanted => "ENCHANTED",
            ReferenceAST::Equipped => "EQUIPPED",
            ReferenceAST::AttachedTo => "ATTACHED_TO",
            ReferenceAST::ThatPlayer => "THAT_PLAYER",
            ReferenceAST::EachOpponent => "EACH_OPPONENT",
            ReferenceAST::DesignatedPlayer { .. } => "DESIGNATED_PLAYER",
            ReferenceAST::ControllerOf { .. } => "CONTROLLER_OF",
            ReferenceAST::AttackTargetOf { .. } => "ATTACK_TARGET_OF",
            ReferenceAST::DefendingPlayerOf { .. } => "DEFENDING_PLAYER_OF",
            ReferenceAST::OwnerOf { .. } => "OWNER_OF",
            ReferenceAST::Target { .. } => "TARGET",
            ReferenceAST::Chosen { .. } => "CHOSEN",
            ReferenceAST::Bound { .. } => "BOUND",
            ReferenceAST::Linked { .. } => "LINKED",
            ReferenceAST::Remembered { .. } => "REMEMBERED",
        }
    }

    fn object_name(name: &str) -> JResult<()> {
        match name {
            "TARGET" | "BOUND" | "CHOSEN" | "SELF" | "SOURCE_LKI" | "ENCHANTED" | "EQUIPPED"
            | "ATTACHED_TO" | "LINKED" | "REMEMBERED" | "GRANT_SOURCE" => Ok(()),
            _ => Err("of requires an object reference".to_owned()),
        }
    }

    /// The object that a relation is about: "its controller" can also be that of the object that a
    /// test is about.
    fn related_name(relation: &str, name: &str) -> JResult<()> {
        if relation == "CONTROLLER_OF" && name == "AFFECTED" {
            return Ok(());
        }
        Self::object_name(name)
    }

    /// Consumes `ref` and the variant's parameter member from `o` (the flat style).
    fn take_from(o: &mut Obj<'_>) -> JResult<Self> {
        let name = str_of(o.req("ref")?, "ref")?;
        Ok(match name {
            "SELF" => ReferenceAST::SelfRef,
            "GRANT_SOURCE" => ReferenceAST::GrantSource {
                object: o
                    .opt("grantObject")?
                    .map(|v| {
                        v.as_u64()
                            .ok_or_else(|| "expected unsigned grantObject".to_owned())
                    })
                    .transpose()?,
            },
            "AFFECTED" => ReferenceAST::Affected,
            "SOURCE_LKI" => ReferenceAST::SourceLki,
            "CONTROLLER" => ReferenceAST::Controller,
            "OWNER" => ReferenceAST::Owner,
            "ACTIVE_PLAYER" => ReferenceAST::ActivePlayer,
            "LEFT_OPPONENT" => ReferenceAST::LeftOpponent,
            "DEFENDING_PLAYER" => ReferenceAST::DefendingPlayer,
            "ENCHANTED" => ReferenceAST::Enchanted,
            "EQUIPPED" => ReferenceAST::Equipped,
            "ATTACHED_TO" => ReferenceAST::AttachedTo,
            "THAT_PLAYER" => ReferenceAST::ThatPlayer,
            "EACH_OPPONENT" => ReferenceAST::EachOpponent,
            "DESIGNATED_PLAYER" => {
                let kind = free_str(o.req("kind")?, "kind")?;
                check_player_designation(&kind)?;
                ReferenceAST::DesignatedPlayer { kind }
            }
            "CONTROLLER_OF" | "OWNER_OF" | "ATTACK_TARGET_OF" | "DEFENDING_PLAYER_OF" => {
                let value = o.req("of")?;
                // Reject nested relations before descending.
                Self::related_name(name, str_of(&value["ref"], "ref")?)?;
                let of = Box::new(Self::from_json(value)?);
                match name {
                    "CONTROLLER_OF" => Self::ControllerOf { of },
                    "ATTACK_TARGET_OF" => Self::AttackTargetOf { of },
                    "DEFENDING_PLAYER_OF" => Self::DefendingPlayerOf { of },
                    _ => Self::OwnerOf { of },
                }
            }
            "TARGET" => ReferenceAST::Target {
                slot: u32_of(o.req("slot")?, "slot")?,
            },
            "CHOSEN" => ReferenceAST::Chosen {
                key: free_str(o.req("key")?, "key")?,
            },
            "BOUND" => {
                let var = str_of(o.req("var")?, "var")?;
                check_bound_var(var)?;
                ReferenceAST::Bound {
                    var: var.to_owned(),
                }
            }
            "LINKED" => ReferenceAST::Linked {
                link_id: free_str(o.req("linkId")?, "linkId")?,
            },
            "REMEMBERED" => ReferenceAST::Remembered {
                key: free_str(o.req("key")?, "key")?,
            },
            other => return Err(format!("unknown reference {other:?}")),
        })
    }
}

impl FromJson for ReferenceAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "reference")?;
        let out = ReferenceAST::take_from(&mut o)?;
        o.finish()?;
        Ok(out)
    }
}

impl Members for ReferenceAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        m.serialize_entry("ref", self.name())?;
        match self {
            ReferenceAST::Target { slot } => m.serialize_entry("slot", slot),
            ReferenceAST::DesignatedPlayer { kind } => {
                ser_check(check_player_designation(kind))?;
                m.serialize_entry("kind", kind)
            }
            ReferenceAST::GrantSource { object: Some(id) } => m.serialize_entry("grantObject", id),
            ReferenceAST::ControllerOf { of }
            | ReferenceAST::OwnerOf { of }
            | ReferenceAST::DefendingPlayerOf { of }
            | ReferenceAST::AttackTargetOf { of } => {
                ser_check(Self::related_name(self.name(), of.name()))?;
                m.serialize_entry("of", of)
            }
            ReferenceAST::Chosen { key } | ReferenceAST::Remembered { key } => {
                ser_check(check_free_str(key, "key"))?;
                m.serialize_entry("key", key)
            }
            ReferenceAST::Bound { var } => {
                ser_check(check_bound_var(var))?;
                m.serialize_entry("var", var)
            }
            ReferenceAST::Linked { link_id } => {
                ser_check(check_free_str(link_id, "linkId"))?;
                m.serialize_entry("linkId", link_id)
            }
            _ => Ok(()),
        }
    }
}

impl Serialize for ReferenceAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

// ---------------------------------------------------------------------------------------------
// PlayerSelectorAST

impl FromJson for PlayerSelectorAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "player selector")?;
        let out = if o.has("ref") {
            PlayerSelectorAST::Ref(ReferenceAST::take_from(&mut o)?)
        } else {
            PlayerSelectorAST::Players(PlayerGroup::from_json(o.req("players")?)?)
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for PlayerSelectorAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            PlayerSelectorAST::Ref(r) => r.members(m),
            PlayerSelectorAST::Players(g) => m.serialize_entry("players", g),
        }
    }
}

impl Serialize for PlayerSelectorAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

// ---------------------------------------------------------------------------------------------
// Ordering and zones

impl FromJson for Ordering {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "ordering")?;
        let out = Ordering {
            by: OrderKey::from_json(o.req("by")?)?,
            direction: Direction::from_json(o.req("direction")?)?,
        };
        o.finish()?;
        Ok(out)
    }
}

/// Validity of a `zones` list: non-empty and without repeats.
fn check_zones(zones: &[Zone]) -> JResult<()> {
    if zones.is_empty() {
        return Err("zones must not be empty".to_owned());
    }
    for (i, z) in zones.iter().enumerate() {
        if zones[..i].contains(z) {
            return Err(format!("zone {z} is listed twice"));
        }
    }
    Ok(())
}

/// Decodes a `zones` list.
fn zones_from(v: &Value) -> JResult<Vec<Zone>> {
    let zones = array_of(v, "zones")?
        .iter()
        .map(Zone::from_json)
        .collect::<JResult<Vec<_>>>()?;
    check_zones(&zones)?;
    Ok(zones)
}

// ---------------------------------------------------------------------------------------------
// ObjectSelectorAST

impl FromJson for ObjectSelectorAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "object selector")?;
        if o.has("ref") && !o.has("pred") && !o.has("op") {
            let r = ReferenceAST::take_from(&mut o)?;
            o.finish()?;
            return Ok(ObjectSelectorAST::Ref(r));
        }
        let filter = SelectorFilter::take_from(&mut o)?;
        o.finish()?;
        Ok(ObjectSelectorAST::Filter(filter))
    }
}

impl SelectorFilter {
    /// Consumes the filter members (and the flat predicate) from `o`.
    fn take_from(o: &mut Obj<'_>) -> JResult<Self> {
        let zones = o.opt("zones")?.map(zones_from).transpose()?;
        let count = o
            .opt("count")?
            .map(|c| ValueExpressionAST::from_json(c).map(Box::new))
            .transpose()?;
        let ordering = o.opt("ordering")?.map(Ordering::from_json).transpose()?;
        let predicate = if o.has("pred") || o.has("op") {
            Some(Box::new(PredicateAST::take_from(o)?))
        } else {
            None
        };
        let filter = SelectorFilter {
            zones,
            count,
            ordering,
            predicate,
        };
        check_filter(&filter)?;
        Ok(filter)
    }
}

impl FromJson for SelectorFilter {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "selector filter")?;
        let out = SelectorFilter::take_from(&mut o)?;
        o.finish()?;
        Ok(out)
    }
}

impl Members for SelectorFilter {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(check_filter(self))?;
        if let Some(zones) = &self.zones {
            m.serialize_entry("zones", zones)?;
        }
        if let Some(count) = &self.count {
            m.serialize_entry("count", count)?;
        }
        if let Some(ordering) = &self.ordering {
            m.serialize_entry("ordering", ordering)?;
        }
        match &self.predicate {
            Some(p) => p.members(m),
            None => Ok(()),
        }
    }
}

impl Serialize for SelectorFilter {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// Validity of a filter selector: `zones` or a predicate, and a valid zone list.
fn check_filter(f: &SelectorFilter) -> JResult<()> {
    if let Some(zones) = &f.zones {
        check_zones(zones)?;
    }
    if f.zones.is_none() && f.predicate.is_none() {
        return Err("a filter selector needs `zones` or a predicate".to_owned());
    }
    Ok(())
}

impl Members for ObjectSelectorAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            ObjectSelectorAST::Ref(r) => r.members(m),
            ObjectSelectorAST::Filter(f) => f.members(m),
        }
    }
}

impl Serialize for ObjectSelectorAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

// ---------------------------------------------------------------------------------------------
// PredicateAST

impl PredicateAST {
    /// The `pred` name, or the `op` name for `AND`/`OR`/`NOT` (REQ-DSL-003).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            PredicateAST::And(_) => "AND",
            PredicateAST::Or(_) => "OR",
            PredicateAST::Not(_) => "NOT",
            PredicateAST::IsCreature => "IS_CREATURE",
            PredicateAST::IsLand => "IS_LAND",
            PredicateAST::IsPermanent => "IS_PERMANENT",
            PredicateAST::IsPlayer => "IS_PLAYER",
            PredicateAST::IsCardOrToken => "IS_CARD_OR_TOKEN",
            PredicateAST::IsToken => "IS_TOKEN",
            PredicateAST::IsColorless => "IS_COLORLESS",
            PredicateAST::HasAdventure => "HAS_ADVENTURE",
            PredicateAST::IsDoubleFaced => "IS_DOUBLE_FACED",
            PredicateAST::CouldProduce { .. } => "COULD_PRODUCE",
            PredicateAST::HasAbility { .. } => "HAS_ABILITY",
            PredicateAST::CouldBeTargetOf { .. } => "COULD_BE_TARGET_OF",
            PredicateAST::Targets { .. } => "TARGETS",
            PredicateAST::TargetedBy { .. } => "TARGETED_BY",
            PredicateAST::ControllerMatches { .. } => "CONTROLLER_MATCHES",
            PredicateAST::IsMulticolored => "IS_MULTICOLORED",
            PredicateAST::FaceUp => "FACE_UP",
            PredicateAST::FaceDown => "FACE_DOWN",
            PredicateAST::Tapped => "TAPPED",
            PredicateAST::Untapped => "UNTAPPED",
            PredicateAST::Attacking => "ATTACKING",
            PredicateAST::Blocking => "BLOCKING",
            PredicateAST::Blocked => "BLOCKED",
            PredicateAST::Unblocked => "UNBLOCKED",
            PredicateAST::Blocks { .. } => "BLOCKS",
            PredicateAST::BlockedBy { .. } => "BLOCKED_BY",
            PredicateAST::EnteredThisTurn => "ENTERED_THIS_TURN",
            PredicateAST::EnteredSinceYourLastTurn => "ENTERED_SINCE_YOUR_LAST_TURN",
            PredicateAST::DamageThisTurn { .. } => "DAMAGE_THIS_TURN",
            PredicateAST::PutIntoZoneThisTurn { .. } => "PUT_INTO_ZONE_THIS_TURN",
            PredicateAST::BlockPairThisTurn { .. } => "BLOCK_PAIR_THIS_TURN",
            PredicateAST::AttackedBy { .. } => "ATTACKED_BY",
            PredicateAST::WasAttachedTo { .. } => "WAS_ATTACHED_TO",
            PredicateAST::HadAttached { .. } => "HAD_ATTACHED",
            PredicateAST::DamagedThisGame { .. } => "DAMAGED_THIS_GAME",
            PredicateAST::HasAbilityId { .. } => "HAS_ABILITY_ID",
            PredicateAST::CrewedThisTurn { .. } => "CREWED_THIS_TURN",
            PredicateAST::CountersPutThisTurn { .. } => "COUNTERS_PUT_THIS_TURN",
            PredicateAST::AttackedLastTurn { .. } => "ATTACKED_LAST_TURN",
            PredicateAST::AttackedThisTurn { .. } => "ATTACKED_THIS_TURN",
            PredicateAST::CouldBeEnchantedBy { .. } => "COULD_BE_ENCHANTED_BY",
            PredicateAST::ControlledSinceTurnBegan => "CONTROLLED_SINCE_TURN_BEGAN",
            PredicateAST::CastFromZone { .. } => "CAST_FROM_ZONE",
            PredicateAST::WasCast => "WAS_CAST",
            PredicateAST::HasManaSymbol { .. } => "HAS_MANA_SYMBOL",
            PredicateAST::HasName { .. } | PredicateAST::HasNameIn { .. } => "HAS_NAME",
            PredicateAST::HasCardType { .. } => "HAS_CARD_TYPE",
            PredicateAST::HasSubtype { .. } => "HAS_SUBTYPE",
            PredicateAST::HasSupertype { .. } => "HAS_SUPERTYPE",
            PredicateAST::HasColor { .. } => "HAS_COLOR",
            PredicateAST::HasKeyword { .. } => "HAS_KEYWORD",
            PredicateAST::HasDesignation { .. } => "HAS_DESIGNATION",
            PredicateAST::HasCounter { .. } => "HAS_COUNTER",
            PredicateAST::AttackingPlayer { .. } => "ATTACKING_PLAYER",
            PredicateAST::AttackingLuminary { .. } => "ATTACKING_LUMINARY",
            PredicateAST::ControlledBy { .. } => "CONTROLLED_BY",
            PredicateAST::OwnedBy { .. } => "OWNED_BY",
            PredicateAST::ZonePosition { .. } => "ZONE_POSITION",
            PredicateAST::ManaValue { .. } => "MANA_VALUE",
            PredicateAST::Power { .. } => "POWER",
            PredicateAST::Toughness { .. } => "TOUGHNESS",
            PredicateAST::BasePower { .. } => "BASE_POWER",
            PredicateAST::BaseToughness { .. } => "BASE_TOUGHNESS",
            PredicateAST::NoAbilities => "NO_ABILITIES",
            PredicateAST::ProtectedBy { .. } => "PROTECTED_BY",
            PredicateAST::HasMost { .. } => "HAS_MOST",
            PredicateAST::Enchants { .. } => "ENCHANTS",
            PredicateAST::BandedWith { .. } => "BANDED_WITH",
            PredicateAST::PairedWith { .. } => "PAIRED_WITH",
            PredicateAST::ExploitedBy { .. } => "EXPLOITED_BY",
            PredicateAST::ExiledBy { .. } => "EXILED_BY",
            PredicateAST::DrawnThisTurn { .. } => "DRAWN_THIS_TURN",
            PredicateAST::ControlledSinceYourTurnBegan => "CONTROLLED_SINCE_YOUR_TURN_BEGAN",
            PredicateAST::SameAs { .. } => "SAME_AS",
            PredicateAST::AttachedTo { .. } => "ATTACHED_TO",
            PredicateAST::HasAttached { .. } => "HAS_ATTACHED",
            PredicateAST::Shares { .. } | PredicateAST::SharesAny { .. } => "SHARES",
            PredicateAST::Controls { .. } => "CONTROLS",
            PredicateAST::PlayerHasMaxSpeed { .. } => "PLAYER_HAS_MAX_SPEED",
            PredicateAST::Compare { .. } => "COMPARE",
            PredicateAST::TextTokenMatch { .. } => "TEXT_TOKEN_MATCH",
        }
    }

    /// Consumes this predicate's members from `o` (the predicate may sit flat in a selector).
    fn take_from(o: &mut Obj<'_>) -> JResult<Self> {
        if o.has("op") && o.has("pred") {
            return Err("a predicate has either `op` or `pred`, not both".to_owned());
        }
        if o.has("op") {
            return match str_of(o.req("op")?, "op")? {
                "AND" => Ok(PredicateAST::And(conditions(o)?)),
                "OR" => Ok(PredicateAST::Or(conditions(o)?)),
                "NOT" => Ok(PredicateAST::Not(Box::new(PredicateAST::from_json(
                    o.req("condition")?,
                )?))),
                other => Err(format!("unknown predicate op {other:?}")),
            };
        }
        Self::take_pred(o)
    }

    /// A `pred` node. Apart from [`Self::take_from`], so that its large frame isn't on the stack
    /// for each level of nested `op` nodes.
    #[inline(never)]
    fn take_pred(o: &mut Obj<'_>) -> JResult<Self> {
        let value = |o: &mut Obj<'_>| -> JResult<Box<ValueExpressionAST>> {
            ValueExpressionAST::from_json(o.req("value")?).map(Box::new)
        };
        let word = |o: &mut Obj<'_>| WordRef::from_json(o.req("value")?);
        let player = |o: &mut Obj<'_>| PlayerSelectorAST::from_json(o.req("player")?);
        let cmp = |o: &mut Obj<'_>| Cmp::from_json(o.req("cmp")?);
        Ok(match str_of(o.req("pred")?, "pred")? {
            "IS_CREATURE" => PredicateAST::IsCreature,
            "IS_LAND" => PredicateAST::IsLand,
            "IS_PERMANENT" => PredicateAST::IsPermanent,
            "IS_PLAYER" => PredicateAST::IsPlayer,
            "IS_CARD_OR_TOKEN" => PredicateAST::IsCardOrToken,
            "IS_TOKEN" => PredicateAST::IsToken,
            "IS_COLORLESS" => PredicateAST::IsColorless,
            "HAS_ADVENTURE" => PredicateAST::HasAdventure,
            "IS_DOUBLE_FACED" => PredicateAST::IsDoubleFaced,
            "HAS_ABILITY" => PredicateAST::HasAbility {
                kind: AbilityKindWanted::from_json(o.req("kind")?)?,
            },
            "COULD_PRODUCE" => {
                let mana = str_of(o.req("mana")?, "mana")?;
                let mana = crate::mana::ManaCostDSL::parse(mana).map_err(|e| e.to_string())?;
                let [mana] = mana.symbols() else {
                    return Err("COULD_PRODUCE needs exactly one mana symbol".into());
                };
                check_mana_type(*mana)?;
                PredicateAST::CouldProduce { mana: *mana }
            }
            "COULD_BE_TARGET_OF" => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                PredicateAST::CouldBeTargetOf { reference }
            }
            "TARGETS" => PredicateAST::Targets {
                matches: Box::new(PredicateAST::from_json(o.req("matches")?)?),
                only: match o.opt("only")? {
                    None => false,
                    Some(only) if *only == true => true,
                    Some(_) => return Err("`only` of TARGETS is true or absent".into()),
                },
                of: o.opt("of")?.map(ReferenceAST::from_json).transpose()?,
            },
            "TARGETED_BY" => PredicateAST::TargetedBy {
                matches: Box::new(PredicateAST::from_json(o.req("matches")?)?),
            },
            "CONTROLLER_MATCHES" => PredicateAST::ControllerMatches {
                matches: Box::new(PredicateAST::from_json(o.req("matches")?)?),
            },
            "NO_ABILITIES" => PredicateAST::NoAbilities,
            "PROTECTED_BY" => PredicateAST::ProtectedBy { player: player(o)? },
            "HAS_MOST" => PredicateAST::HasMost { value: value(o)? },
            "ENCHANTS" => PredicateAST::Enchants { value: word(o)? },
            link @ ("BANDED_WITH" | "PAIRED_WITH" | "EXPLOITED_BY") => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                if link == "BANDED_WITH" {
                    PredicateAST::BandedWith { reference }
                } else if link == "PAIRED_WITH" {
                    PredicateAST::PairedWith { reference }
                } else {
                    PredicateAST::ExploitedBy { reference }
                }
            }
            "DRAWN_THIS_TURN" => PredicateAST::DrawnThisTurn { player: player(o)? },
            "EXILED_BY" => PredicateAST::ExiledBy {
                player: player(o)?,
                by_ability: match o.opt("byAbility")? {
                    None => false,
                    Some(only) if *only == true => true,
                    Some(_) => return Err("`byAbility` of EXILED_BY is true or absent".into()),
                },
            },
            "CONTROLLED_SINCE_YOUR_TURN_BEGAN" => PredicateAST::ControlledSinceYourTurnBegan,
            "IS_MULTICOLORED" => PredicateAST::IsMulticolored,
            "FACE_UP" => PredicateAST::FaceUp,
            "FACE_DOWN" => PredicateAST::FaceDown,
            "TAPPED" => PredicateAST::Tapped,
            "UNTAPPED" => PredicateAST::Untapped,
            "ATTACKING" => PredicateAST::Attacking,
            "BLOCKING" => PredicateAST::Blocking,
            "BLOCKED" => PredicateAST::Blocked,
            "UNBLOCKED" => PredicateAST::Unblocked,
            name @ ("BLOCKS" | "BLOCKED_BY") => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                if name == "BLOCKS" {
                    PredicateAST::Blocks { reference }
                } else {
                    PredicateAST::BlockedBy { reference }
                }
            }
            "ENTERED_THIS_TURN" => PredicateAST::EnteredThisTurn,
            "ENTERED_SINCE_YOUR_LAST_TURN" => PredicateAST::EnteredSinceYourLastTurn,
            "DAMAGE_THIS_TURN" => PredicateAST::DamageThisTurn {
                role: DamageRole::from_json(o.req("role")?)?,
                combat: o
                    .opt("combat")?
                    .map(|v| json::bool_of(v, "combat"))
                    .transpose()?,
            },
            "PUT_INTO_ZONE_THIS_TURN" => {
                let zone = |v: Option<&Value>| v.map(Zone::from_json).transpose();
                let from = zone(o.opt("from")?)?;
                let not_from = zone(o.opt("notFrom")?)?;
                check_put_from(from, not_from)?;
                PredicateAST::PutIntoZoneThisTurn {
                    from,
                    not_from,
                    cause: o.opt("cause")?.map(PutCause::from_json).transpose()?,
                    this_combat: match o.opt("thisCombat")? {
                        None => false,
                        Some(Value::Bool(true)) => true,
                        Some(_) => return Err("thisCombat is true or absent".to_owned()),
                    },
                }
            }
            "BLOCK_PAIR_THIS_TURN" => PredicateAST::BlockPairThisTurn {
                role: BlockRole::from_json(o.req("role")?)?,
                with: o
                    .opt("with")?
                    .map(|v| PredicateAST::from_json(v).map(Box::new))
                    .transpose()?,
                this_combat: only_true(o, "thisCombat")?,
            },
            "ATTACKED_BY" => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                PredicateAST::AttackedBy {
                    reference,
                    last_combat: only_true(o, "lastCombat")?,
                }
            }
            "WAS_ATTACHED_TO" => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                PredicateAST::WasAttachedTo { reference }
            }
            "HAD_ATTACHED" => PredicateAST::HadAttached {
                matches: Box::new(PredicateAST::from_json(o.req("matches")?)?),
            },
            "DAMAGED_THIS_GAME" => PredicateAST::DamagedThisGame {
                by: Box::new(PredicateAST::from_json(o.req("by")?)?),
                combat: o
                    .opt("combat")?
                    .map(|v| json::bool_of(v, "combat"))
                    .transpose()?,
                this_turn: only_true(o, "thisTurn")?,
            },
            "HAS_ABILITY_ID" => PredicateAST::HasAbilityId {
                id: free_str(o.req("id")?, "id")?,
            },
            "CREWED_THIS_TURN" => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                PredicateAST::CrewedThisTurn { reference }
            }
            "COUNTERS_PUT_THIS_TURN" => PredicateAST::CountersPutThisTurn {
                kind: o.opt("kind")?.map(|v| free_str(v, "kind")).transpose()?,
                by: o.opt("by")?.map(PlayerSelectorAST::from_json).transpose()?,
            },
            "ATTACKED_LAST_TURN" => PredicateAST::AttackedLastTurn {
                defender: PlayerSelectorAST::from_json(o.req("defender")?)?,
            },
            "ATTACKED_THIS_TURN" => PredicateAST::AttackedThisTurn {
                defender: PlayerSelectorAST::from_json(o.req("defender")?)?,
                luminaries: match o.opt("includeControlledLuminaries")? {
                    None => false,
                    Some(Value::Bool(true)) => true,
                    Some(_) => {
                        return Err("includeControlledLuminaries is true or absent".to_owned());
                    }
                },
            },
            "COULD_BE_ENCHANTED_BY" => {
                let reference = ReferenceAST::take_from(o)?;
                ReferenceAST::object_name(reference.name())?;
                PredicateAST::CouldBeEnchantedBy { reference }
            }
            "CONTROLLED_SINCE_TURN_BEGAN" => PredicateAST::ControlledSinceTurnBegan,
            "CAST_FROM_ZONE" => {
                let zone = Zone::from_json(o.req("zone")?)?;
                let player = o
                    .opt("player")?
                    .map(PlayerSelectorAST::from_json)
                    .transpose()?;
                check_cast_from(zone, player.is_some())?;
                PredicateAST::CastFromZone { zone, player }
            }
            "WAS_CAST" => PredicateAST::WasCast,
            "HAS_MANA_SYMBOL" => {
                let raw = free_str(o.req("symbol")?, "symbol")?;
                let symbol = crate::mana::ManaSymbol::parse(&raw).map_err(|e| e.to_string())?;
                if raw != symbol.to_string() {
                    return Err("noncanonical mana symbol".into());
                }
                PredicateAST::HasManaSymbol { symbol }
            }
            "HAS_NAME" => match o.opt("names")? {
                Some(names) => PredicateAST::HasNameIn {
                    names: std::sync::Arc::new(name_list(names)?),
                },
                None => PredicateAST::HasName { value: word(o)? },
            },
            "HAS_CARD_TYPE" => PredicateAST::HasCardType { value: word(o)? },
            "HAS_SUBTYPE" => PredicateAST::HasSubtype { value: word(o)? },
            "HAS_SUPERTYPE" => PredicateAST::HasSupertype { value: word(o)? },
            "HAS_COLOR" => PredicateAST::HasColor { value: word(o)? },
            "HAS_KEYWORD" => PredicateAST::HasKeyword {
                keyword: free_str(o.req("keyword")?, "keyword")?,
            },
            "HAS_DESIGNATION" => PredicateAST::HasDesignation {
                kind: free_str(o.req("kind")?, "kind")?,
            },
            "HAS_COUNTER" => {
                let kind = counter_kind(o.req("kind")?)?;
                let compare = match (o.opt("cmp")?, o.opt("value")?) {
                    (None, None) => None,
                    (Some(c), Some(v)) => Some((
                        Cmp::from_json(c)?,
                        Box::new(ValueExpressionAST::from_json(v)?),
                    )),
                    _ => {
                        return Err(
                            "HAS_COUNTER needs both `cmp` and `value`, or neither".to_owned()
                        );
                    }
                };
                PredicateAST::HasCounter { kind, compare }
            }
            "ATTACKING_PLAYER" => PredicateAST::AttackingPlayer { player: player(o)? },
            "ATTACKING_LUMINARY" => PredicateAST::AttackingLuminary { player: player(o)? },
            "CONTROLLED_BY" => PredicateAST::ControlledBy { player: player(o)? },
            "OWNED_BY" => PredicateAST::OwnedBy { player: player(o)? },
            "ZONE_POSITION" => PredicateAST::ZonePosition {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "MANA_VALUE" => PredicateAST::ManaValue {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "POWER" => PredicateAST::Power {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "TOUGHNESS" => PredicateAST::Toughness {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "BASE_POWER" => PredicateAST::BasePower {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "BASE_TOUGHNESS" => PredicateAST::BaseToughness {
                cmp: cmp(o)?,
                value: value(o)?,
            },
            "ATTACHED_TO" => PredicateAST::AttachedTo {
                to: Box::new(ObjectSelectorAST::from_json(o.req("to")?)?),
            },
            "HAS_ATTACHED" => PredicateAST::HasAttached {
                selector: Box::new(ObjectSelectorAST::from_json(o.req("selector")?)?),
            },
            "SHARES" if o.has("withAny") => {
                let attr = SharedAttr::from_json(o.req("attr")?)?;
                let most_common = match o.opt("mostCommon")? {
                    None => false,
                    Some(Value::Bool(true))
                        if matches!(attr, SharedAttr::CreatureType | SharedAttr::Color) =>
                    {
                        true
                    }
                    Some(_) => {
                        return Err("mostCommon is only true, with CREATURE_TYPE or COLOR".into());
                    }
                };
                PredicateAST::SharesAny {
                    attr,
                    with_any: Box::new(ObjectSelectorAST::from_json(o.req("withAny")?)?),
                    most_common,
                }
            }
            "SHARES" => PredicateAST::Shares {
                attr: SharedAttr::from_json(o.req("attr")?)?,
                with: ReferenceAST::from_json(o.req("with")?)?,
            },
            "SAME_AS" => PredicateAST::SameAs {
                reference: ReferenceAST::take_from(o)?,
            },
            "CONTROLS" => PredicateAST::Controls {
                selector: Box::new(ObjectSelectorAST::from_json(o.req("selector")?)?),
                player: o
                    .opt("player")?
                    .map(PlayerSelectorAST::from_json)
                    .transpose()?,
            },
            "PLAYER_HAS_MAX_SPEED" => PredicateAST::PlayerHasMaxSpeed { player: player(o)? },
            "COMPARE" => PredicateAST::Compare {
                cmp: cmp(o)?,
                lhs: Box::new(ValueExpressionAST::from_json(o.req("lhs")?)?),
                rhs: Box::new(ValueExpressionAST::from_json(o.req("rhs")?)?),
            },
            "TEXT_TOKEN_MATCH" => PredicateAST::TextTokenMatch {
                text_token: free_str(o.req("textToken")?, "textToken")?,
                value: free_str(o.req("value")?, "value")?,
            },
            other => return Err(format!("unknown predicate {other:?}")),
        })
    }
}

/// `from` and `notFrom` exclude each other.
fn check_put_from(from: Option<Zone>, not_from: Option<Zone>) -> JResult<()> {
    if from.is_some() && not_from.is_some() {
        return Err("PUT_INTO_ZONE_THIS_TURN has either `from` or `notFrom`".to_owned());
    }
    Ok(())
}

/// A spell is cast from a zone other than the battlefield and the stack, and only a hand, library or
/// graveyard is one player's.
fn check_cast_from(zone: Zone, owned: bool) -> JResult<()> {
    match zone {
        Zone::Hand | Zone::Library | Zone::Graveyard => Ok(()),
        Zone::Exile | Zone::Command if !owned => Ok(()),
        Zone::Exile | Zone::Command => Err("CAST_FROM_ZONE: a shared zone has no player".into()),
        _ => Err(format!("CAST_FROM_ZONE: no spell is cast from {zone}")),
    }
}

/// Decodes the non-empty `conditions` of `AND`/`OR`.
fn conditions(o: &mut Obj<'_>) -> JResult<Vec<PredicateAST>> {
    let items = array_of(o.req("conditions")?, "conditions")?;
    if items.is_empty() {
        return Err("conditions must hold at least one predicate".to_owned());
    }
    items.iter().map(PredicateAST::from_json).collect()
}

impl FromJson for PredicateAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "predicate")?;
        let out = PredicateAST::take_from(&mut o)?;
        o.finish()?;
        Ok(out)
    }
}

impl Members for PredicateAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            PredicateAST::And(cs) | PredicateAST::Or(cs) => {
                if cs.is_empty() {
                    return Err(ser::Error::custom(
                        "conditions must hold at least one predicate",
                    ));
                }
                m.serialize_entry("op", self.name())?;
                return m.serialize_entry("conditions", cs);
            }
            PredicateAST::Not(c) => {
                m.serialize_entry("op", "NOT")?;
                return m.serialize_entry("condition", c);
            }
            _ => {}
        }
        m.serialize_entry("pred", self.name())?;
        match self {
            PredicateAST::CouldProduce { mana } => {
                ser_check(check_mana_type(*mana))?;
                m.serialize_entry("mana", &mana.to_string())
            }
            PredicateAST::HasManaSymbol { symbol } => {
                if !symbol.is_valid() {
                    return Err(ser::Error::custom("invalid mana symbol"));
                }
                m.serialize_entry("symbol", &symbol.to_string())
            }
            PredicateAST::HasNameIn { names } => {
                ser_check(check_name_list(names))?;
                m.serialize_entry("names", names.as_ref())
            }
            PredicateAST::HasName { value }
            | PredicateAST::HasCardType { value }
            | PredicateAST::HasSubtype { value }
            | PredicateAST::HasSupertype { value }
            | PredicateAST::Enchants { value }
            | PredicateAST::HasColor { value } => m.serialize_entry("value", value),
            PredicateAST::HasMost { value } => m.serialize_entry("value", value),
            PredicateAST::HasAbility { kind } => m.serialize_entry("kind", kind),
            PredicateAST::HasKeyword { keyword } => {
                ser_check(check_free_str(keyword, "keyword"))?;
                m.serialize_entry("keyword", keyword)
            }
            PredicateAST::HasDesignation { kind } => {
                ser_check(check_free_str(kind, "kind"))?;
                m.serialize_entry("kind", kind)
            }
            PredicateAST::HasCounter { kind, compare } => {
                ser_check(check_free_str(kind, "kind"))?;
                put_counter_kind(m, kind)?;
                if let Some((cmp, value)) = compare {
                    m.serialize_entry("cmp", cmp)?;
                    m.serialize_entry("value", value)?;
                }
                Ok(())
            }
            PredicateAST::AttackingPlayer { player }
            | PredicateAST::AttackingLuminary { player }
            | PredicateAST::ControlledBy { player }
            | PredicateAST::OwnedBy { player }
            | PredicateAST::ProtectedBy { player }
            | PredicateAST::DrawnThisTurn { player }
            | PredicateAST::PlayerHasMaxSpeed { player } => m.serialize_entry("player", player),
            PredicateAST::ZonePosition { cmp, value }
            | PredicateAST::ManaValue { cmp, value }
            | PredicateAST::Power { cmp, value }
            | PredicateAST::Toughness { cmp, value }
            | PredicateAST::BasePower { cmp, value }
            | PredicateAST::BaseToughness { cmp, value } => {
                m.serialize_entry("cmp", cmp)?;
                m.serialize_entry("value", value)
            }
            PredicateAST::CountersPutThisTurn { kind, by } => {
                if let Some(kind) = kind {
                    ser_check(check_free_str(kind, "kind"))?;
                    m.serialize_entry("kind", kind)?;
                }
                if let Some(by) = by {
                    m.serialize_entry("by", by)?;
                }
                Ok(())
            }
            PredicateAST::AttackedLastTurn { defender } => m.serialize_entry("defender", defender),
            PredicateAST::Targets { matches, only, of } => {
                m.serialize_entry("matches", matches)?;
                if *only {
                    m.serialize_entry("only", only)?;
                }
                match of {
                    Some(of) => m.serialize_entry("of", of),
                    None => Ok(()),
                }
            }
            PredicateAST::ControllerMatches { matches } | PredicateAST::TargetedBy { matches } => {
                m.serialize_entry("matches", matches)
            }
            PredicateAST::AttackedThisTurn {
                defender,
                luminaries,
            } => {
                m.serialize_entry("defender", defender)?;
                if *luminaries {
                    m.serialize_entry("includeControlledLuminaries", luminaries)?;
                }
                Ok(())
            }
            PredicateAST::Blocks { reference }
            | PredicateAST::BlockedBy { reference }
            | PredicateAST::CouldBeTargetOf { reference }
            | PredicateAST::CouldBeEnchantedBy { reference }
            | PredicateAST::BandedWith { reference }
            | PredicateAST::WasAttachedTo { reference }
            | PredicateAST::PairedWith { reference }
            | PredicateAST::ExploitedBy { reference }
            | PredicateAST::CrewedThisTurn { reference } => {
                ser_check(ReferenceAST::object_name(reference.name()))?;
                reference.members(m)
            }
            PredicateAST::ExiledBy { player, by_ability } => {
                m.serialize_entry("player", player)?;
                if *by_ability {
                    m.serialize_entry("byAbility", by_ability)?;
                }
                Ok(())
            }
            PredicateAST::SameAs { reference } => reference.members(m),
            PredicateAST::DamageThisTurn { role, combat } => {
                m.serialize_entry("role", role)?;
                if let Some(value) = combat {
                    m.serialize_entry("combat", value)?;
                }
                Ok(())
            }
            PredicateAST::PutIntoZoneThisTurn {
                from,
                not_from,
                cause,
                this_combat,
            } => {
                ser_check(check_put_from(*from, *not_from))?;
                if let Some(zone) = from {
                    m.serialize_entry("from", zone)?;
                }
                if let Some(zone) = not_from {
                    m.serialize_entry("notFrom", zone)?;
                }
                if let Some(cause) = cause {
                    m.serialize_entry("cause", cause)?;
                }
                if *this_combat {
                    m.serialize_entry("thisCombat", &true)?;
                }
                Ok(())
            }
            PredicateAST::BlockPairThisTurn {
                role,
                with,
                this_combat,
            } => {
                m.serialize_entry("role", role)?;
                if let Some(with) = with {
                    m.serialize_entry("with", with)?;
                }
                if *this_combat {
                    m.serialize_entry("thisCombat", this_combat)?;
                }
                Ok(())
            }
            PredicateAST::AttackedBy {
                reference,
                last_combat,
            } => {
                ser_check(ReferenceAST::object_name(reference.name()))?;
                reference.members(m)?;
                if *last_combat {
                    m.serialize_entry("lastCombat", last_combat)?;
                }
                Ok(())
            }
            PredicateAST::HadAttached { matches } => m.serialize_entry("matches", matches),
            PredicateAST::DamagedThisGame {
                by,
                combat,
                this_turn,
            } => {
                m.serialize_entry("by", by)?;
                if let Some(combat) = combat {
                    m.serialize_entry("combat", combat)?;
                }
                if *this_turn {
                    m.serialize_entry("thisTurn", this_turn)?;
                }
                Ok(())
            }
            PredicateAST::HasAbilityId { id } => {
                ser_check(check_free_str(id, "id"))?;
                m.serialize_entry("id", id)
            }
            PredicateAST::CastFromZone { zone, player } => {
                ser_check(check_cast_from(*zone, player.is_some()))?;
                m.serialize_entry("zone", zone)?;
                if let Some(player) = player {
                    m.serialize_entry("player", player)?;
                }
                Ok(())
            }
            PredicateAST::AttachedTo { to } => m.serialize_entry("to", to),
            PredicateAST::HasAttached { selector } => m.serialize_entry("selector", selector),
            PredicateAST::Shares { attr, with } => {
                m.serialize_entry("attr", attr)?;
                m.serialize_entry("with", with)
            }
            PredicateAST::SharesAny {
                attr,
                with_any,
                most_common,
            } => {
                m.serialize_entry("attr", attr)?;
                m.serialize_entry("withAny", with_any)?;
                if *most_common {
                    m.serialize_entry("mostCommon", most_common)?;
                }
                Ok(())
            }
            PredicateAST::Controls { selector, player } => {
                m.serialize_entry("selector", selector)?;
                if let Some(p) = player {
                    m.serialize_entry("player", p)?;
                }
                Ok(())
            }
            PredicateAST::Compare { cmp, lhs, rhs } => {
                m.serialize_entry("cmp", cmp)?;
                m.serialize_entry("lhs", lhs)?;
                m.serialize_entry("rhs", rhs)
            }
            PredicateAST::TextTokenMatch { text_token, value } => {
                ser_check(check_free_str(text_token, "textToken"))?;
                ser_check(check_free_str(value, "value"))?;
                m.serialize_entry("textToken", text_token)?;
                m.serialize_entry("value", value)
            }
            _ => Ok(()),
        }
    }
}

impl Serialize for PredicateAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

// ---------------------------------------------------------------------------------------------
// ObjectAttr / PlayerAttr

impl FromJson for ObjectAttr {
    fn from_json(v: &Value) -> JResult<Self> {
        if let Value::String(s) = v {
            return match s.as_str() {
                "POWER" => Ok(ObjectAttr::Power),
                "TOUGHNESS" => Ok(ObjectAttr::Toughness),
                "BASE_POWER" => Ok(ObjectAttr::BasePower),
                "BASE_TOUGHNESS" => Ok(ObjectAttr::BaseToughness),
                "MANA_VALUE" => Ok(ObjectAttr::ManaValue),
                "LOYALTY" => Ok(ObjectAttr::Loyalty),
                "DEFENSE" => Ok(ObjectAttr::Defense),
                "COLOR_COUNT" => Ok(ObjectAttr::ColorCount),
                "BLOCKER_COUNT" => Ok(ObjectAttr::BlockerCount),
                "ATTACKS_THIS_TURN" => Ok(ObjectAttr::AttacksThisTurn),
                "ZONE_POSITION" => Ok(ObjectAttr::ZonePosition),
                "NOTED_TYPES" => Ok(ObjectAttr::NotedTypes),
                other => Err(format!("unknown object attr {other:?}")),
            };
        }
        match single_member(v, "object attr")? {
            ("COUNTERS", kind) => Ok(ObjectAttr::Counters(free_str(kind, "COUNTERS")?)),
            ("ATTACHED", kind) => Ok(ObjectAttr::Attached(free_str(kind, "ATTACHED")?)),
            ("KEYWORD_SUM", id) => Ok(ObjectAttr::KeywordSum(free_str(id, "KEYWORD_SUM")?)),
            ("IS_TYPE", kind) => Ok(ObjectAttr::IsType(free_str(kind, "IS_TYPE")?)),
            (other, _) => Err(format!("unknown object attr {other:?}")),
        }
    }
}

impl Serialize for ObjectAttr {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let name = match self {
            ObjectAttr::Power => "POWER",
            ObjectAttr::Toughness => "TOUGHNESS",
            ObjectAttr::BasePower => "BASE_POWER",
            ObjectAttr::BaseToughness => "BASE_TOUGHNESS",
            ObjectAttr::ManaValue => "MANA_VALUE",
            ObjectAttr::Loyalty => "LOYALTY",
            ObjectAttr::Defense => "DEFENSE",
            ObjectAttr::ColorCount => "COLOR_COUNT",
            ObjectAttr::BlockerCount => "BLOCKER_COUNT",
            ObjectAttr::AttacksThisTurn => "ATTACKS_THIS_TURN",
            ObjectAttr::ZonePosition => "ZONE_POSITION",
            ObjectAttr::NotedTypes => "NOTED_TYPES",
            ObjectAttr::Counters(kind) => {
                ser_check(check_free_str(kind, "COUNTERS"))?;
                return tagged(s, "COUNTERS", kind);
            }
            ObjectAttr::Attached(kind) => {
                ser_check(check_free_str(kind, "ATTACHED"))?;
                return tagged(s, "ATTACHED", kind);
            }
            ObjectAttr::KeywordSum(id) => {
                ser_check(check_free_str(id, "KEYWORD_SUM"))?;
                return tagged(s, "KEYWORD_SUM", id);
            }
            ObjectAttr::IsType(kind) => {
                ser_check(check_free_str(kind, "IS_TYPE"))?;
                return tagged(s, "IS_TYPE", kind);
            }
        };
        s.serialize_str(name)
    }
}

impl FromJson for PlayerAttr {
    fn from_json(v: &Value) -> JResult<Self> {
        if let Value::String(s) = v {
            return match s.as_str() {
                "LIFE" => Ok(PlayerAttr::Life),
                "SPEED" => Ok(PlayerAttr::Speed),
                "HAND_SIZE" => Ok(PlayerAttr::HandSize),
                "LIBRARY_SIZE" => Ok(PlayerAttr::LibrarySize),
                "GRAVEYARD_SIZE" => Ok(PlayerAttr::GraveyardSize),
                "COMMAND_CASTS" => Ok(PlayerAttr::CommandCasts),
                "LIFE_AT_TURN_START" => Ok(PlayerAttr::LifeAtTurnStart),
                "UNSPENT_MANA" => Ok(PlayerAttr::UnspentMana(None)),
                other => Err(format!("unknown player attr {other:?}")),
            };
        }
        match single_member(v, "player attr")? {
            ("COUNTERS", kind) => Ok(PlayerAttr::Counters(free_str(kind, "COUNTERS")?)),
            ("UNSPENT_MANA", kind) => Ok(PlayerAttr::UnspentMana(Some(mana_letter(kind)?))),
            ("DEVOTION", colors) => {
                let colors = array_of(colors, "DEVOTION")?
                    .iter()
                    .map(WordRef::from_json)
                    .collect::<JResult<Vec<_>>>()?;
                if colors.is_empty() {
                    return Err("DEVOTION needs at least one color".to_owned());
                }
                Ok(PlayerAttr::Devotion(colors))
            }
            (other, _) => Err(format!("unknown player attr {other:?}")),
        }
    }
}

impl Serialize for PlayerAttr {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let name = match self {
            PlayerAttr::Life => "LIFE",
            PlayerAttr::Speed => "SPEED",
            PlayerAttr::HandSize => "HAND_SIZE",
            PlayerAttr::LibrarySize => "LIBRARY_SIZE",
            PlayerAttr::GraveyardSize => "GRAVEYARD_SIZE",
            PlayerAttr::CommandCasts => "COMMAND_CASTS",
            PlayerAttr::LifeAtTurnStart => "LIFE_AT_TURN_START",
            PlayerAttr::UnspentMana(None) => "UNSPENT_MANA",
            PlayerAttr::UnspentMana(Some(kind)) => return tagged(s, "UNSPENT_MANA", kind),
            PlayerAttr::Counters(kind) => {
                ser_check(check_free_str(kind, "COUNTERS"))?;
                return tagged(s, "COUNTERS", kind);
            }
            PlayerAttr::Devotion(colors) => {
                if colors.is_empty() {
                    return Err(ser::Error::custom("DEVOTION needs at least one color"));
                }
                return tagged(s, "DEVOTION", colors);
            }
        };
        s.serialize_str(name)
    }
}

// ---------------------------------------------------------------------------------------------
// HistoryQuery

impl HistoryQuery {
    /// The tag of this query, e.g. `"LIFE_LOST_THIS_TURN"` (REQ-DSL-003).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            HistoryQuery::SpellsCastThisTurn { .. } => "SPELLS_CAST_THIS_TURN",
            HistoryQuery::SpellsCastSinceYourLastTurn { .. } => "SPELLS_CAST_SINCE_YOUR_LAST_TURN",
            HistoryQuery::LifeLostThisTurn { .. } => "LIFE_LOST_THIS_TURN",
            HistoryQuery::LifeGainedThisTurn { .. } => "LIFE_GAINED_THIS_TURN",
            HistoryQuery::CardsDrawnThisTurn { .. } => "CARDS_DRAWN_THIS_TURN",
            HistoryQuery::CardsDiscardedThisTurn { .. } => "CARDS_DISCARDED_THIS_TURN",
            HistoryQuery::PermanentsSacrificedThisTurn { .. } => "PERMANENTS_SACRIFICED_THIS_TURN",
            HistoryQuery::PermanentsEnteredThisTurn { .. } => "PERMANENTS_ENTERED_THIS_TURN",
            HistoryQuery::CountersPutThisTurn { .. } => "COUNTERS_PUT_THIS_TURN",
            HistoryQuery::ScriedOrSurveilledThisTurn { .. } => "SCRIED_OR_SURVEILLED_THIS_TURN",
            HistoryQuery::SearchedLibraryThisTurn { .. } => "SEARCHED_LIBRARY_THIS_TURN",
            HistoryQuery::LandsTappedForManaThisTurn { .. } => "LANDS_TAPPED_FOR_MANA_THIS_TURN",
            HistoryQuery::CreaturesDiedThisTurn { .. } => "CREATURES_DIED_THIS_TURN",
            HistoryQuery::ZoneChangesThisTurn { .. } => "ZONE_CHANGES_THIS_TURN",
            HistoryQuery::DamageThisTurn(_) => "DAMAGE_THIS_TURN",
            HistoryQuery::ManaSpentToCast { .. } => "MANA_SPENT_TO_CAST",
        }
    }
}

/// `COULD_PRODUCE` asks for a type of mana, not for a symbol that can be paid in several ways.
fn check_mana_type(symbol: crate::mana::ManaSymbol) -> JResult<()> {
    use crate::mana::ManaSymbol;
    if matches!(symbol, ManaSymbol::Colored(_) | ManaSymbol::Colorless) {
        Ok(())
    } else {
        Err("COULD_PRODUCE needs one of {W}, {U}, {B}, {R}, {G} and {C}".into())
    }
}

/// A member that is `true` or absent.
fn only_true(o: &mut Obj<'_>, key: &str) -> JResult<bool> {
    match o.opt(key)? {
        None => Ok(false),
        Some(Value::Bool(true)) => Ok(true),
        Some(_) => Err(format!("{key} is true or absent")),
    }
}

fn check_arrived(arrived: bool, condition: Option<&PredicateAST>) -> JResult<()> {
    if arrived && condition.is_none() {
        return Err("`as` needs `where`".to_owned());
    }
    Ok(())
}

impl FromJson for HistoryQuery {
    fn from_json(v: &Value) -> JResult<Self> {
        let (tag, body) = single_member(v, "history query")?;
        let mut o = Obj::new(body, "history query body")?;
        let player = |o: &mut Obj<'_>| PlayerSelectorAST::from_json(o.req("player")?);
        let condition = |o: &mut Obj<'_>| -> JResult<Option<PredicateAST>> {
            o.opt("where")?.map(PredicateAST::from_json).transpose()
        };
        let out = match tag {
            "SPELLS_CAST_THIS_TURN" => HistoryQuery::SpellsCastThisTurn {
                player: o
                    .opt("player")?
                    .map(PlayerSelectorAST::from_json)
                    .transpose()?,
                condition: condition(&mut o)?,
            },
            "SPELLS_CAST_SINCE_YOUR_LAST_TURN" => HistoryQuery::SpellsCastSinceYourLastTurn {
                player: player(&mut o)?,
                condition: condition(&mut o)?,
            },
            "LIFE_LOST_THIS_TURN" => HistoryQuery::LifeLostThisTurn {
                player: player(&mut o)?,
            },
            "LIFE_GAINED_THIS_TURN" => HistoryQuery::LifeGainedThisTurn {
                player: player(&mut o)?,
            },
            "CARDS_DRAWN_THIS_TURN" => HistoryQuery::CardsDrawnThisTurn {
                player: player(&mut o)?,
            },
            "CARDS_DISCARDED_THIS_TURN" => HistoryQuery::CardsDiscardedThisTurn {
                player: player(&mut o)?,
            },
            "PERMANENTS_SACRIFICED_THIS_TURN" => HistoryQuery::PermanentsSacrificedThisTurn {
                condition: condition(&mut o)?,
            },
            "PERMANENTS_ENTERED_THIS_TURN" => HistoryQuery::PermanentsEnteredThisTurn {
                condition: condition(&mut o)?,
                per: match o.opt("per")?.map(HistoryPer::from_json).transpose()? {
                    Some(HistoryPer::Power) => {
                        return Err("PERMANENTS_ENTERED_THIS_TURN per is OPPONENT".to_owned());
                    }
                    per => per,
                },
                turns: match o.opt("turns")?.map(DamageTurns::from_json).transpose()? {
                    Some(DamageTurns::SinceYourLastTurn) => {
                        return Err("PERMANENTS_ENTERED_THIS_TURN turns is LAST_TURN".to_owned());
                    }
                    turns => turns,
                },
            },
            "COUNTERS_PUT_THIS_TURN" => HistoryQuery::CountersPutThisTurn {
                kind: o.opt("kind")?.map(|v| free_str(v, "kind")).transpose()?,
                by: o.opt("by")?.map(PlayerSelectorAST::from_json).transpose()?,
                condition: condition(&mut o)?,
            },
            "SCRIED_OR_SURVEILLED_THIS_TURN" => HistoryQuery::ScriedOrSurveilledThisTurn {
                player: player(&mut o)?,
                action: o.opt("action")?.map(LibraryLook::from_json).transpose()?,
            },
            "LANDS_TAPPED_FOR_MANA_THIS_TURN" => HistoryQuery::LandsTappedForManaThisTurn {
                player: player(&mut o)?,
            },
            "SEARCHED_LIBRARY_THIS_TURN" => HistoryQuery::SearchedLibraryThisTurn {
                player: player(&mut o)?,
                own_library: match o.opt("ownLibrary")? {
                    None => None,
                    Some(v) => Some(v.as_bool().ok_or("ownLibrary is true or false")?),
                },
            },
            "CREATURES_DIED_THIS_TURN" => HistoryQuery::CreaturesDiedThisTurn {
                condition: condition(&mut o)?,
            },
            "ZONE_CHANGES_THIS_TURN" => {
                let from = o.opt("from")?.map(Zone::from_json).transpose()?;
                let to = o.opt("to")?.map(Zone::from_json).transpose()?;
                let form = o.opt("as")?;
                let condition = condition(&mut o)?;
                check_arrived(form.is_some(), condition.as_ref())?;
                if form.is_some_and(|v| v != "ARRIVED") {
                    return Err("`as` is `ARRIVED` or absent".to_owned());
                }
                HistoryQuery::ZoneChangesThisTurn {
                    from,
                    to,
                    arrived: form.is_some(),
                    condition,
                    per: o.opt("per")?.map(HistoryPer::from_json).transpose()?,
                }
            }
            "DAMAGE_THIS_TURN" => {
                let part = |v: Option<&Value>| {
                    v.map(|v| PredicateAST::from_json(v).map(Box::new))
                        .transpose()
                };
                let flag =
                    |v: Option<&Value>, what: &str| v.map(|v| json::bool_of(v, what)).transpose();
                let excess = flag(o.opt("excess")?, "excess")?;
                if excess == Some(false) {
                    return Err("`excess` is true or absent".to_owned());
                }
                let query = DamageHistory {
                    source: part(o.opt("source")?)?,
                    recipient: part(o.opt("recipient")?)?,
                    combat: flag(o.opt("combat")?, "combat")?,
                    excess: excess.is_some(),
                    per: o.opt("per")?.map(DamagePer::from_json).transpose()?,
                    count: o.opt("count")?.map(DamageCount::from_json).transpose()?,
                    turns: o.opt("turns")?.map(DamageTurns::from_json).transpose()?,
                };
                query.check()?;
                HistoryQuery::DamageThisTurn(query)
            }
            "MANA_SPENT_TO_CAST" => {
                let reference = ReferenceAST::take_from(&mut o)?;
                let color = o.opt("color")?.map(WordRef::from_json).transpose()?;
                let source = o
                    .opt("source")?
                    .map(|v| free_str(v, "source"))
                    .transpose()?;
                if let Some(s) = &source
                    && (color.is_some() || s != "this" && !MANA_SOURCES.contains(&s.as_str()))
                {
                    return Err(format!("bad mana source {s:?}, or a source and a color"));
                }
                HistoryQuery::ManaSpentToCast {
                    reference,
                    color,
                    source,
                }
            }
            other => return Err(format!("unknown history query {other:?}")),
        };
        o.finish()?;
        Ok(out)
    }
}

impl DamageHistory {
    /// `per` and `count` exclude each other.
    fn check(&self) -> JResult<()> {
        if self.per.is_some() && self.count.is_some() {
            return Err("DAMAGE_THIS_TURN has either `per` or `count`".to_owned());
        }
        Ok(())
    }
}

/// The body object of a [`HistoryQuery`].
struct HistoryBody<'a>(&'a HistoryQuery);

impl Members for HistoryBody<'_> {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self.0 {
            HistoryQuery::SpellsCastThisTurn { player, condition } => {
                if let Some(p) = player {
                    m.serialize_entry("player", p)?;
                }
                if let Some(c) = condition {
                    m.serialize_entry("where", c)?;
                }
                Ok(())
            }
            HistoryQuery::SpellsCastSinceYourLastTurn { player, condition } => {
                m.serialize_entry("player", player)?;
                if let Some(c) = condition {
                    m.serialize_entry("where", c)?;
                }
                Ok(())
            }
            HistoryQuery::LifeLostThisTurn { player }
            | HistoryQuery::LifeGainedThisTurn { player }
            | HistoryQuery::CardsDrawnThisTurn { player }
            | HistoryQuery::CardsDiscardedThisTurn { player } => {
                m.serialize_entry("player", player)
            }
            HistoryQuery::PermanentsEnteredThisTurn {
                condition,
                per,
                turns,
            } => {
                if let Some(c) = condition {
                    m.serialize_entry("where", c)?;
                }
                if let Some(turns) = turns {
                    m.serialize_entry("turns", turns)?;
                }
                if let Some(per) = per {
                    m.serialize_entry("per", per)?;
                }
                Ok(())
            }
            HistoryQuery::CountersPutThisTurn {
                kind,
                by,
                condition,
            } => {
                if let Some(kind) = kind {
                    ser_check(check_free_str(kind, "kind"))?;
                    m.serialize_entry("kind", kind)?;
                }
                if let Some(by) = by {
                    m.serialize_entry("by", by)?;
                }
                if let Some(c) = condition {
                    m.serialize_entry("where", c)?;
                }
                Ok(())
            }
            HistoryQuery::ScriedOrSurveilledThisTurn { player, action } => {
                m.serialize_entry("player", player)?;
                if let Some(action) = action {
                    m.serialize_entry("action", action)?;
                }
                Ok(())
            }
            HistoryQuery::LandsTappedForManaThisTurn { player } => {
                m.serialize_entry("player", player)
            }
            HistoryQuery::SearchedLibraryThisTurn {
                player,
                own_library,
            } => {
                m.serialize_entry("player", player)?;
                if let Some(own) = own_library {
                    m.serialize_entry("ownLibrary", own)?;
                }
                Ok(())
            }
            HistoryQuery::PermanentsSacrificedThisTurn { condition }
            | HistoryQuery::CreaturesDiedThisTurn { condition } => match condition {
                Some(c) => m.serialize_entry("where", c),
                None => Ok(()),
            },
            HistoryQuery::ZoneChangesThisTurn {
                from,
                to,
                arrived,
                condition,
                per,
            } => {
                ser_check(check_arrived(*arrived, condition.as_ref()))?;
                if let Some(zone) = from {
                    m.serialize_entry("from", zone)?;
                }
                if let Some(zone) = to {
                    m.serialize_entry("to", zone)?;
                }
                if *arrived {
                    m.serialize_entry("as", "ARRIVED")?;
                }
                if let Some(c) = condition {
                    m.serialize_entry("where", c)?;
                }
                if let Some(per) = per {
                    m.serialize_entry("per", per)?;
                }
                Ok(())
            }
            HistoryQuery::DamageThisTurn(query) => {
                ser_check(query.check())?;
                if let Some(p) = &query.source {
                    m.serialize_entry("source", p)?;
                }
                if let Some(p) = &query.recipient {
                    m.serialize_entry("recipient", p)?;
                }
                if let Some(combat) = query.combat {
                    m.serialize_entry("combat", &combat)?;
                }
                if query.excess {
                    m.serialize_entry("excess", &true)?;
                }
                if let Some(per) = query.per {
                    m.serialize_entry("per", &per)?;
                }
                if let Some(count) = query.count {
                    m.serialize_entry("count", &count)?;
                }
                if let Some(turns) = query.turns {
                    m.serialize_entry("turns", &turns)?;
                }
                Ok(())
            }
            HistoryQuery::ManaSpentToCast {
                reference,
                color,
                source,
            } => {
                reference.members(m)?;
                if let Some(s) = source {
                    m.serialize_entry("source", s)?;
                }
                match color {
                    Some(c) => m.serialize_entry("color", c),
                    None => Ok(()),
                }
            }
        }
    }
}

impl Serialize for HistoryQuery {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        tagged(s, self.name(), &AsMap(&HistoryBody(self)))
    }
}

// ---------------------------------------------------------------------------------------------
// ValueExpressionAST

impl ValueExpressionAST {
    /// The wire tag of this expression (`"LITERAL"`, `"X"`, `"COUNT"`, ...) (REQ-DSL-003).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            ValueExpressionAST::Literal(_) => "LITERAL",
            ValueExpressionAST::X => "X",
            ValueExpressionAST::Count(_) => "COUNT",
            ValueExpressionAST::Attr { .. } => "ATTR",
            ValueExpressionAST::PlayerAttr { .. } => "PLAYER_ATTR",
            ValueExpressionAST::Math { .. } => "MATH",
            ValueExpressionAST::Aggregate { .. } => "AGGREGATE",
            ValueExpressionAST::Distinct { .. } => "DISTINCT",
            ValueExpressionAST::History(_) => "HISTORY",
            ValueExpressionAST::Memory(_) => "MEMORY",
        }
    }
}

impl FromJson for ValueExpressionAST {
    fn from_json(v: &Value) -> JResult<Self> {
        if let Value::String(s) = v {
            return if s == "X" {
                Ok(ValueExpressionAST::X)
            } else {
                Err(format!(
                    "a value expression string must be \"X\", found {s:?}"
                ))
            };
        }
        let (tag, body) = single_member(v, "value expression")?;
        Ok(match tag {
            "LITERAL" => ValueExpressionAST::Literal(int_of(body, "LITERAL")?),
            "COUNT" => ValueExpressionAST::Count(Box::new(ObjectSelectorAST::from_json(body)?)),
            "ATTR" => {
                let mut o = Obj::new(body, "ATTR")?;
                let reference = ReferenceAST::take_from(&mut o)?;
                let attr = ObjectAttr::from_json(o.req("attr")?)?;
                o.finish()?;
                ValueExpressionAST::Attr { reference, attr }
            }
            "PLAYER_ATTR" => {
                let mut o = Obj::new(body, "PLAYER_ATTR")?;
                let reference = ReferenceAST::take_from(&mut o)?;
                let attr = PlayerAttr::from_json(o.req("attr")?)?;
                o.finish()?;
                ValueExpressionAST::PlayerAttr { reference, attr }
            }
            "MATH" => {
                let mut o = Obj::new(body, "MATH")?;
                let op = MathOp::from_json(o.req("op")?)?;
                let lhs = Box::new(ValueExpressionAST::from_json(o.req("lhs")?)?);
                let rhs = Box::new(ValueExpressionAST::from_json(o.req("rhs")?)?);
                o.finish()?;
                ValueExpressionAST::Math { op, lhs, rhs }
            }
            "AGGREGATE" => {
                let mut o = Obj::new(body, "AGGREGATE")?;
                let op = AggregateOp::from_json(o.req("op")?)?;
                let attr = AggregateAttr::from_json(o.req("attr")?)?;
                let color = if attr == AggregateAttr::ManaSymbols {
                    o.opt("color")?.map(WordRef::from_json).transpose()?
                } else {
                    None
                };
                let counter_kind = if attr == AggregateAttr::Counters {
                    o.opt("counterKind")?
                        .map(|v| free_str(v, "counterKind"))
                        .transpose()?
                } else {
                    None
                };
                let selector = Box::new(ObjectSelectorAST::from_json(o.req("selector")?)?);
                o.finish()?;
                ValueExpressionAST::Aggregate {
                    op,
                    attr,
                    color,
                    counter_kind,
                    selector,
                }
            }
            "DISTINCT" => {
                let mut o = Obj::new(body, "DISTINCT")?;
                let attr = DistinctAttr::from_json(o.req("attr")?)?;
                let selector = Box::new(ObjectSelectorAST::from_json(o.req("selector")?)?);
                let largest = match o.opt("largest")? {
                    None => None,
                    Some(Value::Bool(true))
                        if !matches!(attr, DistinctAttr::Power | DistinctAttr::Toughness) =>
                    {
                        Some(true)
                    }
                    Some(_) => return Err("largest is true or absent, for no number of P/T".into()),
                };
                o.finish()?;
                ValueExpressionAST::Distinct {
                    attr,
                    selector,
                    largest,
                }
            }
            "HISTORY" => ValueExpressionAST::History(Box::new(HistoryQuery::from_json(body)?)),
            "MEMORY" => ValueExpressionAST::Memory(free_str(body, "MEMORY")?),
            other => return Err(format!("unknown value expression {other:?}")),
        })
    }
}

/// The body object of `ATTR`, `PLAYER_ATTR`, `MATH` and `DISTINCT`.
struct ValueBody<'a>(&'a ValueExpressionAST);

impl Members for ValueBody<'_> {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self.0 {
            ValueExpressionAST::Attr { reference, attr } => {
                reference.members(m)?;
                m.serialize_entry("attr", attr)
            }
            ValueExpressionAST::PlayerAttr { reference, attr } => {
                reference.members(m)?;
                m.serialize_entry("attr", attr)
            }
            ValueExpressionAST::Math { op, lhs, rhs } => {
                m.serialize_entry("op", op)?;
                m.serialize_entry("lhs", lhs)?;
                m.serialize_entry("rhs", rhs)
            }
            ValueExpressionAST::Aggregate {
                op,
                attr,
                color,
                counter_kind,
                selector,
            } => {
                m.serialize_entry("op", op)?;
                m.serialize_entry("attr", attr)?;
                if color.is_some() && *attr != AggregateAttr::ManaSymbols {
                    return Err(ser::Error::custom("color is only for MANA_SYMBOLS"));
                }
                if let Some(word) = color {
                    m.serialize_entry("color", word)?;
                }
                if let Some(kind) = counter_kind {
                    if *attr != AggregateAttr::Counters {
                        return Err(serde::ser::Error::custom("counterKind requires COUNTERS"));
                    }
                    ser_check(check_free_str(kind, "counterKind"))?;
                    m.serialize_entry("counterKind", kind)?;
                }
                m.serialize_entry("selector", selector)
            }
            ValueExpressionAST::Distinct {
                attr,
                selector,
                largest,
            } => {
                m.serialize_entry("attr", attr)?;
                m.serialize_entry("selector", selector)?;
                if let Some(largest) = largest {
                    m.serialize_entry("largest", largest)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl Serialize for ValueExpressionAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ValueExpressionAST::Literal(i) => {
                ser_check(check_int(*i, "LITERAL"))?;
                tagged(s, "LITERAL", i)
            }
            ValueExpressionAST::X => s.serialize_str("X"),
            ValueExpressionAST::Count(sel) => tagged(s, "COUNT", sel),
            ValueExpressionAST::History(q) => tagged(s, "HISTORY", q),
            ValueExpressionAST::Memory(key) => {
                ser_check(check_free_str(key, "MEMORY"))?;
                tagged(s, "MEMORY", key)
            }
            ValueExpressionAST::Attr { .. }
            | ValueExpressionAST::PlayerAttr { .. }
            | ValueExpressionAST::Math { .. }
            | ValueExpressionAST::Aggregate { .. }
            | ValueExpressionAST::Distinct { .. } => {
                tagged(s, self.name(), &AsMap(&ValueBody(self)))
            }
        }
    }
}

deserialize_via_from_json!(
    WordRef,
    ReferenceAST,
    PlayerSelectorAST,
    Ordering,
    SelectorFilter,
    ObjectSelectorAST,
    PredicateAST,
    ObjectAttr,
    PlayerAttr,
    HistoryQuery,
    ValueExpressionAST,
);
