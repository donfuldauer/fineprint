// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Matching event-triggered abilities against one batch of events (REQ-EVENT-002, CR 603.2,
//! CR 603.10, CR 603.4), with per-ability trigger limits kept in Memory. A `ONE_OR_MORE`
//! matcher triggers once per batch, or once per affected player with `batchBy: "PLAYER"`
//! (CR 603.2c, CR 700.1).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_dsl::ability::{
    ActivationLimit, BatchBy, EventBatch as DslEventBatch, EventKind, EventMatcher, EventSubject,
    FilterValue, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerGroup, PredicateAST, ReferenceAST};

use super::event::{EventField, PlayerSubject, TriggerEvent, subject_shape};
use super::lookback::{LookBackKind, StateView, look_back_kind};
use crate::events::DamageTarget;
use crate::memory::{ChoiceValue, Memory, MemoryTable};

/// The reserved binding with the affected player of a `batchBy: "PLAYER"` triggering, which
/// `THAT_PLAYER` names in the condition, targets and effect of the ability (REQ-EVENT-002). The
/// `.` can't occur in a DSL variable, so neither `bind` nor a delayed trigger's captured
/// bindings can set or replace it.
pub const BATCH_PLAYER: &str = "$batch.player";

/// Numeric amount of an event, independent of the source's X.
pub(crate) const EVENT_AMOUNT: &str = "$eventAmount";
/// The start of the fields with the mana of one type that was spent.
pub(crate) const SPENT_MANA: &str = "mana.";
/// The start of the names of the numbers that a resolution notes for its own instructions.
pub(crate) const RESOLUTION_NUMBER: &str = "resolution.";

/// A triggered ability as registered on an object (REQ-EVENT-002). Only abilities with a
/// [`Trigger::Event`] trigger are considered by [`detect`]; others are ignored.
///
/// **Ability-instance identity.** An ability instance is identified by (`source`, the
/// ability's `ability_id`) as supplied by [`TriggerEnv::registrations`]: `ONE_OR_MORE`
/// grouping is keyed by it, and so are the `limit` counters unless
/// [`TriggerEnv::limit_key`] names them otherwise. A producer that grants two independent
/// copies of one definition ability to one object must give each registration a distinct
/// `ability_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerRegistration {
    /// The object the ability is on (its id in the view the registration was listed in).
    pub source: ObjectId,
    /// The ability's controller.
    pub controller: PlayerId,
    /// The ability.
    pub ability: TriggeredAbilityAST,
}

crate::rename::rename_ids!(TriggerRegistration { source } keep { controller, ability });

impl TriggerRegistration {
    /// Apply the shared post-event limit after an intervening condition succeeds.
    /// Event listeners with pre-event memory also account for departed sources.
    pub(crate) fn count_if_allowed(&self, memory: &mut MemoryTable, name: &str, turn: u64) -> bool {
        let Some(limit) = &self.ability.limit else {
            return true;
        };
        let turn = i64::try_from(turn).unwrap_or(i64::MAX);
        let used = counts(memory, self.source, name, turn);
        if !within(limit, used) {
            return false;
        }
        record(memory, self.source, name, turn, used);
        true
    }
}

/// The game state as seen by trigger detection (REQ-EVENT-002). The integration unit implements
/// it on the real state; tests implement it with fakes. Every method answers for the given
/// [`StateView`]: the state immediately before or immediately after the batch (CR 603.10).
pub trait TriggerEnv {
    /// Active triggered abilities as they exist in `view` (pre-event: the abilities that
    /// existed immediately before the batch, CR 603.10).
    fn registrations(&self, view: StateView) -> Vec<TriggerRegistration>;

    /// Does `object` (its id in `view`) satisfy the event subject selector, for the ability
    /// `reg`, as seen in `view`?
    fn object_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool;

    /// Is `player` in the event subject group `group`, for the ability `reg`, as seen in
    /// `view`?
    fn player_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        player: PlayerId,
        group: &PlayerGroup,
    ) -> bool;

    /// Does `reference`, read for the ability `reg` as seen in `view`, name `player`? Asked for
    /// an event subject such as `{"ref":"CONTROLLER"}` (REQ-DSL-006), where `player` is the one
    /// who acted in the event or was affected by it. A reference to an object, or one that names
    /// nothing in `view`, is false. `EACH_OPPONENT` names each opponent (CR 102.2).
    ///
    /// Default: only `CONTROLLER`, the ability's controller (CR 109.5).
    fn player_reference_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        player: PlayerId,
        reference: &ReferenceAST,
    ) -> bool {
        let _ = view;
        *reference == ReferenceAST::Controller && player == reg.controller
    }

    /// CR 603.8. The objects that `each` selects now, for the state trigger `reg`.
    fn objects_in_state(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _each: &ObjectSelectorAST,
    ) -> Vec<ObjectId> {
        Vec::new()
    }

    /// Whether this source actually dealt positive damage to this particular
    /// object earlier this turn (CR 120.8, 400.7). Events without history
    /// cannot witness a match.
    fn damaged_by_this_turn(&self, _view: StateView, _source: ObjectId, _object: ObjectId) -> bool {
        false
    }

    /// CR 508.1b, 608.2i. Whether a creature that `pred` described as it was declared as an attacker
    /// attacked `player` directly this turn.
    fn was_attacked_by(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _player: PlayerId,
        _pred: &PredicateAST,
    ) -> bool {
        false
    }

    /// CR 603.10a. The permanent that `source` was attached to just before the event.
    fn former_host(&self, _source: ObjectId) -> Option<ObjectId> {
        None
    }

    /// Does a [`FilterValue::Predicate`] filter hold? `field` is the event field under test
    /// (`None` if the event lacks it).
    fn predicate_holds(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool;

    /// [`TriggerEnv::predicate_holds`] for the filter of an event about `subject`, which the
    /// predicate knows as `$eventSubject`.
    ///
    /// Default: without that name.
    fn predicate_about(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
        subject: Option<ObjectId>,
    ) -> bool {
        let _ = subject;
        self.predicate_holds(view, reg, pred, field)
    }

    /// CR 400.7, 607.2a. Is the card that was played, `old` where it was played from and now `new`,
    /// as `test` says: a predicate, or the name of a link of the source?
    fn played_card(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _test: Result<&PredicateAST, &str>,
        (_old, _new): (ObjectId, ObjectId),
    ) -> bool {
        false
    }

    /// Does the intervening "if" condition (CR 603.4) hold, with the event's `bindings`?
    fn condition_holds(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        bindings: &BTreeMap<String, EventField>,
    ) -> bool;

    /// The name under which the triggerings of `reg` are counted for its `limit`. Copies of one
    /// ability on an object are independent (CR 113.2c), so an environment whose `ability_id`
    /// for a copy can change while the copy exists overrides it.
    ///
    /// Default: the `ability_id`.
    fn limit_key(&self, view: StateView, reg: &TriggerRegistration) -> String {
        let _ = view;
        reg.ability.base.ability_id.clone()
    }

    /// Was `object` (its pre-event id) an object all players can see (CR 603.10a, the hand or
    /// library clause)?
    fn is_visible_to_all(&self, object: ObjectId) -> bool;

    /// Does `source` still exist as the same object after the batch (its id was not retired by
    /// a zone change, CR 400.7)? Phased-out permanents still exist (CR 702.26d): they keep
    /// their ability instances and Memory, so their trigger-limit counters are kept.
    ///
    /// Default: some registration listed for [`StateView::PostEvent`] has this source (the
    /// pre-existing behaviour). An environment that can see phased-out or otherwise inactive
    /// objects overrides it.
    fn source_survives(&self, source: ObjectId) -> bool {
        self.registrations(StateView::PostEvent)
            .iter()
            .any(|r| r.source == source)
    }
}

/// The name in `bind` of the numbers of mana by color.
pub(crate) const COLOR_NUMBERS: &str = "colorNumbers";

/// The event field with how much mana of the type `t` a mana ability made.
pub(crate) fn produced_key(t: crate::mana::ManaType) -> String {
    format!("produced.{}", t.as_str())
}

/// The binding for `t` of the variable `var` of [`COLOR_NUMBERS`]. Values read it by this name.
pub(crate) fn color_number_key(var: &str, t: crate::mana::ManaType) -> String {
    format!("{RESOLUTION_NUMBER}number.{var}.{}", t.as_str())
}

/// The names in `bind` of numbers about all the matching events together.
const BATCH_NUMBERS: [&str; 4] = [
    "totalPower",
    "totalToughness",
    "hurtPlayers",
    GREATEST_VALUE,
];
/// The name in `bind` of the greatest mana value among the objects of an occurrence, as they last
/// existed where they were.
pub(crate) const GREATEST_VALUE: &str = "greatestManaValue";

/// A triggered ability that has triggered and waits to be put on the stack (REQ-EVENT-002,
/// CR 603.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitingTrigger {
    /// The ability's source (its id in the view it triggered in).
    pub source: ObjectId,
    /// The ability's controller.
    pub controller: PlayerId,
    /// The ability's id within its definition.
    pub ability_id: String,
    /// `Some(category)` iff it was detected in the pre-event view (CR 603.10a-g).
    pub look_back: Option<LookBackKind>,
    /// Indices into the `events` passed to [`detect`]: one for `EACH`; every matching event,
    /// ascending, for `ONE_OR_MORE` (of the one player's group with `batchBy: "PLAYER"`).
    pub event_indices: Vec<usize>,
    /// Bound variable name to captured value, from the first matching event, and
    /// [`BATCH_PLAYER`] for a `batchBy: "PLAYER"` matcher.
    pub bindings: BTreeMap<String, EventField>,
}

/// One registration with an event matcher, and its look-back category.
struct EventReg<'a> {
    reg: &'a TriggerRegistration,
    matcher: &'a EventMatcher,
    look_back: Option<LookBackKind>,
}

/// The event-triggered registrations of `regs`, sorted by (source, ability id) (REQ-CORE-001).
fn event_regs(regs: &[TriggerRegistration]) -> Vec<EventReg<'_>> {
    let mut out: Vec<EventReg<'_>> = regs
        .iter()
        .filter_map(|reg| match &reg.ability.trigger {
            Trigger::Event(matcher) => Some(EventReg {
                reg,
                matcher,
                look_back: look_back_kind(matcher),
            }),
            Trigger::PhaseStep { .. } | Trigger::State(_) | Trigger::StateEach { .. } => None,
        })
        .collect();
    out.sort_by(|a, b| {
        (a.reg.source, &a.reg.ability.base.ability_id)
            .cmp(&(b.reg.source, &b.reg.ability.base.ability_id))
    });
    out
}

/// The view a matcher of category `look_back` is evaluated in for `event` (CR 603.10,
/// CR 603.10a: the hand or library clause applies only to an object all players can see).
fn view_for(
    env: &dyn TriggerEnv,
    look_back: Option<LookBackKind>,
    event: &TriggerEvent,
) -> StateView {
    match look_back {
        None => StateView::PostEvent,
        Some(LookBackKind::ToHandOrLibrary) => match event.subject_pre {
            Some(o) if env.is_visible_to_all(o) => StateView::PreEvent,
            _ => StateView::PostEvent,
        },
        Some(_) => StateView::PreEvent,
    }
}

/// The subject object's id in `view`.
fn subject_object(event: &TriggerEvent, view: StateView) -> Option<ObjectId> {
    match view {
        StateView::PreEvent => event.subject_pre,
        StateView::PostEvent => event.subject_post,
    }
}

/// Whether `sel` is a reference that can only name players (REQ-DSL-003).
fn is_player_reference(sel: &ObjectSelectorAST) -> bool {
    use ReferenceAST as R;
    matches!(
        sel,
        ObjectSelectorAST::Ref(
            R::Controller
                | R::Owner
                | R::ActivePlayer
                | R::DesignatedPlayer { .. }
                | R::DefendingPlayer
                | R::ThatPlayer
                | R::ControllerOf { .. }
                | R::OwnerOf { .. }
                | R::EachOpponent
        )
    )
}

/// Whether `sel` is a reference to the player who acted in `event` or was affected by it, as an
/// occurrence of `kind` (REQ-DSL-006, CR 603.2).
fn names_player(
    env: &dyn TriggerEnv,
    view: StateView,
    reg: &TriggerRegistration,
    kind: EventKind,
    event: &TriggerEvent,
    sel: &ObjectSelectorAST,
) -> bool {
    let (ObjectSelectorAST::Ref(reference), Some(player)) = (sel, event.subject_player) else {
        return false;
    };
    subject_shape(kind).player == PlayerSubject::Named
        && env.player_reference_matches(view, reg, player, reference)
}

/// The event fields with the total power of all creatures that the attacking player attacks with, now
/// and at most in an earlier combat of the turn.
pub(crate) const ATTACK_POWER: &str = "attackPower";
pub(crate) const ATTACK_POWER_BEFORE: &str = "attackPowerBefore";
/// The filters of ATTACKS for at least so much power, and for the first time in the turn.
pub(crate) const MIN_ATTACK_POWER: &str = "minAttackPower";
pub(crate) const FIRST_ATTACK_POWER: &str = "firstMinAttackPower";
/// The filter of PLAYER_LOST for a creature that attacked the player this turn.
/// The filter about the source of the effect that changed targets (CR 115.7a).
pub(crate) const CHANGED_BY: &str = "changedBy";
pub(crate) const ATTACKED_BY: &str = "attackedThisTurnBy";

/// Whether `event` is one that `matcher` names for an effect of `source` and `controller`, read as
/// for a triggered ability (CR 603.2, 611.2a).
pub(crate) fn is_event(
    env: &dyn TriggerEnv,
    source: ObjectId,
    controller: PlayerId,
    matcher: &EventMatcher,
    event: &TriggerEvent,
) -> bool {
    let kinds = matcher.or_kinds.iter().flatten().chain([&matcher.kind]);
    let reg = TriggerRegistration {
        source,
        controller,
        ability: TriggeredAbilityAST {
            base: fineprint_dsl::ability::AbilityBase::new("until"),
            trigger: Trigger::Event(matcher.clone()),
            intervening_if: None,
            optional: None,
            limit: None,
            targets: None,
            modes: None,
            effect: vec![],
        },
    };
    let view = view_for(env, look_back_kind(matcher), event);
    kinds.into_iter().any(|kind| event.kinds.contains(kind))
        && matches(env, view, &reg, matcher, event, false, 0)
}

/// Whether `event` matches `matcher`'s subject and filters in `view` (CR 603.2).
fn matches(
    env: &dyn TriggerEnv,
    view: StateView,
    reg: &TriggerRegistration,
    matcher: &EventMatcher,
    event: &TriggerEvent,
    first_block: bool,
    attackers: usize,
) -> bool {
    // CR 115.1. The target is a player, whom only a subject that can be a player matches.
    let target_player = (matcher.kind == EventKind::BecameTarget
        && event.subject_pre.or(event.subject_post).is_none())
    .then_some(event.subject_player)
    .flatten();
    let subject_ok = match &matcher.subject {
        None => target_player.is_none(),
        Some(EventSubject::Object(ObjectSelectorAST::Filter(filter)))
            if target_player.is_some() =>
        {
            filter.zones.is_none()
                && filter.count.is_none()
                && target_player.is_some_and(|p| {
                    let field = EventField::Player(p);
                    filter
                        .predicate
                        .as_deref()
                        .is_some_and(|pred| env.predicate_holds(view, reg, pred, Some(&field)))
                })
        }
        // CR 603.2: a reference names the subject object, or the player who acted or was affected
        // if the matcher's own kind has one. The creator of a token is no subject of ENTERS.
        Some(EventSubject::Object(sel)) => {
            let object = subject_object(event, view).filter(|_| !is_player_reference(sel));
            object.is_some_and(|o| env.object_matches(view, reg, o, sel))
                || names_player(env, view, reg, matcher.kind, event, sel)
        }
        Some(EventSubject::Players(group)) => event
            .subject_player
            .is_some_and(|p| env.player_matches(view, reg, p, group)),
    };
    if !subject_ok {
        return false;
    }
    let Some(filters) = &matcher.filters else {
        return true;
    };
    filters.iter().all(|(key, want)| match want {
        FilterValue::Any => true,
        FilterValue::Bool(true)
            if key == "withoutDying" && matcher.kind == EventKind::LeavesBattlefield =>
        {
            use fineprint_dsl::expr::Zone;
            matches!(event.fields.get("to"), Some(EventField::Value(FilterValue::Zone(to)))
                if !matches!(to, Zone::Battlefield | Zone::Graveyard))
        }
        // CR 701.21a. A sacrifice is a cause of the move, known with the event.
        FilterValue::Bool(true) if key == "notSacrificed" && matcher.kind == EventKind::Dies => {
            !event.kinds.contains(&EventKind::Sacrificed)
        }
        FilterValue::Int(n) if key == "threshold" && matches!(matcher.kind, EventKind::ManaExpended | EventKind::CountersPut) => {
            matches!(
                (event.fields.get("before"), event.fields.get("after")),
                (Some(EventField::Value(FilterValue::Int(before))),
                 Some(EventField::Value(FilterValue::Int(after))))
                if *n > 0 && before < n && n <= after
            )
        }
        // CR 603.4, 603.6a. The caster and zone of that stack object
        // cannot change later. A player may be distinct from the owner
        // of the card, the origin zone or the resulting permanent.
        FilterValue::Bool(test) if matcher.kind == EventKind::Enters
            && matches!(
                key.as_str(),
                "castByYou" | "castByYouFromHand" | "castByYouFromGraveyard" | "castByYouFromExile"
            ) =>
        {
            let field = match key.as_str() {
                "castByYouFromHand" => Some("fromCasterHand"),
                "castByYouFromGraveyard" => Some("fromCasterGraveyard"),
                "castByYouFromExile" => Some("fromCasterExile"),
                _ => None,
            };
            let cast = event.fields.get("caster") == Some(&EventField::Player(reg.controller))
                && field.is_none_or(|name| {
                    matches!(event.fields.get(name), Some(EventField::Value(FilterValue::Bool(true))))
                });
            cast == *test
        }
        // CR 608.2. Whether the resolution of this very ability put it onto the battlefield.
        FilterValue::Bool(test) if key == "putByThisAbility" && matcher.kind == EventKind::Enters => {
            let own = event.fields.get("putBy") == Some(&EventField::Object(reg.source))
                && matches!(event.fields.get("putByAbility"),
                    Some(EventField::Value(FilterValue::Name(name)))
                        if *name == reg.ability.base.ability_id);
            own == *test
        }
        // CR 603.10d. "When you lose control of it."
        FilterValue::Bool(true) if key == "lost" && matcher.kind == EventKind::ControlChanged => {
            event.fields.get("formerController") == Some(&EventField::Player(reg.controller))
        }
        FilterValue::Bool(true) if key == "hasSource" && matcher.kind == EventKind::DamageDealt => {
            event.subject_post.is_some()
        }
        FilterValue::Bool(true) if key == "otherSource" && matcher.kind == EventKind::DamageDealt => {
            event.subject_post.is_some_and(|id| id != reg.source)
        }
        FilterValue::Bool(test) if key == "excess" && matcher.kind == EventKind::DamageDealt => {
            event.fields.contains_key("excess") == *test
        }
        FilterValue::Int(minimum) if key == "minimumDamage" && matcher.kind == EventKind::DamageDealt => {
            matches!(event.fields.get("amount"), Some(EventField::Value(FilterValue::Int(n))) if *minimum > 0 && n >= minimum)
        }
        FilterValue::Name(quality) if key == "manaFrom" && matcher.kind == EventKind::Activated => {
            event.fields.get(&format!("manaFrom.{quality}"))
                == Some(&EventField::Value(FilterValue::Bool(true)))
        }
        // CR 602.2b. What was really paid to activate the ability.
        FilterValue::Int(minimum)
            if matches!(key.as_str(), "minManaSpent" | "minLoyaltyRemoved")
                && matcher.kind == EventKind::Activated =>
        {
            let paid = if key == "minManaSpent" { "manaSpent" } else { "loyaltyRemoved" };
            *minimum > 0
                && matches!(event.fields.get(paid),
                    Some(EventField::Value(FilterValue::Int(n))) if n >= minimum)
        }
        FilterValue::Bool(true) if key == "perCounter" => {
            matches!(matcher.kind, EventKind::CountersPut | EventKind::CountersRemoved)
                && matcher.batch != Some(DslEventBatch::OneOrMore)
                && matches!(event.fields.get("amount"), Some(EventField::Value(FilterValue::Int(n))) if *n > 0)
        }
        // Count only the matching occurrences in the finished group.
        FilterValue::Int(n) if key == "minEvents" => {
            *n > 0 && matcher.batch == Some(DslEventBatch::OneOrMore)
        }
        FilterValue::Int(minimum)
            if key == "minAttackers" && matcher.kind == EventKind::Attacks =>
        {
            usize::try_from(*minimum).is_ok_and(|n| attackers >= n)
        }
        // CR 508.3, 603.2. The total power of a player's attackers, as they were declared.
        FilterValue::Int(least)
            if key == MIN_ATTACK_POWER && matcher.kind == EventKind::Attacks =>
        {
            matches!(event.fields.get(ATTACK_POWER),
                Some(EventField::Value(FilterValue::Int(n))) if n >= least)
        }
        FilterValue::Int(least)
            if key == FIRST_ATTACK_POWER && matcher.kind == EventKind::Attacks =>
        {
            matches!((event.fields.get(ATTACK_POWER_BEFORE), event.fields.get(ATTACK_POWER)),
                (Some(EventField::Value(FilterValue::Int(before))),
                 Some(EventField::Value(FilterValue::Int(now))))
                if before < least && now >= least)
        }
        // CR 608.2i. The creatures that attacked the player, as they were then.
        FilterValue::Predicate(p)
            if key == ATTACKED_BY && matcher.kind == EventKind::PlayerLost =>
        {
            event
                .subject_player
                .is_some_and(|player| env.was_attacked_by(view, reg, player, p))
        }
        // CR 115.7a. The source of the effect that changed the targets, if one did.
        FilterValue::Predicate(p) if key == CHANGED_BY => event
            .fields
            .get(CHANGED_BY)
            .is_none_or(|source| env.predicate_holds(view, reg, p, Some(source))),
        FilterValue::Bool(true)
            if key == "damagedBySourceThisTurn" && matcher.kind == EventKind::Dies =>
        {
            event
                .subject_pre
                .is_some_and(|target| env.damaged_by_this_turn(view, reg.source, target))
        }
        // CR 608.2i. The permanent that the source is attached to dealt the damage.
        FilterValue::Name(by)
            if key == "damagedBySourceThisTurn"
                && matcher.kind == EventKind::Dies
                && by == "ATTACHED" =>
        {
            event.subject_pre.is_some_and(|target| {
                env.former_host(reg.source)
                    .is_some_and(|host| env.damaged_by_this_turn(view, host, target))
            })
        }
        // CR 603.2. "For the first time" is about counters of that kind if the filter has one.
        FilterValue::Bool(test)
            if key == "firstThisTurn"
                && matcher.kind == EventKind::CountersPut
                && filters.contains_key("kind") =>
        {
            matches!(event.fields.get("firstOfKindThisTurn"),
                Some(EventField::Value(FilterValue::Bool(first))) if first == test)
        }
        // A single recipient can be affected by multiple simultaneous events.
        FilterValue::Bool(true) if key == "perRecipient" => {
            recipient_group(matcher, event).is_some()
        }
        // CR 509.3c. A transition is distinct from a blocker/attacker pair.
        FilterValue::Bool(test)
            if key == "firstBlock" && matcher.kind == EventKind::BecomesBlocked =>
        {
            first_block == *test
        }
        // CR 603.2. This is one event, even when more than one slot
        // names the same recipient or multiple recipients qualify.
        FilterValue::Predicate(p)
            if key == "announcedTarget"
                && matches!(matcher.kind, EventKind::Cast | EventKind::Activated) =>
        {
            event.fields.iter().any(|(name, field)| {
                name.starts_with("announced.") && env.predicate_holds(view, reg, p, Some(field))
            })
        }
        FilterValue::Predicate(p) if key == "playedCard" => {
            played(event).is_some_and(|ids| env.played_card(view, reg, Ok(p), ids))
        }
        // CR 400.7. What entered, as the object that it was before.
        FilterValue::Predicate(p) if key == "formerObject" => event
            .subject_pre
            .zip(event.subject_post)
            .is_some_and(|ids| env.played_card(view, reg, Ok(p), ids)),
        FilterValue::Name(link) if key == "exiledWith" => {
            played(event).is_some_and(|ids| env.played_card(view, reg, Err(link), ids))
        }
        FilterValue::Name(from) if key == "yours" && matcher.kind == EventKind::Exiled => {
            exiled_from_you(event, from, reg.controller)
        }
        FilterValue::Predicate(p) => {
            env.predicate_about(view, reg, p, event.fields.get(key), subject_object(event, view))
        }
        FilterValue::Bool(_)
        | FilterValue::Int(_)
        | FilterValue::Zone(_)
        | FilterValue::Value(_)
        | FilterValue::Name(_) => {
            matches!(event.fields.get(key), Some(EventField::Value(v)) if v == want)
        }
    })
}

/// The card that was played, as the object that it was and as the one that it became (CR 400.7).
fn played(event: &TriggerEvent) -> Option<(ObjectId, ObjectId)> {
    match event.fields.get("playedCard") {
        Some(EventField::Object(old)) => Some((*old, event.subject_post?)),
        _ => None,
    }
}

/// Whether a card was exiled from `you`: from your hand, or from the battlefield by a spell or
/// ability of yours (`HAND_OR_EFFECT`); or your permanent, or from your graveyard (CR 400.7).
fn exiled_from_you(event: &TriggerEvent, from: &str, you: PlayerId) -> bool {
    use fineprint_dsl::expr::Zone;
    let yours = |key: &str| event.fields.get(key) == Some(&EventField::Player(you));
    let Some(EventField::Value(FilterValue::Zone(zone))) = event.fields.get("from") else {
        return false;
    };
    match (from, zone) {
        ("HAND_OR_EFFECT", Zone::Hand) | ("BATTLEFIELD_OR_GRAVEYARD", Zone::Graveyard) => {
            yours("owner")
        }
        ("HAND_OR_EFFECT", Zone::Battlefield) => yours("causedBy"),
        ("BATTLEFIELD_OR_GRAVEYARD", Zone::Battlefield) => yours("eventController"),
        _ => false,
    }
}

/// CR 603.2c. The source by which `matcher` groups simultaneous damage, if it does.
fn damage_source(matcher: &EventMatcher, event: &TriggerEvent) -> Option<ObjectId> {
    if matcher.batch_by != Some(BatchBy::Source) {
        return None;
    }
    event.subject_post.or(event.subject_pre)
}

/// For “a creature is dealt damage” or “one or more counters on a creature”
/// group simultaneous occurrences by the affected player or permanent.
fn recipient_group(matcher: &EventMatcher, event: &TriggerEvent) -> Option<DamageTarget> {
    if !matches!(
        matcher.filters.as_ref()?.get("perRecipient"),
        Some(FilterValue::Bool(true))
    ) {
        return None;
    }
    match matcher.kind {
        EventKind::DamageDealt => match event.fields.get("recipient") {
            Some(EventField::Object(id)) => Some(DamageTarget::Object(*id)),
            Some(EventField::Player(id)) => Some(DamageTarget::Player(*id)),
            _ => None,
        },
        EventKind::CountersPut | EventKind::CountersRemoved => {
            event.subject_post.map(DamageTarget::Object)
        }
        _ => None,
    }
}

/// The event field with the other new objects of a melded or merged permanent that left the
/// battlefield (CR 731.3a). `objectAfter` names them too.
pub(crate) const OTHER_CARDS: &str = "otherCards";

/// The bindings `matcher.bind` captures from `event` in `view`: reserved field `object` is the
/// subject object's id in the view (a pre-event id under look-back), `player` the subject
/// player. For zone changes `objectAfter` names the destination incarnation even under
/// look-back (CR 400.7, 603.10a). Absent values are not bound.
fn bindings(
    matcher: &EventMatcher,
    event: &TriggerEvent,
    view: StateView,
) -> BTreeMap<String, EventField> {
    let mut out = BTreeMap::new();
    let Some(bind) = &matcher.bind else {
        return out;
    };
    for (field, var) in bind {
        let value = match field.as_str() {
            "object" => subject_object(event, view).map(EventField::Object),
            "objectAfter" => event
                .subject_post
                .map(|id| match event.fields.get(OTHER_CARDS) {
                    // Each of these cards has an occurrence of its own of these kinds.
                    Some(EventField::Objects(others))
                        if !matches!(
                            matcher.kind,
                            EventKind::PutIntoGraveyard | EventKind::Exiled
                        ) =>
                    {
                        EventField::Objects(
                            std::iter::once(id).chain(others.iter().copied()).collect(),
                        )
                    }
                    _ => EventField::Object(id),
                }),
            "player" => event.subject_player.map(EventField::Player),
            _ => event.fields.get(field).cloned(),
        };
        if let Some(v) = value {
            out.insert(var.clone(), v);
        }
    }
    out
}

/// Memory key of the turn the per-turn counter belongs to.
fn turn_key(ability_id: &str) -> String {
    format!("trigger.limit.turn:{ability_id}")
}

/// Memory key of the number of triggerings in that turn.
fn turn_count_key(ability_id: &str) -> String {
    format!("trigger.limit.turn_count:{ability_id}")
}

/// Memory key of the number of triggerings this game.
fn game_count_key(ability_id: &str) -> String {
    format!("trigger.limit.game_count:{ability_id}")
}

/// The number stored under `key`, if any.
fn number(memory: Option<&Memory>, key: &str) -> Option<i64> {
    match memory?.choice(key)? {
        ChoiceValue::Number(n) => Some(*n),
        _ => None,
    }
}

/// The (this turn, this game) trigger counts of `ability_id` on `source`.
pub(super) fn counts(
    memory: &MemoryTable,
    source: ObjectId,
    ability_id: &str,
    turn: i64,
) -> (i64, i64) {
    let mem = memory.get(source);
    let this_turn = if number(mem, &turn_key(ability_id)) == Some(turn) {
        number(mem, &turn_count_key(ability_id)).unwrap_or(0)
    } else {
        0
    };
    (
        this_turn,
        number(mem, &game_count_key(ability_id)).unwrap_or(0),
    )
}

/// The (this turn, this game) counts of every ability on `source` that triggered under a limit,
/// in the order of their [`TriggerEnv::limit_key`].
pub(crate) fn limited_counts(
    memory: &MemoryTable,
    source: ObjectId,
    turn: u64,
) -> Vec<(String, (i64, i64))> {
    let turn = i64::try_from(turn).unwrap_or(i64::MAX);
    let prefix = game_count_key("");
    memory
        .get(source)
        .into_iter()
        .flat_map(Memory::choices)
        .filter_map(|(key, _)| key.strip_prefix(&prefix))
        .map(|id| (id.to_owned(), counts(memory, source, id, turn)))
        .collect()
}

/// Whether the counts are below `limit` (SRS 8.2 item 8; CR 603.2h covers the "Do this only
/// once each turn" form).
pub(super) fn within(limit: &ActivationLimit, (this_turn, this_game): (i64, i64)) -> bool {
    limit.per_turn.is_none_or(|n| this_turn < i64::from(n))
        && limit.per_game.is_none_or(|n| this_game < i64::from(n))
}

/// Records one triggering of `ability_id` on `source` in `turn`.
pub(super) fn record(
    memory: &mut MemoryTable,
    source: ObjectId,
    ability_id: &str,
    turn: i64,
    (this_turn, this_game): (i64, i64),
) {
    let mem = memory.get_mut_or_default(source);
    mem.set_choice(&turn_key(ability_id), ChoiceValue::Number(turn));
    mem.set_choice(
        &turn_count_key(ability_id),
        ChoiceValue::Number(this_turn.saturating_add(1)),
    );
    mem.set_choice(
        &game_count_key(ability_id),
        ChoiceValue::Number(this_game.saturating_add(1)),
    );
}

/// A matched ability instance with the view of its first matching event, the affected player it
/// is grouped by (`batchBy: "PLAYER"` only) and its matching event indices.
struct Candidate<'a> {
    view: StateView,
    reg: &'a EventReg<'a>,
    player: Option<PlayerId>,
    indices: Vec<usize>,
    additional: BTreeSet<EffectId>,
}

/// Detects which event-triggered abilities trigger on `events`, one batch of simultaneous
/// events in order (REQ-EVENT-002, SRS 8.2).
///
/// Equivalent to [`detect_with_pre_event_memory`] with `pre_memory` a copy of `memory` taken
/// before the call: correct whenever `memory` has not yet lost the Memory of a source that left
/// in the batch. See [`detect_with_pre_event_memory`] for the full contract.
#[must_use]
pub fn detect(
    env: &dyn TriggerEnv,
    memory: &mut MemoryTable,
    turn: u64,
    events: &[TriggerEvent],
) -> Vec<WaitingTrigger> {
    if events.is_empty() {
        return Vec::new();
    }
    let pre_memory = memory.clone();
    detect_with_pre_event_memory(env, &pre_memory, memory, turn, events)
}

/// Detects which event-triggered abilities trigger on `events`, one batch of simultaneous
/// events in order (REQ-EVENT-002, SRS 8.2), reading trigger limits from the Memory as it was
/// before the batch.
///
/// For each event and registration: the matcher's kind must be one of the event's kinds; the
/// view is the pre-event state for the look-back categories of CR 603.10a-g (for the hand or
/// library category only when the object was visible to all) and the post-event state
/// otherwise (CR 603.10), and the registration must be listed in that view; the subject and
/// filters must match in that view. `EACH` matchers yield one candidate per matching event and
/// `ONE_OR_MORE` matchers one per ability instance per call (CR 603.2c), or with
/// `batchBy: "PLAYER"` one per ability instance and affected player
/// ([`TriggerEvent::affected_player`]; an event without one does not match), whichever view each
/// event matched in; its view, bindings and look-back category are those of its first matching
/// event. An ability instance is (source, ability id) as listed by
/// [`TriggerEnv::registrations`] (see [`TriggerRegistration`]). Candidates are taken in order
/// of (first event index, source, ability id); each is dropped if its intervening "if"
/// condition is false at trigger time (CR 603.4), or if its `limit` is reached; otherwise it is
/// returned and its limit counters (keyed by ability id, for `turn`) are incremented.
///
/// **Memory contract.** `pre_memory` is the [`MemoryTable`] as it was immediately before the
/// batch: it still holds the Memory of a source that left a zone in the batch (CR 400.7), so a
/// departing source's used limit still counts (CR 603.2h, SRS 8.2 item 8). The counts of an
/// ability instance are its counts in `pre_memory` plus the candidates of that instance already
/// accepted in this call. `memory` is the current (post-batch) table: the incremented counters
/// are written to it only for a source that survives, i.e. for which
/// [`TriggerEnv::source_survives`] is true (it still exists as the same object, even if phased
/// out, CR 702.26d); a source retired by a zone change (CR 400.7) gets no entry in `memory`.
#[must_use]
pub fn detect_with_pre_event_memory(
    env: &dyn TriggerEnv,
    pre_memory: &MemoryTable,
    memory: &mut MemoryTable,
    turn: u64,
    events: &[TriggerEvent],
) -> Vec<WaitingTrigger> {
    let mut counted = pre_memory.clone();
    detect_in_scope(env, &mut counted, memory, turn, events, |_, _, _| {
        Some(BTreeSet::new())
    })
    .0
}

/// Copies to `counted` the trigger-limit counts that `current` holds and `counted` does not yet
/// include. The per-game count never decreases, so the higher one is the later one.
pub(crate) fn carry_limits(counted: &mut MemoryTable, current: &MemoryTable) {
    let prefix = game_count_key("");
    for id in current.ids() {
        let Some(memory) = current.get(id) else {
            continue;
        };
        for (key, _) in memory.choices() {
            let Some(ability_id) = key.strip_prefix(&prefix) else {
                continue;
            };
            if number(Some(memory), key) <= number(counted.get(id), key) {
                continue;
            }
            for key in [
                turn_key(ability_id),
                turn_count_key(ability_id),
                game_count_key(ability_id),
            ] {
                if let Some(value) = memory.choice(&key) {
                    counted
                        .get_mut_or_default(id)
                        .set_choice(&key, value.clone());
                }
            }
        }
    }
}

/// CR 801.7. Filter before grouping occurrences and consuming limits. `counted` is the
/// `pre_memory` of [`detect_with_pre_event_memory`]; every accepted triggering is recorded in
/// it, also for a departed source, so that a caller can pass it on to the next batch observed
/// against the same pre-event state. The flag says whether a state trigger is registered after the
/// event (CR 603.8).
pub(crate) fn detect_in_scope(
    env: &dyn TriggerEnv,
    counted: &mut MemoryTable,
    memory: &mut MemoryTable,
    turn: u64,
    events: &[TriggerEvent],
    mut modifiers: impl FnMut(
        StateView,
        &TriggerRegistration,
        &TriggerEvent,
    ) -> Option<BTreeSet<EffectId>>,
) -> (Vec<WaitingTrigger>, bool) {
    if events.is_empty() {
        return (Vec::new(), false);
    }
    let pre_list = env.registrations(StateView::PreEvent);
    let post_list = env.registrations(StateView::PostEvent);
    let pre = event_regs(&pre_list);
    let post = event_regs(&post_list);
    let states = post_list.iter().any(|r| {
        matches!(
            r.ability.trigger,
            Trigger::State(_) | Trigger::StateEach { .. }
        )
    });

    // CR 603.2, CR 603.10: match every event against the registrations of its view.
    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    // CR 603.2c, CR 603.10a: ONE_OR_MORE groups by ability instance, across views, and by
    // affected player if the matcher asks for it (CR 700.1).
    let mut grouped = BTreeMap::<_, usize>::new();
    let attackers = events
        .iter()
        .filter(|event| event.kinds.contains(&EventKind::Attacks))
        .count();
    let mut blocked = BTreeSet::new();
    for (i, event) in events.iter().enumerate() {
        let first_block = event.kinds.contains(&EventKind::BecomesBlocked)
            && event.subject_post.is_some_and(|id| blocked.insert(id))
            && !matches!(
                event.fields.get("alreadyBlocked"),
                Some(EventField::Value(FilterValue::Bool(true)))
            );
        for (view, regs) in [(StateView::PreEvent, &pre), (StateView::PostEvent, &post)] {
            for er in regs {
                if !er.matcher.listens_for(&event.kinds)
                    || view_for(env, er.look_back, event) != view
                    || !matches(env, view, er.reg, er.matcher, event, first_block, attackers)
                {
                    continue;
                }
                // CR 603.2c–d, 801.7. Exclude suppressed occurrences
                // before forming groups or consuming any limits.
                let Some(additional) = modifiers(view, er.reg, event) else {
                    continue;
                };
                let player = match er.matcher.batch_by {
                    None => None,
                    // CR 603.2c: "a player ..." is no event of an occurrence without a player.
                    Some(BatchBy::AttackingPlayer) => match event.fields.get("attackingPlayer") {
                        Some(EventField::Player(player)) => Some(*player),
                        _ => continue,
                    },
                    Some(BatchBy::DefendingPlayer) => match event.fields.get("defendingPlayer") {
                        Some(EventField::Player(player)) => Some(*player),
                        _ => continue,
                    },
                    Some(BatchBy::Player) => match event.affected_player() {
                        Some(p) => Some(p),
                        None => continue,
                    },
                    // The group is told by its source below, not by a player.
                    Some(BatchBy::Source) if event.subject_post.is_none() => continue,
                    Some(BatchBy::Source) => None,
                };
                // CR 603.2c: EACH triggers per occurrence; ONE_OR_MORE once per batch or group.
                if er.matcher.batch == Some(DslEventBatch::OneOrMore) {
                    // CR 509.3c: a new blocker on an already blocked attacker
                    // is still a pair occurrence, but no new transition.
                    if er.matcher.kind == EventKind::BecomesBlocked
                        && !er
                            .matcher
                            .filters
                            .as_ref()
                            .is_some_and(|f| f.contains_key("by"))
                        && matches!(
                            event.fields.get("alreadyBlocked"),
                            Some(EventField::Value(FilterValue::Bool(true)))
                        )
                    {
                        continue;
                    }
                    let key = (
                        er.reg.source,
                        er.reg.ability.base.ability_id.as_str(),
                        player,
                        recipient_group(er.matcher, event),
                        damage_source(er.matcher, event),
                    );
                    if let Some(&c) = grouped.get(&key) {
                        candidates[c].additional.extend(additional);
                        let indices = &mut candidates[c].indices;
                        if indices.last() != Some(&i) {
                            indices.push(i);
                        }
                        continue;
                    }
                    grouped.insert(key, candidates.len());
                }
                candidates.push(Candidate {
                    view,
                    reg: er,
                    player,
                    indices: vec![i],
                    additional,
                });
            }
        }
    }
    // Stable: ties keep (event, pre before post, registration) order.
    candidates.sort_by(|a, b| {
        (
            a.indices[0],
            a.reg.reg.source,
            &a.reg.reg.ability.base.ability_id,
        )
            .cmp(&(
                b.indices[0],
                b.reg.reg.source,
                &b.reg.reg.ability.base.ability_id,
            ))
    });

    // Sources that still exist after the batch, even if inactive (CR 702.26d), keep their
    // counters; a source retired by a zone change does not (CR 400.7). Asked once per source.
    let mut survives: BTreeMap<ObjectId, bool> = BTreeMap::new();

    let turn = i64::try_from(turn).unwrap_or(i64::MAX);
    let mut out = Vec::new();
    for cand in candidates {
        if let Some(FilterValue::Int(n)) = cand
            .reg
            .matcher
            .filters
            .as_ref()
            .and_then(|m| m.get("minEvents"))
            && !usize::try_from(*n).is_ok_and(|n| cand.indices.len() >= n)
        {
            continue;
        }
        let reg = cand.reg.reg;
        let ability = &reg.ability;
        let ability_id = &ability.base.ability_id;
        let mut binds = bindings(cand.reg.matcher, &events[cand.indices[0]], cand.view);
        // CR 603.2c: one triggering with every matched object in batch order.
        if cand.indices.len() > 1 && !binds.is_empty() {
            let mut lists: BTreeMap<String, Vec<ObjectId>> = BTreeMap::new();
            for &index in &cand.indices {
                for (name, value) in bindings(cand.reg.matcher, &events[index], cand.view) {
                    // The reserved subject is scalar and retains the first match's
                    // pre/post-event identity. Collect the named occurrence fields.
                    if cand.reg.matcher.bind.as_ref().and_then(|b| b.get("object")) == Some(&name) {
                        continue;
                    }
                    if cand
                        .reg
                        .matcher
                        .bind
                        .as_ref()
                        .and_then(|b| b.get("recipient"))
                        == Some(&name)
                        && recipient_group(cand.reg.matcher, &events[index]).is_some()
                    {
                        continue;
                    }
                    match value {
                        EventField::Object(id) => lists.entry(name).or_default().push(id),
                        EventField::Objects(ids) => lists.entry(name).or_default().extend(ids),
                        _ => {}
                    }
                }
            }
            for (name, objects) in lists {
                if objects.len() > 1 {
                    binds.insert(name, EventField::Objects(objects));
                }
            }
        }
        // CR 603.2c. Count this occurrence's matches only. In particular
        // independent simultaneous attack groups must not count each other.
        if cand.reg.matcher.batch == Some(DslEventBatch::OneOrMore)
            && let Some(var) = cand
                .reg
                .matcher
                .bind
                .as_ref()
                .and_then(|b| b.get("batchCount"))
        {
            let total = i64::try_from(cand.indices.len()).unwrap_or(i64::MAX);
            binds.insert(var.clone(), EventField::Value(FilterValue::Int(total)));
        }
        // CR 115.1, 603.2. How many of the announced targets the filter `announcedTarget` accepts.
        if let Some(var) = (cand.reg.matcher.bind.as_ref()).and_then(|b| b.get("matchingTargets"))
            && let Some(FilterValue::Predicate(p)) =
                (cand.reg.matcher.filters.as_ref()).and_then(|f| f.get("announcedTarget"))
        {
            let mut counted: Vec<&EventField> = Vec::new();
            for (name, field) in &events[cand.indices[0]].fields {
                if name.starts_with("announced.")
                    && !counted.contains(&field)
                    && env.predicate_holds(cand.view, reg, p, Some(field))
                {
                    counted.push(field);
                }
            }
            let total = i64::try_from(counted.len()).unwrap_or(i64::MAX);
            binds.insert(var.clone(), EventField::Value(FilterValue::Int(total)));
        }
        // CR 603.2c, 603.10a. The total size of the objects of this occurrence, as they last
        // existed, and how many different players it dealt damage to.
        for total_of in BATCH_NUMBERS {
            let bound = cand.reg.matcher.bind.as_ref();
            let Some(var) = bound.and_then(|b| b.get(total_of)) else {
                continue;
            };
            let matched = || cand.indices.iter().map(|&index| &events[index]);
            let total = if total_of == "hurtPlayers" {
                let hurt: std::collections::BTreeSet<_> = matched()
                    .filter_map(|e| match e.fields.get("recipient") {
                        Some(EventField::Player(p)) => Some(*p),
                        _ => None,
                    })
                    .collect();
                i64::try_from(hurt.len()).unwrap_or(i64::MAX)
            } else if total_of == GREATEST_VALUE {
                let values = matched().filter_map(|e| match e.fields.get("lastManaValue") {
                    Some(EventField::Value(FilterValue::Int(n))) => Some(*n),
                    _ => None,
                });
                values.max().unwrap_or_default()
            } else {
                let field = if total_of == "totalPower" {
                    "lastPower"
                } else {
                    "lastToughness"
                };
                let sum = matched().fold(0i64, |sum, e| match e.fields.get(field) {
                    Some(EventField::Value(FilterValue::Int(n))) => sum.saturating_add(*n),
                    _ => sum,
                });
                // CR 107.1b.
                sum.max(0)
            };
            binds.insert(var.clone(), EventField::Value(FilterValue::Int(total)));
        }
        // CR 508.6, 603.2c. All the players that the creatures of this occurrence attack.
        if let Some(var) = cand
            .reg
            .matcher
            .bind
            .as_ref()
            .and_then(|b| b.get("defenders"))
        {
            let mut attacked: Vec<_> = cand
                .indices
                .iter()
                .filter_map(|&index| match events[index].fields.get("defender") {
                    Some(EventField::Player(p)) => Some(*p),
                    _ => None,
                })
                .collect();
            attacked.sort_unstable();
            attacked.dedup();
            binds.insert(var.clone(), EventField::Players(attacked));
        }
        // CR 122.6, 603.2c. Each kind of counter of the grouped events, once.
        if cand.reg.matcher.kind == EventKind::CountersPut
            && let Some(var) = (cand.reg.matcher.bind.as_ref()).and_then(|b| b.get("kinds"))
        {
            for &index in &cand.indices {
                if let Some(EventField::Value(FilterValue::Name(kind))) =
                    events[index].fields.get("kind")
                {
                    let known = EventField::Value(FilterValue::Bool(true));
                    binds.insert(super::event_kind_key(var, kind), known);
                }
            }
        }
        // CR 106.12. How much mana of each color the activated mana ability made.
        if let Some(var) = (cand.reg.matcher.bind.as_ref()).and_then(|b| b.get(COLOR_NUMBERS)) {
            let made = cand.indices.first().map(|&index| &events[index].fields);
            for color in crate::mana::ManaType::ALL {
                let n = made.and_then(|fields| fields.get(&produced_key(color)));
                let none = EventField::Value(FilterValue::Int(0));
                binds.insert(color_number_key(var, color), n.cloned().unwrap_or(none));
            }
        }
        // CR 122.6, 603.2c. The same with how many counters of each kind were put.
        if cand.reg.matcher.kind == EventKind::CountersPut
            && let Some(var) = (cand.reg.matcher.bind.as_ref()).and_then(|b| b.get("kindNumbers"))
        {
            for &index in &cand.indices {
                let fields = &events[index].fields;
                if let (
                    Some(EventField::Value(FilterValue::Name(kind))),
                    Some(EventField::Value(FilterValue::Int(n))),
                ) = (fields.get("kind"), fields.get("amount"))
                {
                    let sum = binds
                        .entry(super::event_kind_key(var, kind))
                        .or_insert(EventField::Value(FilterValue::Int(0)));
                    if let EventField::Value(FilterValue::Int(sum)) = sum {
                        *sum = sum.saturating_add(*n);
                    }
                }
            }
        }
        // Simultaneous damage from several sources can be a single
        // occurrence for one recipient. Other named captures retain their
        // existing first-match or list semantics.
        let summed = ["amount", "excess"].into_iter().find(|key| {
            cand.reg
                .matcher
                .bind
                .as_ref()
                .and_then(|b| b.get(*key))
                .is_some_and(|var| var == EVENT_AMOUNT)
        });
        if let Some(key) = summed {
            let total = cand.indices.iter().try_fold(0i64, |sum, &index| {
                match events[index].fields.get(key) {
                    None if key == "excess" => Some(sum),
                    Some(EventField::Value(FilterValue::Int(n))) if *n >= 0 => {
                        Some(sum.saturating_add(*n))
                    }
                    _ => None,
                }
            });
            let Some(total) = total else {
                continue;
            };
            binds.insert(
                EVENT_AMOUNT.into(),
                EventField::Value(FilterValue::Int(total)),
            );
        }
        // The mana of all the types that are bound to the amount.
        let bound = cand.reg.matcher.bind.iter().flatten();
        let types: Vec<_> = bound
            .filter(|(key, var)| key.starts_with(SPENT_MANA) && *var == EVENT_AMOUNT)
            .map(|(key, _)| key)
            .collect();
        if !types.is_empty() {
            let fields = cand.indices.iter().map(|&index| &events[index].fields);
            let spent = fields.flat_map(|fields| types.iter().filter_map(|key| fields.get(*key)));
            let total = spent.fold(0i64, |sum, field| match field {
                EventField::Value(FilterValue::Int(n)) => sum.saturating_add(*n),
                _ => sum,
            });
            binds.insert(
                EVENT_AMOUNT.into(),
                EventField::Value(FilterValue::Int(total)),
            );
        }
        // CR 122.6, 603.2c. A single event may put or remove many
        // counters. Grouped listeners retain the total, while individual
        // listeners receive one occurrence (and amount) for each counter.
        let individual = matches!(
            cand.reg
                .matcher
                .filters
                .as_ref()
                .and_then(|f| f.get("perCounter")),
            Some(FilterValue::Bool(true))
        );
        let occurrences = if individual {
            let Some(EventField::Value(FilterValue::Int(n))) =
                events[cand.indices[0]].fields.get("amount")
            else {
                continue;
            };
            if let Some(var) = cand.reg.matcher.bind.as_ref().and_then(|b| b.get("amount")) {
                binds.insert(var.clone(), EventField::Value(FilterValue::Int(1)));
            }
            usize::try_from(*n).unwrap_or(usize::MAX)
        } else {
            1
        };
        if let Some(p) = cand.player {
            binds.insert(BATCH_PLAYER.to_owned(), EventField::Player(p));
        }
        // "This ability triggers only if": no intervening "if", so it isn't read again later.
        if let Some(pred) = &ability.base.condition
            && !env.condition_holds(cand.view, reg, pred, &binds)
        {
            continue;
        }
        // CR 603.4: the intervening "if" condition is checked when the event occurs.
        if let Some(pred) = &ability.intervening_if
            && !env.condition_holds(cand.view, reg, pred, &binds)
        {
            continue;
        }
        // CR 603.2d. Each applicable effect adds one triggering,
        // even if multiple occurrences matched it in this group.
        for _ in 0..occurrences.saturating_mul(cand.additional.len().saturating_add(1)) {
            // A single compressed event can carry an arbitrarily large
            // integer. Leave the overflow visible to judge_triggers, which
            // rejects the whole added batch and reports the work limit.
            if individual && out.len() > super::MAX_WAITING_TRIGGERS {
                break;
            }
            // SRS 8.2 item 8: limits per ability instance, tracked in Memory (CR 603.2h).
            if let Some(limit) = &ability.limit {
                let key = env.limit_key(cand.view, reg);
                let c = counts(counted, reg.source, &key, turn);
                if !within(limit, c) {
                    break;
                }
                record(counted, reg.source, &key, turn, c);
                let alive = *survives
                    .entry(reg.source)
                    .or_insert_with(|| env.source_survives(reg.source));
                if alive {
                    record(memory, reg.source, &key, turn, c);
                }
            }
            out.push(WaitingTrigger {
                source: reg.source,
                controller: reg.controller,
                ability_id: ability_id.clone(),
                look_back: match cand.view {
                    StateView::PreEvent => cand.reg.look_back,
                    StateView::PostEvent => None,
                },
                event_indices: cand.indices.clone(),
                bindings: binds.clone(),
            });
        }
    }
    (out, states)
}
