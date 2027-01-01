// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Costs, activation timing and activation limits (REQ-DSL-007, SRS §14.4.2). Mana-payment
//! modifiers (convoke, delve, improvise, assist) are keyword macros and never change a cost.

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use super::common::{check_non_empty, put_opt, vec_of};
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, bool_of, check_free_str, deserialize_via_from_json,
    free_str, ser_check, str_of, u32_of, wire_enum,
};
use crate::expr::{ObjectSelectorAST, ValueExpressionAST, Zone};
use crate::mana::ManaCostDSL;

wire_enum! {
    /// Who may activate this ability instead of the default controller (CR 602.2).
    ActivationPermission {
        /// Any player, including the controller.
        AnyPlayer => "ANY_PLAYER",
        /// Only opponents of the source's current controller.
        Opponents => "OPPONENTS",
        /// Only the permanent's owner, regardless of who controls it.
        Owner => "OWNER",
        /// Only the current controller of the enchanted creature.
        EnchantedController => "ENCHANTED_CONTROLLER",
        /// Only the player whom the source is attacking (CR 508.6).
        AttackedPlayer => "ATTACKED_PLAYER",
        /// Only the player who controlled the resolving effect that gave the ability, and only
        /// while that player controls the permanent.
        Granter => "GRANTER",
    }
}

wire_enum! {
    /// When an activated ability may be activated (REQ-DSL-007). Absent means `INSTANT`.
    ActivationTiming {
        /// `INSTANT`: any time the controller has priority.
        Instant => "INSTANT",
        /// `SORCERY`: only when a sorcery could be cast.
        Sorcery => "SORCERY",
        /// `YOUR_TURN`: only during the controller's turn.
        YourTurn => "YOUR_TURN",
        /// `OPPONENT_TURN`: only during an opponent's turn.
        OpponentTurn => "OPPONENT_TURN",
        /// `COMBAT_ONLY`: only during combat.
        CombatOnly => "COMBAT_ONLY",
        /// `YOUR_UPKEEP`: only during your upkeep.
        YourUpkeep => "YOUR_UPKEEP",
        /// `UPKEEP`: only during any upkeep step.
        Upkeep => "UPKEEP",
        /// `OPPONENT_UPKEEP`: only during an opponent's upkeep.
        OpponentUpkeep => "OPPONENT_UPKEEP",
        /// `YOUR_TURN_BEFORE_ATTACKERS`: only during your turn, before attackers are declared.
        YourTurnBeforeAttackers => "YOUR_TURN_BEFORE_ATTACKERS",
        /// `DECLARE_ATTACKERS`: only during the declare attackers step.
        DeclareAttackers => "DECLARE_ATTACKERS",
        /// `DECLARE_BLOCKERS`: only during the declare blockers step.
        DeclareBlockers => "DECLARE_BLOCKERS",
        /// `END_OF_COMBAT`: only during the end of combat step.
        EndOfCombat => "END_OF_COMBAT",
        /// During the activating player's draw step.
        YourDraw => "YOUR_DRAW",
        /// Before attackers are declared in the turn's first combat phase.
        BeforeAttackers => "BEFORE_ATTACKERS",
        /// The same, only during an opponent's turn.
        OpponentBeforeAttackers => "OPPONENT_BEFORE_ATTACKERS",
        /// Before the turn's first combat phase, only during an opponent's turn.
        OpponentBeforeCombat => "OPPONENT_BEFORE_COMBAT",
        /// Before blockers are declared in the turn's first combat phase.
        BeforeBlockers => "BEFORE_BLOCKERS",
        /// Before the end of combat step of the turn's first combat phase.
        BeforeEndOfCombat => "BEFORE_END_OF_COMBAT",
        /// Any time but during combat, on any player's turn.
        NotDuringCombat => "NOT_DURING_COMBAT",
        /// Before the combat damage step of the turn's first combat phase.
        BeforeCombatDamage => "BEFORE_COMBAT_DAMAGE",
        /// During the activating player's turn, before its ending phase.
        YourTurnBeforeEnd => "YOUR_TURN_BEFORE_END",
    }
}

impl ActivationTiming {
    /// Whether the window closes for the turn as its first combat phase ends (CR 506.8c-e).
    #[must_use]
    pub const fn first_combat_only(self) -> bool {
        matches!(
            self,
            ActivationTiming::BeforeAttackers
                | ActivationTiming::OpponentBeforeAttackers
                | ActivationTiming::OpponentBeforeCombat
                | ActivationTiming::BeforeBlockers
                | ActivationTiming::BeforeEndOfCombat
                | ActivationTiming::BeforeCombatDamage
        )
    }
}

wire_enum! {
    /// Which step of total cost determination applies an intrinsic change (CR 601.2f).
    PriceOperation {
        /// An increase.
        Increase => "INCREASE",
        /// A generic reduction.
        Reduce => "REDUCE",
    }
}

/// An intrinsic change to the generic mana price of a single activation (CR 602.2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationPrice {
    /// Whether the generic payment increases or decreases.
    pub op: PriceOperation,
    /// The amount, evaluated at cost determination.
    pub amount: ValueExpressionAST,
    /// The whole change, in place of `amount`, which is then not written (JSON `mana`).
    pub mana: Option<ManaCostDSL>,
    /// The activation costs the mana cost of this object, X in it being 0 (JSON `manaCostOf`), in
    /// place of `amount`. Without such an object or a mana cost it can't be paid (CR 118.6).
    pub mana_cost_of: Option<crate::expr::ReferenceAST>,
    /// Bind TARGET zero and test the sole targeted permanent instead of the source.
    pub on_target: Option<bool>,
    /// If present, test this condition on the source or selected object.
    pub condition: Option<crate::expr::PredicateAST>,
}

impl FromJson for ActivationPrice {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "activation price")?;
        let mana = o.opt("mana")?.map(mana_of).transpose()?;
        if mana.as_ref().is_some_and(|m| m.symbols().is_empty()) {
            return Err("mana of an activation price names symbols".into());
        }
        let mana_cost_of = o
            .opt("manaCostOf")?
            .map(crate::expr::ReferenceAST::from_json)
            .transpose()?;
        let amount = match (&mana, &mana_cost_of, o.opt("amount")?) {
            (None, None, Some(amount)) => ValueExpressionAST::from_json(amount)?,
            (Some(_), None, None) | (None, Some(_), None) => ValueExpressionAST::Literal(1),
            _ => return Err("an activation price has one of amount, mana and manaCostOf".into()),
        };
        let out = Self {
            op: PriceOperation::from_json(o.req("op")?)?,
            mana,
            mana_cost_of,
            amount,
            on_target: o
                .opt("onTarget")?
                .map(|v| bool_of(v, "onTarget"))
                .transpose()?,
            condition: o
                .opt("condition")?
                .map(crate::expr::PredicateAST::from_json)
                .transpose()?,
        };
        o.finish()?;
        if out.mana_cost_of.is_some()
            && (out.op != PriceOperation::Increase
                || out.on_target.is_some()
                || out.condition.is_some())
        {
            return Err("manaCostOf is an INCREASE without onTarget and condition".into());
        }
        Ok(out)
    }
}

impl Members for ActivationPrice {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        m.serialize_entry("op", &self.op)?;
        match (&self.mana, &self.mana_cost_of) {
            (Some(mana), _) => m.serialize_entry("mana", mana)?,
            (None, Some(of)) => m.serialize_entry("manaCostOf", of)?,
            (None, None) => m.serialize_entry("amount", &self.amount)?,
        }
        put_opt(m, "onTarget", self.on_target.as_ref())?;
        put_opt(m, "condition", self.condition.as_ref())
    }
}

impl Serialize for ActivationPrice {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// How often an ability may be activated or may trigger (REQ-DSL-007, REQ-DSL-006):
/// `{"perTurn"?: n, "perGame"?: n, "group"?: n}` with `n >= 1` and at least one member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivationLimit {
    /// At most this many times each turn.
    pub per_turn: Option<u32>,
    /// At most this many times each game.
    pub per_game: Option<u32>,
    /// Triggered abilities of one object whose limits have the same group share one count (JSON
    /// `group`): one printed ability that needs several matchers.
    pub group: Option<u8>,
}

impl ActivationLimit {
    /// Checks the limit rules.
    fn check(self) -> JResult<()> {
        if self.per_turn.is_none() && self.per_game.is_none() {
            return Err("an activation limit needs perTurn or perGame".to_owned());
        }
        if self.per_turn == Some(0) || self.per_game == Some(0) {
            return Err("an activation limit must be at least 1".to_owned());
        }
        Ok(())
    }
}

impl FromJson for ActivationLimit {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "activation limit")?;
        let out = ActivationLimit {
            per_turn: o
                .opt("perTurn")?
                .map(|n| u32_of(n, "perTurn"))
                .transpose()?,
            per_game: o
                .opt("perGame")?
                .map(|n| u32_of(n, "perGame"))
                .transpose()?,
            group: o
                .opt("group")?
                .map(|n| {
                    u8::try_from(u32_of(n, "group")?)
                        .map_err(|_| "group is a number up to 255".to_owned())
                })
                .transpose()?,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for ActivationLimit {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        put_opt(m, "perTurn", self.per_turn.as_ref())?;
        put_opt(m, "perGame", self.per_game.as_ref())?;
        put_opt(m, "group", self.group.as_ref())
    }
}

impl Serialize for ActivationLimit {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

wire_enum! {
    /// What the objects that pay one cost have to have in common (CR 601.2h).
    CostGroup {
        /// All of them have the same name.
        SharedName => "SHARED_NAME",
        /// No two of them have the same name.
        DifferentNames => "DIFFERENT_NAMES",
        /// All of them are in the graveyard of one player.
        SameGraveyard => "SAME_GRAVEYARD",
        /// All of them have one creature type in common (CR 205.3m).
        SharedCreatureType => "SHARED_CREATURE_TYPE",
        /// All of them have one color in common (CR 105.2).
        SharedColor => "SHARED_COLOR",
        /// They share a card type.
        SharesCardType => "SHARES_CARD_TYPE",
        /// Any number of them up to `count`, also none.
        UpTo => "UP_TO",
        /// Their total mana value is `minTotalMV`, not more.
        ExactTotal => "EXACT_TOTAL",
        /// `minTotalMV` counts the card types among them instead of their mana value.
        CardTypes => "CARD_TYPES",
        /// `minTotalMV` counts the white mana symbols in their mana costs.
        WhiteSymbols => "WHITE_SYMBOLS",
        /// The same for blue.
        BlueSymbols => "BLUE_SYMBOLS",
        /// The same for black.
        BlackSymbols => "BLACK_SYMBOLS",
        /// The same for red.
        RedSymbols => "RED_SYMBOLS",
        /// The same for green.
        GreenSymbols => "GREEN_SYMBOLS",
    }
}

impl CostGroup {
    /// Whether any number of objects pay, up to a total that `minTotalMV` states.
    #[must_use]
    pub const fn is_total(self) -> bool {
        !matches!(
            self,
            CostGroup::SharedName
                | CostGroup::DifferentNames
                | CostGroup::SameGraveyard
                | CostGroup::SharesCardType
                | CostGroup::SharedCreatureType
                | CostGroup::SharedColor
                | CostGroup::UpTo
        )
    }

    /// The color whose mana symbols are counted.
    #[must_use]
    pub const fn symbols_of(self) -> Option<crate::mana::Color> {
        use crate::mana::Color;
        match self {
            CostGroup::WhiteSymbols => Some(Color::White),
            CostGroup::BlueSymbols => Some(Color::Blue),
            CostGroup::BlackSymbols => Some(Color::Black),
            CostGroup::RedSymbols => Some(Color::Red),
            CostGroup::GreenSymbols => Some(Color::Green),
            _ => None,
        }
    }
}

/// One cost component (REQ-DSL-007, SRS §14.4.2): an object whose `cost` member names the
/// node, plus that node's members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CostAST {
    /// `PAY_MANA{mana}`.
    PayMana {
        /// The mana paid.
        mana: ManaCostDSL,
    },
    /// `PAY_LIFE{amount}`.
    PayLife {
        /// Life paid.
        amount: ValueExpressionAST,
    },
    /// `TAP_SOURCE`.
    TapSource,
    /// `UNTAP_SOURCE`.
    UntapSource,
    /// `EXERT_SOURCE`. Exert the activating source for its payer.
    ExertSource,
    /// `REVEAL_CHOICE{store}`: what was chosen in secret for the source under this name becomes
    /// public (CR 701.20a). It can't be paid if nothing was chosen.
    RevealChoice {
        /// The name of the choice, such as `chosenType`.
        store: String,
    },
    /// `DETACH{object}`: unattach the specified permanent as a cost.
    Detach {
        /// The source, the attachment which granted this ability, or a filter for one attachment
        /// of the source that the player chooses (CR 701.3d).
        object: ObjectSelectorAST,
    },
    /// `TAP_OBJECTS{selector,count}`.
    TapObjects {
        /// What is tapped.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `UNTAP_OBJECTS{selector,count}` (CR 701.26b).
    UntapObjects {
        /// What is untapped; it must be tapped.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `SACRIFICE{selector,count}`.
    Sacrifice {
        /// What is sacrificed.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `DISCARD{selector,count,random?}`.
    Discard {
        /// What is discarded.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
        /// `Some(true)`: chosen at random.
        random: Option<bool>,
    },
    /// `EXILE_FROM_ZONE{zone,selector}` plus exactly one of `count` and `minTotalMV`.
    ExileFromZone {
        /// The zone exiled from.
        zone: Zone,
        /// What is exiled.
        selector: ObjectSelectorAST,
        /// How many (exclusive with `min_total_mv`).
        count: Option<ValueExpressionAST>,
        /// Least total mana value exiled (JSON `minTotalMV`; exclusive with `count`).
        min_total_mv: Option<ValueExpressionAST>,
    },
    /// `REMOVE_COUNTERS{from,kind,amount}`.
    RemoveCounters {
        /// Whose counters.
        from: ObjectSelectorAST,
        /// Counter kind (non-empty).
        kind: String,
        /// How many.
        amount: ValueExpressionAST,
    },
    /// `REMOVE_SELECTED_COUNTERS{from,kind?,amount,among}`.
    RemoveSelectedCounters {
        /// Objects whose counters can pay the cost.
        from: ObjectSelectorAST,
        /// Restrict the selection to this non-empty counter kind if provided.
        kind: Option<String>,
        /// Total number that must be removed.
        amount: ValueExpressionAST,
        /// Allow the payer to distribute removals among several objects.
        among: bool,
    },
    /// `PUT_COUNTERS{on,kind,amount}`.
    PutCounters {
        /// Where the counters go.
        on: ObjectSelectorAST,
        /// Counter kind (non-empty).
        kind: String,
        /// How many.
        amount: ValueExpressionAST,
    },
    /// `PUT_IN_LIBRARY{zone,selector,bottom}` (CR 400.3).
    PutInLibrary {
        /// Source zone. No search or random choice is implied.
        zone: Zone,
        /// The single object placed in its owner's library.
        selector: ObjectSelectorAST,
        /// True for the bottom, false for the top.
        bottom: bool,
    },
    /// `EXILE_TO_GRAVEYARD{selector}`: a card goes from exile to its owner's graveyard
    /// (CR 400.3).
    ExileToGraveyard {
        /// The card, whoever owns it.
        selector: ObjectSelectorAST,
    },
    /// `RETURN_TO_HAND{selector}`.
    ReturnToHand {
        /// What is returned.
        selector: ObjectSelectorAST,
    },
    /// `RETURN_TO_HAND{selector,count}` (CR-168). The uncounted
    /// constructor keeps its existing representation.
    ReturnManyToHand {
        /// Eligible permanents.
        selector: ObjectSelectorAST,
        /// Number of distinct permanents returned simultaneously.
        count: ValueExpressionAST,
    },
    /// `BEHOLD{selector,exile}` (CR 701.4).
    Behold {
        /// One matching hand card or controlled permanent.
        selector: ObjectSelectorAST,
        /// Exile this object as part of the same cost.
        exile: bool,
    },
    /// `BEHOLD{selector,exile:false,count}`: several different ones.
    BeholdMany {
        /// The matching hand cards and controlled permanents.
        selector: ObjectSelectorAST,
        /// How many.
        count: ValueExpressionAST,
    },
    /// `TAP_OBJECTS{selector,minTotalPower}`: any number of them with that much power together.
    TapPower {
        /// What can be tapped.
        selector: ObjectSelectorAST,
        /// The least total power (JSON `minTotalPower`).
        least: ValueExpressionAST,
    },
    /// A cost with the member `group`: a condition on all objects that pay it.
    Grouped {
        /// What they have in common.
        group: CostGroup,
        /// The cost without that member.
        cost: Box<CostAST>,
    },
    /// `REVEAL{selector}`.
    Reveal {
        /// What is revealed.
        selector: ObjectSelectorAST,
    },
    /// `REVEAL{selector,count}`. Distinct objects in one payment.
    RevealMany {
        /// Eligible cards in the payer's hand.
        selector: ObjectSelectorAST,
        /// Exact number revealed.
        count: ValueExpressionAST,
    },
    /// `PAY_ENERGY{amount}`.
    PayEnergy {
        /// Energy paid.
        amount: ValueExpressionAST,
    },
    /// `PLAYERS_GAIN_LIFE{players,amount,choose?}`: other players gain life (CR 118.8, 119.7).
    PlayersGainLife {
        /// Who gains life, each of them unless `choose`.
        players: crate::expr::PlayerSelectorAST,
        /// How much each one gains.
        amount: ValueExpressionAST,
        /// `Some(true)`: only one of them, whom the payer chooses.
        choose: Option<bool>,
    },
    /// Put -1/-1 counters on a creature the payer controls (CR 701.68).
    Blight {
        /// Number of counters.
        amount: ValueExpressionAST,
    },
    /// Mill cards as a cost (CR 701.17b).
    Mill {
        /// Number of cards.
        amount: ValueExpressionAST,
    },
    /// `COLLECT_EVIDENCE{n}`.
    CollectEvidence {
        /// Evidence total.
        n: ValueExpressionAST,
    },
    /// `FORAGE`.
    Forage,
    /// `PUT_IN_LIBRARY{zone, selector, bottom, count}` with the group `SAME_GRAVEYARD`: so many
    /// cards from one graveyard, each to its owner's library.
    PutManyInLibrary {
        /// `GRAVEYARD`.
        zone: Zone,
        /// Which cards qualify.
        selector: ObjectSelectorAST,
        /// Whether they go to the bottom.
        bottom: bool,
        /// How many, two or more.
        count: ValueExpressionAST,
    },
    /// `ROLL_DIE{sides}`: roll a die as the cost is paid (CR 706, 601.2h). The ability reads the
    /// result as the memory `cost.object.rolled.result`.
    RollDie {
        /// Number of sides, 2 to 1000.
        sides: u32,
    },
    /// `WATERBEND{mana}`.
    Waterbend {
        /// The mana part.
        mana: ManaCostDSL,
        /// JSON `creaturesOnly`: true. Untapped creatures of the payer can be tapped rather than
        /// pay for any of the mana, but artifacts can't, and paying doesn't waterbend.
        creatures_only: bool,
    },
    /// `LOYALTY{delta}`.
    Loyalty {
        /// Loyalty change.
        delta: ValueExpressionAST,
    },
    /// `PAY_ONE_OF{options}` (CR-176). Choose one cost at announcement.
    PayOneOf {
        /// Distinct branches in printed order.
        options: Vec<CostAST>,
    },
    /// `COMPOSITE{costs}` (non-empty).
    Composite {
        /// The parts, paid together.
        costs: Vec<CostAST>,
    },
}

impl CostAST {
    /// Costs outside activation cannot supply an activation branch index.
    pub(crate) fn ordinary(costs: &[Self], what: &str) -> JResult<()> {
        check_non_empty(costs, what)?;
        if costs.iter().any(|c| matches!(c, Self::PayOneOf { .. })) {
            return Err(format!("PAY_ONE_OF is not valid in {what}"));
        }
        Ok(())
    }

    /// Every cost node name, in declaration order (REQ-DSL-007).
    pub const NAMES: [&'static str; 30] = [
        "PAY_MANA",
        "PAY_LIFE",
        "TAP_SOURCE",
        "UNTAP_SOURCE",
        "TAP_OBJECTS",
        "UNTAP_OBJECTS",
        "SACRIFICE",
        "DISCARD",
        "EXILE_FROM_ZONE",
        "REMOVE_COUNTERS",
        "REMOVE_SELECTED_COUNTERS",
        "PUT_COUNTERS",
        "RETURN_TO_HAND",
        "REVEAL",
        "PAY_ENERGY",
        "BLIGHT",
        "MILL",
        "COLLECT_EVIDENCE",
        "FORAGE",
        "WATERBEND",
        "LOYALTY",
        "COMPOSITE",
        "EXERT_SOURCE",
        "REVEAL_CHOICE",
        "PAY_ONE_OF",
        "BEHOLD",
        "PUT_IN_LIBRARY",
        "DETACH",
        "PLAYERS_GAIN_LIFE",
        "EXILE_TO_GRAVEYARD",
    ];

    /// The `cost` name of this node, e.g. `"PAY_MANA"` (REQ-DSL-007).
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            CostAST::PayMana { .. } => "PAY_MANA",
            CostAST::PayLife { .. } => "PAY_LIFE",
            CostAST::TapSource => "TAP_SOURCE",
            CostAST::UntapSource => "UNTAP_SOURCE",
            CostAST::ExertSource => "EXERT_SOURCE",
            CostAST::RevealChoice { .. } => "REVEAL_CHOICE",
            CostAST::Detach { .. } => "DETACH",
            CostAST::PayOneOf { .. } => "PAY_ONE_OF",
            CostAST::Grouped { cost, .. } => cost.name(),
            CostAST::TapObjects { .. } | CostAST::TapPower { .. } => "TAP_OBJECTS",
            CostAST::UntapObjects { .. } => "UNTAP_OBJECTS",
            CostAST::Sacrifice { .. } => "SACRIFICE",
            CostAST::Discard { .. } => "DISCARD",
            CostAST::ExileFromZone { .. } => "EXILE_FROM_ZONE",
            CostAST::RemoveCounters { .. } => "REMOVE_COUNTERS",
            CostAST::RemoveSelectedCounters { .. } => "REMOVE_SELECTED_COUNTERS",
            CostAST::PutCounters { .. } => "PUT_COUNTERS",
            CostAST::ReturnToHand { .. } | CostAST::ReturnManyToHand { .. } => "RETURN_TO_HAND",
            CostAST::PutInLibrary { .. } | CostAST::PutManyInLibrary { .. } => "PUT_IN_LIBRARY",
            CostAST::ExileToGraveyard { .. } => "EXILE_TO_GRAVEYARD",
            CostAST::Reveal { .. } | CostAST::RevealMany { .. } => "REVEAL",
            CostAST::Behold { .. } | CostAST::BeholdMany { .. } => "BEHOLD",
            CostAST::PayEnergy { .. } => "PAY_ENERGY",
            CostAST::PlayersGainLife { .. } => "PLAYERS_GAIN_LIFE",
            CostAST::Blight { .. } => "BLIGHT",
            CostAST::Mill { .. } => "MILL",
            CostAST::CollectEvidence { .. } => "COLLECT_EVIDENCE",
            CostAST::Forage => "FORAGE",
            CostAST::RollDie { .. } => "ROLL_DIE",
            CostAST::Waterbend { .. } => "WATERBEND",
            CostAST::Loyalty { .. } => "LOYALTY",
            CostAST::Composite { .. } => "COMPOSITE",
        }
    }

    /// The cost without a condition on the group of objects that pay it.
    #[must_use]
    pub fn ungrouped(&self) -> &Self {
        match self {
            CostAST::Grouped { cost, .. } => cost,
            cost => cost,
        }
    }

    /// Whether `group` can be asked of the objects that pay `self`.
    fn can_group(&self, group: CostGroup) -> bool {
        use ValueExpressionAST::Literal;
        if group.is_total() {
            return matches!(self, CostAST::ExileFromZone {
                zone: Zone::Battlefield | Zone::Graveyard | Zone::Hand,
                selector: ObjectSelectorAST::Filter(_),
                count: None,
                min_total_mv: Some(least),
            } if matches!(least, Literal(1..))
                || group == CostGroup::ExactTotal && *least == ValueExpressionAST::X);
        }
        if group == CostGroup::UpTo {
            return matches!(
                self,
                CostAST::Sacrifice {
                    selector: ObjectSelectorAST::Filter(_),
                    count: Literal(1..),
                } | CostAST::TapObjects {
                    selector: ObjectSelectorAST::Filter(_),
                    count: Literal(1..),
                } | CostAST::Discard {
                    selector: ObjectSelectorAST::Filter(_),
                    count: Literal(1..),
                    random: None | Some(false),
                } | CostAST::RevealMany {
                    selector: ObjectSelectorAST::Filter(_),
                    count: Literal(1..),
                } | CostAST::ExileFromZone {
                    zone: Zone::Battlefield | Zone::Graveyard | Zone::Hand,
                    selector: ObjectSelectorAST::Filter(_),
                    count: Some(Literal(1..)),
                    ..
                }
            );
        }
        let (selector, zone) = match self {
            CostAST::Sacrifice {
                selector,
                count: Literal(2..),
            }
            | CostAST::TapObjects {
                selector,
                count: Literal(2..),
            } => (selector, Zone::Battlefield),
            CostAST::Discard {
                selector,
                count: Literal(2..),
                random: None | Some(false),
            } => (selector, Zone::Hand),
            CostAST::ExileFromZone {
                zone,
                selector,
                count: Some(Literal(2..)),
                ..
            } => (selector, *zone),
            CostAST::RevealMany {
                selector,
                count: Literal(2..),
            } => (selector, Zone::Hand),
            CostAST::PutManyInLibrary {
                zone: Zone::Graveyard,
                selector,
                count: Literal(2..),
                ..
            } => {
                return group == CostGroup::SameGraveyard
                    && matches!(selector, ObjectSelectorAST::Filter(_));
            }
            // CR 701.4a. From the hand and the battlefield, so not from one graveyard.
            CostAST::BeholdMany {
                selector,
                count: Literal(2..),
            } => (selector, Zone::Battlefield),
            _ => return false,
        };
        matches!(selector, ObjectSelectorAST::Filter(_))
            && (group != CostGroup::SameGraveyard || zone == Zone::Graveyard)
    }

    /// Checks the node-level rules a hand-built value could break (non-shallow parts check
    /// themselves when written).
    fn check(&self) -> JResult<()> {
        match self {
            CostAST::Detach { object }
                if !matches!(
                    object,
                    ObjectSelectorAST::Ref(
                        crate::expr::ReferenceAST::SelfRef
                            | crate::expr::ReferenceAST::GrantSource { .. }
                    ) | ObjectSelectorAST::Filter(_)
                ) =>
            {
                Err("DETACH must name SELF or GRANT_SOURCE, or filter attachments".into())
            }
            CostAST::Grouped { group, cost } => {
                cost.check()?;
                if cost.can_group(*group) {
                    Ok(())
                } else {
                    Err("group needs a cost of two or more chosen objects of a fitting zone, or minTotalMV".into())
                }
            }
            CostAST::TapPower { selector, least } => {
                if matches!(selector, ObjectSelectorAST::Filter(_))
                    && matches!(least, ValueExpressionAST::Literal(1..))
                {
                    Ok(())
                } else {
                    Err("minTotalPower needs a filter and a positive number".into())
                }
            }
            CostAST::ExileFromZone {
                count,
                min_total_mv,
                ..
            } => match (count, min_total_mv) {
                (Some(_), None) | (None, Some(_)) => Ok(()),
                _ => Err("EXILE_FROM_ZONE needs exactly one of count and minTotalMV".to_owned()),
            },
            CostAST::RemoveCounters { kind, .. }
            | CostAST::RemoveSelectedCounters {
                kind: Some(kind), ..
            }
            | CostAST::PutCounters { kind, .. } => check_free_str(kind, "counter kind"),
            CostAST::Composite { costs }
                if costs.iter().any(|c| matches!(c, Self::PayOneOf { .. })) =>
            {
                Err("PAY_ONE_OF must be a top-level activation cost".into())
            }
            CostAST::ExileToGraveyard { selector } => {
                if matches!(selector, ObjectSelectorAST::Filter(f)
                    if matches!(f.zones.as_deref(), Some([Zone::Exile]))
                        && f.count.is_none() && f.ordering.is_none())
                {
                    Ok(())
                } else {
                    Err("EXILE_TO_GRAVEYARD needs a filter of cards in EXILE".into())
                }
            }
            CostAST::PutInLibrary { zone, selector, .. } => {
                let source = matches!(
                    selector,
                    ObjectSelectorAST::Ref(crate::expr::ReferenceAST::SelfRef)
                );
                let selected = matches!(selector, ObjectSelectorAST::Filter(f)
                    if matches!(f.zones.as_deref(), Some([only]) if only == zone)
                        && f.count.is_none() && f.ordering.is_none());
                if matches!(zone, Zone::Hand | Zone::Battlefield | Zone::Graveyard)
                    && (source || selected)
                {
                    Ok(())
                } else {
                    Err("PUT_IN_LIBRARY needs SELF or a matching source zone".into())
                }
            }
            CostAST::Behold { selector, .. } | CostAST::BeholdMany { selector, .. } => {
                if matches!(selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_deref().is_some_and(behold_zones)
                        && f.count.is_none() && f.ordering.is_none() && f.predicate.is_some())
                {
                    Ok(())
                } else {
                    Err("BEHOLD requires a quality on the battlefield and in hand or exile".into())
                }
            }
            CostAST::Composite { costs } => check_non_empty(costs, "COMPOSITE costs"),
            CostAST::RollDie { sides } if !(2..=1000).contains(sides) => {
                Err("ROLL_DIE needs a die with 2 to 1000 sides".into())
            }
            CostAST::PayOneOf { options } => {
                use ValueExpressionAST::Literal;
                let fixed = |c: &Self| match c {
                    Self::PayMana { mana } => !mana
                        .symbols()
                        .iter()
                        .any(|s| matches!(s, crate::mana::ManaSymbol::Variable(_))),
                    Self::PayLife {
                        amount: Literal(1..),
                    }
                    | Self::Sacrifice {
                        count: Literal(1..),
                        ..
                    }
                    | Self::Discard {
                        count: Literal(1..),
                        random: None | Some(false),
                        ..
                    } => true,
                    _ => false,
                };
                if (2..=32).contains(&options.len())
                    && options
                        .iter()
                        .enumerate()
                        .all(|(i, item)| fixed(item) && !options[..i].contains(item))
                {
                    Ok(())
                } else {
                    Err("PAY_ONE_OF requires 2 to 32 distinct fixed activation costs".into())
                }
            }
            _ => Ok(()),
        }
    }
}

/// Whether an object for BEHOLD is looked for in the hand and on the battlefield, or also in exile.
fn behold_zones(zones: &[Zone]) -> bool {
    let known = [Zone::Hand, Zone::Battlefield, Zone::Exile];
    zones.len() > 1
        && zones.contains(&Zone::Battlefield)
        && (zones.iter().enumerate()).all(|(i, z)| known.contains(z) && !zones[..i].contains(z))
}

/// Decodes a mana cost symbol string.
fn mana_of(v: &Value) -> JResult<ManaCostDSL> {
    ManaCostDSL::parse(str_of(v, "mana")?).map_err(|e| format!("mana: {e}"))
}

/// Decodes a required value-expression member.
fn value_req(o: &mut Obj<'_>, key: &str) -> JResult<ValueExpressionAST> {
    ValueExpressionAST::from_json(o.req(key)?)
}

/// Decodes a required selector member.
fn sel_req(o: &mut Obj<'_>, key: &str) -> JResult<ObjectSelectorAST> {
    ObjectSelectorAST::from_json(o.req(key)?)
}

impl FromJson for CostAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "cost")?;
        let group = o.opt("group")?.map(CostGroup::from_json).transpose()?;
        let out = match str_of(o.req("cost")?, "cost")? {
            "PAY_MANA" => CostAST::PayMana {
                mana: mana_of(o.req("mana")?)?,
            },
            "PAY_LIFE" => CostAST::PayLife {
                amount: value_req(&mut o, "amount")?,
            },
            "TAP_SOURCE" => CostAST::TapSource,
            "UNTAP_SOURCE" => CostAST::UntapSource,
            "EXERT_SOURCE" => CostAST::ExertSource,
            "REVEAL_CHOICE" => {
                let store = str_of(o.req("store")?, "store")?;
                if store.trim().is_empty() {
                    return Err("REVEAL_CHOICE needs the name of a choice".into());
                }
                CostAST::RevealChoice {
                    store: store.to_owned(),
                }
            }
            "DETACH" => CostAST::Detach {
                object: sel_req(&mut o, "object")?,
            },
            "PAY_ONE_OF" => CostAST::PayOneOf {
                options: vec_of(o.req("options")?, "PAY_ONE_OF options", true)?,
            },
            "TAP_OBJECTS" => {
                let selector = sel_req(&mut o, "selector")?;
                match o.opt("minTotalPower")? {
                    Some(least) => CostAST::TapPower {
                        selector,
                        least: ValueExpressionAST::from_json(least)?,
                    },
                    None => CostAST::TapObjects {
                        selector,
                        count: value_req(&mut o, "count")?,
                    },
                }
            }
            "UNTAP_OBJECTS" => CostAST::UntapObjects {
                selector: sel_req(&mut o, "selector")?,
                count: value_req(&mut o, "count")?,
            },
            "SACRIFICE" => CostAST::Sacrifice {
                selector: sel_req(&mut o, "selector")?,
                count: value_req(&mut o, "count")?,
            },
            "DISCARD" => CostAST::Discard {
                selector: sel_req(&mut o, "selector")?,
                count: value_req(&mut o, "count")?,
                random: o.opt("random")?.map(|b| bool_of(b, "random")).transpose()?,
            },
            "EXILE_FROM_ZONE" => CostAST::ExileFromZone {
                zone: Zone::from_json(o.req("zone")?)?,
                selector: sel_req(&mut o, "selector")?,
                count: o
                    .opt("count")?
                    .map(ValueExpressionAST::from_json)
                    .transpose()?,
                min_total_mv: o
                    .opt("minTotalMV")?
                    .map(ValueExpressionAST::from_json)
                    .transpose()?,
            },
            "REMOVE_COUNTERS" => CostAST::RemoveCounters {
                from: sel_req(&mut o, "from")?,
                kind: free_str(o.req("kind")?, "counter kind")?,
                amount: value_req(&mut o, "amount")?,
            },
            "REMOVE_SELECTED_COUNTERS" => CostAST::RemoveSelectedCounters {
                from: sel_req(&mut o, "from")?,
                kind: o
                    .opt("kind")?
                    .map(|k| free_str(k, "counter kind"))
                    .transpose()?,
                amount: value_req(&mut o, "amount")?,
                among: bool_of(o.req("among")?, "among")?,
            },
            "PUT_COUNTERS" => CostAST::PutCounters {
                on: sel_req(&mut o, "on")?,
                kind: free_str(o.req("kind")?, "counter kind")?,
                amount: value_req(&mut o, "amount")?,
            },
            "EXILE_TO_GRAVEYARD" => CostAST::ExileToGraveyard {
                selector: sel_req(&mut o, "selector")?,
            },
            "PUT_IN_LIBRARY" => {
                let zone = Zone::from_json(o.req("zone")?)?;
                let selector = sel_req(&mut o, "selector")?;
                let bottom = bool_of(o.req("bottom")?, "bottom")?;
                match o.opt("count")? {
                    Some(_) if group.is_none() => {
                        return Err("PUT_IN_LIBRARY with count needs a group".into());
                    }
                    Some(count) => CostAST::PutManyInLibrary {
                        zone,
                        selector,
                        bottom,
                        count: ValueExpressionAST::from_json(count)?,
                    },
                    None => CostAST::PutInLibrary {
                        zone,
                        selector,
                        bottom,
                    },
                }
            }
            "RETURN_TO_HAND" => {
                let selector = sel_req(&mut o, "selector")?;
                match o.opt("count")? {
                    Some(count) => CostAST::ReturnManyToHand {
                        selector,
                        count: ValueExpressionAST::from_json(count)?,
                    },
                    None => CostAST::ReturnToHand { selector },
                }
            }
            "BEHOLD" => {
                let selector = sel_req(&mut o, "selector")?;
                let exile = bool_of(o.req("exile")?, "exile")?;
                match o.opt("count")? {
                    Some(_) if exile => return Err("BEHOLD with count exiles nothing".into()),
                    Some(count) => CostAST::BeholdMany {
                        selector,
                        count: ValueExpressionAST::from_json(count)?,
                    },
                    None => CostAST::Behold { selector, exile },
                }
            }
            "REVEAL" => {
                let selector = sel_req(&mut o, "selector")?;
                match o.opt("count")? {
                    Some(n) => CostAST::RevealMany {
                        selector,
                        count: ValueExpressionAST::from_json(n)?,
                    },
                    None => CostAST::Reveal { selector },
                }
            }
            "PAY_ENERGY" => CostAST::PayEnergy {
                amount: value_req(&mut o, "amount")?,
            },
            "PLAYERS_GAIN_LIFE" => CostAST::PlayersGainLife {
                players: crate::expr::PlayerSelectorAST::from_json(o.req("players")?)?,
                amount: value_req(&mut o, "amount")?,
                choose: super::common::opt_bool(&mut o, "choose")?,
            },
            "BLIGHT" => CostAST::Blight {
                amount: value_req(&mut o, "amount")?,
            },
            "MILL" => CostAST::Mill {
                amount: value_req(&mut o, "amount")?,
            },
            "COLLECT_EVIDENCE" => CostAST::CollectEvidence {
                n: value_req(&mut o, "n")?,
            },
            "FORAGE" => CostAST::Forage,
            "ROLL_DIE" => CostAST::RollDie {
                sides: (o.req("sides")?.as_u64())
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("ROLL_DIE needs a number of sides")?,
            },
            "WATERBEND" => CostAST::Waterbend {
                mana: mana_of(o.req("mana")?)?,
                creatures_only: match super::common::opt_bool(&mut o, "creaturesOnly")? {
                    Some(false) => return Err("creaturesOnly is true or absent".into()),
                    given => given.is_some(),
                },
            },
            "LOYALTY" => CostAST::Loyalty {
                delta: value_req(&mut o, "delta")?,
            },
            "COMPOSITE" => CostAST::Composite {
                costs: vec_of(o.req("costs")?, "COMPOSITE costs", true)?,
            },
            other => return Err(format!("unknown cost {other:?}")),
        };
        let out = match group {
            Some(group) => CostAST::Grouped {
                group,
                cost: Box::new(out),
            },
            None => out,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for CostAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        if let CostAST::Grouped { group, cost } = self {
            cost.members(m)?;
            return m.serialize_entry("group", group);
        }
        m.serialize_entry("cost", self.name())?;
        match self {
            // Written above.
            CostAST::Grouped { .. } => Ok(()),
            CostAST::TapPower { selector, least } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("minTotalPower", least)
            }
            CostAST::BeholdMany { selector, count } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("exile", &false)?;
                m.serialize_entry("count", count)
            }
            CostAST::PayMana { mana } => m.serialize_entry("mana", mana),
            CostAST::Waterbend {
                mana,
                creatures_only,
            } => {
                m.serialize_entry("mana", mana)?;
                put_opt(m, "creaturesOnly", creatures_only.then_some(&true))
            }
            CostAST::PayLife { amount } | CostAST::PayEnergy { amount } => {
                m.serialize_entry("amount", amount)
            }
            CostAST::Detach { object } => m.serialize_entry("object", object),
            CostAST::TapSource | CostAST::UntapSource | CostAST::ExertSource | CostAST::Forage => {
                Ok(())
            }
            CostAST::TapObjects { selector, count }
            | CostAST::UntapObjects { selector, count }
            | CostAST::ReturnManyToHand { selector, count }
            | CostAST::RevealMany { selector, count }
            | CostAST::Sacrifice { selector, count } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("count", count)
            }
            CostAST::Discard {
                selector,
                count,
                random,
            } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("count", count)?;
                put_opt(m, "random", random.as_ref())
            }
            CostAST::ExileFromZone {
                zone,
                selector,
                count,
                min_total_mv,
            } => {
                m.serialize_entry("zone", zone)?;
                m.serialize_entry("selector", selector)?;
                put_opt(m, "count", count.as_ref())?;
                put_opt(m, "minTotalMV", min_total_mv.as_ref())
            }
            CostAST::RemoveCounters { from, kind, amount } => {
                m.serialize_entry("from", from)?;
                m.serialize_entry("kind", kind)?;
                m.serialize_entry("amount", amount)
            }
            CostAST::RemoveSelectedCounters {
                from,
                kind,
                amount,
                among,
            } => {
                m.serialize_entry("from", from)?;
                put_opt(m, "kind", kind.as_ref())?;
                m.serialize_entry("amount", amount)?;
                m.serialize_entry("among", among)
            }
            CostAST::PutCounters { on, kind, amount } => {
                m.serialize_entry("on", on)?;
                m.serialize_entry("kind", kind)?;
                m.serialize_entry("amount", amount)
            }
            CostAST::Behold { selector, exile } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("exile", exile)
            }
            CostAST::ExileToGraveyard { selector } => m.serialize_entry("selector", selector),
            CostAST::PutInLibrary {
                zone,
                selector,
                bottom,
            } => {
                m.serialize_entry("zone", zone)?;
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("bottom", bottom)
            }
            CostAST::PutManyInLibrary {
                zone,
                selector,
                bottom,
                count,
            } => {
                m.serialize_entry("zone", zone)?;
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("bottom", bottom)?;
                m.serialize_entry("count", count)
            }
            CostAST::ReturnToHand { selector } | CostAST::Reveal { selector } => {
                m.serialize_entry("selector", selector)
            }
            CostAST::PlayersGainLife {
                players,
                amount,
                choose,
            } => {
                m.serialize_entry("players", players)?;
                m.serialize_entry("amount", amount)?;
                put_opt(m, "choose", choose.as_ref())
            }
            CostAST::Blight { amount } | CostAST::Mill { amount } => {
                m.serialize_entry("amount", amount)
            }
            CostAST::CollectEvidence { n } => m.serialize_entry("n", n),
            CostAST::RevealChoice { store } => m.serialize_entry("store", store),
            CostAST::RollDie { sides } => m.serialize_entry("sides", sides),
            CostAST::Loyalty { delta } => m.serialize_entry("delta", delta),
            CostAST::Composite { costs } => m.serialize_entry("costs", costs),
            CostAST::PayOneOf { options } => m.serialize_entry("options", options),
        }
    }
}

impl Serialize for CostAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// Decodes a non-empty `CostAST` array (the `cost` member of an activated ability and of a
/// `RULE` static effect).
pub(crate) fn costs_from(v: &Value, what: &str) -> JResult<Vec<CostAST>> {
    vec_of(v, what, true)
}

deserialize_via_from_json!(ActivationLimit, ActivationPrice, CostAST);
