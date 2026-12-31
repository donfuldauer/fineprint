// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Computed amounts and combat between named objects.
use super::{
    selection,
    semantic::{Rule, Targets, literal},
    statics,
};
use pest::iterators::{Pair, Pairs};
use serde_json::{Value, json};

/// CR 107.1b, 608.2d. The recipient chooses an integer when the
/// instruction resolves. The selected quantity is local to its body.
pub(super) fn up_to(chooser: &Value, maximum: Value, body: Value) -> Value {
    json!({"op":"CHOOSE_FROM","choice":{"kind":"NUMBER","chooser":chooser,
    "upTo":true,"max":maximum},"bind":"$quantity","body":[body]})
}

pub(super) fn per(value: Value, scale: Option<Pair<'_, Rule>>) -> Option<Value> {
    let Some(scale) = scale else {
        return Some(value);
    };
    let group = scale.into_inner().next()?;
    // "... you control with a counter on it" names each counted permanent, not an earlier object.
    if group.as_str().ends_with(" it") && !group.as_str().contains(" you control with a ") {
        return None;
    }
    let name = if group.as_rule() == Rule::token_opponent {
        "opponent you have"
    } else {
        group.as_str()
    };
    let count = statics::collection(name)?;
    if value == json!({"LITERAL":1}) {
        return Some(count);
    }
    Some(json!({"MATH":{"op":"MUL","lhs":value,"rhs":count}}))
}

// CR 509.1g-h, 608.2h. "It" is the single recipient of this
// modification. Multipliers with no explicit recipient still use per.
pub(super) fn per_object(
    value: Value,
    scale: Option<Pair<'_, Rule>>,
    object: Option<&Value>,
) -> Option<Value> {
    let Some(group) = scale.as_ref().and_then(|p| p.clone().into_inner().next()) else {
        return per(value, scale);
    };
    let mut attr;
    let count = if group.as_rule() == Rule::blocker_count {
        attr = object?.clone();
        attr["attr"] = json!("BLOCKER_COUNT");
        let n = json!({"ATTR":attr});
        if group.as_str().ends_with(" beyond the first") {
            json!({"MATH":{"op":"MAX","lhs":{"LITERAL":0},
                "rhs":{"MATH":{"op":"SUB","lhs":n,"rhs":{"LITERAL":1}}}}})
        } else {
            n
        }
    } else if let Some(kind) = group.as_str().strip_suffix(" counter on it") {
        attr = object?.clone();
        attr["attr"] = json!({"COUNTERS":kind});
        json!({"ATTR":attr})
    } else {
        return per(value, scale);
    };
    if value == json!({"LITERAL":1}) {
        return Some(count);
    }
    Some(json!({"MATH":{"op":"MUL","lhs":value,"rhs":count}}))
}

// CR 107.1a. Division must have an explicit rounding direction.
pub(super) fn rounded(subject: &str, direction: &str, amount: Value) -> Option<Value> {
    let divisor = match subject.split_once(' ')?.0 {
        "half" => 2,
        "a" => match subject.split_whitespace().nth(1)? {
            "third" => 3,
            "quarter" | "fourth" => 4,
            "tenth" => 10,
            _ => return None,
        },
        _ => return None,
    };
    let op = match direction.rsplit_once(", rounded ")?.1 {
        "up" => "DIV_CEIL",
        "down" => "DIV_FLOOR",
        _ => return None,
    };
    Some(json!({"MATH":{"op":op,"lhs":amount,"rhs":{"LITERAL":divisor}}}))
}

// CR 118.12, 608.2h. Bind a singular payment only in its own
// success scope. A choice of alternative costs has no unique antecedent.
pub(super) fn single_sacrifice(costs: &[Value]) -> Option<Value> {
    if costs
        .iter()
        .any(|cost| matches!(cost["cost"].as_str(), Some("PAY_ONE_OF" | "COMPOSITE")))
    {
        return None;
    }
    let mut payments = costs.iter().filter(|cost| cost["cost"] == "SACRIFICE");
    let item = payments.next()?;
    (payments.next().is_none()
        && item["count"] == json!({"LITERAL":1})
        && item["selector"].get("ref").is_none())
    .then(|| item["selector"].clone())
}

impl Targets {
    // CR 608.2h. A value can use the last known information of the
    // preceding spell after a counter. Never turn this read into a new
    // object instruction or redirect it to a surrounding trigger.
    fn spell_value_subject(&mut self) -> Option<Value> {
        if self.recent_object.is_some() {
            return self.prior_relation("spell");
        }
        self.reference("that spell")
    }

    pub(super) fn expression(
        &mut self,
        part: Pair<'_, Rule>,
        source: Option<&Value>,
    ) -> Option<Value> {
        match part.as_rule() {
            rule if super::quantity_forms::is_value(rule) => self.quantity_expression(part, source),
            Rule::relative_value => self.relative_expression(part, None),
            Rule::speed_amount => Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"SPEED"}})),
            Rule::rounded_value => {
                let text = part.as_str();
                let value = self.expression(part.into_inner().next()?, source)?;
                rounded(text, text, value)
            }
            Rule::rounded_damage => rounded(part.as_str(), part.as_str(), json!("X")),
            Rule::intensity_value
                if part.as_str().starts_with("~'s")
                    || source.is_some_and(|s| s["ref"] == "SELF") =>
            {
                Some(json!({"MEMORY":"intensity"}))
            }
            Rule::quantity | Rule::number => literal(part),
            Rule::trial_result if self.trial_value => {
                let result = json!({"MEMORY":"trial.result"});
                let subtract = part.as_str().contains(" minus ");
                let Some(n) = part.into_inner().next() else {
                    return Some(result);
                };
                let op = if subtract { "SUB" } else { "ADD" };
                Some(json!({"MATH":{"op":op,"lhs":result,"rhs":literal(n)?}}))
            }
            Rule::event_quantity if self.trial_value => Some(json!({"MEMORY":"trial.result"})),
            Rule::adjusted_amount => {
                let text = part.as_str();
                let base = if text.contains("that ") {
                    if !self.event {
                        return None;
                    }
                    json!({"MEMORY":"event.amount"})
                } else {
                    json!("X")
                };
                let (op, n) = if text.starts_with("twice ") {
                    ("MUL", json!({"LITERAL":2}))
                } else {
                    let qty = part.into_inner().find(|p| p.as_rule() == Rule::number)?;
                    let op = if text.contains(" plus ") {
                        "ADD"
                    } else if text.contains(" minus ") {
                        "SUB"
                    } else {
                        "MUL"
                    };
                    (op, literal(qty)?)
                };
                Some(json!({"MATH":{"op":op,"lhs":base,"rhs":n}}))
            }
            // CR 608.2h. The hand is counted when the instruction is followed.
            Rule::hand_gap => {
                use pest::Parser as _;
                let full = literal(part.into_inner().next()?)?;
                let hand = statics::stat_value(
                    super::semantic::Core::parse(
                        Rule::stat_value,
                        "the number of cards in your hand",
                    )
                    .ok()?
                    .next()?,
                )?;
                Some(json!({"MATH":{"op":"SUB","lhs":full,"rhs":hand}}))
            }
            Rule::offset_value => {
                let mut terms = part.into_inner();
                let plus = literal(terms.next()?)?;
                let value = self.expression(terms.next()?, source)?;
                Some(json!({"MATH":{"op":"ADD","lhs":plus,"rhs":value}}))
            }
            Rule::stat_value if part.as_str().contains(" on it") => {
                let mark = part
                    .as_str()
                    .strip_prefix("the number of ")?
                    .strip_suffix(" counters on it")?;
                if mark.contains(" counters ") {
                    return None;
                }
                let mut subject = match source {
                    Some(reference) => reference.clone(),
                    None => self.reference("it")?,
                };
                subject.get("ref")?;
                subject["attr"] = json!({"COUNTERS":mark});
                Some(json!({"ATTR":subject}))
            }
            Rule::event_quantity | Rule::event_life_amount if self.event => {
                Some(json!({"MEMORY":"event.amount"}))
            }
            Rule::stat_value | Rule::power_aggregate if !part.as_str().contains(" on it") => {
                statics::stat_value(part)
            }
            Rule::turn_value => {
                if let Some(group) = part
                    .clone()
                    .into_inner()
                    .find(|p| p.as_rule() == Rule::died_group)
                {
                    return super::joined_forms::counted(&group);
                }
                let t = part.as_str();
                if t.ends_with(" sacrificed this turn") {
                    return statics::collection(t.strip_prefix("the number of ")?);
                }
                if t.contains(" that entered") {
                    let actor = if t.contains("under your control") {
                        Some("CONTROLLER")
                    } else if t.contains("under an opponent's control") {
                        Some("EACH_OPPONENT")
                    } else {
                        None
                    };
                    return super::trigger::entry_count(part.into_inner().next()?.as_str(), actor);
                }
                if t.contains("that died") {
                    return Some(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{}}}));
                }
                let query = if t.contains(" gained ") {
                    "LIFE_GAINED_THIS_TURN"
                } else if t.contains(" lost ") {
                    "LIFE_LOST_THIS_TURN"
                } else if t.contains("cards ") {
                    "CARDS_DRAWN_THIS_TURN"
                } else if t.contains("spells ") {
                    "SPELLS_CAST_THIS_TURN"
                } else {
                    return None;
                };
                Some(json!({"HISTORY":{(query):{"player":{"ref":"CONTROLLER"}}}}))
            }
            Rule::paid_object_value => {
                let (_, verb) = part.as_str().split_once(' ')?;
                let (verb, tail) = verb.split_once(' ')?;
                let (_, stat) = tail.split_once("'s ")?;
                let stat = if stat == "mana value" {
                    "manaValue"
                } else {
                    stat
                };
                Some(json!({"MEMORY":format!("cost.object.{verb}.{stat}")}))
            }
            Rule::spell_payment => {
                let mut subject = self.spell_value_subject()?;
                match part.as_str() {
                    "the number of colors that spell is" | "the number of that spell's colors" => {
                        subject["attr"] = json!("COLOR_COUNT");
                        Some(json!({"ATTR":subject}))
                    }
                    "the amount of mana spent to cast that spell" => {
                        Some(json!({"HISTORY":{"MANA_SPENT_TO_CAST":subject}}))
                    }
                    "the number of colors of mana spent to cast that spell" => {
                        statics::spent_colors(&subject)
                    }
                    _ => None,
                }
            }
            Rule::object_value => {
                let (name, attr) = part.as_str().split_once("'s ").map_or_else(
                    || part.as_str().strip_prefix("its ").map(|s| ("it", s)),
                    Some,
                )?;
                if let Some(selector) = self.observed_card.as_ref()
                    && (name == "that card" || (name == "it" && source.is_none()))
                {
                    return Some(
                        json!({"AGGREGATE":{"op":"SUM","attr":attr.replace(' ', "_").to_ascii_uppercase(),"selector":selector}}),
                    );
                }
                if let Some(noun) = name.strip_prefix("that ")
                    && matches!(noun, "creature" | "permanent")
                    && self.recent_object.is_none()
                    && self.declared_object.is_none()
                    && self.recent_permanent.is_none()
                    && self.slots.len() == self.first_slot
                    && let Some(selector) = self.sacrificed.as_ref()
                {
                    if noun != "permanent" && !super::selection::entails_type(selector, noun) {
                        return None;
                    }
                    let key = if attr == "mana value" {
                        "manaValue"
                    } else {
                        attr
                    };
                    return Some(json!({"MEMORY":format!("cost.object.sacrificed.{key}")}));
                }
                let mut reference = if matches!(name, "that spell" | "the spell") {
                    self.spell_value_subject()?
                } else if name == "that card"
                    && let Some(card) = self.moved_card()
                {
                    card
                } else if name == "it" {
                    if let Some(r) = source {
                        r.clone()
                    } else if let Some(slot) = self.recent_object {
                        json!({"ref":"TARGET","slot":slot})
                    } else {
                        self.reference(name)?
                    }
                } else {
                    self.reference(name)?
                };
                reference.get("ref")?;
                reference["attr"] = json!(attr.replace(' ', "_").to_ascii_uppercase());
                Some(json!({"ATTR":reference}))
            }
            _ => None,
        }
    }

    // The existing counter operation accepts object and player references.
    // A player group without a reference needs an explicit loop.
    pub(super) fn player_counters(
        &mut self,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let receiver = if parts.peek()?.as_rule() == Rule::player {
            self.reference(parts.next()?.as_str())?
        } else {
            json!({"ref":"CONTROLLER"})
        };
        let first = parts.next()?;
        let (resource, amount) = if first.as_rule() == Rule::fractional_x {
            let resource = parts.next()?.as_str();
            (
                resource,
                rounded(first.as_str(), parts.next()?.as_str(), json!("X"))?,
            )
        } else if first.as_rule() == Rule::counter_symbols {
            (
                first.as_str(),
                json!({"LITERAL":first.as_str().matches('{').count()}),
            )
        } else {
            (parts.next()?.as_str(), self.expression(first, None)?)
        };
        let kind = match resource {
            s if s.starts_with("{e}") => "energy",
            s if s.starts_with("{tk}") => "ticket",
            s => s.split_once(' ')?.0,
        };
        let n = per(amount, parts.next())?;
        let all = receiver.get("players").is_some();
        let target = if all {
            json!({"ref":"BOUND","var":"$recipient"})
        } else {
            receiver.clone()
        };
        let change = json!({"op":"PUT_COUNTERS","objects":target,"kind":kind,"count":n});
        Some(if all {
            json!({"op":"FOR_EACH","iterator":receiver,"bind":"$recipient","body":[change]})
        } else {
            change
        })
    }

    pub(super) fn change_total(
        &mut self,
        rule: Rule,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let targets = parts.peek()?.as_rule() == Rule::player_list;
        let player = if targets {
            let mut group = parts.next()?.into_inner();
            self.counted_targets(group.next()?, Some(group.next()?), None)?
        } else if parts.peek()?.as_rule() == Rule::player {
            self.reference(parts.next()?.as_str())?
        } else {
            // "[...] and loses 2 life": the player is named earlier, and it needn't be you.
            if matches!(parts.peek()?.as_str(), "gains" | "loses") {
                return None;
            }
            json!({"ref":"CONTROLLER"})
        };
        let op = match rule {
            Rule::mill => "MILL",
            Rule::discard_cards => "DISCARD",
            Rule::draw => "DRAW",
            Rule::life if parts.next()?.as_rule() == Rule::gain => "GAIN_LIFE",
            Rule::life => "LOSE_LIFE",
            _ => return None,
        };
        let value = parts.next()?;
        if value.as_rule() == Rule::rounded_half
            && !match rule {
                Rule::mill => value.as_str().contains(" library,"),
                Rule::life => value.as_str().contains(" life"),
                _ => false,
            }
        {
            return None;
        }
        // A multi-player target reference denotes the entire set. Quantities
        // such as "half their library" must instead use each recipient.
        let local = json!({"ref":"BOUND","var":"$effectRecipient"});
        let receiver = if targets {
            Some(&local)
        } else {
            (player["ref"] != "CONTROLLER").then_some(&player)
        };
        if value.as_rule() == Rule::bounded_cards {
            let group =
                targets || player.get("players").is_some() || player["ref"] == "EACH_OPPONENT";
            let recipient = if group { &local } else { &player };
            let mut amounts = value.into_inner();
            let amount = self.recipient_expression(amounts.next()?, None, Some(recipient))?;
            let max = self.recipient_scale(amount, amounts.next(), Some(recipient))?;
            let action = up_to(
                recipient,
                max,
                json!({"op":op,"player":recipient,
                "count":{"MEMORY":"resolution.number.$quantity"}}),
            );
            return Some(if group {
                json!({"op":"FOR_EACH","iterator":player,"bind":"$effectRecipient","body":[action]})
            } else {
                action
            });
        }
        let amount = self.recipient_expression(value, None, receiver)?;
        let amount = self.recipient_scale(amount, parts.next(), receiver)?;
        if rule == Rule::life {
            Some(json!({"op":op,"player":player,"amount":amount}))
        } else {
            Some(json!({"op":op,"player":player,"count":amount}))
        }
    }

    fn recipient(&mut self, part: Pair<'_, Rule>) -> Option<Value> {
        if part.as_rule() == Rule::rival_opponents {
            // "Other" speaks of the player of the event, unless the text named another one since.
            if !self.event || self.recent_player.is_some() || self.declared_player.is_some() {
                return None;
            }
            return Some(json!({"op":"AND","conditions":[
                {"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"},
                {"op":"NOT","condition":{"pred":"SAME_AS","ref":"THAT_PLAYER"}}
            ]}));
        }
        if part.as_rule() == Rule::fixed_damage_recipient
            && part.as_str().starts_with("the player or luminary ")
        {
            if !self.event || !self.immediate_subject || self.recent_object.is_some() {
                return None;
            }
            // CR 508.7a. Check the destination on resolution. The player
            // defending a battle is not a recipient of this instruction.
            return Some(json!({"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"ATTACK_TARGET_OF","of":{"ref":"BOUND","var":"$triggerSubject"}},
                {"op":"OR","conditions":[{"pred":"IS_PLAYER"},{"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}]}
            ]}));
        }
        if part.as_rule() == Rule::struck_with_group {
            return self.struck_with_group(part);
        }
        if part.as_rule() == Rule::damage_many {
            let mut fields = part.into_inner();
            return self.counted_targets(fields.next()?, fields.next(), None);
        }
        if part.as_rule() == Rule::damage_with_controller {
            let group = part.as_str();
            let object = part.into_inner().next()?;
            if (group.ends_with("that creature's controller")
                && !object.as_str().contains("creature"))
                || !(object.as_str().starts_with("target ")
                    || object.as_str().starts_with("another target ")
                    || matches!(object.as_str(), "that creature" | "that permanent" | "it"))
            {
                return None;
            }
            let reference = self.singular_source(object.as_str())?;
            let mut same = reference.clone();
            same["pred"] = json!("SAME_AS");
            return Some(
                json!({"op":"OR","conditions":[same,{"op":"AND","conditions":[
                {"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER_OF","of":reference}]}]}),
            );
        }
        if part.as_rule() != Rule::damage_group {
            return self.reference(part.as_str());
        }
        let mut players = Vec::new();
        let mut objects = Vec::new();
        for set in part.into_inner() {
            match set.as_str(){
                "each player"=>players.push(json!({"pred":"IS_PLAYER"})),
                "each opponent"=>players.push(json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]})),
                _=>{
                    let mut filter=selection::filter(set.into_inner().next()?.as_str(),false)?;
                    filter.as_object_mut()?.remove("zones");
                    objects.push(filter);
                }
            }
        }
        if players.len() > 1 || objects.is_empty() {
            return None;
        }
        players.extend(objects);
        Some(json!({"op":"OR","conditions":players}))
    }

    pub(super) fn singular_source(&mut self, text: &str) -> Option<Value> {
        let object = self.reference(text)?;
        self.one_object(&object)?;
        Some(object)
    }

    pub(super) fn one_object<'a>(&self, object: &'a Value) -> Option<&'a Value> {
        object.get("ref")?;
        if let Some(slot) = object["slot"].as_u64()
            && self.slots.get(usize::try_from(slot).ok()?)?["max"] != 1
        {
            return None;
        }
        Some(object)
    }

    pub(super) fn damage(
        &mut self,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let first = parts.next()?;
        // A departing source uses the permanent's last known power, not
        // the characteristics of the new card in the destination zone.
        let source = if first.as_str() == "deal "
            || first.as_str() == "it deals "
                && self.slots.is_empty()
                && (self.departed_as_cost || self.departure && self.immediate_subject)
            || self.departure
                && first.as_rule() == Rule::optional_source
                && first.as_str() == "it deal "
                && self.immediate_subject
        {
            json!({"ref":"SELF"})
        } else {
            self.singular_source(first.into_inner().next()?.as_str())?
        };
        self.damage_payload(source, parts)
    }

    fn other_damage_target(&mut self, antecedent: &Value) -> Option<Value> {
        // CR 115.3, 115.4. The first target need not be a permanent.
        // If a named source is the antecedent instead, exclude only it.
        let linked = antecedent["ref"] == "TARGET";
        if linked {
            self.require_anchor(false)?;
            if antecedent["slot"].as_u64()? != self.slots.len().checked_sub(1)? as u64 {
                return None;
            }
        } else if antecedent.get("ref").is_none() {
            return None;
        }
        let recipient = self.reference("any target")?;
        let slot = self.slots.last_mut()?;
        if linked {
            slot["previous"] = json!("DIFFERENT");
        } else {
            let mut same = antecedent.clone();
            same["pred"] = json!("SAME_AS");
            slot["selector"] =
                json!({"op":"AND","conditions":[slot["selector"],{"op":"NOT","condition":same}]});
        }
        Some(recipient)
    }

    pub(super) fn damage_payload(
        &mut self,
        source: Value,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let first = parts.next()?;
        let second = parts.next()?;
        let (value, target) = if matches!(
            first.as_rule(),
            Rule::recipient
                | Rule::fixed_damage_recipient
                | Rule::other_damage
                | Rule::damage_group
                | Rule::damage_union
                | Rule::damage_related
                | Rule::damage_with_controller
                | Rule::struck_with_group
                | Rule::damage_many
                | Rule::self_damage
        ) {
            (second, first)
        } else {
            (first, second)
        };
        let to = target.as_str();
        let people = matches!(
            to,
            "target player"
                | "target opponent"
                | "each player"
                | "each opponent"
                | "that player"
                | "that opponent"
                | "defending player"
        ) || to.ends_with(" controller")
            || to.ends_with(" owner");
        // "The number of cards in target player's hand to that player"
        // has a single target. Allocate it in the order it was named.
        let implicit = matches!(to, "that player" | "that opponent")
            && value.as_rule() == Rule::relative_value
            && (value.as_str().contains("target opponent")
                || value.as_str().contains("target player"));
        let (recipients, base) = if implicit {
            if to == "that opponent" && !value.as_str().contains("target opponent") {
                return None;
            }
            let slot = self.slots.len();
            let base = self.relative_expression(value, None)?;
            if self.slots.len() != slot + 1 {
                return None;
            }
            (json!({"ref":"TARGET","slot":slot}), base)
        } else {
            let recipients = if target.as_rule() == Rule::other_damage && to == "another target" {
                let previous = self.slots.len().checked_sub(1)?;
                if previous < self.first_slot {
                    return None;
                }
                self.other_damage_target(&json!({"ref":"TARGET","slot":previous}))?
            } else if target.as_rule() == Rule::other_damage {
                self.other_damage_target(&source)?
            } else if target.as_rule() == Rule::self_damage {
                source.clone()
            } else {
                self.recipient(target)?
            };
            let base = if to == "target spell's controller"
                && value.as_str() == "that spell's mana value"
            {
                let mut spell = recipients.get("of")?.clone();
                spell["attr"] = json!("MANA_VALUE");
                json!({"ATTR":spell})
            } else {
                self.recipient_expression(value, Some(&source), people.then_some(&recipients))?
            };
            (recipients, base)
        };
        let amount = self.recipient_scale(
            base,
            parts.next_if(|p| p.as_rule() == Rule::multiplier),
            people.then_some(&recipients),
        )?;
        // CR 120.2b, 608.2h. A single verb with multiple assignments
        // deals damage simultaneously. A repeated verb starts a new action.
        if parts.peek().is_some() {
            let mut body = vec![
                json!({"op":"DEAL_DAMAGE","source":source,"recipients":recipients,"amount":amount}),
            ];
            let mut joined = false;
            for extra in parts {
                if joined || extra.as_rule() != Rule::simultaneous_damage {
                    return None;
                }
                joined =
                    extra.as_str().starts_with(" and ") || extra.as_str().starts_with(", and ");
                let mut clause = extra.into_inner().peekable();
                let value = self.expression(clause.next()?, Some(&source))?;
                let to =
                    if let Some(part) = clause.next_if(|part| part.as_rule() != Rule::multiplier) {
                        // The later assignment belongs to this verb. Keep
                        // the earlier target in scope, never an older clause.
                        match part.as_str() {
                            "its controller"
                            | "that creature's controller"
                            | "that permanent's controller"
                                if recipients["ref"] == "TARGET"
                                    && !people
                                    && !matches!(to, "any target" | "any other target")
                                    && !to.contains("player")
                                    && !to.contains("opponent") =>
                            {
                                let slot = usize::try_from(recipients["slot"].as_u64()?).ok()?;
                                if self.slots.get(slot)?["max"] != 1
                                    || (part.as_str() == "that creature's controller"
                                        && (!to.contains("creature") || to.contains(" or ")))
                                {
                                    return None;
                                }
                                json!({"ref":"CONTROLLER_OF","of":recipients})
                            }
                            _ if part.as_rule() == Rule::damage_related
                                && part.as_str().contains(" or that ") =>
                            {
                                self.recipient(part)?
                            }
                            _ if part.as_rule() == Rule::damage_related => {
                                if !matches!(to, "target player" | "target opponent")
                                    || (part.as_str().contains("that opponent")
                                        && to != "target opponent")
                                {
                                    return None;
                                }
                                let slot = usize::try_from(recipients["slot"].as_u64()?).ok()?;
                                let old = self.recent_player.replace(slot);
                                let group = self.recipient(part);
                                self.recent_player = old;
                                group?
                            }
                            _ if part.as_rule() == Rule::other_damage => {
                                self.other_damage_target(&recipients)?
                            }
                            _ => self.recipient(part)?,
                        }
                    } else {
                        source.clone()
                    };
                let amount = per(value, clause.next())?;
                body.push(
                    json!({"op":"DEAL_DAMAGE","source":source,"recipients":to,"amount":amount}),
                );
            }
            return joined.then(|| json!({"op":"DEAL_DAMAGE_GROUP","body":body}));
        }
        if let Some(attr) = amount.get("ATTR")
            && attr["attr"] == "POWER"
        {
            let mut named = attr.clone();
            named.as_object_mut()?.remove("attr");
            if named == source
                && recipients.get("ref").is_some()
                && recipients["ref"] != "EACH_OPPONENT"
                && recipients["slot"]
                    .as_u64()
                    .is_none_or(|i| self.slots[i as usize]["max"] == 1)
            {
                return Some(json!({"op":"BITE","source":source,"target":recipients}));
            }
        }
        Some(json!({"op":"DEAL_DAMAGE","source":source,"recipients":recipients,"amount":amount}))
    }

    pub(super) fn fight(
        &mut self,
        mut parts: std::iter::Peekable<Pairs<'_, Rule>>,
    ) -> Option<Value> {
        let first = self.singular_source(parts.next()?.as_str())?;
        let second = self.singular_source(parts.next()?.as_str())?;
        Some(json!({"op":"FIGHT","first":first,"second":second}))
    }
}

/// The host evaluates both temporary characteristics on resolution. Static
/// modifications have a different lifetime and are compiled separately.
pub(super) fn boost(
    a: Pair<'_, Rule>,
    b: Pair<'_, Rule>,
    before: Option<Pair<'_, Rule>>,
    after: Option<Pair<'_, Rule>>,
) -> Option<(Value, Value)> {
    boost_for(None, a, b, before, after)
}

pub(super) fn boost_for(
    object: Option<&Value>,
    a: Pair<'_, Rule>,
    b: Pair<'_, Rule>,
    before: Option<Pair<'_, Rule>>,
    after: Option<Pair<'_, Rule>>,
) -> Option<(Value, Value)> {
    if before.is_some() && after.is_some() {
        return None;
    }
    let scale = before.or(after);
    let value = |part: Pair<'_, Rule>| {
        let n = match part.as_str() {
            // PtValue expressions use object form. Preserve the sign as
            // a coefficient even for a positive cost-defined X.
            "+x" => {
                return per_object(
                    json!({"MATH":{"op":"MUL","lhs":{"LITERAL":1},"rhs":"X"}}),
                    scale.clone(),
                    object,
                );
            }
            "-x" => {
                return per_object(
                    json!({"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":"X"}}),
                    scale.clone(),
                    object,
                );
            }
            text => text.parse::<i32>().ok()?,
        };
        if n == 0 || scale.is_none() {
            return Some(json!(n));
        }
        per_object(json!({"LITERAL":n}), scale.clone(), object)
    };
    Some((value(a)?, value(b)?))
}

// Substitute only a value expression. Names, choices, counter kinds,
// card metadata, and target predicates have independent meanings.
pub(super) fn bind_x(expression: &mut Value, x: &Value) -> bool {
    if expression == "X" {
        *expression = x.clone();
        return true;
    }
    if expression.get("MATH").is_some()
        && expression["MATH"]["op"] == "MUL"
        && expression["MATH"]["lhs"] == json!({"LITERAL":1})
        && expression["MATH"]["rhs"] == "X"
    {
        *expression = x.clone();
        return true;
    }
    if let Some(math) = expression.get_mut("MATH") {
        let left = bind_x(&mut math["lhs"], x);
        let right = bind_x(&mut math["rhs"], x);
        return left || right;
    }
    false
}

/// Whether a target can be a player, which "it" never names.
fn admits_player(selector: &Value) -> bool {
    selector["pred"] == "IS_PLAYER"
        || matches!(selector["op"].as_str(), Some("AND" | "OR"))
            && selector["conditions"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(admits_player))
}

impl Targets {
    pub(super) fn computed(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        part: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = part.into_inner();
        let start = self.slots.len();
        let action = parts.next()?;
        let value = parts.next()?;
        if action.as_rule() == Rule::variable_look {
            let count = self.expression(value, None)?;
            let who = json!({"ref":"CONTROLLER"});
            let (kind, _) = action.as_str().split_once(' ')?;
            let body = super::actors::inspect(&who, kind, &count, false)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        let action_text = action.as_str();
        let mut instruction = self.instruction(vocab, action)?;
        // A printed definition of X for a target count has to be
        // evaluated during announcement, never first during resolution.
        if self.slots[start..]
            .iter()
            .any(|s| s.get("xBound").is_some())
        {
            return None;
        }
        let local = if value.as_str().starts_with("its ")
            || value.as_str().ends_with(" counters on it")
            || (value.as_str().starts_with("that creature's ") && !self.event)
            || (value.as_str().starts_with("that permanent's ") && !self.event)
        {
            // "Its" names the affected creature in a boost or the
            // recipient of counters. A group has no single value.
            match instruction["op"].as_str()? {
                "NATIVE_EFFECT"
                    if instruction["id"] == "native.digital"
                        && instruction["params"]["kind"] == "PERPETUAL" =>
                {
                    let local = &instruction["params"]["objects"];
                    if !matches!(local["ref"].as_str()?, "TARGET" | "SELF" | "BOUND") {
                        return None;
                    }
                    if let Some(slot) = local["slot"].as_u64()
                        && self.slots.get(usize::try_from(slot).ok()?)?["max"] != 1
                    {
                        return None;
                    }
                    Some(local.clone())
                }
                "CREATE_CONTINUOUS_EFFECT" => {
                    let a = &instruction["effects"][0]["affected"];
                    a.get("ref")?;
                    if let Some(i) = a["slot"].as_u64()
                        && self.slots.get(usize::try_from(i).ok()?)?["max"] != 1
                    {
                        return None;
                    }
                    Some(a.clone())
                }
                "PUT_COUNTERS" | "REMOVE_COUNTERS" => {
                    let a = &instruction["objects"];
                    a.get("ref")?;
                    if let Some(i) = a["slot"].as_u64()
                        && self.slots.get(usize::try_from(i).ok()?)?["max"] != 1
                    {
                        return None;
                    }
                    Some(a.clone())
                }
                _ if self.slots.len() > start => {
                    if self.slots.len() != start + 1
                        || self.slots[start]["max"] != 1
                        || admits_player(&self.slots[start]["selector"])
                    {
                        return None;
                    }
                    Some(json!({"ref":"TARGET","slot":start}))
                }
                _ => None,
            }
        } else {
            None
        };
        let x = if let Some(mut object) = local.clone()
            && value.as_rule() == Rule::object_value
            && value.as_str().starts_with("that ")
        {
            let (_, stat) = value.as_str().split_once("'s ")?;
            object["attr"] = json!(stat.replace(' ', "_").to_ascii_uppercase());
            json!({"ATTR":object})
        } else if value.as_rule() == Rule::relative_value {
            let player = match instruction["op"].as_str()? {
                "DEAL_DAMAGE"
                    if matches!(
                        instruction["recipients"]["ref"].as_str(),
                        Some("EACH_OPPONENT" | "THAT_PLAYER" | "DEFENDING_PLAYER")
                    ) || instruction["recipients"].get("players").is_some()
                        || action_text.contains("to target player")
                        || action_text.contains("to target opponent") =>
                {
                    instruction.get("recipients")
                }
                "MILL" | "DRAW" | "DISCARD" | "LOSE_LIFE" | "GAIN_LIFE" | "SET_LIFE" => {
                    instruction.get("player")
                }
                _ => None,
            };
            self.relative_expression(value, player)?
        } else {
            self.expression(value, local.as_ref())?
        };
        if instruction["op"] == "DEAL_DAMAGE_GROUP"
            && instruction["body"]
                .as_array()?
                .iter()
                .any(|op| op["amount"] == "X")
        {
            return Some(
                json!({"op":"REPEAT","times":{"LITERAL":1},"withX":x,"body":[instruction]}),
            );
        }
        let mut used = false;
        if instruction["op"] == "NATIVE_EFFECT"
            && instruction["id"] == "native.digital"
            && matches!(
                instruction["params"]["kind"].as_str(),
                Some("SEEK" | "CONJURE")
            )
            && let Some(expr) = instruction["params"].get_mut("count")
        {
            used |= bind_x(expr, &x);
        }
        if instruction["op"] == "NATIVE_EFFECT"
            && instruction["id"] == "native.digital"
            && instruction["params"]["kind"] == "PERPETUAL"
        {
            for key in ["powerChange", "toughnessChange"] {
                if let Some(expr) = instruction["params"].get_mut(key) {
                    used |= bind_x(expr, &x);
                }
            }
        }
        for key in ["amount", "count", "times", "genericUnless", "n"] {
            if let Some(expr) = instruction.get_mut(key) {
                used |= bind_x(expr, &x);
            }
        }
        if let Some(token) = instruction.get_mut("inline").and_then(Value::as_object_mut) {
            for key in ["power", "toughness"] {
                if let Some(base) = token.get_mut(key) {
                    used |= bind_x(base, &x);
                }
            }
        }
        if let Some(effects) = instruction.get_mut("effects").and_then(Value::as_array_mut) {
            for effect in effects {
                if matches!(
                    effect["modification"]["op"].as_str(),
                    Some("MODIFY_PT" | "SET_BASE_PT")
                ) {
                    for field in ["power", "toughness"] {
                        used |= bind_x(&mut effect["modification"][field], &x);
                    }
                }
            }
        }
        used.then_some(instruction)
    }
}

/// Resolve "the sacrificed creature" and similar text only to
/// unambiguous single payments. Additional costs are separate printed
/// abilities on the same face. Optional and fallback costs need guards.
/// `written` are the lines with a reading of their own instead of one of the grammar.
pub(super) fn check_paid_references(
    face: &super::TokenizedFace,
    lines: &mut [super::ParsedAbility],
    written: &[usize],
) {
    if !face.abilities.iter().any(|line| {
        let text = line.original.to_ascii_lowercase();
        [
            "the sacrificed ",
            " was sacrificed this way",
            "the discarded ",
            "the exiled ",
            " was beheld",
            "evidence was collected",
            "evidence wasn't collected",
        ]
        .iter()
        .any(|s| text.contains(s))
    }) {
        return;
    }
    let mut extra = Vec::new();
    let mut beheld = Vec::new();
    let mut evidence = 0;
    // CR 601.2h, 702.33a. A spell can also note what its kicker cost took as it is cast. That is
    // nothing if the cost wasn't paid.
    let mut kicked = Vec::new();
    for item in lines.iter().flat_map(|l| &l.ast) {
        if let fineprint_dsl::ability::AbilityAST::Keyword(k) = item
            && k.keyword == "KICKER"
            && let Some(params) = &k.params
            && let Some(costs) = params.get("cost").and_then(Value::as_array)
        {
            kicked.extend_from_slice(costs);
        }
        // CR 702.119a, 702.153a. The cost of the keyword sacrifices one creature.
        if let fineprint_dsl::ability::AbilityAST::Keyword(k) = item
            && matches!(k.keyword.as_str(), "EMERGE" | "CASUALTY")
        {
            kicked.push(json!({"cost":"SACRIFICE","count":{"LITERAL":1}}));
        }
        if !matches!(item, fineprint_dsl::ability::AbilityAST::Static(_)) {
            continue;
        }
        if let Ok(ast) = serde_json::to_value(item)
            && let Some(changes) = ast["effects"].as_array()
        {
            for rule in changes {
                if rule["kind"] == "ADDITIONAL_COST_REQUIRE"
                    && let Some(link) = rule["costInstance"].as_str()
                    && link.starts_with("beheld.")
                {
                    beheld.push(link.to_owned());
                }
                if rule["kind"] == "ADDITIONAL_COST_REQUIRE"
                    && rule["costInstance"] == "collectEvidence"
                {
                    evidence += 1;
                }
                if rule["kind"] == "ADDITIONAL_COST_REQUIRE"
                    && rule["optional"] != true
                    && rule.get("fallbackCost").is_none()
                    && let Some(costs) = rule["cost"].as_array()
                {
                    extra.extend_from_slice(costs);
                }
            }
        }
    }
    kicked.extend_from_slice(&extra);
    for (at, (line, input)) in lines.iter_mut().zip(&face.abilities).enumerate() {
        let valid = line.ast.iter().all(|item| {
            let Ok(node) = serde_json::to_value(item) else {
                return false;
            };
            // Resolution costs are visible only in their successful
            // branch. A delayed ability cannot inherit the local value.
            let initial = match node["kind"].as_str() {
                Some("SPELL") => extra.as_slice(),
                Some("ACTIVATED") => node["cost"].as_array().map_or(&[][..], Vec::as_slice),
                _ => &[],
            };
            let original = node["kind"] == "SPELL"
                || node["kind"] == "TRIGGERED"
                    && node["trigger"]["event"]["kind"] == "ENTERS"
                    && node["trigger"]["event"]["subject"]["ref"] == "SELF";
            let mut pending = vec![(&node, initial, original)];
            while let Some((value, costs, linked)) = pending.pop() {
                // CR 113.2c, 602.2b. An activation granted by a level
                // band or another effect pays its own independent costs.
                let costs = if value["kind"] == "ACTIVATED" {
                    value["cost"].as_array().map_or(&[][..], Vec::as_slice)
                } else if node["kind"] == "STATIC" && value["action"] == "REMEMBER_AT_CAST" {
                    kicked.as_slice()
                } else {
                    costs
                };
                if value
                    .get("MEMORY")
                    .is_some_and(|key| key == "costPaid.collectEvidence")
                    && (!linked || evidence != 1)
                {
                    return false;
                }
                if let Some(key) = value.get("MEMORY").and_then(Value::as_str)
                    && let Some(link) = key.strip_prefix("costPaid.")
                    && link.starts_with("beheld.")
                    && (node["kind"] != "SPELL" || !beheld.iter().any(|item| item == link))
                {
                    return false;
                }
                if let Some(key) = value.get("MEMORY").and_then(Value::as_str)
                    && let Some(suffix) = key.strip_prefix("cost.object.")
                {
                    let kind = match suffix.split('.').next() {
                        Some("sacrificed") => "SACRIFICE",
                        Some("discarded") => "DISCARD",
                        Some("tapped") => "TAP_OBJECTS",
                        Some("exiled") => "EXILE_FROM_ZONE",
                        Some("revealed") => "REVEAL",
                        Some("milled") => "MILL",
                        Some("rolled") => "ROLL_DIE",
                        Some("returned") => "RETURN_TO_HAND",
                        Some("countersRemoved") => "REMOVE_COUNTERS",
                        _ => return false,
                    };
                    // A separate sacrifice instruction could be the actual
                    // antecedent. Leave those clauses for FOLLOW_MOVE.
                    // A reading that a person wrote says which it is.
                    if !written.contains(&at)
                        && ["sacrificed.type.", "sacrificed.color."]
                            .iter()
                            .any(|s| suffix.starts_with(s))
                        && node.to_string().contains(r#""op":"SACRIFICE""#)
                    {
                        return false;
                    }
                    let mut items = costs.iter().filter(|it| it["cost"] == kind);
                    let Some(cost) = items.next() else {
                        return false;
                    };
                    // CR 706.3. The result of the one die that the cost rolls.
                    if kind == "ROLL_DIE" && suffix == "rolled.result" {
                        match items.next() {
                            None => continue,
                            Some(_) => return false,
                        }
                    }
                    // A cost that says what its objects have together is read as a whole.
                    if kind == "MILL" && cost["amount"] == json!({"LITERAL":1})
                        || matches!(
                            suffix,
                            "revealed.count" | "sacrificed.cardTypes" | "sacrificed.count"
                        )
                    {
                        continue;
                    }
                    if items.next().is_some()
                        || cost["count"] != json!({"LITERAL":1})
                            && (!matches!(kind, "REVEAL" | "RETURN_TO_HAND")
                                || cost.get("count").is_some())
                            && !matches!(
                                suffix,
                                "discarded.totalManaValue"
                                    | "sacrificed.totalPower"
                                    | "sacrificed.totalToughness"
                                    | "sacrificed.totalManaValue"
                                    | "sacrificed.count"
                            )
                            && kind != "REMOVE_COUNTERS"
                        || costs
                            .iter()
                            .any(|it| it["cost"] == "PAY_ONE_OF" || it["cost"] == "COMPOSITE")
                    {
                        return false;
                    }
                }
                match value {
                    Value::Object(fields) => {
                        for (field, child) in fields {
                            let local = match (value["op"].as_str(), field.as_str()) {
                                (Some("UNLESS"), "ifPaid") => {
                                    value["cost"].as_array().map_or(&[][..], Vec::as_slice)
                                }
                                (
                                    Some("CREATE_DELAYED_TRIGGER" | "REFLEXIVE_TRIGGER"),
                                    "effect",
                                )
                                // Count and base stats are evaluated by the
                                // creating effect. Only a newly granted ability
                                // has an independent payment scope.
                                | (_, "ability" | "abilities" | "grantAbilities") => &[],
                                _ => costs,
                            };
                            let linked = linked
                                && !matches!(
                                    (value["op"].as_str(), field.as_str()),
                                    (
                                        Some("CREATE_DELAYED_TRIGGER" | "REFLEXIVE_TRIGGER"),
                                        "effect"
                                    ) | (_, "abilities" | "grantAbilities" | "ability")
                                );
                            pending.push((child, local, linked));
                        }
                    }
                    Value::Array(list) => {
                        pending.extend(list.iter().map(|item| (item, costs, linked)))
                    }
                    _ => {}
                }
            }
            true
        });
        if !valid {
            line.ast.clear();
            line.mode_costs.clear();
            line.required_native.clear();
            line.confidence = 0;
            line.residue = input.original.clone();
        }
    }
}

/// Some spell instructions print an alternative damage amount on
/// its own line. Bind it to the original damage operation before
/// building target slots. Keep all source token IDs and byte spans.
fn spell_sequel(first: &str, second: &str) -> bool {
    use pest::Parser;
    if super::clauses::is_continuation(first, second) {
        return true;
    }
    if !second.contains("instead") || second.contains(" would ") {
        return false;
    }
    if first.starts_with("~ deals ")
        && first.contains(" damage to ")
        && (second.starts_with("~ deals ") || second.starts_with("it deals "))
        && second.contains(" damage instead if ")
    {
        return true;
    }
    let joined = format!("{first} {second}");
    let text = joined.trim_end_matches('.');
    if super::clauses::is_sequel(text) {
        return true;
    }
    super::semantic::Core::parse(Rule::guarded, text)
        .ok()
        .and_then(|mut pairs| pairs.next())
        .is_some_and(|pair| pair.as_str() == text)
}

/// Whether a paragraph can refer to a creature that the one before it targeted.
fn continues(text: &str) -> bool {
    text.contains(", that creature ") || text.contains(", those creatures don't untap ")
}

// Only combine a complete spell action and its conditional alternative.
// Ability words can prefix the second paragraph. Retain both source
// lines and the spans of every token for diagnostics and text changes.
pub(super) fn group_alternatives(face: &mut super::TokenizedFace) {
    use super::{AbilityKind, render_tokens};
    use fineprint_dsl::text::{TextToken, TextTokenStream};
    if !face
        .abilities
        .iter()
        .any(|line| line.body.text.contains("instead") || continues(&line.body.text))
    {
        return;
    }
    let mut lines = std::mem::take(&mut face.abilities).into_iter().peekable();
    while let Some(mut line) = lines.next() {
        if matches!(line.kind, AbilityKind::Plain)
            && line.body.text.ends_with('.')
            && let Some(sequel) = lines.peek()
            && matches!(sequel.kind, AbilityKind::Plain | AbilityKind::Anchored)
            && sequel.section == line.section
            && !line.body.spans.is_empty()
            && (sequel.body.text.contains("instead") || continues(&sequel.body.text))
        {
            let first = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            let other = render_tokens(&sequel.body.tokens, "~").to_ascii_lowercase();
            let mut tokens = line.body.tokens.tokens().to_vec();
            if spell_sequel(&first, &other)
                && let Some(TextToken::Literal { text, .. }) = tokens.last_mut()
            {
                text.push(' ');
                tokens.extend_from_slice(sequel.body.tokens.tokens());
                if let Ok(stream) = TextTokenStream::new(tokens) {
                    let offset = line.body.text.len() + 1;
                    let body = &mut line.body;
                    body.tokens = stream;
                    if let Some(last) = body.spans.last_mut() {
                        last.1 = offset;
                    }
                    body.spans.extend(
                        sequel
                            .body
                            .spans
                            .iter()
                            .map(|(a, b)| (offset + a, offset + b)),
                    );
                    body.text.push(' ');
                    body.text.push_str(&sequel.body.text);
                    body.original.push('\n');
                    body.original.push_str(&sequel.body.original);
                    line.original.push('\n');
                    line.original.push_str(&sequel.original);
                    // The second paragraph may carry the only ability
                    // word. Keep it for the metadata check and the AST.
                    line.anchor.clone_from(&sequel.anchor);
                    line.kind.clone_from(&sequel.kind);
                    lines.next();
                }
            }
        }
        face.abilities.push(line);
    }
}

#[test]
fn req_ing_009_targeted_player_sets_keep_each_recipient() {
    use super::tests::{reject, snapshot};
    let pair = snapshot("Two target players each draw a card.");
    assert_eq!(pair["targets"].as_array().unwrap().len(), 1);
    assert_eq!(pair["targets"][0]["min"], 2);
    assert_eq!(pair["targets"][0]["max"], 2);
    assert_eq!(pair["targets"][0]["selector"]["pred"], "IS_PLAYER");
    assert_eq!(
        pair["effect"][0]["player"],
        json!({"ref":"TARGET","slot":0})
    );
    let any =
        snapshot("Any number of target opponents each mill half their library, rounded down.");
    assert_eq!(any["targets"][0]["min"], 0);
    assert_eq!(any["targets"][0]["max"], u32::MAX);
    assert!(
        any["targets"][0]["selector"]
            .to_string()
            .contains("EACH_OPPONENT")
    );
    assert!(
        any["effect"][0]["count"]
            .to_string()
            .contains("$effectRecipient")
    );
    let bounded = snapshot("Up to two target players each gain 3 life.");
    assert_eq!(bounded["targets"][0]["max"], 2);
    assert_eq!(bounded["effect"][0]["amount"]["LITERAL"], 3);
    let varying = snapshot("Up to X target players each discard a card.");
    assert_eq!(varying["targets"][0]["xBound"], "UP_TO");
    reject(&[
        "Zero target players each gain 1 life.",
        "Two or four target opponents each draw a card.",
    ]);
}

#[test]
fn req_ing_009_team_and_noncontroller_groups() {
    use super::tests::snapshot;
    for (text, scope) in [
        ("Each other player loses 1 life.", "OTHER_PLAYERS"),
        ("Each of your teammates draws a card.", "TEAMMATES"),
        ("Each player on your team gains 3 life.", "YOUR_TEAM"),
    ] {
        let a = snapshot(text);
        assert_eq!(a["effect"][0]["player"]["players"], scope);
    }
    let grant = snapshot("Creatures your team controls have flying.");
    assert!(grant.to_string().contains("YOUR_TEAM"));
}

impl Targets {
    pub(super) fn sacrifice_link(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let first = parts.next()?;
        let first_text = first.as_str();
        let step = self.instruction(vocab, first)?;
        if step["count"] != json!({"LITERAL":1})
            || step.get("choice").is_some()
            || step["selector"].get("ref").is_some()
        {
            return None;
        }
        let actor = &step["player"];
        if !matches!(
            actor["ref"].as_str()?,
            "CONTROLLER" | "TARGET" | "THAT_PLAYER" | "CONTROLLER_OF" | "OWNER_OF"
        ) {
            return None;
        }
        if let Some(slot) = actor["slot"].as_u64()
            && self.slots.get(usize::try_from(slot).ok()?)?["max"] != 1
        {
            return None;
        }
        let outcome = parts.next()?;
        let (subject, stat) = parts.next()?.as_str().split_once("'s ")?;
        let noun = subject.rsplit_once(' ')?.1;
        if noun != "permanent" && !super::selection::entails_type(&step["selector"], noun) {
            return None;
        }
        let amount = json!({"ATTR":{"ref":"BOUND","var":"$departedPermanent","attr":stat.replace(' ',"_").to_ascii_uppercase()}});
        let mut body = vec![step.clone()];
        let you = json!({"ref":"CONTROLLER"});
        match outcome.as_rule() {
            Rule::departure_payoff => {
                let text = outcome.as_str();
                let (who, verb) = if let Some(verb) = text.strip_prefix("you ") {
                    (&you, verb)
                } else if let Some(verb) = text
                    .strip_prefix("that player ")
                    .or_else(|| text.strip_prefix("they "))
                    .or_else(|| text.strip_prefix("that opponent "))
                {
                    if !first_text.starts_with("target ")
                        || text.starts_with("that opponent ")
                            && !first_text.starts_with("target opponent ")
                    {
                        return None;
                    }
                    (actor, verb)
                } else {
                    let verb = text.split_once(' ')?.0;
                    (if verb.ends_with('s') { actor } else { &you }, text)
                };
                body.push(if verb.starts_with("draw"){
                    json!({"op":"DRAW","player":who,"count":amount})
                }else{
                    json!({"op":if verb.starts_with("gain"){"GAIN_LIFE"}else{"LOSE_LIFE"},"player":who,"amount":amount})
                });
            }
            Rule::departure_double => {
                let gain = json!({"op":"GAIN_LIFE","player":you,"amount":amount});
                let draw = json!({"op":"DRAW","player":you,"count":amount});
                if outcome.as_str().ends_with("cards") {
                    body.extend([gain, draw]);
                } else {
                    body.extend([draw, gain]);
                }
            }
            Rule::token => {
                let mut token = self.instruction(vocab, outcome)?;
                if token["op"] != "CREATE_TOKEN" || !bind_x(token.get_mut("count")?, &amount) {
                    return None;
                }
                body.push(token);
            }
            _ => return None,
        }
        Some(
            json!({"op":"FOLLOW_MOVE","bind":"$newCard","previousBind":"$departedPermanent","body":body}),
        )
    }
}

impl Targets {
    pub(super) fn shared_x(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let start = self.slots.len();
        let first = self.instruction(vocab, parts.next()?)?;
        let next = parts.next()?;
        let player = first.get("player");
        let inherits = ["loses ", "gains ", "mills ", "draws "]
            .iter()
            .any(|word| next.as_str().starts_with(word));
        let mut second = if next.as_rule() == Rule::inherited_amount {
            json!({"op":if next.as_str().starts_with("draws "){"DRAW"}else{"MILL"},"count":"X"})
        } else if inherits && next.as_str().eq_ignore_ascii_case("loses x life") {
            json!({"op":"LOSE_LIFE","amount":"X"})
        } else if inherits && next.as_str().eq_ignore_ascii_case("gains x life") {
            json!({"op":"GAIN_LIFE","amount":"X"})
        } else {
            self.instruction(vocab, next)?
        };
        if inherits {
            second["player"] = player?.clone();
        }
        for action in [&first, &second] {
            if action["amount"] != "X" && action["count"] != "X" {
                return None;
            }
        }
        if self.slots[start..]
            .iter()
            .any(|s| s.get("xBound").is_some() || s.to_string().contains("\"X\""))
        {
            return None;
        }
        let value = parts.next()?;
        // An intervening player target does not become the antecedent of
        // a creature's power or counters. Prefer a named damage source.
        let subject =
            if value.as_str().starts_with("its ") || value.as_str().ends_with(" counters on it") {
                if let Some(source) = first.get("source") {
                    Some(source.clone())
                } else if self.recent_object.is_none()
                    && self.immediate_subject
                    && start == self.first_slot
                {
                    Some(json!({"ref":"BOUND","var":"$triggerSubject"}))
                } else {
                    None
                }
            } else {
                None
            };
        let amount = self.recipient_expression(value, subject.as_ref(), player)?;
        if amount == "X" || amount.to_string().contains("$effectRecipient") {
            return None;
        }
        Some(json!({"op":"REPEAT","times":{"LITERAL":1},"withX":amount,"body":[first,second]}))
    }
}
