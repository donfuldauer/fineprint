// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Two-Headed Giant. Adjacent pairs share one turn and one life and poison ledger.

use super::{FirstTurnDrawRule, FormatConfig};
use crate::state::{DesignationValue, GameState};
use fineprint_base::ids::PlayerId;

const FLAG: &str = "twoHeadedGiant";

/// A four-seat game with the primary player first in each pair.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "two-headed-giant".into();
    f.players.min = 4;
    f.players.max = 4;
    f.players.teams = Some(2);
    f.players.shared_team_turns = true;
    f.starting_life = 30;
    f.first_turn_draw_rule = FirstTurnDrawRule::AlwaysSkip;
    f
}

pub(crate) fn enabled(format: &FormatConfig) -> bool {
    format.players.teams == Some(2) && format.players.shared_team_turns
}
pub(crate) fn install(game: &mut GameState) {
    for id in game.turn_order().to_vec() {
        if let Some(mut p) = game.player_mut(id) {
            p.set_designation(FLAG, DesignationValue::Flag);
        }
    }
}

pub(crate) fn partner(game: &GameState, p: PlayerId) -> Option<PlayerId> {
    if game.player_count() != 4
        || game.player(p)?.designation(FLAG) != Some(&DesignationValue::Flag)
    {
        return None;
    }
    let seats = game.turn_order();
    let mate = seats[seats.iter().position(|&seat| seat == p)? ^ 1];
    (game.player(mate)?.designation(FLAG) == Some(&DesignationValue::Flag)).then_some(mate)
}

pub(crate) fn primary(game: &GameState, p: PlayerId) -> PlayerId {
    if partner(game, p).is_some()
        && let Some(i) = game.turn_order().iter().position(|&s| s == p)
    {
        game.turn_order()[i & !1]
    } else {
        p
    }
}
pub(crate) fn members(game: &GameState, p: PlayerId) -> impl Iterator<Item = PlayerId> + use<> {
    std::iter::once(p).chain(partner(game, p))
}
