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
        zone: Option<Destination>,
    },
    Duplicate {
        objects: ObjectSelectorAST,
        zone: Option<Destination>,
    },
    Seek {
        objects: Option<ObjectSelectorAST>,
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
    Battlefield,
    Graveyard,
    Exile,
}
