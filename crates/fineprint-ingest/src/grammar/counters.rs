// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Counter quantities, identity and timing (CR 122, 603.7, 608.2).
use super::{
    amounts,
    semantic::{Rule, Targets, literal, quantity},
    trigger,
};
use pest::iterators::Pair;
use serde_json::{Value, json};

impl Targets {
    pub(super) fn choose_counters(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner().peekable();
        let count = self.expression(parts.next()?, None)?;
        let kind = parts.next()?.as_str();
        let article = parts.next_if(|p| p.as_rule() == Rule::article);
        let another = article.as_ref().is_some_and(|p| p.as_str() == "another ");
        let candidates = super::selection::live_filter(parts.next()?.as_str(), another)?;
        let mut op = json!({"op":"PUT_COUNTERS","objects":{"ref":"BOUND","var":"$selection"},"kind":kind,"count":count});
        let max = if article.is_none() {
            op["divided"] = json!(true);
            count
        } else {
            json!({"LITERAL":1})
        };
        Some(
            json!({"op":"CHOOSE_FROM","choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
            "candidates":{"SELECTOR":candidates},"min":{"LITERAL":1},"max":max},"bind":"$selection","body":[op]}),
        )
    }

    pub(super) fn distribution(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut fields = pair.into_inner().peekable();
        let source = if let Some(origin) = fields.next_if(|p| p.as_rule() == Rule::damage_source) {
            Some(match origin.as_str() {
                "~ deals " | "deal " => json!({"ref":"SELF"}),
                "it deals "
                    if self.slots.is_empty()
                        && (self.departed_as_cost || self.departure && self.immediate_subject) =>
                {
                    json!({"ref":"SELF"})
                }
                _ => self.singular_source(origin.into_inner().next()?.as_str())?,
            })
        } else {
            None
        };
        let count = literal(fields.next()?)?;
        let kind = fields.next_if(|p| p.as_rule() == Rule::kind);
        let limit = fields.next()?;
        let recipients = self.counted_targets(limit, fields.next(), Some(&count))?;
        Some(if let Some(kind) = kind {
            json!({"op":"PUT_COUNTERS","objects":recipients,"kind":kind.as_str(),"count":count,"divided":true})
        } else {
            json!({"op":"DEAL_DAMAGE","source":source?,"recipients":recipients,"amount":count,"divided":true})
        })
    }

    // CR 115.3. One occurrence of "target" is one slot. A divided
    // amount has to give at least one to each recipient, whereas
    // "each of" deals the whole amount to every recipient.
    pub(super) fn counted_targets(
        &mut self,
        limit: Pair<'_, Rule>,
        description: Option<Pair<'_, Rule>>,
        division: Option<&Value>,
    ) -> Option<Value> {
        let x_bound = match limit.as_str() {
            "x" => Some("EXACT"),
            "up to x" => Some("UP_TO"),
            _ => None,
        };
        let (min, max) = match limit.as_str() {
            "x" | "up to x" => (0, u32::MAX),
            // CR 107.1c. Any number includes none, also of a divided amount.
            "any number of" => (0, u32::MAX),
            t if t.starts_with("up to ") => (0, quantity(t.strip_prefix("up to ")?)?),
            _ => super::selection::consecutive(limit.into_inner().map(|p| quantity(p.as_str())))?,
        };
        let cap = division
            .filter(|_| x_bound.is_none())
            .and_then(|n| n["LITERAL"].as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .map_or(max, |n| n.min(max));
        if cap == 0 || min > cap {
            return None;
        }
        let recipients = if let Some(description) = description {
            let (prefix, types) = description.as_str().split_once("target ")?;
            let types = if description.as_rule() == Rule::player_targets {
                types.strip_suffix('s')?
            } else {
                types
            };
            if types.contains(" and/or ")
                && (types.split_once(" and/or ")?.0.contains(" control") || types.contains(" with"))
            {
                return None;
            }
            let another = if prefix == "other " { "another " } else { "" };
            self.reference(&format!(
                "{another}target {}",
                types.replace(" and/or ", " or ")
            ))?
        } else {
            self.reference("any target")?
        };
        let slot = self.slots.last_mut()?;
        slot["min"] = json!(min);
        slot["max"] = json!(cap);
        if let Some(bound) = x_bound {
            slot["xBound"] = json!(bound);
        }
        Some(recipients)
    }

    fn single_counter_object(&self, value: &Value) -> Option<()> {
        if value["ref"] == "TARGET" {
            let slot = usize::try_from(value["slot"].as_u64()?).ok()?;
            if self.slots.get(slot)?["max"] != 1 {
                return None;
            }
        }
        value.get("ref").map(|_| ())
    }

    fn counter_recipient(&mut self, part: Pair<'_, Rule>) -> Option<Value> {
        if part.as_rule() != Rule::counter_recipient {
            return None;
        }
        match part.as_str() {
            "each of them" => self.prior_group("them"),
            "each of those creatures" => self.prior_group("those creatures"),
            "him" | "her" if self.event_self && self.immediate_subject && self.slots.is_empty() => {
                self.reference("it")
            }
            _ => {
                let mut fields = part.into_inner();
                let first = fields.next()?;
                if first.as_rule() == Rule::division_limit {
                    self.counted_targets(first, fields.next(), None)
                } else {
                    self.reference(first.as_str())
                }
            }
        }
    }

    pub(super) fn counters(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let rule = pair.as_rule();
        let mut parts = pair.into_inner().peekable();
        if let Some(selection) = parts.next_if(|p| p.as_rule() == Rule::selected_removal) {
            let objects = self.counter_recipient(parts.next()?)?;
            if parts.next().is_some() {
                return None;
            }
            let mut op = json!({"op":"REMOVE_SELECTED_COUNTERS","objects":objects});
            if selection.as_str().starts_with("up to ")
                || selection.as_str().starts_with("any number of ")
            {
                op["upTo"] = json!(true);
            }
            for item in selection.into_inner() {
                match item.as_rule() {
                    Rule::kind => op["kind"] = json!(item.as_str()),
                    Rule::quantity => op["count"] = self.expression(item, None)?,
                    _ => return None,
                }
            }
            return Some(op);
        }
        if rule == Rule::double_counters {
            let kind = parts.next_if(|p| p.as_rule() == Rule::kind);
            let objects = if let Some(target) = parts.next() {
                self.counter_recipient(target)?
            } else {
                json!({"ref":"CONTROLLER"})
            };
            let mut op = json!({"op":"COPY_COUNTERS","objects":objects});
            if let Some(k) = kind {
                op["kind"] = json!(k.as_str());
            }
            return Some(op);
        }
        if rule == Rule::copy_counters {
            if !self.event || !self.slots.is_empty() || self.recent_object.is_some() {
                return None;
            }
            let objects = self.counter_recipient(parts.next()?)?;
            return Some(
                json!({"op":"COPY_COUNTERS","from":{"ref":"BOUND","var":"$eventConditionSubject"},"objects":objects}),
            );
        }
        let first = parts.next()?;
        if first.as_rule() == Rule::bounded_put {
            if parts.next().is_some() {
                return None;
            }
            let mut fields = first.into_inner();
            let mut max = self.expression(fields.next()?, None)?;
            let kind = fields.next()?.as_str();
            let recipient = fields.next()?;
            let named = recipient.as_str();
            let objects = self.counter_recipient(recipient)?;
            self.single_counter_object(&objects)?;
            let mut body = json!({"op":"PUT_COUNTERS","objects":objects,"kind":kind,
                "count":{"MEMORY":"resolution.number.$quantity"}});
            if let Some(ceiling) = fields.next() {
                let mut limits = ceiling.into_inner();
                if objects["ref"] != "SELF"
                    || limits.next()?.as_str() != kind
                    || limits.next()?.as_str() != named
                {
                    return None;
                }
                let total = quantity(limits.next()?.as_str())?;
                let held = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind}}});
                let room = json!({"MATH":{"op":"SUB","lhs":{"LITERAL":total},"rhs":held}});
                max = json!({"MATH":{"op":"MIN","lhs":max,"rhs":room}});
                body["maximumTotal"] = json!(total);
            }
            return Some(amounts::up_to(&json!({"ref":"CONTROLLER"}), max, body));
        }
        let mut all = false;
        let (kind, objects, count) = match first.as_rule() {
            Rule::kind => {
                // Bind an attribute following the recipient to that object.
                // An earlier attribute instead uses the event or prior target.
                let a = parts.next()?;
                let b = parts.next()?;
                if a.as_rule() == Rule::counter_recipient {
                    let objects = self.counter_recipient(a)?;
                    if b.as_str().starts_with("its ") {
                        self.single_counter_object(&objects)?;
                    }
                    let count = self.expression(b, Some(&objects))?;
                    (first.as_str(), objects, count)
                } else {
                    let count = self.expression(a, None)?;
                    (first.as_str(), self.counter_recipient(b)?, count)
                }
            }
            Rule::all_counters => {
                all = true;
                let kind = first.into_inner().next()?.as_str();
                let objects = self.counter_recipient(parts.next()?)?;
                if rule == Rule::remove
                    && self.single_counter_object(&objects).is_none()
                    && parts.peek().is_none()
                {
                    // Each recipient can have a different number.
                    return Some(
                        json!({"op":"REMOVE_SELECTED_COUNTERS","objects":objects,"kind":kind}),
                    );
                }
                self.single_counter_object(&objects)?;
                let mut attr = objects.clone();
                attr["attr"] = json!({"COUNTERS":kind});
                (kind, objects, json!({"ATTR":attr}))
            }
            _ => {
                let count = self.expression(first, None)?;
                let kind = parts.next()?.as_str();
                let objects = self.counter_recipient(parts.next()?)?;
                (kind, objects, count)
            }
        };
        if rule == Rule::move_counters {
            self.single_counter_object(&objects)?;
            let destination = parts.next()?;
            // An initial "another" excludes the source, while a later
            // distinct target must be linked to the named origin.
            if destination.as_str().starts_with("another ")
                && !(objects["ref"] == "SELF" && self.slots.is_empty()
                    || objects["ref"] == "TARGET"
                        && objects["slot"].as_u64()?.checked_add(1)? == self.slots.len() as u64)
            {
                return None;
            }
            let to = self.counter_recipient(destination)?;
            self.single_counter_object(&to)?;
            return Some(
                json!({"op":"MOVE_COUNTERS","kind":kind,"from":objects,"to":to,"count":count}),
            );
        }
        let scale = parts.next_if(|p| p.as_rule() == Rule::multiplier);
        if all && scale.is_some() {
            return None;
        }
        let count = amounts::per_object(count, scale, self.one_object(&objects))?;
        let op = if rule == Rule::put {
            "PUT_COUNTERS"
        } else {
            "REMOVE_COUNTERS"
        };
        let mut action = json!({"op":op,"kind":kind,"objects":objects,"count":count});
        if let Some(time) = parts.next() {
            if time.as_rule() != Rule::scheduled_time
                || !count.get("LITERAL")?.is_number()
                || !matches!(
                    objects["ref"].as_str()?,
                    "SELF" | "BOUND" | "TARGET" | "ENCHANTED" | "EQUIPPED"
                )
            {
                return None;
            }
            // The reference is fixed now. The action can never follow a
            // permanent across a zone change and onto a fresh incarnation.
            action["objects"] = json!({"ref":"BOUND","var":"$scheduledObjects"});
            let when = trigger::delay(time.as_str())?;
            return Some(
                json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"trigger":when,
                "captures":{"$scheduledObjects":objects},"effect":[action]}),
            );
        }
        Some(action)
    }
}
