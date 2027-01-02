// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The amounts of quantity_forms.pest (REQ-ING-005, REQ-DSL-013). Every clause that counts
//! something can use them. A word that an amount can't express keeps the whole line as residue.

use super::{
    amounts::bind_x,
    selection,
    semantic::{Core, Rule, Targets, literal, quantity},
};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// Stands for "where X is" in a line that this module reads. No printed line contains it.
const MARK: &str = " § ";
/// The words that define X.
const WHERE: &str = ", where x is ";
/// The variable of the cards that a player reveals to count them.
const SHOWN: &str = "$revealed";
/// The size of an artifact that becomes a creature.
const SIZED: &str =
    " becomes an artifact creature with power and toughness each equal to its mana value ";
/// Words of objects whose attribute can also be printed after it ("the power of that creature").
const OWNERS: [&str; 10] = [
    "that creature",
    "that permanent",
    "that card",
    "that spell",
    "the sacrificed creature",
    "the sacrificed artifact",
    "the sacrificed permanent",
    "the discarded card",
    "the exiled card",
    "~",
];

/// The same line with an equivalent wording of its amounts.
fn reworded(text: &str) -> String {
    let mut line = singular(text).unwrap_or_else(|| text.to_owned());
    for stat in ["power", "toughness", "mana value"] {
        for owner in OWNERS {
            line = line.replace(
                &format!("the {stat} of {owner}"),
                &format!("{owner}'s {stat}"),
            );
        }
        // CR 115.1. "Equal to the power of target creature you control".
        let prefix = format!("the {stat} of target ");
        if let Some((before, rest)) = line.split_once(&prefix) {
            let end = rest.find([',', '.']).unwrap_or(rest.len());
            let (noun, after) = rest.split_at(end);
            line = format!("{before}target {noun}'s {stat}{after}");
        }
    }
    for word in ["leader", "commander"] {
        line = line.replace(
            &format!("you've cast a {word} from the command zone"),
            &format!("you've cast your {word} from the command zone"),
        );
    }
    // A player is the only other word that "its" could mean here.
    if let Some((event, action)) = line
        .split_once("when ~ dies, ")
        .filter(|(b, _)| b.is_empty())
        && let Some((who, rest)) = action.split_once(" life equal to its ")
        && let Some((who, verb)) = who.rsplit_once(' ')
        && matches!(verb, "loses" | "lose" | "gains" | "gain")
        && matches!(
            who,
            "you" | "target player" | "target opponent" | "each opponent" | "each player"
        )
    {
        line = format!("{event}when ~ dies, {who} {verb} life equal to ~'s {rest}");
    }
    // CR 611.2a. The duration can stand before or after its effect.
    if let Some((before, rest)) = line.split_once(SIZED)
        && let Some((duration, after)) = rest.split_once('.')
        && ["until end of turn", "until your next upkeep"].contains(&duration)
    {
        let start = before.rfind(": ").map_or(0, |at| at + 2);
        let (cost, subject) = before.split_at(start);
        line = format!("{cost}{duration}, {subject}{}.{after}", SIZED.trim_end());
    }
    difference(&line).unwrap_or(line)
}

/// "If you have fewer than five cards in hand, draw cards equal to the difference."
fn difference(line: &str) -> Option<String> {
    const DRAW: &str = " cards in hand, draw cards equal to the difference";
    let (before, rest) = line.split_once(DRAW)?;
    let (_, n) = before.rsplit_once("if you have fewer than ")?;
    if n.contains(' ') || rest.contains("the difference") {
        return None;
    }
    quantity(n)?;
    Some(format!(
        "{before} cards in hand, draw cards equal to {n} minus the number of cards in your hand{rest}"
    ))
}

/// CR 201.5c. The name of a pair takes a plural verb ("When ~ enter, ..."). It names one object.
pub(super) fn singular(text: &str) -> Option<String> {
    ["enter", "attack", "block", "die", "deal combat damage"]
        .iter()
        .find_map(|verb| {
            let (word, object) = verb.split_once(' ').unwrap_or((verb, ""));
            ["when ", "whenever "].iter().find_map(|when| {
                let head = format!("{when}~ {verb}");
                let rest = text.strip_prefix(&head)?;
                rest.starts_with([',', ' ']).then(|| {
                    let object = if object.is_empty() {
                        String::new()
                    } else {
                        format!(" {object}")
                    };
                    format!("{when}~ {word}s{object}{rest}")
                })
            })
        })
}

/// Whether X is one of the words of `s`.
fn names_x(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w == "x")
}

/// Marks the one definition of X in `text`, if nothing else in the line can define or use X.
pub(super) fn mark(text: &str) -> Option<String> {
    let (before, after) = text.split_once(WHERE)?;
    // An X in a cost or in a quoted ability has another meaning or scope.
    if after.contains(WHERE)
        || text.contains(['§', '"', '\n'])
        || before
            .split_once(": ")
            .is_some_and(|(cost, _)| names_x(cost))
        // The payment reads the value later than the choice of the targets does.
        || before.contains("{x}") && text.contains("up to x target ")
    {
        return None;
    }
    let (value, later) = after.split_at(after.find('.').unwrap_or(after.len()));
    // CR 107.3i. A later sentence can use the same X. The definition then follows that sentence.
    let mut cut = 0;
    let mut at = 0;
    for sentence in later.split_inclusive('.') {
        if names_x(sentence) {
            cut = at + sentence.trim_end_matches('.').len();
        }
        at += sentence.len();
    }
    let (uses, rest) = later.split_at(cut);
    Some(format!("{before}{uses}{MARK}{value}{rest}"))
}

/// The reading of `text` with an equivalent wording or with its X defined for the whole clause.
/// `read` reads a line once.
pub(super) fn other_reading(
    text: &str,
    read: impl Fn(&str) -> Option<AbilityAST>,
) -> Option<AbilityAST> {
    let line = reworded(text);
    let again = |line: &str| read(line).or_else(|| super::reword::second_reading(line, &read));
    // A reading that leaves X open must not stand in the way of the next one.
    let settled = |ability: &AbilityAST| settles_x(text, ability);
    (line != text)
        .then(|| again(&line))
        .flatten()
        .filter(settled)
        .or_else(|| again(&mark(&line)?).filter(settled))
        .or_else(|| whole_line(&line, read).filter(settled))
        .filter(|ability| !unmarked_mana(ability))
}

/// CR 605.1a. An activated ability that adds mana has to say whether it uses the stack.
fn unmarked_mana(ability: &AbilityAST) -> bool {
    matches!(ability, AbilityAST::Activated(a) if a.base.is_mana_ability.is_none())
        && serde_json::to_string(ability).is_ok_and(|s| s.contains("\"native.mana.add\""))
}

/// CR 107.3i, 608.2h. The line without its definition, read exactly as with an announced X, with
/// the definition in the place of the announced number. Only a definition that no other word of
/// the line can change is read this way.
fn whole_line(line: &str, read: impl Fn(&str) -> Option<AbilityAST>) -> Option<AbilityAST> {
    let (before, after) = line.split_once(WHERE)?;
    let end = [".", ", then "]
        .iter()
        .filter_map(|stop| after.find(stop))
        .min()
        .unwrap_or(after.len());
    let (definition, later) = after.split_at(end);
    let quoted = |s: &str| s.split('"').skip(1).step_by(2).any(names_x);
    if after.contains(WHERE)
        || line.contains(['§', '\n'])
        || before.matches('"').count() % 2 == 1
        || quoted(before)
        || quoted(later)
        || line.contains("{x}")
        || refers_back(definition)
        || definition.contains(" this way")
    {
        return None;
    }
    // CR 608.2h. A source that has left can have another incarnation.
    let cost = before.split_once(": ").map(|(cost, _)| cost);
    if definition.contains('~')
        && (cost.is_some_and(|cost| names_x(cost) || cost.contains('~'))
            || ["when ~ dies", "when ~ leaves", "whenever ~ dies"]
                .iter()
                .any(|event| before.starts_with(event)))
        || cost.is_some_and(names_x)
    {
        return None;
    }
    let mut parts = Core::parse(Rule::quantity_alone, definition)
        .ok()?
        .next()?
        .into_inner();
    let mut targets = Targets::default();
    let x = targets.expression(parts.next()?, None)?;
    if !targets.slots.is_empty() || reads_choice(&x) {
        return None;
    }
    let announced = parts.any(|p| p.as_rule() == Rule::quantity_announced);
    let mut ability = serde_json::to_value(read(&format!("{before}{later}"))?).ok()?;
    let mut found = 0;
    if let Some(slots) = ability.get_mut("targets") {
        found = bind_slots(slots.as_array_mut()?, &x)?;
    }
    if ability.get("effect").is_some_and(reads_x) {
        let steps = ability.get_mut("effect")?.as_array_mut()?;
        if announced && !divides(steps) {
            return None;
        }
        define(steps, &x)?;
        found += 1;
    }
    if found == 0 || reads_x(&ability) {
        return None;
    }
    serde_json::from_value(ability).ok()
}

/// Whether the words of a definition can name an object or a player of the rest of the line.
fn refers_back(definition: &str) -> bool {
    const WORDS: [&str; 15] = [
        "its",
        "it",
        "that",
        "those",
        "these",
        "their",
        "they",
        "them",
        "he",
        "his",
        "she",
        "her",
        "sacrificed",
        "exiled",
        "discarded",
    ];
    definition.split([' ', '\'']).any(|word| {
        WORDS.contains(&word)
            || matches!(
                word,
                "chosen" | "revealed" | "milled" | "result" | "difference"
            )
    })
}

/// Whether every instruction that uses X divides it, which happens at the announcement.
fn divides(steps: &[Value]) -> bool {
    steps
        .iter()
        .filter(|step| reads_x(step))
        .all(|step| step["divided"] == true)
}

/// Puts `x` in the place of X in target slots, and counts the places.
fn bind_slots(slots: &mut [Value], x: &Value) -> Option<usize> {
    let mut found = 0;
    for slot in slots {
        if let Some(bound) = slot.get_mut("xBound") {
            // The definition has to be known before the targets are chosen.
            if bound != "UP_TO" || reads_choice(x) {
                return None;
            }
            *bound = json!({"upTo":x});
            found += 1;
        }
        found += bind_filter(slot, x);
        if reads_x(slot) {
            return None;
        }
    }
    Some(found)
}

/// The same for one mode of a modal ability.
pub(super) fn mode_text(text: &str) -> Option<String> {
    let line = reworded(text);
    mark(&line).or_else(|| (line != text).then_some(line))
}

/// Whether a sentence after the one that defines X uses X too.
fn uses_x_later(text: &str) -> bool {
    text.split_once(WHERE).is_some_and(|(before, after)| {
        // A payment keeps its X for the rest of the ability.
        !before.ends_with("{x}")
            && !before.ends_with("you may pay x life")
            && after
                .split_once('.')
                .is_some_and(|(_, later)| names_x(later) && !later.contains(WHERE))
            && !text.contains('"')
    })
}

/// CR 107.3i. X has one value in the whole ability, but a clause keeps its definition to itself.
/// Gives later sentences the value of the first instruction. Without one the line isn't read.
pub(super) fn settle_later(text: &str, ability: AbilityAST) -> Option<AbilityAST> {
    if !uses_x_later(text) {
        return Some(ability);
    }
    let mut line = serde_json::to_value(ability).ok()?;
    let steps = line.get_mut("effect")?.as_array_mut()?;
    let first = steps.first()?;
    let x = match first["op"].as_str()? {
        "REMEMBER" => first["objects"]["count"].clone(),
        "CREATE_CONTINUOUS_EFFECT" => first["effects"][0]["modification"]["power"].clone(),
        _ => return None,
    };
    if !x.is_object() || reads_x(&x) {
        return None;
    }
    for step in &mut steps[1..] {
        bind_filter(step, &x);
        if step["cond"]["pred"] == "COMPARE" {
            bind_x(&mut step["cond"]["lhs"], &x);
        }
    }
    if reads_x(&line) {
        return None;
    }
    serde_json::from_value(line).ok()
}

/// "Whenever you cast a spell with one or more red mana symbols in its mana cost, create that
/// many ..." The spell may have left the stack by then, so the symbols are read through the
/// binding, which keeps its last known information (CR 608.2h). The line has no intervening "if"
/// of its own (CR 603.4); the one written here can't change between the two checks.
pub(super) fn symbol_cast(
    text: &str,
    read: impl Fn(&str) -> Option<AbilityAST>,
) -> Option<AbilityAST> {
    let (head, body) = text.split_once(" mana symbols in its mana cost, create that many ")?;
    let (head, color) = head.split_once(" with one or more ")?;
    if !head.starts_with("whenever you cast ")
        || !head.ends_with(" spell")
        || !["white", "blue", "black", "red", "green"].contains(&color)
        || names_x(body)
        || !body.trim_end_matches('.').ends_with(" creature tokens")
    {
        return None;
    }
    let ability = read(&format!("{head}, create x {body}"))?;
    let mut line = serde_json::to_value(ability).ok()?;
    let event = line.get_mut("trigger")?.get_mut("event")?;
    if event["kind"] != "CAST" || !event["bind"].is_null() {
        return None;
    }
    event["bind"]["object"] = json!("$triggerSubject");
    let symbols = json!({"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS","color":{"name":color},
        "selector":{"ref":"BOUND","var":"$triggerSubject"}}});
    let [step] = line.get_mut("effect")?.as_array_mut()?.as_mut_slice() else {
        return None;
    };
    if step["op"] != "CREATE_TOKEN" || step["count"] != "X" {
        return None;
    }
    step["count"] = symbols.clone();
    line["interveningIf"] = json!({"pred":"COMPARE","cmp":"GE","lhs":symbols,"rhs":{"LITERAL":1}});
    serde_json::from_value(line).ok()
}

/// CR 107.3i. A line that says what X is leaves no number for its controller to choose. A reading
/// in which only a part of the line got the definition is not a reading of it.
pub(super) fn settles_x(text: &str, ability: &AbilityAST) -> bool {
    serde_json::to_value(ability).is_ok_and(|v| value_settles_x(text, &v))
}

/// `settles_x` for instructions that aren't an ability yet.
pub(super) fn value_settles_x(text: &str, v: &Value) -> bool {
    // A payment, a choice or an earlier action gives these their number where it is made.
    if !text.contains(WHERE)
        || ["{x}", "pay x ", "the chosen number", " this way"]
            .iter()
            .any(|word| text.contains(word))
    {
        return true;
    }
    !leaves_x(v)
}

/// Whether `v` uses an X that no instruction around it defines.
fn leaves_x(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(leaves_x),
        Value::Object(map) if map.get("op").is_some_and(|op| op == "REPEAT") => {
            if map.contains_key("withX") {
                leaves_x(&v["withX"])
            } else {
                map.values().any(leaves_x)
            }
        }
        Value::Object(map) if map.contains_key("costX") => leaves_x(&v["costX"]),
        Value::Object(map) => map.iter().any(|(key, v)| {
            v == "X"
                && matches!(
                    key.as_str(),
                    "count" | "amount" | "lhs" | "rhs" | "value" | "power" | "toughness"
                )
                || leaves_x(v)
        }),
        _ => false,
    }
}

/// CR 109.5. Amounts of an event are read only where the line begins with that event.
pub(super) fn permits(text: &str) -> bool {
    // Only quantity_reveal keeps the revealed cards.
    if (text.contains("for each card revealed this way")
        || text.contains("the number of cards revealed this way"))
        && !text
            .split_once("reveal any number of ")
            .is_some_and(|(before, _)| before.is_empty() || before.ends_with(": "))
    {
        return false;
    }
    // "That much" mana after another action could be the amount of that action.
    if text
        .split_once("add that much ")
        .is_some_and(|(before, _)| {
            let event = before
                .rsplit(['"', '—'])
                .next()
                .unwrap_or(before)
                .trim_start();
            !before.ends_with(", ") || !event.starts_with("when") || event.contains(". ")
        })
    {
        return false;
    }
    [
        (
            "for each 1 life you lost",
            " this turn",
            "whenever you lose life",
        ),
        (
            "for each 1 life you gained",
            " this turn",
            "whenever you gain life",
        ),
        (
            "for each 1 life they gained",
            " this turn",
            "whenever a player gains life",
        ),
    ]
    .iter()
    .all(|(amount, period, event)| {
        text.split_once(amount)
            .is_none_or(|(_, rest)| rest.starts_with(period) || text.starts_with(event))
    })
}

/// `max(0, lhs - rhs)`: an amount is never negative (CR 107.1b).
fn at_least_zero(lhs: &Value, rhs: &Value) -> Value {
    json!({"MATH":{"op":"MAX","lhs":{"LITERAL":0},
        "rhs":{"MATH":{"op":"SUB","lhs":lhs,"rhs":rhs}}}})
}

/// CR 608.2h. A set of quantity_forms.pest, counted when the value is read.
pub(super) fn counted(text: &str) -> Option<Value> {
    let set = Core::parse(Rule::quantity_set, text).ok()?.next()?;
    if set.as_str() != text {
        return None;
    }
    let memory = |key: &str| Some(json!({"MEMORY":key}));
    let Some(inner) = set.into_inner().next() else {
        return match text {
            "1 life your opponents have lost this turn" => {
                Some(json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"}}}}))
            }
            "opponents you attacked this turn" | "opponent you attacked this turn" => {
                memory("controller.attackedOpponents")
            }
            "noncreature, nonland cards in your graveyard" => Some(
                json!({"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                    {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                    {"op":"NOT","condition":{"pred":"IS_CREATURE"}},
                    {"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}]}}),
            ),
            "card revealed this way" | "cards revealed this way" => {
                Some(json!({"COUNT":{"zones":["HAND"],"pred":"SAME_AS","ref":"BOUND","var":SHOWN}}))
            }
            "attacking creatures" => Some(json!({"COUNT":selection::live_filter(text, false)?})),
            "counters on ~" => memory("source.counters"),
            "cards in your library" | "card in your library" => {
                Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIBRARY_SIZE"}}))
            }
            _ if text.contains("discarded") => memory("controller.discardsThisTurn"),
            _ if text.contains("created") => memory("controller.tokensCreatedThisTurn"),
            // CR 702.33c. The number of times the kicker cost was paid.
            _ if text.ends_with("was kicked") => memory("costPaid.kicker"),
            _ => None,
        };
    };
    match inner.as_rule() {
        Rule::quantity_event_life => memory("event.amount"),
        // CR 603.10a. The creature is judged by how it last existed on the battlefield.
        Rule::quantity_died => {
            let noun = inner.into_inner().next()?.as_str();
            let mut filter = selection::filter(noun, false)?;
            if !selection::entails_type(&filter, "creature") && filter["pred"] != "HAS_SUBTYPE" {
                return None;
            }
            filter.as_object_mut()?.remove("zones");
            let owned = text.contains(" your graveyard ");
            let mine = if owned {
                Some(json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}))
            } else if text.contains(" your control ") || text.contains(" you controlled ") {
                Some(selection::controlled("CONTROLLER"))
            } else {
                None
            };
            if let Some(mine) = mine {
                filter = json!({"op":"AND","conditions":[filter,mine]});
            }
            Some(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{"where":filter}}}))
        }
        Rule::quantity_cast => {
            let (kind, _) = text.split_once(" spell")?;
            let kind = kind.replace(" and ", " or ");
            let mut filter = match kind.as_str() {
                "instant or sorcery" => json!({"op":"OR","conditions":[
                    selection::typed_card("instant")?,selection::typed_card("sorcery")?]}),
                _ => selection::spell_filter(&kind)?,
            };
            filter.as_object_mut()?.remove("zones");
            let who = if text.contains(" your opponents ") {
                "EACH_OPPONENT"
            } else {
                "CONTROLLER"
            };
            Some(json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":who},"where":filter}}}))
        }
        Rule::quantity_named => {
            let group = inner.into_inner().next()?.as_str();
            let attr = [
                ("different power", "POWER"),
                ("different toughness", "TOUGHNESS"),
                ("different mana value", "MANA_VALUE"),
                ("different name", "NAME"),
                ("differently named ", "NAME"),
                ("card type", "CARD_TYPE"),
                ("color", "COLOR"),
            ]
            .into_iter()
            .find_map(|(words, attr)| text.starts_with(words).then_some(attr))?;
            let count = super::statics::collection(group)?;
            Some(json!({"DISTINCT":{"attr":attr,"selector":count.get("COUNT")?}}))
        }
        _ => None,
    }
}

/// Whether `rule` is one of the values of quantity_forms.pest.
pub(super) fn is_value(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::quantity_minus
            | Rule::quantity_plus
            | Rule::quantity_half
            | Rule::quantity_times
            | Rule::quantity_target
            | Rule::quantity_lost
            | Rule::quantity_spent
    )
}

/// Whether evaluating `v` reads an X that a cost would announce. Abilities inside it have their
/// own X (CR 107.3j).
fn reads_x(v: &Value) -> bool {
    match v {
        Value::String(s) => s == "X" || s.contains("{X}"),
        Value::Array(items) => items.iter().any(reads_x),
        Value::Object(map) => {
            map.get("xBound").is_some_and(Value::is_string) || map.values().any(reads_x)
        }
        _ => false,
    }
}

/// Whether `v` names something that is chosen or found only later: a target or a stored object.
fn reads_choice(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(reads_choice),
        Value::Object(map) => {
            matches!(
                map.get("ref").and_then(Value::as_str),
                Some("TARGET" | "VAR" | "BOUND")
            ) || map.contains_key("VAR")
                || map.values().any(reads_choice)
        }
        _ => false,
    }
}

/// Puts `x` in the place of X in what a target or a filter must be like, and counts them.
fn bind_filter(v: &mut Value, x: &Value) -> usize {
    match v {
        Value::Array(items) => items.iter_mut().map(|v| bind_filter(v, x)).sum(),
        Value::Object(map) => {
            let mut found = 0;
            if map.contains_key("cmp")
                && map.contains_key("pred")
                && map.get("value").is_some_and(|v| v == "X")
            {
                map.insert("value".into(), x.clone());
                found = 1;
            }
            found + map.values_mut().map(|v| bind_filter(v, x)).sum::<usize>()
        }
        _ => 0,
    }
}

/// CR 107.3i, 608.2h. The one value of X is determined at the instruction that uses it, never
/// before an earlier choice or payment.
fn define(steps: &mut Vec<Value>, x: &Value) -> Option<()> {
    let first = steps.iter().position(reads_x)?;
    let last = steps.iter().rposition(reads_x)?;
    // CR 601.2d. A division is announced, so its total has to stand in the instruction.
    if steps[first..=last]
        .iter()
        .any(|step| step["divided"] == true)
    {
        let [step] = &mut steps[first..=last] else {
            return None;
        };
        for field in ["amount", "count"] {
            if let Some(total) = step.get_mut(field) {
                bind_x(total, x);
            }
        }
        return (!reads_x(step)).then_some(());
    }
    if first == last {
        let step = &mut steps[first];
        let op = step["op"].as_str()?.to_owned();
        match op.as_str() {
            // A later ability would determine X later.
            "CREATE_DELAYED_TRIGGER" => return None,
            "MAY" | "IF" | "UNLESS" => {
                let map = step.as_object_mut()?;
                if op == "UNLESS" && map["cost"].to_string().contains("{X}") {
                    if map.contains_key("costX") {
                        return None;
                    }
                    map.insert("costX".into(), x.clone());
                    return map
                        .iter()
                        .all(|(key, v)| matches!(key.as_str(), "cost" | "costX") || !reads_x(v))
                        .then_some(());
                }
                let mut branches = 0;
                for (key, v) in map {
                    if !reads_x(v) {
                        continue;
                    }
                    if !matches!(
                        key.as_str(),
                        "body" | "then" | "else" | "ifPaid" | "ifNotPaid"
                    ) {
                        return None;
                    }
                    define(v.as_array_mut()?, x)?;
                    branches += 1;
                }
                return (branches == 1).then_some(());
            }
            // The effect itself fixes these numbers as it begins (CR 611.2c).
            "CREATE_CONTINUOUS_EFFECT" => {
                for change in step.get_mut("effects")?.as_array_mut()? {
                    for field in ["power", "toughness"] {
                        bind_x(&mut change["modification"][field], x);
                    }
                    if change["modification"]["power"].is_null() {
                        let map = change.get_mut("modification")?.as_object_mut()?;
                        map.retain(|_, v| !v.is_null());
                    }
                }
                return (!reads_x(step)).then_some(());
            }
            _ => (),
        }
    }
    if steps[first..=last]
        .iter()
        .any(|step| step.to_string().contains("\"withX\"") || nested_x(step))
    {
        return None;
    }
    let body: Vec<_> = steps.drain(first..=last).collect();
    steps.insert(
        first,
        json!({"op":"REPEAT","times":{"LITERAL":1},"withX":x,"body":body}),
    );
    Some(())
}

/// Whether an ability inside `v` reads X.
fn nested_x(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().any(nested_x),
        Value::Object(map) => {
            map.contains_key("abilityId") && reads_x(v) || map.values().any(nested_x)
        }
        _ => false,
    }
}

impl Targets {
    /// CR 107.3i. The clause of `quantity_effect`, read exactly as with an announced X, with the
    /// printed definition in the place of the announced number.
    pub(super) fn defined_quantity(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner();
        let body = parts.next()?;
        let value = parts.next()?;
        let start = self.slots.len();
        let mut steps = self.piece(vocab, body.as_str())?;
        let end = self.slots.len();
        let text = value.as_str();
        // A pronoun could name an object of this clause or the subject of the sentence.
        let pronoun = text.split([' ', '\'']).any(|w| {
            matches!(
                w,
                "its" | "it" | "that" | "those" | "their" | "they" | "them"
            )
        });
        if pronoun && (end > start || steps.len() != 1) {
            return None;
        }
        let x = self.expression(value, None)?;
        if self.slots.len() != end {
            return None;
        }
        // CR 601.2c. A number of targets is announced, so its value is read as they are chosen.
        let found = bind_slots(&mut self.slots[start..], &x)?;
        if parts.next().is_some() && !divides(&steps) {
            return None;
        }
        if found == 0 || steps.iter().any(reads_x) {
            define(&mut steps, &x)?;
        }
        Some(steps)
    }

    /// An action or a price that grows with what it counts (CR 608.2h).
    pub(super) fn scaled_action(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let rule = pair.as_rule();
        let mut parts = pair.into_inner();
        match rule {
            Rule::quantity_energy => {
                let count = self.expression(parts.next()?, None)?;
                Some(vec![
                    json!({"op":"PUT_COUNTERS","objects":{"ref":"CONTROLLER"},
                    "kind":"energy","count":count}),
                ])
            }
            Rule::quantity_repeat => {
                let times = self.recipient_scale(json!({"LITERAL":1}), parts.next(), None)?;
                let body = self.piece(vocab, text.split(' ').next()?)?;
                Some(vec![json!({"op":"REPEAT","times":times,"body":body})])
            }
            _ => {
                let action = parts.next()?.as_str();
                let payer = parts.next()?.as_str();
                let unit: u32 = parts.next()?.as_str().parse().ok()?;
                let price = self.recipient_scale(json!({"LITERAL":unit}), parts.next(), None)?;
                let mut steps = self.piece(vocab, &format!("{action} unless {payer} {{x}}"))?;
                define(&mut steps, &price)?;
                Some(steps)
            }
        }
    }

    /// CR 106.4. An announced, defined or event amount of mana. `tail` has its spending rules.
    pub(super) fn counted_mana(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
        tail: &str,
    ) -> Option<Value> {
        let text = pair.as_str();
        let mut parts = pair.into_inner();
        let amount = parts.next()?;
        let times = if amount.as_rule() == Rule::quantity_x {
            json!("X")
        } else {
            self.expression(amount, None)?
        };
        let units: Vec<_> = parts.map(|unit| unit.as_str()).collect();
        let unit = if units.is_empty() {
            "one mana of any color".to_owned()
        } else {
            units.join(" or ")
        };
        let mut output = super::activated::mana_instruction(vocab, &format!("add {unit}{tail}"))?;
        if !text.ends_with(" mana of any one color") {
            return Some(json!({"op":"REPEAT","times":times,"body":[output]}));
        }
        // One color is chosen for the whole amount.
        for mode in output["modes"].as_array_mut()? {
            let given = mode["effect"].take();
            given.as_array()?;
            mode["effect"] = json!([{"op":"REPEAT","times":times,"body":given}]);
        }
        Some(output)
    }

    /// CR 608.2h. "That card" after an action on the only target so far, a card in a graveyard.
    pub(super) fn moved_card(&self) -> Option<Value> {
        let slot = self.recent_object?;
        let [only] = self.slots.as_slice() else {
            return None;
        };
        (only["slot"] == slot && only["selector"]["zones"] == json!(["GRAVEYARD"]))
            .then(|| json!({"ref":"TARGET","slot":slot}))
    }

    /// CR 608.2d, 701.20a. The player reveals cards of their hand, which the rest counts.
    pub(super) fn counted_reveal(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut parts = pair.into_inner();
        let cards = parts.next()?.as_str();
        let rest = parts.next()?.as_str();
        if !rest.contains("revealed this way") || !self.slots.is_empty() {
            return None;
        }
        // The same cards and choice as for an action that moves them.
        let mut chosen = self.single(
            vocab,
            &format!("exile any number of {cards} from your hand"),
        )?;
        let mut choice = chosen["choice"].take();
        if choice["upTo"] != true || !self.slots.is_empty() {
            return None;
        }
        choice["candidates"] = json!({"SELECTOR":chosen["objects"]});
        let mut body = vec![json!({"op":"REVEAL","objects":{"ref":"BOUND","var":SHOWN}})];
        body.extend(self.piece(vocab, rest)?);
        // CR 605.1a. A mana ability of this shape would have to say so.
        if body
            .iter()
            .any(|step| step.to_string().contains("native.mana.add"))
        {
            return None;
        }
        let counted = body[1..]
            .iter()
            .any(|step| step.to_string().contains(SHOWN));
        counted.then(|| json!({"op":"CHOOSE_FROM","choice":choice,"bind":SHOWN,"body":body}))
    }

    /// A value of quantity_forms.pest. `source` is what "it" means, if the clause says so.
    pub(super) fn quantity_expression(
        &mut self,
        part: Pair<'_, Rule>,
        source: Option<&Value>,
    ) -> Option<Value> {
        let text = part.as_str();
        let rule = part.as_rule();
        let mut terms = part.into_inner();
        match rule {
            Rule::quantity_minus | Rule::quantity_plus => {
                let mut read = || {
                    let term = terms.next()?;
                    if term.as_rule() == Rule::quantity_number {
                        literal(term.into_inner().next()?)
                    } else {
                        self.expression(term, source)
                    }
                };
                let (lhs, rhs) = (read()?, read()?);
                Some(if rule == Rule::quantity_minus {
                    at_least_zero(&lhs, &rhs)
                } else {
                    json!({"MATH":{"op":"ADD","lhs":lhs,"rhs":rhs}})
                })
            }
            Rule::quantity_half => {
                let value = self.expression(terms.next()?, source)?;
                let op = if text.ends_with(" up") {
                    "DIV_CEIL"
                } else {
                    "DIV_FLOOR"
                };
                Some(json!({"MATH":{"op":op,"lhs":value,"rhs":{"LITERAL":2}}}))
            }
            Rule::quantity_times => {
                let n = match terms.next()?.as_str() {
                    "twice " => 2,
                    "three times " => 3,
                    _ => 4,
                };
                let value = self.expression(terms.next()?, source)?;
                Some(json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":value}}))
            }
            Rule::quantity_target => {
                let (name, stat) = text.rsplit_once("'s ")?;
                let mut object = self.reference(name)?;
                (object["ref"] == "TARGET").then_some(())?;
                object["attr"] = json!(stat.replace(' ', "_").to_ascii_uppercase());
                Some(json!({"ATTR":object}))
            }
            Rule::quantity_lost => {
                let who = if text.contains(" your opponents ") {
                    "EACH_OPPONENT"
                } else {
                    "CONTROLLER"
                };
                let query = if text.contains(" gained ") {
                    "LIFE_GAINED_THIS_TURN"
                } else {
                    "LIFE_LOST_THIS_TURN"
                };
                Some(json!({"HISTORY":{query:{"player":{"ref":who}}}}))
            }
            Rule::quantity_spent => {
                let subject = match source {
                    Some(source) => source.clone(),
                    None => self.reference("it")?,
                };
                subject.get("ref")?;
                if text.contains(" colors ") {
                    super::statics::spent_colors(&subject)
                } else {
                    Some(json!({"HISTORY":{"MANA_SPENT_TO_CAST":subject}}))
                }
            }
            _ => None,
        }
    }
}

/// CR 608.2h. What happened to `player` this turn, for a value of `quantity_history`.
pub(super) fn history(text: &str, player: &Value) -> Option<Value> {
    let query = if text.ends_with(" lost this turn") {
        "LIFE_LOST_THIS_TURN"
    } else if text.ends_with(" gained this turn") {
        "LIFE_GAINED_THIS_TURN"
    } else {
        "CARDS_DRAWN_THIS_TURN"
    };
    // "The life they've drawn" says nothing.
    (text.contains(" cards ") == (query == "CARDS_DRAWN_THIS_TURN")).then_some(())?;
    Some(json!({"HISTORY":{query:{"player":player}}}))
}
