// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Committed engine batches interleaved with host-only notifications (REQ-NET-004).
//! A marker at N follows N committed batches. The markers run inside the same
//! transaction as the operation, so a failed payment or rollback discards both.

use super::host::World;
use crate::events::{CounterTarget, DamageTarget, ExecutedEvent, GameEvent, Outcome};
use crate::permanent::AttachTarget;
use crate::triggers::{EventField, TriggerEvent};
use crate::view::{EventZone, Holder, OmniscientEvent as Event};
use crate::zones::ZoneKind;
use fineprint_dsl::ability::FilterValue;

pub(super) type Marker = (usize, Event);

/// The committed batches and the markers of one world that earlier calls reported.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Reported {
    pub(super) batches: usize,
    pub(super) markers: usize,
}

impl Reported {
    pub(super) fn of(world: &World) -> Self {
        Self {
            batches: world.events.log().len(),
            markers: world.play.domain.len(),
        }
    }

    /// Skips what the call that began a child of `world` already reported.
    pub(super) fn skip_resumed(&mut self, world: &World) {
        if let Some(r) = world.play.resumed {
            self.batches = self.batches.max(r.batches);
            self.markers = self.markers.max(r.markers);
        }
    }

    /// The events `world` has executed since.
    pub(super) fn events(self, world: &World) -> impl Iterator<Item = ExecutedEvent> + '_ {
        let from = u64::try_from(self.batches).unwrap_or(u64::MAX);
        let batches = world.events.log().batches_since(from);
        batches.iter().flat_map(|b| b.events.iter().cloned())
    }
}

impl World {
    pub(super) fn publish(&mut self, event: Event) {
        // CR 734.1. Revealing a card from a library is not reversed.
        if let Event::CardRevealed { object } = event
            && self
                .zones
                .object(object)
                .is_some_and(|o| o.zone.kind() == crate::zones::ZoneKind::Library)
        {
            self.note_library_touched();
        }
        self.play.domain.push((self.events.log().len(), event));
    }

    /// CR 705, 706. Publishes the die roll or coin flip that `occurrence` records. A die that
    /// shows symbols has no number to publish.
    pub(super) fn publish_chance(&mut self, occurrence: &TriggerEvent) {
        let Some(player) = occurrence.subject_player else {
            return;
        };
        let int = |key: &str| match occurrence.fields.get(key) {
            Some(EventField::Value(FilterValue::Int(n))) => Some(*n),
            _ => None,
        };
        let flag = |key: &str| match occurrence.fields.get(key) {
            Some(EventField::Value(FilterValue::Bool(b))) => Some(*b),
            _ => None,
        };
        if let (Some(sides), Some(natural), Some(result)) =
            (int("sides"), int("natural"), int("result"))
        {
            self.publish(Event::DieRolled {
                player,
                sides,
                natural,
                result,
            });
        } else if let Some(heads) = flag("heads") {
            self.publish(Event::CoinFlipped {
                player,
                heads,
                won: flag("won"),
            });
        }
    }
}

pub(super) fn collect(
    world: &World,
    logged: usize,
    markers: Vec<Marker>,
    mut out: Vec<Event>,
) -> Vec<Event> {
    let mut markers = markers.into_iter().peekable();
    let from = u64::try_from(logged).unwrap_or(u64::MAX);
    for (offset, batch) in world.events.log().batches_since(from).iter().enumerate() {
        while let Some((_, event)) = markers.next_if(|(n, _)| *n <= logged + offset) {
            out.push(event);
        }
        for event in &batch.events {
            committed(event, &mut out);
        }
    }
    out.extend(markers.map(|(_, event)| event));
    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    out.push(trace(world));
    out
}

#[cfg(any(debug_assertions, feature = "rules-trace"))]
fn trace(world: &World) -> Event {
    use super::host::Board;
    use crate::layers::{OrderItem, Selection};
    use crate::state::GameEnvironment;
    use crate::view::{RulesTraceInput, TraceEffect, TraceLayerStep};
    use crate::zones::ZoneId;

    let mut trace = RulesTraceInput {
        layer_order: Vec::new(),
        dependency_loops_resolved: Vec::new(),
        replacement_tier_choices: Vec::new(),
    };
    let board = Board::of(world);
    let env = GameEnvironment::new(&world.game, &board);
    for id in world.zones.contents(ZoneId::Battlefield) {
        // Inspection can never turn an accepted action into an error.
        if let Ok(steps) = super::contributions(&env, id, |_| true) {
            for entry in steps {
                if let OrderItem::Effect(effect) = entry.step.item {
                    let effect = TraceEffect {
                        effect,
                        source: entry.source,
                    };
                    if entry.step.selection == Selection::Loop {
                        trace.dependency_loops_resolved.push(vec![effect]);
                    }
                    if entry.step.applied {
                        trace.layer_order.push(TraceLayerStep {
                            layer: format!("{:?}", entry.step.layer),
                            effect,
                        });
                    }
                }
            }
        }
    }
    Event::RulesTrace(trace)
}

pub(super) fn zone(kind: ZoneKind) -> EventZone {
    match kind {
        ZoneKind::Library => EventZone::Library,
        ZoneKind::Hand => EventZone::Hand,
        ZoneKind::Battlefield => EventZone::Battlefield,
        ZoneKind::Graveyard => EventZone::Graveyard,
        ZoneKind::Stack => EventZone::Stack,
        ZoneKind::Exile => EventZone::Exile,
        ZoneKind::Command => EventZone::Command,
    }
}

pub(super) fn attachment(target: AttachTarget) -> Holder {
    match target {
        AttachTarget::Player(p) => Holder::Player(p),
        AttachTarget::Permanent(o) | AttachTarget::Card(o) => Holder::Object(o),
    }
}

fn counters(target: CounterTarget, delta: i64) -> Event {
    let target = match target {
        CounterTarget::Player(p) => Holder::Player(p),
        CounterTarget::Object(o) => Holder::Object(o),
    };
    Event::CountersChanged { target, delta }
}

fn committed(event: &ExecutedEvent, out: &mut Vec<Event>) {
    for link in &event.unattached {
        out.push(Event::AttachmentChanged {
            attachment: link.attachment,
            from: Some(attachment(link.host)),
            to: None,
        });
    }
    let cause = event.instance.event();
    if let Outcome::ZoneChange(m) = &event.outcome {
        out.push(Event::ZoneChanged {
            object: m.new,
            from: zone(m.from.kind()),
            to: zone(m.to.kind()),
        });
        if let GameEvent::Draw { player } = cause {
            out.push(Event::CardsDrawn {
                player: *player,
                objects: vec![m.new],
            });
        }
        return;
    }
    out.push(match (cause, &event.outcome) {
        (_, Outcome::TokenCreated { object }) => Event::TokenCreated { object: *object },
        (
            GameEvent::Damage {
                target,
                amount,
                combat,
                ..
            },
            _,
        ) => Event::DamageDealt {
            target: match *target {
                DamageTarget::Object(o) => Holder::Object(o),
                DamageTarget::Player(p) => Holder::Player(p),
            },
            amount: *amount,
            combat: *combat,
        },
        (GameEvent::LifeChange { player, delta }, _) => Event::LifeChanged {
            player: *player,
            delta: *delta,
        },
        (GameEvent::AddCounters { target, amount, .. }, _) => counters(*target, *amount),
        (GameEvent::RemoveCounters { target, .. }, Outcome::CountersRemoved { removed }) => {
            counters(*target, -removed)
        }
        (GameEvent::Tap { object }, _) => Event::TappedChanged {
            object: *object,
            tapped: true,
        },
        (GameEvent::Untap { object }, _) => Event::TappedChanged {
            object: *object,
            tapped: false,
        },
        (
            GameEvent::Attach {
                attachment: id,
                target,
            },
            _,
        ) => Event::AttachmentChanged {
            attachment: *id,
            from: None,
            to: Some(attachment(*target)),
        },
        _ => return,
    });
}
