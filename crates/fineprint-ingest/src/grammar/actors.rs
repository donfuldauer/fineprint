// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Consecutive verbs with one grammatical subject share exactly one
//! target. A new sentence must explicitly supply its own player.
use super::semantic::{Rule, Targets, literal};
use pest::iterators::Pair;
use serde_json::{Value, json};

pub(super) fn inspect(
    player: &Value,
    kind: &str,
    count: &Value,
    group: bool,
) -> Option<Vec<Value>> {
    let who = if group {
        json!({"ref":"BOUND","var":"$viewer"})
    } else {
        player.clone()
    };
    let key = match kind {
        "scries" | "scry" => "action.scry.looked",
        "surveils" | "surveil" => "action.surveil.looked",
        _ => return None,
    };
    let remembered = json!({"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key});
    let mut steps = vec![
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"zones":["LIBRARY"],
            "pred":"OWNED_BY","player":who,"ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":count}}),
        json!({"op":"LOOK_AT","objects":remembered,"player":who}),
    ];
    let mut reorder = json!({"op":"PUT_ON_TOP_OR_BOTTOM","objects":remembered,"player":who});
    if key == "action.surveil.looked" {
        let mut choice =
            json!({"kind":"OBJECTS","chooser":who,"hidden":true,"min":{"LITERAL":0},"max":count});
        steps.push(json!({"op":"MOVE","toZone":"GRAVEYARD","objects":remembered,"choice":choice}));
        choice["max"] = json!({"LITERAL":0});
        reorder["choice"] = choice;
    }
    steps.push(reorder);
    if group {
        return Some(vec![
            json!({"op":"FOR_EACH","iterator":player,"bind":"$viewer","body":steps}),
        ]);
    }
    Some(steps)
}

impl Targets {
    // The affected player makes the choice. Multiple players each decide
    // once, in turn order, with the recipient bound inside their own body.
    pub(super) fn player_option(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let (_, tail) = pair.as_str().split_once(" may ")?;
        let verb = tail.split_once(' ')?.0;
        let mut words = pair.into_inner();
        let player = self.reference(words.next()?.as_str())?;
        let group = player.get("players").is_some() || player["ref"] == "EACH_OPPONENT";
        let who = if group {
            json!({"ref":"BOUND","var":"$choosing"})
        } else {
            player.clone()
        };
        let value = words.next()?;
        let body = match verb {
            "scry" | "surveil" => inspect(&who, verb, &literal(value)?, false)?,
            "gain" => {
                vec![json!({"op":"GAIN_LIFE","player":who,"amount":self.expression(value,None)?})]
            }
            "draw" | "mill" | "discard" => {
                let base = self.recipient_expression(value, None, Some(&who))?;
                let count = self.recipient_scale(base, words.next(), Some(&who))?;
                vec![json!({"op":verb.to_ascii_uppercase(),"player":who,"count":count})]
            }
            _ => return None,
        };
        // Each player looks at cards of their own, so the players act one after another.
        if group && matches!(verb, "scry" | "surveil") {
            let may = json!({"op":"MAY","player":who,"body":body});
            return Some(
                json!({"op":"FOR_EACH","iterator":player,"bind":"$choosing","body":[may]}),
            );
        }
        let mut may = json!({"op":"MAY","player":player,"body":body});
        if group {
            may["bind"] = json!("$choosing");
        }
        Some(may)
    }

    pub(super) fn actor_steps(&mut self, sequence: Pair<'_, Rule>) -> Option<Vec<Value>> {
        let offset = sequence.as_span().start();
        let mut fields = sequence.into_inner();
        let value = fields
            .clone()
            .next_back()
            .filter(|part| part.as_rule() == Rule::actor_amount);
        if value.is_some() {
            fields.next_back();
        }
        let mut fields = fields.peekable();
        let (player, group) = if let Some(owner) = fields.next_if(|p| p.as_rule() == Rule::player) {
            (
                self.reference(owner.as_str())?,
                owner.as_str().starts_with("each "),
            )
        } else {
            (json!({"ref":"CONTROLLER"}), false)
        };
        let mut result = Vec::new();
        // One qualifier belongs to the entire linked sentence. A draw
        // can change the later amount if the expression is read again.
        let mut computed = None;
        if let Some(part) = value {
            let key = format!("action.amount.{offset}");
            let amount = self.expression(part.into_inner().next()?, None)?;
            result.push(json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":amount}));
            computed = Some(json!({"MEMORY":key}));
        }
        let mut bound = false;
        for verb in fields {
            let text = verb.as_str();
            let name = text.split_once(' ')?.0;
            let mut parts = verb.into_inner();
            let amount = parts.next()?;
            if matches!(name, "scry" | "scries" | "surveil" | "surveils") {
                let mut number = literal(amount)?;
                if let Some(x) = computed.as_ref() {
                    bound |= super::amounts::bind_x(&mut number, x);
                }
                result.extend(inspect(&player, name, &number, group)?);
                continue;
            }
            let base = self.recipient_expression(amount, None, Some(&player))?;
            let mut n = self.recipient_scale(base, parts.next(), Some(&player))?;
            if let Some(x) = computed.as_ref() {
                bound |= super::amounts::bind_x(&mut n, x);
            }
            let step = match name {
                "draws" => json!({"op":"DRAW","player":player,"count":n}),
                "mills" => json!({"op":"MILL","player":player,"count":n}),
                "discards" => {
                    let mut op = json!({"op":"DISCARD","player":player,"count":n});
                    if text.ends_with(" at random") {
                        op["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"random":true,"hidden":true});
                    }
                    op
                }
                "gains" | "loses" => {
                    json!({"op":if name=="gains"{"GAIN_LIFE"}else{"LOSE_LIFE"},"player":player,"amount":n})
                }
                _ => return None,
            };
            result.push(step);
        }
        (computed.is_none() || bound).then_some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{reject, snapshot};
    #[test]
    fn req_ing_006_shared_actor_and_repeated_amounts() {
        let a = snapshot("Target player draws two cards, then discards a card, then loses 1 life.");
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        for (step, op) in
            a["effect"]
                .as_array()
                .unwrap()
                .iter()
                .zip(["DRAW", "DISCARD", "LOSE_LIFE"])
        {
            assert_eq!(step["op"], op);
            assert_eq!(step["player"]["slot"], 0);
        }
        let b = snapshot("Each opponent loses 1 life and draws a card.");
        assert_eq!(b["effect"][1]["player"]["ref"], "EACH_OPPONENT");
        let c = snapshot("Target player scries X, then draws a card.");
        assert_eq!(c["effect"][0]["objects"]["count"], "X");
        assert_eq!(c["effect"][2]["player"], c["effect"][3]["player"]);
        let d = snapshot("Each player surveils 2, then mills two cards.");
        assert_eq!(d["effect"][0]["op"], "FOR_EACH");
        assert_eq!(
            d["effect"][0]["body"][2]["choice"]["chooser"]["var"],
            "$viewer"
        );
        reject(&[
            "Target player draws two cards. Discards a card.",
            "Each player discards a card and gains three energy.",
        ]);
    }
}
