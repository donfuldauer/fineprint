// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The conditions and qualities of group_forms.pest (REQ-ING-005, REQ-DSL-003, REQ-DSL-013), and
//! other word orders of a condition that the grammar already reads. A word that a shape can't
//! express keeps the whole line as residue.

use super::{
    clauses::{color, me, texts},
    selection,
    semantic::{Core, Rule, Targets, quantity},
    trigger,
};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// A fact about an object that has to be read before an instruction changes it.
#[derive(Clone, Debug)]
pub(super) struct Earlier {
    object: Value,
    key: String,
    count: Value,
}

fn not(p: &Value) -> Value {
    json!({"op":"NOT","condition":p})
}

fn attribute(name: &str) -> String {
    name.replace(' ', "_").to_ascii_uppercase()
}

/// The predicate of one adjective or noun, as it stands after "that's" or "was".
fn property(text: &str) -> Option<Value> {
    Some(match text {
        "attacking or blocking" => {
            json!({"op":"OR","conditions":[{"pred":"ATTACKING"},{"pred":"BLOCKING"}]})
        }
        "attacking" | "blocking" | "tapped" | "untapped" => {
            json!({"pred":text.to_ascii_uppercase()})
        }
        "enchanted" | "equipped" | "modified" => {
            json!({"pred":"HAS_DESIGNATION","kind":text.to_ascii_uppercase()})
        }
        "one or more colors" => not(&json!({"pred":"IS_COLORLESS"})),
        "multicolored" => json!({"pred":"IS_MULTICOLORED"}),
        "legendary" => json!({"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}}),
        "nonbasic" => not(&json!({"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}})),
        "historic" => selection::typed_card("historic")?,
        "white" | "blue" | "black" | "red" | "green" | "colorless" => color(text),
        _ => {
            let noun = text
                .strip_prefix("a ")
                .or_else(|| text.strip_prefix("an "))
                .unwrap_or(text);
            let mut found = selection::filter(noun, false)?;
            found.as_object_mut()?.remove("zones");
            found
        }
    })
}

/// A quality of group_forms.pest at the end of `text`: the noun before it and its predicate.
/// `live` says whether attachments can be read, which is so only for permanents as they are now.
pub(super) fn quality(text: &str, live: bool) -> Option<(&str, Value)> {
    let at = [" that's ", " that are ", " that is ", " with "]
        .iter()
        .filter_map(|word| text.rfind(word))
        .max()?;
    let found = Core::parse(Rule::wide_quality, &text[at..]).ok()?.next()?;
    if found.as_str() != &text[at..] {
        return None;
    }
    let form = found.into_inner().next()?;
    let condition = match form.as_rule() {
        Rule::wide_relative => {
            let parts = texts(&form, Rule::wide_property);
            if !live
                && parts
                    .iter()
                    .any(|p| matches!(*p, "enchanted" | "equipped" | "modified"))
            {
                return None;
            }
            let mut parts = parts
                .into_iter()
                .map(property)
                .collect::<Option<Vec<_>>>()?;
            if parts.len() == 1 {
                parts.pop()?
            } else {
                json!({"op":"OR","conditions":parts})
            }
        }
        Rule::wide_either => {
            let n = texts(&form, Rule::number).first().copied()?;
            let value = if n == "x" {
                json!("X")
            } else {
                json!({"LITERAL":quantity(n)?})
            };
            let cmp = if form.as_str().ends_with(" or less") {
                "LE"
            } else {
                "GE"
            };
            json!({"op":"OR","conditions":[{"pred":"POWER","cmp":cmp,"value":value},
                {"pred":"TOUGHNESS","cmp":cmp,"value":value}]})
        }
        Rule::wide_peak => {
            let (head, group) = form.as_str().split_once(" among ")?;
            let (most, name) = match head.strip_prefix(" with the ")?.split_once(' ')? {
                ("greatest", name) => (true, name),
                (_, name) => (false, name),
            };
            let group = group.strip_suffix(" on the battlefield").unwrap_or(group);
            peak(&attribute(name), &selection::filter(group, false)?, most)
        }
        _ => return None,
    };
    Some((&text[..at], condition))
}

/// An object that has the greatest or least `attr` of `group`, alone or tied.
fn peak(attr: &str, group: &Value, most: bool) -> Value {
    json!({"pred":attr,"cmp":if most {"GE"} else {"LE"},
        "value":{"AGGREGATE":{"op":if most {"MAX"} else {"MIN"},"attr":attr,"selector":group}}})
}

/// Whether `rule` is one of the condition atoms of group_forms.pest.
pub(super) fn is_condition(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::peak_test
            | Rule::life_lead_test
            | Rule::held_card_test
            | Rule::unhurt_test
            | Rule::other_kind_test
            | Rule::mass_test
            | Rule::uniform_test
    )
}

/// A condition atom of group_forms.pest.
pub(super) fn condition(test: &Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    let attr = |name: &str| json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":name}});
    Some(match test.as_rule() {
        // CR 208, 202.3. A tie counts: nothing on the battlefield has more.
        Rule::peak_test => {
            let kinds = texts(test, Rule::permanent);
            let (_, rest) = text.split_once(" with the greatest ")?;
            let name = ["power", "toughness", "mana value"]
                .into_iter()
                .find(|name| rest.starts_with(name))?;
            if rest
                .split_once(" or tied for the greatest ")
                .is_some_and(|(_, other)| other != name)
                || kinds.iter().any(|kind| *kind != kinds[0])
            {
                return None;
            }
            let mut group = selection::permanent(kinds.first()?)?;
            group["zones"] = json!(["BATTLEFIELD"]);
            let best = peak(&attribute(name), &group, true);
            let kind = selection::permanent(kinds.first()?)?;
            json!({"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"op":"AND",
                "conditions":[kind,best]}})
        }
        Rule::life_lead_test => json!({"pred":"COMPARE","cmp":"GT","lhs":attr("LIFE"),
            "rhs":{"MEMORY":"opponent.minLife"}}),
        Rule::held_card_test => trigger::compare(attr("HAND_SIZE"), "one or more")?,
        Rule::unhurt_test => trigger::compare(
            json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":me()}}}),
            "no",
        )?,
        // The spell or permanent that asks may itself have been cast this turn.
        Rule::other_kind_test => {
            let mut kind = selection::spell_filter(texts(test, Rule::spell_kind).first()?)?;
            kind.as_object_mut()?.remove("zones");
            let other = selection::exclude_source();
            trigger::compare(
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":me(),
                    "where":{"op":"AND","conditions":[kind,other]}}}}),
                "one or more",
            )?
        }
        Rule::mass_test => {
            let name = if text.contains(" total power ") {
                "POWER"
            } else {
                "TOUGHNESS"
            };
            let n = texts(test, Rule::number).first().copied()?;
            let group = selection::filter("creature you control", false)?;
            trigger::compare(
                json!({"AGGREGATE":{"op":"SUM","attr":name,"selector":group}}),
                &format!("{n} or more"),
            )?
        }
        Rule::uniform_test => {
            let group = texts(test, Rule::qualified).first().copied()?;
            let mut group = selection::filter(group, false)?;
            group.as_object_mut()?.remove("zones");
            let shade = color(texts(test, Rule::color).first()?);
            not(
                &json!({"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"op":"AND",
                "conditions":[group,not(&shade)]}}),
            )
        }
        _ => return None,
    })
}

/// Whether a condition between the event and the effect names no object that "it" could mean, so
/// that "it" is still the subject of the event.
pub(super) fn names_no_object(test: &str) -> bool {
    test == "you have the city's blessing"
        || test.starts_with("tribute ")
        || test.starts_with("mana from a ")
        || ![
            " a ",
            " an ",
            " another ",
            " that ",
            " the ",
            " one ",
            " it",
        ]
        .iter()
        .any(|word| test.contains(word))
            && !["a ", "an ", "another ", "that ", "it", "its ", "~"]
                .iter()
                .any(|word| test.starts_with(word))
}

impl Targets {
    /// CR 608.2h. A condition in the past tense about an object that this ability named before.
    /// The count is taken before the instruction that acts on it (see [`Targets::settle_earlier`]).
    pub(super) fn past_condition(&mut self, pair: &Pair<'_, Rule>) -> Option<Value> {
        let text = pair.as_str();
        let subject = texts(pair, Rule::past_subject)
            .first()
            .copied()
            .unwrap_or("it");
        let slots = self.slots.len();
        // Only a permanent or spell that the ability has acted on: the subject of an event has
        // its own conditions.
        let slot = self.recent_object?;
        let object = match subject.strip_prefix("that ") {
            Some(noun) => self.prior_relation(noun)?,
            None => json!({"ref":"TARGET","slot":slot}),
        };
        if self.declared_object.is_some() || self.slots.len() != slots {
            return None;
        }
        let target = self.slots.get(slot)?;
        if target["max"] != 1 {
            return None;
        }
        let zones = target["selector"]["zones"].clone();
        if zones != json!(["BATTLEFIELD"]) && zones != json!(["STACK"]) {
            return None;
        }
        let stack = zones == json!(["STACK"]);
        let mut condition = if text.starts_with("you controlled ") {
            selection::controlled("CONTROLLER")
        } else if let Some(state) = texts(pair, Rule::past_state).first() {
            match state.split_once(" or ") {
                Some((a, b)) if *state != "attacking or blocking" => {
                    json!({"op":"OR","conditions":[property(a)?,property(b)?]})
                }
                _ => property(state)?,
            }
        } else if let Some(noun) = texts(pair, Rule::past_noun).first() {
            let noun = noun.split_once(' ')?.1;
            match noun.strip_suffix(" spell") {
                Some(kind) => stack.then(|| selection::typed_card(kind))??,
                None => {
                    let mut found = selection::filter(noun, false)?;
                    found.as_object_mut()?.remove("zones");
                    found
                }
            }
        } else if let Some((_, had)) = text
            .split_once(" had ")
            .or_else(|| text.split_once(" didn't have "))
        {
            selection::value_constraint(had)?
        } else {
            let (_, stat) = text.split_once("'s ").or(text.split_once("its "))?;
            selection::value_constraint(&stat.replacen(" was ", " ", 1))?
        };
        if stack
            && [
                "ATTACKING",
                "BLOCKING",
                "TAPPED",
                "HAS_COUNTER",
                "HAS_DESIGNATION",
            ]
            .iter()
            .any(|pred| condition.to_string().contains(pred))
        {
            return None;
        }
        if text.contains(" wasn't ") || text.contains(" didn't have ") {
            condition = not(&condition);
        }
        let key = format!("clause.was.{}", pair.as_span().start());
        let mut same = object.clone();
        same["pred"] = json!("SAME_AS");
        self.earlier.push(Earlier {
            object,
            key: key.clone(),
            count: json!({"COUNT":{"zones":zones,"op":"AND","conditions":[same,condition]}}),
        });
        trigger::compare(json!({"MEMORY":key}), "one or more")
    }

    /// Reads every fact of [`Targets::past_condition`] just before the last instruction before
    /// `end` that acts on the object itself.
    pub(super) fn settle_earlier(&mut self, effect: &mut Vec<Value>, end: usize) -> Option<()> {
        for fact in std::mem::take(&mut self.earlier) {
            let at = effect.get(..end)?.iter().rposition(|step| {
                matches!(
                    step["op"].as_str(),
                    Some("DESTROY" | "MOVE" | "COUNTER_SPELL" | "DEAL_DAMAGE" | "SACRIFICE")
                ) && [
                    &step["objects"],
                    &step["recipients"],
                    &step["target"],
                    &step["spell"],
                ]
                .contains(&&fact.object)
            })?;
            effect.insert(
                at,
                json!({"op":"REMEMBER","key":fact.key,"into":"MEMORY","value":fact.count}),
            );
        }
        Some(())
    }
}

/// `text` with a condition in the place where the grammar reads it. The words of the condition
/// and of what depends on it stay as they are.
pub(super) fn reorder(text: &str) -> String {
    const FLASH: &str = "you may cast ~ as though it had flash";
    const FIXED: &str = "~ can't be countered";
    let (line, stop) = text.strip_suffix('.').map_or((text, ""), |t| (t, "."));
    let simple = |c: &str| !c.contains('.') && !c.contains('"');
    let ways = |line: &str| {
        // One permission or prohibition, with its condition before or after it.
        if let Some(c) = line
            .strip_prefix("if ")
            .and_then(|t| t.strip_suffix(FLASH))
            .and_then(|t| t.strip_suffix(", "))
            .filter(|c| simple(c))
        {
            return Some(format!("{FLASH} if {c}"));
        }
        if let Some(c) = line
            .strip_prefix("~ has flash as long as ")
            .filter(|c| simple(c))
        {
            return Some(format!("{FLASH} if {c}"));
        }
        if let Some(c) = line
            .strip_prefix("if ")
            .and_then(|t| t.strip_suffix(FIXED))
            .and_then(|t| t.strip_suffix(", "))
            .or_else(|| line.strip_prefix(FIXED)?.strip_prefix(" if "))
            .filter(|c| simple(c))
        {
            return Some(format!("as long as {c}, {FIXED}"));
        }
        if let Some((offer, c)) = line.split_once(" rather than pay ~'s mana cost if ")
            && offer.starts_with("you may ")
            && simple(offer)
            && simple(c)
        {
            return Some(format!("if {c}, {offer} rather than pay ~'s mana cost"));
        }
        // The members that aren't creatures, or that attack, are simply left out.
        let (rule, state) = line.split_once(" as long as it's ")?;
        let (group, change) = rule.strip_prefix("each ")?.split_once(" gets ")?;
        if !change.contains('/') || !simple(change) {
            return None;
        }
        let (noun, whose) = group
            .strip_suffix(" you control")
            .map_or((group, ""), |g| (g, " you control"));
        match state {
            "a creature" if noun.split(' ').count() == 1 => {
                Some(format!("each {noun} creature{whose} gets {change}"))
            }
            "not attacking" => Some(format!("each nonattacking {noun}{whose} gets {change}")),
            _ => None,
        }
    };
    ways(line).map_or_else(|| text.to_owned(), |line| line + stop)
}

/// Other words for a condition that the grammar already reads.
pub(super) fn plain_conditions(text: &str) -> String {
    const WORDS: [(&str, &str); 6] = [
        (" cards total in all graveyards", " cards in all graveyards"),
        (
            "an opponent has been dealt damage this turn",
            "an opponent was dealt damage this turn",
        ),
        ("an opponent has drawn ", "an opponent drew "),
        ("an opponent has cast ", "an opponent cast "),
        (
            "you aren't the starting player",
            "you weren't the starting player",
        ),
        (
            "a creature entered and a creature died this turn",
            "a creature entered this turn and a creature died this turn",
        ),
    ];
    let mut line = text.to_owned();
    for (printed, read) in WORDS {
        line = line.replace(printed, read);
    }
    line
}
