// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::view` domain-event spec tests (REQ-NET-004,
//! REQ-NET-001, REQ-CORE-004). Black-box: written from the FP-079 work-item brief only.
//!
//! Each `spec_view_events_*.rs` test file includes this file with `#[path]`; on its own it is an
//! empty test target. It re-uses the component worlds of `spec_view_support.rs` and adds:
//! - [`EvOracle`]: what one viewer may see, computed independently of the code under test from
//!   `Knowledge::project` (players) or the public zones of `Zones` (spectator), cross-checked
//!   with `Knowledge::can_identify`;
//! - [`model`]: a reference model of the brief's redaction policy (rows a-l), used to assert
//!   exact values;
//! - [`check_events`]: the event leak checker over JSON text and MessagePack bytes;
//! - [`Fixture`]: the hand-built world of requirement T-1.
//!
//! All cards are synthetic (R5); all randomness is `SplitMix64` from literal seeds (R3); nothing
//! reads a clock (R7).

#![allow(dead_code)]

#[path = "spec_view_support.rs"]
pub mod support;

use std::collections::BTreeSet;

use fineprint_base::ids::{EffectId, ObjectId, PlayerId};
use fineprint_core::knowledge::HandView;
use fineprint_core::view::{
    Announcement, AnnouncementView, DesignationValueView, EngineDomainEvent, EventZone, Holder,
    HolderKind, HolderView, OmniscientEvent, PlayerLeftReason, TriggerRemovedReason, Viewer,
};
#[cfg(any(debug_assertions, feature = "rules-trace"))]
use fineprint_core::view::{
    RulesTraceInput, TraceEffect, TraceLayerStep, TraceLayerStepView, TraceReplacementChoice,
    TraceReplacementChoiceView,
};
use fineprint_core::zones::{ZoneId, ZoneKind};
use serde_json::Value;
pub use support::*;

// ---------------------------------------------------------------------------------------------
// wire strings
// ---------------------------------------------------------------------------------------------

/// `EFF_<n>`.
pub fn estr(e: EffectId) -> String {
    format!("EFF_{}", e.get())
}

/// `Some("OBJ_<n>")`.
pub fn so(id: ObjectId) -> Option<String> {
    Some(ostr(id))
}

/// An object id no zone knows (never visible).
pub const UNKNOWN_A: ObjectId = ObjectId::new(900_001);
/// A second unknown object id.
pub const UNKNOWN_B: ObjectId = ObjectId::new(900_002);

// ---------------------------------------------------------------------------------------------
// the event oracle
// ---------------------------------------------------------------------------------------------

/// What one viewer may see of the objects, derived independently of the code under test.
#[derive(Clone, Debug)]
pub struct EvOracle {
    pub viewer: Viewer,
    /// Objects whose `OBJ_<n>` the viewer may see.
    pub visible: BTreeSet<ObjectId>,
    /// Visible objects the viewer can identify.
    pub identified: BTreeSet<ObjectId>,
    /// Every object of the world (any zone).
    pub all: BTreeSet<ObjectId>,
    /// Every forbidden card-identity string of the world (cardDefId, name, definitionHash) and
    /// every `memo` token.
    pub card_strings: Vec<String>,
}

impl EvOracle {
    pub fn vis(&self, id: ObjectId) -> bool {
        self.visible.contains(&id)
    }
    pub fn idf(&self, id: ObjectId) -> bool {
        self.identified.contains(&id)
    }
    pub fn player(&self) -> Option<PlayerId> {
        match self.viewer {
            Viewer::Player(p) => Some(p),
            Viewer::Spectator => None,
        }
    }
}

/// The oracle of `viewer` in world `w`: for a player, the objects `Knowledge::project` lists
/// (own hand, graveyards, battlefield, stack, exile, command), identified iff the projection
/// carries their card; for the spectator, every object of a public zone, identified iff not face
/// down. Cross-checked against `Knowledge::can_identify` and the zone of each object.
pub fn ev_oracle(w: &World, viewer: Viewer) -> EvOracle {
    let mut visible = BTreeSet::new();
    let mut identified = BTreeSet::new();
    match viewer {
        Viewer::Player(p) => {
            let zv = w.k.project(&w.zones, p).expect("project");
            let mut list = Vec::new();
            for (q, pz) in &zv.players {
                match &pz.hand {
                    HandView::Own(v) => {
                        assert_eq!(*q, p, "only the viewer's own hand lists objects");
                        list.extend(v.iter().cloned());
                    }
                    HandView::Opponent { .. } => {}
                }
                list.extend(pz.graveyard.iter().cloned());
            }
            list.extend(zv.battlefield.iter().cloned());
            list.extend(zv.stack.iter().cloned());
            list.extend(zv.exile.iter().cloned());
            list.extend(zv.command.iter().cloned());
            for ov in list {
                visible.insert(ov.id);
                if ov.card.is_some() {
                    identified.insert(ov.id);
                }
                let can = w.k.can_identify(&w.zones, p, ov.id).expect("can_identify");
                assert_eq!(
                    can,
                    ov.card.is_some(),
                    "projection agrees with can_identify"
                );
            }
        }
        Viewer::Spectator => {
            let mut zones = vec![
                ZoneId::Battlefield,
                ZoneId::Stack,
                ZoneId::Exile,
                ZoneId::Command,
            ];
            for p in w.players() {
                zones.push(ZoneId::Graveyard(p));
            }
            for z in zones {
                for id in w.zones.contents(z) {
                    let r = w.zones.object(id).expect("object");
                    visible.insert(id);
                    if r.zone.kind().is_public() && !r.face_down {
                        identified.insert(id);
                    }
                }
            }
        }
    }
    // Independent sanity check from the zones: nothing in a library or another player's hand.
    let mut all = BTreeSet::new();
    for p in w.players() {
        for id in w.library(p) {
            assert!(!visible.contains(&id), "library objects are never visible");
            all.insert(id);
        }
        for id in w.hand(p) {
            if viewer != Viewer::Player(p) {
                assert!(!visible.contains(&id), "another hand is never visible");
            }
            all.insert(id);
        }
    }
    for z in [
        ZoneId::Battlefield,
        ZoneId::Stack,
        ZoneId::Exile,
        ZoneId::Command,
    ] {
        all.extend(w.zones.contents(z));
    }
    for p in w.players() {
        all.extend(w.zones.contents(ZoneId::Graveyard(p)));
    }
    assert!(identified.is_subset(&visible));
    let mut card_strings = Vec::new();
    for d in w.defs.values() {
        card_strings.push(d.card_def_id.clone());
        for f in &d.faces {
            card_strings.push(f.name.clone());
        }
        card_strings.push(d.definition_hash.clone());
    }
    for m in w.memo.values() {
        card_strings.push(m.clone());
    }
    card_strings.sort();
    card_strings.dedup();
    EvOracle {
        viewer,
        visible,
        identified,
        all,
        card_strings,
    }
}

// ---------------------------------------------------------------------------------------------
// the reference model of the redaction policy (brief rows a-l)
// ---------------------------------------------------------------------------------------------

fn vis_id(o: &EvOracle, id: ObjectId) -> Option<String> {
    o.vis(id).then(|| ostr(id))
}

fn vis_list(o: &EvOracle, ids: &[ObjectId]) -> (Vec<String>, u64) {
    let shown: Vec<String> = ids
        .iter()
        .filter(|i| o.vis(**i))
        .map(|i| ostr(*i))
        .collect();
    let withheld = (ids.len() - shown.len()) as u64;
    (shown, withheld)
}

fn holder_view(o: &EvOracle, h: &Holder) -> HolderView {
    match h {
        Holder::Player(p) => HolderView {
            kind: HolderKind::Player,
            id: Some(pstr(*p)),
        },
        Holder::Object(id) => HolderView {
            kind: HolderKind::Object,
            id: vis_id(o, *id),
        },
    }
}

/// `INTERVENING_IF_FALSE` / `NO_LEGAL_TARGETS`.
pub fn removed_reason(r: &TriggerRemovedReason) -> &'static str {
    match r {
        TriggerRemovedReason::InterveningIfFalse => "INTERVENING_IF_FALSE",
        TriggerRemovedReason::NoLegalTargets => "NO_LEGAL_TARGETS",
    }
}

/// `CONCEDED` / `TIMED_OUT` / `LOST_THE_GAME`.
pub fn left_reason(r: &PlayerLeftReason) -> &'static str {
    match r {
        PlayerLeftReason::Conceded => "CONCEDED",
        PlayerLeftReason::TimedOut => "TIMED_OUT",
        PlayerLeftReason::LostTheGame => "LOST_THE_GAME",
    }
}

/// UPPER_SNAKE zone name.
pub fn zone_str(z: &EventZone) -> &'static str {
    match z {
        EventZone::Library => "LIBRARY",
        EventZone::Hand => "HAND",
        EventZone::Battlefield => "BATTLEFIELD",
        EventZone::Graveyard => "GRAVEYARD",
        EventZone::Stack => "STACK",
        EventZone::Exile => "EXILE",
        EventZone::Command => "COMMAND",
    }
}

#[cfg(any(debug_assertions, feature = "rules-trace"))]
fn trace_eff(o: &EvOracle, e: &TraceEffect) -> Option<String> {
    match e.source {
        Some(src) if o.idf(src) => Some(estr(e.effect)),
        _ => None,
    }
}

/// The generated events have no announcement: `spec_api_public_state_announced.rs` tests those.
fn unannounced(announcement: Option<&Announcement>) -> Option<AnnouncementView> {
    assert_eq!(announcement, None);
    None
}

/// The event the brief's policy gives viewer `o` for `ev`.
pub fn model(o: &EvOracle, ev: &OmniscientEvent) -> EngineDomainEvent {
    match ev {
        OmniscientEvent::ChoiceMade { player } => EngineDomainEvent::ChoiceMade {
            player_id: pstr(*player),
        },
        OmniscientEvent::ZoneChanged { object, from, to } => EngineDomainEvent::ZoneChanged {
            object_id: vis_id(o, *object),
            from: zone_str(from).to_owned(),
            to: zone_str(to).to_owned(),
        },
        OmniscientEvent::TokenCreated { object } => EngineDomainEvent::TokenCreated {
            object_id: vis_id(o, *object),
        },
        OmniscientEvent::SpellCast {
            player,
            object,
            announcement,
        } => EngineDomainEvent::SpellCast {
            player_id: pstr(*player),
            object_id: vis_id(o, *object),
            announcement: unannounced(announcement.as_ref()),
        },
        OmniscientEvent::AbilityActivated {
            player,
            source,
            stack_object,
            announcement,
        } => EngineDomainEvent::AbilityActivated {
            player_id: pstr(*player),
            source_id: vis_id(o, *source),
            stack_object_id: stack_object.and_then(|id| vis_id(o, id)),
            announcement: unannounced(announcement.as_ref()),
        },
        OmniscientEvent::StackResolved { controller, object } => EngineDomainEvent::StackResolved {
            controller_id: pstr(*controller),
            object_id: Some(ostr(*object)),
        },
        OmniscientEvent::AttackDeclared { attacker, target } => EngineDomainEvent::AttackDeclared {
            attacker_id: vis_id(o, *attacker),
            target: holder_view(o, target),
        },
        OmniscientEvent::BlockDeclared { blocker, attacker } => EngineDomainEvent::BlockDeclared {
            blocker_id: vis_id(o, *blocker),
            attacker_id: vis_id(o, *attacker),
        },
        OmniscientEvent::DamageDealt {
            target,
            amount,
            combat,
        } => EngineDomainEvent::DamageDealt {
            target: holder_view(o, target),
            amount: *amount,
            combat: *combat,
        },
        OmniscientEvent::CountersChanged { target, delta } => EngineDomainEvent::CountersChanged {
            target: holder_view(o, target),
            delta: *delta,
        },
        OmniscientEvent::LifeChanged { player, delta } => EngineDomainEvent::LifeChanged {
            player_id: pstr(*player),
            delta: *delta,
        },
        OmniscientEvent::TappedChanged { object, tapped } => EngineDomainEvent::TappedChanged {
            object_id: vis_id(o, *object),
            tapped: *tapped,
        },
        OmniscientEvent::FaceDownRevealed {
            object,
            card_def_id,
        } => EngineDomainEvent::FaceDownRevealed {
            object_id: ostr(*object),
            card_def_id: card_def_id.clone(),
        },
        OmniscientEvent::CardRevealed { object } => EngineDomainEvent::CardRevealed {
            object_id: vis_id(o, *object),
        },
        OmniscientEvent::TriggerPutOnStack {
            controller,
            source,
            stack_object,
            ability_id,
            announcement,
        } => EngineDomainEvent::TriggerPutOnStack {
            controller_id: pstr(*controller),
            source_id: vis_id(o, *source),
            stack_object_id: vis_id(o, *stack_object),
            ability_id: o.idf(*source).then(|| ability_id.clone()),
            announcement: unannounced(announcement.as_ref()),
        },
        OmniscientEvent::TriggerRemoved {
            controller,
            source,
            ability_id,
            reason,
        } => EngineDomainEvent::TriggerRemoved {
            controller_id: pstr(*controller),
            source_id: vis_id(o, *source),
            ability_id: o.idf(*source).then(|| ability_id.clone()),
            reason: removed_reason(reason).to_string(),
        },
        OmniscientEvent::CostPaid {
            player,
            source,
            cost_kinds,
            objects,
        } => {
            let (object_ids, withheld) = vis_list(o, objects);
            EngineDomainEvent::CostPaid {
                player_id: pstr(*player),
                source_id: vis_id(o, *source),
                cost_kinds: cost_kinds.clone(),
                object_ids,
                withheld_object_count: withheld,
            }
        }
        OmniscientEvent::DesignationChanged {
            designation,
            holder,
            value,
        } => {
            let shown = match holder {
                Holder::Player(_) => true,
                Holder::Object(id) => o.vis(*id),
            };
            EngineDomainEvent::DesignationChanged {
                designation: shown.then(|| designation.clone()),
                holder: holder_view(o, holder),
                value: if shown { value.clone() } else { None },
            }
        }
        OmniscientEvent::Transform { object, face_index } => EngineDomainEvent::Transform {
            object_id: vis_id(o, *object),
            face_index: o.idf(*object).then_some(*face_index),
        },
        OmniscientEvent::Merge { result, merged } => {
            let (merged_ids, withheld_count) = vis_list(o, merged);
            EngineDomainEvent::Merge {
                result_id: vis_id(o, *result),
                merged_ids,
                withheld_count,
            }
        }
        OmniscientEvent::Meld { result, parts } => {
            let (part_ids, withheld_count) = vis_list(o, parts);
            EngineDomainEvent::Meld {
                result_id: vis_id(o, *result),
                part_ids,
                withheld_count,
            }
        }
        OmniscientEvent::ControlChanged { object, from, to } => EngineDomainEvent::ControlChanged {
            object_id: vis_id(o, *object),
            from_player_id: pstr(*from),
            to_player_id: pstr(*to),
        },
        OmniscientEvent::AttachmentChanged {
            attachment,
            from,
            to,
        } => EngineDomainEvent::AttachmentChanged {
            attachment_id: vis_id(o, *attachment),
            from: from.as_ref().map(|h| holder_view(o, h)),
            to: to.as_ref().map(|h| holder_view(o, h)),
        },
        OmniscientEvent::PlayerLeftGame { player, reason } => EngineDomainEvent::PlayerLeftGame {
            player_id: pstr(*player),
            reason: left_reason(reason).to_string(),
        },
        OmniscientEvent::ShortcutApplied { player, iterations } => {
            EngineDomainEvent::ShortcutApplied {
                player_id: pstr(*player),
                iterations: *iterations,
            }
        }
        OmniscientEvent::EngineFault { kind, .. } => EngineDomainEvent::EngineFault {
            kind: kind.clone(),
            details: None,
        },
        OmniscientEvent::CardsDrawn { player, objects } => {
            let own = o.player() == Some(*player);
            EngineDomainEvent::CardsDrawn {
                player_id: pstr(*player),
                count: objects.len() as u64,
                object_ids: if own {
                    vis_list(o, objects).0
                } else {
                    Vec::new()
                },
            }
        }
        OmniscientEvent::LookedAtCards {
            player,
            objects,
            zone,
        } => {
            let own = o.player() == Some(*player);
            EngineDomainEvent::LookedAtCards {
                player_id: pstr(*player),
                count: objects.len() as u64,
                zone: zone_str(zone).to_string(),
                object_ids: if own {
                    vis_list(o, objects).0
                } else {
                    Vec::new()
                },
            }
        }
        OmniscientEvent::DieRolled {
            player,
            sides,
            natural,
            result,
        } => EngineDomainEvent::DieRolled {
            player_id: pstr(*player),
            sides: *sides,
            natural: *natural,
            result: *result,
        },
        OmniscientEvent::CoinFlipped { player, heads, won } => EngineDomainEvent::CoinFlipped {
            player_id: pstr(*player),
            heads: *heads,
            won: *won,
        },
        OmniscientEvent::VoteCast {
            player,
            target,
            label,
            known_to,
        } => {
            let told = match (known_to, o.player()) {
                (None, _) => true,
                (Some(known), Some(p)) => known.contains(&p),
                (Some(_), None) => false,
            };
            EngineDomainEvent::VoteCast {
                player_id: pstr(*player),
                target_id: match target {
                    Some(h) if told => holder_view(o, h).id,
                    _ => None,
                },
                label: if told { label.clone() } else { None },
            }
        }
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        OmniscientEvent::RulesTrace(t) => EngineDomainEvent::RulesTrace {
            layer_order: t
                .layer_order
                .iter()
                .map(|s| TraceLayerStepView {
                    layer: s.layer.clone(),
                    effect_id: trace_eff(o, &s.effect),
                })
                .collect(),
            dependency_loops_resolved: t
                .dependency_loops_resolved
                .iter()
                .map(|l| l.iter().map(|e| trace_eff(o, e)).collect())
                .collect(),
            replacement_tier_choices: t
                .replacement_tier_choices
                .iter()
                .map(|c| TraceReplacementChoiceView {
                    tier: c.tier.clone(),
                    effect_id: trace_eff(o, &c.effect),
                })
                .collect(),
        },
    }
}

/// The wire `type` of an input event.
pub fn wire_type(ev: &OmniscientEvent) -> &'static str {
    match ev {
        OmniscientEvent::ChoiceMade { .. } => "ChoiceMadeEvent",
        OmniscientEvent::ZoneChanged { .. } => "ZoneChangedEvent",
        OmniscientEvent::TokenCreated { .. } => "TokenCreatedEvent",
        OmniscientEvent::SpellCast { .. } => "SpellCastEvent",
        OmniscientEvent::AbilityActivated { .. } => "AbilityActivatedEvent",
        OmniscientEvent::StackResolved { .. } => "StackResolvedEvent",
        OmniscientEvent::AttackDeclared { .. } => "AttackDeclaredEvent",
        OmniscientEvent::BlockDeclared { .. } => "BlockDeclaredEvent",
        OmniscientEvent::DamageDealt { .. } => "DamageDealtEvent",
        OmniscientEvent::CountersChanged { .. } => "CountersChangedEvent",
        OmniscientEvent::LifeChanged { .. } => "LifeChangedEvent",
        OmniscientEvent::TappedChanged { .. } => "TappedChangedEvent",
        OmniscientEvent::CardRevealed { .. } => "CardRevealedEvent",
        OmniscientEvent::FaceDownRevealed { .. } => "FaceDownRevealedEvent",
        OmniscientEvent::TriggerPutOnStack { .. } => "TriggerPutOnStackEvent",
        OmniscientEvent::TriggerRemoved { .. } => "TriggerRemovedEvent",
        OmniscientEvent::CostPaid { .. } => "CostPaidEvent",
        OmniscientEvent::DesignationChanged { .. } => "DesignationChangedEvent",
        OmniscientEvent::Transform { .. } => "TransformEvent",
        OmniscientEvent::Merge { .. } => "MergeEvent",
        OmniscientEvent::Meld { .. } => "MeldEvent",
        OmniscientEvent::ControlChanged { .. } => "ControlChangedEvent",
        OmniscientEvent::AttachmentChanged { .. } => "AttachmentChangedEvent",
        OmniscientEvent::PlayerLeftGame { .. } => "PlayerLeftGameEvent",
        OmniscientEvent::ShortcutApplied { .. } => "ShortcutAppliedEvent",
        OmniscientEvent::EngineFault { .. } => "EngineFaultEvent",
        OmniscientEvent::CardsDrawn { .. } => "CardsDrawnEvent",
        OmniscientEvent::LookedAtCards { .. } => "LookedAtCardsEvent",
        OmniscientEvent::DieRolled { .. } => "DieRolledEvent",
        OmniscientEvent::CoinFlipped { .. } => "CoinFlippedEvent",
        OmniscientEvent::VoteCast { .. } => "VoteCastEvent",
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        OmniscientEvent::RulesTrace(_) => "RulesTraceEvent",
    }
}

/// The variant index of an output event (for order checks), matching [`wire_type`].
pub fn out_type(ev: &EngineDomainEvent) -> &'static str {
    match ev {
        EngineDomainEvent::ChoiceMade { .. } => "ChoiceMadeEvent",
        EngineDomainEvent::ZoneChanged { .. } => "ZoneChangedEvent",
        EngineDomainEvent::TokenCreated { .. } => "TokenCreatedEvent",
        EngineDomainEvent::SpellCast { .. } => "SpellCastEvent",
        EngineDomainEvent::AbilityActivated { .. } => "AbilityActivatedEvent",
        EngineDomainEvent::StackResolved { .. } => "StackResolvedEvent",
        EngineDomainEvent::AttackDeclared { .. } => "AttackDeclaredEvent",
        EngineDomainEvent::BlockDeclared { .. } => "BlockDeclaredEvent",
        EngineDomainEvent::DamageDealt { .. } => "DamageDealtEvent",
        EngineDomainEvent::CountersChanged { .. } => "CountersChangedEvent",
        EngineDomainEvent::LifeChanged { .. } => "LifeChangedEvent",
        EngineDomainEvent::TappedChanged { .. } => "TappedChangedEvent",
        EngineDomainEvent::CardRevealed { .. } => "CardRevealedEvent",
        EngineDomainEvent::FaceDownRevealed { .. } => "FaceDownRevealedEvent",
        EngineDomainEvent::TriggerPutOnStack { .. } => "TriggerPutOnStackEvent",
        EngineDomainEvent::TriggerRemoved { .. } => "TriggerRemovedEvent",
        EngineDomainEvent::CostPaid { .. } => "CostPaidEvent",
        EngineDomainEvent::DesignationChanged { .. } => "DesignationChangedEvent",
        EngineDomainEvent::Transform { .. } => "TransformEvent",
        EngineDomainEvent::Merge { .. } => "MergeEvent",
        EngineDomainEvent::Meld { .. } => "MeldEvent",
        EngineDomainEvent::ControlChanged { .. } => "ControlChangedEvent",
        EngineDomainEvent::AttachmentChanged { .. } => "AttachmentChangedEvent",
        EngineDomainEvent::PlayerLeftGame { .. } => "PlayerLeftGameEvent",
        EngineDomainEvent::ShortcutApplied { .. } => "ShortcutAppliedEvent",
        EngineDomainEvent::EngineFault { .. } => "EngineFaultEvent",
        EngineDomainEvent::CardsDrawn { .. } => "CardsDrawnEvent",
        EngineDomainEvent::LookedAtCards { .. } => "LookedAtCardsEvent",
        EngineDomainEvent::DieRolled { .. } => "DieRolledEvent",
        EngineDomainEvent::CoinFlipped { .. } => "CoinFlippedEvent",
        EngineDomainEvent::VoteCast { .. } => "VoteCastEvent",
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        EngineDomainEvent::RulesTrace { .. } => "RulesTraceEvent",
    }
}

// ---------------------------------------------------------------------------------------------
// the hand-built fixture world (requirement T-1)
// ---------------------------------------------------------------------------------------------

/// A world with known zones: own and opponent hands, both libraries, a face-up and a face-down
/// permanent per controller, a stack object, a graveyard card, a face-up exile card and a
/// face-down exile card. Knowledge: P1 knows P2's face-down permanent (`add_known`), P1 knows
/// one card of P2's hand (`add_known`, still not visible: another hand), P2 may look at the
/// face-down exile card (`grant_look`).
pub struct Fixture {
    pub w: World,
    pub h1: ObjectId,
    pub h1b: ObjectId,
    pub h2: ObjectId,
    pub h2b: ObjectId,
    pub l1: ObjectId,
    pub l1b: ObjectId,
    pub l2: ObjectId,
    pub l2b: ObjectId,
    pub bf1_up: ObjectId,
    pub bf1_down: ObjectId,
    pub bf2_up: ObjectId,
    pub bf2_down: ObjectId,
    pub st: ObjectId,
    pub gy: ObjectId,
    pub ex: ObjectId,
    pub ex_down: ObjectId,
}

impl Fixture {
    pub fn new() -> Fixture {
        let mut w = World::new(81);
        let l1 = w.put(1, P1, World::bottom(ZoneKind::Library));
        let l1b = w.put(2, P1, World::bottom(ZoneKind::Library));
        let l2 = w.put(7, P2, World::bottom(ZoneKind::Library));
        let l2b = w.put(8, P2, World::bottom(ZoneKind::Library));
        let h1 = w.put(3, P1, World::at(ZoneKind::Hand));
        let h1b = w.put(4, P1, World::at(ZoneKind::Hand));
        let h2 = w.put(9, P2, World::at(ZoneKind::Hand));
        let h2b = w.put(10, P2, World::at(ZoneKind::Hand));
        let bf1_up = w.put(5, P1, World::controlled(ZoneKind::Battlefield, P1));
        let bf1_down = w.put(6, P1, World::face_down(ZoneKind::Battlefield, Some(P1)));
        let bf2_up = w.put(11, P2, World::controlled(ZoneKind::Battlefield, P2));
        let bf2_down = w.put(12, P2, World::face_down(ZoneKind::Battlefield, Some(P2)));
        let st = w.put(1, P1, World::controlled(ZoneKind::Stack, P1));
        let gy = w.put(7, P2, World::bottom(ZoneKind::Graveyard));
        let ex = w.put(2, P1, World::at(ZoneKind::Exile));
        let ex_down = w.put(8, P2, World::face_down(ZoneKind::Exile, None));
        w.remember(bf1_down);
        w.remember(h2);
        w.k.add_known(&w.zones, bf2_down, P1).expect("add_known");
        w.k.add_known(&w.zones, h2, P1).expect("add_known");
        w.k.grant_look(&w.zones, ex_down, P2).expect("grant_look");
        Fixture {
            w,
            h1,
            h1b,
            h2,
            h2b,
            l1,
            l1b,
            l2,
            l2b,
            bf1_up,
            bf1_down,
            bf2_up,
            bf2_down,
            st,
            gy,
            ex,
            ex_down,
        }
    }

    /// The three viewers in the order P1, P2, Spectator.
    pub fn viewers() -> [Viewer; 3] {
        [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator]
    }

    /// Hidden objects of the world: both libraries and both hands, as the spectator sees them.
    pub fn hidden(&self) -> Vec<ObjectId> {
        vec![
            self.l1, self.l1b, self.l2, self.l2b, self.h1, self.h1b, self.h2, self.h2b,
        ]
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Fixture::new()
    }
}

// ---------------------------------------------------------------------------------------------
// random event batches (requirement T-3)
// ---------------------------------------------------------------------------------------------

/// Unique ability-id string of event `i` (never a substring of another).
pub fn ability_token(i: usize) -> String {
    format!("test.abil_q{i:05}z")
}

/// Unique designation string of event `i`.
pub fn desig_token(i: usize) -> String {
    format!("test.desig_q{i:05}z")
}

/// Unique designation text value of event `i`.
pub fn dval_token(i: usize) -> String {
    format!("test.dval_q{i:05}z")
}

/// Unique engine-fault details marker of event `i`.
pub fn fault_marker(i: usize) -> String {
    format!("test.SECRET_fault_q{i:05}z")
}

/// A random object id: any object of the world (hidden ones included) or an unknown id.
pub fn rand_obj(g: &mut Gen, all: &[ObjectId]) -> ObjectId {
    if all.is_empty() || g.chance(1, 10) {
        ObjectId::new(900_000 + g.range(1, 50) as u64)
    } else {
        all[g.below(all.len())]
    }
}

fn rand_objs(g: &mut Gen, all: &[ObjectId], max: usize) -> Vec<ObjectId> {
    let n = g.range(0, max);
    (0..n).map(|_| rand_obj(g, all)).collect()
}

fn rand_holder(g: &mut Gen, all: &[ObjectId], ps: &[PlayerId]) -> Holder {
    if g.chance(1, 3) {
        Holder::Player(g.pick(ps))
    } else {
        Holder::Object(rand_obj(g, all))
    }
}

/// Number of event variants the generator draws from.
#[cfg(any(debug_assertions, feature = "rules-trace"))]
pub const N_VARIANTS: usize = 15;
/// Number of event variants the generator draws from.
#[cfg(not(any(debug_assertions, feature = "rules-trace")))]
pub const N_VARIANTS: usize = 14;

/// One random event of variant `k` (0..N_VARIANTS); `i` makes its strings unique; `next_eff`
/// issues unique effect ids.
pub fn rand_event(
    g: &mut Gen,
    k: usize,
    i: usize,
    all: &[ObjectId],
    ps: &[PlayerId],
    next_eff: &mut u64,
) -> OmniscientEvent {
    let _ = &next_eff;
    match k {
        0 => OmniscientEvent::TriggerPutOnStack {
            controller: g.pick(ps),
            source: rand_obj(g, all),
            stack_object: rand_obj(g, all),
            ability_id: ability_token(i),
            announcement: None,
        },
        1 => OmniscientEvent::TriggerRemoved {
            controller: g.pick(ps),
            source: rand_obj(g, all),
            ability_id: ability_token(i),
            reason: if g.flip() {
                TriggerRemovedReason::InterveningIfFalse
            } else {
                TriggerRemovedReason::NoLegalTargets
            },
        },
        2 => OmniscientEvent::CostPaid {
            player: g.pick(ps),
            source: rand_obj(g, all),
            cost_kinds: (0..g.range(0, 3))
                .map(|j| format!("TEST_COST_{j}"))
                .collect(),
            objects: rand_objs(g, all, 5),
        },
        3 => OmniscientEvent::DesignationChanged {
            designation: desig_token(i),
            holder: rand_holder(g, all, ps),
            value: match g.below(4) {
                0 => None,
                1 => Some(DesignationValueView::Flag(g.flip())),
                2 => Some(DesignationValueView::Int(g.range(0, 40) as i64 - 20)),
                _ => Some(DesignationValueView::Text(dval_token(i))),
            },
        },
        4 => OmniscientEvent::Transform {
            object: rand_obj(g, all),
            face_index: g.range(0, 3) as u32,
        },
        5 => OmniscientEvent::Merge {
            result: rand_obj(g, all),
            merged: rand_objs(g, all, 4),
        },
        6 => OmniscientEvent::Meld {
            result: rand_obj(g, all),
            parts: rand_objs(g, all, 3),
        },
        7 => OmniscientEvent::ControlChanged {
            object: rand_obj(g, all),
            from: g.pick(ps),
            to: g.pick(ps),
        },
        8 => OmniscientEvent::AttachmentChanged {
            attachment: rand_obj(g, all),
            from: g.flip().then(|| rand_holder(g, all, ps)),
            to: g.flip().then(|| rand_holder(g, all, ps)),
        },
        9 => OmniscientEvent::PlayerLeftGame {
            player: g.pick(ps),
            reason: match g.below(3) {
                0 => PlayerLeftReason::Conceded,
                1 => PlayerLeftReason::TimedOut,
                _ => PlayerLeftReason::LostTheGame,
            },
        },
        10 => OmniscientEvent::ShortcutApplied {
            player: g.pick(ps),
            iterations: g.next_u64() % 1_000_000_000,
        },
        11 => OmniscientEvent::EngineFault {
            kind: format!("TEST_FAULT_{}", g.below(3)),
            details: {
                // The marker, plus hidden object ids, for good measure.
                let mut s = fault_marker(i);
                for id in rand_objs(g, all, 3) {
                    s.push(' ');
                    s.push_str(&ostr(id));
                }
                s
            },
        },
        12 => OmniscientEvent::CardsDrawn {
            player: g.pick(ps),
            objects: rand_objs(g, all, 4),
        },
        13 => OmniscientEvent::LookedAtCards {
            player: g.pick(ps),
            objects: rand_objs(g, all, 4),
            zone: match g.below(7) {
                0 => EventZone::Library,
                1 => EventZone::Hand,
                2 => EventZone::Battlefield,
                3 => EventZone::Graveyard,
                4 => EventZone::Stack,
                5 => EventZone::Exile,
                _ => EventZone::Command,
            },
        },
        #[cfg(any(debug_assertions, feature = "rules-trace"))]
        _ => {
            let mut eff = |g: &mut Gen| {
                *next_eff += 1;
                TraceEffect {
                    effect: EffectId::new(*next_eff),
                    source: g.flip().then(|| rand_obj(g, all)),
                }
            };
            let layer_order = (0..g.range(0, 4))
                .map(|j| TraceLayerStep {
                    layer: format!("TEST_LAYER_{j}"),
                    effect: eff(g),
                })
                .collect();
            let dependency_loops_resolved = (0..g.range(0, 2))
                .map(|_| (0..g.range(1, 3)).map(|_| eff(g)).collect())
                .collect();
            let replacement_tier_choices = (0..g.range(0, 3))
                .map(|j| TraceReplacementChoice {
                    tier: format!("TEST_TIER_{j}"),
                    effect: eff(g),
                })
                .collect();
            OmniscientEvent::RulesTrace(RulesTraceInput {
                layer_order,
                dependency_loops_resolved,
                replacement_tier_choices,
            })
        }
        #[cfg(not(any(debug_assertions, feature = "rules-trace")))]
        _ => unreachable!("variant index out of range"),
    }
}

/// A random batch of `n` events; the first `N_VARIANTS` events cover every variant once.
pub fn rand_batch(g: &mut Gen, w: &World, n: usize) -> Vec<OmniscientEvent> {
    let mut all: Vec<ObjectId> = Vec::new();
    for p in w.players() {
        all.extend(w.library(p));
        all.extend(w.hand(p));
        all.extend(w.zones.contents(ZoneId::Graveyard(p)));
    }
    for z in [
        ZoneId::Battlefield,
        ZoneId::Stack,
        ZoneId::Exile,
        ZoneId::Command,
    ] {
        all.extend(w.zones.contents(z));
    }
    let ps = w.players();
    let mut next_eff = 0u64;
    (0..n)
        .map(|i| {
            let k = if i < N_VARIANTS {
                i
            } else {
                g.below(N_VARIANTS)
            };
            rand_event(g, k, i, &all, &ps, &mut next_eff)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// the event leak checker (requirement T-3 items 1-5)
// ---------------------------------------------------------------------------------------------

/// The strings of an input event that must not appear for viewer `o`: ability ids of a
/// non-identified source, designation strings and text values of a non-visible holder, and
/// engine-fault details.
pub fn forbidden_event_strings(o: &EvOracle, events: &[OmniscientEvent]) -> Vec<String> {
    let mut out = Vec::new();
    for ev in events {
        match ev {
            OmniscientEvent::TriggerPutOnStack {
                source, ability_id, ..
            }
            | OmniscientEvent::TriggerRemoved {
                source, ability_id, ..
            } => {
                if !o.idf(*source) {
                    out.push(ability_id.clone());
                }
            }
            OmniscientEvent::DesignationChanged {
                designation,
                holder: Holder::Object(id),
                value,
            } if !o.vis(*id) => {
                out.push(designation.clone());
                if let Some(DesignationValueView::Text(t)) = value {
                    out.push(t.clone());
                }
            }
            OmniscientEvent::EngineFault { details, .. } => out.push(details.clone()),
            _ => {}
        }
    }
    out
}

/// Every `EFF_<n>` the viewer may see: effects of trace entries whose source it identifies.
pub fn allowed_effects(o: &EvOracle, events: &[OmniscientEvent]) -> BTreeSet<u64> {
    #[allow(unused_mut)] // mutated only in trace builds
    let mut s = BTreeSet::new();
    #[cfg(any(debug_assertions, feature = "rules-trace"))]
    for ev in events {
        if let OmniscientEvent::RulesTrace(t) = ev {
            let effs = t
                .layer_order
                .iter()
                .map(|x| &x.effect)
                .chain(t.dependency_loops_resolved.iter().flatten())
                .chain(t.replacement_tier_choices.iter().map(|x| &x.effect));
            for e in effs {
                if e.source.is_some_and(|src| o.idf(src)) {
                    s.insert(e.effect.get());
                }
            }
        }
    }
    #[cfg(not(any(debug_assertions, feature = "rules-trace")))]
    let _ = (o, events);
    s
}

/// The leak checker. `decoded` is the event array decoded from `raw` (JSON text or MessagePack
/// bytes) as a generic value; `inputs` the omniscient events. Returns the violations.
pub fn check_events(
    o: &EvOracle,
    inputs: &[OmniscientEvent],
    decoded: &Value,
    raw: &[u8],
) -> Vec<String> {
    let mut bad = Vec::new();
    let text = String::from_utf8_lossy(raw);
    let mut strings = Vec::new();
    all_strings(decoded, &mut strings);
    let hay: Vec<&str> = std::iter::once(text.as_ref())
        .chain(strings.iter().copied())
        .collect();
    let allowed = allowed_effects(o, inputs);
    // (1) every OBJ_<n> names a visible object.
    for s in &hay {
        for n in id_tokens(s, "OBJ_") {
            if !o.visible.contains(&ObjectId::new(n)) {
                bad.push(format!("OBJ_{n} is not visible to {:?}", o.viewer));
            }
        }
        // (2) no CARD_<n> at all.
        for n in id_tokens(s, "CARD_") {
            bad.push(format!("CARD_{n} appears"));
        }
        // EFF_<n> only for an identified source.
        for n in id_tokens(s, "EFF_") {
            if !allowed.contains(&n) {
                bad.push(format!("EFF_{n} of a non-identified source appears"));
            }
        }
    }
    // (2) no card identity string; (3) no ability id of a non-identified source, no hidden
    // designation, no fault details.
    let mut forbidden = o.card_strings.clone();
    forbidden.extend(forbidden_event_strings(o, inputs));
    for f in &forbidden {
        if contains_bytes(raw, f.as_bytes()) || strings.iter().any(|s| s.contains(f.as_str())) {
            bad.push(format!("forbidden string {f:?} appears"));
        }
    }
    // Structure: one entry per input, same order.
    let Some(arr) = decoded.as_array() else {
        bad.push("the encoding is not an array".to_string());
        return bad;
    };
    if arr.len() != inputs.len() {
        bad.push(format!("{} events for {} inputs", arr.len(), inputs.len()));
        return bad;
    }
    for (i, (ev, out)) in inputs.iter().zip(arr).enumerate() {
        if out["type"].as_str() != Some(wire_type(ev)) {
            bad.push(format!("event {i}: type {:?}", out["type"]));
            continue;
        }
        let len_of = |k: &str| out[k].as_array().map_or(usize::MAX, Vec::len);
        let num = |k: &str| out[k].as_u64().map_or(usize::MAX, |n| n as usize);
        match ev {
            // (5) counts are true.
            OmniscientEvent::CostPaid { objects, .. } => {
                if len_of("objectIds").wrapping_add(num("withheldObjectCount")) != objects.len() {
                    bad.push(format!("event {i}: CostPaid counts"));
                }
            }
            OmniscientEvent::Merge { merged, .. } => {
                if len_of("mergedIds").wrapping_add(num("withheldCount")) != merged.len() {
                    bad.push(format!("event {i}: Merge counts"));
                }
            }
            OmniscientEvent::Meld { parts, .. } => {
                if len_of("partIds").wrapping_add(num("withheldCount")) != parts.len() {
                    bad.push(format!("event {i}: Meld counts"));
                }
            }
            // (4) other viewers: no id at all; counts true.
            OmniscientEvent::CardsDrawn { player, objects }
            | OmniscientEvent::LookedAtCards {
                player, objects, ..
            } => {
                if num("count") != objects.len() {
                    bad.push(format!("event {i}: count"));
                }
                if o.player() != Some(*player) && len_of("objectIds") != 0 {
                    bad.push(format!("event {i}: ids shown to another viewer"));
                }
                if o.player() == Some(*player) && len_of("objectIds") > objects.len() {
                    bad.push(format!("event {i}: more ids than drawn/looked at"));
                }
            }
            OmniscientEvent::EngineFault { .. } if !out["details"].is_null() => {
                bad.push(format!("event {i}: engine fault details shown"));
            }
            _ => {}
        }
    }
    bad
}
