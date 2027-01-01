// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Executed events normalised for trigger matching (REQ-EVENT-002, CR 603.2).

use std::collections::BTreeMap;

use fineprint_base::encode::{CanonicalEncode, put_variant};
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::{EventKind, FilterValue};
use fineprint_dsl::expr::Zone;

use crate::events::{
    CounterTarget, DamageTarget, ExecutedBatch, ExecutedEvent, GameEvent, Outcome, ZoneChangeCause,
};
use crate::memory::LkiStore;
use crate::zones::{Moved, ZoneKind};

/// A value of an event field, usable in `filters` and `bind` (REQ-EVENT-002).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventField {
    /// An object (its id in the view the field is read in).
    Object(ObjectId),
    /// All object occurrences bound by an explicitly grouped matcher (CR 603.2c).
    Objects(Vec<ObjectId>),
    /// A player.
    Player(PlayerId),
    /// Several players, such as those who voted alike.
    Players(Vec<PlayerId>),
    /// A plain value compared with a filter value of the same variant.
    Value(FilterValue),
}

impl crate::rename::Rename for EventField {
    fn rename(&mut self, to: &mut dyn crate::rename::Names) {
        match self {
            Self::Object(a) => {
                a.rename(to);
            }
            Self::Objects(a) => {
                a.rename(to);
            }
            Self::Player(_) | Self::Players(_) | Self::Value(_) => (),
        }
    }
}

impl CanonicalEncode for EventField {
    /// `Object` 0, `Player` 1, `Value` 2, `Objects` 3 or `Players` 4, then the value.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            EventField::Object(id) => {
                put_variant(out, 0);
                id.encode_canonical(out);
            }
            EventField::Player(id) => {
                put_variant(out, 1);
                id.encode_canonical(out);
            }
            EventField::Value(value) => {
                put_variant(out, 2);
                crate::layers::put_typed(out, value);
            }
            EventField::Objects(ids) => {
                put_variant(out, 3);
                ids.encode_canonical(out);
            }
            EventField::Players(ids) => {
                put_variant(out, 4);
                ids.encode_canonical(out);
            }
        }
    }
}

/// One occurrence of an event, normalised for matching (REQ-EVENT-002). One executed event is
/// zero or more `TriggerEvent`s (damage dealt to a player is also its life loss, CR 120.3a);
/// an event with several occurrences (CR 603.2c) arrives as several executed events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerEvent {
    /// Every [`EventKind`] this occurrence is an instance of (matching is by membership).
    pub kinds: Vec<EventKind>,
    /// The subject object's id in the pre-event state.
    pub subject_pre: Option<ObjectId>,
    /// The subject object's id in the post-event state (a new id after a zone change).
    pub subject_post: Option<ObjectId>,
    /// The subject player.
    pub subject_player: Option<PlayerId>,
    /// Named event fields for `filters` and `bind`.
    pub fields: BTreeMap<String, EventField>,
}

crate::rename::rename_ids!(TriggerEvent { subject_pre, subject_post, fields } keep { kinds, subject_player });

impl TriggerEvent {
    /// An occurrence of `kinds` with no subject and no field.
    #[must_use]
    pub fn new(kinds: Vec<EventKind>) -> TriggerEvent {
        TriggerEvent {
            kinds,
            subject_pre: None,
            subject_post: None,
            subject_player: None,
            fields: BTreeMap::new(),
        }
    }

    /// This occurrence with the subject object's pre-event id `pre` and post-event id `post`.
    #[must_use]
    pub fn with_object(self, pre: Option<ObjectId>, post: Option<ObjectId>) -> TriggerEvent {
        TriggerEvent {
            subject_pre: pre,
            subject_post: post,
            ..self
        }
    }

    /// This occurrence with the subject player `player`.
    #[must_use]
    pub fn with_player(self, player: PlayerId) -> TriggerEvent {
        TriggerEvent {
            subject_player: Some(player),
            ..self
        }
    }

    /// This occurrence with field `key` set to `value` (replacing any earlier value).
    #[must_use]
    pub fn with_field(mut self, key: &str, value: EventField) -> TriggerEvent {
        self.fields.insert(key.to_owned(), value);
        self
    }

    /// The player this occurrence affects, by which a `batchBy: "PLAYER"` matcher groups a
    /// batch (REQ-EVENT-002, CR 603.2c, CR 700.1): the subject player (whose card was milled or
    /// discarded, CR 701.9a; who sacrificed, CR 701.21a), otherwise the player in the field
    /// `recipient` (who was dealt the damage, CR 120.3a) or the directly attacked
    /// `defender` (CR 508.1b). An attack on a permanent has no attacked player.
    #[must_use]
    pub fn affected_player(&self) -> Option<PlayerId> {
        self.subject_player
            .or_else(|| match self.fields.get("recipient") {
                Some(EventField::Player(p)) => Some(*p),
                _ => None,
            })
            .or_else(|| match self.fields.get("defender") {
                Some(EventField::Player(p)) if self.kinds.contains(&EventKind::Attacks) => Some(*p),
                _ => None,
            })
    }

    /// This occurrence with the subject object `object` in both views.
    fn with_same_object(self, object: ObjectId) -> TriggerEvent {
        self.with_object(Some(object), Some(object))
    }

    /// This occurrence with field `key` set to the integer `value`.
    fn with_int(self, key: &str, value: i64) -> TriggerEvent {
        self.with_field(key, EventField::Value(FilterValue::Int(value)))
    }
}

/// How the occurrences of an [`EventKind`] carry a subject player
/// ([`TriggerEvent::subject_player`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayerSubject {
    /// Whenever the player is there, it is the one who acted or was affected, so a reference
    /// subject can name it.
    Named,
    /// The player belongs to another kind of the same occurrence, such as the creator of a token
    /// that enters. Only a player group matches it.
    Incidental,
    /// No occurrence has a player.
    Never,
}

/// What an event subject of one [`EventKind`] can match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SubjectShape {
    /// The subject player.
    pub(crate) player: PlayerSubject,
    /// False if no occurrence has a subject object.
    pub(crate) object: bool,
}

/// The one table of what the occurrences of `kind` have as their subject (REQ-EVENT-002,
/// REQ-DSL-006, CR 603.2). It describes every place that builds a [`TriggerEvent`], here and in
/// the live host; a new one has to agree with it.
pub(crate) fn subject_shape(kind: EventKind) -> SubjectShape {
    use EventKind as K;
    let (player, object) = match kind {
        // CR 121.1, 701.9a, 701.17a, 701.21a: who drew, discarded, milled or sacrificed.
        K::Drawn | K::Discarded | K::Milled | K::Sacrificed => (PlayerSubject::Named, true),
        // CR 702.29c, 702.29d: who cycled the card. It is one occurrence with the discard.
        K::Cycled => (PlayerSubject::Named, true),
        // CR 701.43. The exerting player and the exerted permanent.
        K::Exerted | K::StickerPlaced => (PlayerSubject::Named, true),
        // CR 115.1. A player who became a target. An object that did has no player here.
        K::BecameTarget => (PlayerSubject::Named, true),
        // EXT-DIGITAL. The player and the post-action object.
        K::Sought | K::Conjured | K::Specialized => (PlayerSubject::Named, true),
        K::CardPlayed | K::EchoPaid => (PlayerSubject::Named, true),
        K::SearchedLibrary | K::Shuffled => (PlayerSubject::Named, false),
        K::DungeonCompleted
        | K::Proliferated
        | K::EvidenceCollected
        | K::Foraged
        | K::Discovered
        | K::ManifestedDread
        | K::Clashed
        | K::Voted
        | K::GiftGiven
        | K::Earthbend
        | K::Firebend
        | K::Airbend
        | K::Investigated
        | K::TargetsChosen
        | K::EmpoweredAlly
        | K::ChanceDecided
        | K::Learned
        | K::PlayerLost => (PlayerSubject::Named, false),
        // The player who may cast it, and the card in exile.
        K::Plotted => (PlayerSubject::Named, true),
        // Who paid, and the permanent. The player or permanent that would have been damaged.
        K::CumulativeUpkeepPaid | K::DamagePrevented => (PlayerSubject::Named, true),
        // The creature, and the player who controls it.
        K::EnteredAttacking => (PlayerSubject::Named, true),
        // CR 111.2: the creator of the token.
        K::TokenCreated => (PlayerSubject::Named, true),
        // CR 112.2: who cast the spell or activated the ability, or controlled the ability that
        // resolved.
        K::Cast | K::Activated | K::Resolved | K::SpecialActionTaken => {
            (PlayerSubject::Named, true)
        }
        // CR 707.10. The player putting the copy onto the stack.
        K::Copied => (PlayerSubject::Named, true),
        // CR 119.3, 120.3a: who lost the life. The object is the source of the damage, if any
        // (CR 120.1).
        K::LifeLost => (PlayerSubject::Named, true),
        // CR 119.3, 119.9: who gained the life. The event does not say from what.
        K::LifeGained => (PlayerSubject::Named, false),
        // The player who got or lost the counters. Counters on an object have no player.
        K::CountersPut | K::CountersRemoved => (PlayerSubject::Named, true),
        // The new controller.
        K::ControlChanged => (PlayerSubject::Named, true),
        // The player who has the designation or did what it stands for. One that only an object
        // has, and day or night, has no player.
        K::DesignationGained => (PlayerSubject::Named, true),
        // The player who did it, or who controls the creature that did.
        K::Explore
        | K::Connived
        | K::Trained
        | K::Evolved
        | K::Fought
        | K::WonFight
        | K::Blight
        | K::Mutated
        | K::ChaosEnsues
        | K::RolledDie
        | K::FlippedCoin
        | K::Traveled => (PlayerSubject::Named, true),
        K::Scry
        | K::Surveil
        | K::Venture
        | K::Waterbend
        | K::CrimeCommitted
        | K::FacedDilemma
        | K::ManaExpended => (PlayerSubject::Named, false),
        // Other kinds of a draw, discard, mill or sacrifice, or of the creation of a token.
        K::ZoneChange
        | K::Enters
        | K::Dies
        | K::LeavesBattlefield
        | K::PutIntoGraveyard
        | K::Exiled
        | K::ReturnedToHand => (PlayerSubject::Incidental, true),
        // The subject of damage is its source (CR 120.1); a damaged player is the field
        // `recipient`.
        K::DamageDealt
        | K::LeavesGraveyard
        | K::Destroyed
        | K::Countered
        | K::Attacks
        | K::AttacksAlone
        | K::Blocks
        | K::BecomesBlocked
        | K::AttackerUnblocked
        | K::Tapped
        | K::Untapped
        | K::Transformed
        | K::Converted
        | K::TurnedFaceUp
        | K::PhasedOut
        | K::PhasedIn
        | K::Attached
        | K::Unattached => (PlayerSubject::Never, true),
        // Nothing builds these occurrences yet, so whether they will have an object is open.
        K::Triggered | K::DamageDealtBatch => (PlayerSubject::Never, true),
    };
    SubjectShape { player, object }
}

/// The DSL zone of an engine zone kind.
pub(crate) fn dsl_zone(kind: ZoneKind) -> Zone {
    match kind {
        ZoneKind::Library => Zone::Library,
        ZoneKind::Hand => Zone::Hand,
        ZoneKind::Battlefield => Zone::Battlefield,
        ZoneKind::Graveyard => Zone::Graveyard,
        ZoneKind::Stack => Zone::Stack,
        ZoneKind::Exile => Zone::Exile,
        ZoneKind::Command => Zone::Command,
    }
}

/// The event kinds of a zone change from `from` to `to` with `cause` (CR 603.6a, CR 603.6c,
/// CR 603.10a, CR 701.6a). "Dies" is battlefield to graveyard. An exiled object exiled again
/// is only `EXILED`: it becomes a new object without changing zones (CR 400.8, CR 406.7).
fn zone_change_kinds(from: ZoneKind, to: ZoneKind, cause: ZoneChangeCause) -> Vec<EventKind> {
    let mut kinds = if from == ZoneKind::Exile && to == ZoneKind::Exile {
        // CR 400.8, CR 406.7
        vec![EventKind::Exiled]
    } else {
        moved_zone_kinds(from, to)
    };
    let by_cause = match cause {
        ZoneChangeCause::Sacrifice => Some(EventKind::Sacrificed),
        // CR 701.8b: destruction by an effect or by the CR 704.5g / CR 704.5h state-based
        // actions.
        ZoneChangeCause::Destroy | ZoneChangeCause::StateBasedDestroy => Some(EventKind::Destroyed),
        ZoneChangeCause::Discard => Some(EventKind::Discarded),
        ZoneChangeCause::Mill => Some(EventKind::Milled),
        // CR 701.6a, CR 603.10e
        ZoneChangeCause::CounterSpell => Some(EventKind::Countered),
        ZoneChangeCause::Other | ZoneChangeCause::Exile | ZoneChangeCause::StateBasedAction => None,
    };
    if let Some(kind) = by_cause {
        kinds.push(kind);
    }
    kinds
}

/// The zone-derived kinds of a move from `from` to `to` that is not exile to exile (CR 603.6a,
/// CR 603.6c, CR 603.10a).
fn moved_zone_kinds(from: ZoneKind, to: ZoneKind) -> Vec<EventKind> {
    use ZoneKind::{Battlefield, Exile, Graveyard, Hand, Library};
    let mut kinds = vec![EventKind::ZoneChange];
    let mut add = |cond: bool, kind: EventKind| {
        if cond {
            kinds.push(kind);
        }
    };
    // CR 603.6a
    add(to == Battlefield && from != Battlefield, EventKind::Enters);
    // CR 603.6c
    add(
        from == Battlefield && to != Battlefield,
        EventKind::LeavesBattlefield,
    );
    add(from == Battlefield && to == Graveyard, EventKind::Dies);
    add(
        to == Graveyard && from != Graveyard,
        EventKind::PutIntoGraveyard,
    );
    // CR 603.10a
    add(
        from == Graveyard && to != Graveyard,
        EventKind::LeavesGraveyard,
    );
    add(to == Exile && from != Exile, EventKind::Exiled);
    add(
        to == Hand && !matches!(from, Library | Hand),
        EventKind::ReturnedToHand,
    );
    kinds
}

/// The counter fields: `amount`, and `kind` when it is a valid filter name or, failing that, a
/// zone name (the DSL decodes a zone-named filter value as a zone, so `HAND` is kept as
/// [`FilterValue::Zone`]); `ANY`, empty and other invalid kinds are omitted.
fn counter_event(
    kinds: Vec<EventKind>,
    target: CounterTarget,
    kind: &str,
    amount: i64,
) -> TriggerEvent {
    let mut out = TriggerEvent::new(kinds).with_int("amount", amount);
    out = match target {
        CounterTarget::Object(o) => out.with_same_object(o),
        CounterTarget::Player(p) => out.with_player(p),
    };
    let value = match FilterValue::name(kind) {
        Ok(name) => Some(name),
        Err(_) => Zone::from_wire(kind).map(FilterValue::Zone),
    };
    if let Some(value) = value {
        out = out.with_field("kind", EventField::Value(value));
    }
    out
}

/// The zone-change occurrence of a move `m` with `kinds`: pre-event and post-event ids and the
/// `from`/`to` zone fields.
fn moved_event(kinds: Vec<EventKind>, m: &Moved) -> TriggerEvent {
    TriggerEvent::new(kinds)
        .with_object(Some(m.old), Some(m.new))
        .with_field(
            "from",
            EventField::Value(FilterValue::Zone(dsl_zone(m.from.kind()))),
        )
        .with_field(
            "to",
            EventField::Value(FilterValue::Zone(dsl_zone(m.to.kind()))),
        )
}

/// Appends the `TriggerEvent`s of one executed event to `out`: first the occurrences of the
/// event itself ([`own_trigger_events`]), then one `UNATTACHED` occurrence per attachment link
/// the event removed, in record order (CR 701.3d, CR 603.10c). An `Unattach` or
/// `UnattachFrom` already is that occurrence, so its records add nothing.
fn trigger_events(executed: &ExecutedEvent, lki: &LkiStore, out: &mut Vec<TriggerEvent>) {
    own_trigger_events(executed, lki, out);
    if matches!(
        executed.instance.event(),
        GameEvent::Unattach { .. } | GameEvent::UnattachFrom { .. }
    ) {
        return;
    }
    for record in &executed.unattached {
        // CR 701.3d, CR 603.10c
        out.push(unattached_event(record));
    }
}

/// The `UNATTACHED` occurrence of a removed link (CR 701.3d, CR 603.10c). Its field `host` is what
/// the attachment was attached to.
pub(crate) fn unattached_event(record: &crate::events::UnattachRecord) -> TriggerEvent {
    use crate::permanent::AttachTarget;
    let host = match record.host {
        AttachTarget::Permanent(id) | AttachTarget::Card(id) => EventField::Object(id),
        AttachTarget::Player(id) => EventField::Player(id),
    };
    TriggerEvent::new(vec![EventKind::Unattached])
        .with_same_object(record.attachment)
        .with_field("host", host)
}

/// Appends the occurrences of one executed event itself to `out` (none if no trigger can
/// match it), not counting the links it removed. `lki` supplies the sacrificing controller
/// (CR 701.21a).
fn own_trigger_events(executed: &ExecutedEvent, lki: &LkiStore, out: &mut Vec<TriggerEvent>) {
    let event = match executed.instance.event() {
        GameEvent::ZoneChange { cause, .. } => {
            let Outcome::ZoneChange(m) = &executed.outcome else {
                return;
            };
            // CR 400.7: a same-zone reposition keeps its id and is no zone change (exile and
            // command-zone re-entries get a new id, CR 400.8, CR 406.7, CR 400.10).
            if m.old == m.new {
                return;
            }
            let mut e = moved_event(zone_change_kinds(m.from.kind(), m.to.kind(), *cause), m);
            // CR 701.21a, CR 603.10a: the player who sacrificed it is its controller as it
            // last existed on the battlefield.
            match cause {
                ZoneChangeCause::Sacrifice => {
                    e.subject_player = lki.get(m.old).and_then(|r| r.controller());
                }
                // CR 701.9a, CR 701.17a: the player who discarded or milled the card owns the
                // hand or library it left.
                ZoneChangeCause::Discard | ZoneChangeCause::Mill => {
                    e.subject_player = m.from.owner();
                }
                _ => {}
            }
            e
        }
        // CR 121.1: a draw puts the top card of the library into the hand, a zone change too.
        GameEvent::Draw { player } => match &executed.outcome {
            Outcome::ZoneChange(m) if m.old != m.new => {
                let mut kinds = vec![EventKind::Drawn];
                kinds.extend(zone_change_kinds(
                    m.from.kind(),
                    m.to.kind(),
                    ZoneChangeCause::Other,
                ));
                moved_event(kinds, m).with_player(*player)
            }
            _ => TriggerEvent::new(vec![EventKind::Drawn]).with_player(*player),
        },
        GameEvent::Damage {
            source,
            source_controller,
            target,
            amount,
            combat,
        } => {
            let recipient = match target {
                DamageTarget::Player(p) => EventField::Player(*p),
                DamageTarget::Object(o) => EventField::Object(*o),
            };
            let mut damage = TriggerEvent::new(vec![EventKind::DamageDealt])
                .with_object(*source, *source)
                .with_field("combat", EventField::Value(FilterValue::Bool(*combat)))
                .with_int("amount", *amount)
                .with_field("recipient", recipient.clone());
            if let Some(controller) = source_controller {
                damage = damage.with_field("damageController", EventField::Player(*controller));
            }
            if let Outcome::ExcessDamage { excess } = executed.outcome {
                damage = damage.with_int("excess", excess);
            }
            out.push(damage);
            // CR 120.3a, CR 120.4b/c: damage dealt to a player is then processed into that
            // much life loss, a second event. CR 120.8: 0 damage is no damage. CR 120.3b,
            // CR 603.2g: the executor reports damage that caused no life loss.
            match target {
                DamageTarget::Player(p)
                    if *amount > 0 && executed.outcome != Outcome::DamageWithoutLifeLoss =>
                {
                    let lost = match executed.outcome {
                        Outcome::DamageWithLifeLoss { lost } => lost,
                        _ => *amount,
                    };
                    // The total can become more than it was.
                    let kind = match lost {
                        ..0 => EventKind::LifeGained,
                        _ => EventKind::LifeLost,
                    };
                    TriggerEvent::new(vec![kind])
                        .with_player(*p)
                        .with_int("amount", lost.saturating_abs())
                        .with_object(*source, *source)
                        .with_field("recipient", recipient)
                }
                _ => return,
            }
        }
        GameEvent::LifeChange { player, delta } => {
            let kind = match delta.signum() {
                1 => EventKind::LifeGained,
                -1 => EventKind::LifeLost,
                _ => return,
            };
            TriggerEvent::new(vec![kind])
                .with_player(*player)
                .with_int("amount", delta.checked_abs().unwrap_or(i64::MAX))
        }
        GameEvent::AddCounters {
            target,
            kind,
            amount,
        } => counter_event(vec![EventKind::CountersPut], *target, kind, *amount),
        GameEvent::RemoveCounters {
            target,
            kind,
            amount,
        } => {
            let removed = match executed.outcome {
                Outcome::CountersRemoved { removed } => removed,
                _ => *amount,
            };
            counter_event(vec![EventKind::CountersRemoved], *target, kind, removed)
        }
        GameEvent::Tap { object } => {
            TriggerEvent::new(vec![EventKind::Tapped]).with_same_object(*object)
        }
        GameEvent::Untap { object } => {
            TriggerEvent::new(vec![EventKind::Untapped]).with_same_object(*object)
        }
        GameEvent::TurnFaceUp { object } => {
            TriggerEvent::new(vec![EventKind::TurnedFaceUp]).with_same_object(*object)
        }
        // CR 111.2: the creator is the owner; CR 701.7a, CR 603.6a: the token enters the
        // battlefield (`to` is the battlefield; from no zone, so no `from` and no ZONE_CHANGE).
        GameEvent::CreateToken {
            owner, controller, ..
        } => {
            let token = match executed.outcome {
                Outcome::TokenCreated { object } => Some(object),
                _ => None,
            };
            TriggerEvent::new(vec![EventKind::TokenCreated, EventKind::Enters])
                .with_object(None, token)
                .with_player(*owner)
                .with_field(
                    "to",
                    EventField::Value(FilterValue::Zone(Zone::Battlefield)),
                )
                .with_field(
                    "controller",
                    EventField::Player(controller.unwrap_or(*owner)),
                )
        }
        GameEvent::Attach { attachment, target } => {
            // CR 701.3b–d. Lock the new host on this attachment, even if
            // the attachment is moved again before the trigger resolves.
            use crate::permanent::AttachTarget;
            let recipient = match *target {
                AttachTarget::Permanent(id) | AttachTarget::Card(id) => EventField::Object(id),
                AttachTarget::Player(id) => EventField::Player(id),
            };
            let mut event = TriggerEvent::new(vec![EventKind::Attached])
                .with_same_object(*attachment)
                .with_field("recipient", recipient);
            if matches!(target, AttachTarget::Permanent(_)) {
                event =
                    event.with_field("permanentHost", EventField::Value(FilterValue::Bool(true)));
            }
            event
        }
        // CR 701.3d, CR 603.10c: one occurrence for the event itself, whatever its records.
        GameEvent::Unattach { attachment } | GameEvent::UnattachFrom { attachment, .. } => {
            match executed
                .unattached
                .iter()
                .find(|r| r.attachment == *attachment)
            {
                Some(record) => unattached_event(record),
                None => {
                    TriggerEvent::new(vec![EventKind::Unattached]).with_same_object(*attachment)
                }
            }
        }
        // Turn structure, copy and face-down events have no event-matcher kind here.
        _ => return,
    };
    out.push(event);
}

/// Normalises one executed batch for trigger matching (REQ-EVENT-002, CR 603.2):
/// [`events_from_batch_with_lki`] with an empty [`LkiStore`], so a sacrifice has no subject
/// player.
#[must_use]
pub fn events_from_batch(batch: &ExecutedBatch) -> Vec<TriggerEvent> {
    events_from_batch_with_lki(batch, &LkiStore::new())
}

/// Normalises one executed batch for trigger matching (REQ-EVENT-002, CR 603.2): zero, one or
/// more [`TriggerEvent`]s per executed event, in batch order (the indices of the result are
/// the `event_indices` of [`WaitingTrigger`](super::WaitingTrigger)). Events with no mapping
/// of their own (turn, phase and step beginnings, becoming a copy, turning face down, zero
/// life change) and same-zone repositions that keep their id (CR 400.7) produce none; damage
/// dealt to a player produces the damage occurrence followed by its life-loss occurrence
/// (CR 120.3a), unless the executor reports [`Outcome::DamageWithoutLifeLoss`] (CR 120.3b).
/// The combat damage dealt to one player in the batch causes a single life-loss occurrence, after
/// the first damage occurrence, with the total; its subject is the source only if there is just one
/// (CR 510.2).
///
/// After an event's own occurrences come its lost attachment links
/// ([`ExecutedEvent::unattached`]): one `UNATTACHED` occurrence per record, in record order,
/// with the attachment as it was before the event as subject (CR 701.3d, CR 603.10c). So an
/// attach to a different host yields `ATTACHED` then `UNATTACHED`; a first attach only
/// `ATTACHED`; a permanent leaving the battlefield yields its zone-change occurrence, then
/// `UNATTACHED` for its own link, then for each permanent attached to it, ascending id. An
/// `Unattach` or `UnattachFrom` yields exactly one `UNATTACHED` occurrence from the event
/// itself and ignores its records, so no link is reported twice. `lki` is
/// the store the batch captured into: a sacrifice's subject player is the sacrificed object's
/// last known controller (CR 701.21a); without a record it is `None`.
#[must_use]
pub fn events_from_batch_with_lki(batch: &ExecutedBatch, lki: &LkiStore) -> Vec<TriggerEvent> {
    let mut out = Vec::new();
    // Where in `out` the loss of life of each player dealt combat damage is.
    let mut losses: BTreeMap<PlayerId, usize> = BTreeMap::new();
    for executed in &batch.events {
        let start = out.len();
        trigger_events(executed, lki, &mut out);
        if matches!(
            executed.instance.event(),
            GameEvent::Damage { combat: true, .. }
        ) && let Some(at) = (start..out.len()).find(|&i| out[i].kinds == [EventKind::LifeLost])
            && let Some(player) = out[at].subject_player
        {
            let Some(&first) = losses.get(&player) else {
                losses.insert(player, at);
                continue;
            };
            // CR 510.2, 603.2c. The simultaneous combat damage makes the player lose life once.
            let more = out.remove(at);
            let total = [&out[first], &more]
                .into_iter()
                .filter_map(|e| match e.fields.get("amount") {
                    Some(EventField::Value(FilterValue::Int(n))) => Some(*n),
                    _ => None,
                })
                .fold(0, i64::saturating_add);
            let merged = out[first].clone().with_int("amount", total);
            // No single source caused it.
            out[first] = if merged.subject_pre == more.subject_pre {
                merged
            } else {
                merged.with_object(None, None)
            };
        }
    }
    out
}
