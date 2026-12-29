// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Scenario adapter to the shared battlefield compiler.

use super::*;
use crate::layers::statics as shared;

fn inputs<'a>(board: &'a Board<'a>) -> shared::Board<'a> {
    shared::Board {
        world: board,
        game: board.game,
        zones: board.zones,
        permanents: board.permanents,
        leaders: None,
        entered: &[],
        starting: None,
        memories: None,
        history: board.events.history(),
    }
}

pub(super) fn matches(
    board: &Board<'_>,
    selector: &ObjectSelectorAST,
    ctx: &MatchContext<'_>,
) -> bool {
    shared::matches(&inputs(board), selector, ctx)
}

pub(super) fn refresh(world: &mut World) -> Result<(), String> {
    refresh_with_rules(world, true)
}
pub(super) fn refresh_with_rules(world: &mut World, strict: bool) -> Result<(), String> {
    let board = Board::of(world);
    let mut source = inputs(&board);
    source.memories = Some(&world.memories);
    world.game = shared::rebuild(&source, strict).map_err(unsupported)?.0;
    Ok(())
}
