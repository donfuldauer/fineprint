// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! How long an instruction's effect lasts (REQ-DSL-010, SRS §14.4.5): [`DurationAST`].

use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use serde_json::Value;

use super::util::req;
use crate::ability::{EventMatcher, StepId};
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, deserialize_via_from_json, str_of,
};
use crate::expr::{PlayerSelectorAST, PredicateAST};

/// The duration of an effect (REQ-DSL-010, SRS §14.4.5): an object with a required `kind` and
/// the members that kind has, e.g. `{"kind":"UNTIL_END_OF_TURN"}` or
/// `{"kind":"UNTIL","step":"END","whose":{"ref":"CONTROLLER"}}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DurationAST {
    /// `UNTIL_END_OF_TURN`.
    UntilEndOfTurn,
    /// `UNTIL_YOUR_NEXT_TURN{player}`: until the next turn of that player.
    UntilNextTurnOf {
        /// The player whose next turn ends it.
        player: PlayerSelectorAST,
    },
    /// `UNTIL_YOUR_NEXT_TURN`.
    UntilYourNextTurn,
    /// `UNTIL_END_OF_COMBAT`.
    UntilEndOfCombat,
    /// `UNTIL{step, whose}`: until the given step of the given player's turn.
    Until {
        /// The step or main phase.
        step: StepId,
        /// Whose step.
        whose: PlayerSelectorAST,
    },
    /// `UNTIL{step, whose, afterThisTurn: true}`: the same, but a step of the running turn doesn't
    /// count.
    UntilLater {
        /// The step or main phase.
        step: StepId,
        /// Whose step.
        whose: PlayerSelectorAST,
    },
    /// `FOR_AS_LONG_AS{predicate}` (CR 611.2b).
    ForAsLongAs {
        /// The condition that keeps the effect alive.
        predicate: PredicateAST,
    },
    /// `WHILE_SOURCE_ON_BATTLEFIELD`.
    WhileSourceOnBattlefield,
    /// `WHILE_CONTROLLED_BY{player}`.
    WhileControlledBy {
        /// The controlling player.
        player: PlayerSelectorAST,
    },
    /// `PERMANENT`: for the rest of the game.
    Permanent,
    /// `PERPETUAL`: an extension duration (not a CR term), accepted on the wire.
    Perpetual,
    /// `UNTIL_END_OF_YOUR_NEXT_TURN`: through the following turn of the controller.
    UntilEndOfYourNextTurn,
    /// `UNTIL_END_OF_NEXT_TURN`: through the turn after this one, whoever takes it.
    UntilEndOfNextTurn,
    /// `UNTIL_END_OF_NEXT_TURN_OF{player, fromTurnStart?}`: through the following turn of the
    /// player, who is fixed as the effect begins.
    UntilEndOfNextTurnOf {
        /// The player whose turn is counted.
        player: PlayerSelectorAST,
        /// The effect applies during that turn only (JSON `fromTurnStart`, `true` when given).
        from_turn_start: bool,
        /// The effect ends with the first combat phase of that turn, or with the turn if it has
        /// none (JSON `endsWithCombat`, `true` when given).
        ends_with_combat: bool,
        /// With `ends_with_combat`: the turn in progress counts too, if it is that player's and its
        /// combat phase is still to come (JSON `orThisTurn`, `true` when given).
        or_this_turn: bool,
    },
    /// `UNTIL_EVENT{event, orEndOfTurn?}`: until an event that `event` matches happens, whose
    /// subject and filters are read like those of a triggered ability.
    UntilEvent {
        /// The event that ends the effect. It binds nothing and has no batch.
        event: Box<EventMatcher>,
        /// The effect ends with the turn at the latest (JSON `orEndOfTurn`, `true` when given).
        or_end_of_turn: bool,
    },
    /// `UNTIL_BECOMES_MONARCH{player}`: until one of the players becomes the monarch. They are
    /// fixed as the effect begins, and one who is the monarch already doesn't count (CR 611.2a).
    UntilBecomesMonarch {
        /// The players.
        player: PlayerSelectorAST,
    },
}

impl DurationAST {
    /// Every `kind` string, in declaration order (REQ-DSL-010).
    pub const KINDS: [&'static str; 14] = [
        "UNTIL_END_OF_TURN",
        "UNTIL_YOUR_NEXT_TURN",
        "UNTIL_END_OF_COMBAT",
        "UNTIL",
        "FOR_AS_LONG_AS",
        "WHILE_SOURCE_ON_BATTLEFIELD",
        "WHILE_CONTROLLED_BY",
        "PERMANENT",
        "PERPETUAL",
        "UNTIL_END_OF_YOUR_NEXT_TURN",
        "UNTIL_END_OF_NEXT_TURN_OF",
        "UNTIL_EVENT",
        "UNTIL_END_OF_NEXT_TURN",
        "UNTIL_BECOMES_MONARCH",
    ];

    /// The `kind` string of this duration, e.g. `"UNTIL_END_OF_TURN"` (REQ-DSL-010).
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            DurationAST::UntilEndOfTurn => "UNTIL_END_OF_TURN",
            DurationAST::UntilYourNextTurn | DurationAST::UntilNextTurnOf { .. } => {
                "UNTIL_YOUR_NEXT_TURN"
            }
            DurationAST::UntilEndOfCombat => "UNTIL_END_OF_COMBAT",
            DurationAST::Until { .. } | DurationAST::UntilLater { .. } => "UNTIL",
            DurationAST::ForAsLongAs { .. } => "FOR_AS_LONG_AS",
            DurationAST::WhileSourceOnBattlefield => "WHILE_SOURCE_ON_BATTLEFIELD",
            DurationAST::WhileControlledBy { .. } => "WHILE_CONTROLLED_BY",
            DurationAST::Permanent => "PERMANENT",
            DurationAST::Perpetual => "PERPETUAL",
            DurationAST::UntilEndOfYourNextTurn => "UNTIL_END_OF_YOUR_NEXT_TURN",
            DurationAST::UntilEndOfNextTurn => "UNTIL_END_OF_NEXT_TURN",
            DurationAST::UntilEndOfNextTurnOf { .. } => "UNTIL_END_OF_NEXT_TURN_OF",
            DurationAST::UntilEvent { .. } => "UNTIL_EVENT",
            DurationAST::UntilBecomesMonarch { .. } => "UNTIL_BECOMES_MONARCH",
        }
    }

    /// Whether the effect waits for a later turn to begin before it applies (`fromTurnStart`).
    #[must_use]
    pub const fn starts_later(&self) -> bool {
        matches!(
            self,
            DurationAST::UntilEndOfNextTurnOf {
                from_turn_start: true,
                ..
            }
        )
    }
}

impl FromJson for DurationAST {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "duration")?;
        let out = match str_of(o.req("kind")?, "duration kind")? {
            "UNTIL_END_OF_TURN" => DurationAST::UntilEndOfTurn,
            "UNTIL_YOUR_NEXT_TURN" if o.has("player") => DurationAST::UntilNextTurnOf {
                player: req(&mut o, "player")?,
            },
            "UNTIL_YOUR_NEXT_TURN" => DurationAST::UntilYourNextTurn,
            "UNTIL_END_OF_COMBAT" => DurationAST::UntilEndOfCombat,
            "UNTIL" => {
                let (step, whose) = (req(&mut o, "step")?, req(&mut o, "whose")?);
                match o.opt("afterThisTurn")? {
                    None => DurationAST::Until { step, whose },
                    Some(Value::Bool(true)) => DurationAST::UntilLater { step, whose },
                    Some(_) => return Err("afterThisTurn must be true".to_owned()),
                }
            }
            // CR 611.2b: "for as long as" durations.
            "FOR_AS_LONG_AS" => DurationAST::ForAsLongAs {
                predicate: req(&mut o, "predicate")?,
            },
            "WHILE_SOURCE_ON_BATTLEFIELD" => DurationAST::WhileSourceOnBattlefield,
            "WHILE_CONTROLLED_BY" => DurationAST::WhileControlledBy {
                player: req(&mut o, "player")?,
            },
            "UNTIL_BECOMES_MONARCH" => DurationAST::UntilBecomesMonarch {
                player: req(&mut o, "player")?,
            },
            "PERMANENT" => DurationAST::Permanent,
            "PERPETUAL" => DurationAST::Perpetual,
            "UNTIL_END_OF_YOUR_NEXT_TURN" => DurationAST::UntilEndOfYourNextTurn,
            "UNTIL_END_OF_NEXT_TURN" => DurationAST::UntilEndOfNextTurn,
            "UNTIL_END_OF_NEXT_TURN_OF" => DurationAST::UntilEndOfNextTurnOf {
                player: req(&mut o, "player")?,
                from_turn_start: match o.opt("fromTurnStart")? {
                    None => false,
                    Some(Value::Bool(true)) => true,
                    Some(_) => return Err("fromTurnStart must be true".to_owned()),
                },
                ends_with_combat: match o.opt("endsWithCombat")? {
                    None => false,
                    Some(Value::Bool(true)) => true,
                    Some(_) => return Err("endsWithCombat must be true".to_owned()),
                },
                or_this_turn: match o.opt("orThisTurn")? {
                    None => false,
                    Some(Value::Bool(true))
                        if o.has("endsWithCombat") && !o.has("fromTurnStart") =>
                    {
                        true
                    }
                    Some(_) => {
                        return Err(
                            "orThisTurn must be true, beside endsWithCombat only".to_owned()
                        );
                    }
                },
            },
            "UNTIL_EVENT" => {
                let event: EventMatcher = req(&mut o, "event")?;
                if event.bind.is_some() || event.batch.is_some() || event.batch_by.is_some() {
                    return Err("the event of a duration has no bind and no batch".to_owned());
                }
                DurationAST::UntilEvent {
                    event: Box::new(event),
                    or_end_of_turn: match o.opt("orEndOfTurn")? {
                        None => false,
                        Some(Value::Bool(true)) => true,
                        Some(_) => return Err("orEndOfTurn must be true".to_owned()),
                    },
                }
            }
            other => return Err(format!("unknown duration kind {other:?}")),
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for DurationAST {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        m.serialize_entry("kind", self.kind())?;
        match self {
            DurationAST::Until { step, whose } => {
                m.serialize_entry("step", step)?;
                m.serialize_entry("whose", whose)
            }
            DurationAST::UntilLater { step, whose } => {
                m.serialize_entry("step", step)?;
                m.serialize_entry("whose", whose)?;
                m.serialize_entry("afterThisTurn", &true)
            }
            DurationAST::ForAsLongAs { predicate } => m.serialize_entry("predicate", predicate),
            DurationAST::UntilEvent {
                event,
                or_end_of_turn,
            } => {
                m.serialize_entry("event", event)?;
                if *or_end_of_turn {
                    m.serialize_entry("orEndOfTurn", or_end_of_turn)?;
                }
                Ok(())
            }
            DurationAST::WhileControlledBy { player }
            | DurationAST::UntilNextTurnOf { player }
            | DurationAST::UntilBecomesMonarch { player } => m.serialize_entry("player", player),
            DurationAST::UntilEndOfNextTurnOf {
                player,
                from_turn_start,
                ends_with_combat,
                or_this_turn,
            } => {
                m.serialize_entry("player", player)?;
                if *ends_with_combat {
                    m.serialize_entry("endsWithCombat", ends_with_combat)?;
                }
                if *from_turn_start {
                    m.serialize_entry("fromTurnStart", from_turn_start)?;
                }
                if *or_this_turn {
                    m.serialize_entry("orThisTurn", or_this_turn)?;
                }
                Ok(())
            }
            DurationAST::UntilEndOfTurn
            | DurationAST::UntilYourNextTurn
            | DurationAST::UntilEndOfCombat
            | DurationAST::WhileSourceOnBattlefield
            | DurationAST::Permanent
            | DurationAST::UntilEndOfYourNextTurn
            | DurationAST::UntilEndOfNextTurn
            | DurationAST::Perpetual => Ok(()),
        }
    }
}

impl Serialize for DurationAST {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(DurationAST);
