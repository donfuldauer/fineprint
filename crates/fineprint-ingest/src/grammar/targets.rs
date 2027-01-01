// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The selection and target-slot semantics shared by all productions.
use super::semantic::{Rule, Targets, quantity};
use serde_json::{Value, json};

// A single target slot describes an interval. Keep set choices faithful to
// the text by rejecting lists with gaps, duplicates or falling bounds.
pub(super) fn consecutive(mut numbers: impl Iterator<Item = Option<u32>>) -> Option<(u32, u32)> {
    let min = numbers.next()??;
    let mut max = min;
    for n in numbers {
        max = max.checked_add(1)?;
        if n? != max {
            return None;
        }
    }
    Some((min, max))
}

fn interval_prefix(target: &str) -> Option<(u32, u32, &str)> {
    use pest::Parser;
    let interval = super::semantic::Core::parse(Rule::target_range, target)
        .ok()?
        .next()?;
    let rest = target.strip_prefix(interval.as_str())?.strip_prefix(' ')?;
    let more = interval.as_str().ends_with(" or more");
    let (lo, hi) = consecutive(interval.into_inner().map(|p| quantity(p.as_str())))?;
    (lo > 0).then_some((lo, if more { u32::MAX } else { hi }, rest))
}

fn card_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE", "value":{"name":name}})
}

pub(super) fn permanent(text: &str) -> Option<Value> {
    if text == "luminaries" {
        return Some(card_type("Luminary"));
    }
    Some(match text.strip_suffix('s').unwrap_or(text) {
        "creature" => json!({"pred":"IS_CREATURE"}),
        "permanent" => json!({"pred":"IS_PERMANENT"}),
        "land" => card_type("Land"),
        "artifact" => card_type("Artifact"),
        "enchantment" => card_type("Enchantment"),
        "luminary" => card_type("Luminary"),
        "battle" => card_type("Battle"),
        _ => return None,
    })
}

pub(super) fn exclude_source() -> Value {
    json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}})
}

pub(super) fn controlled(by: &str) -> Value {
    json!({"pred":"CONTROLLED_BY","player":{"ref":by}})
}

// Vocabulary is closed over all tabletop subtype groups. Use exact words
// before plurals so that names ending in "s" do not lose a letter.
pub(crate) fn subtype(word: &str) -> Option<&'static str> {
    use std::{collections::BTreeMap, sync::OnceLock};
    static TERMS: OnceLock<BTreeMap<String, &'static str>> = OnceLock::new();
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().ok()?;
    TERMS
        .get_or_init(|| {
            let mut terms = BTreeMap::new();
            for group in &vocab.subtype_groups {
                for name in &group.subtypes {
                    let singular = name.to_ascii_lowercase();
                    let plural = match singular.as_str() {
                        "elf" => "elves".into(),
                        "wolf" => "wolves".into(),
                        "werewolf" => "werewolves".into(),
                        "dwarf" => "dwarves".into(),
                        "mouse" => "mice".into(),
                        "ox" => "oxen".into(),
                        "fungus" => "fungi".into(),
                        "child" => "children".into(),
                        "goose" => "geese".into(),
                        "hero" => "heroes".into(),
                        _ if singular.ends_with('y')
                            && singular
                                .as_bytes()
                                .iter()
                                .rev()
                                .nth(1)
                                .is_some_and(|c| !b"aeiou".contains(c)) =>
                        {
                            format!("{}ies", &singular[..singular.len() - 1])
                        }
                        _ if singular.ends_with(['s', 'x', 'z'])
                            || singular.ends_with("ch")
                            || singular.ends_with("sh") =>
                        {
                            format!("{singular}es")
                        }
                        _ => format!("{singular}s"),
                    };
                    terms.entry(plural).or_insert(name.as_str());
                    terms.insert(singular, name.as_str());
                }
            }
            terms
        })
        .get(word)
        .copied()
}

fn not(value: Value) -> Value {
    json!({"op":"NOT","condition":value})
}

fn combine(op: &str, mut parts: Vec<Value>) -> Option<Value> {
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(json!({"op":op,"conditions":parts})),
    }
}

// A permanent *card* or *spell* is characterized by its types. IS_PERMANENT
// would always be false away from the battlefield.
fn name(text: &str, card: bool) -> Option<Value> {
    // CR 700.12. This disjunction describes a quality of one object,
    // not a sum of independent counts for each of its creature types.
    if matches!(text, "outlaw" | "outlaws") {
        return combine(
            "OR",
            ["Assassin", "Mercenary", "Pirate", "Rogue", "Warlock"]
                .map(|name| json!({"pred":"HAS_SUBTYPE","value":{"name":name}}))
                .into(),
        );
    }
    if card && matches!(text, "permanent" | "permanents") {
        return combine(
            "OR",
            [
                "Creature",
                "Artifact",
                "Enchantment",
                "Land",
                "Battle",
                "Luminary",
            ]
            .map(card_type)
            .into(),
        );
    }
    if let Some(value) = permanent(text) {
        return Some(value);
    }
    Some(match text {
        "instant" | "instants" if card => card_type("Instant"),
        "sorcery" | "sorceries" if card => card_type("Sorcery"),
        "kindred" if card => card_type("Kindred"),
        "token" | "tokens" if !card => json!({"pred":"IS_TOKEN"}),
        other => json!({"pred":"HAS_SUBTYPE","value":{"name":subtype(other)?}}),
    })
}

fn adjective(word: &str, card: bool) -> Option<Value> {
    let (neg, word) = word
        .strip_prefix("non")
        .map_or((false, word), |x| (true, x));
    let word = word.strip_prefix('-').unwrap_or(word);
    let predicate = match word {
        "white" | "blue" | "black" | "red" | "green" => {
            json!({"pred":"HAS_COLOR","value":{"name":word}})
        }
        "colorless" => json!({"pred":"IS_COLORLESS"}),
        // CR 700.16. Keep the color disjunction inside the conjunction.
        "worthy" => json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}},
            not(json!({"pred":"HAS_SUBTYPE","value":{"name":"Villain"}})),
            {"op":"OR","conditions":[{"pred":"HAS_COLOR","value":{"name":"red"}},
            {"pred":"HAS_COLOR","value":{"name":"white"}}]}]}),
        // CR 700.6.
        "historic" => json!({"op":"OR","conditions":[card_type("Artifact"),
            {"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}},
            {"pred":"HAS_SUBTYPE","value":{"name":"Saga"}}]}),
        "multicolored" => json!({"pred":"IS_MULTICOLORED"}),
        "monocolored" => combine(
            "AND",
            vec![
                not(json!({"pred":"IS_COLORLESS"})),
                not(json!({"pred":"IS_MULTICOLORED"})),
            ],
        )?,
        "basic" | "legendary" | "snow" | "world" => {
            let canonical = fineprint_dsl::vocab::RulesVocabulary::bundled()
                .ok()?
                .supertypes
                .iter()
                .find(|s| s.eq_ignore_ascii_case(word))?;
            json!({"pred":"HAS_SUPERTYPE","value":{"name":canonical}})
        }
        "attacking" | "blocking" | "blocked" | "unblocked" | "untapped" | "tapped"
        | "face-down" | "face-up"
            if !card =>
        {
            json!({"pred":word.replace('-',"_").to_ascii_uppercase()})
        }
        other => name(other, card)?,
    };
    Some(if neg { not(predicate) } else { predicate })
}

fn noun(text: &str, card: bool) -> Option<Vec<Value>> {
    if let Some(value) = name(text, card) {
        return Some(vec![value]);
    }
    let Some((modifiers, head)) = text.rsplit_once(' ') else {
        return card.then(|| adjective(text, true).map(|a| vec![a]))?;
    };
    let mut predicates = vec![name(head, card)?];
    if let Some(value) = name(modifiers, card) {
        predicates.push(value);
    } else {
        for word in modifiers.split(' ').map(|w| w.trim_end_matches(',')) {
            predicates.push(adjective(word, card)?);
        }
    }
    Some(predicates)
}

fn nouns(text: &str, card: bool) -> Option<Vec<Value>> {
    // Alternatives sharing their final noun, e.g. "attacking or blocking
    // creature", differ from a list of independently qualified types.
    let either = text.replace(" and/or ", " or ");
    let text = either.as_str();
    if let Some((prefix, rest)) = text.split_once(" or ")
        && let Some((last, head)) = rest.split_once(' ')
    {
        let alternatives = prefix
            .trim_end_matches(',')
            .split(", ")
            .chain([last])
            .collect::<Vec<_>>();
        if alternatives.iter().all(|word| {
            matches!(
                *word,
                "attacking"
                    | "blocking"
                    | "blocked"
                    | "unblocked"
                    | "untapped"
                    | "tapped"
                    | "white"
                    | "blue"
                    | "black"
                    | "red"
                    | "green"
            )
        }) {
            let mut predicates = noun(head, card)?;
            let choices = alternatives
                .into_iter()
                .map(|word| adjective(word, card))
                .collect::<Option<Vec<_>>>()?;
            predicates.push(combine("OR", choices)?);
            return Some(predicates);
        }
    }
    if let Some((before, last)) = text.split_once(" or ") {
        let mut arms = Vec::new();
        for item in before.trim_end_matches(',').split(", ").chain([last]) {
            arms.push(combine("AND", noun(item, card)?)?);
        }
        return Some(vec![combine("OR", arms)?]);
    }
    noun(text, card)
}

// CR 608.2h. Leave live comparisons in the selector so target
// legality is evaluated again when the effect resolves (CR 608.2b).
fn quality_amount(text: &str) -> Option<Value> {
    let (offset, base) = text
        .split_once(" plus ")
        .map_or((None, text), |(offset, base)| (Some(offset), base));
    let value = quality_base(base)?;
    if let Some(number) = offset {
        let n = quantity(number)?;
        return Some(json!({"MATH":{"op":"ADD","lhs":{"LITERAL":n},"rhs":value}}));
    }
    Some(value)
}

fn quality_base(text: &str) -> Option<Value> {
    if text.starts_with("the ") && !text.starts_with("the number of ") {
        use pest::Parser;
        let value = super::semantic::Core::parse(Rule::power_aggregate, text)
            .ok()?
            .next()?;
        if value.as_str() != text {
            return None;
        }
        return super::statics::stat_value(value);
    }
    if text == "x" {
        return Some(json!("X"));
    }
    if let Some(attribute) = text.strip_prefix("~'s ") {
        let attr = match attribute {
            "power" => "POWER",
            "toughness" => "TOUGHNESS",
            "mana value" => "MANA_VALUE",
            _ => return None,
        };
        return Some(json!({"ATTR":{"ref":"SELF","attr":attr}}));
    }
    if let Some(group) = text.strip_prefix("the number of ") {
        if let Some(kind) = group.strip_suffix(" counters on ~") {
            return Some(json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind}}}));
        }
        return super::statics::collection(group);
    }
    Some(json!({"LITERAL":quantity(text)?}))
}

pub(super) fn value_constraint(text: &str) -> Option<Value> {
    if let Some(symbol) = text
        .strip_suffix(" in its mana cost")
        .or_else(|| text.strip_suffix(" in their mana costs"))
    {
        let canonical = symbol.to_ascii_uppercase();
        let cost = fineprint_dsl::mana::ManaCostDSL::parse(&canonical).ok()?;
        if cost.symbols().len() != 1 {
            return None;
        }
        return Some(json!({"pred":"HAS_MANA_SYMBOL","symbol":canonical}));
    }
    if text == "a basic land type" {
        // Test subtypes independently of the Basic supertype.
        let terms = ["Plains", "Island", "Swamp", "Mountain", "Forest"]
            .map(|kind| json!({"pred":"HAS_SUBTYPE","value":{"name":kind}}));
        return Some(json!({"op":"OR","conditions":terms}));
    }
    if let Some((attribute, rest)) =
        ["mana value", "power", "toughness"]
            .into_iter()
            .find_map(|kind| {
                text.strip_prefix(kind)?
                    .strip_prefix(' ')
                    .map(|rest| (kind, rest))
            })
    {
        let (cmp, amount) = [
            ("less than or equal to ", "LE"),
            ("greater than or equal to ", "GE"),
            ("less than ", "LT"),
            ("greater than ", "GT"),
            ("equal to ", "EQ"),
            ("at least ", "GE"),
            ("at most ", "LE"),
        ]
        .into_iter()
        .find_map(|(prefix, op)| rest.strip_prefix(prefix).map(|amount| (op, amount)))
        .or_else(|| {
            [
                (" or less", "LE"),
                (" or more", "GE"),
                (" or greater", "GE"),
            ]
            .into_iter()
            .find_map(|(suffix, op)| rest.strip_suffix(suffix).map(|amount| (op, amount)))
        })
        .unwrap_or(("EQ", rest));
        let pred = attribute.replace(' ', "_").to_ascii_uppercase();
        if cmp == "EQ"
            && let Some((a, b)) = amount.split_once(" or ")
        {
            let terms = [a, b]
                .into_iter()
                .map(|n| Some(json!({"pred":pred,"cmp":"EQ","value":{"LITERAL":quantity(n)?}})))
                .collect::<Option<Vec<_>>>()?;
            return Some(json!({"op":"OR","conditions":terms}));
        }
        let value = quality_amount(amount)?;
        return Some(json!({"pred":pred,"value":value,"cmp":cmp}));
    }
    // CR 122.1. Without a named type, any positive counter suffices.
    if matches!(
        text,
        "a counter on it" | "a counter on them" | "counters on it" | "counters on them"
    ) {
        return Some(json!({"pred":"HAS_DESIGNATION","kind":"HAS_COUNTERS"}));
    }
    if let Some(kind) = text
        .strip_suffix(" counters on it")
        .or_else(|| text.strip_suffix(" counters on them"))
    {
        if let Some((amount, kind)) = kind.split_once(" or more ") {
            let value = json!({"LITERAL":quantity(amount)?});
            return Some(json!({"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":value}));
        }
        if let Some((amount, kind)) = kind
            .strip_prefix("fewer than ")
            .and_then(|rest| rest.split_once(' '))
        {
            let value = json!({"LITERAL":quantity(amount)?});
            return Some(json!({"pred":"HAS_COUNTER","kind":kind,"cmp":"LT","value":value}));
        }
        (kind.split(' ').count() <= 2 && !kind.contains(" than ")).then_some(())?;
        // "Two counters" is a number without a kind.
        quantity(kind.split(' ').next()?).is_none().then_some(())?;
        return Some(json!({"pred":"HAS_COUNTER","kind":kind}));
    }
    if let Some(counter) = text.strip_prefix("a ")
        && let Some(kind) = counter
            .strip_suffix(" counter on it")
            .or_else(|| counter.strip_suffix(" counter on them"))
    {
        return Some(json!({"pred":"HAS_COUNTER","kind":kind}));
    }
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().ok()?;
    let keyword = |word: &str| {
        let id = match word {
            "plainswalk" | "islandwalk" | "swampwalk" | "mountainwalk" | "forestwalk" => {
                word.to_ascii_uppercase()
            }
            _ => vocab
                .keyword_abilities
                .iter()
                .find(|k| k.name.eq_ignore_ascii_case(word))?
                .id
                .clone(),
        };
        Some(json!({"pred":"HAS_KEYWORD","keyword":id}))
    };
    if let Some((a, b)) = text.split_once(" or ") {
        return Some(json!({"op":"OR","conditions":[keyword(a)?,keyword(b)?]}));
    }
    keyword(text)
}

pub(super) fn shared_attr(text: &str) -> Option<&'static str> {
    Some(match text {
        "a color" => "COLOR",
        "a card type" => "CARD_TYPE",
        "a creature type" => "CREATURE_TYPE",
        "a permanent type" => "PERMANENT_TYPE",
        "a land type" => "LAND_TYPE",
        "a name" => "NAME",
        _ => return None,
    })
}

fn turn_filter(text: &str) -> Option<(&str, Value)> {
    let (head, clause) = text.strip_suffix(" this turn")?.rsplit_once(" that ")?;
    let condition = match clause {
        "entered" | "entered the battlefield" => json!({"pred":"ENTERED_THIS_TURN"}),
        "attacked" => json!({"pred":"HAS_DESIGNATION","kind":"attackedThisTurn"}),
        _ => {
            let (kind, relation) = clause.split_once("damage")?;
            let (verb, combat) = if let Some(verb) = kind.strip_suffix(" noncombat ") {
                (verb, Some(false))
            } else if let Some(verb) = kind.strip_suffix(" combat ") {
                (verb, Some(true))
            } else {
                (kind.strip_suffix(' ')?, None)
            };
            let role = match (verb, relation) {
                ("dealt", "") => "DEALT",
                ("dealt", " to you") => "DEALT_TO_CONTROLLER",
                ("dealt", " to an opponent") => "DEALT_TO_OPPONENT",
                ("dealt", " to a player") => "DEALT_TO_PLAYER",
                ("dealt", " to ~") => "DEALT_TO_SOURCE",
                ("was dealt" | "were dealt" | "has been dealt" | "have been dealt", "") => {
                    "RECEIVED"
                }
                ("was dealt" | "were dealt" | "has been dealt" | "have been dealt", " by ~") => {
                    "RECEIVED_FROM_SOURCE"
                }
                _ => return None,
            };
            let mut predicate = json!({"pred":"DAMAGE_THIS_TURN","role":role});
            if let Some(value) = combat {
                predicate["combat"] = json!(value);
            }
            predicate
        }
    };
    Some((head, condition))
}

// CR 508.1b. "Attacking you" is narrower than "attacking you or
// a Luminary you control". Battles and their protectors are distinct.
fn attack_recipient(text: &str) -> Option<(&str, Value)> {
    let (head, recipient) = text.rsplit_once(" attacking ")?;
    let condition = match recipient {
        "you" => json!({"pred":"ATTACKING_PLAYER","player":{"ref":"CONTROLLER"}}),
        "an opponent" | "your opponents" => {
            json!({"pred":"ATTACKING_PLAYER","player":{"ref":"EACH_OPPONENT"}})
        }
        "you or a luminary you control"
        | "you or luminaries you control"
        | "you and/or luminaries you control"
        | "your opponents and/or luminaries they control" => {
            let recipient = if recipient.starts_with("your opponents") {
                "EACH_OPPONENT"
            } else {
                "CONTROLLER"
            };
            json!({"op":"OR","conditions":[
                {"pred":"ATTACKING_PLAYER","player":{"ref":recipient}},
                {"pred":"ATTACKING_LUMINARY","player":{"ref":recipient}}
            ]})
        }
        _ => return None,
    };
    let noun = [" that's", " that are", " that is"]
        .into_iter()
        .find_map(|word| head.strip_suffix(word))
        .unwrap_or(head);
    Some((noun, condition))
}

// An assignment has a direction. "Blocking or blocked by" includes only
// creatures paired with the referenced permanent, not other combatants.
fn combat_relation(text: &str) -> Option<(&str, Value)> {
    let (head, reference) = [
        (" ~", "SELF"),
        (" enchanted creature", "ENCHANTED"),
        (" equipped creature", "EQUIPPED"),
        (" it", "BOUND"),
    ]
    .into_iter()
    .find_map(|(word, reference)| text.strip_suffix(word).map(|prefix| (prefix, reference)))?;
    let predicate = |name: &str| {
        let mut v = json!({"pred":name,"ref":reference});
        if reference == "BOUND" {
            v["var"] = json!("$triggerSubject");
        }
        v
    };
    let (head, condition) = if let Some(rest) = head
        .strip_suffix(" blocking or blocked by")
        .or_else(|| head.strip_suffix(" blocked by or blocking"))
    {
        (
            rest,
            json!({"op":"OR","conditions":[predicate("BLOCKS"),predicate("BLOCKED_BY")]}),
        )
    } else if let Some(rest) = head.strip_suffix(" blocked by") {
        (rest, predicate("BLOCKED_BY"))
    } else {
        (head.strip_suffix(" blocking")?, predicate("BLOCKS"))
    };
    let noun = [" that's", " that are", " that is"]
        .into_iter()
        .find_map(|word| head.strip_suffix(word))
        .unwrap_or(head);
    Some((noun, condition))
}

// Strip postfixes independently. Both "creature you control with flying" and
// "creature with flying you control" have the same intersection of predicates.
fn postfix(text: &str) -> Option<(&str, Vec<Value>)> {
    postfix_of(text, false)
}

/// `live` says whether the group is of permanents as they are now, with their attachments.
fn postfix_of(mut text: &str, live: bool) -> Option<(&str, Vec<Value>)> {
    let mut restrictions = Vec::new();
    for _ in 0..2 {
        // A trailing controller in the count belongs to that count, not
        // to the candidate being compared with it.
        if let Some((head, condition)) = super::group_forms::quality(text, live) {
            restrictions.push(condition);
            text = head;
        } else if let Some((head, quality)) = text.split_once(" with ")
            && quality.contains(" the number of ")
        {
            restrictions.push(value_constraint(quality)?);
            text = head;
        } else if let Some((head, condition)) =
            attack_recipient(text).or_else(|| combat_relation(text))
        {
            restrictions.push(condition);
            text = head;
        } else if let Some(head) = text.strip_suffix(" your team controls") {
            restrictions.push(json!({"pred":"CONTROLLED_BY","player":{"players":"YOUR_TEAM"}}));
            text = head;
        } else if let Some((head, by)) = [
            (" you control", "CONTROLLER"),
            (" defending player controls", "DEFENDING_PLAYER"),
            (" you don't control", ""),
            (" an opponent controls", "EACH_OPPONENT"),
            (" your opponents control", "EACH_OPPONENT"),
            (" opponents control", "EACH_OPPONENT"),
        ]
        .into_iter()
        .find_map(|(suffix, by)| text.strip_suffix(suffix).map(|head| (head, by)))
        {
            restrictions.push(if by.is_empty() {
                not(controlled("CONTROLLER"))
            } else {
                controlled(by)
            });
            text = head;
        } else if let Some((head, relation)) = [
            " you control but don't own",
            " you own but don't control",
            " you own or control",
            " you control or own",
            " you don't own",
            " you own",
        ]
        .into_iter()
        .find_map(|s| text.strip_suffix(s).map(|head| (head, s)))
        {
            let owned = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            let controlled = controlled("CONTROLLER");
            restrictions.push(match relation {
                " you control but don't own" => combine("AND", vec![controlled, not(owned)])?,
                " you own but don't control" => combine("AND", vec![owned, not(controlled)])?,
                " you own or control" | " you control or own" => {
                    combine("OR", vec![owned, controlled])?
                }
                " you don't own" => not(owned),
                _ => owned,
            });
            text = head;
        } else if let Some(head) = text.strip_suffix(" you neither own nor control") {
            restrictions.push(not(controlled("CONTROLLER")));
            restrictions.push(not(
                json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}),
            ));
            text = head;
        } else if let Some((head, predicate)) = turn_filter(text) {
            restrictions.push(predicate);
            text = head;
        } else if let Some((head, pred, key)) = [
            (" of the chosen type", "HAS_SUBTYPE", "$chosenType"),
            (" of that type", "HAS_SUBTYPE", "$chosenType"),
            (" of that color", "HAS_COLOR", "$chosenColor"),
            (" of the chosen color", "HAS_COLOR", "$chosenColor"),
            (" with the chosen name", "HAS_NAME", "$chosenName"),
        ]
        .into_iter()
        .find_map(|(suffix, pred, key)| text.strip_suffix(suffix).map(|head| (head, pred, key)))
        {
            let term = json!({"pred":pred,"value":{"chosen":key}});
            if let Some(main) = head
                .strip_suffix(" that aren't")
                .or_else(|| head.strip_suffix(" that isn't"))
            {
                restrictions.push(not(term));
                text = main;
            } else {
                restrictions.push(term);
                text = head;
            }
        } else if let Some(head) = text.strip_suffix(" named ~") {
            // CR 201.5. "Named" refers to printed text. bind_search_name
            // checks the original spelling and replaces the name marker.
            let named = json!({"pred":"HAS_NAME","value":{"name":"~"}});
            if let Some(kind) = head.strip_suffix(" not") {
                restrictions.push(not(named));
                text = kind;
            } else {
                restrictions.push(named);
                text = head;
            }
        } else if let Some((head, source)) = text.split_once(" with the same name as ") {
            // CR 201.2b. Compare live names, including those of copies.
            let reference = match source {
                "~" => "SELF",
                "enchanted creature" => "ENCHANTED",
                "equipped creature" => "EQUIPPED",
                _ => return None,
            };
            restrictions.push(json!({"pred":"SHARES","attr":"NAME","with":{"ref":reference}}));
            text = head;
        } else if let Some((head, relation)) = text
            .split_once(" that shares ")
            .or_else(|| text.split_once(" that share "))
        {
            let (attr, source) = relation.split_once(" with ")?;
            let reference = match source {
                "~" => "SELF",
                "enchanted creature" => "ENCHANTED",
                "equipped creature" => "EQUIPPED",
                _ => return None,
            };
            restrictions
                .push(json!({"pred":"SHARES","attr":shared_attr(attr)?,"with":{"ref":reference}}));
            text = head;
        } else if let Some((head, quality)) = text
            .split_once(" with ")
            .or_else(|| text.split_once(" that have "))
            .or_else(|| text.split_once(" that has "))
        {
            restrictions.push(value_constraint(quality)?);
            text = head;
        } else if let Some((head, quality)) = text.split_once(" without ") {
            restrictions.push(not(value_constraint(quality)?));
            text = head;
        } else {
            break;
        }
    }
    Some((text, restrictions))
}

pub(crate) fn filter(text: &str, another: bool) -> Option<Value> {
    filter_of(text, another, false)
}

fn filter_of(text: &str, another: bool, live: bool) -> Option<Value> {
    let (text, mut restrictions) = postfix_of(text, live)?;
    let (text, other) = text
        .strip_prefix("other ")
        .map_or((text, another), |n| (n, true));
    let text = if let Some((noun, kind)) = [
        ("stickered ", "STICKERED"),
        ("renowned ", "Renowned"),
        ("monstrous ", "Monstrous"),
        ("suspected ", "Suspected"),
    ]
    .iter()
    .find_map(|(word, kind)| Some((text.strip_prefix(word)?, kind)))
    {
        restrictions.push(json!({"pred":"HAS_DESIGNATION","kind":kind}));
        noun
    } else {
        text
    };
    let mut conditions = nouns(text, false)?;
    conditions.append(&mut restrictions);
    if other {
        conditions.push(exclude_source());
    }
    let mut selector = combine("AND", conditions)?;
    selector["zones"] = json!(["BATTLEFIELD"]);
    Some(selector)
}

// Attachment predicates require the live battlefield. They are not
// available to look-back triggers, card filters or printed characteristics.
pub(crate) fn live_filter(text: &str, another: bool) -> Option<Value> {
    let Some((prefix, rest)) = text.split_once(' ') else {
        return filter_of(text, another, true);
    };
    let state = prefix.strip_prefix("un").unwrap_or(prefix);
    if !matches!(state, "equipped" | "enchanted" | "modified") {
        return filter_of(text, another, true);
    }
    let mut target = filter_of(rest, another, true)?;
    target.as_object_mut()?.remove("zones");
    let modifier = json!({"pred":"HAS_DESIGNATION","kind":state.to_ascii_uppercase()});
    let modifier = if prefix == state {
        modifier
    } else {
        not(modifier)
    };
    Some(json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[target,modifier]}))
}

pub(crate) fn typed_card(text: &str) -> Option<Value> {
    if text.is_empty() {
        return Some(json!({"pred":"IS_CARD_OR_TOKEN"}));
    }
    combine("AND", nouns(text, true)?)
}

pub(super) fn library_card(kind: &str, quality: &str, optional: bool) -> Option<Value> {
    let mut selector = if kind.is_empty() && quality.is_empty() && !optional {
        // Only an unrestricted quantity obliges the player to find cards.
        json!({})
    } else {
        let (rest, mut filters) = postfix(quality)?;
        if !rest.is_empty() {
            return None;
        }
        if !kind.is_empty() || filters.is_empty() {
            filters.insert(0, typed_card(kind)?);
        }
        combine("AND", filters)?
    };
    selector["zones"] = json!(["LIBRARY"]);
    Some(selector)
}

pub(super) fn spell_filter(text: &str) -> Option<Value> {
    if matches!(text, "land" | "lands") {
        return None;
    }
    let mut selector = typed_card(text)?;
    selector["zones"] = json!(["STACK"]);
    Some(selector)
}

fn select(kind: &str, another: bool) -> Option<Value> {
    let (noun, mut constraints) = postfix(kind)?;
    let noun = noun.strip_suffix('s').unwrap_or(noun);
    let (zone, mut parts) = if let Some(word) = noun.strip_suffix("spell") {
        let mut spell = spell_filter(word.trim_end())?;
        spell.as_object_mut()?.remove("zones");
        ("STACK", vec![spell])
    } else if let Some(card) = noun.strip_suffix("card") {
        (
            "GRAVEYARD",
            vec![
                json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}),
                typed_card(card.trim_end())?,
            ],
        )
    } else {
        return live_filter(kind, another);
    };
    parts.append(&mut constraints);
    if another {
        parts.push(exclude_source());
    }
    let mut selector = combine("AND", parts)?;
    selector["zones"] = json!([zone]);
    Some(selector)
}

/// Whether the slot takes players and nothing else.
fn holds_player(slot: &Value) -> bool {
    let sel = &slot["selector"];
    sel["pred"] == "IS_PLAYER" || sel["op"] == "AND" && sel["conditions"][0]["pred"] == "IS_PLAYER"
}

/// "Another target creature", but not "another target", which can be a player.
fn another_object(target: &str) -> bool {
    target.strip_prefix("another target ").is_some_and(|noun| {
        !["player", "opponent"].iter().any(|who| {
            noun.starts_with(who)
                || noun.contains(&format!(" or {who}"))
                || noun.contains(&format!(", {who}"))
        })
    })
}

// Reading the last controller of a destroyed permanent does not move
// it or permit a later action to use the new object in its graveyard.
/// A slot whose selector names the target before it gets that as a relation to it: "another target
/// creature that player controls" (CR 601.2c).
pub(super) fn relate_slots(slots: &mut [Value]) {
    for at in 1..slots.len() {
        let (before, rest) = slots.split_at_mut(at);
        let (earlier, slot) = (&before[at - 1], &mut rest[0]);
        // A target of an earlier step is held until the slots have their last numbers.
        let players = ["TARGET", "HELD_TARGET"].map(|name| {
            let target = json!({"ref":name,"slot":earlier["slot"]});
            [target.clone(), json!({"ref":"CONTROLLER_OF","of":target})]
        });
        let players = players.concat();
        let previous = match slot["previous"].as_str() {
            Some("DIFFERENT") => json!({"different":true,"sameController":true}),
            None if slot["previous"].is_null() => json!("SAME_CONTROLLER"),
            _ => continue,
        };
        if earlier["min"] == 1
            && earlier["max"] == 1
            && take_controller(&mut slot["selector"], &players)
        {
            slot["previous"] = previous;
        }
    }
}

/// Takes the tests for control by one of `players` out of the conditions that all have to hold.
fn take_controller(node: &mut Value, players: &[Value]) -> bool {
    if node["op"] != "AND" {
        return false;
    }
    let Some(tests) = node["conditions"].as_array_mut() else {
        return false;
    };
    let count = tests.len();
    if count > 1 {
        tests.retain(|p| p["pred"] != "CONTROLLED_BY" || !players.contains(&p["player"]));
    }
    let mut taken = tests.len() < count;
    for test in tests {
        taken |= take_controller(test, players);
    }
    taken
}

// Require the noun to agree with the entire previous target selector.
pub(super) fn entails_type(filter: &Value, noun: &str) -> bool {
    if let Some(conditions) = filter["conditions"].as_array() {
        return match filter["op"].as_str() {
            Some("AND") => conditions.iter().any(|part| entails_type(part, noun)),
            Some("OR") => {
                !conditions.is_empty() && conditions.iter().all(|part| entails_type(part, noun))
            }
            _ => false,
        };
    }
    match filter["pred"].as_str() {
        Some("IS_CREATURE") => noun == "creature",
        Some("HAS_CARD_TYPE") => filter["value"]["name"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(noun)),
        Some("HAS_SUBTYPE") => {
            fineprint_dsl::vocab::RulesVocabulary::bundled().is_ok_and(|vocab| {
                vocab.subtype_groups.iter().any(|group| {
                    group.card_types.len() == 1
                        && group.card_types[0].eq_ignore_ascii_case(noun)
                        && group
                            .subtypes
                            .iter()
                            .any(|name| filter["value"]["name"] == *name)
                })
            })
        }
        _ => false,
    }
}

impl Targets {
    pub(super) fn prior_relation(&self, noun: &str) -> Option<Value> {
        let slot = self.recent_object?;
        let target = self.slots.get(slot)?;
        let filter = &target["selector"];
        match filter["zones"][0].as_str()? {
            "STACK"
                if noun == "spell"
                    && (target.get("stackKind").is_none() || target["stackKind"] == "SPELL") => {}
            "BATTLEFIELD" if noun == "permanent" || entails_type(filter, noun) => (),
            "GRAVEYARD" if noun == "card" => (),
            _ => return None,
        }
        Some(json!({"ref":"TARGET","slot":slot}))
    }

    // These operations keep an explicitly named permanent on the
    // battlefield. A following "it" denotes that same object without
    // adding a target or looking through a previous zone change.
    fn named_antecedent(rule: Rule, text: &str) -> Option<&'static str> {
        let subject = match rule {
            Rule::temporary_form => {
                let (before, _) = text.split_once(" becomes ")?;
                if before.starts_with("until ") {
                    before.split_once(", ")?.1
                } else if before.starts_with("choose a ") {
                    before.split_once(". ")?.1
                } else {
                    before
                }
            }
            Rule::pump => {
                text.split_once(" gets ")
                    .or_else(|| text.split_once(" gains "))?
                    .0
            }
            Rule::tap_object => text
                .strip_prefix("untap ")
                .or_else(|| text.strip_prefix("tap "))?,
            Rule::put => text.rsplit_once(" on ")?.1,
            Rule::remove => text.rsplit_once(" from ")?.1,
            Rule::transform_object => text
                .strip_prefix("transform ")
                .or_else(|| text.strip_prefix("convert "))?,
            _ => return None,
        };
        match subject {
            "~" => Some("SELF"),
            "^" => Some("GRANT_SOURCE"),
            "enchanted creature" | "enchanted permanent" => Some("ENCHANTED"),
            "equipped creature" => Some("EQUIPPED"),
            _ => None,
        }
    }

    /// Never carry a singular antecedent out of an optional, conditional or multi-target
    /// clause. A transfer leaves only last-known characteristics, not a live target.
    pub(super) fn track_subject(&mut self, start: usize, clause_kind: Rule, text: &str) {
        // damage_forms.rs has already noted what its passage names.
        if clause_kind == Rule::damage_passage {
            return;
        }
        self.recent_group = (matches!(
            clause_kind,
            Rule::tap_object | Rule::distribution | Rule::put | Rule::remove | Rule::pump
        ) && self.slots.len() == start + 1
            && self.slots[start]["max"].as_u64().is_some_and(|n| n > 1))
        .then_some(start);
        // Tapping or changing control of the same object does not
        // replace it. A subsequent "it" keeps the existing target slot.
        let same_object = match clause_kind {
            Rule::tap_object => matches!(
                text,
                "tap that creature"
                    | "untap that creature"
                    | "tap that permanent"
                    | "untap that permanent"
            ),
            Rule::control_change => {
                text.starts_with("gain control of it ")
                    || text.starts_with("gain control of that creature ")
                    || text.starts_with("gain control of that permanent ")
            }
            _ => false,
        };
        if self.slots.len() == start
            && (text.starts_with("it ") || text.ends_with(" it") || same_object)
        {
            self.recent_moved |= matches!(
                clause_kind,
                Rule::destroy
                    | Rule::exile
                    | Rule::bounce
                    | Rule::move_library
                    | Rule::sacrifice_effect
            );
            return;
        }
        self.recent_object = None;
        self.recent_permanent = (self.slots.len() == start && self.declared_object.is_none())
            .then(|| Self::named_antecedent(clause_kind, text))
            .flatten();
        self.recent_player = None;
        self.recent_moved = false;
        if clause_kind == Rule::control_change
            && (text.starts_with("target player gains control of ")
                || text.starts_with("target opponent gains control of "))
        {
            self.recent_player = Some(start);
            if self.slots.len() == start + 2 && self.slots[start + 1]["max"] == 1 {
                self.recent_object = Some(start + 1);
            }
            return;
        }
        if self.slots.len() != start + 1 || self.slots[start]["max"] != 1 {
            return;
        }
        match clause_kind {
            // The singular destination, not the attachment, is "that creature".
            Rule::attach
                if text.split_once(" to ").is_some_and(|(_, destination)| {
                    destination.starts_with("target creature")
                        || destination.starts_with("up to one target creature")
                }) =>
            {
                self.recent_object = Some(start)
            }
            Rule::empty_yard
            | Rule::hand_action
            | Rule::actor_steps
            | Rule::player_option
            | Rule::library_sequence
                if text.contains("target ") =>
            {
                self.recent_player = Some(start)
            }
            Rule::draw
            | Rule::turn_action
            | Rule::shuffle_player
            | Rule::life_total
            | Rule::life
            | Rule::mill
            | Rule::discard_cards
            | Rule::player_counters
            | Rule::sacrifice_effect
                if text.starts_with("target ") =>
            {
                self.recent_player = Some(start)
            }
            Rule::put
            | Rule::remove
            | Rule::pump
            | Rule::regenerate
            | Rule::forbid_regeneration_turn
            | Rule::withdraw
            | Rule::tap_withdraw
            | Rule::combat_limit
            | Rule::skip_untap
            | Rule::double_stats
            | Rule::switch_pt
            | Rule::tap_object
            | Rule::stack_action
            | Rule::paired_counters
            | Rule::control_change => self.recent_object = Some(start),
            Rule::destroy
            | Rule::yard_move
            | Rule::yard_exile
            | Rule::exile
            | Rule::bounce
            | Rule::move_library
            | Rule::counter_mixed
            | Rule::colored_target
            | Rule::small_target
            | Rule::counter_spell => {
                self.recent_object = Some(start);
                self.recent_moved = true;
            }
            Rule::damage
                if text.ends_with("target player") || text.ends_with("target opponent") =>
            {
                self.recent_player = Some(start)
            }
            Rule::damage if text.contains("to target creature") && !text.contains(" or ") => {
                self.recent_object = Some(start)
            }
            _ => (),
        }
    }

    // CR 115.3, 608.2b. Each instance of "target" names a separate
    // slot, but the single simultaneous action affects each object once.
    pub(super) fn joined_targets(
        &mut self,
        pair: pest::iterators::Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut conditions = vec![];
        for object in pair.into_inner() {
            // SAME_AS matches any member of a reference. Each phrase
            // retains its own range, and a repeated object is used once.
            let first = self.slots.len();
            let mut test = self.reference(object.as_str())?;
            if test["ref"] != "TARGET" || self.slots.len() != first + 1 {
                return None;
            }
            test["pred"] = json!("SAME_AS");
            conditions.push(test);
        }
        Some(json!({"op":"OR","conditions":conditions}))
    }

    pub(super) fn require_anchor(&self, player: bool) -> Option<()> {
        let last = self.slots.get(self.first_slot..)?.last()?;
        if last["min"] != 1
            || last["max"] != 1
            || ["previous", "xBound", "ifCost", "perOpponent"]
                .iter()
                .any(|k| last.get(*k).is_some())
        {
            return None;
        }
        (!player || holds_player(last)).then_some(())
    }

    /// Whether every target announced so far is a player.
    fn only_players(&self) -> bool {
        self.slots
            .get(self.first_slot..)
            .is_some_and(|slots| slots.iter().all(holds_player))
    }

    // CR 110.1, 112.1, 115.5. Only card objects in these two zones
    // qualify. A stack object need not itself have the permanent type.
    pub(super) fn spell_or_permanent(&mut self, text: &str) -> Option<Value> {
        let (noun, mut predicates) = postfix(text.strip_prefix("target spell or ")?)?;
        let classes = if noun == "permanent" {
            json!({"pred":"IS_CARD_OR_TOKEN"})
        } else {
            let spell = not(json!({"pred":"IS_PERMANENT"}));
            let permanent = typed_card(noun)?;
            json!({"op":"OR","conditions":[spell,permanent]})
        };
        predicates.insert(0, classes);
        let mut selector = combine("AND", predicates)?;
        selector["zones"] = json!(["BATTLEFIELD", "STACK"]);
        let slot = self.slots.len();
        self.slots
            .push(json!({"slot":slot,"selector":selector,"min":1,"max":1}));
        Some(json!({"ref":"TARGET","slot":slot}))
    }

    // CR 115.2, 115.4, 109.2. A player is not in a zone. Restrict just the
    // object arm of the mixed selector to permanents.
    pub(super) fn reference(&mut self, target: &str) -> Option<Value> {
        // CR 601.2c. A total limits the announced set, not each member.
        if let Some((stem, limit)) = target
            .strip_suffix(" or less")
            .and_then(|t| t.split_once(" with total "))
        {
            let (metric, n) = ["mana value", "power", "toughness"]
                .into_iter()
                .find_map(|m| Some((m, limit.strip_prefix(m)?.strip_prefix(' ')?)))?;
            let max = if n == "x" {
                json!("X")
            } else {
                json!({"LITERAL":quantity(n)?})
            };
            let index = self.slots.len();
            let reference = self.reference(stem)?;
            if reference["slot"] != index || self.slots.len() != index + 1 {
                return None;
            }
            let slot = &mut self.slots[index];
            if slot.get("total").is_some() || slot["min"] != 0 || slot["max"].as_u64()? < 2 {
                return None;
            }
            slot["total"] =
                json!({"metric":metric.replace(' ',"_").to_ascii_uppercase(),"max":max});
            return Some(reference);
        }

        // CR 115.3, 601.2c. Only the slot allocated by this phrase
        // acquires the relation. Nested group constraints are invalid.
        if target.contains("target ")
            && let Some((stem, group)) = [
                (" that share a card type", "SHARED_CARD_TYPE"),
                (" that share a permanent type", "SHARED_PERMANENT_TYPE"),
                (" that share a creature type", "SHARED_CREATURE_TYPE"),
                (" that share a color", "SHARED_COLOR"),
                (" with the same name", "SHARED_NAME"),
                (" that share a name", "SHARED_NAME"),
                (" with equal power", "EQUAL_POWER"),
                (" with the same power", "EQUAL_POWER"),
                (" with equal toughness", "EQUAL_TOUGHNESS"),
                (" with the same toughness", "EQUAL_TOUGHNESS"),
                (" with equal mana value", "EQUAL_MANA_VALUE"),
                (" with the same mana value", "EQUAL_MANA_VALUE"),
                (" with different mana values", "DIFFERENT_MANA_VALUES"),
                (" controlled by different players", "DIFFERENT_CONTROLLERS"),
            ]
            .into_iter()
            .find_map(|(suffix, kind)| target.strip_suffix(suffix).map(|s| (s, kind)))
        {
            let before = self.slots.len();
            let reference = self.reference(stem)?;
            if self.slots.len() != before + 1 || reference["slot"] != before {
                return None;
            }
            let slot = &mut self.slots[before];
            if slot["max"].as_u64()? < 2 || slot.get("group").is_some() {
                return None;
            }
            slot["group"] = json!(group);
            return Some(reference);
        }

        // CR 115.3, 601.2c. An initial "another" excludes the source.
        // When a prior target is explicitly named, the second target
        // must differ from that one, even when both may be the source.
        // After players only, another object is again one other than the source.
        if let Some(distinct) = target
            .strip_prefix("a different ")
            .or_else(|| target.strip_prefix("different "))
            .or_else(|| {
                (self.slots.len() > self.first_slot
                    && !(self.only_players() && another_object(target)))
                .then(|| target.strip_prefix("another "))
                .flatten()
            })
            && distinct.starts_with("target ")
        {
            self.require_anchor(false)?;
            let start = self.slots.len();
            let value = self.reference(distinct)?;
            if self.slots.len() != start + 1 {
                return None;
            }
            self.slots.last_mut()?["previous"] = json!("DIFFERENT");
            return Some(value);
        }
        if let Some(kind) = target
            .strip_suffix(" that player controls")
            .or_else(|| target.strip_suffix(" that opponent controls"))
            && kind.starts_with("target ")
            && self.require_anchor(true).is_some()
        {
            let value = self.reference(kind)?;
            self.slots.last_mut()?["previous"] = json!("CONTROLLED_BY");
            return Some(value);
        }
        if let Some((prefix, noun)) = target.split_once(" with the same name as that ")
            && let Some((main, others)) = prefix
                .split_once(" and all other ")
                .or_else(|| prefix.split_once(" and each other "))
        {
            // Exactly one target. Name, type and any controller check on
            // the rest of the group are live when the effect resolves.
            let kind = main.strip_prefix("target ")?;
            let printed = kind
                .strip_prefix("nonland ")
                .unwrap_or(kind)
                .split_whitespace()
                .next()?;
            if printed != noun {
                return None;
            }
            let first = if let Some(chosen) = main.strip_suffix(" not named ~") {
                let chosen = self.reference(chosen)?;
                let slot = self.slots.last_mut()?;
                let mut pred = slot["selector"].clone();
                let zones = pred.as_object_mut()?.remove("zones")?;
                slot["selector"] = json!({"zones":zones,"op":"AND","conditions":[pred,
                    {"op":"NOT","condition":{"pred":"HAS_NAME","value":{"name":"~"}}}]});
                chosen
            } else {
                self.reference(main)?
            };
            if first["ref"] != "TARGET" {
                return None;
            }
            let mut same = first.clone();
            same["pred"] = json!("SAME_AS");
            let specific = others
                .strip_suffix(" its controller controls")
                .or_else(|| others.strip_suffix(" that player controls"));
            if others.ends_with(" that player controls") && !main.contains("an opponent controls") {
                return None;
            }
            let mut rest = filter(specific.unwrap_or(others), false)?;
            rest.as_object_mut()?.remove("zones");
            let mut requirements = vec![rest, json!({"pred":"SHARES","attr":"NAME","with":first})];
            if specific.is_some() {
                requirements.push(
                    json!({"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER_OF","of":first}}),
                );
            }
            return Some(json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[same,
                {"op":"AND","conditions":requirements}]}));
        }
        if target.contains(" attached to ")
            && let Some(group) = self.attached(target)
        {
            return Some(group);
        }
        if target.starts_with("that player or ") {
            return self.either_holder(target);
        }
        let (mut min, mut max) = (1, 1);
        // One declared target plus a resolution-time group. Keep the
        // named object even when it has no colors, types or names.
        if let Some((primary, rest)) = target
            .split_once(" and each other ")
            .or_else(|| target.split_once(" and other "))
            && let Some(relation) = rest.strip_suffix(" with it")
        {
            let (kind, attr) = relation
                .split_once(" that shares ")
                .or_else(|| relation.split_once("s that share "))?;
            let with = self.reference(primary)?;
            let mut same = with.clone();
            same["pred"] = json!("SAME_AS");
            return Some(json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[same,
                {"op":"AND","conditions":[permanent(kind)?,{"pred":"SHARES","attr":shared_attr(attr)?,"with":with}]}
            ]}));
        }
        let mut x_bound = None;
        if let Some((antecedent, relation @ ("owner" | "controller"))) = target.rsplit_once(' ') {
            let of = match antecedent {
                "its" => {
                    if let Some(selected) = &self.declared_object {
                        selected.clone()
                    } else if let Some(reference) =
                        self.recent_permanent.filter(|_| !self.recent_moved)
                    {
                        json!({"ref":reference})
                    } else if let Some(slot) = self.recent_object {
                        json!({"ref":"TARGET","slot":slot})
                    } else if self.immediate_subject && self.slots.len() == self.first_slot {
                        json!({"ref":"BOUND","var":"$triggerSubject"})
                    } else {
                        return None;
                    }
                }
                _ if antecedent.starts_with("that ") && self.recent_object.is_some() => {
                    self.prior_relation(antecedent.strip_prefix("that ")?.strip_suffix("'s")?)?
                }
                _ if self.event
                    && matches!(
                        antecedent,
                        "that land's"
                            | "that artifact's"
                            | "that enchantment's"
                            | "that luminary's"
                            | "that battle's"
                    ) =>
                {
                    json!({"ref":"BOUND","var":"$triggerSubject"})
                }
                _ => self.reference(antecedent.strip_suffix("'s")?)?,
            };
            of.get("ref")?;
            return Some(
                json!({"ref":if relation=="owner" {"OWNER_OF"} else {"CONTROLLER_OF"},"of":of}),
            );
        }
        let selector = match target {
            "enchanted creature"
            | "enchanted land"
            | "enchanted artifact"
            | "enchanted permanent"
            | "enchanted enchantment"
            | "enchanted luminary"
            | "enchanted battle" => return Some(json!({"ref":"ENCHANTED"})),
            "equipped creature" => return Some(json!({"ref":"EQUIPPED"})),
            "~" => return Some(json!({"ref":"SELF"})),
            "^" => return Some(json!({"ref":"GRANT_SOURCE"})),
            "that player" | "that opponent" if self.declared_player.is_some() => {
                return self.declared_player.clone();
            }
            "that player" | "that opponent" if self.recent_player.is_some() => {
                return Some(json!({"ref":"TARGET","slot":self.recent_player?}));
            }
            "it" if self.recent_permanent.is_some() && !self.recent_moved => {
                return Some(json!({"ref":self.recent_permanent?}));
            }
            "it" | "that creature" | "that permanent" if self.declared_object.is_some() => {
                return self.declared_object.clone();
            }
            "it" | "that creature" | "that permanent"
                if self.recent_object.is_some() && !self.recent_moved =>
            {
                return Some(json!({"ref":"TARGET","slot":self.recent_object?}));
            }
            "that player" | "that opponent" | "that attacking player" if self.event => {
                return Some(json!({"ref":"THAT_PLAYER"}));
            }
            "that artifact" | "that land" | "that enchantment" | "that luminary"
            | "that battle" => {
                // A previous target takes precedence only when its actual
                // slot entails this noun. Never jump over a prior move.
                if self.recent_moved || self.declared_object.is_some() {
                    return None;
                }
                if let Some(slot) = self.recent_object {
                    if self.slots.get(slot)?["max"] != 1 {
                        return None;
                    }
                    return self.prior_relation(target.strip_prefix("that ")?);
                }
                return self
                    .event
                    .then(|| json!({"ref":"BOUND","var":"$triggerSubject"}));
            }
            "that creature" | "that permanent" | "that spell" | "that card" if self.event => {
                return Some(json!({"ref":"BOUND","var":"$triggerSubject"}));
            }
            "it" if self.immediate_subject && self.slots.len() == self.first_slot => {
                return Some(json!({"ref":"BOUND","var":"$triggerSubject"}));
            }
            "you" => return Some(json!({"ref":"CONTROLLER"})),
            "defending player" => return Some(json!({"ref":"DEFENDING_PLAYER"})),
            // CR 702.62b. Exile, the keyword, and a time counter
            // must all still be present on resolution. In the two-zone
            // union, a permanent with suspend is never the exile arm.
            text if text.ends_with("suspended card")
                || text.ends_with("suspended card you own") =>
            {
                let (single, subjects) = if let Some(subjects) = text.strip_prefix("target ") {
                    (true, subjects)
                } else {
                    (false, text.strip_prefix("each ")?)
                };
                let (base, owned) = subjects
                    .strip_suffix(" you own")
                    .map_or((subjects, false), |v| (v, true));
                let mut restrictions = vec![
                    json!({"op":"NOT","condition":{"pred":"IS_PERMANENT"}}),
                    json!({"pred":"HAS_KEYWORD","keyword":"SUSPEND"}),
                    json!({"pred":"HAS_COUNTER","kind":"time"}),
                ];
                if owned {
                    restrictions.push(json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}));
                }
                let mut exile = combine("AND", restrictions)?;
                let filter = if base == "suspended card" {
                    exile["zones"] = json!(["EXILE"]);
                    exile
                } else {
                    let other = base.strip_suffix(if single {
                        " or suspended card"
                    } else {
                        " and each suspended card"
                    })?;
                    let mut permanent = select(other, false)?;
                    if permanent["zones"] != json!(["BATTLEFIELD"]) {
                        return None;
                    }
                    permanent.as_object_mut()?.remove("zones");
                    json!({"zones":["BATTLEFIELD","EXILE"],"op":"OR","conditions":[permanent,exile]})
                };
                if !single {
                    return Some(filter);
                }
                filter
            }
            "target player" => json!({"pred":"IS_PLAYER"}),
            "target opponent" => json!({"op":"AND","conditions":[
                {"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}
            ]}),
            "each player" => return Some(json!({"players":"ALL_PLAYERS"})),
            "each of your teammates" => return Some(json!({"players":"TEAMMATES"})),
            "each player on your team" => return Some(json!({"players":"YOUR_TEAM"})),
            // Do not silently change the subject when "other" means
            // players other than a previously named or triggering player.
            "each other player" => {
                if self.recent_player.is_some()
                    || self.declared_player.is_some()
                    || self.event && !self.event_self
                {
                    return None;
                }
                return Some(json!({"players":"OTHER_PLAYERS"}));
            }
            "each opponent" => return Some(json!({"ref":"EACH_OPPONENT"})),
            "target player or luminary"
            | "target player or battle"
            | "target battle or player"
            | "target creature token, player, or luminary"
            | "target creature or player"
            | "target player or creature"
            | "target opponent or luminary"
            | "target creature or opponent" => {
                let player = if target.contains("opponent") {
                    json!({"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]})
                } else {
                    json!({"pred":"IS_PLAYER"})
                };
                let permanent = if target.contains("creature token") {
                    json!({"op":"OR","conditions":[combine("AND",noun("creature token",false)?)?,card_type("Luminary")]})
                } else if target.contains("battle") {
                    card_type("Battle")
                } else if target.contains("luminary") {
                    card_type("Luminary")
                } else {
                    json!({"pred":"IS_CREATURE"})
                };
                json!({"op":"OR","conditions":[player,{"op":"AND","conditions":[{"pred":"IS_PERMANENT"},permanent]}]})
            }
            "any target" => json!({"op":"OR", "conditions":[
                {"pred":"IS_PLAYER"}, {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
                {"op":"OR","conditions":[{"pred":"IS_CREATURE"}, card_type("Luminary"), card_type("Battle")]}]}
            ]}),
            _ => {
                if let Some(group) = target
                    .strip_prefix("all ")
                    .or_else(|| target.strip_prefix("each "))
                {
                    if group.contains(" target player controls")
                        || group.contains(" target opponent controls")
                        || group.contains(" that player controls")
                        || group.contains(" that opponent controls")
                        || group.contains(" that player or that ")
                    {
                        return self.controlled_group(group, None);
                    }
                    return live_filter(&group.replace(" and ", " or "), false);
                }
                let (another, rest) = if let Some(rest) = target.strip_prefix("any number of ") {
                    // The announcer bounds each slot by the distinct legal
                    // candidates before asking or enumerating proposals.
                    min = 0;
                    max = u32::MAX;
                    if let Some(other) = rest.strip_prefix("other ") {
                        (true, other)
                    } else {
                        (false, rest)
                    }
                } else if let Some(rest) = target.strip_prefix("up to ") {
                    let (number, rest) = rest.split_once(' ')?;
                    min = 0;
                    if number == "x" {
                        x_bound = Some("UP_TO");
                        max = u32::MAX;
                    } else {
                        max = quantity(number)?;
                    }
                    if max == 0 {
                        return None;
                    }
                    if let Some(other) = rest.strip_prefix("other ") {
                        (true, other)
                    } else {
                        (false, rest)
                    }
                } else if let Some(rest) = target.strip_prefix("another ") {
                    (true, rest)
                } else if target
                    .split_once(" target ")
                    .is_some_and(|(prefix, _)| prefix.contains(" or "))
                {
                    let (low, high, rest) = interval_prefix(target)?;
                    min = low;
                    max = high;
                    if let Some(other) = rest.strip_prefix("other ") {
                        (true, other)
                    } else {
                        (false, rest)
                    }
                } else if let Some((number, rest)) = target.split_once(' ')
                    && (rest.starts_with("target ") || rest.starts_with("other target "))
                {
                    if number == "x" {
                        x_bound = Some("EXACT");
                        min = 0;
                        max = u32::MAX;
                    } else {
                        max = quantity(number)?;
                        if max == 0 {
                            return None;
                        }
                        min = max;
                    }
                    if let Some(other) = rest.strip_prefix("other ") {
                        (true, other)
                    } else {
                        (false, rest)
                    }
                } else {
                    (false, target)
                };
                let kind = rest.strip_prefix("target ")?;
                if let Some(noun) = kind.strip_suffix(" attacking that player") {
                    // CR 603.3d. Only a trigger with a bound event player can
                    // supply this reference at announcement time.
                    if !self.event || self.recent_player.is_some() {
                        return None;
                    }
                    let noun = [" that's", " that is", " that are"]
                        .into_iter()
                        .find_map(|ending| noun.strip_suffix(ending))
                        .unwrap_or(noun);
                    let mut group = live_filter(noun, another)?;
                    group.as_object_mut()?.remove("zones");
                    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                        group,{"pred":"ATTACKING_PLAYER","player":{"ref":"THAT_PLAYER"}}
                    ]})
                } else if kind.contains(" that player controls")
                    || kind.contains(" that opponent controls")
                {
                    // CR 603.3d, 608.2b. Targets are announced together.
                    // Use an already bound event player, never a player
                    // still to be chosen for an earlier target slot.
                    if !self.event || self.recent_player.is_some() {
                        return None;
                    }
                    let mut group = self.controlled_group(kind, None)?;
                    if another {
                        group["conditions"].as_array_mut()?.push(exclude_source());
                    }
                    group
                } else {
                    select(kind, another)?
                }
            }
        };
        let slot = self.slots.len();
        let mut declaration = json!({"slot":slot,"selector":selector,"min":min,"max":max});
        if let Some(kind) = x_bound {
            declaration["xBound"] = json!(kind);
        }
        self.slots.push(declaration);
        Some(json!({"ref":"TARGET","slot":slot}))
    }
}

#[test]
fn req_ing_009_turn_history_filters_are_directional() {
    use super::tests::{reject, snapshot};
    for (suffix, term) in [
        ("that entered this turn", "ENTERED_THIS_TURN"),
        (
            "that entered the battlefield this turn",
            "ENTERED_THIS_TURN",
        ),
        ("that attacked this turn", "attackedThisTurn"),
        ("that dealt damage to you this turn", "DEALT_TO_CONTROLLER"),
        (
            "that dealt combat damage to an opponent this turn",
            "DEALT_TO_OPPONENT",
        ),
        (
            "that was dealt noncombat damage by ~ this turn",
            "RECEIVED_FROM_SOURCE",
        ),
        ("that was dealt damage this turn", "RECEIVED"),
    ] {
        let ast = snapshot(&format!("tap target creature {suffix}")).to_string();
        assert!(ast.contains(term), "{suffix}: {ast}");
        if suffix.contains("noncombat") {
            assert!(ast.contains(r#""combat":false"#));
        } else if suffix.contains("combat") {
            assert!(ast.contains(r#""combat":true"#));
        }
    }
    reject(&[
        "tap target creature that was dealt damage to you this turn",
        "tap target creature that dealt damage by ~ this turn",
        "tap target creature that entered last turn",
    ]);
}

#[test]
fn req_ing_009_target_references_the_event_player() {
    use super::tests::{reject, snapshot};
    for (line, field) in [
        (
            "Whenever Synthetic Probe deals combat damage to a player, tap target creature that player controls.",
            "recipient",
        ),
        (
            "Whenever an opponent casts a spell, tap up to one target creature that opponent controls.",
            "player",
        ),
    ] {
        let card = snapshot(line);
        assert_eq!(
            card["trigger"]["event"]["bind"][field], "$eventPlayer",
            "{card}"
        );
        let slot = &card["targets"][0];
        assert!(
            slot["selector"].to_string().contains("$eventPlayer"),
            "{card}"
        );
        assert_eq!(card["targets"].as_array().unwrap().len(), 1);
    }
    let step = snapshot(
        "At the beginning of each opponent's upkeep, tap target land that player controls.",
    );
    assert!(
        step["targets"][0]["selector"]
            .to_string()
            .contains("THAT_PLAYER")
    );
    reject(&[
        "Tap target creature that player controls.",
        "Whenever a creature enters, tap target land that player controls.",
        "Whenever Synthetic Probe deals damage to a player, tap target land that opponent controls.",
    ]);
}

#[test]
fn req_ing_009_comparative_target_limits_are_live_expressions() {
    use super::tests::{reject, snapshot};
    for (text, cmp, attr) in [
        (
            "Tap target artifact with mana value equal to 1 plus the number of lands you control.",
            "EQ",
            "ADD",
        ),
        (
            "Tap target creature with toughness less than the greatest power among attacking creatures.",
            "LT",
            "AGGREGATE",
        ),
        (
            "Tap target creature with power greater than 3.",
            "GT",
            "LITERAL",
        ),
        (
            "Tap target creature with toughness less than or equal to the number of lands you control.",
            "LE",
            "COUNT",
        ),
        (
            "Return target creature card with mana value less than or equal to Synthetic Probe's power from your graveyard to the battlefield.",
            "LE",
            "POWER",
        ),
        (
            "Tap target artifact with mana value equal to the number of charge counters on Synthetic Probe.",
            "EQ",
            "COUNTERS",
        ),
    ] {
        let card = snapshot(text);
        let selector = card["targets"][0]["selector"].to_string();
        if attr == "COUNT" {
            assert!(
                card["targets"][0]["selector"]["conditions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["value"]["COUNT"].to_string().contains("CONTROLLED_BY")),
                "{selector}"
            );
        }
        assert!(
            selector.contains(attr) && selector.contains(cmp),
            "{selector}"
        );
    }
    reject(&[
        "Tap target creature with power greater than 2 or less.",
        "Tap target land with mana value equal to its mana value.",
        "Tap target creature with power less than its owner's age.",
    ]);
}

#[test]
fn req_ing_009_name_quality_distinguishes_literal_and_current_name() {
    use super::tests::{reject, snapshot};
    for text in [
        "Untap target creature not named Synthetic Probe.",
        "Creatures you control named Synthetic Probe get +2/+1 until end of turn.",
        "Creatures named Synthetic Probe you control can't block this turn.",
    ] {
        let ast = snapshot(text).to_string();
        assert!(
            ast.contains("HAS_NAME") && ast.contains("Synthetic Probe"),
            "{ast}"
        );
        assert!(!ast.contains("SHARES"));
        if text.contains(" not named ") {
            assert!(ast.contains("NOT"));
        }
    }
    let live = snapshot("Destroy target creature with the same name as this creature.");
    let pred = live["targets"][0]["selector"].to_string();
    assert!(
        pred.contains("SHARES") && pred.contains("NAME") && pred.contains("SELF"),
        "{pred}"
    );
    reject(&[
        "Untap target creature named this creature.",
        "Destroy target creature with the same name as any creature.",
        "Creatures named Synthetic Probe with unrelated properties gain flying until end of turn.",
    ]);
}

#[test]
fn req_ing_009_named_group_has_only_one_announced_target() {
    use super::tests::{reject, snapshot};
    let remove = snapshot(
        "Destroy target artifact and all other artifacts with the same name as that artifact.",
    );
    assert_eq!(remove["targets"].as_array().unwrap().len(), 1);
    let group = &remove["effect"][0]["objects"];
    assert_eq!(group["op"], "OR");
    assert_eq!(group["conditions"][0]["pred"], "SAME_AS");
    assert_eq!(group["conditions"][1]["conditions"][1]["attr"], "NAME");
    assert_eq!(group["conditions"][1]["conditions"][1]["with"]["slot"], 0);
    let pump = snapshot(
        "Target creature and all other creatures with the same name as that creature get -1/-1 until end of turn.",
    );
    assert_eq!(
        pump["effect"][0]["effects"][0]["affected"],
        serde_json::json!({
        "zones":["BATTLEFIELD"],"op":"OR","conditions":[
            {"pred":"SAME_AS","ref":"TARGET","slot":0},
            {"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"SHARES","attr":"NAME","with":{"ref":"TARGET","slot":0}}]}]})
    );
    let restricted = snapshot(
        "Exile target creature an opponent controls and all other creatures that player controls with the same name as that creature.",
    );
    assert!(
        restricted["effect"][0]
            .to_string()
            .contains("CONTROLLER_OF")
    );
    reject(&[
        "Destroy target artifact and all other artifacts with the same name as that creature.",
        "Destroy target creature and all other creatures that player controls with the same name as that creature.",
    ]);
}
#[test]
fn req_ing_009_land_type_is_a_subtype_not_a_supertype() {
    use super::tests::snapshot;
    let search = snapshot(
        "Search your library for a land card with a basic land type, reveal it, put it into your hand, then shuffle.",
    );
    let test = search["effect"][0].to_string();
    assert_eq!(test.matches("HAS_SUBTYPE").count(), 5);
    assert!(!test.contains("HAS_SUPERTYPE"));
}

/// REQ-ING-009. CR 702.62b. A single target can come from either
/// eligible zone. A mass instruction does not announce a target.
#[test]
fn req_ing_009_suspended_selection() {
    use super::tests::{reject, snapshot};
    for text in [
        "Put three time counters on target permanent with a time counter on it or suspended card.",
        "Remove five time counters from target permanent or suspended card.",
        "Return target nonland permanent or suspended card to its owner's hand.",
    ] {
        let a = snapshot(text);
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        let selector = &a["targets"][0]["selector"];
        assert_eq!(selector["zones"], json!(["BATTLEFIELD", "EXILE"]));
        assert_eq!(selector["op"], "OR");
        assert!(selector["conditions"][1].to_string().contains("SUSPEND"));
        assert_eq!(a["effect"][0]["objects"]["ref"], "TARGET");
    }
    let mass = snapshot("Remove four time counters from each permanent and each suspended card.");
    assert_eq!(mass["effect"][0]["objects"]["op"], "OR");
    let own = snapshot("Put two time counters on target suspended card you own.");
    assert_eq!(own["targets"][0]["selector"]["zones"], json!(["EXILE"]));
    assert!(own["targets"][0].to_string().contains("OWNED_BY"));
    reject(&[
        "Put two time counters on target suspended permanent.",
        "Remove three time counters from each permanent or suspended card.",
    ]);
}

#[test]
fn req_ing_009_live_blocking_relationships() {
    use super::tests::{reject, snapshot};
    let a = snapshot("{1}: Destroy target creature blocking or blocked by Synthetic Probe.");
    for kind in ["BLOCKS", "BLOCKED_BY"] {
        assert!(a["targets"].to_string().contains(kind), "{a}");
    }
    let a = snapshot("{1}: Synthetic Probe deals 1 damage to target creature blocking it.");
    assert!(a["targets"].to_string().contains("BLOCKS"), "{a}");
    assert!(a["targets"].to_string().contains("SELF"), "{a}");
    let a = snapshot("Tap target unblocked attacking creature.");
    assert!(a["targets"].to_string().contains("UNBLOCKED"), "{a}");
    let a = snapshot("Tap target blocked creature.");
    assert!(a["targets"].to_string().contains("BLOCKED"), "{a}");
    reject(&[
        "Tap target creature blocking it.",
        "Tap target creature blocked by a player.",
    ]);
}

#[test]
fn req_ing_009_conditional_form_owns_its_choice() {
    use super::tests::snapshot;
    let a = snapshot(
        "If there are seven or more cards in your graveyard, choose a color. Creatures you control also gain protection from the chosen color until end of turn.",
    );
    let effect = &a["effect"][0];
    assert_eq!(effect["op"], "IF", "{a}");
    let choice = &effect["then"][0]["body"][0];
    assert_eq!(choice["modes"].as_array().unwrap().len(), 5);
    assert_eq!(
        choice["modes"][0]["effect"][0]["op"],
        "CREATE_CONTINUOUS_EFFECT"
    );
}

#[test]
fn req_ing_009_make_blocked_does_not_choose_a_blocker() {
    use super::tests::{reject, snapshot};
    let a = snapshot("Target unblocked attacking creature becomes blocked.");
    assert_eq!(a["effect"][0]["op"], "BECOME_BLOCKED");
    assert_eq!(a["targets"].as_array().unwrap().len(), 1);
    assert_eq!(a["effect"][0]["objects"], json!({"ref":"TARGET","slot":0}));
    reject(&["Target attacking creature becomes blocked by target creature."]);
}

#[test]
fn req_ing_009_target_interval_has_a_nonzero_floor() {
    use super::tests::{reject, snapshot};
    for (text, min, max) in [
        ("Tap one or two target creatures.", 1, 2),
        (
            "Return one or two target nonland permanents to their owners' hands.",
            1,
            2,
        ),
        (
            "One or two target creatures each get +2/+0 until end of turn.",
            1,
            2,
        ),
        ("Tap one, two, or three target creatures.", 1, 3),
        ("Tap two or three target creatures.", 2, 3),
        ("Tap one or more target creatures.", 1, u32::MAX),
        ("Tap up to two target creatures.", 0, 2),
    ] {
        let value = snapshot(text);
        let targets = &value["targets"];
        assert_eq!(targets.as_array().unwrap().len(), 1, "{value}");
        assert_eq!(targets[0]["min"], min, "{value}");
        assert_eq!(targets[0]["max"], max, "{value}");
    }
    reject(&[
        "Tap one or three target creatures.",
        "Tap two or two target creatures.",
        "Tap one, two, or four target creatures.",
    ]);
}

#[test]
fn req_ing_009_postfix_condition_checks_a_target_before_moving_it() {
    use super::tests::{reject, snapshot};
    for (text, zone) in [
        ("Destroy target creature if it is red.", "BATTLEFIELD"),
        ("Destroy target permanent if it's blue.", "BATTLEFIELD"),
        ("Counter target spell if it's red.", "STACK"),
        ("Counter target instant spell if it's blue.", "STACK"),
    ] {
        let a = snapshot(text);
        let effect = &a["effect"][0];
        assert_eq!(effect["op"], "IF", "{a}");
        assert!(
            !a["targets"][0]["selector"]
                .to_string()
                .contains("HAS_COLOR"),
            "{a}"
        );
        let test = &effect["cond"]["lhs"]["COUNT"];
        assert_eq!(test["zones"], json!([zone]), "{a}");
        assert_eq!(
            test["conditions"][0],
            json!({"pred":"SAME_AS","ref":"TARGET","slot":0})
        );
        assert_eq!(test["conditions"][1]["pred"], "HAS_COLOR", "{a}");
        assert_eq!(effect["then"][0]["objects"]["slot"], 0, "{a}");
    }
    reject(&["Destroy two target creatures if it is red."]);
}

#[test]
fn req_ing_009_target_owner_is_not_control() {
    use super::tests::{reject, snapshot};
    for line in [
        "Return target creature you own to your hand.",
        "Return any number of target permanents you own to your hand.",
        "Put target artifact you own on the bottom of your library.",
        "Exile target permanent you own or control.",
        "Tap target creature you own but don't control.",
        "Destroy target artifact you control but don't own.",
    ] {
        let ast = snapshot(line);
        let filter = &ast["targets"][0]["selector"];
        let text = filter.to_string();
        assert!(text.contains("OWNED_BY"), "{line}: {ast}");
        assert_eq!(
            text.contains("CONTROLLED_BY"),
            line.contains("control"),
            "{line}: {ast}"
        );
        assert_eq!(
            text.contains(r#""op":"NOT""#),
            line.contains("don't"),
            "{line}: {ast}"
        );
        if line.contains(" or ") {
            assert!(text.contains(r#""op":"OR""#));
        }
    }
    reject(&[
        "Return target creature you control to your hand.",
        "Put target artifact you own or control on the bottom of your library.",
    ]);
}

#[test]
fn req_ing_009_target_groups_announce_independent_ranges() {
    use super::tests::{reject, snapshot};
    for text in [
        "Exile up to two target artifacts and/or enchantments.",
        "Return up to two target artifacts and/or creatures to their owners' hands.",
        "Tap up to two target artifacts, creatures, and/or lands.",
    ] {
        let ast = snapshot(text);
        let slots = ast["targets"].as_array().unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0]["max"], 2);
        assert_eq!(slots[0]["selector"]["op"], "OR", "{ast}");
    }
    for text in [
        "Untap up to two target creatures and up to three target lands.",
        "Return up to two target creatures and up to three target lands to their owners' hands.",
        "Exile up to two target creatures and up to three target lands.",
    ] {
        let ast = snapshot(text);
        let slots = ast["targets"].as_array().unwrap();
        assert_eq!(slots.len(), 2);
        for (i, slot) in slots.iter().enumerate() {
            assert_eq!(slot["min"], 0);
            assert_eq!(slot["max"], i + 2);
        }
        assert_eq!(ast["effect"][0]["objects"]["op"], "OR", "{ast}");
    }
    let counters =
        snapshot("Exile any number of target creatures that have -1/-1 counters on them.");
    assert!(
        counters["targets"][0]["selector"]
            .to_string()
            .contains("HAS_COUNTER")
    );
    reject(&["Destroy up to two target creatures and another target land."]);
}

/// REQ-ING-009, CR 115.3, 601.2c. Keep the joint predicate on the
/// selected set. One object cannot satisfy a plural target requirement.
#[test]
fn req_ing_009_shared_target_characteristics() {
    use super::tests::{reject, snapshot};
    for (line, group, min) in [
        (
            "Exchange control of two target permanents that share a card type.",
            "SHARED_CARD_TYPE",
            2,
        ),
        (
            "Exchange control of two target nonland permanents that share a permanent type.",
            "SHARED_PERMANENT_TYPE",
            2,
        ),
        (
            "Return two target creature cards that share a creature type from your graveyard to your hand.",
            "SHARED_CREATURE_TYPE",
            2,
        ),
        (
            "Destroy up to two target creatures with equal toughness.",
            "EQUAL_TOUGHNESS",
            0,
        ),
        (
            "Exile two target cards with different mana values from a graveyard.",
            "DIFFERENT_MANA_VALUES",
            2,
        ),
    ] {
        let a = snapshot(line);
        let slots = a["targets"].as_array().unwrap();
        assert_eq!(slots.len(), 1, "{line}");
        assert_eq!(slots[0]["group"], group, "{line}");
        assert_eq!(slots[0]["max"], 2);
        assert_eq!(slots[0]["min"], min);
    }
    reject(&[
        "Destroy target creature with the same name.",
        "Exile two target cards with different mana values from a single graveyard.",
    ]);
}

/// REQ-ING-009. CR 601.2c. Do not lower totals to separate upper
/// bounds on individual cards.
#[test]
fn req_ing_009_target_totals_are_joint() {
    use super::tests::{reject, snapshot};
    for (line, metric, max) in [
        (
            "Return up to three target creature cards with total mana value 3 or less from your graveyard to the battlefield.",
            "MANA_VALUE",
            json!({"LITERAL":3}),
        ),
        (
            "Return any number of target creature cards with total power 10 or less from your graveyard to the battlefield.",
            "POWER",
            json!({"LITERAL":10}),
        ),
        (
            "Destroy any number of target artifacts with total mana value X or less.",
            "MANA_VALUE",
            json!("X"),
        ),
    ] {
        let ast = snapshot(line);
        assert_eq!(
            ast["targets"][0]["total"],
            json!({"metric":metric,"max":max})
        );
        assert_eq!(ast["targets"][0]["min"], 0);
    }
    reject(&[
        "Destroy two target creatures with total toughness 3 or less.",
        "Destroy up to two target creatures with total power 4 or more.",
    ]);
}

// CR 101.4, 608.2d, 609.3, 701.21a. Choose against the unchanged
// board. The candidate predicate uses one player's binding, while the
// complement is limited to the entire affected group.
pub(super) fn gather(pair: pest::iterators::Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner().peekable();
    let start = parts
        .next_if(|p| p.as_rule() == Rule::gather_start)
        .is_some();
    let each = parts.next()?.as_str();
    let players = match each {
        "each player" => json!({"players":"ALL_PLAYERS"}),
        "each opponent" => json!({"ref":"EACH_OPPONENT"}),
        // The other-player spelling is distinct from opponents in a team game.
        _ => return None,
    };
    let subject = parts.next()?;
    let outcome = parts.next()?.as_str();
    let mut groups = Vec::new();
    let (pool, domain, lo, hi) = match subject.as_rule() {
        Rule::gather_list => {
            let mut fields = subject.into_inner();
            let (a, b) = (fields.next()?, fields.next()?);
            let (pool, types) = if a.as_rule() == Rule::gather_pool {
                (a, b)
            } else {
                (b, a)
            };
            let filter = filter(pool.as_str(), false)?;
            for ty in types.into_inner() {
                let kind = permanent(ty.into_inner().next()?.as_str())?;
                if groups.contains(&kind) {
                    return None;
                }
                groups.push(kind);
            }
            (pool.as_str(), filter, 1, 1)
        }
        Rule::gather_objects => {
            let up_to = subject.as_str().starts_with("up to ");
            let mut fields = subject.into_inner();
            let n = quantity(fields.next()?.as_str())?;
            if n == 0 {
                return None;
            }
            let noun = fields.next()?;
            let (name, filter) = match noun.as_rule() {
                Rule::gather_yard => {
                    let kind = noun.into_inner().next().map_or("", |part| part.as_str());
                    let mut filter = typed_card(kind)?;
                    filter["zones"] = json!(["GRAVEYARD"]);
                    ("graveyard", filter)
                }
                Rule::gather_owned => {
                    let name = noun.as_str().strip_suffix(" they control")?;
                    (name, filter(name, false)?)
                }
                _ => return None,
            };
            (name, filter, if up_to { 0 } else { n }, n)
        }
        _ => return None,
    };
    let yard = pool == "graveyard";
    let mut base = domain;
    let zones = base.as_object_mut()?.remove("zones")?;
    let player = json!({"ref":"BOUND","var":"$choosingPlayer"});
    let criterion = if yard { "OWNED_BY" } else { "CONTROLLED_BY" };
    let selected = json!({"ref":"BOUND","var":"$chosenTogether"});
    let restriction = |who: &Value| json!({"pred":criterion,"player":who});
    let candidate = |kind: Option<&Value>| {
        let mut conditions = vec![base.clone(), restriction(&player)];
        if let Some(extra) = kind {
            conditions.push(extra.clone());
        }
        json!({"zones":zones,"op":"AND","conditions":conditions})
    };
    let first = candidate(groups.first());
    let remaining = json!({"zones":zones,"op":"AND","conditions":[base,restriction(&players),
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$chosenTogether"}}]});
    let action = if outcome.ends_with("sacrifices the rest") && !yard {
        json!({"op":"SACRIFICE","player":players,"selector":remaining,"count":{"COUNT":remaining}})
    } else if outcome.ends_with("destroy the rest") && !yard {
        json!({"op":"DESTROY","objects":remaining})
    } else if outcome.ends_with("exiles the rest") && yard {
        json!({"op":"MOVE","objects":remaining,"toZone":"EXILE"})
    } else if outcome.ends_with("put those cards onto the battlefield under your control") && yard {
        json!({"op":"MOVE","objects":selected,"toZone":"BATTLEFIELD","underControlOf":{"ref":"CONTROLLER"}})
    } else if outcome.ends_with("you gain control of those creatures")
        && matches!(pool, "creature" | "creatures")
    {
        json!({"op":"GAIN_CONTROL","objects":selected,"duration":{"kind":"PERMANENT"}})
    } else if outcome.ends_with("return those creatures to their owners' hands")
        && matches!(pool, "creature" | "creatures")
    {
        json!({"op":"MOVE","objects":selected,"toZone":"HAND"})
    } else if outcome
        .ends_with("return all nonland permanents not chosen this way to their owners' hands")
        && each == "each player"
        && pool == "nonland permanent"
    {
        json!({"op":"MOVE","objects":remaining,"toZone":"HAND"})
    } else {
        return None;
    };
    let mut instruction = json!({"op":"CHOOSE_FROM","bind":"$chosenTogether","eachChooser":"$choosingPlayer",
        "choice":{"kind":"OBJECTS","chooser":players,"candidates":{"SELECTOR":first},"min":{"LITERAL":lo},"max":{"LITERAL":hi}},
        "body":[action]});
    if start {
        instruction["startWithController"] = json!(true);
    }
    if groups.len() > 1 {
        instruction["alsoChoose"] = Value::Array(
            groups
                .iter()
                .skip(1)
                .map(|kind| candidate(Some(kind)))
                .collect(),
        );
    }
    Some(instruction)
}
