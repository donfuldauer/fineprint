// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of joined_forms.pest (REQ-ING-005, REQ-DSL-013): a second sentence about an object
//! that the first one or the trigger event names. A sentence whose antecedent isn't certain keeps
//! the whole line as residue.

use super::{
    selection,
    semantic::{Rule, Targets},
    trigger,
};
use pest::iterators::Pair;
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

impl Targets {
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
