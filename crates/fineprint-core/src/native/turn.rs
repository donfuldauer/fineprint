// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The turn-control natives (REQ-DSL-015, REQ-TURN-003): restart the game and control another
//! player, thin wrappers over the procedures of [`crate::turn`].

use fineprint_base::ids::PlayerId;

use super::{NativeCall, NativeError, NativeHost, NativeOutput};
use crate::choice::{ChoiceContext, ChoiceError, Interrupt};
use crate::turn::{PlayerControl, RestartHost, restart_game};

/// The id of the restart-the-game native (frozen; version 1).
pub const RESTART_GAME_ID: &str = "native.turn.restart_game";

/// The id of the control-another-player native (frozen; version 1).
pub const CONTROL_PLAYER_ID: &str = "native.turn.control_player";

/// The only member of the control-player params.
const PLAYER_PARAM: &str = "player";

/// A [`NativeError`] as a procedure interrupt.
fn interrupt(e: &NativeError) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(e.to_string()))
}

/// A [`NativeError::BadParams`] interrupt for `call`.
fn bad_params(call: &NativeCall<'_>, message: impl Into<String>) -> Interrupt {
    interrupt(&NativeError::BadParams {
        key: call.key.clone(),
        message: message.into(),
    })
}

/// Restarts the game (REQ-TURN-003). `params` must be empty. It runs
/// [`restart_game`](crate::turn::restart_game) with `call.controller` as the restarter
/// (CR 728.1a: "The starting player in the new game is the player who controlled the spell or
/// ability that restarted the game"); the game ends with no result (CR 728.1) and the restarting
/// effect finishes just before the first untap step (CR 728.4). The procedure's changes go
/// through the [`RestartHost`] seam, not through `GameEvent`s, so [`NativeOutput::bus`] is
/// empty; the `RestartReport` is dropped.
///
/// # Errors
/// [`NativeError::BadParams`] (as a [`ChoiceError::Procedure`]) for non-empty params, before any
/// host call; any error or [`Interrupt::Pending`] of the procedure, unchanged.
pub fn run_restart_game<H: RestartHost + ?Sized>(
    host: &mut H,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    if !call.params.is_empty() {
        return Err(bad_params(call, "expected no params"));
    }
    // CR 728.1a: the restarter is the controller of the restarting spell or ability.
    restart_game(host, call.controller, choices)?;
    Ok(NativeOutput::default())
}

/// Gives `call.controller` control of another player's next turn (REQ-TURN-003). `params` must
/// be exactly `{"player": n}` with `n` a non-negative integer that fits `u64`, naming a player
/// in `players`. CR 724.1: "This effect applies to the next turn that the affected player
/// actually takes." CR 724.1a: "The last one to be created is the one that works." A
/// self-control effect is accepted ([`PlayerControl`] handles it). [`NativeOutput::bus`] is
/// empty.
///
/// # Errors
/// [`NativeError::BadParams`] (as a [`ChoiceError::Procedure`]) for any other params shape or a
/// player not in `players`; `control` is then unchanged.
pub fn run_control_player(
    control: &mut PlayerControl,
    players: &[PlayerId],
    call: &NativeCall<'_>,
) -> Result<NativeOutput, Interrupt> {
    if call.params.len() != 1 {
        return Err(bad_params(call, "expected exactly the member \"player\""));
    }
    let n = call
        .params
        .get(PLAYER_PARAM)
        .ok_or_else(|| bad_params(call, "expected exactly the member \"player\""))?
        .as_u64()
        .ok_or_else(|| bad_params(call, "\"player\" must be a non-negative integer"))?;
    let player = PlayerId::new(n);
    if !players.contains(&player) {
        return Err(bad_params(call, format!("player {n} is not in the game")));
    }
    // CR 724.1, CR 724.1a: a pending effect on the player's next turn; the last one wins.
    control.add_control_effect(player, call.controller);
    Ok(NativeOutput::default())
}

/// The registered restart native: the host's [`NativeHost::restart_host`] seam, then
/// [`run_restart_game`].
pub(super) fn restart_game_native(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let Some(restart) = host.restart_host() else {
        return Err(missing_seam(call, "restart host"));
    };
    run_restart_game(restart, call, choices)
}

/// The registered control native: the host's players, then its
/// [`NativeHost::player_control_mut`] seam, then [`run_control_player`].
pub(super) fn control_player_native(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let players = host.players();
    let Some(control) = host.player_control_mut() else {
        return Err(missing_seam(call, "player control"));
    };
    run_control_player(control, &players, call)
}

/// The error of a host without the seam a native needs.
fn missing_seam(call: &NativeCall<'_>, seam: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!(
        "native effect {}: the host has no {seam}",
        call.key
    )))
}
