// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Parameters of native.digital@1 (REQ-FMT-004).
use fineprint_dsl::{
    expr::{ObjectSelectorAST, PlayerSelectorAST},
    mana::ManaCostDSL,
};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub(crate) enum Action {
    Conjure {
        definition: String,
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
        zone: Option<Destination>,
    },
    Duplicate {
        objects: ObjectSelectorAST,
        zone: Option<Destination>,
    },
    Seek {
        top: Option<std::num::NonZeroU32>,
        objects: Option<ObjectSelectorAST>,
        player: Option<PlayerSelectorAST>,
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
        #[serde(rename = "putOntoBattlefield")]
        put_onto_battlefield: Option<Entry>,
        #[serde(rename = "thenMoveTo")]
        then_move_to: Option<AfterSeek>,
    },
    ConjureFromBook {
        spellbook: String,
        pool: Vec<String>,
        random: bool,
        zone: Option<Destination>,
    },
    Draft {
        spellbook: String,
        pool: Vec<String>,
    },
    Specialize {
        objects: ObjectSelectorAST,
        variants: BTreeMap<String, String>,
    },
    Heist {
        player: PlayerSelectorAST,
    },
    Perpetual {
        objects: ObjectSelectorAST,
        power: i32,
        toughness: i32,
        #[serde(rename = "powerChange")]
        power_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
        #[serde(rename = "toughnessChange")]
        toughness_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
    },
    Incorporate {
        objects: ObjectSelectorAST,
        mana: ManaCostDSL,
        #[serde(default)]
        power: i32,
        #[serde(default)]
        toughness: i32,
    },
    Intensity {
        objects: ObjectSelectorAST,
        initial: i32,
        delta: i32,
    },
    DoubleTeam,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Destination {
    #[default]
    Hand,
    Library,
    RandomTop(std::num::NonZeroU32),
    Battlefield,
    BattlefieldTapped,
    Graveyard,
    Exile,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Entry {
    Tapped,
    Untapped,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AfterSeek {
    Exile,
    Graveyard,
}
