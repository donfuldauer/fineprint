// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Events and triggers (REQ-DSL-006, SRS §14.4.1): the closed [`EventKind`] set, the
//! [`EventMatcher`] (which has no look-back member: the engine derives the flag, 603.10a–g), the
//! [`Trigger`] modes and [`StepId`].

use std::collections::BTreeMap;

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use super::common::{check_no_lookback, object_of, put_opt};
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, array_of, check_bound_var, check_free_str, check_int,
    deserialize_via_from_json, int_of, ser_check, str_of, tagged, wire_enum,
};
use crate::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ValueExpressionAST, Zone,
};

wire_enum! {
    /// The closed set of game events a trigger or replacement can match (REQ-DSL-006,
    /// SRS §14.4.1). It grows only by a DSL minor version.
    EventKind {
        /// `ZONE_CHANGE` (filters `from`, `to`).
        ZoneChange => "ZONE_CHANGE",
        /// `ENTERS`.
        Enters => "ENTERS",
        /// `DIES`.
        Dies => "DIES",
        /// `LEAVES_BATTLEFIELD`.
        LeavesBattlefield => "LEAVES_BATTLEFIELD",
        /// `PUT_INTO_GRAVEYARD`.
        PutIntoGraveyard => "PUT_INTO_GRAVEYARD",
        /// `LEAVES_GRAVEYARD`.
        LeavesGraveyard => "LEAVES_GRAVEYARD",
        /// `EXILED`.
        Exiled => "EXILED",
        /// `RETURNED_TO_HAND`.
        ReturnedToHand => "RETURNED_TO_HAND",
        /// `DRAWN`.
        Drawn => "DRAWN",
        /// `DISCARDED`.
        Discarded => "DISCARDED",
        /// `MILLED`.
        Milled => "MILLED",
        /// `CYCLED`.
        Cycled => "CYCLED",
        /// `SACRIFICED`.
        Sacrificed => "SACRIFICED",
        /// `DESTROYED`.
        Destroyed => "DESTROYED",
        /// `CAST`.
        Cast => "CAST",
        /// `COPIED`.
        Copied => "COPIED",
        /// `ACTIVATED`.
        Activated => "ACTIVATED",
        /// `TRIGGERED`.
        Triggered => "TRIGGERED",
        /// `RESOLVED`.
        Resolved => "RESOLVED",
        /// `COUNTERED`.
        Countered => "COUNTERED",
        /// `BECAME_TARGET`.
        BecameTarget => "BECAME_TARGET",
        /// `ATTACKS`.
        Attacks => "ATTACKS",
        /// `ATTACKS_ALONE`.
        AttacksAlone => "ATTACKS_ALONE",
        /// `BLOCKS`.
        Blocks => "BLOCKS",
        /// `BECOMES_BLOCKED`.
        BecomesBlocked => "BECOMES_BLOCKED",
        /// `ATTACKER_UNBLOCKED`.
        AttackerUnblocked => "ATTACKER_UNBLOCKED",
        /// `DAMAGE_DEALT` (filter `combat`).
        DamageDealt => "DAMAGE_DEALT",
        /// `DAMAGE_DEALT_BATCH`.
        DamageDealtBatch => "DAMAGE_DEALT_BATCH",
        /// `LIFE_GAINED`.
        LifeGained => "LIFE_GAINED",
        /// `LIFE_LOST`.
        LifeLost => "LIFE_LOST",
        /// `COUNTERS_PUT` (filter `kind`).
        CountersPut => "COUNTERS_PUT",
        /// `COUNTERS_REMOVED` (filter `kind`).
        CountersRemoved => "COUNTERS_REMOVED",
        /// `TAPPED`.
        Tapped => "TAPPED",
        /// `UNTAPPED`.
        Untapped => "UNTAPPED",
        /// `TRANSFORMED`.
        Transformed => "TRANSFORMED",
        /// `CONVERTED`.
        Converted => "CONVERTED",
        /// `TURNED_FACE_UP`.
        TurnedFaceUp => "TURNED_FACE_UP",
        /// `PHASED_OUT`.
        PhasedOut => "PHASED_OUT",
        /// `PHASED_IN`.
        PhasedIn => "PHASED_IN",
        /// `ATTACHED`.
        Attached => "ATTACHED",
        /// `UNATTACHED`.
        Unattached => "UNATTACHED",
        /// `CONTROL_CHANGED`.
        ControlChanged => "CONTROL_CHANGED",
        /// `TOKEN_CREATED`.
        TokenCreated => "TOKEN_CREATED",
        /// `SEARCHED_LIBRARY`.
        SearchedLibrary => "SEARCHED_LIBRARY",
        /// `SHUFFLED`.
        Shuffled => "SHUFFLED",
        /// `SCRY`.
        Scry => "SCRY",
        /// `SURVEIL`.
        Surveil => "SURVEIL",
        /// `EXPLORE`.
        Explore => "EXPLORE",
        /// `VENTURE`.
        Venture => "VENTURE",
        /// `BLIGHT`.
        Blight => "BLIGHT",
        /// `WATERBEND`.
        Waterbend => "WATERBEND",
        /// `DESIGNATION_GAINED` (filter `kind`).
        DesignationGained => "DESIGNATION_GAINED",
        /// A chaos symbol was rolled or an effect explicitly caused chaos (CR 311.7).
        ChaosEnsues => "CHAOS_ENSUES",
        /// `ROLLED_DIE`.
        RolledDie => "ROLLED_DIE",
        /// `FLIPPED_COIN`.
        FlippedCoin => "FLIPPED_COIN",
        /// `PLAYER_LOST`.
        PlayerLost => "PLAYER_LOST",
        /// `TRAVELED`.
        Traveled => "TRAVELED",
        /// `SPECIAL_ACTION_TAKEN` (filter `kind`).
        SpecialActionTaken => "SPECIAL_ACTION_TAKEN",
        /// A mutating creature spell merged into the subject permanent.
        Mutated => "MUTATED",
        /// One announcement targeting an opponent or their qualifying objects.
        CrimeCommitted => "CRIME_COMMITTED",
        /// One modal announcement, regardless of how many modes were chosen (CR 700.17).
        FacedDilemma => "FACED_DILEMMA",
        /// Mana spent casting spells this turn (filter `threshold`).
        ManaExpended => "MANA_EXPENDED",
        /// A player exerted a permanent, optionally as a linked attack cost.
        Exerted => "EXERTED",
        /// A successful seek into a hand in a digital game.
        Sought => "SOUGHT",
        /// Creation of a real card by a digital conjure action.
        Conjured => "CONJURED",
        /// EXT-DIGITAL. A physical card took on its specialized definition.
        Specialized => "SPECIALIZED",
        /// CR 601.2i, 305.2. A spell was cast as a card or a land card played.
        CardPlayed => "CARD_PLAYED",
        /// CR 309. A player completed a dungeon.
        DungeonCompleted => "DUNGEON_COMPLETED",
        /// CR 701.34. One proliferation, including one with no recipients.
        Proliferated => "PROLIFERATED",
        /// CR 123.3. A player puts a sticker on an owned object.
        StickerPlaced => "STICKER_PLACED",
        /// CR 702.170. A card in exile became plotted, by the special action or by an effect.
        Plotted => "PLOTTED",
        /// CR 701.50f. The subject connived.
        Connived => "CONNIVED",
        /// CR 701.38. The players finished one vote (binds `sameVote` and `otherVote`).
        Voted => "VOTED",
        /// CR 701.30. A player clashed: one occurrence for each of the two (filter `won`).
        Clashed => "CLASHED",
        /// CR 701.59. A player collected evidence, as a cost or by an instruction.
        EvidenceCollected => "EVIDENCE_COLLECTED",
        /// CR 701.61. A player foraged, as a cost or by an instruction.
        Foraged => "FORAGED",
        /// CR 702.149. A training ability resolved and put a counter on the subject.
        Trained => "TRAINED",
        /// CR 701.14a. The subject fought: one occurrence for each fighter.
        Fought => "FOUGHT",
        /// The subject won a fight (CR 701.14a): it is still on the battlefield once the
        /// state-based actions after the fight have been performed, and the other creature died.
        WonFight => "WON_FIGHT",
        /// CR 702.100b. An evolve ability resolved and put a counter on the subject.
        Evolved => "EVOLVED",
        /// CR 701.57b. A player discovered (field `amount`: the number discovered for).
        Discovered => "DISCOVERED",
        /// CR 701.62. A player manifested dread (field `cards`: those put into the graveyard).
        ManifestedDread => "MANIFESTED_DREAD",
        /// CR 702.30a. A player paid the echo cost of the subject.
        EchoPaid => "ECHO_PAID",
        /// CR 702.174. A player gave the promised gift: the instruction to give it was carried out.
        GiftGiven => "GIFT_GIVEN",
        /// CR 702.24a. The cumulative upkeep of the subject was paid by the player.
        CumulativeUpkeepPaid => "CUMULATIVE_UPKEEP_PAID",
        /// CR 615.6. Damage to the subject was prevented (field `amount`).
        DamagePrevented => "DAMAGE_PREVENTED",
        /// A player earthbent.
        Earthbend => "EARTHBEND",
        /// A player firebent: a firebending ability resolved.
        Firebend => "FIREBEND",
        /// A player airbent.
        Airbend => "AIRBEND",
        /// CR 508.4. The subject was put onto the battlefield attacking, by no declaration.
        EnteredAttacking => "ENTERED_ATTACKING",
        /// CR 701.16a. The subject investigated.
        Investigated => "INVESTIGATED",
        /// CR 115.1, 115.7a. A player chose one or more targets for a spell or ability, as it was put
        /// onto the stack or later. Once for each such choice, however many targets.
        TargetsChosen => "TARGETS_CHOSEN",
        /// CR 701.71a. A player empowered their ally.
        EmpoweredAlly => "EMPOWERED_ALLY",
        /// CR 701.48a. A player learned.
        Learned => "LEARNED",
        /// A player had chance decide: discarded at random, chose targets or modes at random, or
        /// flipped coins or rolled dice. Once for each such action, however many cards, targets,
        /// modes, coins or dice (CR 603.2c).
        ChanceDecided => "CHANCE_DECIDED",
    }
}

wire_enum! {
    /// How simultaneous events are grouped (REQ-DSL-006): "Whenever a creature …" (`EACH`) vs
    /// "Whenever one or more creatures …" (`ONE_OR_MORE`).
    EventBatch {
        /// `EACH`: one trigger per event.
        Each => "EACH",
        /// `ONE_OR_MORE`: one trigger per batch, or per group of [`EventMatcher::batch_by`].
        OneOrMore => "ONE_OR_MORE",
    }
}

wire_enum! {
    /// How a `ONE_OR_MORE` matcher splits a batch into groups that each trigger once
    /// (REQ-DSL-006, CR 603.2c, CR 700.1): "Whenever a player discards one or more cards".
    BatchBy {
        /// `PLAYER`: one trigger per affected player: the player whose card was milled or
        /// discarded, who sacrificed, or who was dealt the damage. An event that affects no
        /// player does not trigger the ability.
        Player => "PLAYER",
        /// One trigger per declaring player in a shared ATTACKS batch.
        AttackingPlayer => "ATTACKING_PLAYER",
        /// One trigger per player whom creatures of an ATTACKS batch attack, directly or through a
        /// luminary (CR 508.5). An attacked battle counts for its protector.
        DefendingPlayer => "DEFENDING_PLAYER",
        /// One trigger per source of the damage of a DAMAGE_DEALT batch.
        Source => "SOURCE",
    }
}

wire_enum! {
    /// A step or main phase named by a `PHASE_STEP` trigger (REQ-DSL-006): "At the beginning
    /// of …".
    StepId {
        /// `UNTAP`.
        Untap => "UNTAP",
        /// `UPKEEP`.
        Upkeep => "UPKEEP",
        /// `DRAW`.
        Draw => "DRAW",
        /// `PRECOMBAT_MAIN`.
        PrecombatMain => "PRECOMBAT_MAIN",
        /// `BEGINNING_OF_COMBAT`.
        BeginningOfCombat => "BEGINNING_OF_COMBAT",
        /// `DECLARE_ATTACKERS`.
        DeclareAttackers => "DECLARE_ATTACKERS",
        /// `DECLARE_BLOCKERS`.
        DeclareBlockers => "DECLARE_BLOCKERS",
        /// `FIRST_STRIKE_DAMAGE`.
        FirstStrikeDamage => "FIRST_STRIKE_DAMAGE",
        /// `COMBAT_DAMAGE`.
        CombatDamage => "COMBAT_DAMAGE",
        /// `END_OF_COMBAT`.
        EndOfCombat => "END_OF_COMBAT",
        /// `POSTCOMBAT_MAIN`.
        PostcombatMain => "POSTCOMBAT_MAIN",
        /// `END`.
        End => "END",
        /// `CLEANUP`.
        Cleanup => "CLEANUP",
        /// `MAIN`: any main phase ("your next main phase").
        Main => "MAIN",
    }
}

/// Whose event an [`EventMatcher`] or replacement looks at (REQ-DSL-006): any object selector
/// (references included, so `{"ref":"CONTROLLER"}` is `Object`), or a player group
/// (`{"players":"ALL_PLAYERS"}`). Each value has exactly one spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventSubject {
    /// An object selector or a reference.
    Object(ObjectSelectorAST),
    /// `{"players": PlayerGroup}`.
    Players(PlayerGroup),
}

impl FromJson for EventSubject {
    fn from_json(v: &Value) -> JResult<Self> {
        if object_of(v, "event subject")?.contains_key("players") {
            let mut o = Obj::new(v, "event subject")?;
            let g = PlayerGroup::from_json(o.req("players")?)?;
            o.finish()?;
            Ok(EventSubject::Players(g))
        } else {
            Ok(EventSubject::Object(ObjectSelectorAST::from_json(v)?))
        }
    }
}

impl Serialize for EventSubject {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            EventSubject::Object(sel) => sel.serialize(s),
            EventSubject::Players(g) => tagged(s, "players", g),
        }
    }
}

impl From<PlayerGroup> for EventSubject {
    fn from(g: PlayerGroup) -> Self {
        EventSubject::Players(g)
    }
}

/// The value of one event filter or `MODIFY_EVENT` field (REQ-DSL-006, REQ-DSL-009). The JSON
/// type decides the variant: `true`/`false` → [`FilterValue::Bool`]; an integer →
/// [`FilterValue::Int`]; `"ANY"` → [`FilterValue::Any`]; a zone name → [`FilterValue::Zone`];
/// any other non-empty string → [`FilterValue::Name`]; an object → [`FilterValue::Predicate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterValue {
    /// A boolean, e.g. `"combat": true`.
    Bool(bool),
    /// A safe integer.
    Int(i64),
    /// The string `"ANY"`.
    Any,
    /// A zone name, e.g. `"to": "GRAVEYARD"`.
    Zone(Zone),
    /// Any other non-empty string (never `"ANY"` nor a zone name: see [`FilterValue::name`]).
    Name(String),
    /// A predicate, e.g. `"recipient": {"pred":"IS_PLAYER"}`.
    Predicate(PredicateAST),
    /// A value expression. Only the member `counterValue` of `MODIFY_EVENT` has one.
    Value(Box<ValueExpressionAST>),
}

impl FilterValue {
    /// A `Name` value (REQ-DSL-006). `"ANY"` and zone names have their own variants and an empty
    /// string or one with a noncharacter is not a name, so those are refused.
    ///
    /// # Errors
    /// A message naming the broken rule.
    pub fn name(text: impl Into<String>) -> Result<FilterValue, String> {
        let text = text.into();
        check_name(&text)?;
        Ok(FilterValue::Name(text))
    }
}

/// Validity of a `Name` filter value.
fn check_name(s: &str) -> JResult<()> {
    check_free_str(s, "filter name")?;
    if s == "ANY" || Zone::from_wire(s).is_some() {
        return Err(format!(
            "filter name {s:?} is spelled as {} instead",
            if s == "ANY" { "Any" } else { "Zone" }
        ));
    }
    Ok(())
}

impl FromJson for FilterValue {
    fn from_json(v: &Value) -> JResult<Self> {
        match v {
            Value::Bool(b) => Ok(FilterValue::Bool(*b)),
            Value::Number(_) => Ok(FilterValue::Int(int_of(v, "filter value")?)),
            Value::String(s) if s == "ANY" => Ok(FilterValue::Any),
            Value::String(s) => match Zone::from_wire(s) {
                Some(z) => Ok(FilterValue::Zone(z)),
                None => FilterValue::name(s.as_str()),
            },
            Value::Object(_) => Ok(FilterValue::Predicate(PredicateAST::from_json(v)?)),
            Value::Null | Value::Array(_) => Err(
                "a filter value must be a boolean, integer, string or predicate object".to_owned(),
            ),
        }
    }
}

impl Serialize for FilterValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            FilterValue::Bool(b) => s.serialize_bool(*b),
            FilterValue::Int(i) => {
                ser_check(check_int(*i, "filter value"))?;
                s.serialize_i64(*i)
            }
            FilterValue::Any => s.serialize_str("ANY"),
            FilterValue::Zone(z) => z.serialize(s),
            FilterValue::Name(n) => {
                ser_check(check_name(n))?;
                s.serialize_str(n)
            }
            FilterValue::Predicate(p) => p.serialize(s),
            FilterValue::Value(v) => v.serialize(s),
        }
    }
}

/// Validity of a `filters` key: non-empty and not a look-back name (E5).
fn check_filter_key(k: &str, what: &str) -> JResult<()> {
    check_free_str(k, what)?;
    check_no_lookback(k, what)
}

/// The `MODIFY_EVENT` member that holds a value expression.
const COUNTER_VALUE: &str = "counterValue";

/// Decodes a `filters` (or `set`) object; `lookback` applies rule E5 to its keys.
pub(crate) fn filters_from(
    v: &Value,
    what: &str,
    lookback: bool,
) -> JResult<BTreeMap<String, FilterValue>> {
    let map = object_of(v, what)?;
    let mut out = BTreeMap::new();
    for (k, item) in map {
        if lookback {
            check_filter_key(k, what)?;
        } else {
            check_free_str(k, what)?;
        }
        let value = if !lookback && k == COUNTER_VALUE {
            FilterValue::Value(Box::new(ValueExpressionAST::from_json(item)?))
        } else {
            FilterValue::from_json(item)?
        };
        out.insert(k.clone(), value);
    }
    Ok(out)
}

/// Validity of a decoded or hand-built filter map (keys only; values check themselves).
pub(crate) fn check_filters(
    filters: &BTreeMap<String, FilterValue>,
    what: &str,
    lookback: bool,
) -> JResult<()> {
    filters.iter().try_for_each(|(k, v)| {
        if matches!(v, FilterValue::Value(_)) != (!lookback && k == COUNTER_VALUE) {
            return Err(format!("{what} {k:?}: wrong kind of value"));
        }
        if lookback {
            check_filter_key(k, what)
        } else {
            check_free_str(k, what)
        }
    })
}

/// Validity of a `bind` map: keys as `filters` keys (E5), values valid `BOUND` variables.
fn check_bind(bind: &BTreeMap<String, String>) -> JResult<()> {
    bind.iter().try_for_each(|(k, var)| {
        check_filter_key(k, "bind")?;
        check_bound_var(var)
    })
}

/// What a trigger listens for (REQ-DSL-006, SRS §14.4.1). There is deliberately no look-back
/// member: the engine derives the flag from `kind` and `filters` (603.10a–g), and rule E5
/// refuses any `filters` or `bind` key that would spell one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventMatcher {
    /// The event.
    pub kind: EventKind,
    /// Other kinds that trigger it as well (JSON `orKinds`): not empty and without repeats, one
    /// ability for "whenever you gain or lose life". They all have the same kind of subject.
    pub or_kinds: Option<Vec<EventKind>>,
    /// Whose event it is.
    pub subject: Option<EventSubject>,
    /// Field tests, by event field name (may be empty when present).
    pub filters: Option<BTreeMap<String, FilterValue>>,
    /// Event fields captured into `$vars` for the effect (may be empty when present).
    /// With ONE_OR_MORE, batchCount captures the number of matched events in this group.
    pub bind: Option<BTreeMap<String, String>>,
    /// Per-event or per-batch triggering.
    pub batch: Option<EventBatch>,
    /// How a batch is split into groups that each trigger once (JSON `batchBy`); valid only
    /// with `batch` [`EventBatch::OneOrMore`]. Absent: one trigger for the whole batch.
    pub batch_by: Option<BatchBy>,
}

impl EventMatcher {
    /// A matcher with only `kind` (REQ-DSL-006); every optional member absent.
    #[must_use]
    pub fn new(kind: EventKind) -> EventMatcher {
        EventMatcher {
            kind,
            or_kinds: None,
            subject: None,
            filters: None,
            bind: None,
            batch: None,
            batch_by: None,
        }
    }

    /// Whether an event of `kinds` is one that this matcher listens for.
    #[must_use]
    pub fn listens_for(&self, kinds: &[EventKind]) -> bool {
        kinds.contains(&self.kind)
            || self
                .or_kinds
                .as_ref()
                .is_some_and(|others| others.iter().any(|k| kinds.contains(k)))
    }

    /// Checks E5, the `bind` variable shape and that `batchBy` has a `ONE_OR_MORE` batch.
    fn check(&self) -> JResult<()> {
        if let Some(f) = &self.filters {
            check_filters(f, "filters", true)?;
            // CR 701.44a. What kind of card the exploring permanent's controller revealed.
            if self.kind == EventKind::Explore
                && let Some(card) = f.get("card")
                && !matches!(card, FilterValue::Name(n) if n == "LAND" || n == "NONLAND")
            {
                return Err("`card` of EXPLORE is LAND or NONLAND".to_owned());
            }
        }
        if let Some(b) = &self.bind {
            check_bind(b)?;
        }
        if let Some(others) = &self.or_kinds {
            use EventKind as K;
            // Events of a player, with nothing but the player and an amount to tell.
            const GROUPS: [&[EventKind]; 5] = [
                &[K::Attacks, K::EnteredAttacking],
                &[K::LifeGained, K::LifeLost],
                &[K::Scry, K::Surveil],
                &[
                    K::Discovered,
                    K::Investigated,
                    K::Scry,
                    K::Surveil,
                    K::Sought,
                ],
                &[K::Waterbend, K::Earthbend, K::Firebend, K::Airbend],
            ];
            let sound = !others.is_empty()
                && others
                    .iter()
                    .enumerate()
                    .all(|(i, k)| *k != self.kind && !others[..i].contains(k))
                && GROUPS
                    .iter()
                    .any(|g| g.contains(&self.kind) && others.iter().all(|k| g.contains(k)))
                // CR 603.10a. Leaving comes first: both are seen on the battlefield before the event.
                || self.kind == K::LeavesBattlefield && others.as_slice() == [K::Untapped];
            if !sound {
                return Err(format!("{:?} can't be joined with {others:?}", self.kind));
            }
            if self.filters.is_some() {
                return Err("`orKinds` has no `filters`".to_owned());
            }
        }
        if matches!(
            self.batch_by,
            Some(BatchBy::AttackingPlayer | BatchBy::DefendingPlayer)
        ) && self.kind != EventKind::Attacks
        {
            return Err("ATTACKING_PLAYER and DEFENDING_PLAYER require ATTACKS".to_owned());
        }
        if self.batch_by == Some(BatchBy::Source) && self.kind != EventKind::DamageDealt {
            return Err("batchBy SOURCE requires DAMAGE_DEALT".to_owned());
        }
        if self.batch_by.is_some() && self.batch != Some(EventBatch::OneOrMore) {
            return Err("batchBy needs \"batch\": \"ONE_OR_MORE\"".to_owned());
        }
        Ok(())
    }
}

impl FromJson for EventMatcher {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "event matcher")?;
        let kind = EventKind::from_json(o.req("kind")?)?;
        let or_kinds = o
            .opt("orKinds")?
            .map(|v| {
                array_of(v, "orKinds")?
                    .iter()
                    .map(EventKind::from_json)
                    .collect::<JResult<Vec<_>>>()
            })
            .transpose()?;
        let subject = o.opt("subject")?.map(EventSubject::from_json).transpose()?;
        let filters = o
            .opt("filters")?
            .map(|f| filters_from(f, "filters", true))
            .transpose()?;
        let bind = o
            .opt("bind")?
            .map(|b| {
                object_of(b, "bind")?
                    .iter()
                    .map(|(k, var)| Ok((k.clone(), str_of(var, "bind variable")?.to_owned())))
                    .collect::<JResult<BTreeMap<_, _>>>()
            })
            .transpose()?;
        let batch = o.opt("batch")?.map(EventBatch::from_json).transpose()?;
        let batch_by = o.opt("batchBy")?.map(BatchBy::from_json).transpose()?;
        o.finish()?;
        let out = EventMatcher {
            kind,
            or_kinds,
            subject,
            filters,
            bind,
            batch,
            batch_by,
        };
        out.check()?;
        Ok(out)
    }
}

impl Members for EventMatcher {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("kind", &self.kind)?;
        put_opt(m, "orKinds", self.or_kinds.as_ref())?;
        put_opt(m, "subject", self.subject.as_ref())?;
        put_opt(m, "filters", self.filters.as_ref())?;
        put_opt(m, "bind", self.bind.as_ref())?;
        put_opt(m, "batch", self.batch.as_ref())?;
        put_opt(m, "batchBy", self.batch_by.as_ref())
    }
}

impl Serialize for EventMatcher {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// When a triggered ability triggers (REQ-DSL-006, SRS §14.4.1): `{"mode":"EVENT","event"}`,
/// `{"mode":"PHASE_STEP","step","whose"}` or `{"mode":"STATE","state"}` (CR 603.8 state
/// trigger), or `{"mode":"STATE","each","bind"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// "When/Whenever …".
    Event(EventMatcher),
    /// "At the beginning of …".
    PhaseStep {
        /// The step or main phase.
        step: StepId,
        /// Whose step.
        whose: PlayerSelectorAST,
    },
    /// A state trigger (CR 603.8).
    State(PredicateAST),
    /// A state trigger about each object by itself (CR 603.8): "Whenever a creature has four or
    /// more counters on it".
    StateEach {
        /// The objects that are in the state (JSON `each`).
        each: ObjectSelectorAST,
        /// The variable that the ability knows the object by.
        bind: String,
    },
}

impl FromJson for Trigger {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "trigger")?;
        let out = match str_of(o.req("mode")?, "trigger mode")? {
            "EVENT" => Trigger::Event(EventMatcher::from_json(o.req("event")?)?),
            "PHASE_STEP" => Trigger::PhaseStep {
                step: StepId::from_json(o.req("step")?)?,
                whose: PlayerSelectorAST::from_json(o.req("whose")?)?,
            },
            "STATE" => match o.opt("each")? {
                None => Trigger::State(PredicateAST::from_json(o.req("state")?)?),
                Some(each) => {
                    let bind = str_of(o.req("bind")?, "bind variable")?.to_owned();
                    check_bind(&BTreeMap::from([("object".to_owned(), bind.clone())]))?;
                    let each = ObjectSelectorAST::from_json(each)?;
                    if !matches!(&each, ObjectSelectorAST::Filter(f)
                        if f.count.is_none() && f.ordering.is_none() && f.predicate.is_some())
                    {
                        return Err("`each` of a STATE trigger is a plain filter".to_owned());
                    }
                    Trigger::StateEach { each, bind }
                }
            },
            other => return Err(format!("unknown trigger mode {other:?}")),
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for Trigger {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            Trigger::Event(e) => {
                m.serialize_entry("mode", "EVENT")?;
                m.serialize_entry("event", e)
            }
            Trigger::PhaseStep { step, whose } => {
                m.serialize_entry("mode", "PHASE_STEP")?;
                m.serialize_entry("step", step)?;
                m.serialize_entry("whose", whose)
            }
            Trigger::State(p) => {
                m.serialize_entry("mode", "STATE")?;
                m.serialize_entry("state", p)
            }
            Trigger::StateEach { each, bind } => {
                m.serialize_entry("mode", "STATE")?;
                m.serialize_entry("each", each)?;
                m.serialize_entry("bind", bind)
            }
        }
    }
}

impl Serialize for Trigger {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(EventSubject, FilterValue, EventMatcher, Trigger);
