// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Match configuration: [`FormatConfig`] (SRS §11.1), versioned ban-list references, the
//! two-player constructed presets as data and [`validate_deck`] (REQ-FMT-001, REQ-ING-008,
//! REQ-FMT-004).
//!
//! Every match starts from a [`FormatConfig`]; settings the rules leave to the format are
//! carried here and never hardcoded. Ban lists and card facts are supplied by the caller
//! through [`BanListSource`] and [`CardCatalog`]; no card data lives in this crate.

pub(crate) mod ante;
pub mod community;
pub(crate) mod digital_1;
pub(crate) mod digital_2;
pub mod ext_carnival;
mod leader;
pub(crate) mod persona_intrigue;
pub mod raid_boss;
pub mod subgames;
pub mod world_tour;
pub use leader::{leader, short_leader};
mod banlist;
mod config;
pub mod paired;
mod presets;
mod validate;

#[cfg(test)]
mod tests;

pub use banlist::{BanList, BanListRef, BanListSource, CardCatalog, CardFacts};
pub use config::{
    CardPolicy, DeckRules, DigitalExtensions, FirstTurnDrawRule, FormatConfig, FormatConfigError,
    LeaderRules, MulliganRule, MulliganRules, PlayerRules, PolicyAction, RULES_BASELINE,
    TimeoutPolicy,
};
/// Public client menu. PRESET_IDS remains the two-player constructed subset.
pub const ALL_PRESET_IDS: &[&str] = &[
    "core-duel",
    "frontier-duel",
    "open-duel",
    "heritage-duel",
    "archive-duel",
    "digital",
    "multiplayer",
    "leader",
    "short-leader",
    "spell-leader",
    "paired-teams",
    "carnival",
    "world-tour",
    "subgame",
    "raid-boss",
    "persona",
    "intrigue",
    "ante",
];

pub(crate) use leader::chosen_colors;
pub use presets::{PRESET_BANLIST_VERSION, PRESET_IDS, multiplayer, preset};
pub(crate) use validate::required_variants;
pub use validate::{
    DeckEntry, DeckIssue, DeckIssueCode, DeckSubmission, DeckValidationResult, IssueSeverity,
    validate_deck,
};
pub(crate) use validate::{
    chooses_deck_colors, chooses_leader_color, lifts_deck_size, printed_mana_value,
    stated_color_choice, stated_copy_limit, stated_identity_exceptions,
};
pub(crate) mod deck_colors;
pub(crate) mod leave;
