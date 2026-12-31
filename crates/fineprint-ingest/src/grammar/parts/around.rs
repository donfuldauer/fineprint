// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Reads the words around a step: a choice, a condition, "for each", "you may" and "instead".

use super::phrase::Parts;
use super::results::{self, Found};
use super::{Reader, Reading, Scope, blank, steps};
use serde_json::{Value, json};

fn count(selector: &Value) -> Value {
    json!({"COUNT":selector})
}

fn at_least(count: Value, least: &Value) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":least})
}

/// What must be true for a player to be able to do `step`, where that isn't certain.
fn possible(step: &Value, player: &Value) -> Option<Vec<Value>> {
    let choice = |choice: &Value, from: &Value| -> Option<Vec<Value>> {
        let least = &choice["min"];
        if least.is_null() || *least == json!({"LITERAL":0}) {
            return Some(Vec::new());
        }
        Some(vec![at_least(count(from), least)])
    };
    match step["op"].as_str()? {
        "MOVE" | "REVEAL" if step["choice"].is_object() => {
            choice(&step["choice"], &step["objects"])
        }
        "CHOOSE_FROM" if step["eachChooser"].is_null() => {
            choice(&step["choice"], &step["choice"]["candidates"]["SELECTOR"])
        }
        "SACRIFICE" => {
            step["choice"].is_null().then_some(())?;
            let mut list = vec![json!({"pred":"CONTROLLED_BY","player":player})];
            let mut own = step["selector"].clone();
            own.as_object_mut()?.remove("zones");
            list.push(own);
            let own = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":list});
            Some(vec![at_least(count(&own), &step["count"])])
        }
        "DISCARD" => {
            let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":player});
            Some(vec![at_least(count(&hand), &step["count"])])
        }
        "MOVE"
        | "DRAW"
        | "GAIN_LIFE"
        | "LOSE_LIFE"
        | "PUT_COUNTERS"
        | "DESTROY"
        | "CREATE_TOKEN"
        | "CREATE_COPY_TOKEN"
        | "CREATE_PREDEFINED_TOKEN"
        | "TAP_OR_UNTAP"
        | "MILL"
        | "SHUFFLE"
        | "SEARCH_LIBRARY"
        | "DEAL_DAMAGE"
        | "ATTACH"
        | "TRANSFORM"
        | "CREATE_CONTINUOUS_EFFECT"
        | "GAIN_CONTROL" => Some(Vec::new()),
        _ => None,
    }
}

impl<'a> Reader<'a> {
    /// Reads the first of `steps` through the words around its action, and the steps after it.
    pub(super) fn around(&self, steps: &[String], scope: &mut Scope) -> Option<Reading> {
        let (first, after) = steps.split_first()?;
        let first = first.strip_prefix("then ").unwrap_or(first);
        let clean = scope.clone();
        type Try<'r> = fn(&Reader<'r>, &str, &[String], &mut Scope) -> Option<Reading>;
        let tries: [Try<'a>; 9] = [
            Self::instead,
            Self::reflex,
            Self::until,
            Self::later,
            Self::conditional,
            Self::chosen,
            Self::each,
            Self::may,
            Self::provided,
        ];
        for read in tries {
            *scope = clean.clone();
            if let Some(reading) = read(self, first, after, scope) {
                return Some(reading);
            }
        }
        None
    }

    /// Everything after a step that nothing later points into.
    fn rest(&self, mut reading: Reading, after: &[String], scope: &mut Scope) -> Option<Reading> {
        results::forget(&reading.effect, scope);
        let more = self.sequence(after, scope)?;
        reading.targets.extend(more.targets);
        reading.effect.extend(more.effect);
        Some(reading)
    }

    /// "[action]. If [condition], [other action] instead."
    fn instead(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let (second, after) = after.split_first()?;
        let (condition, other) = if let Some(other) = second.strip_suffix(" instead") {
            let (condition, other) = other.strip_prefix("if ")?.split_once(", ")?;
            (condition, other)
        } else if let Some(rest) = second.strip_prefix("if ") {
            rest.split_once(", instead ")?
        } else {
            let (other, condition) = second.split_once(" instead if ")?;
            (condition, other)
        };
        let mut reading = self.sequence(&[first.to_owned()], scope)?;
        let mut inside = scope.clone();
        results::targets_of(&reading, first, &mut inside, blank::HELD);
        // The other action can only name what the first one would act on.
        inside.names += 1;
        let cond = Parts::new(self, &inside).condition(condition)?;
        let own = reading.targets.len();
        let other = self.sequence(&[other.to_owned()], &mut inside)?;
        scope.slots = inside.slots;
        scope.names = inside.names;
        let _ = own;
        reading.targets.extend(other.targets);
        reading.effect =
            vec![json!({"op":"IF","cond":cond,"then":other.effect,"else":reading.effect})];
        self.rest(reading, after, scope)
    }

    /// "If [condition], [action]", with a condition that the grammar doesn't know.
    fn conditional(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let text = first.strip_prefix("if ")?;
        if steps::outcome(first).is_some() || text.contains(" would ") || text.contains(" instead")
        {
            return None;
        }
        for (at, _) in text.match_indices(", ") {
            let Some(cond) = Parts::new(self, scope).condition(&text[..at]) else {
                continue;
            };
            let inside = scope.clone();
            let (body, mut after) = self.inside(&text[at + 2..], after, scope, &inside)?;
            let mut step = json!({"op":"IF","cond":cond,"then":body.effect});
            let mut targets = body.targets;
            if let Some(other) = after.first().and_then(|step| steps::otherwise(step)) {
                let (body, rest) = self.inside(other, &after[1..], scope, &inside)?;
                step["else"] = Value::Array(body.effect);
                targets.extend(body.targets);
                after = rest;
            }
            let reading = Reading {
                effect: vec![step],
                targets,
            };
            return self.rest(reading, after, scope);
        }
        None
    }

    /// "[action] if [condition]" and "[action] unless [condition]"
    fn provided(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        for (joint, negated) in [(" if ", false), (" unless ", true), (" only if ", false)] {
            let Some((step, text)) = first.rsplit_once(joint) else {
                continue;
            };
            if step.ends_with(" as") || step.ends_with(" only") || text.contains(" would ") {
                continue;
            }
            let mut cond = Parts::new(self, scope).condition(text)?;
            if negated {
                cond = json!({"op":"NOT","condition":cond});
            }
            let mut reading = self.sequence(&[step.to_owned()], scope)?;
            reading.effect = vec![json!({"op":"IF","cond":cond,"then":reading.effect})];
            return self.rest(reading, after, scope);
        }
        None
    }

    /// "Choose [objects]" where only the steps after it say what for.
    fn chosen(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let what = first.strip_prefix("choose ")?;
        (!after.is_empty()).then_some(())?;
        let mut parts = Parts::new(self, scope);
        parts.scope.slots = 0;
        let group = match what {
            "an opponent" => Some(json!({"ref":"EACH_OPPONENT"})),
            "a player" => Some(json!({"players":"ALL_PLAYERS"})),
            _ => None,
        };
        if let Some(group) = group {
            let name = format!("$step{}", scope.names);
            scope.names += 1;
            let mut inner = scope.clone();
            inner.found.push(Found {
                reference: json!({"ref":"BOUND","var":name}),
                before: None,
                player: true,
                many: false,
                zone: None,
                words: first.to_owned(),
                count: None,
            });
            let more = self.sequence(after, &mut inner)?;
            scope.slots = inner.slots;
            scope.names = inner.names;
            let choice = json!({"chooser":{"ref":"CONTROLLER"},"kind":"PLAYER",
                "candidates":{"PLAYERS":group},"min":{"LITERAL":1},"max":{"LITERAL":1}});
            return Some(Reading {
                effect: vec![
                    json!({"op":"CHOOSE_FROM","choice":choice,"bind":name,"body":more.effect}),
                ],
                targets: more.targets,
            });
        }
        if matches!(what, "target player" | "target opponent")
            || what.contains(" and target ")
            || what.contains(" and up to ")
        {
            if what.starts_with("target player") || what.starts_with("target opponent") {
                (!what.contains(" and ")).then_some(())?;
                parts.player(what)?;
            } else {
                let at = what.find(" and ")?;
                parts.objects(&what[..at])?;
                parts.objects(&what[at + 5..])?;
            }
            let mut reading = Reading {
                effect: Vec::new(),
                targets: std::mem::take(&mut parts.targets),
            };
            blank::hold(&mut reading, scope.slots);
            scope.slots += reading.targets.len();
            let mut inner = scope.clone();
            results::targets_of(&reading, first, &mut inner, blank::HELD);
            inner.names += 1;
            let more = self.sequence(after, &mut inner)?;
            scope.slots = inner.slots;
            scope.names = inner.names;
            reading.targets.extend(more.targets);
            reading.effect = more.effect;
            return Some(reading);
        }
        let objects = parts.objects(what)?;
        let targets = std::mem::take(&mut parts.targets);
        if !targets.is_empty() {
            let reading = Reading {
                effect: Vec::new(),
                targets,
            };
            let mut reading = reading;
            blank::hold(&mut reading, scope.slots);
            scope.slots += reading.targets.len();
            let mut inner = scope.clone();
            results::targets_of(&reading, first, &mut inner, blank::HELD);
            inner.names += 1;
            let more = self.sequence(after, &mut inner)?;
            scope.slots = inner.slots;
            scope.names = inner.names;
            reading.targets.extend(more.targets);
            reading.effect = more.effect;
            return Some(reading);
        }
        let (min, max) = objects.choose?;
        let name = format!("$step{}", scope.names);
        scope.names += 1;
        let mut choice = json!({"chooser":parts.actor,"kind":"OBJECTS",
            "candidates":{"SELECTOR":objects.selector},"min":min});
        if let Some(max) = max {
            choice["max"] = max;
        }
        if matches!(objects.zone, Some("HAND" | "LIBRARY")) {
            choice["hidden"] = json!(true);
        }
        if objects.random {
            choice["random"] = json!(true);
        }
        let mut inner = scope.clone();
        inner.found.push(Found {
            reference: json!({"ref":"BOUND","var":name}),
            before: None,
            player: false,
            many: objects.many,
            zone: objects.zone,
            words: first.to_owned(),
            count: None,
        });
        let more = self.sequence(after, &mut inner)?;
        scope.slots = inner.slots;
        scope.names = inner.names;
        json!(more.effect)
            .to_string()
            .contains(&name)
            .then_some(())?;
        Some(Reading {
            effect: vec![
                json!({"op":"CHOOSE_FROM","choice":choice,"bind":name,"body":more.effect}),
            ],
            targets: more.targets,
        })
    }

    /// "For each [object or player], [action]"
    fn each(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let text = first.strip_prefix("for each ")?;
        for (at, _) in text.match_indices(", ") {
            let what = &text[..at];
            let step = text[at + 2..].to_owned();
            let name = format!("$each{}", scope.names);
            let mut inner = scope.clone();
            inner.names += 1;
            let bound = json!({"ref":"BOUND","var":name});
            let player = matches!(what, "opponent" | "player" | "other player");
            let iterator = if player {
                Parts::new(self, scope).player(&format!("each {what}"))?
            } else {
                let mut parts = Parts::new(self, scope);
                let Some(objects) = parts.objects(&format!("each {what}")) else {
                    continue;
                };
                parts.targets.is_empty().then_some(())?;
                objects.selector
            };
            inner.found.push(Found {
                reference: bound,
                before: None,
                player,
                many: false,
                zone: (!player).then_some("BATTLEFIELD"),
                words: format!("each {what}"),
                count: None,
            });
            let body = self.sequence(&[step], &mut inner)?;
            // A target for each of them would be more than one slot.
            body.targets.is_empty().then_some(())?;
            scope.names = inner.names;
            let reading = Reading {
                effect: vec![
                    json!({"op":"FOR_EACH","iterator":iterator,"bind":name,"body":body.effect}),
                ],
                targets: Vec::new(),
            };
            return self.rest(reading, after, scope);
        }
        None
    }

    /// "[player] may [action]. If they do, [action]. Otherwise, [action]."
    fn may(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let (who, step) = first.split_once(" may ")?;
        (who.split(' ').count() <= 5).then_some(())?;
        let mut parts = Parts::new(self, scope);
        parts.scope.slots = 0;
        let mut player = parts.player(who)?;
        let mut opening = Reading {
            effect: Vec::new(),
            targets: std::mem::take(&mut parts.targets),
        };
        blank::shift(&mut player, scope.slots as u64, blank::HELD);
        blank::hold(&mut opening, scope.slots);
        scope.slots += opening.targets.len();
        // Everyone of a group decides for themselves.
        let group = player["ref"] == "EACH_OPPONENT" || player["players"].is_string();
        let everyone = player.clone();
        if group {
            player = json!({"ref":"BOUND","var":"$choosing"});
        }
        let ask = |body: Vec<Value>| {
            let mut step = json!({"op":"MAY","player":everyone,"body":body});
            if group {
                step["bind"] = json!("$choosing");
            }
            step
        };
        let you = player == json!({"ref":"CONTROLLER"});
        let mut inner = scope.clone();
        inner.actor = Some(player.clone());
        let step = if you {
            step.to_owned()
        } else {
            inner.names += 1;
            let verb = steps::first_word(step);
            steps::base_verb(verb).then_some(())?;
            inner.found.push(Found {
                reference: player.clone(),
                before: None,
                player: true,
                many: false,
                zone: None,
                words: who.to_owned(),
                count: None,
            });
            format!("that player {}{}", steps::third(verb), &step[verb.len()..])
        };
        let done = after.first().and_then(|s| steps::outcome(s));
        let Some((word, then)) = done else {
            let body = self.sequence(&[step], &mut inner)?;
            scope.slots = inner.slots;
            scope.names = inner.names;
            opening.targets.extend(body.targets);
            opening.effect = vec![ask(body.effect)];
            (!group || opening.targets.is_empty()).then_some(())?;
            return self.rest(opening, after, scope);
        };
        // What follows a "when you do" is an ability of its own.
        (word.starts_with("if") && !word.contains("don't")).then_some(())?;
        let mut held = vec![step, then.to_owned()];
        let own = after[1..]
            .iter()
            .take_while(|s| {
                steps::points_back(s)
                    && steps::outcome(s).is_none()
                    && steps::otherwise(s).is_none()
            })
            .count();
        for n in (0..=own).rev() {
            held.truncate(2);
            held.extend_from_slice(&after[1..=n]);
            let mut inside = inner.clone();
            let Some(body) = self.sequence(&held, &mut inside) else {
                continue;
            };
            let after = &after[n + 1..];
            // A choice to decline has its own outcome only as a payment.
            if after
                .first()
                .is_some_and(|s| steps::otherwise(s).is_some() || steps::outcome(s).is_some())
            {
                return None;
            }
            let act = body.effect.first()?;
            let act = if act["op"] == "FOLLOW_MOVE" {
                act["body"].get(0)?
            } else {
                act
            };
            let needs = possible(act, &player)?;
            scope.slots = inside.slots;
            scope.names = inside.names;
            opening.targets.extend(body.targets);
            let mut step = ask(body.effect);
            (!group || needs.is_empty()).then_some(())?;
            for cond in needs {
                step = json!({"op":"IF","cond":cond,"then":[step]});
            }
            opening.effect = vec![step];
            return self.rest(opening, after, scope);
        }
        None
    }

    /// "[action]. When you do, [ability]."
    fn reflex(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let (word, then) = steps::outcome(after.first()?)?;
        (word == "when you do, ").then_some(())?;
        let you = json!({"ref":"CONTROLLER"});
        let (action, may) = match first.strip_prefix("you may ") {
            Some(action) => (action, true),
            None => (first, false),
        };
        let mut reading = self.sequence(&[action.to_owned()], scope)?;
        // The ability has targets of its own and names nothing from here.
        let mut own = Scope {
            names: 1,
            ..Scope::default()
        };
        let held: Vec<String> = std::iter::once(then.to_owned())
            .chain(after[1..].iter().cloned())
            .collect();
        let mut then = None;
        for n in (1..=held.len()).rev() {
            let mut trial = own.clone();
            if let Some(found) = self.sequence(&held[..n], &mut trial) {
                own = trial;
                then = Some((found, n));
                break;
            }
        }
        let _ = own;
        let (then, n) = then?;
        let mut trigger = json!({"op":"REFLEXIVE_TRIGGER",
            "ifActionTaken":[{"op":"REMEMBER","key":"clause.happened","into":"MEMORY","value":{"LITERAL":1}}],
            "effect":then.effect});
        if !then.targets.is_empty() {
            trigger["targets"] = Value::Array(then.targets);
        }
        blank::release(&mut trigger);
        let needs = possible(reading.effect.first()?, &you)?;
        reading.effect.push(trigger);
        if may {
            reading.effect = vec![json!({"op":"MAY","player":you,"body":reading.effect})];
        }
        for cond in needs {
            reading.effect = vec![json!({"op":"IF","cond":cond,"then":reading.effect})];
        }
        self.rest(reading, &after[n..], scope)
    }

    /// "[action] at the beginning of the next end step"
    fn later(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        if first.starts_with("at ") {
            return None;
        }
        let at = first
            .rfind(" at the beginning of ")
            .or_else(|| first.rfind(" at end of combat"))?;
        let turned = format!("{}, {}", &first[at + 1..], &first[..at]);
        let steps: Vec<String> = std::iter::once(turned)
            .chain(after.iter().cloned())
            .collect();
        self.sequence(&steps, scope)
    }

    /// "Reveal cards from the top of your library until you reveal [card]."
    fn until(&self, first: &str, after: &[String], scope: &mut Scope) -> Option<Reading> {
        let (start, what) = first.split_once(" library until ")?;
        (!after.is_empty()).then_some(())?;
        let (who, exile, whose) = ["reveal", "exile"].iter().find_map(|verb| {
            let (who, whose) = start
                .split_once(&format!("{verb}s cards from the top of "))
                .or_else(|| {
                    start
                        .strip_prefix(&format!("{verb} cards from the top of "))
                        .map(|whose| ("", whose))
                })?;
            Some((who.trim_end(), *verb == "exile", whose))
        })?;
        matches!(whose, "your" | "their").then_some(())?;
        let mut parts = Parts::new(self, scope);
        parts.scope.slots = 0;
        let mut player = if who.is_empty() {
            json!({"ref":"CONTROLLER"})
        } else {
            parts.player(who)?
        };
        let mut opening = Reading {
            effect: Vec::new(),
            targets: std::mem::take(&mut parts.targets),
        };
        blank::shift(&mut player, scope.slots as u64, blank::HELD);
        blank::hold(&mut opening, scope.slots);
        scope.slots += opening.targets.len();
        let group = player["ref"] == "EACH_OPPONENT" || player["players"].is_string();
        (!group).then_some(())?;
        let what = ["you ", "they ", "that player "]
            .iter()
            .find_map(|w| what.strip_prefix(w))?;
        let what = ["reveal ", "reveals ", "exile ", "exiles "]
            .iter()
            .find_map(|w| what.strip_prefix(w))?;
        let (count, kind) = what.split_once(' ')?;
        let count = match count {
            "a" | "an" => json!({"LITERAL":1}),
            _ => super::phrase::number(count)?,
        };
        let single = count == json!({"LITERAL":1});
        let mut parts = Parts::new(self, scope);
        let (list, None) = parts.description(kind, !single)? else {
            return None;
        };
        let zone = if exile { "EXILE" } else { "LIBRARY" };
        let mut inner = scope.clone();
        inner.names += 1;
        if player != json!({"ref":"CONTROLLER"}) {
            inner.found.push(Found {
                reference: player.clone(),
                before: None,
                player: true,
                many: false,
                zone: None,
                words: first.to_owned(),
                count: None,
            });
            inner.actor = Some(player.clone());
        }
        for (var, many, words) in [
            ("$libraryOther", true, "the rest"),
            ("$libraryMatched", !single, first),
        ] {
            inner.found.push(Found {
                reference: json!({"ref":"BOUND","var":var}),
                before: None,
                player: false,
                many,
                zone: Some(zone),
                words: words.to_owned(),
                count: None,
            });
        }
        let body = self.sequence(after, &mut inner)?;
        scope.slots = inner.slots;
        scope.names = inner.names;
        let mut step = json!({"op":"LIBRARY_UNTIL","player":player,
            "filter":super::phrase::all(list),"body":body.effect});
        if !single {
            step["count"] = count;
        }
        if exile {
            step["exile"] = json!(true);
        }
        opening.targets.extend(body.targets);
        opening.effect = vec![step];
        Some(opening)
    }
}
