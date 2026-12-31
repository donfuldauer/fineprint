// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Paired Teams. Adjacent pairs share one turn and one life and poison ledger.

use super::{FirstTurnDrawRule, FormatConfig};
use crate::state::{DesignationValue, GameState};
use fineprint_base::ids::PlayerId;

const FLAG: &str = "pairedTeams";

/// A four-seat game with the primary player first in each pair.
#[must_use]
pub fn preset() -> FormatConfig {
    let mut f = super::multiplayer();
    f.format_id = "paired-teams".into();
    f.players.min = 4;
    f.players.max = 4;
    f.players.teams = Some(2);
    f.players.shared_team_turns = true;
    f.starting_life = 30;
    f.first_turn_draw_rule = FirstTurnDrawRule::AlwaysSkip;
    f
}

pub(crate) fn enabled(format: &FormatConfig) -> bool {
    !super::raid_boss::enabled(format)
        && format.players.teams == Some(2)
        && format.players.shared_team_turns
}
/// Marks the teams of the format at the start of a game.
pub(crate) fn install_teams(format: &FormatConfig, game: &mut GameState) {
    if super::raid_boss::enabled(format) {
        install_raid_boss(game);
    } else if enabled(format) {
        install(game);
    }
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

pub(crate) fn install_raid_boss(game: &mut GameState) {
    for (n, id) in game.turn_order().to_vec().into_iter().enumerate() {
        if let Some(mut player) = game.player_mut(id) {
            player.set_designation(
                if n == 0 { "raid-boss" } else { "raidBossTeam" },
                DesignationValue::Flag,
            );
        }
    }
}
fn coalition(game: &GameState, p: PlayerId) -> bool {
    game.player(p)
        .is_some_and(|seat| seat.designation("raidBossTeam") == Some(&DesignationValue::Flag))
}
fn surviving(game: &GameState, p: PlayerId) -> bool {
    game.player(p)
        .is_some_and(|seat| seat.designation(crate::sba::LOST_THE_GAME).is_none())
}
pub(crate) fn allied(game: &GameState, p: PlayerId, q: PlayerId) -> bool {
    p == q || partner(game, p) == Some(q) || (coalition(game, p) && coalition(game, q))
}
pub(crate) fn primary(game: &GameState, p: PlayerId) -> PlayerId {
    if coalition(game, p) {
        return game
            .turn_order()
            .iter()
            .copied()
            .find(|&q| coalition(game, q) && surviving(game, q))
            .unwrap_or(p);
    }
    if partner(game, p).is_some()
        && let Some(i) = game.turn_order().iter().position(|&s| s == p)
    {
        game.turn_order()[i & !1]
    } else {
        p
    }
}
pub(crate) fn members(game: &GameState, p: PlayerId) -> impl Iterator<Item = PlayerId> + use<> {
    let others = if coalition(game, p) {
        game.turn_order()
            .iter()
            .copied()
            .filter(|&q| q != p && coalition(game, q) && surviving(game, q))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    std::iter::once(p).chain(partner(game, p)).chain(others)
}
/// The teams of several players that share their turns, in turn order (CR 805.4).
pub(crate) fn teams(game: &GameState) -> Vec<Vec<PlayerId>> {
    let mut teams: Vec<Vec<PlayerId>> = Vec::new();
    for &p in game.turn_order() {
        if teams.iter().any(|t| t.contains(&p)) {
            continue;
        }
        let order = game.turn_order().iter().copied();
        teams.push(order.filter(|&q| allied(game, p, q)).collect());
    }
    teams.retain(|t| t.len() > 1);
    teams
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_turn_002_coalition_keeps_individual_life() {
        let mut game = GameState::new(9, 5, 20).unwrap();
        install_raid_boss(&mut game);
        let seats = game.turn_order().to_vec();
        assert_eq!(members(&game, seats[0]).count(), 1);
        assert_eq!(members(&game, seats[1]).collect::<Vec<_>>(), seats[1..]);
        assert!(!allied(&game, seats[0], seats[1]));
        assert!(allied(&game, seats[3], seats[1]));
        game.player_mut(seats[1]).unwrap().set_life(7);
        assert_eq!(game.player(seats[2]).unwrap().life(), 20);
        game.player_mut(seats[1])
            .unwrap()
            .set_designation(crate::sba::LOST_THE_GAME, DesignationValue::Flag);
        assert_eq!(primary(&game, seats[4]), seats[2]);
        assert_eq!(members(&game, seats[2]).collect::<Vec<_>>(), seats[2..]);
    }
}
