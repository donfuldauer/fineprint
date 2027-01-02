// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Activated abilities and the non-modal cost grammar.
use super::{
    selection,
    semantic::{Rule, quantity},
    trigger,
};
use fineprint_dsl::mana::ManaCostDSL;
use pest::iterators::Pair;
use serde_json::{Value, json};

fn amount(text: &str) -> Option<Value> {
    match text.trim() {
        "x" => Some(json!("X")),
        "another" => Some(json!({"LITERAL":1})),
        n => Some(json!({"LITERAL":quantity(n)?})),
    }
}

fn objects(pair: Pair<'_, Rule>) -> Option<(Value, Value)> {
    if pair.as_rule() == Rule::sacrifice_attachment {
        let kind = selection::permanent(pair.as_str().strip_prefix("enchanted ")?)?;
        let selector = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[kind,{"pred":"SAME_AS","ref":"ENCHANTED"}]});
        return Some((selector, json!({"LITERAL":1})));
    }
    let other = pair.as_str().split(" or ").next()?.contains("other ");
    // CR 118.3, 601.2h. The count is taken from the same population
    // as the simultaneous sacrifice, including the payer restriction.
    // Zero is legal for "all" and for half rounded down.
    if pair.as_rule() == Rule::sacrifice_set {
        let source = pair.as_str();
        let group = pair
            .into_inner()
            .next()?
            .as_str()
            .replace(" and/or ", " or ");
        let mut filter = selection::filter(&group, other)?;
        filter.as_object_mut()?.remove("zones")?;
        let selector = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,selection::controlled("CONTROLLER")]});
        let total = json!({"COUNT":selector});
        let count = if source.starts_with("half the ") {
            let op = if source.ends_with("up") {
                "DIV_CEIL"
            } else {
                "DIV_FLOOR"
            };
            json!({"MATH":{"op":op,"lhs":total,"rhs":{"LITERAL":2}}})
        } else {
            total
        };
        return Some((selector, count));
    }
    let mut parts = pair.into_inner();
    let count = amount(parts.next()?.as_str())?;
    let subjects = parts.next()?;
    let mut selector = if subjects.as_rule() == Rule::payment_or {
        if count != json!({"LITERAL":1}) {
            return None;
        }
        let second_other = subjects.as_str().contains(" or another ");
        let mut alternatives = subjects.into_inner();
        let mut first = selection::live_filter(alternatives.next()?.as_str(), other)?;
        let mut second = selection::live_filter(alternatives.next()?.as_str(), second_other)?;
        first.as_object_mut()?.remove("zones")?;
        second.as_object_mut()?.remove("zones")?;
        json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[first,second]})
    } else if subjects.as_rule() == Rule::payment_types {
        selection::filter(&subjects.as_str().replace(" and/or ", " or "), other)?
    } else {
        selection::live_filter(subjects.as_str(), other)?
    };
    if let Some(quality) = parts.next() {
        if quality.as_rule() != Rule::quality
            || quality.as_str().split_whitespace().any(|word| word == "x")
        {
            return None;
        }
        // A postfix quality belongs to the selected object. Avoid an
        // ambiguous last-only qualifier on a union of alternatives.
        if selector["op"] == "OR" {
            return None;
        }
        let mut constraint = selection::filter(&format!("permanent{}", quality.as_str()), false)?;
        selector.as_object_mut()?.remove("zones")?;
        constraint.as_object_mut()?.remove("zones")?;
        selector = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[selector,constraint]});
    }
    Some((selector, count))
}

fn cards(pair: Pair<'_, Rule>, zone: &str) -> Option<(Value, Value)> {
    let other = pair.as_str().contains("other ");
    let mut parts = pair.into_inner();
    let qty = parts.next()?;
    let count = amount(qty.as_str())?;
    let mut selector = if let Some(kind) = parts.next() {
        let first = selection::typed_card(kind.as_str())?;
        if let Some(second) = parts.next() {
            let second = selection::typed_card(second.as_str())?;
            json!({"op":"OR","conditions":[first,second]})
        } else {
            first
        }
    } else {
        json!({})
    };
    if other {
        let other = selection::exclude_source();
        selector = if selector == json!({}) {
            other
        } else {
            json!({"op":"AND","conditions":[selector,other]})
        };
    }
    selector["zones"] = json!([zone]);
    Some((selector, count))
}

/// REQ-ING-005, REQ-ING-006. Parse a complete keyword cost with
/// the same resource selectors and quantities as a printed payment.
pub(crate) fn keyword_payments(text: &str) -> Option<Vec<Value>> {
    use pest::Parser;
    let root = super::semantic::Core::parse(Rule::keyword_payments, text)
        .ok()?
        .next()?;
    root.into_inner()
        .take_while(|p| p.as_rule() != Rule::EOI)
        .map(cost)
        .collect()
}

fn behold_selector(text: &str) -> Option<Value> {
    let noun = text
        .strip_prefix("behold a ")
        .or_else(|| text.strip_prefix("behold an "))?;
    let mut selector = selection::typed_card(noun)?;
    selector["zones"] = json!(["HAND", "BATTLEFIELD"]);
    Some(selector)
}

// CR 701.4b. A linked optional payment certifies that this precise
// quality was present at selection time, even after an intervening change.
pub(super) fn beheld_link(selector: &Value) -> Option<String> {
    Some(format!("beheld.{}", single_quality(selector)?))
}

pub(super) fn single_quality(selector: &Value) -> Option<String> {
    let name = match selector["pred"].as_str()? {
        "HAS_SUBTYPE" | "HAS_CARD_TYPE" => selector["value"]["name"].as_str()?,
        "IS_CREATURE" => "Creature",
        _ => return None,
    };
    Some(name.to_ascii_lowercase())
}

pub(super) fn cost(p: Pair<'_, Rule>) -> Option<Value> {
    let one = json!({"LITERAL":1});
    let text = p.as_str();
    let this = json!({"ref":"SELF"});
    Some(match p.as_rule() {
        Rule::detach_payment => {
            let object = if text == "unattach ^" {
                "GRANT_SOURCE"
            } else {
                "SELF"
            };
            json!({"cost":"DETACH","object":{"ref":object}})
        }
        Rule::grant_payment => {
            let selector = json!({"ref":"GRANT_SOURCE"});
            match text {
                "sacrifice ^" => json!({"cost":"SACRIFICE","selector":selector,"count":one}),
                "tap ^" => json!({"cost":"TAP_OBJECTS","selector":selector,"count":one}),
                "exile ^" => {
                    json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":selector,"count":one})
                }
                _ => return None,
            }
        }
        Rule::value_payment => {
            let mut terms = p.into_inner().next()?.into_inner().peekable();
            let kind = terms.next_if(|k| k.as_rule() == Rule::spell_kind);
            let value = super::semantic::literal(terms.next()?)?;
            let zone = if text.ends_with("graveyard") {
                "GRAVEYARD"
            } else {
                "HAND"
            };
            let mv = json!({"pred":"MANA_VALUE","cmp":"EQ","value":value});
            let mut selector = if let Some(kind) = kind {
                json!({"op":"AND","conditions":[selection::typed_card(kind.as_str())?, mv]})
            } else {
                mv
            };
            selector["zones"] = json!([zone]);
            if text.starts_with("discard ") {
                json!({"cost":"DISCARD","count":one,"selector":selector})
            } else {
                json!({"cost":"EXILE_FROM_ZONE","zone":zone,"count":one,"selector":selector})
            }
        }
        Rule::blight_payment => {
            json!({"cost":"BLIGHT","amount":amount(text.strip_prefix("blight ")?)?})
        }
        Rule::mill_payment => {
            json!({"cost":"MILL","amount":amount(text.split_whitespace().nth(1)?)?})
        }
        Rule::tap => json!({"cost":"TAP_SOURCE"}),
        Rule::untap => json!({"cost":"UNTAP_SOURCE"}),
        Rule::loyalty if text == "-x" => {
            json!({"cost":"LOYALTY","delta":{"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":"X"}}})
        }
        Rule::loyalty => json!({"cost":"LOYALTY","delta":{"LITERAL":text.parse::<i32>().ok()?}}),
        Rule::life_payment => {
            let value = p.into_inner().next()?;
            let n = if value.as_rule() == Rule::fractional_life {
                let life = json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}});
                super::amounts::rounded(value.as_str(), value.as_str(), life)?
            } else {
                amount(value.as_str())?
            };
            json!({"cost":"PAY_LIFE","amount":n})
        }
        Rule::energy_cost => {
            let amount = match p.into_inner().next() {
                Some(n) => amount(n.as_str())?,
                None => json!({"LITERAL":text.matches("{e}").count()}),
            };
            json!({"cost":"PAY_ENERGY","amount":amount})
        }
        Rule::forage_cost => json!({"cost":"FORAGE"}),
        Rule::evidence_cost => {
            json!({"cost":"COLLECT_EVIDENCE","n":amount(p.into_inner().next()?.as_str())?})
        }
        Rule::waterbend_cost => {
            let mana =
                ManaCostDSL::parse(&p.into_inner().next()?.as_str().to_ascii_uppercase()).ok()?;
            json!({"cost":"WATERBEND","mana":mana})
        }
        Rule::discard => {
            let (selector, count) = if text == "discard ~" {
                (this, one)
            } else if text == "discard another card named ~" {
                // Bind the printed name at face compilation, before any
                // copy or name-changing effect can alter the permanent.
                let selector = json!({"zones":["HAND"],"op":"AND","conditions":[
                    {"pred":"HAS_NAME","value":{"name":"~"}},selection::exclude_source()
                ]});
                (selector, one)
            } else if text == "discard your hand" {
                let hand =
                    json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
                let count = json!({"COUNT":hand});
                (hand, count)
            } else {
                cards(p.into_inner().next()?, "HAND")?
            };
            let mut result = json!({"cost":"DISCARD","selector":selector,"count":count});
            if text.ends_with(" at random") {
                result["random"] = json!(true);
            }
            result
        }
        Rule::sacrifice | Rule::return_cost => {
            let returning = p.as_rule() == Rule::return_cost;
            let (selector, count) = if let Some(part) = p.into_inner().next() {
                objects(part)?
            } else {
                (this, one.clone())
            };
            if returning {
                let singular = text.ends_with(" to its owner's hand");
                if singular != (count == one) {
                    return None;
                }
                if singular {
                    json!({"cost":"RETURN_TO_HAND","selector":selector})
                } else {
                    json!({"cost":"RETURN_TO_HAND","selector":selector,"count":count})
                }
            } else {
                json!({"cost":"SACRIFICE","selector":selector,"count":count})
            }
        }
        Rule::exert_cost => json!({"cost":"EXERT_SOURCE"}),
        Rule::tap_attachment => {
            json!({"cost":"TAP_OBJECTS","selector":{"ref":"ENCHANTED"},"count":one})
        }
        Rule::tap_cost => {
            let (selector, count) = objects(p)?;
            json!({"cost":"TAP_OBJECTS","selector":selector,"count":count})
        }
        Rule::behold_cost => {
            let selector = behold_selector(p.into_inner().next()?.as_str())?;
            json!({"cost":"BEHOLD","selector":selector,"exile":text.ends_with(" and exile it")})
        }
        Rule::reveal_cost if text == "reveal ~ from your hand" => {
            json!({"cost":"REVEAL","selector":this})
        }
        Rule::reveal_cost if text == "reveal your hand" => {
            let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            json!({"cost":"REVEAL","selector":hand,"count":{"COUNT":hand}})
        }
        Rule::reveal_cost => {
            let (selector, count) = cards(p.into_inner().next()?, "HAND")?;
            let mut item = json!({"cost":"REVEAL","selector":selector});
            if count != one {
                item["count"] = count;
            }
            item
        }
        Rule::library_cost => {
            let zone = if text.contains(" from your hand ") {
                "HAND"
            } else if text.contains(" from your graveyard ") {
                "GRAVEYARD"
            } else {
                "BATTLEFIELD"
            };
            let selector = if text.starts_with("put ~ ") {
                this
            } else {
                let mut filter = match p.into_inner().next() {
                    Some(kind) => selection::typed_card(kind.as_str())?,
                    None => json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}),
                };
                filter["zones"] = json!([zone]);
                filter
            };
            json!({"cost":"PUT_IN_LIBRARY","zone":zone,"selector":selector,"bottom":text.contains(" on the bottom of ")})
        }
        Rule::exile_cost => {
            let zone = if text.ends_with("library") {
                "LIBRARY"
            } else if text.ends_with("graveyard") {
                "GRAVEYARD"
            } else if text.ends_with("hand") {
                "HAND"
            } else {
                "BATTLEFIELD"
            };
            let (selector, count) = match p.into_inner().next() {
                Some(part) if matches!(part.as_rule(), Rule::top_library | Rule::top_graveyard) => {
                    let sub = part.into_inner().next();
                    let mut owner = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
                    let count = match sub {
                        Some(n) if zone == "LIBRARY" => json!({"LITERAL":quantity(n.as_str())?}),
                        Some(kind) => {
                            let filter = selection::typed_card(kind.as_str())?;
                            owner = json!({"op":"AND","conditions":[owner,filter]});
                            one
                        }
                        None => one,
                    };
                    owner["zones"] = json!([zone]);
                    owner["ordering"] = json!({"by":"ZONE_POSITION","direction":"ASC"});
                    owner["count"] = count.clone();
                    (owner, count)
                }
                Some(part) if zone == "BATTLEFIELD" => objects(part)?,
                Some(part) => cards(part, zone)?,
                None => (this, one),
            };
            json!({"cost":"EXILE_FROM_ZONE","zone":zone,"selector":selector,"count":count})
        }
        Rule::all_source_counters => {
            let kind = p.into_inner().next()?.into_inner().next()?.as_str();
            json!({"cost":"REMOVE_COUNTERS","from":this,"kind":kind,"amount":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind}}}})
        }
        Rule::selected_counter_cost => {
            let mut parts = p.into_inner().peekable();
            let amount = amount(parts.next()?.as_str())?;
            let kind = parts.next_if(|part| part.as_rule() == Rule::kind);
            let among = text.contains(" from among ");
            let from = if let Some(subject) = parts.next() {
                let mut filter = if among {
                    selection::filter(subject.as_str(), false)?
                } else {
                    let (selector, count) = objects(subject)?;
                    if count != one {
                        return None;
                    }
                    selector
                };
                filter.as_object_mut()?.remove("zones")?;
                json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,selection::controlled("CONTROLLER")]})
            } else {
                this
            };
            let mut cost = json!({"cost":"REMOVE_SELECTED_COUNTERS","amount":amount,"from":from,"among":among});
            if let Some(kind) = kind {
                cost["kind"] = json!(kind.as_str());
            }
            cost
        }
        Rule::counters_cost => {
            let mut parts = p.into_inner();
            let amount = amount(parts.next()?.as_str())?;
            let kind = parts.next()?.as_str();
            let selector = if let Some(object) = parts.next() {
                let (mut selected, count) = objects(object)?;
                if count != one {
                    return None;
                }
                selected.as_object_mut()?.remove("zones")?;
                json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[selected,selection::controlled("CONTROLLER")]})
            } else {
                this
            };
            if text.starts_with("remove ") {
                json!({"cost":"REMOVE_COUNTERS","from":selector,"kind":kind,"amount":amount})
            } else {
                json!({"cost":"PUT_COUNTERS","on":selector,"kind":kind,"amount":amount})
            }
        }
        Rule::mana => {
            let mana = ManaCostDSL::parse(&text.to_ascii_uppercase()).ok()?;
            json!({"cost":"PAY_MANA","mana":mana})
        }
        _ => return None,
    })
}

/// CR 702.193a–b. Keep the complete body on the keyword so the host
/// knows exactly which activation receives the entry-turn reduction.
pub(super) fn power_up(
    body: fineprint_dsl::ability::AbilityAST,
    id: &str,
    span: (u32, u32),
) -> Option<fineprint_dsl::ability::AbilityAST> {
    use fineprint_dsl::ability::{AbilityAST, CostAST};
    let AbilityAST::Activated(a) = &body else {
        return None;
    };
    let [cost @ CostAST::PayMana { .. }] = a.cost.as_slice() else {
        return None;
    };
    if a.base.is_mana_ability == Some(true)
        || a.base.functions_in.is_some()
        || a.is_loyalty == Some(true)
        || a.limits.is_some()
        || a.effect.is_empty()
        || !native_dependencies(std::slice::from_ref(&body)).is_empty()
    {
        return None;
    }
    serde_json::from_value(json!({"kind":"KEYWORD","keyword":"POWER_UP","abilityId":id,"textSpan":span,"params":{"cost":cost,"ability":body}})).ok()
}

/// CR 702.57a–b. The host opens the reveal window when the keyword
/// ability goes on the stack and closes it at the end of upkeep.
/// Preserve all other printed costs, target slots and instructions.
pub(super) fn forecast(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
) -> Option<fineprint_dsl::ability::AbilityAST> {
    use fineprint_dsl::ability::{AbilityAST, CostAST};
    let (cost, action) = text.split_once(", reveal ~ from your hand: ")?;
    if cost.contains(':') || cost.contains('~') {
        return None;
    }
    let body = super::semantic::compile(
        vocab,
        &format!("{id}.body"),
        span,
        None,
        &format!("{cost}: {action}"),
        (None, None),
    )?;
    let AbilityAST::Activated(a) = &body else {
        return None;
    };
    if a.base.is_mana_ability == Some(true)
        || a.base.functions_in.is_some()
        || a.is_loyalty == Some(true)
        || a.timing.is_some()
        || a.cost
            .iter()
            .any(|item| matches!(item, CostAST::TapSource | CostAST::UntapSource))
        || !native_dependencies(std::slice::from_ref(&body)).is_empty()
    {
        return None;
    }
    serde_json::from_value(json!({"kind":"KEYWORD","keyword":"FORECAST","abilityId":id,"textSpan":span,"params":{"ability":body}})).ok()
}

/// CR 702.142a, 702.177a, 702.178a. A typed activation can carry multiple
/// costs and targets. Keep the printed keyword and enforce its gate at activation.
pub(super) fn anchored(
    mut body: fineprint_dsl::ability::AbilityAST,
    word: &str,
) -> Option<fineprint_dsl::ability::AbilityAST> {
    use fineprint_dsl::ability::{AbilityAST, ActivationLimit};
    // CR 702.178a-b. Grant the ability, not an intervening-if clause:
    // a pending trigger survives losing speed or control of its source.
    // Nonbattlefield activations use the zone-aware gate below.
    if word.eq_ignore_ascii_case("max speed") && !matches!(body, AbilityAST::Activated(_)) {
        if body
            .base()
            .functions_in
            .as_deref()
            .is_some_and(|zones| zones != [fineprint_dsl::expr::Zone::Battlefield])
            || matches!(body, AbilityAST::Spell(_))
        {
            return None;
        }
        let mut granted = serde_json::to_value(&body).ok()?;
        let id = &body.base().ability_id;
        granted["abilityId"] = json!(format!("{id}.speed"));
        granted.as_object_mut()?.remove("abilityWord");
        return serde_json::from_value(json!({
            "kind":"STATIC","abilityId":id,"textSpan":body.base().text_span,
            "abilityWord":word,"condition":{"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}},
            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_ABILITY","ability":granted}}]
        })).ok();
    }
    let AbilityAST::Activated(a) = &mut body else {
        return None;
    };
    if a.is_loyalty == Some(true) || a.base.condition.is_some() {
        return None;
    }
    match word.to_ascii_lowercase().as_str() {
        "max speed" => {
            a.base.condition = Some(
                serde_json::from_value(
                    json!({"pred":"PLAYER_HAS_MAX_SPEED","player":{"ref":"CONTROLLER"}}),
                )
                .ok()?,
            );
        }
        "boast" | "exhaust" if a.base.functions_in.is_none() && a.limits.is_none() => {
            let boast = word.eq_ignore_ascii_case("boast");
            a.limits = Some(vec![ActivationLimit {
                group: None,
                per_turn: boast.then_some(1),
                per_game: (!boast).then_some(1),
            }]);
            if boast {
                if a.activate_only_if.is_some() {
                    return None;
                }
                a.activate_only_if = Some(
                    serde_json::from_value(
                        json!({"pred":"HAS_DESIGNATION","kind":"attackedThisTurn"}),
                    )
                    .ok()?,
                );
            }
        }
        _ => return None,
    }
    Some(body)
}

/// CR 605.1a. Targets, loyalty and moving cards to or from a library
/// disqualify an activated ability from immediate mana production.
/// Only rely on an explicit disqualifier, never an unknown instruction.
pub(super) fn stack_production(a: &fineprint_dsl::ability::ActivatedAbilityAST) -> bool {
    use fineprint_dsl::effect::Instruction;
    a.is_loyalty == Some(true)
        || a.cost.iter().any(|c| {
            matches!(c.name(), "MILL" | "PUT_IN_LIBRARY")
                || matches!(
                    c,
                    fineprint_dsl::ability::CostAST::ExileFromZone {
                        zone: fineprint_dsl::expr::Zone::Library,
                        ..
                    }
                )
        })
        || a.targets.as_ref().is_some_and(|slots| !slots.is_empty())
        || a.effect
            .iter()
            .any(|effect| matches!(effect, Instruction::Draw { .. } | Instruction::Mill { .. }))
}

// CR 702.6a. An equip ability can carry its own limits or price
// adjustment. Reuse the activation grammar and preserve each keyword
// instance. Never ignore a timing clause or any other trailing text.
pub(crate) fn equipment_terms(text: &str, params: &mut Value) -> Option<()> {
    use pest::Parser;
    let root = super::semantic::Core::parse(Rule::equipment_terms, text)
        .ok()?
        .next()?;
    let parts = root
        .into_inner()
        .take_while(|p| p.as_rule() != Rule::EOI)
        .flat_map(Pair::into_inner)
        .collect::<Vec<_>>();
    if parts.is_empty()
        || parts
            .iter()
            .any(|p| !matches!(p.as_rule(), Rule::limit | Rule::intrinsic_price))
    {
        return None;
    }
    let mut terms = json!({});
    apply_restrictions(parts.into_iter(), &mut terms)?;
    if let Some(price) = terms.get("activationPrice") {
        params["activationPrice"] = price.clone();
    }
    if let Some(limits) = terms.get("limits") {
        for (key, value) in limits[0].as_object()? {
            params[key] = value.clone();
        }
    }
    Some(())
}

fn apply_restrictions<'a>(
    parts: impl Iterator<Item = Pair<'a, Rule>>,
    envelope: &mut Value,
) -> Option<()> {
    for restriction in parts {
        let (key, value) = match restriction.as_rule() {
            Rule::activate_grave => continue,
            Rule::intrinsic_price => {
                let mut terms = restriction.into_inner();
                let amount = terms.next()?.as_str();
                let op = match terms.next()?.as_str() {
                    "more" => "INCREASE",
                    "less" => "REDUCE",
                    _ => return None,
                };
                let clause = terms.next()?;
                let mut price = json!({"op":op});
                price["amount"] = match (amount, clause.as_rule()) {
                    ("x", Rule::intrinsic_attribute) => {
                        let attr = clause
                            .as_str()
                            .strip_prefix(", where x is the ")?
                            .strip_suffix(" of the creature it targets")?
                            .replace(' ', "_")
                            .to_ascii_uppercase();
                        price["onTarget"] = json!(true);
                        json!({"ATTR":{"ref":"TARGET","slot":0,"attr":attr}})
                    }
                    ("x", Rule::power_aggregate | Rule::stat_value) => {
                        super::statics::stat_value(clause)?
                    }
                    ("x", _) => return None,
                    (amount, Rule::cost_target | Rule::static_during) => {
                        let n = amount.parse::<u32>().ok().filter(|n| *n > 0)?;
                        if clause.as_rule() == Rule::cost_target {
                            let mut filter = super::statics::target_filter(clause)?;
                            if filter.as_object_mut()?.remove("zones")? != json!(["BATTLEFIELD"]) {
                                return None;
                            }
                            price["onTarget"] = json!(true);
                            price["condition"] = filter;
                        } else {
                            price["condition"] = trigger::compare(
                                json!({"MEMORY":"turn.controllerActive"}),
                                if clause.as_str() == "during your turn" {
                                    "1"
                                } else {
                                    "0"
                                },
                            )?;
                        }
                        json!({"LITERAL":n})
                    }
                    (amount, Rule::intrinsic_each) => {
                        let n = amount.parse::<u32>().ok().filter(|n| *n > 0)?;
                        let attr = match clause.into_inner().next() {
                            Some(kind) => json!({"COUNTERS":kind.as_str()}),
                            None => json!("COLOR_COUNT"),
                        };
                        price["onTarget"] = json!(true);
                        let factor = json!({"ATTR":{"ref":"TARGET","slot":0,"attr":attr}});
                        if n == 1 {
                            factor
                        } else {
                            json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":factor}})
                        }
                    }
                    (amount, Rule::static_count | Rule::condition) => {
                        let n = amount.parse::<u32>().ok().filter(|n| *n > 0)?;
                        if clause.as_rule() == Rule::condition {
                            price["condition"] = trigger::condition(clause)?;
                            json!({"LITERAL":n})
                        } else {
                            let factor = super::statics::collection(clause.as_str())?;
                            if n == 1 {
                                factor
                            } else {
                                json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":factor}})
                            }
                        }
                    }
                    _ => return None,
                };
                ("activationPrice", price)
            }
            Rule::activation_players => {
                let who = match restriction.as_str() {
                    "any player may activate this ability" => "ANY_PLAYER",
                    "only your opponents may activate this ability" => "OPPONENTS",
                    "only ~'s owner may activate this ability" => "OWNER",
                    "only the controller of the enchanted creature may activate this ability" => {
                        "ENCHANTED_CONTROLLER"
                    }
                    _ => return None,
                };
                ("activators", json!(who))
            }
            Rule::activator_turn => (
                "timing",
                json!(if restriction.as_str().ends_with("draw step") {
                    "YOUR_DRAW"
                } else {
                    "YOUR_TURN"
                }),
            ),
            Rule::timing => {
                let timing = match restriction.as_str() {
                    "only during your turn, before attackers are declared" => {
                        "YOUR_TURN_BEFORE_ATTACKERS"
                    }
                    "only before attackers are declared" => "BEFORE_ATTACKERS",
                    "only during your turn before the end step" => "YOUR_TURN_BEFORE_END",
                    "only during an opponent's turn, before attackers are declared" => {
                        "OPPONENT_BEFORE_ATTACKERS"
                    }
                    "only during an opponent's turn and only before combat" => {
                        "OPPONENT_BEFORE_COMBAT"
                    }
                    "only before blockers are declared" => "BEFORE_BLOCKERS",
                    "only before the end of combat step" => "BEFORE_END_OF_COMBAT",
                    "only before the combat damage step" => "BEFORE_COMBAT_DAMAGE",
                    "only during your upkeep" => "YOUR_UPKEEP",
                    "only during your draw step" => "YOUR_DRAW",
                    "only during any upkeep step" => "UPKEEP",
                    "only during an opponent's upkeep" => "OPPONENT_UPKEEP",
                    "only during the declare attackers step" => "DECLARE_ATTACKERS",
                    "only during the declare blockers step" => "DECLARE_BLOCKERS",
                    "only during the end of combat step" => "END_OF_COMBAT",
                    "only as a sorcery" => "SORCERY",
                    "only as an instant" => "INSTANT",
                    "only during your turn" => "YOUR_TURN",
                    "only during combat" => "COMBAT_ONLY",
                    "only during an opponent's turn" | "only during your opponents' turns" => {
                        "OPPONENT_TURN"
                    }
                    _ => return None,
                };
                ("timing", json!(timing))
            }
            Rule::limit => {
                let text = restriction.as_str();
                let limit = text
                    .strip_prefix("only ")
                    .or_else(|| text.strip_prefix("no more than "))?;
                let n = match limit.split_whitespace().next()? {
                    "once" => 1,
                    "twice" => 2,
                    t => quantity(t).filter(|n| *n > 0)?,
                };
                (
                    "limits",
                    if text.ends_with("turn") {
                        json!([{"perTurn":n}])
                    } else {
                        json!([{"perGame":n}])
                    },
                )
            }
            Rule::activate_if => {
                let mut alternatives = restriction
                    .into_inner()
                    .map(|clause| match clause.as_rule() {
                        Rule::power_total_test => trigger::power_total(clause),
                        Rule::condition => trigger::condition(clause),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                let predicate = if alternatives.len() == 1 {
                    alternatives.pop()?
                } else {
                    json!({"op":"OR","conditions":alternatives})
                };
                ("activateOnlyIf", predicate)
            }
            _ => return None,
        };
        if envelope.get(key).is_some() {
            return None;
        }
        envelope[key] = value;
    }
    Some(())
}

pub(super) fn activation<'a>(pair: Pair<'a, Rule>, envelope: &mut Value) -> Option<Pair<'a, Rule>> {
    let mut parts = pair.into_inner();
    let costs = parts.next()?;
    let body = parts.next()?;
    // A quoted final sentence already includes its own period. The
    // following activation limit belongs to the enclosing ability.
    for (i, tail) in parts.clone().enumerate() {
        if tail.as_str().starts_with(" activate ") && (i != 0 || !body.as_str().ends_with(".\"")) {
            return None;
        }
    }
    // Mana abilities have a separate immediate payment path, without
    // the ordinary X announcement of an activated ability on the stack.
    if costs.as_str().contains("card with mana value x")
        && (body.as_rule() == Rule::add_mana || body.as_str().starts_with("add "))
    {
        return None;
    }
    // CR 113.6b. An activation that returns its source from the graveyard
    // must start there, and all of its source costs must agree.
    let graveyard = body.as_str().starts_with("return ~ from your graveyard ")
        // A cost that moves the source says where it is afterwards (CR 113.6m).
        || !costs.as_str().contains('~') && moves_self_from_graveyard(body.as_str())
        || parts
            .clone()
            .flat_map(Pair::into_inner)
            .any(|p| p.as_rule() == Rule::activate_grave);
    envelope["kind"] = json!("ACTIVATED");
    let loyalty = costs.as_rule() == Rule::loyalty;
    if body
        .clone()
        .into_inner()
        .flatten()
        .any(|p| p.as_rule() == Rule::mana_instruction)
    {
        // Validate the final instructions and target slots before accepting
        // any composite production that would use the stack (CR 605.1a).
        envelope["isManaAbility"] = json!(false);
    }
    envelope["cost"] = if loyalty {
        if graveyard {
            return None;
        }
        envelope["isLoyalty"] = json!(true);
        json!([cost(costs)?])
    } else if costs.as_rule() == Rule::choice_costs {
        if graveyard || body.as_rule() == Rule::add_mana || envelope["isManaAbility"] == false {
            return None;
        }
        let mut nodes = vec![];
        for item in costs.into_inner() {
            let repeat = item.as_rule() == Rule::alternative_taps;
            if !repeat && item.as_rule() != Rule::alternative_pair {
                nodes.push(cost(item)?);
                continue;
            }
            let mut options = vec![];
            for part in item.into_inner() {
                if part.as_str() == "discard ~" {
                    return None;
                }
                options.push(cost(part)?);
            }
            nodes.push(json!({"cost":"PAY_ONE_OF","options":options}));
            if repeat {
                nodes.push(json!({"cost":"TAP_SOURCE"}));
            }
        }
        Value::Array(nodes)
    } else {
        let mut zone = graveyard.then_some("GRAVEYARD");
        let mut nodes: Vec<Value> = vec![];
        for part in costs.into_inner() {
            if part.as_rule() == Rule::sacrifice_after_counters {
                let previous = nodes.last()?;
                if !matches!(
                    previous["cost"].as_str(),
                    Some("REMOVE_COUNTERS" | "REMOVE_SELECTED_COUNTERS")
                ) || part.as_str().split(' ').nth(3) == Some("it")
                    && previous["from"]["ref"] != "SELF"
                {
                    return None;
                }
                nodes.push(if part.as_str().starts_with(" and return ") {
                    json!({"cost":"RETURN_TO_HAND","selector":{"ref":"SELF"}})
                } else {
                    json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}})
                });
                continue;
            }
            let origin = match part.as_str() {
                _ if matches!(
                    part.as_rule(),
                    Rule::all_source_counters | Rule::counters_cost | Rule::selected_counter_cost
                ) && part.as_str().ends_with(" ~") =>
                {
                    Some("BATTLEFIELD")
                }
                "discard ~" | "exile ~ from your hand" | "reveal ~ from your hand" => Some("HAND"),
                "exile ~ from your graveyard" => Some("GRAVEYARD"),
                s if part.as_rule() == Rule::library_cost && s.starts_with("put ~ ") => {
                    if s.starts_with("put ~ from your graveyard ") {
                        Some("GRAVEYARD")
                    } else if s.starts_with("put ~ from your hand ") {
                        Some("HAND")
                    } else {
                        Some("BATTLEFIELD")
                    }
                }
                _ if matches!(
                    part.as_rule(),
                    Rule::tap_attachment
                        | Rule::exert_cost
                        | Rule::grant_payment
                        | Rule::detach_payment
                ) =>
                {
                    Some("BATTLEFIELD")
                }
                "{t}" | "{q}" | "sacrifice ~" | "exile ~" | "return ~ to its owner's hand" => {
                    Some("BATTLEFIELD")
                }
                _ => None,
            };
            if let Some(origin) = origin
                && zone.replace(origin).is_some_and(|prev| prev != origin)
            {
                return None;
            }
            nodes.push(cost(part)?);
        }
        if let Some("GRAVEYARD" | "HAND") = zone {
            envelope["functionsIn"] = json!([zone?]);
        }
        Value::Array(nodes)
    };
    apply_restrictions(parts.flat_map(Pair::into_inner), envelope)?;
    if body.as_rule() == Rule::add_mana {
        // Preserve the existing native.mana.add v1 shape used for basic land abilities.
        let library_cost = envelope["cost"].as_array()?.iter().any(|c| {
            matches!(c["cost"].as_str(), Some("MILL" | "PUT_IN_LIBRARY"))
                || c["cost"] == "EXILE_FROM_ZONE" && c["zone"] == "LIBRARY"
        });
        envelope["isManaAbility"] = json!(!loyalty && !library_cost);
        let mana = body.as_str().strip_prefix("add ")?.to_ascii_uppercase();
        envelope["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":mana,"player":{"ref":"CONTROLLER"},"amount":1}}]);
    }
    Some(body)
}

fn mana_parts(text: &str) -> Option<(&str, &str)> {
    if let Some(output) = text.strip_prefix("add ") {
        return Some(("", output));
    }
    text.split_once(": add ")
        .filter(|(cost, _)| !cost.is_empty())
}

fn uses_stack(input: &str) -> bool {
    input.is_empty()
        || input == "0"
        || (input.starts_with(['+', '-']) && input.parse::<i32>().is_ok())
}

/// Parse the printed outputs, preserving their order. Resource selections
/// require an output choice on resolution after the selected cost is paid.
pub(super) fn tap_outputs(text: &str) -> Option<Vec<&str>> {
    const COLORS: [&str; 5] = ["{w}", "{u}", "{b}", "{r}", "{g}"];
    let (input, output) = mana_parts(text.strip_suffix('.').unwrap_or(text))?;
    // A fixed mana input can precede a separate, mandatory resource
    // cost. Keep the original input intact for the semantic compiler.
    let input = if let Some((first, rest)) = input.split_once(", ")
        && !matches!(first, "{t}" | "{q}")
        && first.starts_with('{')
        && ManaCostDSL::parse(&first.to_ascii_uppercase()).is_ok_and(|cost| {
            cost.symbols().iter().all(|s| {
                matches!(
                    s,
                    fineprint_dsl::mana::ManaSymbol::Generic(_)
                        | fineprint_dsl::mana::ManaSymbol::Colorless
                        | fineprint_dsl::mana::ManaSymbol::Colored(_)
                        | fineprint_dsl::mana::ManaSymbol::Snow
                )
            })
        })
        && (rest.starts_with("pay ")
            || rest.starts_with("{t}, pay ")
            || rest.starts_with("exile ~ from ")
            || rest == "{q}")
    {
        rest
    } else {
        input
    };
    let head = input.strip_suffix(", sacrifice ~").unwrap_or(input);
    let payment = head.strip_prefix("{t}, ").unwrap_or(head);
    if !uses_stack(input)
        && !matches!(
            payment,
            "{t}" | "{q}" | "sacrifice ~" | "exert ~" | "forage"
        )
        && ![
            "pay ",
            "tap ",
            "sacrifice ",
            "discard ",
            "mill ",
            "exile ",
            "collect evidence ",
        ]
        .iter()
        .any(|prefix| payment.starts_with(prefix))
        && !(payment.starts_with("remove ") && payment.ends_with(" from ~"))
    {
        let mana = head.strip_suffix(", {t}").unwrap_or(head);
        let cost = ManaCostDSL::parse(&mana.to_ascii_uppercase()).ok()?;
        if cost.symbols().is_empty()
            || cost.symbols().iter().any(|s| {
                matches!(
                    s,
                    fineprint_dsl::mana::ManaSymbol::Variable(_)
                        | fineprint_dsl::mana::ManaSymbol::LifePaid(_)
                        | fineprint_dsl::mana::ManaSymbol::HybridLifePaid(..)
                )
            })
        {
            return None;
        }
    }
    if output == "one mana of any color"
        || output
            .strip_suffix(" mana of any one color")
            .and_then(quantity)
            .is_some_and(|n| (1..=10).contains(&n))
    {
        return Some(COLORS.to_vec());
    }
    let (head, last) = output.rsplit_once(" or ")?;
    let mut choices = if let Some(list) = head.strip_suffix(',') {
        let list = list.split(", ").collect::<Vec<_>>();
        if list.len() < 2 {
            return None;
        }
        list
    } else {
        vec![head]
    };
    choices.push(last);
    let mut seen = std::collections::BTreeSet::new();
    choices
        .iter()
        .all(|s| {
            !s.is_empty()
                && s.len() <= 30
                && s.as_bytes()
                    .chunks(3)
                    .all(|b| b == b"{c}" || COLORS.iter().any(|c| c.as_bytes() == b))
                && seen.insert(*s)
        })
        .then_some(choices)
}

/// CR 118.9d, 601.2b, 601.2f. Bind one casting decision per printed clause.
/// The individual components of a payment are not separate alternatives.
pub(super) fn casting_cost(pair: Pair<'_, Rule>, id: &str, envelope: &mut Value) -> Option<()> {
    let rule = pair.into_inner().next()?;
    if rule.as_rule() == Rule::grant_alternative {
        let turn = rule.as_str().starts_with("once ");
        let yours = rule.as_str().starts_with("once during ");
        let life = rule
            .as_str()
            .ends_with("by paying life equal to its mana value rather than paying its mana cost");
        let scaled = rule
            .as_str()
            .ends_with(", where x is that spell's mana value");
        let free = rule.as_str().ends_with(" without paying their mana costs");
        let mut parts = rule.into_inner().peekable();
        let payment = if free && !turn {
            json!({"cost":"PAY_MANA","mana":"{0}"})
        } else if life {
            json!({"cost":"PAY_LIFE","amount":"X"})
        } else {
            let fee = parts.next()?;
            if scaled {
                if fee.as_rule() != Rule::mana || fee.as_str() != "{x}" {
                    return None;
                }
            } else if fee.as_str().contains("{x}") || fee.as_str().contains(" x ") {
                return None;
            }
            cost(fee)?
        };
        let kind = parts.next_if(|node| node.as_rule() == Rule::spell_kind);
        let selector = selection::spell_filter(kind.as_ref().map_or("", Pair::as_str))?;
        let mut grant = json!({"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE",
            "players":{"ref":"CONTROLLER"},"spells":selector,"cost":[payment]});
        if life || scaled {
            grant["useManaValue"] = json!(true);
        }
        if turn {
            grant["oncePerTurn"] = json!(if yours { "YOURS" } else { "EACH" });
        }
        for clause in parts {
            let filter = match clause.as_rule() {
                Rule::grant_origin => {
                    grant["castOrigin"] = json!(match clause.as_str() {
                        " from exile" if !free => "EXILE",
                        " from your hand" => "HAND",
                        " from your graveyard" if !free => "GRAVEYARD",
                        _ => return None,
                    });
                    continue;
                }
                Rule::grant_unowned => {
                    json!({"op":"NOT","condition":{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}})
                }
                Rule::alternative_quality => {
                    let mut parts = clause.into_inner();
                    let mut quality = selection::value_constraint(parts.next()?.as_str())?;
                    if let Some(kind) = parts.next() {
                        if quality["value"] != "X" {
                            return None;
                        }
                        quality["value"] =
                            json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind.as_str()}}});
                    } else if quality["value"] == "X" {
                        return None;
                    }
                    quality
                }
                _ => return None,
            };
            let mut objects = grant["spells"].take();
            objects.as_object_mut()?.remove("zones")?;
            let mut predicate = if objects.as_object()?.is_empty() {
                filter
            } else {
                json!({"op":"AND","conditions":[objects,filter]})
            };
            predicate["zones"] = json!(["STACK"]);
            grant["spells"] = predicate;
        }
        envelope["kind"] = json!("STATIC");
        envelope["effects"] = json!([grant]);
        return Some(());
    }
    if rule.as_rule() == Rule::scaled_payment {
        let mut parts = rule.into_inner();
        let input = parts.next()?.as_str();
        let reduction = parts
            .next()?
            .as_str()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)?;
        let (noun, action) = parts.next()?.as_str().split_once(' ')?;
        let (verb, objects) = input.split_once(" any number of ")?;
        if !matches!(
            (verb, action),
            ("sacrifice", "sacrificed") | ("tap", "tapped") | ("exile", "exiled")
        ) {
            return None;
        }
        // The discount must count every object selected for this payment.
        let kind = objects
            .strip_suffix(" you control")
            .unwrap_or(objects)
            .split_whitespace()
            .last()?;
        if noun != "card" && noun != "permanent" && kind.strip_suffix('s') != Some(noun) {
            return None;
        }
        let mut costs = keyword_payments(&format!("{verb} two {objects}"))?;
        let [unit] = costs.as_mut_slice() else {
            return None;
        };
        if unit["count"] != json!({"LITERAL":2}) {
            return None;
        }
        unit["count"] = json!({"LITERAL":1});
        envelope["kind"] = json!("STATIC");
        envelope["functionsIn"] = json!(["STACK"]);
        envelope["effects"] = json!([{"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
            "keyword":format!("ADDITIONAL.{id}"),"optional":true,"perObjectReduction":reduction,"cost":costs}]);
        return Some(());
    }
    // CR 101.2, 113.6b, 601.3. A restriction of the spell itself
    // applies even if another effect permits casting outside normal timing.
    if rule.as_rule() == Rule::cast_restriction {
        let clause = rule.into_inner().next()?;
        let window = match clause.as_str() {
            "during combat on your turn before blockers are declared" => {
                "YOUR_COMBAT_BEFORE_BLOCKERS"
            }
            "during combat on your turn" => "YOUR_COMBAT",
            "during your declare attackers step" => "YOUR_DECLARE_ATTACKERS",
            "during your end step" => "YOUR_END_STEP",
            "during your upkeep" => "YOUR_UPKEEP",
            "during an opponent's upkeep" => "OPPONENT_UPKEEP",
            "during an opponent's turn, before attackers are declared" => {
                "OPPONENT_BEFORE_ATTACKERS"
            }
            "during an opponent's turn after their upkeep step" => "OPPONENT_AFTER_UPKEEP",
            "before combat or during combat before blockers are declared" => {
                "PRECOMBAT_OR_BEFORE_BLOCKERS"
            }
            "before the combat damage step" => "BEFORE_COMBAT_DAMAGE",
            "before attackers are declared" => "BEFORE_ATTACKERS",
            "before blockers are declared" => "BEFORE_BLOCKERS",
            "after combat" => "AFTER_COMBAT",
            "during the declare attackers step and only if you've been attacked this step" => {
                "ATTACKED_THIS_STEP"
            }
            "during the declare attackers step" => "DECLARE_ATTACKERS",
            "during the declare blockers step on an opponent's turn" => "OPPONENT_DECLARE_BLOCKERS",
            "during the declare blockers step" => "DECLARE_BLOCKERS",
            "during combat before blockers are declared" => "COMBAT_BEFORE_BLOCKERS",
            "during combat after blockers are declared" => "COMBAT_AFTER_BLOCKERS",
            "during combat on an opponent's turn" => "OPPONENT_COMBAT",
            "during combat" => "COMBAT",
            "during your turn" => "YOUR_TURN",
            "during an opponent's turn" => "OPPONENT_TURN",
            "if you've cast another spell this turn" => "CAST_ANOTHER",
            _ if clause.as_str().starts_with("if ") => "CONDITION",
            _ => return None,
        };
        envelope["kind"] = json!("STATIC");
        envelope["functionsIn"] = json!(["STACK"]);
        envelope["effects"] = json!([{"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},"castOnly":window}]);
        if window == "CONDITION" {
            let test = clause.into_inner().next()?;
            if test.as_rule() == Rule::spell_kind {
                let mut pred = selection::spell_filter(test.as_str())?;
                pred.as_object_mut()?.remove("zones")?;
                envelope["effects"][0]["castCondition"] = trigger::compare(
                    json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"},"where":pred}}}),
                    "one or more",
                )?;
                return Some(());
            }
            // These facts are known at the point casting is proposed. A
            // cost choice or a trigger subject does not exist here.
            if !test.clone().into_inner().all(|atom| {
                matches!(
                    atom.as_rule(),
                    Rule::condition_operator
                        | Rule::day_condition
                        | Rule::dilemma_test
                        | Rule::starter_test
                        | Rule::starting_life
                        | Rule::player_history
                        | Rule::personal_history
                        | Rule::cast_pair
                        | Rule::entered_history
                        | Rule::opponent_resource
                        | Rule::attacking_test
                        | Rule::quantified_history
                        | Rule::zone_count
                        | Rule::resource_test
                        | Rule::control_pair
                        | Rule::attack_power
                        | Rule::empty_field
                        | Rule::field_presence
                        | Rule::field_or_yard
                        | Rule::full_party
                        | Rule::distinct_test
                        | Rule::opponent_more
                        | Rule::speed_test
                        | Rule::static_threshold
                        | Rule::controls_test
                        | Rule::turn_test
                        | Rule::history_test
                )
            }) {
                return None;
            }
            let predicate = trigger::condition(test)?;
            envelope["effects"][0]["castCondition"] = predicate;
        }
        return Some(());
    }
    let free = rule.as_rule() == Rule::free_cast;
    let alternative = free || rule.as_rule() == Rule::alternative_payment;
    let mut parts = rule.into_inner().peekable();
    if free {
        let gate = parts.next()?;
        envelope["condition"] = if gate.as_rule() == Rule::leader_available {
            json!({"pred":"CONTROLS","selector":{"zones":["BATTLEFIELD"],"pred":"HAS_DESIGNATION","kind":"LEADER"}})
        } else {
            trigger::condition(gate)?
        };
    } else if let Some(gate) = parts.next_if(|part| part.as_rule() == Rule::intervening) {
        let test = gate.into_inner().next()?;
        if test.as_rule() != Rule::condition {
            return None;
        }
        envelope["condition"] = trigger::condition(test)?;
    }
    let optional = parts
        .next_if(|p| p.as_rule() == Rule::cost_optional)
        .is_some();
    let mut costs = vec![];
    if free {
        // CR 118.9. Waiving the mana cost is one alternative cost.
        // Other additions, reductions and choices remain payable.
        costs.push(json!({"cost":"PAY_MANA","mana":"{0}"}));
    }
    let mut fallback = None;
    for part in parts {
        if part.as_str().contains('~') {
            return None;
        }
        if part.as_rule() == Rule::fallback_payment {
            if optional || alternative || costs.len() != 1 {
                return None;
            }
            fallback = Some(cost(part.into_inner().next()?)?);
        } else {
            costs.push(cost(part)?);
        }
    }
    let mut effect = if alternative {
        json!({"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE"})
    } else {
        json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":format!("ADDITIONAL.{id}"),"optional":optional})
    };
    if optional
        && !alternative
        && fallback.is_none()
        && let [single] = costs.as_slice()
    {
        if single["cost"] == "BEHOLD"
            && let Some(key) = beheld_link(&single["selector"])
        {
            effect["costInstance"] = json!(key);
        } else if single["cost"] == "COLLECT_EVIDENCE" {
            effect["costInstance"] = json!("collectEvidence");
        }
    }
    effect["cost"] = Value::Array(costs);
    if let Some(other) = fallback {
        effect["fallbackCost"] = json!([other]);
    }
    envelope["kind"] = json!("STATIC");
    envelope["functionsIn"] = json!(["STACK"]);
    envelope["effects"] = json!([effect]);
    Some(())
}

/// Include nested outputs in the same native capability check as a
/// top-level effect. Preserve the first-use order of distinct dependencies.
pub(super) fn native_dependencies(abilities: &[fineprint_dsl::ability::AbilityAST]) -> Vec<String> {
    use fineprint_dsl::{ability::AbilityAST, effect::Instruction as I};
    let mut out = vec![];
    for ability in abilities {
        let (effects, modes) = match ability {
            AbilityAST::Activated(a) => (&a.effect, &a.modes),
            AbilityAST::Triggered(a) => (&a.effect, &a.modes),
            AbilityAST::Spell(a) => (&a.effect, &a.modes),
            _ => continue,
        };
        let mut stack = modes
            .iter()
            .flat_map(|m| &m.modes)
            .flat_map(|m| &m.effect)
            .rev()
            .collect::<Vec<_>>();
        stack.extend(effects.iter().rev());
        while let Some(op) = stack.pop() {
            match op {
                I::NativeEffect(native) if !out.contains(&native.id) => out.push(native.id.clone()),
                I::If {
                    then, otherwise, ..
                } => {
                    stack.extend(otherwise.iter().flatten().rev());
                    stack.extend(then.iter().rev());
                }
                I::Repeat { body, .. }
                | I::RepeatWhile { body, .. }
                | I::May { body, .. }
                | I::FollowMove { body, .. }
                | I::ChooseFrom { body, .. }
                | I::ForEach { body, .. } => stack.extend(body.iter().rev()),
                I::Unless { body, if_paid, .. } => {
                    stack.extend(if_paid.iter().flatten().rev());
                    stack.extend(body.iter().rev());
                }
                I::ChooseMode { modes, .. } => {
                    stack.extend(modes.iter().flat_map(|m| &m.effect).rev())
                }
                _ => {}
            }
        }
    }
    out
}

pub(super) fn stores_color(lines: &[super::ParsedAbility]) -> bool {
    use fineprint_dsl::ability::{AbilityAST, ReplacementOp};
    lines.iter().flat_map(|line|&line.ast).filter(|ability|{
        matches!(ability,AbilityAST::Replacement(a) if matches!(a.replace_with.as_slice(),[ReplacementOp::Choose{store,..}] if store=="chosenColor"))
    }).count()==1
}

pub(super) fn needs_stored_color(line: &super::ParsedAbility) -> bool {
    use fineprint_dsl::{ability::AbilityAST, effect::Instruction};
    line.ast.iter().any(|ability|matches!(ability,AbilityAST::Activated(a) if matches!(a.effect.first(),Some(Instruction::NativeEffect(call)) if call.params.contains_key("onlyChosenColor"))))
}

pub(super) fn needs_stored_type(line: &super::ParsedAbility) -> bool {
    use fineprint_dsl::{ability::AbilityAST, effect::Instruction};
    fn requires(instruction: &Instruction) -> bool {
        match instruction {
            Instruction::NativeEffect(n) => n.params.get("spendOnly").is_some_and(|v| {
                let chosen = |v: &Value| {
                    matches!(
                        v.as_str(),
                        Some(
                            "spell:creature-of-chosen-type"
                                | "ability:creature-of-chosen-type"
                                | "spell:of-chosen-type"
                                | "ability:of-chosen-type"
                        )
                    )
                };
                chosen(v) || v.as_array().is_some_and(|items| items.iter().any(chosen))
            }),
            Instruction::ChooseMode { modes, .. } => {
                modes.iter().flat_map(|m| &m.effect).any(requires)
            }
            Instruction::Repeat { body, .. } => body.iter().any(requires),
            _ => false,
        }
    }
    line.ast
        .iter()
        .any(|ability| matches!(ability, AbilityAST::Activated(a) if a.effect.iter().any(requires)))
}

/// CR 106.12, 605.1b. Only a tap-symbol mana activation matches.
/// The controller of that activation receives the mana and makes any
/// output choice. A type determined by the original output is not a
/// printed color symbol.
fn tap_trigger(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
) -> Option<fineprint_dsl::ability::AbilityAST> {
    let (subject, instruction) = text.strip_prefix("whenever ")?.split_once(" for mana, ")?;
    let (kind, receiver, mine) = if let Some(kind) = subject.strip_prefix("you tap ") {
        (kind, "add ", true)
    } else if let Some(kind) = subject.strip_prefix("a player taps ") {
        (kind, "that player adds ", false)
    } else {
        (
            subject.strip_suffix(" is tapped")?,
            "its controller adds ",
            false,
        )
    };
    let (object, noun) = if let Some(noun) = kind.strip_prefix("enchanted ") {
        if mine
            || receiver != "its controller adds "
            || !matches!(
                noun,
                "land" | "forest" | "creature" | "artifact" | "permanent"
            )
        {
            return None;
        }
        let mut filter = selection::filter(noun, false)?;
        filter.as_object_mut()?.remove("zones");
        (
            json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,{"pred":"SAME_AS","ref":"ENCHANTED"}]}),
            noun,
        )
    } else {
        let noun = kind
            .strip_prefix("a ")
            .or_else(|| kind.strip_prefix("an "))?;
        let mut filter = selection::filter(noun, false)?;
        if mine {
            filter.as_object_mut()?.remove("zones");
            filter = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]});
        }
        (filter, noun)
    };
    let output = instruction.strip_prefix(receiver)?;
    let output = output.strip_prefix("an additional ").unwrap_or(output);
    let mut filters = json!({"tappedForMana":true});
    let player = json!({"ref":"THAT_PLAYER"});
    let choices = output
        .strip_prefix("one mana of any type that ")
        .and_then(|s| s.strip_suffix(" produced"));
    let mut effect = if let Some(referent) = choices {
        if referent != noun
            && referent != "permanent"
            && !(referent == "land"
                && (noun.ends_with(" land")
                    || noun.split(", ").all(|t| {
                        matches!(
                            t.trim_start_matches("or "),
                            "forest" | "island" | "mountain" | "swamp" | "plains"
                        )
                    })))
        {
            return None;
        }
        filters["matchProducedType"] = json!(true);
        let modes=["W","U","B","R","G","C"].map(|color|{
            let params=if color=="C" {json!({"mana":"{C}"})} else {json!({"chosenColor":color})};
            json!({"id":color,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}]})
        });
        json!({"op":"CHOOSE_MODE","min":1,"max":1,"modes":modes})
    } else {
        let fixed = !output.is_empty()
            && output
                .as_bytes()
                .chunks(3)
                .all(|unit| matches!(unit, [b'{', b'w' | b'u' | b'b' | b'r' | b'g' | b'c', b'}']));
        if !fixed
            && output != "one mana of any color"
            && output
                .strip_suffix(" mana in any combination of colors")
                .and_then(quantity)
                .is_none()
        {
            return None;
        }
        mana_instruction(vocab, &format!("add {output}"))?
    };
    if effect["op"] == "CHOOSE_MODE" {
        effect["chooser"] = player.clone();
        for mode in effect["modes"].as_array_mut()? {
            for item in mode["effect"].as_array_mut()? {
                if item["op"] != "NATIVE_EFFECT" {
                    return None;
                }
                item["params"]["player"] = player.clone();
            }
        }
    } else if effect["op"] == "NATIVE_EFFECT" {
        effect["params"]["player"] = player;
    } else {
        return None;
    }
    serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":id,"textSpan":span,
        "isManaAbility":true,"trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":object,"filters":filters}},
        "effect":[effect]})).ok()
}

/// CR 106.6. Keep the payment purpose explicit. A subtype must be
/// a vocabulary entry in both the singular and the plural phrasing.
fn spending_type(kind: &str) -> Option<String> {
    if let Some(subtype) = kind
        .strip_suffix(" creature")
        .or_else(|| kind.strip_suffix(" creatures"))
    {
        let predicate = selection::typed_card(subtype)?;
        let name = predicate["value"]["name"].as_str()?;
        if predicate["pred"] != "HAS_SUBTYPE"
            || !fineprint_dsl::vocab::RulesVocabulary::bundled()
                .ok()?
                .subtypes_of("Creature")
                .any(|candidate| candidate == name)
        {
            return None;
        }
        return Some(format!("creature:{}", name.to_ascii_lowercase()));
    }
    let predicate = selection::typed_card(kind)?;
    if predicate["pred"] == "IS_CREATURE" {
        return Some("creature".into());
    }

    let name = predicate["value"]["name"].as_str()?;
    match predicate["pred"].as_str()? {
        "HAS_CARD_TYPE" => Some(name.to_ascii_lowercase()),
        "HAS_SUBTYPE" => Some(format!("subtype:{}", name.to_ascii_lowercase())),
        _ => None,
    }
}

// CR 106.6, 107.3, 202.2. A qualification on a whole spell
// is distinct from a card type or the cost being paid.
fn restricted_spell(phrase: &str) -> Option<String> {
    let clause = phrase
        .strip_prefix("spells with ")
        .or_else(|| phrase.strip_prefix("a spell with "))?;
    if let Some(count) = clause.strip_prefix("exactly ").and_then(|s| {
        s.strip_suffix(" colors")
            .or_else(|| s.strip_suffix(" color"))
    }) {
        let n = quantity(count)?;
        return (1..=5).contains(&n).then(|| format!("spell:colors:{n}"));
    }
    if matches!(clause, "{x} in their mana costs" | "{x} in its mana cost") {
        return Some("spell:has-x".into());
    }
    let keyword = fineprint_dsl::vocab::RulesVocabulary::bundled()
        .ok()?
        .keyword_abilities
        .iter()
        .find(|k| k.name.eq_ignore_ascii_case(clause))?;
    Some(format!("spell:keyword:{}", keyword.id.to_ascii_lowercase()))
}

fn spend_only(text: &str) -> Option<String> {
    if let Some(spell) = text.strip_prefix("cast ")
        && let Some(tag) = restricted_spell(spell)
    {
        return Some(tag);
    }
    if let Some(kind) = text.strip_prefix("activate abilities of ") {
        let key = spending_type(kind.strip_suffix(" sources").unwrap_or(kind))?;
        return Some(format!("ability:{key}"));
    }
    let clause = text.strip_prefix("cast ")?;
    if matches!(
        clause,
        "a spell that's one or more colors without {x} in its mana cost"
            | "spells that are one or more colors without {x} in their mana costs"
    ) {
        return Some("spell:colored-without-x".into());
    }
    if clause == "spells with flashback from a graveyard" {
        return Some("spell:graveyard-flashback".into());
    }
    let (spell, ability) = clause
        .split_once(" or activate ")
        .map_or((clause, None), |(spell, ability)| (spell, Some(ability)));
    let kind = if let Some(plural) = spell.strip_suffix(" spells") {
        plural
    } else {
        spell
            .strip_suffix(" spell")?
            .split_once(' ')
            .filter(|(article, _)| matches!(*article, "a" | "an"))?
            .1
    };
    let key = match kind {
        "multicolored" | "legendary" | "noncreature" | "kicked" => kind.to_owned(),
        _ => spending_type(kind)?,
    };
    if let Some(clause) = ability {
        if clause == "an ability" && key == "artifact" {
            return Some("artifact:spell-or-any-ability".into());
        }
        let source = clause.strip_prefix("abilities of ")?;
        let source = source.strip_suffix(" sources").unwrap_or(source);
        if spending_type(source)? != key {
            return None;
        }
        Some(format!("{key}:spell-or-ability"))
    } else {
        Some(format!("spell:{key}"))
    }
}

// CR 106.6. Each item in a coordinated list permits one payment
// purpose. Keep every qualifier on its own arm. In particular, a
// subtype plus "creature" must not become two alternative predicates.
pub(super) fn spending_groups(text: &str) -> Option<Value> {
    // CR 106.6, 116.2, 602. A special action differs from
    // activating the named keyword or an ability of a typed object.
    if let Some(object) = text
        .strip_prefix("turn ")
        .and_then(|s| s.strip_suffix(" face up"))
    {
        return Some(json!(match object {
            "a permanent" | "permanents" => "special:face-up",
            "a creature" | "creatures" => "special:creature-up",
            _ => return None,
        }));
    }
    if let Some((spell, action)) = text
        .split_once(" or to turn ")
        .or_else(|| text.split_once(" or turn "))
    {
        if spell != "cast face-down spells" {
            return None;
        }
        let flip = spending_groups(&format!("turn {action}"))?;
        return Some(json!(["spell:face-down", flip]));
    }
    if let Some(tag) = spend_only(text) {
        return Some(json!(tag));
    }
    // Two independently qualified spell groups. A qualifier never
    // migrates to the other branch of the disjunction.
    if let Some((a, b)) = text
        .strip_prefix("cast ")
        .and_then(|s| s.split_once(" or spells with "))
    {
        let left = restricted_spell(a)?;
        let right = restricted_spell(&format!("spells with {b}"))?;
        return (left != right).then(|| json!([left, right]));
    }
    let normalize = text
        .replace(", and ", ", ")
        .replace(", or ", ", ")
        .replace(" and/or ", " or ")
        .replace(" or to activate ", " or activate ")
        .replace(" and activate ", " or activate ")
        .replace(" and to activate ", " or activate ");
    let article = |s: &str| {
        s.strip_prefix("an ")
            .or_else(|| s.strip_prefix("a "))
            .map(str::to_owned)
    };
    let mut tags = Vec::new();
    let mut add = |purpose: &str, noun: &str| -> Option<()> {
        let kind = match (purpose, noun) {
            (
                "spell",
                "multicolored" | "legendary" | "noncreature" | "colorless" | "historic"
                | "permanent" | "kicked",
            ) => noun.to_owned(),
            ("spell", "legendary creature") => "legendary-creature".into(),
            (_, "creature of the chosen type" | "creature source of the chosen type") => {
                "creature-of-chosen-type".into()
            }
            (_, "outlaw" | "outlaws") => "outlaw".into(),
            ("ability", "colorless") => "colorless".into(),
            // Both qualities belong to the one spell or source.
            _ if noun.starts_with("colorless ") => {
                let kind = spending_type(noun.strip_prefix("colorless ")?)?;
                if !kind.starts_with("subtype:") {
                    return None;
                }
                format!("colorless:{kind}")
            }
            _ => spending_type(noun)?,
        };
        let tag = format!("{purpose}:{kind}");
        if tags.len() >= 12 || tags.contains(&tag) {
            return None;
        }
        tags.push(tag);
        Some(())
    };
    let (spells, abilities) = if let Some(ability) = normalize.strip_prefix("activate ") {
        if let Some((ability, spell)) = ability.split_once(" or cast ") {
            (Some(spell), Some(ability))
        } else {
            (None, Some(ability))
        }
    } else {
        let clause = normalize.strip_prefix("cast ")?;
        clause
            .split_once(" or activate ")
            .map_or((Some(clause), None), |(a, b)| (Some(a), Some(b)))
    };
    if let Some(spells) = spells {
        let phrase = if let Some(phrase) = spells.strip_suffix(" spells") {
            phrase.to_owned()
        } else {
            article(spells)?
                .replace(" spell of the chosen type", " of the chosen type spell")
                .strip_suffix(" spell")?
                .replace(" spell or an ", " or ")
                .replace(" spell or a ", " or ")
        };
        for name in phrase.split(", ").flat_map(|s| s.split(" or ")) {
            add("spell", name)?;
        }
    }
    if let Some(abilities) = abilities {
        if abilities == "an ability" || abilities == "abilities" {
            tags.push("ability".into());
        } else if let Some(keyword) = abilities
            .strip_suffix(" abilities")
            .map(str::to_owned)
            .or_else(|| article(abilities.strip_suffix(" ability")?))
        {
            let tag = match keyword.as_str() {
                "equip" => "ability:keyword:equip",
                "power-up" => "ability:keyword:power_up",
                "crew" => "ability:keyword:crew",
                _ => return None,
            };
            tags.push(tag.into());
        } else {
            let phrase = if let Some(kinds) = abilities.strip_prefix("abilities of ") {
                kinds.strip_suffix(" sources").unwrap_or(kinds).to_owned()
            } else {
                let kind = article(abilities.strip_prefix("an ability of ")?)?;
                kind.strip_suffix(" source").unwrap_or(&kind).to_owned()
            };
            for name in phrase.split(", ").flat_map(|s| s.split(" or ")) {
                add("ability", name)?;
            }
        }
    }
    match tags.len() {
        1 => Some(json!(tags[0])),
        2..=12 => Some(json!(tags)),
        _ => None,
    }
}

// CR 608.2h. Never promote a malformed expression to the fixed tap
// path. The referenced fee and cardinality are checked again by the host.
fn paid_mana_factor(input: &str, text: &str) -> Option<fineprint_dsl::expr::ValueExpressionAST> {
    use pest::Parser;
    // CR 608.2h. A sacrificed source is read from the battlefield
    // immediately before its departure, never from its new identity.
    if matches!(input, "sacrifice ~" | "{t}, sacrifice ~")
        && (matches!(text, "~'s power" | "~'s toughness")
            || text
                .strip_prefix("the number of ")
                .and_then(|s| s.strip_suffix(" counters on ~"))
                .is_some_and(|kind| {
                    !kind.is_empty()
                        && kind.bytes().all(|b| {
                            b.is_ascii_alphabetic() || matches!(b, b'+' | b'-' | b'/' | b'0'..=b'9')
                        })
                }))
    {
        return mana_factor(text);
    }
    let (bonus, expression) = if let Some((n, rest)) = text.split_once(" plus ") {
        let n = quantity(n)?;
        if !(1..=4096).contains(&n) {
            return None;
        }
        (Some(n), rest)
    } else {
        (None, text)
    };
    let part = super::semantic::Core::parse(Rule::paid_object_value, expression)
        .ok()?
        .next()?;
    if part.as_str() != expression {
        return None;
    }
    let fee = match expression.split_whitespace().nth(1)? {
        "sacrificed" => "sacrifice ",
        "discarded" => "discard ",
        "exiled" => "exile ",
        _ => return None,
    };
    let mut items = input.split(", ").filter(|item| !item.starts_with('{'));
    if !items.next()?.starts_with(fee) || items.next().is_some() {
        return None;
    }
    let val = super::semantic::Targets::default().expression(part, None)?;
    let node = if let Some(n) = bonus {
        json!({"MATH":{"op":"ADD","lhs":{"LITERAL":n},"rhs":val}})
    } else {
        val
    };
    serde_json::from_value(node).ok()
}

// CR 106.4, 605.3b. Resolve only public counts in this path. In
// particular, an unrecognized suffix is never a valid aggregate.
fn mana_factor(text: &str) -> Option<fineprint_dsl::expr::ValueExpressionAST> {
    use pest::Parser;
    let value = if let Some(group) = text.strip_prefix("the number of ") {
        if let Some((what, scope)) = group
            .strip_prefix("different ")
            .and_then(|rest| rest.split_once(" among "))
        {
            let attr = match what {
                "power" | "powers" => "POWER",
                "toughness" | "toughnesses" => "TOUGHNESS",
                "mana value" | "mana values" => "MANA_VALUE",
                "name" | "names" => "NAME",
                "color" | "colors" => "COLOR",
                _ => return None,
            };
            json!({"DISTINCT":{"attr":attr,"selector":selection::live_filter(scope,false)?}})
        } else {
            super::statics::collection(group)?
        }
    } else if let Some(attr) = text
        .strip_prefix("~'s ")
        .filter(|a| matches!(*a, "power" | "toughness"))
    {
        json!({"ATTR":{"ref":"SELF","attr":attr.to_ascii_uppercase()}})
    } else if matches!(
        text,
        "the amount of life you gained this turn" | "the amount of life you lost this turn"
    ) {
        super::statics::collection(&text.replace("the amount of", "1"))?
    } else {
        let rule = if text.starts_with("your devotion to ") {
            Rule::stat_value
        } else {
            Rule::power_aggregate
        };
        let pair = super::semantic::Core::parse(rule, text).ok()?.next()?;
        if pair.as_str() != text {
            return None;
        }
        super::statics::stat_value(pair)?
    };
    let public = |zones: &Value| *zones == json!(["BATTLEFIELD"]) || *zones == json!(["GRAVEYARD"]);
    if public(&value["COUNT"]["zones"])
        || public(&value["AGGREGATE"]["selector"]["zones"])
        || public(&value["DISTINCT"]["selector"]["zones"])
        || value["PLAYER_ATTR"]["attr"].get("DEVOTION").is_some()
        || value["HISTORY"].get("CARDS_DRAWN_THIS_TURN").is_some()
        || value["MEMORY"] == "source.counters"
        || (value["ATTR"]["ref"] == "SELF"
            && (value["ATTR"]["attr"].get("COUNTERS").is_some()
                || matches!(value["ATTR"]["attr"].as_str(), Some("POWER" | "TOUGHNESS"))))
        || matches!(
            value["MEMORY"].as_str(),
            Some(
                "controller.basicLandTypes"
                    | "controller.totalPower"
                    | "controller.greatestPower"
                    | "controller.partySize"
                    | "controller.attackedOpponents"
            )
        )
        || value["HISTORY"].get("LIFE_GAINED_THIS_TURN").is_some()
        || value["HISTORY"].get("LIFE_LOST_THIS_TURN").is_some()
    {
        return serde_json::from_value(value).ok();
    }
    None
}

// CR 106.6. A spend condition travels with the unit, including when
// the source is gone. A triggered "when" clause has different timing.
// CR 106.6a, 603.7. A separate delayed trigger belongs to each unit.
fn spend_trigger(text: &str) -> Option<String> {
    let (subject, consequence) = text.split_once(", ")?;
    let filter = if let Some(mv) = subject
        .strip_prefix("a spell with mana value ")
        .and_then(|mv| mv.strip_suffix(" or greater"))
    {
        format!("spell:mv-ge:{}", quantity(mv)?)
    } else if subject == "a spell" {
        "spell".to_owned()
    } else if subject == "your leader" {
        "spell:own-leader".to_owned()
    } else {
        spend_only(&format!("cast {subject}"))?
    };
    let consequence = consequence.strip_prefix("you ").unwrap_or(consequence);
    let (verb, n) = consequence.split_once(' ')?;
    let amount = match verb {
        "gain" => quantity(n.strip_suffix(" life")?)?,
        "draw" => quantity(
            n.strip_suffix(" cards")
                .or_else(|| n.strip_suffix(" card"))?,
        )?,
        "scry" | "surveil" => quantity(n)?,
        _ => return None,
    };
    (amount > 0).then(|| format!("trigger:{verb}:{amount}:{filter}"))
}

fn spend_benefit(text: &str) -> Option<(&str, String)> {
    if let Some((base, trigger)) = text.split_once(". when you spend this mana to cast ") {
        return Some((base, spend_trigger(trigger)?));
    }
    if let Some(base) = text.strip_suffix(", and that spell can't be countered")
        && let Some((_, restriction)) = base.split_once(". spend this mana only to cast ")
        && !restriction.contains("activate ")
    {
        return Some((base, "uncounterable".into()));
    }
    let (base, cond) = text.split_once(". if ")?;
    let subject = cond.strip_prefix("any of ").unwrap_or(cond);
    let subject = subject
        .strip_prefix("that mana is spent on ")
        .or_else(|| subject.strip_prefix("this mana is spent on "))?;
    if subject == "an instant or sorcery spell, that spell can't be countered" {
        return Some((base, "instant_or_sorcery_uncounterable".into()));
    }
    let (subject, tail) = subject.split_once(" spell, ")?;
    let kind = match tail {
        "it gains haste" | "that spell gains haste" => "creature_haste",
        "it gains haste until end of turn" | "that spell gains haste until end of turn" => {
            "creature_haste_turn"
        }
        _ => return None,
    };
    let creature = subject
        .strip_prefix("a ")
        .or_else(|| subject.strip_prefix("an "))?;
    match spending_type(creature)?.as_str() {
        "creature" => Some((base, kind.into())),
        other => Some((base, format!("{kind}:{}", other.strip_prefix("creature:")?))),
    }
}

// CR 105.4, 106.1b. Separate the subject of the color choice from
// the choice itself. A card in a graveyard never supplies a permanent.
fn palette_subject(group: &str) -> Option<Value> {
    let group = group
        .strip_prefix("a ")
        .or_else(|| group.strip_prefix("an "))
        .unwrap_or(group);
    if let Some(cards) = group.strip_suffix(" in your graveyard") {
        let kind = if matches!(cards, "card" | "cards") {
            ""
        } else {
            cards
                .strip_suffix(" cards")
                .or_else(|| cards.strip_suffix(" card"))?
        };
        let predicate = selection::typed_card(kind)?;
        return Some(
            json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[predicate,{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}),
        );
    }
    if group.contains('~') || group.contains("chosen ") || group.contains("that ") {
        return None;
    }
    // A shared adjective in a coordinated class applies to both nouns.
    // Select their union, so an object of both types is read only once.
    if let Some((first, last)) = group
        .strip_suffix(" you control")
        .and_then(|s| s.split_once(" and "))
    {
        let prefix = ["legendary ", "monocolored ", "multicolored ", "snow "]
            .into_iter()
            .find(|word| first.starts_with(word))
            .unwrap_or_default();
        if last.contains(' ') || first.strip_prefix(prefix)?.contains(' ') {
            return None;
        }
        return selection::filter(&format!("{first} or {prefix}{last} you control"), false);
    }
    selection::filter(group, false)
}

fn palette_ability(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    id: &str,
    span: (u32, u32),
    input: &str,
    output: &str,
) -> Option<fineprint_dsl::ability::AbilityAST> {
    use fineprint_dsl::ability::{AbilityAST, CostAST};
    let scope = if output
        == "choose a color. add an amount of mana of that color equal to your devotion to that color"
    {
        None
    } else if let Some(group) = output
        .strip_prefix("for each color among ")
        .and_then(|g| g.strip_suffix(", add one mana of that color"))
    {
        Some(("eachColorAmong", palette_subject(group)?))
    } else {
        let group = output
            .strip_prefix("add one mana of any color among ")
            .or_else(|| {
                output
                    .strip_prefix("choose a color of ")
                    .and_then(|g| g.strip_suffix(". add one mana of that color"))
            })?;
        Some(("colorAmong", palette_subject(group)?))
    };
    let mut node = super::semantic::compile(
        vocab,
        id,
        span,
        None,
        &format!("{input}: add {{c}}."),
        (None, None),
    )?;
    let AbilityAST::Activated(a) = &mut node else {
        return None;
    };
    if !matches!(
        a.cost.as_slice(),
        [CostAST::TapSource]
            | [CostAST::PayMana { .. }, CostAST::TapSource]
            | [CostAST::TapSource, CostAST::PayLife { .. }]
    ) {
        return None;
    }
    let modes=["W","U","B","R","G"].into_iter().zip(["white","blue","black","red","green"]).map(|(symbol,name)|{
        let mut op=json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"chosenColor":symbol}});
        if let Some((key,selector))=&scope {
            op["params"][*key]=selector.clone();
        }else{
            op=json!({"op":"REPEAT","times":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":[{"name":name}]}}},"body":[op]});
        }
        json!({"id":symbol,"effect":[op]})
    }).collect::<Vec<_>>();
    a.effect = serde_json::from_value(
        json!([{"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]),
    )
    .ok()?;
    Some(node)
}

/// Whether the sentences after a mana ability only say when it can be activated, with no limit
/// that its outputs would have to share.
fn condition_only(timing: &str) -> bool {
    timing.starts_with(". activate only ")
        && !timing.contains(" once")
        && !timing.contains(" twice")
        && !timing.contains(". this ")
}

/// CR 903.4. A chosen color is not a mana symbol printed on the card.
pub(super) fn mana_choices(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
) -> Option<Vec<fineprint_dsl::ability::AbilityAST>> {
    mana_branches(vocab, id, span, text, false)
}

pub(super) fn mana_branches(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    shared_limit: bool,
) -> Option<Vec<fineprint_dsl::ability::AbilityAST>> {
    use fineprint_dsl::{ability::AbilityAST, effect::Instruction};
    let text = text.strip_suffix('.').unwrap_or(text);
    if text.starts_with("whenever ") {
        return Some(vec![tap_trigger(vocab, id, span, text)?]);
    }
    if let Some((input, output)) = text.split_once(": ")
        && let Some(node) = palette_ability(vocab, id, span, input, output)
    {
        return Some(vec![node]);
    }
    // CR 106.4. One decision fixes the color for every unit.
    let normalized;
    let text = if let Some((cost, tail)) = text.split_once(": choose a color. add ") {
        let value = if let Some(group) = tail.strip_prefix("one mana of that color for each ") {
            format!("the number of {group}")
        } else {
            tail.strip_prefix("an amount of mana of that color equal to ")?
                .to_string()
        };
        normalized = format!("{cost}: add x mana of any one color, where x is {value}");
        &normalized
    } else {
        text
    };
    let (text, timing) = if let Some(first) = [". activate ", ". this ability costs "]
        .into_iter()
        .filter_map(|k| text.find(k))
        .min()
    {
        (&text[..first], text[first..].to_owned())
    } else {
        (text, String::new())
    };
    let (text, benefit) = if let Some((base, key)) = spend_benefit(text) {
        // Only supported fixed or chosen outputs receive this benefit.
        let (action, _) = base.split_once(". ").unwrap_or((base, ""));
        let (_, output) = mana_parts(action)?;
        if !matches!(output, "one mana of any color" | "one mana of any type")
            && !(output.starts_with('{') && output.ends_with('}') && !output.contains(' '))
        {
            return None;
        }
        (base, Some(key))
    } else {
        (text, None)
    };
    // CR 605.3b, 608.2h. "Instead" replaces the entire production,
    // preserving a single tap and only the chosen branch's prompt.
    if let Some((base, gate)) = text
        .strip_prefix("{t}: add ")
        .and_then(|line| line.split_once(". if "))
        && (gate.contains(" instead") || gate.contains("you gain "))
    {
        use pest::Parser;
        let (condition, result) = gate.rsplit_once(", ")?;
        let predicate = super::semantic::Core::parse(Rule::condition, condition)
            .ok()?
            .next()?;
        if predicate.as_str() != condition {
            return None;
        }
        let check = trigger::resolution_condition(predicate, false, |_| None)?;
        let controls = |check: &Value| {
            check["pred"] == "CONTROLS"
                && check["selector"]["zones"] == json!(["BATTLEFIELD"])
                && check.get("player").is_none()
        };
        // CR 607.2a. The cards exiled with the source are public like the battlefield.
        let supported = controls(&check)
            || check["op"] == "AND"
                && check["conditions"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().all(controls))
            || check["pred"] == "COMPARE"
                && check["rhs"]["LITERAL"].as_u64().is_some()
                && (check["lhs"]["COUNT"]["zones"] == json!(["BATTLEFIELD"])
                    || check["lhs"]["COUNT"]["conditions"][0]["ref"] == "LINKED"
                    || check["lhs"]["ATTR"]["ref"] == "SELF"
                        && check["lhs"]["ATTR"]["attr"]["COUNTERS"].is_string());
        if !supported {
            return None;
        }
        let output = |raw: &str| -> Option<Value> {
            if !raw
                .bytes()
                .all(|c| c.is_ascii_lowercase() || matches!(c, b' ' | b'{' | b'}'))
                || raw.contains("if ")
            {
                return None;
            }
            let op = immediate_output(vocab, &format!("add {raw}"))?;
            let fixed = |op: &Value| {
                op["id"] == "native.mana.add"
                    && op["params"].as_object().is_some_and(|p| {
                        p.keys().all(|k| {
                            matches!(k.as_str(), "mana" | "amount" | "player" | "chosenColor")
                        })
                    })
            };
            if fixed(&op)
                || op["modes"].as_array().is_some_and(|modes| {
                    modes.iter().all(|mode| {
                        mode["effect"]
                            .as_array()
                            .is_some_and(|effects| effects.iter().all(fixed))
                    })
                })
            {
                Some(op)
            } else {
                None
            }
        };
        let effect = if let Some(replaced) = result
            .strip_prefix("add ")
            .and_then(|s| s.strip_suffix(" instead"))
            .or_else(|| result.strip_prefix("instead add "))
        {
            json!([{"op":"IF","cond":check,"then":[output(replaced)?],"else":[output(base)?]}])
        } else {
            let life = result.strip_prefix("you gain ")?.strip_suffix(" life")?;
            let n = quantity(life)?;
            if n == 0 {
                return None;
            }
            json!([output(base)?,{"op":"IF","cond":check,"then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}}]}])
        };
        let AbilityAST::Activated(mut a) = super::semantic::compile(
            vocab,
            id,
            span,
            None,
            &format!("{{t}}: add {{c}}{timing}."),
            (None, None),
        )?
        else {
            return None;
        };
        a.effect = serde_json::from_value(effect).ok()?;
        return Some(vec![AbilityAST::Activated(a)]);
    }
    // CR 605.3b. Use the normal effect grammar, then admit only the
    // mandatory, immediate controller/source effects handled by the mana host.
    let (text, follow_up) = if let Some((action, tail)) = text.split_once(". ")
        && let Some((input, _)) = mana_parts(action)
        && !uses_stack(input)
        && !tail.starts_with("spend this mana ")
        && !tail.starts_with("this mana ")
    {
        if let Some(kind) = tail
            .strip_prefix("if there are no ")
            .and_then(|t| t.strip_suffix(" counters on ~, sacrifice it"))
        {
            let paid = input
                .strip_prefix("{t}, remove ")?
                .strip_suffix(" from ~")?;
            let (n, counter) = paid.split_once(' ')?;
            if quantity(n)? == 0
                || !(counter == format!("{kind} counter") || counter == format!("{kind} counters"))
            {
                return None;
            }
            let instruction=serde_json::from_value(json!({"op":"IF",
                "cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind}}},"rhs":{"LITERAL":0}},
                "then":[{"op":"SACRIFICE","selector":{"ref":"SELF"},"player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
            })).ok()?;
            (action, Some(vec![instruction]))
        } else {
            let AbilityAST::Spell(body) =
                super::semantic::compile(vocab, id, span, None, &format!("{tail}."), (None, None))?
            else {
                return None;
            };
            if body.targets.is_some()
                || body.modes.is_some()
                || body.effect.is_empty()
                || body.effect.iter().any(|effect| {
                    !matches!(
                        effect,
                        Instruction::Draw { .. }
                            | Instruction::GainLife { .. }
                            | Instruction::DealDamage { .. }
                            | Instruction::PutCounters { .. }
                    ) && !(matches!(effect, Instruction::CreateContinuousEffect { .. })
                        && matches!(
                            tail,
                            "~ doesn't untap during your next untap step"
                                | "~ doesn't untap during its controller's next untap step"
                        ))
                })
            {
                return None;
            }
            (action, Some(body.effect))
        }
    } else {
        (text, None)
    };
    let (text, restriction) = if let Some((action, suffix)) = text.split_once(". ") {
        let param = match suffix {
            "this mana can't be spent to cast a nonartifact spell"
            | "this mana can't be spent to cast nonartifact spells" => {
                ("exceptNonartifactSpells", json!(true))
            }
            "spend this mana only to activate abilities" => ("spendOnly", json!("ability")),
            "spend this mana only to cast spells" => ("spendOnly", json!("spell")),
            "spend this mana only to cast an instant or sorcery spell"
            | "spend this mana only to cast instant and sorcery spells"
            | "spend this mana only to cast instant or sorcery spells" => {
                ("spendOnly", json!("spell:instant-or-sorcery"))
            }
            "spend this mana only to cast artifact spells or activate abilities of artifacts"
            | "spend this mana only to cast an artifact spell or activate an ability of an artifact source"
            | "spend this mana only to cast an artifact spell or activate an ability of an artifact" => {
                ("spendOnly", json!("artifact:spell-or-ability"))
            }
            "spend this mana only to cast a creature spell of the chosen type"
            | "spend this mana only to cast creature spells of the chosen type" => {
                ("spendOnly", json!("spell:creature-of-chosen-type"))
            }
            "spend this mana only to cast spells of the chosen type"
            | "spend this mana only to cast a spell of the chosen type" => {
                ("spendOnly", json!("spell:of-chosen-type"))
            }
            "spend this mana only to cast a spell from your graveyard"
            | "spend this mana only to cast spells from your graveyard" => {
                ("spendOnly", json!("spell:graveyard"))
            }
            "this mana can't be spent to cast spells from your hand" => {
                ("spendOnly", json!("except-hand-spells"))
            }
            "spend this mana only to cast a spell from exile"
            | "spend this mana only to cast spells from exile" => {
                ("spendOnly", json!("spell:exile"))
            }
            "spend this mana only to cast your leader" => ("spendOnly", json!("spell:own-leader")),
            "spend this mana only to cast face-down spells" => {
                ("spendOnly", json!("spell:face-down"))
            }
            _ => (
                "spendOnly",
                spending_groups(suffix.strip_prefix("spend this mana only to ")?)?,
            ),
        };
        (action, Some(param))
    } else {
        (text, None)
    };
    let (input, output) = mana_parts(text)?;
    // A number followed by one printed symbol describes repetitions
    // of that symbol. Never multiply a mixed output or a mana cost.
    let repeated = output.split_once(' ').and_then(|(times, symbol)| {
        let n = quantity(times)?;
        if !(1..=4096).contains(&n)
            || !matches!(symbol, "{w}" | "{u}" | "{b}" | "{r}" | "{g}" | "{c}")
        {
            return None;
        }
        Some(symbol.repeat(n as usize))
    });
    let output = repeated.as_deref().unwrap_or(output);
    if input.contains("card with mana value x") {
        return None;
    }
    if let Some(production) = output.strip_suffix(" could produce") {
        if follow_up.is_some() || restriction.is_some() || !timing.is_empty() {
            return None;
        }
        let paid_life = input
            .strip_prefix("{t}, pay ")
            .and_then(|s| s.strip_suffix(" life"))
            .and_then(quantity);
        if input != "{t}" && !paid_life.is_some_and(|n| n > 0) {
            return None;
        }
        let (what, group) = production.split_once(" that ")?;
        let count = match what {
            "one mana of any color" => 5,
            "one mana of any type" => 6,
            _ => return None,
        };
        let filter = match group {
            "a land you control" => "LAND_YOU_CONTROL",
            "a land an opponent controls" => "LAND_OPPONENT_CONTROLS",
            "a basic land you control" => "BASIC_LAND_YOU_CONTROL",
            "a gate you control" => "GATE_YOU_CONTROL",
            _ => return None,
        };
        let mut node = super::semantic::compile(
            vocab,
            id,
            span,
            None,
            &format!("{input}: add {{c}}."),
            (None, None),
        )?;
        let AbilityAST::Activated(a) = &mut node else {
            return None;
        };
        let modes=["W","U","B","R","G","C"].into_iter().take(count).map(|color|{
            let mut params=if color=="C" {json!({"mana":"{C}"})}else{json!({"chosenColor":color})};
            params["onlyProducedBy"]=json!(filter);
            json!({"id":color,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params}]})
        }).collect::<Vec<_>>();
        a.effect=serde_json::from_value(json!([{"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}])).ok()?;
        return Some(vec![node]);
    }
    if output == "one mana of any color in your leader's color identity" {
        if input != "{t}" || follow_up.is_some() || restriction.is_some() || !timing.is_empty() {
            return None;
        }
        let mut node =
            super::semantic::compile(vocab, id, span, None, "{t}: add {c}.", (None, None))?;
        let AbilityAST::Activated(a) = &mut node else {
            return None;
        };
        let modes = ["W", "U", "B", "R", "G"].map(|color| {
            json!({"id":color,"effect":[{
            "op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"chosenColor":color,"onlyLeaderColor":true}}]})
        });
        a.effect = serde_json::from_value(json!([{"op":"CHOOSE_MODE","min":1,"max":1,
            "chooser":{"ref":"CONTROLLER"},"modes":modes}]))
        .ok()?;
        return Some(vec![node]);
    }
    // The two outputs share the same tap cost. The second is determined
    // by entry memory and can never open a second color prompt.
    if let Some(printed) = output.strip_suffix(" or one mana of the chosen color") {
        if input != "{t}"
            || follow_up.is_some()
            || restriction.is_some()
            || !timing.is_empty()
            || !matches!(printed, "{w}" | "{u}" | "{b}" | "{r}" | "{g}" | "{c}")
        {
            return None;
        }
        let fixed = super::semantic::compile(
            vocab,
            &format!("{id}.mana.printed"),
            span,
            None,
            &format!("{{t}}: add {printed}."),
            (None, None),
        )?;
        let mut choices = mana_choices(vocab, id, span, "{t}: add one mana of the chosen color.")?;
        choices.insert(0, fixed);
        return Some(choices);
    }
    let stored = output
        .strip_suffix(" mana of the chosen color")
        .and_then(quantity)
        .filter(|n| (1..=10).contains(n));
    let chosen = stored.is_some();
    if chosen && (input != "{t}" || follow_up.is_some() || !timing.is_empty()) {
        return None;
    }
    let variable = input
        .strip_prefix("{t}, remove any number of ")
        .and_then(|s| s.strip_suffix(" counters from ~"));
    let tap_input = input == "{t}"
        || input.strip_suffix(", {t}").is_some_and(|m| {
            m.starts_with('{') && ManaCostDSL::parse(&m.to_ascii_uppercase()).is_ok()
        });
    let (distribution, expression) =
        if let Some(rest) = output.strip_prefix("x mana in any combination of ") {
            match rest.split_once(", where x is ") {
                Some((list, expr)) => (Some(list), Some(expr)),
                None => (Some(rest), None),
            }
        } else {
            (
                None,
                output.strip_prefix("x mana of any one color, where x is "),
            )
        };
    let spends_counters = input
        .split_once(", remove x ")
        .is_some_and(|(fee, counters)| {
            counters.ends_with(" counters from ~")
                && (fee == "{t}"
                    || fee.starts_with('{')
                        && ManaCostDSL::parse(&fee.to_ascii_uppercase()).is_ok())
        });
    let (output, repetitions) = if let Some(expr) = expression {
        if follow_up.is_some() {
            return None;
        }
        let factor = if tap_input {
            mana_factor(expr)?
        } else {
            paid_mana_factor(input, expr)?
        };
        ("one mana of any color", Some(factor))
    } else if (output == "x mana of any one color" || distribution.is_some())
        && spends_counters
        && follow_up.is_none()
    {
        (
            "one mana of any color",
            Some(fineprint_dsl::expr::ValueExpressionAST::X),
        )
    } else if let Some(counter) = variable {
        let (unit, group) = output.split_once(" for each ")?;
        let (unit, count) = if let Some((first, repeated)) =
            unit.split_once(", then add an additional ")
        {
            if first != repeated {
                return None;
            }
            (
                first,
                serde_json::from_value(json!({"MATH":{"op":"ADD","lhs":"X","rhs":{"LITERAL":1}}}))
                    .ok()?,
            )
        } else {
            (unit, fineprint_dsl::expr::ValueExpressionAST::X)
        };
        if counter.contains(' ')
            || group.strip_suffix(" counter removed this way") != Some(counter)
            || unit.len() != 3
            || !unit.starts_with('{')
            || follow_up.is_some()
        {
            return None;
        }
        (unit, Some(count))
    } else if let Some((unit, expression)) = output
        .strip_prefix("an amount of ")
        .and_then(|s| s.split_once(" equal to "))
    {
        if follow_up.is_some() || !matches!(unit, "{w}" | "{u}" | "{b}" | "{r}" | "{g}" | "{c}") {
            return None;
        }
        let factor = if tap_input {
            mana_factor(expression)?
        } else if spends_counters {
            let bonus = quantity(expression.strip_prefix("x plus ")?)?;
            if !(1..=4096).contains(&bonus) {
                return None;
            }
            serde_json::from_value(json!({"MATH":{"op":"ADD","lhs":"X","rhs":{"LITERAL":bonus}}}))
                .ok()?
        } else {
            paid_mana_factor(input, expression)?
        };
        (unit, Some(factor))
    } else if let Some((unit, group)) = output.split_once(" for each ") {
        if !tap_input || !unit.starts_with('{') || unit.contains(' ') || follow_up.is_some() {
            return None;
        }
        (unit, Some(mana_factor(&format!("the number of {group}"))?))
    } else {
        (output, None)
    };
    let prefix = if let Some(counter) = variable {
        format!("{{t}}, remove x {counter} counters from ~: ")
    } else if input.is_empty() {
        String::new()
    } else {
        format!("{input}: ")
    };
    // CR 106.1b. Distinct distributions of a fixed quantity of mana,
    // never permutations of the same mana. Bound the branch count at 126.
    let distinct = output.ends_with(" mana of different colors");
    let mut colors = vec!["{w}", "{u}", "{b}", "{r}", "{g}"];
    let combination = output.split_once(" mana in any combination of ");
    let named = distribution
        .or(combination.map(|(_, s)| s))
        .filter(|s| *s != "colors");
    if let Some(list) = named {
        let (head, last) = list.split_once(" and/or ")?;
        let mut names = if let Some(head) = head.strip_suffix(',') {
            let names = head.split(", ").collect::<Vec<_>>();
            if names.len() < 2 {
                return None;
            }
            names
        } else {
            vec![head]
        };
        names.push(last);
        let mut unique = std::collections::BTreeSet::new();
        if !names
            .iter()
            .all(|name| colors.contains(name) && unique.insert(*name))
        {
            return None;
        }
        colors = names;
    }
    let mix = if let Some((n, _)) = combination {
        let max = if colors.len() <= 3 { 10 } else { 5 };
        Some(quantity(n).filter(|n| (1..=max).contains(n))?)
    } else {
        output
            .strip_suffix(" mana of different colors")
            .and_then(quantity)
            .filter(|n| (1..=5).contains(n))
    };
    let count = stored.or_else(|| {
        output
            .strip_suffix(" mana of any one color")
            .or_else(|| output.strip_suffix(" mana of any color"))
            .and_then(quantity)
    });
    let symbols = if (repeated.is_some()
        || benefit.is_some()
        || follow_up.is_some()
        || restriction.is_some()
        || repetitions.is_some())
        && output.starts_with('{')
        && !output.contains(" or ")
    {
        vec![output]
    } else if mix.is_some() || chosen || repetitions.is_some() {
        if !spends_counters {
            tap_outputs(&format!("{prefix}add one mana of any color."))?;
        }
        colors
    } else {
        tap_outputs(text)?
    };
    let multiple = symbols.len() > 1;
    let mut actions = symbols
        .into_iter()
        .map(|symbol| {
            let suffix = symbol.replace(['{', '}'], "");
            let action = if multiple {
                format!("{id}.mana.{suffix}")
            } else {
                id.to_owned()
            };
            let mut node = super::semantic::compile(
                vocab,
                &action,
                span,
                None,
                &format!("{prefix}add {symbol}{timing}."),
                (None, None),
            )?;
            let instructions = match &mut node {
                AbilityAST::Activated(a)
                    if a.base.is_mana_ability == Some(true) || stack_production(a) =>
                {
                    &mut a.effect
                }
                AbilityAST::Spell(a) => &mut a.effect,
                _ => return None,
            };
            let [Instruction::NativeEffect(effect)] = instructions.as_mut_slice() else {
                return None;
            };
            if let Some((key, value)) = &restriction {
                effect.params.insert((*key).into(), value.clone());
            }
            if let Some(key) = &benefit {
                effect
                    .params
                    .insert("spellBenefit".into(), key.clone().into());
            }
            if chosen {
                effect.params.insert("onlyChosenColor".into(), true.into());
            }
            // CR 903.4. Retain explicitly printed mana symbols. The
            // unprinted choices for "any color" contribute no identity.
            if named.is_none()
                && let Some(count) = count.or(mix.map(|_| 1))
            {
                effect.params.remove("mana")?;
                effect.params.remove("amount");
                effect
                    .params
                    .insert("chosenColor".into(), suffix.to_ascii_uppercase().into());
                *instructions = vec![Instruction::NativeEffect(effect.clone()); count as usize];
            }
            Some(node)
        })
        .collect::<Option<Vec<_>>>()?;
    // CR 605.3b, 608.2d. A player can see the result of a sacrifice or
    // discard before choosing a color. Keep the activation and its use
    // count atomic. Leave the existing fixed tap/filter planner intact.
    let resource = input.strip_prefix("{t}, ").unwrap_or(input);
    if ((input.ends_with("{q}") || shared_limit) && multiple)
        || mix.is_some()
        || ((repetitions.is_some()
            || benefit.is_some()
            || follow_up.is_some()
            || uses_stack(input)
            || !timing.is_empty() && !(condition_only(&timing) && count.unwrap_or(1) == 1))
            && multiple)
        || multiple
            && resource.split(", ").any(|cost| {
                [
                    "tap ",
                    "sacrifice ",
                    "discard ",
                    "pay ",
                    "remove ",
                    "mill ",
                    "exile ",
                    "collect evidence ",
                    "forage",
                    "exert ",
                ]
                .iter()
                .any(|prefix| cost.starts_with(prefix))
            })
    {
        use fineprint_dsl::{
            effect::InstructionMode,
            expr::{PlayerSelectorAST, ReferenceAST},
        };
        let mut first = actions.first()?.clone();
        let (base, effects) = match &mut first {
            AbilityAST::Activated(a) => (&mut a.base, &mut a.effect),
            AbilityAST::Spell(a) => (&mut a.base, &mut a.effect),
            _ => return None,
        };
        base.ability_id = id.into();
        let mut modes = actions
            .drain(..)
            .map(|node| {
                let (base, effect) = match node {
                    AbilityAST::Activated(a) => (a.base, a.effect),
                    AbilityAST::Spell(a) => (a.base, a.effect),
                    _ => return None,
                };
                Some(InstructionMode {
                    id: base.ability_id.rsplit('.').next()?.to_ascii_uppercase(),
                    condition: None,
                    targets: None,
                    effect,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        if let Some(mix) = mix {
            let colors = modes.clone();
            for _ in 1..mix {
                let mut combined = Vec::new();
                for mode in modes {
                    let start = colors.iter().position(|c| mode.id.ends_with(&c.id))?;
                    for next in &colors[start + usize::from(distinct)..] {
                        let mut branch = mode.clone();
                        branch.id.push_str(&next.id);
                        branch.effect.extend_from_slice(&next.effect);
                        combined.push(branch);
                    }
                }
                modes = combined;
            }
        }
        *effects = vec![Instruction::ChooseMode {
            random: None,
            hidden: None,
            chooser: PlayerSelectorAST::Ref(ReferenceAST::Controller),
            min: 1,
            max: 1,
            modes,
        }];
        actions.push(first);
    }
    if let Some(times) = repetitions {
        let [AbilityAST::Activated(a)] = actions.as_mut_slice() else {
            return None;
        };
        if distribution.is_none()
            && let [Instruction::ChooseMode { modes, .. }] = a.effect.as_mut_slice()
        {
            for mode in modes {
                let body = std::mem::take(&mut mode.effect);
                mode.effect = vec![Instruction::Repeat {
                    with_x: None,
                    times: times.clone(),
                    body,
                }];
            }
        } else {
            let body = std::mem::take(&mut a.effect);
            a.effect = vec![Instruction::Repeat {
                times,
                body,
                with_x: None,
            }];
        }
    }
    if let Some(tail) = follow_up {
        let [AbilityAST::Activated(ability)] = actions.as_mut_slice() else {
            return None;
        };
        ability.effect.extend(tail);
        if stack_production(ability) {
            ability.base.is_mana_ability = Some(false);
        }
    }
    Some(actions)
}

impl super::semantic::Targets {
    // CR 611.2c, 702.34. Affected graveyard objects are fixed when
    // the effect resolves. A later move creates a different object.
    pub(super) fn flashback_grant(&mut self, subject: Pair<'_, Rule>) -> Option<Value> {
        let cards = if subject.as_rule() == Rule::flashback_set {
            let kinds = subject
                .as_str()
                .strip_prefix("each ")?
                .strip_suffix(" card")?
                .replace(" and ", " or ");
            let allowed = selection::typed_card(&kinds)?;
            json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
                {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},allowed
            ]})
        } else {
            let body = subject.as_str().strip_prefix("target ")?;
            if !matches!(
                body,
                "instant or sorcery card" | "instant card" | "sorcery card"
            ) {
                return None;
            }
            self.graveyard(subject, " in your graveyard")?
        };
        Some(
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
            "effects":[{"type":"CHAR","affected":cards,"layer":"6",
                "modification":{"op":"ADD_KEYWORD","keyword":"FLASHBACK","params":{"costFromMana":true}}}]}),
        )
    }

    // CR 106.1b, 605.1, 608.2d. Evaluate the quantity once. A choice
    // of any one color applies to every unit. "A or B for each" lets
    // the controller select a color separately for each occurrence.
    pub(super) fn scaled_mana(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        source: &str,
        scale: Pair<'_, Rule>,
    ) -> Option<Value> {
        let text = scale.as_str();
        let tail = source.strip_prefix("add ")?.strip_prefix(text)?;
        let mut parts = scale.into_inner();
        let factor = parts.next_back()?;
        if factor.as_rule() == Rule::quantity_mana {
            return self.counted_mana(vocab, factor, tail);
        }
        let times = if factor.as_rule() == Rule::multiplier {
            self.recipient_scale(json!({"LITERAL":1}), Some(factor), None)?
        } else {
            self.expression(factor, None)?
        };
        if text.starts_with("x mana of any one color, ") {
            let mut choice = mana_instruction(vocab, &format!("add one mana of any color{tail}"))?;
            for mode in choice["modes"].as_array_mut()? {
                let given = mode["effect"].take();
                given.as_array()?;
                mode["effect"] = json!([{"op":"REPEAT","times":times,"body":given}]);
            }
            return Some(choice);
        }
        let unit = parts.next()?.as_str();
        let mut action = format!("add {unit}");
        if let Some(second) = parts.next() {
            action.push_str(" or ");
            action.push_str(second.as_str());
        }
        if parts.next().is_some() {
            return None;
        }
        action.push_str(tail);
        let production = mana_instruction(vocab, &action)?;
        Some(json!({"op":"REPEAT","times":times,"body":[production]}))
    }
}

/// CR 605.1a-b. A resolving spell or ordinary trigger may produce
/// mana as part of a larger sequence. Preserve the whole output choice.
pub(super) fn mana_instruction(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    source: &str,
) -> Option<Value> {
    // CR 106.4. The retention rule follows each unit of this output,
    // including the branch the controller selects during resolution.
    if let Some(action) =
        source.strip_suffix(". until end of turn, you don't lose this mana as steps and phases end")
    {
        let mut output = immediate_output(vocab, action)?;
        let mark = |op: &mut Value| -> Option<()> {
            if op["id"] != "native.mana.add" {
                return None;
            }
            op["params"]["keepUntil"] = json!("END_OF_TURN");
            Some(())
        };
        if output["op"] == "CHOOSE_MODE" {
            for mode in output["modes"].as_array_mut()? {
                for op in mode["effect"].as_array_mut()? {
                    mark(op)?;
                }
            }
        } else {
            mark(&mut output)?;
        }
        return Some(output);
    }
    immediate_output(vocab, source)
}
fn immediate_output(vocab: &fineprint_dsl::vocab::RulesVocabulary, source: &str) -> Option<Value> {
    use fineprint_dsl::ability::AbilityAST;
    let symbols = source.strip_prefix("add ")?;
    if !symbols.is_empty()
        && symbols.as_bytes().chunks(3).all(|symbol| {
            matches!(
                symbol,
                [b'{', b'w' | b'u' | b'b' | b'r' | b'g' | b'c', b'}']
            )
        })
    {
        return Some(
            json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":symbols.to_ascii_uppercase(),"amount":1,"player":{"ref":"CONTROLLER"}}}),
        );
    }
    let actions = mana_choices(vocab, "output", (0, 0), source)?;
    let [AbilityAST::Spell(spell)] = actions.as_slice() else {
        return None;
    };
    let [op] = spell.effect.as_slice() else {
        return None;
    };
    serde_json::to_value(op).ok()
}

/// Actions with complete instruction lowering. Other macros still require
/// their own parameters, targeting rules or runtime behavior.
pub(super) fn executable(keyword: &str) -> bool {
    matches!(
        keyword,
        "INVESTIGATE"
            | "BEHOLD"
            | "LEARN"
            | "RECRUIT"
            | "OPEN_A_VENUE"
            | "ROLL_TO_VISIT_YOUR_VENUES"
            | "TRAVEL"
            | "ASSEMBLE"
            | "PROLIFERATE"
            | "SCRY"
            | "SURVEIL"
            | "MONSTROSITY"
            | "ADAPT"
            | "BOLSTER"
            | "SUPPORT"
            | "ENDURE"
            | "TIME_TRAVEL"
            | "MANIFEST_DREAD"
            | "EXERT"
            | "SUSPECT"
            | "DETAIN"
            | "EXPLORE"
            | "DISCOVER"
            | "INCUBATE"
            | "AMASS"
            | "BLIGHT"
            | "EMPOWER_ALLY"
            | "EARTHBEND"
            | "AIRBEND"
            | "HEAL"
            | "GOAD"
            | "CONNIVE"
            | "MANIFEST"
            | "CLOAK"
            | "THE_RING_TEMPTS_YOU"
            | "VENTURE_INTO_THE_DUNGEON"
            | "POPULATE"
            | "TRANSFORM"
            | "CONVERT"
    )
}

fn action(keyword: &str, params: Value) -> Option<Value> {
    let mut node = json!({"kind":"KEYWORD","abilityId":"action","keyword":keyword});
    if !params.is_null() {
        node["params"] = params;
    }
    let instance = serde_json::from_value(node).ok()?;
    let ops = fineprint_core::keywords::expand_action(&instance).ok()?;
    match ops.as_slice() {
        [] => None,
        [op] => serde_json::to_value(op).ok(),
        // Preserve the whole macro in an instruction position, e.g. under MAY.
        _ => Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":ops})),
    }
}

impl super::semantic::Targets {
    /// CR 701.38. Count votes by option, independent of the order in which
    /// the resolution clauses refer to those options.
    pub(super) fn vote(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner();
        let labels = [parts.next()?.as_str(), parts.next()?.as_str()];
        if labels[0] == labels[1] {
            return None;
        }
        let tail = parts.next()?;
        let mut out = vec![
            json!({"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"controllerFirst":true,
          "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"MODE","candidates":{"ENUM":labels}},
          "store":"resolution.vote"}),
        ];
        let count = |label: &str| -> Option<Value> {
            let n = labels.iter().position(|name| *name == label)?;
            Some(json!({"MEMORY":format!("resolution.vote.count.{n}")}))
        };
        if tail.as_rule() == Rule::vote_majority {
            let mut branches = tail.into_inner();
            let winner = branches.next()?.as_str();
            let then = branches.next()?;
            let other = branches.next()?.as_str();
            let otherwise = branches.next()?;
            if winner == other {
                return None;
            }
            // Neither branch may take local antecedents from the other.
            let initial = self.slots.len();
            let yes = self.sequence(vocab, then)?;
            self.track_subject(initial, Rule::guarded, "");
            let no = self.sequence(vocab, otherwise)?;
            out.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":count(winner)?,"rhs":count(other)?},"then":yes,"else":no}));
        } else {
            let mut seen = std::collections::BTreeSet::new();
            for item in tail.into_inner() {
                let prefix = item.as_rule() == Rule::vote_per_label;
                let mut pieces = item.clone().into_inner();
                let name = if prefix {
                    pieces.next()?
                } else {
                    pieces.next_back()?
                }
                .as_str();
                if !seen.insert(name) {
                    return None;
                }
                let amount = count(name)?;
                if prefix {
                    let body = self.sequence(vocab, pieces.next()?)?;
                    out.push(json!({"op":"REPEAT","times":amount,"body":body}));
                } else {
                    // Compile the whole clause, then scale only operations
                    // with a numeric count. Never repeat a single event.
                    let basic = pieces.next()?;
                    let mut op = self.instruction(vocab, basic)?;
                    let key = match op["op"].as_str()? {
                        "GAIN_LIFE" | "LOSE_LIFE" => "amount",
                        "DRAW" | "MILL" | "DISCARD" | "PUT_COUNTERS" | "CREATE_TOKEN" => "count",
                        _ => return None,
                    };
                    op[key].get("LITERAL")?;
                    op[key] = json!({"MATH":{"op":"MUL","lhs":op[key],"rhs":amount}});
                    out.push(op);
                }
            }
        }
        Some(out)
    }

    /// CR 701.30b-d. Choosing an opponent is not targeting. Announce
    /// any actual target in the consequence even if the clash may be lost.
    pub(super) fn clash(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut parts = pair.into_inner();
        let params = match parts.next()?.as_str() {
            "an opponent" => Value::Null,
            "defending player" if self.event => json!({"opponent":{"ref":"DEFENDING_PLAYER"}}),
            _ => return None,
        };
        let mut out = vec![action("CLASH", params)?];
        if let Some(win) = parts.next() {
            let mut test = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
                "lhs":{"MEMORY":"action.clash.won"},"rhs":{"LITERAL":1}},"then":self.sequence(vocab,win)?});
            if let Some(loss) = parts.next() {
                test["else"] = Value::Array(self.sequence(vocab, loss)?);
            }
            out.push(test);
        }
        Some(out)
    }
}

/// Stands for X while a macro that takes a number is expanded. No text can print it.
const UNDEFINED: u32 = 1_000_003;

/// The number of a keyword action, or the stand-in of an X that the text defines (CR 107.3i).
fn counted_action(n: &str) -> Option<u32> {
    if n == "x" {
        Some(UNDEFINED)
    } else {
        quantity(n)
    }
}

/// The expanded action with X in the place of its stand-in.
fn undefined_count(n: &str, mut op: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(map) if map.get("LITERAL").is_some_and(|n| *n == UNDEFINED) => {
                *v = json!("X");
            }
            Value::Object(map) => map.values_mut().for_each(walk),
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => (),
        }
    }
    if n == "x" {
        walk(&mut op);
    }
    op
}

/// CR 701.35a, 701.37a, 701.39a, 701.41a, 701.43a, 701.44b, 701.46a,
/// 701.47a, 701.49a, 701.56a, 701.57b, 701.62a, 701.63a.
pub(super) fn keyword_action(
    source: &str,
    targets: &mut super::semantic::Targets,
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
) -> Option<Value> {
    if source.starts_with("behold ") {
        return action("BEHOLD", json!({"quality":behold_selector(source)?}));
    }
    // CR 701.66a. Bind the land when the ability is put onto the stack.
    if let Some(n) = source.strip_prefix("earthbend ") {
        return action(
            "EARTHBEND",
            json!({"n":counted_action(n)?,"objects":targets.reference("target land you control")?}),
        )
        .map(|op| undefined_count(n, op));
    }
    if let Some(n) = source.strip_prefix("empower ally ") {
        return Some(json!({"op":"EMPOWER_ALLY","n":amount(n)?}));
    }
    let repeated = if let Some(action) = source.strip_suffix(" once") {
        Some((action, json!({"LITERAL":1})))
    } else if let Some(action) = source.strip_suffix(" twice") {
        Some((action, json!({"LITERAL":2})))
    } else if let Some(s) = source.strip_suffix(" times") {
        let (action, n) = s.rsplit_once(' ')?;
        Some((action, amount(n)?))
    } else {
        None
    };
    if let Some((action, times)) = repeated {
        // Only productions without targets accept the repetition suffix.
        let body = keyword_action(action, targets, vocab)?;
        return Some(json!({"op":"REPEAT","times":times,"body":[body]}));
    }
    match source {
        "chaos ensues" => return Some(json!({"op":"CHAOS_ENSUES"})),
        "proliferate" => return Some(json!({"op":"PROLIFERATE"})),
        "populate" => return Some(json!({"op":"POPULATE"})),
        "the ring tempts you" => return Some(json!({"op":"RING_TEMPTS"})),
        "venture into the dungeon" => return Some(json!({"op":"VENTURE"})),
        "assemble a device" => return action("ASSEMBLE", Value::Null),
        "time travel"
        | "manifest dread"
        | "learn"
        | "investigate"
        | "recruit"
        | "open a venue"
        | "roll to visit your venues"
        | "travel" => {
            return action(&source.replace(' ', "_").to_ascii_uppercase(), Value::Null);
        }
        _ => {}
    }
    if let Some(actor) = source.strip_suffix(" connives") {
        return Some(json!({"op":"CONNIVE","objects":targets.reference(actor)?}));
    }
    if let Some((actor, n)) = source.split_once(" connives ") {
        return Some(json!({"op":"CONNIVE","objects":targets.reference(actor)?,"n":amount(n)?}));
    }
    if let Some(actor) = source.strip_suffix(" explores") {
        return Some(json!({"op":"EXPLORE","objects":targets.reference(actor)?}));
    }
    if let Some((actor, n)) = source.split_once(" endures ") {
        return action(
            "ENDURE",
            json!({"n":counted_action(n)?,"objects":targets.reference(actor)?}),
        )
        .map(|op| undefined_count(n, op));
    }
    let (name, tail) = source.split_once(' ')?;
    let keyword = name.to_ascii_uppercase();
    match name {
        "discover" | "incubate" | "blight" => Some(json!({"op":keyword,"n":amount(tail)?})),
        "amass" => {
            let (subtype, n) = tail
                .rsplit_once(' ')
                .map_or((None, tail), |(t, n)| (Some(t), n));
            let mut op = json!({"op":"AMASS","n":amount(n)?});
            if let Some(word) = subtype {
                let kind = vocab.subtypes_of("Creature").find(|k| {
                    k.eq_ignore_ascii_case(word)
                        || word
                            .strip_suffix('s')
                            .is_some_and(|s| k.eq_ignore_ascii_case(s))
                })?;
                if kind != "Zombie" {
                    op["subtype"] = json!(kind);
                }
            }
            Some(op)
        }
        "monstrosity" if tail == "x" => action("MONSTROSITY", json!({"n":"X"})),
        "monstrosity" | "bolster" | "adapt" | "endure" => {
            action(&keyword, json!({"n":counted_action(tail)?})).map(|op| undefined_count(tail, op))
        }
        "manifest" | "cloak" if tail == "the top card of your library" => {
            Some(json!({"op":keyword,"objects":{
            "zones":["LIBRARY"],"count":{"LITERAL":1},"ordering":{"by":"ZONE_POSITION","direction":"ASC"},
            "pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}))
        }
        "goad" => Some(json!({"op":"GOAD","objects":targets.reference(tail)?})),
        // CR 701.64a.
        "harness" if tail == "~" => action("HARNESS", json!({"objects":{"ref":"SELF"}})),
        "exert" | "suspect" | "detain" | "airbend" | "heal" => {
            action(&keyword, json!({"objects":targets.reference(tail)?}))
        }
        // CR 701.41a. Allocate targets on the enclosing ability before
        // resolution. The generic support macro alone cannot bind a slot.
        "support" => {
            let max = quantity(tail).filter(|n| *n > 0)?;
            let slot = targets.slots.len();
            let selector = selection::filter("creature", true)?;
            targets
                .slots
                .push(json!({"slot":slot,"min":0,"max":max,"selector":selector}));
            Some(
                json!({"op":"PUT_COUNTERS","objects":{"ref":"TARGET","slot":slot},"kind":"+1/+1","count":{"LITERAL":1}}),
            )
        }
        _ => None,
    }
}

fn at_threshold(
    item: &fineprint_dsl::ability::AbilityAST,
    gate: &Value,
) -> Option<fineprint_dsl::ability::AbilityAST> {
    let mut inner = serde_json::to_value(item).ok()?;
    if !inner["functionsIn"].is_null() && inner["functionsIn"] != json!(["BATTLEFIELD"]) {
        return None;
    }
    match inner["kind"].as_str()? {
        "STATIC" => {
            if !inner["effects"].as_array()?.iter().all(|e| {
                e["type"] == "RULE"
                    || e["type"] == "CHAR"
                        && matches!(e["layer"].as_str(), Some("6" | "7b" | "7c" | "7d"))
            }) {
                return None;
            }
            inner["condition"] = if inner["condition"].is_null() {
                gate.clone()
            } else {
                json!({"op":"AND","conditions":[gate,inner["condition"]]})
            };
        }
        // CR 604.2, 614.1a. It replaces events of other objects only while its condition holds.
        "REPLACEMENT" if inner["match"]["affected"]["ref"] != "SELF" => {
            inner["condition"] = if inner["condition"].is_null() {
                gate.clone()
            } else {
                json!({"op":"AND","conditions":[gate,inner["condition"]]})
            };
        }
        "TRIGGERED" | "ACTIVATED" | "KEYWORD" => {
            let id = format!("{}.level", inner["abilityId"].as_str()?);
            let mut wrapper = json!({"kind":"STATIC","abilityId":id,"condition":gate,
                            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                              "modification":{"op":"ADD_ABILITY","ability":inner}}]});
            if !inner["textSpan"].is_null() {
                wrapper["textSpan"] = inner["textSpan"].clone();
            }
            inner = wrapper;
        }
        _ => return None,
    }
    serde_json::from_value(inner).ok()
}

/// CR 711.1–6 and 722.1–4. Consume the structural markers only after
/// every section has been compiled. A failed group must never leave an
/// unconditional version of its abilities in a partially parsed card.
pub(super) fn lower_sections(
    record: &crate::import::normalize::NormalizedCardRecord,
    face: &mut crate::tokenize::TokenizedFace,
    printed: (Option<&str>, Option<&str>),
    lines: &mut [super::ParsedAbility],
) {
    if !face.truncated
        && let Some(lowered) = compile_sections(record, face, printed, lines)
    {
        lines.clone_from_slice(&lowered);
        for input in &mut face.abilities {
            input.section = None;
        }
        face.sections.clear();
    } else {
        for (line, input) in lines.iter_mut().zip(&face.abilities) {
            if input.section.is_some() {
                line.ast.clear();
                line.mode_costs.clear();
                line.required_native.clear();
                line.confidence = 0;
                line.residue = input.original.clone();
            }
        }
    }
}

fn compile_sections(
    record: &crate::import::normalize::NormalizedCardRecord,
    face: &crate::tokenize::TokenizedFace,
    printed: (Option<&str>, Option<&str>),
    lines: &[super::ParsedAbility],
) -> Option<Vec<super::ParsedAbility>> {
    use crate::{
        layout::{LayoutOutcome, map_layout},
        tokenize::SectionKind,
    };
    use fineprint_dsl::{ability::AbilityAST, card::LayoutBehavior};
    let LayoutOutcome::Mapped(layout) = map_layout(record).ok()? else {
        return None;
    };
    let (key, counter) = match layout.behavior {
        LayoutBehavior::Station if (1..=2).contains(&face.sections.len()) => ("STATION", "charge"),
        LayoutBehavior::Leveler if face.sections.len() == 2 => ("LEVEL_UP", "level"),
        _ => return None,
    };
    let anchor = lines
        .iter()
        .zip(&face.abilities)
        .position(|(line, input)| {
            input.section.is_none()
                && matches!(&line.ast[..], [AbilityAST::Keyword(k)] if k.keyword == key)
        })?;
    let stats = match printed {
        (Some(p), Some(t)) => Some((p.parse::<i64>().ok()?, t.parse::<i64>().ok()?)),
        (None, None) if counter == "charge" => None,
        _ => return None,
    };
    let mut result = lines.to_vec();
    let mut last = None;
    for (i, section) in face.sections.iter().enumerate() {
        let (min, max) = match (&section.kind, counter) {
            (SectionKind::Station { threshold }, "charge")
                if last.is_none_or(|n| n < *threshold) =>
            {
                (*threshold, None)
            }
            (
                SectionKind::LevelBand {
                    min,
                    max: Some(max),
                },
                "level",
            ) if i == 0 && min <= max => (*min, Some(*max)),
            (SectionKind::LevelBand { min, max: None }, "level")
                if i == 1 && min.checked_sub(1) == last =>
            {
                (*min, None)
            }
            _ => return None,
        };
        last = Some(max.unwrap_or(min));
        let mut gate =
            json!({"pred":"HAS_COUNTER","kind":counter,"cmp":"GE","value":{"LITERAL":min}});
        if let Some(max) = max {
            gate = json!({"op":"AND","conditions":[gate,{"pred":"HAS_COUNTER","kind":counter,"cmp":"LE","value":{"LITERAL":max}}]});
        }
        let mut has_body = false;
        for (line, input) in result.iter_mut().zip(&face.abilities) {
            if input.section != Some(i) {
                continue;
            }
            if line.ast.is_empty() || !line.mode_costs.is_empty() || !line.residue.is_empty() {
                return None;
            }
            let played = line.supports_native();
            line.ast = line
                .ast
                .iter()
                .map(|a| at_threshold(a, &gate))
                .collect::<Option<_>>()?;
            // An ability that the section grants has its own instructions, as in any other grant.
            if played {
                line.required_native = native_dependencies(&line.ast);
            }
            has_body = true;
        }
        // Printed station stats are stored on the face when the final
        // band has the only power/toughness box. Earlier boxes and both
        // level bands are represented by separate text lines.
        let final_box = counter == "charge" && i + 1 == face.sections.len();
        let pt = if let Some(text) = &section.pt {
            let (p, t) = text.split_once('/')?;
            let pair = (p.trim().parse::<i64>().ok()?, t.trim().parse::<i64>().ok()?);
            if final_box && stats.is_some_and(|value| value != pair) {
                return None;
            }
            Some(pair)
        } else if final_box {
            stats
        } else if counter == "level" {
            return None;
        } else {
            None
        };
        if let Some((power, toughness)) = pt {
            let mut effects = vec![];
            if counter == "charge" {
                effects.push(json!({"type":"CHAR","layer":"4","affected":{"ref":"SELF"},"modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}));
            }
            effects.push(json!({"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":{"op":"SET_BASE_PT","power":{"LITERAL":power},"toughness":{"LITERAL":toughness}}}));
            let anchor_line = &mut result[anchor];
            let span = serde_json::to_value(anchor_line.ast.first()?).ok()?;
            anchor_line.ast.push(serde_json::from_value(json!({"kind":"STATIC","abilityId":format!("f0a{anchor}.box{i}"),"textSpan":span["textSpan"],"condition":gate,"effects":effects})).ok()?);
        } else if !has_body {
            return None;
        }
    }
    Some(result)
}

/// CR 717.2–4. Standalone level bars govern every ability until the next
/// bar. Never treat an unrecognized line as a level cost or free ability.
pub(super) fn class_lines(
    face: &crate::tokenize::TokenizedFace,
    f: usize,
    lines: &mut [super::ParsedAbility],
) {
    if face.truncated || !face.sections.is_empty() {
        return;
    }
    let headers: Vec<_> = face
        .abilities
        .iter()
        .enumerate()
        .filter_map(|(i, ability)| {
            let text =
                crate::tokenize::render_tokens(&ability.body.tokens, "~").to_ascii_lowercase();
            let (fee, level) = text.split_once(": level ")?;
            Some((i, fee.to_ascii_uppercase(), level.to_string()))
        })
        .collect();
    let [(a, _, two), (b, _, three)] = headers.as_slice() else {
        return;
    };
    if two != "2" || three != "3" || a + 1 >= *b || b + 1 >= lines.len() {
        return;
    }
    for (index, fee, level) in &headers {
        let input = &face.abilities[*index];
        if input.anchor.is_some()
            || !fee.starts_with('{')
            || fee.contains('X')
            || ManaCostDSL::parse(fee).is_err()
        {
            return;
        }
        let key = format!("class.level.{level}");
        let tokens = input.body.tokens.tokens();
        let span: Option<Vec<_>> = [tokens.first(), tokens.last()]
            .into_iter()
            .map(|t| {
                t?.id()
                    .strip_prefix('t')?
                    .parse::<u32>()
                    .ok()?
                    .checked_sub(1)
            })
            .collect();
        let Some(span) = span else { return };
        let gate = json!({"pred":"HAS_DESIGNATION","kind":key});
        let mut eligible = json!({"op":"NOT","condition":gate});
        if level == "3" {
            eligible = json!({"op":"AND","conditions":[{"pred":"HAS_DESIGNATION","kind":"class.level.2"},eligible]});
        }
        let Ok(ast) = serde_json::from_value(
            json!({"kind":"ACTIVATED","abilityId":format!("f{f}a{index}"),"textSpan":span,"timing":"SORCERY",
            "cost":[{"cost":"PAY_MANA","mana":fee}],"activateOnlyIf":eligible,
            "effect":[{"op":"SET_DESIGNATION","kind":key,"to":{"ref":"SELF"},"value":true}]}),
        ) else {
            return;
        };
        let line = &mut lines[*index];
        line.ast = vec![ast];
        line.confidence = 100;
        line.residue.clear();
        let end = if level == "2" { *b } else { lines.len() };
        for (line, source) in lines[index + 1..end]
            .iter_mut()
            .zip(&face.abilities[index + 1..end])
        {
            let gated: Option<Vec<_>> = line
                .ast
                .iter()
                .map(|item| {
                    if !line.mode_costs.is_empty() {
                        return None;
                    }
                    at_threshold(item, &gate)
                })
                .collect();
            if let Some(nodes) = gated {
                line.ast = nodes;
            } else {
                line.ast.clear();
                line.mode_costs.clear();
                line.required_native.clear();
                line.residue = source.original.clone();
                line.confidence = 0;
            }
        }
    }
}

impl super::semantic::Targets {
    // CR 601.2i, 701.6. Only the targeted version fixes an object
    // now. A cast condition observes the caster, never a later controller.
    pub(super) fn counter_guard(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner();
        let subject = parts.next()?;
        let mut effect = json!({"type":"RULE","kind":"PROHIBITION","action":"COUNTER"});
        if subject.as_rule() == Rule::spell_target {
            effect["objects"] = self.reference(subject.as_str())?;
        } else {
            let next = subject.as_rule() == Rule::next_spell;
            effect["players"] = json!({"ref":"CONTROLLER"});
            effect["objects"] = super::statics::spells(subject, false)?;
            effect[if next { "nextCast" } else { "castThisTurn" }] = json!(true);
        }
        let duration = if parts.next().is_some() {
            "UNTIL_END_OF_TURN"
        } else {
            "PERMANENT"
        };
        Some(
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":duration},"effects":[effect]}),
        )
    }

    // CR 601.2f, 611.2a. Spell qualities are checked later. The
    // recipient and any explicit amount are fixed at resolution.
    pub(super) fn temporary_price(&mut self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut parts = pair.into_inner().peekable();
        let spells = parts.next()?;
        let next = spells.as_rule() == Rule::next_spell;
        let objects = super::statics::spells(spells, false)?;
        let players = match parts.next_if(|p| p.as_rule() == Rule::player) {
            Some(p)
                if matches!(
                    p.as_str(),
                    "target player" | "target opponent" | "that player" | "that opponent"
                ) =>
            {
                self.reference(p.as_str())?
            }
            Some(_) => return None,
            None => json!({"ref":"CONTROLLER"}),
        };
        let duration = if parts.next_if(|p| p.as_rule() == Rule::price_turn).is_some() {
            "UNTIL_END_OF_TURN"
        } else {
            "PERMANENT"
        };
        let symbols = parts.next()?;
        let n = symbols.as_str();
        let kind = if parts.next()?.as_str() == "less" {
            "COST_REDUCTION"
        } else {
            "COST_INCREASE"
        };
        let amount = match (n, parts.next()) {
            ("x", Some(p)) => match p.into_inner().next() {
                Some(expr) => super::statics::stat_value(expr)?,
                None => json!({"ATTR":{"ref":"SELF","attr":"POWER"}}),
            },
            (_, None) if matches!(symbols.as_rule(), Rule::cost_mixed | Rule::cost_colors) => {
                Value::Null
            }
            (text, None) => amount(text)?,
            _ => return None,
        };
        let mut rule = json!({"type":"RULE","kind":kind,"players":players,"objects":objects});
        if amount.is_null() {
            rule["cost"] = super::statics::fixed_mana_price(&format!("{{{n}}}"))?;
        } else {
            rule["genericAmount"] = amount;
        }
        if next {
            rule["nextCast"] = json!(true);
        }
        Some(json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":duration},"effects":[rule]}))
    }
}

/// CR 113.6m. Whether an instruction moves the source out of its controller's graveyard, and no
/// earlier one puts it there. "Return ~ and target artifact card from your graveyard" does.
pub(super) fn moves_self_from_graveyard(body: &str) -> bool {
    // A quoted ability is the ability of another object, or works where that one says.
    let own = body.split('"').step_by(2).collect::<String>();
    if ["sacrifice ~", "destroy ~", "discard ~", "mill "]
        .iter()
        .any(|word| own.contains(word))
    {
        return false;
    }
    own.split(['.', ',']).any(|part| {
        let Some((action, _)) = part.split_once(" from your graveyard") else {
            return false;
        };
        let action = action.trim_start();
        let action = action.strip_prefix("if you do ").unwrap_or(action);
        let action = action.strip_prefix("then ").unwrap_or(action);
        let action = action.strip_prefix("you may ").unwrap_or(action);
        ["return ", "put ", "exile "]
            .iter()
            .find_map(|verb| action.strip_prefix(verb))
            .is_some_and(|objects| objects.split(" and ").any(|object| object == "~"))
    })
}

#[cfg(test)]
mod tests {
    use super::super::Grammar;
    use super::*;
    use crate::{import::normalize::normalize_card, tokenize::TokenizerConfig};
    use fineprint_dsl::vocab::RulesVocabulary;
    fn parse(text: &str) -> Value {
        let r = normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Artifact","mana_cost":"{1}","oracle_text":text})).unwrap();
        let card = Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&r);
        json!(card.abilities[0][0].ast)
    }

    /// REQ-ING-009. CR 602.1b. All predicates gate the activation.
    /// They do not make the resolving body optional.
    #[test]
    fn req_ing_009_activation_facts_are_checked_at_announcement() {
        for (guard, key) in [
            ("Synthetic Wage is blocked", "BLOCKED"),
            ("Synthetic Wage is attacking or blocking", "BLOCKING"),
            ("you own a card in exile", "EXILE"),
            (
                "you own at least three enchantment cards in exile",
                "Enchantment",
            ),
            ("there are no creature cards in your hand", "IS_CREATURE"),
            (
                "an opponent was dealt damage this turn",
                "history.opponentDealtDamageThisTurn",
            ),
            (
                "you attacked with three or more creatures this turn",
                "controller.declaredAttackers",
            ),
        ] {
            let text = format!("{{4}}: You gain 7 life. Activate only if {guard}.");
            let ast = parse(&text);
            assert!(
                ast[0]["activateOnlyIf"].to_string().contains(key),
                "{text}: {ast}"
            );
            assert_eq!(ast[0]["effect"][0]["op"], "GAIN_LIFE");
        }
        for guard in [
            "you control a card in exile",
            "you own two spells in exile",
            "you attacked with two or more creatures last turn",
            "you own an unknownxyz card in exile",
        ] {
            let text = format!("{{4}}: You gain 7 life. Activate only if {guard}.");
            assert_eq!(parse(&text), json!([]), "{text}");
        }
    }

    /// REQ-ING-009. Existence of one large group does not mean
    /// there are that many distinct names.
    #[test]
    fn req_ing_009_activation_facts_group_by_common_name() {
        let value = parse(
            "{5}: Draw two cards. Activate only if you control at least four lands with the same name.",
        );
        assert_eq!(
            value[0]["activateOnlyIf"]["lhs"]["MEMORY"],
            "controller.mostNamedLands"
        );
        let value = parse(
            "{4}: Draw two cards. Activate only if you control three or more artifacts with the same name.",
        );
        assert_eq!(value[0]["activateOnlyIf"]["rhs"]["LITERAL"], 3);
        assert_eq!(
            parse(
                "{3}: Draw two cards. Activate only if you control exactly three creatures with the same name."
            ),
            json!([])
        );
    }

    /// REQ-ING-009. CR 107.3a, 107.3b. A variable card quality
    /// is independent of the number of resources paid.
    #[test]
    fn exact_price_uses_mana_value_not_card_count() {
        let card = parse(
            "You may exile a white card with mana value X from your hand rather than pay this spell's mana cost.",
        );
        let alt = &card[0]["effects"][0];
        assert_eq!(alt["kind"], "ALT_COST_GRANT", "{card}");
        let fee = &alt["cost"][0];
        assert_eq!(fee["count"]["LITERAL"], 1);
        assert_eq!(fee["zone"], "HAND");
        assert_eq!(
            fee["selector"]["conditions"][1],
            json!({"pred":"MANA_VALUE","cmp":"EQ","value":"X"})
        );
        let action = parse("Discard a card with mana value X: You gain X life.");
        assert_eq!(action[0]["cost"][0]["selector"]["value"], "X", "{action}");
        let other = parse(
            "Exile an artifact card with mana value 5 from your graveyard: Draw three cards.",
        );
        assert_eq!(
            other[0]["cost"][0]["selector"]["conditions"][1]["value"]["LITERAL"], 5,
            "{other}"
        );
        for text in [
            "Discard a card with mana value X: Add {U}.",
            "Exile a card with mana value X from an opponent's hand: Draw three cards.",
        ] {
            assert!(parse(text).as_array().unwrap().is_empty(), "{text}");
        }
    }

    /// REQ-ING-008, REQ-ING-009. CR 605.3b, 608.2h.
    #[test]
    fn paid_mana_resolves_against_a_single_bound_object() {
        let spent = parse(
            "{T}, Sacrifice Synthetic Wage: Add X mana of any one color, where X is the number of spark counters on Synthetic Wage.",
        );
        assert_eq!(
            spent[0]["effect"][0]["modes"][0]["effect"][0]["times"]["ATTR"]["attr"]["COUNTERS"],
            "spark",
            "{spent}"
        );
        let a = parse(
            "{T}, Sacrifice a creature: Add an amount of {C} equal to the sacrificed creature's mana value.",
        );
        assert_eq!(
            a[0]["effect"][0]["times"]["MEMORY"], "cost.object.sacrificed.manaValue",
            "{a}"
        );
        let b = parse(
            "Sacrifice a creature: Add X mana of any one color, where X is two plus the sacrificed creature's power.",
        );
        let modes = &b[0]["effect"][0]["modes"];
        assert_eq!(modes.as_array().map(Vec::len), Some(5), "{b}");
        for mode in modes.as_array().unwrap() {
            assert_eq!(
                mode["effect"][0]["times"]["MATH"]["rhs"]["MEMORY"],
                "cost.object.sacrificed.power"
            );
        }
        for bad in [
            "{T}: Add an amount of {W} equal to the sacrificed creature's power.",
            "Discard a card: Add an amount of {W} equal to the sacrificed creature's power.",
            "Sacrifice a creature: Add an amount of {W} equal to the sacrificed creature's power twice.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-008, REQ-ING-009. CR 106.4, 605.3b.
    #[test]
    fn dynamic_amounts_use_public_counts_and_one_chosen_color() {
        for (line, key) in [
            (
                "{T}: Add an amount of {B} equal to the number of brick counters on Synthetic Wage.",
                "ATTR",
            ),
            (
                "{T}: Add an amount of {W} equal to your devotion to blue and red.",
                "PLAYER_ATTR",
            ),
            (
                "{T}: Add an amount of {C} equal to the greatest toughness among creatures you control.",
                "AGGREGATE",
            ),
            (
                "{T}: Add {C} for each card you've drawn this turn.",
                "HISTORY",
            ),
            ("{T}: Add {B} for each counter on Synthetic Wage.", "MEMORY"),
            (
                "{T}, Remove X charge counters from Synthetic Wage: Add an amount of {G} equal to X plus three.",
                "MATH",
            ),
        ] {
            let a = parse(line);
            assert!(a[0]["effect"][0]["times"].get(key).is_some(), "{line}: {a}");
        }
        let a = parse(
            "{T}: Choose a color. Add one mana of that color for each different power among creatures you control.",
        );
        let modes = &a[0]["effect"][0]["modes"];
        assert_eq!(modes.as_array().map(Vec::len), Some(5), "{a}");
        for mode in modes.as_array().unwrap() {
            assert_eq!(mode["effect"][0]["times"]["DISTINCT"]["attr"], "POWER");
        }
        for bad in [
            "{T}: Add an amount of {C} equal to your devotion to colorless.",
            "{T}: Add an amount of {U} equal to the number of cards in your hand.",
            "{T}: Choose a color. Add one mana of that color for each secret color among creatures you control.",
            "{T}: Add an amount of {U} equal to X plus three.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-009, REQ-ING-008. CR 400.7j, 601.2i, 611.2a.
    #[test]
    fn exiling_a_source_can_grant_abilities_until_it_is_cast() {
        let line = r#"{4}, Exile Synthetic Wage from your hand: Target artifact gains "{T}: Add {B}, {R}, or {G}" until Synthetic Wage is cast from exile. You may cast Synthetic Wage for as long as it remains exiled."#;
        let a = parse(line);
        assert_eq!(a[0]["functionsIn"], json!(["HAND"]), "{a}");
        assert_eq!(a[0]["targets"].as_array().map(Vec::len), Some(1), "{a}");
        let effect = &a[0]["effect"];
        let m = &effect[0]["effects"][0]["modification"];
        assert_eq!(m["untilSourceCastFromExile"], true, "{effect}");
        assert_eq!(m["ability"]["isManaAbility"], true);
        assert_eq!(effect[1]["op"], "PLAY_PERMISSION_GRANT");
        assert_eq!(effect[1]["objects"]["zones"], json!(["EXILE"]));
        assert_eq!(effect[1]["alsoAs"], "CAST_ONLY");
        for bad in [
            line.replace("Exile Synthetic Wage from your hand", "Pay 3 life"),
            line.replace("cast from exile", "moved from exile"),
            line.replace("{B}, {R}, or {G}", "an unknown resource"),
        ] {
            assert_eq!(parse(&bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-009. CR 115.10, 608.2d, 701.3.
    #[test]
    fn choosing_a_recipient_does_not_allocate_a_target() {
        let a = parse("{4}: Attach Synthetic Wage to a creature you control.");
        assert!(a[0].get("targets").is_none(), "{a}");
        assert_eq!(a[0]["effect"][0]["op"], "ATTACH", "{a}");
        assert!(
            a[0]["effect"][0]["to"]
                .to_string()
                .contains("CONTROLLED_BY"),
            "{a}"
        );
        let b = parse("{4}: Attach Synthetic Wage to target creature you control.");
        assert_eq!(b[0]["effect"][0]["to"]["ref"], "TARGET", "{b}");
        let c = parse("{4}: Attach Synthetic Wage to a creature you control without unknown.");
        assert_eq!(c, json!([]));
    }

    /// REQ-ING-010a, REQ-ING-009. CR 301.5c, 608.2d, 701.3.
    #[test]
    fn created_tokens_keep_the_attachment_inside_the_payment() {
        for (lead, tail, mode) in [
            ("", ", then attach Synthetic Wage to it.", "REQUIRED"),
            ("", " and attach Synthetic Wage to it.", "REQUIRED"),
            (
                "",
                ". You may attach Synthetic Wage to that creature.",
                "OPTIONAL",
            ),
            (
                "you may pay {5}{U}. If you do, ",
                ", then attach Synthetic Wage to it.",
                "REQUIRED",
            ),
        ] {
            let line = format!(
                "When Synthetic Wage enters, {lead}create a 3/7 green Wizard creature token with flying{tail}"
            );
            let ast = parse(&line);
            let effect = &ast[0]["effect"][0];
            assert_eq!(
                effect["op"],
                if lead.is_empty() {
                    "CREATE_TOKEN"
                } else {
                    "UNLESS"
                },
                "{ast}"
            );
            assert!(
                effect
                    .to_string()
                    .contains(&format!("\"attachSource\":\"{mode}\"")),
                "{ast}"
            );
            assert!(ast[0].get("targets").is_none(), "{ast}");
        }
        for bad in [
            "When Synthetic Wage enters, create two 3/7 green Wizard creature tokens and attach Synthetic Wage to it.",
            "When Synthetic Wage enters, create a 3/7 green Wizard creature token and attach Synthetic Wage to it if it is blue.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 116.2c, 303.4, 611.2c, 613.1.
    #[test]
    fn reversible_changes_keep_attachment_and_end_payment_separate() {
        let line = "{3}: Synthetic Wage loses this ability and becomes an Aura enchantment with enchant artifact. Attach it to target artifact. You may pay {2}{B} to end this effect.";
        let ast = parse(line);
        let a = &ast[0];
        assert_eq!(a["targets"].as_array().map(Vec::len), Some(1), "{ast}");
        assert_eq!(a["effect"][1]["op"], "ATTACH");
        let effects = &a["effect"][0]["effects"];
        assert_eq!(effects[0]["modification"]["subtypes"], json!(["Aura"]));
        assert_eq!(effects[1]["modification"]["keyword"], "ENCHANT");
        assert_eq!(effects[2]["modification"]["abilityId"], a["abilityId"]);
        assert_eq!(effects[2]["modification"]["endCost"], "{2}{B}");
        for bad in [
            line.replace("target artifact", "target creature"),
            line.replace("{2}{B}", "{X}"),
            line.replace("this ability", "another ability"),
            line.replace("end this effect", "end that effect"),
        ] {
            assert_eq!(parse(&bad), json!([]), "{bad}");
        }
        let ast = parse(
            "{3}: Synthetic Wage loses this ability and becomes a 5/7 artifact creature. You may pay {2} to end this effect.",
        );
        assert_eq!(
            ast[0]["effect"][0]["effects"][2]["modification"]["op"], "REMOVE_ABILITY",
            "{ast}"
        );
        let ast = parse("{4}: Target creature becomes colorless until your next turn.");
        assert_eq!(
            ast[0]["effect"][0]["effects"][0]["modification"]["colors"],
            json!([]),
            "{ast}"
        );
        let ast = parse("{4}: Synthetic Wage becomes green and blue until end of turn.");
        assert_eq!(
            ast[0]["effect"][0]["effects"][0]["modification"]["colors"],
            json!(["G", "U"]),
            "{ast}"
        );
        let ast = parse("{8}: Exile enchanted creature.");
        assert_eq!(ast[0]["effect"][0]["objects"]["ref"], "ENCHANTED", "{ast}");
    }

    /// REQ-ING-009. CR 701.38a-b. Distinguish order, ties, amounts and individual actions.
    #[test]
    fn ballots_preserve_printed_order_and_tied_outcomes() {
        let text = "Starting with you, each player votes for rain or dust. If dust gets more votes, you gain 7 life. If rain gets more votes or the vote is tied, you draw two cards.";
        let a = parse(text);
        assert_eq!(a[0]["effect"][0]["op"], "VOTE", "{a}");
        assert_eq!(a[0]["effect"][0]["controllerFirst"], true);
        assert_eq!(
            a[0]["effect"][0]["choice"]["candidates"]["ENUM"],
            json!(["rain", "dust"])
        );
        assert_eq!(
            a[0]["effect"][1]["cond"]["lhs"]["MEMORY"],
            "resolution.vote.count.1"
        );
        assert_eq!(a[0]["effect"][1]["else"][0]["op"], "DRAW");
        for bad in [
            text.replace("or dust", "or rain"),
            text.replace("If rain", "If waves"),
            text.replace("If dust", "If rain"),
            text.replace(" or the vote is tied", ""),
        ] {
            assert_eq!(parse(&bad), json!([]), "{bad}");
        }
        let a = parse(
            "When Synthetic Wage enters, starting with you, each player votes for rain or dust. You gain 5 life for each dust vote. For each rain vote, investigate.",
        );
        assert_eq!(
            a[0]["effect"][1]["amount"]["MATH"]["rhs"]["MEMORY"], "resolution.vote.count.1",
            "{a}"
        );
        assert_eq!(
            a[0]["effect"][2]["times"]["MEMORY"],
            "resolution.vote.count.0"
        );
        assert_eq!(parse("Chaos ensues.")[0]["effect"][0]["op"], "CHAOS_ENSUES");
    }

    /// REQ-ING-009, CR 106.1a, 601.2h. Multi-unit costs can use one or many colors.
    #[test]
    fn cast_payment_amounts_separate_colors_from_total_spent() {
        let colors = parse(
            "You gain X life, where X is the number of colors of mana spent to cast Synthetic Wage.",
        );
        let wire = colors.to_string();
        assert_eq!(wire.matches("MANA_SPENT_TO_CAST").count(), 5, "{wire}");
        assert_eq!(wire.matches("MIN").count(), 5);
        assert!(!wire.contains("colorless"));
        let total =
            parse("You gain X life, where X is the amount of mana spent to cast Synthetic Wage.");
        assert_eq!(
            total[0]["effect"][0]["amount"]["HISTORY"]["MANA_SPENT_TO_CAST"],
            json!({"ref":"SELF"}),
            "{total}"
        );
        let subject = parse(
            "Whenever you cast an instant spell, you gain X life, where X is the amount of mana spent to cast that spell.",
        );
        assert_eq!(
            subject[0]["effect"][0]["amount"]["HISTORY"]["MANA_SPENT_TO_CAST"]["var"],
            "$triggerSubject",
            "{subject}"
        );
        assert_eq!(
            parse("You gain X life, where X is the amount of mana spent to cast that spell."),
            json!([])
        );
    }

    #[test]
    fn req_ing_009_dilemma_count_and_condition() {
        let guarded = parse(
            "At the beginning of your upkeep, if you faced a dilemma this turn, you gain 7 life.",
        );
        assert!(
            guarded.to_string().contains("controller.dilemmas"),
            "{guarded}"
        );
        let counted = parse("You gain 3 life for each dilemma you've faced this turn.");
        assert!(
            counted.to_string().contains("controller.dilemmas"),
            "{counted}"
        );
    }

    /// REQ-ING-009. CR 601.2f. Intrinsic changes can use the target
    /// as the subject of a test or quantity but still pay the printed cost.
    #[test]
    fn req_ing_009_price_per_target_requires_a_singleton() {
        let parse_price = |tail: &str| {
            parse(&format!(
                "{{5}}: Tap target creature. This ability costs {tail}."
            ))
        };
        let test =
            parse_price("{3} less to activate if it targets a creature with power 4 or less");
        let price = &test[0]["activationPrice"];
        assert_eq!(price["onTarget"], true, "{test}");
        assert!(price["condition"].is_object());
        let turn = parse_price("{2} more to activate during your turn");
        assert_eq!(
            turn[0]["activationPrice"]["condition"]["lhs"]["MEMORY"],
            "turn.controllerActive"
        );
        for (clause, attr) in [
            (
                "{X} less to activate, where X is the power of the creature it targets",
                json!("POWER"),
            ),
            (
                "{1} less to activate for each color of the creature it targets",
                json!("COLOR_COUNT"),
            ),
            (
                "{1} less to activate for each +1/+1 counter on the creature it targets",
                json!({"COUNTERS":"+1/+1"}),
            ),
        ] {
            let a = parse_price(clause);
            assert_eq!(
                a[0]["activationPrice"]["amount"]["ATTR"]["attr"], attr,
                "{a}"
            );
            assert_eq!(a[0]["activationPrice"]["onTarget"], true);
        }
        for effect in ["Tap up to two target creatures", "You gain 4 life"] {
            assert_eq!(
                parse(&format!(
                    "{{1}}: {effect}. This ability costs {{1}} less to activate if it targets a blue creature."
                )),
                json!([])
            );
        }
    }

    /// REQ-ING-006, CR 602.2b. The adjustment is intrinsic to this activation.
    #[test]
    fn activation_price_compiles_with_other_limits() {
        let a = parse(
            "{8}, {T}: You gain 5 life. This ability costs {2} less to activate for each legendary creature you control. Activate only once each turn.",
        );
        assert_eq!(a[0]["activationPrice"]["op"], "REDUCE", "{a}");
        assert_eq!(
            a[0]["activationPrice"]["amount"]["MATH"]["lhs"]["LITERAL"],
            2
        );
        assert_eq!(a[0]["limits"][0]["perTurn"], 1);
        let a = parse(
            "{5}: You gain 2 life. This ability costs {X} less to activate, where X is the number of differently named lands you control.",
        );
        assert_eq!(a[0]["activationPrice"]["op"], "REDUCE", "{a}");
        let a = parse(
            "{T}: Add {W} or {B}. This ability costs {2} more to activate if you control a creature.",
        );
        assert_eq!(a[0]["activationPrice"]["op"], "INCREASE", "{a}");
        assert!(a[0]["activationPrice"]["condition"].is_object());
        assert_eq!(a.as_array().unwrap().len(), 1);
        for wrong in [
            "{2} less to activate, where X is your life total",
            "{X} more to activate if you control a creature",
            "{1} less to activate for each strange thing",
        ] {
            let t = format!("{{4}}: Draw a card. This ability costs {wrong}.");
            assert_eq!(parse(&t), json!([]), "{t}");
        }
    }

    /// REQ-CAST-001, CR 118.9. A threshold for a single opponent is
    /// different from counting all opponents' spells together.
    #[test]
    fn alternative_prices_bind_the_correct_turn_and_actor() {
        for (gate, marker) in [
            ("an opponent cast a green spell this turn", "EACH_OPPONENT"),
            (
                "an opponent cast a black instant or sorcery spell this turn",
                "EACH_OPPONENT",
            ),
            (
                "an opponent cast five or more spells this turn",
                "opponent.maxSpellsCastThisTurn",
            ),
            ("exactly two creatures are attacking", "ATTACKING"),
            ("a red creature with flying is attacking", "ATTACKING"),
            ("a creature is attacking you", "controller.attackedBy"),
        ] {
            let text = format!(
                "If {gate}, you may pay {{3}}{{W}} rather than pay Synthetic Wage's mana cost."
            );
            let a = parse(&text);
            assert_eq!(a[0]["effects"][0]["kind"], "ALT_COST_GRANT", "{text}: {a}");
            assert!(
                a[0]["condition"].to_string().contains(marker),
                "{text}: {a}"
            );
        }
        assert_eq!(
            parse(
                "If an opponent cast exactly three spells this turn, you may pay {3} rather than pay Synthetic Wage's mana cost."
            ),
            json!([])
        );
    }

    /// REQ-ING-006/008, CR 207.2c. Keep one condition on the entire activation.
    #[test]
    fn named_mana_abilities_preserve_their_activation_gate() {
        let once = parse("Exhaust — {R}, {T}: Add two mana of any one color.");
        assert_eq!(once.as_array().unwrap().len(), 1, "{once}");
        assert_eq!(once[0]["limits"][0]["perGame"], 1, "{once}");
        assert_eq!(once[0]["effect"][0]["modes"].as_array().unwrap().len(), 5);
        assert_eq!(once[0]["abilityWord"], "Exhaust");
        let value = parse(
            "Metalcraft — {T}: Add two mana of any one color. Activate only if you control five or more artifacts.",
        );
        assert_eq!(value.as_array().unwrap().len(), 1, "{value}");
        assert_eq!(value[0]["abilityWord"], "Metalcraft");
        assert_eq!(value[0]["activateOnlyIf"]["rhs"]["LITERAL"], 5);
        assert_eq!(value[0]["effect"][0]["op"], "CHOOSE_MODE");
        assert!(
            parse("Metalcraft — {T}: Add two mana of any one color. Activate only if you glorp.")
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    /// REQ-ING-009, REQ-CAST-001. CR 118.9a, 400.7, 601.2b.
    #[test]
    fn req_ing_009_temporary_price_and_limited_alternatives() {
        let grant = parse(
            "Once each turn, you may pay {0} rather than pay the mana cost for a colorless spell you cast from your hand.",
        );
        let rule = &grant[0]["effects"][0];
        assert_eq!(rule["oncePerTurn"], "EACH", "{grant}");
        assert_eq!(rule["castOrigin"], "HAND");
        let second = parse(
            "Once during each of your turns, you may pay three life rather than pay the mana cost for a spell you cast that you don't own with mana value 4 or less.",
        );
        let rule = &second[0]["effects"][0];
        assert_eq!(rule["oncePerTurn"], "YOURS", "{second}");
        assert_eq!(rule["cost"][0]["cost"], "PAY_LIFE");
        assert_eq!(rule["spells"]["op"], "AND");
        let evidence = parse(
            "You may collect evidence 8 rather than pay the mana cost for artifact spells you cast.",
        );
        assert_eq!(
            evidence[0]["effects"][0]["cost"][0]["cost"], "COLLECT_EVIDENCE",
            "{evidence}"
        );
        let price = parse("{T}: The next creature spell you cast costs {2}{R} less to cast.");
        assert_eq!(
            price[0]["effect"][0]["effects"][0]["cost"][0]["mana"],
            "{2}{R}"
        );
        for malformed in [
            "Once each turn, you may pay {X} rather than pay the mana cost for a spell you cast.",
            "Once each turn, you may pay {0} rather than pay the mana cost for a spell you cast that you don't own with mana value Z.",
        ] {
            assert!(parse(malformed)[0].is_null(), "{malformed}");
        }
    }

    /// REQ-ING-009. CR 107.3b, 202.3. Do not confuse a defined X
    /// on the granting effect with a variable in the spell's cost.
    #[test]
    fn req_ing_009_temporary_price_grants_define_own_amount() {
        for (text, kind) in [
            (
                "You may pay {X} rather than pay the mana cost for creature spells you cast, where X is that spell's mana value.",
                "PAY_MANA",
            ),
            (
                "Once during each of your turns, you may cast an artifact spell by paying life equal to its mana value rather than paying its mana cost.",
                "PAY_LIFE",
            ),
        ] {
            let result = parse(text);
            let rule = &result[0]["effects"][0];
            assert_eq!(rule["useManaValue"], true, "{text} {result}");
            assert_eq!(rule["cost"][0]["cost"], kind);
        }
        let result = parse(
            "Once each turn, you may pay {0} rather than pay the mana cost for a spell you cast with mana value X or less, where X is the number of charge counters on Synthetic Wage.",
        );
        assert_eq!(
            result[0]["effects"][0]["spells"]["conditions"][1]["value"]["ATTR"]["attr"]["COUNTERS"],
            "charge",
            "{result}"
        );
        for bad in [
            "You may pay {X}{R} rather than pay the mana cost for creature spells you cast, where X is that spell's mana value.",
            "Once each turn, you may pay {0} rather than pay the mana cost for a spell you cast with mana value X or less.",
        ] {
            assert!(parse(bad)[0].is_null(), "{bad}");
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.6, 116.2, 602.
    /// Spell types, keywords and special actions are separate purposes.
    #[test]
    fn req_ing_009_temporary_price_spending_checks_the_action() {
        for (suffix, tag) in [
            (
                "activate power-up abilities",
                json!("ability:keyword:power_up"),
            ),
            (
                "cast an Equipment spell or activate an equip ability",
                json!(["spell:subtype:equipment", "ability:keyword:equip"]),
            ),
            ("turn permanents face up", json!("special:face-up")),
            (
                "cast face-down spells or to turn creatures face up",
                json!(["spell:face-down", "special:creature-up"]),
            ),
        ] {
            let ast = parse(&format!(
                "{{T}}: Add {{C}}{{C}}. Spend this mana only to {suffix}."
            ));
            assert_eq!(
                ast[0]["effect"][0]["params"]["spendOnly"], tag,
                "{suffix}: {ast}"
            );
        }
        for bad in [
            "activate eight abilities",
            "turn cards face up",
            "cast face-down spells or turn creatures face down",
        ] {
            let ast = parse(&format!("{{T}}: Add {{C}}. Spend this mana only to {bad}."));
            assert!(ast[0].is_null(), "{bad}: {ast}");
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 118.9, 609.4. A change to
    /// spending options is distinct from offering an alternative cost.
    #[test]
    fn req_ing_009_temporary_price_and_spending_permissions() {
        for (line, scope, as_kind) in [
            (
                "You may spend mana as though it were mana of any color.",
                Value::Null,
                "ANY_COLOR",
            ),
            (
                "You can spend mana of any type to cast creature spells.",
                json!("spell:creature"),
                "ANY_TYPE",
            ),
            (
                "You may spend mana as though it were mana of any color to cast instant or sorcery spells.",
                json!(["spell:instant", "spell:sorcery"]),
                "ANY_COLOR",
            ),
        ] {
            let ast = parse(line);
            let rule = &ast[0]["effects"][0];
            assert_eq!(rule["action"], "SPEND_AS", "{line}: {ast}");
            assert_eq!(rule["as"], as_kind);
            assert_eq!(rule["purposes"], scope);
        }
        for line in [
            "You may cast Robot spells without paying their mana costs.",
            "You may cast spells from your hand without paying their mana costs.",
            "You may cast spells with mana value less than or equal to the number of creatures you control from your hand without paying their mana costs.",
        ] {
            let ast = parse(line);
            let rule = &ast[0]["effects"][0];
            assert_eq!(rule["kind"], "ALT_COST_GRANT", "{line}: {ast}");
            assert_eq!(rule["cost"][0]["mana"], "{0}");
            assert_eq!(
                rule["castOrigin"].is_string(),
                line.contains("from your hand")
            );
        }
        for line in [
            "You may cast spells from your graveyard without paying their mana costs.",
            "You may spend mana as though it were mana of any type to cast instant spells during combat.",
        ] {
            assert!(parse(line)[0].is_null(), "{line}");
        }
    }

    /// REQ-ING-009. CR 601.2f, 611.2. A price can have both
    /// an expiration and a scope limited to the next matching spell.
    #[test]
    fn req_ing_009_temporary_price_preserves_scope_and_amount() {
        for (line, next, lasting) in [
            (
                "The next spell you cast this turn costs {1} less to cast.",
                true,
                false,
            ),
            (
                "The next creature spell you cast costs {1} less to cast.",
                true,
                true,
            ),
            (
                "Historic spells you cast this turn cost {1} less to cast.",
                false,
                false,
            ),
            (
                "Instant and sorcery spells you cast this turn cost {1} less to cast.",
                false,
                false,
            ),
            (
                "The next Dragon creature spell you cast costs {1} less to cast.",
                true,
                true,
            ),
        ] {
            let a = parse(&format!("{{T}}: {line}"));
            let change = &a[0]["effect"][0];
            assert_eq!(change["op"], "CREATE_CONTINUOUS_EFFECT", "{line}: {a}");
            assert_eq!(
                change["duration"]["kind"],
                if lasting {
                    "PERMANENT"
                } else {
                    "UNTIL_END_OF_TURN"
                }
            );
            let rule = &change["effects"][0];
            assert_eq!(rule["nextCast"].as_bool(), next.then_some(true));
            assert_eq!(rule["objects"]["zones"], json!(["STACK"]));
            assert_eq!(rule["genericAmount"]["LITERAL"], 1);
        }
        let tax =
            parse("{T}: The next noncreature spell target opponent casts costs {3} more to cast.");
        let rule = &tax[0]["effect"][0]["effects"][0];
        assert_eq!(rule["kind"], "COST_INCREASE", "{tax}");
        assert_eq!(rule["players"]["ref"], "TARGET");
        let scaled = parse(
            "{T}: The next instant or sorcery spell you cast this turn costs {X} less to cast, where X is Synthetic Wage's power as this ability resolves.",
        );
        assert_eq!(
            scaled[0]["effect"][0]["effects"][0]["genericAmount"]["ATTR"]["attr"], "POWER",
            "{scaled}"
        );
        for invalid in [
            "The next spells you cast this turn cost {1} less to cast.",
            "The next spell you cast costs {1} more to cast, where X is your life total as this ability resolves.",
            "The next spell you cast costs {1} less to cast except at night.",
        ] {
            let a = parse(&format!("{{T}}: {invalid}"));
            assert!(a[0].is_null(), "{invalid}: {a}");
        }
    }

    /// REQ-ING-009, REQ-DSL-015. CR 105.4, 106.1b. Five printed
    /// possibilities, restricted later by the current color set.
    #[test]
    fn req_ing_009_chosen_mana_tracks_public_colors() {
        for (action, field, zone) in [
            (
                "Add one mana of any color among legendary permanents you control",
                "colorAmong",
                "BATTLEFIELD",
            ),
            (
                "Choose a color of a permanent you control. Add one mana of that color",
                "colorAmong",
                "BATTLEFIELD",
            ),
            (
                "Choose a color of a card in your graveyard. Add one mana of that color",
                "colorAmong",
                "GRAVEYARD",
            ),
            (
                "Add one mana of any color among legendary creature cards in your graveyard",
                "colorAmong",
                "GRAVEYARD",
            ),
            (
                "For each color among monocolored permanents you control, add one mana of that color",
                "eachColorAmong",
                "BATTLEFIELD",
            ),
        ] {
            let a = parse(&format!("{{T}}: {action}."));
            let modes = a[0]["effect"][0]["modes"]
                .as_array()
                .unwrap_or_else(|| panic!("{action} {a}"));
            assert_eq!(modes.len(), 5);
            for mode in modes {
                assert_eq!(mode["effect"][0]["params"][field]["zones"][0], zone, "{a}");
            }
        }
        let joined = parse(
            "{T}: Add one mana of any color among legendary artifacts and creatures you control.",
        );
        let both = &joined[0]["effect"][0]["modes"][0]["effect"][0]["params"]["colorAmong"];
        assert_eq!(
            both.to_string().matches("HAS_SUPERTYPE").count(),
            2,
            "{joined}"
        );
        let devotion = parse(
            "{3}, {T}: Choose a color. Add an amount of mana of that color equal to your devotion to that color.",
        );
        assert_eq!(
            devotion[0]["effect"][0]["modes"][2]["effect"][0]["times"]["PLAYER_ATTR"]["attr"]["DEVOTION"]
                [0]["name"],
            "black",
            "{devotion}"
        );
        for wrong in [
            "a card in your hand",
            "a permanent you control and draw a card",
            "a spell on the stack",
        ] {
            let line = format!("{{T}}: Choose a color of {wrong}. Add one mana of that color.");
            assert_eq!(parse(&line), json!([]), "{line}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 106.7.
    #[test]
    fn producible_land_mana_keeps_the_source_filter_and_the_colorless_distinction() {
        for (what, who, count, scope) in [
            (
                "color",
                "a land an opponent controls",
                5,
                "LAND_OPPONENT_CONTROLS",
            ),
            ("type", "a land you control", 6, "LAND_YOU_CONTROL"),
            ("type", "a Gate you control", 6, "GATE_YOU_CONTROL"),
            (
                "color",
                "a basic land you control",
                5,
                "BASIC_LAND_YOU_CONTROL",
            ),
        ] {
            let ast = parse(&format!(
                "{{T}}, Pay 3 life: Add one mana of any {what} that {who} could produce."
            ));
            assert_eq!(ast[0]["cost"].as_array().unwrap().len(), 2);
            let choices = ast[0]["effect"][0]["modes"].as_array().unwrap();
            assert_eq!(choices.len(), count);
            assert!(
                choices
                    .iter()
                    .all(|m| m["effect"][0]["params"]["onlyProducedBy"] == scope)
            );
        }
        for text in [
            "{T}: Add one mana of any color that a creature you control could produce.",
            "{T}: Add seven mana of any type that a land you control could produce.",
        ] {
            assert_eq!(parse(text), json!([]));
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 605.1a, 701.17b, 701.68.
    #[test]
    fn keyword_costs_preserve_amount_and_library_disqualification() {
        let mill = parse("{T}, Mill a card: Add {W}{C}.");
        assert_eq!(mill[0]["cost"][1]["cost"], "MILL", "{mill}");
        assert_eq!(mill[0]["isManaAbility"], false);
        let blight = parse("{2}, Blight 3: Draw two cards.");
        assert_eq!(blight[0]["cost"][1]["amount"]["LITERAL"], 3);
        let extra = parse("As an additional cost to cast Synthetic Wage, blight 4 or pay {6}.");
        assert_eq!(
            extra[0]["effects"][0]["cost"][0]["cost"], "BLIGHT",
            "{extra}"
        );
        assert_eq!(extra[0]["effects"][0]["fallbackCost"][0]["mana"], "{6}");
        assert_eq!(
            parse("Mill a card from your graveyard: Gain 3 life."),
            json!([])
        );
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.2, 602.5. Personal costs,
    /// activation authority, and the draw-step gate stay independent.
    #[test]
    fn personal_payments_and_the_activators_draw_step() {
        for (text, right, cost) in [
            (
                "Discard an artifact card: Gain 6 life. Any player may activate this ability.",
                "ANY_PLAYER",
                "DISCARD",
            ),
            (
                "Sacrifice a creature: Draw two cards. Only your opponents may activate this ability.",
                "OPPONENTS",
                "SACRIFICE",
            ),
            (
                "{2}: Gain 5 life. Only Synthetic Wage's owner may activate this ability.",
                "OWNER",
                "PAY_MANA",
            ),
            (
                "{4}: Draw two cards. Only the controller of the enchanted creature may activate this ability.",
                "ENCHANTED_CONTROLLER",
                "PAY_MANA",
            ),
        ] {
            let a = parse(text);
            assert_eq!(a[0]["activators"], right, "{text} {a}");
            assert_eq!(a[0]["cost"][0]["cost"], cost);
        }
        let a = parse(
            "{3}: Gain 4 life. Any player may activate this ability but only during their draw step.",
        );
        assert_eq!(a[0]["timing"], "YOUR_DRAW", "{a}");
        assert_eq!(a[0]["activators"], "ANY_PLAYER");
        for text in [
            "Sacrifice Synthetic Wage: Draw three cards. Any player may activate this ability.",
            "Discard Synthetic Wage: Draw three cards. Any player may activate this ability.",
            "{3}: Gain 4 life. Any player may activate this ability but only during their next draw step.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006. A timing permission for equip cannot become a generic
    /// instant-speed permission.
    #[test]
    fn equip_timing_is_specific_to_marked_activations() {
        let card = parse("You may activate equip abilities any time you could cast an instant.");
        let effect = &card[0]["effects"][0];
        assert_eq!(effect["kind"], "TIMING_PERMISSION", "{card}");
        assert_eq!(effect["action"], "EQUIP");
        assert_eq!(effect["timing"], "INSTANT");
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.1b, 602.2, 602.5.
    #[test]
    fn printed_activation_permissions() {
        for (phrase, permission) in [
            ("Any player", "ANY_PLAYER"),
            ("Only your opponents", "OPPONENTS"),
        ] {
            let text = format!(
                "{{4}}: Gain 7 life. {phrase} may activate this ability but only as a sorcery."
            );
            let ast = parse(&text);
            assert_eq!(ast[0]["activators"], permission, "{ast}");
            assert_eq!(ast[0]["timing"], "SORCERY");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.1b, 602.5.
    #[test]
    fn printed_activation_conditions() {
        let trigger = parse(
            "Tap enchanted land: You gain 4 life. Activate only if enchanted land is untapped.",
        );
        assert_eq!(
            trigger[0]["cost"][0]["selector"]["ref"], "ENCHANTED",
            "{trigger}"
        );
        assert_eq!(
            trigger[0]["activateOnlyIf"]["lhs"]["COUNT"]["conditions"][1]["pred"],
            "UNTAPPED"
        );
        let yard = parse(
            "{2}: You gain 2 life. Activate only if Synthetic Wage is in your graveyard and only as a sorcery.",
        );
        assert_eq!(yard[0]["functionsIn"], json!(["GRAVEYARD"]), "{yard}");
        assert_eq!(yard[0]["timing"], "SORCERY");
        assert_eq!(
            parse("{T}: You gain 2 life. Activate only if Synthetic Wage is in your graveyard."),
            json!([])
        );
        let power =
            parse("{T}: You gain 2 life. Activate only if Synthetic Wage's power is 3 or greater.");
        assert_eq!(
            power[0]["activateOnlyIf"]["lhs"]["ATTR"]["attr"], "POWER",
            "{power}"
        );
        assert_eq!(power[0]["activateOnlyIf"]["cmp"], "GE");
        let counter = parse(
            "{2}: You gain 7 life. Activate only if there are no charge counters on Synthetic Wage.",
        );
        assert_eq!(counter[0]["activateOnlyIf"]["op"], "NOT", "{counter}");
        let gated = parse("{T}: Add two mana of any one color. Activate only as an instant.");
        assert_eq!(gated[0]["timing"], "INSTANT", "{gated}");
        assert_eq!(gated[0]["isManaAbility"], true);
        for (phrase, fact) in [
            (
                "creatures you control have total power 15 or greater",
                "controller.totalPower",
            ),
            (
                "an opponent has five or more poison counters",
                "opponent.maxPoison",
            ),
        ] {
            let text = format!("{{4}}: Gain 7 life. Activate only if {phrase}.");
            let ast = parse(&text);
            assert!(ast[0]["activateOnlyIf"].to_string().contains(fact), "{ast}");
        }
        for text in [
            "{4}: Gain 7 life. Any player may activate this ability but only if you have a pet.",
            "{4}: Gain 7 life. Any player may activate this ability. Only your opponents may activate this ability.",
            "{T}: Gain 7 life. Any player may activate this ability.",
            "{4}: Gain 7 life. Activate only if creatures you control have total power.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-009. CR 118.8, 701.59. Only a matching payment can
    /// supply this spell or its own entering permanent.
    #[test]
    fn optional_evidence_guard_requires_its_own_cost() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let parse = |text: &str| {
            let source = normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000221",
                "name":"Synthetic Fee","layout":"normal","type_line":"Instant","mana_cost":"{3}","oracle_text":text})).unwrap();
            grammar.parse(&source)
        };
        let price = "As an additional cost to cast this spell, you may collect evidence 4.";
        let rule = "If evidence was collected, draw two cards.";
        let linked = parse(&format!("{price}\n{rule}"));
        assert!(linked.fully_parsed(), "{linked:?}");
        assert_eq!(
            json!(linked.abilities[0][0].ast[0])["effects"][0]["costInstance"],
            "collectEvidence"
        );
        assert!(
            json!(linked.abilities[0][1].ast)
                .to_string()
                .contains("costPaid.collectEvidence")
        );
        let enter = parse(&format!(
            "{price}\nWhen Synthetic Fee enters, if evidence was collected, draw three cards."
        ));
        assert!(enter.fully_parsed(), "{enter:?}");
        assert!(!parse(rule).fully_parsed());
        assert!(
            !parse(&format!(
                "{price}\nWhen another creature enters, if evidence was collected, draw a card."
            ))
            .fully_parsed()
        );
    }

    /// REQ-ING-006, REQ-ING-009. CR 701.4a–b, 118.12.
    #[test]
    fn behold_binds_the_optional_cost_to_its_own_quality() {
        let make = |text: &str| {
            normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Instant","mana_cost":"{1}","oracle_text":text})).unwrap()
        };
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let text = "As an additional cost to cast this spell, you may behold an Elf.\nYou gain 4 life. If an Elf was beheld, draw two cards.";
        let card = grammar.parse(&make(text));
        assert!(card.fully_parsed(), "{card:?}");
        let lines = &card.abilities[0];
        let effect = json!(lines[0].ast[0])["effects"][0].clone();
        assert_eq!(effect["costInstance"], "beheld.elf");
        assert_eq!(
            effect["cost"][0]["selector"]["zones"],
            json!(["HAND", "BATTLEFIELD"])
        );
        assert!(
            json!(lines[1].ast)
                .to_string()
                .contains("costPaid.beheld.elf")
        );
        for invalid in [
            text.replace("an Elf was", "a Rogue was"),
            text.split_once('\n').unwrap().1.to_owned(),
            text.replace("behold an Elf", "behold an unknown object"),
        ] {
            assert!(!grammar.parse(&make(&invalid)).fully_parsed(), "{invalid}");
        }
        let ast = parse("Behold a Rogue and exile it: You gain 4 life.");
        assert_eq!(ast[0]["cost"][0]["exile"], true, "{ast}");
        let pay = parse("As an additional cost to cast this spell, behold a Rogue or pay {7}.");
        assert_eq!(
            pay[0]["effects"][0]["fallbackCost"][0]["mana"], "{7}",
            "{pay}"
        );
        let action = parse("You may behold an Elf. If you do, draw two cards.");
        assert_eq!(action[0]["effect"][0]["op"], "UNLESS", "{action}");
        let standalone = parse("Behold a Rogue.");
        assert_eq!(
            standalone[0]["effect"][0]["id"], "native.action.behold",
            "{standalone}"
        );
        for source in [
            text,
            "Behold a Rogue.",
            "You may behold an Elf. If you do, draw two cards.",
        ] {
            let built = crate::status::build(
                &[make(source)],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let def = built.definitions.values().next().unwrap();
            assert_eq!(
                def.support_status,
                fineprint_dsl::card::SupportStatus::AutoParsed,
                "{source} {:?} {:?}",
                built.issues,
                def.known_gaps
            );
            crate::tests::run_smoke(def).unwrap();
        }
    }

    /// REQ-ING-009. The library destination and the cost's source zone
    /// are independent. Only moving the source itself changes where it works.
    #[test]
    fn library_payment_preserves_origin_and_position() {
        let extra = parse(
            "As an additional cost to cast Synthetic Wage, put a card from your hand on top of your library.",
        );
        let fee = &extra[0]["effects"][0]["cost"][0];
        assert_eq!(fee["cost"], "PUT_IN_LIBRARY", "{extra}");
        assert_eq!(fee["zone"], "HAND");
        assert_eq!(fee["bottom"], false);
        let mana = parse("Put Synthetic Wage on top of its owner's library: Add {R}.");
        assert_eq!(mana[0]["isManaAbility"], false, "{mana}");
        for (text, zone, bottom, index) in [
            (
                "Put an artifact card from your hand on top of your library: Draw two cards.",
                "HAND",
                false,
                0,
            ),
            (
                "{3}, Put Synthetic Wage from your graveyard on the bottom of your library: You gain 5 life.",
                "GRAVEYARD",
                true,
                1,
            ),
            (
                "Put Synthetic Wage from your hand on top of your library: Mill three cards.",
                "HAND",
                false,
                0,
            ),
            (
                "Put Synthetic Wage on top of its owner's library: Mill three cards.",
                "BATTLEFIELD",
                false,
                0,
            ),
        ] {
            let a = parse(text);
            let fee = &a[0]["cost"][index];
            assert_eq!(fee["cost"], "PUT_IN_LIBRARY", "{text} {a}");
            assert_eq!(fee["zone"], zone);
            assert_eq!(fee["bottom"], bottom);
            if text.contains("artifact") {
                assert!(fee["selector"].to_string().contains("Artifact"));
                assert_ne!(a[0]["functionsIn"], json!(["HAND"]));
            } else {
                assert_eq!(fee["selector"]["ref"], "SELF");
                if zone != "BATTLEFIELD" {
                    assert_eq!(a[0]["functionsIn"], json!([zone]));
                }
            }
        }
        for text in [
            "Put two cards from your hand on top of your library: Draw three cards.",
            "{T}, Put Synthetic Wage from your graveyard on top of your library: Mill three cards.",
            "Put Synthetic Wage on top of your library: Draw three cards.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-009, CR 106.6a. Preserve both the condition on spending
    /// and the independent benefit for the spell that spent that mana.
    #[test]
    fn spell_benefits_consume_the_complete_clause() {
        for (text, benefit) in [
            (
                "{T}, Pay 1 life: Add {U}. If that mana is spent on a creature spell, it gains haste.",
                "creature_haste",
            ),
            (
                "{T}: Add {B}{B}. If any of that mana is spent on a creature spell, it gains haste until end of turn.",
                "creature_haste_turn",
            ),
            (
                "{T}: Add {G}. If that mana is spent on an Elf creature spell, it gains haste until end of turn.",
                "creature_haste_turn:elf",
            ),
            (
                "{T}, Pay 1 life: Add {R}. If that mana is spent on an instant or sorcery spell, that spell can't be countered.",
                "instant_or_sorcery_uncounterable",
            ),
        ] {
            let a = parse(text);
            assert_eq!(
                a[0]["effect"][0]["params"]["spellBenefit"], benefit,
                "{text} {a}"
            );
        }
        let a = parse(
            "{T}: Add one mana of any color. Spend this mana only to cast a historic spell, and that spell can't be countered.",
        );
        let modes = a[0]["effect"][0]["modes"].as_array().expect("five choices");
        assert_eq!(modes.len(), 5);
        for branch in modes {
            assert_eq!(
                branch["effect"][0]["params"]["spellBenefit"],
                "uncounterable"
            );
            assert_eq!(branch["effect"][0]["params"]["spendOnly"], "spell:historic");
        }
        for tail in [
            "it gains haste until your next turn",
            "it gains haste or flying",
            "it gains haste. Missing clause",
        ] {
            assert_eq!(
                parse(&format!(
                    "{{T}}: Add {{G}}. If that mana is spent on a creature spell, {tail}."
                )),
                json!([])
            );
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 106.6, 700.6, 700.12.
    #[test]
    fn restricted_mana_distinguishes_listed_spell_and_ability_purposes() {
        for (phrase, want) in [
            ("cast a spell with flying", json!("spell:keyword:flying")),
            (
                "cast spells with exactly two colors",
                json!("spell:colors:2"),
            ),
            (
                "cast spells with vigilance or spells with {X} in their mana costs",
                json!(["spell:keyword:vigilance", "spell:has-x"]),
            ),
            (
                "cast a creature spell or a kicked spell",
                json!(["spell:creature", "spell:kicked"]),
            ),
            (
                "cast a Lesson or Shrine spell",
                json!(["spell:subtype:lesson", "spell:subtype:shrine"]),
            ),
            (
                "cast an Elf spell or activate an ability of an Elf",
                json!(["spell:subtype:elf", "ability:subtype:elf"]),
            ),
            (
                "cast instant, sorcery, and Cleric spells",
                json!(["spell:instant", "spell:sorcery", "spell:subtype:cleric"]),
            ),
            (
                "cast Goblin spells or activate abilities of Humans",
                json!(["spell:subtype:goblin", "ability:subtype:human"]),
            ),
            (
                "cast a colorless spell or to activate an ability",
                json!(["spell:colorless", "ability"]),
            ),
            (
                "cast outlaw spells or activate abilities of outlaw sources",
                json!(["spell:outlaw", "ability:outlaw"]),
            ),
            ("cast spells from exile", json!("spell:exile")),
            ("cast your leader", json!("spell:own-leader")),
            ("cast historic spells", json!("spell:historic")),
        ] {
            let text = format!("{{T}}: Add {{G}}. Spend this mana only to {phrase}.");
            let ast = parse(&text);
            assert_eq!(
                ast[0]["effect"][0]["params"]["spendOnly"], want,
                "{text}: {ast}"
            );
        }
        for invalid in [
            "cast spells with exactly six colors",
            "cast spells with a strange ability",
            "cast spells with flying or spells with imaginary",
            "cast Elf, or Elf spells",
            "cast a Rogue or inventedkind spell",
            "cast a spell from exile on Tuesdays",
            "cast creature spells or activate an ability of an artifact at random",
        ] {
            assert_eq!(
                parse(&format!(
                    "{{T}}: Add {{G}}. Spend this mana only to {invalid}."
                )),
                json!([]),
                "{invalid}"
            );
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 606.4, 107.3a, 122.1.
    #[test]
    fn variable_loyalty_and_whole_counter_payments() {
        let loyalty = parse("-X: You gain X life.");
        assert_eq!(loyalty[0]["isLoyalty"], true, "{loyalty}");
        assert_eq!(
            loyalty[0]["cost"][0]["delta"],
            json!({"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":"X"}})
        );
        for kind in ["+1/+1", "charge"] {
            let ast = parse(&format!(
                "{{2}}, Remove all {kind} counters from Synthetic Wage: Draw three cards."
            ));
            assert_eq!(ast[0]["cost"][1]["kind"], kind, "{ast}");
            assert_eq!(
                ast[0]["cost"][1]["amount"]["ATTR"]["attr"]["COUNTERS"],
                kind
            );
        }
        for bad in [
            "-XX: You gain X life.",
            "-X: Unknown procedure.",
            "Remove all counters from Synthetic Wage: Draw three cards.",
            "Remove all charge counters from another creature: Draw three cards.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 118.3, 601.2h, 701.17.
    #[test]
    fn grouped_sacrifices_share_the_counted_objects() {
        let all = parse(
            "As an additional cost to cast this spell, sacrifice all permanents you control and discard your hand.",
        );
        let costs = &all[0]["effects"][0]["cost"];
        assert_eq!(costs[0]["cost"], "SACRIFICE", "{all}");
        assert_eq!(costs[0]["count"]["COUNT"], costs[0]["selector"]);
        assert_eq!(costs[1]["cost"], "DISCARD");
        for (rounding, op) in [("up", "DIV_CEIL"), ("down", "DIV_FLOOR")] {
            let ast = parse(&format!(
                "Sacrifice half the lands you control, rounded {rounding}: Draw four cards."
            ));
            let cost = &ast[0]["cost"][0];
            assert_eq!(cost["count"]["MATH"]["op"], op, "{ast}");
            assert_eq!(cost["count"]["MATH"]["lhs"]["COUNT"], cost["selector"]);
        }
        let other = parse("Sacrifice two other artifacts and/or creatures: Draw four cards.");
        assert_eq!(other[0]["cost"][0]["count"]["LITERAL"], 2, "{other}");
        assert!(
            other[0]["cost"][0]["selector"]
                .to_string()
                .contains("SAME_AS")
        );
        for bad in [
            "Sacrifice half the lands you control: Draw four cards.",
            "Sacrifice all permanents an opponent controls: Draw four cards.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 702.41a, 601.2f.
    #[test]
    fn affinity_preserves_qualified_predicates_and_keyword_delimiters() {
        for (noun, expected) in [
            ("artifact creatures", "Artifact"),
            ("snow lands", "Snow"),
            ("tokens", "IS_TOKEN"),
            ("elves", "Elf"),
            ("historic permanents", "Legendary"),
            ("outlaws", "Warlock"),
            ("worthy creatures", "Villain"),
        ] {
            let ast = parse(&format!("Vigilance; affinity for {noun}"));
            assert_eq!(ast[1]["keyword"], "AFFINITY", "{noun}: {ast}");
            assert!(ast[1].to_string().contains(expected), "{noun}: {ast}");
        }
        for text in [
            "Affinity for unknown objects",
            "Vigilance;; trample",
            "Flying; scry 2",
            "Vigilance;",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-004, REQ-ING-006, REQ-ING-009. CR 711.2, 722.2.
    #[test]
    fn structured_bands_validate_every_line() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let source = |text: &str, level: bool| {
            let (layout, ty) = if level {
                ("leveler", "Creature")
            } else {
                ("normal", "Artifact — Spacecraft")
            };
            normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Beam","layout":layout,"type_line":ty,"mana_cost":"{3}","oracle_text":text,"power":"6","toughness":"8"})).unwrap()
        };
        let station = "Station\n4+ | Vigilance; trample\n9+ | Flying\n{2}: Gain 8 life.";
        let level = "Level up {5}\nLEVEL 1-4\n7/9\nLEVEL 5+\n9/12\nVigilance; trample";
        let paid = station.replace(
            "{2}: Gain 8 life.",
            "{3}{U}, {T}, Pay 4 life, Sacrifice a creature: Draw cards equal to the sacrificed creature's power. Activate only as a sorcery.",
        );
        let counted = "{U}, {T}: Add {U} for each artifact you control.";
        let counted = station.replace("{2}: Gain 8 life.", counted);
        for (text, is_level) in [
            (station, false),
            (level, true),
            (paid.as_str(), false),
            (counted.as_str(), false),
        ] {
            let record = source(text, is_level);
            let card = grammar.parse(&record);
            assert!(card.fully_parsed(), "{card:?}");
            let lines = &card.abilities[0];
            let stats = json!(lines[0].ast[1]);
            if is_level {
                assert_eq!(stats["condition"]["conditions"][1]["value"]["LITERAL"], 4);
                assert_eq!(stats["effects"][0]["modification"]["power"]["LITERAL"], 7);
                assert_eq!(json!(lines[1].ast[0])["condition"]["value"]["LITERAL"], 5);
            } else {
                assert_eq!(stats["condition"]["value"]["LITERAL"], 9);
                assert_eq!(stats["effects"][0]["modification"]["op"], "ADD_TYPES");
                assert_eq!(
                    stats["effects"][1]["modification"]["toughness"]["LITERAL"],
                    8
                );
                assert_eq!(json!(lines[1].ast[0])["condition"]["value"]["LITERAL"], 4);
                assert_eq!(json!(lines[3].ast[0])["condition"]["value"]["LITERAL"], 9);
            }
            assert_eq!(lines[1].ast.len(), 2);
            let built = crate::status::build(
                &[record],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let def = built.definitions.values().next().unwrap();
            assert_eq!(
                def.support_status,
                fineprint_dsl::card::SupportStatus::AutoParsed,
                "{:?} {:?}",
                built.issues,
                def.known_gaps
            );
            crate::tests::run_smoke(def).unwrap();
        }
        for (bad, is_level) in [
            (paid.replace(", Sacrifice a creature", ""), false),
            (station.replace("9+", "2+"), false),
            (station.replace("trample", "not a keyword"), false),
            (level.replace("7/9", "bad"), true),
            (level.replace("5+", "4+"), true),
        ] {
            let card = grammar.parse(&source(&bad, is_level));
            assert!(!card.fully_parsed(), "{bad}");
            assert!(
                card.abilities[0]
                    .iter()
                    .skip(1)
                    .all(|line| line.ast.is_empty())
            );
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 717.2–4.
    #[test]
    fn class_bars_control_whole_sections() {
        let class = |text: &str| {
            let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"class","type_line":"Enchantment — Class","mana_cost":"{1}","oracle_text":text})).unwrap();
            Grammar::new(
                RulesVocabulary::bundled().unwrap(),
                &TokenizerConfig::default(),
            )
            .parse(&record)
        };
        let text = "{2}: Gain 7 life.\n{3}{G}: Level 2\nWhen Synthetic Wage becomes level 2, draw two cards.\n{1}: Gain 4 life.\n{6}: Level 3\nCreatures you control get +2/+4.";
        let result = class(text);
        let lines = &result.abilities[0];
        assert!(result.fully_parsed(), "{lines:?}");
        let ast: Vec<_> = lines.iter().map(|line| json!(line.ast[0])).collect();
        assert_eq!(ast[0]["kind"], "ACTIVATED");
        assert_eq!(ast[1]["timing"], "SORCERY");
        assert_eq!(ast[1]["cost"][0]["mana"], "{3}{G}");
        for i in [2, 3] {
            assert_eq!(ast[i]["condition"]["kind"], "class.level.2");
        }
        assert_eq!(
            ast[2]["effects"][0]["modification"]["ability"]["trigger"]["event"]["filters"]["kind"],
            "class.level.2"
        );
        assert_eq!(ast[4]["activateOnlyIf"]["op"], "AND");
        assert_eq!(ast[5]["condition"]["kind"], "class.level.3");
        for bad in [
            text.replace("Level 2", "Level 4"),
            text.replace("{6}", "{X}"),
            text.replace("draw two cards", "unrecognized operation"),
        ] {
            assert!(!class(&bad).fully_parsed(), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-DSL-014. CR 702.193a–b.
    #[test]
    fn power_up_preserves_the_paid_effect() {
        let node = parse("Power-up — {6}{R}: Deal 4 damage to target creature.");
        assert_eq!(node[0]["keyword"], "POWER_UP", "{node}");
        let params = &node[0]["params"];
        assert_eq!(params["cost"], params["ability"]["cost"][0]);
        assert_eq!(params["ability"]["effect"][0]["op"], "DEAL_DAMAGE");
        assert_eq!(params["ability"]["targets"][0]["min"], 1);
        for text in [
            "Power-up — {6}{G}: Unrecognized operation.",
            "Power-up — {6}{G}: Add {R}.",
            "Power-up — {2}, {T}: Gain 6 life.",
            "Power-up — {3}: Draw a card. Activate only twice each turn.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-DSL-014. CR 702.57a–b.
    #[test]
    fn forecast_preserves_activation_targets_and_reveal_window() {
        let ability =
            parse("Forecast — {4}{R}, Reveal Synthetic Wage from your hand: Tap target creature.");
        assert_eq!(ability[0]["keyword"], "FORECAST", "{ability}");
        let body = &ability[0]["params"]["ability"];
        assert_eq!(body["cost"].as_array().unwrap().len(), 1);
        assert_eq!(body["targets"][0]["min"], 1);
        assert_eq!(body["effect"][0]["op"], "TAP_OR_UNTAP");
        assert_eq!(body["effect"][0]["action"], "TAP");
        for text in [
            "Forecast — {T}, Reveal Synthetic Wage from your hand: Gain 4 life.",
            "Forecast — {3}, Reveal Synthetic Wage from your hand: Add {U}.",
            "Forecast — {3}, Reveal Synthetic Wage from your hand: Draw a card. Activate only during combat.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.1b, 602.5d.
    #[test]
    fn activation_windows_preserve_limits_and_conditions() {
        for (window, key) in [
            ("your upkeep", "YOUR_UPKEEP"),
            ("any upkeep step", "UPKEEP"),
            ("an opponent's upkeep", "OPPONENT_UPKEEP"),
            (
                "your turn, before attackers are declared",
                "YOUR_TURN_BEFORE_ATTACKERS",
            ),
            ("the declare attackers step", "DECLARE_ATTACKERS"),
            ("the declare blockers step", "DECLARE_BLOCKERS"),
            ("the end of combat step", "END_OF_COMBAT"),
        ] {
            let ast = parse(&format!(
                "{{2}}: Gain 9 life. Activate only during {window} and only once each turn."
            ));
            assert_eq!(ast[0]["timing"], key, "{window}: {ast}");
            assert_eq!(ast[0]["limits"][0]["perTurn"], 1);
        }
        let ability = parse(
            "{4}: Gain 8 life. Activate only during your upkeep and only if you control an artifact.",
        );
        assert_eq!(
            ability[0]["activateOnlyIf"]["pred"], "CONTROLS",
            "{ability}"
        );
        assert_eq!(ability[0]["timing"], "YOUR_UPKEEP");
        for window in [
            "the last upkeep",
            "your turn, after attackers are declared",
            "your upkeep and only during combat",
        ] {
            assert_eq!(
                parse(&format!(
                    "{{4}}: Gain 8 life. Activate only during {window}."
                )),
                json!([])
            );
        }
    }

    /// REQ-ING-006, REQ-ING-008. CR 702.142a, 702.177a, 702.178a.
    #[test]
    fn activated_keyword_restrictions_survive_complex_bodies() {
        let speed =
            parse("Max speed — {6}, Exile Synthetic Wage from your graveyard: Gain 7 life.");
        assert_eq!(
            speed[0]["condition"]["pred"], "PLAYER_HAS_MAX_SPEED",
            "{speed}"
        );
        assert_eq!(speed[0]["functionsIn"], json!(["GRAVEYARD"]));
        let boast = parse("Boast — {4}, {T}: Deal 7 damage to target creature.");
        assert_eq!(
            boast[0]["activateOnlyIf"]["kind"], "attackedThisTurn",
            "{boast}"
        );
        assert_eq!(boast[0]["limits"][0]["perTurn"], 1);
        assert_eq!(boast[0]["targets"][0]["min"], 1);
        let exhaust = parse("Exhaust — {5}, {T}: Gain 9 life.");
        assert_eq!(exhaust[0]["limits"][0]["perGame"], 1, "{exhaust}");
        for text in [
            "Max speed — Gain 7 life.",
            "Boast — Gain 8 life.",
            "Exhaust — {4}: Invent a new action.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 118.3, 601.2h.
    #[test]
    fn activation_payment_qualities_scope_each_alternative() {
        for (fee, predicate) in [
            ("Sacrifice a creature with flying", "HAS_KEYWORD"),
            ("Sacrifice a land with a rust counter on it", "HAS_COUNTER"),
            (
                "Tap another untapped creature you control with flying",
                "HAS_KEYWORD",
            ),
            ("Sacrifice enchanted artifact", "ENCHANTED"),
            ("Discard a land card or Spirit card", "HAS_SUBTYPE"),
        ] {
            let text = format!("{fee}: You gain 7 life.");
            let action = parse(&text);
            let selector = &action[0]["cost"][0]["selector"];
            assert!(
                selector.to_string().contains(predicate),
                "{text} {selector}"
            );
        }
        let result = parse("Sacrifice an enchantment or another artifact: You gain 7 life.");
        let terms = &result[0]["cost"][0]["selector"]["conditions"];
        assert!(!terms[0].to_string().contains("SELF"), "{result}");
        assert!(terms[1].to_string().contains("SELF"), "{result}");
        for bad in [
            "sacrifice a creature with power x",
            "sacrifice a land with size two",
        ] {
            assert!(keyword_payments(bad).is_none());
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 113.7a, 605.3b.
    #[test]
    fn payment_source_and_quantity() {
        let combined =
            parse("Remove four charge counters from Synthetic Wage and sacrifice it: Gain 8 life.");
        assert_eq!(
            combined[0]["cost"][0]["cost"], "REMOVE_COUNTERS",
            "{combined}"
        );
        assert_eq!(combined[0]["cost"][1]["cost"], "SACRIFICE");
        assert_eq!(
            parse("Discard a card and sacrifice it: Gain 8 life."),
            json!([])
        );
        for fee in [
            "{3}, Discard Synthetic Wage",
            "Remove two charge counters from Synthetic Wage",
        ] {
            let node = parse(&format!("{fee}: It deals 5 damage to target creature."));
            assert_eq!(node[0]["effect"][0]["source"]["ref"], "SELF", "{node}");
        }
        let own = parse("{6}, Sacrifice Synthetic Wage: It deals 9 damage to target creature.");
        assert_eq!(own[0]["effect"][0]["source"]["ref"], "SELF", "{own}");
        let other = parse("{6}, Sacrifice another creature: It deals 9 damage to target creature.");
        assert_ne!(other[0]["effect"][0]["source"]["ref"], "SELF");
        let amount = parse("{T}: Add an amount of {R} equal to Synthetic Wage's power.");
        assert_eq!(
            amount[0]["effect"][0]["times"]["ATTR"]["attr"], "POWER",
            "{amount}"
        );
        for (text, expected) in [
            ("three mana of different colors", 10),
            ("four mana in any combination of {G} and/or {B}", 5),
            ("three mana in any combination of {G}, {B}, and/or {W}", 10),
            ("three mana in any combination of colors", 35),
        ] {
            let nodes = parse(&format!("{{T}}: Add {text}."));
            assert_eq!(
                nodes[0]["effect"][0]["modes"].as_array().map(Vec::len),
                Some(expected),
                "{nodes}"
            );
        }
        for text in [
            "six mana of different colors",
            "two mana in any combination of {G} and/or {G}",
            "two mana in any combination of {G}, {U}, and/or {G}",
            "two mana in any combination of {G}, {R} and/or {U}",
            "an amount of {B} equal to its height",
        ] {
            assert_eq!(parse(&format!("{{T}}: Add {text}.")), json!([]));
        }
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.6.
    #[test]
    fn restriction_tags_preserve_subtype_and_spending_purpose() {
        for (what, tag) in [
            ("activate abilities of artifacts", "ability:artifact"),
            ("cast multicolored spells", "spell:multicolored"),
            ("cast Goblin spells", "spell:subtype:goblin"),
            ("cast an Elf creature spell", "spell:creature:elf"),
            ("cast a spell from your graveyard", "spell:graveyard"),
            (
                "cast Goblin spells or activate abilities of Goblins",
                "subtype:goblin:spell-or-ability",
            ),
            ("cast spells from your graveyard", "spell:graveyard"),
            (
                "cast an artifact spell or activate an ability",
                "artifact:spell-or-any-ability",
            ),
            (
                "cast creature spells or activate abilities of creatures",
                "creature:spell-or-ability",
            ),
        ] {
            let text = format!("{{T}}: Add {{G}}. Spend this mana only to {what}.");
            let value = parse(&text);
            assert_eq!(
                value[0]["effect"][0]["params"]["spendOnly"], tag,
                "{what}: {value}"
            );
        }
        for what in [
            "cast Goblin spells or activate abilities of Humans during your turn",
            "cast speculatives spells",
            "cast spells from a graveyard",
        ] {
            assert_eq!(
                parse(&format!(
                    "{{T}}: Add {{G}}. Spend this mana only to {what}."
                )),
                json!([])
            );
        }
    }

    /// REQ-ING-006, REQ-ING-008, REQ-CAST-001. CR 601.2b, 601.2f.
    #[test]
    fn payment_components() {
        for (prefix, kind) in [
            ("Pay X life", "PAY_LIFE"),
            ("Sacrifice another artifact or creature", "SACRIFICE"),
            ("Tap two untapped creatures you control", "TAP_OBJECTS"),
            (
                "Tap four untapped artifacts, creatures, and/or lands you control",
                "TAP_OBJECTS",
            ),
            ("Discard two cards at random", "DISCARD"),
            ("Discard your hand", "DISCARD"),
            (
                "Remove X charge counters from Synthetic Wage",
                "REMOVE_COUNTERS",
            ),
            ("Put a +1/+1 counter on Synthetic Wage", "PUT_COUNTERS"),
            ("Pay {E}{E}", "PAY_ENERGY"),
            (
                "Return a land you control to its owner's hand",
                "RETURN_TO_HAND",
            ),
            ("Collect evidence 8", "COLLECT_EVIDENCE"),
            (
                "Exile a creature card from your graveyard",
                "EXILE_FROM_ZONE",
            ),
            ("Reveal an artifact card from your hand", "REVEAL"),
            ("Forage", "FORAGE"),
            ("Waterbend {3}", "WATERBEND"),
        ] {
            let node = parse(&format!(
                "{{2}}, {prefix}: Gain 7 life. Activate only as a sorcery."
            ));
            assert_eq!(node[0]["cost"][1]["cost"], kind, "{prefix}: {node}");
            assert_eq!(node[0]["timing"], "SORCERY");
        }
    }

    /// REQ-ING-006, REQ-ING-008. CR 201.5, 400.5, 605.1a.
    #[test]
    fn ordered_exile_named_discard_and_counted_energy() {
        let exile = parse("{T}, Exile the top three cards of your library: Add {U}.");
        let cost = &exile[0]["cost"][1];
        assert_eq!(cost["zone"], "LIBRARY", "{exile}");
        assert_eq!(cost["selector"]["ordering"]["by"], "ZONE_POSITION");
        assert_eq!(cost["selector"]["count"], json!({"LITERAL":3}));
        assert_eq!(exile[0]["isManaAbility"], false);
        let yard = parse("Exile the top creature card of your graveyard: Gain 5 life.");
        assert_eq!(yard[0]["cost"][0]["zone"], "GRAVEYARD", "{yard}");
        let energy = parse("Pay seven {E}: Draw a card.");
        assert_eq!(
            energy[0]["cost"][0]["amount"],
            json!({"LITERAL":7}),
            "{energy}"
        );
        let reveal = parse("{3}, Reveal Synthetic Wage from your hand: Gain 4 life.");
        assert_eq!(reveal[0]["functionsIn"], json!(["HAND"]), "{reveal}");
        assert_eq!(reveal[0]["cost"][1]["selector"]["ref"], "SELF");
        let named = parse("Discard another card named Synthetic Wage: Gain 9 life.");
        assert_eq!(
            named[0]["cost"][0]["selector"]["conditions"][0]["value"]["name"], "Synthetic Wage",
            "{named}"
        );
        let either = parse("Sacrifice another enchantment or an artifact: Gain 3 life.");
        assert_eq!(either[0]["cost"][0]["selector"]["op"], "OR", "{either}");
        for invalid in [
            "{T}, Reveal Synthetic Wage from your hand: Gain 4 life.",
            "Pay seven {E}{E}: Draw a card.",
            "Discard another card named Somebody Else: Gain 9 life.",
        ] {
            assert_eq!(parse(invalid), json!([]), "{invalid}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 122.1, 601.2h.
    #[test]
    fn selected_counter_costs_keep_the_scope_and_kind() {
        for (prefix, among, kind) in [
            ("Remove two counters from Synthetic Wage", false, None),
            ("Remove a counter from a permanent you control", false, None),
            (
                "Remove three counters from among creatures you control",
                true,
                None,
            ),
            (
                "Remove four +1/+1 counters from among creatures you control",
                true,
                Some("+1/+1"),
            ),
        ] {
            let node = parse(&format!("{prefix}: Gain 4 life."));
            let cost = &node[0]["cost"][0];
            assert_eq!(cost["cost"], "REMOVE_SELECTED_COUNTERS", "{prefix} {node}");
            assert_eq!(cost["kind"].as_str(), kind);
            assert_eq!(cost["among"], among);
        }
        for prefix in [
            "Remove two counters from two creatures you control",
            "Remove a counter from among creatures you don't control",
        ] {
            assert_eq!(parse(&format!("{prefix}: Gain 4 life.")), json!([]));
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 613.4d, 611.2c.
    #[test]
    fn switch_pt_uses_the_last_layer_and_keeps_target_history() {
        for (text, kind, who) in [
            (
                "Switch target creature's power and toughness until end of turn.",
                "SPELL",
                "TARGET",
            ),
            (
                "{3}: Switch Synthetic Wage's power and toughness until end of turn. Activate no more than twice each turn.",
                "ACTIVATED",
                "SELF",
            ),
            (
                "Whenever Synthetic Wage attacks, switch target creature's power and toughness until end of turn.",
                "TRIGGERED",
                "TARGET",
            ),
            (
                "Switch enchanted creature's power and toughness until end of turn.",
                "SPELL",
                "ENCHANTED",
            ),
        ] {
            let a = parse(text);
            assert_eq!(a[0]["kind"], kind, "{text} {a}");
            let change = &a[0]["effect"][0]["effects"][0];
            assert_eq!(change["layer"], "7d");
            assert_eq!(change["modification"]["op"], "SWITCH_PT");
            assert_eq!(change["affected"]["ref"], who);
            if kind == "ACTIVATED" {
                assert_eq!(a[0]["limits"][0]["perTurn"], 2);
            }
        }
        let all = parse("Switch each creature's power and toughness until end of turn.");
        assert_eq!(
            all[0]["effect"][0]["effects"][0]["affected"]["pred"], "IS_CREATURE",
            "{all}"
        );
        assert_eq!(
            parse("Switch its power and toughness until end of turn."),
            json!([])
        );
        assert_eq!(
            parse("{3}: Gain 3 life. Activate no more than zero times each turn."),
            json!([])
        );
        let n = parse("{3}: Gain 3 life. Activate no more than four times each turn.");
        assert_eq!(n[0]["limits"][0]["perTurn"], 4);
    }

    /// REQ-ING-006, REQ-CAST-001. CR 601.2b, 118.8a, 118.9a.
    #[test]
    fn ordered_timing_and_cost_constraints() {
        let either = parse(
            "{T}: Add {W} or {G}. Activate only if Synthetic Wage entered this turn or if you control a basic land.",
        );
        assert_eq!(either[0]["activateOnlyIf"]["op"], "OR", "{either}");
        assert_eq!(
            either[0]["activateOnlyIf"]["conditions"][0]["pred"],
            "ENTERED_THIS_TURN"
        );
        assert_eq!(
            either[0]["activateOnlyIf"]["conditions"][1]["pred"],
            "CONTROLS"
        );
        // A condition limits no count of activations: each output is an ability with the gate.
        assert_eq!(either.as_array().unwrap().len(), 2, "{either}");
        assert_eq!(either[1]["activateOnlyIf"], either[0]["activateOnlyIf"]);
        assert_eq!(either[1]["effect"][0]["op"], "NATIVE_EFFECT");
        assert_eq!(
            parse(
                "{T}: Add {W}. Activate only if Synthetic Wage entered this turn or if the moon is high."
            ),
            json!([])
        );
        let ability = parse(
            "{1}, Remove two charge counters from another creature you control: Gain 6 life. Activate only during an opponent's turn and only twice each turn.",
        );
        assert_eq!(ability[0]["timing"], "OPPONENT_TURN");
        assert_eq!(ability[0]["limits"][0]["perTurn"], 2);
        assert_eq!(
            ability[0]["cost"][1]["from"]["conditions"][1]["pred"],
            "CONTROLLED_BY"
        );
        assert_eq!(
            parse("{2}: Gain 6 life. Activate only once.")[0]["limits"][0]["perGame"],
            1
        );
        assert_eq!(
            parse("{2}: Gain 6 life. Activate only once and only twice each turn."),
            json!([])
        );
        assert_eq!(
            parse("Exile Synthetic Wage from your hand: Add {W}.")[0]["functionsIn"],
            json!(["HAND"])
        );
        assert_eq!(
            parse("{T}, Remove a charge counter from Synthetic Wage: Add one mana of any color.")
                [0]["effect"][0]["modes"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
    }

    /// REQ-ING-006, REQ-CAST-001. CR 601.2b, 118.8a, 118.9a.
    #[test]
    fn additional_and_alternative_costs() {
        let gated = parse(
            "If it's not your turn, you may exile a green card from your hand rather than pay this spell's mana cost.",
        );
        assert!(gated[0]["condition"].is_object(), "{gated}");
        assert_eq!(gated[0]["effects"][0]["cost"][0]["zone"], "HAND");
        assert_eq!(
            parse(
                "If it's not your turn and an opponent agrees, you may pay {6} rather than pay this spell's mana cost."
            ),
            json!([])
        );

        for (text, kind, optional) in [
            (
                "As an additional cost to cast this spell, discard X cards.",
                "ADDITIONAL_COST_REQUIRE",
                json!(false),
            ),
            (
                "As an additional cost to cast this spell, you may sacrifice an artifact or creature.",
                "ADDITIONAL_COST_REQUIRE",
                json!(true),
            ),
            (
                "You may pay {4} and discard two cards rather than pay this spell's mana cost.",
                "ALT_COST_GRANT",
                Value::Null,
            ),
        ] {
            let node = parse(text);
            let effect = &node[0]["effects"][0];
            assert_eq!(effect["kind"], kind, "{text}: {node}");
            assert_eq!(effect["optional"], optional);
            if optional.is_null() {
                assert_eq!(effect["cost"][1]["count"]["LITERAL"], 2);
            }
        }
    }

    /// REQ-ING-006, REQ-ING-010. CR 702.29a, 702.29e.
    #[test]
    fn cycling_qualities_are_library_filters() {
        let basic = parse("Basic landcycling {5}");
        let q = &basic[0]["params"]["quality"];
        assert_eq!(basic[0]["keyword"], "CYCLING", "{basic}");
        assert_eq!(q["zones"], json!(["LIBRARY"]));
        assert_eq!(q["conditions"][0]["pred"], "HAS_SUPERTYPE");
        assert_eq!(q["conditions"][1]["value"]["name"], "Land");
        let creature = parse("Wizardcycling {4}");
        assert_eq!(creature[0]["params"]["quality"]["pred"], "HAS_SUBTYPE");
        assert!(parse("Cycling {4}")[0]["params"].get("quality").is_none());
        for bad in [
            "Recycling {6}",
            "Typecycling {4}",
            "Basic landcycling {ZQ}",
            "Wizardcycling {4} except on Tuesdays",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-006/008. CR 605.3b. An "instead" is a replacement,
    /// never an extra output or a second activated ability.
    #[test]
    fn mana_conditions_choose_exactly_one_output_or_a_separate_bonus() {
        let output =
            parse("{T}: Add {B}. If you control five or more artifacts, add {B}{B}{B} instead.");
        assert_eq!(output.as_array().unwrap().len(), 1, "{output}");
        let step = &output[0]["effect"][0];
        assert_eq!(step["op"], "IF");
        assert_eq!(step["then"][0]["params"]["mana"], "{B}{B}{B}");
        assert_eq!(step["else"][0]["params"]["mana"], "{B}");
        let choice = parse(
            "{T}: Add one mana of any color. If you control a creature with power 7 or greater, add three mana of any one color instead.",
        );
        let step = &choice[0]["effect"][0];
        assert_eq!(
            step["then"][0]["modes"][0]["effect"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            step["else"][0]["modes"][0]["effect"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let gain = parse("{T}: Add {W}. If you control another artifact, you gain 4 life.");
        assert_eq!(gain[0]["effect"][1]["then"][0]["op"], "GAIN_LIFE");
        for bad in [
            "{t}: add {g}. if you control a creature, add {u} instead and draw a card.",
            "{t}: add {w}. if you control a plane, add {x} instead.",
        ] {
            assert!(
                mana_choices(RulesVocabulary::bundled().unwrap(), "bonus", (0, 1), bad).is_none()
            );
        }
    }

    /// REQ-ING-006, REQ-ING-008. CR 106.6, 602.2, 605.3b.
    #[test]
    fn mana_filters_keep_resource_costs_with_their_output_choice() {
        for (input, kinds) in [
            (
                "{3}, {T}, Pay 4 life",
                vec!["PAY_MANA", "TAP_SOURCE", "PAY_LIFE"],
            ),
            ("{2}, {Q}", vec!["PAY_MANA", "UNTAP_SOURCE"]),
            ("{T}, Forage", vec!["TAP_SOURCE", "FORAGE"]),
            (
                "{T}, Exert Synthetic Wage",
                vec!["TAP_SOURCE", "EXERT_SOURCE"],
            ),
            (
                "{T}, Collect evidence 4",
                vec!["TAP_SOURCE", "COLLECT_EVIDENCE"],
            ),
            (
                "{T}, Exile three cards from your graveyard",
                vec!["TAP_SOURCE", "EXILE_FROM_ZONE"],
            ),
            (
                "{3}, Exile Synthetic Wage from your graveyard",
                vec!["PAY_MANA", "EXILE_FROM_ZONE"],
            ),
        ] {
            let all = parse(&format!("{input}: Add one mana of any color."));
            let [ability] = all.as_array().unwrap().as_slice() else {
                panic!("{input} {all}")
            };
            assert_eq!(ability["effect"][0]["op"], "CHOOSE_MODE", "{input}");
            let costs = ability["cost"].as_array().unwrap();
            assert_eq!(
                costs
                    .iter()
                    .map(|c| c["cost"].as_str().unwrap())
                    .collect::<Vec<_>>(),
                kinds,
                "{input}"
            );
            if input.contains("Exile Synthetic Wage") {
                assert_eq!(ability["functionsIn"], json!(["GRAVEYARD"]));
            }
        }
    }

    /// REQ-ING-006, REQ-ING-009, REQ-DSL-015. CR 106.6, 903.4.
    #[test]
    fn constrained_outputs() {
        let nodes = parse(
            "{T}, Pay 3 life: Add three mana of any one color. Spend this mana only to cast a creature spell.",
        );
        assert_eq!(nodes.as_array().unwrap().len(), 1);
        let modes = nodes[0]["effect"][0]["modes"].as_array().unwrap();
        assert_eq!(modes.len(), 5);
        for node in modes {
            assert_eq!(node["effect"].as_array().unwrap().len(), 3);
            for effect in node["effect"].as_array().unwrap() {
                assert_eq!(effect["params"]["spendOnly"], "spell:creature");
                assert!(effect["params"].get("mana").is_none());
            }
        }
        for text in [
            "{T}, Discard a card: Add {R} or {W}.",
            "Tap an untapped creature you control: Add one mana of any color.",
        ] {
            let nodes = parse(text);
            assert_eq!(nodes.as_array().unwrap().len(), 1, "{text}");
            assert_eq!(nodes[0]["effect"][0]["op"], "CHOOSE_MODE");
        }
        for (usage, tag) in [
            (
                "cast instant and sorcery spells",
                "spell:instant-or-sorcery",
            ),
            ("cast creature spells", "spell:creature"),
            (
                "cast an artifact spell or activate an ability of an artifact source",
                "artifact:spell-or-ability",
            ),
            ("cast a noncreature spell", "spell:noncreature"),
            ("activate abilities of land sources", "ability:land"),
        ] {
            let node = parse(&format!(
                "{{T}}: Add {{W}}. Spend this mana only to {usage}."
            ));
            assert_eq!(node[0]["effect"][0]["params"]["spendOnly"], tag, "{node}");
        }
        for text in [
            "{T}: Add X mana of any one color, where X is Synthetic Wage's power.",
            "{T}: Add X mana of any one color, where X is the number of charge counters on Synthetic Wage.",
            "{T}, Remove X charge counters from Synthetic Wage: Add X mana of any one color.",
        ] {
            let dynamic = parse(text);
            assert_eq!(dynamic.as_array().unwrap().len(), 1, "{text}: {dynamic}");
            let modes = dynamic[0]["effect"][0]["modes"].as_array().unwrap();
            assert_eq!(modes.len(), 5);
            assert!(modes.iter().all(|m| m["effect"][0]["op"] == "REPEAT"));
        }
        for (expression, kind) in [
            (
                "the number of basic land types among lands you control",
                "MEMORY",
            ),
            ("the number of creature cards in your graveyard", "COUNT"),
            (
                "the greatest toughness among creatures you control",
                "AGGREGATE",
            ),
            ("the amount of life you gained this turn", "HISTORY"),
        ] {
            let line =
                format!("{{T}}: Add X mana in any combination of colors, where X is {expression}.");
            let dynamic = parse(&line);
            let repeat = &dynamic[0]["effect"][0];
            assert_eq!(repeat["op"], "REPEAT", "{line}");
            assert!(repeat["times"].get(kind).is_some(), "{repeat}");
            assert_eq!(repeat["body"][0]["modes"].as_array().unwrap().len(), 5);
        }
        for expr in [
            "the number of cards in your hand",
            "the greatest power among creatures you control twice",
            "the amount of life a player gained this turn",
        ] {
            assert!(mana_factor(expr).is_none());
        }
        let distributed = parse(
            "{2}, Remove X charge counters from Synthetic Wage: Add X mana in any combination of {W} and/or {U}.",
        );
        assert_eq!(distributed[0]["effect"][0]["times"], "X", "{distributed}");
        assert_eq!(
            distributed[0]["effect"][0]["body"][0]["modes"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let unit = &distributed[0]["effect"][0]["body"][0]["modes"][0]["effect"][0]["params"];
        assert_eq!(unit["mana"], "{W}");
        assert!(unit.get("chosenColor").is_none());
        let bonus = parse(
            "{T}, Remove any number of charge counters from Synthetic Wage: Add {R}, then add an additional {R} for each charge counter removed this way.",
        );
        assert_eq!(
            bonus[0]["effect"][0]["times"]["MATH"]["op"], "ADD",
            "{bonus}"
        );
        assert_eq!(
            parse(
                "{T}, Remove any number of charge counters from Synthetic Wage: Add {W}, then add an additional {R} for each charge counter removed this way."
            ),
            json!([])
        );
        let taxed = parse("{3}, {T}: Add {G} for each Forest you control.");
        assert_eq!(taxed[0]["effect"][0]["op"], "REPEAT", "{taxed}");
        let variable = parse(
            "{T}, Remove any number of charge counters from Synthetic Wage: Add {U} for each charge counter removed this way.",
        );
        assert_eq!(variable[0]["cost"][1]["amount"], "X", "{variable}");
        assert_eq!(variable[0]["effect"][0]["times"], "X");
        assert_eq!(
            parse(
                "{T}, Remove any number of charge counters from Synthetic Wage: Add {U} for each time counter removed this way."
            ),
            json!([])
        );
        let counted = parse("{T}: Add {U}{G} for each creature you control.");
        assert_eq!(
            counted[0]["effect"][0]["times"]["COUNT"]["zones"],
            json!(["BATTLEFIELD"]),
            "{counted}"
        );
        let source = parse("{T}: Add {B} for each charge counter on Synthetic Wage.");
        assert_eq!(
            source[0]["effect"][0]["times"]["ATTR"]["attr"]["COUNTERS"], "charge",
            "{source}"
        );
        let loyalty = parse("+1: Add one mana of any color.");
        assert_eq!(loyalty[0]["isManaAbility"], false);
        assert_eq!(
            loyalty[0]["effect"][0]["modes"].as_array().unwrap().len(),
            5
        );
        let draw = parse("{6}, {T}, Sacrifice Synthetic Wage: Add {U}{W}. Draw a card.");
        assert_eq!(draw[0]["effect"][1]["op"], "DRAW", "{draw}");
        assert_eq!(draw[0]["isManaAbility"], false);
        let choice = parse(
            "{5}, {T}, Sacrifice Synthetic Wage: Add one mana of any color. Draw two cards. (Activate only as an instant.)",
        );
        assert_eq!(choice[0]["isManaAbility"], false, "{choice}");
        assert_eq!(choice[0]["effect"][0]["op"], "CHOOSE_MODE");
        assert_eq!(choice[0]["effect"][1]["op"], "DRAW");
        let leader = parse("{T}: Add one mana of any color in your leader's color identity.");
        assert_eq!(
            leader[0]["effect"][0]["modes"][4]["effect"][0]["params"]["onlyLeaderColor"], true,
            "{leader}"
        );
        assert_eq!(
            parse("{T}: Add one mana of any color in an opponent's leader's color identity."),
            json!([])
        );
        let empty = parse(
            "{T}, Remove a charge counter from Synthetic Wage: Add {W}{U}. If there are no charge counters on Synthetic Wage, sacrifice it.",
        );
        assert_eq!(
            empty[0]["effect"][1]["then"][0]["op"], "SACRIFICE",
            "{empty}"
        );
        assert_eq!(
            parse(
                "{T}, Remove a charge counter from Synthetic Wage: Add {W}. If there are no time counters on Synthetic Wage, sacrifice it."
            ),
            json!([])
        );
        let skipped =
            parse("{T}: Add {W} or {G}. Synthetic Wage doesn't untap during your next untap step.");
        assert_eq!(
            skipped[0]["effect"][1]["effects"][0]["nextUntap"], "CONTROLLER",
            "{skipped}"
        );
        assert_eq!(
            skipped[0]["effect"][0]["modes"].as_array().unwrap().len(),
            2
        );
        let combined =
            parse("{T}: Add {U} or {G}. You gain 3 life. Put a charge counter on Synthetic Wage.");
        assert_eq!(combined[0]["effect"][0]["op"], "CHOOSE_MODE", "{combined}");
        assert_eq!(combined[0]["effect"][1]["op"], "GAIN_LIFE");
        assert_eq!(combined[0]["effect"][2]["op"], "PUT_COUNTERS");
        let target = parse("{T}: Add {B}. Target player gains 1 life.");
        assert_eq!(target[0]["isManaAbility"], false, "{target}");
        assert_eq!(target[0]["targets"].as_array().unwrap().len(), 1);
        assert_eq!(
            parse("{T}: Add {B}. Target player gains 1 life unless tired."),
            json!([])
        );
        let damaged = parse("{T}: Add {U} or {B}. Synthetic Wage deals 3 damage to you.");
        assert_eq!(damaged[0]["effect"][0]["op"], "CHOOSE_MODE");
        assert_eq!(damaged[0]["effect"][1]["op"], "DEAL_DAMAGE");
        assert_eq!(damaged[0]["effect"][1]["amount"]["LITERAL"], 3);
        let combinations = parse("{T}: Add two mana in any combination of colors.");
        let modes = combinations[0]["effect"][0]["modes"].as_array().unwrap();
        assert_eq!(modes.len(), 15);
        assert_eq!(modes[1]["id"], "WU");
        assert_eq!(modes[1]["effect"][0]["params"]["chosenColor"], "W");
        assert_eq!(modes[1]["effect"][1]["params"]["chosenColor"], "U");
        assert!(modes.iter().all(|m| m["id"] != "UW"));
        let nodes = parse("{T}: Add {U}{R} or {G}{G}.");
        assert_eq!(nodes[1]["effect"][0]["params"]["mana"], "{G}{G}");
        for text in [
            "{T}: Add {C}. Spend this mana only to cast a red spell.",
            "{T}: Add {C} or {G}. Activate only once each turn and only twice each turn.",
            "{T}: Add {W} or {R}. Unknown.",
            "As an additional cost to cast this spell, you may discard a card or pay 7 life.",
            "As an additional cost to cast this spell, sacrifice Synthetic Wage.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-ING-010. CR 701.37a, 701.41a, 701.47a, 701.62a.
    #[test]
    fn actions_in_instruction_position() {
        for (text, op) in [
            ("{3}, {T}: Adapt 4.", "IF"),
            ("{X}{U}: Monstrosity X.", "IF"),
            ("{4}: Monstrosity 2.", "IF"),
            ("Bolster 4.", "PUT_COUNTERS"),
            ("The Ring tempts you.", "RING_TEMPTS"),
            ("{5}: Venture into the dungeon.", "VENTURE"),
            ("{3}: Discover 5.", "DISCOVER"),
            ("{3}: Incubate 5.", "INCUBATE"),
            ("{2}: Amass Zombies 4.", "AMASS"),
            ("{2}: Target creature explores.", "EXPLORE"),
            ("{T}: Synthetic Wage endures 6.", "FOR_EACH"),
            ("{2}: Investigate twice.", "REPEAT"),
            ("{3}: Proliferate twice.", "REPEAT"),
            ("{4}: Manifest dread three times.", "REPEAT"),
            ("{2}: Empower ally 3.", "EMPOWER_ALLY"),
            ("{3}: Earthbend 5.", "REPEAT"),
            ("{T}: Goad target creature.", "GOAD"),
            ("{3}: Airbend target artifact.", "REPEAT"),
            ("{T}: Heal target creature.", "NATIVE_EFFECT"),
            ("{1}: Target creature connives.", "CONNIVE"),
            ("{2}: Manifest the top card of your library.", "MANIFEST"),
            ("{4}: Cloak the top card of your library.", "CLOAK"),
            ("{3}: Populate.", "POPULATE"),
            ("Manifest dread.", "REPEAT"),
            ("Time travel.", "NATIVE_EFFECT"),
            ("{3}: Detain target creature.", "CREATE_CONTINUOUS_EFFECT"),
            ("{4}: Suspect target creature.", "SET_DESIGNATION"),
        ] {
            let node = parse(text);
            assert_eq!(node[0]["effect"][0]["op"], op, "{text}: {node}");
        }
        assert_eq!(
            parse("Amass Wizards 4.")[0]["effect"][0]["subtype"],
            "Wizard"
        );
        let earth = parse("Earthbend 4.");
        assert_eq!(earth[0]["targets"][0]["max"], 1, "{earth}");
        assert_eq!(earth[0]["effect"][0]["body"].as_array().unwrap().len(), 4);
        let supported = parse("{T}: Support 3.");
        let target = &supported[0]["targets"][0];
        assert_eq!(target["min"], 0);
        assert_eq!(target["max"], 3);
        assert_eq!(
            supported[0]["effect"][0]["objects"],
            json!({"ref":"TARGET","slot":0})
        );
        for unknown in [
            "Amass Counterfeit 4.",
            "{2}: Bolster three times.",
            "{3}: Discover 2. Unknown.",
            "{3}: Investigate some times.",
        ] {
            assert_eq!(parse(unknown), json!([]), "{unknown}");
        }
    }
    /// REQ-ING-006, REQ-ING-010. Exercise action expansion through both trial paths.
    #[test]
    fn action_registration_and_resolution() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let mut errors = vec![];
        for text in [
            "Add two mana in any combination of colors.",
            "Add {G} or {B}.",
            "Add {G}. Draw a card.",
            "Draw a card, then add one mana of any color.",
            "Earthbend 4.",
            "Amass Wizards 3.",
            "Empower ally 4.",
            "Heal target creature.",
            "Goad target creature.",
            "Airbend target artifact.",
            "Target creature connives.",
            "Manifest the top card of your library.",
            "Manifest dread.",
            "Cloak the top card of your library.",
            "Proliferate twice.",
        ] {
            let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000178","name":"Synthetic Lamp","layout":"normal","type_line":"Sorcery","mana_cost":"{2}","oracle_text":text})).unwrap();
            let built = crate::status::build(
                &[record],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let card = built.definitions.values().next().unwrap();
            if card.support_status != fineprint_dsl::card::SupportStatus::AutoParsed {
                errors.push(format!("{text} {:?} {:?}", built.issues, card.known_gaps));
            } else if let Err(error) = crate::tests::run_smoke(card) {
                errors.push(format!("{text} {error}"));
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }
    /// REQ-ING-006, REQ-ING-009, REQ-CAST-001. CR 601.2b, 602.1b.
    #[test]
    fn activation_and_cost_registration() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let mut errors = vec![];
        for text in [
            "Power-up — {6}: Gain 4 life.",
            "When Synthetic Lamp enters, clash with an opponent. If you win, put three charge counters on Synthetic Lamp.",
            "Forecast — {3}, Reveal Synthetic Lamp from your hand: Gain 3 life.",
            "Exhaust — {3}, {T}: Draw a card.",
            "{T}, Discard your hand: Gain 9 life.",
            "{T}, Discard your hand, Sacrifice Synthetic Lamp: Add two mana of any one color. Activate only as an instant.",
            "{T}: Gain 8 life. Activate only during your turn, before attackers are declared.",
            "{4}, Sacrifice Synthetic Lamp: It deals 7 damage to target creature.",
            "As an additional cost to cast this spell, sacrifice an artifact or pay {3}.",
            "As an additional cost to cast this spell, discard a card or pay 3 life.",
            "{T}: Add {C}. You gain 3 life.",
            "{3}, {T}, Sacrifice Synthetic Lamp: Add {C}{C}. Draw a card.",
            "{T}: Add {B}. Target player gains 1 life.",
            "{2}: Draw a card, then add {U}.",
            "Whenever you tap an artifact for mana, add an additional {G}{C}.",
            "Whenever a player taps an artifact for mana, that player adds one mana of any type that artifact produced.",
            "Whenever a land is tapped for mana, its controller adds an additional two mana in any combination of colors.",
        ] {
            let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000179","name":"Synthetic Lamp","layout":"normal","type_line":"Artifact","mana_cost":"{2}","oracle_text":text})).unwrap();
            let built = crate::status::build(
                &[record],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let card = built.definitions.values().next().unwrap();
            if card.support_status != fineprint_dsl::card::SupportStatus::AutoParsed {
                errors.push(format!("{text} {:?} {:?}", built.issues, card.known_gaps));
            } else if let Err(error) = crate::tests::run_smoke(card) {
                errors.push(format!("{text} {error}"));
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
    }

    /// REQ-ING-009, REQ-CAST-001. CR 106.12, 605.1b.
    #[test]
    fn triggered_mana_preserves_subject_and_choices() {
        for line in [
            "Whenever you tap an artifact for mana, add an additional {R}{G}.",
            "Whenever a player taps a basic land for mana, that player adds one mana of any type that land produced.",
            "Whenever enchanted land is tapped for mana, its controller adds an additional two mana in any combination of colors.",
            "Whenever enchanted artifact is tapped for mana, its controller adds an additional one mana of any color.",
        ] {
            let a = parse(line);
            assert_eq!(a[0]["isManaAbility"], true, "{line} {a}");
            assert_eq!(a[0]["trigger"]["event"]["filters"]["tappedForMana"], true);
        }
        for text in [
            "Whenever you tap a land for mana, add one mana of any type that creature produced.",
            "Whenever a player taps a land for mana, that player adds one mana of any type that land produced and draws a card.",
            "Whenever you tap a land for mana, add {G}. Then set it aside.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-DSL-014. CR 701.30.
    #[test]
    fn clash_conditions_are_bound_to_their_own_result() {
        let a = parse(
            "Draw two cards. Clash with an opponent. If you win, return Synthetic Wage to its owner's hand.",
        );
        let body = &a[0]["effect"];
        assert_eq!(body[1]["id"], "native.action.clash", "{a}");
        assert_eq!(body[2]["cond"]["lhs"]["MEMORY"], "action.clash.won");
        assert_eq!(body[2]["then"][0]["objects"]["ref"], "SELF");
        let a = parse(
            "When Synthetic Wage enters, clash with an opponent. If you win, put three charge counters on Synthetic Wage.",
        );
        assert_eq!(a[0]["effect"][1]["then"][0]["op"], "PUT_COUNTERS", "{a}");
        let a = parse(
            "Clash with an opponent. If you win, target player discards two cards. Otherwise, that player discards a card.",
        );
        assert_eq!(a[0]["targets"].as_array().map(Vec::len), Some(1), "{a}");
        assert_eq!(a[0]["effect"][1]["else"][0]["player"]["slot"], 0, "{a}");
        for bad in [
            "Clash with each opponent.",
            "Clash with defending player.",
            "If you win, gain 5 life.",
            "Clash with an opponent. If you win twice, gain 5 life.",
            "Clash with an opponent. If you win, gain 5 life. Otherwise, raise the stakes.",
        ] {
            assert_eq!(parse(bad), json!([]), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 602.2b, 601.2b.
    #[test]
    fn alternate_activation_is_one_ability_with_a_common_price() {
        let a = parse("{5}, {T} or {G}, {T}: Draw two cards. Activate only once each turn.");
        assert_eq!(a.as_array().unwrap().len(), 1, "{a}");
        assert_eq!(
            a[0]["cost"],
            json!([
            {"cost":"PAY_ONE_OF","options":[{"cost":"PAY_MANA","mana":"{5}"},{"cost":"PAY_MANA","mana":"{G}"}]},
            {"cost":"TAP_SOURCE"}])
        );
        assert_eq!(a[0]["limits"][0]["perTurn"], 1);
        let a = parse("{2}, {T}, Sacrifice an artifact or discard a nonland card: Gain 5 life.");
        assert_eq!(a[0]["cost"][0]["mana"], "{2}", "{a}");
        assert_eq!(a[0]["cost"][1]["cost"], "TAP_SOURCE");
        assert_eq!(a[0]["cost"][2]["options"][1]["cost"], "DISCARD");
        let a = parse("Pay 4 life or {5}: Draw two cards. Any player may activate this ability.");
        assert_eq!(a[0]["activators"], "ANY_PLAYER", "{a}");
        for text in [
            "{3}, {T} or {U}: Draw two cards.",
            "{3}, {T} or {3}, {T}: Draw two cards.",
            "{3}, {T} or {X}, {T}: Draw two cards.",
            "{3}, {T} or {G}, {T}: Add {C}.",
            "Pay 2 life or discard your hand: Draw two cards.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 113.7a, 608.2h, 701.43.
    #[test]
    fn immediate_cost_pronouns_use_the_named_source() {
        let hit = parse("{T}, Exert Synthetic Wage: It deals 3 damage to any target.");
        assert_eq!(hit[0]["cost"][1]["cost"], "EXERT_SOURCE", "{hit}");
        assert_eq!(hit[0]["effect"][0]["source"]["ref"], "SELF");
        let hit = parse(
            "Remove two charge counters from Synthetic Wage and sacrifice it: It deals 6 damage to any target.",
        );
        assert_eq!(hit[0]["effect"][0]["source"]["ref"], "SELF", "{hit}");
        for text in [
            "Remove two +1/+1 counters from Synthetic Wage: It gets +5/+5 until end of turn.",
            "{2}, Remove a charge counter from Synthetic Wage: It gains vigilance and menace until end of turn.",
        ] {
            let a = parse(text);
            assert_eq!(
                a[0]["effect"][0]["op"], "CREATE_CONTINUOUS_EFFECT",
                "{text} {a}"
            );
            assert!(a[0]["effect"][0].to_string().contains("SELF"));
        }
        for text in [
            "Discard a card: It deals 3 damage to target creature.",
            "Sacrifice another creature: It deals 3 damage to target creature.",
            "Remove a charge counter from an artifact you control: It gets +2/+2 until end of turn.",
            "Exert target creature: It deals 3 damage to any target.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 118.3, 118.9. One return
    /// instruction selects the entire group.
    #[test]
    fn plural_returns_are_single_payments() {
        let a = parse(
            "You may return two Islands you control to their owner's hand rather than pay Synthetic Wage's mana cost.",
        );
        let cost = &a[0]["effects"][0]["cost"];
        assert_eq!(cost.as_array().map(Vec::len), Some(1), "{a}");
        assert_eq!(cost[0]["cost"], "RETURN_TO_HAND");
        assert_eq!(cost[0]["count"]["LITERAL"], 2);
        let a =
            parse("{2}, Return three lands you control to their owners' hands: You gain 2 life.");
        assert_eq!(a[0]["cost"][1]["count"]["LITERAL"], 3, "{a}");
        assert_eq!(
            parse("Return three lands you control to its owner's hand: You gain 2 life."),
            json!([])
        );
    }

    /// REQ-ING-006, REQ-CAST-001. CR 118.9a, 601.2b, 601.2f.
    #[test]
    fn conditional_alternative_and_typed_discard() {
        for clause in [
            "you control a leader",
            "an opponent controls an island and you control a mountain",
            "you control a tapped creature",
        ] {
            let a = parse(&format!(
                "If {clause}, you may cast Synthetic Wage without paying its mana cost."
            ));
            assert!(!a[0]["condition"].is_null(), "{a} {clause}");
            assert_eq!(a[0]["effects"][0]["keyword"], "ALTERNATIVE");
            assert_eq!(a[0]["effects"][0]["cost"][0]["mana"], "{0}");
        }
        for noun in [
            "green",
            "wizard",
            "red creature",
            "artifact creature",
            "land",
        ] {
            let result = parse(&format!("Discard a {noun} card: You gain 3 life."));
            let cost = &result[0]["cost"][0];
            assert_eq!(cost["cost"], "DISCARD", "{noun} {result}");
            assert_eq!(cost["selector"]["zones"], json!(["HAND"]));
            assert!(cost["selector"].get("pred").is_some() || cost["selector"].get("op").is_some());
        }
        for text in [
            "If you control a leader, you may cast Synthetic Wage without paying its mana cost and as though it had flash.",
            "Discard a hypothetical card: You gain 3 life.",
        ] {
            assert_eq!(parse(text), json!([]));
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 601.3, 508.1, 509.1.
    #[test]
    fn cast_restrictions_are_not_permissions() {
        for (text, window) in [
            (
                "during the declare attackers step and only if you've been attacked this step",
                "ATTACKED_THIS_STEP",
            ),
            ("during the declare blockers step", "DECLARE_BLOCKERS"),
            (
                "during combat before blockers are declared",
                "COMBAT_BEFORE_BLOCKERS",
            ),
            (
                "during combat after blockers are declared",
                "COMBAT_AFTER_BLOCKERS",
            ),
            ("during combat on an opponent's turn", "OPPONENT_COMBAT"),
            ("if you've cast another spell this turn", "CAST_ANOTHER"),
            (
                "during combat on your turn before blockers are declared",
                "YOUR_COMBAT_BEFORE_BLOCKERS",
            ),
            (
                "during an opponent's turn, before attackers are declared",
                "OPPONENT_BEFORE_ATTACKERS",
            ),
            ("before the combat damage step", "BEFORE_COMBAT_DAMAGE"),
            ("after combat", "AFTER_COMBAT"),
            ("if you control five or more artifacts", "CONDITION"),
            ("if a creature died this turn", "CONDITION"),
            ("if you've cast another red spell this turn", "CONDITION"),
            (
                "if an opponent cast an enchantment spell this turn",
                "CONDITION",
            ),
        ] {
            let result = parse(&format!("Cast Synthetic Wage only {text}."));
            let rule = &result[0]["effects"][0];
            assert_eq!(rule["kind"], "PROHIBITION", "{result}");
            assert_eq!(rule["castOnly"], window);
            assert_eq!(result[0]["functionsIn"], json!(["STACK"]));
        }
        assert_eq!(
            parse("Cast Synthetic Wage only during combat after an opponent has drawn two cards."),
            json!([])
        );
    }

    /// REQ-ING-009, REQ-DSL-015. CR 106.6, 603.7. Each resolving
    /// instruction applies its own restriction to each unit of the output.
    #[test]
    fn req_ing_009_resolving_mana_carries_terms_and_spending_triggers() {
        let repeated =
            parse("When Synthetic Wage enters, add four {B}. Spend this mana only to cast spells.");
        let params = &repeated[0]["effect"][0]["params"];
        assert_eq!(params["mana"], "{B}{B}{B}{B}", "{repeated}");
        assert_eq!(params["spendOnly"], "spell");
        assert_eq!(parse("{T}: Add four {B}{R}."), json!([]));
        let trigger = parse(
            "When Synthetic Wage enters, add {U}{W}. Spend this mana only to cast instant and sorcery spells.",
        );
        let op = &trigger[0]["effect"][0];
        assert_eq!(
            op["params"]["spendOnly"], "spell:instant-or-sorcery",
            "{trigger}"
        );
        assert_eq!(op["params"]["mana"], "{U}{W}");
        let chosen = parse(
            "When Synthetic Wage enters, add three mana of any one color. Spend this mana only to activate abilities.",
        );
        let modes = chosen[0]["effect"][0]["modes"].as_array().unwrap();
        assert_eq!(modes.len(), 5);
        for mode in modes {
            let ops = mode["effect"].as_array().unwrap();
            assert_eq!(ops.len(), 3);
            for op in ops {
                assert_eq!(op["params"]["spendOnly"], "ability");
            }
        }
        let scaled = parse(
            "When Synthetic Wage enters, add {W} for each artifact you control. Spend this mana only to cast spells.",
        );
        assert_eq!(
            scaled[0]["effect"][0]["body"][0]["params"]["spendOnly"], "spell",
            "{scaled}"
        );
        for (extra, expected) in [
            (
                "a Wizard creature spell, scry 3",
                "trigger:scry:3:spell:creature:wizard",
            ),
            (
                "a spell with mana value 8 or greater, draw two cards",
                "trigger:draw:2:spell:mv-ge:8",
            ),
            (
                "an instant spell, you gain 4 life",
                "trigger:gain:4:spell:instant",
            ),
        ] {
            let line = format!("{{T}}: Add {{R}}. When you spend this mana to cast {extra}.");
            let a = parse(&line);
            assert_eq!(
                a[0]["effect"][0]["params"]["spellBenefit"], expected,
                "{line} {a}"
            );
        }
        for tail in [
            "Spend this mana only to banish abilities",
            "When you spend this mana to cast a spell, draw two cards and become synthetic",
            "When you spend this mana to cast a spell, gain 0 life",
        ] {
            let line = format!("When Synthetic Wage enters, add {{R}}. {tail}.");
            assert_eq!(parse(&line), json!([]), "{line}");
        }
    }

    /// REQ-ING-009, REQ-ING-010. CR 605.1a-b.
    #[test]
    fn ordinary_triggers_add_mana_on_resolution() {
        let kept = parse(
            "When Synthetic Wage enters, add {B} or {G}. Until end of turn, you don't lose this mana as steps and phases end.",
        );
        let modes = kept[0]["effect"][0]["modes"].as_array().unwrap();
        assert_eq!(modes.len(), 2);
        for mode in modes {
            assert_eq!(mode["effect"][0]["params"]["keepUntil"], "END_OF_TURN");
        }
        let single = parse(
            "When Synthetic Wage enters, add {R}{R}. Until end of turn, you don't lose this mana as steps and phases end.",
        );
        assert_eq!(single[0]["effect"][0]["params"]["keepUntil"], "END_OF_TURN");
        assert_eq!(
            parse(
                "When Synthetic Wage enters, add {G}. Until end of turn, you don't lose all unspent mana as steps and phases end."
            ),
            json!([])
        );

        let trigger = parse("When Synthetic Wage enters, add one mana of any color.");
        assert_eq!(trigger[0]["kind"], "TRIGGERED");
        assert_eq!(trigger[0]["effect"][0]["op"], "CHOOSE_MODE");
        assert!(trigger[0]["isManaAbility"] != true);
        let stack = parse("{2}: Draw a card, then add {U}.");
        assert_eq!(stack[0]["isManaAbility"], false, "{stack}");
        assert_eq!(stack[0]["effect"][0]["op"], "DRAW");
        assert_eq!(parse("{2}: You gain 1 life, then add {U}."), json!([]));
        assert_eq!(parse("Draw a card, then add {X}."), json!([]));
    }
    /// REQ-ING-006, REQ-CAST-001. CR 614.1c, 106.3.
    #[test]
    fn excluded_color_and_printed_output_share_one_tap() {
        let text = "Synthetic Wage enters tapped. As it enters, choose a color other than blue.\n{T}: Add {U} or one mana of the chosen color.";
        let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Land","oracle_text":text})).unwrap();
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let card = grammar.parse(&record);
        let [entry, tap] = card.abilities[0].as_slice() else {
            panic!("entry and tap expected")
        };
        assert!(
            entry.residue.is_empty() && tap.residue.is_empty(),
            "{entry:?} {tap:?}"
        );
        let choice = serde_json::to_value(&entry.ast[1]).unwrap();
        assert_eq!(
            choice["replaceWith"][0]["choice"]["candidates"]["ENUM"],
            json!(["W", "B", "R", "G"])
        );
        let first = serde_json::to_value(&tap.ast[0]).unwrap();
        assert_eq!(first["effect"][0]["params"]["mana"], "{U}");
        assert_eq!(tap.ast.len(), 6);
        assert!(needs_stored_color(tap));
        assert_eq!(
            parse("{T}: Add {U} or one mana of the chosen color."),
            json!([])
        );
    }

    /// REQ-ING-006, REQ-ING-009. CR 106.6, 614.1c.
    #[test]
    fn spending_filter_requires_the_chosen_type_on_this_source() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let text = "{T}: Add one mana of any color. Spend this mana only to cast a creature spell of the chosen type.";
        let line = "As Synthetic Wage enters, choose a creature type.\n";
        for (choice, expected) in [
            (String::new(), false),
            (line.to_string(), true),
            (line.repeat(2), false),
        ] {
            let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Land","oracle_text":format!("{choice}{text}")})).unwrap();
            let result = grammar.parse(&record);
            assert_eq!(result.fully_parsed(), expected, "{:?}", result.abilities);
            let production = result.abilities[0].last().unwrap();
            assert_eq!(needs_stored_type(production), expected);
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 614.1c, 903.4.
    #[test]
    fn chosen_color_requires_one_local_entry_choice() {
        let card = normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Artifact","mana_cost":"{1}","oracle_text":"As Synthetic Wage enters, choose a color.\n{T}: Add three mana of the chosen color."})).unwrap();
        let parsed = Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&card);
        assert!(parsed.fully_parsed(), "{:?}", parsed.abilities);
        let output = parsed.abilities[0].last().unwrap();
        assert!(needs_stored_color(output));
        assert!(
            output
                .ast
                .iter()
                .all(|a| json!(a)["effect"].as_array().unwrap().len() == 3)
        );
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        for (prefix, ok) in [
            ("As Synthetic Wage enters, choose a color.\n", true),
            (
                "Synthetic Wage enters tapped. As it enters, choose a color.\n",
                true,
            ),
            ("", false),
            ("Choose a color.\n", false),
            ("As Synthetic Wage enters, choose a creature type.\n", false),
            (
                "As Synthetic Wage enters, choose a color other than red.\n",
                true,
            ),
            (
                "As Synthetic Wage enters, choose a color other than silver.\n",
                false,
            ),
            (
                "As Synthetic Wage enters, choose a color.\nAs Synthetic Wage enters, choose a color.\n",
                false,
            ),
        ] {
            let text = format!("{prefix}{{T}}: Add one mana of the chosen color.");
            let record=normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":"Artifact","mana_cost":"{1}","oracle_text":text})).unwrap();
            let card = grammar.parse(&record);
            let line = card.abilities[0].last().unwrap();
            assert_eq!(line.residue.is_empty(), ok, "{text}");
            if ok {
                assert_eq!(line.ast.len(), 5);
                assert_eq!(line.required_native, ["native.mana.add"]);
                assert!(needs_stored_color(line));
                assert!(stores_color(&card.abilities[0]));
            } else {
                assert!(line.ast.is_empty());
            }
        }
    }
    /// REQ-CAST-001, REQ-ING-006. CR-120. A payment choice is mandatory
    /// even though the caster can decline its first branch.
    #[test]
    fn additional_payment_has_exactly_one_required_branch() {
        for (clause, first, other) in [
            ("discard a card or pay 7 life", "DISCARD", "PAY_LIFE"),
            ("sacrifice a creature or pay {3}", "SACRIFICE", "PAY_MANA"),
            (
                "pay {4} or sacrifice an artifact or creature",
                "PAY_MANA",
                "SACRIFICE",
            ),
        ] {
            let text = format!("As an additional cost to cast this spell, {clause}.");
            let node = parse(&text);
            let rule = &node[0]["effects"][0];
            assert_eq!(rule["cost"][0]["cost"], first, "{text} {node}");
            assert_eq!(rule["fallbackCost"][0]["cost"], other);
            assert_eq!(rule["optional"], false);
        }
        for bad in [
            "discard a card or",
            "pay {3} or do something else",
            "discard a card and pay 2 life or pay {3}",
        ] {
            assert_eq!(
                parse(&format!("As an additional cost to cast this spell, {bad}.")),
                json!([])
            );
        }
    }

    /// REQ-ING-006, REQ-CAST-001. CR 118.8, 601.2b, 601.2f.
    #[test]
    fn scaled_additions_bind_the_paid_object_class() {
        for (action, counted, kind) in [
            (
                "sacrifice any number of nonland permanents",
                "permanent sacrificed",
                "SACRIFICE",
            ),
            (
                "tap any number of untapped artifacts you control",
                "artifact tapped",
                "TAP_OBJECTS",
            ),
            (
                "exile any number of blue cards from your hand",
                "card exiled",
                "EXILE_FROM_ZONE",
            ),
            (
                "exile any number of artifact cards from your graveyard",
                "card exiled",
                "EXILE_FROM_ZONE",
            ),
        ] {
            let line = format!(
                "As an additional cost to cast this spell, you may {action}. This spell costs {{3}} less to cast for each {counted} this way."
            );
            let ast = parse(&line);
            let effect = &ast[0]["effects"][0];
            assert_eq!(effect["perObjectReduction"], 3, "{line}: {ast}");
            assert_eq!(effect["cost"][0]["cost"], kind);
            assert_eq!(effect["cost"][0]["count"]["LITERAL"], 1);
            for wrong in ["land sacrificed", "card discarded", "creature tapped"] {
                assert_eq!(parse(&line.replace(counted, wrong)), json!([]), "{wrong}");
            }
        }
    }

    /// REQ-ING-009, REQ-DSL-014, REQ-DSL-015. CR 701.31, 701.45, 701.51–52, 701.70.
    #[test]
    fn variant_actions_keep_native_dependencies_and_recruit_runs_the_full_body() {
        for (text, id) in [
            ("Open a Venue", "open_a_venue"),
            ("Roll to visit your Venues", "roll_to_visit_your_venues"),
            ("Travel", "travel"),
            ("Assemble a Device", "assemble"),
        ] {
            for phrase in [
                format!("{text}."),
                format!("When Synthetic Wage enters, {}.", text.to_ascii_lowercase()),
            ] {
                let ast = parse(&phrase);
                assert_eq!(
                    ast[0]["effect"][0]["id"],
                    format!("native.action.{id}"),
                    "{phrase} {ast}"
                );
                assert_eq!(ast[0]["effect"][0]["version"], 1);
            }
        }
        for text in [
            "Recruit.",
            "{2}: Recruit.",
            "When Synthetic Wage enters, recruit.",
        ] {
            let ast = parse(text);
            let body = &ast[0]["effect"][0]["body"];
            assert_eq!(body[0]["op"], "DRAW", "{text} {ast}");
            assert_eq!(body[2]["op"], "DISCARD");
            assert_eq!(body[3]["then"][0]["op"], "CREATE_TOKEN");
        }
        for text in [
            "Recruit target creature.",
            "Open two Venues.",
            "Travel with an opponent.",
        ] {
            assert_eq!(parse(text), json!([]), "{text}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 702.174a–m.
    #[test]
    fn gift_promises_are_linked_and_resolve_on_the_correct_object() {
        let make = |ty: &str, text: &str| {
            normalize_card(&json!({"oracle_id":"00000000-0000-0000-0000-000000000177","name":"Synthetic Wage","layout":"normal","type_line":ty,"mana_cost":"{1}","oracle_text":text})).unwrap()
        };
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let perm = grammar.parse(&make("Artifact", "Gift a card"));
        assert!(perm.fully_parsed(), "{perm:?}");
        assert_eq!(
            json!(&perm.abilities[0][0].ast[0])["params"]["permanent"],
            true
        );
        let effect = "Draw a card. If the gift was promised, tap target land.";
        let spell = grammar.parse(&make("Instant", &format!("Gift a Food\n{effect}")));
        assert!(spell.fully_parsed(), "{spell:?}");
        assert!(
            json!(&spell.abilities[0][0].ast[0])["params"]
                .get("permanent")
                .is_none()
        );
        assert!(
            json!(&spell.abilities[0][1].ast)
                .to_string()
                .contains("GIFT")
        );
        let missing = grammar.parse(&make("Instant", effect));
        assert!(!missing.fully_parsed());
        assert!(!missing.abilities[0][0].residue.is_empty());
    }
}
