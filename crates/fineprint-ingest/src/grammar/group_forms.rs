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
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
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
    pub(super) fn past_condition(&mut self, pair: &Pair<'_, Rule>, at: usize) -> Option<Value> {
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
        let key = format!("clause.was.{at}");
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
    const WORDS: [(&str, &str); 8] = [
        // An instruction without a subject is for "you" as well.
        (" and you sacrifice ~", " and sacrifice ~"),
        // CR 613.4c. Each change of power and toughness is its own effect.
        (". it gets an additional ", ". it gets "),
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
    line = named_actor(&line).unwrap_or(line);
    only_object(&line).unwrap_or(line)
}

/// "Exile target creature card from a graveyard. You gain life equal to the exiled card's power."
/// The one object of the ability is what "its" names when the last instruction has no other.
fn only_object(line: &str) -> Option<String> {
    let at = line.rfind(". ").or_else(|| line.rfind(", then "))?;
    let (first, last) = line.split_at(at);
    let last = last.trim_start_matches([',', '.', ' ']);
    let last = last.strip_prefix("then ").unwrap_or(last);
    if line.matches("target ").count() != 1
        || !(first.contains("exile target ") || first.contains("destroy target "))
        || !["create ", "you gain ", "you lose ", "draw ", "you draw "]
            .iter()
            .any(|verb| last.starts_with(verb))
        || last.contains(" its ")
        || last.contains(" it ")
    {
        return None;
    }
    ["power", "toughness", "mana value"]
        .into_iter()
        .find_map(|quality| {
            [
                format!("the exiled card's {quality}"),
                format!("that card's {quality}"),
                format!("that permanent's {quality}"),
                format!("the {quality} of the card you exiled"),
                format!("the {quality} of the exiled card"),
            ]
            .into_iter()
            .find(|phrase| last.contains(phrase.as_str()))
            .map(|phrase| line.replacen(&phrase, &format!("its {quality}"), 1))
        })
}

/// "If that player [test], they lose 2 life": the test names the one player that "they" is.
fn named_actor(line: &str) -> Option<String> {
    let line = &line
        .split_once(". if they don't, they ")
        .filter(|(offer, _)| {
            offer.contains("that player may ") || offer.contains("target opponent may ")
        })
        .map_or_else(
            || line.to_owned(),
            |(offer, rest)| format!("{offer}. if that player doesn't, they {rest}"),
        );
    let (before, rest) = line.split_once("if that player ")?;
    let (test, action) = rest.split_once(", they ")?;
    let (verb, tail) = action.split_once(' ')?;
    let other = ["player", "opponent", "creature", "they", "."];
    if other
        .iter()
        .any(|word| test.replace("each other player", "").contains(word))
        || tail.contains(", they ")
        || !matches!(
            verb,
            "lose"
                | "gain"
                | "draw"
                | "discard"
                | "sacrifice"
                | "mill"
                | "create"
                | "exile"
                | "return"
                | "get"
        )
    {
        return None;
    }
    Some(format!(
        "{before}if that player {test}, that player {verb}s {tail}"
    ))
}

/// CR 115.4, 109.5. The player that a target which may be a player or a permanent stands for.
impl Targets {
    /// "That player or that luminary's controller", or `None` unless the one target before it can
    /// be either of them.
    pub(super) fn either_holder(&self, text: &str) -> Option<Value> {
        self.require_anchor(false)?;
        let slot = self.slots.last()?;
        let class = if text.contains("luminary") {
            "\"Luminary\""
        } else {
            "IS_PERMANENT"
        };
        let any = slot["selector"].to_string();
        // Any target can be a creature as well. Its wording says "that permanent".
        if slot["selector"]["op"] != "OR"
            || !any.contains("IS_PLAYER")
            || !any.contains(class)
            || class != "IS_PERMANENT" && any.contains("IS_CREATURE")
        {
            return None;
        }
        Some(json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":slot["slot"]}}))
    }

    /// CR 120.2b. "Target player or luminary and each creature [of the same player]".
    pub(super) fn struck_with_group(&mut self, part: Pair<'_, Rule>) -> Option<Value> {
        let text = part.as_str();
        let main = part.into_inner().next()?.as_str();
        let group = text.strip_prefix(main)?.strip_prefix(" and each ")?;
        let first = self.reference(main)?;
        let group = if group.contains(" or that ") {
            self.controlled_group(group, None)?
        } else {
            let (holder, player) = match main {
                "target player" => (" that player controls", first.clone()),
                "target opponent" if group.contains(" that opponent ") => {
                    (" that opponent controls", first.clone())
                }
                "target opponent" => (" that player controls", first.clone()),
                "target creature" => (
                    " its controller controls",
                    json!({"ref":"CONTROLLER_OF","of":first}),
                ),
                _ => return None,
            };
            let (kind, quality) = group.split_once(holder)?;
            let mut held = super::selection::live_filter(&format!("{kind}{quality}"), false)?;
            held.as_object_mut()?.remove("zones");
            json!({"op":"AND","conditions":[held,{"pred":"CONTROLLED_BY","player":player}]})
        };
        let mut group = group;
        group.as_object_mut()?.remove("zones");
        let mut same = first;
        same["pred"] = json!("SAME_AS");
        Some(json!({"op":"OR","conditions":[same,group]}))
    }
}

/// CR 608.2d. Offers to other players.
impl Targets {
    /// The number of a "deal N damage" or "draw N cards" offer.
    fn bid_amount(part: &Pair<'_, Rule>) -> Option<Value> {
        match part
            .clone()
            .into_inner()
            .find(|p| p.as_rule() == Rule::number)
        {
            Some(n) => {
                let n = super::semantic::quantity(n.as_str())?;
                Some(json!({"LITERAL":n}))
            }
            None => part
                .as_str()
                .ends_with("a card")
                .then(|| json!({"LITERAL":1})),
        }
    }

    /// The offer itself: `player` may let `action` happen. MEMORY `key` counts the acceptances.
    fn bid_steps(key: &str, player: &Value, group: bool, action: Value) -> Vec<Value> {
        let remember =
            |n: u64| json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":{"LITERAL":n}});
        let mut offer = json!({"op":"MAY","player":player,"body":[action,remember(1)]});
        // CR 101.4. Every player answers in turn order before anything happens.
        if group {
            offer["bind"] = json!("$bidders");
        }
        vec![remember(0), offer]
    }

    /// "[A player] may have ~ deal N damage to them. If they don't, [effect]".
    pub(super) fn bid(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let key = format!("clause.bid.{}", pair.as_span().start());
        let mut parts = pair.into_inner();
        let who = parts.next()?.as_str();
        let offer = parts.next()?;
        let outcome = parts.next()?;
        let then = parts.next()?;
        let answer = outcome.as_str();
        let group = matches!(who, "any player" | "any opponent");
        let nobody = answer.starts_with("if no ");
        // "If no one does" and "if a player does" belong to an offer to several players.
        if group != (nobody || answer.starts_with("if a player "))
            || (nobody || answer.starts_with("if a player ")) && !answer.ends_with(" does, ")
        {
            return None;
        }
        let taken = !nobody && (answer.ends_with(" does, ") || answer.ends_with(" do, "));
        let player = match who {
            "any player" => json!({"players":"ALL_PLAYERS"}),
            "any opponent" => json!({"ref":"EACH_OPPONENT"}),
            _ => self.reference(who)?,
        };
        if group && offer.as_rule() != Rule::bid_burn {
            return None;
        }
        // The rest of the sentence speaks of the player who was asked.
        if who.starts_with("target ") {
            self.recent_player = usize::try_from(player["slot"].as_u64()?).ok();
        }
        if offer.as_rule() == Rule::player_fee {
            // CR 118.12a. An action that the player takes themselves is paid like a cost.
            let cost = self.resolution_costs(offer)?;
            let body = self.sequence(vocab, then)?;
            let mut step = json!({"op":"UNLESS","payer":player,"cost":cost,"body":[]});
            step[if taken { "ifPaid" } else { "body" }] = Value::Array(body);
            return Some(vec![step]);
        }
        let amount = Self::bid_amount(&offer)?;
        let action = if offer.as_rule() == Rule::bid_burn {
            let source = if offer.as_str().starts_with("have it ") {
                self.singular_source("it")?
            } else {
                json!({"ref":"SELF"})
            };
            let struck = if group {
                json!({"ref":"BOUND","var":"$bidders"})
            } else {
                player.clone()
            };
            json!({"op":"DEAL_DAMAGE","source":source,"recipients":struck,"amount":amount})
        } else {
            json!({"op":"DRAW","player":me(),"count":amount})
        };
        let mut steps = Self::bid_steps(&key, &player, group, action);
        let body = self.sequence(vocab, then)?;
        steps.push(json!({"op":"IF","then":body,"cond":
            trigger::compare(json!({"MEMORY":key}), if taken { "one or more" } else { "no" })?}));
        Some(steps)
    }

    /// "[Effect] unless [a player] has ~ deal N damage to them".
    pub(super) fn bid_unless(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let key = format!("clause.bid.{}", pair.as_span().start());
        let first = self.slots.len();
        let mut parts = pair.clone().into_inner();
        let body = self.sequence(vocab, parts.next()?)?;
        let [step] = body.as_slice() else {
            return None;
        };
        let who = parts.next()?.as_str();
        let single = |object: &Value| {
            object["ref"] == "TARGET"
                && self.slots.len() == first + 1
                && self.slots[first]["max"] == 1
                && self.slots[first]["min"] == 1
        };
        let player = match who {
            // CR 608.2h. The controller of the one object that the effect would act on.
            "its controller" | "that creature's controller" => {
                let object = if step["op"] == "DEAL_DAMAGE" {
                    &step["recipients"]
                } else {
                    &step["objects"]
                };
                if !single(object)
                    || self.slots[first]["selector"]
                        .to_string()
                        .contains("IS_PLAYER")
                    || who.starts_with("that ")
                        && !self.slots[first]["selector"]
                            .to_string()
                            .contains("IS_CREATURE")
                {
                    return None;
                }
                json!({"ref":"CONTROLLER_OF","of":object})
            }
            "that player" => {
                let player = &step["player"];
                if !(single(player) || player["ref"] == "THAT_PLAYER") {
                    return None;
                }
                player.clone()
            }
            _ => self.reference(who)?,
        };
        let strike = parts.next();
        let amount = Self::bid_amount(
            strike
                .as_ref()
                .filter(|p| p.as_rule() == Rule::bid_strike)
                .unwrap_or(&pair),
        )?;
        let action = match strike {
            Some(blow) if blow.as_rule() == Rule::bid_strike => {
                let source = if blow.as_str().starts_with("it ") {
                    self.singular_source("it")?
                } else {
                    json!({"ref":"SELF"})
                };
                json!({"op":"DEAL_DAMAGE","source":source,"recipients":player,"amount":amount})
            }
            _ => json!({"op":"DRAW","player":me(),"count":amount}),
        };
        let mut steps = Self::bid_steps(&key, &player, false, action);
        steps.push(json!({"op":"IF","then":body,"cond":
            trigger::compare(json!({"MEMORY":key}), "no")?}));
        Some(steps)
    }
}

/// CR 301.5, 303.4. Attachments.
impl Targets {
    /// "All Equipment attached to that creature", and "target creature and all Auras attached to
    /// it", which are one group that is moved or destroyed at the same time.
    pub(super) fn attached(&mut self, target: &str) -> Option<Value> {
        let main = target
            .starts_with("target ")
            .then(|| {
                target
                    .split_once(" and all ")
                    .or_else(|| target.split_once(" and each "))
            })
            .flatten();
        let rest = match main {
            Some((_, rest)) => rest,
            None => target
                .strip_prefix("all ")
                .or_else(|| target.strip_prefix("each "))?,
        };
        let (kinds, host) = rest.rsplit_once(" attached to ")?;
        let mut group = super::selection::live_filter(
            &kinds.replace(" and/or ", " or ").replace(" and ", " or "),
            false,
        )?;
        if group["zones"] != json!(["BATTLEFIELD"]) {
            return None;
        }
        group.as_object_mut()?.remove("zones");
        let on =
            |to: &Value| json!({"op":"AND","conditions":[group,{"pred":"ATTACHED_TO","to":to}]});
        let Some((main, _)) = main else {
            let host = self.singular_source(host)?;
            let mut all = on(&host);
            all["zones"] = json!(["BATTLEFIELD"]);
            return Some(all);
        };
        let creature = main.contains("creature");
        if !(host == "it" || host == "that permanent" || host == "that creature" && creature) {
            return None;
        }
        let first = self.singular_source(main)?;
        if first["ref"] != "TARGET" {
            return None;
        }
        let mut same = first.clone();
        same["pred"] = json!("SAME_AS");
        Some(json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[same,on(&first)]}))
    }
}

/// CR 608.2h, 202.3. Qualities of one object against an amount.
impl Targets {
    /// "Its power is less than or equal to the number of Swamps you control".
    pub(super) fn scaled_condition(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner().peekable();
        let name = parts
            .next_if(|p| p.as_rule() == Rule::named_subject)
            .map_or("it", |p| p.as_str());
        let slots = self.slots.len();
        let mut subject = self.singular_source(name)?;
        let quality = attribute(parts.next()?.as_str());
        subject["attr"] = json!(quality);
        let word = parts.next_if(|p| p.as_rule() == Rule::scaled_word);
        let amount = parts.next()?;
        let mut cmp = match word.as_ref().map(|p| p.as_str()) {
            Some("less than or equal to ") => "LE",
            Some("greater than or equal to ") => "GE",
            Some("less than ") => "LT",
            Some("greater than ") => "GT",
            _ => "EQ",
        };
        let value = if amount.as_rule() == Rule::scaled_x {
            match amount.as_str() {
                "x" => {}
                _ if word.is_some() => return None,
                "x or less" => cmp = "LE",
                _ => cmp = "GE",
            }
            json!("X")
        } else if amount.as_rule() == Rule::scaled_own {
            json!({"ATTR":{"ref":"SELF","attr":quality}})
        } else {
            // "Its" twice in one comparison could name two objects.
            if amount.as_str().starts_with("its ") || amount.as_str().contains(" it") {
                return None;
            }
            self.expression(amount, None)?
        };
        // Nothing in a condition is a target.
        (self.slots.len() == slots).then_some(())?;
        Some(json!({"pred":"COMPARE","cmp":cmp,"lhs":{"ATTR":subject},"rhs":value}))
    }
}

/// "Creatures" and "creature" name the same thing. "Plains" is one word.
fn one(noun: &str) -> &str {
    if noun == "plains" {
        return noun;
    }
    noun.strip_suffix('s').unwrap_or(noun)
}

/// The number of "[things] [verb] this way".
pub(super) fn tallied(text: &str) -> Option<Value> {
    let mut items = Core::parse(Rule::tally_item, text).ok()?;
    let item = items.next().filter(|item| item.as_str() == text)?;
    let mut parts = item.into_inner();
    let noun = one(parts.next()?.as_str()).replace(' ', "_");
    let verb = parts.next()?.as_str();
    // The cards themselves stay known after a reveal, so quantity_reveal counts them.
    if (verb, noun.as_str()) == ("revealed", "card") {
        return None;
    }
    Some(json!({"MEMORY":format!("tally.{verb}.{noun}")}))
}

/// Whether every "this way" number that `ability` reads is written by one of its instructions.
pub(super) fn tallies_settled(text: &str, ability: &AbilityAST) -> bool {
    if !text.contains(" this way") {
        return true;
    }
    let Ok(value) = serde_json::to_value(ability) else {
        return false;
    };
    let whole = value.to_string();
    let keys = tally_keys(&value);
    // A later "X" that this number doesn't reach would be zero.
    if !keys.is_empty() && text.contains(", where x is ") && whole.contains("\"X\"") {
        return false;
    }
    keys.iter()
        .all(|key| whole.contains(&format!("\"key\":\"{key}\"")))
}

/// The "this way" numbers that `value` reads.
fn tally_keys(value: &Value) -> Vec<String> {
    let mut keys = match value {
        Value::Array(items) => items.iter().flat_map(tally_keys).collect(),
        Value::Object(map) => map
            .iter()
            .flat_map(|(name, item)| match item.as_str() {
                Some(key) if name == "MEMORY" && key.starts_with("tally.") => vec![key.to_owned()],
                _ => tally_keys(item),
            })
            .collect(),
        _ => vec![],
    };
    keys.sort();
    keys.dedup();
    keys
}

/// Whether `verb` is what `action` does, to cards or to permanents.
fn result_of(action: &Value, verb: &str, card: bool) -> bool {
    match action["op"].as_str() {
        Some("DISCARD") => verb == "discarded" && card,
        Some("MILL") => verb == "milled" && card,
        Some("SACRIFICE") => verb == "sacrificed" && !card,
        Some("DESTROY") => verb == "destroyed" && !card,
        Some("MOVE") => verb == "exiled" && action["toZone"] == "EXILE",
        Some("TAP_OR_UNTAP") => verb == "tapped" && action["action"] == "TAP" && !card,
        _ => false,
    }
}

/// `step` with the counted number read directly, if it is the only number of the step.
fn measured(step: &Value, key: &str, direct: &str) -> Option<Value> {
    let field = match step["op"].as_str()? {
        "CREATE_TOKEN" | "CREATE_PREDEFINED_TOKEN" | "PUT_COUNTERS" | "DRAW" => "count",
        "DEAL_DAMAGE" | "GAIN_LIFE" | "LOSE_LIFE" => "amount",
        _ => return None,
    };
    let read = json!({"MEMORY":key});
    let mut step = step.clone();
    if step[field] == read {
        step[field] = json!({"MEMORY":direct});
    } else if step[field]["MATH"]["op"] == "MUL" && step[field]["MATH"]["rhs"] == read {
        step[field]["MATH"]["rhs"] = json!({"MEMORY":direct});
    } else {
        return None;
    }
    tally_keys(&step).is_empty().then_some(step)
}

/// CR 608.2h. Instructions whose results are counted.
impl Targets {
    /// "[Do something to any number of things]. [Effect] for each [thing] [done] this way".
    pub(super) fn tally(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner().peekable();
        let offer = parts
            .next_if(|p| p.as_rule() == Rule::tally_offer)
            .is_some();
        let act = parts.next()?;
        let words = act.as_str().to_owned();
        let mut action = if act.as_rule() == Rule::tally_sweep {
            let selector = super::selection::live_filter(act.into_inner().next()?.as_str(), false)?;
            json!({"op":"CHOOSE_FROM","bind":"$selection",
                "choice":{"kind":"OBJECTS","chooser":me(),"candidates":{"SELECTOR":selector},
                    "max":{"COUNT":selector},"upTo":true},
                "body":[{"op":"MOVE","toZone":"HAND",
                    "objects":{"ref":"BOUND","var":"$selection"}}]})
        } else if act.as_rule() == Rule::select_action {
            self.select_action(act)?
        } else {
            let mut steps = self.sequence(vocab, act)?;
            (steps.len() == 1).then(|| steps.pop())??
        };
        let effect = self.sequence(vocab, parts.next()?)?;
        let keys = tally_keys(&json!(effect));
        let [key] = keys.as_slice() else {
            return None;
        };
        let (verb, noun) = key.strip_prefix("tally.")?.split_once('.')?;
        let card = noun.ends_with("card");
        // A narrower noun, such as a subtype, has to be the noun of the instruction itself.
        let known = matches!(noun, "creature" | "land" | "artifact" | "permanent");
        let named = words
            .split([' ', ','])
            .any(|word| one(word) == noun || one(word).replace("ies", "y") == noun);
        if !card && !known && !named {
            return None;
        }
        // One plain number right after one instruction needs no memory of its own.
        if !offer
            && (card || known)
            && !matches!(verb, "returned" | "revealed")
            && let [step] = effect.as_slice()
            && let Some(step) = measured(step, key, &format!("resolution.action.{verb}.{noun}"))
        {
            let done = if action["op"] == "CHOOSE_FROM" {
                &action["body"][0]
            } else {
                &action
            };
            return result_of(done, verb, card)
                .then(|| vec![json!({"op":"REPEAT","times":{"LITERAL":1},"body":[action,step]})]);
        }
        let count = |value: Value| json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":value});
        let chosen = json!({"ref":"BOUND","var":"$selection"});
        let steps = if action["op"] == "CHOOSE_FROM" {
            // Everything that was chosen has the noun of the instruction.
            let [step] = action["body"].as_array()?.as_slice() else {
                return None;
            };
            let same = match verb {
                "tapped" => step["op"] == "TAP_OR_UNTAP" && step["action"] == "TAP",
                "returned" => step["op"] == "MOVE" && step["toZone"] == "HAND",
                "exiled" => step["op"] == "MOVE" && step["toZone"] == "EXILE",
                _ => false,
            };
            if !same
                || card
                || !(named || noun == "permanent")
                || !words.contains(" any number of ")
                || verb == "tapped" && !words.contains(" untapped ")
            {
                return None;
            }
            action["body"]
                .as_array_mut()?
                .insert(0, count(json!({"COUNT":chosen})));
            vec![action]
        } else if verb == "revealed" {
            // Cards from a hand are chosen first and shown together.
            if action["op"] != "REVEAL"
                || noun != "card"
                || action["choice"]["upTo"] != true
                || action["objects"]["zones"] != json!(["HAND"])
            {
                return None;
            }
            let mut choice = action["choice"].clone();
            choice["candidates"] = json!({"SELECTOR":action["objects"]});
            choice["max"] = json!({"COUNT":action["objects"]});
            vec![
                json!({"op":"CHOOSE_FROM","bind":"$selection","choice":choice,"body":[
                    count(json!({"COUNT":chosen})),{"op":"REVEAL","objects":chosen}]}),
            ]
        } else {
            result_of(&action, verb, card).then_some(())?;
            let noun = if card || known { noun } else { "permanent" };
            vec![json!({"op":"REPEAT","times":{"LITERAL":1},"body":[action,
                    count(json!({"MEMORY":format!("resolution.action.{verb}.{noun}")}))]})]
        };
        let mut all = vec![count(json!({"LITERAL":0}))];
        if offer {
            all.push(json!({"op":"MAY","player":me(),"body":steps}));
        } else {
            all.extend(steps);
        }
        all.extend(effect);
        Some(all)
    }
}
