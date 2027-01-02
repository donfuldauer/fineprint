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
    // CR 603.6. The source is on the battlefield, so its own spell is never the one cast.
    if !line.contains("command zone") {
        for (article, first) in [("an", "aeiou"), ("a", "")] {
            if let Some(rest) = line.strip_prefix("whenever you cast another ")
                && (first.is_empty() || rest.starts_with(|c| first.contains(c)))
            {
                line = format!("whenever you cast {article} {rest}");
            }
        }
    }
    if let Some((head, rest)) = line.split_once("if you have fewer than ")
        && let Some((full, rest)) = rest.split_once(" cards in hand, draw cards equal to ")
        && let Some(rest) = rest.strip_prefix("the difference")
        && super::semantic::quantity(full).is_some()
    {
        line = format!(
            "{head}if you have fewer than {full} cards in hand, draw cards equal to {full} \
             minus the number of cards in your hand{rest}"
        );
    }
    // CR 702.33. Whether a spell was kicked is settled when it's cast.
    for test in ["that spell was kicked", "it was kicked"] {
        line = line.replace(
            &format!("whenever you cast a spell, if {test}, "),
            "whenever you cast a kicked spell, ",
        );
    }
    if let Some(rest) = line.strip_prefix("whenever a player kicks a spell, ") {
        line = format!("whenever a player casts a kicked spell, {rest}");
    }
    line = line.replace(
        ", if you have a card in hand,",
        ", if you have one or more cards in hand,",
    );
    let alone = |event: &str| event.starts_with("whenever ~ ") && !event.contains(" a");
    if let Some((event, rest)) = line.split_once(", if it doesn't have ")
        && (alone(event) || event == "whenever ~ attacks")
    {
        line = format!("{event}, if ~ doesn't have {rest}");
    }
    if let Some((event, rest)) = line.split_once(", if it's ")
        && (alone(event) || event == "whenever ~ attacks")
        && [
            "renowned,",
            "suspected,",
            "monstrous,",
            "enchanted or equipped,",
        ]
        .iter()
        .any(|state| rest.starts_with(state))
    {
        line = format!("{event}, if ~ is {rest}");
    }
    line = event_people(&line).unwrap_or(line);
    line = attached_again(&line).unwrap_or(line);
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
            // CR 107.3i. A later sentence with the same X keeps the definition.
            && !group.split([' ', ',', '.']).any(|word| word == "x")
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

/// CR 608.2c. "Whenever an opponent draws a card, they lose 2 life": "they" is the one player of
/// the event, or its group of attackers.
fn event_people(line: &str) -> Option<String> {
    let (header, mut body) = line.split_once(", ")?;
    let event = header
        .strip_prefix("whenever ")
        .or_else(|| header.strip_prefix("when "))
        .unwrap_or(header);
    if event.starts_with("one or more ")
        && event.contains("creatures ")
        && event.ends_with(" attack")
        && let Some(rest) = body.strip_prefix("they ")
    {
        return Some(format!("{header}, those creatures {rest}"));
    }
    let acts = [
        "a player ",
        "an opponent ",
        "another player ",
        "enchanted player ",
    ]
    .iter()
    .any(|who| event.starts_with(who));
    let struck = event.starts_with("~ deals ")
        && (event.ends_with(" to a player") || event.ends_with(" to an opponent"));
    let turn = header.starts_with("at the beginning of each ")
        && (header.contains(" player's ") || header.contains(" opponent's "));
    if !(acts || struck || turn) || event.contains("creatures") || event.contains("one or more") {
        return None;
    }
    let mut test = "";
    if body.starts_with("if that player ") {
        let end = body.find(", ")? + 2;
        (test, body) = body.split_at(end);
    }
    let (verb, rest) = body.strip_prefix("they ")?.split_once(' ')?;
    let known = [
        "lose",
        "gain",
        "get",
        "draw",
        "create",
        "discard",
        "sacrifice",
        "mill",
    ];
    known
        .contains(&verb)
        .then(|| format!("{header}, {test}that player {verb}s {rest}"))
}

/// "At the beginning of the upkeep of enchanted creature's controller, put a counter on that
/// creature": the only creature named so far is the enchanted one.
fn attached_again(line: &str) -> Option<String> {
    let (header, body) = line.split_once(", ")?;
    let (test, body) = if body.starts_with("if enchanted ") {
        body.split_at(body.find(", ")? + 2)
    } else {
        ("", body)
    };
    let named = if test.is_empty() { header } else { test };
    let noun = ["creature", "artifact", "land", "permanent", "enchantment"]
        .into_iter()
        .find(|noun| named.contains(&format!("enchanted {noun}")))?;
    let turn = header.starts_with("at the beginning of the ")
        && header.ends_with(&format!(" of enchanted {noun}'s controller"));
    if !(turn && test.is_empty() || header == "when ~ enters" && !test.is_empty())
        || body.contains(&format!("a {noun}"))
        || body.contains(&format!("target {noun}"))
    {
        return None;
    }
    let that = format!("that {noun}");
    body.contains(&that).then(|| {
        format!(
            "{header}, {test}{}",
            body.replace(&that, &format!("enchanted {noun}"))
        )
    })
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

/// Words that bring another object into a sentence, after which "it" could mean that one.
const RIVALS: [&str; 20] = [
    "a",
    "an",
    "another",
    "target",
    "each",
    "all",
    "that",
    "those",
    "token",
    "tokens",
    "choose",
    "any",
    "of",
    "one",
    "up",
    "the",
    "enchanted",
    "equipped",
    "manifest",
    "cloak",
];

/// CR 608.2c. "[Event], you gain 1 life. If it's a Bear, ...": nothing before "it" names another
/// object, so "it" is the subject of the event. This gives that subject its longer name.
pub(super) fn event_pronouns(text: &str) -> Option<String> {
    let (header, body) = text.split_once(", ")?;
    let event = header
        .strip_prefix("whenever ")
        .or_else(|| header.strip_prefix("when "))
        .or_else(|| header.strip_prefix("at "))?;
    let state = event.starts_with("there are ") && event.ends_with(" on ~");
    let phase = header.starts_with("at the beginning of ") && body.starts_with("if ~ ");
    let own = (event.starts_with("~ ") || state || phase) && !event.contains(" or another ");
    let single = ["a ", "an ", "another "]
        .iter()
        .any(|article| event.starts_with(article))
        && [" enters", " dies", " attacks", " leaves the battlefield"]
            .iter()
            .any(|verb| event.contains(verb));
    // A second object of the event would be a rival antecedent.
    if !(own || single)
        || event.contains(" by ")
        || !own && event.contains(" damage ")
        || own
            && ["creature", "permanent", "spell", "card", "land", "artifact"]
                .iter()
                .any(|noun| event.contains(noun))
        || event.contains(" with it ")
    {
        return None;
    }
    let mut cut = 0;
    // An intervening "if" about the source or a player names no new object for "it".
    if own && body.starts_with("if ") {
        let end = body.find(", ")?;
        if body[..end].contains("equipped ") || body[..end].contains("enchanted ") {
            return None;
        }
        // "If you control an artifact, it ..." names a second object.
        let objects = [
            " control",
            "creature",
            "permanent",
            "artifact",
            "enchantment",
            "land",
            "spell",
        ];
        if !body.starts_with("if ~ ") && objects.iter().any(|noun| body[..end].contains(noun)) {
            return None;
        }
        cut = end + 2;
    }
    while let Some(at) = body[cut..].find(". ") {
        if !names_no_object(&body[cut..cut + at]) {
            break;
        }
        cut += at + 2;
    }
    let rest = &body[cut..];
    if cut == 0 && !own {
        return None;
    }
    let (name, whose) = if own {
        ("~", "~'s")
    } else {
        ("that permanent", "that creature's")
    };
    let words: Vec<_> = rest.split(' ').collect();
    let mut out: Vec<String> = Vec::new();
    let mut clear = true;
    for (i, printed) in words.iter().enumerate() {
        let word = printed.trim_end_matches(['.', ',']);
        let stop = &printed[word.len()..];
        let next = words.get(i + 1).copied().unwrap_or_default();
        let after = words.get(i + 2).copied().unwrap_or_default();
        // Counters and drawn cards aren't objects that "it" could mean.
        let thing = next.trim_end_matches(['.', ',']);
        let counter = after.trim_end_matches(['.', ',']) == "counter" || thing == "counter";
        if clear
            && (RIVALS.contains(&word) || !own && word == "~")
            && !(matches!(word, "a" | "an") && (counter || matches!(thing, "card" | "player")))
            && !(word == "one" && counter)
            && !(word == "the" && matches!(thing, "battlefield" | "monarch" | "initiative"))
        {
            // "If it's a Bear" and "each opponent" name nothing new either.
            let test = matches!(word, "a" | "an")
                && out
                    .last()
                    .is_some_and(|w| w == "was" || w == "is" || w.ends_with(" is"));
            clear = test || word == "each" && matches!(thing, "opponent" | "player");
        }
        out.push(match (word, clear) {
            ("it", true) => format!("{name}{stop}"),
            ("it's", true) => format!("{name} is{stop}"),
            ("its", true)
                if matches!(thing, "power" | "toughness")
                    || own && thing == "owner's"
                    || thing == "mana" =>
            {
                format!("{whose}{stop}")
            }
            _ => (*printed).to_owned(),
        });
    }
    let line = out.join(" ");
    (line != rest).then(|| format!("{header}, {}{line}", &body[..cut]))
}

/// Whether `rule` is one of the conditions of joined_forms.pest.
pub(super) fn is_condition(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::source_state_test
            | Rule::few_counters_test
            | Rule::devotion_test
            | Rule::greatest_test
            | Rule::own_record_test
            | Rule::typed_death_test
            | Rule::cast_value_test
    )
}

/// The first part of `pair` with `rule`.
fn part<'i>(pair: &Pair<'i, Rule>, rule: Rule) -> Option<Pair<'i, Rule>> {
    pair.clone().into_inner().find(|p| p.as_rule() == rule)
}

/// A condition of joined_forms.pest.
pub(super) fn condition(test: &Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    match test.as_rule() {
        // CR 608.2h. A source that has left is judged as it last was.
        Rule::source_state_test => {
            let own = |state: &str| {
                let mut kind = selection::filter(&format!("{state} permanent"), false)?;
                kind.as_object_mut()?.remove("zones");
                Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],
                    "op":"AND","conditions":[{"pred":"SAME_AS","ref":"SELF"},
                        {"pred":"HAS_DESIGNATION","kind":LAST_KNOWN},kind]}},"rhs":{"LITERAL":1}}),
                )
            };
            if let Some(word) = text.strip_prefix("~ doesn't have ") {
                let word = super::statics::keyword(word);
                return Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],
                    "op":"AND","conditions":[{"pred":"SAME_AS","ref":"SELF"},
                        {"pred":"HAS_DESIGNATION","kind":LAST_KNOWN},
                        {"op":"NOT","condition":{"pred":"HAS_KEYWORD","keyword":word}}]}},
                    "rhs":{"LITERAL":1}}),
                );
            }
            match text.strip_prefix("~ is ")?.split_once(" or ") {
                Some((one, other)) => Some(json!({"op":"OR","conditions":[own(one)?,own(other)?]})),
                None => own(text.strip_prefix("~ is ")?),
            }
        }
        Rule::few_counters_test => {
            let limit = super::semantic::quantity(part(test, Rule::number)?.as_str())?;
            Some(json!({"pred":"COMPARE","cmp":"LT",
                "lhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":part(test, Rule::kind)?.as_str()}}},
                "rhs":{"LITERAL":limit}}))
        }
        // CR 700.5.
        Rule::devotion_test => {
            let limit = super::semantic::quantity(part(test, Rule::number)?.as_str())?;
            let value = part(test, Rule::devotion_value)?;
            let value = Core::parse(Rule::stat_value, value.as_str()).ok()?.next()?;
            Some(
                json!({"pred":"COMPARE","cmp":"GE","lhs":super::statics::stat_value(value)?,
                "rhs":{"LITERAL":limit}}),
            )
        }
        // CR 208.1, 202.3. Nothing of the kind has a greater number than one that you control.
        Rule::greatest_test => {
            let noun = part(test, Rule::permanent)?.as_str().to_owned();
            if text.contains(" among ") && !text.ends_with(&format!(" {noun}s on the battlefield"))
            {
                return None;
            }
            let stat = part(test, Rule::greatest_stat)?.as_str().to_owned();
            if text.contains(" or tied ") && !text.ends_with(&format!(" the greatest {stat}")) {
                return None;
            }
            let stat = stat.replace(' ', "_").to_ascii_uppercase();
            let mine = selection::filter(&format!("{noun} you control"), false)?;
            let all = selection::filter(&noun, false)?;
            let most =
                |group: &Value| json!({"AGGREGATE":{"op":"MAX","attr":stat,"selector":group}});
            Some(json!({"op":"AND","conditions":[
                {"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":mine},"rhs":{"LITERAL":1}},
                {"pred":"COMPARE","cmp":"GE","lhs":most(&mine),"rhs":most(&all)}]}))
        }
        // CR 608.2h. The record belongs to the source, also once it has gone.
        Rule::own_record_test => {
            let role = if text.contains(" was dealt ") {
                json!({"pred":"DAMAGE_THIS_TURN","role":"RECEIVED"})
            } else if text.contains(" to an opponent ") {
                json!({"pred":"DAMAGE_THIS_TURN","role":"DEALT_TO_OPPONENT"})
            } else if text.contains(" combat damage to a player ") {
                json!({"pred":"DAMAGE_THIS_TURN","role":"DEALT_TO_PLAYER","combat":true})
            } else {
                json!({"pred":"DAMAGE_THIS_TURN","role":"DEALT"})
            };
            Some(
                json!({"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
                "conditions":[{"pred":"SAME_AS","ref":"SELF"},
                    {"pred":"HAS_DESIGNATION","kind":LAST_KNOWN},role]}},"rhs":{"LITERAL":1}}),
            )
        }
        Rule::typed_death_test => {
            let noun = part(test, Rule::qualified)?.as_str().to_owned();
            let mut group = selection::filter(&noun, text.starts_with("another "))?;
            group.as_object_mut()?.remove("zones");
            if text.contains(" under your control ") {
                group =
                    json!({"op":"AND","conditions":[group,selection::controlled("CONTROLLER")]});
            }
            let amount = part(test, Rule::number).map_or_else(
                || "one or more".to_owned(),
                |n| format!("{} or more", n.as_str()),
            );
            trigger::compare(
                json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":group}}}),
                &amount,
            )
        }
        Rule::cast_value_test => {
            let n = super::semantic::literal(part(test, Rule::number)?)?;
            let cmp = if text.contains(" or greater ") {
                "GE"
            } else {
                "LE"
            };
            trigger::compare(
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"},
                    "where":{"pred":"MANA_VALUE","cmp":cmp,"value":n}}}}),
                "one or more",
            )
        }
        _ => None,
    }
}

/// A group that "for each" counts.
pub(super) fn counted(group: &Pair<'_, Rule>) -> Option<Value> {
    let text = group.as_str();
    let noun = part(group, Rule::qualified)?;
    match group.as_rule() {
        // CR 700.4, 608.2h. What died is judged as it last existed.
        Rule::died_group => {
            // The record holds what died, so an artifact that was no creature isn't in it.
            if text.contains(" put into ") && !noun.as_str().contains("creature") {
                return None;
            }
            let mut dead = selection::filter(noun.as_str(), false)?;
            dead.as_object_mut()?.remove("zones");
            let whose = if text.contains(" your graveyard ") {
                Some(json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}))
            } else {
                (text.contains(" your control ") || text.contains(" you controlled "))
                    .then(|| selection::controlled("CONTROLLER"))
            };
            if let Some(whose) = whose {
                dead = json!({"op":"AND","conditions":[dead,whose]});
            }
            Some(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":dead}}}))
        }
        Rule::varied_group => {
            let stat = part(group, Rule::greatest_stat)?.as_str().replace(' ', "_");
            Some(json!({"DISTINCT":{"attr":stat.to_ascii_uppercase(),
                "selector":selection::filter(&format!("{} you control", noun.as_str()), false)?}}))
        }
        _ => None,
    }
}

/// Whether `rule` is one of the joined instructions of joined_forms.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::duty_single | Rule::duty_each | Rule::optional_reflexive | Rule::chosen_return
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
    /// "That player returns a land they control to its owner's hand."
    fn chosen_return(&self, pair: &Pair<'_, Rule>) -> Option<Value> {
        let who = match part(pair, Rule::duty_actor) {
            None => "CONTROLLER",
            Some(_) if self.recent_player.is_some() || self.declared_player.is_some() => {
                return None;
            }
            Some(actor) if actor.as_str() == "that player" => {
                self.event.then_some("THAT_PLAYER")?
            }
            Some(_) => "DEFENDING_PLAYER",
        };
        let noun = part(pair, Rule::qualified)?;
        let count = part(pair, Rule::return_count)?;
        let count = count.as_str();
        let (least, most) = match count.strip_prefix("up to ") {
            Some(most) => (0, super::semantic::quantity(most)?),
            None if matches!(count, "a" | "an") => (1, 1),
            None => {
                let n = super::semantic::quantity(count)?;
                (n, n)
            }
        };
        let mut objects = selection::filter(noun.as_str(), false)?;
        objects.as_object_mut()?.remove("zones");
        Some(json!({"op":"MOVE","toZone":"HAND",
            "objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[objects,selection::controlled(who)]},
            "choice":{"chooser":{"ref":who},"kind":"OBJECTS",
                "min":{"LITERAL":least},"max":{"LITERAL":most}}}))
    }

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
        if rule == Rule::chosen_return {
            return self.chosen_return(&pair);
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
