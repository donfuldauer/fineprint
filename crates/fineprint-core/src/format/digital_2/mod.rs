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
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        definition: String,
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
        zone: Option<Destination>,
    },
    Duplicate {
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        objects: ObjectSelectorAST,
        zone: Option<Destination>,
    },
    Seek {
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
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
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        spellbook: String,
        pool: Vec<String>,
        random: bool,
        #[serde(default)]
        all: bool,
        zone: Option<Destination>,
    },
    Draft {
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        spellbook: String,
        pool: Vec<String>,
        #[serde(default)]
        twice: bool,
        #[serde(rename = "putOntoBattlefield")]
        put_onto_battlefield: Option<Entry>,
        #[serde(default, rename = "chooseOne")]
        choose_one: bool,
    },
    Specialize {
        objects: ObjectSelectorAST,
        #[serde(rename = "paymentOrder")]
        payment_order: Option<Vec<String>>,
        variants: BTreeMap<String, String>,
    },
    Heist {
        player: PlayerSelectorAST,
    },
    Perpetual {
        objects: ObjectSelectorAST,
        choose: Option<PhysicalChoice>,
        #[serde(default)]
        keywords: Vec<String>,
        #[serde(default)]
        abilities: Vec<fineprint_dsl::ability::AbilityAST>,
        #[serde(default, rename = "removeAbilities")]
        remove_abilities: bool,
        #[serde(rename = "basePower")]
        base_power: Option<i32>,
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
    Intensify {
        group: IntensityGroup,
    },
    Intensity {
        objects: ObjectSelectorAST,
        initial: i32,
        delta: i32,
    },
    DoubleTeam,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Entry {
    Tapped,
    Untapped,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PhysicalChoice {
    One,
    Random,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum IntensityGroup {
    #[serde(rename = "SELF")]
    SelfCard,
    Chorus,
    SameName,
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
pub(crate) enum AfterSeek {
    Exile,
    Graveyard,
}

/// EXT-DIGITAL 1.0. An edit of just-created or just-sought cards
/// cannot select unrelated objects or trigger another digital action.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CardChange {
    #[serde(default)]
    pub(crate) keywords: Vec<String>,
    #[serde(default)]
    pub(crate) abilities: Vec<fineprint_dsl::ability::AbilityAST>,
    #[serde(default, rename = "removeAbilities")]
    pub(crate) remove_abilities: bool,
    #[serde(rename = "basePower")]
    pub(crate) base_power: Option<i32>,
    pub(crate) power: i32,
    pub(crate) toughness: i32,
    #[serde(rename = "powerChange")]
    pub(crate) power_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
    #[serde(rename = "toughnessChange")]
    pub(crate) toughness_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
}
