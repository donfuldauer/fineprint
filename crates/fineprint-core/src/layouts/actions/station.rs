// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The station ability and the station symbols it feeds (CR 702.184, 722.2, 722.4)
//! (REQ-OBJ-002).

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::card::ValueExpressionAST;

use crate::layouts::{LayoutError, StationSymbol, active_station_symbols};
use crate::zones::ZoneKind;

/// The creature tapped to pay a station ability's cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StationCreature {
    /// The object.
    pub object: ObjectId,
    /// It is tapped.
    pub tapped: bool,
    /// It is a creature.
    pub is_creature: bool,
    /// Its controller.
    pub controller: PlayerId,
    /// Its power.
    pub power: i64,
}

/// The result of activating a station ability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StationActivation {
    /// The creature tapped to pay the cost.
    pub creature_tapped: ObjectId,
    /// The charge counters put on the station permanent.
    pub counters_added: i64,
    /// Its charge counters afterwards.
    pub counters_after: i64,
}

/// Why a station ability can't be activated; see [`station_activate`] for the check order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationError {
    /// The station permanent is not on the battlefield.
    NotOnBattlefield,
    /// It is not sorcery timing (CR 702.184a: activate only as a sorcery).
    NotSorceryTiming,
    /// The creature is the station permanent itself (CR 702.184a: "another").
    SameObject,
    /// The object tapped is not a creature (CR 702.184a).
    NotACreature,
    /// The creature's controller is not the station's controller (CR 702.184a: "you control").
    NotYours,
    /// The creature is already tapped (CR 702.184a: "untapped").
    Tapped,
    /// `counters_before` is negative: defensive input validation, not a CR rule.
    NegativeCounters,
}

/// Activates the station ability of `station` (CR 702.184a): "Tap another untapped creature
/// you control: Put a number of charge counters on this permanent equal to the tapped
/// creature's power. Activate only as a sorcery."
///
/// The station ability may be activated whatever the number of charge counters (CR 722.4).
/// `counters_added` is the creature's power, or `power_for_station` when a static ability makes
/// the station ability use another characteristic (CR 702.184c). A value of 0 adds 0; a
/// negative value adds 0 (DECISIONS.md, #65 FP-063). `counters_after` saturates at
/// [`i64::MAX`]. Only the creature is tapped; the station permanent is not.
///
/// # Errors
/// The first failing check, in this order: [`StationError::NotOnBattlefield`],
/// [`StationError::NotSorceryTiming`], [`StationError::SameObject`],
/// [`StationError::NotACreature`], [`StationError::NotYours`], [`StationError::Tapped`], and
/// [`StationError::NegativeCounters`] (`counters_before < 0`; defensive input validation, not
/// a CR rule).
pub fn station_activate(
    station: ObjectId,
    station_controller: PlayerId,
    zone: ZoneKind,
    counters_before: i64,
    creature: &StationCreature,
    sorcery_timing: bool,
    power_for_station: Option<i64>,
) -> Result<StationActivation, StationError> {
    // CR 702.184a: an activated ability of this permanent.
    if zone != ZoneKind::Battlefield {
        return Err(StationError::NotOnBattlefield);
    }
    // CR 702.184a: activate only as a sorcery.
    if !sorcery_timing {
        return Err(StationError::NotSorceryTiming);
    }
    // CR 702.184a: tap another untapped creature you control.
    if creature.object == station {
        return Err(StationError::SameObject);
    }
    if !creature.is_creature {
        return Err(StationError::NotACreature);
    }
    if creature.controller != station_controller {
        return Err(StationError::NotYours);
    }
    if creature.tapped {
        return Err(StationError::Tapped);
    }
    // Defensive input validation (not a CR rule): a counter count is never negative.
    if counters_before < 0 {
        return Err(StationError::NegativeCounters);
    }
    // CR 702.184a: counters equal to the tapped creature's power; CR 702.184c: a static
    // ability may substitute another characteristic. A negative number adds none.
    let counters_added = power_for_station.unwrap_or(creature.power).max(0);
    Ok(StationActivation {
        creature_tapped: creature.object,
        counters_added,
        counters_after: counters_before.saturating_add(counters_added),
    })
}

/// The station symbols that apply to a permanent and what they give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StationView<'a> {
    /// The applying station symbols, in printed order ([`active_station_symbols`]).
    pub active: Vec<&'a StationSymbol>,
    /// Some applying symbol makes the permanent a creature (CR 722.2b).
    pub creature: bool,
    /// The power/toughness box of every applying symbol that has one, in printed order. When
    /// two apply, both are returned: choosing between them is the layer system's job
    /// (DECISIONS.md #23).
    pub power_toughness_boxes: Vec<&'a (ValueExpressionAST, ValueExpressionAST)>,
}

/// The station symbols of a permanent in `zone` with `charge_counters` charge counters and what
/// they give it (CR 722.2a, 722.2b).
///
/// # Errors
/// As [`active_station_symbols`]: [`LayoutError::InvalidStationSymbols`] unless there are one
/// or two symbols.
pub fn station_view<'a>(
    symbols: &'a [StationSymbol],
    zone: ZoneKind,
    charge_counters: i64,
) -> Result<StationView<'a>, LayoutError> {
    // CR 722.2a: as long as this permanent has N or more charge counters, it has [abilities].
    let active = active_station_symbols(symbols, zone, charge_counters)?;
    // CR 722.2b: a symbol with a P/T box makes it a creature with that base P/T.
    let power_toughness_boxes: Vec<_> = active
        .iter()
        .filter_map(|s| s.power_toughness.as_ref())
        .collect();
    Ok(StationView {
        creature: !power_toughness_boxes.is_empty(),
        active,
        power_toughness_boxes,
    })
}
