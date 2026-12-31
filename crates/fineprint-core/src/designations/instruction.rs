// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The designation family of effect instructions (REQ-SUB-003, SRS §14): `SET_DESIGNATION`,
//! `VENTURE`, `RING_TEMPTS` and `INCREASE_SPEED`.

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::ability::EventSubject;
use fineprint_dsl::effect::{DesignationValue as DslValue, Instruction};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST};

use super::{
    CITYS_BLESSING, DAY_NIGHT, DayNight, DesignationChange, DesignationHost, DesignationSubject,
    INITIATIVE, MONARCH, RING_BEARER, RING_TEMPT_COUNT, become_monarch, broken, env, failure,
    in_apnap_order, increase_speed, interp_err, ring_tempts, set_day_night_to, take_initiative,
    venture,
};
use crate::choice::definition_errors;
use crate::choice::{ChoiceContext, Interrupt};
use crate::interp::{
    EvalContext, Referent, eval_value, resolve_players, resolve_reference, select_objects,
};
use crate::sba::SPEED;
use crate::state::DesignationValue;

/// Executes one designation instruction (REQ-SUB-003):
///
/// - `VENTURE`: the controller ventures into the dungeon ([`venture`], CR 701.49);
/// - `RING_TEMPTS`: the Ring tempts the controller ([`ring_tempts`], CR 701.54a);
/// - `INCREASE_SPEED{player, amount?}`: each named player, in APNAP order (CR 101.4), increases
///   their speed by `amount` (absent: 1), evaluated once ([`increase_speed`], CR 702.179c);
/// - `SET_DESIGNATION{kind, value, to?}`: `to` names the players (APNAP order) and objects
///   (ascending) that get it; absent, the controller; nothing named, nothing happens
///   (CR 609.3). `kind` is case-sensitive:
///   - `"monarch"` with `true`: the one named player becomes the monarch ([`become_monarch`],
///     CR 726.3);
///   - `"initiative"` with `true`: the one named player takes the initiative
///     ([`take_initiative`], CR 727.3, CR 727.5); the returned trigger is dropped here, and the
///     integration unit raises it from the recorded [`DesignationChange::InitiativeTaken`];
///   - `"dayNight"` with `"DAY"` or `"NIGHT"`: it becomes day or night ([`set_day_night_to`],
///     CR 732.1); `to` is ignored (a game designation);
///   - `"citysBlessing"` with `true`: each named player gets the city's blessing, without the
///     ten-permanent check (an effect gives it, CR 702.131c);
///   - any other key (the open registry, SRS §3.1): `true` sets the flag, `false` removes it, a
///     name sets a text value, on each named player and object, each recorded as
///     [`DesignationChange::Other`].
///
/// Objects named for a player-only designation are ignored.
///
/// # Errors
/// A procedure error for: another instruction (`wrong instruction family`); a malformed
/// expression; `"monarch"`, `"initiative"` or `"citysBlessing"` with anything but `true`;
/// `"monarch"` or `"initiative"` naming more than one player; `"dayNight"` with anything but
/// `"DAY"` or `"NIGHT"`; `"ringBearer"` and `"ringTemptCount"` (use `RING_TEMPTS`) and
/// `"speed"` (use `INCREASE_SPEED`). Any interrupt of [`venture`] or [`ring_tempts`].
pub fn execute_designation_instruction<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    let result = dispatch(host, choices, ctx, instruction);
    let typed = host.reports_definition_errors();
    definition_errors(typed, Some(instruction.name()), result)
}

fn dispatch<H: DesignationHost>(
    host: &mut H,
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    instruction: &Instruction,
) -> Result<(), Interrupt> {
    match instruction {
        // CR 701.49.
        Instruction::Venture => venture(host, choices, ctx, ctx.controller, None),
        // CR 701.54a.
        Instruction::RingTempts => ring_tempts(host, choices, ctx, ctx.controller),
        // CR 702.179c.
        Instruction::IncreaseSpeed { player, amount } => {
            let named = resolve_players(env(host), ctx, player).map_err(interp_err)?;
            let players = in_apnap_order(env(host), &named.items);
            let amount = match amount {
                Some(v) => eval_value(env(host), ctx, v).map_err(interp_err)?,
                None => 1,
            };
            for p in players {
                if amount < 0 {
                    super::speed::reduce_speed(host, p, amount.saturating_neg());
                } else {
                    increase_speed(host, p, amount);
                }
            }
            Ok(())
        }
        Instruction::SetDesignation { kind, value, to } => {
            set_designation(host, ctx, kind, value, to.as_ref())
        }
        other => Err(failure(format!(
            "wrong instruction family: {} is not a designation instruction",
            other.name()
        ))),
    }
}

/// `SET_DESIGNATION{kind, value, to?}` (SRS §14; see [`execute_designation_instruction`]).
fn set_designation<H: DesignationHost>(
    host: &mut H,
    ctx: &EvalContext,
    kind: &str,
    value: &DslValue,
    to: Option<&EventSubject>,
) -> Result<(), Interrupt> {
    match kind {
        MONARCH | INITIATIVE => {
            // CR 726.3, CR 727.3: a player gains it; it is never simply removed.
            require_true(kind, value)?;
            let (players, _) = targets_of(host, ctx, to)?;
            if players.len() > 1 {
                return Err(broken(format!(
                    "{kind}: only one player can have it at a time"
                )));
            }
            if let Some(p) = players.first().copied() {
                if kind == MONARCH {
                    become_monarch(host, p);
                } else {
                    // The trigger is raised by the integration unit from the record.
                    let _taken_trigger = take_initiative(host, p);
                }
            }
            Ok(())
        }
        DAY_NIGHT => {
            // CR 732.1: a game designation; `to` is not read.
            let target = match value {
                DslValue::Name(n) if n == "DAY" => DayNight::Day,
                DslValue::Name(n) if n == "NIGHT" => DayNight::Night,
                _ => {
                    return Err(broken("dayNight: the value must be \"DAY\" or \"NIGHT\""));
                }
            };
            set_day_night_to(host, target).map(|_| ())
        }
        CITYS_BLESSING => {
            // CR 702.131c: a marker; an effect that gives it needs no permanent count.
            require_true(kind, value)?;
            let (players, _) = targets_of(host, ctx, to)?;
            for p in players {
                if !host.has_citys_blessing(p) {
                    host.set_citys_blessing(p);
                    host.record(DesignationChange::CitysBlessing { player: p });
                }
            }
            Ok(())
        }
        RING_BEARER | RING_TEMPT_COUNT => Err(broken(format!(
            "{kind} is set by the Ring tempting a player: use RING_TEMPTS"
        ))),
        SPEED => Err(broken("speed is changed by INCREASE_SPEED")),
        _ => {
            // SRS §3.1: the open registry.
            let mapped = match value {
                DslValue::Flag(true) => Some(DesignationValue::Flag),
                DslValue::Flag(false) => None,
                DslValue::Name(n) => Some(DesignationValue::Text(n.clone())),
            };
            let (players, objects) = targets_of(host, ctx, to)?;
            for p in players {
                host.set_player_designation(p, kind, mapped.clone());
                host.record(DesignationChange::Other {
                    subject: DesignationSubject::Player(p),
                    key: kind.to_owned(),
                    value: mapped.clone(),
                });
            }
            for o in objects {
                host.set_object_designation(o, kind, mapped.clone());
                host.record(DesignationChange::Other {
                    subject: DesignationSubject::Object(o),
                    key: kind.to_owned(),
                    value: mapped.clone(),
                });
            }
            Ok(())
        }
    }
}

/// `value` must be `true` for `kind`.
fn require_true(kind: &str, value: &DslValue) -> Result<(), Interrupt> {
    if *value == DslValue::Flag(true) {
        Ok(())
    } else {
        Err(broken(format!("{kind}: the value must be true")))
    }
}

/// The players (APNAP order, CR 101.4) and objects (ascending, distinct) `to` names; absent,
/// the controller. Unresolved parts are skipped (CR 101.3).
fn targets_of<H: DesignationHost>(
    host: &H,
    ctx: &EvalContext,
    to: Option<&EventSubject>,
) -> Result<(Vec<PlayerId>, Vec<ObjectId>), Interrupt> {
    let (players, mut objects) = match to {
        None => (vec![ctx.controller], Vec::new()),
        Some(EventSubject::Players(group)) => {
            let sel = PlayerSelectorAST::Players(*group);
            let r = resolve_players(env(host), ctx, &sel).map_err(interp_err)?;
            (r.items, Vec::new())
        }
        Some(EventSubject::Object(ObjectSelectorAST::Ref(r))) => {
            let mut players = Vec::new();
            let mut objects = Vec::new();
            for referent in resolve_reference(env(host), ctx, r)
                .map_err(interp_err)?
                .items
            {
                match referent {
                    Referent::Player(p) => players.push(p),
                    Referent::Object(o) => objects.push(o),
                }
            }
            (players, objects)
        }
        Some(EventSubject::Object(sel)) => {
            let r = select_objects(env(host), ctx, sel).map_err(interp_err)?;
            (Vec::new(), r.items)
        }
    };
    objects.sort_unstable();
    objects.dedup();
    Ok((in_apnap_order(env(host), &players), objects))
}
