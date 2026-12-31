// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The interpreter's data types: referents, chosen values, object views, the injected
//! environment, the evaluation context and results (REQ-DSL-003, REQ-ARCH-002).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::{CanonicalEncode, put_variant};
use fineprint_base::ids::{ObjectId, PlayerId, Timestamp};
use fineprint_dsl::expr::{ReferenceAST, Zone};

use crate::events::History;
use crate::memory::Memory;
use crate::objects::Characteristics;

/// What a reference names: one object or one player (REQ-DSL-003, SRS §14.4.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Referent {
    /// An object, by its current id.
    Object(ObjectId),
    /// A player.
    Player(PlayerId),
}

impl crate::rename::Rename for Referent {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::Object(a) => {
                a.rename(to);
            }
            Self::Player(_) => (),
        }
    }
}

impl CanonicalEncode for Referent {
    /// `Object` 0 or `Player` 1, then the id.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            Referent::Object(id) => {
                put_variant(out, 0);
                id.encode_canonical(out);
            }
            Referent::Player(id) => {
                put_variant(out, 1);
                id.encode_canonical(out);
            }
        }
    }
}

/// A value chosen earlier and read back by `CHOSEN(key)` (REQ-DSL-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChosenValue {
    /// A chosen object.
    Object(ObjectId),
    /// A chosen player.
    Player(PlayerId),
    /// A chosen number (not a referent: `CHOSEN` of a number is unresolved).
    Number(i64),
    /// The selected word, available only to scoped word expressions.
    Word(String),
}

impl crate::rename::Rename for ChosenValue {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::Object(a) => {
                a.rename(to);
            }
            Self::Player(_) | Self::Number(_) | Self::Word(_) => (),
        }
    }
}

impl CanonicalEncode for ChosenValue {
    /// `Object` 0, `Player` 1 or `Number` 2 or `Word` 3, then the value.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            ChosenValue::Object(id) => {
                put_variant(out, 0);
                id.encode_canonical(out);
            }
            ChosenValue::Player(id) => {
                put_variant(out, 1);
                id.encode_canonical(out);
            }
            ChosenValue::Word(word) => {
                put_variant(out, 3);
                word.encode_canonical(out);
            }
            ChosenValue::Number(n) => {
                put_variant(out, 2);
                n.encode_canonical(out);
            }
        }
    }
}

/// One object as the interpreter reads it (REQ-DSL-003): every field is already
/// layer-evaluated by the environment. The interpreter never reads the raw card.
///
/// This view is omniscient (it carries hidden data such as a face-down object's
/// characteristics); it never leaves the rules engine except through the redacted view
/// (REQ-CORE-004, R12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectView {
    /// The object's id.
    pub id: ObjectId,
    /// The zone the object is in (or was in, for last known information).
    pub zone: Zone,
    /// The owner.
    pub owner: PlayerId,
    /// The controller; `None` for an object without one (e.g. a card in a graveyard).
    pub controller: Option<PlayerId>,
    /// The evaluated characteristics (names, types, subtypes, supertypes, colors, loyalty,
    /// defense).
    pub characteristics: Characteristics,
    /// The evaluated mana value.
    pub mana_value: i64,
    /// The evaluated power, if the object has one.
    pub power: Option<i64>,
    /// The evaluated toughness, if the object has one.
    pub toughness: Option<i64>,
    /// The loyalty (counters on the battlefield, printed elsewhere), if any.
    pub loyalty: Option<i64>,
    /// The defense, if any.
    pub defense: Option<i64>,
    /// The object's timestamp.
    pub timestamp: Timestamp,
    /// Position in its zone (0 = first).
    pub zone_position: u32,
    /// Whether the object is a token.
    pub is_token: bool,
    /// Whether the object is face down.
    pub face_down: bool,
    /// Whether the object is tapped.
    pub tapped: bool,
    /// Whether the object is attacking.
    pub attacking: bool,
    /// Whether the object is blocking.
    pub blocking: bool,
    /// Whether the object entered the battlefield this turn.
    pub entered_this_turn: bool,
    /// Whether the object was cast.
    pub was_cast: bool,
    /// The keyword abilities the object has (evaluated).
    pub keywords: BTreeSet<String>,
    /// The designations the object has.
    pub designations: BTreeSet<String>,
    /// Counters on the object by kind.
    pub counters: BTreeMap<String, i64>,
    /// For last known information: what was attached to the object as it left.
    pub(crate) last_attached: Option<Vec<(ObjectId, crate::memory::AttachedAs)>>,
}

crate::rename::rename_ids!(ObjectView { id, timestamp, last_attached } keep { zone, owner, controller, characteristics, mana_value, power, toughness, loyalty, defense, zone_position, is_token, face_down, tapped, attacking, blocking, entered_this_turn, was_cast, keywords, designations, counters });

impl ObjectView {
    /// A view with the given identity and characteristics (REQ-DSL-003): controller `None`;
    /// mana value 0; power, toughness, loyalty and defense `None`; `Timestamp::new(0)`; zone
    /// position 0; every flag false; keywords, designations and counters empty.
    #[must_use]
    pub fn new(
        id: ObjectId,
        zone: Zone,
        owner: PlayerId,
        characteristics: Characteristics,
    ) -> ObjectView {
        ObjectView {
            id,
            zone,
            owner,
            controller: None,
            characteristics,
            mana_value: 0,
            power: None,
            toughness: None,
            loyalty: None,
            defense: None,
            timestamp: Timestamp::new(0),
            zone_position: 0,
            is_token: false,
            face_down: false,
            tapped: false,
            attacking: false,
            blocking: false,
            entered_this_turn: false,
            was_cast: false,
            keywords: BTreeSet::new(),
            designations: BTreeSet::new(),
            counters: BTreeMap::new(),
            last_attached: None,
        }
    }
}

/// A numeric property of a player read through [`InterpEnv::player_stat`] (REQ-DSL-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerStat {
    /// Life total.
    Life,
    /// Speed.
    Speed,
    /// Number of cards in hand.
    HandSize,
    /// Number of cards in library.
    LibrarySize,
    /// Number of cards in graveyard.
    GraveyardSize,
    /// How often the player cast a leader from the command zone.
    CommandCasts,
    /// Life total as the current turn began.
    LifeAtTurnStart,
    /// Number of counters of that kind on the player.
    Counters(String),
    /// Amount of unspent mana, of one type (by its letter) or of all.
    UnspentMana(Option<String>),
}

/// The game as the interpreter reads it (REQ-DSL-003). The integration unit implements it on
/// the real game state; tests implement it with synthetic fakes. Every method is a pure
/// function of the caller's state.
pub trait InterpEnv {
    /// Whether two players are opponents. Team hosts exclude partners.
    fn opponents(&self, first: PlayerId, second: PlayerId) -> bool {
        first != second
    }
    /// Whether a part of a definition that can't be carried out is reported as
    /// [`ChoiceError::Definition`](crate::choice::ChoiceError::Definition). A live match does so,
    /// because it leaves out the smallest unit that contains the part. Other hosts get a
    /// procedure error with the same text.
    fn reports_definition_errors(&self) -> bool {
        false
    }
    /// Every player, in seat (turn) order.
    fn players(&self) -> Vec<PlayerId>;
    /// The players who left the game, in seat order. Only for questions about past events.
    fn departed_players(&self) -> Vec<PlayerId> {
        Vec::new()
    }
    /// The active player, if any.
    fn active_player(&self) -> Option<PlayerId>;
    /// Who comes first in APNAP order (CR 101.4): the active player or, once that player has
    /// left, the next one in turn order.
    fn first_in_order(&self) -> Option<PlayerId> {
        self.active_player()
    }
    /// Whether the given player is taking this turn, including shared turns.
    fn is_active(&self, id: PlayerId) -> bool {
        self.active_player() == Some(id)
    }
    /// Whether this player declared an attacker during the current turn.
    fn attacked_this_turn(&self, _player: PlayerId) -> bool {
        false
    }
    /// How many spells or abilities this player chose modes for this turn.
    fn dilemmas_this_turn(&self, _player: PlayerId) -> i64 {
        0
    }
    /// Largest number of spells cast by any single player on the preceding turn.
    fn last_turn_max_spells(&self) -> i64 {
        0
    }
    /// Host facts of the named player, for conditions requiring the match
    /// history, variant designations or command metadata.
    fn condition_fact(&self, _player: PlayerId, _key: &str) -> Option<i64> {
        None
    }
    /// CR 400.7d, 601.2a. Actual origin of this spell, or the spell
    /// that became this permanent. A copy that was not cast has none.
    fn spell_origin(&self, _source: ObjectId) -> Option<crate::zones::ZoneId> {
        None
    }
    /// The current game turn number (the history ledger's key).
    fn turn_number(&self) -> u64;
    /// Every object currently in a zone of that kind, all owners, in any order. A phased-out
    /// permanent is treated as though it does not exist (CR 702.26b): it is not listed,
    /// although phasing does not change its zone (CR 702.26d). `lki` is unaffected by phasing.
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId>;
    /// Current, layer-evaluated information about an object; `None` if it is not in a zone now.
    /// A phased-out permanent is treated as though it does not exist (CR 702.26b): `None` for
    /// it, although phasing does not change its zone (CR 702.26d). `lki` is unaffected by
    /// phasing.
    fn object(&self, id: ObjectId) -> Option<ObjectView>;
    /// Last known information about an object, if it was captured (CR 608.2h, CR 113.7a).
    fn lki(&self, id: ObjectId) -> Option<ObjectView>;
    /// An object that this turn's history names, as it last was before it left its zone. Only for
    /// questions about past events (CR 608.2i), so a host without last known information can still
    /// answer.
    fn departed(&self, id: ObjectId) -> Option<ObjectView> {
        self.lki(id)
    }
    /// The records of past events that the log doesn't have, if the host keeps any.
    fn chronicle(&self) -> Option<&super::chronicle::Chronicle> {
        None
    }
    /// Whether the permanent has been under its controller's control since this turn began.
    fn controlled_since_turn_began(&self, _object: ObjectId) -> bool {
        false
    }
    /// Whether the permanent has been under its controller's control since that turn began.
    fn controlled_since_turn(&self, _object: ObjectId, _turn: u64) -> bool {
        false
    }
    /// The player who protects the battle (CR 310.9).
    fn battle_protector(&self, _battle: ObjectId) -> Option<PlayerId> {
        None
    }
    /// The other attacking creatures of the band that `attacker` is in (CR 702.22).
    fn banded_with(&self, _attacker: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
    /// The creature that `creature` is paired with (CR 702.95b).
    fn partner_of(&self, _creature: ObjectId) -> Option<ObjectId> {
        None
    }
    /// The number of the turn in which the permanent entered.
    fn entered_turn(&self, _object: ObjectId) -> Option<u64> {
        None
    }
    /// CR 701.15b. Whether an effect that applies now goads the permanent.
    fn goaded(&self, _object: ObjectId) -> bool {
        false
    }
    /// The announced targets of a spell or ability on the stack.
    fn targets_on_stack(&self, _spell: ObjectId) -> Vec<Referent> {
        Vec::new()
    }
    /// Each attacker and creature that blocked it this turn, as they were then.
    fn block_pairs_this_turn(&self) -> &[(ObjectView, ObjectView)] {
        &[]
    }
    /// How many of these blocks are older than the present combat phase; all of them outside one.
    fn block_pairs_before_combat(&self) -> usize {
        0
    }
    /// A player's numeric property; `None` for an unknown player.
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64>;
    /// A player's devotion to the given colors.
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64;
    /// Whether the player has the maximum speed.
    fn has_max_speed(&self, player: PlayerId) -> bool;
    /// The history ledger.
    fn history(&self) -> &History;
    /// Executed damage is queried by incarnation, even after damage is removed.
    fn event_log(&self) -> Option<&crate::events::EventLog> {
        None
    }
    /// The new objects of the other cards of the melded or merged permanent that became `id`
    /// (CR 731.3a).
    fn cards_moved_with(&self, _id: ObjectId) -> &[ObjectId] {
        &[]
    }
    /// The object or player `object` is attached to, if any (an Aura or similar can be
    /// attached to a player). `ENCHANTED`, `EQUIPPED` and `ATTACHED_TO` all read this.
    fn attached_to(&self, object: ObjectId) -> Option<Referent>;
    /// What an object that has gone was attached to when it left (CR 608.2h), for `ATTR` only.
    /// `None` for an object that is still there. The default knows no such host.
    fn last_attached_to(&self, _object: ObjectId) -> Option<Referent> {
        None
    }
    /// The controller of the ability `_id` on the stack, or of one that left it during the effect
    /// being carried out (CR 113.7a, 608.2h). The default knows no abilities on the stack.
    fn ability_controller(&self, _id: ObjectId) -> Option<PlayerId> {
        None
    }
    /// What was attached to an object that has gone as it left the battlefield (CR 608.2h).
    fn last_attachments(&self, _object: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
    /// The defending player `attacker`'s abilities refer to (CR 508.5): the player `attacker`
    /// is attacking, the controller of the luminary it is attacking, or the protector of
    /// the battle it is attacking; and, if `attacker` is no longer attacking (removed from
    /// combat, CR 506.4), the player it was attacking immediately before it was removed. The
    /// implementation must therefore retain that player when a creature is removed from
    /// combat, until combat ends. `None` only for an object that never attacked this combat
    /// (a modelling choice: the CR does not say; the reference then resolves `Unresolved`).
    /// The interpreter does not check whether the object is currently attacking.
    fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId>;
    /// A current blocking assignment (CR 509.1g).
    fn blocks(&self, _blocker: ObjectId, _attacker: ObjectId) -> bool {
        false
    }
    /// An attacking creature's blocked status (CR 509.1h).
    fn blocked(&self, _attacker: ObjectId) -> bool {
        false
    }
    /// Whether the card of this object has an Adventure (CR 715.2a).
    fn has_adventure(&self, _object: ObjectId) -> bool {
        false
    }
    /// Whether the card or token of this object has a face on each side.
    fn is_double_faced(&self, _object: ObjectId) -> bool {
        false
    }
    /// Whether the land could produce mana of the type with this symbol (CR 106.7).
    fn could_produce(&self, _land: ObjectId, _symbol: &str) -> bool {
        false
    }
    /// Whether the spell or ability `spell` on the stack doesn't target `candidate` and could have
    /// it as the target of each of its slots (CR 707.10e).
    fn could_target(&self, _spell: ObjectId, _candidate: ObjectId) -> bool {
        false
    }
    /// The sources of the abilities on the stack that target `object`.
    fn abilities_targeting(&self, _object: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
    /// The kinds of the counters that `player` has (CR 122.1).
    fn player_counter_kinds(&self, _player: PlayerId) -> Vec<String> {
        Vec::new()
    }
    /// Whether the Aura `aura` could be attached to `candidate` (CR 303.4, 702.5).
    fn could_enchant(&self, _aura: ObjectId, _candidate: Referent) -> bool {
        false
    }
    /// CR 608.2c, 608.2h. How many counters of `_kind` the effect being carried out has put on
    /// `_object`.
    fn counters_put_by_effect(&self, _object: ObjectId, _kind: &str) -> i64 {
        0
    }
    /// How often the ability of `source` with this id has been activated this turn.
    fn activations_this_turn(&self, _source: ObjectId, _ability_id: &str) -> i64 {
        0
    }
    /// Whether a rule makes the permanent or spell `view` a colorless source of damage.
    fn colorless_source(&self, _view: &ObjectView) -> bool {
        false
    }
    /// Whether a rule makes the card `card` count as one named `name` for effects from `source`.
    fn counts_as_named(&self, _source: ObjectId, _card: ObjectId, _name: &str) -> bool {
        false
    }
    /// How often the controller of the ability, or with `host` the controller of the permanent that
    /// `source` is attached to, made the offered payment `name` of `source` this turn.
    fn offers_paid(&self, _ctx: &EvalContext, _name: &str, _host: bool) -> i64 {
        0
    }
    /// True once the attacker becomes unblocked (CR 509.1h).
    fn unblocked(&self, _attacker: ObjectId) -> bool {
        false
    }
    /// Current player or permanent attacked (CR 508.7a). An attacker
    /// removed from combat no longer has a destination (CR 506.4).
    fn attack_target(&self, _attacker: ObjectId) -> Option<Referent> {
        None
    }
    /// Number of creatures currently blocking this object, regardless of
    /// combat damage assignment. Noncombat environments have no blockers.
    fn blocker_count(&self, _attacker: ObjectId) -> i64 {
        0
    }
    /// CR 702.22c. Whether two different attacking creatures are in the same band.
    fn banded_together(&self, _one: ObjectId, _other: ObjectId) -> bool {
        false
    }
    /// CR 613.4b. The base power and toughness of an object, or of one that has gone as it last
    /// existed, if they can differ from its power and toughness.
    fn base_size(&self, _object: ObjectId) -> Option<(Option<i64>, Option<i64>)> {
        None
    }
    /// The Memory record of an object, if any.
    fn memory(&self, object: ObjectId) -> Option<&Memory>;
    /// Spells cast this turn: the caster and the spell as it was cast.
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)>;
    /// Last-known-information views of the creatures that died this turn.
    fn creatures_died_this_turn(&self) -> Vec<ObjectView>;
    /// Evaluated views immediately after each battlefield entry this turn.
    /// Environments with no entry ledger expose an empty history.
    fn permanents_entered_this_turn(&self) -> &[ObjectView] {
        &[]
    }
    /// The same for the turn before this one.
    fn permanents_entered_last_turn(&self) -> &[ObjectView] {
        &[]
    }
    /// Snapshots of actual sacrifices, in event order for this turn.
    fn permanents_sacrificed_this_turn(&self) -> &[ObjectView] {
        &[]
    }
    /// Mana spent to cast `spell`, only of that color when `color` is given. `spell` may be the
    /// id of a permanent that the spell became; the result is then the payment carried in that
    /// permanent's spell history (CR 400.7d).
    fn mana_spent_to_cast(&self, spell: ObjectId, color: Option<&str>) -> i64;
    /// Mana from sources of one quality (`fineprint_dsl::expr::MANA_SOURCES`) spent to cast
    /// `spell`, in the same way (CR 106.3, 400.7d). Hosts that don't track it say 0.
    fn mana_spent_from(&self, spell: ObjectId, source: &str) -> i64 {
        let _ = (spell, source);
        0
    }
    /// The total life lost to the latest LOSE_LIFE instruction of the current resolution, after
    /// replacements ("life lost this way", CR 702.101a). Hosts that don't track it say 0.
    fn life_lost_this_way(&self) -> i64 {
        0
    }
    /// The excess damage dealt since the effect being carried out began, to creatures only or to
    /// any permanent. Hosts that don't track it say 0.
    fn excess_damage_this_way(&self, _creatures: bool) -> i64 {
        0
    }
    /// What a number that can't be determined is: an X without a value, or the result of a
    /// division by zero. `None` makes it an error. A host on the real game state uses 0
    /// (CR 107.2), so that no definition can stop a match.
    fn undetermined(&self) -> Option<i64> {
        None
    }
    /// Whether `object` has left its zone since the effect being carried out began (CR 608.2h),
    /// for `ATTR` only. The default knows no such effect.
    fn left_during_effect(&self, _object: ObjectId) -> bool {
        false
    }
    /// The permanent that `object` became, if the effect being carried out put it onto the
    /// battlefield (CR 400.7j), for `ATTR` only. The default knows no such effect.
    fn put_onto_battlefield(&self, _object: ObjectId) -> Option<ObjectId> {
        None
    }
    /// The current value of a rewritable word token of `source` (SRS §14.5).
    fn text_token_value(&self, source: ObjectId, token_id: &str) -> Option<String>;
}

/// The context an expression is evaluated in (REQ-DSL-003): the ability's source and
/// controller, X, "that player", the chosen targets, chosen values, bound variables and linked
/// objects. Last known information is read through [`InterpEnv::lki`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvalContext {
    /// The object the ability belongs to.
    pub source: Option<ObjectId>,
    /// The ability's controller.
    pub controller: PlayerId,
    /// The value of X, if any.
    pub x: Option<i64>,
    /// The player `THAT_PLAYER` names, if any.
    pub that_player: Option<PlayerId>,
    /// Targets by slot; `None` = no target chosen in that slot.
    pub targets: Vec<Option<Referent>>,
    /// Values chosen earlier, by key.
    pub chosen: BTreeMap<String, ChosenValue>,
    /// Bound variables; the key includes the `$` (e.g. `"$it"`).
    pub bindings: BTreeMap<String, Vec<Referent>>,
    /// Linked objects by link id.
    pub linked: BTreeMap<String, Vec<Referent>>,
}

crate::rename::rename_ids!(EvalContext { source, targets, chosen, bindings, linked } keep { controller, x, that_player });

fineprint_base::impl_canonical_struct!(EvalContext {
    source,
    controller,
    x,
    that_player,
    targets,
    chosen,
    bindings,
    linked
});

impl EvalContext {
    /// The kind of counter that `kind` names: itself, or the kind bound to its `$` variable.
    pub(crate) fn counter_kind<'a>(&'a self, kind: &'a str) -> Option<&'a str> {
        if !kind.starts_with('$') {
            return Some(kind);
        }
        match self.chosen.get(kind)? {
            ChosenValue::Word(word) => Some(word),
            _ => None,
        }
    }

    // CR 115.3. Multiple picks for one instance of "target" share a
    // slot. Keep the first in the public scalar view and the rest in a
    // private list. A DSL variable cannot contain a period.
    pub(crate) fn add_target(&mut self, slot: usize, target: Referent) {
        if self.targets.len() <= slot {
            self.targets.resize(slot + 1, None);
        }
        if self.targets[slot].is_none() {
            self.targets[slot] = Some(target);
        } else {
            self.bindings
                .entry(format!("$target.rest.{slot}"))
                .or_default()
                .push(target);
        }
    }

    pub(crate) fn slot_targets(&self, slot: usize) -> impl Iterator<Item = Referent> + '_ {
        self.targets
            .get(slot)
            .copied()
            .flatten()
            .into_iter()
            .flat_map(move |first| {
                std::iter::once(first).chain(
                    self.bindings
                        .get(&format!("$target.rest.{slot}"))
                        .into_iter()
                        .flatten()
                        .copied(),
                )
            })
    }

    /// A context for an ability controlled by `controller` (REQ-DSL-003): source, X and
    /// "that player" `None`; targets, chosen values, bindings and links empty.
    #[must_use]
    pub fn new(controller: PlayerId) -> EvalContext {
        EvalContext {
            source: None,
            controller,
            x: None,
            that_player: None,
            targets: Vec::new(),
            chosen: BTreeMap::new(),
            bindings: BTreeMap::new(),
            linked: BTreeMap::new(),
        }
    }
}

/// A part of an instruction that could not be performed and is ignored (REQ-ARCH-002,
/// CR 101.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ignored {
    /// The reference named nothing (or nothing of the kind required).
    Unresolved(ReferenceAST),
    /// The reference named something that is no longer there.
    Gone(Referent),
}

/// What a reference or selector resolved to, plus the parts ignored (REQ-ARCH-002,
/// CR 101.3): the rest of the instruction is still carried out with `items`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution<T> {
    /// What was resolved, in order.
    pub items: Vec<T>,
    /// The impossible parts, in order.
    pub ignored: Vec<Ignored>,
}

impl<T> Default for Resolution<T> {
    fn default() -> Self {
        Resolution {
            items: Vec::new(),
            ignored: Vec::new(),
        }
    }
}

/// A list of parts split into the ones performed and the ones ignored, each in input order
/// (REQ-ARCH-002, CR 101.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partition<T> {
    /// The parts that are possible, in input order.
    pub performed: Vec<T>,
    /// The parts that are impossible, in input order.
    pub ignored: Vec<T>,
}

/// A malformed expression (REQ-DSL-003). An impossible game instruction is never an error: it
/// is an [`Ignored`] part (REQ-ARCH-002).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterpError {
    /// `BOUND($var)` with no binding of that variable.
    UnboundVariable(String),
    /// `X` with no value of X in the context.
    MissingX,
    /// `DIV_FLOOR` or `DIV_CEIL` by zero.
    DivisionByZero,
    /// A text token the source does not have (or no source to read it from).
    UnknownTextToken(String),
}

impl std::fmt::Display for InterpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InterpError::UnboundVariable(v) => write!(f, "unbound variable {v}"),
            InterpError::MissingX => write!(f, "X has no value"),
            InterpError::DivisionByZero => write!(f, "division by zero"),
            InterpError::UnknownTextToken(t) => write!(f, "unknown text token {t}"),
        }
    }
}

impl std::error::Error for InterpError {}
