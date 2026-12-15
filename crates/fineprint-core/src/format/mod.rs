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
pub mod archenemy;
mod commander;
pub mod community;
pub(crate) mod digital_1;
pub(crate) mod digital_2;
pub mod ext_unset;
pub mod planechase;
pub mod subgames;
pub(crate) mod vanguard_conspiracy;
pub use commander::{brawl, commander};
mod banlist;
mod config;
mod presets;
pub mod thg;
mod validate;

#[cfg(test)]
mod tests;

pub use banlist::{BanList, BanListRef, BanListSource, CardCatalog, CardFacts};
pub use config::{
    CardPolicy, CommanderRules, DeckRules, DigitalExtensions, FirstTurnDrawRule, FormatConfig,
    FormatConfigError, MulliganRule, MulliganRules, PlayerRules, PolicyAction, RULES_BASELINE,
    TimeoutPolicy,
};
/// Public client menu. PRESET_IDS remains the two-player constructed subset.
pub const ALL_PRESET_IDS: &[&str] = &[
    "standard",
    "pioneer",
    "modern",
    "legacy",
    "vintage",
    "digital",
    "multiplayer",
    "commander",
    "brawl",
    "oathbreaker",
    "two-headed-giant",
    "unset",
    "planechase",
    "subgame",
    "archenemy",
    "vanguard",
    "conspiracy",
    "ante",
];

pub use presets::{PRESET_BANLIST_VERSION, PRESET_IDS, multiplayer, preset};
pub(crate) use validate::required_variants;
pub use validate::{
    DeckEntry, DeckIssue, DeckIssueCode, DeckSubmission, DeckValidationResult, IssueSeverity,
    validate_deck,
};
pub(crate) mod leave;
