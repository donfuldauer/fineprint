// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Two-player constructed presets as data (REQ-FMT-001).

use super::config::{
    CardPolicy, DeckRules, DigitalExtensions, FirstTurnDrawRule, FormatConfig, MulliganRule,
    MulliganRules, PlayerRules, RULES_BASELINE, TimeoutPolicy,
};

/// Placeholder preset ids; the card lists behind them are data the client supplies.
pub const PRESET_IDS: [&str; 5] = [
    "core-duel",
    "frontier-duel",
    "open-duel",
    "heritage-duel",
    "archive-duel",
];

/// Version of the ban lists the presets reference (the SRS example version).
pub const PRESET_BANLIST_VERSION: &str = "2026-11-10";

/// The preset for `id`, or `None` when `id` is not in [`PRESET_IDS`]. Uses the casual card
/// policy.
pub fn preset(id: &str) -> Option<FormatConfig> {
    match id {
        "carnival" => return Some(super::ext_carnival::preset()),
        "subgame" => return Some(super::subgames::preset()),
        "world-tour" => return Some(super::world_tour::preset()),
        "raid-boss" => return Some(super::raid_boss::preset()),
        "digital" => return Some(super::digital_1::preset()),
        "persona" | "intrigue" => return Some(super::persona_intrigue::preset(id)),
        "ante" => return Some(super::ante::preset()),
        "leader" => return Some(super::leader()),
        "short-leader" => return Some(super::short_leader()),
        "spell-leader" => return Some(super::community::spell_leader()),
        "multiplayer" => return Some(multiplayer()),
        "paired-teams" => return Some(super::paired::preset()),
        _ => (),
    }
    if !PRESET_IDS.contains(&id) {
        return None;
    }
    Some(constructed(id))
}

pub(super) fn constructed(id: &str) -> FormatConfig {
    FormatConfig {
        format_id: id.to_string(),
        rules_baseline: RULES_BASELINE.to_string(),
        deck: DeckRules {
            min_main: 60,
            max_main: None,
            max_sideboard: 15,
            max_copies: 4,
            limited: false,
            basic_land_exempt: true,
            enforce_color_identity: false,
        },
        players: PlayerRules {
            min: 2,
            max: 2,
            teams: None,
            shared_team_turns: false,
            range_of_influence: None,
            seat_ranges: Vec::new(),
            attack_multiple_players: true,
        },
        starting_life: 20,
        starting_hand_size: 7,
        mulligan: MulliganRules {
            rule: MulliganRule::London,
            free_first_mulligan_multiplayer: false,
        },
        first_turn_draw_rule: FirstTurnDrawRule::CrDefault,
        leader: None,
        card_policy: CardPolicy::casual(),
        timeout_policy: TimeoutPolicy::AutoPassThenDefaultChoice,
        deck_lists_open: false,
        free_graveyard_reorder: false,
        allow_engine_undo: false,
        ante: false,
        digital_extensions: DigitalExtensions {
            enabled: false,
            set: Vec::new(),
        },
        banlist_ref: Some(format!("banlists/{id}@{PRESET_BANLIST_VERSION}")),
    }
}

/// Free-for-all constructed configuration (REQ-FMT-001, CR 802.1).
#[must_use]
pub fn multiplayer() -> FormatConfig {
    let mut config = constructed("multiplayer");
    config.players.min = 3;
    config.players.max = crate::api::MAX_SEATS as u32;
    config.mulligan.free_first_mulligan_multiplayer = true;
    config.banlist_ref = None;
    config
}
