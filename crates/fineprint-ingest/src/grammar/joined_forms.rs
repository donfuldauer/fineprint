// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of joined_forms.pest (REQ-ING-005, REQ-DSL-013): a second sentence about an object
//! that the first one or the trigger event names. A sentence whose antecedent isn't certain keeps
//! the whole line as residue.

use super::{
    selection,
    semantic::{Core, Rule, Targets},
    trigger,
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// The designation that asks for the object as it is or, once it has gone, as it last existed.
const LAST_KNOWN: &str = "LAST_KNOWN";

/// CR 201.5c. The name of a pair takes a plural verb ("A and B attack"), but the text means one
/// object. The rest of the grammar reads the singular.
pub(super) fn one_source(text: String) -> String {
    const VERBS: [&str; 9] = [
        "attack",
        "enter",
        "block",
        "deal",
        "become",
        "leave",
        "die",
        "mutate",
        "transform",
    ];
    let Some((when, rest)) = text.split_once(" ~ ") else {
        return text;
    };
    if !matches!(when, "when" | "whenever") {
        return text;
    }
    let (head, body) = rest.split_once(", ").unwrap_or((rest, ""));
    let words: Vec<_> = head.split(' ').collect();
    if !words.first().is_some_and(|verb| VERBS.contains(verb)) {
        return text;
    }
    let mut verb = true;
    let mut out = Vec::new();
    for word in words {
        out.push(if verb && VERBS.contains(&word) {
            format!("{word}s")
        } else {
            word.to_owned()
        });
        verb = matches!(word, "or" | "and");
    }
    format!("{when} ~ {}, {body}", out.join(" "))
}

/// Plural nouns that a count can name, for "the number of [nouns]" and "for each [noun]".
const COUNTED: [&str; 12] = [
    "creatures",
    "artifacts",
    "enchantments",
    "lands",
    "permanents",
    "cards",
    "opponents",
    "tokens",
    "counters",
    "vehicles",
    "spells",
    "colors",
];

/// "For each [noun] ..." for "the number of [nouns] ...". Only the head noun changes.
fn each_of(group: &str) -> Option<String> {
    let mut words: Vec<_> = group.split(' ').map(str::to_owned).collect();
    let head = words
        .iter()
        .position(|word| COUNTED.contains(&word.as_str()))?;
    if words[..head]
        .iter()
        .any(|w| matches!(w.as_str(), "and" | "or" | "and/or"))
    {
        return None;
    }
    words[head].pop();
    Some(words.join(" "))
}

/// Other words for the same instruction or event, for a line that wasn't read.
pub(super) fn same_words(text: &str) -> String {
    let mut line = text
        .replace(
            " and at least one other creature attack,",
            " and at least 1 other creatures attack,",
        )
        .replace(
            " for the first time during each of your turns,",
            " for the first time each turn during your turn,",
        )
        .replace(
            " sacrifice a creature other than ~",
            " sacrifice another creature",
        )
        .replace(
            " sacrifice an artifact other than ~",
            " sacrifice another artifact",
        );
    // "Put X +1/+1 counters on it, where X is the number of lands" puts one for each land.
    for (before, middle) in [
        ("put x +1/+1 counters on ", ", where x is the number of "),
        (
            "put a number of +1/+1 counters on ",
            " equal to the number of ",
        ),
    ] {
        if let Some((head, rest)) = line.split_once(before)
            && let Some((object, group)) = rest.split_once(middle)
            && !object.contains(['.', ','])
            && !head.ends_with("may ")
        {
            let end = group
                .find(". ")
                .unwrap_or(group.trim_end_matches('.').len());
            if let Some(each) = each_of(&group[..end]) {
                line = format!(
                    "{head}put a +1/+1 counter on {object} for each {each}{}",
                    &group[end..]
                );
            }
        }
    }
    line
}

/// Instructions that name no object, so that a later "it" still means the subject of the event.
fn names_no_object(sentence: &str) -> bool {
    let amount = |s: &str| s.parse::<u32>().is_ok() || super::semantic::quantity(s).is_some();
    let sentence = sentence.strip_prefix("you ").unwrap_or(sentence);
    sentence.split(" and ").all(|part| {
        let part = part.strip_prefix("you ").unwrap_or(part);
        let part = part.strip_prefix("each opponent ").unwrap_or(part);
        let words: Vec<_> = part.split(' ').collect();
        match words.as_slice() {
            ["gain" | "lose" | "gains" | "loses", n, "life"] => amount(n),
            ["draw", n, "card" | "cards"] => amount(n),
            ["scry" | "surveil", n] => amount(n),
            _ => false,
        }
    })
}

/// CR 608.2c. "[Event], you gain 1 life. If it's a Bear, ...": the first sentence names no object,
/// so "it" is the subject of the event. This gives that subject its longer name.
pub(super) fn event_pronouns(text: &str) -> Option<String> {
    let (header, body) = text.split_once(", ")?;
    let event = header
        .strip_prefix("whenever ")
        .or_else(|| header.strip_prefix("when "))?;
    let own = event.starts_with("~ ") && !event.contains(" or another ");
    let single = ["a ", "an ", "another "]
        .iter()
        .any(|article| event.starts_with(article))
        && [" enters", " dies", " attacks", " leaves the battlefield"]
            .iter()
            .any(|verb| event.contains(verb));
    // A second object of the event would be a rival antecedent.
    if !(own || single)
        || event.contains(" damage ")
        || event.contains(" by ")
        || event.contains(" with it ")
    {
        return None;
    }
    let mut cut = 0;
    while let Some(at) = body[cut..].find(". ") {
        if !names_no_object(&body[cut..cut + at]) {
            break;
        }
        cut += at + 2;
    }
    let rest = &body[cut..];
    if cut == 0 || rest.starts_with("if you do") || rest.starts_with("when you do") {
        return None;
    }
    if rest.contains("target ") || rest.contains("token") || !own && rest.contains('~') {
        return None;
    }
    let (name, whose) = if own {
        ("~", "~'s ")
    } else {
        ("that permanent", "that creature's ")
    };
    let mut line = format!(" {rest}");
    for (word, to) in [
        (" it's ", format!(" {name} is ")),
        (" its power", format!(" {whose}power")),
        (" its toughness", format!(" {whose}toughness")),
        (" it ", format!(" {name} ")),
        (" it.", format!(" {name}.")),
        (" it,", format!(" {name},")),
    ] {
        line = line.replace(word, &to);
    }
    (line[1..] != *rest).then(|| format!("{header}, {}{}", &body[..cut], &line[1..]))
}

/// Whether `rule` is one of the joined instructions of joined_forms.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::duty_single | Rule::duty_each | Rule::optional_reflexive
    )
}

/// A condition on the player of the trigger event ("they control a Bear"), read like the same
/// intervening condition (CR 603.2).
pub(super) fn seat_condition(text: &str) -> Option<Value> {
    let (_, fact) = ["that player ", "the player ", "they "]
        .iter()
        .find_map(|who| Some((who, text.strip_prefix(who)?)))?;
    let (verb, rest) = fact.split_once(' ')?;
    let verb = match verb {
        "control" | "controls" => "controls",
        "have" | "has" => "has",
        _ => return None,
    };
    let line = format!("that player {verb} {rest}");
    if let Some(test) = Core::parse(Rule::event_player_test, &line)
        .ok()
        .and_then(|mut p| p.next())
        && test.as_str() == line
    {
        return trigger::event_player_condition(test);
    }
    // "[Number] or more [objects]".
    let objects = rest;
    if verb != "controls" {
        return None;
    }
    let (n, noun) = objects.split_once(" or more ")?;
    let mut group = selection::filter(noun, false)?;
    group.as_object_mut()?.remove("zones");
    trigger::compare(
        json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[group,selection::controlled("THAT_PLAYER")]}}),
        &format!("{n} or more"),
    )
}

/// "They lose 2 life" about the player of the event, in the words of the other rules.
fn seated(text: &str) -> String {
    let mut line = format!(" {text}");
    for (plural, singular) in [
        ("lose", "loses"),
        ("discard", "discards"),
        ("draw", "draws"),
        ("gain", "gains"),
        ("sacrifice", "sacrifices"),
        ("mill", "mills"),
    ] {
        line = line.replace(
            &format!(" they {plural} "),
            &format!(" that player {singular} "),
        );
    }
    line[1..].to_owned()
}

impl Targets {
    /// The instructions of joined_forms.pest.
    pub(super) fn joined_sentence(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let rule = pair.as_rule();
        let everyone = pair.as_str().starts_with("each player ");
        let other = if everyone {
            "opponent who can't"
        } else {
            "player who can't"
        };
        if rule == Rule::duty_each && pair.as_str().contains(other) {
            return None;
        }
        let mut parts = pair.into_inner();
        if rule == Rule::optional_reflexive {
            // CR 118.12, 603.12. The player pays or not. A payment makes a new ability trigger.
            if self.sacrificed.is_some() {
                return None;
            }
            let payment = parts.next()?;
            let cost = self.resolution_costs(payment)?;
            let mut nested = Targets {
                event: self.event,
                event_self: self.event_self,
                ..Targets::default()
            };
            let body = parts.nth(1)?;
            if [
                " that card",
                "those cards",
                "that creature",
                "exiled card",
                " it",
            ]
            .iter()
            .any(|named| body.as_str().contains(named))
            {
                return None;
            }
            let effect = nested.sequence(vocab, body)?;
            let mut step = json!({"op":"REFLEXIVE_TRIGGER","payment":cost,"effect":effect});
            if !nested.slots.is_empty() {
                step["targets"] = Value::Array(nested.slots);
            }
            return Some(step);
        }
        let payer = if rule == Rule::duty_single {
            match parts.next()?.as_str() {
                "that player" => json!({"ref":"THAT_PLAYER"}),
                _ => json!({"ref":"DEFENDING_PLAYER"}),
            }
        } else {
            json!({"ref":"BOUND","var":"$dutiful"})
        };
        if rule == Rule::duty_single
            && (!self.event || self.recent_player.is_some() || self.declared_player.is_some())
        {
            return None;
        }
        let verb = parts
            .next()?
            .as_str()
            .trim_end()
            .strip_suffix('s')?
            .to_owned();
        let price = format!("{verb} {}", parts.next()?.as_str());
        let parsed = Core::parse(Rule::resolution_payment, &price).ok()?.next()?;
        if parsed.as_str() != price || price.contains("~") || price.contains("your ") {
            return None;
        }
        let cost = self.resolution_costs(parsed)?;
        // CR 609.3. A player who can do only a part does that part, which one payment can't say.
        let [item] = cost.as_slice() else {
            return None;
        };
        if item["count"]["LITERAL"] != 1 {
            return None;
        }
        let mut positive = false;
        let mut tail = parts.next()?;
        if tail.as_rule() == Rule::duty_outcome {
            positive = tail.as_str() != " can't, ";
            tail = parts.next()?;
        }
        let text = if tail.as_rule() == Rule::duty_loss {
            format!("that player {}", tail.as_str())
        } else if rule == Rule::duty_single {
            seated(tail.as_str())
        } else {
            tail.as_str().to_owned()
        };
        if payer["ref"] == "DEFENDING_PLAYER" && text.contains("that player") {
            return None;
        }
        let consequence = Core::parse(Rule::consequence, &text).ok()?.next()?;
        if consequence.as_str() != text {
            return None;
        }
        let mut nested = Targets {
            event: self.event,
            event_self: self.event_self,
            event_dies: self.event_dies,
            departure: self.departure,
            declared_player: (rule == Rule::duty_each && tail.as_rule() == Rule::duty_loss)
                .then(|| payer.clone()),
            ..Targets::default()
        };
        let effect = nested.sequence(vocab, consequence)?;
        if !nested.slots.is_empty() {
            return None;
        }
        let mut step = json!({"op":"UNLESS","payer":payer,"cost":cost,"body":[],"mandatory":true});
        step[if positive { "ifPaid" } else { "body" }] = json!(effect);
        if rule == Rule::duty_each {
            let who = if everyone {
                json!({"players":"ALL_PLAYERS"})
            } else {
                json!({"ref":"EACH_OPPONENT"})
            };
            step = json!({"op":"FOR_EACH","iterator":who,"bind":"$dutiful","body":[step]});
        }
        Some(step)
    }

    /// The single object that `name` means in a condition about its present or last state.
    fn former_object(&mut self, name: &str) -> Option<Value> {
        if self.declared_object.is_some() || self.sacrificed.is_some() {
            return None;
        }
        if let Some(slot) = self.recent_object {
            let target = self.slots.get(slot)?;
            if target["max"] != 1 {
                return None;
            }
            // CR 608.2h. The object that the instruction moved is the one that was announced.
            return match name {
                "it" if target["selector"]["zones"] == json!(["BATTLEFIELD"]) => {
                    Some(json!({"ref":"TARGET","slot":slot}))
                }
                "it" => None,
                _ => self.prior_relation(name.strip_prefix("that ")?),
            };
        }
        // "It" in the past tense is the object whose departure triggered the ability.
        if !self.event
            || self.recent_group.is_some()
            || self.recent_permanent.is_some_and(|noun| noun != "SELF")
        {
            return None;
        }
        if name == "it" && self.departure {
            return Some(json!({"ref":"SELF"}));
        }
        (name != "it" || self.event_dies).then(|| json!({"ref":"BOUND","var":"$triggerSubject"}))
    }

    /// CR 608.2h. A condition on an object that may have changed zones since: it reads the object
    /// as it is, or as it last existed.
    pub(super) fn former_condition(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let test = pair.into_inner().next()?;
        let text = test.as_str();
        let mut parts = test.clone().into_inner();
        if test.as_rule() == Rule::former_stat {
            let mut part = parts.next()?;
            let mut name = "it";
            if part.as_rule() == Rule::former_object {
                name = part.as_str();
                part = parts.next()?;
            }
            let mut subject = self.former_object(name)?;
            subject["attr"] = json!(part.as_str().replace(' ', "_").to_ascii_uppercase());
            let (_, amount) = text.split_once(" was ")?;
            let amount = amount
                .replace(" or greater", " or more")
                .replace("greater than ", "more than ");
            return trigger::compare(json!({"ATTR":subject}), &amount);
        }
        let first = parts.next()?;
        let (name, state) = if test.as_rule() == Rule::former_control {
            let player = if first.as_str().starts_with("you ") {
                "CONTROLLER"
            } else {
                "EACH_OPPONENT"
            };
            (parts.next()?.as_str(), selection::controlled(player))
        } else {
            let quality = parts.next()?;
            let state = match quality.as_str() {
                // CR 603.10a. What was attached is a live link that the last view doesn't have.
                "equipped" | "enchanted" | "modified" => return None,
                "dealt damage this turn" => json!({"pred":"DAMAGE_THIS_TURN","role":"RECEIVED"}),
                state => trigger::permanent_state(state)?,
            };
            (first.as_str(), state)
        };
        let mut subject = self.former_object(name)?;
        subject["pred"] = json!("SAME_AS");
        let state = if text.contains(" wasn't ") {
            json!({"op":"NOT","condition":state})
        } else {
            state
        };
        Some(
            json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[subject,{"pred":"HAS_DESIGNATION","kind":LAST_KNOWN},state]}},
            "rhs":{"LITERAL":1}}),
        )
    }
}
