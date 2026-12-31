// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replacements, entry modifications and damage prevention shields.
use super::semantic::{Rule, Targets, quantity};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

pub(super) fn choice(text: &str) -> Option<Value> {
    if let Some(excluded) = text.strip_prefix("choose a color other than ") {
        let excluded = match excluded {
            "white" => "W",
            "blue" => "U",
            "black" => "B",
            "red" => "R",
            "green" => "G",
            _ => return None,
        };
        let allowed: Vec<_> = ["W", "U", "B", "R", "G"]
            .into_iter()
            .filter(|&color| color != excluded)
            .collect();
        return Some(
            json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"COLOR",
            "candidates":{"ENUM":allowed}},"store":"chosenColor"}),
        );
    }
    if let Some(kind) = text
        .strip_prefix("choose a ")
        .or_else(|| text.strip_prefix("choose an "))
        .and_then(|s| s.strip_suffix(" card name"))
        && matches!(
            kind,
            "creature"
                | "artifact"
                | "enchantment"
                | "land"
                | "sorcery"
                | "instant"
                | "luminary"
                | "battle"
        )
    {
        let mut name = kind.to_owned();
        name.get_mut(..1)?.make_ascii_uppercase();
        return Some(
            json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CARD_NAME",
            "candidates":{"SELECTOR":{"pred":"HAS_CARD_TYPE","value":{"name":name}}}},"store":"chosenName"}),
        );
    }
    if text == "choose a nonland card name" {
        return Some(
            json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CARD_NAME",
            "candidates":{"SELECTOR":{"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}}},"store":"chosenName"}),
        );
    }
    let (kind, key) = match text {
        "choose a color" => ("COLOR", "chosenColor"),
        "choose a creature type" => ("CREATURE_TYPE", "chosenType"),
        "choose a card name" | "name a card" => ("CARD_NAME", "chosenName"),
        _ => return super::chosen::type_choice(text),
    };
    Some(json!({"op":"CHOOSE","choice":{"chooser":{"ref":"CONTROLLER"},"kind":kind},"store":key}))
}

fn entry_gate(pair: Pair<'_, Rule>) -> Option<Value> {
    let unless = pair.as_str().starts_with(" unless ");
    let gate = pair.into_inner().next()?;
    let predicate = if gate.as_rule() == Rule::entry_control {
        let text = gate.as_str();
        let (by, group) = if let Some(rest) = text.strip_prefix("you control ") {
            ("CONTROLLER", rest)
        } else {
            (
                "EACH_OPPONENT",
                text.strip_prefix("your opponents control ")?,
            )
        };
        let first = gate.into_inner().next()?;
        let group = group.strip_prefix(first.as_str())?.trim_start();
        let other = first.as_str() == "another " || group.starts_with("other ");
        let group = group.strip_prefix("other ").unwrap_or(group);
        let group = group.replace(" or an ", " or ").replace(" or a ", " or ");
        let mut pred = super::selection::live_filter(&group, other)?;
        pred.as_object_mut()?.remove("zones");
        let threshold = if first.as_rule() == Rule::article {
            "one or more"
        } else {
            first.as_str()
        };
        super::trigger::compare(
            json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            pred,super::selection::controlled(by)]}}),
            threshold,
        )?
    } else {
        super::trigger::condition(gate)?
    };
    Some(if unless {
        json!({"op":"NOT","condition":predicate})
    } else {
        predicate
    })
}

// CR 614.12. Count before the proposed move. Only emit a filter when its
// complete zone and predicate are representable by the replacement host.
fn entry_scale(set: &mut Value, count: &str) -> Option<()> {
    let name = match count {
        "color of mana spent to cast it" => "COLORS_SPENT_TO_CAST",
        "time it was kicked" => "KICKER_PAID",
        "creature that convoked it" | "the number of creatures that convoked it" => {
            "CREATURES_CONVOKED"
        }
        "the amount of mana spent to cast it" | "mana spent to cast it" => "MANA_SPENT_TO_CAST",
        "the total number of cards in all players' hands" => "TOTAL_HAND_SIZE",
        "the greatest number of cards an opponent has drawn this turn" => "MAX_OPPONENT_DRAW",
        "the total life lost by your opponents this turn" => "OPPONENT_LIFE_LOST",
        "the amount of life you've gained this turn"
        | "the amount of life you gained this turn" => "LIFE_GAINED_THIS_TURN",
        "the amount of life you've lost this turn" | "the amount of life you lost this turn" => {
            "LIFE_LOST_THIS_TURN"
        }
        "creature that died this turn" | "the number of creatures that died this turn" => {
            "CREATURES_DIED"
        }
        count => {
            let mut expr =
                super::statics::collection(count.strip_prefix("the number of ").unwrap_or(count))?;
            let mut filter = if let Some(aggregate) = expr.get_mut("AGGREGATE") {
                if aggregate["attr"] != "COUNTERS" || aggregate["op"] != "SUM" {
                    return None;
                }
                set["counterAggregate"] = json!("SUM");
                set["counterAttribute"] = json!("COUNTERS");
                if let Some(kind) = aggregate.get("counterKind") {
                    set["counterSourceKind"] = kind.clone();
                }
                aggregate.get_mut("selector")?.take()
            } else {
                expr.get_mut("COUNT")?.take()
            };
            let zones = filter.as_object_mut()?.remove("zones")?;
            if filter.as_object()?.is_empty() {
                return None;
            }
            let name = match zones.as_array()?.as_slice() {
                [zone] if zone == "BATTLEFIELD" => "MATCHING_PERMANENTS",
                [zone] if zone == "GRAVEYARD" => "MATCHING_GRAVEYARD",
                [zone] if zone == "HAND" => "MATCHING_HAND",
                _ => return None,
            };
            set["counterFilter"] = filter;
            name
        }
    };
    set["counterMultiplier"] = json!(name);
    Some(())
}

// CR 707.5, 707.9. A single, optional, non-targeted copy effect.
// Added types and granted abilities are part of the copiable values.
fn copy_entry(pair: Pair<'_, Rule>, envelope: &Value, vocab: &RulesVocabulary) -> Option<Value> {
    let mut parts = pair.into_inner().peekable();
    let tapped = parts
        .next_if(|item| item.as_rule() == Rule::copy_tapped)
        .is_some();
    let group = parts.next()?;
    let selector = match group.as_rule() {
        Rule::copy_grave => {
            let (kind, place) = group.as_str().split_once(" card in ")?;
            let card = super::selection::typed_card(kind)?;
            let mut filter = if place == "your graveyard" {
                json!({"op":"AND","conditions":[card,{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]})
            } else {
                card
            };
            filter["zones"] = json!(["GRAVEYARD"]);
            filter
        }
        Rule::copy_public => {
            let mut terms = group.into_inner();
            let noun = terms.next()?.as_str();
            if noun.contains("defending player") || noun.split_whitespace().any(|word| word == "x")
            {
                return None;
            }
            let mut filter = super::selection::live_filter(noun, false)?;
            if let Some(test) = terms.next() {
                let predicate = match test.as_str() {
                    " that entered this turn" => json!({"pred":"ENTERED_THIS_TURN"}),
                    " with mana value less than or equal to the amount of mana spent to cast ~" => {
                        json!({"pred":"MANA_VALUE","cmp":"LE","value":{"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF"}}}})
                    }
                    _ => return None,
                };
                let zones = filter.as_object_mut()?.remove("zones")?;
                filter = json!({"zones":zones,"op":"AND","conditions":[filter,predicate]});
            }
            filter
        }
        _ => return None,
    };
    let mut op = json!({"op":"COPY_ENTRY","selector":selector});
    if tapped {
        op["tapped"] = json!(true);
    }
    if parts
        .next_if(|item| item.as_rule() == Rule::copy_nonlegend)
        .is_some()
    {
        op["except"]["removeSupertypes"] = json!(["Legendary"]);
    }
    if let Some(stats) = parts.next_if(|p| p.as_rule() == Rule::token_copy_stats) {
        let (p, t) = stats.as_str().split_once('/')?;
        op["except"]["power"] = json!(quantity(p)?);
        op["except"]["toughness"] = json!(quantity(t)?);
    }
    if let Some(extra) = parts.next_if(|item| item.as_rule() == Rule::copy_entry_counter) {
        let mut fields = extra.into_inner();
        let amount = match fields.next()?.as_str() {
            "x" => json!("X"),
            n => json!({"LITERAL":quantity(n).filter(|n|*n>0)?}),
        };
        op["entryCounters"][fields.next()?.as_str()] = amount;
    }
    if let Some(extra) = parts.next_if(|item| item.as_rule() == Rule::copy_extra_type) {
        let addition = vocab
            .card_types
            .iter()
            .find(|ty| ty.eq_ignore_ascii_case(extra.as_str()))?;
        op["except"]["cardTypes"] = json!([addition]);
    }
    if let Some(types) = parts.next_if(|item| item.as_rule() == Rule::copy_types) {
        let mut categories = Vec::new();
        let mut subtypes = Vec::new();
        for word in types.as_str().split_whitespace() {
            if let Some(name) = vocab
                .card_types
                .iter()
                .find(|ty| ty.eq_ignore_ascii_case(word))
            {
                if !matches!(
                    name.as_str(),
                    "Artifact" | "Enchantment" | "Creature" | "Land"
                ) {
                    return None;
                }
                categories.push(name.clone());
            } else {
                subtypes.push(super::selection::subtype(word)?);
            }
        }
        if parts
            .next_if(|p| p.as_rule() == Rule::copy_creature_types)
            .is_some()
            && (!categories.is_empty()
                || subtypes
                    .iter()
                    .any(|name| !vocab.is_subtype_of("Creature", name)))
        {
            return None;
        }
        if !categories.is_empty() {
            op["except"]["addCardTypes"] = json!(categories);
        }
        if !subtypes.is_empty() {
            op["except"]["addSubtypes"] = json!(subtypes);
        }
    }
    if let Some(grant) = parts.next_if(|item| item.as_rule() == Rule::copy_grant) {
        let mut grants = vec![];
        let id = format!("{}.copy", envelope["abilityId"].as_str()?);
        super::statics::grants(
            grant,
            &id,
            &json!({"ref":"SELF"}),
            &envelope["textSpan"],
            vocab,
            &mut grants,
        )?;
        op["grants"] = Value::Array(
            grants
                .into_iter()
                .map(|mut effect| effect["modification"]["ability"].take())
                .collect(),
        );
    }
    if parts.next().is_some() {
        return None;
    }
    Some(op)
}

// CR 122.6, 614.5, 616.1. One replacement for each affected
// counter kind. The action may not change the kind or recipient.
fn counter_amount(pair: Pair<'_, Rule>) -> Option<(Value, Value)> {
    let active = pair.as_str().starts_with("if you would put ");
    let mut parts = pair.into_inner();
    let kind = parts.next()?.into_inner().next().map(|p| p.as_str());
    let object = parts.next()?;
    let selector = if object.as_str() == "~" {
        json!({"ref":"SELF"})
    } else {
        let mut fields = object.clone().into_inner();
        let other = fields.next()?.as_str() == "another ";
        super::selection::filter(fields.next()?.as_str(), other)?
    };
    let mut matcher = json!({"event":"COUNTERS_PUT","affected":selector});
    // CR 122.6a. The placing player need not control the recipient.
    if active {
        matcher["filters"]["byPlayer"] = json!({"pred":"SAME_AS","ref":"CONTROLLER"});
    }
    let first = parts.next()?;
    let second = parts.next()?;
    let (amount, category) = if first.as_rule() == Rule::counter_result {
        (second, first)
    } else {
        (first, second)
    };
    let set = if amount.as_str() == "twice that many" {
        json!({"multiply":2})
    } else {
        let minus = amount.as_str().contains(" minus ");
        let n = i64::from(quantity(amount.into_inner().next()?.as_str())?);
        if n == 0 {
            return None;
        }
        json!({"add":if minus {-n} else {n}})
    };
    let result = category.into_inner().next().map(|p| p.as_str());
    if kind != result {
        return None;
    }
    if let Some(kind) = kind {
        matcher["filters"]["kind"] = json!(kind);
    }
    if let Some(dest) = parts.next()?.into_inner().next() {
        let noun = object
            .as_str()
            .split_once(" you control")
            .map_or(object.as_str(), |(s, _)| s);
        if noun.split_whitespace().last() != Some(dest.as_str()) {
            return None;
        }
    }
    Some((matcher, json!({"op":"MODIFY_EVENT","set":set})))
}

fn dealer_quality(text: &str) -> Option<Value> {
    if let Some((color, rest)) = text.split_once(" ") {
        if rest == "instant or sorcery" {
            return Some(
                json!({"op":"AND","conditions":[dealer_quality(color)?,super::selection::typed_card(rest)?]}),
            );
        }
        if rest == "or artifact" {
            return Some(
                json!({"op":"OR","conditions":[dealer_quality(color)?,super::selection::typed_card("artifact")?]}),
            );
        }
    }
    Some(match text {
        "white" | "blue" | "black" | "red" | "green" => {
            json!({"pred":"HAS_COLOR","value":{"name":text}})
        }
        "colorless" => json!({"pred":"IS_COLORLESS"}),
        _ => super::selection::typed_card(text)?,
    })
}

pub(super) fn dealer(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut filters = json!({});
    let mut predicates = Vec::new();
    let text = pair.as_str();
    if let Some(reference) = match text {
        "~" => Some("SELF"),
        "enchanted creature" => Some("ENCHANTED"),
        "equipped creature" => Some("EQUIPPED"),
        _ => None,
    } {
        predicates.push(json!({"pred":"SAME_AS","ref":reference}));
    } else {
        let mut fields = pair.into_inner();
        let article = fields.next()?.as_str();
        if article == "another " {
            predicates.push(json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}));
        }
        let mut permanent = false;
        for field in fields {
            let value = match field.as_rule() {
                Rule::dealer_kind => dealer_quality(field.as_str())?,
                Rule::controller => match field.as_str() {
                    " you control" => super::selection::controlled("CONTROLLER"),
                    " you don't control" => {
                        json!({"op":"NOT","condition":super::selection::controlled("CONTROLLER")})
                    }
                    " an opponent controls" | " opponents control" | " your opponents control" => {
                        super::selection::controlled("EACH_OPPONENT")
                    }
                    _ => return None,
                },
                Rule::filtered_group => {
                    permanent = true;
                    let mut value = super::selection::live_filter(field.as_str(), false)?;
                    value.as_object_mut()?.remove("zones");
                    value
                }
                _ => return None,
            };
            predicates.push(value);
        }
        if permanent {
            filters["sourceZone"] = json!("BATTLEFIELD");
        } else if text.split_whitespace().any(|word| word == "spell") {
            filters["sourceZone"] = json!("STACK");
            if predicates.is_empty() {
                predicates.push(json!({"pred":"IS_CARD_OR_TOKEN"}));
            }
        }
    }
    match predicates.len() {
        0 => {}
        1 => filters["source"] = predicates.pop()?,
        _ => filters["source"] = json!({"op":"AND","conditions":predicates}),
    }
    Some(filters)
}

// CR 614.1a, 616.1. Retain all source, recipient and combat restrictions.
fn damage_change(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<(Value, Value)> {
    let noncombat = pair.as_str().contains(" noncombat damage");
    let mut fields = pair.into_inner().peekable();
    if let Some(condition) = fields.next_if(|p| p.as_rule() == Rule::condition) {
        envelope["condition"] = super::trigger::condition(condition)?;
    }
    let mut filters = dealer(fields.next()?)?;
    if let Some(below) = fields.next_if(|p| p.as_rule() == Rule::damage_below) {
        let n = quantity(below.into_inner().next()?.as_str())?;
        filters["amountBelow"] = json!(i64::from(n) + 1);
    }
    if noncombat {
        filters["combat"] = json!(false);
    } else if fields.next_if(|p| p.as_rule() == Rule::combat).is_some() {
        filters["combat"] = json!(true);
    }
    let to = fields.next_if(|p| p.as_rule() == Rule::damage_victim);
    let victim = to.as_ref().map_or("", |v| v.as_str());
    let affected = match victim {
        "" | "a permanent or player" | "a player or permanent" => {
            json!({"op":"OR","conditions":[{"pred":"IS_PLAYER"},{"pred":"IS_PERMANENT"}]})
        }
        "an opponent or a permanent an opponent controls" => json!({"op":"OR","conditions":[
            {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]},
            {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},super::selection::controlled("EACH_OPPONENT")]}
        ]}),
        self_group if self_group.starts_with("you ") => {
            let group = to.as_ref()?.clone().into_inner().next_back()?;
            if group.as_rule() != Rule::filtered_group || self_group.starts_with("you or another ")
            {
                return None;
            }
            let mut selection = super::selection::live_filter(group.as_str(), false)?;
            selection.as_object_mut()?.remove("zones");
            json!({"op":"OR","conditions":[
                {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER"}]},
                {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},selection]}
            ]})
        }
        "an opponent" => json!({"ref":"EACH_OPPONENT"}),
        "a player" => json!({"players":"ALL_PLAYERS"}),
        "you" => json!({"ref":"CONTROLLER"}),
        "~" => json!({"ref":"SELF"}),
        "equipped creature" => json!({"ref":"EQUIPPED"}),
        "enchanted creature" => json!({"ref":"ENCHANTED"}),
        _ => {
            let mut group = to.as_ref()?.clone().into_inner();
            let other = group.next()?.as_str() == "another ";
            super::selection::live_filter(group.next()?.as_str(), other)?
        }
    };
    if let Some(condition) = fields.next_if(|p| p.as_rule() == Rule::condition) {
        envelope["condition"] = super::trigger::condition(condition)?;
    }
    let amount = fields.next()?;
    if amount.as_rule() == Rule::shield_limit {
        let mut shield = json!({"op":"PREVENT"});
        let all_but = amount.as_str().starts_with("all but ");
        if let Some(value) = amount.into_inner().next() {
            if value.as_rule() == Rule::stat_collection {
                shield["amount"] = super::statics::collection(value.as_str())?;
            } else {
                let n = quantity(value.as_str())?;
                if n == 0 {
                    return None;
                }
                if all_but {
                    filters["leaveDamage"] = json!(n);
                } else {
                    shield["amount"] = json!({"LITERAL":n});
                }
            }
        }
        let mut matcher = json!({"event":"DAMAGE_DEALT","affected":affected});
        if !filters.as_object()?.is_empty() {
            matcher["filters"] = filters;
        }
        return Some((matcher, shield));
    }
    let set = match amount.as_str() {
        "double that damage" => json!({"multiply":2}),
        "triple that damage" => json!({"multiply":3}),
        text => {
            let n = i64::from(quantity(amount.into_inner().next()?.as_str())?);
            if n == 0 {
                return None;
            }
            json!({"add":if text.contains(" minus ") {-n} else {n}})
        }
    };
    if let Some(dest) = fields.next() {
        let valid = match dest.as_str() {
            "permanent or player" | "player or permanent" => victim.contains(" or "),
            "player" => matches!(victim, "a player" | "an opponent"),
            noun => victim.split_whitespace().any(|word| word == noun) && !victim.contains(" or "),
        };
        if !valid {
            return None;
        }
    }
    let mut matcher = json!({"event":"DAMAGE_DEALT","affected":affected});
    if !filters.as_object()?.is_empty() {
        matcher["filters"] = filters;
    }
    Some((matcher, json!({"op":"MODIFY_EVENT","set":set})))
}

pub(super) fn apply(
    pair: Pair<'_, Rule>,
    envelope: &mut Value,
    vocab: &RulesVocabulary,
) -> Option<()> {
    let replacement = pair.into_inner().next()?;
    if super::clauses::is_replacement(replacement.as_rule()) {
        return super::clauses::replacement(&replacement, envelope, vocab);
    }
    // What happens before the change itself.
    let mut first = None;
    if replacement.as_rule() == Rule::opposing_discard {
        let mut set = json!({"to":"BATTLEFIELD"});
        let mut fields = replacement.into_inner();
        if let Some(n) = fields.next() {
            let count = match n.as_str().trim() {
                "a" | "an" => 1,
                _ => super::semantic::literal(n)?["LITERAL"].as_i64()?,
            };
            if count <= 0 {
                return None;
            }
            set["entryCount"] = json!(count);
            set["entryKind"] = json!(fields.next()?.as_str());
        }
        envelope["kind"] = json!("REPLACEMENT");
        envelope["functionsIn"] = json!(["HAND"]);
        envelope["match"] = json!({"event":"ZONE_CHANGE","affected":{"ref":"SELF"},
            "filters":{"from":"HAND","to":"GRAVEYARD","opposingDiscard":true}});
        envelope["replaceWith"] = json!([{"op":"MODIFY_EVENT","set":set}]);
        return Some(());
    }
    // CR 614.6, 615.5, 615.12. "Instead" does not prevent damage.
    // Bind each other amount to this ability's own prevention.
    if replacement.as_rule() == Rule::per_damage {
        let text = replacement.as_str();
        let mut matcher = json!({"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}});
        if text.starts_with("if combat ") || text.starts_with("if noncombat ") {
            matcher["filters"] = json!({"combat":text.starts_with("if combat ")});
        }
        let instead = text.ends_with(" instead");
        let mut ops = if instead {
            vec![]
        } else {
            vec![json!({"op":"PREVENT"})]
        };
        let fields = if text.contains("dealt to you,") {
            matcher["affected"] = json!({"ref":"CONTROLLER"});
            json!({"gainPreventedLife":true})
        } else {
            let mut kinds = replacement
                .into_inner()
                .filter(|p| p.as_rule() == Rule::kind);
            let mut checked = || {
                let kind = kinds.next()?.as_str();
                if !matches!(kind, "+1/+1" | "-1/-1" | "charge" | "time") {
                    vocab.counter_kind(kind)?;
                }
                Some(kind)
            };
            if text.contains(" while it has ") {
                envelope["condition"] = json!({"pred":"HAS_COUNTER","kind":checked()?});
            }
            let kind = checked()?;
            if text.contains("another creature you control,") {
                matcher["affected"] = super::selection::filter("creatures you control", true)?;
            }
            if instead {
                json!({"damageToCounters":kind})
            } else if text.contains(" and remove ") {
                json!({"removePerPrevented":kind})
            } else if text.ends_with("on that creature") {
                json!({"addOneAfterPrevention":kind})
            } else {
                json!({"addPerPrevented":kind})
            }
        };
        ops.push(json!({"op":"MODIFY_EVENT","set":fields}));
        envelope["kind"] = json!("REPLACEMENT");
        envelope["match"] = matcher;
        envelope["replaceWith"] = json!(ops);
        return Some(());
    }
    // CR 615.5. Removing a counter is a follow-up to prevention,
    // not a limited-use shield. A condition, when present, gates both.
    if replacement.as_rule() == Rule::prevent_remove {
        let mut kinds = replacement
            .into_inner()
            .filter(|p| p.as_rule() == Rule::kind);
        let kind = kinds.next()?.as_str();
        if !matches!(kind, "+1/+1" | "-1/-1" | "charge" | "time") {
            vocab.counter_kind(kind)?;
        }
        if let Some(remove) = kinds.next() {
            if remove.as_str() != kind {
                return None;
            }
            envelope["condition"] = json!({"pred":"HAS_COUNTER","kind":kind});
        }
        envelope["kind"] = json!("REPLACEMENT");
        envelope["match"] = json!({"event":"DAMAGE_DEALT","affected":{"ref":"SELF"}});
        envelope["replaceWith"] =
            json!([{"op":"PREVENT"},{"op":"MODIFY_EVENT","set":{"removeCounter":kind}}]);
        return Some(());
    }
    // CR 701.45a. The supplementary deck is outside the zone-change
    // replacement bus. Apply this to the assembly action, before entry.
    if replacement.as_rule() == Rule::assemble_instead {
        let mut fields = replacement.into_inner();
        let selector = super::selection::filter(fields.next()?.as_str(), false)?;
        let n = quantity(fields.next()?.as_str())?;
        if n < 2 {
            return None;
        }
        envelope["kind"] = json!("STATIC");
        envelope["effects"] = json!([{"type":"RULE","kind":"ZONE_RULE",
            "action":"ASSEMBLE_INSTEAD","objects":selector,"count":n}]);
        return Some(());
    }

    // CR 702.138b–c. The entry ability checks the paid mode on the
    // resolving spell, independently of which ability granted escape.
    if replacement.as_rule() == Rule::escape_counter
        || (replacement.as_rule() == Rule::entry_counter_choice
            && replacement.as_str().starts_with("~ escapes "))
    {
        envelope["condition"] =
            super::trigger::compare(json!({"MEMORY":"costPaid.escape"}), "one or more")?;
        if replacement.as_rule() == Rule::escape_counter {
            let mut parts = replacement.into_inner();
            let count = quantity(parts.next()?.as_str())?;
            let kind = parts.next()?.as_str();
            if count == 0 {
                return None;
            }
            envelope["kind"] = json!("REPLACEMENT");
            envelope["match"] = json!({"event":"ENTERS","affected":{"ref":"SELF"}});
            envelope["replaceWith"] = json!([
                {"op":"MODIFY_EVENT","set":{"counterKind":kind,"counterCount":count}}
            ]);
            return Some(());
        }
    }

    if replacement.as_rule() == Rule::entry_counter_choice {
        let list = replacement.into_inner().next()?;
        let several = list.as_rule() == Rule::entry_several_kinds;
        let mut fields = list.into_inner();
        let count = if several {
            quantity(fields.next()?.as_str())?
        } else {
            1
        };
        let kinds = fields.map(|p| p.as_str()).collect::<Vec<_>>();
        if count == 0
            || count as usize >= kinds.len()
            || kinds
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != kinds.len()
        {
            return None;
        }
        envelope["kind"] = json!("REPLACEMENT");
        envelope["match"] = json!({"event":"ENTERS","affected":{"ref":"SELF"}});
        envelope["replaceWith"] = json!([
            {"op":"CHOOSE","store":"entry.counterKinds","choice":{"kind":"MODE",
            "chooser":{"ref":"CONTROLLER"},"candidates":{"ENUM":kinds},
            "min":{"LITERAL":count},"max":{"LITERAL":count}}},
            {"op":"MODIFY_EVENT","set":{"counterKindFrom":"entry.counterKinds","counterCount":1}}
        ]);
        return Some(());
    }

    let mut matcher = json!({"event":"ENTERS","affected":{"ref":"SELF"}});
    let op = match replacement.as_rule() {
        Rule::entry_price => {
            let text = replacement.as_str();
            let mut parts = replacement.into_inner();
            let count = match parts.next()?.as_str() {
                "a " | "an " => 1,
                n => quantity(n)?,
            };
            if count == 0 || (count > 1 && text.contains("you may ")) {
                return None;
            }
            let noun = parts.next()?.as_str();
            let discard = text.contains("discard ");
            let mut predicate = if discard {
                super::selection::typed_card(noun)?
            } else {
                super::selection::filter(noun, false)?
            };
            predicate.as_object_mut()?.remove("zones");
            let action = if discard { "DISCARD" } else { "SACRIFICE" };
            json!({"op":"MODIFY_EVENT","set":{"entryPayment":action,"paymentCount":count,
                "paymentFilter":predicate,"mayDecline":text.contains("you may ")}})
        }
        Rule::extra_tokens => {
            let text = replacement.as_str();
            let mut targets = Targets::default();
            let parts = replacement.into_inner();
            if parts.clone().any(|p| {
                !matches!(
                    p.as_rule(),
                    Rule::quantity
                        | Rule::token_matching
                        | Rule::predefined
                        | Rule::inline
                        | Rule::token_abilities
                )
            }) {
                return None;
            }
            let create = super::tokens::create(&mut targets, vocab, parts.peekable())?;
            if !targets.slots.is_empty()
                || create["count"]["LITERAL"].as_u64()? == 0
                || create.get("modifiers").is_some()
                || create.get("controller").is_some()
            {
                return None;
            }
            matcher = json!({"event":"TOKEN_CREATED", "affected":{"ref":"CONTROLLER"}});
            if text.contains("those tokens plus ") {
                matcher["filters"]["extraToken"] = json!(true);
                if text.contains("those tokens plus that many ") {
                    matcher["filters"]["perToken"] = json!(true);
                }
            } else {
                matcher["filters"]["replaceToken"] = json!(true);
                if text.starts_with("if you would create ") {
                    envelope["optional"] = json!(true);
                }
            }
            if text.starts_with("if one or more creature ") {
                matcher["filters"]["creature"] = json!(true);
            } else if text.starts_with("if one or more artifact ") {
                matcher["filters"]["artifact"] = json!(true);
            } else if text.starts_with("if you would create one or more treasure ") {
                matcher["filters"]["tokenSubtype"] = json!("Treasure");
            }
            json!({"op":"INSTEAD","instructions":[create]})
        }
        Rule::token_multiplier => {
            let text = replacement.as_str();
            let player = if text.contains("under your control") {
                json!({"ref":"CONTROLLER"})
            } else {
                json!({"players":"ALL_PLAYERS"})
            };
            matcher = json!({"event":"TOKEN_CREATED","affected":player});
            if text.contains("creature tokens") {
                matcher["filters"]["creature"] = json!(true);
            }
            if text.starts_with("if an effect ") {
                matcher["filters"]["effect"] = json!(true);
            }
            let n = match replacement.into_inner().next()?.as_str() {
                "twice" => 2,
                "three times" => 3,
                _ => return None,
            };
            json!({"op":"MODIFY_EVENT","set":{"multiply":n}})
        }
        // CR 119.3, 120.3a, 614.1a.
        Rule::loss_change => {
            let text = replacement.as_str();
            matcher = json!({"event":"LIFE_LOST","affected":{"ref":"EACH_OPPONENT"}});
            if text.contains(" during your turn,") {
                envelope["condition"] =
                    super::trigger::compare(json!({"MEMORY":"turn.controllerActive"}), "1")?;
            }
            let set = if text.contains(" twice ") {
                json!({"multiply":2})
            } else if text.contains(" three times ") {
                json!({"multiply":3})
            } else {
                let n = quantity(replacement.into_inner().next()?.as_str()).filter(|n| *n > 0)?;
                json!({"add":n})
            };
            json!({"op":"MODIFY_EVENT","set":set})
        }
        Rule::gain_change => {
            let text = replacement.as_str();
            let players = if text.starts_with("if you ") {
                json!({"ref":"CONTROLLER"})
            } else {
                json!({"players":"ALL_PLAYERS"})
            };
            matcher = json!({"event":"LIFE_GAINED","affected":players});
            let set = if text.ends_with("no life instead") {
                json!({"amount":0})
            } else if text.ends_with("twice that much life instead") {
                json!({"multiply":2})
            } else if text.ends_with("three times that much life instead") {
                json!({"multiply":3})
            } else {
                let n = i64::from(quantity(replacement.into_inner().next()?.as_str())?);
                if n == 0 {
                    return None;
                }
                json!({"add":if text.contains(" minus "){-n}else{n}})
            };
            json!({"op":"MODIFY_EVENT","set":set})
        }
        Rule::route_damage => {
            let recipient = |text: &str| match text {
                "you" => Some("CONTROLLER"),
                "~" => Some("SELF"),
                "equipped creature" => Some("EQUIPPED"),
                "enchanted creature" => Some("ENCHANTED"),
                _ => None,
            };
            let noncombat = replacement.as_str().contains(" noncombat damage");
            let mut fields = replacement.into_inner().peekable();
            if let Some(condition) = fields.next_if(|p| p.as_rule() == Rule::condition) {
                envelope["condition"] = super::trigger::condition(condition)?;
            }
            let mut filters = json!({});
            if noncombat {
                filters["combat"] = json!(false);
            } else if fields.next_if(|p| p.as_rule() == Rule::combat).is_some() {
                filters["combat"] = json!(true);
            }
            let old = fields.next()?.as_str();
            let new = recipient(fields.next()?.as_str())?;
            if recipient(old) == Some(new) {
                return None;
            }
            let affected = if old == "you and other permanents you control" {
                json!({"op":"OR","conditions":[
                    {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER"}]},
                    {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},super::selection::controlled("CONTROLLER"),
                        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}]}
                ]})
            } else {
                json!({"ref": recipient(old)?})
            };
            matcher = json!({"event":"DAMAGE_DEALT","affected":affected,"filters":filters});
            json!({"op":"MODIFY_EVENT","set":{"recipient":new}})
        }
        Rule::damage_change | Rule::damage_shield => {
            let (event, op) = damage_change(replacement, envelope)?;
            matcher = event;
            op
        }
        Rule::replace_counter_amount => {
            let (event, op) = counter_amount(replacement)?;
            matcher = event;
            op
        }
        Rule::as_enters => {
            let look = replacement
                .as_str()
                .contains(", look at an opponent's hand, then ");
            let choice = choice(replacement.into_inner().next()?.as_str())?;
            if look {
                first = Some(json!({"op":"MODIFY_EVENT","set":{"lookAtHand":"AN_OPPONENT"}}));
            }
            choice
        }
        Rule::copy_entry => {
            envelope["tierHint"] = json!("COPY_ETB");
            envelope["optional"] = json!(true);
            copy_entry(replacement, envelope, vocab)?
        }
        Rule::reveal_entry => {
            let kind = replacement.into_inner().next()?.as_str();
            let filter = super::selection::typed_card(kind)?;
            json!({"op":"MODIFY_EVENT","set":{"tapUnlessReveal":filter}})
        }
        Rule::variable_entry => {
            let text = replacement.as_str();
            let mut fields = replacement.into_inner();
            let kind = fields.next()?.as_str();
            let mut set = json!({"counterKind":kind,"counterCount":1});
            if text.contains(" tapped with ") {
                set["tapped"] = json!(true);
            }
            if let Some(aggregate) = fields
                .next()
                .filter(|p| p.as_rule() == Rule::power_aggregate)
            {
                let (op, attr, collection) = super::statics::aggregate_parts(aggregate)?;
                entry_scale(&mut set, collection)?;
                set["counterAggregate"] = json!(op);
                set["counterAttribute"] = json!(attr);
            } else {
                let (_, count) = text
                    .split_once(" equal to ")
                    .or_else(|| text.split_once(", where x is "))?;
                entry_scale(&mut set, count)?;
            }
            json!({"op":"MODIFY_EVENT","set":set})
        }
        Rule::pay_entry => {
            let n = quantity(replacement.into_inner().next()?.as_str())?;
            if n == 0 {
                return None;
            }
            json!({"op":"MODIFY_EVENT","set":{"tapUnlessPayLife":n}})
        }
        // CR 614.12. Apply the selector to the proposed permanent,
        // including its controller, before committing the move.
        Rule::group_counters => {
            let text = replacement.as_str();
            let mut parts = replacement.into_inner();
            let group = parts.next()?.as_str();
            if text.contains(" of the chosen type ") {
                matcher["filters"]["ofChoice"] = json!("chosenType");
            }
            matcher["affected"] = super::selection::live_filter(
                group,
                text.starts_with("each other ") || text.starts_with("other "),
            )?;
            let kind = parts.next()?.as_str();
            let mut set = json!({"counterKind":kind,"counterCount":1});
            if let Some(other) = parts.next() {
                if other.as_rule() == Rule::group_scale {
                    if !group.ends_with(" you control") {
                        return None;
                    }
                    let count = other
                        .as_str()
                        .strip_prefix(" for each ")?
                        .replace(" you already control", " you control");
                    entry_scale(&mut set, &count)?;
                } else if kind == other.as_str() {
                    set["counterMultiplier"] = json!("SOURCE_SAME_COUNTERS");
                } else {
                    return None;
                }
            } else if text.ends_with("~'s power") {
                set["counterMultiplier"] = json!("SOURCE_POWER");
            } else if text.ends_with("~'s toughness") {
                set["counterMultiplier"] = json!("SOURCE_TOUGHNESS");
            }
            json!({"op":"MODIFY_EVENT","set":set})
        }
        Rule::group_tapped => {
            let text = replacement.as_str();
            let mut parts = replacement.into_inner().peekable();
            if let Some(gate) = parts.next_if(|p| p.as_rule() == Rule::condition) {
                envelope["condition"] = super::trigger::condition(gate)?;
            }
            let group = parts.next()?;
            let other = text.starts_with("other ") || text.contains(", other ");
            let noun = group.as_str().replace(" and ", " or ");
            matcher["affected"] = super::selection::filter(&noun, other)?;
            json!({"op":"MODIFY_EVENT","set":{"tapped":text.ends_with(" tapped")}})
        }
        Rule::begin_day_entry => json!({"op":"MODIFY_EVENT","set":{"beginDayIfNeither":true}}),
        Rule::enters_prepared => json!({"op":"MODIFY_EVENT","set":{"prepared":true}}),
        Rule::enters_tapped => {
            if let Some(gate) = replacement.into_inner().next() {
                envelope["condition"] = entry_gate(gate)?;
            }
            json!({"op":"MODIFY_EVENT","set":{"tapped":true}})
        }
        Rule::enters_with => {
            let text = replacement.as_str();
            if text.starts_with("it ") {
                return None;
            }
            let tapped = text.contains(" tapped with ") || text.contains(" tapped and with ");
            let mut parts = replacement.into_inner().peekable();
            if let Some(spent) = parts.next_if(|p| p.as_rule() == Rule::spent_test) {
                if !spent.as_str().ends_with(" ~") {
                    return None;
                }
                envelope["condition"] = super::trigger::spent_condition(spent)?;
            } else if let Some(cond) = parts.next_if(|p| p.as_rule() == Rule::condition) {
                envelope["condition"] = super::trigger::condition(cond)?;
            }
            let n = parts.next()?.as_str();
            let kind = parts.next()?.as_str();
            let mut set = if n == "x" {
                json!({"counterKind":kind,"counterCountFrom":"X"})
            } else {
                json!({"counterKind":kind,"counterCount":quantity(n)?})
            };
            if tapped {
                set["tapped"] = json!(true);
            }
            if let Some(keyword) = parts.next_if(|p| p.as_rule() == Rule::entry_keyword_grant) {
                set["grantKeyword"] = json!(keyword.as_str());
            }
            if let Some(tail) = parts.next() {
                if tail.as_rule() == Rule::entry_additional && n != "x" {
                    let mut extra = tail.into_inner();
                    if extra.next()?.as_str() != kind {
                        return None;
                    }
                    set["counterBase"] = json!(quantity(n)?);
                    set["counterCount"] = json!(1);
                    entry_scale(&mut set, extra.next()?.as_str().strip_prefix(" for each ")?)?;
                } else if tail.as_rule() == Rule::entry_multiplier && n != "x" {
                    entry_scale(&mut set, tail.as_str().strip_prefix(" for each ")?)?;
                } else if tail.as_rule() == Rule::caster_test && envelope.get("condition").is_none()
                {
                    // The replacement matcher only knows a cast by this player, from the hand
                    // or from anywhere. The negated tests and the other origins stay unread.
                    let cast = tail.as_str().strip_prefix("you cast ")?;
                    matcher["filters"]["caster"] = json!("CONTROLLER");
                    match cast.split_once(" from ") {
                        None => {}
                        Some((_, "your hand")) => {
                            matcher["filters"]["fromCasterHand"] = json!(true);
                        }
                        Some(_) => return None,
                    }
                } else if tail.as_rule() == Rule::entry_gate && envelope.get("condition").is_none()
                {
                    envelope["condition"] = entry_gate(tail)?;
                } else {
                    return None;
                }
            }
            json!({"op":"MODIFY_EVENT","set":set})
        }
        Rule::instead => {
            matcher = json!({"event":"DRAWN","affected":{"ref":"CONTROLLER"}});
            let mut parts = replacement.into_inner().peekable();
            if parts.peek()?.as_rule() == Rule::draw_skip_all {
                matcher["affected"] = json!({"players":"ALL_PLAYERS"});
            }
            if let Some(other) = parts.next_if(|p| p.as_rule() == Rule::draw_other) {
                matcher["affected"] = json!({"players":"ALL_PLAYERS"});
                matcher["filters"] = json!({"player":"OPPONENT"});
                if other.as_str().contains(" except the first ") {
                    matcher["filters"]["exceptFirstDraw"] = json!(true);
                }
                parts = other.into_inner().peekable();
            }
            if parts
                .next_if(|p| p.as_rule() == Rule::draw_except)
                .is_some()
            {
                matcher["filters"] = json!({"exceptFirstDraw":true});
            }
            if let Some(gate) = parts.next_if(|p| p.as_rule() == Rule::condition) {
                envelope["condition"] = super::trigger::condition(gate)?;
            }
            if parts
                .next_if(|p| p.as_rule() == Rule::draw_optional)
                .is_some()
            {
                envelope["optional"] = json!(true);
            }
            if parts
                .next_if(|p| matches!(p.as_rule(), Rule::draw_skip | Rule::draw_skip_all))
                .is_some()
            {
                json!({"op":"SKIP"})
            } else {
                let mut targets = Targets::default();
                let instructions = parts
                    .map(|part| targets.instruction(vocab, part))
                    .collect::<Option<Vec<_>>>()?;
                if !targets.slots.is_empty() || instructions.is_empty() {
                    return None;
                }
                json!({"op":"INSTEAD","instructions":instructions})
            }
        }
        Rule::redirect_damaged => {
            let source = if replacement.as_str().contains("by ~ ") {
                json!(true)
            } else {
                json!("ATTACHED")
            };
            matcher = json!({"event":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD",
                "damagedBySourceThisTurn":source},"affected":{"pred":"IS_CREATURE"}});
            json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})
        }
        Rule::redirect_group => {
            let mut terms = replacement.into_inner();
            let other = terms.next()?.as_str() == "another ";
            let group = terms.next()?;
            let mut filters = json!({"to":"GRAVEYARD"});
            let affected = if group.as_rule() == Rule::redirect_moving_card {
                let mut predicates = Vec::new();
                if group.as_str() == "card or token" {
                    predicates.push(json!({"pred":"IS_CARD_OR_TOKEN"}));
                } else {
                    predicates.push(json!({"op":"NOT","condition":{"pred":"IS_TOKEN"}}));
                    if let Some(kind) = group.into_inner().next() {
                        predicates.push(super::selection::typed_card(kind.as_str())?);
                    }
                }
                if other {
                    predicates
                        .push(json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}));
                }
                let player = match terms.next()?.as_str() {
                    "your" => Some("CONTROLLER"),
                    "an opponent's" => Some("EACH_OPPONENT"),
                    "a" => None,
                    _ => return None,
                };
                if let Some(player) = player {
                    predicates.push(json!({"pred":"OWNED_BY","player":{"ref":player}}));
                }
                if predicates.len() == 1 {
                    predicates.pop()?
                } else {
                    json!({"op":"AND","conditions":predicates})
                }
            } else {
                filters["from"] = json!("BATTLEFIELD");
                super::selection::live_filter(group.as_str(), other)?
            };
            matcher = json!({"event":"ZONE_CHANGE","filters":filters,"affected":affected});
            json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})
        }
        Rule::redirect_anywhere => {
            envelope["functionsIn"] = json!([
                "LIBRARY",
                "HAND",
                "STACK",
                "BATTLEFIELD",
                "EXILE",
                "COMMAND"
            ]);
            matcher = json!({"event":"ZONE_CHANGE","filters":{"to":"GRAVEYARD"},"affected":{"ref":"SELF"}});
            if replacement.as_str().contains(", reveal ") {
                json!({"op":"MODIFY_EVENT","set":{"to":"LIBRARY","revealAndShuffle":true}})
            } else {
                json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})
            }
        }
        Rule::redirect => {
            let affected = if replacement.as_str().starts_with("if ~ ") {
                json!({"ref":"SELF"})
            } else {
                json!({"pred":"IS_CREATURE"})
            };
            matcher = json!({"event":"ZONE_CHANGE","filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"},"affected":affected});
            json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})
        }
        Rule::prevent_always => {
            let mut parts = replacement.into_inner().peekable();
            if let Some(when) = parts.next_if(|p| p.as_rule() == Rule::prevent_during) {
                let active = i64::from(when.as_str() == "during your turn, ");
                envelope["condition"] = json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.controllerActive"},"rhs":{"LITERAL":active}});
            }
            let (event, op) = prevention(parts.next()?)?;
            matcher = event;
            op
        }
        _ => return None,
    };
    envelope["kind"] = json!("REPLACEMENT");
    envelope["match"] = matcher;
    envelope["replaceWith"] = first.into_iter().chain([op]).collect();
    Some(())
}

// CR 615.1a, 615.10. A static ability is applied separately to each
// event. Its recipient group stays live, including later entrants.
fn prevention(pair: Pair<'_, Rule>) -> Option<(Value, Value)> {
    let text = pair.as_str();
    let mut op = json!({"op":"PREVENT"});
    let mut filters = json!({});
    let mut affected = None;
    if text.starts_with("if a source an opponent controls ")
        || text.starts_with("if a source you don't control ")
    {
        let controller = if text.starts_with("if a source an opponent controls ") {
            "EACH_OPPONENT"
        } else {
            "CONTROLLER"
        };
        let by = super::selection::controlled(controller);
        filters["source"] = if controller == "CONTROLLER" {
            json!({"op":"NOT","condition":by})
        } else {
            by
        };
    }
    if text.contains("noncombat damage") {
        filters["combat"] = json!(false);
    }
    for f in pair.into_inner() {
        match f.as_rule() {
            Rule::number => op["amount"] = json!({"LITERAL":quantity(f.as_str())?}),
            Rule::combat => filters["combat"] = json!(true),
            Rule::prevent_subject => {
                affected = Some(match f.as_str() {
                    "you" => json!({"ref":"CONTROLLER"}),
                    "players" => json!({"players":"ALL_PLAYERS"}),
                    "~" => json!({"ref":"SELF"}),
                    "enchanted creature" => json!({"ref":"ENCHANTED"}),
                    "equipped creature" => json!({"ref":"EQUIPPED"}),
                    text if text.starts_with("you and ") => {
                        let group = text.strip_prefix("you and ")?;
                        let mut filter = super::selection::live_filter(
                            group.strip_prefix("other ").unwrap_or(group),
                            group.starts_with("other "),
                        )?;
                        let zones = filter.as_object_mut()?.remove("zones")?;
                        if zones != json!(["BATTLEFIELD"]) || filter.as_object()?.is_empty() {
                            return None;
                        }
                        json!({"op":"OR","conditions":[
                            {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER"}]},
                            {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},filter]}
                        ]})
                    }
                    text => super::selection::live_filter(text, false)?,
                });
            }
            Rule::prevent_by => {
                if let Some(key) = match f.as_str() {
                    "sources of the chosen color" => Some("chosenColor"),
                    "sources with the chosen name" => Some("chosenName"),
                    _ => None,
                } {
                    filters["ofChoice"] = json!(key);
                    continue;
                }
                if f.clone()
                    .into_inner()
                    .next()
                    .is_some_and(|p| p.as_rule() == Rule::prevent_relative)
                {
                    let recipient = affected.as_ref()?.get("ref")?.as_str()?;
                    if !matches!(recipient, "SELF" | "EQUIPPED" | "ENCHANTED") {
                        return None;
                    }
                    let relation = if f.as_str() == "creatures blocking it" {
                        "BLOCKS"
                    } else {
                        "BLOCKED_BY"
                    };
                    filters["sourceZone"] = json!("BATTLEFIELD");
                    filters["source"] = json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":relation,"ref":recipient}]});
                    continue;
                }
                if f.as_str().ends_with(" spells") {
                    filters["sourceZone"] = json!("STACK");
                } else if f
                    .clone()
                    .into_inner()
                    .next()
                    .is_some_and(|p| p.as_rule() == Rule::filtered_group)
                {
                    filters["sourceZone"] = json!("BATTLEFIELD");
                }
                filters["source"] = match f.as_str() {
                    "~" => json!({"pred":"SAME_AS","ref":"SELF"}),
                    "enchanted creature" => json!({"pred":"SAME_AS","ref":"ENCHANTED"}),
                    "equipped creature" => json!({"pred":"SAME_AS","ref":"EQUIPPED"}),
                    text if text.contains("sources") || text.ends_with(" spells") => {
                        source_quality(text)?
                    }
                    text => {
                        let mut filter = super::selection::live_filter(text, false)?;
                        filter.as_object_mut()?.remove("zones");
                        if text.ends_with(" it") {
                            return None;
                        }
                        filter
                    }
                }
            }
            _ => return None,
        }
    }
    let affected = affected.unwrap_or_else(
        || json!({"op":"OR","conditions":[{"pred":"IS_PLAYER"},{"pred":"IS_PERMANENT"}]}),
    );
    let mut matcher = json!({"event":"DAMAGE_DEALT","affected":affected});
    if !filters.as_object()?.is_empty() {
        matcher["filters"] = filters;
    }
    Some((matcher, op))
}

// "Sources" includes spells and departed sources. "Creatures" and other
// unqualified permanent groups require battlefield characteristics.
fn source_quality(text: &str) -> Option<Value> {
    if let Some((first, last)) = text.split_once(" sources and ") {
        let first = source_quality(&format!("{first} sources"))?;
        let last = source_quality(last)?;
        return (first != last).then(|| json!({"op":"OR","conditions":[first,last]}));
    }
    Some(match text {
        "sources your opponents control" => super::selection::controlled("EACH_OPPONENT"),
        "sources you don't control" => {
            json!({"op":"NOT","condition":super::selection::controlled("CONTROLLER")})
        }
        "sources you control" => super::selection::controlled("CONTROLLER"),
        "instant and sorcery spells" => json!({"op":"OR","conditions":[
            {"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}},
            {"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}}
        ]}),
        _ => {
            let quality = text.strip_suffix(" sources")?;
            if let Some(noun) = quality.strip_prefix("non-") {
                json!({"op":"NOT","condition":{"pred":"HAS_SUBTYPE","value":{"name":super::selection::subtype(noun)?}}})
            } else if matches!(quality, "creature" | "artifact") {
                json!({"pred":"HAS_CARD_TYPE","value":{"name":if quality=="creature" {"Creature"}else{"Artifact"}}})
            } else if quality == "colorless" {
                json!({"pred":"IS_COLORLESS"})
            } else if matches!(quality, "white" | "blue" | "black" | "red" | "green") {
                json!({"pred":"HAS_COLOR","value":{"name":quality}})
            } else {
                return None;
            }
        }
    })
}

fn source_choice(op: &mut Value, source: Pair<'_, Rule>) -> Option<()> {
    op["chooseSource"] = json!(true);
    if source.as_str().starts_with("an artifact ") {
        op["source"] = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    } else {
        let mut colors = source
            .into_inner()
            .map(|part| {
                let name = part.as_str();
                if name == "colorless" {
                    json!({"pred":"IS_COLORLESS"})
                } else {
                    json!({"pred":"HAS_COLOR","value":{"name":name}})
                }
            })
            .collect::<Vec<_>>();
        match colors.len() {
            0 => {}
            1 => op["source"] = colors.pop()?,
            2 if colors[0] != colors[1] => op["source"] = json!({"op":"OR","conditions":colors}),
            _ => return None,
        }
    }
    Some(())
}

pub(super) fn shield(pair: Pair<'_, Rule>, targets: &mut Targets) -> Option<Value> {
    let mut op = json!({"op":"PREVENT","duration":{"kind":"UNTIL_END_OF_TURN"}});
    if pair
        .as_str()
        .ends_with(". you gain life equal to the damage prevented this way")
    {
        op["gainPreventedLife"] = json!(true);
    }
    if pair.as_str().starts_with("the next time ") {
        op["nextTime"] = json!(true);
    }
    for part in pair.into_inner() {
        match part.as_rule() {
            Rule::prevented_gain => (),
            Rule::chosen_shield_source => source_choice(&mut op, part)?,
            Rule::number => op["amount"] = super::semantic::literal(part)?,
            Rule::combat => op["combatOnly"] = json!(true),
            Rule::shield_to | Rule::shield_by | Rule::shield_dealer | Rule::shield_both => {
                let rule = part.as_rule();
                let subject = part.into_inner().next()?;
                if subject.as_rule() == Rule::chosen_shield_source {
                    source_choice(&mut op, subject)?;
                    continue;
                }
                let who = subject.as_str();
                if matches!(
                    subject.as_rule(),
                    Rule::shield_team | Rule::shield_group | Rule::source_quality
                ) {
                    if op.get("nextTime").is_some() || op.get("amount").is_some() {
                        return None;
                    }
                    op["liveGroups"] = json!(true);
                    let filter = if subject.as_rule() == Rule::source_quality {
                        let mut group = source_quality(who)?;
                        if who.ends_with(" spells") {
                            group["zones"] = json!(["STACK"]);
                        }
                        group
                    } else {
                        if subject.as_rule() == Rule::shield_team {
                            op["includeController"] = json!(true);
                        }
                        let group = subject.into_inner().next()?;
                        if !group.clone().into_inner().next()?.as_str().ends_with('s') {
                            return None;
                        }
                        super::selection::live_filter(group.as_str(), false)?
                    };
                    match rule {
                        Rule::shield_to => op["recipients"] = filter,
                        Rule::shield_by | Rule::shield_dealer => op["source"] = filter,
                        Rule::shield_both => {
                            let mut from = op.clone();
                            from["source"] = filter.clone();
                            op["recipients"] = filter;
                            return Some(
                                json!({"op":"REPEAT","times":{"LITERAL":1},"body":[op,from]}),
                            );
                        }
                        _ => return None,
                    }
                    continue;
                }
                let selected = match who {
                    "players" => json!({"players":"ALL_PLAYERS"}),
                    "you" => json!({"ref":"CONTROLLER"}),
                    _ => targets.reference(who)?,
                };
                if selected.get("ref").is_none() && who != "players" {
                    return None;
                }
                match rule {
                    Rule::shield_to => op["recipients"] = selected,
                    Rule::shield_by | Rule::shield_dealer => op["source"] = selected,
                    Rule::shield_both => {
                        // One target decision supplies both independent filters.
                        let mut from = op.clone();
                        from["source"] = selected.clone();
                        op["recipients"] = selected;
                        return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[op,from]}));
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    if op.get("liveGroups").is_some() && op.get("chooseSource").is_some() {
        return None;
    }
    Some(op)
}

/// "Red" of "a red source": the predicate of the quality of a source of damage.
pub(super) fn quality_of_sources(quality: &str) -> Option<Value> {
    source_quality(&format!("{quality} sources"))
}
