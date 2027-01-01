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
        player: Option<PlayerSelectorAST>,
        #[serde(rename = "entryCounters")]
        entry_counters: Option<EntryCounters>,
        /// The permanent that they enter attached to.
        #[serde(rename = "attachedTo")]
        attached_to: Option<ObjectSelectorAST>,
    },
    /// Cards picked at random among the registered ones that match `objects`.
    ConjureRandom {
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        /// Predicates as in a selector without zones.
        objects: serde_json::Map<String, serde_json::Value>,
        /// The player creates tokens that are copies of the cards instead of the cards.
        #[serde(default)]
        token: bool,
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
        zone: Option<Destination>,
        player: Option<PlayerSelectorAST>,
        #[serde(rename = "entryCounters")]
        entry_counters: Option<EntryCounters>,
    },
    Duplicate {
        #[serde(rename = "thenEdit")]
        then_edit: Option<Box<CardChange>>,
        objects: ObjectSelectorAST,
        zone: Option<Destination>,
        player: Option<PlayerSelectorAST>,
        #[serde(rename = "entryCounters")]
        entry_counters: Option<EntryCounters>,
        /// The link that names the cards which are exiled (CR 607.2a).
        #[serde(rename = "linkId")]
        link_id: Option<String>,
        /// As many cards at random from `objects`, chosen anew for each player who conjures and read
        /// as if that player controlled the effect.
        #[serde(rename = "randomPerPlayer")]
        random_per_player: Option<fineprint_dsl::expr::ValueExpressionAST>,
    },
    /// Duplicates of one card that the player owns outside the game and chooses.
    DuplicateOutside {
        /// Predicates as in a selector without zones.
        filter: serde_json::Map<String, serde_json::Value>,
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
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
        player: Option<PlayerSelectorAST>,
        /// How many different cards of the pool, one if omitted.
        count: Option<fineprint_dsl::expr::ValueExpressionAST>,
        /// Predicates as in a selector without zones; only matching cards of the pool count.
        filter: Option<serde_json::Map<String, serde_json::Value>>,
        #[serde(rename = "entryCounters")]
        entry_counters: Option<EntryCounters>,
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
        player: Option<PlayerSelectorAST>,
    },
    Specialize {
        objects: ObjectSelectorAST,
        #[serde(rename = "paymentOrder")]
        payment_order: Option<Vec<String>>,
        variants: BTreeMap<String, String>,
    },
    /// The specialized cards among `objects` have the definition again that they had before.
    Unspecialize {
        objects: ObjectSelectorAST,
    },
    Heist {
        player: PlayerSelectorAST,
    },
    /// Read by [`parse`]: the change fields stand next to `objects` and `choose`.
    #[serde(skip)]
    Perpetual {
        objects: ObjectSelectorAST,
        choose: Option<PhysicalChoice>,
        change: Box<CardChange>,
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
        /// By how much, one if omitted.
        amount: Option<fineprint_dsl::expr::ValueExpressionAST>,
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
    /// Tapped and attacking (CR 508.4).
    BattlefieldAttacking,
    Graveyard,
    Exile,
    /// CR 406.3. Nobody may look at the card.
    ExileFaceDown,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AfterSeek {
    Exile,
    Graveyard,
}

/// The counters of each kind with which conjured cards enter the battlefield.
pub(crate) type EntryCounters = BTreeMap<String, fineprint_dsl::expr::ValueExpressionAST>;

/// A number written plainly, or an expression that is worked out before any card changes.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Amount {
    Fixed(i32),
    Expr(fineprint_dsl::expr::ValueExpressionAST),
}

/// EXT-DIGITAL 1.0. An edit of just-created or just-sought cards
/// cannot select unrelated objects or trigger another digital action.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct CardChange {
    #[serde(default)]
    pub(crate) keywords: Vec<String>,
    #[serde(default)]
    pub(crate) abilities: Vec<fineprint_dsl::ability::AbilityAST>,
    #[serde(default)]
    pub(crate) remove_abilities: bool,
    pub(crate) base_power: Option<Amount>,
    pub(crate) base_toughness: Option<Amount>,
    pub(crate) power: i32,
    pub(crate) toughness: i32,
    pub(crate) power_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
    pub(crate) toughness_change: Option<fineprint_dsl::expr::ValueExpressionAST>,
    pub(crate) set_card_types: Option<Vec<String>>,
    pub(crate) set_subtypes: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) add_card_types: Vec<String>,
    #[serde(default)]
    pub(crate) add_subtypes: Vec<String>,
    #[serde(default)]
    pub(crate) add_supertypes: Vec<String>,
    pub(crate) colors: Option<Vec<String>>,
    pub(crate) mana_cost: Option<ManaCostDSL>,
    /// The cards gain the protection abilities that these objects have.
    pub(crate) protection_of: Option<ObjectSelectorAST>,
    /// The cards gain a copy of the ability that is resolving.
    #[serde(default)]
    pub(crate) gain_this_ability: bool,
    /// The cards lose the ability that is resolving.
    #[serde(default)]
    pub(crate) lose_this_ability: bool,
}

/// The action that `params` describe. Unknown and missing fields are refused.
pub(crate) fn parse(params: &BTreeMap<String, serde_json::Value>) -> Option<Action> {
    let mut fields: serde_json::Map<_, _> = params.clone().into_iter().collect();
    if fields.get("kind").and_then(|k| k.as_str()) != Some("PERPETUAL") {
        return serde_json::from_value(fields.into()).ok();
    }
    fields.remove("kind");
    let objects = serde_json::from_value(fields.remove("objects")?).ok()?;
    let choose = match fields.remove("choose") {
        Some(choice) => serde_json::from_value(choice).ok()?,
        None => None,
    };
    let change = serde_json::from_value(fields.into()).ok()?;
    Some(Action::Perpetual {
        objects,
        choose,
        change,
    })
}
