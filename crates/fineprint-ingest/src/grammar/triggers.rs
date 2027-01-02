// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trigger matches, including batch grouping and intervening conditions.
use super::{selection, semantic::Rule};
use pest::iterators::Pair;
use serde_json::{Value, json};

// CR 702.159, 718. The light is printed outside the text, and the
// carnival host reports a separate roll event for each controlled Venue.
// Only one face of a die can match. Never count another Venue's event.
pub(super) fn visit(
    vocab: &super::RulesVocabulary,
    line: &super::TokenizedAbility,
    id: &str,
    span: (u32, u32),
    lights: &[u8],
) -> Option<Vec<super::AbilityAST>> {
    if lights.is_empty()
        || lights.iter().any(|n| !(1..=6).contains(n))
        || lights.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return None;
    }
    let template = venue_body(vocab, line, id, span)?;
    lights
        .iter()
        .map(|n| {
            let mut ability = template.clone();
            ability["abilityId"] = json!(format!("{id}.light{n}"));
            ability["trigger"] = json!({"mode":"EVENT","event":{
                "kind":"ROLLED_DIE","subject":{"ref":"SELF"},
                "filters":{"variant":format!("VISIT_{n}")}
            }});
            serde_json::from_value(ability).ok()
        })
        .collect()
}

/// The written abilities of a "Visit" line. One that triggers on the die roll of its own venue
/// without a number stands for one ability for each of the `lights` of the card.
pub(super) fn visits_by_light(
    nodes: Vec<serde_json::Value>,
    lights: Option<&[u8]>,
) -> Option<Vec<serde_json::Value>> {
    let mut out = Vec::new();
    for node in nodes {
        let event = &node["trigger"]["event"];
        if event["kind"] != "ROLLED_DIE"
            || event["subject"] != json!({"ref":"SELF"})
            || !event["filters"]["variant"].is_null()
        {
            out.push(node);
            continue;
        }
        let lights = lights.filter(|l| !l.is_empty() && l.iter().all(|n| (1..=6).contains(n)))?;
        let id = node["abilityId"].as_str()?;
        for n in lights {
            let mut one = node.clone();
            one["abilityId"] = json!(format!("{id}.light{n}"));
            one["trigger"]["event"]["filters"]["variant"] = json!(format!("VISIT_{n}"));
            out.push(one);
        }
    }
    Some(out)
}

/// The ability of a venue that triggers when its prize is claimed.
pub(super) fn prize(
    vocab: &super::RulesVocabulary,
    line: &super::TokenizedAbility,
    id: &str,
    span: (u32, u32),
) -> Option<Vec<super::AbilityAST>> {
    let mut ability = venue_body(vocab, line, id, span)?;
    ability["trigger"] = json!({"mode":"EVENT","event":{
        "kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},
        "filters":{"variant":"PRIZE_CLAIMED"}
    }});
    Some(vec![serde_json::from_value(ability).ok()?])
}

/// The printed body after "Visit" or "Prize", as a triggered ability without its trigger.
fn venue_body(
    vocab: &super::RulesVocabulary,
    line: &super::TokenizedAbility,
    id: &str,
    span: (u32, u32),
) -> Option<Value> {
    use super::{AbilityAST, AbilityKind, modal, render_tokens, semantic};

    // Reuse the ordinary action and modal grammar. The printed body is
    // evaluated on resolution, including any leading conditional.
    let body = match line.kind {
        AbilityKind::Anchored => {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            semantic::compile(vocab, id, span, None, &text, (None, None))?
        }
        AbilityKind::Modal { .. } => {
            let mut costs = std::collections::BTreeMap::new();
            let mut modes = modal::compile(vocab, line, id, span, &mut costs)?;
            if !costs.is_empty() || modes.len() != 1 {
                return None;
            }
            modes.pop()?
        }
        _ => return None,
    };
    if !matches!(body, AbilityAST::Spell(_)) {
        return None;
    }
    let mut template = serde_json::to_value(body).ok()?;
    template.as_object_mut()?.remove("abilityWord");
    template["kind"] = json!("TRIGGERED");
    Some(template)
}

pub(super) fn compare(lhs: Value, text: &str) -> Option<Value> {
    let (cmp, number) = if let Some(n) = text.strip_prefix("at least ") {
        ("GE", n)
    } else if let Some(n) = text
        .strip_prefix("fewer than ")
        .or_else(|| text.strip_prefix("less than "))
    {
        ("LT", n)
    } else if let Some(n) = text.strip_prefix("more than ") {
        ("GT", n)
    } else if let Some(n) = text.strip_suffix(" or more") {
        ("GE", n)
    } else if let Some(n) = text
        .strip_suffix(" or less")
        .or_else(|| text.strip_suffix(" or fewer"))
    {
        ("LE", n)
    } else {
        ("EQ", text.strip_prefix("exactly ").unwrap_or(text))
    };
    let n = if number == "no" {
        0
    } else {
        super::semantic::quantity(number)?
    };
    Some(json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":{"LITERAL":n}}))
}

fn counter_condition(test: Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    let mut count = None;
    let mut kind = None;
    for part in test.into_inner() {
        match part.as_rule() {
            Rule::comparison => count = Some(part.as_str()),
            Rule::counter_mark => kind = Some(part.as_str()),
            _ => return None,
        }
    }
    let Some(kind) = kind else {
        return compare(
            json!({"MEMORY":"source.counters"}),
            count.unwrap_or(if text.contains(" no ") {
                "0"
            } else {
                "one or more"
            }),
        );
    };
    let mut pred = json!({"pred":"HAS_COUNTER","kind":kind});
    if let Some(number) = count {
        let mut cmp = compare(Value::Null, number)?;
        pred["cmp"] = cmp["cmp"].take();
        pred["value"] = cmp["rhs"].take();
    }
    Some(if text.contains(" no ") {
        json!({"op":"NOT","condition":pred})
    } else {
        pred
    })
}

fn guard_number(pair: Pair<'_, Rule>) -> Option<&str> {
    match pair.as_str() {
        "a " | "an " => Some("one or more"),
        "another " => None,
        value => Some(value),
    }
}

pub(super) fn condition(pair: Pair<'_, Rule>) -> Option<Value> {
    map_condition(pair, atom)
}

pub(super) fn permanent_state(phrase: &str) -> Option<Value> {
    Some(match phrase {
        "attacking or blocking" => {
            json!({"op":"OR","conditions":[{"pred":"ATTACKING"},{"pred":"BLOCKING"}]})
        }
        "attacking" | "blocking" | "tapped" | "untapped" => {
            json!({"pred":phrase.to_ascii_uppercase()})
        }
        "legendary" => json!({"pred":"HAS_SUPERTYPE","value":{"name":"Legendary"}}),
        "equipped" | "enchanted" | "modified" => {
            json!({"pred":"HAS_DESIGNATION","kind":phrase.to_ascii_uppercase()})
        }
        "renowned" => json!({"pred":"HAS_DESIGNATION","kind":"Renowned"}),
        "monstrous" => json!({"pred":"HAS_DESIGNATION","kind":"Monstrous"}),
        "suspected" => json!({"pred":"HAS_DESIGNATION","kind":"Suspected"}),
        "colorless" => json!({"pred":"IS_COLORLESS"}),
        "white" | "blue" | "black" | "red" | "green" => {
            json!({"pred":"HAS_COLOR","value":{"name":phrase}})
        }
        _ if !phrase.starts_with("a ") && !phrase.starts_with("an ") => {
            let (first, second) = phrase.split_once(" or ")?;
            json!({"op":"OR","conditions":[permanent_state(first)?,permanent_state(second)?]})
        }
        _ => {
            let mut test = selection::filter(phrase.split_once(' ')?.1, false)?;
            test.as_object_mut()?.remove("zones");
            test
        }
    })
}

// CR 113.2c, 707.10b. Stack copies use the printed ability's key. Only
// direct tests belong to this resolution, never a delayed or granted body.
pub(super) fn bind_resolution_ordinal(envelope: &mut Value, text: &str, id: &str) -> Option<()> {
    const KEY: &str = "ability.resolutionThisTurn";
    const FULL: &str = " time this ability has resolved this turn";
    if !text.contains(FULL) && !text.contains("it's the ") {
        return Some(());
    }
    let readers = envelope
        .to_string()
        .matches(r#""ability.resolutionThisTurn""#)
        .count();
    if readers == 0 {
        return Some(());
    }
    let (before, _) = text.split_once(FULL)?;
    if before.contains("it's the ")
        || !matches!(envelope["kind"].as_str(), Some("ACTIVATED" | "TRIGGERED"))
        || envelope["isManaAbility"] == true
    {
        return None;
    }
    let mut bound = 0;
    for step in envelope["effect"].as_array_mut()? {
        if step["op"] == "IF" && step["cond"]["lhs"]["MEMORY"] == KEY {
            step["cond"]["lhs"]["MEMORY"] = json!(format!("{KEY}.{id}"));
            bound += 1;
        }
    }
    (readers == bound).then_some(())
}

// The IF instruction tests its controller, unlike an intervening-if
// clause, which tests the source or the bound event subject. Keep the
// predicate on the one object the condition actually names (CR 608.2h).
pub(super) fn resolution_condition<'i>(
    pair: Pair<'i, Rule>,
    departed_as_cost: bool,
    pronoun: impl FnMut(&str) -> Option<Value>,
) -> Option<Value> {
    resolution_condition_at(pair, departed_as_cost, None, pronoun)
}

/// A condition on the same action's target is checked before it moves.
pub(super) fn resolution_condition_at<'i>(
    pair: Pair<'i, Rule>,
    departed_as_cost: bool,
    target: Option<&Value>,
    mut pronoun: impl FnMut(&str) -> Option<Value>,
) -> Option<Value> {
    let condition_on = |name, predicate| condition_on(name, predicate, target);
    if pair.as_rule() == Rule::spent_runtime {
        let source = if pair.as_str().ends_with(" that spell") {
            pronoun("that spell")?
        } else {
            json!({"ref":"SELF"})
        };
        return spent_by(pair, source);
    }
    if pair.as_rule() == Rule::seat_test {
        // "They" is the player of the event only where nothing else could be meant.
        return (pronoun("that player")?["ref"] == "THAT_PLAYER")
            .then(|| super::joined_forms::seat_condition(pair.as_str()))?;
    }
    if pair.as_rule() == Rule::x_threshold {
        let n = pair
            .as_str()
            .strip_prefix("x is ")?
            .replace(" or greater", " or more")
            .replace("greater than ", "more than ");
        return compare(json!("X"), &n);
    }
    if pair.as_rule() == Rule::resolution_ordinal {
        let (cmp, n) = match pair.into_inner().next()?.as_str() {
            "first or second" => ("LE", 2),
            "first" => ("EQ", 1),
            "second" => ("EQ", 2),
            "third" => ("EQ", 3),
            "fourth" => ("EQ", 4),
            _ => return None,
        };
        return Some(json!({"pred":"COMPARE","cmp":cmp,
            "lhs":{"MEMORY":"ability.resolutionThisTurn"},"rhs":{"LITERAL":n}}));
    }
    if pair.as_rule() == Rule::named_condition {
        let text = pair.as_str();
        let mut parts = pair.into_inner();
        let mut subject = pronoun(parts.next()?.as_str())?;
        let test = parts.next()?;
        if matches!(
            test.as_rule(),
            Rule::named_attribute | Rule::named_spell_value
        ) {
            let (attribute, amount) =
                ["power", "toughness", "mana value"]
                    .into_iter()
                    .find_map(|attr| {
                        let remaining = test.as_str().strip_prefix(attr)?.strip_prefix(' ')?;
                        let amount = remaining
                            .strip_prefix("is ")
                            .or_else(|| remaining.strip_prefix("was "));
                        Some((attr, amount.unwrap_or(remaining)))
                    })?;
            let amount = amount
                .replace(" or greater", " or more")
                .replace("greater than ", "more than ");
            subject.get("ref")?;
            subject["attr"] = json!(attribute.replace(' ', "_").to_ascii_uppercase());
            return compare(json!({"ATTR":subject}), &amount);
        }
        let predicate = match test.as_rule() {
            Rule::source_counter if test.as_str().starts_with("has ") => counter_condition(test)?,
            Rule::permanent_state => permanent_state(test.as_str())?,
            Rule::static_keyword => {
                json!({"pred":"HAS_KEYWORD","keyword":test.as_str().replace(' ',"_").to_ascii_uppercase()})
            }
            _ => return None,
        };
        return condition_on(
            subject,
            if text.contains(" isn't ")
                || text.contains(" is not ")
                || text.starts_with("it's not ")
            {
                json!({"op":"NOT","condition":predicate})
            } else {
                predicate
            },
        );
    }
    map_condition(pair, |test| {
        if !matches!(test.as_rule(), Rule::source_test | Rule::counter_on_test) {
            return atom(test);
        }
        let text = test.as_str();
        // No free past tense outside an established departure. The
        // source is the original object, never the card in its new zone.
        if text.starts_with("it had ") || text.starts_with("~ had ") {
            if !departed_as_cost {
                return None;
            }
            return condition_on(json!({"ref":"SELF"}), atom(test)?);
        }
        let named = if text.starts_with("it ") {
            pronoun("it")?
        } else {
            json!({"ref":"SELF"})
        };
        condition_on(named, atom(test)?)
    })
}
fn condition_on(mut named: Value, predicate: Value, target: Option<&Value>) -> Option<Value> {
    // Source totals and battlefield membership already carry their
    // own selector. Do not silently substitute a different object.
    if predicate["pred"] == "COMPARE" {
        return (named["ref"] == "SELF").then_some(predicate);
    }
    // COUNTERS, including negative checks, use the characteristics
    // of the one named object even after it leaves the battlefield.
    let negative = predicate["op"] == "NOT";
    let leaf = if negative {
        &predicate["condition"]
    } else {
        &predicate
    };
    if leaf["pred"] == "HAS_COUNTER" {
        named["attr"] = json!({"COUNTERS":leaf["kind"].as_str()?});
        let cmp = leaf["cmp"].as_str().unwrap_or("GE");
        let value = leaf
            .get("value")
            .cloned()
            .unwrap_or_else(|| json!({"LITERAL":1}));
        let count = json!({"pred":"COMPARE","cmp":cmp,"lhs":{"ATTR":named},"rhs":value});
        return Some(if negative {
            json!({"op":"NOT","condition":count})
        } else {
            count
        });
    }
    named["pred"] = json!("SAME_AS");
    let zones = if named["ref"] == "TARGET"
        && let Some(slot) = target
        && slot["slot"] == named["slot"]
        && let Some(zones) = slot["selector"].get("zones")
    {
        zones.clone()
    } else if leaf["pred"] == "WAS_CAST" {
        json!(["BATTLEFIELD", "STACK"])
    } else {
        json!(["BATTLEFIELD"])
    };
    compare(
        json!({"COUNT":{"zones":zones,"op":"AND","conditions":[named,predicate]}}),
        "one or more",
    )
}

fn map_condition<'i>(
    pair: Pair<'i, Rule>,
    mut lower: impl FnMut(Pair<'i, Rule>) -> Option<Value>,
) -> Option<Value> {
    let mut parts = pair.into_inner();
    let first = lower(parts.next()?)?;
    let Some(join) = parts.next() else {
        return Some(first);
    };
    let mut predicates = vec![first, lower(parts.next()?)?];
    while let Some(op) = parts.next() {
        if op.as_str() != join.as_str() {
            return None;
        }
        predicates.push(lower(parts.next()?)?);
    }
    Some(json!({"op":join.as_str().trim().to_ascii_uppercase(),"conditions":predicates}))
}

/// CR 603.6a. Evaluate a typed filter on the entry snapshots, not
/// the set of permanents that happen to remain on the battlefield.
pub(super) fn entry_count(noun: &str, controller: Option<&str>) -> Option<Value> {
    let mut filter = selection::filter(noun, false)?;
    filter.as_object_mut()?.remove("zones");
    if let Some(actor) = controller {
        filter = json!({"op":"AND","conditions":[filter,selection::controlled(actor)]});
    }
    Some(json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{"where":filter}}}))
}

// CR 701.21a. A permanent can only be sacrificed by its
// controller. Query that player on the pre-event snapshot.
pub(super) fn sacrifice_count(noun: &str, actor: Option<&str>) -> Option<Value> {
    let mut filter = selection::filter(noun, false)?;
    filter.as_object_mut()?.remove("zones");
    if let Some(actor) = actor {
        filter = json!({"op":"AND","conditions":[filter,selection::controlled(actor)]});
    }
    Some(json!({"HISTORY":{"PERMANENTS_SACRIFICED_THIS_TURN":{"where":filter}}}))
}

fn opponent_resource(test: Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    if text == "no opponent has more life than that player" {
        // CR 603.4. A tie qualifies. Bind the specific player named by
        // the event, and repeat the comparison on resolution.
        return Some(json!({"pred":"COMPARE","cmp":"GE",
            "lhs":{"PLAYER_ATTR":{"ref":"THAT_PLAYER","attr":"LIFE"}},
            "rhs":{"MEMORY":"opponent.maxLife"}}));
    }
    if let Some(attr) = text
        .strip_prefix("an opponent has more ")
        .and_then(|s| s.strip_suffix(" than you"))
        .or_else(|| {
            text.strip_prefix("you have more ")?
                .strip_suffix(" than each opponent")
        })
        .or_else(|| {
            text.strip_prefix("you have fewer ")?
                .strip_suffix(" than an opponent")
        })
        .or_else(|| {
            text.strip_prefix("you have less ")?
                .strip_suffix(" than an opponent")
        })
    {
        let (key, stat) = match attr {
            "life" => ("opponent.maxLife", "LIFE"),
            "cards in hand" => ("opponent.maxHand", "HAND_SIZE"),
            "cards in their graveyard" | "cards in your graveyard" => {
                ("opponent.maxGraveyard", "GRAVEYARD_SIZE")
            }
            _ => return None,
        };
        let player = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":stat}});
        let most = json!({"MEMORY":key});
        return Some(if text.ends_with("than each opponent") {
            json!({"pred":"COMPARE","cmp":"GT","lhs":player,"rhs":most})
        } else {
            json!({"pred":"COMPARE","cmp":"GT","lhs":most,"rhs":player})
        });
    }
    let n = test.into_inner().next()?.as_str();
    if text.starts_with("you have ") {
        return compare(json!({"MEMORY":"controller.opponents"}), n);
    }
    // Minima and maxima can answer directional thresholds. An exact
    // existence test (e.g. one opponent at 3) requires a different query.
    let mut predicate = compare(Value::Null, n)?;
    let upper = match predicate["cmp"].as_str()? {
        "LT" | "LE" => true,
        "GT" | "GE" => false,
        // Hand and graveyard sizes are nonnegative. A player can
        // have negative life, so zero life is not a minimum test.
        "EQ" if predicate["rhs"]["LITERAL"] == 0 && !text.ends_with(" life") => true,
        _ => return None,
    };
    let stat = match text.split_whitespace().next_back()? {
        "life" => "Life",
        "hand" => "Hand",
        "graveyard" => "Graveyard",
        _ => return None,
    };
    let players = if text.starts_with("a player ") {
        "game"
    } else {
        "opponent"
    };
    let direction = if upper { "min" } else { "max" };
    predicate["lhs"] = json!({"MEMORY":format!("{players}.{direction}{stat}")});
    Some(predicate)
}

fn atom(test: Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    match test.as_rule() {
        rule if super::clauses::is_condition(rule) => super::clauses::condition(&test),
        Rule::source_stat_test => {
            let (attr, n) = text.strip_prefix("~'s ")?.split_once(" is ")?;
            let n = n
                .replace(" or greater", " or more")
                .replace("greater than ", "more than ");
            compare(
                json!({"ATTR":{"ref":"SELF","attr":attr.to_ascii_uppercase()}}),
                &n,
            )
        }
        // CR 303.4m. "Enchanted" names the object the source is
        // attached to. Unattached objects satisfy neither tap state.
        Rule::attached_tap_test => {
            let state = text.rsplit_once(' ')?.1.to_ascii_uppercase();
            compare(
                json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    {"pred":"SAME_AS","ref":"ENCHANTED"},{"pred":state}
                ]}}),
                "one",
            )
        }
        Rule::cast_origin => cast_origin(text.strip_prefix("~ was cast from ")?),
        Rule::opponent_resource => opponent_resource(test),
        Rule::day_condition => compare(
            json!({"MEMORY":"game.dayNight"}),
            if text.contains("neither") {
                "0"
            } else if text.ends_with("night") {
                "2"
            } else {
                "1"
            },
        ),
        Rule::starter_test => compare(
            json!({"MEMORY":"controller.startedGame"}),
            if text == "you were the starting player" {
                "1"
            } else {
                "0"
            },
        ),
        Rule::starting_life => {
            let mut lhs = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}});
            let mut rhs = json!({"MEMORY":"controller.startingLife"});
            let cmp = if let Some(n) = test.into_inner().next() {
                rhs = json!({"MATH":{"op":"ADD","lhs":rhs,"rhs":super::semantic::literal(n)?}});
                "GE"
            } else {
                // Doubling the live total preserves the comparison for an odd starting total.
                let rest = text
                    .strip_prefix("your life total is ")?
                    .strip_suffix("your starting life total")?;
                let relation = if let Some(rel) = rest.strip_suffix("half ") {
                    lhs = json!({"MATH":{"op":"MUL","lhs":lhs,"rhs":{"LITERAL":2}}});
                    rel
                } else {
                    rest
                };
                match relation.trim() {
                    "less than or equal to" => "LE",
                    "greater than or equal to" | "at least" => "GE",
                    "less than" => "LT",
                    "greater than" => "GT",
                    "equal to" => "EQ",
                    _ => return None,
                }
            };
            Some(json!({"pred":"COMPARE","cmp":cmp,"lhs":lhs,"rhs":rhs}))
        }
        Rule::entered_history => {
            let mut parts = test.into_inner();
            let amount = parts.next()?;
            let another = amount.as_str() == "another ";
            let n = if another {
                "one or more"
            } else {
                guard_number(amount)?
            };
            let noun = parts.next()?.as_str();
            let actor = if text.contains(" under your control ") {
                Some("CONTROLLER")
            } else if text.contains(" under an opponent's control ") {
                Some("EACH_OPPONENT")
            } else {
                None
            };
            let other;
            let kind = if another {
                other = format!("other {noun}");
                other.as_str()
            } else {
                noun
            };
            compare(entry_count(kind, actor)?, n)
        }
        Rule::control_pair => {
            let mut parts = test.into_inner();
            let left = selection::filter(parts.next()?.as_str(), false)?;
            let operator = parts.next()?.as_str().trim().to_ascii_uppercase();
            let right = selection::filter(parts.next()?.as_str(), false)?;
            Some(
                json!({"op":operator,"conditions":[{"pred":"CONTROLS","selector":left},{"pred":"CONTROLS","selector":right}]}),
            )
        }
        Rule::resource_test => {
            let stat = if text.starts_with("your library") {
                "LIBRARY_SIZE"
            } else if text.starts_with("your hand") {
                "HAND_SIZE"
            } else {
                "GRAVEYARD_SIZE"
            };
            compare(
                json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":stat}}),
                test.into_inner().next().map_or("no", |p| p.as_str()),
            )
        }
        Rule::zone_count => {
            let mut parts = test.into_inner();
            let threshold = guard_number(parts.next()?)?;
            let kind = parts.next().map_or("", |p| p.as_str());
            let zone = text.rsplit_once(" in ")?.1;
            if text.starts_with("you have ") && zone != "your graveyard" {
                return None;
            }
            if kind.is_empty() && zone == "your graveyard" && text.starts_with("you have ") {
                return compare(
                    json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"GRAVEYARD_SIZE"}}),
                    threshold,
                );
            }
            let count = super::statics::collection(format!("{kind} cards in {zone}").trim())?;
            compare(count, threshold)
        }
        Rule::attacking_test => {
            let mut parts = test.into_inner();
            let threshold = guard_number(parts.next()?)?;
            let group = parts.next()?.as_str();
            if text.ends_with(" attacking you") {
                if !matches!(group, "creature" | "creatures") {
                    return None;
                }
                return compare(json!({"MEMORY":"controller.attackedBy"}), threshold);
            }
            let mut pred = selection::live_filter(group, false)?;
            pred.as_object_mut()?.remove("zones")?;
            compare(
                json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND",
                 "conditions":[pred,{"pred":"ATTACKING"}]}}),
                threshold,
            )
        }
        Rule::quantified_history => {
            let mut parts = test.into_inner();
            let threshold = guard_number(parts.next()?)?;
            if text.contains(" sacrificed ") {
                let actor = if text.starts_with("an opponent ") {
                    // Aggregating multiple opponents cannot prove that
                    // one of them paid a higher or exact threshold.
                    if threshold != "one or more" {
                        return None;
                    }
                    "EACH_OPPONENT"
                } else {
                    "CONTROLLER"
                };
                let n = sacrifice_count(parts.next()?.as_str(), Some(actor))?;
                return compare(n, threshold);
            }
            if text.contains(" died") {
                if text == "a creature died under your control this turn" {
                    return compare(json!({"MEMORY":"controller.creatureDied"}), "1");
                }
                let mut terms = vec![];
                if text.contains(" nontoken ") {
                    terms.push(json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}}));
                }
                if text.contains(" token ") {
                    terms.push(json!({"pred":"IS_TOKEN"}));
                }
                if text.contains(" under your control ") {
                    terms.push(selection::controlled("CONTROLLER"));
                }
                if text.contains(" under an opponent's control ") {
                    terms.push(selection::controlled("EACH_OPPONENT"));
                }
                let mut query = json!({});
                if terms.len() == 1 {
                    query["where"] = terms.pop()?;
                } else if !terms.is_empty() {
                    query["where"] = json!({"op":"AND","conditions":terms});
                }
                return compare(
                    json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":query}}),
                    threshold,
                );
            }
            let opponent = text.starts_with("an opponent cast ");
            if opponent && threshold != "one or more" {
                // An existential test over opponents is not a sum.
                // Only inclusive lower bounds can use the maximum.
                if parts.next().is_some()
                    || !(threshold.ends_with(" or more")
                        || threshold.starts_with("at least ")
                        || threshold.starts_with("more than "))
                {
                    return None;
                }
                return compare(
                    json!({"MEMORY":"opponent.maxSpellsCastThisTurn"}),
                    threshold,
                );
            }
            let mut query =
                json!({"player":{"ref":if opponent {"EACH_OPPONENT"}else{"CONTROLLER"}}});
            if let Some(kind) = parts.next() {
                let mut pred = if let Some(color @ ("red" | "green" | "blue" | "black" | "white")) =
                    kind.as_str().strip_suffix(" instant or sorcery")
                {
                    json!({"op":"AND","conditions":[{"pred":"HAS_COLOR","value":{"name":color}},selection::typed_card("instant or sorcery")?]})
                } else {
                    selection::spell_filter(kind.as_str())?
                };
                pred.as_object_mut()?.remove("zones");
                query["where"] = pred;
            }
            let neg = text.contains("n't cast ") || text.contains(" not cast ");
            if neg && threshold != "one or more" {
                return None;
            }
            compare(
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":query}}),
                if neg { "no" } else { threshold },
            )
        }
        Rule::attack_power => {
            let n = test.into_inner().next()?;
            compare(
                json!({"MEMORY":"combat.attackedPower"}),
                &format!("{} or more", n.as_str()),
            )
        }
        Rule::field_presence => {
            let mut terms = test.into_inner();
            let quantifier = terms.next()?;
            let group = terms.next()?.as_str();
            let other = quantifier.as_str() == "another ";
            let threshold = if quantifier.as_rule() == Rule::article {
                "one or more"
            } else {
                quantifier.as_str()
            };
            compare(
                json!({"COUNT":selection::live_filter(group,other)?}),
                threshold,
            )
        }
        Rule::empty_field => {
            let noun = text
                .strip_prefix("there are no ")
                .and_then(|s| s.strip_suffix(" on the battlefield"))
                .or_else(|| {
                    text.strip_prefix("no ")?
                        .strip_suffix(" are on the battlefield")
                })?;
            compare(json!({"COUNT":selection::filter(noun,false)?}), "no")
        }
        Rule::field_or_yard => {
            let mut parts = test.into_inner();
            let field = selection::filter(parts.next()?.as_str(), false)?;
            let card = selection::typed_card(parts.next()?.as_str())?;
            let yard = json!({"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[card,
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}});
            Some(json!({"op":"OR","conditions":[
                {"pred":"CONTROLS","selector":field},
                compare(yard,"one or more")?
            ]}))
        }
        Rule::dilemma_test => compare(json!({"MEMORY":"controller.dilemmas"}), "one or more"),
        Rule::full_party => compare(json!({"MEMORY":"controller.partySize"}), "4"),
        Rule::counter_on_test => counter_condition(test),
        Rule::distinct_test => {
            let attr = match text.split_once(" different ")?.1 {
                "powers" => "POWER",
                "toughnesses" => "TOUGHNESS",
                "mana values" => "MANA_VALUE",
                "names" => "NAME",
                _ => return None,
            };
            let mut parts = test.into_inner();
            let threshold = parts.next()?.as_str();
            if !threshold.ends_with(" or more") && !threshold.starts_with("at least ") {
                return None;
            }
            let kind = parts.next()?.as_str();
            let selector = selection::live_filter(&format!("{kind} you control"), false)?;
            compare(
                json!({"DISTINCT":{"attr":attr,"selector":selector}}),
                threshold,
            )
        }
        Rule::player_fact => {
            let key = match text {
                "an opponent was dealt damage this turn" => "history.opponentDealtDamageThisTurn",
                "a permanent you controlled left the battlefield this turn"
                | "a permanent left the battlefield under your control this turn" => {
                    "controller.permanentLeft"
                }
                "a nonland permanent left the battlefield this turn or a spell was warped this turn" =>
                {
                    return Some(json!({"op":"OR","conditions":[
                        compare(json!({"MEMORY":"turn.nonlandLeft"}), "1")?,
                        compare(json!({"MEMORY":"turn.spellWarped"}), "1")?
                    ]}));
                }
                "you gained or lost life this turn" => {
                    return Some(json!({"op":"OR","conditions":[
                        compare(json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}), "one or more")?,
                        compare(json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}), "one or more")?
                    ]}));
                }
                "you haven't cast a spell from your hand this turn" => {
                    return compare(json!({"MEMORY":"controller.castFromHand"}), "no");
                }
                "you didn't cast a spell this turn" => {
                    return compare(
                        json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
                        "no",
                    );
                }
                "there is no monarch" => return compare(json!({"MEMORY":"game.hasMonarch"}), "no"),
                _ if text.starts_with("an opponent has ") || text == "an opponent is poisoned" => {
                    let minimum = test
                        .into_inner()
                        .next()
                        .map_or("one or more", |p| p.as_str());
                    if !minimum.ends_with(" or more") {
                        return None;
                    }
                    return compare(json!({"MEMORY":"opponent.maxPoison"}), minimum);
                }
                "you have the city's blessing" => "controller.citysBlessing",
                "you have an enduring story" => "controller.enduringStory",
                "you've completed a dungeon" | "you have completed a dungeon" => {
                    "controller.completedDungeon"
                }
                "you've committed a crime this turn" | "you committed a crime this turn" => {
                    "controller.crimeThisTurn"
                }
                "a card left your graveyard this turn" => "controller.cardLeftGraveyard",
                "a creature died under your control this turn" => "controller.creatureDied",
                "you descended this turn" => "controller.descended",
                "you're the monarch" | "you are the monarch" => "controller.monarch",
                "you have the initiative" => "controller.initiative",
                "you control your leader" | "you control your commander" => {
                    "controller.controlsOwnLeader"
                }
                "you control a leader" | "you control a commander" => "controller.controlsLeader",
                _ => return None,
            };
            compare(json!({"MEMORY":key}), "1")
        }
        Rule::opponent_more => {
            let mut parts = test.into_inner().peekable();
            let delta = parts.next_if(|p| p.as_rule() == Rule::number);
            let noun = parts.next()?.as_str();
            let key = opponent_maximum(noun)?;
            let controlled = selection::filter(&format!("{noun} you control"), false)?;
            if let Some(number) = delta {
                let n = super::semantic::quantity(number.as_str())?;
                if n == 0 {
                    return None;
                }
                return Some(json!({"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":key},
                    "rhs":{"MATH":{"op":"ADD","lhs":{"COUNT":controlled},"rhs":{"LITERAL":n}}}}));
            }
            Some(if text.ends_with("than each opponent") {
                json!({"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":controlled},"rhs":{"MEMORY":key}})
            } else {
                json!({"pred":"COMPARE","cmp":"GT","lhs":{"MEMORY":key},"rhs":{"COUNT":controlled}})
            })
        }
        Rule::speed_test => {
            Some(json!({"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}}))
        }
        Rule::static_threshold => super::statics::threshold(test),
        Rule::source_test => Some(match text {
            "~ was cast" => json!({"pred":"WAS_CAST"}),
            "~ is on the battlefield" => on_battlefield()?,
            "~ is prepared" => json!({"pred":"HAS_DESIGNATION","kind":"prepared"}),
            "~ isn't prepared" => {
                json!({"op":"NOT","condition":{"pred":"HAS_DESIGNATION","kind":"prepared"}})
            }
            "~ is renowned" | "~ is monstrous" | "~ is suspected" => {
                permanent_state(text.strip_prefix("~ is ")?)?
            }
            "~ isn't renowned" | "~ isn't monstrous" | "~ isn't suspected" => {
                json!({"op":"NOT","condition":permanent_state(text.strip_prefix("~ isn't ")?)?})
            }
            "~ is not renowned" | "~ is not monstrous" | "~ is not suspected" => {
                json!({"op":"NOT","condition":permanent_state(text.strip_prefix("~ is not ")?)?})
            }
            "~ wasn't cast" => json!({"op":"NOT","condition":{"pred":"WAS_CAST"}}),
            "~ entered this turn" => json!({"pred":"ENTERED_THIS_TURN"}),
            "~ is attacking or blocking" => permanent_state("attacking or blocking")?,
            "~ is blocked" => json!({"pred":"BLOCKED"}),
            "~ is attacking" | "~ is blocking" | "~ is tapped" | "~ is untapped" => {
                json!({"pred":text.strip_prefix("~ is ")?.to_ascii_uppercase()})
            }
            _ if text.contains(" counter") => return counter_condition(test.into_inner().next()?),
            _ => {
                let negative = text.starts_with("~ isn't ");
                let noun = text
                    .strip_prefix("~ is a ")
                    .or_else(|| text.strip_prefix("~ is an "))
                    .or_else(|| text.strip_prefix("~ isn't a "))
                    .or_else(|| text.strip_prefix("~ isn't an "))?;
                let mut selector = selection::filter(noun, false)?;
                selector.as_object_mut()?.remove("zones");
                if negative {
                    json!({"op":"NOT","condition":selector})
                } else {
                    selector
                }
            }
        }),
        Rule::turn_test => {
            let (key, threshold) = match text {
                "it's the first combat phase of the turn" => ("turn.firstCombat", "1"),
                "it's your main phase" => ("turn.controllerMain", "1"),
                "it's your turn" => ("turn.controllerActive", "1"),
                "it's not your turn" | "it isn't your turn" => ("turn.controllerActive", "0"),
                "you attacked this turn" => ("turn.controllerAttacked", "1"),
                "you didn't attack this turn"
                | "you haven't attacked this turn"
                | "you didn't attack with a creature this turn"
                | "you haven't attacked with a creature this turn" => {
                    ("turn.controllerAttacked", "0")
                }
                "no spells were cast last turn" => ("turn.lastMaxSpells", "0"),
                "a player cast two or more spells last turn" => {
                    ("turn.lastMaxSpells", "two or more")
                }
                _ => return None,
            };
            compare(json!({"MEMORY":key}), threshold)
        }
        Rule::evidence_test => compare(
            json!({"MEMORY":"costPaid.collectEvidence"}),
            if text.contains("wasn't") {
                "no"
            } else {
                "one or more"
            },
        ),
        Rule::sacrifice_quality_test => {
            let quality = selection::typed_card(test.into_inner().next()?.as_str())?;
            let name = super::activated::single_quality(&quality)?;
            compare(
                json!({"MEMORY":format!("cost.object.sacrificed.type.{name}")}),
                "one or more",
            )
        }
        Rule::beheld_test => {
            let quality = selection::typed_card(test.into_inner().next()?.as_str())?;
            let link = super::activated::beheld_link(&quality)?;
            compare(json!({"MEMORY":format!("costPaid.{link}")}), "one or more")
        }
        Rule::printed_alternative_test | Rule::entry_alternative => {
            let name = test.into_inner().next()?.as_str();
            compare(json!({"MEMORY":format!("costPaid.{name}")}), "one or more")
        }
        Rule::cost_test if text.starts_with("the gift ") => {
            let (cmp, n) = if text == "the gift was promised" {
                ("GE", 1)
            } else {
                ("EQ", 0)
            };
            Some(
                json!({"pred":"COMPARE","cmp":cmp,"lhs":{"MEMORY":"costPaid.gift"},"rhs":{"LITERAL":n}}),
            )
        }
        Rule::cost_test => {
            // CR 702.33b–d. A named kicker is linked to its own
            // payment, independently of how many kickers were paid.
            if let Some(cost) = test.into_inner().next() {
                let fee =
                    fineprint_dsl::mana::ManaCostDSL::parse(&cost.as_str().to_ascii_uppercase())
                        .ok()?;
                compare(
                    json!({"MEMORY":format!("costPaid.kicker.{fee}")}),
                    "one or more",
                )
            } else if text.ends_with("didn't escape") {
                compare(json!({"MEMORY":"costPaid.escape"}), "0")
            } else if text.ends_with("escaped") {
                compare(json!({"MEMORY":"costPaid.escape"}), "one or more")
            } else if text.ends_with("was cast using teamwork") {
                compare(json!({"MEMORY":"costPaid.teamwork"}), "one or more")
            } else if text.ends_with("kicked twice") {
                compare(json!({"MEMORY":"costPaid.kicker"}), "two")
            } else {
                let key = if text.ends_with("kicked") {
                    "costPaid.kicker"
                } else {
                    "costPaid.bargain"
                };
                compare(json!({"MEMORY":key}), "one or more")
            }
        }
        Rule::cast_pair => {
            let mut tests = vec![];
            for kind in test.into_inner() {
                let mut pred = selection::spell_filter(kind.as_str())?;
                pred.as_object_mut()?.remove("zones");
                let query = json!({"player":{"ref":"CONTROLLER"},"where":pred});
                tests.push(compare(
                    json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":query}}),
                    "one or more",
                )?);
            }
            Some(json!({"op":"AND","conditions":tests}))
        }
        Rule::personal_history => {
            let key = if text.contains(" discarded ") {
                "controller.discardsThisTurn"
            } else if text.contains(" created ") {
                "controller.tokensCreatedThisTurn"
            } else if text.contains(" lost ") {
                "controller.lifeLostLastTurn"
            } else if text.contains(" gained ") {
                "controller.lifeGainedLastTurn"
            } else if text.contains(" drew ") {
                "controller.cardsDrawnLastTurn"
            } else {
                "controller.spellsCastLastTurn"
            };
            let n = match test.into_inner().next() {
                Some(amount) => guard_number(amount)?,
                None => "one or more",
            };
            compare(json!({"MEMORY":key}), n)
        }
        Rule::player_history => {
            let part = test.into_inner().next();
            if text == "an opponent lost life this turn" {
                // Keep existing wire representation when no quantity is specified.
                return compare(
                    json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"}}}}),
                    "one or more",
                );
            }
            let group = if text.starts_with("a player ") {
                "game"
            } else {
                "opponent"
            };
            let stat = if text.contains(" lost ") {
                "LifeLost"
            } else if text.contains(" gained ") {
                "LifeGained"
            } else {
                "Drawn"
            };
            let period = if text.ends_with(" last turn") {
                "LastTurn"
            } else {
                "ThisTurn"
            };
            let value = json!({"MEMORY":format!("{group}.max{stat}{period}")});
            let predicate = compare(value, part.map_or("one or more", |p| p.as_str()))?;
            // Maximum answers existential lower bounds only.
            matches!(predicate["cmp"].as_str(), Some("GE" | "GT")).then_some(predicate)
        }
        Rule::history_test => {
            let part = test.into_inner().next();
            let mut query = json!({"player":{"ref":"CONTROLLER"}});
            let key = if text.starts_with("you") && text.contains(" gained ") {
                "LIFE_GAINED_THIS_TURN"
            } else if text.starts_with("you") && text.contains(" lost ") {
                "LIFE_LOST_THIS_TURN"
            } else if text.starts_with("an opponent lost") {
                // A sum over opponents answers existence, not individual thresholds.
                if part.is_some() {
                    return None;
                }
                query["player"] = json!({"ref":"EACH_OPPONENT"});
                "LIFE_LOST_THIS_TURN"
            } else if text.ends_with(" died this turn") {
                query = json!({});
                "CREATURES_DIED_THIS_TURN"
            } else if text.contains(" cast ") {
                if let Some(filter) = &part {
                    let mut predicate = selection::spell_filter(filter.as_str())?;
                    predicate.as_object_mut()?.remove("zones");
                    query["where"] = predicate;
                }
                "SPELLS_CAST_THIS_TURN"
            } else {
                "CARDS_DRAWN_THIS_TURN"
            };
            let threshold = part
                .filter(|p| p.as_rule() == Rule::comparison)
                .map_or("one or more", |p| p.as_str());
            compare(json!({"HISTORY":{(key):query}}), threshold)
        }
        Rule::shared_name_test => {
            let threshold = test.into_inner().next()?.as_str();
            if !threshold.starts_with("at least ") && !threshold.ends_with(" or more") {
                return None;
            }
            let key = match text
                .strip_suffix(" with the same name")?
                .split(' ')
                .next_back()?
            {
                "lands" => "controller.mostNamedLands",
                "artifacts" => "controller.mostNamedArtifacts",
                "creatures" => "controller.mostNamedCreatures",
                "enchantments" => "controller.mostNamedEnchantments",
                "permanents" => "controller.mostNamedPermanents",
                _ => return None,
            };
            compare(json!({"MEMORY":key}), threshold)
        }
        Rule::attack_size => compare(
            json!({"MEMORY":"controller.declaredAttackers"}),
            test.into_inner().next()?.as_str(),
        ),
        Rule::owned_exile => {
            let mut fields = test.into_inner();
            let threshold = guard_number(fields.next()?)?;
            let kind = fields.next().map_or("", |p| p.as_str());
            let count = super::statics::exile_count(
                kind,
                text.starts_with("an opponent owns "),
                Some("SELF"),
            )?;
            compare(count, threshold)
        }
        Rule::typed_hand => {
            let mut fields = test.into_inner();
            let threshold = guard_number(fields.next()?)?;
            let kind = selection::typed_card(fields.next()?.as_str())?;
            let held = json!({"COUNT":{"zones":["HAND"],"op":"AND","conditions":[
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},kind]}});
            compare(held, threshold)
        }
        Rule::player_test => {
            let attr = match text.split(' ').next_back()? {
                "life" => "LIFE",
                "hand" => "HAND_SIZE",
                "graveyard" => "GRAVEYARD_SIZE",
                "library" => "LIBRARY_SIZE",
                _ => return None,
            };
            let mut predicate = compare(
                json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":attr}}),
                test.into_inner().next().map_or("no", |p| p.as_str()),
            )?;
            if text.starts_with("you have fewer than ") {
                predicate["cmp"] = json!("LT");
            }
            Some(predicate)
        }
        Rule::controls_test => controls_condition(test),
        _ => None,
    }
}

fn opponent_maximum(noun: &str) -> Option<&'static str> {
    Some(match noun {
        "lands" => "opponent.maxLands",
        "creatures" => "opponent.maxCreatures",
        "artifacts" => "opponent.maxArtifacts",
        _ => return None,
    })
}

fn controls_condition(test: Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    if let Some(phrase) = text
        .strip_prefix("any player controls ")
        .or_else(|| text.strip_prefix("a player controls "))
    {
        // This is an existential test on all battlefield objects. Do not
        // apply this reduction to a per-player numerical threshold.
        let item = phrase
            .strip_prefix("a ")
            .or_else(|| phrase.strip_prefix("an "))?;
        let selector = selection::live_filter(item, false)?;
        return compare(json!({"COUNT":selector}), "one or more");
    }

    let no_opponent = text.starts_with("no opponent");
    let opponent = text.starts_with("an opponent") || no_opponent;
    let negative = text.starts_with("you don't") || no_opponent;
    let team = text.starts_with("your team controls ");
    let mut noun = text
        .split_once(if opponent || team {
            " controls "
        } else {
            " control "
        })?
        .1;
    let opponents = text.starts_with("your opponents");
    let except_self = noun.ends_with(" other than ~");
    if except_self {
        noun = noun.strip_suffix(" other than ~")?;
    }
    let part = test.into_inner().next()?;
    if team {
        // Count the union across teammates, including the trigger's
        // controller. Requiring one player to meet the threshold differs.
        let (count, item) = if part.as_rule() == Rule::guard_amount {
            (
                part.as_str(),
                noun.strip_prefix(part.as_str())?.strip_prefix(' ')?,
            )
        } else if let Some(rest) = noun.strip_prefix("no ") {
            ("0", rest)
        } else {
            ("one or more", noun.split_once(' ')?.1)
        };
        let mut selector =
            selection::live_filter(item, except_self || noun.starts_with("another "))?;
        selector.as_object_mut()?.remove("zones");
        let team = json!({"pred":"CONTROLLED_BY","player":{"players":"YOUR_TEAM"}});
        return compare(
            json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[selector,team]}}),
            count,
        );
    }
    if part.as_rule() == Rule::guard_amount {
        noun = noun.strip_prefix(part.as_str())?.strip_prefix(' ')?;
        // CR 109.5. For a minimum on a single opponent use the
        // largest individual count. An exact count, a maximum or
        // an arbitrary filter cannot use this equivalence.
        if opponent && !except_self {
            let key = opponent_maximum(noun)?;
            let check = compare(json!({"MEMORY":key}), part.as_str())?;
            match check["cmp"].as_str()? {
                "GT" => {}
                "GE" if check["rhs"]["LITERAL"] != 0 => {}
                _ => return None,
            }
            return Some(if negative {
                json!({"op":"NOT","condition":check})
            } else {
                check
            });
        }
        if opponent || negative {
            return None;
        }
        let controller = if opponents {
            "EACH_OPPONENT"
        } else {
            "CONTROLLER"
        };
        let mut predicate = selection::live_filter(noun, except_self)?;
        predicate.as_object_mut()?.remove("zones");
        return compare(
            json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[predicate,selection::controlled(controller)]}}),
            part.as_str(),
        );
    }
    let none = noun.starts_with("no ");
    if none && (negative || opponent) {
        return None;
    }
    let another = noun.starts_with("another ") || except_self;
    let selector = selection::live_filter(noun.split_once(' ')?.1, another)?;
    let mut check = json!({"pred":"CONTROLS","selector":selector});
    if opponent || opponents {
        check["player"] = json!({"ref":"EACH_OPPONENT"});
    }
    Some(if none || negative {
        json!({"op":"NOT","condition":check})
    } else {
        check
    })
}

fn owned_leader() -> Value {
    json!({"op":"AND","conditions":[{"pred":"HAS_DESIGNATION","kind":"LEADER"},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]})
}

fn subject(event: &mut Value, subject: Pair<'_, Rule>) -> Option<Value> {
    let name = subject.as_str();
    match name {
        "your leader" | "your commander" => Some(owned_leader()),
        "a leader you control" | "a commander you control" => Some(restrict(
            selection::controlled("CONTROLLER"),
            json!({"pred":"HAS_DESIGNATION","kind":"LEADER"}),
        )),
        "~" => Some(json!({"ref":"SELF"})),
        "enchanted creature" | "enchanted permanent" => Some(json!({"ref":"ENCHANTED"})),
        _ if name.starts_with("enchanted ") => attached_activation(name),
        "equipped creature" => Some(json!({"ref":"EQUIPPED"})),
        "~ or equipped creature" | "~ or enchanted creature" => {
            let host = if name.contains("equipped") {
                "EQUIPPED"
            } else {
                "ENCHANTED"
            };
            Some(json!({"op":"OR","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},{"pred":"SAME_AS","ref":host}
            ]}))
        }
        _ if name.starts_with("~ or another ") => {
            let mut rest = selection::live_filter(name.strip_prefix("~ or another ")?, true)?;
            rest.as_object_mut()?.remove("zones");
            Some(json!({"op":"OR","conditions":[{"pred":"SAME_AS","ref":"SELF"},rest]}))
        }
        _ if name.ends_with(" spell you control") => {
            // Without a zone the event subject matches on the
            // battlefield and on the stack alike.
            let mut nouns = subject.into_inner().next()?.into_inner();
            let (first, second) = (nouns.next()?.as_str(), nouns.next()?.as_str());
            if first != second {
                return None;
            }
            let mut filter = selection::live_filter(&format!("{first} you control"), false)?;
            filter.as_object_mut()?.remove("zones");
            Some(filter)
        }
        _ => {
            let prefix = subject.into_inner().next()?;
            if prefix.as_rule() == Rule::batch {
                event["batch"] = json!("ONE_OR_MORE");
            }
            // Matching uses the complete pre-event battlefield on
            // departures, including attachments and counters (CR 603.10a).
            let mut filter = selection::live_filter(
                name.strip_prefix(prefix.as_str())?,
                prefix.as_str().contains("other"),
            )?;
            filter.as_object_mut()?.remove("zones");
            Some(filter)
        }
    }
}

fn restrict(selector: Value, by: Value) -> Value {
    let predicate = if let Some(r) = selector.get("ref") {
        json!({"pred":"SAME_AS","ref":r})
    } else {
        selector
    };
    json!({"op":"AND","conditions":[predicate,by]})
}

fn blocker_predicate(verb: &str) -> Option<Value> {
    let noun = verb.split_once(" by ").or_else(|| verb.split_once(' '))?.1;
    let name = noun
        .strip_prefix("a ")
        .or_else(|| noun.strip_prefix("an "))
        .or_else(|| noun.strip_prefix("one or more "))?;
    if !name
        .split_whitespace()
        .any(|word| matches!(word, "creature" | "creatures"))
        && !fineprint_dsl::vocab::RulesVocabulary::bundled()
            .ok()?
            .is_subtype_of("Creature", selection::subtype(name)?)
    {
        return None;
    }
    let mut selector = selection::filter(name, false)?;
    selector.as_object_mut()?.remove("zones");
    Some(selector)
}

fn event(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let object = parts.next()?;
    let object_text = object.as_str();
    let mut parts = parts.peekable();
    let chosen = parts.next_if(|p| p.as_rule() == Rule::chosen_subject);
    let verb_pair = parts.next()?;
    let verb = verb_pair.as_str();
    let kind = match verb.split(' ').next()? {
        "enters" | "enter" => "ENTERS",
        "die" | "dies" | "dealt" => "DIES",
        "leave" | "leaves" => "LEAVES_BATTLEFIELD",
        "attack" | "attacks" if verb.ends_with(" alone") => "ATTACKS_ALONE",
        "attack" | "attacks" if verb.ends_with(" blocked") => "ATTACKER_UNBLOCKED",
        "attack" | "attacks" | "and" => "ATTACKS",
        "block" | "blocks" if verb.contains(' ') => "BECOMES_BLOCKED",
        "block" | "blocks" => "BLOCKS",
        "mutate" | "mutates" => "MUTATED",
        "explore" | "explores" => "EXPLORE",
        "exploits" => "SACRIFICED",
        "become" | "becomes" if verb.ends_with(" tapped") => "TAPPED",
        "become" | "becomes" if verb.ends_with(" untapped") => "UNTAPPED",
        "become" | "becomes" if verb.contains(" the target of ") => "BECAME_TARGET",
        "become" | "becomes" if verb.ends_with(" unattached") => "UNATTACHED",
        "become" | "becomes" if verb.contains(" attached to ") => "ATTACHED",
        "become" | "becomes" => "BECOMES_BLOCKED",
        "phase" | "phases" if verb.ends_with(" in") => "PHASED_IN",
        "phase" | "phases" => "PHASED_OUT",
        "specialize" | "specializes" => "SPECIALIZED",
        "transform" | "transforms" => "TRANSFORMED",
        "is" | "are" if verb.contains(" returned to ") => "RETURNED_TO_HAND",
        "is" | "are" if verb.ends_with(" exiled from the battlefield") => "LEAVES_BATTLEFIELD",
        "is" | "are" if verb.contains(" put into ") => {
            // A short graveyard clause is unambiguous only when it
            // names an object on the battlefield, not a card.
            if !verb.ends_with(" from the battlefield")
                && !object_text.starts_with("enchanted ")
                && !object_text.ends_with(" control")
                && !object_text.ends_with(" controls")
            {
                return None;
            }
            "DIES"
        }
        "is" | "are" if verb.ends_with(" up") => "TURNED_FACE_UP",
        "is" | "are" if verb.ends_with(" sacrificed") => "SACRIFICED",
        "is" | "are" if verb.ends_with(" destroyed") => "DESTROYED",
        "deal" | "deals" | "is" | "are" => "DAMAGE_DEALT",
        _ => return None,
    };
    let mut m = json!({"kind":kind});
    let mut sel = subject(&mut m, object)?;
    if let Some(choice) = chosen {
        if sel.get("ref").is_some() || verb.contains("dealt ") || verb.starts_with("block") {
            return None;
        }
        m["filters"]["ofChoice"] = json!(if choice.as_str().contains("chosen type") {
            "chosenType"
        } else {
            "chosenColor"
        });
        if let Some(controller) = choice.into_inner().next() {
            if object_text.contains(" control") {
                return None;
            }
            let mut scope = selection::filter(&format!("permanent{}", controller.as_str()), false)?;
            scope.as_object_mut()?.remove("zones");
            sel = restrict(sel, scope);
        }
    }
    if let Some((_, host)) = verb.split_once(" attached to ") {
        m["filters"]["recipient"] = match host {
            "~" => json!({"pred":"SAME_AS","ref":"SELF"}),
            "you" => json!({"pred":"SAME_AS","ref":"CONTROLLER"}),
            "a player" => json!({"pred":"IS_PLAYER"}),
            "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
            noun => {
                let noun = noun
                    .strip_prefix("a ")
                    .or_else(|| noun.strip_prefix("an "))?;
                let mut filter = selection::filter(noun, false)?;
                filter.as_object_mut()?.remove("zones");
                m["filters"]["permanentHost"] = json!(true);
                filter
            }
        };
    }
    if verb == "exploits a creature" {
        if sel["ref"] != "SELF" {
            return None;
        }
        m["subject"] = json!({"pred":"IS_CREATURE"});
        m["filters"]["exploitSource"] = json!({"pred":"SAME_AS","ref":"SELF"});
    } else if kind == "DIES" && verb.starts_with("dealt ") {
        m["subject"] = sel;
        m["filters"]["damagedBySourceThisTurn"] = json!(true);
    } else if kind == "DAMAGE_DEALT" && verb.contains("dealt ") {
        // Damage subjects name the source. Received damage constrains the recipient instead.
        if m["batch"].is_null() {
            m["batch"] = json!("ONE_OR_MORE");
            m["filters"]["perRecipient"] = json!(true);
        }
        m["filters"]["recipient"] = if let Some(reference) = sel.get("ref") {
            json!({"pred":"SAME_AS","ref":reference})
        } else {
            sel
        };
    } else {
        m["subject"] = sel;
    }
    if kind == "DAMAGE_DEALT" {
        if verb.contains("combat damage") {
            m["filters"]["combat"] = json!(!verb.contains("noncombat damage"));
        }
        if let Some((_, recipient)) = verb.split_once(" to ") {
            if m["batch"] == "ONE_OR_MORE" {
                match recipient {
                    "a player" | "an opponent" | "one of your opponents" => {
                        m["batchBy"] = json!("PLAYER")
                    }
                    "a creature"
                    | "a luminary"
                    | "a battle"
                    | "a player or luminary"
                    | "a player or battle" => m["filters"]["perRecipient"] = json!(true),
                    _ => {}
                }
            }
            if matches!(recipient, "one or more players" | "one or more opponents") {
                m["batch"] = json!("ONE_OR_MORE");
            }
            m["filters"]["recipient"] = match recipient {
                "a player" | "one or more players" => json!({"pred":"IS_PLAYER"}),
                "one or more opponents" | "one of your opponents" => {
                    json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})
                }
                "a player or luminary" | "a player or battle" => {
                    let other = selection::permanent(recipient.strip_prefix("a player or ")?)?;
                    json!({"op":"OR","conditions":[{"pred":"IS_PLAYER"},other]})
                }
                "a creature" | "a luminary" | "a battle" => {
                    selection::permanent(recipient.strip_prefix("a ")?)?
                }
                "you" => json!({"pred":"SAME_AS","ref":"CONTROLLER"}),
                "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
                _ => {
                    let noun = recipient
                        .strip_prefix("a ")
                        .or_else(|| recipient.strip_prefix("an "))?;
                    let mut kind = selection::filter(noun, false)?;
                    kind.as_object_mut()?.remove("zones");
                    if m["batch"] == "ONE_OR_MORE" || !creature_subject(&kind) {
                        return None;
                    }
                    kind
                }
            };
        }
    }
    if kind == "BECAME_TARGET" {
        // CR 109.2. A bare type names a permanent. A spell of that
        // type on the stack counts only when the text says so.
        if m["subject"].get("ref").is_none()
            && !object_text.starts_with("~ or ")
            && !object_text.ends_with(" spell you control")
        {
            m["subject"] = restrict(m["subject"].take(), json!({"pred":"IS_PERMANENT"}));
        }
        let verb = if let Some(base) = verb.strip_suffix(" for the first time each turn") {
            if !base.ends_with(" or ability you control") {
                return None;
            }
            m["filters"]["firstByController"] = json!(true);
            base
        } else {
            verb
        };
        if !verb.contains(" or ability") {
            m["filters"]["bySpell"] = json!(true);
        }
        if verb.ends_with(" controls") || verb.ends_with(" control") {
            let actor = if verb.ends_with(" controls") {
                "EACH_OPPONENT"
            } else {
                "CONTROLLER"
            };
            m["filters"]["byController"] = json!({"pred":"SAME_AS","ref":actor});
        }
    }
    if kind == "BECOMES_BLOCKED" {
        if verb.contains(" one or more ") {
            if m["subject"]["ref"] != "SELF" {
                return None;
            }
            m["batch"] = json!("ONE_OR_MORE");
        }
        if verb.starts_with("block") {
            // The engine publishes an occurrence per attacker/blocker pair.
            // The attacking creature is the subject and the blocker is "by".
            let blocker = m["subject"].take();
            m["filters"]["by"] = if let Some(reference) = blocker.get("ref") {
                json!({"pred":"SAME_AS","ref":reference})
            } else {
                blocker
            };
            m["subject"] = blocker_predicate(verb)?;
        } else if verb.contains(" by ") {
            m["filters"]["by"] = blocker_predicate(verb)?;
        } else {
            m["filters"]["firstBlock"] = json!(true);
        }
    }
    if verb.ends_with(" into ~") && m["subject"]["ref"] != "SELF" {
        // TRANSFORMED uses post-event registrations. Only that face's
        // own self-reference identifies the face transformed into.
        return None;
    }
    if verb.contains(" into your graveyard") || verb.contains(" into an opponent's graveyard") {
        let owner = if verb.contains("opponent's") {
            "EACH_OPPONENT"
        } else {
            "CONTROLLER"
        };
        m["subject"] = restrict(
            m["subject"].take(),
            json!({"pred":"OWNED_BY","player":{"ref":owner}}),
        );
    }
    // CR 400.3. The owner of a hand, library or graveyard is the
    // card's owner, including while somebody else controls it.
    if kind == "RETURNED_TO_HAND" {
        m["filters"]["from"] = json!("BATTLEFIELD");
    }
    if matches!(kind, "RETURNED_TO_HAND" | "ENTERS") {
        let owner = if verb.contains(" from your ") || verb.contains(" returned to your ") {
            Some("CONTROLLER")
        } else if verb.contains(" from an opponent's ")
            || verb.contains(" returned to an opponent's ")
        {
            Some("EACH_OPPONENT")
        } else {
            None
        };
        if let Some(owner) = owner {
            m["subject"] = restrict(
                m["subject"].take(),
                json!({"pred":"OWNED_BY","player":{"ref":owner}}),
            );
        }
    }
    if kind == "ENTERS" {
        if verb.contains(" graveyard") {
            m["filters"]["from"] = json!("GRAVEYARD");
        } else if verb.contains(" from your hand") {
            m["filters"]["from"] = json!("HAND");
        } else if verb.contains(" from your library") {
            m["filters"]["from"] = json!("LIBRARY");
        } else if verb.contains(" from exile") {
            m["filters"]["from"] = json!("EXILE");
        } else if verb.contains(" untapped") || verb.contains(" tapped") {
            let pred = if verb.contains(" untapped") {
                "UNTAPPED"
            } else {
                "TAPPED"
            };
            m["subject"] = restrict(m["subject"].take(), json!({"pred":pred}));
        }
    }
    if verb.ends_with(" without dying") {
        m["filters"]["withoutDying"] = json!(true);
    }
    if verb.ends_with(" exiled from the battlefield") {
        m["filters"]["to"] = json!("EXILE");
    }
    if verb.ends_with(" while saddled") {
        m["subject"] = restrict(
            m["subject"].take(),
            json!({"pred":"HAS_DESIGNATION","kind":"saddled"}),
        );
    }
    if matches!(kind, "ATTACKS" | "ATTACKS_ALONE") {
        direct_defender(&mut m, verb.strip_suffix(" alone").unwrap_or(verb));
        if verb.ends_with(" for the first time each turn") {
            m["filters"]["firstAttack"] = json!(true);
        } else if verb.ends_with(" a battle") || verb.ends_with(" a luminary") {
            m["filters"]["attackTarget"] = selection::permanent(verb.split_whitespace().last()?)?;
        }
    }
    if kind == "ATTACKS" && verb.ends_with(" one of your opponents") {
        m["filters"]["defender"] = json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"});
        if m["batch"] == "ONE_OR_MORE" {
            m["batchBy"] = json!("PLAYER");
        }
    }
    if kind == "ATTACKS"
        && verb.ends_with(" one of your opponents or a luminary an opponent controls")
    {
        if m["batch"] == "ONE_OR_MORE" {
            return None;
        }
        let walker = restrict(
            selection::permanent("luminary")?,
            selection::controlled("EACH_OPPONENT"),
        );
        m["filters"]["attackTarget"] =
            json!({"op":"OR","conditions":[{"pred":"SAME_AS","ref":"EACH_OPPONENT"},walker]});
    }
    if kind == "ATTACKS" && verb.ends_with(" you") {
        m["filters"]["defender"] = json!({"pred":"SAME_AS","ref":"CONTROLLER"});
    }
    if kind == "ATTACKS" && verb.ends_with(" you or a luminary you control") {
        let walker = restrict(
            selection::permanent("luminary")?,
            selection::controlled("CONTROLLER"),
        );
        m["filters"]["attackTarget"] =
            json!({"op":"OR","conditions":[{"pred":"SAME_AS","ref":"CONTROLLER"},walker]});
    }
    if verb.starts_with("and at least ") {
        if !matches!(m["subject"]["ref"].as_str(), Some("SELF" | "EQUIPPED")) {
            return None;
        }
        let n = super::semantic::quantity(verb_pair.into_inner().next()?.as_str())?;
        m["filters"]["minAttackers"] = json!(n.checked_add(1)?);
    } else if let Some(entry) = verb_pair.into_inner().next() {
        if entry.as_rule() == Rule::controls_test {
            let gate = controls_condition(entry)?;
            m["subject"] = restrict(m["subject"].take(), gate);
            return Some(json!({"mode":"EVENT","event":m}));
        }
        if entry.as_rule() == Rule::combatant && kind == "BECOMES_BLOCKED" {
            return Some(json!({"mode":"EVENT","event":m}));
        }
        if entry.as_rule() != Rule::entry_controller {
            return None;
        }
        let by = if entry.as_str() == " under your control" {
            "CONTROLLER"
        } else {
            "EACH_OPPONENT"
        };
        m["subject"] = restrict(m["subject"].take(), selection::controlled(by));
    }
    Some(json!({"mode":"EVENT","event":m}))
}

// CR 508.1b, 508.5. Attacking a player differs from attacking
// a permanent they protect. Group only the former by that player.
fn direct_defender(event: &mut Value, verb: &str) {
    let Some(("attack" | "attacks", tail)) = verb.split_once(' ') else {
        return;
    };
    let who = tail
        .split_once(" with ")
        .map_or(tail, |(defender, _)| defender);
    event["filters"]["defender"] = match who {
        "a player" => json!({"pred":"IS_PLAYER"}),
        "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
        _ => return,
    };
    if event["batch"] == "ONE_OR_MORE" {
        event["batchBy"] = json!("PLAYER");
    }
}

// CR 120.1, 608.2h. Damage can come from a spell or a departed
// permanent; use the attribution on the damage, not a battlefield query.
fn source_damage(pair: Pair<'_, Rule>) -> Option<Value> {
    let text = pair.as_str();
    let mut filters = json!({"hasSource":true});
    if text.contains(" other than ~ ") {
        filters["otherSource"] = json!(true);
    }
    if text.contains(" you control ") || text.contains(" an opponent controls ") {
        let actor = if text.contains(" you control ") {
            "CONTROLLER"
        } else {
            "EACH_OPPONENT"
        };
        filters["damageController"] = json!({"pred":"SAME_AS","ref":actor});
    }
    if let Some((_, recipient)) = text.split_once(" damage to ") {
        filters["recipient"] = match recipient {
            "a player" => json!({"pred":"IS_PLAYER"}),
            "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
            "you" => json!({"pred":"SAME_AS","ref":"CONTROLLER"}),
            "~" => json!({"pred":"SAME_AS","ref":"SELF"}),
            "a creature" => json!({"pred":"IS_CREATURE"}),
            _ => return None,
        };
    }
    if text.contains("combat damage") {
        filters["combat"] = json!(!text.contains("noncombat damage"));
    }
    if let Some(amount) = pair.into_inner().next() {
        let minimum = super::semantic::quantity(amount.as_str())?;
        if minimum == 0 {
            return None;
        }
        filters["minimumDamage"] = json!(minimum);
    }
    Some(json!({"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","filters":filters}}))
}

fn counter_event(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Value> {
    let exile = pair.as_str().ends_with(" while it's exiled");
    let last = pair.as_str().contains("the last ");
    let text = pair.as_str();
    let mut parts = pair.into_inner().peekable();
    let actor = parts.next_if(|p| p.as_rule() == Rule::counter_actor);
    let threshold = if let Some(index) = parts.next_if(|p| p.as_rule() == Rule::placement_index) {
        let order = [
            "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
            "tenth", "eleventh", "twelfth",
        ];
        Some(order.iter().position(|s| *s == index.as_str())? + 1)
    } else {
        None
    };
    let removing = text.contains("removed from")
        || actor
            .as_ref()
            .is_some_and(|p| p.as_str().contains(" remove"));
    let per_counter = !last
        && (text.contains(" counter is ")
            || text.contains(" counter on ")
            || text.contains(" counter from "));
    if actor.is_some()
        && removing != (text.contains("counters from ") || text.contains("counter from "))
    {
        return None;
    }
    let event = if removing {
        "COUNTERS_REMOVED"
    } else {
        "COUNTERS_PUT"
    };
    let mut m = if let Some(n) = threshold {
        json!({"kind":event,"filters":{"threshold":n}})
    } else if per_counter {
        json!({"kind":event,"filters":{"perCounter":true}})
    } else {
        json!({"kind":event,"batch":"ONE_OR_MORE"})
    };
    if let Some(actor) = actor {
        m["filters"]["byPlayer"] = if actor.as_str().starts_with("a player ") {
            json!({"pred":"IS_PLAYER"})
        } else {
            json!({"pred":"SAME_AS","ref": if actor.as_str().starts_with("you ") {"CONTROLLER"} else {"EACH_OPPONENT"}})
        };
    }
    if let Some(mark) = parts.next_if(|p| p.as_rule() == Rule::counter_mark) {
        m["filters"]["kind"] = json!(mark.as_str());
    }
    let on = parts.next()?;
    if per_counter && on.as_str().starts_with("one or more ") {
        return None;
    }
    if !per_counter && !on.as_str().starts_with("one or more ") {
        m["filters"]["perRecipient"] = json!(true);
    }
    m["subject"] = subject(&mut m, on)?;
    if last {
        m["filters"]["remaining"] = json!(0);
    }
    if exile {
        if m["subject"]["ref"] != "SELF" {
            return None;
        }
        envelope["functionsIn"] = json!(["EXILE"]);
    }
    Some(json!({"mode":"EVENT","event":m}))
}

fn card_predicate(card: Pair<'_, Rule>, owner: Option<&str>) -> Option<Value> {
    let another = card.as_str().starts_with("another ");
    let kind = card.into_inner().next().map_or("", |kind| kind.as_str());
    let mut pred = restrict(
        selection::typed_card(kind)?,
        json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}}),
    );
    if another {
        pred = restrict(
            pred,
            json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}),
        );
    }
    if let Some(owner) = owner {
        pred = restrict(pred, json!({"pred":"OWNED_BY","player":{"ref":owner}}));
    }
    Some(pred)
}

fn zone_event(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Value> {
    let text = pair.as_str();
    let mut parts = pair.into_inner().peekable();
    let card = if parts.peek()?.as_rule() == Rule::card_subject {
        Some(parts.next()?)
    } else {
        None
    };
    let yard = parts.next()?.as_str();
    let owner = match yard {
        "your graveyard" => Some("CONTROLLER"),
        "an opponent's graveyard" => Some("EACH_OPPONENT"),
        "a graveyard" => None,
        _ => return None,
    };
    let mut event = if let Some(origin) = parts.next() {
        let mut e = json!({"kind":"PUT_INTO_GRAVEYARD"});
        match origin.as_str() {
            "anywhere" => (),
            "the battlefield" if card.is_none() && owner.is_none() => {
                e = json!({"kind":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"}});
            }
            "your library" if owner == Some("CONTROLLER") => {
                e["filters"]["from"] = json!("LIBRARY")
            }
            "your hand" if owner == Some("CONTROLLER") => e["filters"]["from"] = json!("HAND"),
            "the stack" => e["filters"]["from"] = json!("STACK"),
            _ => return None,
        }
        e
    } else {
        json!({"kind":"LEAVES_GRAVEYARD"})
    };
    if let Some(card) = card {
        if text.contains("one or more ") {
            if owner == Some("EACH_OPPONENT") {
                return None;
            }
            event["batch"] = json!("ONE_OR_MORE");
        }
        event["subject"] = card_predicate(card, owner)?;
    } else {
        if owner == Some("EACH_OPPONENT") {
            return None;
        }
        if event["kind"] != "ZONE_CHANGE" {
            envelope["functionsIn"] = json!(["GRAVEYARD"]);
        }
        event["subject"] = json!({"ref":"SELF"});
    }
    Some(json!({"mode":"EVENT","event":event}))
}

fn attached_activation(host: &str) -> Option<Value> {
    let (relation, noun) = host.split_once(' ')?;
    let mut ty = selection::filter(noun, false)?;
    ty.as_object_mut()?.remove("zones");
    Some(restrict(
        ty,
        json!({"pred":"SAME_AS","ref":if relation == "equipped" {"EQUIPPED"} else {"ENCHANTED"}}),
    ))
}

// CR 603.2c. "One or more" players dealt damage at the same time are
// one occurrence, however many of them are hit.
fn grouped_damage(actor: &str, verb: &str) -> Option<Value> {
    let combat = match verb {
        "are dealt damage" => None,
        "are dealt combat damage" => Some(true),
        "are dealt noncombat damage" => Some(false),
        _ => return None,
    };
    let recipient = if actor == "one or more opponents" {
        json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"})
    } else {
        json!({"pred":"IS_PLAYER"})
    };
    let mut filters = json!({"recipient":recipient});
    if let Some(combat) = combat {
        filters["combat"] = json!(combat);
    }
    Some(
        json!({"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","batch":"ONE_OR_MORE","filters":filters}}),
    )
}

fn player_event(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Value> {
    let mut parts = pair.into_inner();
    let actor = parts.next()?.as_str();
    let action = parts.next()?;
    let who = match actor {
        "you" => Some("CONTROLLER"),
        "an opponent" => Some("EACH_OPPONENT"),
        "a player" => None,
        "enchanted player" => Some("ENCHANTED"),
        "one or more opponents" | "one or more players" => {
            return grouped_damage(actor, action.as_str());
        }
        _ => return None,
    };
    let verb = action.as_str();
    if let Some(tapped) = verb.strip_suffix(" for mana") {
        let noun = tapped.strip_prefix(if actor == "you" { "tap " } else { "taps " })?;
        let sel = match noun {
            "~" => json!({"ref":"SELF"}),
            "enchanted land" => attached_activation(noun)?,
            _ => {
                let ty = noun
                    .strip_prefix("a ")
                    .or_else(|| noun.strip_prefix("an "))?;
                // CR 602.2b. The tap and a later sacrifice can be costs
                // of the same activation. Use the event's own zone or LKI.
                let mut filter = selection::filter(ty, false)?;
                filter.as_object_mut()?.remove("zones");
                filter
            }
        };
        let mut filters = json!({"tappedForMana":true});
        if let Some(player) = who {
            filters["player"] = json!({"pred":"SAME_AS","ref":player});
        }
        return Some(
            json!({"mode":"EVENT","event":{"kind":"ACTIVATED","subject":sel,"filters":filters}}),
        );
    }
    let kind = match verb.split(' ').next()? {
        "is" | "are" | "'re" if verb.contains("dealt ") => {
            if verb.starts_with("is ") == (actor == "you") {
                return None;
            }
            let recipient = who.map_or_else(
                || json!({"pred":"IS_PLAYER"}),
                |p| json!({"pred":"SAME_AS","ref":p}),
            );
            let mut filter = json!({"recipient":recipient,"perRecipient":true});
            if verb.contains("combat damage") {
                filter["combat"] = json!(!verb.contains("noncombat damage"));
            }
            return Some(
                json!({"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","batch":"ONE_OR_MORE","filters":filter}}),
            );
        }
        "get" | "gets" => {
            let term = action.into_inner().next()?;
            let resource = match term.as_str() {
                "{e}" => "energy",
                "{tk}" => "ticket",
                other => other.strip_suffix(" counters")?,
            };
            let mut event = json!({"kind":"COUNTERS_PUT","batch":"ONE_OR_MORE","batchBy":"PLAYER","filters":{"kind":resource}});
            if let Some(reference) = who {
                event["subject"] = json!({"ref":reference});
            }
            return Some(json!({"mode":"EVENT","event":event}));
        }
        "play" | "plays" if verb.contains(" a card") => "CARD_PLAYED",
        "play" | "plays" => "SPECIAL_ACTION_TAKEN",
        "proliferate" | "proliferates" => "PROLIFERATED",
        "complete" | "completes" => "DUNGEON_COMPLETED",
        "search" | "searches" => "SEARCHED_LIBRARY",
        "shuffle" | "shuffles" => "SHUFFLED",
        "activate" | "activates" => "ACTIVATED",
        "roll" | "rolls" => "ROLLED_DIE",
        "win" | "wins" | "lose" | "loses" | "flip" | "flips" if verb.contains("coin") => {
            "FLIPPED_COIN"
        }
        "put" | "puts" if verb.contains(" a sticker on ") => "STICKER_PLACED",
        "exert" | "exerts" => "EXERTED",
        "face" | "faces" => "FACED_DILEMMA",
        "commit" | "commits" => "CRIME_COMMITTED",
        "expend" | "expends" => "MANA_EXPENDED",
        "gain" | "gains" => "LIFE_GAINED",
        "lose" | "loses" => "LIFE_LOST",
        "draw" | "draws" => "DRAWN",
        "discard" | "discards" => "DISCARDED",
        "cast" | "casts" => "CAST",
        "copy" | "copies" => "COPIED",
        "sacrifice" | "sacrifices" => "SACRIFICED",
        "mill" | "mills" => "MILLED",
        "seek" | "seeks" => "SOUGHT",
        "conjure" | "conjures" => "CONJURED",
        // The host marks cycling costs as one event with both kinds,
        // including the replaced-discard case (CR 118.11, 702.29c).
        "cycle" | "cycles" if verb.contains(" or discard") => "DISCARDED",
        "cycle" | "cycles" => "CYCLED",
        "create" | "creates" => "TOKEN_CREATED",
        "surveil" | "surveils" => "SURVEIL",
        "scry" | "scries" => "SCRY",
        "attack" | "attacks" => "ATTACKS",
        _ => return None,
    };
    let mut m = json!({"kind":kind});
    if matches!(kind, "SHUFFLED" | "SEARCHED_LIBRARY") {
        if !verb.ends_with(" a library") {
            if (actor == "you") != verb.ends_with(" your library") {
                return None;
            }
            if kind == "SEARCHED_LIBRARY" {
                m["filters"]["ownLibrary"] = json!(true);
            }
        } else if kind == "SHUFFLED" {
            // The host shuffles a library for its owner. It doesn't
            // currently expose a distinct actor for other libraries.
            return None;
        }
    }
    if kind == "FLIPPED_COIN" && !verb.starts_with("flip") {
        m["filters"]["won"] = json!(verb.starts_with("win"));
    }
    if kind == "ROLLED_DIE" {
        if verb.ends_with(" to visit your venues") {
            m["filters"]["visit"] = json!(true);
        } else if verb.ends_with(" a die's highest natural result") {
            m["filters"]["highestNatural"] = json!(true);
        } else if let Some((_, face)) = verb.split_once(" a ")
            && face != "die"
        {
            let (field, digits) = face
                .strip_prefix("natural ")
                .map_or(("result", face), |n| ("natural", n));
            m["filters"][field] = json!(digits.parse::<u32>().ok()?);
        }
        // A venue roll may report several visits for the same die.
        m["batch"] = json!("ONE_OR_MORE");
        m["batchBy"] = json!("PLAYER");
    }
    if verb.ends_with(" tokens for the first time each turn") {
        m["filters"]["firstCreationThisTurn"] = json!(true);
    }
    if verb.ends_with(" life for the first time each turn") {
        if actor != "you" {
            return None;
        }
        let key = if kind == "LIFE_GAINED" {
            "firstGainThisTurn"
        } else {
            "firstLossThisTurn"
        };
        m["filters"][key] = json!(true);
    }
    if verb.contains(" except the first one ") {
        if (actor == "you") != verb.ends_with("your draw steps") {
            return None;
        }
        m["filters"]["exceptFirstDraw"] = json!(true);
    }
    if verb.ends_with(" first spell each turn") && verb.contains(" other than ") {
        if (actor == "you") != verb.contains(" other than your ") {
            return None;
        }
        m["filters"]["exceptFirstCast"] = json!(true);
    }
    if verb.ends_with(" a kicked spell") {
        m["filters"]["kicked"] = json!(true);
    } else if verb.ends_with(" a spell using teamwork") {
        m["filters"]["teamwork"] = json!(true);
    }
    if kind == "COPIED" {
        m["filters"]["spell"] = json!(true);
    }
    if kind == "ACTIVATED" {
        if verb.contains(" an exhaust ability") {
            m["filters"]["exhaust"] = json!(true);
        }
        if verb.contains(" a boast ability") {
            m["filters"]["boast"] = json!(true);
        }
        if verb.contains("a loyalty ability") {
            m["filters"]["loyalty"] = json!(true);
        }
        if verb.ends_with("a mana ability") {
            m["filters"]["manaAbility"] = json!(!verb.contains("isn't"));
        }
        for (term, key) in [
            (" of a creature", "sourceCreature"),
            (" of an artifact", "sourceArtifact"),
        ] {
            if verb.ends_with(term) || verb.contains(&format!("{term} that isn't")) {
                m["filters"][key] = json!(true);
            }
        }
    }
    if kind == "SPECIAL_ACTION_TAKEN" {
        m["filters"]["kind"] = json!("PLAY_LAND");
    }
    if matches!(kind, "CAST" | "SPECIAL_ACTION_TAKEN" | "CARD_PLAYED")
        && let Some((_, from)) = verb.split_once(" from ")
    {
        match from {
            "exile" => m["filters"]["from"] = json!("EXILE"),
            "a graveyard" => m["filters"]["from"] = json!("GRAVEYARD"),
            "your hand" | "anywhere other than your hand" if actor == "you" => {
                m["filters"]["fromCasterHand"] = json!(from == "your hand")
            }
            "your graveyard" if actor == "you" => m["filters"]["fromCasterGraveyard"] = json!(true),
            _ => return None,
        }
    }
    // Origin is orthogonal to the spell's characteristics.
    let verb = if kind == "CAST" {
        verb.split_once(" from ").map_or(verb, |(head, _)| head)
    } else {
        verb
    };
    let verb = if kind == "CAST"
        && let Some((head, name)) = verb
            .strip_suffix(" cost")
            .and_then(|s| s.rsplit_once(" for its "))
    {
        if fineprint_core::keywords::cost_kind(&name.to_ascii_uppercase())
            != Some(fineprint_core::keywords::CostKind::Alternative)
        {
            return None;
        }
        m["filters"]["alternativeCost"] = json!(name);
        head
    } else {
        verb
    };
    if verb.ends_with(" during your turn") || verb.ends_with(" opponent's turn") {
        if actor != "you" {
            return None;
        }
        m["filters"]["active"] = json!({"pred":"SAME_AS","ref":if verb.ends_with(" during your turn"){"CONTROLLER"} else {"EACH_OPPONENT"}});
    }
    if let Some((_, target)) = verb.split_once(" that targets ") {
        let (field, noun) = target
            .strip_prefix("only ")
            .map_or(("announcedTarget", target), |noun| ("onlyTarget", noun));
        let mut alternatives = Vec::new();
        for item in noun.split(" or ") {
            // CR 115.9c counts distinct recipients across every slot.
            // "a single" without "only" can require another comparison.
            if item.starts_with("a single ") && field != "onlyTarget" {
                return None;
            }
            let term = match item {
                "~" => json!({"pred":"SAME_AS","ref":"SELF"}),
                "a player" | "player" => json!({"pred":"IS_PLAYER"}),
                "you" => json!({"pred":"SAME_AS","ref":"CONTROLLER"}),
                "an opponent" => json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"}),
                other => {
                    let word = other
                        .strip_prefix("a single ")
                        .or_else(|| other.strip_prefix("a "))
                        .or_else(|| other.strip_prefix("an "))?;
                    let mut filter = selection::filter(word, false)?;
                    filter.as_object_mut()?.remove("zones");
                    filter
                }
            };
            alternatives.push(term);
        }
        m["filters"][field] = if alternatives.len() == 1 {
            alternatives.pop()?
        } else {
            json!({"op":"OR","conditions":alternatives})
        };
    }
    let printed_symbol = action
        .clone()
        .into_inner()
        .find(|p| p.as_rule() == Rule::printed_symbol);
    if printed_symbol
        .as_ref()
        .is_some_and(|p| p.as_str().starts_with("{x} "))
    {
        // CR 107.3e. Use the named spell's X even if the enclosing
        // trigger source has a distinct choice of X of its own.
        m["bind"]["castX"] = json!("$entryX");
    }
    if let Some(ordinal) = action
        .clone()
        .into_inner()
        .find(|p| p.as_rule() == Rule::ordinal)
    {
        let (pronoun, n) = ordinal.as_str().split_once(' ')?;
        if (pronoun == "your") != (actor == "you") {
            return None;
        }
        let ordinal = match n {
            "first" => 1,
            "second" => 2,
            "third" => 3,
            "fourth" => 4,
            "fifth" => 5,
            "sixth" => 6,
            _ => return None,
        };
        let ty = action
            .clone()
            .into_inner()
            .find(|p| p.as_rule() == Rule::spell_kind);
        if ty.is_some() || printed_symbol.is_some() {
            if kind != "CAST" {
                return None;
            }
            // CR 601.2i. At detection only, include this cast in its
            // own typed history. Earlier spells of other types are irrelevant.
            let mut filter = selection::spell_filter(ty.map_or("", |p| p.as_str()))?;
            filter.as_object_mut()?.remove("zones");
            if let Some(term) = printed_symbol {
                filter = restrict(filter, selection::value_constraint(term.as_str())?);
            }
            // A group of opponents is not a single shared ordinal. Use
            // the registered caster, even if the spell changes control.
            let player = if actor == "you" {
                "CONTROLLER"
            } else {
                "THAT_PLAYER"
            };
            let query = json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":player},"where":filter}}});
            let mut predicates = vec![];
            if let Some(reference) = who {
                predicates.push(selection::controlled(reference));
            }
            predicates.push(filter);
            predicates
                .push(json!({"pred":"COMPARE","cmp":"EQ","lhs":query,"rhs":{"LITERAL":ordinal}}));
            m["subject"] = json!({"op":"AND","conditions":predicates});
        } else {
            m["filters"]["turnOrdinal"] = json!(ordinal);
            if let Some(reference) = who {
                m["subject"] = json!({"ref":reference});
            }
        }
    } else if kind == "MANA_EXPENDED" {
        let n = super::semantic::quantity(action.into_inner().next()?.as_str())?;
        if n == 0 {
            return None;
        }
        m["filters"]["threshold"] = json!(n);
        if let Some(reference) = who {
            m["subject"] = json!({"ref":reference});
        }
    } else if verb.ends_with(" your leader") || verb.ends_with(" your commander") {
        if actor != "you" || !matches!(kind, "ATTACKS" | "CAST") {
            return None;
        }
        m["subject"] = restrict(owned_leader(), selection::controlled("CONTROLLER"));
    } else if kind == "ATTACKS" {
        m["batch"] = json!("ONE_OR_MORE");
        let tail = verb.split_once(" with ").map_or(verb, |(prefix, _)| prefix);
        if actor == "you" {
            if tail.starts_with("attack you")
                || tail.contains(" of your opponents")
                || tail.ends_with(" enchanted player")
                || tail.ends_with(" a luminary you control")
            {
                return None;
            }
            direct_defender(&mut m, verb);
            m["subject"] = selection::controlled("CONTROLLER");
        } else {
            if actor == "enchanted player" || !verb.starts_with("attacks") {
                return None;
            }
            m["batchBy"] = json!("ATTACKING_PLAYER");
            if actor == "an opponent" {
                m["filters"]["attackingPlayer"] = json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"});
            }
            match tail {
                "attacks" => (),
                "attacks you" => {
                    m["filters"]["defender"] = json!({"pred":"SAME_AS","ref":"CONTROLLER"})
                }
                "attacks enchanted player" => {
                    m["filters"]["defender"] = json!({"pred":"SAME_AS","ref":"ENCHANTED"})
                }
                "attacks one of your opponents" | "attacks one or more of your opponents" => {
                    m["filters"]["defender"] = json!({"pred":"SAME_AS","ref":"EACH_OPPONENT"});
                }
                "attacks you and/or luminaries you control"
                | "attacks you and/or a luminary you control"
                | "attacks a luminary you control" => {
                    let walker = restrict(
                        selection::permanent("luminary")?,
                        selection::controlled("CONTROLLER"),
                    );
                    m["filters"]["attackTarget"] = if tail.contains("you and/or") {
                        json!({"op":"OR","conditions":[{"pred":"SAME_AS","ref":"CONTROLLER"},walker]})
                    } else {
                        walker
                    };
                }
                _ => return None,
            }
        }
        let mut parts = action.into_inner();
        if let Some(constraint) = parts.next() {
            if constraint.as_rule() == Rule::power_total_test {
                // An attack restriction tests the declaration only. It is
                // not an intervening condition rechecked on resolution.
                m["subject"] = restrict(m["subject"].take(), power_total(constraint)?);
            } else {
                let n = super::semantic::quantity(constraint.as_str())?;
                if n == 0 {
                    return None;
                }
                m["filters"]["minEvents"] = json!(n);
                let group = parts.next()?;
                if group.as_str() != "creatures" {
                    let mut selector = selection::live_filter(group.as_str(), false)?;
                    selector.as_object_mut()?.remove("zones");
                    m["subject"] = if m.get("subject").is_some() {
                        restrict(m["subject"].take(), selector)
                    } else {
                        selector
                    };
                }
            }
        }
    } else if matches!(kind, "EXERTED" | "STICKER_PLACED") {
        let sel = subject(&mut m, action.into_inner().next()?)?;
        m["subject"] = sel;
        if let Some(who) = who {
            m["filters"]["player"] = json!({"pred":"SAME_AS","ref":who});
        }
    } else if kind == "SACRIFICED" {
        let mut sel = subject(&mut m, action.into_inner().next()?)?;
        if let Some(by) = who {
            sel = restrict(sel, selection::controlled(by));
        }
        m["subject"] = sel;
    } else if matches!(
        verb,
        "discard ~" | "discards ~" | "cycle or discard ~" | "cycles or discards ~"
    ) {
        if actor != "you" || kind != "DISCARDED" {
            return None;
        }
        // CR 603.10, 701.9a, 702.35a. Match the post-discard
        // incarnation even when madness sends it to exile.
        m["subject"] = json!({"ref":"SELF"});
        envelope["functionsIn"] = json!(["GRAVEYARD", "EXILE"]);
    } else if matches!(verb, "cast ~" | "casts ~" | "cycle ~" | "cycles ~") {
        if actor != "you" || !matches!(kind, "CAST" | "CYCLED") {
            return None;
        }
        m["subject"] = json!({"ref":"SELF"});
        envelope["functionsIn"] = if kind == "CAST" {
            json!(["STACK"])
        } else {
            json!(["HAND"])
        };
    } else if let Some((_, choice)) = verb.split_once(" of the chosen ") {
        if kind != "CAST" {
            return None;
        }
        m["filters"]["ofChoice"] = json!(match choice {
            "color" => "chosenColor",
            "type" => "chosenType",
            _ => return None,
        });
        let mut selector = if let Some(ty) = action.into_inner().next() {
            selection::spell_filter(ty.as_str())?
        } else {
            json!({"pred":"IS_CARD_OR_TOKEN"})
        };
        selector.as_object_mut()?.remove("zones");
        m["subject"] = if let Some(reference) = who {
            restrict(selector, selection::controlled(reference))
        } else {
            selector
        };
    } else if let Some((_, pair)) = verb.split_once(" that's both ") {
        let (a, b) = pair.split_once(" and ")?;
        if a == b || a == "colorless" || b == "colorless" {
            return None;
        }
        let mut predicate = json!({"op":"AND","conditions":[
            {"pred":"HAS_COLOR","value":{"name":a}},
            {"pred":"HAS_COLOR","value":{"name":b}}
        ]});
        if let Some(ty) = action
            .into_inner()
            .find(|p| p.as_rule() == Rule::spell_kind)
        {
            let mut card = selection::spell_filter(ty.as_str())?;
            card.as_object_mut()?.remove("zones");
            predicate = restrict(card, predicate);
        }
        if let Some(actor) = who {
            predicate = restrict(predicate, selection::controlled(actor));
        }
        m["subject"] = predicate;
    } else if verb.ends_with(" you don't own") {
        if actor != "you" {
            return None;
        }
        let mut predicate = restrict(
            selection::controlled("CONTROLLER"),
            json!({"op":"NOT","condition":{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}),
        );
        if let Some(ty) = action.into_inner().next() {
            let mut card = selection::spell_filter(ty.as_str())?;
            card.as_object_mut()?.remove("zones");
            predicate = restrict(predicate, card);
        }
        m["subject"] = predicate;
    } else if let Some((_, quality)) = verb
        .split_once(" with ")
        .or_else(|| verb.split_once(" that has "))
        && matches!(kind, "CAST" | "COPIED")
    {
        let mut predicate = if quality == "an adventure" && kind == "CAST" {
            m["filters"]["hasAdventure"] = json!(true);
            json!({"pred":"IS_CARD_OR_TOKEN"})
        } else {
            selection::value_constraint(quality)?
        };
        if let Some(ty) = action
            .into_inner()
            .find(|p| p.as_rule() == Rule::spell_kind)
        {
            let mut card = selection::spell_filter(ty.as_str())?;
            card.as_object_mut()?.remove("zones");
            predicate = restrict(card, predicate);
        }
        if let Some(by) = who {
            predicate = restrict(predicate, selection::controlled(by));
        }
        m["subject"] = predicate;
    } else if let Some(card_type) = action.into_inner().next() {
        if card_type.as_rule() == Rule::attached_activation {
            m["subject"] = attached_activation(card_type.as_str())?;
            if let Some(actor) = who {
                m["filters"]["player"] = json!({"pred":"SAME_AS","ref":actor});
            }
        } else if matches!(card_type.as_rule(), Rule::played_land | Rule::created_token) {
            // CR 305.2, 111.2. Even if entry control changed,
            // the actor still played the land or created the token.
            let mut filter = selection::filter(card_type.as_str(), false)?;
            filter.as_object_mut()?.remove("zones");
            m["subject"] = filter;
            if let Some(actor) = who {
                m["filters"]["player"] = json!({"pred":"SAME_AS","ref":actor});
            }
        } else if card_type.as_rule() == Rule::activated_event_source {
            let rest = verb.split_once(" of ")?.1;
            let rest = rest
                .strip_prefix("a ")
                .or_else(|| rest.strip_prefix("an "))?
                .strip_prefix(card_type.as_str())?;
            if rest.starts_with(" on the battlefield") {
                m["filters"]["sourcePermanent"] = json!(true);
            } else if rest.starts_with(" they control") || rest.starts_with(" you control") {
                if rest.starts_with(" you control") != (actor == "you") {
                    return None;
                }
                m["filters"]["activatorControlsSource"] = json!(true);
            }
            let mut filter = selection::filter(card_type.as_str(), false)?;
            filter.as_object_mut()?.remove("zones");
            m["subject"] = filter;
            if let Some(actor) = who {
                m["filters"]["player"] = json!({"pred":"SAME_AS","ref":actor});
            }
        } else if card_type.as_rule() == Rule::card_subject {
            if card_type.as_str().starts_with("another ")
                || card_type.clone().into_inner().next().is_some()
            {
                m["subject"] = card_predicate(card_type, who)?;
            } else if let Some(reference) = who {
                m["subject"] = json!({"ref":reference});
            }
        } else {
            let mut predicate = selection::spell_filter(card_type.as_str())?;
            predicate.as_object_mut()?.remove("zones");
            m["subject"] = if let Some(reference) = who {
                restrict(predicate, selection::controlled(reference))
            } else {
                predicate
            };
        }
    } else if let Some(reference) = who {
        m["subject"] = json!({"ref":reference});
    }
    if kind != "ATTACKS" && verb.contains("one or more") {
        m["batch"] = json!("ONE_OR_MORE");
        m["batchBy"] = json!("PLAYER");
    }
    Some(json!({"mode":"EVENT","event":m}))
}

fn step(name: &str, whose: Value) -> Option<Value> {
    let code = match name {
        "upkeep" => "UPKEEP",
        "draw step" => "DRAW",
        "combat" => "BEGINNING_OF_COMBAT",
        "end step" => "END",
        "end of combat step" => "END_OF_COMBAT",
        "first main phase" | "precombat main phase" => "PRECOMBAT_MAIN",
        "main phase" => "MAIN",
        "second main phase" | "postcombat main phase" => "POSTCOMBAT_MAIN",
        _ => return None,
    };
    Some(json!({"mode":"PHASE_STEP","step":code,"whose":whose}))
}
fn phase(pair: Pair<'_, Rule>) -> Option<Value> {
    if let Some(rest) = pair.as_str().strip_prefix("at end of combat") {
        let players = match rest {
            "" => json!({"players":"ALL_PLAYERS"}),
            " on your turn" => json!({"ref":"CONTROLLER"}),
            " on each opponent's turn" => json!({"ref":"EACH_OPPONENT"}),
            _ => return None,
        };
        return step("end of combat step", players);
    }
    let mut parts = pair.into_inner();
    let first = parts.next()?;
    if first.as_rule() == Rule::host_step {
        return step(
            first.into_inner().next()?.as_str(),
            json!({"ref":"CONTROLLER_OF","of":{"ref":"ENCHANTED"}}),
        );
    }
    if first.as_rule() == Rule::post_step {
        return step("postcombat main phase", json!({"ref":"CONTROLLER"}));
    }
    let whose = match first.as_str() {
        "each " | "each player's " | "the " | "combat on each turn" => {
            json!({"players":"ALL_PLAYERS"})
        }
        "your " | "combat on your turn" => json!({"ref":"CONTROLLER"}),
        "enchanted player's " => json!({"ref":"ENCHANTED"}),
        "each opponent's " | "combat on each opponent's turn" => json!({"ref":"EACH_OPPONENT"}),
        _ => return None,
    };
    step(
        if first.as_rule() == Rule::combat_turn {
            "combat"
        } else {
            parts.next()?.as_str()
        },
        whose,
    )
}

pub(super) fn delay(text: &str) -> Option<Value> {
    let when = text.split_once(", ").map_or(text, |(when, _)| when);
    if when == "at end of combat" {
        return step("end of combat step", json!({"players":"ALL_PLAYERS"}));
    }
    let rest = when.strip_prefix("at the beginning of ")?;
    if let Some(name) = rest.strip_prefix("your next ") {
        step(name, json!({"ref":"CONTROLLER"}))
    } else {
        step(
            rest.strip_prefix("the next ")?,
            json!({"players":"ALL_PLAYERS"}),
        )
    }
}

/// CR 709.5h. Only the actual half printed with the trigger counts.
/// Resolve the designation before publishing an AST, including modal bodies.
pub(super) fn bind_doors(
    mut abilities: Vec<fineprint_dsl::ability::AbilityAST>,
    record: &crate::import::normalize::NormalizedCardRecord,
    face: usize,
) -> Option<Vec<fineprint_dsl::ability::AbilityAST>> {
    use crate::layout::{LayoutOutcome, map_layout};
    use fineprint_dsl::ability::{AbilityAST, FilterValue, Trigger};
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};
    for ability in &mut abilities {
        if let AbilityAST::Triggered(a) = ability
            && let Trigger::Event(matcher) = &mut a.trigger
            && let Some(FilterValue::Name(label)) =
                matcher.filters.as_mut().and_then(|f| f.get_mut("kind"))
            && label == "UNLOCK_DOOR"
        {
            let LayoutOutcome::Mapped(layout) = map_layout(record).ok()? else {
                return None;
            };
            if layout.behavior != LayoutBehavior::Room {
                return None;
            }
            *label = match layout.face_kinds.get(face)? {
                FaceKind::LeftHalf => "UNLOCK_LEFT",
                FaceKind::RightHalf => "UNLOCK_RIGHT",
                _ => return None,
            }
            .into();
        }
    }
    Some(abilities)
}

const HAUNT_LINK: &str = "haunt.subject";

/// CR 702.55b–c. A printed haunt instance supplies the exact link
/// to the object it haunts. Two instances cannot be disambiguated
/// by their order on the card.
pub(super) fn bind_haunt(
    lines: &mut [super::ParsedAbility],
    face: &crate::tokenize::TokenizedFace,
) {
    use fineprint_dsl::ability::AbilityAST;
    let reader = |line: &super::ParsedAbility| {
        line.ast.iter().any(|a| {
            matches!(a, AbilityAST::Triggered(t)
            if matches!(t.base.link_ids.as_deref(),Some([name]) if name == HAUNT_LINK))
        })
    };
    if !lines.iter().any(reader) {
        return;
    }
    let mut producers = lines
        .iter_mut()
        .flat_map(|line| line.ast.iter_mut())
        .filter_map(|a| match a {
            AbilityAST::Keyword(k) if k.keyword == "HAUNT" => Some(k),
            _ => None,
        });
    if let Some(keyword) = producers.next()
        && producers.next().is_none()
        && keyword.base.link_ids.is_none()
    {
        keyword.base.link_ids = Some(vec![HAUNT_LINK.into()]);
        return;
    }
    for (line, source) in lines.iter_mut().zip(&face.abilities) {
        if reader(line) {
            line.ast.clear();
            line.confidence = 0;
            line.residue = source.original.clone();
        }
    }
}

/// CR 201.5. Resolve only unquoted references to an already identified
/// source. The source tokenizer, including its alias collision rules,
/// must have recognized the name first. Never alter the display stream.
pub(super) fn source_pronouns(text: String) -> String {
    if !text.contains('~')
        || !text.contains(" h") && !text.contains(" she ")
        || text.contains('"')
        || text.contains(" named ")
        || [
            "he or she",
            "his or her",
            "him or her",
            "she or he",
            "her or him",
            "her or his",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
    {
        return text;
    }
    let mut linked = false;
    let mut gender = None;
    let mut words: Vec<_> = text.split(' ').collect();
    let mut changed = false;
    for i in 0..words.len() {
        let token = words[i];
        let word = token.trim_end_matches([',', '.', ';', ':']);
        let next = words.get(i + 1).copied().unwrap_or_default();
        if word == "~" || word == "~'s" {
            linked = true;
            continue;
        }
        if matches!(
            word,
            "another"
                | "target"
                | "chosen"
                | "enchanted"
                | "equipped"
                | "create"
                | "creates"
                | "conjure"
                | "token"
                | "tokens"
                | "opponent"
                | "player"
                | "players"
                | "creature"
                | "creatures"
                | "controller"
                | "owner"
        ) {
            linked = false;
        }
        let female = match word {
            "she" | "her" => true,
            "he" | "him" | "his" => false,
            _ => continue,
        };
        if !linked || gender.is_some_and(|g| g != female) {
            return text;
        }
        gender = Some(female);
        let previous = words.get(i.wrapping_sub(1)).copied().unwrap_or_default();
        let replacement = match (word, next) {
            ("he" | "she", "was" | "wasn't") => "it",
            ("he" | "she", _) => "~",
            ("his" | "her", "owner's" | "controller's" | "other" | "name") => "its",
            ("his" | "her", "power" | "toughness" | "mana" | "base") => "~'s",
            ("him" | "her", _)
                if previous == "on"
                    && (text.starts_with("~ enters with ")
                        || text.contains(" has ")
                        || text.contains(" had ")) =>
            {
                "it"
            }
            ("him" | "her", _) if previous == "cast" => "it",
            ("him" | "her", _)
                if matches!(
                    previous,
                    "on" | "from"
                        | "to"
                        | "transform"
                        | "exile"
                        | "sacrifice"
                        | "return"
                        | "tap"
                        | "untap"
                        | "put"
                        | "destroy"
                        | "regenerate"
                        | "shuffle"
                        | "exert"
                        | "attach"
                ) =>
            {
                "~"
            }
            _ => return text,
        };
        words[i] = match (replacement, &token[word.len()..]) {
            ("~", ".") => "~.",
            ("~", ",") => "~,",
            ("~", ":") => "~:",
            ("it", ".") => "it.",
            ("it", ",") => "it,",
            (_, "") => replacement,
            _ => return text,
        };
        changed = true;
    }
    if changed { words.join(" ") } else { text }
}

/// CR 603.2. Split only complete and independent event heads. In
/// particular, an "and" inside a noun or an intervening test isn't an
/// event boundary. The caller compiles both complete rules or neither.
pub(super) fn disjoint_heads(clause: &str) -> Option<[String; 2]> {
    if clause == "at the beginning of each of your main phases" {
        return Some([
            "at the beginning of your precombat main phase".into(),
            "at the beginning of your postcombat main phase".into(),
        ]);
    }
    if let Some((events, guard)) = clause.split_once(" while ")
        && matches!(
            events,
            "whenever ~ attacks or blocks" | "whenever ~ blocks or becomes blocked"
        )
        && !guard.contains(" while ")
    {
        let heads = disjoint_heads(events)?;
        return Some(heads.map(|event| format!("{event} while {guard}")));
    }
    if matches!(
        clause,
        "when ~ enters or the creature it haunts dies"
            | "when ~ enters or the creature ~ haunts dies"
            | "when ~ enters the battlefield or the creature it haunts dies"
    ) {
        return Some([
            "when ~ enters".into(),
            "when the creature ~ haunts dies".into(),
        ]);
    }
    if let Some((spell, entry)) = clause.split_once(" or ")
        && spell.starts_with("whenever you cast ")
        && spell.ends_with(" spell")
        && (entry.starts_with("a ") || entry.starts_with("an "))
        && entry.ends_with(" you control enters")
    {
        return Some([spell.to_owned(), format!("whenever {entry}")]);
    }
    if let Some(rest) = clause.strip_prefix("whenever you ")
        && let Some((first, second)) = rest.split_once(" or ")
        && ((first.starts_with("play ") && first.contains(" land") && second.starts_with("cast "))
            || (first.starts_with("cast ") && second.starts_with("play ") && second.contains(" land")))
        // A lone trailing origin is ambiguous across conjuncts.
        && first.contains(" from ") == second.contains(" from ")
    {
        return Some([
            format!("whenever you {first}"),
            format!("whenever you {second}"),
        ]);
    }
    if let Some(spell) = clause.strip_prefix("whenever you cast or copy ") {
        return Some([
            format!("whenever you cast {spell}"),
            format!("whenever you copy {spell}"),
        ]);
    }
    match clause {
        "when you cast or cycle ~" => {
            return Some(["when you cast ~".into(), "when you cycle ~".into()]);
        }
        "whenever you scry or surveil" => {
            return Some(["whenever you scry".into(), "whenever you surveil".into()]);
        }
        "whenever you draw your first or second card each turn" => {
            return Some([
                "whenever you draw your first card each turn".into(),
                "whenever you draw your second card each turn".into(),
            ]);
        }
        "whenever you create or sacrifice a token" => {
            return Some([
                "whenever you create a token".into(),
                "whenever you sacrifice a token".into(),
            ]);
        }
        _ => (),
    }
    if let Some(pair) = paired_headers(clause) {
        return Some(pair);
    }
    let (when, rest) = clause.split_once(' ')?;
    if !matches!(when, "when" | "whenever") {
        return None;
    }
    // CR 303.4d, 301.5c. Neither attachment can be its own host.
    if let Some(other) = rest.strip_prefix("~ or ")
        && let Some((host, verb)) = ["enchanted creature", "equipped creature"]
            .into_iter()
            .find_map(|host| Some((host, other.strip_prefix(host)?.strip_prefix(' ')?)))
        && matches!(
            verb,
            "attacks" | "blocks" | "deals combat damage to a player"
        )
    {
        return Some([format!("{when} ~ {verb}"), format!("{when} {host} {verb}")]);
    }
    for pair in [
        "is sacrificed or destroyed",
        "deals combat damage to a player or dies",
        "attacks or becomes the target of a spell",
        "enters or attacks",
        "enters or specializes",
        "enters or dies",
        "attacks or blocks",
        "attacks or dies",
        "enters or becomes monstrous",
        "enters or leaves the battlefield",
    ] {
        if let Some(subject) = rest.strip_suffix(pair).and_then(|s| s.strip_suffix(' ')) {
            let (first, second) = pair.split_once(" or ")?;
            let second = if second == "destroyed" {
                "is destroyed"
            } else {
                second
            };
            return Some([
                format!("{when} {subject} {first}"),
                format!("{when} {subject} {second}"),
            ]);
        }
    }
    let (subject, verbs) = ["~", "enchanted creature", "equipped creature"]
        .into_iter()
        .find_map(|subject| Some((subject, rest.strip_prefix(subject)?.strip_prefix(' ')?)))?;
    // CR 509.3. A blocker qualification distributes over both verbs.
    let (first, second) = if let Some(object) = verbs.strip_prefix("blocks or becomes blocked by ")
    {
        (
            format!("blocks {object}"),
            format!("becomes blocked by {object}"),
        )
    } else {
        if !matches!(
            verbs,
            "enters or attacks"
                | "enters the battlefield or attacks"
                | "enters or dies"
                | "enters or transforms into ~"
                | "enters the battlefield or dies"
                | "attacks or blocks"
                | "blocks or becomes blocked"
                | "enters or is turned face up"
                | "enters or is put into a graveyard from the battlefield"
                | "enters or deals combat damage to a player"
                | "enters or leaves the battlefield"
                | "enters the battlefield or leaves the battlefield"
                | "attacks or becomes blocked"
                | "attacks or dies"
        ) {
            return None;
        }
        let (first, second) = verbs.split_once(" or ")?;
        (first.to_owned(), second.to_owned())
    };
    Some([
        format!("{when} {subject} {first}"),
        format!("{when} {subject} {second}"),
    ])
}

fn paired_headers(clause: &str) -> Option<[String; 2]> {
    let header = |text: &str| {
        [
            "when ",
            "whenever ",
            "at the beginning of ",
            "at end of combat",
        ]
        .iter()
        .any(|start| text.starts_with(start))
    };
    if !header(clause) {
        return None;
    }
    let (left, right) = clause
        .match_indices(" and ")
        .find_map(|(index, separator)| {
            let right = &clause[index + separator.len()..];
            header(right).then_some((&clause[..index], right))
        })?;
    let right = match (left, right) {
        ("when ~ enters", "when you sacrifice it") => "when you sacrifice ~",
        ("when ~ dies", "when you discard it") => "when you discard ~",
        _ => right,
    };
    if left == right {
        return None;
    }
    Some([left.to_owned(), right.to_owned()])
}

/// The variant host identifies a face-up scheme or plane in the command
/// zone by its active registration. A blanket command-zone registration
/// would also expose abilities of the inactive supplements.
fn variant_event(pattern: &str, envelope: &mut Value) -> Option<Value> {
    let (kind, variant) = match pattern.split_once(' ')?.1 {
        "the creature ~ haunts dies" => {
            envelope["functionsIn"] = json!(["EXILE"]);
            envelope["linkIds"] = json!([HAUNT_LINK]);
            return Some(json!({"mode":"EVENT","event":{"kind":"DIES",
                "subject":{"ref":"LINKED","linkId":HAUNT_LINK}}}));
        }
        level @ ("~ becomes level 2" | "~ becomes level 3") => {
            let key = if level.ends_with('2') {
                "class.level.2"
            } else {
                "class.level.3"
            };
            return Some(json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":{"ref":"SELF"},"filters":{"kind":key}}}));
        }
        "~ becomes monstrous" => {
            return Some(json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":{"ref":"SELF"},"filters":{"kind":"Monstrous"}}}));
        }
        action @ ("you become the monarch" | "you take the initiative" | "the ring tempts you") => {
            let label = match action {
                "you become the monarch" => "Monarch",
                "you take the initiative" => "InitiativeTaken",
                _ => "RingTempted",
            };
            return Some(json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":{"ref":"CONTROLLER"},"filters":{"kind":label}}}));
        }
        change @ ("day becomes night or night becomes day"
        | "night becomes day or day becomes night"
        | "day becomes night"
        | "night becomes day") => {
            let mut filters = json!({"kind":"DayNight","transition":true});
            if !change.contains(" or ") {
                filters["toNight"] = json!(change.ends_with("night"));
            }
            return Some(
                json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED","filters":filters}}),
            );
        }
        "you unlock this door" => {
            return Some(json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":{"ref":"SELF"},"filters":{"kind":"UNLOCK_DOOR"}}}));
        }
        "you fully unlock a room" => {
            return Some(json!({"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED",
                "subject":selection::controlled("CONTROLLER"),"filters":{"kind":"FULLY_UNLOCKED"}}}));
        }
        "chaos ensues" => ("CHAOS_ENSUES", Some("CHAOS_ENSUES")),
        "you set ~ in motion" => ("DESIGNATION_GAINED", Some("SCHEME_SET")),
        "you encounter ~" => ("DESIGNATION_GAINED", Some("PHENOMENON_ENCOUNTERED")),
        "you crank ~" => ("DESIGNATION_GAINED", Some("CRANK")),
        "you planeswalk to ~" | "you travel to ~" => ("TRAVELED", None),
        _ => return None,
    };
    if variant != Some("CRANK") {
        envelope.as_object_mut()?.remove("functionsIn");
    }
    let mut event = json!({"kind":kind,"subject":{"ref":"SELF"}});
    if let Some(variant) = variant {
        event["filters"]["variant"] = json!(variant);
    }
    Some(json!({"mode":"EVENT","event":event}))
}

fn nontoken(clause: &str) -> bool {
    matches!(
        clause,
        "it's not a token" | "it is not a token" | "it isn't a token" | "it wasn't a token"
    )
}

fn cast_origin(origin: &str) -> Option<Value> {
    let key = match origin {
        "a graveyard" => "source.castFromGraveyard",
        "your graveyard" => "source.castFromOwnGraveyard",
        "your hand" => "source.castFromHand",
        "anywhere other than your hand" => "source.castOutsideHand",
        "exile" => "source.castFromExile",
        "a library" => "source.castFromLibrary",
        "the command zone" => "source.castFromCommand",
        _ => return None,
    };
    compare(json!({"MEMORY":key}), "1")
}

fn on_battlefield() -> Option<Value> {
    compare(
        json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"}}),
        "1",
    )
}

pub(super) fn spent_condition(clause: Pair<'_, Rule>) -> Option<Value> {
    spent_by(clause, json!({"ref":"SELF"}))
}

// CR 106.1a, 601.2h. Read actual paid mana from the referenced
// spell, not printed symbols, its controller, or the ability source.
fn spent_by(clause: Pair<'_, Rule>, source: Value) -> Option<Value> {
    let text = clause.as_str();
    let check = |color: Option<&str>, count: &str| {
        let mut query = source.clone();
        if let Some(color) = color {
            query["color"] = json!({"name":color});
        }
        compare(json!({"HISTORY":{"MANA_SPENT_TO_CAST":query}}), count)
    };
    if text.starts_with("no mana ") {
        return check(None, "no");
    }
    let mut fields = clause.into_inner();
    let value = fields.next();
    let uncolored = text.starts_with("no colored mana ");
    if uncolored || text.contains(" mana of the same color ") {
        let (op, count) = if uncolored {
            ("AND", "no".to_owned())
        } else {
            let n =
                super::semantic::quantity(text.strip_prefix("at least ")?.split_once(" mana")?.0)?;
            ("OR", format!("{n} or more"))
        };
        let conditions = ["white", "blue", "black", "red", "green"]
            .into_iter()
            .map(|name| check(Some(name), &count))
            .collect::<Option<Vec<_>>>()?;
        return Some(json!({"op":op,"conditions":conditions}));
    }
    let value = value?;
    let color = fields.next().map(|p| p.as_str());
    match value.as_rule() {
        Rule::mana_origin => {
            if source["ref"] != "SELF" {
                return None;
            }
            let prefix = if text.ends_with(" activate this ability") {
                "activation"
            } else {
                "costPaid"
            };
            let quality = if value.as_str().contains("treasure") {
                "treasure"
            } else {
                "creature"
            };
            let n = value
                .into_inner()
                .next()
                .map_or("one or more", |p| p.as_str());
            compare(json!({"MEMORY":format!("{prefix}.manaFrom.{quality}")}), n)
        }
        Rule::spent_symbols => {
            let mut counts = std::collections::BTreeMap::new();
            for symbol in value.as_str().as_bytes().chunks_exact(3) {
                let color = match symbol[1] {
                    b'w' => "white",
                    b'u' => "blue",
                    b'b' => "black",
                    b'r' => "red",
                    b'g' => "green",
                    b'c' => "colorless",
                    _ => return None,
                };
                *counts.entry(color).or_insert(0) += 1;
            }
            let mut tests = counts
                .into_iter()
                .map(|(color, n)| check(Some(color), &format!("{n} or more")))
                .collect::<Option<Vec<_>>>()?;
            if tests.len() == 1 {
                tests.pop()
            } else {
                Some(json!({"op":"AND","conditions":tests}))
            }
        }
        Rule::color => check(Some(value.as_str()), "one or more"),
        _ if text.starts_with("at least ") => check(color, &format!("{} or more", value.as_str())),
        _ => check(color, value.as_str()),
    }
}

pub(super) fn power_total(clause: Pair<'_, Rule>) -> Option<Value> {
    let n = clause.into_inner().next()?;
    compare(
        json!({"MEMORY":"controller.totalPower"}),
        &format!("{} or more", n.as_str()),
    )
}

pub(super) fn event_player_condition(clause: Pair<'_, Rule>) -> Option<Value> {
    let (player, test) = match clause.as_str().split_once(' ')? {
        ("defending", rest) => ("DEFENDING_PLAYER", rest.strip_prefix("player ")?),
        ("that", rest) => ("THAT_PLAYER", rest.split_once(' ')?.1),
        _ => return None,
    };
    player_subject_condition(clause, player, test)
}

pub(super) fn player_subject_condition(
    clause: Pair<'_, Rule>,
    player: &str,
    test: &str,
) -> Option<Value> {
    let hand = json!({"PLAYER_ATTR":{"ref":player,"attr":"HAND_SIZE"}});
    Some(match test {
        "is poisoned" => compare(
            json!({"PLAYER_ATTR":{"ref":player,"attr":{"COUNTERS":"poison"}}}),
            "one or more",
        )?,
        "has more cards in hand than you" => {
            json!({"pred":"COMPARE","cmp":"GT","lhs":hand,"rhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"HAND_SIZE"}}})
        }
        "controls more lands than you" | "controls more creatures than you" => {
            let kind = test
                .strip_prefix("controls more ")?
                .strip_suffix(" than you")?;
            json!({"pred":"COMPARE","cmp":"GT",
                "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[selection::permanent(kind)?,selection::controlled(player)]}},
                "rhs":{"COUNT":selection::filter(&format!("{kind} you control"),false)?}})
        }
        _ if test.starts_with("didn't cast a ") => {
            let mut spells = json!({"player":{"ref":player}});
            if let Some(kind) = clause.into_inner().next() {
                spells["where"] = selection::typed_card(kind.as_str())?;
            }
            compare(json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":spells}}), "no")?
        }
        _ if test.starts_with("has ") => {
            let attr = match test.split_whitespace().next_back()? {
                "life" => "LIFE",
                "hand" => "HAND_SIZE",
                "library" => "LIBRARY_SIZE",
                "graveyard" => "GRAVEYARD_SIZE",
                _ => return None,
            };
            compare(
                json!({"PLAYER_ATTR":{"ref":player,"attr":attr}}),
                if test.starts_with("has one or fewer ") {
                    "1 or fewer"
                } else {
                    clause.into_inner().next().map_or("no", |p| p.as_str())
                },
            )?
        }
        _ => {
            let (article, noun) = test.strip_prefix("controls ")?.split_once(' ')?;
            let pred = json!({"pred":"CONTROLS","selector":selection::filter(noun,false)?,"player":{"ref":player}});
            if article == "no" {
                json!({"op":"NOT","condition":pred})
            } else {
                pred
            }
        }
    })
}

// A singular named source in an intervening clause is more recent than
// the event subject. Keep explicit "that creature" references on the
// event and never infer "it" across a compound or control test.
pub(super) fn source_antecedent(trigger: &Pair<'_, Rule>) -> bool {
    let Some(test) = trigger
        .clone()
        .into_inner()
        .find(|p| p.as_rule() == Rule::intervening)
        .and_then(|p| p.into_inner().next())
    else {
        return false;
    };
    test.as_rule() == Rule::condition
        && test.as_str().starts_with("~ ")
        && test.clone().into_inner().count() == 1
        && test
            .into_inner()
            .next()
            .is_some_and(|p| p.as_rule() == Rule::source_test)
}

/// The subject survives a condition only when it is still the sole
/// antecedent. A control/zone query may introduce a different object.
pub(super) fn immediate_subject(pair: &Pair<'_, Rule>) -> bool {
    let Some(intervening) = pair
        .clone()
        .into_inner()
        .find(|p| p.as_rule() == Rule::intervening)
    else {
        return true;
    };
    let Some(test) = intervening.into_inner().next() else {
        return false;
    };
    if pair
        .clone()
        .into_inner()
        .next()
        .is_some_and(|p| p.as_rule() == Rule::phase)
        && test.as_str().starts_with("~ ")
    {
        return test.as_rule() == Rule::combat_record
            || test.as_rule() == Rule::condition
                && test.clone().into_inner().count() == 1
                && test
                    .into_inner()
                    .next()
                    .is_some_and(|p| p.as_rule() == Rule::source_test);
    }
    matches!(
        test.as_rule(),
        Rule::event_object_test | Rule::caster_test | Rule::previous_type | Rule::entry_alternative
    ) || test.as_str().starts_with("it was kicked")
        || matches!(test.as_str(), "it was bargained" | "it was cast using teamwork")
        // The phase does not introduce another permanent for "it".
        || matches!(test.as_str(), "it's the first combat phase of the turn" | "it's your main phase")
        || pair
            .clone()
            .into_inner()
            .next()
            .is_some_and(|p| p.as_rule() != Rule::phase)
            && super::group_forms::names_no_object(test.as_str())
}

pub(super) fn apply(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<()> {
    let mut parts = pair.into_inner();
    let pattern = parts.next()?;
    let pattern_text = pattern.as_str();
    envelope["kind"] = json!("TRIGGERED");
    envelope["functionsIn"] = json!(["BATTLEFIELD"]);
    envelope["trigger"] = match pattern.as_rule() {
        Rule::state_trigger => {
            json!({"mode":"STATE","state":condition(pattern.into_inner().next()?)?})
        }
        Rule::variant_event => variant_event(pattern.as_str(), envelope)?,
        Rule::form_cast_list | Rule::form_attacked => super::trigger_forms::event(pattern)?,
        Rule::event => event(pattern)?,
        Rule::zone_event => zone_event(pattern, envelope)?,
        Rule::forced_discard => {
            let subject = if pattern.as_str().ends_with('~') {
                envelope["functionsIn"] = json!(["GRAVEYARD", "EXILE"]);
                "SELF"
            } else {
                "CONTROLLER"
            };
            json!({"mode":"EVENT","event":{"kind":"DISCARDED","subject":{"ref":subject},
               "filters":{"causedBy":{"pred":"SAME_AS","ref":"EACH_OPPONENT"}}}})
        }
        Rule::passive_activation => {
            let loyalty = pattern.as_str().contains("loyalty ability");
            let subject = attached_activation(pattern.into_inner().next()?.as_str())?;
            let mut e = json!({"kind":"ACTIVATED","subject":subject});
            if loyalty {
                e["filters"]["loyalty"] = json!(true);
            }
            json!({"mode":"EVENT","event":e})
        }
        Rule::player_event => player_event(pattern, envelope)?,
        Rule::counter_event => counter_event(pattern, envelope)?,
        Rule::source_damage => source_damage(pattern)?,
        Rule::phase => phase(pattern)?,
        _ => return None,
    };
    let mut parts = parts.peekable();
    if let Some(when) = parts.next_if(|p| p.as_rule() == Rule::trigger_timing) {
        let event = envelope["trigger"].get_mut("event")?;
        if event
            .get("filters")
            .is_some_and(|f| f.get("active").is_some())
        {
            return None;
        }
        let own = when.as_str() == " during your turn";
        if when.as_str() == " during combat" {
            event["filters"]["duringPhase"] = json!("COMBAT");
        } else if when.as_str() == " during your main phase" {
            event["filters"]["duringPhase"] = json!("MAIN");
            event["filters"]["duringControllerTurn"] = json!(true);
        } else if event["kind"] == "CAST"
            && pattern_text.split_once(' ')?.1.starts_with("you cast ")
        {
            event["filters"]["active"] =
                json!({"pred":"SAME_AS","ref":if own{"CONTROLLER"}else{"EACH_OPPONENT"}});
        } else {
            event["filters"]["duringControllerTurn"] = json!(own);
        }
    }
    // CR 603.2, 603.4. A "while" clause is a restriction on observing
    // the event itself. It does not create an intervening-if condition.
    if let Some(check) = parts.next_if(|p| p.as_rule() == Rule::trigger_source_check) {
        let event = envelope["trigger"].get_mut("event")?;
        event["filters"]["sourceCheck"] = match check.as_str() {
            " while ~ is tapped" => json!({"pred":"TAPPED"}),
            " while ~ is untapped" => json!({"op":"NOT","condition":{"pred":"TAPPED"}}),
            _ => {
                let guard = check.into_inner().next()?;
                match guard.as_rule() {
                    Rule::controls_test => controls_condition(guard)?,
                    Rule::power_total_test => power_total(guard)?,
                    Rule::source_counter => counter_condition(guard)?,
                    _ => return None,
                }
            }
        };
    }
    if parts
        .next_if(|p| p.as_rule() == Rule::trigger_zone)
        .is_some()
    {
        // A source-zone restriction applies at detection only. Unlike
        // intervening-if, this is not retested when the trigger resolves.
        if envelope["functionsIn"] != json!(["BATTLEFIELD"])
            || envelope["trigger"]["event"]["subject"]["ref"] == "SELF"
        {
            return None;
        }
        envelope["functionsIn"] = json!(["GRAVEYARD"]);
    }
    if let Some(intervening) = parts.next() {
        let clause = intervening.into_inner().next()?;
        if clause.as_rule() == Rule::activation_condition {
            // CR 602.2, 605.1. These are facts of the announced ability.
            let e = envelope["trigger"].get_mut("event")?;
            if e["kind"] != "ACTIVATED" || e["filters"]["manaAbility"] == true {
                return None;
            }
            match clause.as_str() {
                "it isn't a mana ability" => e["filters"]["manaAbility"] = json!(false),
                key if e["filters"]["manaAbility"] == false || e["filters"]["loyalty"] == true => {
                    let filter = match key {
                        "life was paid to activate it" => "lifePaid",
                        "one or more permanents were sacrificed to activate it" => "sacrificed",
                        _ => return None,
                    };
                    e["filters"][filter] = json!(true);
                }
                _ => return None,
            }
            return Some(());
        }
        if clause.as_rule() == Rule::combat_record {
            let text = clause.as_str();
            let suffix = if text.ends_with("combat") {
                "Combat"
            } else {
                "Turn"
            };
            let role =
                |verb: &str| json!({"pred":"HAS_DESIGNATION","kind":format!("{verb}This{suffix}")});
            let subject = if text.contains(" or ") {
                json!({"op":"OR","conditions":[role("attacked"),role("blocked")]})
            } else if text.contains("attack") {
                role("attacked")
            } else {
                role("blocked")
            };
            envelope["interveningIf"] = if text.contains("didn't") {
                json!({"op":"NOT","condition":subject})
            } else {
                subject
            };
            return Some(());
        }
        if clause.as_rule() == Rule::event_turn_test {
            let actor = pattern_text.split_once(' ')?.1;
            let event = &mut envelope["trigger"]["event"];
            if !matches!(
                event["kind"].as_str()?,
                "CAST"
                    | "COPIED"
                    | "DRAWN"
                    | "LIFE_GAINED"
                    | "LIFE_LOST"
                    | "DISCARDED"
                    | "CYCLED"
                    | "MILLED"
                    | "SOUGHT"
                    | "CONJURED"
                    | "SACRIFICED"
            ) || event["batch"] == "ONE_OR_MORE"
                || !(actor.starts_with("a player ")
                    || actor.starts_with("an opponent ")
                    || actor.starts_with("enchanted player "))
            {
                return None;
            }
            event["bind"]["player"] = json!("$eventPlayer");
            envelope["interveningIf"] = compare(
                json!({"MEMORY":"turn.eventPlayerActive"}),
                if clause.as_str() == "it's their turn" {
                    "1"
                } else {
                    "0"
                },
            )?;
            return Some(());
        }
        if clause.as_rule() == Rule::event_object_test {
            let event = &mut envelope["trigger"]["event"];
            let kind = event["kind"].as_str()?;
            if matches!(
                kind,
                "DIES" | "SACRIFICED" | "LEAVES_BATTLEFIELD" | "DESTROYED"
            ) && nontoken(clause.as_str())
                && event["batch"] != "ONE_OR_MORE"
            {
                if event["subject"]["ref"] != "SELF" {
                    event["bind"]["object"] = json!("$eventConditionSubject");
                }
                envelope["interveningIf"] = json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}});
                return Some(());
            }
            if !matches!(
                kind,
                "ENTERS"
                    | "TURNED_FACE_UP"
                    | "TRANSFORMED"
                    | "SPECIALIZED"
                    | "TAPPED"
                    | "UNTAPPED"
                    | "ATTACKS"
                    | "ATTACKS_ALONE"
            ) || event["batch"] == "ONE_OR_MORE"
            {
                return None;
            }
            let text = clause.as_str();
            let predicate = if nontoken(text) {
                json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}})
            } else if text.starts_with("it has ") {
                counter_condition(clause.into_inner().next()?)?
            } else if text.ends_with(" entered this turn") {
                if text.starts_with("that creature ")
                    && !selection::entails_type(&event["subject"], "creature")
                {
                    return None;
                }
                json!({"pred":"ENTERED_THIS_TURN"})
            } else if text.starts_with("it was") {
                let (prefix, rest) = text.split_once(" cast")?;
                if kind != "ENTERS" || !matches!(prefix, "it was" | "it wasn't" | "it was not") {
                    return None;
                }
                let guard = if rest.is_empty() {
                    json!({"pred":"WAS_CAST"})
                } else {
                    cast_origin(rest.strip_prefix(" from ")?)?
                };
                if prefix == "it was" {
                    guard
                } else {
                    json!({"op":"NOT","condition":guard})
                }
            } else {
                match text
                    .strip_prefix("it's ")
                    .or_else(|| text.strip_prefix("it is "))?
                {
                    "not suspected" => {
                        json!({"op":"NOT","condition":permanent_state("suspected")?})
                    }
                    "on the battlefield" => on_battlefield()?,
                    phrase => permanent_state(phrase)?,
                }
            };
            if event["subject"]["ref"] != "SELF" {
                event["bind"]["objectAfter"] = json!("$eventConditionSubject");
            }
            envelope["interveningIf"] = predicate;
            return Some(());
        }
        if clause.as_rule() == Rule::event_player_test {
            envelope["interveningIf"] = event_player_condition(clause)?;
            return Some(());
        }
        if super::compound::is_thrifty(clause.as_rule()) {
            return super::compound::bind_thrifty(envelope);
        }
        if clause.as_rule() == Rule::power_total_test {
            envelope["interveningIf"] = power_total(clause)?;
            return Some(());
        }
        if clause.as_rule() == Rule::tribute_test {
            let event = &envelope["trigger"]["event"];
            if event["subject"]["ref"] != "SELF" || event["kind"] != "ENTERS" {
                return None;
            }
            envelope["interveningIf"] = compare(
                json!({"MEMORY":"tribute.paid"}),
                if clause.as_str() == "tribute was paid" {
                    "1"
                } else {
                    "0"
                },
            )?;
            return Some(());
        }
        if clause.as_rule() == Rule::spent_test {
            let event = &mut envelope["trigger"]["event"];
            let text = clause.as_str();
            match event["kind"].as_str()? {
                "CAST" | "ENTERS" if event["subject"]["ref"] == "SELF" => (),
                "CAST" if text.ends_with(" it") => {
                    // Scope only the history query to the paid spell. The
                    // effect's SELF still denotes the triggered ability source.
                    event["bind"]["objectAfter"] = json!("$eventConditionSubject");
                }
                _ => return None,
            }
            envelope["interveningIf"] = spent_condition(clause)?;
            return Some(());
        }
        if clause.as_rule() == Rule::grave_intervening {
            if envelope["trigger"]["event"]["subject"]["ref"] == "SELF" {
                return None;
            }
            // CR 113.6, 603.4. The card must be the same object in a
            // permitted zone at detection and at resolution.
            let in_yard = compare(
                json!({"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}}),
                "1",
            )?;
            envelope["functionsIn"] = json!(["GRAVEYARD"]);
            envelope["interveningIf"] = if clause.as_str().ends_with(" or on the battlefield") {
                envelope["functionsIn"] = json!(["GRAVEYARD", "BATTLEFIELD"]);
                let in_play = compare(
                    json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"}}),
                    "1",
                )?;
                json!({"op":"OR","conditions":[in_yard,in_play]})
            } else if let Some(test) = clause.into_inner().nth(1) {
                json!({"op":"AND","conditions":[in_yard,atom(test)?]})
            } else {
                in_yard
            };
            return Some(());
        }
        // CR 603.4, 603.10a. Intervening conditions describing the
        // departing object inspect its old identity. An effect may still
        // refer to the new object through a separate objectAfter binding.
        if clause.as_rule() == Rule::previous_type || clause.as_str().starts_with("it had ") {
            let event = &mut envelope["trigger"]["event"];
            if !matches!(
                event["kind"].as_str()?,
                "DIES" | "LEAVES_BATTLEFIELD" | "SACRIFICED" | "DESTROYED" | "ZONE_CHANGE"
            ) {
                return None;
            }
            let creature = clause.as_str().starts_with("that creature ");
            if creature && !selection::entails_type(&event["subject"], "creature") {
                return None;
            }
            if event["subject"]["ref"] != "SELF" {
                if event["batch"] == "ONE_OR_MORE"
                    || !(creature || clause.as_str().starts_with("it "))
                {
                    return None;
                }
                event["bind"]["object"] = json!("$eventConditionSubject");
            }
            envelope["interveningIf"] = if clause.as_rule() == Rule::previous_type {
                let state = clause.into_inner().next()?;
                if matches!(state.as_str(), "equipped" | "enchanted" | "modified") {
                    // These past conditions are fixed facts of the event,
                    // not live links to Auras/Equipment after the departure.
                    // Evaluate against the pre-event battlefield. No
                    // condition-subject binding is needed on resolution.
                    if let Some(bindings) = event.get_mut("bind").and_then(Value::as_object_mut) {
                        bindings.remove("object");
                        if bindings.is_empty() {
                            event.as_object_mut()?.remove("bind");
                        }
                    }
                    event["subject"] =
                        restrict(event["subject"].take(), permanent_state(state.as_str())?);
                    return Some(());
                }
                permanent_state(state.as_str())?
            } else {
                condition(clause)?
            };
            return Some(());
        }
        if clause.as_rule() == Rule::entry_alternative {
            let event = &envelope["trigger"]["event"];
            if event["kind"] != "ENTERS" || event["subject"]["ref"] != "SELF" {
                return None;
            }
            envelope["interveningIf"] = atom(clause)?;
            return Some(());
        }
        if clause.as_rule() == Rule::caster_test {
            let trigger = envelope["trigger"].get_mut("event")?;
            if trigger["kind"] != "ENTERS" || trigger["subject"]["ref"] != "SELF" {
                return None;
            }
            // Caster and origin describe the completed cast. Preserve the
            // identity of the original controller when checking it again.
            let origin = match clause.as_str().split_once(" from ") {
                None => None,
                Some((_, "your hand")) => Some("fromCasterHand"),
                Some((_, "your graveyard")) => Some("fromCasterGraveyard"),
                Some((_, "exile")) => Some("fromCasterExile"),
                _ => return None,
            };
            if !clause.as_str().starts_with("you cast ") {
                // This history is immutable. Negate the conjunction,
                // including cases where no one cast this object.
                let field = match origin {
                    Some("fromCasterHand") => "castByYouFromHand",
                    Some("fromCasterGraveyard") => "castByYouFromGraveyard",
                    Some("fromCasterExile") => "castByYouFromExile",
                    None => "castByYou",
                    _ => return None,
                };
                trigger["filters"][field] = json!(false);
                return Some(());
            }
            trigger["filters"]["caster"] = json!({"pred":"SAME_AS","ref":"CONTROLLER"});
            if let Some(field) = origin {
                trigger["filters"][field] = json!(true);
            }
            envelope["interveningIf"] = json!({"pred":"WAS_CAST"});
            return Some(());
        }
        let trigger = &envelope["trigger"]["event"];
        if clause.as_str().starts_with("it ")
            && clause.as_str() != "it isn't your turn"
            && trigger["subject"]["ref"] != "SELF"
            || (clause.as_str().starts_with("~ had ") || clause.as_str().starts_with("it had "))
                && !matches!(
                    trigger["kind"].as_str()?,
                    "DIES" | "LEAVES_BATTLEFIELD" | "SACRIFICED" | "DESTROYED"
                )
        {
            return None;
        }
        envelope["interveningIf"] = condition(clause)?;
        other_than_entrant(envelope);
    }
    Some(())
}

// CR 603.4. "Whenever a Gate you control enters, if you control at least two other Gates":
// where the counted kind is the kind that entered, "other" leaves out that object, not the source.
fn other_than_entrant(envelope: &mut Value) {
    fn terms<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v["conditions"].as_array() {
            Some(parts) if v["op"] == "AND" => parts.iter().for_each(|p| terms(p, out)),
            _ => out.push(v),
        }
    }
    fn rebind(v: &mut Value, source: &Value) {
        if v == source {
            v["condition"] = json!({"pred":"SAME_AS","ref":"BOUND","var":"$triggerSubject"});
        } else if let Some(parts) = v.get_mut("conditions").and_then(Value::as_array_mut) {
            parts.iter_mut().for_each(|p| rebind(p, source));
        }
    }
    let event = &envelope["trigger"]["event"];
    if event["kind"] != "ENTERS" || !event["batch"].is_null() {
        return;
    }
    let source = json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}});
    let mut counted = vec![];
    terms(&envelope["interveningIf"]["lhs"]["COUNT"], &mut counted);
    let mut entering = vec![];
    terms(&event["subject"], &mut entering);
    let before = counted.len();
    counted.retain(|term| **term != source);
    if counted.len() == before
        || counted.len() != entering.len()
        || !entering.iter().all(|term| counted.contains(term))
    {
        return;
    }
    rebind(&mut envelope["interveningIf"]["lhs"]["COUNT"], &source);
    envelope["trigger"]["event"]["bind"]["object"] = json!("$triggerSubject");
}

// CR 113.7, 603. A granted ability has already passed finish() in
// its own scope. Neither validate nor rewrite its references against the
// enclosing event. Delayed and reflexive instructions are checked below.
fn same_scope(child: &Value) -> bool {
    child.get("abilityId").is_none() || super::damage_forms::is_rule(child)
}

fn bind_player(v: &mut Value, reference: &str, binding: &str) {
    match v {
        Value::Array(items) => items
            .iter_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| bind_player(v, reference, binding)),
        Value::Object(map) if map.get("ref").is_some_and(|r| r == reference) => {
            map.insert("ref".to_owned(), json!("BOUND"));
            map.insert("var".to_owned(), json!(binding));
        }
        Value::Object(map) => map
            .values_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| bind_player(v, reference, binding)),
        _ => {}
    }
}

fn resolve_self(value: &mut Value, binding: &str) {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| resolve_self(v, binding)),
        Value::Object(map) if map.get("var").is_some_and(|v| v == binding) => {
            map.remove("var");
            map.insert("ref".to_owned(), json!("SELF"));
        }
        Value::Object(map) => map
            .values_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| resolve_self(v, binding)),
        _ => (),
    }
}

// A future event can provide its own amount. An unbound amount in
// a nested scope still fails validation instead of taking the outer one.
fn delayed_amount(v: &Value) -> bool {
    v["op"] == "CREATE_DELAYED_TRIGGER" && v["trigger"]["event"]["bind"]["amount"] == "$eventAmount"
}

fn reads(v: &Value, key: &str, word: &str) -> bool {
    if key == "MEMORY"
        && word == "event.amount"
        && (delayed_amount(v) || super::damage_forms::is_rule(v))
    {
        return false;
    }
    match v {
        Value::Array(list) => list
            .iter()
            .filter(|v| same_scope(v))
            .any(|v| reads(v, key, word)),
        Value::Object(map) => {
            map.get(key).is_some_and(|x| x == word)
                || map
                    .values()
                    .filter(|v| same_scope(v))
                    .any(|v| reads(v, key, word))
        }
        _ => false,
    }
}

// A departure trigger can refer to both the former controller and
// the resulting card. Only the first reference uses the look-back id.
fn departing_references(value: &mut Value, copy_permanent: bool) {
    if copy_permanent
        && value["op"] == "CREATE_COPY_TOKEN"
        && value["of"]["var"] == "$triggerSubject"
    {
        value["of"]["var"] = json!("$departedSubject");
    }
    // "Its power" is that of the permanent as it last was, counters and bonuses included
    // (CR 608.2h). The card that it became has only what is printed on it.
    if copy_permanent && value["var"] == "$triggerSubject" && !value["attr"].is_null() {
        value["var"] = json!("$departedSubject");
        return;
    }
    if value["ref"] == "CONTROLLER_OF" && value["of"]["var"] == "$triggerSubject" {
        value["of"]["var"] = json!("$departedSubject");
        return;
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| departing_references(v, copy_permanent)),
        Value::Object(map) => map
            .values_mut()
            .filter(|v| same_scope(v))
            .for_each(|v| departing_references(v, copy_permanent)),
        _ => (),
    }
}

/// The same for an ability whose instructions were read part by part.
pub(super) fn last_known(ability: &mut Value, body: &str) {
    let event = &ability["trigger"]["event"];
    let departs = matches!(
        event["kind"].as_str(),
        Some("DIES" | "SACRIFICED" | "LEAVES_BATTLEFIELD" | "DESTROYED" | "RETURNED_TO_HAND")
    );
    if !departs
        || event["bind"]["objectAfter"] != "$triggerSubject"
        || !event["bind"]["object"].is_null()
    {
        return;
    }
    departing_references(&mut ability["effect"], !body.contains("that card"));
    if reads(&ability["effect"], "var", "$departedSubject") {
        ability["trigger"]["event"]["bind"]["object"] = json!("$departedSubject");
    }
}

// A binding occupies one event field. Reuse it when both a trigger
// condition and a copy instruction need the object before departure.
fn rename_departed(value: &mut Value) {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .filter(|v| same_scope(v))
            .for_each(rename_departed),
        Value::Object(map) if map.get("var").is_some_and(|v| v == "$departedSubject") => {
            map.insert("var".to_owned(), json!("$eventConditionSubject"));
        }
        Value::Object(map) => map
            .values_mut()
            .filter(|v| same_scope(v))
            .for_each(rename_departed),
        _ => (),
    }
}

// A singular creature subtype can supply the antecedent in "that
// creature". Check the selector itself, not other words in the clause.
fn creature_subject(subject: &Value) -> bool {
    if let Some(terms) = subject["conditions"].as_array() {
        return match subject["op"].as_str() {
            Some("AND") => terms.iter().any(creature_subject),
            Some("OR") => !terms.is_empty() && terms.iter().all(creature_subject),
            _ => false,
        };
    }
    subject["pred"] == "HAS_SUBTYPE"
        && subject["value"]["name"].as_str().is_some_and(|name| {
            fineprint_dsl::vocab::RulesVocabulary::bundled()
                .is_ok_and(|v| v.is_subtype_of("Creature", name))
        })
}

/// Whether the event's subject is the permanent that the source is attached to. "That creature" is
/// then the other participant.
fn attached_source(event: &Value) -> bool {
    matches!(
        event["subject"]["ref"].as_str(),
        Some("EQUIPPED" | "ENCHANTED")
    )
}

/// Find the one object an event can supply. A plural batch has no
/// singular antecedent unless grouped by that particular recipient.
fn object_field(event: &Value, kind: &str, head: &str, body: &str) -> Option<&'static str> {
    if kind == "DAMAGE_DEALT"
        && (head.contains("a source ")
            || head.contains("player is dealt ")
            || head.contains("opponent is dealt ")
            || head.contains("you are dealt "))
    {
        return None;
    }
    if event["batch"] == "ONE_OR_MORE"
        && (event["filters"]["perRecipient"] != true
            || kind == "DAMAGE_DEALT" && !event["subject"].is_null())
    {
        return None;
    }
    if body.contains("copy that ability")
        || body.contains("counter that ability")
        || kind == "ACTIVATED" && body.contains("copy it")
    {
        return (kind == "ACTIVATED"
            && (event["filters"]["manaAbility"] == false
                || event["filters"]["loyalty"] == true
                || event["filters"].get("announcedTarget").is_some()
                || event["filters"].get("onlyTarget").is_some())
            && !["that spell", "that creature", "that permanent", "that card"]
                .iter()
                .any(|s| body.contains(s)))
        .then_some("stackAbility");
    }
    let spell =
        body.contains("that spell") || body.contains("copy it") || body.contains("counter it");
    // "~ or another <kind>" describes the single event subject. The
    // selector still matches SELF independently (even after a type
    // change). Only use the second branch to check the reference's noun.
    let alternatives = &event["subject"]["conditions"];
    let self_or_another = head.contains("~ or another ")
        && event["subject"]["op"] == "OR"
        && alternatives.as_array().is_some_and(|a| a.len() == 2)
        && alternatives[0]["pred"] == "SAME_AS"
        && alternatives[0]["ref"] == "SELF";
    let named = if self_or_another {
        &alternatives[1]
    } else {
        &event["subject"]
    };
    let creature = body.contains("that creature");
    // The recipient is "a Bear"; the source is named by its own reference.
    let struck_kind = kind == "DAMAGE_DEALT"
        && event["subject"].get("ref").is_some()
        && creature_subject(&event["filters"]["recipient"]);
    let card = body.contains("that card");
    let mut permanent = body.contains("that permanent");
    if kind == "ATTACHED" {
        let (_, host) = head.split_once(" attached to ")?;
        if spell
            || card
            || ["land", "artifact", "enchantment", "luminary", "battle"]
                .iter()
                .any(|noun| body.contains(&format!("that {noun}")))
        {
            return None;
        }
        if event["filters"]["permanentHost"] == true {
            let distinguishable = event["subject"]["ref"] == "SELF"
                || creature && !creature_subject(&event["subject"]) && head.contains(" aura ");
            return (distinguishable && (!creature || host.starts_with("a creature")))
                .then_some("recipient");
        }
        return (!creature && event["subject"]["ref"] != "SELF").then_some("object");
    }
    // CR 120.1. "That luminary" is the one that was dealt the damage, not the event's subject.
    let struck = kind == "DAMAGE_DEALT"
        && head.ends_with(" to a luminary")
        && body.contains("that luminary")
        && !body
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|w| matches!(w, "it" | "its" | "creature"));
    for noun in ["land", "artifact", "enchantment", "luminary", "battle"] {
        if struck && noun == "luminary" {
            permanent = true;
            continue;
        }
        let phrase = format!("that {noun}");
        if body.match_indices(phrase.as_str()).any(|(i, _)| {
            let after = &body[i + phrase.len()..];
            !after.starts_with("'s ") && !after.starts_with(char::is_alphabetic)
        }) {
            // Require a type implied by every alternative in the actual
            // event selector. A type in a condition isn't an antecedent.
            if !selection::entails_type(named, noun) {
                return None;
            }
            permanent = true;
        }
        if body.contains(&format!("that {noun}'s ")) {
            if !head.split_whitespace().any(|w| w == noun)
                || head.replace("one or more ", "").contains(" or ")
                    && !(self_or_another && selection::entails_type(named, noun))
            {
                return None;
            }
            permanent = true;
        }
    }
    if spell {
        if creature || card || permanent {
            return None;
        }
        // CR 113.7a, 115.9. The targeting instance, not the object
        // that became its target, supplies the stack reference.
        if body.contains("counter that spell or ability") {
            return (kind == "BECAME_TARGET").then_some("by");
        }
        return match kind {
            "CAST" | "COPIED" => Some("object"),
            "BECAME_TARGET" if event["filters"]["bySpell"] == true => Some("by"),
            _ => None,
        };
    }
    let card_only = matches!(
        kind,
        "DISCARDED"
            | "CARD_PLAYED"
            | "CYCLED"
            | "MILLED"
            | "SOUGHT"
            | "CONJURED"
            | "PUT_INTO_GRAVEYARD"
            | "LEAVES_GRAVEYARD"
    );
    let departure = matches!(
        kind,
        "DIES" | "SACRIFICED" | "DESTROYED" | "ZONE_CHANGE" | "RETURNED_TO_HAND"
    );
    if card && !(card_only || departure)
        || (creature || permanent) && (card_only || matches!(kind, "CAST" | "COPIED"))
    {
        return None;
    }
    if creature {
        let text = head
            .replace("one or more ", "")
            .replace(" or greater", "")
            .replace(" or less", "")
            .replace(" or ability", "")
            .replace(" you or a luminary you control", " you")
            .replace(
                " one of your opponents or a luminary an opponent controls",
                " one of your opponents",
            );
        if self_or_another
            && !selection::entails_type(named, "creature")
            && !creature_subject(named)
            || !self_or_another
                && (text.contains(" or ")
                    || !(struck_kind
                        || text.split_whitespace().any(|word| word == "creature")
                        || creature_subject(named)))
        {
            return None;
        }
    }
    // A lone attacker is the subject of "becomes blocked". A second
    // participant is named only by a recipient or a blocker clause.
    let two_participants = match kind {
        "DAMAGE_DEALT" => head.ends_with(" to a creature") && !(creature && attached_source(event)),
        "BECOMES_BLOCKED" => {
            head.contains(" blocked by ") || head.contains(" blocks ") || head.contains(" block ")
        }
        _ => false,
    };
    if two_participants
        && (!creature || head.split_whitespace().filter(|s| *s == "creature").count() != 1)
    {
        return None;
    }
    Some(match kind {
        "DIES" | "SACRIFICED" | "LEAVES_BATTLEFIELD" | "DESTROYED" | "LEAVES_GRAVEYARD"
        | "ZONE_CHANGE" | "RETURNED_TO_HAND" => "objectAfter",
        "BECOMES_BLOCKED" if head.contains(" blocked by ") => "by",
        "ACTIVATED" if event["filters"]["tappedForMana"] == true => "object",
        "DAMAGE_DEALT" if struck || struck_kind && creature => "recipient",
        "DAMAGE_DEALT" if event["subject"].is_null() || head.ends_with(" to a creature") => {
            "recipient"
        }
        "DISCARDED"
        | "CYCLED"
        | "MILLED"
        | "SOUGHT"
        | "CONJURED"
        | "PUT_INTO_GRAVEYARD"
        | "COUNTERS_PUT"
        | "COUNTERS_REMOVED"
        | "DAMAGE_DEALT"
        | "CAST"
        | "COPIED"
        | "ATTACKS"
        | "ATTACKS_ALONE"
        | "ATTACKER_UNBLOCKED"
        | "BLOCKS"
        | "ENTERS"
        | "TAPPED"
        | "UNTAPPED"
        | "PHASED_IN"
        | "TURNED_FACE_UP"
        | "TRANSFORMED"
        | "SPECIALIZED"
        | "EXERTED"
        | "STICKER_PLACED"
        | "BECAME_TARGET"
        | "BECOMES_BLOCKED"
        | "MUTATED"
        | "EXPLORE"
        | "TOKEN_CREATED"
        | "CARD_PLAYED"
        | "SPECIAL_ACTION_TAKEN" => "object",
        _ => return None,
    })
}

/// A created trigger runs later in a new event context. It cannot read an
/// amount or actor from the enclosing trigger without an explicit capture.
fn nested_event_reference(value: &Value) -> bool {
    // CR 615.5. It speaks of the damage that it changes.
    if super::damage_forms::is_rule(value) {
        return false;
    }
    match value {
        Value::Array(items) => items
            .iter()
            .filter(|v| same_scope(v))
            .any(nested_event_reference),
        Value::Object(map) => {
            (matches!(
                value["op"].as_str(),
                Some("CREATE_DELAYED_TRIGGER" | "REFLEXIVE_TRIGGER")
            ) && ["effect", "targets"].iter().any(|key| {
                let scope = &value[*key];
                // CR 603.12. The host hands both kinds of reflexive trigger the event's
                // objects and players that they name.
                let paid = value["op"] == "REFLEXIVE_TRIGGER";
                (!delayed_amount(value) && reads(scope, "MEMORY", "event.amount"))
                    || (!paid
                        && (reads(scope, "ref", "THAT_PLAYER")
                            || reads(scope, "ref", "DEFENDING_PLAYER")
                            || reads(scope, "var", "$triggerSubject")))
                    || reads(scope, "var", "$eventConditionSubject")
                    || reads(scope, "var", "$paymentSource")
            })) || map
                .values()
                .filter(|v| same_scope(v))
                .any(nested_event_reference)
        }
        _ => false,
    }
}

// CR 603.2h. A declined action does not consume the decision. Require
// an explicit branch containing exactly the optional action. This is
// independent of a limit on how often the ability may trigger.
fn once_when_accepted(envelope: &mut Value) -> Option<()> {
    if envelope["kind"] != "TRIGGERED"
        || envelope["trigger"]["mode"] == "STATE"
        || envelope.get("limit").is_some()
    {
        return None;
    }
    let key = format!("turn.accepted.{}", envelope["abilityId"].as_str()?);
    let [step] = envelope["effect"].as_array_mut()?.as_mut_slice() else {
        return None;
    };
    let accepted = match step["op"].as_str()? {
        "MAY" if step["player"]["ref"] == "CONTROLLER" && step.get("bind").is_none() => "body",
        "UNLESS"
            if step["payer"]["ref"] == "CONTROLLER"
                && step["mandatory"] != true
                && step["body"].as_array()?.is_empty() =>
        {
            "ifPaid"
        }
        _ => return None,
    };
    let then = step[accepted].as_array_mut()?;
    if then.is_empty() {
        return None;
    }
    then.insert(
        0,
        json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":{"LITERAL":1}}),
    );
    let gate = json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":key},"rhs":{"LITERAL":0}});
    envelope["interveningIf"] = match envelope.as_object_mut()?.remove("interveningIf") {
        Some(test) => json!({"op":"AND","conditions":[gate,test]}),
        None => gate,
    };
    Some(())
}

/// CR 603.2h. The two abilities that `disjoint_heads` makes of one printed ability `id` share its
/// one decision in a turn.
pub(super) fn one_decision(
    id: &str,
    halves: Vec<fineprint_dsl::ability::AbilityAST>,
) -> Option<Vec<fineprint_dsl::ability::AbilityAST>> {
    let mut nodes = serde_json::to_string(&halves).ok()?;
    if !nodes.contains("turn.accepted.") {
        return Some(halves);
    }
    let shared = format!("\"turn.accepted.{id}\"");
    for i in 0..halves.len() {
        nodes = nodes.replace(&format!("\"turn.accepted.{id}e{i}\""), &shared);
    }
    serde_json::from_str(&nodes).ok()
}

// CR 400.7, 611.2c, 614.12. Lock the grant on the stack object
// only. A spell copy and the later permanent have fresh identities.
pub(super) fn cast_entry(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Value> {
    let event = &mut envelope["trigger"]["event"];
    if event["kind"] != "CAST"
        || !selection::entails_type(&event["subject"], "creature")
        || !event["bind"]["object"].is_null()
        || event["batch"] == "ONE_OR_MORE"
    {
        return None;
    }
    event["bind"]["object"] = json!("$enteringSpell");
    let mut operations = Vec::new();
    if pair.as_str().contains(" tapped") {
        operations.push(json!({"op":"MODIFY_EVENT","set":{"tapped":true}}));
    }
    for mark in pair.into_inner() {
        let mut parts = mark.into_inner().peekable();
        let count = match parts.next_if(|p| p.as_rule() == Rule::quantity) {
            Some(n) => super::semantic::quantity(n.as_str())?,
            None => 1,
        };
        let kind = parts.next()?.as_str();
        if count == 0 || parts.next().is_some() {
            return None;
        }
        operations
            .push(json!({"op":"MODIFY_EVENT","set":{"counterKind":kind,"counterCount":count}}));
    }
    if operations.is_empty() {
        return None;
    }
    let grant = json!({"kind":"REPLACEMENT","abilityId":"grant.entry",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":operations});
    Some(
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"BOUND","var":"$enteringSpell"},
            "modification":{"op":"ADD_ABILITY","ability":grant}}]}),
    )
}

// Resolve only references carried by the particular event. The subject used to
// test a departure is the old object; a move effect needs the resulting object.
pub(super) fn finish(envelope: &mut Value, text: &str) -> Option<()> {
    if text
        .trim_end_matches('.')
        .ends_with(". do this only once each turn")
    {
        once_when_accepted(envelope)?;
    }
    // Pronouns within a quoted grant name that ability's subjects.
    let unquoted;
    let text = if text.contains('"') {
        unquoted = text.split('"').step_by(2).collect::<Vec<_>>().join("\"\"");
        unquoted.as_str()
    } else {
        text
    };
    if envelope["kind"] != "ACTIVATED"
        && [
            "activation.manaFrom.treasure",
            "activation.manaFrom.creature",
        ]
        .iter()
        .any(|key| reads(envelope, "MEMORY", key))
    {
        return None;
    }
    if text.contains("counter ~")
        && reads(envelope, "firstPayer", "$firstPayer")
        && (envelope["trigger"]["event"]["kind"] != "CAST"
            || envelope["trigger"]["event"]["subject"]["ref"] != "SELF")
    {
        return None;
    }
    if reads(envelope, "var", "$stepEnchanted")
        && !(envelope["trigger"]["mode"] == "PHASE_STEP"
            && envelope["trigger"]["whose"]
                == json!({"ref":"CONTROLLER_OF","of":{"ref":"ENCHANTED"}})
            && text
                .split_once(", ")
                .is_some_and(|(head, _)| head.ends_with("enchanted creature's controller")))
    {
        return None;
    }
    if nested_event_reference(envelope) {
        return None;
    }
    if reads(envelope, "ref", "ATTACK_TARGET_OF") {
        let event = &envelope["trigger"]["event"];
        if !matches!(
            event["kind"].as_str(),
            Some("ATTACKS" | "ATTACKS_ALONE" | "ATTACKER_UNBLOCKED" | "BECOMES_BLOCKED")
        ) || event["batch"] == "ONE_OR_MORE"
            || text.contains(" becomes blocked by ")
        {
            return None;
        }
    }
    let defender = envelope["kind"] == "TRIGGERED" && reads(envelope, "ref", "DEFENDING_PLAYER");
    if defender {
        // CR 508.5. The defender belongs to the individual attacker, not
        // necessarily this ability's source. Preserve that player even
        // when the attacking object later leaves combat.
        let event = envelope.get_mut("trigger")?.get_mut("event")?;
        if event["batch"] == "ONE_OR_MORE" && event["batchBy"] != "PLAYER"
            || reads(event, "ref", "DEFENDING_PLAYER")
        {
            return None;
        }
        match event["kind"].as_str()? {
            "ATTACKS" | "ATTACKS_ALONE" | "ATTACKER_UNBLOCKED" | "BECOMES_BLOCKED" => {
                event["bind"]["defendingPlayer"] = json!("$eventDefender");
                bind_player(envelope, "DEFENDING_PLAYER", "$eventDefender");
            }
            _ => return None,
        }
    }
    // Use objectAfter, not the scalar object binding, for the set of
    // permanents in one simultaneous occurrence. Never cross a zone change
    // or infer the antecedent from an unrelated qualifying condition.
    for (var, noun) in [
        ("$batchCreatures", "creature"),
        ("$batchLands", "land"),
        ("$batchArtifacts", "artifact"),
        ("$batchPermanents", "permanent"),
    ] {
        if !reads(envelope, "var", var) {
            continue;
        }
        let event = envelope.get_mut("trigger")?.get_mut("event")?;
        let kind = event["kind"].as_str()?;
        if event["batch"] != "ONE_OR_MORE"
            || !matches!(
                kind,
                "ENTERS" | "TAPPED" | "UNTAPPED" | "ATTACKS" | "BLOCKS" | "BECOMES_BLOCKED"
            )
            || event["bind"].get("objectAfter").is_some()
            || !(noun == "permanent"
                || selection::entails_type(&event["subject"], noun)
                || noun == "creature"
                    && (matches!(kind, "ATTACKS" | "BLOCKS" | "BECOMES_BLOCKED")
                        || creature_subject(&event["subject"])))
        {
            return None;
        }
        event["bind"]["objectAfter"] = json!(var);
    }
    // CR 122.8. "Its counters" in a departure trigger are those on the
    // permanent immediately before the event. Never follow its new identity.
    if reads(envelope, "var", "$eventConditionSubject") {
        let conditional = envelope.get("interveningIf").is_some();
        let event = envelope.get_mut("trigger")?.get_mut("event")?;
        if !matches!(
            event["kind"].as_str()?,
            "DIES" | "LEAVES_BATTLEFIELD" | "SACRIFICED" | "DESTROYED"
        ) || event["batch"] == "ONE_OR_MORE"
            || ((conditional && event["subject"]["ref"] != "SELF"
                || !event["bind"]["object"].is_null())
                && event["bind"]["object"] != "$eventConditionSubject")
        {
            return None;
        }
        event["bind"]["object"] = json!("$eventConditionSubject");
    }
    // A matcher reads its caster before any response variables exist.
    // Only conditions and effects consume the eventual player binding.
    let player = envelope
        .as_object()?
        .iter()
        .any(|(field, value)| field != "trigger" && reads(value, "ref", "THAT_PLAYER"));
    let object = reads(envelope, "var", "$triggerSubject");
    let amount = reads(envelope, "MEMORY", "event.amount");
    if reads(envelope, "var", "$scheduledReturning")
        && !matches!(
            envelope["trigger"]["event"]["kind"].as_str(),
            Some(
                "DIES"
                    | "LEAVES_BATTLEFIELD"
                    | "SACRIFICED"
                    | "DESTROYED"
                    | "DISCARDED"
                    | "MILLED"
                    | "SOUGHT"
                    | "CONJURED"
                    | "PUT_INTO_GRAVEYARD"
            )
        )
    {
        return None;
    }
    let payment = reads(envelope, "var", "$paymentSource");
    if !player && !object && !amount && !payment {
        return Some(());
    }
    // The event may itself contain a comma-separated list, or be followed
    // by an intervening condition containing a different subject.
    use pest::Parser;
    let clause = super::semantic::Core::parse(Rule::trigger, text)
        .ok()?
        .next()?;
    let body = text.strip_prefix(clause.as_str())?;
    if payment {
        let event = &envelope["trigger"]["event"];
        let kind = event["kind"].as_str()?;
        let head = clause.clone().into_inner().next()?.as_str();
        if event["subject"]["ref"] != "SELF"
            || matches!(kind, "CAST" | "COPIED")
            || object_field(event, kind, head, "it")? != "object"
        {
            return None;
        }
        resolve_self(envelope, "$paymentSource");
    }
    // A step has no object. A singular self-only condition can still
    // supply "it", but must never silently supply "that creature".
    if object
        && envelope["trigger"]["mode"] == "PHASE_STEP"
        && !player
        && !amount
        && envelope.get("interveningIf").is_some()
        && immediate_subject(&clause)
        && ![
            "copy it",
            "that ability",
            "that creature",
            "that permanent",
            "that card",
            "that spell",
            "that artifact",
            "that land",
            "that enchantment",
            "that luminary",
            "that battle",
        ]
        .iter()
        .any(|word| body.contains(word))
    {
        resolve_self(envelope, "$triggerSubject");
        return Some(());
    }
    let head = clause.into_inner().next()?.as_str();
    let opponent = text.strip_prefix(head)?.contains("that opponent");
    let trigger = envelope.get_mut("trigger")?;
    if trigger["mode"] == "PHASE_STEP" {
        // A step of "each player" binds one player, not every player's own step.
        return (!amount
            && !object
            && (head.contains("each opponent's")
                || !opponent
                    && (head.contains("each player's")
                        || head.contains("enchanted player's")
                        || head.ends_with("'s controller"))))
        .then_some(());
    }
    let event = trigger.get_mut("event")?;
    let kind = event["kind"].as_str()?.to_owned();
    if amount {
        if body.contains("pay that much life again") && kind != "ACTIVATED" {
            return None;
        }
        for (phrase, verb, expected) in [
            ("the amount of life you gained", "you gain", "LIFE_GAINED"),
            ("the amount of life you lost", "you lose", "LIFE_LOST"),
        ] {
            if body
                .split_once(phrase)
                .is_some_and(|(_, rest)| !rest.starts_with(" this turn"))
                && (kind != expected || !head.split_once(' ')?.1.starts_with(verb))
            {
                return None;
            }
        }
        if kind != "DAMAGE_DEALT"
            && (body.contains("where x is that damage")
                || body.contains("equal to that damage")
                || body.contains("the amount of damage ")
                || body.contains("that damage from your hand")
                || body.contains("mana value equal to that damage"))
        {
            return None;
        }
        if event["batch"] == "ONE_OR_MORE"
            && head.contains(" or more ")
            && matches!(
                kind.as_str(),
                "DISCARDED"
                    | "MILLED"
                    | "ATTACKS"
                    | "BLOCKS"
                    | "ENTERS"
                    | "DIES"
                    | "LEAVES_BATTLEFIELD"
                    | "SACRIFICED"
                    | "PUT_INTO_GRAVEYARD"
                    | "EXILED"
            )
        {
            event["bind"]["batchCount"] = json!("$eventAmount");
        } else {
            if !(matches!(
                kind.as_str(),
                "DAMAGE_DEALT" | "LIFE_GAINED" | "LIFE_LOST" | "COUNTERS_PUT" | "COUNTERS_REMOVED"
            ) || kind == "ACTIVATED" && event["filters"]["lifePaid"] == true)
                || event["batch"] == "ONE_OR_MORE"
                    && event["filters"]["perRecipient"] != true
                    && event["batchBy"] != "PLAYER"
            {
                return None;
            }
            event["bind"]["amount"] = json!("$eventAmount");
        }
    }
    if player {
        if kind == "DAMAGE_DEALT"
            && (head.contains("to one or more players")
                || head.contains("to one or more opponents"))
        {
            return None;
        }
        let actor = head.split_once(' ')?.1;
        let attacking = kind == "ATTACKS" && event["batchBy"] == "ATTACKING_PLAYER";
        if body.contains("that attacking player") && !attacking {
            return None;
        }
        let attacked = matches!(kind.as_str(), "ATTACKS" | "ATTACKS_ALONE")
            && !attacking
            && (event["filters"]["defender"]["ref"] == "EACH_OPPONENT"
                || (!opponent && event["filters"]["defender"]["pred"] == "IS_PLAYER"));
        let caused = kind == "DISCARDED" && event["filters"].get("causedBy").is_some();
        let by_opponent =
            kind == "BECAME_TARGET" && event["filters"]["byController"]["ref"] == "EACH_OPPONENT";
        let under_opponent = matches!(
            kind.as_str(),
            "ENTERS" | "DIES" | "LEAVES_BATTLEFIELD" | "DESTROYED" | "SACRIFICED"
        ) && (head.contains(" an opponent controls ")
            || head.ends_with(" under an opponent's control"))
            && event["batch"] != "ONE_OR_MORE";
        let attachment_player = kind == "ATTACHED"
            && (head.ends_with(" attached to an opponent")
                || !opponent && head.ends_with(" attached to a player"));
        if kind != "DAMAGE_DEALT"
            && !attachment_player
            && !attacked
            && !caused
            && !by_opponent
            && !under_opponent
            && !(actor.starts_with("an opponent ")
                || !opponent
                    && (actor.starts_with("a player ") || actor.starts_with("enchanted player ")))
        {
            return None;
        }
        if opponent
            && kind == "DAMAGE_DEALT"
            && !head.ends_with(" to an opponent")
            && !head.ends_with(" to one of your opponents")
            && !actor.starts_with("an opponent is dealt ")
        {
            return None;
        }
        let field = match kind.as_str() {
            _ if caused => "causedBy",
            _ if attacking => "attackingPlayer",
            _ if attacked => "defender",
            _ if attachment_player => "recipient",
            _ if by_opponent => "byController",
            "COUNTERS_PUT" | "COUNTERS_REMOVED" if event["filters"].get("byPlayer").is_some() => {
                "byPlayer"
            }
            "COUNTERS_PUT" if actor.contains(" gets one or more ") => "player",
            _ if under_opponent => "eventController",
            "DAMAGE_DEALT"
                if event["filters"]["recipient"]["pred"] == "IS_PLAYER"
                    || event["filters"]["recipient"]["ref"] == "EACH_OPPONENT" =>
            {
                "recipient"
            }
            "EXERTED"
            | "STICKER_PLACED"
            | "CRIME_COMMITTED"
            | "CARD_PLAYED"
            | "PROLIFERATED"
            | "SEARCHED_LIBRARY"
            | "SHUFFLED"
            | "DUNGEON_COMPLETED"
            | "MANA_EXPENDED"
            | "CAST"
            | "COPIED"
            | "LIFE_GAINED"
            | "LIFE_LOST"
            | "DRAWN"
            | "DISCARDED"
            | "CYCLED"
            | "SACRIFICED"
            | "MILLED"
            | "SOUGHT"
            | "CONJURED"
            | "TOKEN_CREATED"
            | "SCRY"
            | "SURVEIL"
            | "FLIPPED_COIN"
            | "ROLLED_DIE"
            | "SPECIAL_ACTION_TAKEN"
            | "ACTIVATED" => "player",
            _ => return None,
        };
        event["bind"][field] = json!("$eventPlayer");
    }
    if object {
        if body.contains(" with lesser mana value") && !matches!(kind.as_str(), "CAST" | "COPIED") {
            return None;
        }
        let field = object_field(event, &kind, head, body)?;
        if field == "objectAfter"
            && matches!(
                kind.as_str(),
                "DIES" | "SACRIFICED" | "LEAVES_BATTLEFIELD" | "DESTROYED" | "RETURNED_TO_HAND"
            )
        {
            departing_references(envelope, !body.contains("that card"));
            let before = reads(envelope, "var", "$departedSubject");
            let after = reads(envelope, "var", "$triggerSubject");
            let bindings = &mut envelope["trigger"]["event"]["bind"];
            let shared = before && bindings["object"] == "$eventConditionSubject";
            if before && !shared {
                bindings["object"] = json!("$departedSubject");
            }
            if after {
                bindings[field] = json!("$triggerSubject");
            }
            if shared {
                rename_departed(envelope);
            }
        } else {
            event["bind"][field] = json!("$triggerSubject");
        }
    }
    if player {
        for (field, value) in envelope.as_object_mut()? {
            if field != "trigger" {
                bind_player(value, "THAT_PLAYER", "$eventPlayer");
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::semantic::{Core, Rule};
    use super::*;
    use pest::Parser;

    fn triggered(line: &str) -> Option<Value> {
        let mut ability = json!({"abilityId":"sample","effect":[]});
        let trigger = Core::parse(Rule::trigger, line).ok()?.next()?;
        if trigger.as_str() != line {
            return None;
        }
        apply(trigger, &mut ability)?;
        serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(ability.clone()).ok()?;
        Some(ability)
    }

    // REQ-ING-009. A future entrant must be the specific spell.
    #[test]
    fn req_ing_009_entry_marks_lock_the_cast_spell() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        let parse = |s| {
            super::super::semantic::compile(vocab, "test", (0, 1), None, s, (None, None))
                .and_then(|a| serde_json::to_value(a).ok())
        };
        let trigger = parse("whenever you cast a creature spell, that creature enters tapped and with two additional +1/+1 counters, reach counter, and haste counter on it.").unwrap();
        assert_eq!(
            trigger["trigger"]["event"]["bind"]["object"],
            "$enteringSpell"
        );
        let part = &trigger["effect"][0]["effects"][0];
        assert_eq!(part["affected"]["var"], "$enteringSpell");
        let ops = &part["modification"]["ability"]["replaceWith"];
        assert_eq!(ops[0]["set"]["tapped"], true);
        assert_eq!(ops[1]["set"]["counterCount"], 2);
        assert_eq!(ops[2]["set"]["counterKind"], "reach");
        assert_eq!(ops[3]["set"]["counterKind"], "haste");
        for invalid in [
            "whenever you cast a spell, that creature enters tapped.",
            "whenever a creature enters, that creature enters tapped.",
            "whenever you cast an instant spell, it enters with a charge counter on it.",
            "whenever you cast a creature spell, it enters tapped and with unknown.",
        ] {
            assert!(parse(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn req_ing_009_named_alternative_requires_the_entering_spell() {
        for name in [
            "prowl",
            "surge",
            "spectacle",
            "freerunning",
            "madness",
            "emerge",
            "mayhem",
            "sneak",
        ] {
            let line = format!("when ~ enters, if its {name} cost was paid, ");
            let node = triggered(&line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(
                node["interveningIf"]["lhs"]["MEMORY"],
                format!("costPaid.{name}")
            );
        }
        for line in [
            "when another creature enters, if its prowl cost was paid, ",
            "when ~ enters, if its additional cost was paid, ",
            "at the beginning of your upkeep, if its surge cost was paid, ",
        ] {
            assert!(triggered(line).is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_009_plural_counterparts_and_detection_gates() {
        for verb in [
            "blocks one or more blue creatures",
            "becomes blocked by one or more elves",
        ] {
            let event = triggered(&format!("whenever ~ {verb}, ")).unwrap();
            assert_eq!(event["trigger"]["event"]["batch"], "ONE_OR_MORE");
            assert!(event["trigger"]["event"]["filters"]["by"].is_object());
        }
        let one = triggered("whenever ~ blocks a blue creature, ").unwrap();
        assert_ne!(one["trigger"]["event"]["batch"], "ONE_OR_MORE");
        let gate = triggered(
            "whenever ~ attacks while creatures you control have total power 7 or greater, ",
        )
        .unwrap();
        assert!(gate["trigger"]["event"]["filters"]["sourceCheck"].is_object());
        assert!(gate["interveningIf"].is_null());
        assert!(triggered("whenever a creature blocks one or more blue creatures, ").is_none());
    }

    #[test]
    fn req_ing_009_once_per_accepted_action() {
        use super::super::tests::{reject, snapshot};
        for (body, branch) in [
            ("you may draw a card", "body"),
            ("you may pay {2}. if you do, draw a card", "ifPaid"),
        ] {
            let card = snapshot(&format!(
                "Whenever a creature enters, {body}. Do this only once each turn."
            ));
            let key = card["interveningIf"]["lhs"]["MEMORY"].as_str().unwrap();
            assert!(key.starts_with("turn.accepted."));
            assert_eq!(card["effect"][0][branch][0]["key"], key);
            assert_eq!(card["effect"][0][branch][1]["op"], "DRAW");
            assert!(card.get("limit").is_none());
        }
        let card = snapshot(
            "Whenever a creature enters, you may draw a card. This ability triggers only once each turn.",
        );
        assert_eq!(card["limit"]["perTurn"], 1);
        reject(&[
            "Whenever a creature enters, draw a card. Do this only once each turn.",
            "You may draw a card. Do this only once each turn.",
        ]);
    }

    #[test]
    fn req_ing_009_haunt_requires_one_keyword_instance() {
        use super::super::tests::{reject, snapshot};
        let keyword = snapshot(
            "Haunt\nWhen Synthetic Probe enters or the creature it haunts dies, draw two cards.",
        );
        assert_eq!(keyword["linkIds"], json!([HAUNT_LINK]));
        let event = triggered("when the creature ~ haunts dies, ").unwrap();
        assert_eq!(event["functionsIn"], json!(["EXILE"]));
        assert_eq!(
            event["trigger"]["event"]["subject"],
            json!({"ref":"LINKED","linkId":HAUNT_LINK})
        );
        reject(&[
            "When the creature Synthetic Probe haunts dies, draw two cards.",
            "When the creature Synthetic Probe haunts dies, draw two cards.\nHaunt\nHaunt",
            "When Synthetic Probe enters or the creature it haunts dies, draw two cards and unparsed.\nHaunt",
        ]);
    }

    #[test]
    fn req_ing_009_control_comparisons_exclusions_and_shared_colors() {
        let check = |condition: &str| {
            let line = format!("at the beginning of your end step, if {condition}, ");
            triggered(&line).unwrap_or_else(|| panic!("{line}"))["interveningIf"].clone()
        };
        assert_eq!(check("you control exactly one creature")["cmp"], "EQ");
        let team = check("your team controls another warrior");
        assert!(team.to_string().contains("YOUR_TEAM"));
        assert!(team.to_string().contains("SELF"));
        assert_eq!(
            check("your team controls three or more artifacts")["rhs"]["LITERAL"],
            3
        );
        assert_eq!(
            check("you have more cards in hand than each opponent")["rhs"]["MEMORY"],
            "opponent.maxHand"
        );
        assert_eq!(
            check("you control fewer lands than an opponent")["lhs"]["MEMORY"],
            "opponent.maxLands"
        );
        assert_eq!(
            check("you control more creatures than each opponent")["rhs"]["MEMORY"],
            "opponent.maxCreatures"
        );
        assert_eq!(
            check("you control at least two other mountains")["cmp"],
            "GE"
        );
        assert_eq!(check("you control fewer than four artifacts")["cmp"], "LT");
        assert_eq!(
            check("you control a red or green permanent")["pred"],
            "CONTROLS"
        );
        assert_eq!(
            check("your opponents control no creatures")["condition"]["player"]["ref"],
            "EACH_OPPONENT"
        );
        assert_eq!(
            check("you control no elves other than ~"),
            check("you control no other elves")
        );
        let different = check("you control three or more elves with different names");
        assert_eq!(different["lhs"]["DISTINCT"]["attr"], "NAME");
        assert!(different.to_string().contains("Elf"));
        assert!(
            triggered("when ~ enters, if an opponent controls exactly two creatures, ").is_none()
        );
    }

    #[test]
    fn req_ing_009_detection_time_source_checks() {
        let expect = triggered(
            "whenever another creature you control enters while ~ has a -1/-1 counter on it, ",
        )
        .unwrap();
        assert_eq!(
            expect["trigger"]["event"]["filters"]["sourceCheck"]["kind"],
            "-1/-1"
        );
        assert!(expect.get("interveningIf").is_none());
        let batch=triggered("whenever one or more artifact and/or creature cards leave your graveyard during your turn, ").unwrap();
        let event = &batch["trigger"]["event"];
        assert_eq!(event["batch"], "ONE_OR_MORE");
        assert!(event["subject"].to_string().contains("OR"));
        assert_eq!(event["filters"]["duringControllerTurn"], true);
        let paired = triggered(
            "whenever one or more artifacts and/or creatures you control enter while ~ is tapped, ",
        )
        .unwrap();
        assert_eq!(
            paired["trigger"]["event"]["filters"]["sourceCheck"]["pred"],
            "TAPPED"
        );
        assert!(
            triggered("whenever a creature enters while ~ had three counters on it, ").is_none()
        );
    }

    #[test]
    fn req_ing_009_chosen_and_timing_subject_scope() {
        for line in [
            "whenever a land enters during your turn, ",
            "whenever an opponent draws a card during your turn, ",
            "whenever an opponent casts a blue spell during your turn, ",
        ] {
            assert_eq!(
                triggered(line).unwrap_or_else(|| panic!("{line}"))["trigger"]["event"]["filters"]
                    ["duringControllerTurn"],
                true
            );
        }
        for line in [
            "whenever your leader enters, ",
            "whenever you attack with your leader, ",
            "when you cast your leader, ",
        ] {
            let event = triggered(line).unwrap_or_else(|| panic!("{line}"));
            assert!(event.to_string().contains("LEADER"));
            assert!(event.to_string().contains("OWNED_BY"));
        }
        assert!(triggered("at the beginning of your upkeep during your turn, ").is_none());
    }

    #[test]
    fn req_ing_009_event_controller_is_the_explicit_opponent() {
        let compile = |line: &str| {
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().ok()?;
            let node = super::super::semantic::compile(
                vocab,
                "trigger",
                (0, 1),
                None,
                line,
                (None, None),
            )?;
            serde_json::to_value(node).ok()
        };
        for (head, key) in [
            (
                "whenever a creature an opponent controls dies",
                "eventController",
            ),
            (
                "whenever a land enters under an opponent's control",
                "eventController",
            ),
            (
                "whenever ~ becomes the target of a spell or ability an opponent controls",
                "byController",
            ),
        ] {
            let line = format!("{head}, that player loses 1 life.");
            let node = compile(&line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(node["trigger"]["event"]["bind"][key], "$eventPlayer");
        }
        assert!(compile("whenever a land enters, that player loses 1 life.").is_none());
        assert!(
            compile(
                "whenever one or more lands an opponent controls enter, that opponent loses 1 life."
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_attack_count_tests_the_filtered_declaration() {
        for (group, word) in [
            ("elves", "Elf"),
            ("non-elf creatures", "NOT"),
            ("creatures with power 2 or less", "POWER"),
            ("legendary creatures", "Legendary"),
        ] {
            let line = format!("whenever you attack with one or more {group}, ");
            let node = triggered(&line).unwrap_or_else(|| panic!("{line}"));
            let event = &node["trigger"]["event"];
            assert_eq!(event["filters"]["minEvents"], 1);
            assert_eq!(event["batch"], "ONE_OR_MORE");
            assert!(event.get("batchBy").is_none());
            assert!(event["subject"].to_string().contains(word));
        }
        assert!(triggered("whenever you attack with two or more imaginarythings, ").is_none());
    }

    #[test]
    fn req_ing_009_typed_plays_and_creation_match_the_original_actor() {
        for (line, key) in [
            ("whenever you play a legendary land, ", "kind"),
            (
                "whenever you cast an instant spell with mana value 2 or greater from your hand, ",
                "fromCasterHand",
            ),
            (
                "whenever you cast a creature spell that has an adventure, ",
                "hasAdventure",
            ),
            (
                "whenever an opponent creates one or more creature tokens, ",
                "player",
            ),
        ] {
            let a = triggered(line).unwrap_or_else(|| panic!("{line}"));
            let e = &a["trigger"]["event"];
            assert!(!e["subject"].is_null());
            assert!(!e["filters"][key].is_null());
            if key == "player" {
                assert_eq!(e["batch"], "ONE_OR_MORE");
                assert_eq!(e["filters"][key]["ref"], "EACH_OPPONENT");
            }
        }
        assert!(
            triggered("whenever you cast a creature spell that has an unknown feature, ").is_none()
        );
        assert!(triggered("whenever you play a nonland, ").is_none());
        let first =
            triggered("whenever you create one or more tokens for the first time each turn, ")
                .unwrap();
        assert_eq!(
            first["trigger"]["event"]["filters"]["firstCreationThisTurn"],
            true
        );
        assert!(
            triggered(
                "whenever you create one or more creature tokens for the first time each turn, "
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_009_discard_cause_keeps_the_causal_actor() {
        let line = "when a spell or ability an opponent controls causes you to discard ~, ";
        let ast = triggered(line).unwrap();
        assert_eq!(ast["trigger"]["event"]["subject"]["ref"], "SELF");
        assert_eq!(
            ast["trigger"]["event"]["filters"]["causedBy"]["ref"],
            "EACH_OPPONENT"
        );
        assert_eq!(ast["functionsIn"], json!(["GRAVEYARD", "EXILE"]));
        let permanent = triggered(&line.replace("discard ~", "discard a card")).unwrap();
        assert_eq!(
            permanent["trigger"]["event"]["subject"]["ref"],
            "CONTROLLER"
        );
        assert!(triggered(&line.replace("opponent", "unknown actor")).is_none());
    }

    #[test]
    fn req_ing_009_first_exclusions_are_scoped() {
        let draw=triggered("whenever a player draws a card except the first one they draw in each of their draw steps, ").unwrap();
        assert_eq!(draw["trigger"]["event"]["filters"]["exceptFirstDraw"], true);
        let cast = triggered(
            "whenever an opponent casts a spell other than their first spell each turn, ",
        )
        .unwrap();
        assert_eq!(cast["trigger"]["event"]["filters"]["exceptFirstCast"], true);
        assert!(
            triggered("whenever you cast a spell other than their first spell each turn, ")
                .is_none()
        );
    }

    #[test]
    fn req_ing_009_library_actor_and_main_phases() {
        let search = triggered("whenever an opponent searches their library, ").unwrap();
        let e = &search["trigger"]["event"];
        assert_eq!(e["kind"], "SEARCHED_LIBRARY");
        assert_eq!(e["filters"]["ownLibrary"], true);
        assert_eq!(e["subject"]["ref"], "EACH_OPPONENT");
        let any = triggered("whenever you search a library, ").unwrap();
        assert!(
            any["trigger"]["event"]["filters"]
                .get("ownLibrary")
                .is_none()
        );
        let shuffled = triggered("whenever a player shuffles their library, ").unwrap();
        assert_eq!(shuffled["trigger"]["event"]["kind"], "SHUFFLED");
        assert!(triggered("whenever an opponent shuffles your library, ").is_none());
        let heads = disjoint_heads("at the beginning of each of your main phases").unwrap();
        for (head, step) in heads.into_iter().zip(["PRECOMBAT_MAIN", "POSTCOMBAT_MAIN"]) {
            let t = triggered(&format!("{head}, ")).unwrap();
            assert_eq!(t["trigger"]["step"], step);
        }
    }

    #[test]
    fn req_ing_009_completed_player_actions_and_played_cards() {
        for (line, name) in [
            ("whenever you complete a dungeon, ", "DUNGEON_COMPLETED"),
            ("whenever an opponent proliferates, ", "PROLIFERATED"),
            ("whenever you play a card from exile, ", "CARD_PLAYED"),
            (
                "whenever you play a land from exile, ",
                "SPECIAL_ACTION_TAKEN",
            ),
        ] {
            let a = triggered(line).unwrap_or_else(|| panic!("{line}"));
            let event = &a["trigger"]["event"];
            assert_eq!(event["kind"], name);
            if line.contains("from exile") {
                assert_eq!(event["filters"]["from"], "EXILE");
            }
        }
        assert!(triggered("whenever you play a card from an opponent's hand, ").is_none());
    }

    #[test]
    fn req_ing_009_tapping_for_mana_is_a_specific_activation() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        let parse = |s: &str| {
            super::super::semantic::compile(vocab, "test", (0, 1), None, s, (None, None))
                .and_then(|a| serde_json::to_value(a).ok())
        };
        for noun in ["a land", "an artifact", "an island", "a nonbasic land"] {
            let a = parse(&format!(
                "whenever a player taps {noun} for mana, that player loses 1 life."
            ))
            .unwrap_or_else(|| panic!("{noun}"));
            let e = &a["trigger"]["event"];
            assert_eq!(e["kind"], "ACTIVATED");
            assert_eq!(e["bind"]["player"], "$eventPlayer");
            assert_eq!(e["filters"]["tappedForMana"], true);
            assert!(e["subject"].get("zones").is_none());
        }
        let a = triggered("whenever an opponent taps a land for mana, ").unwrap();
        assert_eq!(
            a["trigger"]["event"]["filters"]["player"]["ref"],
            "EACH_OPPONENT"
        );
        assert!(triggered("whenever you tap ~ for mana, ").is_some());
        assert!(triggered("whenever you tap a land for mana of any color, ").is_none());
        assert!(triggered("whenever you tap a land, ").is_none());
    }

    #[test]
    fn req_ing_009_attachment_events_damage_uses_the_correct_recipient() {
        for phrase in [
            "you're dealt damage",
            "you are dealt damage",
            "you're dealt combat damage",
        ] {
            let t = triggered(&format!("whenever {phrase}, ")).unwrap();
            let event = &t["trigger"]["event"];
            assert_eq!(event["filters"]["recipient"]["ref"], "CONTROLLER");
            assert_eq!(event["filters"]["perRecipient"], true);
        }
        let t = triggered("whenever ~ or equipped creature attacks, ").unwrap();
        let subject = &t["trigger"]["event"]["subject"];
        assert_eq!(subject["op"], "OR");
        assert_eq!(subject["conditions"][1]["ref"], "EQUIPPED");
        assert!(triggered("when an opponent're dealt damage, ").is_none());
    }

    #[test]
    fn req_ing_009_attachment_events_bind_the_new_host() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        let parse = |s| {
            super::super::semantic::compile(vocab, "test", (0, 1), None, s, (None, None))
                .and_then(|a| serde_json::to_value(a).ok())
        };
        for text in [
            "whenever ~ becomes attached to a creature, tap that creature.",
            "whenever an aura you control becomes attached to a creature you control, untap that creature.",
            "whenever ~ becomes attached to a creature you don't control, tap it.",
        ] {
            let ability = parse(text).unwrap_or_else(|| panic!("{text}"));
            let event = &ability["trigger"]["event"];
            assert_eq!(event["kind"], "ATTACHED");
            assert_eq!(event["filters"]["permanentHost"], true);
            assert_eq!(event["bind"]["recipient"], "$triggerSubject");
        }
        let a = triggered("whenever an aura becomes attached to ~, ").unwrap();
        assert_eq!(a["trigger"]["event"]["filters"]["recipient"]["ref"], "SELF");
        let a = parse("whenever ~ becomes attached to an opponent, that opponent loses 1 life.")
            .unwrap();
        assert_eq!(a["trigger"]["event"]["bind"]["recipient"], "$eventPlayer");
        assert!(parse("whenever ~ becomes attached to a player, tap that creature.").is_none());
        assert!(parse("whenever ~ becomes attached to a land, tap that creature.").is_none());
        assert!(
            parse("whenever ~ becomes attached to a creature, that player draws a card.").is_none()
        );
    }

    #[test]
    fn req_ing_009_announced_targets_keep_target_and_source_separate() {
        assert!(triggered("whenever you cast a spell that targets a single creature, ").is_none());
        assert!(
            triggered(
                "whenever you cast a spell that targets only a single creature you control, "
            )
            .is_some()
        );
        for (header, field) in [
            ("whenever you activate a boast ability, ", "boast"),
            (
                "whenever an opponent activates an exhaust ability, ",
                "exhaust",
            ),
            (
                "whenever you cast a creature spell that targets only ~, ",
                "onlyTarget",
            ),
            (
                "whenever you activate an ability that targets a creature you control, ",
                "announcedTarget",
            ),
            (
                "whenever an opponent casts a spell that targets you or a permanent you control, ",
                "announcedTarget",
            ),
            (
                "whenever you cast a spell that targets a creature you don't control, ",
                "announcedTarget",
            ),
        ] {
            let a = triggered(header).unwrap_or_else(|| panic!("{header}"));
            assert!(
                a["trigger"]["event"]["filters"].get(field).is_some(),
                "{header}: {a}"
            );
        }
        assert!(triggered("whenever you cast a spell that targets only ~ and a land, ").is_none());
    }

    #[test]
    fn req_ing_006_trigger_templates() {
        for (line, kind) in [
            (
                "whenever a creature dealt damage by ~ this turn dies, ",
                "DIES",
            ),
            ("whenever you cycle or discard a card, ", "DISCARDED"),
            (
                "when ~ enters, if you haven't cast a spell from your hand this turn, ",
                "ENTERS",
            ),
            ("when ~ enters, if there is no monarch, ", "ENTERS"),
            (
                "when ~ enters, if an opponent has three or more poison counters, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if you control a forest or there is a forest card in your graveyard, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if no creatures are on the battlefield, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if you have fewer than two cards in hand, ",
                "ENTERS",
            ),
            (
                "whenever you attack while creatures you control have total power 4 or greater, ",
                "ATTACKS",
            ),
            (
                "when ~ enters, if a nonland permanent left the battlefield this turn or a spell was warped this turn, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if a card left your graveyard this turn, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if a creature died under your control this turn, ",
                "ENTERS",
            ),
            ("when ~ enters, if you have the city's blessing, ", "ENTERS"),
            ("when ~ enters, if you have an enduring story, ", "ENTERS"),
            (
                "when ~ enters, if you gained or lost life this turn, ",
                "ENTERS",
            ),
            (
                "whenever you gain life for the first time each turn, ",
                "LIFE_GAINED",
            ),
            (
                "whenever a creature attacks you or a luminary you control, ",
                "ATTACKS",
            ),
            ("when enchanted land becomes tapped, ", "TAPPED"),
            ("when ~ enters from a graveyard, ", "ENTERS"),
            ("when ~ enters untapped, ", "ENTERS"),
            ("when ~ transforms into ~, ", "TRANSFORMED"),
            (
                "when a creature is put into your graveyard from the battlefield, ",
                "DIES",
            ),
            (
                "whenever ~ deals combat damage to a player or battle, ",
                "DAMAGE_DEALT",
            ),
            (
                "when ~ enters, if three or more creatures died this turn, ",
                "ENTERS",
            ),
            ("when ~ exploits a creature, ", "SACRIFICED"),
            ("when ~ enters, if tribute wasn't paid, ", "ENTERS"),
            (
                "whenever you cast a spell with mana value 4 or greater, ",
                "CAST",
            ),
            (
                "whenever you cast a creature spell with power 3 or less, ",
                "CAST",
            ),
            (
                "when ~ enters, if at least four mana was spent to cast it, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if red mana was spent to cast it, ",
                "ENTERS",
            ),
            (
                "when ~ enters, if creatures you control have total power 8 or greater, ",
                "ENTERS",
            ),
            ("when ~ dies, if it had counters on it, ", "DIES"),
            ("whenever you attack, ", "ATTACKS"),
            (
                "whenever ~ attacks while you control a creature with power 4 or greater, ",
                "ATTACKS",
            ),
            (
                "whenever ~ blocks a creature with flying, ",
                "BECOMES_BLOCKED",
            ),
            (
                "whenever ~ becomes blocked by a creature without flying, ",
                "BECOMES_BLOCKED",
            ),
            ("whenever you cast a kicked spell, ", "CAST"),
            ("whenever you cast a spell using teamwork, ", "CAST"),
            (
                "when the last time counter is removed from ~ while it's exiled, ",
                "COUNTERS_REMOVED",
            ),
            (
                "whenever you attack with three or more creatures, ",
                "ATTACKS",
            ),
            (
                "whenever you cast a spell during an opponent's turn, ",
                "CAST",
            ),
            (
                "whenever you cast your first spell during each opponent's turn, ",
                "CAST",
            ),
            ("whenever you cast an instant spell you don't own, ", "CAST"),
            (
                "whenever an artifact is put into a graveyard from the battlefield, ",
                "DIES",
            ),
            ("whenever you face a dilemma, ", "FACED_DILEMMA"),
            ("whenever you commit a crime, ", "CRIME_COMMITTED"),
            ("whenever you expend 4, ", "MANA_EXPENDED"),
            ("whenever ~ mutates, ", "MUTATED"),
            ("whenever ~ attacks while saddled, ", "ATTACKS"),
            (
                "whenever ~ and at least two other creatures attack, ",
                "ATTACKS",
            ),
            ("whenever enchanted player casts a spell, ", "CAST"),
            ("whenever chaos ensues, ", "CHAOS_ENSUES"),
            ("whenever you crank ~, ", "DESIGNATION_GAINED"),
            ("when you set ~ in motion, ", "DESIGNATION_GAINED"),
            ("when you encounter ~, ", "DESIGNATION_GAINED"),
            ("when you travel to ~, ", "TRAVELED"),
            ("whenever a creature explores, ", "EXPLORE"),
            ("whenever ~ blocks a creature, ", "BECOMES_BLOCKED"),
            (
                "whenever ~ becomes blocked by a creature, ",
                "BECOMES_BLOCKED",
            ),
            (
                "whenever you cast a spell that targets a creature, ",
                "CAST",
            ),
            ("whenever ~ or another creature dies, ", "DIES"),
            ("whenever you discard a nonland card, ", "DISCARDED"),
            (
                "whenever one or more creature cards leave your graveyard, ",
                "LEAVES_GRAVEYARD",
            ),
            (
                "whenever a card is put into your graveyard from your library, ",
                "PUT_INTO_GRAVEYARD",
            ),
            (
                "when ~ is put into a graveyard from anywhere, ",
                "PUT_INTO_GRAVEYARD",
            ),
            ("when ~ is turned face up, ", "TURNED_FACE_UP"),
            (
                "whenever equipped creature deals damage to an opponent, ",
                "DAMAGE_DEALT",
            ),
            ("when enchanted creature dies, ", "DIES"),
            ("whenever you sacrifice another creature, ", "SACRIFICED"),
            ("whenever ~ becomes blocked, ", "BECOMES_BLOCKED"),
            ("whenever ~ is dealt damage, ", "DAMAGE_DEALT"),
            (
                "whenever an opponent is dealt noncombat damage, ",
                "DAMAGE_DEALT",
            ),
            ("whenever you are dealt damage, ", "DAMAGE_DEALT"),
            (
                "whenever you cast a spell that targets a creature you control, ",
                "CAST",
            ),
            (
                "whenever you lose life for the first time each turn, ",
                "LIFE_LOST",
            ),
            (
                "when a creature is put into an opponent's graveyard from the battlefield, ",
                "DIES",
            ),
            ("whenever you exert another creature, ", "EXERTED"),
            (
                "whenever a player discards one or more cards, ",
                "DISCARDED",
            ),
            (
                "whenever one or more +1/+1 counters are put on ~, ",
                "COUNTERS_PUT",
            ),
            ("when you cycle ~, ", "CYCLED"),
            ("whenever you surveil, ", "SURVEIL"),
        ] {
            let ability = triggered(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(ability["trigger"]["event"]["kind"], kind);
        }
        let step = triggered("at the beginning of the upkeep of enchanted creature's controller, ")
            .unwrap();
        assert_eq!(
            step["trigger"]["whose"],
            json!({"ref":"CONTROLLER_OF","of":{"ref":"ENCHANTED"}})
        );
        let step = triggered("at the beginning of each of your postcombat main phases, ").unwrap();
        assert_eq!(step["trigger"]["step"], "POSTCOMBAT_MAIN");
        for condition in [
            "you control three or more creatures",
            "you control another artifact",
            "you have no cards in hand",
            "you have max speed",
            "a permanent left the battlefield under your control this turn",
            "you descended this turn",
            "you have the initiative",
            "you control three or more creatures with different powers",
            "you have a full party",
            "~ has three or more +1/+1 counters on it",
            "there are two or more time counters on ~",
            "~ has no counters on it",
            "you're the monarch",
            "you control your leader",
            "an opponent controls more lands than you",
            "you have 4 or less life",
            "you don't control a land",
            "an opponent controls a land",
            "~ was cast",
            "~ was cast from a graveyard",
            "~ was cast from anywhere other than your hand",
            "~ is an enchantment",
            "~ has no +1/+1 counters on it",
            "you gained life this turn",
            "you attacked this turn",
            "you didn't attack this turn",
            "no spells were cast last turn",
            "a player cast two or more spells last turn",
            "you gained 3 or more life this turn",
            "you've cast a noncreature spell this turn",
            "an opponent lost life this turn",
            "a creature died this turn",
            "you drew two or more cards this turn",
            "you control no other creatures",
            "there are three or more creature cards in your graveyard",
            "there are four or more card types among cards in your graveyard",
            "it's your turn",
            "it isn't your turn",
            "you control a forest and a swamp",
            "you control a creature and you have fewer than four cards in hand",
            "your library has no cards in it",
            "your hand is empty",
            "there is a land card in your graveyard",
            "you have more than three artifact cards in your graveyard",
            "five or more cards are in your graveyard",
            "you cast two or more noncreature spells this turn",
            "you haven't cast a creature spell this turn",
            "three or more nontoken creatures died under your control this turn",
            "you have at least 15 life",
            "an opponent has seven or more cards in their graveyard",
            "an opponent has more than four cards in hand",
            "an opponent has more life than you",
            "a player has 2 or less life",
            "you have three or more opponents",
            "an opponent has 10 or more life",
            "an opponent has 9 or less life",
        ] {
            let line = format!("at the beginning of your first main phase, if {condition}, ");
            let ability = triggered(&line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(ability["trigger"]["step"], "PRECOMBAT_MAIN");
            assert!(!ability["interveningIf"].is_null());
        }
        assert_eq!(
            triggered("whenever ~ attacks, if it's your turn, ").unwrap()["interveningIf"],
            json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.controllerActive"},"rhs":{"LITERAL":1}})
        );
        assert_eq!(
            triggered("when ~ enters, if it was kicked, ").unwrap()["interveningIf"]["lhs"]["MEMORY"],
            "costPaid.kicker"
        );
        assert!(triggered("when another creature enters, if it was kicked, ").is_none());
        let linked = triggered("when ~ enters, if it was kicked with its {3}{g} kicker, ").unwrap();
        assert_eq!(
            linked["interveningIf"]["lhs"]["MEMORY"],
            "costPaid.kicker.{3}{G}"
        );
        let twice = triggered("when ~ enters, if it was kicked twice, ").unwrap();
        assert_eq!(twice["interveningIf"]["cmp"], "EQ");
        assert_eq!(twice["interveningIf"]["rhs"]["LITERAL"], 2);
        assert!(
            triggered("when another creature enters, if it was kicked with its {r} kicker, ")
                .is_none()
        );
        assert!(triggered("when ~ enters, if it was kicked with its {q} kicker, ").is_none());
        let state = triggered("when you control no islands, ").unwrap();
        assert_eq!(state["trigger"]["mode"], "STATE");
        let yard =
            triggered("at the beginning of your upkeep, if ~ is in your graveyard, ").unwrap();
        assert_eq!(yard["functionsIn"], json!(["GRAVEYARD"]));
        assert_eq!(
            triggered("when ~ leaves the battlefield, if it was a creature, ").unwrap()["interveningIf"]
                ["pred"],
            "IS_CREATURE"
        );
        for phrase in ["a warrior", "attacking", "tapped"] {
            let a = triggered(&format!(
                "when equipped creature dies, if it was {phrase}, "
            ))
            .unwrap();
            assert_eq!(
                a["trigger"]["event"]["bind"]["object"],
                "$eventConditionSubject"
            );
        }
        let departure = triggered("when a land dies, if it was a creature, ").unwrap();
        assert_eq!(
            departure["trigger"]["event"]["bind"]["object"],
            "$eventConditionSubject"
        );
        assert!(triggered("when one or more lands die, if it was a creature, ").is_none());
        let scheme = triggered("when you set ~ in motion, ").unwrap();
        assert!(scheme.get("functionsIn").is_none());
        assert_eq!(
            scheme["trigger"]["event"]["filters"]["variant"],
            "SCHEME_SET"
        );
        let cast = triggered("when ~ enters, if you cast it from your hand, ").unwrap();
        assert_eq!(cast["trigger"]["event"]["filters"]["fromCasterHand"], true);
        assert_eq!(cast["interveningIf"]["pred"], "WAS_CAST");
        assert!(triggered("when ~ attacks, if you cast it, ").is_none());
        let negative = triggered("when ~ enters, if you didn't cast it from your hand, ").unwrap();
        assert_eq!(
            negative["trigger"]["event"]["filters"]["castByYouFromHand"],
            false
        );
        assert!(negative.get("interveningIf").is_none());
        let grave = triggered("when ~ enters, if you cast it from your graveyard, ").unwrap();
        assert_eq!(
            grave["trigger"]["event"]["filters"]["fromCasterGraveyard"],
            true
        );
        assert!(triggered("when another creature enters, if you didn't cast it, ").is_none());
        let death = triggered("when a creature dies, if it had a counter on it, ").unwrap();
        assert_eq!(death["interveningIf"]["lhs"]["MEMORY"], "source.counters");
        let typed = triggered("when a creature dies, if that creature was a zombie, ").unwrap();
        assert_eq!(
            typed["trigger"]["event"]["bind"]["object"],
            "$eventConditionSubject"
        );
        assert!(triggered("when an artifact dies, if that creature was a zombie, ").is_none());
        let entered =
            triggered("whenever a creature attacks, if that creature entered this turn, ").unwrap();
        assert_eq!(entered["interveningIf"]["pred"], "ENTERED_THIS_TURN");
        assert_eq!(
            entered["trigger"]["event"]["bind"]["objectAfter"],
            "$eventConditionSubject"
        );
        let not_cast = triggered("when ~ enters, if it wasn't cast from your hand, ").unwrap();
        assert_eq!(not_cast["interveningIf"]["op"], "NOT");
        assert_eq!(
            not_cast["interveningIf"]["condition"]["lhs"]["MEMORY"],
            "source.castFromHand"
        );
        assert!(triggered("when ~ dies, if it had no -1/-1 counters on it, ").is_some());
        let counters =
            triggered("when a creature dies, if it had no -1/-1 counters on it, ").unwrap();
        assert_eq!(
            counters["trigger"]["event"]["bind"]["object"],
            "$eventConditionSubject"
        );
        assert!(triggered("when one or more creatures die, if it had counters on it, ").is_none());
        assert!(triggered("whenever ~ attacks, if unknown, ").is_none());
        assert_eq!(
            triggered("whenever you cast a spell from exile, ").unwrap()["trigger"]["event"]["filters"]
                ["from"],
            "EXILE"
        );
        assert_eq!(
            triggered("whenever you cast an instant spell from anywhere other than your hand, ")
                .unwrap()["trigger"]["event"]["filters"]["fromCasterHand"],
            false
        );
        assert!(triggered("whenever an opponent casts a spell from your hand, ").is_none());
        assert!(triggered("whenever you cast a spell from an unknown place, ").is_none());
        assert_eq!(
            delay("at the beginning of your next upkeep, draw a card").unwrap()["whose"]["ref"],
            "CONTROLLER"
        );
    }

    #[test]
    fn req_ing_010_created_trigger_targets_are_local() {
        let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap();
        let compile = |text: &str| {
            super::super::semantic::compile(
                vocab,
                "nest",
                (0, u32::try_from(text.len()).unwrap()),
                None,
                text,
                (None, None),
            )
            .map(|ability| serde_json::to_value(ability).unwrap())
        };
        let recurring = compile("whenever a creature attacks, you may pay {3}. when you do, put a +1/+1 counter on that creature.").unwrap();
        assert_eq!(
            recurring["trigger"]["event"]["bind"]["object"],
            "$triggerSubject"
        );
        assert_eq!(
            recurring["effect"][0]["effect"][0]["objects"]["var"],
            "$triggerSubject"
        );
        assert!(compile("whenever a player draws a card, you may pay {3}. when you do, put a +1/+1 counter on that creature.").is_none());
        let nested = compile(
            "when ~ enters, you may pay {2}{r}. when you do, it deals 3 damage to any target.",
        )
        .unwrap();
        assert_eq!(nested["effect"][0]["targets"][0]["slot"], 0);
        assert!(nested.get("targets").is_none());
        let trigger =
            compile("when ~ enters, you may discard a card. when you do, tap target creature.")
                .unwrap();
        assert!(trigger.get("targets").is_none());
        let reflexive = &trigger["effect"][0];
        assert_eq!(reflexive["op"], "REFLEXIVE_TRIGGER");
        assert_eq!(reflexive["payment"][0]["cost"], "DISCARD");
        let trigger=compile("whenever ~ attacks, draw a card. at the beginning of your next upkeep, tap target creature.").unwrap();
        assert!(trigger.get("targets").is_none());
        let delayed = &trigger["effect"][1];
        assert_eq!(delayed["op"], "CREATE_DELAYED_TRIGGER");
        assert_eq!(delayed["trigger"]["step"], "UPKEEP");
        assert_eq!(delayed["oneShot"], true);
        for created in [reflexive, delayed] {
            assert_eq!(created["targets"][0]["slot"], 0);
            assert_eq!(
                created["effect"][0]["objects"],
                json!({"ref":"TARGET","slot":0})
            );
        }
        let two =
            compile("when ~ enters, you may discard two cards. when you do, tap target creature.")
                .unwrap();
        assert_eq!(
            two["effect"][0]["payment"][0]["count"],
            json!({"LITERAL": 2})
        );
        assert!(compile("when ~ enters, you may discard a card. when you do, unknown.").is_none());
    }

    #[test]
    fn req_ing_009_room_and_spell_copy() {
        use crate::import::normalize::normalize_card;
        let config = crate::tokenize::TokenizerConfig::default();
        let parser = super::super::Grammar::new(
            fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap(),
            &config,
        );
        let door = |name| json!({"name":name,"type_line":"Enchantment — Room","mana_cost":"{2}","oracle_text":"When you unlock this door, draw a card."});
        let record = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000091", "name":"Synthetic East // Synthetic West",
            "layout":"split","card_faces":[door("Synthetic East"),door("Synthetic West")],
        })).unwrap();
        let parsed = parser.parse(&record);
        assert!(parsed.fully_parsed(), "{parsed:?}");
        for (f, label) in ["UNLOCK_LEFT", "UNLOCK_RIGHT"].into_iter().enumerate() {
            let event = serde_json::to_value(&parsed.abilities[f][0].ast).unwrap();
            assert_eq!(event[0]["trigger"]["event"]["filters"]["kind"], label);
        }
        let parse = |line| {
            parser.parse(&normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000091", "name":"Synthetic Probe",
            "layout":"normal","type_line":"Enchantment","mana_cost":"{2}","oracle_text":line,
        })).unwrap())
        };
        assert!(!parse("When you unlock this door, draw a card.").fully_parsed());
        for line in [
            "Whenever enchanted creature attacks or blocks, draw a card.",
            "When you cycle Synthetic Probe and when Synthetic Probe dies, draw a card.",
            "Whenever Synthetic Probe enters or transforms into Synthetic Probe, draw a card.",
        ] {
            let a = parse(line);
            assert!(a.fully_parsed(), "{line}: {a:?}");
            assert_eq!(a.abilities[0][0].ast.len(), 2);
        }
        let unlock = parse(
            "Whenever an enchantment you control enters and whenever you fully unlock a Room, draw a card.",
        );
        assert!(unlock.fully_parsed(), "{unlock:?}");
        assert_eq!(unlock.abilities[0][0].ast.len(), 2);
        let pair = parse("Whenever you cast or copy an instant or sorcery spell, draw a card.");
        assert!(pair.fully_parsed(), "{pair:?}");
        let ast = serde_json::to_value(&pair.abilities[0][0].ast).unwrap();
        assert_eq!(ast[0]["trigger"]["event"]["kind"], "CAST");
        assert_eq!(ast[1]["trigger"]["event"]["kind"], "COPIED");
        assert_eq!(ast[1]["trigger"]["event"]["filters"]["spell"], true);
        assert_eq!(
            ast[0]["trigger"]["event"]["subject"],
            ast[1]["trigger"]["event"]["subject"]
        );
        assert!(!parse("Whenever you cast or copy a spell, draw a card. This ability triggers only once each turn.").fully_parsed());
    }

    #[test]
    fn req_ing_009_mana_spent_subject() {
        let a = triggered(
            "whenever you cast a noncreature spell, if at least three mana was spent to cast it, ",
        )
        .unwrap();
        assert_eq!(
            a["trigger"]["event"]["bind"]["objectAfter"],
            "$eventConditionSubject"
        );
        assert_eq!(a["interveningIf"]["rhs"]["LITERAL"], 3);
        let b = triggered("when ~ enters, if {r}{r}{c} was spent to cast it, ").unwrap();
        let conditions = &b["interveningIf"]["conditions"];
        assert_eq!(
            conditions[0]["lhs"]["HISTORY"]["MANA_SPENT_TO_CAST"]["color"]["name"],
            "colorless"
        );
        assert_eq!(conditions[1]["rhs"]["LITERAL"], 2);
        assert!(triggered("whenever you cast a spell, if {b} was spent to cast ~, ").is_none());
        assert!(triggered("when ~ enters, if {x} was spent to cast it, ").is_none());
    }

    #[test]
    fn req_ing_009_phase_source_needs_a_specific_guard() {
        let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap();
        let compile = |t: &str| {
            super::super::semantic::compile(
                vocab,
                "probe",
                (0, u32::try_from(t.len()).unwrap()),
                None,
                t,
                (None, None),
            )
        };
        for (guard, key) in [
            ("~ attacked or blocked this combat", "blockedThisCombat"),
            ("~ didn't attack this turn", "attackedThisTurn"),
            ("~ didn't attack or block this turn", "blockedThisTurn"),
        ] {
            let line = format!("at end of combat, if {guard}, put a +1/+1 counter on it.");
            let value =
                serde_json::to_value(compile(&line).unwrap_or_else(|| panic!("{line}"))).unwrap();
            assert!(reads(&value["interveningIf"], "kind", key));
            assert!(reads(&value["effect"], "ref", "SELF"));
            assert!(!reads(&value, "var", "$triggerSubject"));
        }
        for line in [
            "at end of combat, if ~ is tapped, tap that creature.",
            "at end of combat, if you control a creature, tap it.",
            "at end of combat, if ~ attacked or blocked this game, tap it.",
        ] {
            assert!(compile(line).is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_009_subject_guards_do_not_bind_a_batch_or_phase() {
        for head in [
            "whenever one or more creatures enter, if it's not a token, ",
            "whenever ~ dies, if it's on the battlefield, ",
            "whenever a permanent becomes tapped, if it was cast, ",
            "when ~ enters, if it's their turn, ",
            "at the beginning of each upkeep, if it's a creature, ",
        ] {
            assert!(triggered(head).is_none(), "{head}");
        }
        let prepared = triggered("when ~ attacks, if ~ isn't prepared, ").unwrap();
        assert_eq!(prepared["interveningIf"]["op"], "NOT");
        assert_eq!(prepared["interveningIf"]["condition"]["kind"], "prepared");
        let subject = triggered("whenever a permanent enters, if it's a creature, ").unwrap();
        assert_eq!(
            subject["trigger"]["event"]["bind"]["objectAfter"],
            "$eventConditionSubject"
        );
        assert_eq!(subject["interveningIf"]["pred"], "IS_CREATURE");
        let spell =
            triggered("whenever an opponent casts a spell, if no mana was spent to cast it, ")
                .unwrap();
        assert_eq!(spell["interveningIf"]["rhs"]["LITERAL"], 0);
    }

    #[test]
    fn req_ing_009_departure_destination_and_colored_cast_filters() {
        for (text, kind, field) in [
            (
                "whenever one or more creatures you control leave the battlefield without dying, ",
                "LEAVES_BATTLEFIELD",
                "withoutDying",
            ),
            (
                "whenever another creature you control leaves the battlefield without dying, ",
                "LEAVES_BATTLEFIELD",
                "withoutDying",
            ),
            (
                "whenever a creature is exiled from the battlefield, ",
                "LEAVES_BATTLEFIELD",
                "to",
            ),
            (
                "whenever a creature attacks one of your opponents, ",
                "ATTACKS",
                "defender",
            ),
            (
                "whenever a creature attacks one of your opponents or a luminary an opponent controls, ",
                "ATTACKS",
                "attackTarget",
            ),
        ] {
            let a = triggered(text).unwrap_or_else(|| panic!("{text}"));
            let event = &a["trigger"]["event"];
            assert_eq!(event["kind"], kind);
            assert!(event["filters"].get(field).is_some());
        }
        for noun in ["artifact", "land", "forest", "enchantment"] {
            let a = triggered(&format!("when enchanted {noun} is put into a graveyard, "))
                .unwrap_or_else(|| panic!("{noun}"));
            assert_eq!(a["trigger"]["event"]["kind"], "DIES");
            assert!(
                a["trigger"]["event"]["subject"]
                    .to_string()
                    .contains("ENCHANTED")
            );
        }
        let a = triggered("at the beginning of the upkeep of enchanted artifact's controller, ")
            .unwrap();
        assert_eq!(a["trigger"]["whose"]["of"]["ref"], "ENCHANTED");
        assert!(triggered("when ~ is put into a graveyard, ").is_none());
        let a =
            triggered("whenever you cast a creature spell that's both white and blue, ").unwrap();
        let subject = a["trigger"]["event"]["subject"].to_string();
        assert_eq!(subject.matches("HAS_COLOR").count(), 2);
        assert!(subject.contains("CONTROLLER"));
        assert!(triggered("whenever you cast a spell that's both red and colorless, ").is_none());
    }

    #[test]
    fn req_ing_009_attack_declaration_separates_actor_and_defender() {
        for (head, predicate) in [
            (
                "whenever ~ attacks for the first time each turn, ",
                "firstAttack",
            ),
            ("whenever ~ attacks a battle, ", "attackTarget"),
            ("whenever ~ attacks a luminary, ", "attackTarget"),
            (
                "whenever a creature you control attacks a player alone, ",
                "defender",
            ),
        ] {
            let ability = triggered(head).unwrap_or_else(|| panic!("{head}"));
            assert!(
                ability["trigger"]["event"]["filters"]
                    .get(predicate)
                    .is_some()
            );
        }
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        for line in [
            "whenever a player attacks you, that player draws a card.",
            "whenever an opponent attacks with two or more creatures, that opponent loses 1 life.",
            "whenever a player attacks one of your opponents, that attacking player draws a card.",
        ] {
            let a =
                super::super::semantic::compile(vocab, "test", (0, 1), None, line, (None, None))
                    .unwrap_or_else(|| panic!("{line}"));
            let e = &serde_json::to_value(a).unwrap()["trigger"]["event"];
            assert_eq!(e["batchBy"], "ATTACKING_PLAYER");
            assert_eq!(e["bind"]["attackingPlayer"], "$eventPlayer");
        }
        assert!(triggered("whenever you attack you, ").is_none());
        assert!(triggered("whenever a player attacks an opponent, ").is_none());
    }

    #[test]
    fn req_ing_009_attack_groups_are_per_direct_defender() {
        for head in [
            "whenever one or more creatures you control attack a player, ",
            "whenever you attack a player with two or more creatures, ",
            "whenever you attack an opponent, ",
        ] {
            let mut ability = triggered(head).unwrap_or_else(|| panic!("{head}"));
            assert_eq!(ability["trigger"]["event"]["batchBy"], "PLAYER");
            ability["effect"] =
                json!([{"op":"DRAW","player":{"ref":"THAT_PLAYER"},"count":{"LITERAL":1}}]);
            finish(&mut ability, &format!("{head}that player draws a card.")).unwrap();
            assert_eq!(
                ability["trigger"]["event"]["bind"]["defender"],
                "$eventPlayer"
            );
        }
        let ordinary = triggered("whenever you attack with two or more creatures, ").unwrap();
        assert!(ordinary["trigger"]["event"].get("batchBy").is_none());
    }

    #[test]
    fn req_ing_009_live_and_past_attachment_state() {
        let a = triggered("when ~ dies, if it was equipped, ").unwrap();
        assert!(
            a["trigger"]["event"]["subject"]
                .to_string()
                .contains("EQUIPPED")
        );
        assert!(a.get("interveningIf").is_none());
        let attack = triggered("whenever ~ attacks, if it's enchanted, ").unwrap();
        assert_eq!(attack["interveningIf"]["kind"], "ENCHANTED");
        let entry =
            triggered("whenever a creature enters, if it has a charge counter on it, ").unwrap();
        assert_eq!(entry["interveningIf"]["kind"], "charge");
        assert_eq!(
            entry["trigger"]["event"]["bind"]["objectAfter"],
            "$eventConditionSubject"
        );
    }

    #[test]
    fn req_ing_009_trigger_owner_and_control_can_differ() {
        for (head, zone, owner) in [
            (
                "when ~ enters from your graveyard, ",
                "GRAVEYARD",
                "CONTROLLER",
            ),
            (
                "whenever a creature enters from an opponent's graveyard under your control, ",
                "GRAVEYARD",
                "EACH_OPPONENT",
            ),
            (
                "whenever a creature enters from your hand under an opponent's control, ",
                "HAND",
                "CONTROLLER",
            ),
            (
                "whenever a permanent is returned to your hand, ",
                "BATTLEFIELD",
                "CONTROLLER",
            ),
        ] {
            let a = triggered(head).unwrap_or_else(|| panic!("{head}"));
            let e = &a["trigger"]["event"];
            assert_eq!(e["filters"]["from"], zone);
            assert!(
                e["subject"]
                    .to_string()
                    .contains(&json!({"pred":"OWNED_BY","player":{"ref":owner}}).to_string())
            );
        }
        let e = triggered("whenever a permanent enters under an opponent's control, ").unwrap();
        assert!(
            !e["trigger"]["event"]["subject"]
                .to_string()
                .contains("OWNED_BY")
        );
    }

    #[test]
    fn req_ing_009_source_damage_uses_event_control() {
        let a=triggered("whenever a source you control other than ~ deals 3 or more noncombat damage to an opponent, ").unwrap();
        let e = &a["trigger"]["event"];
        assert!(e.get("subject").is_none());
        assert_eq!(e["filters"]["otherSource"], true);
        assert_eq!(e["filters"]["minimumDamage"], 3);
        assert_eq!(e["filters"]["combat"], false);
        assert_eq!(e["filters"]["damageController"]["ref"], "CONTROLLER");
        assert_eq!(e["filters"]["recipient"]["ref"], "EACH_OPPONENT");
        assert!(
            triggered("whenever a source you control deals 3 or less damage to you, ").is_none()
        );
    }

    #[test]
    fn req_ing_009_placement_index_is_a_crossing() {
        let line = triggered("when the sixth charge counter is put on ~, ").unwrap();
        let event = &line["trigger"]["event"];
        assert_eq!(event["kind"], "COUNTERS_PUT");
        assert_eq!(event["filters"], json!({"kind":"charge","threshold":6}));
        assert!(event.get("batch").is_none());
        let line = "when the sixth charge counter is put on ~, sacrifice it. when you do, return target artifact card from your graveyard to your hand.";
        let ability = super::super::semantic::compile(
            super::super::RulesVocabulary::bundled().unwrap(),
            "sample",
            (0, 1),
            None,
            line,
            (None, None),
        )
        .unwrap();
        let node = serde_json::to_value(ability).unwrap();
        let payment = &node["effect"][0];
        assert_eq!(payment["op"], "REFLEXIVE_TRIGGER");
        assert_eq!(payment["ifActionTaken"][0]["op"], "SACRIFICE");
        assert_eq!(payment["targets"][0]["slot"], 0);
        assert!(node.get("targets").is_none());
        for invalid in [
            "when the zero charge counter is put on ~, ",
            "when the sixth charge counter is removed from ~, ",
        ] {
            assert!(triggered(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn req_ing_009_single_counter_and_resource_occurrences() {
        for header in [
            "whenever a time counter is removed from ~ while it's exiled, ",
            "whenever you put a lore counter on a saga you control, ",
            "whenever an opponent removes a counter from ~, ",
        ] {
            let a = triggered(header).unwrap_or_else(|| panic!("{header}"));
            let e = &a["trigger"]["event"];
            assert_eq!(e["filters"]["perCounter"], true);
            assert!(e.get("batch").is_none());
            if header.contains("exiled") {
                assert_eq!(a["functionsIn"][0], "EXILE");
            }
        }
        for header in [
            "whenever one or more time counters are removed from ~, ",
            "when the last time counter is removed from ~ while it's exiled, ",
        ] {
            let a = triggered(header).unwrap_or_else(|| panic!("{header}"));
            let e = &a["trigger"]["event"];
            assert!(e["filters"].get("perCounter").is_none());
            assert_eq!(e["batch"], "ONE_OR_MORE");
        }
        let a = triggered("whenever you get one or more {e}, ").unwrap();
        let e = &a["trigger"]["event"];
        assert_eq!(e["filters"]["kind"], "energy");
        assert_eq!(e["batchBy"], "PLAYER");
        assert_eq!(e["subject"]["ref"], "CONTROLLER");
        assert!(triggered("whenever you remove a counter on ~, ").is_none());
        assert!(triggered("whenever a counter is put on one or more creatures, ").is_none());
    }

    #[test]
    fn req_ing_009_counter_actor_is_not_the_recipient() {
        for (head, kind, actor) in [
            (
                "whenever you put one or more +1/+1 counters on a creature, ",
                "COUNTERS_PUT",
                "CONTROLLER",
            ),
            (
                "whenever an opponent removes one or more charge counters from ~, ",
                "COUNTERS_REMOVED",
                "EACH_OPPONENT",
            ),
            (
                "whenever you put one or more counters on one or more creatures, ",
                "COUNTERS_PUT",
                "CONTROLLER",
            ),
        ] {
            let e = triggered(head).unwrap_or_else(|| panic!("{head}"));
            let event = &e["trigger"]["event"];
            assert_eq!(event["kind"], kind);
            assert_eq!(event["filters"]["byPlayer"]["ref"], actor);
            assert_eq!(
                event["filters"]["perRecipient"] == true,
                !head.ends_with("one or more creatures, ")
            );
            assert_eq!(
                event["filters"].get("kind").is_none(),
                head.contains("one or more counters")
            );
        }
        assert!(triggered("whenever you remove one or more counters on ~, ").is_none());
        assert!(triggered("whenever you put one or more counters from ~, ").is_none());
    }

    #[test]
    fn req_ing_009_granted_trigger_owns_its_references() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        for (line, binding) in [
            (
                r#"you get an emblem with "whenever you gain life, target opponent loses that much life.""#,
                "$eventAmount",
            ),
            (
                r#"until end of turn, target creature gains "when ~ dies, return it to its owner's hand.""#,
                "$triggerSubject",
            ),
            (
                r#"when ~ enters, target creature gains "whenever you gain life, target opponent loses that much life." until end of turn."#,
                "$eventAmount",
            ),
        ] {
            let a =
                super::super::semantic::compile(vocab, "test", (0, 1), None, line, (None, None))
                    .unwrap_or_else(|| panic!("{line}"));
            let v = serde_json::to_value(a).unwrap();
            assert!(v["effect"].to_string().contains(binding), "{v}");
            assert!(v["trigger"]["event"].get("bind").is_none(), "{v}");
        }
    }

    #[test]
    fn req_ing_009_cast_with_symbol_binds_that_spells_x() {
        let header =
            "whenever you cast your first instant spell with {x} in its mana cost each turn, ";
        let a = triggered(header).unwrap();
        let e = &a["trigger"]["event"];
        assert_eq!(e["bind"]["castX"], "$entryX");
        assert_eq!(
            e["subject"].to_string().matches("HAS_MANA_SYMBOL").count(),
            2
        );
        assert!(
            e.get("filters")
                .is_none_or(|f| f.get("turnOrdinal").is_none())
        );
        let ordinary =
            triggered("whenever you cast a spell with {u/r} in its mana cost, ").unwrap();
        assert!(ordinary["trigger"]["event"].get("bind").is_none());
        assert!(triggered("whenever you cast a spell with {u}{r} in its mana cost, ").is_none());
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        for line in [
            "whenever you cast a spell with {x} in its mana cost, you gain x life.",
            "return target card with {x} in its mana cost from your graveyard to your hand.",
            "look at the top three cards of your library. you may reveal a card with {x} in its mana cost from among them and put it into your hand. put the rest on the bottom of your library in a random order.",
        ] {
            let a =
                super::super::semantic::compile(vocab, "test", (0, 1), None, line, (None, None))
                    .unwrap_or_else(|| panic!("{line}"));
            assert!(
                serde_json::to_string(&a)
                    .unwrap()
                    .contains("HAS_MANA_SYMBOL")
            );
        }
    }

    #[test]
    fn req_ing_009_ordinal_cast_has_a_typed_detection_filter() {
        let value = triggered("whenever you cast your second artifact spell each turn, ").unwrap();
        let event = &value["trigger"]["event"];
        let predicates = &event["subject"]["conditions"];
        assert_eq!(
            predicates[2]["lhs"]["HISTORY"]["SPELLS_CAST_THIS_TURN"]["where"],
            predicates[1]
        );
        assert_eq!(predicates[2]["rhs"]["LITERAL"], 2);
        assert!(event["filters"].get("turnOrdinal").is_none());
        assert!(value.get("interveningIf").is_none());
        assert!(triggered("whenever you cast your first unknown spell each turn, ").is_none());
        let other =
            triggered("whenever an opponent casts their first creature spell each turn, ").unwrap();
        let preds = &other["trigger"]["event"]["subject"]["conditions"];
        assert_eq!(preds[0]["player"]["ref"], "EACH_OPPONENT");
        assert_eq!(
            preds[2]["lhs"]["HISTORY"]["SPELLS_CAST_THIS_TURN"]["player"]["ref"],
            "THAT_PLAYER"
        );
        assert!(
            triggered("whenever an opponent casts your first creature spell each turn, ").is_none()
        );
    }

    #[test]
    fn req_ing_009_previous_turn_and_personal_conditions() {
        for (guard, key) in [
            (
                "an opponent gained two or more life last turn",
                "opponent.maxLifeGainedLastTurn",
            ),
            ("you drew a card last turn", "controller.cardsDrawnLastTurn"),
            ("you lost life last turn", "controller.lifeLostLastTurn"),
            (
                "you cast no spells last turn",
                "controller.spellsCastLastTurn",
            ),
            (
                "you discarded a card this turn",
                "controller.discardsThisTurn",
            ),
            (
                "you've created three or more tokens this turn",
                "controller.tokensCreatedThisTurn",
            ),
            (
                "you didn't attack with a creature this turn",
                "turn.controllerAttacked",
            ),
        ] {
            let text = format!("at the beginning of your end step, if {guard}, ");
            let value = triggered(&text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(value["interveningIf"]["lhs"]["MEMORY"], key);
        }
        let value = triggered("at the beginning of your end step, if another creature entered under your control this turn, ").unwrap();
        assert!(
            value["interveningIf"]["lhs"]["HISTORY"]["PERMANENTS_ENTERED_THIS_TURN"]["where"]
                .to_string()
                .contains("SELF")
        );
        assert!(
            triggered("when ~ enters, if an opponent lost exactly two life last turn, ").is_none()
        );
        assert!(triggered("when ~ enters, if you discarded another card this turn, ").is_none());
    }

    #[test]
    fn req_ing_009_individual_history_and_another_card() {
        for (guard, key) in [
            (
                "an opponent lost 3 or more life this turn",
                "opponent.maxLifeLostThisTurn",
            ),
            (
                "a player gained more than 2 life this turn",
                "game.maxLifeGainedThisTurn",
            ),
            (
                "an opponent drew at least three cards this turn",
                "opponent.maxDrawnThisTurn",
            ),
        ] {
            let value =
                triggered(&format!("at the beginning of your end step, if {guard}, ")).unwrap();
            assert_eq!(value["interveningIf"]["lhs"]["MEMORY"], key);
        }
        assert!(
            triggered("when ~ enters, if an opponent lost exactly 2 life this turn, ").is_none()
        );
        let pair = triggered("when ~ enters, if you've cast both a creature spell and a noncreature spell this turn, ").unwrap();
        assert_eq!(
            pair["interveningIf"]["conditions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        for verb in ["cycle", "cycle or discard", "discard"] {
            let value = triggered(&format!("whenever you {verb} another card, ")).unwrap();
            let event = &value["trigger"]["event"];
            assert!(event["subject"].to_string().contains("SELF"));
            assert_eq!(
                event["kind"],
                if verb == "cycle" {
                    "CYCLED"
                } else {
                    "DISCARDED"
                }
            );
        }
    }

    #[test]
    fn req_ing_009_entry_history_has_an_independent_filter() {
        for (condition, n) in [
            (
                "two or more nonland permanents entered the battlefield under your control this turn",
                2,
            ),
            (
                "you had a land enter the battlefield under your control this turn",
                1,
            ),
            ("a creature entered under your control this turn", 1),
        ] {
            let text = format!("at the beginning of your end step, if {condition}, ");
            let value = triggered(&text).unwrap_or_else(|| panic!("{text}"));
            let predicate = &value["interveningIf"];
            assert_eq!(predicate["cmp"], "GE");
            assert_eq!(predicate["rhs"]["LITERAL"], n);
            let filter = &predicate["lhs"]["HISTORY"]["PERMANENTS_ENTERED_THIS_TURN"]["where"];
            assert_eq!(filter["conditions"][1]["pred"], "CONTROLLED_BY");
            assert_eq!(filter["conditions"][1]["player"]["ref"], "CONTROLLER");
        }
        for invalid in [
            "another unknown entered this turn",
            "a creature entered under your control last turn",
            "an opponent has exactly 5 life",
            "an opponent has exactly two cards in their graveyard",
            "you cast two spells this turn and you control a creature or you gained life this turn",
        ] {
            assert!(
                triggered(&format!(
                    "at the beginning of your end step, if {invalid}, "
                ))
                .is_none(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn req_ing_009_attack_power_timing() {
        let a=triggered("whenever you attack, if you attacked with creatures with total power 5 or greater this combat, ").unwrap();
        assert_eq!(a["interveningIf"]["lhs"]["MEMORY"], "combat.attackedPower");
        assert_eq!(a["interveningIf"]["cmp"], "GE");
        let b = triggered(
            "whenever you attack while creatures you control have total power 5 or greater, ",
        )
        .unwrap();
        assert!(b.get("interveningIf").is_none());
        assert!(reads(
            &b["trigger"]["event"]["subject"],
            "MEMORY",
            "controller.totalPower"
        ));
    }

    #[test]
    fn req_ing_009_first_target_filter() {
        let a=triggered("whenever ~ becomes the target of a spell or ability you control for the first time each turn, ").unwrap();
        let event = &a["trigger"]["event"];
        assert_eq!(event["filters"]["byController"]["ref"], "CONTROLLER");
        assert_eq!(event["filters"]["firstByController"], true);
        assert!(event["filters"].get("bySpell").is_none());
        assert!(triggered("whenever ~ becomes the target of a spell you control for the first time each turn, ").is_none());
    }

    #[test]
    fn req_ing_009_starting_life_comparisons() {
        let a=triggered("when ~ enters, if your life total is less than or equal to half your starting life total, ").unwrap();
        let cond = &a["interveningIf"];
        assert_eq!(cond["cmp"], "LE");
        assert_eq!(cond["lhs"]["MATH"]["rhs"]["LITERAL"], 2);
        assert_eq!(cond["rhs"]["MEMORY"], "controller.startingLife");
        let a = triggered(
            "when ~ enters, if you have at least 7 life more than your starting life total, ",
        )
        .unwrap();
        assert_eq!(a["interveningIf"]["rhs"]["MATH"]["rhs"]["LITERAL"], 7);
    }

    #[test]
    fn req_ing_009_player_conditions() {
        for (head, field) in [
            (
                "whenever an opponent casts a spell, if that opponent has no cards in hand, ",
                "player",
            ),
            (
                "whenever ~ deals damage to a player, if that player has four or more cards in hand, ",
                "recipient",
            ),
            (
                "whenever a player draws a card, if that player controls more creatures than you, ",
                "player",
            ),
        ] {
            let mut a = triggered(head).unwrap_or_else(|| panic!("{head}"));
            finish(&mut a, head).unwrap();
            assert_eq!(a["trigger"]["event"]["bind"][field], "$eventPlayer");
            assert!(reads(&a["interveningIf"], "var", "$eventPlayer"));
            serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(a).unwrap();
        }
        for head in [
            "whenever a player draws a card, if that opponent is poisoned, ",
            "whenever ~ deals combat damage to a player or luminary, if that player is poisoned, ",
            "when ~ enters, if that player controls no lands, ",
        ] {
            let mut a = triggered(head).unwrap_or_else(|| panic!("{head}"));
            assert!(finish(&mut a, head).is_none(), "{head}");
        }
        let line = "at the beginning of each opponent's upkeep, if that player has two or fewer cards in hand, ";
        let mut a = triggered(line).unwrap();
        finish(&mut a, line).unwrap();
        assert!(reads(&a["interveningIf"], "ref", "THAT_PLAYER"));
    }

    #[test]
    fn req_ing_009_defending_player_scope() {
        for guard in [
            "controls no lands",
            "controls more lands than you",
            "has more cards in hand than you",
            "has two or fewer cards in hand",
            "is poisoned",
        ] {
            let line = format!(
                "whenever another creature you control attacks, if defending player {guard}, "
            );
            let mut a = triggered(&line).unwrap_or_else(|| panic!("{line}"));
            finish(&mut a, &line).unwrap();
            assert_eq!(
                a["trigger"]["event"]["bind"]["defendingPlayer"],
                "$eventDefender"
            );
            assert!(reads(&a["interveningIf"], "var", "$eventDefender"));
            assert!(!reads(&a, "ref", "DEFENDING_PLAYER"));
            serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(a).unwrap();
        }
        for line in [
            "when ~ enters, if defending player controls no lands, ",
            "at the beginning of your upkeep, if defending player is poisoned, ",
            "whenever one or more creatures attack, if defending player is poisoned, ",
        ] {
            let mut a = triggered(line).unwrap();
            assert!(finish(&mut a, line).is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_009_self_discard_matches_the_new_incarnation() {
        for header in ["when you discard ~, ", "when you cycle or discard ~, "] {
            let a = triggered(header).unwrap();
            assert_eq!(a["trigger"]["event"]["kind"], "DISCARDED");
            assert_eq!(a["trigger"]["event"]["subject"]["ref"], "SELF");
            assert_eq!(a["functionsIn"], json!(["GRAVEYARD", "EXILE"]));
        }
        assert!(triggered("when an opponent discards ~, ").is_none());
        let pair = paired_headers("when ~ dies and when you discard it").unwrap();
        assert_eq!(pair[1], "when you discard ~");
    }

    #[test]
    fn req_ing_009_full_trigger_date_and_actor_filters() {
        for text in [
            "Whenever you cast your first noncreature spell each turn, you gain 2 life.",
            "Whenever you put one or more -1/-1 counters on a creature, you gain 3 life.",
            "Whenever you play a land from exile or cast a spell from exile, draw two cards.",
            "Whenever you activate an ability that isn't a mana ability, you gain 5 life.",
        ] {
            let a = super::super::tests::snapshot(text);
            assert_eq!(a["kind"], "TRIGGERED");
        }
    }

    #[test]
    fn req_ing_009_trigger_phase_and_group_filters() {
        for (text, phase) in [
            ("whenever you cast a spell during combat, ", "COMBAT"),
            (
                "whenever a creature you control enters during combat, ",
                "COMBAT",
            ),
            (
                "whenever you cast an instant spell during your main phase, ",
                "MAIN",
            ),
        ] {
            let a = triggered(text).unwrap_or_else(|| panic!("{text}"));
            let filters = &a["trigger"]["event"]["filters"];
            assert_eq!(filters["duringPhase"], phase);
            assert_eq!(
                filters.get("duringControllerTurn").is_some(),
                phase == "MAIN"
            );
        }
        let a=triggered("whenever one or more modified creatures you control deal combat damage to one or more players, ").unwrap();
        let event = &a["trigger"]["event"];
        assert_eq!(event["batch"], "ONE_OR_MORE");
        assert!(event.get("batchBy").is_none());
        assert!(event["subject"].to_string().contains("MODIFIED"));
        for head in disjoint_heads("whenever you cast a red spell or a mountain you control enters")
            .unwrap()
        {
            assert!(triggered(&format!("{head}, ")).is_some(), "{head}");
        }
        assert!(triggered("whenever you cast your fourth noncreature spell each turn, ").is_some());
    }

    #[test]
    fn req_ing_009_die_faces_and_ability_sources() {
        for (head, key, value) in [
            ("whenever you roll a 4, ", "result", json!(4)),
            ("whenever you roll a natural 7, ", "natural", json!(7)),
            (
                "whenever an opponent rolls a die's highest natural result, ",
                "highestNatural",
                json!(true),
            ),
            (
                "whenever you roll to visit your venues, ",
                "visit",
                json!(true),
            ),
        ] {
            let a = triggered(head).unwrap_or_else(|| panic!("{head}"));
            assert_eq!(a["trigger"]["event"]["filters"][key], value);
            assert_eq!(a["trigger"]["event"]["batchBy"], "PLAYER");
        }
        let a = triggered("whenever you activate a loyalty ability of an artifact, ").unwrap();
        let event = &a["trigger"]["event"];
        assert_eq!(event["filters"]["player"]["ref"], "CONTROLLER");
        assert_eq!(event["filters"]["loyalty"], true);
        assert_eq!(event["subject"]["value"]["name"], "Artifact");
        let a = triggered("whenever you cast a creature spell that has flying, ").unwrap();
        assert!(
            a["trigger"]["event"]["subject"]
                .to_string()
                .contains("FLYING")
        );
        assert!(triggered("whenever you cast a spell that has noelement, ").is_none());
    }

    #[test]
    fn req_ing_009_activation_and_land_event_filters() {
        let source =
            triggered("whenever an opponent activates an ability of an artifact they control, ")
                .unwrap();
        assert_eq!(
            source["trigger"]["event"]["filters"]["activatorControlsSource"],
            true
        );
        let source =
            triggered("whenever a player activates an ability of a creature on the battlefield, ")
                .unwrap();
        assert_eq!(
            source["trigger"]["event"]["filters"]["sourcePermanent"],
            true
        );
        assert!(
            triggered("whenever you activate an ability of an artifact they control, ").is_none()
        );
        for (head, kind, field) in [
            (
                "whenever you activate a mana ability, ",
                "ACTIVATED",
                "manaAbility",
            ),
            (
                "whenever an opponent activates an ability of a creature, ",
                "ACTIVATED",
                "sourceCreature",
            ),
            (
                "whenever a player activates a loyalty ability, ",
                "ACTIVATED",
                "loyalty",
            ),
            (
                "whenever you play a land from your graveyard, ",
                "SPECIAL_ACTION_TAKEN",
                "fromCasterGraveyard",
            ),
        ] {
            let a = triggered(head).unwrap_or_else(|| panic!("{head}"));
            assert_eq!(a["trigger"]["event"]["kind"], kind);
            assert_eq!(a["trigger"]["event"]["filters"][field], true);
        }
        let a = triggered("whenever an opponent activates an ability that isn't a mana ability, ")
            .unwrap();
        assert_eq!(a["trigger"]["event"]["filters"]["manaAbility"], false);
        assert!(triggered("whenever a player plays a land from your graveyard, ").is_none());
        let pair = disjoint_heads("whenever you play a land from exile or cast a spell from exile")
            .unwrap();
        for head in pair {
            let a = triggered(&format!("{head}, ")).unwrap();
            assert_eq!(a["trigger"]["event"]["filters"]["from"], "EXILE");
        }
    }

    #[test]
    fn req_ing_009_disjoint_heads_and_designations() {
        for (first, second) in [
            ("when ~ enters", "at the beginning of your upkeep"),
            (
                "at the beginning of your upkeep",
                "whenever you cast a white spell",
            ),
            (
                "when ~ enters",
                "whenever you cast a spell with mana value 4 or greater",
            ),
            ("when you cycle ~", "when ~ dies"),
            ("when ~ enters", "when you sacrifice it"),
        ] {
            let pair = paired_headers(&format!("{first} and {second}")).unwrap();
            for header in pair {
                assert!(triggered(&format!("{header}, ")).is_some(), "{header}");
            }
        }
        assert!(paired_headers("when ~ attacks and isn't blocked").is_none());
        for (head, label) in [
            ("when ~ becomes monstrous", "Monstrous"),
            ("whenever you take the initiative", "InitiativeTaken"),
            ("whenever you become the monarch", "Monarch"),
            ("whenever the ring tempts you", "RingTempted"),
            (
                "whenever day becomes night or night becomes day",
                "DayNight",
            ),
        ] {
            let t = triggered(&format!("{head}, ")).unwrap_or_else(|| panic!("{head}"));
            assert_eq!(t["trigger"]["event"]["filters"]["kind"], label);
        }
        assert_eq!(
            triggered("at end of combat on your turn, ").unwrap()["trigger"]["whose"]["ref"],
            "CONTROLLER"
        );
    }

    #[test]
    fn req_ing_009_pair_bindings() {
        for line in [
            "whenever you create or sacrifice a token",
            "whenever you draw your first or second card each turn",
            "whenever you play a legendary land or cast a legendary spell",
            "whenever ~ or equipped creature deals combat damage to a player",
            "whenever an artifact is sacrificed or destroyed",
            "whenever ~ attacks or becomes the target of a spell",
        ] {
            let [left, right] = disjoint_heads(line).unwrap_or_else(|| panic!("{line}"));
            let [l, r] = [left, right]
                .map(|head| triggered(&format!("{head}, ")).unwrap_or_else(|| panic!("{head}")));
            assert_ne!(l, r, "{line}");
        }
        let heads =
            disjoint_heads("whenever ~ blocks or becomes blocked by a nonblack creature").unwrap();
        for (i, head) in heads.iter().enumerate() {
            let a = triggered(&format!("{head}, ")).unwrap_or_else(|| panic!("{head}"));
            let event = &a["trigger"]["event"];
            let participant = if i == 0 {
                &event["subject"]
            } else {
                &event["filters"]["by"]
            };
            assert!(reads(participant, "name", "black"));
            assert!(reads(participant, "op", "NOT"));
        }
        use crate::import::normalize::normalize_card;
        let card = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000091", "name":"Synthetic Probe",
            "layout":"normal","type_line":"Creature","mana_cost":"{1}","power":"1","toughness":"1",
            "oracle_text":"Whenever this creature blocks or becomes blocked by a creature, tap that creature.",
        })).unwrap();
        let parsed = super::super::Grammar::new(
            fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap(),
            &crate::tokenize::TokenizerConfig::default(),
        )
        .parse(&card);
        assert!(parsed.fully_parsed(), "{parsed:?}");
        let pair = serde_json::to_value(&parsed.abilities[0][0].ast).unwrap();
        let blocking = &pair[0]["trigger"]["event"];
        let blocked = &pair[1]["trigger"]["event"];
        assert_eq!(blocking["filters"]["by"]["ref"], "SELF");
        assert_eq!(blocking["bind"]["object"], "$triggerSubject");
        assert_eq!(blocked["subject"]["ref"], "SELF");
        assert_eq!(blocked["bind"]["by"], "$triggerSubject");
    }

    #[test]
    fn req_ing_009_state_thresholds_preserve_the_population() {
        for (phrase, key) in [
            (
                "an opponent has two or fewer cards in their graveyard",
                "opponent.minGraveyard",
            ),
            ("a player has no cards in hand", "game.minHand"),
            (
                "a player has three or more cards in their hand",
                "game.maxHand",
            ),
            ("an opponent has no cards in hand", "opponent.minHand"),
            ("a player has 22 or more life", "game.maxLife"),
            ("an opponent has 7 or less life", "opponent.minLife"),
        ] {
            let line = format!("when {phrase}, ");
            let trigger = triggered(&line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(trigger["trigger"]["mode"], "STATE");
            assert_eq!(trigger["trigger"]["state"]["lhs"]["MEMORY"], key);
        }
        for invalid in [
            "a player has exactly two cards in hand",
            "an opponent has exactly 0 life",
        ] {
            assert!(
                triggered(&format!("when {invalid}, ")).is_none(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn req_ing_009_reference_in_complete_ability() {
        let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap();
        let compile = |text: &str| {
            super::super::semantic::compile(
                vocab,
                "sample",
                (0, u32::try_from(text.len()).unwrap()),
                None,
                text,
                (None, None),
            )
            .map(|ability| serde_json::to_value(ability).unwrap())
        };
        for text in [
            "whenever a creature dies, if ~ isn't a creature, put three charge counters on it.",
            "whenever you cast a noncreature spell, if ~ isn't an artifact, put a charge counter on it.",
            "whenever a land enters, if ~ is tapped, put a charge counter on it.",
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(a["effect"][0]["objects"]["ref"], "SELF");
            assert!(a.get("interveningIf").is_some());
            assert!(!reads(&a["effect"], "var", "$triggerSubject"));
        }
        for head in [
            "when an opponent casts a creature spell",
            "when you have 7 or less life",
            "when an opponent controls a creature with power 3 or greater",
        ] {
            let line = format!(
                "{head}, if ~ is an enchantment, it becomes a 3/3 bird creature with flying."
            );
            let trigger = compile(&line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(
                trigger["effect"][0]["effects"][0]["affected"]["ref"],
                "SELF"
            );
            assert_eq!(trigger["effect"][0]["duration"]["kind"], "PERMANENT");
        }
        let other =
            compile("whenever a creature enters, if ~ isn't a creature, tap that creature.")
                .unwrap();
        assert!(reads(&other["effect"], "var", "$triggerSubject"));
        assert!(
            compile("whenever a creature dies, if you control a land, put a charge counter on it.")
                .is_none()
        );
        for text in [
            "whenever ~ attacks, tap target creature defending player controls.",
            "whenever another creature attacks, defending player draws a card.",
            "whenever another creature becomes blocked, defending player draws a card.",
            "whenever ~ attacks and isn't blocked, defending player draws a card.",
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                a["trigger"]["event"]["bind"]["defendingPlayer"],
                "$eventDefender"
            );
            assert!(reads(&a, "var", "$eventDefender"));
        }
        for (text, field) in [
            (
                "whenever a permanent is turned face up, if it's a creature, tap it.",
                "object",
            ),
            (
                "when a creature enters, if it's not a token, untap it.",
                "object",
            ),
            (
                "when a creature enters, if it was cast from exile, tap it.",
                "object",
            ),
            (
                "whenever a player casts a spell, if no mana was spent to cast it, counter that spell.",
                "object",
            ),
            (
                "whenever a player casts a spell, if it's not their turn, that player draws a card.",
                "player",
            ),
            (
                "whenever another creature enters, tap that creature.",
                "object",
            ),
            (
                "whenever an opponent casts a spell, counter that spell.",
                "object",
            ),
            (
                "whenever ~ deals damage to an opponent, that opponent draws a card.",
                "recipient",
            ),
            (
                "whenever a player discards a card, that player draws a card.",
                "player",
            ),
            ("whenever a creature is dealt damage, tap it.", "recipient"),
            (
                "whenever an opponent is dealt noncombat damage, that opponent draws a card.",
                "recipient",
            ),
            (
                "whenever you exert a creature, untap that creature.",
                "object",
            ),
            (
                "whenever a creature you control becomes blocked, it gets +3/+4 until end of turn.",
                "object",
            ),
            (
                "whenever a green creature you control becomes blocked, you may return it to its owner's hand.",
                "object",
            ),
        ] {
            let a = compile(text).unwrap_or_else(|| panic!("{text}"));
            let binding = a["trigger"]["event"]["bind"][field].as_str().unwrap();
            assert!(reads(&a["effect"], "var", binding), "{a:?}");
        }
        for text in [
            "whenever one or more creatures enter, tap it.",
            "whenever a creature becomes blocked by a creature, tap it.",
            "when ~ enters, tap target creature defending player controls.",
            "when ~ blocks, defending player draws a card.",
            "at the beginning of your upkeep, defending player draws a card.",
            "whenever a player discards a card, that opponent draws a card.",
            "whenever a land enters, tap that creature.",
            "whenever a creature enters, counter that spell.",
            "at the beginning of your upkeep, that player draws a card.",
        ] {
            assert!(compile(text).is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_009_alternate_self_keeps_the_event_subject() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        for kind in ["creature", "wolf", "artifact creature"] {
            let line =
                format!("whenever ~ or another {kind} you control enters, tap that creature.");
            let a =
                super::super::semantic::compile(vocab, "test", (0, 1), None, &line, (None, None))
                    .unwrap_or_else(|| panic!("{line}"));
            let v = serde_json::to_value(a).unwrap();
            assert_eq!(v["trigger"]["event"]["bind"]["object"], "$triggerSubject");
            assert_eq!(v["effect"][0]["objects"]["var"], "$triggerSubject");
        }
        let bad = "whenever ~ or another land you control enters, tap that creature.";
        assert!(
            super::super::semantic::compile(vocab, "test", (0, 1), None, bad, (None, None))
                .is_none()
        );
    }

    #[test]
    fn req_ing_009_group_members_are_distinct_from_a_single_antecedent() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        let parsed = |line: &str| {
            super::super::semantic::compile(vocab, "test", (0, 1), None, line, (None, None))
        };
        for line in [
            "whenever one or more creatures you control attack, those creatures get +1/+1 until end of turn.",
            "whenever one or more creatures enter, put a stun counter on each of those creatures.",
            "whenever one or more creatures enter, tap those creatures.",
        ] {
            let v = serde_json::to_value(parsed(line).unwrap_or_else(|| panic!("{line}"))).unwrap();
            assert_eq!(
                v["trigger"]["event"]["bind"]["objectAfter"],
                "$batchCreatures"
            );
            assert!(v["effect"].to_string().contains("$batchCreatures"));
            assert!(v.get("targets").is_none());
        }
        assert!(parsed("whenever one or more lands enter, tap those creatures.").is_none());
        assert!(parsed("whenever one or more creatures enter, tap that creature.").is_none());
        assert!(parsed("whenever a creature enters, tap those creatures.").is_none());
    }

    #[test]
    fn req_ing_009_group_counts_do_not_sum_amounts() {
        let vocab = super::super::RulesVocabulary::bundled().unwrap();
        for line in [
            "whenever one or more artifacts you control enter, you gain that much life.",
            "whenever one or more creatures you control attack, draw that many cards.",
            "whenever you discard one or more cards, you gain that much life.",
        ] {
            let ability =
                super::super::semantic::compile(vocab, "test", (0, 1), None, line, (None, None))
                    .unwrap_or_else(|| panic!("{line}"));
            let v = serde_json::to_value(ability).unwrap();
            let e = &v["trigger"]["event"];
            assert_eq!(e["batch"], "ONE_OR_MORE");
            assert_eq!(e["bind"]["batchCount"], "$eventAmount");
            assert!(e["bind"].get("amount").is_none());
            assert!(v["effect"].to_string().contains("event.amount"));
        }
    }

    #[test]
    fn req_ing_009_event_amount_scope() {
        for (head, ok) in [
            ("whenever you gain life, ", true),
            ("whenever ~ is dealt damage, ", true),
            ("whenever an opponent loses life, ", true),
            ("whenever ~ attacks, ", false),
            ("whenever you draw a card, ", false),
            ("at the beginning of each player's upkeep, ", false),
        ] {
            let mut ability = triggered(head).unwrap();
            let effect = json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"MEMORY":"event.amount"}});
            ability["effect"] = json!([effect]);
            assert_eq!(
                finish(&mut ability, &format!("{head}draw that many cards")).is_some(),
                ok
            );
            if ok {
                assert_eq!(
                    ability["trigger"]["event"]["bind"]["amount"],
                    "$eventAmount"
                );
                serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(ability.clone())
                    .unwrap();
            }
            ability["effect"] = json!([{"op":"REFLEXIVE_TRIGGER","effect":[effect]}]);
            assert!(finish(&mut ability, &format!("{head}draw that many cards")).is_none());
        }
    }

    #[test]
    fn req_ing_009_typed_event_object_requires_a_matching_noun() {
        use super::super::tests::{reject, snapshot};
        let entry = snapshot(
            "Whenever another nontoken artifact you control enters, you may pay {3}. If you do, create a token that's a copy of that artifact.",
        );
        assert_eq!(
            entry["trigger"]["event"]["bind"]["object"],
            "$triggerSubject"
        );
        assert!(entry["effect"].to_string().contains("CREATE_COPY_TOKEN"));
        let land = snapshot("Whenever a land enters, tap that land.");
        assert_eq!(land["effect"][0]["objects"]["var"], "$triggerSubject");
        let prior = snapshot("Tap target artifact. Untap that artifact.");
        assert_eq!(prior["effect"][1]["objects"]["slot"], 0);
        reject(&[
            "Whenever a creature enters, tap that land.",
            "Whenever an artifact or enchantment enters, tap that artifact.",
            "Whenever one or more artifacts enter, tap that artifact.",
            "At the beginning of your upkeep, tap that land.",
            "Tap target creature. Untap that artifact.",
            "Tap up to two target lands. Untap that land.",
        ]);
    }

    #[test]
    fn req_ing_009_reference_scope() {
        for (head, body, field) in [
            (
                "whenever another creature dies, ",
                "return that card",
                "objectAfter",
            ),
            (
                "whenever another creature enters, ",
                "tap that creature",
                "object",
            ),
            ("whenever you cast a spell, ", "exile that spell", "object"),
            (
                "whenever ~ becomes blocked by a creature, ",
                "exile that creature",
                "by",
            ),
            (
                "whenever ~ blocks a creature, ",
                "exile that creature",
                "object",
            ),
            (
                "whenever ~ deals damage to a creature, ",
                "exile that creature",
                "recipient",
            ),
            (
                "whenever one or more creatures enter, ",
                "tap that creature",
                "",
            ),
            ("whenever a land enters, ", "tap that creature", ""),
            (
                "whenever a player discards a creature card, ",
                "tap that creature",
                "",
            ),
            (
                "whenever a player discards a card, ",
                "tap that permanent",
                "",
            ),
            (
                "whenever one or more +1/+1 counters are put on a creature, ",
                "tap that creature",
                "object",
            ),
            (
                "whenever an artifact or creature enters, ",
                "tap that creature",
                "",
            ),
            (
                "whenever another creature attacks, ",
                "exile that spell",
                "",
            ),
        ] {
            let mut ability = triggered(head).unwrap();
            ability["effect"] = json!([{"selector":{"ref":"BOUND","var":"$triggerSubject"}}]);
            let result = finish(&mut ability, &format!("{head}{body}"));
            assert_eq!(result.is_some(), !field.is_empty(), "{head}{body}");
            if result.is_some() {
                assert_eq!(
                    ability["trigger"]["event"]["bind"][field],
                    "$triggerSubject"
                );
            }
        }
        let mut ability = triggered("whenever ~ deals combat damage to a player, ").unwrap();
        ability["effect"] =
            json!([{"op":"DRAW","player":{"ref":"THAT_PLAYER"},"count":{"LITERAL":1}}]);
        finish(
            &mut ability,
            "whenever ~ deals combat damage to a player, that player draws a card",
        )
        .unwrap();
        assert_eq!(
            ability["trigger"]["event"]["bind"]["recipient"],
            "$eventPlayer"
        );
        assert_eq!(ability["effect"][0]["player"]["var"], "$eventPlayer");
        serde_json::from_value::<fineprint_dsl::ability::AbilityAST>(ability).unwrap();
    }
}
