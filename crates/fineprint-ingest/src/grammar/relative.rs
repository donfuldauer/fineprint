// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Quantities relative to a named player or to each recipient of an action.
use super::{
    amounts, selection,
    semantic::{Rule, Targets},
};
use pest::iterators::{Pair, Pairs};
use serde_json::{Value, json};

fn individual(player: &Value) -> Option<Value> {
    if player.get("players").is_some() || player["ref"] == "EACH_OPPONENT" {
        Some(json!({"ref":"BOUND","var":"$effectRecipient"}))
    } else {
        player.get("ref")?;
        Some(player.clone())
    }
}

fn player_attr(mut player: Value, attr: &str) -> Value {
    player["attr"] = json!(attr);
    json!({"PLAYER_ATTR":player})
}

fn scaled(amount: Value, count: Value) -> Value {
    if amount == json!({"LITERAL":1}) {
        count
    } else {
        json!({"MATH":{"op":"MUL","lhs":amount,"rhs":count}})
    }
}

impl Targets {
    fn quantity_actor(&mut self, text: &str, receiver: Option<&Value>) -> Option<Value> {
        let actor = text.strip_suffix("'s").unwrap_or(text);
        match actor {
            "their" | "they" => individual(receiver?),
            "that player" | "that opponent"
                if receiver.is_some_and(|r| r["ref"] != "CONTROLLER") =>
            {
                let receiver = receiver?;
                if actor == "that opponent" && receiver.get("players").is_some() {
                    return None;
                }
                individual(receiver)
            }
            "your" => self.reference("you"),
            _ => self.reference(actor),
        }
    }

    /// A player named in the qualifier is a target even though none of
    /// the permanents selected through that player are targets (CR 115.10).
    pub(super) fn controlled_group(
        &mut self,
        text: &str,
        receiver: Option<&Value>,
    ) -> Option<Value> {
        for actor in [
            "that player or that luminary's controller",
            "that player or that permanent's controller",
            "they",
            "target player",
            "target opponent",
            "that player",
            "that opponent",
            "defending player",
        ] {
            let verb = if actor == "they" {
                "control"
            } else {
                "controls"
            };
            let Some((kind, quality)) = text.split_once(&format!(" {actor} {verb}")) else {
                continue;
            };
            if quality.contains(" control") {
                return None;
            }
            let mut group = selection::live_filter(&format!("{kind}{quality}"), false)?;
            group.as_object_mut()?.remove("zones");
            let player = self.quantity_actor(actor, receiver)?;
            return Some(
                json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[group,{"pred":"CONTROLLED_BY","player":player}]}),
            );
        }
        None
    }

    /// CR 115.10. A single target player is shared by the entire set, even
    /// when two permanent types are joined in the subject of a change.
    pub(super) fn target_controlled_change(&mut self, text: &str) -> Option<Value> {
        let at = text.find(" target ").or_else(|| text.find(" that "))?;
        let kinds = text[..at].replace(" and ", " or ");
        self.controlled_group(&format!("{kinds}{}", &text[at..]), None)
    }

    fn relative_collection(
        &mut self,
        group: Pair<'_, Rule>,
        receiver: Option<&Value>,
    ) -> Option<Value> {
        let text = group.as_str();
        if let Some((kind, where_)) = text.split_once(" in ") {
            let kind = kind
                .strip_suffix('s')
                .unwrap_or(kind)
                .strip_suffix("card")?
                .trim_end();
            let (who, zone) = where_.rsplit_once(' ')?;
            let owner = self.quantity_actor(who, receiver)?;
            if kind.is_empty() {
                let attr = match zone {
                    "hand" => "HAND_SIZE",
                    "graveyard" => "GRAVEYARD_SIZE",
                    "library" => "LIBRARY_SIZE",
                    _ => return None,
                };
                return Some(player_attr(owner, attr));
            }
            // Only the size of a hidden zone is public.
            if zone != "graveyard" {
                return None;
            }
            let filter = selection::typed_card(kind)?;
            return Some(
                json!({"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[filter,{"pred":"OWNED_BY","player":owner}]}}),
            );
        }
        let filter = self.controlled_group(text, receiver)?;
        Some(json!({"COUNT":filter}))
    }

    pub(super) fn relative_expression(
        &mut self,
        value: Pair<'_, Rule>,
        receiver: Option<&Value>,
    ) -> Option<Value> {
        let text = value.as_str();
        if let Some(t) = text.strip_prefix("half ").or_else(|| {
            text.strip_prefix("a ")
                .and_then(|s| s.split_once(" of ").map(|(_, t)| t))
        }) {
            let (t, _) = t.split_once(", rounded ")?;
            let t = t.strip_suffix(" total").unwrap_or(t);
            let (name, kind) = t.rsplit_once(' ')?;
            let player = self.quantity_actor(name, receiver)?;
            let attr = match kind {
                "life" => "LIFE",
                "library" => "LIBRARY_SIZE",
                "hand" => "HAND_SIZE",
                _ => return None,
            };
            let lhs = player_attr(player, attr);
            return super::amounts::rounded(text, text, lhs);
        }
        if let Some(owner) = text.strip_suffix(" life total") {
            return Some(player_attr(self.quantity_actor(owner, receiver)?, "LIFE"));
        }
        let inner = value.into_inner().next()?;
        if inner.as_rule() == Rule::quantity_history {
            let player = self.quantity_actor("that player", receiver)?;
            return super::quantity_forms::history(text, &player);
        }
        let count = self.relative_collection(inner, receiver)?;
        Some(if text.starts_with("twice ") {
            scaled(json!({"LITERAL":2}), count)
        } else {
            count
        })
    }

    pub(super) fn recipient_expression(
        &mut self,
        part: Pair<'_, Rule>,
        source: Option<&Value>,
        receiver: Option<&Value>,
    ) -> Option<Value> {
        if part.as_rule() == Rule::rounded_value {
            let text = part.as_str();
            let amount = self.recipient_expression(part.into_inner().next()?, source, receiver)?;
            return super::amounts::rounded(text, text, amount);
        }
        if matches!(part.as_rule(), Rule::relative_value | Rule::rounded_half) {
            self.relative_expression(part, receiver)
        } else {
            self.expression(part, source)
        }
    }

    pub(super) fn recipient_scale(
        &mut self,
        amount: Value,
        scale: Option<Pair<'_, Rule>>,
        receiver: Option<&Value>,
    ) -> Option<Value> {
        if let Some(part) = scale.clone()
            && let Some(group) = part.into_inner().next()
        {
            if group.as_rule() == Rule::relative_collection {
                let count = self.relative_collection(group, receiver)?;
                return Some(scaled(amount, count));
            }
            // CR 608.2h. A singular pronoun names the previously bound
            // permanent, including its last state before a death event.
            if let Some(kind) = group.as_str().strip_suffix(" counter on it")
                && !kind.contains(' ')
            {
                let mut subject = self.reference("it")?;
                subject.get("ref")?;
                subject["attr"] = json!({"COUNTERS":kind});
                return Some(scaled(amount, json!({"ATTR":subject})));
            }
        }
        amounts::per(amount, scale)
    }

    pub(super) fn relative_action(
        &mut self,
        rule: Rule,
        text: &str,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let actor = parts
            .next_if(|p| p.as_rule() == Rule::player)
            .map_or("you", |p| p.as_str());
        let player = self.reference(actor)?;
        if rule == Rule::shuffle_player {
            return Some(json!({"op":"SHUFFLE","player":player}));
        }
        let amount = if text.starts_with("double ") {
            scaled(
                json!({"LITERAL":2}),
                player_attr(individual(&player)?, "LIFE"),
            )
        } else {
            self.recipient_expression(parts.next()?, None, Some(&player))?
        };
        Some(json!({"op":"SET_LIFE","player":player,"amount":amount}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::tests::{reject, snapshot};

    #[test]
    fn req_ing_009_per_recipient_count_and_ownership() {
        let a = snapshot("Each player loses 1 life for each creature they control.");
        let count = &a["effect"][0]["amount"]["COUNT"];
        assert_eq!(
            count["conditions"][1]["player"],
            json!({"ref":"BOUND","var":"$effectRecipient"})
        );
        let a = snapshot("Each opponent draws a card for each creature card in their graveyard.");
        let count = &a["effect"][0]["count"]["COUNT"];
        assert_eq!(count["zones"], json!(["GRAVEYARD"]));
        assert_eq!(count["conditions"][1]["player"]["var"], "$effectRecipient");
        let a = snapshot(
            "Synthetic Probe deals damage to each opponent equal to the number of lands that player controls.",
        );
        assert_eq!(
            a["effect"][0]["amount"]["COUNT"]["conditions"][1]["player"]["var"],
            "$effectRecipient"
        );
        let a = snapshot("Each player's life total becomes the number of creatures they control.");
        assert_eq!(a["effect"][0]["op"], "SET_LIFE");
        assert_eq!(
            a["effect"][0]["amount"]["COUNT"]["conditions"][1]["player"]["var"],
            "$effectRecipient"
        );
        reject(&[
            "Draw a card for each creature they control.",
            "Each player draws a card for each creature card in their hand.",
            "Target opponent loses half their library, rounded up.",
            "Target player mills half their life, rounded down.",
        ]);
    }

    #[test]
    fn req_ing_009_relative_targets_are_allocated_once() {
        for text in [
            "Synthetic Probe deals damage equal to the number of cards in target player's hand to that player.",
            "Synthetic Probe deals damage to target player equal to the number of cards in that player's hand.",
            "Synthetic Probe deals X damage to target player, where X is the number of cards in their hand.",
        ] {
            let a = snapshot(text);
            assert_eq!(a["targets"].as_array().unwrap().len(), 1);
            let action = &a["effect"][0];
            assert_eq!(action["recipients"]["slot"], 0);
            assert_eq!(
                action["amount"]["PLAYER_ATTR"],
                json!({"ref":"TARGET","slot":0,"attr":"HAND_SIZE"})
            );
        }
        let a = snapshot(
            "Synthetic Probe deals damage to target spell's controller equal to that spell's mana value.",
        );
        assert_eq!(a["targets"][0]["selector"]["zones"], json!(["STACK"]));
        assert_eq!(a["effect"][0]["recipients"]["of"]["slot"], 0);
        assert_eq!(a["effect"][0]["amount"]["ATTR"]["slot"], 0);
        let a = snapshot("Target creature deals damage to itself equal to its power.");
        assert_eq!(a["effect"][0]["op"], "BITE");
        assert_eq!(a["effect"][0]["target"], a["effect"][0]["source"]);
    }

    #[test]
    fn req_ing_009_targeted_player_controls_one_group() {
        for text in [
            "Creatures target player controls get +3/+0 until end of turn.",
            "Creatures target opponent controls gain flying until end of turn.",
            "Creatures target player controls can't block this turn.",
            "Creatures target opponent controls attack this turn if able.",
            "Creatures target player controls have base power and toughness 2/4 until end of turn.",
        ] {
            let a = snapshot(text);
            let effect = &a["effect"][0]["effects"][0];
            let objects = effect
                .get("affected")
                .or_else(|| effect.get("blockers"))
                .or_else(|| effect.get("attackers"))
                .unwrap();
            assert_eq!(objects["conditions"][1]["player"]["slot"], 0, "{text}");
            assert_eq!(objects["conditions"][1]["pred"], "CONTROLLED_BY", "{text}");
        }
        for text in [
            "Lands target player controls don't untap during their next untap step.",
            "Creatures and lands target opponent controls don't untap during that opponent's next untap step.",
        ] {
            let a = snapshot(text);
            let rule = &a["effect"][0]["effects"][0];
            assert_eq!(rule["nextUntap"], json!({"ref":"TARGET","slot":0}));
            assert_eq!(
                rule["objects"]["conditions"][1]["player"],
                rule["nextUntap"]
            );
        }
    }

    #[test]
    fn req_ing_009_targeted_player_scopes_and_rounding() {
        let a = snapshot("Target opponent mills half their library, rounded up.");
        let math = &a["effect"][0]["count"]["MATH"];
        assert_eq!(math["op"], "DIV_CEIL");
        assert_eq!(math["lhs"]["PLAYER_ATTR"]["slot"], 0);
        let a = snapshot("You lose half your life, rounded down.");
        assert_eq!(a["effect"][0]["amount"]["MATH"]["op"], "DIV_FLOOR");
        let a = snapshot("Draw a card for each tapped creature target opponent controls.");
        assert_eq!(
            a["effect"][0]["count"]["COUNT"]["conditions"][1]["player"]["slot"],
            0
        );
        for text in [
            "Double your life total.",
            "Target player's life total becomes 15.",
            "Target player shuffles their library.",
            "Tap all lands target player controls.",
            "Destroy all enchantments target opponent controls.",
            "Draw cards equal to the number of cards in target opponent's hand.",
        ] {
            snapshot(text);
        }
    }
}
