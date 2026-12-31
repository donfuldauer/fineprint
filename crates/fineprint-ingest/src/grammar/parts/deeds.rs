// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Reads one step whose action the grammar knows, but not with these parts.
//!
//! Each part that is open gets a blank, the grammar reads the step with the blanks, and the
//! readings of the parts then take their places. Movements between zones are put together here,
//! because their wording is regular and every combination occurs.

use super::phrase::{Objects, Parts, filter, number, zone_of};
use super::results::{self, Found};
use super::steps;
use super::{Reader, Reading, Scope, blank};
use serde_json::{Value, json};

/// How many parts of one step can be open.
const DEPTH: u8 = 3;

/// Words that end a description.
const STOPS: [&str; 44] = [
    "to", "from", "with", "until", "and", "gets", "get", "gains", "gain", "deals", "deal", "into",
    "onto", "under", "for", "at", "face", "tapped", "has", "have", "can't", "is", "are", "becomes",
    "become", "loses", "lose", "this", "on", "in", "as", "or", "enters", "enter", "dies",
    "attacks", "attack", "blocks", "block", "costs", "cost", "than", "don't", "doesn't",
];

fn control() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn one() -> Value {
    json!({"LITERAL":1})
}

impl Reader<'_> {
    /// The reading of one step. Its own targets are numbered from 0.
    pub(super) fn deed(&self, text: &str, scope: &Scope) -> Option<Reading> {
        self.fill(text, scope, DEPTH, 0)
    }

    fn fill(&self, text: &str, scope: &Scope, depth: u8, from: usize) -> Option<Reading> {
        if scope.free(text)
            && let Some(reading) = self.plain(text)
        {
            return Some(reading);
        }
        if depth == 0 {
            return None;
        }
        for (blanked, found) in results::resolve(text, &scope.found) {
            if let Some(mut reading) = self.fill(&blanked, scope, depth - 1, 0)
                && blank::point(&mut reading, &found).is_some()
            {
                return Some(reading);
            }
        }
        if text.contains('"') {
            return self.quoted(text, scope, depth);
        }
        self.movement(text, scope)
            .or_else(|| self.permission(text, scope))
            .or_else(|| self.amounts(text, scope, depth))
            .or_else(|| self.lasting(text, scope, depth))
            .or_else(|| self.actors(text, scope, depth))
            .or_else(|| self.descriptions(text, scope, depth, from))
    }

    /// What a part of this step can point at: its own targets and the source as well.
    fn within(&self, text: &str, reading: &Reading, scope: &Scope) -> Scope {
        // The words of the part itself don't say what the targets are.
        let text = [" equal to ", ", where x is ", " for each "]
            .iter()
            .filter_map(|w| text.find(w))
            .min()
            .map_or(text, |at| &text[..at]);
        let mut inner = scope.clone();
        inner.slots = 0;
        let any = scope.found.iter().any(|f| !f.player);
        if text.starts_with("~ ") && !any {
            inner.found.push(Found {
                reference: json!({"ref":"SELF"}),
                before: None,
                player: false,
                many: false,
                zone: Some("BATTLEFIELD"),
                words: "~".into(),
                count: None,
            });
            return inner;
        }
        if text.starts_with("target ") {
            let first = Reading {
                effect: Vec::new(),
                targets: reading.targets.iter().take(1).cloned().collect(),
            };
            results::targets_of(&first, text, &mut inner, "TARGET");
        } else if !any {
            results::targets_of(reading, text, &mut inner, "TARGET");
        }
        inner
    }

    /// Reads a part and adds its targets behind those of the step.
    fn part<T>(
        &self,
        text: &str,
        reading: &mut Reading,
        scope: &Scope,
        read: impl FnOnce(&mut Parts<'_, '_>) -> Option<T>,
    ) -> Option<T> {
        let inner = self.within(text, reading, scope);
        let mut parts = Parts::new(self, &inner);
        if text.starts_with("target player ") || text.starts_with("target opponent ") {
            parts.actor = json!({"ref":"TARGET","slot":0});
        }
        let value = read(&mut parts)?;
        // A part with targets of its own would need them to move with it.
        parts.targets.is_empty().then_some(value)
    }

    fn amounts(&self, text: &str, scope: &Scope, depth: u8) -> Option<Reading> {
        let n = blank::number(text)?;
        let put = |mut reading: Reading, value: &Value| -> Option<Reading> {
            let uses: usize = reading
                .effect
                .iter_mut()
                .map(|v| blank::count_as(v, n, value))
                .sum();
            (uses > 0).then_some(reading)
        };
        // "..., where x is [amount]"
        if let Some((step, amount)) = text.split_once(", where x is ") {
            let words: Vec<String> = step
                .split(' ')
                .map(|word| match word.trim_end_matches(',') {
                    "x" => word.replace('x', &n.to_string()),
                    "+x/+x" | "-x/-x" | "+x/+0" | "-x/-0" | "+0/+x" | "-0/-x" | "x/x" => {
                        word.replace('x', &n.to_string())
                    }
                    _ => word.to_owned(),
                })
                .collect();
            let mut reading = self.fill(&words.join(" "), scope, depth - 1, 0)?;
            let value = self.part(text, &mut reading, scope, |p| p.amount(amount))?;
            // Two steps share a number that is fixed once.
            let using = |v: &&Value| v.to_string().contains(&n.to_string());
            if reading.effect.iter().filter(using).count() > 1 {
                let mut held = put(reading, &json!("X"))?;
                held.effect = vec![json!({"op":"REPEAT","times":{"LITERAL":1},"withX":value,
                    "body":held.effect})];
                return Some(held);
            }
            return put(reading, &value);
        }
        // "[noun] equal to [amount]"
        if let Some(at) = text.find(" equal to ") {
            let (before, after) = (&text[..at], &text[at + " equal to ".len()..]);
            let step = if let Some((start, noun)) = before.rsplit_once(" a number of ") {
                Some(format!("{start} {n} {noun}"))
            } else {
                ["damage", "life", "cards"].iter().find_map(|noun| {
                    let start = before.strip_suffix(noun)?;
                    Some(format!("{start}{n} {noun}"))
                })
            };
            if let Some(step) = step {
                for end in ends(after) {
                    let whole = format!("{step}{}", &after[end..]);
                    if let Some(mut reading) = self.fill(&whole, scope, depth - 1, 0)
                        && let Some(value) =
                            self.part(text, &mut reading, scope, |p| p.amount(&after[..end]))
                    {
                        return put(reading, &value);
                    }
                }
            }
        }
        // "~ deals damage to [recipient] equal to [amount]"
        if let Some((before, amount)) = text.split_once(" equal to ")
            && before.contains(" damage to ")
        {
            let step = before.replacen(" damage to ", &format!(" {n} damage to "), 1);
            if let Some(mut reading) = self.fill(&step, scope, depth - 1, 0) {
                let value = self.part(text, &mut reading, scope, |p| p.amount(amount))?;
                return put(reading, &value);
            }
        }
        // "That many"
        for (words, twice) in [
            ("twice that many", true),
            ("twice that much", true),
            ("that many", false),
            ("that much", false),
        ] {
            if let Some(at) = text.find(words) {
                let count = scope.found.last()?.count.clone()?;
                let step = format!("{}{n}{}", &text[..at], &text[at + words.len()..]);
                let reading = self.fill(&step, scope, depth - 1, 0)?;
                let value = if twice {
                    json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},"rhs":count}})
                } else {
                    count
                };
                return put(reading, &value);
            }
        }
        // "... for each [object]"
        if let Some(at) = text.rfind(" for each ") {
            let (step, what) = (&text[..at], &text[at + " for each ".len()..]);
            let mut reading = self.fill(step, scope, depth - 1, 0)?;
            let value = self.part(text, &mut reading, scope, |p| p.per(what))?;
            let last = reading.effect.last_mut()?;
            multiply(last, &value)?;
            return Some(reading);
        }
        None
    }

    /// An ability in quotes: the sentence is read with a plain one, and the ability on its own.
    fn quoted(&self, text: &str, scope: &Scope, depth: u8) -> Option<Reading> {
        let (blanked, ability) = quote(self, text)?;
        let mut reading = self.fill(&blanked, scope, depth - 1, 0)?;
        let uses: usize = reading.effect.iter_mut().map(|v| grant(v, &ability)).sum();
        (uses == 1).then_some(reading)
    }

    /// "You may play those cards this turn", with what can pay for them.
    fn permission(&self, text: &str, scope: &Scope) -> Option<Reading> {
        const TIMES: [(&str, &str); 9] = [
            ("until end of turn", "UNTIL_END_OF_TURN"),
            ("this turn", "UNTIL_END_OF_TURN"),
            (
                "until the end of your next turn",
                "UNTIL_END_OF_YOUR_NEXT_TURN",
            ),
            ("until your next turn", "UNTIL_YOUR_NEXT_TURN"),
            ("for as long as it remains exiled", "PERMANENT"),
            ("for as long as they remain exiled", "PERMANENT"),
            ("for as long as that card remains exiled", "PERMANENT"),
            ("for as long as those cards remain exiled", "PERMANENT"),
            ("for as long as the exiled card remains exiled", "PERMANENT"),
        ];
        let mut time = None;
        let mut rest = text;
        for (words, kind) in TIMES {
            if let Some(after) = text.strip_prefix(words).and_then(|t| t.strip_prefix(", ")) {
                (rest, time) = (after, Some(kind));
            }
        }
        let mut pay = "";
        for (words, kind) in [
            (
                ", and you may spend mana as though it were mana of any color to cast ",
                "ANY_COLOR",
            ),
            (
                ", and you may spend mana as though it were mana of any type to cast ",
                "ANY_TYPE",
            ),
            (", and mana of any type can be spent to cast ", "ANY_TYPE"),
        ] {
            if let Some((before, what)) = rest.split_once(words) {
                ["it", "them", "that spell", "those spells", "this spell"]
                    .contains(&what)
                    .then_some(())?;
                (rest, pay) = (before, kind);
            }
        }
        for (words, kind) in TIMES {
            if let Some(before) = rest.strip_suffix(words).and_then(|t| t.strip_suffix(' '))
                && time.is_none()
            {
                (rest, time) = (before, Some(kind));
            }
        }
        let (play, what) = if let Some(what) = rest.strip_prefix("you may play ") {
            (true, what)
        } else {
            (false, rest.strip_prefix("you may cast ")?)
        };
        let what = what.strip_suffix(" from exile").unwrap_or(what);
        let mut parts = Parts::new(self, scope);
        parts.scope.slots = 0;
        let objects = parts.objects(what)?;
        (objects.choose.is_none() && parts.targets.is_empty()).then_some(())?;
        let mut selector = objects.selector;
        if selector["ref"].is_string() {
            selector["pred"] = json!("SAME_AS");
            selector["zones"] = json!([objects.zone?]);
        }
        let mut step = json!({"op":"PLAY_PERMISSION_GRANT","objects":selector,
            "duration":{"kind":time?},"who":control()});
        let also = match (play, pay) {
            (true, "") => None,
            (false, "") => Some("CAST_ONLY".to_owned()),
            (true, pay) => Some(format!("PLAY:{pay}")),
            (false, pay) => Some(format!("CAST_ONLY:{pay}")),
        };
        if let Some(also) = also {
            step["alsoAs"] = json!(also);
        }
        Some(Reading {
            effect: vec![step],
            targets: Vec::new(),
        })
    }

    fn lasting(&self, text: &str, scope: &Scope, depth: u8) -> Option<Reading> {
        const END: &str = " until end of turn";
        if text.contains(END) {
            return None;
        }
        let known = [
            (" until your next turn", "UNTIL_YOUR_NEXT_TURN"),
            (
                " until the end of your next turn",
                "UNTIL_END_OF_YOUR_NEXT_TURN",
            ),
            (" until end of combat", "UNTIL_END_OF_COMBAT"),
            (
                " for as long as ~ remains on the battlefield",
                "WHILE_SOURCE_ON_BATTLEFIELD",
            ),
            (
                " until ~ leaves the battlefield",
                "WHILE_SOURCE_ON_BATTLEFIELD",
            ),
        ];
        let mut duration = None;
        let mut step = String::new();
        for (words, kind) in known {
            if let Some(at) = text.find(words) {
                step = format!("{}{END}{}", &text[..at], &text[at + words.len()..]);
                duration = Some(json!({"kind":kind}));
            }
        }
        if duration.is_none()
            && let Some(at) = text.find(" for as long as ")
        {
            let what = &text[at + " for as long as ".len()..];
            step = format!("{}{END}", &text[..at]);
            duration = Some(if what == "you control ~" {
                json!({"kind":"WHILE_CONTROLLED_BY","player":control()})
            } else {
                let mut parts = Parts::new(self, scope);
                let test = parts.condition(what)?;
                let test = super::super::modal::lasting_test(test, what.starts_with("~ "));
                json!({"kind":"FOR_AS_LONG_AS","predicate":test})
            });
        }
        // Without an end the change stays.
        if duration.is_none()
            && [
                " becomes ",
                " become ",
                " gains ",
                " loses all ",
                "gain control ",
            ]
            .iter()
            .any(|w| text.contains(w))
            && !text.contains(" life")
            && !text.contains(" turn")
        {
            step = format!("{text}{END}");
            duration = Some(json!({"kind":"PERMANENT"}));
        }
        let duration = duration?;
        let mut reading = self.fill(&step, scope, depth - 1, 0)?;
        let uses: usize = reading
            .effect
            .iter_mut()
            .map(|v| swap(v, &json!({"kind":"UNTIL_END_OF_TURN"}), &duration))
            .sum();
        (uses > 0).then_some(reading)
    }

    /// Another player as the subject of the step.
    fn actors(&self, text: &str, scope: &Scope, depth: u8) -> Option<Reading> {
        if text.starts_with("target player ") || text.starts_with("you ") {
            return None;
        }
        for (at, _) in text.match_indices(' ').take(9) {
            let (who, rest) = (&text[..at], &text[at + 1..]);
            let word = steps::first_word(rest);
            let rest = if steps::third_person(rest) {
                rest.to_owned()
            } else if steps::base_verb(word) && (who == "they" || who.ends_with('s')) {
                format!("{}{}", steps::third(word), &rest[word.len()..])
            } else {
                continue;
            };
            let mut parts = Parts::new(self, scope);
            parts.scope.slots = 0;
            let Some(player) = parts.player(who) else {
                continue;
            };
            if !parts.targets.is_empty() {
                continue;
            }
            let mut reading = self.fill(&format!("target player {rest}"), scope, depth - 1, 0)?;
            let group = player["ref"] == "EACH_OPPONENT" || player["players"].is_string();
            let reference = if group {
                json!({"ref":"BOUND","var":"$each"})
            } else {
                player.clone()
            };
            let found = Found {
                reference,
                before: None,
                player: true,
                many: false,
                zone: None,
                words: String::new(),
                count: None,
            };
            blank::point(&mut reading, &[(found, "")])?;
            if group {
                // Everyone acts at once where the order can matter.
                let alone = reading.effect.iter().all(|v| {
                    matches!(
                        v["op"].as_str(),
                        Some(
                            "DRAW"
                                | "MILL"
                                | "GAIN_LIFE"
                                | "LOSE_LIFE"
                                | "CREATE_TOKEN"
                                | "CREATE_PREDEFINED_TOKEN"
                                | "CREATE_COPY_TOKEN"
                                | "SHUFFLE"
                                | "SEARCH_LIBRARY"
                                | "PUT_COUNTERS"
                        )
                    )
                });
                (alone && reading.targets.is_empty()).then_some(())?;
                reading.effect = vec![
                    json!({"op":"FOR_EACH","iterator":player,"bind":"$each","body":reading.effect}),
                ];
            }
            return Some(reading);
        }
        None
    }

    /// A description that the grammar doesn't know in its place.
    fn descriptions(&self, text: &str, scope: &Scope, depth: u8, from: usize) -> Option<Reading> {
        let noun = blank::noun(text)?;
        for span in spans(text, from) {
            let blanked = span.fill(text, noun);
            let next = span.at + noun.len();
            let Some(mut reading) = self.fill(&blanked, scope, depth - 1, next) else {
                continue;
            };
            let what = &text[span.at..span.end];
            let Some((list, None)) = self.part(text, &mut reading, scope, |p| {
                p.description(what, span.many)
            }) else {
                continue;
            };
            let uses: usize = reading
                .effect
                .iter_mut()
                .chain(reading.targets.iter_mut())
                .map(|v| blank::describe(v, noun, &list))
                .sum();
            if uses > 0 {
                return Some(reading);
            }
        }
        None
    }

    /// Moves objects from one zone to another, or has a player choose what to act on.
    fn movement(&self, text: &str, scope: &Scope) -> Option<Reading> {
        let mut parts = Parts::new(self, scope);
        parts.scope.slots = 0;
        // The player who acts.
        let mut rest = text;
        let mut verb = steps::first_word(text);
        if !steps::base_verb(verb) {
            let (at, _) = text
                .match_indices(' ')
                .take(9)
                .find(|(at, _)| steps::third_person(&text[at + 1..]))?;
            parts.actor = parts.player(&text[..at])?;
            rest = &text[at + 1..];
            verb = steps::first_word(rest);
        }
        let group = parts.actor["ref"] == "EACH_OPPONENT" || parts.actor["players"].is_string();
        let players = parts.actor.clone();
        if group {
            parts.actor = json!({"ref":"BOUND","var":"$choosingPlayer"});
            parts.each = true;
        }
        let verb = steps::stem(verb);
        let what = rest.split_once(' ')?.1;
        let (objects, mut action) = match verb {
            "exile" => {
                let (what, down) = match what.strip_suffix(" face down") {
                    Some(what) => (what, true),
                    None => (what, false),
                };
                let mut action = json!({"op":"MOVE","toZone":"EXILE"});
                if down {
                    action["faceDown"] = json!(true);
                }
                (parts.objects(what)?, action)
            }
            "destroy" => (parts.objects(what)?, json!({"op":"DESTROY"})),
            "tap" | "untap" => (
                parts.objects(what)?,
                json!({"op":"TAP_OR_UNTAP","action":verb.to_ascii_uppercase()}),
            ),
            "return" | "put" => {
                let joints: &[&str] = if verb == "return" {
                    &[" to "]
                } else {
                    &[" onto ", " into ", " on "]
                };
                let mut found = None;
                for joint in joints {
                    for (at, _) in what.match_indices(joint) {
                        let to = &what[at + joint.len()..];
                        let mut trial = Parts::new(self, &parts.scope);
                        trial.actor = parts.actor.clone();
                        trial.each = parts.each;
                        trial.targets = parts.targets.clone();
                        if let Some(objects) = trial.objects(&what[..at])
                            && let Some(action) = trial.destination(to, &objects)
                        {
                            found = Some((trial, objects, action));
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                let (trial, objects, action) = found?;
                parts = trial;
                (objects, action)
            }
            "sacrifice" => {
                let objects = parts.objects(what)?;
                return sacrifice(parts, objects, &players);
            }
            _ => return None,
        };
        let filter = objects.selector["ref"].is_null();
        if filter && objects.zone == Some("BATTLEFIELD") && group && objects.choose.is_some() {
            parts.each = true;
        }
        let Some((min, max)) = objects.choose.clone() else {
            // Players of a group act on what is theirs.
            if group && action.to_string().contains("$choosingPlayer")
                || group && objects.selector.to_string().contains("$choosingPlayer")
            {
                action["objects"] = objects.selector;
                parts.targets.is_empty().then_some(())?;
                let action = rebound(action, "$choosingPlayer", "$each");
                return Some(Reading {
                    effect: vec![
                        json!({"op":"FOR_EACH","iterator":players,"bind":"$each","body":[action]}),
                    ],
                    targets: Vec::new(),
                });
            }
            action["objects"] = objects.selector;
            return Some(Reading {
                effect: vec![action],
                targets: parts.targets,
            });
        };
        let mut choice = json!({"chooser":players,"kind":"OBJECTS","min":min});
        if let Some(max) = max {
            choice["max"] = max;
        }
        if matches!(objects.zone, Some("HAND" | "LIBRARY")) {
            choice["hidden"] = json!(true);
        }
        if objects.random {
            choice["random"] = json!(true);
        }
        if action["op"] == "MOVE" && !group {
            action["objects"] = objects.selector;
            action["choice"] = choice;
            return Some(Reading {
                effect: vec![action],
                targets: parts.targets,
            });
        }
        (!objects.random).then_some(())?;
        choice["candidates"] = json!({"SELECTOR":objects.selector});
        action["objects"] = json!({"ref":"BOUND","var":"$selection"});
        let mut step =
            json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$selection","body":[action]});
        if group {
            // Whose control they enter under is lost once everything is chosen.
            (!step["body"].to_string().contains("$choosingPlayer")).then_some(())?;
            step["eachChooser"] = json!("$choosingPlayer");
        }
        Some(Reading {
            effect: vec![step],
            targets: parts.targets,
        })
    }
}

fn sacrifice(parts: Parts<'_, '_>, objects: Objects, players: &Value) -> Option<Reading> {
    let actor = parts.actor.clone();
    if objects.selector["ref"].is_string() {
        let mut selector = objects.selector.clone();
        selector["pred"] = json!("SAME_AS");
        selector["zones"] = json!(["BATTLEFIELD"]);
        let count = json!({"COUNT":selector});
        return Some(Reading {
            effect: vec![
                json!({"op":"SACRIFICE","player":players,"selector":selector,"count":count}),
            ],
            targets: parts.targets,
        });
    }
    (objects.zone == Some("BATTLEFIELD") && !objects.random).then_some(())?;
    let mut list = match objects.selector["op"].as_str() {
        Some("AND") => objects.selector["conditions"].as_array()?.clone(),
        _ => {
            let mut only = objects.selector.clone();
            only.as_object_mut()?.remove("zones");
            vec![only]
        }
    };
    list.retain(|c| c["pred"] != "CONTROLLED_BY" || c["player"] != actor);
    let selector = filter("BATTLEFIELD", list.clone());
    let (count, choice) = match objects.choose {
        Some((min, Some(max))) if min == max => (max, None),
        Some((min, max)) => {
            let most = max.clone().unwrap_or_else(|| {
                let mut own = list.clone();
                own.push(json!({"pred":"CONTROLLED_BY","player":actor}));
                json!({"COUNT":filter("BATTLEFIELD", own)})
            });
            let choice = json!({"chooser":players,"kind":"OBJECTS","min":min,"max":most});
            (most, Some(choice))
        }
        None => {
            let mut own = list.clone();
            own.push(
                json!({"pred":"CONTROLLED_BY","player":{"ref":"BOUND","var":"$effectRecipient"}}),
            );
            (json!({"COUNT":filter("BATTLEFIELD", own)}), None)
        }
    };
    (choice.is_none() || !parts.each).then_some(())?;
    let mut step = json!({"op":"SACRIFICE","player":players,"selector":selector,"count":count});
    if let Some(choice) = choice {
        step["choice"] = choice;
    }
    Some(Reading {
        effect: vec![step],
        targets: parts.targets,
    })
}

impl Parts<'_, '_> {
    /// The end of a movement: "the battlefield tapped", "its owner's hand".
    fn destination(&mut self, text: &str, objects: &Objects) -> Option<Value> {
        let single = !objects.many;
        if let Some(rest) = text.strip_prefix("the battlefield") {
            let mut action = json!({"op":"MOVE","toZone":"BATTLEFIELD"});
            let mut control = self.actor.clone();
            let mut rest = rest.trim_start();
            while !rest.is_empty() {
                let mut step = None;
                for (words, key) in [
                    ("tapped and attacking", "attacking"),
                    ("tapped", "tapped"),
                    ("face down", "faceDown"),
                    ("transformed", "transformed"),
                ] {
                    if let Some(more) = rest.strip_prefix(words) {
                        action[key] = json!(true);
                        if key == "attacking" {
                            action["tapped"] = json!(true);
                        }
                        step = Some(more);
                        break;
                    }
                }
                for (words, who) in [
                    ("under your control", Some(json!({"ref":"CONTROLLER"}))),
                    ("under its owner's control", None),
                    ("under their owners' control", None),
                    ("under their owner's control", None),
                    ("under their control", Some(self.actor.clone())),
                ] {
                    if step.is_none()
                        && let Some(more) = rest.strip_prefix(words)
                    {
                        control = who.unwrap_or(Value::Null);
                        step = Some(more);
                    }
                }
                if step.is_none()
                    && let Some(more) = rest.strip_prefix("with ")
                {
                    let (count, more) = more.split_once(' ')?;
                    let count = match count {
                        "a" | "an" => json!({"LITERAL":1}),
                        _ => number(count)?,
                    };
                    let count = if let Some(more) = more.strip_prefix("additional ") {
                        let _ = more;
                        return None;
                    } else {
                        count
                    };
                    let (kind, more) = more.split_once(" counter")?;
                    let more = more.strip_prefix('s').unwrap_or(more);
                    let more = [" on it", " on them", " on each of them"]
                        .iter()
                        .find_map(|w| more.strip_prefix(w))?;
                    (!kind.contains(' ')).then_some(())?;
                    action["entryCounters"] = json!({kind:count});
                    step = Some(more);
                }
                rest = step?.trim_start();
            }
            if !control.is_null() {
                action["underControlOf"] = control;
            }
            return Some(action);
        }
        let (place, position) = [
            ("the top of ", "TOP"),
            ("top of ", "TOP"),
            ("the bottom of ", "BOTTOM"),
        ]
        .iter()
        .find_map(|(words, position)| Some((text.strip_prefix(words)?, *position)))
        .map_or((text, None), |(rest, position)| (rest, Some(position)));
        let random = place.ends_with(" in a random order");
        let place = [" in any order", " in a random order"]
            .iter()
            .find_map(|w| place.strip_suffix(w))
            .unwrap_or(place);
        let (whose, zone) = zone_of(place)?;
        // Cards go to the zone of their owner whoever it says.
        let own = match whose {
            "its owner's" | "that card's owner's" | "that creature's owner's" => single,
            "their owner's" | "their owners'" | "their" | "your" => true,
            _ => false,
        };
        own.then_some(())?;
        match (zone, position) {
            ("LIBRARY", Some(position)) => {
                let mut action = json!({"op":"MOVE","toZone":zone,"position":position});
                if random {
                    objects.choose.is_none().then_some(())?;
                    action["choice"] = json!({"chooser":{"ref":"CONTROLLER"},"kind":"OBJECTS",
                        "hidden":true,"random":true});
                }
                Some(action)
            }
            ("HAND" | "GRAVEYARD", None) => Some(json!({"op":"MOVE","toZone":zone})),
            _ => None,
        }
    }
}

fn rebound(mut value: Value, from: &str, to: &str) -> Value {
    fn walk(value: &mut Value, from: &str, to: &str) {
        match value {
            Value::String(s) if s == from => *s = to.to_owned(),
            Value::Array(items) => items.iter_mut().for_each(|v| walk(v, from, to)),
            Value::Object(map) => map.values_mut().for_each(|v| walk(v, from, to)),
            _ => {}
        }
    }
    walk(&mut value, from, to);
    value
}

fn swap(value: &mut Value, from: &Value, to: &Value) -> usize {
    if value == from {
        *value = to.clone();
        return 1;
    }
    match value {
        Value::Array(items) => items.iter_mut().map(|v| swap(v, from, to)).sum(),
        Value::Object(map) => map.values_mut().map(|v| swap(v, from, to)).sum(),
        _ => 0,
    }
}

/// Multiplies the one number of an instruction.
fn multiply(step: &mut Value, by: &Value) -> Option<()> {
    let product = |value: &Value| -> Option<Value> {
        let value = match value {
            Value::Number(n) => json!({"LITERAL":n}),
            _ => value.clone(),
        };
        let literal = value.get("LITERAL")?.as_i64()?;
        Some(match literal {
            0 => value,
            1 => by.clone(),
            _ => json!({"MATH":{"op":"MUL","lhs":value,"rhs":by}}),
        })
    };
    let key = match step["op"].as_str()? {
        "DRAW" | "MILL" | "PUT_COUNTERS" | "CREATE_TOKEN" | "CREATE_PREDEFINED_TOKEN" => "count",
        "GAIN_LIFE" | "LOSE_LIFE" | "DEAL_DAMAGE" => "amount",
        "CREATE_CONTINUOUS_EFFECT" => {
            let [only] = step["effects"].as_array_mut()?.as_mut_slice() else {
                return None;
            };
            let change = &mut only["modification"];
            (change["op"] == "MODIFY_PT").then_some(())?;
            for key in ["power", "toughness"] {
                change[key] = match change[key].as_i64()? {
                    0 => json!(0),
                    n => product(&json!({"LITERAL":n}))?,
                };
            }
            return Some(());
        }
        _ => return None,
    };
    let count = if step[key].is_null() {
        one()
    } else {
        step[key].clone()
    };
    step[key] = product(&count)?;
    Some(())
}

/// The places where a part that starts `text` can end, the longest first.
fn ends(text: &str) -> Vec<usize> {
    let mut out = vec![text.len()];
    for (at, _) in text.match_indices([' ', ',']) {
        let next = text[at..].trim_start_matches([' ', ',']);
        if text[at..].starts_with(',') || STOPS.contains(&steps::first_word(next)) {
            out.push(at);
        }
    }
    out.sort_unstable_by(|a, b| b.cmp(a));
    out.dedup();
    out
}

/// The place of a description in a step.
struct Span {
    /// Where the article starts, when there is one that has to fit the noun.
    article: Option<usize>,
    at: usize,
    end: usize,
    many: bool,
    ending: &'static str,
}

impl Span {
    fn fill(&self, text: &str, noun: &str) -> String {
        let plural = if self.many && self.ending.is_empty() {
            "s"
        } else {
            ""
        };
        let start = match self.article {
            Some(at) => format!("{}a ", &text[..at]),
            None => text[..self.at].to_owned(),
        };
        format!("{start}{noun}{plural}{}{}", self.ending, &text[self.end..])
    }
}

/// The descriptions in a step from `from` on.
fn spans(text: &str, from: usize) -> Vec<Span> {
    const LEADS: [&str; 6] = ["target", "each", "a", "an", "another", "all"];
    let mut out = Vec::new();
    let mut at = 0;
    let mut words: Vec<(usize, &str)> = Vec::new();
    for word in text.split(' ') {
        words.push((at, word));
        at += word.len() + 1;
    }
    for (i, &(start, word)) in words.iter().enumerate() {
        // "Creatures you control get ...": a group at the start of a sentence.
        let opens = i == 0 || i == 1 && words[0].1 == "other";
        let (lead, before) = if i == 0 { (0, "all") } else { words[i - 1] };
        if opens
            && (steps::base_verb(word)
                || steps::outcome(text).is_some()
                || [
                    "~", "when", "whenever", "at", "as", "if", "you", "each", "for", "until",
                ]
                .contains(&word)
                || word.starts_with('{'))
        {
            continue;
        }
        let older = i.checked_sub(2).map_or("", |i| words[i].1);
        let counted = |w: &str| !matches!(w, "a" | "an" | "one") && number(w).is_some();
        let leads = LEADS.contains(&before)
            || counted(before)
            || before == "other"
            || before == "of" && older == "number"
            || before == "more" && older == "or";
        if start < from
            || !leads
            || LEADS.contains(&word)
            || word == "other"
            || word == "target"
            || counted(word)
        {
            continue;
        }
        let many = before == "all"
            || counted(before)
            || before == "more"
            || before == "of"
            || before == "target" && (counted(older) || older == "of")
            || before == "other"
                && (older == "all" || counted(older) || i == 1 || !LEADS.contains(&older));
        for end in ends(&text[start..]) {
            let what = &text[start..start + end];
            if what.split(' ').count() < 2
                && matches!(
                    what,
                    "creature"
                        | "creatures"
                        | "card"
                        | "cards"
                        | "spell"
                        | "player"
                        | "opponent"
                        | "permanent"
                        | "land"
                        | "token"
                )
            {
                continue;
            }
            if opens
                && !what
                    .split(' ')
                    .any(|w| w.trim_end_matches(',').ends_with('s'))
            {
                continue;
            }
            if what.contains('"') || what.starts_with("+") {
                continue;
            }
            let has = |w: &str| what.split([' ', ',']).any(|x| x == w);
            let ending = if has("card") {
                " card"
            } else if has("cards") {
                " cards"
            } else if has("spell") {
                " spell"
            } else if has("spells") {
                " spells"
            } else {
                ""
            };
            out.push(Span {
                article: matches!(before, "a" | "an").then_some(lead),
                at: start,
                end: start + end,
                many,
                ending,
            });
        }
    }
    out
}

/// A sentence with a plain ability in the place of the quoted one, and the reading of that one.
fn quote(reader: &Reader<'_>, text: &str) -> Option<(String, Value)> {
    let start = text.find('"')?;
    let end = text.rfind('"').filter(|&end| end > start + 1)?;
    let inner = &text[start + 1..end];
    (!inner.contains('"')).then_some(())?;
    let known = format!("{{t}}: {}.", blank::REST);
    (inner != known).then_some(())?;
    let ability = super::apart(|| (reader.own)(inner))?;
    let ability = serde_json::to_value(ability).ok()?;
    Some((
        format!("{}\"{known}\"{}", &text[..start], &text[end + 1..]),
        ability,
    ))
}

/// Puts an ability in the place of the plain one.
fn grant(value: &mut Value, ability: &Value) -> usize {
    match value {
        Value::Array(items) => items.iter_mut().map(|v| grant(v, ability)).sum(),
        Value::Object(map) => {
            if map.get("cost") == Some(&json!([{"cost":"TAP_SOURCE"}]))
                && map.get("effect").is_some_and(|e| {
                    blank::rests(e) == 1 && e.as_array().is_some_and(|e| e.len() == 1)
                })
            {
                let mut own = ability.clone();
                own["abilityId"] = map["abilityId"].clone();
                match map.get("textSpan") {
                    Some(span) => own["textSpan"] = span.clone(),
                    None => {
                        if let Some(own) = own.as_object_mut() {
                            own.remove("textSpan");
                        }
                    }
                }
                *value = own;
                return 1;
            }
            map.values_mut().map(|v| grant(v, ability)).sum()
        }
        _ => 0,
    }
}

/// A whole line that the grammar reads with blanks for its descriptions.
pub(super) struct Line {
    pub(super) text: String,
    pub(super) ability: Value,
    pub(super) nouns: Vec<(&'static str, Vec<Value>)>,
}

/// Reads a whole line with blanks for the parts in it, whatever kind of ability it is.
pub(super) fn line(whole: &Reader<'_>, frame: &Reader<'_>, text: &str) -> Option<Line> {
    if text.contains('"') {
        let (blanked, ability) = quote(whole, text)?;
        let mut found = whole
            .whole(&blanked)
            .map(|ability| Line {
                text: blanked.clone(),
                ability,
                nouns: Vec::new(),
            })
            .or_else(|| describe(whole, frame, &blanked, 0, 2))?;
        (grant(&mut found.ability, &ability) == 1).then_some(())?;
        return Some(found);
    }
    describe(whole, frame, text, 0, 2).or_else(|| valued(whole, frame, text))
}

/// The part of a line that a part of it can point at.
fn about(text: &str) -> Scope {
    let mut scope = Scope {
        names: 1,
        ..Scope::default()
    };
    let subject = if text.starts_with("~") {
        Some("SELF")
    } else if text.starts_with("enchanted ") {
        Some("ENCHANTED")
    } else if text.starts_with("equipped ") {
        Some("EQUIPPED")
    } else {
        None
    };
    if let Some(name) = subject {
        scope.found.push(Found {
            reference: json!({"ref":name}),
            before: None,
            player: false,
            many: false,
            zone: Some("BATTLEFIELD"),
            words: "creature permanent".into(),
            count: None,
        });
    }
    scope
}

/// An amount or a condition that the grammar doesn't know in a line of another kind.
fn valued(whole: &Reader<'_>, frame: &Reader<'_>, text: &str) -> Option<Line> {
    let list = json!([{"pred":"HAS_SUBTYPE","value":{"name":"Giraffe"}},
        {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]);
    let group = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":list});
    let count = json!({"COUNT":group});
    let has = json!({"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],
        "pred":"HAS_SUBTYPE","value":{"name":"Giraffe"}}});
    let some = json!({"pred":"COMPARE","cmp":"GE","lhs":count,"rhs":{"LITERAL":1}});
    let scope = about(text);
    let read = |blanked: String, from: &[&Value], to: Value| -> Option<Line> {
        let mut ability = whole.whole(&blanked)?;
        let uses: usize = from.iter().map(|from| swap(&mut ability, from, &to)).sum();
        (uses > 0).then_some(Line {
            text: blanked,
            ability,
            nouns: Vec::new(),
        })
    };
    for (words, blanked) in [
        (" equal to ", " equal to the number of giraffes you control"),
        (
            ", where x is ",
            ", where x is the number of giraffes you control",
        ),
    ] {
        if let Some((start, amount)) = text.split_once(words)
            && let Some(value) = Parts::new(frame, &scope).amount(amount)
            && let Some(line) = read(format!("{start}{blanked}"), &[&count], value)
        {
            return Some(line);
        }
    }
    if let Some(at) = text.rfind(" for each ") {
        let after = &text[at + " for each ".len()..];
        for end in ends(after) {
            if let Some(value) = Parts::new(frame, &scope).per(&after[..end])
                && let Some(line) = read(
                    format!(
                        "{} for each giraffe you control{}",
                        &text[..at],
                        &after[end..]
                    ),
                    &[&count],
                    value,
                )
            {
                return Some(line);
            }
        }
    }
    let conditions: [(&str, &str); 4] = [
        ("as long as ", ", "),
        (" as long as ", ""),
        (". activate only if ", ""),
        (" unless ", ""),
    ];
    for (words, close) in conditions {
        let Some(at) = text.find(words) else {
            continue;
        };
        if words == "as long as " && at != 0 {
            continue;
        }
        let after = &text[at + words.len()..];
        let (cond, rest) = if close.is_empty() {
            (after, "")
        } else {
            let Some(end) = after.find(close) else {
                continue;
            };
            after.split_at(end)
        };
        if let Some(value) = Parts::new(frame, &scope).condition(cond)
            && let Some(line) = read(
                format!("{}{words}you control a giraffe{rest}", &text[..at]),
                &[&has, &some],
                value,
            )
        {
            return Some(line);
        }
    }
    None
}

fn describe(
    whole: &Reader<'_>,
    frame: &Reader<'_>,
    text: &str,
    from: usize,
    depth: u8,
) -> Option<Line> {
    let noun = blank::noun(text)?;
    for span in spans(text, from) {
        let blanked = span.fill(text, noun);
        let found = match whole.whole(&blanked) {
            Some(ability) => Some(Line {
                text: blanked,
                ability,
                nouns: Vec::new(),
            }),
            None if depth > 1 => describe(whole, frame, &blanked, span.at + noun.len(), depth - 1),
            None => None,
        };
        let Some(mut found) = found else {
            continue;
        };
        let scope = about(text);
        let mut parts = Parts::new(frame, &scope);
        let what = &text[span.at..span.end];
        if let Some((list, None)) = parts.description(what, span.many)
            && parts.targets.is_empty()
            && blank::describe(&mut found.ability.clone(), noun, &list) > 0
        {
            found.nouns.push((noun, list));
            return Some(found);
        }
    }
    None
}
