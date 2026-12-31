// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the triggers module: REQ-EVENT-002 (trigger detection: look-back
// classification CR 603.10a-g, event matching CR 603.2 / 603.2c, intervening-if CR 603.4,
// limits, waiting-trigger queue). Synthetic object and player ids and neutral ability ids only.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::{Digest, sha256};
use fineprint_base::ids::{CardId, IdGenerator, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{
    AbilityBase, ActivationLimit, BatchBy, CostAST, EventBatch as DslEventBatch, EventKind,
    EventMatcher, EventSubject, FilterValue, ModeAST, ModeSetAST, StepId, TargetSlotAST, Trigger,
    TriggeredAbilityAST,
};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    WordRef, Zone,
};

use super::*;
use crate::choice::{
    ChoiceContext, ChoicePayload, ChoiceResponse, ChoiceSession, ChoiceTarget, Status,
};
use crate::events::{
    CounterTarget, DamageTarget, EventBatch, EventContext, EventInstance, EventState,
    ExecutedBatch, ExecutedEvent, GameEvent, Outcome, Phase, Step, ZoneChangeCause,
};
use crate::memory::{CharacteristicsProvider, ChoiceValue, LkiStore, MemoryTable};
use crate::objects::Characteristics;
use crate::permanent::{AttachTarget, Permanents};
use crate::state::GameState;
use crate::txn::Transactional;
use crate::zones::{MoveRequest, Moved, Position, ZoneId, ZoneKind, Zones, ZonesConfig};

// The state-based destruction cause in trigger normalization (#209 FP-155, CR 701.8b).
mod state_based_destroy;

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn zone_val(z: Zone) -> EventField {
    EventField::Value(FilterValue::Zone(z))
}

fn int_val(n: i64) -> EventField {
    EventField::Value(FilterValue::Int(n))
}

/// A selector the fake env treats as "is a creature in this view".
fn creature_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(PredicateAST::IsCreature)),
    })
}

/// A selector the fake env treats as "is the ability's source".
fn self_sel() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

fn matcher(kind: EventKind) -> EventMatcher {
    EventMatcher::new(kind)
}

fn with_filter(mut m: EventMatcher, key: &str, v: FilterValue) -> EventMatcher {
    m.filters
        .get_or_insert_with(BTreeMap::new)
        .insert(key.to_owned(), v);
    m
}

fn with_bind(mut m: EventMatcher, field: &str, var: &str) -> EventMatcher {
    m.bind
        .get_or_insert_with(BTreeMap::new)
        .insert(field.to_owned(), var.to_owned());
    m
}

fn with_subject(mut m: EventMatcher, s: EventSubject) -> EventMatcher {
    m.subject = Some(s);
    m
}

fn with_batch(mut m: EventMatcher, b: DslEventBatch) -> EventMatcher {
    m.batch = Some(b);
    m
}

fn ability(id: &str, trigger: Trigger) -> TriggeredAbilityAST {
    TriggeredAbilityAST {
        base: AbilityBase::new(id),
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect: Vec::new(),
    }
}

fn reg(source: u64, controller: u64, id: &str, m: EventMatcher) -> TriggerRegistration {
    TriggerRegistration {
        source: o(source),
        controller: p(controller),
        ability: ability(id, Trigger::Event(m)),
    }
}

fn limited(
    mut r: TriggerRegistration,
    per_turn: Option<u32>,
    per_game: Option<u32>,
) -> TriggerRegistration {
    r.ability.limit = Some(ActivationLimit {
        group: None,
        per_turn,
        per_game,
    });
    r
}

fn conditional(mut r: TriggerRegistration) -> TriggerRegistration {
    r.ability.intervening_if = Some(PredicateAST::IsPermanent);
    r
}

/// A fake game state. Objects in `creatures` (per view) match `creature_sel`; `self_sel`
/// matches the registration's source; players in `players` (per view) match any group; a
/// `Predicate` filter holds iff the field is a player; the intervening-if holds iff `condition`.
#[derive(Default)]
struct FakeEnv {
    pre: Vec<TriggerRegistration>,
    post: Vec<TriggerRegistration>,
    creatures: BTreeSet<(StateView, ObjectId)>,
    players: BTreeSet<(StateView, PlayerId)>,
    visible: BTreeSet<ObjectId>,
    condition: bool,
    queries: RefCell<Vec<StateView>>,
    conditions_seen: RefCell<Vec<(StateView, BTreeMap<String, EventField>)>>,
}

impl FakeEnv {
    fn new() -> FakeEnv {
        FakeEnv {
            condition: true,
            ..FakeEnv::default()
        }
    }

    fn pre(mut self, r: TriggerRegistration) -> FakeEnv {
        self.pre.push(r);
        self
    }

    fn post(mut self, r: TriggerRegistration) -> FakeEnv {
        self.post.push(r);
        self
    }

    fn both(self, r: TriggerRegistration) -> FakeEnv {
        self.pre(r.clone()).post(r)
    }

    fn creature(mut self, view: StateView, id: u64) -> FakeEnv {
        self.creatures.insert((view, o(id)));
        self
    }
}

impl TriggerEnv for FakeEnv {
    fn registrations(&self, view: StateView) -> Vec<TriggerRegistration> {
        self.queries.borrow_mut().push(view);
        match view {
            StateView::PreEvent => self.pre.clone(),
            StateView::PostEvent => self.post.clone(),
        }
    }

    fn object_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool {
        match selector {
            ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => object == reg.source,
            _ => self.creatures.contains(&(view, object)),
        }
    }

    fn player_matches(
        &self,
        view: StateView,
        _reg: &TriggerRegistration,
        player: PlayerId,
        _group: &PlayerGroup,
    ) -> bool {
        self.players.contains(&(view, player))
    }

    fn predicate_holds(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        matches!(field, Some(EventField::Player(_)))
    }

    fn condition_holds(
        &self,
        view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        bindings: &BTreeMap<String, EventField>,
    ) -> bool {
        self.conditions_seen
            .borrow_mut()
            .push((view, bindings.clone()));
        self.condition
    }

    fn is_visible_to_all(&self, object: ObjectId) -> bool {
        self.visible.contains(&object)
    }
}

fn run(env: &FakeEnv, events: &[TriggerEvent]) -> Vec<WaitingTrigger> {
    detect(env, &mut MemoryTable::new(), 1, events)
}

fn zone_event(kinds: Vec<EventKind>, pre: u64, post: u64, from: Zone, to: Zone) -> TriggerEvent {
    TriggerEvent::new(kinds)
        .with_object(Some(o(pre)), Some(o(post)))
        .with_field("from", zone_val(from))
        .with_field("to", zone_val(to))
}

fn executed(event: GameEvent, outcome: Outcome) -> ExecutedEvent {
    ExecutedEvent {
        instance: EventInstance::new(event),
        outcome,
        lki_captured: false,
        unattached: vec![],
    }
}

fn batch_of(events: Vec<ExecutedEvent>) -> ExecutedBatch {
    ExecutedBatch {
        index: 0,
        turn: 1,
        events,
    }
}

fn zone_change_exec(
    old: u64,
    new: u64,
    from: ZoneId,
    to: ZoneId,
    cause: ZoneChangeCause,
) -> ExecutedEvent {
    executed(
        GameEvent::ZoneChange {
            object: o(old),
            request: MoveRequest::new(to.kind()),
            cause,
        },
        Outcome::ZoneChange(Moved {
            old: o(old),
            new: o(new),
            from,
            to,
        }),
    )
}

fn kinds_set(e: &TriggerEvent) -> BTreeSet<EventKind> {
    e.kinds.iter().copied().collect()
}

/// Asserts that `m` (category `cat`) evaluates `event` in the pre-event view: a registration
/// listed only pre-event triggers with `look_back == Some(cat)`, one listed only post-event
/// does not.
fn assert_look_back(m: EventMatcher, event: TriggerEvent, cat: LookBackKind) {
    assert_eq!(look_back_kind(&m), Some(cat));
    let pre_only = FakeEnv::new().pre(reg(50, 1, "a1", m.clone()));
    let got = run(&pre_only, std::slice::from_ref(&event));
    assert_eq!(got.len(), 1, "{cat:?} must trigger from the pre-event view");
    assert_eq!(got[0].look_back, Some(cat));
    assert_eq!(got[0].source, o(50));
    let post_only = FakeEnv::new().post(reg(50, 1, "a1", m));
    assert!(
        run(&post_only, &[event]).is_empty(),
        "{cat:?} must not use post-event registrations"
    );
}

/// Asserts that `m` is not look-back: it evaluates `event` in the post-event view.
fn assert_post_event(m: EventMatcher, event: TriggerEvent) {
    assert_eq!(look_back_kind(&m), None, "{m:?}");
    let pre_only = FakeEnv::new().pre(reg(50, 1, "a1", m.clone()));
    assert!(run(&pre_only, std::slice::from_ref(&event)).is_empty());
    let post_only = FakeEnv::new().post(reg(50, 1, "a1", m));
    let got = run(&post_only, &[event]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].look_back, None);
}

// ---------------------------------------------------------------------------------------------
// Look-back categories: one test per category (REQ-EVENT-002, SRS 8.2, CR 603.10a-g)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.10a leaves-the-battlefield abilities look back (LEAVES_BATTLEFIELD,
// DIES, and zone-change matchers with from=BATTLEFIELD).
#[test]
fn req_event_002_cr_603_10a_leaves_battlefield_looks_back() {
    let ev = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::LeavesBattlefield,
            EventKind::Dies,
            EventKind::PutIntoGraveyard,
        ],
        1,
        11,
        Zone::Battlefield,
        Zone::Graveyard,
    );
    let cat = LookBackKind::LeavesBattlefield;
    assert_eq!(cat.rule(), "603.10a");
    assert_look_back(matcher(EventKind::LeavesBattlefield), ev.clone(), cat);
    assert_look_back(matcher(EventKind::Dies), ev.clone(), cat);
    for kind in [EventKind::ZoneChange, EventKind::PutIntoGraveyard] {
        let m = with_filter(matcher(kind), "from", FilterValue::Zone(Zone::Battlefield));
        assert_look_back(m, ev.clone(), cat);
    }
}

// REQ-EVENT-002: CR 603.10a abilities that trigger when a player sacrifices a permanent look
// back.
#[test]
fn req_event_002_cr_603_10a_sacrificed_looks_back() {
    let batch = batch_of(vec![zone_change_exec(
        1,
        11,
        ZoneId::Battlefield,
        ZoneId::Graveyard(p(1)),
        ZoneChangeCause::Sacrifice,
    )]);
    let ev = events_from_batch(&batch).remove(0);
    assert!(ev.kinds.contains(&EventKind::Sacrificed));
    assert_eq!(LookBackKind::Sacrificed.rule(), "603.10a");
    assert_look_back(matcher(EventKind::Sacrificed), ev, LookBackKind::Sacrificed);
}

// REQ-EVENT-002: CR 603.10a abilities that trigger when a card leaves a graveyard look back.
#[test]
fn req_event_002_cr_603_10a_leaves_graveyard_looks_back() {
    let ev = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::LeavesGraveyard,
            EventKind::Exiled,
        ],
        3,
        13,
        Zone::Graveyard,
        Zone::Exile,
    );
    let cat = LookBackKind::LeavesGraveyard;
    assert_eq!(cat.rule(), "603.10a");
    assert_look_back(matcher(EventKind::LeavesGraveyard), ev.clone(), cat);
    for kind in [EventKind::ZoneChange, EventKind::Exiled] {
        let m = with_filter(matcher(kind), "from", FilterValue::Zone(Zone::Graveyard));
        assert_look_back(m, ev.clone(), cat);
    }
}

// REQ-EVENT-002: CR 603.10a an object all players can see put into a hand or library looks
// back; an object not visible to all does not (it is matched post-event).
#[test]
fn req_event_002_cr_603_10a_to_hand_or_library_looks_back_only_if_visible() {
    let cat = LookBackKind::ToHandOrLibrary;
    assert_eq!(cat.rule(), "603.10a");
    let to_hand = zone_event(
        vec![EventKind::ZoneChange, EventKind::ReturnedToHand],
        4,
        14,
        Zone::Exile,
        Zone::Hand,
    );
    let to_library = zone_event(
        vec![EventKind::ZoneChange],
        4,
        14,
        Zone::Exile,
        Zone::Library,
    );
    let to_hand_m = with_filter(
        matcher(EventKind::ZoneChange),
        "to",
        FilterValue::Zone(Zone::Hand),
    );
    let to_lib_m = with_filter(
        matcher(EventKind::ZoneChange),
        "to",
        FilterValue::Zone(Zone::Library),
    );
    let returned = matcher(EventKind::ReturnedToHand);
    for (m, ev) in [
        (to_hand_m, to_hand.clone()),
        (to_lib_m, to_library),
        (returned, to_hand),
    ] {
        assert_eq!(look_back_kind(&m), Some(cat));
        // Visible to all: pre-event view.
        let mut env = FakeEnv::new().pre(reg(50, 1, "a1", m.clone()));
        env.visible.insert(o(4));
        let got = run(&env, std::slice::from_ref(&ev));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].look_back, Some(cat));
        // Not visible to all: no look-back, so a pre-only registration does not trigger...
        let env = FakeEnv::new().pre(reg(50, 1, "a1", m.clone()));
        assert!(run(&env, std::slice::from_ref(&ev)).is_empty());
        // ...and a post-event registration triggers in the post-event view.
        let env = FakeEnv::new().post(reg(50, 1, "a1", m));
        let got = run(&env, std::slice::from_ref(&ev));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].look_back, None);
    }
    // No pre-event subject: never look-back.
    let ev = TriggerEvent::new(vec![EventKind::ReturnedToHand]);
    let mut env = FakeEnv::new().post(reg(50, 1, "a1", matcher(EventKind::ReturnedToHand)));
    env.visible.insert(o(4));
    assert_eq!(run(&env, &[ev])[0].look_back, None);
}

// REQ-EVENT-002: CR 603.10b abilities that trigger when a permanent phases out look back.
#[test]
fn req_event_002_cr_603_10b_phased_out_looks_back() {
    let cat = LookBackKind::PhasedOut;
    assert_eq!(cat.rule(), "603.10b");
    let ev = TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(o(5)), Some(o(5)));
    assert_look_back(matcher(EventKind::PhasedOut), ev, cat);
}

// REQ-EVENT-002: CR 603.10c abilities that trigger specifically when an object becomes
// unattached look back.
#[test]
fn req_event_002_cr_603_10c_unattached_looks_back() {
    let cat = LookBackKind::Unattached;
    assert_eq!(cat.rule(), "603.10c");
    let batch = batch_of(vec![executed(
        GameEvent::Unattach { attachment: o(6) },
        Outcome::Applied,
    )]);
    let ev = events_from_batch(&batch).remove(0);
    assert_look_back(matcher(EventKind::Unattached), ev, cat);
}

// REQ-EVENT-002: CR 603.10d abilities that trigger when a player loses control of an object
// look back.
#[test]
fn req_event_002_cr_603_10d_control_lost_looks_back() {
    let cat = LookBackKind::ControlLost;
    assert_eq!(cat.rule(), "603.10d");
    let ev = TriggerEvent::new(vec![EventKind::ControlChanged])
        .with_object(Some(o(7)), Some(o(7)))
        .with_player(p(2));
    assert_look_back(matcher(EventKind::ControlChanged), ev, cat);
}

// REQ-EVENT-002: CR 603.10e abilities that trigger when a spell is countered look back
// (CR 701.6a: a countered spell is put into its owner's graveyard).
#[test]
fn req_event_002_cr_603_10e_countered_looks_back() {
    let cat = LookBackKind::Countered;
    assert_eq!(cat.rule(), "603.10e");
    let batch = batch_of(vec![zone_change_exec(
        8,
        18,
        ZoneId::Stack,
        ZoneId::Graveyard(p(2)),
        ZoneChangeCause::CounterSpell,
    )]);
    let ev = events_from_batch(&batch).remove(0);
    assert!(ev.kinds.contains(&EventKind::Countered));
    assert_look_back(matcher(EventKind::Countered), ev.clone(), cat);
    // A plain stack-to-graveyard "put into a graveyard" trigger is not look-back.
    assert_post_event(matcher(EventKind::PutIntoGraveyard), ev);
}

// REQ-EVENT-002: CR 603.10f abilities that trigger when a player loses the game look back.
#[test]
fn req_event_002_cr_603_10f_player_lost_looks_back() {
    let cat = LookBackKind::PlayerLost;
    assert_eq!(cat.rule(), "603.10f");
    let ev = TriggerEvent::new(vec![EventKind::PlayerLost]).with_player(p(2));
    assert_look_back(matcher(EventKind::PlayerLost), ev, cat);
}

// REQ-EVENT-002: CR 603.10g abilities that trigger when a player travels away from a plane
// look back.
#[test]
fn req_event_002_cr_603_10g_traveled_looks_back() {
    let cat = LookBackKind::Traveled;
    assert_eq!(cat.rule(), "603.10g");
    let ev = TriggerEvent::new(vec![EventKind::Traveled]).with_player(p(1));
    assert_look_back(matcher(EventKind::Traveled), ev, cat);
}

// ---------------------------------------------------------------------------------------------
// look_back_kind table and negatives (REQ-EVENT-002, CR 603.10, CR 603.6a, CR 603.6c)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.6a enters, CR 603.6c "from anywhere" put into a graveyard, tapped,
// activated (crew/saddle/station, CR 702.122e, 702.171c, 702.184a) and drawn are not look-back.
#[test]
fn req_event_002_negatives_are_post_event() {
    let enters = zone_event(
        vec![EventKind::ZoneChange, EventKind::Enters],
        1,
        11,
        Zone::Stack,
        Zone::Battlefield,
    );
    assert_post_event(matcher(EventKind::Enters), enters);
    let to_gy = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::PutIntoGraveyard,
            EventKind::LeavesBattlefield,
            EventKind::Dies,
        ],
        1,
        11,
        Zone::Battlefield,
        Zone::Graveyard,
    );
    // "From anywhere": no from filter, even though this object came from the battlefield.
    assert_post_event(matcher(EventKind::PutIntoGraveyard), to_gy.clone());
    assert_post_event(
        with_filter(
            matcher(EventKind::PutIntoGraveyard),
            "from",
            FilterValue::Any,
        ),
        to_gy,
    );
    let tapped = TriggerEvent::new(vec![EventKind::Tapped]).with_object(Some(o(2)), Some(o(2)));
    assert_post_event(matcher(EventKind::Tapped), tapped);
    let activated =
        TriggerEvent::new(vec![EventKind::Activated]).with_object(Some(o(2)), Some(o(2)));
    assert_post_event(matcher(EventKind::Activated), activated);
    let drawn = TriggerEvent::new(vec![EventKind::Drawn]).with_player(p(1));
    assert_post_event(matcher(EventKind::Drawn), drawn);
}

/// The expected category of `kind` with optional from/to zone filters (the brief's table).
fn expected(kind: EventKind, from: Option<Zone>, to: Option<Zone>) -> Option<LookBackKind> {
    use LookBackKind as L;
    match kind {
        // CR 701.8a, CR 603.6c, CR 603.10a: destroyed is a battlefield-to-graveyard move.
        EventKind::LeavesBattlefield | EventKind::Dies | EventKind::Destroyed => {
            Some(L::LeavesBattlefield)
        }
        EventKind::Sacrificed => Some(L::Sacrificed),
        EventKind::LeavesGraveyard => Some(L::LeavesGraveyard),
        EventKind::ZoneChange => {
            if from == Some(Zone::Battlefield) {
                Some(L::LeavesBattlefield)
            } else if from == Some(Zone::Graveyard) {
                Some(L::LeavesGraveyard)
            } else if to == Some(Zone::Hand) || to == Some(Zone::Library) {
                Some(L::ToHandOrLibrary)
            } else {
                None
            }
        }
        EventKind::PutIntoGraveyard => {
            (from == Some(Zone::Battlefield)).then_some(L::LeavesBattlefield)
        }
        EventKind::Exiled => match from {
            Some(Zone::Battlefield) => Some(L::LeavesBattlefield),
            Some(Zone::Graveyard) => Some(L::LeavesGraveyard),
            _ => None,
        },
        EventKind::ReturnedToHand => match from {
            Some(Zone::Battlefield) => Some(L::LeavesBattlefield),
            Some(Zone::Graveyard) => Some(L::LeavesGraveyard),
            _ => Some(L::ToHandOrLibrary),
        },
        EventKind::PhasedOut => Some(L::PhasedOut),
        EventKind::Unattached => Some(L::Unattached),
        EventKind::ControlChanged => Some(L::ControlLost),
        EventKind::Countered => Some(L::Countered),
        EventKind::PlayerLost => Some(L::PlayerLost),
        EventKind::Traveled => Some(L::Traveled),
        _ => None,
    }
}

// REQ-EVENT-002: CR 603.10a-g, the whole derivation table over every kind and every from/to
// zone filter (and their absence); a non-zone filter value is not a zone.
#[test]
fn req_event_002_cr_603_10_look_back_table_exhaustive() {
    let zones: Vec<Option<Zone>> = std::iter::once(None)
        .chain(Zone::ALL.iter().copied().map(Some))
        .collect();
    for &kind in EventKind::ALL {
        for &from in &zones {
            for &to in &zones {
                let mut m = matcher(kind);
                if let Some(z) = from {
                    m = with_filter(m, "from", FilterValue::Zone(z));
                }
                if let Some(z) = to {
                    m = with_filter(m, "to", FilterValue::Zone(z));
                }
                assert_eq!(
                    look_back_kind(&m),
                    expected(kind, from, to),
                    "{kind:?} {from:?} {to:?}"
                );
            }
        }
        // A from filter that is not a Zone value counts as absent.
        let m = with_filter(matcher(kind), "from", FilterValue::name("x").unwrap());
        assert_eq!(look_back_kind(&m), expected(kind, None, None));
    }
    // CR 701.8a, CR 603.10a: DESTROYED looks back as a leaves-the-battlefield ability.
    assert_eq!(
        look_back_kind(&matcher(EventKind::Destroyed)),
        Some(LookBackKind::LeavesBattlefield)
    );
    // Explicit negatives named by SRS 8.2 / the brief.
    for kind in [
        EventKind::Enters,
        EventKind::Drawn,
        EventKind::Discarded,
        EventKind::Milled,
        EventKind::Cycled,
        EventKind::Cast,
        EventKind::Tapped,
        EventKind::Untapped,
        EventKind::Attached,
        EventKind::Activated,
        EventKind::DamageDealt,
        EventKind::LifeGained,
        EventKind::LifeLost,
        EventKind::CountersPut,
        EventKind::CountersRemoved,
    ] {
        assert_eq!(look_back_kind(&matcher(kind)), None, "{kind:?}");
    }
}

// REQ-EVENT-002: SRS 8.2 the look-back category does not depend on subject, bind or batch.
#[test]
fn req_event_002_look_back_ignores_subject_bind_batch() {
    for &kind in EventKind::ALL {
        let plain = matcher(kind);
        let mut decorated = with_subject(
            with_batch(
                with_bind(matcher(kind), "object", "x"),
                DslEventBatch::OneOrMore,
            ),
            EventSubject::Object(creature_sel()),
        );
        assert_eq!(look_back_kind(&plain), look_back_kind(&decorated));
        decorated.subject = Some(EventSubject::Players(PlayerGroup::AllPlayers));
        decorated.batch = Some(DslEventBatch::Each);
        assert_eq!(look_back_kind(&plain), look_back_kind(&decorated));
    }
}

// REQ-EVENT-002: LookBackKind::rule names CR 603.10a for the four zone-change categories and
// 603.10b-g for the rest.
#[test]
fn req_event_002_look_back_rule_numbers() {
    use LookBackKind as L;
    let table = [
        (L::LeavesBattlefield, "603.10a"),
        (L::Sacrificed, "603.10a"),
        (L::LeavesGraveyard, "603.10a"),
        (L::ToHandOrLibrary, "603.10a"),
        (L::PhasedOut, "603.10b"),
        (L::Unattached, "603.10c"),
        (L::ControlLost, "603.10d"),
        (L::Countered, "603.10e"),
        (L::PlayerLost, "603.10f"),
        (L::Traveled, "603.10g"),
    ];
    for (k, r) in table {
        assert_eq!(k.rule(), r);
    }
}

// ---------------------------------------------------------------------------------------------
// Pre-event-only triggers (REQ-EVENT-002, CR 603.10a example)
// ---------------------------------------------------------------------------------------------

/// Three objects destroyed simultaneously: creatures 1 and 2, and the source 3.
fn destroy_all_batch() -> ExecutedBatch {
    batch_of(vec![
        zone_change_exec(
            1,
            11,
            ZoneId::Battlefield,
            ZoneId::Graveyard(p(1)),
            ZoneChangeCause::Destroy,
        ),
        zone_change_exec(
            2,
            12,
            ZoneId::Battlefield,
            ZoneId::Graveyard(p(2)),
            ZoneChangeCause::Destroy,
        ),
        zone_change_exec(
            3,
            13,
            ZoneId::Battlefield,
            ZoneId::Graveyard(p(1)),
            ZoneChangeCause::Destroy,
        ),
    ])
}

// REQ-EVENT-002: CR 603.10a example. A "whenever a creature dies" ability on a non-creature
// source triggers twice when it leaves at the same time as two creatures; the pre-event
// registration and pre-event characteristics are used. Bindings carry pre-event ids.
#[test]
fn req_event_002_cr_603_10a_example_triggers_once_per_dying_creature() {
    let events = events_from_batch(&destroy_all_batch());
    let m = with_bind(
        with_subject(
            matcher(EventKind::Dies),
            EventSubject::Object(creature_sel()),
        ),
        "object",
        "it",
    );
    // Pre-event: 1 and 2 are creatures; the source 3 has the ability. Post-event: the
    // ability no longer exists and nothing is a creature.
    let env = FakeEnv::new()
        .pre(reg(3, 1, "a1", m))
        .creature(StateView::PreEvent, 1)
        .creature(StateView::PreEvent, 2);
    let got = run(&env, &events);
    assert_eq!(got.len(), 2, "CR 603.10a: the ability triggers twice");
    assert_eq!(got[0].event_indices, vec![0]);
    assert_eq!(got[1].event_indices, vec![1]);
    for (t, id) in got.iter().zip([1, 2]) {
        assert_eq!(t.source, o(3));
        assert_eq!(t.look_back, Some(LookBackKind::LeavesBattlefield));
        assert_eq!(t.bindings.get("it"), Some(&EventField::Object(o(id))));
    }
}

// REQ-EVENT-002: CR 603.10a, the source sees itself die when it is a creature in the batch.
#[test]
fn req_event_002_cr_603_10a_source_sees_itself_die() {
    let events = events_from_batch(&destroy_all_batch());
    let m = with_subject(
        matcher(EventKind::Dies),
        EventSubject::Object(creature_sel()),
    );
    let env = FakeEnv::new()
        .pre(reg(3, 1, "a1", m))
        .creature(StateView::PreEvent, 1)
        .creature(StateView::PreEvent, 2)
        .creature(StateView::PreEvent, 3);
    let got = run(&env, &events);
    assert_eq!(got.len(), 3);
    assert_eq!(
        got.iter().map(|t| t.event_indices[0]).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    // "When this dies" with the SELF reference matches only the source's own event.
    let env = FakeEnv::new().pre(reg(
        3,
        1,
        "a2",
        with_subject(matcher(EventKind::Dies), EventSubject::Object(self_sel())),
    ));
    let got = run(&env, &events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![2]);
}

// REQ-EVENT-002: a trigger that would only see the object pre-event triggers only under
// look-back (CR 603.10, CR 603.10a). The same selector under ENTERS or a non-look-back
// matcher does not trigger, because the object matches only in the pre-event view.
#[test]
fn req_event_002_pre_event_only_object_triggers_only_under_look_back() {
    let events = events_from_batch(&destroy_all_batch());
    let sel = EventSubject::Object(creature_sel());
    let env_for = |m: EventMatcher| {
        FakeEnv::new()
            .both(reg(9, 1, "a1", m))
            .creature(StateView::PreEvent, 1)
            .creature(StateView::PreEvent, 2)
    };
    let dies = with_subject(matcher(EventKind::Dies), sel.clone());
    assert_eq!(run(&env_for(dies), &events).len(), 2);
    // Non-look-back zone change to the graveyard ("from anywhere"): post-event, no creature.
    let to_gy = with_filter(
        with_subject(matcher(EventKind::ZoneChange), sel.clone()),
        "to",
        FilterValue::Zone(Zone::Graveyard),
    );
    assert_eq!(look_back_kind(&to_gy), None);
    assert!(run(&env_for(to_gy), &events).is_empty());
    let put = with_subject(matcher(EventKind::PutIntoGraveyard), sel.clone());
    assert!(run(&env_for(put), &events).is_empty());
    // ENTERS: post-event; the same objects entering would need to be creatures post-event.
    let enters_events = vec![zone_event(
        vec![EventKind::ZoneChange, EventKind::Enters],
        1,
        21,
        Zone::Graveyard,
        Zone::Battlefield,
    )];
    let enters = with_subject(matcher(EventKind::Enters), sel);
    assert!(run(&env_for(enters.clone()), &enters_events).is_empty());
    // CR 603.6a: post-event characteristics: the newcomer is a creature post-event.
    let env = env_for(enters).creature(StateView::PostEvent, 21);
    let got = run(&env, &enters_events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].look_back, None);
}

// ---------------------------------------------------------------------------------------------
// Registrations and views (REQ-EVENT-002, CR 603.10)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.10, look-back matchers use only pre-event registrations, normal
// matchers only post-event registrations; each view is queried at most once per call.
#[test]
fn req_event_002_registrations_per_view() {
    let ev = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::LeavesBattlefield,
            EventKind::PutIntoGraveyard,
        ],
        1,
        11,
        Zone::Battlefield,
        Zone::Graveyard,
    );
    let ltb = matcher(EventKind::LeavesBattlefield);
    let gy = matcher(EventKind::PutIntoGraveyard);
    // An ability that exists only pre-event: only its look-back matcher triggers.
    let env = FakeEnv::new()
        .pre(reg(5, 1, "ltb", ltb.clone()))
        .pre(reg(5, 1, "gy", gy.clone()));
    let got = run(&env, std::slice::from_ref(&ev));
    assert_eq!(
        got.iter()
            .map(|t| t.ability_id.as_str())
            .collect::<Vec<_>>(),
        vec!["ltb"]
    );
    // An ability that exists only post-event: only its normal matcher triggers.
    let env = FakeEnv::new()
        .post(reg(6, 1, "ltb", ltb))
        .post(reg(6, 1, "gy", gy));
    let got = run(&env, std::slice::from_ref(&ev));
    assert_eq!(
        got.iter()
            .map(|t| t.ability_id.as_str())
            .collect::<Vec<_>>(),
        vec!["gy"]
    );
    let queries = env.queries.borrow().clone();
    assert_eq!(
        queries
            .iter()
            .filter(|v| **v == StateView::PreEvent)
            .count(),
        1
    );
    assert_eq!(
        queries
            .iter()
            .filter(|v| **v == StateView::PostEvent)
            .count(),
        1
    );
}

// REQ-EVENT-002: non-event triggers (PHASE_STEP, STATE) are ignored; an empty event list gives
// no trigger; the controller comes from the registration.
#[test]
fn req_event_002_non_event_triggers_and_empty_input() {
    let phase = TriggerRegistration {
        source: o(1),
        controller: p(1),
        ability: ability(
            "ps",
            Trigger::PhaseStep {
                step: StepId::Upkeep,
                whose: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            },
        ),
    };
    let state = TriggerRegistration {
        source: o(1),
        controller: p(1),
        ability: ability("st", Trigger::State(PredicateAST::IsCreature)),
    };
    let ev = TriggerEvent::new(EventKind::ALL.to_vec())
        .with_object(Some(o(1)), Some(o(1)))
        .with_player(p(1));
    let env =
        FakeEnv::new()
            .both(phase)
            .both(state)
            .both(reg(2, 2, "ev", matcher(EventKind::Tapped)));
    let got = run(&env, &[ev]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].ability_id, "ev");
    assert_eq!(got[0].controller, p(2));
    assert!(run(&env, &[]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Subject and filters (REQ-EVENT-002, CR 603.2)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.2, object subjects need an object in the view; player subjects need a
// subject player in the group.
#[test]
fn req_event_002_subject_matching() {
    let obj_m = with_subject(
        matcher(EventKind::Drawn),
        EventSubject::Object(creature_sel()),
    );
    let ply_m = with_subject(
        matcher(EventKind::Drawn),
        EventSubject::Players(PlayerGroup::AllPlayers),
    );
    let drawn = TriggerEvent::new(vec![EventKind::Drawn]).with_player(p(1));
    // An object subject on an event with no object: no match.
    let env = FakeEnv::new()
        .post(reg(1, 1, "a1", obj_m))
        .creature(StateView::PostEvent, 1);
    assert!(run(&env, std::slice::from_ref(&drawn)).is_empty());
    // A player subject: the player must match.
    let mut env = FakeEnv::new().post(reg(1, 1, "a1", ply_m.clone()));
    assert!(run(&env, std::slice::from_ref(&drawn)).is_empty());
    env.players.insert((StateView::PostEvent, p(1)));
    assert_eq!(run(&env, std::slice::from_ref(&drawn)).len(), 1);
    // A player subject on an event without a subject player: no match.
    let no_player = TriggerEvent::new(vec![EventKind::Drawn]);
    assert!(run(&env, &[no_player]).is_empty());
    // Players are checked in the view of the matcher: a pre-event player set does not count.
    let mut env = FakeEnv::new().post(reg(1, 1, "a1", ply_m));
    env.players.insert((StateView::PreEvent, p(1)));
    assert!(run(&env, &[drawn]).is_empty());
    // An object subject uses the post-event id in the post-event view.
    let tapped = TriggerEvent::new(vec![EventKind::Tapped]).with_object(Some(o(4)), Some(o(5)));
    let m = with_subject(
        matcher(EventKind::Tapped),
        EventSubject::Object(creature_sel()),
    );
    let env = FakeEnv::new()
        .post(reg(1, 1, "a1", m.clone()))
        .creature(StateView::PostEvent, 4);
    assert!(run(&env, std::slice::from_ref(&tapped)).is_empty());
    let env = FakeEnv::new()
        .post(reg(1, 1, "a1", m))
        .creature(StateView::PostEvent, 5);
    assert_eq!(run(&env, &[tapped]).len(), 1);
}

// REQ-EVENT-002. CR 603.10a, 700.4. Leaving without dying uses
// the actual destination and looks back at the original battlefield.
#[test]
fn req_event_002_departure_without_dying() {
    let leave = EventKind::LeavesBattlefield;
    let filter = with_filter(matcher(leave), "withoutDying", FilterValue::Bool(true));
    let env = FakeEnv::new().pre(reg(9, 1, "a1", filter));
    let events = [
        zone_event(
            vec![leave, EventKind::Dies],
            1,
            11,
            Zone::Battlefield,
            Zone::Graveyard,
        ),
        zone_event(vec![leave], 2, 12, Zone::Battlefield, Zone::Exile),
        zone_event(vec![leave], 3, 13, Zone::Battlefield, Zone::Hand),
        TriggerEvent::new(vec![leave]).with_object(Some(o(4)), Some(o(14))),
    ];
    let groups = run(&env, &events);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].event_indices, [1]);
    assert_eq!(groups[1].event_indices, [2]);
}

// REQ-EVENT-002: CR 603.2, filters: ANY always matches (even a missing field); Bool, Int, Zone
// and Name need an equal plain value; a predicate goes to the env with the field.
#[test]
fn req_event_002_filters() {
    let dmg = TriggerEvent::new(vec![EventKind::DamageDealt])
        .with_object(Some(o(1)), Some(o(1)))
        .with_field("combat", EventField::Value(FilterValue::Bool(true)))
        .with_field("amount", int_val(3))
        .with_field("recipient", EventField::Player(p(2)))
        .with_field("zone", zone_val(Zone::Battlefield))
        .with_field(
            "kind",
            EventField::Value(FilterValue::name("charge").unwrap()),
        );
    let check = |key: &str, v: FilterValue| -> bool {
        let m = with_filter(matcher(EventKind::DamageDealt), key, v);
        !run(
            &FakeEnv::new().post(reg(9, 1, "a1", m)),
            std::slice::from_ref(&dmg),
        )
        .is_empty()
    };
    assert!(check("combat", FilterValue::Bool(true)));
    assert!(!check("combat", FilterValue::Bool(false)));
    assert!(check("amount", FilterValue::Int(3)));
    assert!(!check("amount", FilterValue::Int(2)));
    assert!(check("zone", FilterValue::Zone(Zone::Battlefield)));
    assert!(!check("zone", FilterValue::Zone(Zone::Exile)));
    assert!(check("kind", FilterValue::name("charge").unwrap()));
    assert!(!check("kind", FilterValue::name("other").unwrap()));
    assert!(check("missing", FilterValue::Any));
    assert!(check("combat", FilterValue::Any));
    assert!(!check("missing", FilterValue::Bool(true)));
    // A plain filter never equals a non-Value field.
    assert!(!check("recipient", FilterValue::Int(2)));
    // A type mismatch does not match.
    assert!(!check("amount", FilterValue::Bool(true)));
    // Predicate: the fake holds iff the field is a player.
    assert!(check(
        "recipient",
        FilterValue::Predicate(PredicateAST::IsPlayer)
    ));
    assert!(!check(
        "amount",
        FilterValue::Predicate(PredicateAST::IsPlayer)
    ));
    assert!(!check(
        "missing",
        FilterValue::Predicate(PredicateAST::IsPlayer)
    ));
    // All filters must hold.
    let m = with_filter(
        with_filter(
            matcher(EventKind::DamageDealt),
            "combat",
            FilterValue::Bool(true),
        ),
        "amount",
        FilterValue::Int(4),
    );
    assert!(run(&FakeEnv::new().post(reg(9, 1, "a1", m)), &[dmg]).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Batching (REQ-EVENT-002, CR 603.2c)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.2c, EACH (and an absent batch) triggers once per matching event;
// ONE_OR_MORE once per batch with every matching index, emitted at its first index.
#[test]
fn req_event_002_cr_603_2c_each_vs_one_or_more() {
    let tap =
        |n: u64| TriggerEvent::new(vec![EventKind::Tapped]).with_object(Some(o(n)), Some(o(n)));
    let draw = TriggerEvent::new(vec![EventKind::Drawn]).with_player(p(1));
    let events = vec![draw, tap(1), tap(2), tap(3)];
    let sel = EventSubject::Object(creature_sel());
    let base = with_subject(matcher(EventKind::Tapped), sel);
    let env_for = |m: EventMatcher, id: &str, src: u64| {
        FakeEnv::new()
            .post(reg(src, 1, id, m))
            .creature(StateView::PostEvent, 2)
            .creature(StateView::PostEvent, 3)
    };
    for m in [base.clone(), with_batch(base.clone(), DslEventBatch::Each)] {
        let got = run(&env_for(m, "a1", 9), &events);
        assert_eq!(
            got.iter()
                .map(|t| t.event_indices.clone())
                .collect::<Vec<_>>(),
            vec![vec![2], vec![3]]
        );
    }
    let oom = with_bind(
        with_batch(base, DslEventBatch::OneOrMore),
        "object",
        "first",
    );
    let got = run(&env_for(oom.clone(), "a1", 9), &events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![2, 3]);
    // Bindings come from the first matching event.
    assert_eq!(
        got[0].bindings.get("first"),
        Some(&EventField::Object(o(2)))
    );
    // Ordering against an EACH trigger of a lower source on the later event.
    let env = env_for(oom, "a1", 9).post(reg(
        1,
        1,
        "b1",
        with_subject(matcher(EventKind::Tapped), EventSubject::Object(self_sel())),
    ));
    let got = run(&env, &events);
    assert_eq!(
        got.iter()
            .map(|t| (t.source, t.event_indices.clone()))
            .collect::<Vec<_>>(),
        vec![(o(1), vec![1]), (o(9), vec![2, 3])]
    );
}

fn by_player(m: EventMatcher) -> EventMatcher {
    EventMatcher {
        batch_by: Some(BatchBy::Player),
        ..with_batch(m, DslEventBatch::OneOrMore)
    }
}

fn milled(player: u64, pre: u64) -> TriggerEvent {
    zone_event(
        vec![EventKind::Milled],
        pre,
        pre + 100,
        Zone::Library,
        Zone::Graveyard,
    )
    .with_player(p(player))
    .with_field("card", EventField::Object(o(pre)))
}

// REQ-EVENT-002, CR 603.2c, CR 700.1: `batchBy: "PLAYER"` triggers once per affected player, in
// batch order, with that player's events, bindings and reserved player binding only; without it
// the batch is one triggering and has no such binding.
#[test]
fn req_event_002_cr_603_2c_batch_by_player_groups() {
    let events = [milled(3, 1), milled(3, 2), milled(1, 3), milled(1, 4)];
    let bound = |m| with_bind(with_bind(m, "card", "$cards"), "player", "$who");
    let env = FakeEnv::new().post(reg(
        9,
        1,
        "a1",
        by_player(bound(matcher(EventKind::Milled))),
    ));
    let got = run(&env, &events);
    assert_eq!(got.len(), 2);
    for (t, (player, indices, cards)) in got
        .iter()
        .zip([(3, vec![0, 1], [1, 2]), (1, vec![2, 3], [3, 4])])
    {
        assert_eq!(t.event_indices, indices);
        assert_eq!(
            t.bindings,
            BTreeMap::from([
                (
                    "$cards".to_owned(),
                    EventField::Objects(cards.map(o).to_vec())
                ),
                ("$who".to_owned(), EventField::Player(p(player))),
                (BATCH_PLAYER.to_owned(), EventField::Player(p(player))),
            ])
        );
    }
    let whole = with_batch(bound(matcher(EventKind::Milled)), DslEventBatch::OneOrMore);
    let got = run(&FakeEnv::new().post(reg(9, 1, "a1", whole)), &events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![0, 1, 2, 3]);
    assert!(!got[0].bindings.contains_key(BATCH_PLAYER));
}

// REQ-EVENT-002, CR 603.2c, CR 120.3a: a player's events need not be adjacent; damage counts for
// the player who was dealt it, and damage to a permanent affects no player.
#[test]
fn req_event_002_batch_by_directly_attacked_player() {
    let attack = |defender| {
        TriggerEvent::new(vec![EventKind::Attacks])
            .with_field("defender", EventField::Player(p(defender)))
    };
    let protected = TriggerEvent::new(vec![EventKind::Attacks])
        .with_field("defendingPlayer", EventField::Player(p(2)))
        .with_field("attackTarget", EventField::Object(o(5)));
    let events = [attack(2), protected, attack(1), attack(2)];
    let env = FakeEnv::new().post(reg(9, 1, "a1", by_player(matcher(EventKind::Attacks))));
    let groups: Vec<_> = run(&env, &events)
        .into_iter()
        .map(|t| t.event_indices)
        .collect();
    assert_eq!(groups, vec![vec![0, 3], vec![2]]);
}

// REQ-EVENT-002. CR 805.10. A shared declaration can have several
// attacking players and a player can attack several different defenders.
#[test]
fn req_event_002_batch_count_tracks_filtered_attack_groups() {
    let attack = |attacker, defender, object| {
        TriggerEvent::new(vec![EventKind::Attacks])
            .with_object(Some(o(object)), Some(o(object)))
            .with_field("attackingPlayer", EventField::Player(p(attacker)))
            .with_field("defender", EventField::Player(p(defender)))
    };
    let events = [
        attack(1, 3, 10),
        attack(2, 3, 20),
        TriggerEvent::new(vec![EventKind::Blocks]),
        attack(1, 4, 11),
    ];
    let mut grouped = by_player(matcher(EventKind::Attacks));
    grouped.batch_by = Some(BatchBy::AttackingPlayer);
    let env = FakeEnv::new().post(reg(
        9,
        1,
        "a1",
        with_bind(
            with_bind(grouped, "batchCount", "$eventAmount"),
            "objectAfter",
            "$batchCreatures",
        ),
    ));
    for _ in 0..2 {
        let got = run(&env, &events);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0].bindings["$batchCreatures"],
            EventField::Objects(vec![o(10), o(11)])
        );
        assert_eq!(
            got[1].bindings["$batchCreatures"],
            EventField::Object(o(20))
        );
        assert_eq!(got[0].event_indices, vec![0, 3]);
        assert_eq!(
            got[0].bindings["$eventAmount"],
            EventField::Value(FilterValue::Int(2))
        );
        assert_eq!(got[1].event_indices, vec![1]);
        assert_eq!(
            got[1].bindings["$eventAmount"],
            EventField::Value(FilterValue::Int(1))
        );
    }
    let ordinary = matcher(EventKind::Attacks);
    let env = FakeEnv::new().post(reg(9, 1, "a1", with_bind(ordinary, "batchCount", "$count")));
    assert!(
        run(&env, &events)
            .iter()
            .all(|t| !t.bindings.contains_key("$count"))
    );
}

#[test]
fn req_event_002_batch_by_attacking_player() {
    let attack = |attacker, defender| {
        TriggerEvent::new(vec![EventKind::Attacks])
            .with_field("attackingPlayer", EventField::Player(p(attacker)))
            .with_field("defender", EventField::Player(p(defender)))
    };
    let events = [attack(1, 3), attack(2, 3), attack(1, 4), attack(2, 4)];
    let mut matcher = by_player(matcher(EventKind::Attacks));
    matcher.batch_by = Some(BatchBy::AttackingPlayer);
    let env = FakeEnv::new().post(reg(
        9,
        1,
        "a1",
        with_bind(matcher, "attackingPlayer", "$actor"),
    ));
    let got = run(&env, &events);
    assert_eq!(got.len(), 2);
    for (group, (actor, indices)) in got.iter().zip([(1, [0, 2]), (2, [1, 3])]) {
        assert_eq!(group.event_indices, indices);
        assert_eq!(group.bindings["$actor"], EventField::Player(p(actor)));
        assert_eq!(group.bindings[BATCH_PLAYER], EventField::Player(p(actor)));
    }
}

// REQ-EVENT-002. Damage to a permanent has no affected player.
#[test]
fn req_event_002_batch_by_player_affected_player() {
    let hit = |recipient| {
        TriggerEvent::new(vec![EventKind::DamageDealt]).with_field("recipient", recipient)
    };
    let events = [
        hit(EventField::Object(o(5))),
        hit(EventField::Player(p(2))),
        hit(EventField::Player(p(1))),
        hit(EventField::Player(p(2))),
    ];
    let players: Vec<_> = events.iter().map(TriggerEvent::affected_player).collect();
    assert_eq!(players, vec![None, Some(p(2)), Some(p(1)), Some(p(2))]);
    let env = FakeEnv::new().post(reg(9, 1, "a1", by_player(matcher(EventKind::DamageDealt))));
    let indices = |events: &[TriggerEvent]| -> Vec<Vec<usize>> {
        run(&env, events)
            .into_iter()
            .map(|t| t.event_indices)
            .collect()
    };
    assert_eq!(indices(&events), vec![vec![1, 3], vec![2]]);
    assert!(indices(&events[..1]).is_empty());
}

// REQ-EVENT-002, REQ-CORE-001, CR 603.2h: the groups use a limit up in batch order.
#[test]
fn req_event_002_batch_by_player_limit_in_batch_order() {
    let events = [milled(2, 1), milled(3, 2), milled(1, 3)];
    let limit = |turn, game| {
        let r = reg(9, 1, "a1", by_player(matcher(EventKind::Milled)));
        run(&FakeEnv::new().post(limited(r, turn, game)), &events)
            .iter()
            .map(|t| t.bindings[BATCH_PLAYER].clone())
            .collect::<Vec<_>>()
    };
    let players = |ids: &[u64]| -> Vec<EventField> {
        ids.iter().map(|&n| EventField::Player(p(n))).collect()
    };
    assert_eq!(limit(None, None), players(&[2, 3, 1]));
    assert_eq!(limit(Some(1), None), players(&[2]));
    assert_eq!(limit(None, Some(2)), players(&[2, 3]));
}

// REQ-EVENT-002, CR 603.7b: the groups are the occurrences a one-shot delayed trigger's
// controller chooses between; with a duration it triggers once per group. The group's player
// comes from the event.
#[test]
fn req_event_002_cr_603_7b_batch_by_player_delayed() {
    let events = [milled(2, 1), milled(1, 2), milled(1, 3)];
    let ability = ability("d", Trigger::Event(by_player(matcher(EventKind::Milled))));
    for one_shot in [true, false] {
        let mut delayed = DelayedTriggers::new();
        let captured = BTreeMap::from([("$held".to_owned(), EventField::Object(o(7)))]);
        delayed.register(o(9), p(1), ability.clone(), captured, one_shot);
        let mut env = FakeEnv::new();
        for r in delayed.registrations() {
            env = env.post(r);
        }
        let waiting = run(&env, &events);
        let got = delayed.take_triggered(&env, 1, &waiting);
        let players: Vec<Vec<EventField>> = got
            .iter()
            .map(|t| {
                std::iter::once(&t.bindings)
                    .chain(&t.occurrences)
                    .map(|b| b[BATCH_PLAYER].clone())
                    .collect()
            })
            .collect();
        let (two, one) = (EventField::Player(p(2)), EventField::Player(p(1)));
        if one_shot {
            assert_eq!(players, vec![vec![two, one]]);
        } else {
            assert_eq!(players, vec![vec![two], vec![one]]);
        }
        assert_eq!(delayed.is_empty(), one_shot);
    }
}

// REQ-EVENT-002: output is ordered by (first event index, source, ability id).
#[test]
fn req_event_002_output_order() {
    let ev =
        |n: u64| TriggerEvent::new(vec![EventKind::Tapped]).with_object(Some(o(n)), Some(o(n)));
    let env = FakeEnv::new()
        .post(reg(7, 1, "b", matcher(EventKind::Tapped)))
        .post(reg(7, 1, "a", matcher(EventKind::Tapped)))
        .post(reg(3, 2, "z", matcher(EventKind::Tapped)));
    let got = run(&env, &[ev(1), ev(2)]);
    let order: Vec<(usize, ObjectId, String)> = got
        .iter()
        .map(|t| (t.event_indices[0], t.source, t.ability_id.clone()))
        .collect();
    assert_eq!(
        order,
        vec![
            (0, o(3), "z".to_owned()),
            (0, o(7), "a".to_owned()),
            (0, o(7), "b".to_owned()),
            (1, o(3), "z".to_owned()),
            (1, o(7), "a".to_owned()),
            (1, o(7), "b".to_owned()),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Bindings (REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: `object` binds the pre-event id under look-back (CR 603.10a) and the
// post-event id otherwise; `player` the subject player; plain fields by name; absent fields are
// not bound.
#[test]
fn req_event_002_bindings() {
    let ev = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::LeavesBattlefield,
            EventKind::PutIntoGraveyard,
        ],
        1,
        11,
        Zone::Battlefield,
        Zone::Graveyard,
    )
    .with_player(p(2));
    let bind_all = |m: EventMatcher| {
        let m = with_bind(m, "object", "obj");
        let m = with_bind(m, "player", "who");
        let m = with_bind(m, "to", "dest");
        with_bind(m, "nosuch", "none")
    };
    let env = FakeEnv::new()
        .both(reg(
            5,
            1,
            "lb",
            bind_all(matcher(EventKind::LeavesBattlefield)),
        ))
        .both(reg(
            5,
            1,
            "pg",
            bind_all(matcher(EventKind::PutIntoGraveyard)),
        ));
    let got = run(&env, &[ev]);
    assert_eq!(got.len(), 2);
    let lb = got.iter().find(|t| t.ability_id == "lb").unwrap();
    let pg = got.iter().find(|t| t.ability_id == "pg").unwrap();
    assert_eq!(lb.bindings.get("obj"), Some(&EventField::Object(o(1))));
    assert_eq!(pg.bindings.get("obj"), Some(&EventField::Object(o(11))));
    for t in [lb, pg] {
        assert_eq!(t.bindings.get("who"), Some(&EventField::Player(p(2))));
        assert_eq!(t.bindings.get("dest"), Some(&zone_val(Zone::Graveyard)));
        assert!(!t.bindings.contains_key("none"));
        assert_eq!(t.bindings.len(), 3);
    }
    // No subject player and no object: `player` and `object` stay unbound.
    let bare = TriggerEvent::new(vec![EventKind::Tapped]);
    let env = FakeEnv::new().post(reg(5, 1, "t", bind_all(matcher(EventKind::Tapped))));
    assert!(run(&env, &[bare])[0].bindings.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Intervening-if (REQ-EVENT-002, CR 603.4)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.4, a false intervening-if condition at trigger time means no trigger
// and no limit consumed; a true one triggers, and the condition sees the bindings and the
// matcher's view.
#[test]
fn req_event_002_cr_603_4_intervening_if() {
    let ev = zone_event(
        vec![EventKind::ZoneChange, EventKind::LeavesBattlefield],
        1,
        11,
        Zone::Battlefield,
        Zone::Exile,
    );
    let m = with_bind(matcher(EventKind::LeavesBattlefield), "object", "it");
    let r = limited(conditional(reg(5, 1, "a1", m)), Some(1), None);
    let mut env = FakeEnv::new().pre(r);
    env.condition = false;
    let mut memory = MemoryTable::new();
    assert!(detect(&env, &mut memory, 1, std::slice::from_ref(&ev)).is_empty());
    assert!(memory.get(o(5)).is_none(), "no limit consumed");
    {
        let seen = env.conditions_seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, StateView::PreEvent);
        assert_eq!(seen[0].1.get("it"), Some(&EventField::Object(o(1))));
    }
    env.condition = true;
    let got = detect(&env, &mut memory, 1, std::slice::from_ref(&ev));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].bindings.get("it"), Some(&EventField::Object(o(1))));
    // A matcher without intervening-if never asks.
    let env = FakeEnv::new().pre(reg(5, 1, "a1", matcher(EventKind::LeavesBattlefield)));
    assert_eq!(run(&env, &[ev]).len(), 1);
    assert!(env.conditions_seen.borrow().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Limits (REQ-EVENT-002, SRS 8.2 item 8, CR 603.2h)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: SRS 8.2 item 8 / CR 603.2h, perTurn=1: only the first event of a batch
// triggers, a later batch in the same turn does not, the next turn triggers again.
#[test]
fn req_event_002_per_turn_limit() {
    let tap =
        |n: u64| TriggerEvent::new(vec![EventKind::Tapped]).with_object(Some(o(n)), Some(o(n)));
    let env = FakeEnv::new().post(limited(
        reg(5, 1, "a1", matcher(EventKind::Tapped)),
        Some(1),
        None,
    ));
    let mut memory = MemoryTable::new();
    let got = detect(&env, &mut memory, 3, &[tap(1), tap(2)]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![0]);
    assert!(detect(&env, &mut memory, 3, &[tap(1)]).is_empty());
    assert_eq!(detect(&env, &mut memory, 4, &[tap(1), tap(2)]).len(), 1);
    // The key scheme recorded in DECISIONS.md.
    let mem = memory.get(o(5)).unwrap();
    assert_eq!(
        mem.choice("trigger.limit.turn:a1"),
        Some(&ChoiceValue::Number(4))
    );
    assert_eq!(
        mem.choice("trigger.limit.turn_count:a1"),
        Some(&ChoiceValue::Number(1))
    );
    assert_eq!(
        mem.choice("trigger.limit.game_count:a1"),
        Some(&ChoiceValue::Number(2))
    );
    // Per ability instance: another ability on the same source and the same ability id on
    // another source are independent.
    let env = FakeEnv::new()
        .post(limited(
            reg(5, 1, "a2", matcher(EventKind::Tapped)),
            Some(1),
            None,
        ))
        .post(limited(
            reg(6, 1, "a1", matcher(EventKind::Tapped)),
            Some(1),
            None,
        ));
    assert_eq!(detect(&env, &mut memory, 4, &[tap(1)]).len(), 2);
}

// REQ-EVENT-002: SRS 8.2 item 8, perGame counts every triggering; perTurn and perGame together
// both have to allow it.
#[test]
fn req_event_002_per_game_limit() {
    let tap = TriggerEvent::new(vec![EventKind::Tapped]);
    let env = FakeEnv::new().post(limited(
        reg(5, 1, "a1", matcher(EventKind::Tapped)),
        None,
        Some(2),
    ));
    let mut memory = MemoryTable::new();
    let got = detect(
        &env,
        &mut memory,
        1,
        &[tap.clone(), tap.clone(), tap.clone()],
    );
    assert_eq!(got.len(), 2);
    assert!(detect(&env, &mut memory, 2, std::slice::from_ref(&tap)).is_empty());
    let env = FakeEnv::new().post(limited(
        reg(6, 1, "a1", matcher(EventKind::Tapped)),
        Some(1),
        Some(2),
    ));
    let mut memory = MemoryTable::new();
    assert_eq!(
        detect(&env, &mut memory, 1, &[tap.clone(), tap.clone()]).len(),
        1
    );
    assert_eq!(
        detect(&env, &mut memory, 2, std::slice::from_ref(&tap)).len(),
        1
    );
    assert!(detect(&env, &mut memory, 3, std::slice::from_ref(&tap)).is_empty());
    // A non-number value under a key counts as zero (defensive).
    let mut memory = MemoryTable::new();
    memory
        .get_mut_or_default(o(6))
        .set_choice("trigger.limit.game_count:a1", ChoiceValue::Mode(9));
    assert_eq!(
        detect(&env, &mut memory, 1, std::slice::from_ref(&tap)).len(),
        1
    );
    // ONE_OR_MORE consumes one use per batch.
    let oom = with_batch(matcher(EventKind::Tapped), DslEventBatch::OneOrMore);
    let env = FakeEnv::new().post(limited(reg(7, 1, "a1", oom), Some(1), None));
    let mut memory = MemoryTable::new();
    assert_eq!(detect(&env, &mut memory, 1, &[tap.clone(), tap]).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Determinism (REQ-EVENT-002, REQ-CORE-001)
// ---------------------------------------------------------------------------------------------

/// Every permutation of `items`.
fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, head.clone());
            out.push(tail);
        }
    }
    out
}

// REQ-EVENT-002, REQ-CORE-001: the same input gives identical output and Memory, and the order
// in which the env lists registrations does not matter.
#[test]
fn req_event_002_determinism_and_registration_order_independence() {
    let events = events_from_batch(&destroy_all_batch());
    let regs = vec![
        limited(
            reg(
                3,
                1,
                "a1",
                with_subject(
                    matcher(EventKind::Dies),
                    EventSubject::Object(creature_sel()),
                ),
            ),
            Some(1),
            None,
        ),
        reg(
            9,
            2,
            "a1",
            with_batch(
                matcher(EventKind::PutIntoGraveyard),
                DslEventBatch::OneOrMore,
            ),
        ),
        reg(
            2,
            2,
            "b1",
            with_bind(matcher(EventKind::LeavesBattlefield), "object", "x"),
        ),
        reg(2, 2, "a9", matcher(EventKind::Destroyed)),
    ];
    let reference = {
        let mut env = FakeEnv::new()
            .creature(StateView::PreEvent, 1)
            .creature(StateView::PreEvent, 2);
        env.pre = regs.clone();
        env.post = regs.clone();
        let mut memory = MemoryTable::new();
        (detect(&env, &mut memory, 1, &events), memory)
    };
    assert!(reference.0.len() > 4);
    for perm in permutations(&regs) {
        let mut env = FakeEnv::new()
            .creature(StateView::PreEvent, 1)
            .creature(StateView::PreEvent, 2);
        env.pre = perm.clone();
        let mut rev = perm;
        rev.reverse();
        env.post = rev;
        let mut memory = MemoryTable::new();
        let got = detect(&env, &mut memory, 1, &events);
        assert_eq!(got, reference.0);
        assert_eq!(memory, reference.1);
    }
}

// REQ-EVENT-002, R12: detect and events_from_batch do not panic on arbitrary bounded
// pseudo-random inputs (deterministic LCG), and detect stays deterministic on them.
#[test]
fn req_event_002_no_panic_on_bounded_random_inputs() {
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    let kinds = EventKind::ALL;
    for _ in 0..200 {
        let mut events = Vec::new();
        for _ in 0..(next() % 5) {
            let mut ev = TriggerEvent::new(
                (0..next() % 4)
                    .map(|_| kinds[(next() as usize) % kinds.len()])
                    .collect(),
            );
            if next() % 2 == 0 {
                ev = ev.with_object(Some(o(next() % 4)), Some(o(next() % 4)));
            }
            if next() % 2 == 0 {
                ev = ev.with_player(p(next() % 3));
            }
            if next() % 2 == 0 {
                ev = ev.with_field(
                    "from",
                    zone_val(Zone::ALL[(next() as usize) % Zone::ALL.len()]),
                );
            }
            events.push(ev);
        }
        let mut env = FakeEnv::new();
        for i in 0..(next() % 4) {
            let mut m = matcher(kinds[(next() as usize) % kinds.len()]);
            if next() % 2 == 0 {
                m = with_filter(
                    m,
                    "from",
                    FilterValue::Zone(Zone::ALL[(next() as usize) % Zone::ALL.len()]),
                );
            }
            if next() % 2 == 0 {
                m = with_batch(m, DslEventBatch::OneOrMore);
            }
            if next() % 2 == 0 {
                m = with_subject(m, EventSubject::Object(creature_sel()));
            }
            let r = limited(
                reg(next() % 4, 1 + next() % 2, &format!("a{i}"), m),
                Some(1),
                None,
            );
            if next() % 2 == 0 {
                env.pre.push(r.clone());
            }
            env.post.push(r);
        }
        env.creatures.insert((StateView::PreEvent, o(next() % 4)));
        env.visible.insert(o(next() % 4));
        let a = detect(&env, &mut MemoryTable::new(), next(), &events);
        let again = detect(&env, &mut MemoryTable::new(), 0, &events);
        let again2 = detect(&env, &mut MemoryTable::new(), 0, &events);
        assert_eq!(again, again2);
        for t in a {
            assert!(!t.event_indices.is_empty());
            assert!(t.event_indices.windows(2).all(|w| w[0] < w[1]));
            assert!(t.event_indices.iter().all(|&i| i < events.len()));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// TriggerEvent builders (REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: TriggerEvent::new leaves every other member empty; the builders set them.
#[test]
fn req_event_002_trigger_event_builders() {
    let e = TriggerEvent::new(vec![EventKind::Tapped]);
    assert_eq!(e.kinds, vec![EventKind::Tapped]);
    assert_eq!(
        (e.subject_pre, e.subject_post, e.subject_player),
        (None, None, None)
    );
    assert!(e.fields.is_empty());
    let e = e
        .with_object(Some(o(1)), Some(o(2)))
        .with_player(p(3))
        .with_field("amount", int_val(1))
        .with_field("amount", int_val(2));
    assert_eq!(
        (e.subject_pre, e.subject_post, e.subject_player),
        (Some(o(1)), Some(o(2)), Some(p(3)))
    );
    assert_eq!(e.fields.get("amount"), Some(&int_val(2)));
    assert_eq!(e.fields.len(), 1);
}

// ---------------------------------------------------------------------------------------------
// events_from_batch mapping, row by row (REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

fn one(e: ExecutedEvent) -> Vec<TriggerEvent> {
    events_from_batch(&batch_of(vec![e]))
}

// REQ-EVENT-002: zone changes map to ZONE_CHANGE plus every derived kind (CR 603.6a, 603.6c,
// 603.10a), with pre/post ids and from/to fields.
#[test]
fn req_event_002_mapping_zone_change_kinds() {
    use EventKind as K;
    let zid = |k: ZoneKind| ZoneId::of(k, p(1));
    let derived = |from: ZoneKind, to: ZoneKind| -> BTreeSet<EventKind> {
        use ZoneKind::*;
        let mut s = BTreeSet::from([K::ZoneChange]);
        if to == Battlefield && from != Battlefield {
            s.insert(K::Enters);
        }
        if from == Battlefield && to != Battlefield {
            s.insert(K::LeavesBattlefield);
        }
        if from == Battlefield && to == Graveyard {
            s.insert(K::Dies);
        }
        if to == Graveyard && from != Graveyard {
            s.insert(K::PutIntoGraveyard);
        }
        if from == Graveyard && to != Graveyard {
            s.insert(K::LeavesGraveyard);
        }
        if to == Exile && from != Exile {
            s.insert(K::Exiled);
        }
        if to == Hand && matches!(from, Battlefield | Graveyard | Exile | Stack | Command) {
            s.insert(K::ReturnedToHand);
        }
        // CR 400.8, CR 406.7: an exiled object exiled again is only EXILED (no zone change).
        if from == Exile && to == Exile {
            s = BTreeSet::from([K::Exiled]);
        }
        s
    };
    let dsl = |k: ZoneKind| match k {
        ZoneKind::Library => Zone::Library,
        ZoneKind::Hand => Zone::Hand,
        ZoneKind::Battlefield => Zone::Battlefield,
        ZoneKind::Graveyard => Zone::Graveyard,
        ZoneKind::Stack => Zone::Stack,
        ZoneKind::Exile => Zone::Exile,
        ZoneKind::Command => Zone::Command,
    };
    for from in ZoneKind::ALL {
        for to in ZoneKind::ALL {
            let got = one(zone_change_exec(
                1,
                2,
                zid(from),
                zid(to),
                ZoneChangeCause::Other,
            ));
            assert_eq!(got.len(), 1);
            let e = &got[0];
            assert_eq!(kinds_set(e), derived(from, to), "{from:?} -> {to:?}");
            assert_eq!((e.subject_pre, e.subject_post), (Some(o(1)), Some(o(2))));
            assert_eq!(e.subject_player, None);
            assert_eq!(e.fields.get("from"), Some(&zone_val(dsl(from))));
            assert_eq!(e.fields.get("to"), Some(&zone_val(dsl(to))));
            assert_eq!(e.fields.len(), 2);
            // CR 400.7: the same object repositioned in its zone (same id) is no event; exile
            // and the command zone always give a new id (CR 400.8, CR 400.10).
            if from == to && !matches!(from, ZoneKind::Exile | ZoneKind::Command) {
                for cause in [
                    ZoneChangeCause::Other,
                    ZoneChangeCause::Sacrifice,
                    ZoneChangeCause::Destroy,
                    ZoneChangeCause::Mill,
                ] {
                    let same = one(zone_change_exec(1, 1, zid(from), zid(to), cause));
                    assert!(same.is_empty(), "{from:?} reposition {cause:?}");
                }
            }
        }
    }
    // By cause.
    for (cause, kind) in [
        (ZoneChangeCause::Sacrifice, Some(K::Sacrificed)),
        (ZoneChangeCause::Destroy, Some(K::Destroyed)),
        // CR 701.8b (#209 FP-155): destruction by the CR 704.5g / CR 704.5h SBA.
        (ZoneChangeCause::StateBasedDestroy, Some(K::Destroyed)),
        (ZoneChangeCause::Discard, Some(K::Discarded)),
        (ZoneChangeCause::Mill, Some(K::Milled)),
        (ZoneChangeCause::CounterSpell, Some(K::Countered)),
        (ZoneChangeCause::Exile, None),
        (ZoneChangeCause::StateBasedAction, None),
        (ZoneChangeCause::Other, None),
    ] {
        let e = one(zone_change_exec(
            1,
            2,
            ZoneId::Battlefield,
            ZoneId::Graveyard(p(1)),
            cause,
        ))
        .remove(0);
        let mut want = derived(ZoneKind::Battlefield, ZoneKind::Graveyard);
        want.extend(kind);
        assert_eq!(kinds_set(&e), want, "{cause:?}");
    }
    // A zone-change event whose outcome is not a zone change produces nothing.
    assert!(
        one(executed(
            GameEvent::ZoneChange {
                object: o(1),
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            },
            Outcome::Applied,
        ))
        .is_empty()
    );
}

// REQ-EVENT-002: Draw, Damage and LifeChange rows.
#[test]
fn req_event_002_mapping_draw_damage_life() {
    let draw = one(executed(GameEvent::Draw { player: p(2) }, Outcome::Applied)).remove(0);
    assert_eq!(
        draw,
        TriggerEvent::new(vec![EventKind::Drawn]).with_player(p(2))
    );
    // CR 120.3a: damage to a player is two occurrences (damage, then life loss); damage to an
    // object only one (CR 120.3e is no life loss).
    for (target, recipient, count) in [
        (DamageTarget::Player(p(2)), EventField::Player(p(2)), 2),
        (DamageTarget::Object(o(4)), EventField::Object(o(4)), 1),
    ] {
        let mut all = one(executed(
            GameEvent::Damage {
                source: Some(o(3)),
                source_controller: Some(p(1)),
                target,
                amount: 5,
                combat: true,
            },
            Outcome::Applied,
        ));
        assert_eq!(all.len(), count);
        let e = all.remove(0);
        let want = TriggerEvent::new(vec![EventKind::DamageDealt])
            .with_object(Some(o(3)), Some(o(3)))
            .with_field("combat", EventField::Value(FilterValue::Bool(true)))
            .with_field("amount", int_val(5))
            .with_field("damageController", EventField::Player(p(1)))
            .with_field("recipient", recipient);
        assert_eq!(e, want);
    }
    let sourceless = one(executed(
        GameEvent::Damage {
            source: None,
            source_controller: None,
            target: DamageTarget::Player(p(1)),
            amount: 1,
            combat: false,
        },
        Outcome::Applied,
    ))
    .remove(0);
    assert_eq!(
        (sourceless.subject_pre, sourceless.subject_post),
        (None, None)
    );
    assert!(!sourceless.fields.contains_key("damageController"));
    // CR 120.8: a zero-damage event (never logged by the executor) is no life loss.
    let zero = one(executed(
        GameEvent::Damage {
            source: Some(o(3)),
            source_controller: None,
            target: DamageTarget::Player(p(1)),
            amount: 0,
            combat: false,
        },
        Outcome::Applied,
    ));
    assert_eq!(zero.len(), 1);
    assert_eq!(zero[0].kinds, vec![EventKind::DamageDealt]);
    let life = |delta: i64| {
        one(executed(
            GameEvent::LifeChange {
                player: p(1),
                delta,
            },
            Outcome::Applied,
        ))
    };
    assert_eq!(
        life(3),
        vec![
            TriggerEvent::new(vec![EventKind::LifeGained])
                .with_player(p(1))
                .with_field("amount", int_val(3))
        ]
    );
    assert_eq!(
        life(-4),
        vec![
            TriggerEvent::new(vec![EventKind::LifeLost])
                .with_player(p(1))
                .with_field("amount", int_val(4))
        ]
    );
    assert!(life(0).is_empty());
    assert_eq!(
        life(i64::MIN)[0].fields.get("amount"),
        Some(&int_val(i64::MAX))
    );
}

// REQ-EVENT-002: counter rows: object and player targets, `kind` only when a valid filter name,
// removed amount from the outcome.
#[test]
fn req_event_002_mapping_counters() {
    let add = one(executed(
        GameEvent::AddCounters {
            target: CounterTarget::Object(o(4)),
            kind: "charge".to_owned(),
            amount: 2,
        },
        Outcome::Applied,
    ))
    .remove(0);
    assert_eq!(
        add,
        TriggerEvent::new(vec![EventKind::CountersPut])
            .with_object(Some(o(4)), Some(o(4)))
            .with_field("amount", int_val(2))
            .with_field(
                "kind",
                EventField::Value(FilterValue::name("charge").unwrap())
            )
    );
    let remove = one(executed(
        GameEvent::RemoveCounters {
            target: CounterTarget::Player(p(2)),
            kind: "poison".to_owned(),
            amount: 5,
        },
        Outcome::CountersRemoved { removed: 3 },
    ))
    .remove(0);
    assert_eq!(
        remove,
        TriggerEvent::new(vec![EventKind::CountersRemoved])
            .with_player(p(2))
            .with_field("amount", int_val(3))
            .with_field(
                "kind",
                EventField::Value(FilterValue::name("poison").unwrap())
            )
    );
    // A zone-named kind is kept as the zone the DSL decodes it to.
    for (name, zone) in [("GRAVEYARD", Zone::Graveyard), ("HAND", Zone::Hand)] {
        let e = one(executed(
            GameEvent::RemoveCounters {
                target: CounterTarget::Object(o(1)),
                kind: name.to_owned(),
                amount: 2,
            },
            Outcome::Applied,
        ))
        .remove(0);
        assert_eq!(e.fields.get("kind"), Some(&zone_val(zone)), "{name:?}");
    }
    // A kind that is neither a valid filter name nor a zone name ("ANY", empty) is not a
    // field; a mismatched outcome falls back to the event amount.
    for bad in ["ANY", ""] {
        let e = one(executed(
            GameEvent::RemoveCounters {
                target: CounterTarget::Object(o(1)),
                kind: bad.to_owned(),
                amount: 2,
            },
            Outcome::Applied,
        ))
        .remove(0);
        assert!(!e.fields.contains_key("kind"), "{bad:?}");
        assert_eq!(e.fields.get("amount"), Some(&int_val(2)));
    }
}

// REQ-EVENT-002: tap, untap, turn face up, token, attach and unattach rows; unmapped events
// produce nothing; output keeps batch order.
#[test]
fn req_event_002_mapping_remaining_rows() {
    let same =
        |kind: EventKind, n: u64| TriggerEvent::new(vec![kind]).with_object(Some(o(n)), Some(o(n)));
    let batch = batch_of(vec![
        executed(GameEvent::Tap { object: o(1) }, Outcome::Applied),
        executed(
            GameEvent::TurnBegins { player: p(1) },
            Outcome::TurnBegan { turn: 2 },
        ),
        executed(GameEvent::Untap { object: o(2) }, Outcome::Applied),
        executed(
            GameEvent::PhaseBegins {
                phase: Phase::Combat,
            },
            Outcome::Applied,
        ),
        executed(
            GameEvent::StepBegins { step: Step::Upkeep },
            Outcome::Applied,
        ),
        executed(GameEvent::TurnFaceUp { object: o(3) }, Outcome::Applied),
        executed(GameEvent::TurnFaceDown { object: o(3) }, Outcome::Applied),
        executed(
            GameEvent::BecomeCopy {
                object: o(3),
                copied: o(1),
            },
            Outcome::Applied,
        ),
        executed(
            GameEvent::CreateToken {
                owner: p(1),
                card: CardId::new(9),
                controller: Some(p(2)),
            },
            Outcome::TokenCreated { object: o(20) },
        ),
        executed(
            GameEvent::CreateToken {
                owner: p(1),
                card: CardId::new(10),
                controller: None,
            },
            Outcome::TokenCreated { object: o(21) },
        ),
        executed(
            GameEvent::Attach {
                attachment: o(5),
                target: AttachTarget::Player(p(2)),
            },
            Outcome::Attached {
                timestamp: Timestamp::new(4),
            },
        ),
        executed(GameEvent::Unattach { attachment: o(5) }, Outcome::Applied),
    ]);
    let got = events_from_batch(&batch);
    assert_eq!(
        got,
        vec![
            same(EventKind::Tapped, 1),
            same(EventKind::Untapped, 2),
            same(EventKind::TurnedFaceUp, 3),
            // CR 111.2: the creator is the owner; the controller is its own field.
            // CR 701.7a, CR 603.6a: `to` is the battlefield; no `from`.
            TriggerEvent::new(vec![EventKind::TokenCreated, EventKind::Enters])
                .with_object(None, Some(o(20)))
                .with_player(p(1))
                .with_field("to", zone_val(Zone::Battlefield))
                .with_field("controller", EventField::Player(p(2))),
            TriggerEvent::new(vec![EventKind::TokenCreated, EventKind::Enters])
                .with_object(None, Some(o(21)))
                .with_player(p(1))
                .with_field("to", zone_val(Zone::Battlefield))
                .with_field("controller", EventField::Player(p(1))),
            same(EventKind::Attached, 5).with_field("recipient", EventField::Player(p(2))),
            same(EventKind::Unattached, 5),
        ]
    );
    // A token event with an unexpected outcome has no post-event object.
    let e = one(executed(
        GameEvent::CreateToken {
            owner: p(1),
            card: CardId::new(9),
            controller: None,
        },
        Outcome::Applied,
    ))
    .remove(0);
    assert_eq!(e.subject_post, None);
    assert!(events_from_batch(&batch_of(Vec::new())).is_empty());
    // CR 603.6a, CR 701.7a: an ENTERS matcher (post-event) matches each token's new id; no
    // ZONE_CHANGE (a token has no origin zone).
    assert!(
        got.iter()
            .all(|e| !e.kinds.contains(&EventKind::ZoneChange))
    );
    let env = FakeEnv::new()
        .post(reg(
            9,
            1,
            "enters",
            with_bind(matcher(EventKind::Enters), "object", "it"),
        ))
        .post(reg(
            9,
            1,
            "made",
            with_subject(
                matcher(EventKind::TokenCreated),
                EventSubject::Players(PlayerGroup::AllPlayers),
            ),
        ));
    let mut env = env;
    env.players.insert((StateView::PostEvent, p(1)));
    let fired = run(&env, &got);
    let enters: Vec<_> = fired.iter().filter(|t| t.ability_id == "enters").collect();
    assert_eq!(enters.len(), 2);
    assert_eq!(
        enters[0].bindings.get("it"),
        Some(&EventField::Object(o(20)))
    );
    assert_eq!(
        enters[1].bindings.get("it"),
        Some(&EventField::Object(o(21)))
    );
    assert!(enters.iter().all(|t| t.look_back.is_none()));
    // The TOKEN_CREATED player subject is the owner (P1) for both tokens.
    assert_eq!(fired.iter().filter(|t| t.ability_id == "made").count(), 2);
    env.players.clear();
    env.players.insert((StateView::PostEvent, p(2)));
    assert!(run(&env, &got).iter().all(|t| t.ability_id != "made"));
}

// ---------------------------------------------------------------------------------------------
// Real executed batches (REQ-EVENT-002 with REQ-EVENT-001's EventContext)
// ---------------------------------------------------------------------------------------------

struct Provider;

impl CharacteristicsProvider for Provider {
    fn characteristics(&self, _id: ObjectId) -> Option<Characteristics> {
        Some(Characteristics {
            names: BTreeSet::from(["test.vanilla_2_2".to_owned()]),
            mana_cost: None,
            color_indicator: None,
            colors: ColorBitmask::NONE,
            supertypes: BTreeSet::new(),
            card_types: BTreeSet::from(["Creature".to_owned()]),
            subtypes: BTreeSet::new(),
            rules_text: TextTokenStream::default(),
            abilities: Vec::new(),
            power: None,
            toughness: None,
            loyalty: None,
            defense: None,
            hand_modifier: None,
            life_modifier: None,
        })
    }

    fn counters(&self, _id: ObjectId) -> BTreeMap<String, i64> {
        BTreeMap::new()
    }

    fn attached_here(&self, _id: ObjectId) -> Vec<ObjectId> {
        Vec::new()
    }
}

// REQ-EVENT-002: events executed through EventContext::execute_batch and read back from the
// executed-event log normalise as the mapping says; the CR 603.10a example then triggers once
// per creature from the pre-event view.
#[test]
fn req_event_002_mapping_from_real_execution() {
    let mut game = GameState::new(7, 2, 20).unwrap();
    game.set_turn_number(1);
    game.set_active_player(Some(p(1))).unwrap();
    let mut zones = Zones::new(&[p(1), p(2)], ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut permanents = Permanents::new();
    let mut memories = MemoryTable::new();
    let mut lki = LkiStore::new();
    let mut events = EventState::new();
    let provider = Provider;
    let mut create = |card: u64, owner: u64, kind: ZoneKind| {
        let mut req = MoveRequest::new(kind);
        req.position = Position::Bottom;
        let id = zones
            .create_object(&mut ids, CardId::new(card), p(owner), req)
            .unwrap();
        if kind == ZoneKind::Battlefield {
            permanents.enter(id, p(owner), 1).unwrap();
        }
        id
    };
    let a = create(1, 1, ZoneKind::Battlefield);
    let b = create(2, 2, ZoneKind::Battlefield);
    let lib = create(3, 1, ZoneKind::Library);
    let mut ctx = EventContext {
        game: &mut game,
        zones: &mut zones,
        ids: &mut ids,
        permanents: &mut permanents,
        memories: &mut memories,
        lki: &mut lki,
        events: &mut events,
        provider: &provider,
    };
    let destroy = |object| GameEvent::ZoneChange {
        object,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Destroy,
    };
    ctx.execute_batch(&EventBatch::from_events(vec![
        destroy(a),
        destroy(b),
        GameEvent::Draw { player: p(1) },
        GameEvent::LifeChange {
            player: p(2),
            delta: 2,
        },
    ]))
    .unwrap();
    let logged = &events.log().batches_since(0)[0];
    let tes = events_from_batch(logged);
    assert_eq!(tes.len(), 4);
    for (e, old) in tes.iter().zip([a, b]) {
        assert_eq!(e.subject_pre, Some(old));
        assert_ne!(e.subject_post, Some(old));
        assert!(e.kinds.contains(&EventKind::Dies));
        assert!(e.kinds.contains(&EventKind::Destroyed));
        assert_eq!(e.fields.get("from"), Some(&zone_val(Zone::Battlefield)));
        assert_eq!(e.fields.get("to"), Some(&zone_val(Zone::Graveyard)));
    }
    // CR 121.1: the draw is also a library-to-hand zone change, with a new id.
    let draw = &tes[2];
    assert_eq!(
        kinds_set(draw),
        BTreeSet::from([EventKind::Drawn, EventKind::ZoneChange])
    );
    assert_eq!(draw.subject_player, Some(p(1)));
    assert_eq!(draw.subject_pre, Some(lib));
    assert!(draw.subject_post.is_some() && draw.subject_post != Some(lib));
    assert_eq!(draw.fields.get("from"), Some(&zone_val(Zone::Library)));
    assert_eq!(draw.fields.get("to"), Some(&zone_val(Zone::Hand)));
    assert_eq!(
        tes[3],
        TriggerEvent::new(vec![EventKind::LifeGained])
            .with_player(p(2))
            .with_field("amount", int_val(2))
    );
    let env = FakeEnv::new()
        .pre(reg(
            99,
            1,
            "a1",
            with_subject(
                matcher(EventKind::Dies),
                EventSubject::Object(creature_sel()),
            ),
        ))
        .creature(StateView::PreEvent, a.get())
        .creature(StateView::PreEvent, b.get());
    let got = detect(&env, &mut memories, logged.turn, &tes);
    assert_eq!(got.len(), 2);
}

// ---------------------------------------------------------------------------------------------
// CodeRabbit round 1 regressions (REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

// REQ-EVENT-002: CR 603.2c, CR 603.10a. A ONE_OR_MORE matcher yields one trigger per ability
// instance even when its events match in different views (a visible card put into a hand looks
// back, a hidden one does not); view, look-back and bindings come from the first match.
#[test]
fn req_event_002_cr_603_2c_one_or_more_groups_across_views() {
    let m = with_bind(
        with_batch(
            with_filter(
                matcher(EventKind::ZoneChange),
                "to",
                FilterValue::Zone(Zone::Hand),
            ),
            DslEventBatch::OneOrMore,
        ),
        "object",
        "it",
    );
    let visible = zone_event(
        vec![EventKind::ZoneChange, EventKind::ReturnedToHand],
        1,
        11,
        Zone::Exile,
        Zone::Hand,
    );
    let hidden = zone_event(
        vec![EventKind::ZoneChange],
        2,
        12,
        Zone::Library,
        Zone::Hand,
    );
    let mut env = FakeEnv::new().both(reg(9, 1, "a1", m));
    env.visible.insert(o(1));
    let got = run(&env, &[visible.clone(), hidden.clone()]);
    assert_eq!(got.len(), 1, "CR 603.2c: one trigger per ability instance");
    assert_eq!(got[0].event_indices, vec![0, 1]);
    assert_eq!(got[0].look_back, Some(LookBackKind::ToHandOrLibrary));
    assert_eq!(got[0].bindings.get("it"), Some(&EventField::Object(o(1))));
    // Reversed: the first match is post-event, so are its look-back and bindings.
    let got = run(&env, &[hidden, visible]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![0, 1]);
    assert_eq!(got[0].look_back, None);
    assert_eq!(got[0].bindings.get("it"), Some(&EventField::Object(o(12))));
}

// REQ-EVENT-002: SRS 8.2 item 8, CR 603.2h. A departing source's used limit is read from the
// pre-event Memory; no Memory entry is recreated for its retired id; a surviving source's
// counters are written; accepted candidates within one call count against the limit.
#[test]
fn req_event_002_cr_603_2h_limit_of_departing_source() {
    let dies = zone_event(
        vec![
            EventKind::ZoneChange,
            EventKind::LeavesBattlefield,
            EventKind::Dies,
            EventKind::PutIntoGraveyard,
        ],
        1,
        11,
        Zone::Battlefield,
        Zone::Graveyard,
    );
    let r = limited(reg(5, 1, "a1", matcher(EventKind::Dies)), Some(1), None);
    let surviving = FakeEnv::new().both(r.clone());
    let departed = FakeEnv::new().pre(r);
    // An earlier batch this turn used the limit while the source survived.
    let mut memory = MemoryTable::new();
    assert_eq!(
        detect(&surviving, &mut memory, 3, std::slice::from_ref(&dies)).len(),
        1
    );
    let pre_memory = memory.clone();
    // (a) The source dies in this batch: its live Memory entry is gone.
    let mut post = MemoryTable::new();
    assert!(
        detect_with_pre_event_memory(
            &departed,
            &pre_memory,
            &mut post,
            3,
            std::slice::from_ref(&dies)
        )
        .is_empty()
    );
    assert!(post.get(o(5)).is_none(), "no entry for a departed source");
    // (b) Next turn it triggers again, still without an entry.
    assert_eq!(
        detect_with_pre_event_memory(
            &departed,
            &pre_memory,
            &mut post,
            4,
            std::slice::from_ref(&dies)
        )
        .len(),
        1
    );
    assert!(post.get(o(5)).is_none());
    // (c) A surviving source's counters are written to `memory`.
    let mut post = MemoryTable::new();
    assert_eq!(
        detect_with_pre_event_memory(
            &surviving,
            &pre_memory,
            &mut post,
            4,
            std::slice::from_ref(&dies)
        )
        .len(),
        1
    );
    let mem = post.get(o(5)).unwrap();
    assert_eq!(
        mem.choice("trigger.limit.turn:a1"),
        Some(&ChoiceValue::Number(4))
    );
    assert_eq!(
        mem.choice("trigger.limit.turn_count:a1"),
        Some(&ChoiceValue::Number(1))
    );
    assert_eq!(
        mem.choice("trigger.limit.game_count:a1"),
        Some(&ChoiceValue::Number(2))
    );
    // (d) perTurn 2 within one call: pre-event count plus the in-call tally.
    let three = [dies.clone(), dies.clone(), dies];
    let r2 = limited(reg(6, 1, "b1", matcher(EventKind::Dies)), Some(2), None);
    let departed = FakeEnv::new().pre(r2.clone());
    let mut post = MemoryTable::new();
    let got = detect_with_pre_event_memory(&departed, &MemoryTable::new(), &mut post, 3, &three);
    assert_eq!(
        got.iter().map(|t| t.event_indices[0]).collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert!(post.get(o(6)).is_none());
    let mut pre_used = MemoryTable::new();
    let m = pre_used.get_mut_or_default(o(6));
    m.set_choice("trigger.limit.turn:b1", ChoiceValue::Number(3));
    m.set_choice("trigger.limit.turn_count:b1", ChoiceValue::Number(1));
    assert_eq!(
        detect_with_pre_event_memory(&departed, &pre_used, &mut post, 3, &three).len(),
        1
    );
    let surviving = FakeEnv::new().both(r2);
    let mut post = MemoryTable::new();
    assert_eq!(
        detect_with_pre_event_memory(&surviving, &pre_used, &mut post, 3, &three).len(),
        1
    );
    assert_eq!(
        post.get(o(6))
            .unwrap()
            .choice("trigger.limit.turn_count:b1"),
        Some(&ChoiceValue::Number(2))
    );
}

// REQ-EVENT-002: a counter kind spelled as a zone is kept as the zone the DSL decodes; an
// ordinary name stays a name; ANY is no field and a wildcard filter still passes.
#[test]
fn req_event_002_counter_kind_zone_spelling() {
    let put = |kind: &str| {
        one(executed(
            GameEvent::AddCounters {
                target: CounterTarget::Object(o(4)),
                kind: kind.to_owned(),
                amount: 1,
            },
            Outcome::Applied,
        ))
        .remove(0)
    };
    let hand = put("HAND");
    assert_eq!(hand.fields.get("kind"), Some(&zone_val(Zone::Hand)));
    assert_eq!(
        put("poison").fields.get("kind"),
        Some(&EventField::Value(FilterValue::name("poison").unwrap()))
    );
    let any = put("ANY");
    assert!(!any.fields.contains_key("kind"));
    let exact = with_filter(
        matcher(EventKind::CountersPut),
        "kind",
        FilterValue::Zone(Zone::Hand),
    );
    let env = FakeEnv::new().post(reg(9, 1, "a1", exact));
    assert_eq!(run(&env, std::slice::from_ref(&hand)).len(), 1);
    assert!(run(&env, std::slice::from_ref(&any)).is_empty());
    let wildcard = with_filter(matcher(EventKind::CountersPut), "kind", FilterValue::Any);
    let env = FakeEnv::new().post(reg(9, 1, "a1", wildcard));
    assert_eq!(run(&env, &[any]).len(), 1);
}

// REQ-EVENT-002: CR 400.8, CR 406.7. An exiled object exiled again gets a new id and is
// EXILED, without ZONE_CHANGE; the cause kind still applies; ordinary exiling is unchanged.
#[test]
fn req_event_002_cr_400_8_re_exile() {
    let again = one(zone_change_exec(
        1,
        2,
        ZoneId::Exile,
        ZoneId::Exile,
        ZoneChangeCause::Exile,
    ))
    .remove(0);
    assert_eq!(again.kinds, vec![EventKind::Exiled]);
    assert_eq!(
        (again.subject_pre, again.subject_post),
        (Some(o(1)), Some(o(2)))
    );
    assert_eq!(again.fields.get("from"), Some(&zone_val(Zone::Exile)));
    assert_eq!(again.fields.get("to"), Some(&zone_val(Zone::Exile)));
    let destroyed = one(zone_change_exec(
        1,
        2,
        ZoneId::Exile,
        ZoneId::Exile,
        ZoneChangeCause::Destroy,
    ))
    .remove(0);
    assert_eq!(
        kinds_set(&destroyed),
        BTreeSet::from([EventKind::Exiled, EventKind::Destroyed])
    );
    let env = FakeEnv::new().post(reg(9, 1, "a1", matcher(EventKind::Exiled)));
    assert_eq!(run(&env, std::slice::from_ref(&again)).len(), 1);
    let zc = FakeEnv::new().both(reg(9, 1, "a1", matcher(EventKind::ZoneChange)));
    assert!(run(&zc, &[again]).is_empty());
    let first = one(zone_change_exec(
        1,
        2,
        ZoneId::Battlefield,
        ZoneId::Exile,
        ZoneChangeCause::Exile,
    ))
    .remove(0);
    assert!(first.kinds.contains(&EventKind::Exiled));
    assert!(first.kinds.contains(&EventKind::ZoneChange));
}

// REQ-EVENT-002: CR 701.21a, CR 603.10a. P2 sacrifices a permanent P1 owns: the subject player
// is P2, read from the LKI the executed batch captured; without LKI it is absent.
#[test]
fn req_event_002_cr_701_21a_sacrifice_subject_is_controller() {
    let mut game = GameState::new(7, 2, 20).unwrap();
    game.set_turn_number(1);
    game.set_active_player(Some(p(1))).unwrap();
    let mut zones = Zones::new(&[p(1), p(2)], ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut permanents = Permanents::new();
    let mut memories = MemoryTable::new();
    let mut lki = LkiStore::new();
    let mut events = EventState::new();
    let provider = Provider;
    let mut req = MoveRequest::new(ZoneKind::Battlefield);
    req.controller = Some(p(2));
    let x = zones
        .create_object(&mut ids, CardId::new(1), p(1), req)
        .unwrap();
    permanents.enter(x, p(2), 1).unwrap();
    let mut ctx = EventContext {
        game: &mut game,
        zones: &mut zones,
        ids: &mut ids,
        permanents: &mut permanents,
        memories: &mut memories,
        lki: &mut lki,
        events: &mut events,
        provider: &provider,
    };
    ctx.execute_batch(&EventBatch::from_events(vec![GameEvent::ZoneChange {
        object: x,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Sacrifice,
    }]))
    .unwrap();
    let logged = &events.log().batches_since(0)[0];
    let tes = events_from_batch_with_lki(logged, &lki);
    assert_eq!(tes.len(), 1);
    let e = &tes[0];
    assert!(e.kinds.contains(&EventKind::Sacrificed));
    assert_eq!(e.subject_player, Some(p(2)));
    assert_eq!(e.subject_pre, Some(x));
    assert!(e.subject_post.is_some() && e.subject_post != Some(x));
    assert_eq!(events_from_batch(logged)[0].subject_player, None);
    let m = with_subject(
        matcher(EventKind::Sacrificed),
        EventSubject::Players(PlayerGroup::AllPlayers),
    );
    let mut env = FakeEnv::new().pre(reg(9, 1, "a1", m));
    env.players.insert((StateView::PreEvent, p(2)));
    let got = run(&env, &tes);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].look_back, Some(LookBackKind::Sacrificed));
    env.players.clear();
    env.players.insert((StateView::PreEvent, p(1)));
    assert!(run(&env, &tes).is_empty());
}

// REQ-EVENT-002: CR 121.1, CR 400.2, CR 603.10a. A draw is DRAWN and a library-to-hand
// ZONE_CHANGE (not RETURNED_TO_HAND) with old and new ids; a to-hand zone-change matcher looks
// back only when the env says the card was visible to all.
#[test]
fn req_event_002_cr_121_1_draw_is_a_zone_change() {
    let drawn = |old: u64, new: u64| {
        one(executed(
            GameEvent::Draw { player: p(2) },
            Outcome::ZoneChange(Moved {
                old: o(old),
                new: o(new),
                from: ZoneId::Library(p(2)),
                to: ZoneId::Hand(p(2)),
            }),
        ))
    };
    let got = drawn(1, 2);
    assert_eq!(
        got,
        vec![
            TriggerEvent::new(vec![EventKind::Drawn, EventKind::ZoneChange])
                .with_object(Some(o(1)), Some(o(2)))
                .with_field("from", zone_val(Zone::Library))
                .with_field("to", zone_val(Zone::Hand))
                .with_player(p(2))
        ]
    );
    // A malformed same-id outcome keeps the plain draw shape.
    assert_eq!(
        drawn(1, 1),
        vec![TriggerEvent::new(vec![EventKind::Drawn]).with_player(p(2))]
    );
    let to_hand = with_filter(
        matcher(EventKind::ZoneChange),
        "to",
        FilterValue::Zone(Zone::Hand),
    );
    let mut env = FakeEnv::new()
        .both(reg(9, 1, "zc", to_hand))
        .both(reg(9, 1, "dr", matcher(EventKind::Drawn)))
        .both(reg(9, 1, "rh", matcher(EventKind::ReturnedToHand)));
    // Hidden (the usual case for a library): post-event view.
    let fired = run(&env, &got);
    assert_eq!(
        fired
            .iter()
            .map(|t| (t.ability_id.as_str(), t.look_back))
            .collect::<Vec<_>>(),
        vec![("dr", None), ("zc", None)]
    );
    // Visible to all: the zone-change matcher looks back.
    env.visible.insert(o(1));
    let fired = run(&env, &got);
    assert_eq!(
        fired
            .iter()
            .map(|t| (t.ability_id.as_str(), t.look_back))
            .collect::<Vec<_>>(),
        vec![("dr", None), ("zc", Some(LookBackKind::ToHandOrLibrary))]
    );
}

// REQ-EVENT-002: CR 120.3a, CR 120.4b/c. Damage to a player is a DAMAGE_DEALT occurrence then a
// LIFE_LOST occurrence for that player (source and recipient kept); damage to an object is no
// life loss (CR 120.3e).
#[test]
fn req_event_002_cr_120_3a_damage_to_player_is_life_loss() {
    let damage = |target: DamageTarget| {
        executed(
            GameEvent::Damage {
                source: Some(o(3)),
                source_controller: Some(p(1)),
                target,
                amount: 3,
                combat: false,
            },
            Outcome::Applied,
        )
    };
    let tes = events_from_batch(&batch_of(vec![
        damage(DamageTarget::Player(p(2))),
        damage(DamageTarget::Object(o(4))),
        executed(GameEvent::Tap { object: o(4) }, Outcome::Applied),
    ]));
    assert_eq!(
        tes.iter().map(|e| e.kinds.clone()).collect::<Vec<_>>(),
        vec![
            vec![EventKind::DamageDealt],
            vec![EventKind::LifeLost],
            vec![EventKind::DamageDealt],
            vec![EventKind::Tapped],
        ]
    );
    assert_eq!(
        tes[1],
        TriggerEvent::new(vec![EventKind::LifeLost])
            .with_player(p(2))
            .with_field("amount", int_val(3))
            .with_object(Some(o(3)), Some(o(3)))
            .with_field("recipient", EventField::Player(p(2)))
    );
    let m = with_bind(
        with_subject(
            matcher(EventKind::LifeLost),
            EventSubject::Players(PlayerGroup::AllPlayers),
        ),
        "amount",
        "n",
    );
    let mut env = FakeEnv::new().post(reg(9, 1, "a1", m));
    env.players.insert((StateView::PostEvent, p(2)));
    let got = run(&env, &tes);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![1]);
    assert_eq!(got[0].bindings.get("n"), Some(&int_val(3)));
}

// REQ-EVENT-002: CR 701.8a, CR 603.6c, CR 603.10a. An observer destroyed together with two
// creatures sees them destroyed through the pre-event view; it does not trigger from the
// post-event list. CR 701.8b: DESTROYED stays distinct from DIES.
#[test]
fn req_event_002_cr_701_8a_destroyed_looks_back() {
    let events = events_from_batch(&destroy_all_batch());
    let m = with_subject(
        matcher(EventKind::Destroyed),
        EventSubject::Object(creature_sel()),
    );
    let env = FakeEnv::new()
        .pre(reg(3, 1, "a1", m.clone()))
        .creature(StateView::PreEvent, 1)
        .creature(StateView::PreEvent, 2);
    let got = run(&env, &events);
    assert_eq!(got.len(), 2);
    assert!(
        got.iter()
            .all(|t| t.look_back == Some(LookBackKind::LeavesBattlefield))
    );
    let env = FakeEnv::new()
        .post(reg(3, 1, "a1", m))
        .creature(StateView::PreEvent, 1)
        .creature(StateView::PreEvent, 2);
    assert!(run(&env, &events).is_empty());
    // A sacrifice to the graveyard dies but is not destroyed.
    let sac = one(zone_change_exec(
        1,
        11,
        ZoneId::Battlefield,
        ZoneId::Graveyard(p(1)),
        ZoneChangeCause::Sacrifice,
    ));
    let env = FakeEnv::new().pre(reg(3, 1, "a1", matcher(EventKind::Destroyed)));
    assert!(run(&env, &sac).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Waiting-trigger queue (REQ-EVENT-002, CR 603.3)
// ---------------------------------------------------------------------------------------------

fn waiting(source: u64, controller: u64) -> WaitingTrigger {
    WaitingTrigger {
        source: o(source),
        controller: p(controller),
        ability_id: "a1".to_owned(),
        look_back: None,
        event_indices: vec![0],
        bindings: BTreeMap::new(),
    }
}

// REQ-EVENT-002: CR 603.3, the queue is FIFO in creation order; take_all drains it;
// take_for_controller removes only that controller's triggers and keeps the others' order (no
// APNAP ordering, CR 603.3b is the stack unit's job).
#[test]
fn req_event_002_waiting_queue() {
    let mut q = WaitingTriggers::new();
    assert!(q.is_empty());
    assert_eq!(q, WaitingTriggers::default());
    q.push_all(vec![waiting(1, 2), waiting(2, 1)]);
    q.push_all(vec![waiting(3, 2), waiting(4, 1), waiting(5, 2)]);
    assert_eq!(q.len(), 5);
    assert!(!q.is_empty());
    assert_eq!(
        q.iter().map(|t| t.source).collect::<Vec<_>>(),
        vec![o(1), o(2), o(3), o(4), o(5)]
    );
    let mine = q.take_for_controller(p(2));
    assert_eq!(
        mine.iter().map(|t| t.source).collect::<Vec<_>>(),
        vec![o(1), o(3), o(5)]
    );
    assert_eq!(
        q.iter().map(|t| t.source).collect::<Vec<_>>(),
        vec![o(2), o(4)]
    );
    assert!(q.take_for_controller(p(3)).is_empty());
    assert_eq!(q.len(), 2);
    let all = q.take_all();
    assert_eq!(
        all.iter().map(|t| t.source).collect::<Vec<_>>(),
        vec![o(2), o(4)]
    );
    assert!(q.is_empty());
    assert!(q.take_all().is_empty());
}

// ---------------------------------------------------------------------------------------------
// Review round 2 (REQ-EVENT-002)
// ---------------------------------------------------------------------------------------------

/// A [`FakeEnv`] whose sources in `alive` survive the batch (e.g. phased out, CR 702.26d) even
/// when no post-event registration lists them. Records every `source_survives` query.
struct SurvivesEnv {
    inner: FakeEnv,
    alive: BTreeSet<ObjectId>,
    asked: RefCell<Vec<ObjectId>>,
}

impl TriggerEnv for SurvivesEnv {
    fn registrations(&self, view: StateView) -> Vec<TriggerRegistration> {
        self.inner.registrations(view)
    }

    fn object_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool {
        self.inner.object_matches(view, reg, object, selector)
    }

    fn player_matches(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        player: PlayerId,
        group: &PlayerGroup,
    ) -> bool {
        self.inner.player_matches(view, reg, player, group)
    }

    fn predicate_holds(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        self.inner.predicate_holds(view, reg, pred, field)
    }

    fn condition_holds(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        pred: &PredicateAST,
        bindings: &BTreeMap<String, EventField>,
    ) -> bool {
        self.inner.condition_holds(view, reg, pred, bindings)
    }

    fn is_visible_to_all(&self, object: ObjectId) -> bool {
        self.inner.is_visible_to_all(object)
    }

    fn source_survives(&self, source: ObjectId) -> bool {
        self.asked.borrow_mut().push(source);
        self.alive.contains(&source)
    }
}

// REQ-EVENT-002: CR 603.2h, CR 603.10b, CR 702.26d. A perGame:1 phases-out ability whose source
// phases out (so it is listed only pre-event) still exists: its use is recorded, and the next
// phase-out does not trigger it again.
#[test]
fn req_event_002_cr_702_26d_phased_out_source_keeps_limit() {
    let phased = TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(o(5)), Some(o(5)));
    let r = limited(
        reg(
            5,
            1,
            "a1",
            with_subject(
                matcher(EventKind::PhasedOut),
                EventSubject::Object(self_sel()),
            ),
        ),
        None,
        Some(1),
    );
    let env = SurvivesEnv {
        inner: FakeEnv::new().pre(r),
        alive: BTreeSet::from([o(5)]),
        asked: RefCell::new(Vec::new()),
    };
    let mut memory = MemoryTable::new();
    let first = detect_with_pre_event_memory(
        &env,
        &MemoryTable::new(),
        &mut memory,
        1,
        &[phased.clone(), phased.clone()],
    );
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].look_back, Some(LookBackKind::PhasedOut));
    // Asked once per source per call (cached).
    assert_eq!(*env.asked.borrow(), vec![o(5)]);
    assert_eq!(
        memory
            .get(o(5))
            .unwrap()
            .choice("trigger.limit.game_count:a1"),
        Some(&ChoiceValue::Number(1))
    );
    // It phases in and out again later: the pre-event Memory holds the used limit.
    let pre_memory = memory.clone();
    let second = detect_with_pre_event_memory(
        &env,
        &pre_memory,
        &mut memory,
        2,
        std::slice::from_ref(&phased),
    );
    assert!(second.is_empty());
}

// REQ-EVENT-002: CR 400.7, CR 603.2h. A source retired by a zone change (source_survives false)
// still triggers but gets no Memory entry.
#[test]
fn req_event_002_cr_400_7_retired_source_gets_no_entry() {
    let phased = TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(o(5)), Some(o(5)));
    let r = limited(
        reg(5, 1, "a1", matcher(EventKind::PhasedOut)),
        None,
        Some(1),
    );
    let env = SurvivesEnv {
        inner: FakeEnv::new().pre(r),
        alive: BTreeSet::new(),
        asked: RefCell::new(Vec::new()),
    };
    let mut memory = MemoryTable::new();
    let got = detect_with_pre_event_memory(
        &env,
        &MemoryTable::new(),
        &mut memory,
        1,
        std::slice::from_ref(&phased),
    );
    assert_eq!(got.len(), 1);
    assert!(memory.get(o(5)).is_none());
    assert_eq!(*env.asked.borrow(), vec![o(5)]);
}

// REQ-EVENT-002: CR 603.2h. The default `source_survives` is post-event registration
// membership by source: a source listed post-event (under any ability) survives, one listed
// only pre-event does not.
#[test]
fn req_event_002_default_source_survives_is_post_event_membership() {
    let r = limited(
        reg(5, 1, "a1", matcher(EventKind::PhasedOut)),
        None,
        Some(1),
    );
    let pre_only = FakeEnv::new().pre(r.clone());
    assert!(!pre_only.source_survives(o(5)));
    let other_ability =
        FakeEnv::new()
            .pre(r.clone())
            .post(reg(5, 1, "b1", matcher(EventKind::Tapped)));
    assert!(other_ability.source_survives(o(5)));
    assert!(!other_ability.source_survives(o(6)));
    let phased = TriggerEvent::new(vec![EventKind::PhasedOut]).with_object(Some(o(5)), Some(o(5)));
    let mut memory = MemoryTable::new();
    assert_eq!(
        detect(&pre_only, &mut memory, 1, std::slice::from_ref(&phased)).len(),
        1
    );
    assert!(memory.get(o(5)).is_none());
    let mut memory = MemoryTable::new();
    assert_eq!(
        detect(
            &other_ability,
            &mut memory,
            1,
            std::slice::from_ref(&phased)
        )
        .len(),
        1
    );
    assert_eq!(
        memory
            .get(o(5))
            .unwrap()
            .choice("trigger.limit.game_count:a1"),
        Some(&ChoiceValue::Number(1))
    );
}

// REQ-EVENT-002: CR 701.9a, CR 701.17a. A discard or mill's subject player is the owner of the
// hand or library the card left; other causes (except sacrifice) have none.
#[test]
fn req_event_002_cr_701_9a_701_17a_discard_mill_subject_player() {
    let discard = one(zone_change_exec(
        1,
        2,
        ZoneId::Hand(p(2)),
        ZoneId::Graveyard(p(2)),
        ZoneChangeCause::Discard,
    ))
    .remove(0);
    assert_eq!(discard.subject_player, Some(p(2)));
    assert_eq!(
        (discard.subject_pre, discard.subject_post),
        (Some(o(1)), Some(o(2)))
    );
    assert_eq!(
        kinds_set(&discard),
        BTreeSet::from([
            EventKind::ZoneChange,
            EventKind::PutIntoGraveyard,
            EventKind::Discarded
        ])
    );
    assert_eq!(discard.fields.get("from"), Some(&zone_val(Zone::Hand)));
    assert_eq!(discard.fields.get("to"), Some(&zone_val(Zone::Graveyard)));
    let mill = one(zone_change_exec(
        3,
        4,
        ZoneId::Library(p(2)),
        ZoneId::Graveyard(p(2)),
        ZoneChangeCause::Mill,
    ))
    .remove(0);
    assert_eq!(mill.subject_player, Some(p(2)));
    assert_eq!(
        (mill.subject_pre, mill.subject_post),
        (Some(o(3)), Some(o(4)))
    );
    assert_eq!(
        kinds_set(&mill),
        BTreeSet::from([
            EventKind::ZoneChange,
            EventKind::PutIntoGraveyard,
            EventKind::Milled
        ])
    );
    // A source zone with no owner gives no subject player.
    let odd = one(zone_change_exec(
        5,
        6,
        ZoneId::Battlefield,
        ZoneId::Graveyard(p(1)),
        ZoneChangeCause::Discard,
    ))
    .remove(0);
    assert_eq!(odd.subject_player, None);
    // Destroy keeps no subject player.
    let destroyed = one(zone_change_exec(
        7,
        8,
        ZoneId::Battlefield,
        ZoneId::Graveyard(p(2)),
        ZoneChangeCause::Destroy,
    ))
    .remove(0);
    assert_eq!(destroyed.subject_player, None);
    // A Players-subject DISCARDED matcher triggers for P2 and not for P1.
    let m = with_subject(
        matcher(EventKind::Discarded),
        EventSubject::Players(PlayerGroup::AllPlayers),
    );
    let mut env = FakeEnv::new().both(reg(9, 1, "a1", m));
    env.players.insert((StateView::PostEvent, p(2)));
    env.players.insert((StateView::PreEvent, p(2)));
    assert_eq!(run(&env, std::slice::from_ref(&discard)).len(), 1);
    env.players.clear();
    env.players.insert((StateView::PostEvent, p(1)));
    env.players.insert((StateView::PreEvent, p(1)));
    assert!(run(&env, &[discard]).is_empty());
}

// REQ-EVENT-002: CR 603.6a, CR 701.7a. A created token's occurrence has `to` = battlefield and
// no `from`: an ENTERS matcher filtered on to: BATTLEFIELD matches it, one filtered on
// from: GRAVEYARD does not.
#[test]
fn req_event_002_cr_701_7a_token_enters_to_battlefield() {
    let tes = one(executed(
        GameEvent::CreateToken {
            owner: p(1),
            card: CardId::new(9),
            controller: None,
        },
        Outcome::TokenCreated { object: o(20) },
    ));
    assert_eq!(tes.len(), 1);
    assert_eq!(tes[0].fields.get("to"), Some(&zone_val(Zone::Battlefield)));
    assert!(!tes[0].fields.contains_key("from"));
    assert!(!tes[0].kinds.contains(&EventKind::ZoneChange));
    let to_bf = with_filter(
        matcher(EventKind::Enters),
        "to",
        FilterValue::Zone(Zone::Battlefield),
    );
    let got = run(&FakeEnv::new().post(reg(9, 1, "a1", to_bf)), &tes);
    assert_eq!(got.len(), 1);
    let from_gy = with_filter(
        matcher(EventKind::Enters),
        "from",
        FilterValue::Zone(Zone::Graveyard),
    );
    assert!(run(&FakeEnv::new().post(reg(9, 1, "a1", from_gy)), &tes).is_empty());
}

// ---------------------------------------------------------------------------------------------
// Lost attachment links (#180 FP-143): UNATTACHED from executed-event records
// ---------------------------------------------------------------------------------------------

fn unattach_rec(attachment: u64, host: AttachTarget) -> crate::events::UnattachRecord {
    crate::events::UnattachRecord {
        attachment: o(attachment),
        host,
    }
}

fn with_records(
    mut e: ExecutedEvent,
    records: Vec<crate::events::UnattachRecord>,
) -> ExecutedEvent {
    e.unattached = records;
    e
}

fn unattached_occ(attachment: u64) -> TriggerEvent {
    TriggerEvent::new(vec![EventKind::Unattached])
        .with_object(Some(o(attachment)), Some(o(attachment)))
}

/// The same, with the former host that a record names.
fn unattached_from(attachment: u64, host: EventField) -> TriggerEvent {
    unattached_occ(attachment).with_field("host", host)
}

fn attached_occ(attachment: u64) -> TriggerEvent {
    TriggerEvent::new(vec![EventKind::Attached])
        .with_object(Some(o(attachment)), Some(o(attachment)))
}

// REQ-EVENT-002, REQ-EVENT-001: CR 701.3d, CR 603.10c. Each executed event yields its own
// occurrences first, then one UNATTACHED occurrence per record in record order; the result
// indices follow batch order.
#[test]
fn req_event_002_cr_701_3d_records_normalise_after_own_occurrences() {
    let attach_new_host = with_records(
        executed(
            GameEvent::Attach {
                attachment: o(5),
                target: AttachTarget::Permanent(o(2)),
            },
            Outcome::Attached {
                timestamp: Timestamp::new(3),
            },
        ),
        vec![unattach_rec(5, AttachTarget::Permanent(o(1)))],
    );
    let first_attach = executed(
        GameEvent::Attach {
            attachment: o(6),
            target: AttachTarget::Player(p(1)),
        },
        Outcome::Attached {
            timestamp: Timestamp::new(4),
        },
    );
    let host_dies = with_records(
        zone_change_exec(
            3,
            13,
            ZoneId::Battlefield,
            ZoneId::Graveyard(p(1)),
            ZoneChangeCause::Destroy,
        ),
        vec![
            unattach_rec(3, AttachTarget::Permanent(o(1))),
            unattach_rec(4, AttachTarget::Permanent(o(3))),
            unattach_rec(7, AttachTarget::Permanent(o(3))),
        ],
    );
    // An event with no occurrence of its own still reports its records.
    let silent = with_records(
        executed(GameEvent::TurnFaceDown { object: o(9) }, Outcome::Applied),
        vec![unattach_rec(8, AttachTarget::Player(p(2)))],
    );
    let got = events_from_batch(&batch_of(vec![
        attach_new_host,
        first_attach,
        host_dies,
        silent,
    ]));
    assert_eq!(got.len(), 8);
    // CR 701.3d: moving to a new host is ATTACHED, then UNATTACHED from the old host.
    assert_eq!(
        got[0],
        attached_occ(5)
            .with_field("recipient", EventField::Object(o(2)))
            .with_field("permanentHost", EventField::Value(FilterValue::Bool(true)))
    );
    assert_eq!(got[1], unattached_from(5, EventField::Object(o(1))));
    // A first attach is ATTACHED only.
    assert_eq!(
        got[2],
        attached_occ(6).with_field("recipient", EventField::Player(p(1)))
    );
    // The host's zone change, then its own link, then its attachments in record order.
    assert_eq!(got[3].subject_pre, Some(o(3)));
    assert!(got[3].kinds.contains(&EventKind::Dies));
    assert_eq!(got[4], unattached_from(3, EventField::Object(o(1))));
    assert_eq!(got[5], unattached_from(4, EventField::Object(o(3))));
    assert_eq!(got[6], unattached_from(7, EventField::Object(o(3))));
    assert_eq!(got[7], unattached_from(8, EventField::Player(p(2))));
}

// REQ-EVENT-002: CR 701.3d. Unattach and UnattachFrom yield exactly one UNATTACHED occurrence
// from the event itself, with or without records: no link is reported twice.
#[test]
fn req_event_002_cr_701_3d_explicit_unattach_not_duplicated() {
    let host = AttachTarget::Permanent(o(1));
    for event in [
        GameEvent::Unattach { attachment: o(5) },
        GameEvent::UnattachFrom {
            attachment: o(5),
            host,
        },
    ] {
        for (records, want) in [
            (vec![], unattached_occ(5)),
            (
                vec![unattach_rec(5, host)],
                unattached_from(5, EventField::Object(o(1))),
            ),
        ] {
            let got = one(with_records(
                executed(event.clone(), Outcome::Applied),
                records,
            ));
            assert_eq!(got, vec![want], "{event:?}");
        }
    }
}

// REQ-EVENT-002, REQ-EVENT-001: CR 701.3b, CR 701.3d, CR 603.10c. Real execution: an initial
// attach emits only ATTACHED; a same-host attach emits nothing; moving the attachment to
// another host, the host dying and the attachment dying each emit UNATTACHED, and a
// pre-event UNATTACHED matcher triggers once per such occurrence.
#[test]
fn req_event_002_cr_701_3d_unattached_from_real_execution() {
    let mut game = GameState::new(7, 2, 20).unwrap();
    game.set_turn_number(1);
    game.set_active_player(Some(p(1))).unwrap();
    let mut zones = Zones::new(&[p(1), p(2)], ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut permanents = Permanents::new();
    let mut memories = MemoryTable::new();
    let mut lki = LkiStore::new();
    let mut events = EventState::new();
    let provider = Provider;
    let mut create = |card: u64| {
        let mut req = MoveRequest::new(ZoneKind::Battlefield);
        req.position = Position::Bottom;
        let id = zones
            .create_object(&mut ids, CardId::new(card), p(1), req)
            .unwrap();
        permanents.enter(id, p(1), 1).unwrap();
        id
    };
    let a = create(1);
    let b = create(2);
    let eq = create(3);
    let eq2 = create(4);
    let mut ctx = EventContext {
        game: &mut game,
        zones: &mut zones,
        ids: &mut ids,
        permanents: &mut permanents,
        memories: &mut memories,
        lki: &mut lki,
        events: &mut events,
        provider: &provider,
    };
    let mut norm = |event: GameEvent| {
        let batch = ctx
            .execute_batch(&EventBatch::from_events(vec![event]))
            .unwrap();
        events_from_batch(&batch)
    };
    let same = |id: ObjectId| Some(id);
    let attach = |attachment, host| GameEvent::Attach {
        attachment,
        target: AttachTarget::Permanent(host),
    };
    let destroy = |object| GameEvent::ZoneChange {
        object,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Destroy,
    };
    let env = FakeEnv::new().pre(reg(50, 1, "a1", matcher(EventKind::Unattached)));
    let unattached = |tes: &[TriggerEvent]| -> Vec<Option<ObjectId>> {
        tes.iter()
            .filter(|t| t.kinds == vec![EventKind::Unattached])
            .map(|t| t.subject_pre)
            .collect()
    };

    // Initial attach: ATTACHED only; nothing triggers.
    let tes = norm(attach(eq, a));
    assert_eq!(tes.len(), 1);
    assert_eq!(tes[0].kinds, vec![EventKind::Attached]);
    assert!(run(&env, &tes).is_empty());
    assert_eq!(tes[0].fields["recipient"], EventField::Object(a));
    assert_eq!(tes[0].subject_post, Some(eq));
    // Same host (CR 701.3b): nothing.
    assert!(norm(attach(eq, a)).is_empty());
    // Moving to another host: ATTACHED then UNATTACHED; the matcher triggers once.
    let tes = norm(attach(eq, b));
    assert_eq!(tes.len(), 2);
    assert_eq!(tes[0].kinds, vec![EventKind::Attached]);
    assert_eq!(unattached(&tes), vec![same(eq)]);
    assert_eq!(tes[0].fields["recipient"], EventField::Object(b));
    assert_eq!(tes[0].subject_post, Some(eq));
    assert!(!tes[1].fields.contains_key("recipient"));
    let got = run(&env, &tes);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, vec![1]);
    assert_eq!(got[0].look_back, Some(LookBackKind::Unattached));
    // The host dies: its zone change, then UNATTACHED for each attachment, ascending.
    let tes = norm(attach(eq2, b));
    assert_eq!(unattached(&tes), Vec::<Option<ObjectId>>::new());
    let tes = norm(destroy(b));
    assert!(tes[0].kinds.contains(&EventKind::Dies));
    assert_eq!(unattached(&tes), vec![same(eq), same(eq2)]);
    assert_eq!(run(&env, &tes).len(), 2);
    // The attachment dies: its zone change, then UNATTACHED with its old id.
    let tes = norm(attach(eq, a));
    assert_eq!(
        tes.len(),
        1,
        "a first attach after the host left: ATTACHED only"
    );
    let tes = norm(destroy(eq));
    assert_eq!(tes.len(), 2);
    assert_eq!(tes[0].subject_pre, Some(eq));
    assert_eq!(unattached(&tes), vec![same(eq)]);
    assert_eq!(run(&env, &tes).len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Look-back matching on layer-evaluated LKI (#184 FP-145)
// ---------------------------------------------------------------------------------------------

/// A selector "has the card type `t`".
fn card_type_sel(t: &str) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(PredicateAST::HasCardType {
            value: WordRef::Name(t.to_owned()),
        })),
    })
}

/// A trigger environment whose pre-event object matching reads how a departed object looked
/// immediately before the event: its LKI record (CR 603.10a, CR 608.2h). `HAS_CARD_TYPE` holds
/// iff the record's card types contain the word; nothing else matches. `regs` are listed in
/// both views (their source stays on the battlefield).
struct LkiTypeEnv<'a> {
    lki: &'a LkiStore,
    regs: Vec<TriggerRegistration>,
}

impl TriggerEnv for LkiTypeEnv<'_> {
    fn registrations(&self, _view: StateView) -> Vec<TriggerRegistration> {
        self.regs.clone()
    }

    fn object_matches(
        &self,
        view: StateView,
        _reg: &TriggerRegistration,
        object: ObjectId,
        selector: &ObjectSelectorAST,
    ) -> bool {
        let ObjectSelectorAST::Filter(f) = selector else {
            return false;
        };
        let Some(PredicateAST::HasCardType {
            value: WordRef::Name(t),
        }) = f.predicate.as_deref()
        else {
            return false;
        };
        view == StateView::PreEvent
            && self
                .lki
                .get(object)
                .is_some_and(|r| r.characteristics().card_types.contains(t))
    }

    fn player_matches(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _player: PlayerId,
        _group: &PlayerGroup,
    ) -> bool {
        false
    }

    fn predicate_holds(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        _field: Option<&EventField>,
    ) -> bool {
        false
    }

    fn condition_holds(
        &self,
        _view: StateView,
        _reg: &TriggerRegistration,
        _pred: &PredicateAST,
        _bindings: &BTreeMap<String, EventField>,
    ) -> bool {
        true
    }

    fn is_visible_to_all(&self, _object: ObjectId) -> bool {
        false
    }
}

/// A power and toughness.
type Pt = (i64, i64);

/// A creature with the scene's effects (order `a_older`) leaves the battlefield through
/// `EventContext::execute_batch` with a layered provider (`layered`) or the base-only control;
/// a leaves-the-battlefield trigger of another permanent whose subject selector is "has the
/// granted card type" is then detected from `events_from_batch_with_lki`. Returns the waiting
/// triggers, the departed object's LKI P/T and the scene's P/T.
fn granted_type_departure(a_older: bool, layered: bool) -> (Vec<WaitingTrigger>, Option<Pt>, Pt) {
    use crate::layers::LayeredProvider;
    use crate::memory::consumer_guard_tests::{GRANTED_TYPE, SceneWorld, pt_of, register_scene};
    use crate::state::GameEnvironment;

    let mut game = GameState::new(7, 2, 20).unwrap();
    game.set_turn_number(1);
    game.set_active_player(Some(p(1))).unwrap();
    let mut zones = Zones::new(&[p(1), p(2)], ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut permanents = Permanents::new();
    let mut memories = MemoryTable::new();
    let mut lki = LkiStore::new();
    let mut events = EventState::new();
    let mut req = MoveRequest::new(ZoneKind::Battlefield);
    req.position = Position::Bottom;
    let x = zones
        .create_object(&mut ids, CardId::new(1), p(1), req)
        .unwrap();
    permanents.enter(x, p(1), 1).unwrap();
    let pt = register_scene(&mut game, x, a_older);
    // The documented recipe: a snapshot taken before the context, so before the batch
    // (CR 603.10a: the pre-event state).
    let world = SceneWorld::of(&zones, events.markers());
    let snap = game.clone();
    let env = GameEnvironment::new(&snap, &world);
    let layered_provider = LayeredProvider::new(snap.effects(), &env);
    let provider: &dyn CharacteristicsProvider = if layered { &layered_provider } else { &world };
    let mut ctx = EventContext {
        game: &mut game,
        zones: &mut zones,
        ids: &mut ids,
        permanents: &mut permanents,
        memories: &mut memories,
        lki: &mut lki,
        events: &mut events,
        provider,
    };
    ctx.execute_batch(&EventBatch::from_events(vec![GameEvent::ZoneChange {
        object: x,
        request: MoveRequest::new(ZoneKind::Graveyard),
        cause: ZoneChangeCause::Destroy,
    }]))
    .unwrap();
    let logged = &events.log().batches_since(0)[0];
    let tes = events_from_batch_with_lki(logged, &lki);
    let env = LkiTypeEnv {
        lki: &lki,
        regs: vec![reg(
            99,
            1,
            "test.ltb_granted",
            with_subject(
                matcher(EventKind::LeavesBattlefield),
                EventSubject::Object(card_type_sel(GRANTED_TYPE)),
            ),
        )],
    };
    let got = detect(&env, &mut memories, logged.turn, &tes);
    let lki_pt = lki.get(x).and_then(|r| pt_of(r.characteristics()));
    (got, lki_pt, pt)
}

// REQ-LAYER-001, REQ-EVENT-002, REQ-CORE-003: CR 603.10a, CR 608.2h, CR 613.1d, CR 613.4b,
// CR 613.7. A leaves-the-battlefield trigger whose subject selector depends on an
// effect-granted (layer-4) card type triggers, looking back, for the departed object: the LKI
// captured through the layered provider holds the granted type, in both timestamp orders of
// the two layer-7b effects (whose LKI P/T differ per order). With the base-only control the
// record lacks the type and nothing triggers.
#[test]
fn req_layer_001_req_event_002_cr_603_10a_look_back_sees_granted_type() {
    let mut seen = Vec::new();
    for a_older in [true, false] {
        let (got, lki_pt, pt) = granted_type_departure(a_older, true);
        assert_eq!(got.len(), 1, "a_older {a_older}");
        assert_eq!(got[0].source, o(99));
        assert_eq!(got[0].ability_id, "test.ltb_granted");
        assert_eq!(got[0].look_back, Some(LookBackKind::LeavesBattlefield));
        assert_eq!(lki_pt, Some(pt));
        seen.push(lki_pt);

        let (control, control_pt, _) = granted_type_departure(a_older, false);
        assert!(
            control.is_empty(),
            "a_older {a_older}: the base has no granted type"
        );
        assert_eq!(control_pt, Some((2, 2)));
    }
    assert_eq!(seen, [Some((7, 7)), Some((5, 5))]);
}

#[test]
fn req_event_002_draw_controller_is_player_not_drawn_object() {
    let subject = EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller));
    let env = FakeEnv::new()
        .post(reg(
            1,
            1,
            "own",
            with_subject(matcher(EventKind::Drawn), subject.clone()),
        ))
        .post(reg(
            2,
            2,
            "other",
            with_subject(matcher(EventKind::Drawn), subject),
        ))
        .post(reg(
            3,
            2,
            "creature",
            with_subject(
                matcher(EventKind::Drawn),
                EventSubject::Object(creature_sel()),
            ),
        ))
        .creature(StateView::PostEvent, 5);
    let draw = TriggerEvent::new(vec![EventKind::Drawn])
        .with_player(p(1))
        .with_object(Some(o(4)), Some(o(5)));
    let mut got: Vec<_> = run(&env, &[draw])
        .into_iter()
        .map(|t| t.ability_id)
        .collect();
    got.sort();
    assert_eq!(got, ["creature", "own"]);
}

// ---------------------------------------------------------------------------------------------
// Player references as the subject (#407, REQ-EVENT-002, REQ-DSL-006)
// ---------------------------------------------------------------------------------------------

fn reference_subject(kind: EventKind, r: ReferenceAST) -> EventMatcher {
    with_subject(
        matcher(kind),
        EventSubject::Object(ObjectSelectorAST::Ref(r)),
    )
}

/// The controllers, of players 1 and 2, whose ability on `kind` with the subject `r` triggers on
/// `event`. The source of player n's ability is object n.
fn triggering(kind: EventKind, r: &ReferenceAST, event: &TriggerEvent) -> Vec<u64> {
    let env = [1, 2].into_iter().fold(FakeEnv::new(), |env, n| {
        env.both(reg(n, n, "a1", reference_subject(kind, r.clone())))
    });
    run(&env, std::slice::from_ref(event))
        .iter()
        .map(|t| t.controller.get())
        .collect()
}

// REQ-EVENT-002, REQ-DSL-006: the subject table agrees with the normalisation of every zone
// change (CR 701.9a, 701.17a) and of the other events with a player (CR 111.2, 119.3, 120.1,
// 120.3a, 121.1).
#[test]
fn req_event_002_subject_table_agrees_with_the_normalised_events() {
    let zones = [
        ZoneId::Library(p(1)),
        ZoneId::Hand(p(1)),
        ZoneId::Battlefield,
        ZoneId::Graveyard(p(1)),
        ZoneId::Stack,
        ZoneId::Exile,
        ZoneId::Command,
    ];
    let mut all = Vec::new();
    for from in zones {
        for to in zones {
            for cause in [
                ZoneChangeCause::Other,
                ZoneChangeCause::Destroy,
                ZoneChangeCause::StateBasedAction,
                ZoneChangeCause::StateBasedDestroy,
                ZoneChangeCause::Exile,
                ZoneChangeCause::CounterSpell,
            ] {
                all.push(zone_change_exec(1, 2, from, to, cause));
            }
        }
    }
    for to in zones {
        all.push(zone_change_exec(
            1,
            2,
            ZoneId::Hand(p(1)),
            to,
            ZoneChangeCause::Discard,
        ));
        all.push(zone_change_exec(
            1,
            2,
            ZoneId::Library(p(1)),
            to,
            ZoneChangeCause::Mill,
        ));
    }
    let counters = |target| GameEvent::AddCounters {
        target,
        kind: "test".into(),
        amount: 1,
    };
    let removed = |target| GameEvent::RemoveCounters {
        target,
        kind: "test".into(),
        amount: 1,
    };
    let damage = |target| GameEvent::Damage {
        source: Some(o(9)),
        source_controller: Some(p(2)),
        target,
        amount: 2,
        combat: false,
    };
    for event in [
        GameEvent::Draw { player: p(1) },
        GameEvent::LifeChange {
            player: p(1),
            delta: 2,
        },
        GameEvent::LifeChange {
            player: p(1),
            delta: -2,
        },
        damage(DamageTarget::Player(p(1))),
        damage(DamageTarget::Object(o(3))),
        counters(CounterTarget::Player(p(1))),
        counters(CounterTarget::Object(o(3))),
        removed(CounterTarget::Player(p(1))),
        removed(CounterTarget::Object(o(3))),
    ] {
        all.push(executed(event, Outcome::Applied));
    }
    all.push(executed(
        GameEvent::CreateToken {
            owner: p(1),
            card: CardId::new(9),
            controller: None,
        },
        Outcome::TokenCreated { object: o(20) },
    ));
    let on_object = [EventKind::CountersPut, EventKind::CountersRemoved];
    let mut with_player = BTreeSet::new();
    for event in events_from_batch(&batch_of(all)) {
        for &kind in &event.kinds {
            let shape = subject_shape(kind);
            match event.subject_player {
                Some(_) => {
                    assert_ne!(shape.player, PlayerSubject::Never, "{event:?}");
                    with_player.insert(kind);
                }
                None => assert!(
                    shape.player != PlayerSubject::Named || on_object.contains(&kind),
                    "{event:?}"
                ),
            }
            assert!(
                shape.object || event.subject_pre.or(event.subject_post).is_none(),
                "{event:?}"
            );
        }
    }
    for kind in [
        EventKind::Drawn,
        EventKind::Discarded,
        EventKind::Milled,
        EventKind::LifeGained,
        EventKind::LifeLost,
        EventKind::TokenCreated,
        EventKind::CountersPut,
        EventKind::CountersRemoved,
    ] {
        assert!(with_player.contains(&kind), "{kind:?}");
        assert_eq!(subject_shape(kind).player, PlayerSubject::Named, "{kind:?}");
    }
}

// REQ-EVENT-002, REQ-DSL-006: CR 603.2, 109.5. On each kind with a subject player, CONTROLLER is
// that player and nobody else; on every other kind it matches nothing, even if the occurrence
// has a player.
#[test]
fn req_event_002_controller_names_the_subject_player() {
    for &kind in EventKind::ALL {
        let event = TriggerEvent::new(vec![kind])
            .with_player(p(1))
            .with_object(Some(o(7)), Some(o(8)));
        let want: &[u64] = match subject_shape(kind).player {
            PlayerSubject::Named => &[1],
            PlayerSubject::Incidental | PlayerSubject::Never => &[],
        };
        assert_eq!(
            triggering(kind, &ReferenceAST::Controller, &event),
            want,
            "{kind:?}"
        );
        let nobody = TriggerEvent::new(vec![kind]).with_object(Some(o(7)), Some(o(8)));
        assert!(triggering(kind, &ReferenceAST::Controller, &nobody).is_empty());
    }
}

// REQ-EVENT-002, REQ-DSL-006: CR 119.3, 119.9, 120.3a, 120.8. Life gained and lost, by an effect
// or by damage; no life or damage of 0 is no event.
#[test]
fn req_event_002_controller_gains_or_loses_life() {
    let life = |delta| {
        executed(
            GameEvent::LifeChange {
                player: p(1),
                delta,
            },
            Outcome::Applied,
        )
    };
    let damage = |amount| {
        executed(
            GameEvent::Damage {
                source: Some(o(2)),
                source_controller: Some(p(2)),
                target: DamageTarget::Player(p(1)),
                amount,
                combat: true,
            },
            Outcome::Applied,
        )
    };
    let count = |kind, event| {
        events_from_batch(&batch_of(vec![event]))
            .iter()
            .flat_map(|e| triggering(kind, &ReferenceAST::Controller, e))
            .collect::<Vec<_>>()
    };
    for (event, gained, lost) in [
        (life(3), vec![1], vec![]),
        (life(-3), vec![], vec![1]),
        (life(0), vec![], vec![]),
        (damage(3), vec![], vec![1]),
        (damage(0), vec![], vec![]),
    ] {
        assert_eq!(count(EventKind::LifeGained, event.clone()), gained);
        assert_eq!(count(EventKind::LifeLost, event.clone()), lost);
        // The source of the damage is the subject of DAMAGE_DEALT, not the player.
        assert!(count(EventKind::DamageDealt, event).is_empty());
    }
}

// REQ-EVENT-002, REQ-DSL-006: CR 603.2, 111.2, 121.1. The kind of the matcher decides, not the
// other kinds of the occurrence. A player group still matches either kind.
#[test]
fn req_event_002_the_matchers_own_kind_decides() {
    let token = TriggerEvent::new(vec![EventKind::TokenCreated, EventKind::Enters])
        .with_object(None, Some(o(8)))
        .with_player(p(1));
    let draw = TriggerEvent::new(vec![EventKind::Drawn, EventKind::ZoneChange])
        .with_object(Some(o(7)), Some(o(8)))
        .with_player(p(1));
    for (event, named, other) in [
        (token, EventKind::TokenCreated, EventKind::Enters),
        (draw, EventKind::Drawn, EventKind::ZoneChange),
    ] {
        let you = ReferenceAST::Controller;
        assert_eq!(triggering(named, &you, &event), [1]);
        assert!(triggering(other, &you, &event).is_empty());
        for kind in [named, other] {
            let group = EventSubject::Players(PlayerGroup::AllPlayers);
            let mut env = FakeEnv::new().post(reg(1, 2, "a1", with_subject(matcher(kind), group)));
            env.players.insert((StateView::PostEvent, p(1)));
            assert_eq!(run(&env, std::slice::from_ref(&event)).len(), 1, "{kind:?}");
        }
    }
}

// REQ-EVENT-002, REQ-DSL-006: CR 603.2. SELF is still the drawn card or the cast spell, whoever
// drew or cast it.
#[test]
fn req_event_002_object_references_keep_naming_the_object() {
    for kind in [EventKind::Drawn, EventKind::Cast, EventKind::LifeLost] {
        for (object, player) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            let event = TriggerEvent::new(vec![kind])
                .with_object(Some(o(object)), Some(o(object)))
                .with_player(p(player));
            assert_eq!(triggering(kind, &ReferenceAST::SelfRef, &event), [object]);
        }
        let no_object = TriggerEvent::new(vec![kind]).with_player(p(1));
        assert!(triggering(kind, &ReferenceAST::SelfRef, &no_object).is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// Modes with a cost (#447): CR 603.3c, 603.3d
// ---------------------------------------------------------------------------------------------

/// Every slot has `legal` legal targets, and some X opens every mode if `x_opens`.
struct ModePlaces {
    legal: u64,
    x_opens: bool,
}

impl PlacementEnv for ModePlaces {
    fn x_opens_mode(&self, _trigger: &PendingTrigger, _mode: u32) -> bool {
        self.x_opens
    }

    fn legal_targets(
        &self,
        _trigger: &PendingTrigger,
        _mode: Option<usize>,
        _slot: usize,
        _stacked: &[StackedTrigger],
    ) -> Vec<ChoiceTarget> {
        (1..=self.legal)
            .map(|n| ChoiceTarget::Object(o(n)))
            .collect()
    }
}

/// A slot that needs from `min` to `max` targets.
fn target_slot(min: u32, max: u32) -> TargetSlotAST {
    TargetSlotAST {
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
        selector: self_sel(),
        min,
        max,
    }
}

/// A mode, with a cost if `costed`.
fn choice_mode(id: &str, costed: bool, slot: Option<TargetSlotAST>) -> ModeAST {
    ModeAST {
        id: id.to_owned(),
        cost: costed.then(|| vec![CostAST::TapSource]),
        targets: slot.map(|s| vec![s]),
        effect: Vec::new(),
    }
}

/// A waiting trigger with `min` to `max` of `modes`.
fn modal(min: u32, max: u32, modes: Vec<ModeAST>) -> PendingTrigger {
    let mut a = ability("modal", Trigger::Event(matcher(EventKind::Enters)));
    a.modes = Some(ModeSetAST {
        max_value: None,
        different_targets: None,
        or_none: None,
        once_group: None,
        min,
        max,
        once_per: None,
        conditional: None,
        x_bound: None,
        random: None,
        repeats_allowed: None,
        modes,
    });
    PendingTrigger::from_waiting(waiting(1, 1), &a, TriggerOrigin::Event)
}

/// Places `t`. The labels of the modes offered, if they were, and the placement after the last of
/// them is chosen.
fn place_modal(env: &ModePlaces, t: &PendingTrigger) -> (Option<Vec<String>>, TriggerPlacement) {
    let mut session = ChoiceSession::start(
        Untouched,
        |_: &mut Untouched, ctx: &mut ChoiceContext<'_>| {
            place_triggers(env, ctx, &[p(1)], vec![t.clone()])
        },
    )
    .expect("start");
    let mut offered = None;
    loop {
        let r = match session.status() {
            Status::Done { output, .. } => return (offered, output.clone()),
            Status::Pending(r) => r.clone(),
        };
        let answer = match &r.payload {
            ChoicePayload::ChooseModes {
                labels, mode_costs, ..
            } => {
                assert!(mode_costs.is_empty());
                offered = Some(labels.clone());
                ChoiceResponse::SelectModes {
                    modes: vec![u32::try_from(labels.len() - 1).expect("index")],
                }
            }
            _ => r.default_on_timeout.clone(),
        };
        session.submit(r.request_id, answer).expect("accepted");
    }
}

/// Placement doesn't touch the state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Untouched;

impl Transactional for Untouched {
    fn state_hash(&self) -> Digest {
        sha256(b"")
    }

    fn priority_player(&self) -> Option<PlayerId> {
        None
    }

    fn carry_durable(restored: Self, _before: &Self, _after: &Self) -> Self {
        restored
    }
}

/// REQ-EVENT-002, REQ-DSL-006, CR 603.3c, 603.3d: a mode with a cost isn't offered, wherever it
/// stands. The others are, and the answer names the mode that was meant. An X that would open the
/// costed mode doesn't bring it back, and its malformed slot harms nothing.
#[test]
fn req_event_002_cr_603_3c_modes_with_a_cost_are_not_offered() {
    let places = |x_opens| ModePlaces { legal: 1, x_opens };
    let t = modal(
        1,
        2,
        vec![
            choice_mode("a", true, None),
            choice_mode("b", false, None),
            choice_mode("c", true, Some(target_slot(3, 3))),
            choice_mode("d", false, None),
            choice_mode("e", true, Some(target_slot(2, 1))),
        ],
    );
    for x_opens in [false, true] {
        let (offered, placed) = place_modal(&places(x_opens), &t);
        assert_eq!(offered, Some(vec!["b".to_owned(), "d".to_owned()]));
        assert!(placed.removed.is_empty());
        assert_eq!(placed.stacked.len(), 1);
        assert_eq!(placed.stacked[0].modes, [3]);
    }
}

/// REQ-EVENT-002, CR 603.3c, 700.2: two modes that need different targets can't share the only one.
#[test]
fn req_event_002_cr_700_2_modes_with_different_targets() {
    let mode = |id: &str| choice_mode(id, false, Some(target_slot(1, 1)));
    let mut t = modal(2, 2, vec![mode("a"), mode("b")]);
    if let Some(set) = &mut t.modes {
        set.different_targets = Some(true);
    }
    let env = ModePlaces {
        legal: 1,
        x_opens: false,
    };
    let (_, placed) = place_modal(&env, &t);
    assert!(placed.stacked.is_empty());
    assert_eq!(placed.removed.len(), 1);
}

/// REQ-EVENT-002, CR 603.3c, 700.2b (docs/DECISIONS.md "#447"): with too few modes left a trigger
/// that lost a mode for its cost is removed for its definition, and one that lost none for its
/// targets.
#[test]
fn req_event_002_cr_603_3c_too_few_modes_without_a_cost_remove_the_trigger() {
    let far = || Some(target_slot(2, 2));
    let cases = [
        // None is left.
        (
            1,
            vec![choice_mode("a", true, None)],
            RemovedReason::DefinitionError,
        ),
        (
            0,
            vec![choice_mode("a", true, None)],
            RemovedReason::DefinitionError,
        ),
        // Fewer than the minimum are left.
        (
            2,
            vec![choice_mode("a", true, None), choice_mode("b", false, None)],
            RemovedReason::DefinitionError,
        ),
        // The other one has no legal targets.
        (
            1,
            vec![choice_mode("a", false, far()), choice_mode("b", true, None)],
            RemovedReason::DefinitionError,
        ),
        // Only targets are missing.
        (
            1,
            vec![
                choice_mode("a", false, far()),
                choice_mode("b", false, far()),
            ],
            RemovedReason::NoLegalTargets,
        ),
        (
            2,
            vec![
                choice_mode("a", false, far()),
                choice_mode("b", false, None),
            ],
            RemovedReason::NoLegalTargets,
        ),
    ];
    let env = ModePlaces {
        legal: 1,
        x_opens: false,
    };
    for (min, modes, reason) in cases {
        let t = modal(min, 2, modes);
        let (offered, placed) = place_modal(&env, &t);
        assert_eq!(offered, None, "{t:?}");
        assert!(placed.stacked.is_empty(), "{t:?}");
        let reasons: Vec<_> = placed.removed.iter().map(|r| r.reason).collect();
        assert_eq!(reasons, [reason], "{t:?}");
    }
    // CR 603.3d. The targets of the ability itself come first.
    let mut t = modal(
        1,
        1,
        vec![choice_mode("a", true, None), choice_mode("b", false, None)],
    );
    t.targets = vec![target_slot(2, 2)];
    let (_, placed) = place_modal(&env, &t);
    assert_eq!(placed.removed[0].reason, RemovedReason::NoLegalTargets);
}

/// REQ-EVENT-002. Detection uses the pre-event permanent even on its own departure,
/// while effects can address the moved object (CR 400.7, 603.10a).
#[test]
fn req_event_002_departure_reference_and_group_replay() {
    let matcher = with_bind(
        with_bind(
            with_subject(
                matcher(EventKind::Dies),
                EventSubject::Object(creature_sel()),
            ),
            "object",
            "$before",
        ),
        "objectAfter",
        "$after",
    );
    let mut env = FakeEnv::new()
        .creature(StateView::PreEvent, 1)
        .creature(StateView::PreEvent, 3)
        .creature(StateView::PostEvent, 6)
        .pre(reg(1, 1, "single", matcher.clone()))
        .pre(reg(
            1,
            1,
            "batch",
            with_batch(matcher, DslEventBatch::OneOrMore),
        ));
    let events = [1, 3, 5].map(|id| {
        zone_event(
            vec![EventKind::Dies],
            id,
            id + 1,
            Zone::Battlefield,
            Zone::Graveyard,
        )
    });
    let got = run(&env, &events);
    assert_eq!(got, run(&env, &events));
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].event_indices, [0, 1]);
    assert_eq!(
        got[0].bindings["$after"],
        EventField::Objects(vec![o(2), o(4)])
    );
    for (t, id) in got[1..].iter().zip([1, 3]) {
        assert_eq!(t.bindings["$before"], EventField::Object(o(id)));
        assert_eq!(t.bindings["$after"], EventField::Object(o(id + 1)));
    }
    env.pre[0].controller = p(2);
    assert_eq!(run(&env, &events)[1].controller, p(2));
    assert_eq!(got[1].controller, p(1));
}

/// REQ-EVENT-002. Per-creature blocked transitions are neither per blocker
/// nor one per whole declaration (CR 509.3c).
#[test]
fn req_event_002_blocked_transitions() {
    let transition = with_filter(
        matcher(EventKind::BecomesBlocked),
        "firstBlock",
        FilterValue::Bool(true),
    );
    let env = FakeEnv::new().post(reg(1, 1, "transition", transition));
    let events = [(2, false), (2, false), (3, false), (4, true)].map(|(id, previous)| {
        TriggerEvent::new(vec![EventKind::BecomesBlocked])
            .with_object(Some(o(id)), Some(o(id)))
            .with_field(
                "alreadyBlocked",
                EventField::Value(FilterValue::Bool(previous)),
            )
    });
    let got = run(&env, &events);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].event_indices, [0]);
    assert_eq!(got[1].event_indices, [2]);
}

#[test]
fn req_event_002_per_recipient() {
    let received = with_batch(
        with_bind(
            with_filter(
                matcher(EventKind::DamageDealt),
                "perRecipient",
                FilterValue::Bool(true),
            ),
            "recipient",
            "$actor",
        ),
        DslEventBatch::OneOrMore,
    );
    let received = with_bind(received, "amount", "$eventAmount");
    let env = FakeEnv::new().post(reg(1, 1, "received", received));
    let events = [(2, 3), (4, 5), (6, 3)].map(|(source, target)| {
        TriggerEvent::new(vec![EventKind::DamageDealt])
            .with_object(Some(o(source)), Some(o(source)))
            .with_field("recipient", EventField::Object(o(target)))
            .with_field("amount", EventField::Value(FilterValue::Int(3)))
    });
    let got = run(&env, &events);
    assert_eq!(got.len(), 2);
    assert_eq!(
        got[0].bindings["$eventAmount"],
        EventField::Value(FilterValue::Int(6))
    );
    assert_eq!(
        got[1].bindings["$eventAmount"],
        EventField::Value(FilterValue::Int(3))
    );
    assert_eq!(got[0].event_indices, [0, 2]);
    assert_eq!(got[1].event_indices, [1]);
    assert_eq!(got[0].bindings["$actor"], EventField::Object(o(3)));
    // A matching player and permanent may have equal numeric ids.
    let mut mixed = events.to_vec();
    mixed.extend([3, 5, 3].map(|player| {
        TriggerEvent::new(vec![EventKind::DamageDealt])
            .with_object(Some(o(2)), Some(o(2)))
            .with_field("recipient", EventField::Player(p(player)))
            .with_field("amount", EventField::Value(FilterValue::Int(2)))
    }));
    let got = run(&env, &mixed);
    assert_eq!(got.len(), 4);
    assert_eq!(got[0].event_indices, [0, 2]);
    assert_eq!(got[2].event_indices, [3, 5]);
    assert_eq!(got[2].bindings["$actor"], EventField::Player(p(3)));
    assert_eq!(
        got[2].bindings["$eventAmount"],
        EventField::Value(FilterValue::Int(4))
    );
}

#[test]
fn req_event_002_attack_threshold_counts_one_declaration() {
    let threshold = with_filter(
        matcher(EventKind::Attacks),
        "minAttackers",
        FilterValue::Int(3),
    );
    let env = FakeEnv::new().post(reg(1, 1, "threshold", threshold));
    let events = [2, 3, 4].map(|id| {
        TriggerEvent::new(vec![EventKind::Attacks]).with_object(Some(o(id)), Some(o(id)))
    });
    assert!(run(&env, &events[..2]).is_empty());
    assert_eq!(run(&env, &events).len(), 3);
    assert!(run(&env, &events[1..]).is_empty());
}

#[test]
fn req_event_002_minimum_counts_matching_events_only() {
    let matcher = with_batch(
        with_filter(
            matcher(EventKind::Attacks),
            "minEvents",
            FilterValue::Int(2),
        ),
        DslEventBatch::OneOrMore,
    );
    let env = FakeEnv::new().post(reg(1, 1, "attack", matcher));
    let events = [EventKind::Attacks, EventKind::Blocks, EventKind::Attacks]
        .map(|kind| TriggerEvent::new(vec![kind]));
    assert!(run(&env, &events[..2]).is_empty());
    let got = run(&env, &events);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, [0, 2]);
}

/// CR 509.3b–d. New simultaneous pairs remain a batch occurrence
/// even if they do not represent a new blocked transition.
#[test]
fn req_event_002_grouped_blocking_pairs_are_not_transitions() {
    let matcher = with_batch(
        with_filter(
            matcher(EventKind::BecomesBlocked),
            "by",
            FilterValue::Int(3),
        ),
        DslEventBatch::OneOrMore,
    );
    let env = FakeEnv::new().post(reg(1, 1, "pair", matcher));
    let event = TriggerEvent::new(vec![EventKind::BecomesBlocked])
        .with_object(Some(o(1)), Some(o(1)))
        .with_field("alreadyBlocked", EventField::Value(FilterValue::Bool(true)))
        .with_field("by", EventField::Value(FilterValue::Int(3)));
    let got = run(&env, &[event.clone(), event]);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event_indices, [0, 1]);
}

/// REQ-EVENT-002, REQ-NET-003. CR 603.3d. Two individually
/// fillable slots can still have no legal joint answer.
#[test]
fn req_event_002_previous_targets_apply_at_placement_and_mode_selection() {
    let mut other = target_slot(1, 1);
    other.slot = 1;
    other.previous = Some(fineprint_dsl::ability::PreviousTarget::Different);
    let pair = vec![target_slot(1, 1), other];
    let mut ability = modal(1, 1, vec![choice_mode("only", false, None)]);
    ability.modes = None;
    ability.targets = pair.clone();
    let mut paired = choice_mode("pair", false, None);
    paired.targets = Some(pair);
    let modes = modal(1, 1, vec![choice_mode("plain", false, None), paired]);
    let one = ModePlaces {
        legal: 1,
        x_opens: false,
    };
    let two = ModePlaces {
        legal: 2,
        x_opens: false,
    };
    let (_, none) = place_modal(&one, &ability);
    assert_eq!(none.removed[0].reason, RemovedReason::NoLegalTargets);
    let (_, plain) = place_modal(&one, &modes);
    assert_eq!(plain.stacked[0].modes, vec![0]);
    let expected = vec![
        vec![ChoiceTarget::Object(o(1))],
        vec![ChoiceTarget::Object(o(2))],
    ];
    for trigger in [&ability, &modes] {
        let (_, valid) = place_modal(&two, trigger);
        assert_eq!(valid.stacked[0].targets, expected);
        assert_eq!(place_modal(&two, trigger).1, valid);
    }
}
