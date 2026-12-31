// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Day and night (CR 732, CR 502.2, CR 702.145): the game designation, the untap-step check and
//! the daybound/nightbound "neither" checks (REQ-SUB-003). Transforming daybound and nightbound
//! permanents is the host's job (CR 702.145b, CR 702.145c, CR 702.145f).

use super::{DayNight, DesignationChange, DesignationHost, failure};
use crate::choice::Interrupt;

/// The untap-step day/night check (CR 502.2, CR 502.2a, CR 732.2a-c), pure.
/// `previous_team_spells` holds the number of spells cast during the previous turn by each
/// player of the previous turn's active team (one entry outside the shared team turns option;
/// an empty slice counts as no spell).
///
/// - CR 732.2a: day, and no entry cast a spell -> night;
/// - CR 732.2b: night, and any entry cast two or more spells -> day;
/// - CR 732.2c: neither -> the check doesn't happen; otherwise unchanged.
#[must_use]
pub fn day_night_check(current: DayNight, previous_team_spells: &[i64]) -> DayNight {
    match current {
        // CR 732.2a, CR 502.2a.
        DayNight::Day if previous_team_spells.iter().all(|n| *n <= 0) => DayNight::Night,
        // CR 732.2b, CR 502.2a.
        DayNight::Night if previous_team_spells.iter().any(|n| *n >= 2) => DayNight::Day,
        // CR 732.2c: neither stays neither; otherwise nothing changes.
        other => other,
    }
}

/// Runs [`day_night_check`] on the host's designation and applies it with
/// [`set_day_night_to`] (CR 502.2: a turn-based action that doesn't use the stack); returns
/// whether it changed. The integration unit calls it from the untap step.
pub fn apply_untap_day_night_check<H: DesignationHost>(
    host: &mut H,
    previous_team_spells: &[i64],
) -> bool {
    let current = host.day_night();
    let next = day_night_check(current, previous_team_spells);
    if next == current {
        return false;
    }
    // `next` is day or night here: the check never produces neither from day or night.
    set_day_night_to(host, next).unwrap_or(false)
}

/// It becomes `to` (CR 732.1, CR 732.1a). Returns `Ok(false)` without a record when it already
/// is `to`; otherwise sets it, records [`DesignationChange::DayNight`] and returns `Ok(true)`.
///
/// # Errors
/// `to == Neither`: nothing can make the game neither (CR 732.1: once it has become day or
/// night, the game has exactly one of those designations from then on).
pub fn set_day_night_to<H: DesignationHost>(host: &mut H, to: DayNight) -> Result<bool, Interrupt> {
    if to == DayNight::Neither {
        return Err(failure(
            "it can never become neither day nor night (CR 732.1)",
        ));
    }
    let from = host.day_night();
    if from == to || host.day_night_prohibited(to) {
        return Ok(false);
    }
    host.set_day_night(to);
    host.record(DesignationChange::DayNight { from, to });
    Ok(true)
}

/// The daybound/nightbound checks while it is neither day nor night, pure:
/// CR 702.145d (a player controls a daybound permanent -> it becomes day), else CR 702.145g (a
/// player controls a nightbound permanent and no permanent with daybound is on the battlefield
/// -> it becomes night); otherwise `current`.
#[must_use]
pub fn daybound_nightbound_check(
    current: DayNight,
    controls_daybound: bool,
    controls_nightbound: bool,
    daybound_on_battlefield: bool,
) -> DayNight {
    if current != DayNight::Neither {
        return current;
    }
    if controls_daybound {
        // CR 702.145d.
        DayNight::Day
    } else if controls_nightbound && !daybound_on_battlefield {
        // CR 702.145g.
        DayNight::Night
    } else {
        current
    }
}
