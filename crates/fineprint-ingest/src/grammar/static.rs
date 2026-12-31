// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Continuous characteristic changes and rule modifications.
use super::{
    selection,
    semantic::{self, Rule, quantity},
    trigger,
};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::iterators::Pair;
use serde_json::{Value, json};

fn basic_land(noun: &str) -> bool {
    matches!(noun, "plains" | "island" | "swamp" | "mountain" | "forest")
}

fn affected(text: &str) -> Option<Value> {
    if let Some(group) = text.strip_prefix("~ and ") {
        // A single recipient can match both sides. Apply the effect
        // exactly once even if the source also fits the class.
        let mut filter =
            selection::live_filter(group.strip_prefix("other ").unwrap_or(group), false)?;
        let zones = filter.as_object_mut()?.remove("zones")?;
        return Some(
            json!({"zones":zones,"op":"OR","conditions":[{"pred":"SAME_AS","ref":"SELF"},filter]}),
        );
    }
    // CR 903.3b-c. The grant checks ownership of a designated creature.
    // The creature's controller still controls the ability it gains.
    if matches!(
        text,
        "leader creatures you own" | "commander creatures you own"
    ) {
        return Some(json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"IS_CREATURE"},
            {"pred":"HAS_DESIGNATION","kind":"LEADER"},
            {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}));
    }
    if matches!(
        text,
        "commanders you control"
            | "leaders you control"
            | "commander creatures you control"
            | "leader creatures you control"
    ) {
        let mut terms = vec![
            json!({"pred":"HAS_DESIGNATION","kind":"LEADER"}),
            selection::controlled("CONTROLLER"),
        ];
        if text.contains(" creatures ") {
            terms.push(json!({"pred":"IS_CREATURE"}));
        }
        return Some(json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":terms}));
    }
    // A creature matching multiple alternatives receives the bonus once.
    // Keep the shared owner/controller and "other" outside the disjunction.
    if let Some((head, tail)) = [" that's ", " that is ", " that are "]
        .iter()
        .find_map(|sep| text.split_once(*sep))
        && !tail.starts_with("attacking ")
        && (tail.contains(" or ") || tail.contains(" and/or "))
    {
        let vocab = RulesVocabulary::bundled().ok()?;
        let mut group = affected(head)?;
        let zones = group.as_object_mut()?.remove("zones")?;
        let list = tail
            .replace(" and/or ", " or ")
            .replace(", or ", ", ")
            .replace(" or ", ", ");
        let classes = list
            .split(", ")
            .map(|name| {
                let word = name
                    .strip_prefix("a ")
                    .or_else(|| name.strip_prefix("an "))
                    .unwrap_or(name);
                if matches!(word, "token" | "tokens") {
                    return Some(json!({"pred":"IS_TOKEN"}));
                }
                let subtype = selection::subtype(word)?;
                vocab
                    .is_subtype_of("Creature", subtype)
                    .then(|| json!({"pred":"HAS_SUBTYPE","value":{"name":subtype}}))
            })
            .collect::<Option<Vec<_>>>()?;
        return Some(
            json!({"zones":zones,"op":"AND","conditions":[group,{"op":"OR","conditions":classes}]}),
        );
    }
    let union = text.replace(" and ", " or ");
    let text = union.as_str();
    if text.strip_prefix("enchanted ").is_some_and(|noun| {
        (!noun.ends_with('s') && selection::permanent(noun).is_some()) || basic_land(noun)
    }) {
        return Some(json!({"ref":"ENCHANTED"}));
    }
    if matches!(text, "equipped creature" | "equipped permanent") {
        return Some(json!({"ref":"EQUIPPED"}));
    }
    if matches!(text, "~" | "it") {
        return Some(json!({"ref":"SELF"}));
    }
    if let Some((subject, state)) = text.split_once(" that are ")
        && !state.starts_with("attacking ")
    {
        let group = subject.strip_prefix("all ").unwrap_or(subject);
        let other = subject.starts_with("other ");
        let group = group.strip_prefix("other ").unwrap_or(group);
        return selection::live_filter(&format!("{state} {group}"), other);
    }
    if let Some(rest) = text.strip_prefix("other ") {
        selection::live_filter(rest, true)
    } else {
        selection::live_filter(
            text.strip_prefix("all ")
                .or_else(|| text.strip_prefix("each "))
                .unwrap_or(text),
            false,
        )
    }
}

pub(super) fn spells(pair: Pair<'_, Rule>, controller: bool) -> Option<Value> {
    if pair.as_str() == "~" {
        return Some(json!({"ref":"SELF"}));
    }
    let mut conditions = Vec::new();
    if let Some(kind) = pair.into_inner().next() {
        // A permanent spell is defined by its card type: nothing on the stack is a permanent.
        conditions.push(
            if matches!(kind.as_str(), "face-down" | "face-down creature") {
                if kind.as_str() == "face-down creature" {
                    json!({"op":"AND","conditions":[{"pred":"IS_CREATURE"},{"pred":"FACE_DOWN"}]})
                } else {
                    json!({"pred":"FACE_DOWN"})
                }
            } else if kind.as_str() == "permanent" {
                let types = ["artifact", "battle", "creature", "enchantment", "luminary"]
                    .map(selection::permanent);
                json!({"op":"OR","conditions":types})
            } else if let Some(predicate) = selection::permanent(kind.as_str()) {
                predicate
            } else {
                // A list of spell classes is a union. Adjectives without
                // a conjunction still require every listed property.
                let classes = kind
                    .as_str()
                    .replace(" spells and ", " or ")
                    .replace(" and ", " or ");
                let mut filter = selection::spell_filter(&classes)?;
                filter.as_object_mut()?.remove("zones")?;
                filter
            },
        );
    }
    if controller {
        conditions.push(selection::controlled("CONTROLLER"));
    }
    let mut selector = match conditions.len() {
        0 => json!({}),
        1 => conditions.pop()?,
        _ => json!({"op":"AND","conditions":conditions}),
    };
    selector["zones"] = json!(["STACK"]);
    Some(selector)
}

fn zone_filter(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let group = parts.next()?;
    if group.as_str() == "~" {
        return None;
    }
    let mut filter = spells(group, false)?;
    let mut constraints = Vec::new();
    for part in parts {
        if part.as_str().split_whitespace().any(|token| token == "x") {
            return None;
        }
        constraints.push(selection::value_constraint(part.as_str())?);
    }
    let quality = match constraints.len() {
        0 => return Some(filter),
        1 => constraints.pop()?,
        _ => json!({"op":"OR","conditions":constraints}),
    };
    let base = filter.as_object_mut()?;
    base.remove("zones")?;
    let mut selector = if base.is_empty() {
        quality
    } else {
        json!({"op":"AND","conditions":[filter,quality]})
    };
    selector["zones"] = json!(["STACK"]);
    Some(selector)
}

// CR 401.5. LOOK_AT_TOP grants private knowledge only. Casting and
// playing are separate permissions with their own face and timing checks.
fn permissions(pair: Pair<'_, Rule>) -> Option<Vec<Value>> {
    let text = pair.as_str();
    if let Some(price) = pair
        .clone()
        .into_inner()
        .find(|p| p.as_rule() == Rule::graveyard_price)
    {
        let mode = if price.as_str().ends_with("rather than paying its mana cost") {
            "GRAVEYARD_ALTERNATIVE"
        } else {
            "GRAVEYARD_ADDITIONAL"
        };
        let mut cost = Vec::new();
        for fee in price.into_inner() {
            let (verb, object) = fee.as_str().split_once(' ')?;
            let payment = match verb {
                "paying" if object.starts_with('{') => object.to_owned(),
                "paying" => format!("pay {object}"),
                "exiling" => format!("exile {object}"),
                "discarding" => format!("discard {object}"),
                "sacrificing" => format!("sacrifice {object}"),
                _ => return None,
            };
            cost.extend(super::activated::keyword_payments(&payment)?);
        }
        return Some(vec![
            json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
            "objects":{"ref":"SELF"},"onlyMode":mode,"cost":cost}),
        ]);
    }
    if let Some(origin) = text.strip_prefix("you may cast ~ from ") {
        let mut rules = Vec::new();
        for part in origin.split(" or from ") {
            let (zone, mode) = match part {
                "your graveyard" => ("GRAVEYARD", None),
                "exile" => ("EXILE", None),
                "your graveyard using its blitz ability" => ("GRAVEYARD", Some("BLITZ")),
                "your graveyard using its warp ability" => ("GRAVEYARD", Some("WARP")),
                "your graveyard using its mutate ability" => ("GRAVEYARD", Some("MUTATE")),
                _ => return None,
            };
            let mut rule = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":zone,"objects":{"ref":"SELF"}});
            if let Some(mode) = mode {
                rule["onlyMode"] = json!(mode);
            }
            rules.push(rule);
        }
        return Some(rules);
    }
    let zone = if text.contains(" from your graveyard") {
        "GRAVEYARD"
    } else {
        "LIBRARY"
    };
    let any = text.starts_with("you may play cards ")
        || text == "you may play the top card of your library";
    let mut out = Vec::new();
    if any || text.contains("play lands") {
        out.push(json!({"type":"RULE","kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":zone}));
    }
    let mut parts = pair.into_inner().peekable();
    let filter = if let Some(group) = parts.next_if(|p| p.as_rule() == Rule::zone_spells) {
        Some(zone_filter(group)?)
    } else {
        any.then(|| json!({"zones":["STACK"]}))
    };
    if let Some(filter) = filter {
        out.push(json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":zone,"objects":filter}));
        if parts.next_if(|p| p.as_rule() == Rule::zone_flash).is_some() {
            // CR 601.3b. Only this zone and this proposed face can use
            // the permission. A matching card in hand has normal timing.
            out.push(
                json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
                "timing":"INSTANT","zone":zone,"objects":filter}),
            );
        }
    }
    if parts.next().is_some() {
        return None;
    }
    (!out.is_empty()).then_some(out)
}

// CR 611.3a, 702.29, 702.84, 702.97. The subject is the
// recipient in that player's zone, not the permanent granting it.
fn offboard_activation(pair: Pair<'_, Rule>) -> Option<Value> {
    let (noun, domain, grant) = if let Some(single) = pair.as_str().strip_prefix("each ") {
        let (subject, grant) = single.split_once(" has ")?;
        let (noun, domain) = subject.split_once(" card in your ")?;
        (noun, domain, grant)
    } else {
        let (noun, grant) = pair.as_str().split_once(" cards in your hand have ")?;
        (noun, "hand", grant)
    };
    let mut conditions = vec![
        json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}),
        selection::typed_card(noun)?,
    ];
    let zone = match domain {
        "hand" => "HAND",
        "graveyard" => "GRAVEYARD",
        _ => {
            let alternatives = domain.strip_prefix("graveyard that's a ")?;
            // A recipient need only have one of the listed subtypes.
            let alternatives = alternatives
                .replace(" and/or ", " or ")
                .replace(" and ", " or ");
            conditions.push(selection::typed_card(&alternatives)?);
            "GRAVEYARD"
        }
    };
    let change = if grant == "scavenge. the scavenge cost is equal to its mana cost" {
        json!({"op":"GRANT_SCAVENGE_AT_MANA_COST"})
    } else {
        let (keyword, mana) = grant.split_once(' ')?;
        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&mana.to_ascii_uppercase()).ok()?;
        let payment = json!({"cost":"PAY_MANA","mana":mana});
        let price = if keyword == "warp" {
            json!([payment])
        } else {
            payment
        };
        json!({"op":"ADD_KEYWORD","keyword":keyword.to_ascii_uppercase(),"params":{"cost":price}})
    };
    Some(
        json!({"type":"CHAR","layer":"6","affected":{"zones":[zone],"op":"AND","conditions":conditions},"modification":change}),
    )
}

// CR 201.4, 607.2d. Keep the provider as the rule source. Its choice
// binds when the rule is installed and never carries across a zone move.
fn named_rule(pair: Pair<'_, Rule>) -> Option<Value> {
    let text = pair.as_str();
    let activation = text.starts_with("activated abilities");
    let who = if text.contains("your opponents") {
        "your opponents"
    } else if text.contains("you cast") {
        "you"
    } else {
        "players"
    };
    let objects = if activation {
        json!({"zones":fineprint_dsl::expr::Zone::ALL})
    } else {
        json!({"zones":["STACK"]})
    };
    let mut rule = json!({"type":"RULE","players":player_scope(who)?,"ofChoice":"chosenName","objects":objects});
    let except = text.ends_with("unless they're mana abilities");
    if text.contains("can't") {
        rule["kind"] = json!("PROHIBITION");
        rule["action"] = json!(if activation { "ACTIVATE" } else { "CAST" });
        if except {
            rule["exceptManaAbilities"] = json!(true);
        }
    } else {
        let mut terms = pair.into_inner();
        let amount = terms.next()?.as_str().parse::<u32>().ok()?;
        rule["genericAmount"] = json!({"LITERAL":amount});
        rule["kind"] = json!(if terms.next()?.as_str() == "more" {
            "COST_INCREASE"
        } else {
            "COST_REDUCTION"
        });
        if activation {
            rule["activationOnly"] = json!(true);
        }
        if except {
            rule["nonmanaOnly"] = json!(true);
        }
    }
    Some(rule)
}

fn cast_limit(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Vec<Value>> {
    let (who, action) = pair.as_str().split_once(" can't cast ")?;
    let mut prohibit =
        json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":player_scope(who)?});
    if action.starts_with("spells or activate abilities") {
        let mut activation = prohibit.clone();
        activation["action"] = json!("ACTIVATE");
        if let Some(kinds) = action.strip_prefix("spells or activate abilities of ") {
            // CR 602.5. The player restriction applies to activations
            // from any zone, including mana abilities and cycling.
            let mut filter = selection::filter(kinds, false)?;
            filter["zones"] = json!(fineprint_dsl::expr::Zone::ALL);
            activation["objects"] = filter;
        } else if action != "spells or activate abilities" {
            return None;
        }
        return Some(vec![prohibit, activation]);
    }
    if let Some(zone) = action.strip_prefix("spells from anywhere other than ") {
        if !matches!(
            (who, zone),
            ("you", "your hand") | ("players" | "your opponents", "their hands")
        ) {
            return None;
        }
        prohibit["exceptFrom"] = json!(["HAND"]);
        return Some(vec![prohibit]);
    }
    if let Some(zones) = action.strip_prefix("spells from ") {
        return zones
            .split(" or ")
            .map(|zone| {
                let mut only = prohibit.clone();
                only["zone"] = match zone {
                    "graveyards" => json!("GRAVEYARD"),
                    "libraries" => json!("LIBRARY"),
                    _ => return None,
                };
                Some(only)
            })
            .collect();
    }
    let what = pair.into_inner().next()?;
    if what.as_rule() == Rule::number {
        prohibit["maxSpellsPerTurn"] = json!(quantity(what.as_str())?);
    } else {
        if action.ends_with(" during your turn") {
            if !envelope["condition"].is_null() {
                return None;
            }
            envelope["condition"] =
                trigger::compare(json!({"MEMORY":"turn.controllerActive"}), "1")?;
        } else if action.ends_with(" during combat") {
            prohibit["duringCombat"] = json!(true);
        } else if action.ends_with(" of the chosen type") {
            prohibit["objects"] = json!({"zones":["STACK"]});
            prohibit["ofChoice"] = json!("chosenType");
        }
        if what.as_str() != "spells" {
            prohibit["objects"] = spells(what, false)?;
        }
    }
    Some(vec![prohibit])
}

pub(super) fn player_scope(who: &str) -> Option<Value> {
    Some(match who {
        "you" => json!({"ref":"CONTROLLER"}),
        "players" | "each player" => json!({"players":"ALL_PLAYERS"}),
        "your opponents" | "each opponent" => json!({"ref":"EACH_OPPONENT"}),
        _ => return None,
    })
}

// CR 615.12. This prohibits prevention, not the effects themselves.
// Leave their additional instructions active on the replacement bus.
pub(super) fn prevent_limit(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut rule = json!({"type":"RULE","kind":"PROHIBITION","action":"PREVENT_DAMAGE","players":{"players":"ALL_PLAYERS"}});
    if pair.as_str().starts_with("combat ") {
        rule["combat"] = json!(true);
    }
    if pair.as_str().starts_with("noncombat ") {
        rule["combat"] = json!(false);
    }
    if let Some(source) = pair.into_inner().next() {
        rule["objects"] = if source.as_rule() == Rule::filtered_group {
            selection::live_filter(source.as_str(), false)?
        } else {
            affected(source.as_str())?
        };
    }
    Some(rule)
}

fn player_limit(pair: Pair<'_, Rule>) -> Option<Value> {
    let (who, action) = pair.as_str().split_once(" can't ")?;
    let players = player_scope(who)?;
    if action.starts_with("draw more than ") {
        return Some(
            json!({"type":"RULE","kind":"DRAW_RULE","players":players,"maxPerTurn":quantity(pair.into_inner().next()?.as_str())?}),
        );
    }
    ban(action, players, None)
}

// CR 101.2, 611.2. The subject can be a bound target on resolution
// or a player selector on a permanent's static ability.
pub(super) fn ban(action: &str, players: Value, kind: Option<Pair<'_, Rule>>) -> Option<Value> {
    Some(match action {
        "play lands" => {
            json!({"type":"RULE","kind":"PROHIBITION","action":"PLAY_LAND","players":players})
        }
        "gain life" | "lose life" => json!({"type":"RULE","kind":"LIFE_RULE","players":players,
            "action":if action=="gain life" {"CANT_GAIN_LIFE"} else {"CANT_LOSE_LIFE"}}),
        "draw cards" => {
            json!({"type":"RULE","kind":"DRAW_RULE","players":players,"action":"CANT_DRAW"})
        }
        _ => {
            let spells_to_ban = kind?;
            let mut rule =
                json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":players});
            if spells_to_ban.as_str() != "spells" {
                rule["objects"] = spells(spells_to_ban, false)?;
            }
            rule
        }
    })
}

// CR 603.2c–d. Preserve the affected source separately from the
// object whose occurrence caused the triggering.
fn trigger_change(pair: Pair<'_, Rule>) -> Option<Value> {
    if pair.as_rule() == Rule::suppress_triggers {
        let text = pair
            .as_str()
            .strip_suffix(" don't cause abilities to trigger")?;
        let (noun, kinds) = [
            (" entering or dying", json!(["ENTERS", "DIES"])),
            (" entering the battlefield", json!(["ENTERS"])),
            (" entering", json!(["ENTERS"])),
            (" dying", json!(["DIES"])),
        ]
        .into_iter()
        .find_map(|(ending, kinds)| text.strip_suffix(ending).map(|noun| (noun, kinds)))?;
        let causes = selection::filter(&noun.replace(" and ", " or "), false)?;
        return Some(
            json!({"type":"RULE","kind":"TRIGGER_RULE","action":"SUPPRESS","kinds":kinds,"causes":causes}),
        );
    }
    let mut rule = json!({"type":"RULE","kind":"TRIGGER_RULE","action":"ADDITIONAL"});
    let mut parts = pair.into_inner();
    let mut source = parts.next()?;
    if source.as_rule() == Rule::trigger_cause {
        let text = source.as_str();
        if text == "a player drawing a card" {
            rule["kinds"] = json!(["DRAWN"]);
        } else {
            let kind = if text.ends_with(" dying") {
                "DIES"
            } else if text.ends_with(" attacking") {
                "ATTACKS"
            } else if text.ends_with(" becoming the target of a spell or ability") {
                "BECAME_TARGET"
            } else {
                "ENTERS"
            };
            let mut cause = source.into_inner();
            let other = cause.next()?.as_str() == "another ";
            rule["kinds"] = json!([kind]);
            rule["causes"] = selection::filter(cause.next()?.as_str(), other)?;
        }
        source = parts.next()?;
    }
    let text = source.as_str();
    if text.ends_with(" of the chosen type") {
        rule["ofChoice"] = json!("chosenType");
    }
    let mut objects = if matches!(text, "equipped creature" | "enchanted creature" | "~") {
        affected(text)?
    } else {
        let mut fields = source.into_inner();
        let other = fields.next()?.as_str() == "another ";
        selection::filter(fields.next()?.as_str(), other)?
    };
    if text.ends_with(" but don't own") {
        if !text.ends_with(" you control but don't own") {
            return None;
        }
        objects.as_object_mut()?.remove("zones")?;
        objects = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[objects,{"op":"NOT","condition":{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}}]});
    }
    rule["objects"] = objects;
    Some(rule)
}

// CR 602.2b, 605.3. The price applies to the activation and is
// filtered by its source. A mana floor limits just this reduction.
fn activation_price(pair: Pair<'_, Rule>) -> Option<Value> {
    let own = pair.as_str().starts_with("~'s ");
    let mut parts = pair.into_inner().peekable();
    let mut rule = json!({"type":"RULE","activationOnly":true,"players":{"players":"ALL_PLAYERS"}});
    if let Some(keyword) = parts.next_if(|p| p.as_rule() == Rule::activation_keyword) {
        rule["activationKeyword"] = json!(keyword.as_str().to_ascii_uppercase());
        rule["players"] = json!({"ref":"CONTROLLER"});
    }
    if let Some(source) = parts.next_if(|p| p.as_rule() == Rule::activation_source) {
        let noun = source.as_str();
        rule["objects"] = if let Some(kind) = noun.strip_suffix("cards in your graveyard") {
            let card = selection::typed_card(kind.trim_end())?;
            json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[card,{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]})
        } else {
            affected(noun)?
        };
    }
    if let Some(target) = parts.next_if(|p| p.as_rule() == Rule::target_price) {
        rule["ifTargetMatches"] = if target.as_str() == " that target ~" {
            json!({"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"})
        } else {
            target_filter(target)?
        };
    }
    let amount = parts.next()?.as_str();
    let increase = parts.next()?.as_str() == "more";
    rule["kind"] = json!(if increase {
        "COST_INCREASE"
    } else {
        "COST_REDUCTION"
    });
    if own {
        let filter = target_filter(parts.next()?)?;
        if filter["zones"] != json!(["BATTLEFIELD"]) {
            return None;
        }
        rule["objects"] = json!({"ref":"SELF"});
        rule["ifTargetMatches"] = filter;
    }
    let condition = parts.next_if(|p| p.as_rule() == Rule::activation_exception);
    rule["genericAmount"] = match (amount, condition.as_ref().map(Pair::as_str)) {
        ("x", Some(", where x is ~'s power")) => json!({"ATTR":{"ref":"SELF","attr":"POWER"}}),
        (_, Some(", where x is ~'s power")) => return None,
        (n, rest) => {
            if rest.is_some() {
                rule["nonmanaOnly"] = json!(true);
            }
            json!({"LITERAL":n.parse::<u32>().ok()?})
        }
    };
    if parts.next().is_some() {
        if increase {
            return None;
        }
        rule["minimumRemaining"] = json!(1);
    }
    Some(rule)
}

fn check_color_limit(amount: &str, clause: Pair<'_, Rule>) -> Option<()> {
    let name = clause
        .as_str()
        .strip_prefix(". this effect reduces only the amount of ")?
        .strip_suffix(" mana you pay")?;
    if !amount.split("}{").all(|s| match name {
        "colored" => s != "c",
        "white" => s == "w",
        "blue" => s == "u",
        "black" => s == "b",
        "red" => s == "r",
        "green" => s == "g",
        _ => false,
    }) {
        return None;
    }
    Some(())
}

// CR 118.8a, 601.2b-f. Link the announced payment and conditional
// reduction, each with exactly the same stack selector.
fn life_price(pair: Pair<'_, Rule>, id: &str) -> Option<Vec<Value>> {
    let mut fields = pair.into_inner();
    let subject = fields.next()?;
    if subject.as_str() == "~" {
        return None;
    }
    let objects = spells(subject, true)?;
    let life = fields.next()?.as_str().parse::<u32>().ok()?;
    if life == 0 {
        return None;
    }
    let amount = fields.next()?.as_str();
    let mana = format!("{{{}}}", amount.to_ascii_uppercase());
    let link = format!("ADDITIONAL.LIFE.{id}");
    let grant = json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","objects":objects,"keyword":link,
        "optional":true,"cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":life}}]});
    let mut reduction = json!({"type":"RULE","kind":"COST_REDUCTION","objects":objects,
        "ifAdditional":link,"cost":[{"cost":"PAY_MANA","mana":mana}]});
    if let Some(limit) = fields.next() {
        check_color_limit(amount, limit)?;
        reduction["coloredOnly"] = json!(true);
    }
    Some(vec![grant, reduction])
}

// CR 720.3. A Case solves at its controller's end step only if the
// printed condition and the unsolved state both hold twice. A separate
// incarnation can solve again. An already triggered solved ability
// retains its identity if its source leaves the battlefield.
pub(super) fn case_anchor(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    word: &str,
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<AbilityAST> {
    use pest::Parser;
    let solved = json!({"pred":"HAS_DESIGNATION","kind":"solved"});
    let check = |state: Value| {
        json!({"pred":"COMPARE","cmp":"EQ",
        "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"SAME_AS","ref":"SELF"},state]}},
        "rhs":{"LITERAL":1}})
    };
    if word.eq_ignore_ascii_case("to solve") {
        let clause = text.strip_suffix('.').unwrap_or(text);
        let pair = super::semantic::Core::parse(Rule::condition, clause)
            .ok()?
            .next()?;
        if pair.as_str() != clause {
            return None;
        }
        let printed = trigger::condition(pair)?;
        let unsolved = check(json!({"op":"NOT","condition":solved}));
        return serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":id,
            "textSpan":span,"abilityWord":word,
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},
            "interveningIf":{"op":"AND","conditions":[printed,unsolved]},
            "effect":[{"op":"SET_DESIGNATION","kind":"solved","value":true,"to":{"ref":"SELF"}}]}))
        .ok();
    }
    // CR 702.169b–d. Gate activation, triggering, or continuous use.
    // Preserve any preexisting restriction and its original check time.
    let body = super::semantic::compile(vocab, id, span, Some(word), text, printed)?;
    let (key, condition) = match &body {
        AbilityAST::Activated(_) => ("activateOnlyIf", check(solved)),
        AbilityAST::Triggered(_) => ("condition", check(solved)),
        AbilityAST::Static(_) | AbilityAST::Replacement(_) => ("condition", solved),
        _ => return None,
    };
    if body
        .base()
        .functions_in
        .as_deref()
        .is_some_and(|zones| zones != [fineprint_dsl::expr::Zone::Battlefield])
    {
        return None;
    }
    let mut envelope = serde_json::to_value(body).ok()?;
    envelope[key] = if let Some(prior) = envelope.get(key) {
        json!({"op":"AND","conditions":[prior,condition]})
    } else {
        condition
    };
    serde_json::from_value(envelope).ok()
}

// CR 601.3b, 702.8. A spell-class timing permission is evaluated
// against the face being proposed. It grants no additional cast zone.
pub(super) fn flash_rule(group: Pair<'_, Rule>, any_player: bool) -> Option<Value> {
    if group.as_str() == "~" {
        return None;
    }
    let mut rule = json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST",
        "timing":"INSTANT","objects":spells(group,false)?});
    if any_player {
        rule["players"] = json!({"players":"ALL_PLAYERS"});
    } else {
        rule["player"] = json!({"ref":"CONTROLLER"});
    }
    Some(rule)
}

fn modification(pair: Pair<'_, Rule>) -> Option<Value> {
    if pair.as_rule() == Rule::permission {
        if !pair.as_str().ends_with(" as though they had flash") {
            return None;
        }
        let any_player = pair.as_str().starts_with("any player ");
        return flash_rule(pair.into_inner().next()?, any_player);
    }

    let rule = pair.as_rule();
    let from_graveyard = pair.as_str().contains(" you cast from your graveyard ");
    let outside_hand = pair
        .as_str()
        .contains(" you cast from anywhere other than your hand ");
    let chosen = pair.as_str().contains(" of the chosen type ");
    let ours = pair.as_str().contains(" you cast ");
    let theirs = pair.as_str().contains(" opponents cast ");
    if rule == Rule::hand_limit {
        let (who, how) = pair.as_str().split_once(" maximum hand size is ")?;
        let scope = if who == "your" {
            "you"
        } else {
            who.strip_suffix("'s")?
        };
        let players = player_scope(scope)?;
        let n = match how.split_whitespace().next_back()? {
            "zero" => 0,
            "eleven" => 11,
            "twelve" => 12,
            number => i64::from(quantity(number)?),
        };
        let mut effect = json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":players});
        if how.starts_with("reduced by ") {
            effect["delta"] = json!(-n);
        } else if how.starts_with("increased by ") {
            effect["delta"] = json!(n);
        } else {
            effect["set"] = json!(n);
        }
        return Some(effect);
    }
    if rule == Rule::skip_draw {
        return Some(
            json!({"type":"RULE","kind":"SKIP","players":{"ref":"CONTROLLER"},"step":"DRAW"}),
        );
    }
    if rule == Rule::spend_as_rule {
        let kind = if pair.as_str().contains(" of any type") {
            "ANY_TYPE"
        } else {
            "ANY_COLOR"
        };
        let mut effect = json!({"type":"RULE","kind":"MANA_RULE","action":"SPEND_AS","players":{"ref":"CONTROLLER"},"as":kind});
        if let Some(scope) = pair.into_inner().next() {
            effect["purposes"] = match scope.as_str() {
                "cast spells" => json!("spell"),
                "activate abilities" => json!("ability"),
                text => super::activated::spending_groups(text)?,
            };
        }
        return Some(effect);
    }
    if rule == Rule::keep_mana {
        let (scope, rest) = pair.as_str().split_once(" don't lose unspent ")?;
        let players = if scope == "you" {
            json!({"ref":"CONTROLLER"})
        } else {
            json!({"players":"ALL_PLAYERS"})
        };
        let mut effect =
            json!({"type":"RULE","kind":"MANA_RULE","action":"KEEP_MANA","players":players});
        let restriction = rest.strip_suffix("mana as steps and phases end")?.trim();
        if !restriction.is_empty() {
            effect["manaType"] = json!(match restriction {
                "white" => "W",
                "blue" => "U",
                "black" => "B",
                "red" => "R",
                "green" => "G",
                "colorless" => "C",
                _ => return None,
            });
        }
        return Some(effect);
    }
    if rule == Rule::no_maximum {
        let players = if pair.as_str().starts_with("you ") {
            json!({"ref":"CONTROLLER"})
        } else {
            json!({"players":"ALL_PLAYERS"})
        };
        return Some(
            json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":players,"unlimited":true}),
        );
    }
    if rule == Rule::land_play {
        let count = match pair.as_str().split_whitespace().nth(3)? {
            "an" => 1,
            "two" => 2,
            "three" => 3,
            _ => return None,
        };
        return Some(
            json!({"type":"RULE","kind":"ADDITIONAL_LAND_PLAY","players":{"ref":"CONTROLLER"},"count":count}),
        );
    }
    if rule == Rule::no_counter {
        let control = pair.as_str().contains(" you control ");
        let kind = pair.into_inner().next()?;
        if kind.as_str() == "~" && control {
            return None;
        }
        let objects = spells(kind, control)?;
        return Some(
            json!({"type":"RULE","kind":"PROHIBITION","action":"COUNTER","objects":objects}),
        );
    }
    let mut parts = pair.into_inner();
    let first = parts.next()?;
    Some(match rule {
        Rule::cost_change => {
            let mut amount = parts.next()?;
            let keyword = if amount.as_rule() == Rule::static_keyword {
                let pred = selection::value_constraint(amount.as_str())?;
                amount = parts.next()?;
                Some(pred)
            } else {
                None
            };
            let mut keyword = keyword;
            if amount.as_rule() == Rule::cost_value_filter {
                if keyword.is_some() {
                    return None;
                }
                keyword = Some(selection::value_constraint(
                    amount.into_inner().next()?.as_str(),
                )?);
                amount = parts.next()?;
            }
            let target = if amount.as_rule() == Rule::target_price {
                let predicate = if amount.as_str() == " that target ~" {
                    json!({"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"SELF"})
                } else {
                    target_filter(amount)?
                };
                amount = parts.next()?;
                Some(predicate)
            } else {
                None
            };
            let mixed = amount.as_rule() == Rule::cost_mixed;
            let amount = amount.as_str();
            let kind = if parts.next()?.as_str() == "more" {
                "COST_INCREASE"
            } else {
                "COST_REDUCTION"
            };
            let own = first.as_str() == "~";
            if own && (ours || theirs || chosen || keyword.is_some() || target.is_some()) {
                return None;
            }
            let colors = amount
                .split("}{")
                .all(|s| matches!(s, "w" | "u" | "b" | "r" | "g" | "c"));
            let mut limit = false;
            let value = match (amount, parts.next()) {
                ("x", Some(count)) if count.as_rule() == Rule::life_change_amount => {
                    collection(&count.as_str().replace("the amount of", "1"))?
                }
                ("x", Some(count))
                    if matches!(count.as_rule(), Rule::stat_value | Rule::power_aggregate) =>
                {
                    stat_value(count)?
                }
                ("x", _) => return None,
                (_, None) if colors || mixed => Value::Null,
                (_, Some(clause))
                    if colors
                        && kind == "COST_REDUCTION"
                        && clause.as_rule() == Rule::color_limit =>
                {
                    check_color_limit(amount, clause)?;
                    limit = true;
                    Value::Null
                }
                (number, count) => {
                    let n = number.parse::<u32>().ok()?;
                    if let Some(count) = count {
                        if !matches!(count.as_rule(), Rule::static_count | Rule::attack_count) {
                            return None;
                        }
                        let value = collection(count.as_str())?;
                        if n == 1 {
                            value
                        } else {
                            json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":value}})
                        }
                    } else {
                        json!({"LITERAL":n})
                    }
                }
            };
            if parts.next().is_some() {
                return None;
            }
            let ordinal = (first.as_rule() == Rule::ordered_spell
                && first.clone().into_inner().next().is_some())
            .then(|| {
                if first.as_str().starts_with("the first ") {
                    1
                } else {
                    2
                }
            });
            let mut objects = spells(first, ours)?;
            if let Some(predicate) = keyword {
                objects.as_object_mut()?.remove("zones")?;
                objects = if objects.as_object()?.is_empty() {
                    predicate
                } else {
                    json!({"op":"AND","conditions":[objects,predicate]})
                };
                objects["zones"] = json!(["STACK"]);
            }
            let mut rule =
                json!({"type":"RULE","kind":kind,"objects":objects,"genericAmount":value});
            if let Some(ordinal) = ordinal {
                rule["castOrdinal"] = json!(ordinal);
            }
            if limit {
                rule["coloredOnly"] = json!(true);
            }
            if value.is_null() {
                rule.as_object_mut()?.remove("genericAmount")?;
                rule["cost"] = fixed_mana_price(&format!("{{{amount}}}"))?;
            }
            if let Some(filter) = target {
                rule["ifTargetMatches"] = filter;
            }
            if from_graveyard {
                rule["castFrom"] = json!("YOUR_GRAVEYARD");
            } else if outside_hand {
                rule["castFrom"] = json!("OUTSIDE_YOUR_HAND");
            }
            if chosen {
                rule["ofChoice"] = json!("chosenType");
            }
            if theirs {
                rule["players"] = json!({"ref":"EACH_OPPONENT"});
            } else if !ours && !own {
                rule["players"] = json!({"players":"ALL_PLAYERS"});
            }
            rule
        }
        _ => return None,
    })
}

// CR 604.3, 613.4a. A star is admitted only when a complete formula accounts
// for the printed characteristic. An unmentioned stat needs a numeric value.
fn formula(pair: Pair<'_, Rule>, printed: (Option<&str>, Option<&str>)) -> Option<Value> {
    let (p, t) = (printed.0?, printed.1?);
    let mut parts = pair.into_inner().peekable();
    let subject = parts.next()?.as_str();
    let subtract =
        parts.peek()?.as_rule() == Rule::stat_offset && parts.peek()?.as_str().ends_with(" minus ");
    let offset = if parts.peek()?.as_rule() == Rule::stat_offset {
        Some(
            parts
                .next()?
                .into_inner()
                .next()?
                .as_str()
                .parse::<i32>()
                .ok()?,
        )
    } else {
        None
    };
    let group = parts.next()?;
    let value = stat_value(group)?;
    if !layer_input(&value, false) {
        return None;
    }
    let other = parts
        .next()
        .map(|n| n.into_inner().next()?.as_str().parse::<i32>().ok());
    let stat = |s: &str, offset: Option<i32>| match offset {
        None if s == "*" => Some(value.clone()),
        // CR 208.2a. Some faces show just a star while the complete
        // definition supplies a constant offset. If one is printed, it
        // must still agree, including its sign.
        Some(n) if subtract && (s == "*" || s == format!("{n}-*")) => {
            Some(json!({"MATH":{"op":"SUB","lhs":{"LITERAL":n},"rhs":value}}))
        }
        Some(n) if !subtract && (s == format!("{n}+*") || s == format!("*+{n}")) => {
            Some(json!({"MATH":{"op":"ADD","lhs":{"LITERAL":n},"rhs":value}}))
        }
        _ => None,
    };
    if subtract && other.is_some() {
        return None;
    }
    if other.is_none() && p.contains('*') && t.contains('*') {
        let single = match subject {
            "power is" => Some(("SET_BASE_POWER", stat(p, offset)?)),
            "toughness is" => Some(("SET_BASE_TOUGHNESS", stat(t, offset)?)),
            _ => None,
        };
        if let Some((op, value)) = single {
            return Some(
                json!({"type":"CHAR","isCDA":true,"layer":"7a","affected":{"ref":"SELF"},
                "modification":{"op":op,"value":value}}),
            );
        }
    }
    let (power, toughness) = match (subject, other) {
        ("power is", None) => (stat(p, offset)?, json!(t.parse::<i32>().ok()?)),
        ("power is", Some(Some(n))) => (stat(p, offset)?, stat(t, Some(n))?),
        ("toughness is", None) => (json!(p.parse::<i32>().ok()?), stat(t, offset)?),
        ("power and toughness are each" | "power and toughness are", None) => {
            (stat(p, offset)?, stat(t, offset)?)
        }
        _ => return None,
    };
    Some(
        json!({"type":"CHAR","isCDA":true,"layer":"7a","affected":{"ref":"SELF"},
        "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}),
    )
}

// CR 604.3a. A printed star needs exactly one defining rule for
// its characteristic. Check the complete face, not the order of the lines.
pub(crate) fn defined_stats<'a>(
    abilities: impl IntoIterator<Item = &'a fineprint_dsl::ability::AbilityAST>,
) -> (usize, usize) {
    use fineprint_dsl::{
        ability::{AbilityAST, Affected, Layer, StaticEffect},
        expr::{ObjectSelectorAST, ReferenceAST},
    };
    let mut power = 0;
    let mut toughness = 0;
    for ability in abilities {
        let AbilityAST::Static(s) = ability else {
            continue;
        };
        if s.base.condition.is_some() || s.base.functions_in.is_some() {
            continue;
        }
        for effect in &s.effects {
            let StaticEffect::Char(c) = effect else {
                continue;
            };
            if c.layer != Layer::L7a
                || c.is_cda != Some(true)
                || c.affected != Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
            {
                continue;
            }
            let m = &c.modification;
            match m.op.as_str() {
                "SET_BASE_PT" if m.power.is_some() && m.toughness.is_some() => {
                    power += 1;
                    toughness += 1;
                }
                "SET_BASE_POWER" if m.params.contains_key("value") => power += 1,
                "SET_BASE_TOUGHNESS" if m.params.contains_key("value") => toughness += 1,
                _ => (),
            }
        }
    }
    (power, toughness)
}

/// The memory key that a value of a static ability reads, unless it asks for the declared attackers.
fn plain_memory(fields: &serde_json::Map<String, Value>) -> Option<&Value> {
    let attackers = |key: &str| {
        key.starts_with("controller.attackedWith") || key.starts_with("controller.rolledThisTurn.")
    };
    let key = fields.get("MEMORY")?;
    (!key.as_str().is_some_and(attackers)).then_some(key)
}

// CR 613.1, 613.5. Static counts can read characteristics through layer
// six. A gate must not depend on a grant it can turn on or off.
fn layer_input(value: &Value, before_grants: bool) -> bool {
    match value {
        Value::Array(parts) => parts.iter().all(|v| layer_input(v, before_grants)),
        Value::Object(fields) => {
            if ["DISTINCT", "AGGREGATE"]
                .iter()
                .any(|kind| matches!(value[*kind]["attr"].as_str(), Some("POWER" | "TOUGHNESS")))
            {
                return false;
            }
            match value["pred"].as_str() {
                Some("POWER" | "TOUGHNESS") => return false,
                Some("MANA_VALUE") if !value["value"]["LITERAL"].is_number() => return false,
                Some("HAS_KEYWORD") if before_grants => return false,
                _ => (),
            }
            fields.get("HISTORY").is_none_or(|history| {
                history.get("CREATURES_DIED_THIS_TURN").is_none()
                    && history["SPELLS_CAST_THIS_TURN"].get("where").is_none()
            }) && plain_memory(fields).is_none_or(|key| {
                matches!(
                    key.as_str(),
                    Some(
                        "controller.partySize"
                            | "controller.startedGame"
                            | "controller.startingLife"
                            | "turn.controllerActive"
                            | "controller.basicLandTypes"
                            | "controller.initiative"
                            | "controller.monarch"
                            | "controller.citysBlessing"
                            | "controller.commandCasts"
                            | "controller.crimeThisTurn"
                            | "controller.completedDungeon"
                            | "controller.discardsThisTurn"
                            | "controller.tokensCreatedThisTurn"
                            | "controller.lifeLostLastTurn"
                            | "controller.lifeGainedLastTurn"
                            | "controller.cardsDrawnLastTurn"
                            | "controller.spellsCastLastTurn"
                            | "opponent.maxSpellsCastThisTurn"
                            | "game.maxDrawnThisTurn"
                            | "game.maxDrawnLastTurn"
                            | "game.maxLifeGainedThisTurn"
                            | "game.maxLifeGainedLastTurn"
                            | "game.maxLifeLostThisTurn"
                            | "game.maxLifeLostLastTurn"
                            | "opponent.maxDrawnThisTurn"
                            | "opponent.maxDrawnLastTurn"
                            | "opponent.maxLifeGainedThisTurn"
                            | "opponent.maxLifeGainedLastTurn"
                            | "opponent.maxLifeLostThisTurn"
                            | "opponent.maxLifeLostLastTurn"
                            | "controller.enduringStory"
                            | "controller.controlsLeader"
                            | "controller.controlsOwnLeader"
                            | "opponent.maxLands"
                            | "opponent.maxCreatures"
                            | "opponent.maxArtifacts"
                            | "opponent.minCreatures"
                            | "game.minCreatures"
                            | "game.playersLost"
                            | "controller.unlockedDoors"
                            | "controller.greatestLeaderManaValue"
                            | "controller.diceRolledThisTurn"
                            | "controller.energyLostThisTurn"
                            | "controller.venuesVisitedThisTurn"
                            | "game.dayNight"
                            | "opponent.highestLife"
                            | "game.minLife"
                            | "game.maxLife"
                            | "game.handTotal"
                            | "opponent.largestHand"
                            | "game.hasMonarch"
                            | "opponent.maxPoison"
                            | "opponent.totalPoison"
                            | "controller.opponents"
                            | "opponent.maxLife"
                            | "opponent.minLife"
                            | "game.minHand"
                            | "game.maxHand"
                            | "game.minGraveyard"
                            | "game.maxGraveyard"
                            | "opponent.minHand"
                            | "opponent.minGraveyard"
                            | "opponent.maxHand"
                            | "opponent.maxGraveyard"
                            | "game.minLibrary"
                            | "source.counters"
                            | "attachment.counters"
                            | "source.auras"
                            | "source.auraOrEquipment"
                            | "attachment.auraOrEquipment"
                            | "source.equipment"
                            | "source.modified"
                            | "attachment.modified"
                            | "attachment.auras"
                            | "attachment.equipment"
                    )
                )
            }) && fields.values().all(|v| layer_input(v, before_grants))
        }
        _ => true,
    }
}

pub(super) fn stat_value(pair: Pair<'_, Rule>) -> Option<Value> {
    stat_value_for(pair, Some("SELF"))
}

pub(super) fn aggregate_parts(pair: Pair<'_, Rule>) -> Option<(&'static str, String, &str)> {
    if pair.as_rule() != Rule::power_aggregate {
        return None;
    }
    let op = match pair.as_str() {
        name if name.starts_with("the total ") => "SUM",
        name if name.starts_with("the least ") || name.starts_with("the lowest ") => "MIN",
        _ => "MAX",
    };
    let mut fields = pair.into_inner();
    let attr = fields
        .next()?
        .as_str()
        .replace(' ', "_")
        .to_ascii_uppercase();
    Some((op, attr, fields.next()?.as_str()))
}

fn stat_value_for(pair: Pair<'_, Rule>, reference: Option<&str>) -> Option<Value> {
    if pair.as_rule() == Rule::power_aggregate {
        // Keep the wire representation of the original controller-wide formulas.
        match pair.as_str() {
            "the greatest power among creatures you control" => {
                return Some(json!({"MEMORY":"controller.greatestPower"}));
            }
            "the total power of creatures you control" => {
                return Some(json!({"MEMORY":"controller.totalPower"}));
            }
            _ => (),
        }
        let (op, attr, subject) = aggregate_parts(pair)?;
        let group = collection_for(subject, reference)?;
        let selector = group.get("COUNT")?;
        return Some(json!({"AGGREGATE":{"op":op,"attr":attr,"selector":selector}}));
    }
    if pair
        .as_str()
        .starts_with("the amount of mana spent to cast ")
    {
        return Some(json!({"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF"}}}));
    }
    let highest = || json!({"MEMORY":"opponent.highestLife"});
    match pair.as_str() {
        "the highest life total among your opponents" => return Some(highest()),
        "half the highest life total among your opponents, rounded up" => {
            return Some(json!({"MATH":{"op":"DIV_CEIL","lhs":highest(),"rhs":{"LITERAL":2}}}));
        }
        "your life total minus the life total of an opponent with the most life" => {
            return Some(
                json!({"MATH":{"op":"SUB","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":highest()}}),
            );
        }
        _ => (),
    }
    if let Some(bound) = pair.as_str().strip_suffix(" life total among players") {
        let key = match bound {
            "the highest" => "game.maxLife",
            "the lowest" => "game.minLife",
            _ => return None,
        };
        return Some(json!({"MEMORY":key}));
    }
    if pair.as_str() == "your life total" {
        return Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}));
    }
    let mut parts = pair.into_inner();
    let mut subject = parts.next()?;
    if subject.as_rule() == Rule::devotion_value {
        let mut colors = Vec::new();
        for field in subject.into_inner() {
            let name = field.as_str();
            if name == "colorless" || colors.contains(&json!({"name":name})) {
                return None;
            }
            colors.push(json!({"name":name}));
        }
        return Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":colors}}}));
    }
    let twice = subject.as_rule() == Rule::twice;
    if twice {
        subject = parts.next()?;
    }
    let lhs = collection_for(subject.as_str(), reference)?;
    if let Some(other) = parts.next() {
        if twice {
            return None;
        }
        let rhs = collection_for(other.as_str(), reference)?;
        Some(json!({"MATH":{"op":"ADD","lhs":lhs,"rhs":rhs}}))
    } else if twice {
        Some(json!({"MATH":{"op":"MUL","lhs":{"LITERAL":2},"rhs":lhs}}))
    } else {
        Some(lhs)
    }
}

// CR 604.7. "In your graveyard" is ownership, never control of a permanent.
pub(super) fn collection(text: &str) -> Option<Value> {
    collection_for(text, Some("SELF"))
}

// CR 106.1a, 601.2h. Each color contributes at most once, regardless
// of the number of units. Colorless payments never increase the total.
pub(super) fn spent_colors(reference: &Value) -> Option<Value> {
    ["white", "blue", "black", "red", "green"]
        .into_iter()
        .map(|color| {
            let mut subject = reference.clone();
            subject["color"] = json!({"name":color});
            json!({"MATH":{"op":"MIN","lhs":{"LITERAL":1},
            "rhs":{"HISTORY":{"MANA_SPENT_TO_CAST":subject}}}})
        })
        .reduce(|lhs, rhs| json!({"MATH":{"op":"ADD","lhs":lhs,"rhs":rhs}}))
}

// CR 406.3. Card ownership in exile is public even when its face is hidden.
// A type test, in contrast, must not inspect face-down characteristics.
pub(super) fn exile_count(kind: &str, opponents: bool, reference: Option<&str>) -> Option<Value> {
    let family = if opponents {
        "your opponents' graveyards"
    } else {
        "your graveyard"
    };
    let mut ordinary = collection_for(format!("{kind} cards in {family}").trim(), reference)?;
    let mut selector = ordinary.get_mut("COUNT")?.take();
    if !kind.is_empty() {
        selector.as_object_mut()?.remove("zones")?;
        selector = json!({"op":"AND","conditions":[{"pred":"FACE_UP"},selector]});
    }
    selector["zones"] = json!(["EXILE"]);
    Some(json!({"COUNT":selector}))
}

fn collection_for(text: &str, reference: Option<&str>) -> Option<Value> {
    if let Some(count) = super::group_forms::tallied(text) {
        return Some(count);
    }
    if let Some(count) = super::trigger_forms::counted(text) {
        return Some(count);
    }
    if let Some(count) = super::quantity_forms::counted(text) {
        return Some(count);
    }
    if let Some((prefix, rest)) = text.split_once("cards you own in exile") {
        let both = match rest {
            "" => false,
            " and in your graveyard" | " and your graveyard" => true,
            _ => return None,
        };
        let exile = exile_count(prefix.trim(), false, reference)?;
        if !both {
            return Some(exile);
        }
        let yard = collection_for(format!("{prefix}cards in your graveyard").trim(), reference)?;
        return Some(json!({"MATH":{"op":"ADD","lhs":exile,"rhs":yard}}));
    }

    // CR 107.4, 202.1. Count printed colored mana symbols in the
    // selected objects, without applying player devotion modifiers.
    if let Some((word, group)) = text.split_once(" mana symbols in the mana costs of ") {
        if !matches!(word, "white" | "blue" | "black" | "red" | "green") {
            return None;
        }
        let selected = match group {
            "cards in your graveyard" => {
                json!({"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}})
            }
            "permanents you control" => selection::filter(group, false)?,
            _ => return None,
        };
        return Some(
            json!({"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS","color":{"name":word},"selector":selected}}),
        );
    }

    if let Some(group) = text.strip_suffix(" sacrificed this turn")
        && !group.contains(" and each ")
    {
        for (actor, endings) in [
            ("CONTROLLER", &[" you", " you've", " you have"][..]),
            (
                "EACH_OPPONENT",
                &[" your opponents", " your opponents have"][..],
            ),
        ] {
            if let Some(noun) = endings
                .iter()
                .find_map(|suffix| group.strip_suffix(*suffix))
            {
                return trigger::sacrifice_count(noun, Some(actor));
            }
        }
        let noun = group
            .strip_suffix(" that was")
            .or_else(|| group.strip_suffix(" that were"))
            .unwrap_or(group);
        return trigger::sacrifice_count(noun, None);
    }
    if let Some(count) = text
        .strip_prefix("time ")
        .or_else(|| text.strip_prefix("times "))
        && matches!(
            count,
            "you've cast your leader from the command zone this game"
                | "you've cast your commander from the command zone this game"
        )
    {
        return Some(json!({"MEMORY":"controller.commandCasts"}));
    }
    if matches!(
        text,
        "color of mana spent to cast ~"
            | "colors of mana spent to cast ~"
            | "color of mana spent to cast this spell"
            | "colors of mana spent to cast this spell"
    ) {
        return spent_colors(&json!({"ref":"SELF"}));
    }
    if let Some((first, second)) = text.split_once(" and each ") {
        if second.contains(" and each ") {
            return None;
        }
        return Some(
            json!({"MATH":{"op":"ADD","lhs":collection_for(first,reference)?,
            "rhs":collection_for(second,reference)?}}),
        );
    }
    if let Some(group) = text.strip_prefix("color among ") {
        return collection_for(&format!("colors among {group}"), reference);
    }
    if let Some((group, scope)) = text.split_once(" named ~") {
        // CR 201.5. A name introduced by “named” is literal. The
        // name-binding pass recovers its printed spelling from the face.
        if let Some(zone) = scope.strip_prefix(" in ") {
            let zone = if zone == "each graveyard" {
                "all graveyards"
            } else {
                zone
            };
            let mut ordinary = collection_for(&format!("{group} in {zone}"), reference)?;
            let filter = ordinary.get_mut("COUNT")?;
            let zones = filter.as_object_mut()?.remove("zones")?;
            let name = json!({"pred":"HAS_NAME","value":{"name":"~"}});
            let mut named = if filter.as_object()?.is_empty() {
                name
            } else {
                json!({"op":"AND","conditions":[filter,name]})
            };
            named["zones"] = zones;
            return Some(json!({"COUNT":named}));
        }
        let subject = if scope == " on the battlefield" {
            group.to_owned()
        } else if scope.is_empty() {
            group
                .strip_suffix(" on the battlefield")
                .unwrap_or(group)
                .to_owned()
        } else {
            format!("{group}{scope}")
        };
        let mut filter = selection::live_filter(&subject, false)?;
        filter.as_object_mut()?.remove("zones")?;
        return Some(
            json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,{"pred":"HAS_NAME","value":{"name":"~"}}]}}),
        );
    }
    if let Some((group, comparison)) = text.split_once(" that shares ") {
        let (kind, with) = comparison.split_once(" with ")?;
        let property = kind
            .strip_prefix("a ")
            .or_else(|| kind.strip_prefix("at least one "))?;
        if !matches!(
            property,
            "color" | "creature type" | "card type" | "land type" | "permanent type" | "name"
        ) {
            return None;
        }
        let attr = property.replace(' ', "_").to_ascii_uppercase();
        let with = match with {
            "~" => "SELF",
            "it" => reference?,
            "enchanted creature" => "ENCHANTED",
            "equipped creature" => "EQUIPPED",
            _ => return None,
        };
        let other = group.starts_with("other ");
        let group = group.strip_prefix("other ").unwrap_or(group);
        let mut filter = selection::live_filter(
            group.strip_suffix(" on the battlefield").unwrap_or(group),
            false,
        )?;
        filter.as_object_mut()?.remove("zones")?;
        let mut all = vec![
            filter,
            json!({"pred":"SHARES","attr":attr,"with":{"ref":with}}),
        ];
        if other {
            all.push(json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":reference?}}));
        }
        return Some(json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":all}}));
    }
    match text {
        // CR 601.2i. A spell currently being paid for hasn't been cast.
        "poison counter your opponents have" | "poison counters your opponents have" => {
            return Some(json!({"MEMORY":"opponent.totalPoison"}));
        }
        "card in your opponents' hands" | "cards in your opponents' hands" => {
            return Some(
                json!({"COUNT":{"zones":["HAND"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}}}),
            );
        }
        "cards in all players' hands" => return Some(json!({"MEMORY":"game.handTotal"})),
        "cards in the hand of the opponent with the most cards in hand" => {
            return Some(json!({"MEMORY":"opponent.largestHand"}));
        }
        "other spell cast this turn" => {
            return Some(json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{}}}));
        }
        "1 life you lost this turn" => {
            return Some(
                json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
            );
        }
        "1 life you gained this turn" => {
            return Some(
                json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
            );
        }
        "opponent you have" | "opponents you have" => {
            return Some(json!({"MEMORY":"controller.opponents"}));
        }
        "creature that attacked this turn" => return Some(json!({"MEMORY":"turn.attackers"})),
        "creature you attacked with this turn" => {
            return Some(json!({"MEMORY":"controller.declaredAttackers"}));
        }
        "opponent you attacked this turn" => {
            return Some(json!({"MEMORY":"controller.attackedOpponents"}));
        }
        "creature that died this turn" => {
            return Some(json!({"HISTORY":{"CREATURES_DIED_THIS_TURN":{}}}));
        }
        "cards you've drawn this turn"
        | "cards you drew this turn"
        | "card you've drawn this turn"
        | "card you drew this turn" => {
            return Some(
                json!({"HISTORY":{"CARDS_DRAWN_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
            );
        }
        "dilemma you've faced this turn" => return Some(json!({"MEMORY":"controller.dilemmas"})),
        "spell you've cast this turn" => {
            return Some(
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}}),
            );
        }
        "creature in your party" | "creatures in your party" => {
            return Some(json!({"MEMORY":"controller.partySize"}));
        }
        "basic land type among lands you control" | "basic land types among lands you control" => {
            return Some(json!({"MEMORY":"controller.basicLandTypes"}));
        }
        "differently named lands you control" => {
            return collection("different names among lands you control");
        }
        _ => (),
    }
    let scope = |pronoun: &str| match pronoun {
        "~" => Some("source"),
        "it" => match reference? {
            "SELF" => Some("source"),
            "ENCHANTED" | "EQUIPPED" => Some("attachment"),
            _ => None,
        },
        _ => None,
    };
    if let Some((kind, pronoun)) = text.split_once(" attached to ") {
        let tail = match kind {
            "aura" => "auras",
            "equipment" => "equipment",
            "aura or equipment" | "aura and equipment" => "auraOrEquipment",
            _ => return None,
        };
        return Some(json!({"MEMORY":format!("{}.{tail}",scope(pronoun)?)}));
    }
    // CR 122.1. Count markers, not just the permanents carrying them.
    // On an attached beneficiary “other” excludes the beneficiary.
    if let Some((what, group)) = text
        .split_once(" on ")
        .or_else(|| text.split_once(" among "))
        && !matches!(group, "it" | "~" | "this aura" | "this equipment")
        && let Some(kind) = what
            .strip_suffix("counters")
            .or_else(|| what.strip_suffix("counter"))
        && !kind.contains(" with ")
        && !kind.contains(" without ")
    {
        let scope = group.strip_suffix(" on the battlefield").unwrap_or(group);
        let filter = if let Some(other) = scope.strip_prefix("other ") {
            let mut filter = selection::live_filter(other, false)?;
            filter.as_object_mut()?.remove("zones")?;
            json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,
                {"op":"NOT","condition":{"pred":"SAME_AS","ref":reference?}}]})
        } else {
            selection::live_filter(scope, false)?
        };
        let mut aggregate = json!({"op":"SUM","attr":"COUNTERS","selector":filter});
        if !kind.is_empty() {
            aggregate["counterKind"] = json!(kind.strip_suffix(' ')?);
        }
        return Some(json!({"AGGREGATE":aggregate}));
    }
    if let Some(pronoun) = text.strip_prefix("counter on ") {
        return Some(json!({"MEMORY":format!("{}.counters",scope(pronoun)?)}));
    }
    if let Some((kind, rest)) = text.split_once(" counter")
        && !text.contains(" with ")
        && !text.contains(" without ")
    {
        return match rest.strip_prefix('s').unwrap_or(rest) {
            " on it" => Some(json!({"ATTR":{"ref":reference?,"attr":{"COUNTERS":kind}}})),
            " on ~" | " on this aura" | " on this equipment" => {
                Some(json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":kind}}}))
            }
            " you have" => {
                Some(json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"COUNTERS":kind}}}))
            }
            _ => None,
        };
    }
    let (kind, text) = if let Some((kind, rest)) = text.split_once(" among ") {
        (
            Some(match kind {
                "card types" => "CARD_TYPE",
                "mana values" => "MANA_VALUE",
                "colors" => "COLOR",
                "different names" => "NAME",
                _ => return None,
            }),
            rest,
        )
    } else {
        (None, text)
    };
    let selector = if let Some((cards, zone)) = text.split_once(" in ") {
        let (zone, owned) = match zone {
            "your hand" if kind.is_none() => ("HAND", true),
            "your graveyard" => ("GRAVEYARD", true),
            "all graveyards" | "each graveyard" | "your opponents' graveyards" => {
                ("GRAVEYARD", false)
            }
            _ => return None,
        };
        let mut conditions = Vec::new();
        let cards = if let Some((kind, word)) = cards.split_once(" with ") {
            if zone != "GRAVEYARD" {
                return None;
            }
            let test = selection::value_constraint(word)?;
            if test["pred"] != "HAS_KEYWORD" {
                return None;
            }
            conditions.push(test);
            kind
        } else {
            cards
        };
        let cards = cards
            .strip_suffix('s')
            .unwrap_or(cards)
            .strip_suffix("card")?
            .trim();
        let cards = if let Some(rest) = cards.strip_prefix("other ") {
            conditions.push(json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":reference?}}));
            rest
        } else {
            cards
        };
        if !cards.is_empty() {
            let types = cards
                .replace(" and/or ", " and ")
                .split(" and ")
                .map(|name| match name {
                    "instant" => Some(json!({"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}})),
                    "sorcery" => Some(json!({"pred":"HAS_CARD_TYPE","value":{"name":"Sorcery"}})),
                    _ if name.contains(", ") => {
                        let terms = name
                            .split(", ")
                            .map(selection::typed_card)
                            .collect::<Option<Vec<_>>>()?;
                        Some(json!({"op":"AND","conditions":terms}))
                    }
                    _ => selection::typed_card(name),
                })
                .collect::<Option<Vec<_>>>()?;
            conditions.push(if types.len() > 1 {
                json!({"op":"OR","conditions":types})
            } else {
                types.first()?.clone()
            });
        }
        if owned {
            conditions.push(json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}));
        } else if text.ends_with("your opponents' graveyards") {
            conditions.push(json!({"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}}));
        }
        let mut filter = match conditions.len() {
            0 => json!({}),
            1 => conditions.pop()?,
            _ => json!({"op":"AND","conditions":conditions}),
        };
        filter["zones"] = json!([zone]);
        filter
    } else {
        let normalized = text
            .replace(" and/or ", " or ")
            .replace(" on the battlefield with ", " with ")
            .replace(" on the battlefield without ", " without ");
        let subject = normalized
            .strip_suffix(" on the battlefield")
            .unwrap_or(&normalized);
        if subject.starts_with('~')
            || subject.starts_with("enchanted ")
            || subject.starts_with("equipped ")
        {
            return None;
        }
        affected(subject)?
    };
    // CR 613.4. Spell and ability resolution can read final power
    // and toughness. The characteristic and static guard callers check
    // layer_input on the complete expression to reject cycles there.
    Some(match kind {
        Some(attr) => json!({"DISTINCT":{"attr":attr,"selector":selector}}),
        None => json!({"COUNT":selector}),
    })
}

pub(super) fn threshold(pair: Pair<'_, Rule>) -> Option<Value> {
    let text = pair.as_str().strip_prefix("there are ")?;
    let comparison = pair.into_inner().next()?.as_str();
    let count = collection(text.strip_prefix(comparison)?.strip_prefix(' ')?)?;
    trigger::compare(count, comparison)
}

pub(super) fn remove_keyword_id(pair: Pair<'_, Rule>) -> String {
    if pair.as_rule() == Rule::all_walks {
        "LANDWALK".into()
    } else {
        keyword(pair.as_str())
    }
}

pub(super) fn keyword(text: &str) -> String {
    text.replace(' ', "_").to_ascii_uppercase()
}

pub(super) fn block_pair(restriction: Pair<'_, Rule>, source: &Value) -> Option<Value> {
    let rule = restriction.as_rule();
    let quality = restriction.into_inner().next()?;
    if rule == Rule::min_blockers {
        return Some(json!({"type":"RULE","kind":"EVASION","attackers":source,
            "minBlockers":quantity(quality.as_str())?}));
    }
    if rule == Rule::max_blockers {
        return Some(json!({"type":"RULE","kind":"EVASION","attackers":source,
            "maxBlockers":quantity(quality.as_str())?}));
    }
    let mut predicate = match quality.as_rule() {
        Rule::compact_stat => {
            let reference = source["ref"].as_str()?;
            let (cmp, stat) = quality.as_str().split_once(' ')?;
            let cmp = if cmp == "greater" { "GT" } else { "LT" };
            let stat = stat.to_ascii_uppercase();
            json!({"pred":stat,"cmp":cmp,"value":{"ATTR":{"ref":reference,"attr":stat}}})
        }
        Rule::relative_power => {
            let mut parts = quality.into_inner();
            let stat = parts.next()?.as_str().to_ascii_uppercase();
            let cmp = if parts.next()?.as_str() == "less" {
                "LT"
            } else {
                "GT"
            };
            let attr = parts.next()?.as_str().to_ascii_uppercase();
            json!({"pred":stat,"cmp":cmp,"value":{"ATTR":{"ref":"SELF","attr":attr}}})
        }
        Rule::power_threshold => {
            let mut fields = quality.into_inner();
            let stat = fields.next()?.as_str().to_ascii_uppercase();
            let value = fields.next()?.as_str().parse::<i32>().ok()?;
            let cmp = if fields.next()?.as_str() == "less" {
                "LE"
            } else {
                "GE"
            };
            json!({"pred":stat,"cmp":cmp,"value":{"LITERAL":value}})
        }
        Rule::blocker_union => {
            // CR 509.1b. A blocker matching either or both categories
            // qualifies. A trailing noun may apply to both colors.
            let text = quality.as_str();
            let mut parts = quality.into_inner();
            let left = parts.next()?.as_str();
            let right = parts.next()?;
            let mut selector = if right.as_rule() == Rule::static_keyword {
                let mut group = selection::filter(left, false)?;
                group.as_object_mut()?.remove("zones")?;
                json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[group,{"pred":"HAS_KEYWORD","keyword":keyword(right.as_str())}]})
            } else {
                selection::filter(&text.replace(" and/or ", " or "), false)?
            };
            selector.as_object_mut()?.remove("zones")?;
            selector
        }
        Rule::blocker_keywords => {
            let choices = quality
                .into_inner()
                .map(|p| json!({"pred":"HAS_KEYWORD","keyword":keyword(p.as_str())}))
                .collect::<Vec<_>>();
            json!({"op":"OR","conditions":choices})
        }
        Rule::lacks_keyword => {
            json!({"op":"NOT","condition":{"pred":"HAS_KEYWORD","keyword":keyword(quality.as_str())}})
        }
        Rule::static_keyword => json!({"pred":"HAS_KEYWORD","keyword":keyword(quality.as_str())}),
        Rule::filtered_group => {
            let mut selector = selection::filter(quality.as_str(), false)?;
            selector.as_object_mut()?.remove("zones")?;
            selector
        }
        _ => return None,
    };
    if rule == Rule::block_only {
        return Some(
            json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":source,
            "attackers":{"zones":["BATTLEFIELD"],"op":"NOT","condition":predicate}}),
        );
    }
    predicate["zones"] = json!(["BATTLEFIELD"]);
    Some(if rule == Rule::block_prohibited {
        json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":source,"attackers":predicate})
    } else if matches!(rule, Rule::allowed_by | Rule::evasion_exception) {
        json!({"type":"RULE","kind":"EVASION","attackers":source,"blockedOnlyBy":predicate})
    } else {
        json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":source,"blockers":predicate})
    })
}

// CR 508.1b–c, 509.1b. The declaration is still only a proposal.
// THAT_PLAYER is bound separately for every possible attack destination.
fn defender_predicate(test: Pair<'_, Rule>) -> Option<Value> {
    let text = test.as_str();
    match text {
        "is the monarch" => trigger::compare(json!({"MEMORY":"thatPlayer.monarch"}), "1"),
        "has a rad counter" => trigger::compare(
            json!({"PLAYER_ATTR":{"ref":"THAT_PLAYER","attr":{"COUNTERS":"rad"}}}),
            "one or more",
        ),
        "controls the most creatures or is tied for the most" => {
            Some(json!({"pred":"COMPARE","cmp":"EQ",
            "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},selection::controlled("THAT_PLAYER")]}},
            "rhs":{"MEMORY":"game.maxCreatures"}}))
        }
        _ if text.starts_with("controls ") && !text.starts_with("controls more ") => {
            let mut choices = test
                .into_inner()
                .map(|p| {
                    let selector = selection::live_filter(p.as_str(), false)?;
                    Some(json!({"pred":"CONTROLS","selector":selector}))
                })
                .collect::<Option<Vec<_>>>()?;
            let first = choices.pop()?;
            if text.starts_with("controls no ") {
                return choices
                    .is_empty()
                    .then(|| json!({"op":"NOT","condition":first}));
            }
            Some(match choices.pop() {
                Some(other) => json!({"op":"OR","conditions":[other,first]}),
                None => first,
            })
        }
        _ => trigger::player_subject_condition(test, "THAT_PLAYER", text),
    }
}

// CR 113.11, 613.1f. The loss is part of the prohibition.
// Two different keywords require two separate effects.
pub(super) fn forbid_keyword(subject: &Value, clause: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = clause.into_inner();
    let name = parts.next()?.as_str();
    if parts.next().is_some_and(|k| k.as_str() != name) {
        return None;
    }
    Some(
        json!({"type":"CHAR","layer":"6","affected":subject,"modification":{"op":"FORBID_KEYWORD","keyword":keyword(name),"allInstances":true}}),
    )
}

// CR 613.4b. Changing just one base stat leaves the other live.
pub(super) fn single_stat(subject: &Value, clause: Pair<'_, Rule>) -> Option<Value> {
    let op = if clause.as_str().contains("base power ") {
        "SET_BASE_POWER"
    } else {
        "SET_BASE_TOUGHNESS"
    };
    let value = clause.into_inner().next()?.as_str().parse::<i32>().ok()?;
    Some(
        json!({"type":"CHAR","layer":"7b","affected":subject,"modification":{"op":op,"value":value}}),
    )
}

// CR 201.5b, 208.2. A singular “its” names the beneficiary,
// which may differ from the source and may have a different controller.
fn static_scale(count: Pair<'_, Rule>, source: &Value) -> Option<Value> {
    let reference = source["ref"].as_str();
    let value = match count.as_rule() {
        Rule::stat_value | Rule::power_aggregate => stat_value_for(count, reference)?,
        Rule::beneficiary_value => {
            let subject = reference?;
            if count.as_str() == "its mana value" {
                json!({"ATTR":{"ref":subject,"attr":"MANA_VALUE"}})
            } else {
                let attr = match count.as_str().split_whitespace().next_back()? {
                    "total" => "LIFE",
                    "hand" => "HAND_SIZE",
                    "graveyard" => "GRAVEYARD_SIZE",
                    "library" => "LIBRARY_SIZE",
                    _ => return None,
                };
                json!({"PLAYER_ATTR":{"ref":"CONTROLLER_OF","of":{"ref":subject},"attr":attr}})
            }
        }
        _ => collection_for(count.as_str(), reference)?,
    };
    layer_input(&value, false).then_some(value)
}

fn scaled_base(clause: Pair<'_, Rule>, source: &Value) -> Option<Value> {
    let mut parts = clause.into_inner();
    let p = parts.next()?.as_str();
    let t = parts.next()?.as_str();
    if p != "x" && t != "x" {
        return None;
    }
    let scalar = static_scale(parts.next()?, source)?;
    let stat = |v: &str| {
        if v == "x" {
            Some(scalar.clone())
        } else {
            Some(json!(v.parse::<i32>().ok()?))
        }
    };
    Some(json!({"type":"CHAR","layer":"7b","affected":source,
        "modification":{"op":"SET_BASE_PT","power":stat(p)?,"toughness":stat(t)?}}))
}

fn bonus(pair: Pair<'_, Rule>, source: &Value) -> Option<Value> {
    let mut parts = pair.into_inner();
    let a = parts.next()?;
    let b = parts.next()?;
    let parse = |s: &str| match s {
        "+x" => Some(1),
        "-x" => Some(-1),
        _ => s.parse::<i32>().ok(),
    };
    let power = parse(a.as_str())?;
    let toughness = parse(b.as_str())?;
    let (power, toughness) = if let Some(count) = parts.next() {
        if power == 0 && toughness == 0 {
            return None;
        }
        let each = count.as_rule() == Rule::static_count;
        let value = static_scale(count, source)?;
        let px = a.as_str().ends_with('x');
        let tx = b.as_str().ends_with('x');
        if !each && !px && !tx {
            return None;
        }
        let times = |n: i32| match n {
            0 => json!(0),
            1 => value.clone(),
            _ => json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":value}}),
        };
        (
            if each || px {
                times(power)
            } else {
                json!(power)
            },
            if each || tx {
                times(toughness)
            } else {
                json!(toughness)
            },
        )
    } else {
        (json!(power), json!(toughness))
    };
    Some(json!({"type":"CHAR","layer":"7c","affected":source,
        "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}}))
}

pub(super) fn grants(
    pair: Pair<'_, Rule>,
    id: &str,
    source: &Value,
    span: &Value,
    vocab: &RulesVocabulary,
    effects: &mut Vec<Value>,
) -> Option<()> {
    // Multiple "has" clauses on the same ability must retain distinct
    // identities. A previously expanded grant can contain several entries.
    let offset = effects
        .iter()
        .filter(|e| e["modification"]["op"] == "ADD_ABILITY")
        .count();
    for (index, part) in pair.into_inner().enumerate() {
        let i = index + offset;
        let name = if i == 0 {
            format!("{id}.grant")
        } else {
            format!("{id}.grant{i}")
        };
        let abilities = if part.as_rule() == Rule::quoted_grant {
            let span = serde_json::from_value(span.clone()).ok()?;
            // A list separator is sometimes printed just inside the closing
            // quote. Remove it only when the surrounding list continues.
            let adjusted;
            let spelling = if let Some(head) = part.as_str().strip_suffix(",\"")
                && part.as_span().get_input()[part.as_span().end()..].starts_with(" and ")
            {
                adjusted = format!("{head}\"");
                &adjusted
            } else {
                part.as_str()
            };
            let parsed = super::forms::quoted(vocab, &name, span, spelling)?;
            parsed
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
                .ok()?
        } else if part.as_rule() == Rule::parameter_grant {
            let crate::keywords::Binding::Ability(k) =
                crate::keywords::Binder::new(vocab).bind(part.as_str(), &name)
            else {
                return None;
            };
            vec![serde_json::to_value(AbilityAST::Keyword(k)).ok()?]
        } else {
            vec![json!({"kind":"KEYWORD","abilityId":name,"keyword":keyword(part.as_str())})]
        };
        for ability in abilities {
            effects.push(json!({"type":"CHAR","layer":"6","affected":source,
                "modification":{"op":"ADD_ABILITY","ability":ability}}));
        }
    }
    Some(())
}

// CR 602.5. This is an activation prohibition, not an ability removal.
pub(super) fn disable(text: &str, source: &Value) -> Value {
    let mut rule = json!({"type":"RULE","kind":"PROHIBITION","action":"ACTIVATE","objects":source});
    if text.contains(" with {t} in their costs") {
        rule["tapSymbolOnly"] = json!(true);
    }
    if text.ends_with("unless they're mana abilities") {
        rule["exceptManaAbilities"] = json!(true);
    }
    rule
}

// CR 613.1d-f, 613.4. A specified color replaces existing colors. A
// specified creature type replaces subtypes unless the ability says otherwise.
fn reshape(
    pair: Pair<'_, Rule>,
    source: &Value,
    noun: &str,
    vocab: &RulesVocabulary,
    effects: &mut Vec<Value>,
) -> Option<()> {
    let shape = pair.into_inner().next()?;
    if shape.as_rule() == Rule::simple_type {
        // CR 205.1b. Artifact creature retains earlier types and subtypes.
        let (op, types) = match shape.as_str() {
            "an artifact creature" => ("ADD_TYPES", vec!["Artifact", "Creature"]),
            "a creature" => ("SET_TYPES", vec!["Creature"]),
            "a land" => ("SET_TYPES", vec!["Land"]),
            "an artifact" => ("SET_TYPES", vec!["Artifact"]),
            "an enchantment" => ("SET_TYPES", vec!["Enchantment"]),
            _ => return None,
        };
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":op,"cardTypes":types}}));
        return Some(());
    }
    if shape.as_rule() == Rule::typed_addition {
        let mut parts = shape.into_inner();
        let kind = selection::subtype(parts.next()?.as_str())?;
        let family = parts.next()?.as_str();
        let ty = vocab
            .card_types
            .iter()
            .find(|ty| ty.eq_ignore_ascii_case(family))?;
        if !vocab.is_subtype_of(ty, kind) {
            return None;
        }
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"ADD_TYPES","cardTypes":[ty],"subtypes":[kind]}}));
        if let Some(power) = parts.next() {
            if ty != "Creature" {
                return None;
            }
            let power = power.as_str().parse::<i32>().ok()?;
            let toughness = parts.next()?.as_str().parse::<i32>().ok()?;
            effects.push(json!({"type":"CHAR","layer":"7b","affected":source,
            "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}));
        }
        return Some(());
    }
    if shape.as_rule() == Rule::add_supertype {
        let name = match shape.as_str() {
            "snow" => "Snow",
            "legendary" => "Legendary",
            _ => return None,
        };
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"ADD_TYPES","supertypes":[name]}}));
        return Some(());
    }
    let land_subject = || {
        noun.split_whitespace().any(|s| {
            matches!(s, "land" | "lands")
                || selection::subtype(s).is_some_and(|t| vocab.is_subtype_of("Land", t))
        })
    };
    if shape.as_rule() == Rule::every_basic {
        if !land_subject() {
            return None;
        }
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"ADD_TYPES","subtypes":["Plains","Island","Swamp","Mountain","Forest"]}}));
        return Some(());
    }
    if shape.as_rule() == Rule::all_creature_types {
        if source["ref"] != "SELF"
            && !noun
                .split_whitespace()
                .any(|s| matches!(s, "creature" | "creatures"))
        {
            return None;
        }
        let subtypes = vocab.subtypes_of("Creature").collect::<Vec<_>>();
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"ADD_TYPES","subtypes":subtypes}}));
        return Some(());
    }
    // CR 305.7: set only the land subtypes. Setting the card type to
    // Land here would incorrectly remove the other types of a land creature.
    if shape.as_rule() == Rule::land_shape {
        if !land_subject() {
            return None;
        }
        let types = shape
            .into_inner()
            .map(|p| selection::subtype(p.as_str()))
            .collect::<Option<Vec<_>>>()?;
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"SET_TYPES","subtypes":types}}));
        return Some(());
    }
    let mut fields = shape.clone().into_inner().peekable();
    let mut colors = Vec::new();
    let mut colorless = false;
    while fields.peek().is_some_and(|p| p.as_rule() == Rule::color) {
        match fields.next()?.as_str() {
            "white" => colors.push("W"),
            "blue" => colors.push("U"),
            "black" => colors.push("B"),
            "red" => colors.push("R"),
            "green" => colors.push("G"),
            "colorless" => colorless = true,
            _ => return None,
        }
    }
    if colorless && !colors.is_empty() {
        return None;
    }
    if shape.as_rule() == Rule::add_creature {
        if shape.as_str().ends_with("still lands") && !land_subject() {
            return None;
        }
        let power = fields.next()?.as_str().parse::<i32>().ok()?;
        let toughness = fields.next()?.as_str().parse::<i32>().ok()?;
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}));
        effects.push(json!({"type":"CHAR","layer":"7b","affected":source,
            "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}));
    } else if shape.as_rule() == Rule::subtype_body {
        if !matches!(noun, "enchanted creature" | "equipped creature") {
            return None;
        }
        let mut kinds = Vec::new();
        while let Some(part) = fields.next_if(|f| f.as_rule() == Rule::word) {
            let kind = selection::subtype(part.as_str())?;
            if !vocab.is_subtype_of("Creature", kind) || kinds.contains(&kind) {
                return None;
            }
            kinds.push(kind);
        }
        if kinds.is_empty() {
            return None;
        }
        // CR 105.3, 205.1b. Additive wording preserves both original
        // colors and subtypes only when both categories are named.
        let add_colors = shape.as_str().ends_with("other colors and types");
        let add_types = shape.as_str().ends_with("other types");
        if (add_colors && colors.is_empty()) || (add_types && (!colors.is_empty() || colorless)) {
            return None;
        }
        let operation = if add_colors || add_types {
            "ADD_TYPES"
        } else {
            "SET_TYPES"
        };
        effects.push(json!({"type":"CHAR","layer":"4","affected":source,
            "modification":{"op":operation,"subtypes":kinds}}));
        if add_colors {
            effects.push(json!({"type":"CHAR","layer":"5","affected":source,
                "modification":{"op":"ADD_COLORS","colors":colors}}));
            colors.clear();
        }
        if let Some(p) = fields.next() {
            let power = p.as_str().parse::<i32>().ok()?;
            let toughness = fields.next()?.as_str().parse::<i32>().ok()?;
            effects.push(json!({"type":"CHAR","layer":"7b","affected":source,
                "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}));
        }
    } else if shape.as_rule() != Rule::change_color {
        let name = fields.next()?.as_str();
        if shape.as_rule() == Rule::extra_types
            && shape.as_str().ends_with("other types")
            && let Some(ty) = vocab.card_types.iter().find(|ty| {
                ty.eq_ignore_ascii_case(name)
                    || name
                        .strip_suffix('s')
                        .is_some_and(|word| ty.eq_ignore_ascii_case(word))
            })
            && matches!(
                ty.as_str(),
                "Artifact" | "Enchantment" | "Land" | "Creature" | "Luminary" | "Battle"
            )
        {
            effects.push(json!({"type":"CHAR","layer":"4","affected":source,
                "modification":{"op":"ADD_TYPES","cardTypes":[ty]}}));
            return Some(());
        }
        let selector = selection::filter(name, false)?;
        if selector["pred"] != "HAS_SUBTYPE" {
            return None;
        }
        let kind = selector["value"]["name"].as_str()?;
        if shape.as_rule() == Rule::extra_types {
            // CR 205.3d. A self-reference has no printed type in this
            // clause. The layer tests its current types as the grant applies.
            let family = ["Land", "Creature", "Artifact", "Enchantment"]
                .into_iter()
                .find(|family| {
                    vocab.is_subtype_of(family, kind)
                        && (source["ref"] == "SELF"
                            || noun.split_whitespace().any(|word| {
                                family.eq_ignore_ascii_case(word.strip_suffix('s').unwrap_or(word))
                                    || selection::subtype(word)
                                        .is_some_and(|name| vocab.is_subtype_of(family, name))
                            }))
                })?;
            if (shape.as_str().ends_with("other land types") && family != "Land")
                || (shape.as_str().ends_with("other creature types") && family != "Creature")
            {
                return None;
            }
            effects.push(json!({"type":"CHAR","layer":"4","affected":source,
                "modification":{"op":"ADD_TYPES","subtypes":[kind]}}));
        } else {
            if !vocab.is_subtype_of("Creature", kind) {
                return None;
            }
            effects.push(json!({"type":"CHAR","layer":"4","affected":source,
                "modification":{"op":"SET_TYPES","cardTypes":["Creature"],"subtypes":[kind]}}));
            if let Some(first) = fields.next() {
                let power = first.as_str().parse::<i32>().ok()?;
                let toughness = fields.next()?.as_str().parse::<i32>().ok()?;
                effects.push(json!({"type":"CHAR","layer":"7b","affected":source,
                    "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}));
            }
        }
    }
    if colorless || !colors.is_empty() {
        effects.push(json!({"type":"CHAR","layer":"5","affected":source,
            "modification":{"op":"SET_COLORS","colors":colors}}));
    }
    Some(())
}

fn changes(
    pair: Pair<'_, Rule>,
    pronoun: Option<Value>,
    id: &str,
    span: &Value,
    vocab: &RulesVocabulary,
) -> Option<Vec<Value>> {
    let start = pair.as_span().start();
    let text = pair.as_str();
    let mut parts = pair.into_inner();
    let subject = parts.next()?.as_str();
    // Only test the top-level connector. Quoted grants may contain
    // their own sentences referring to the grant recipient.
    if !matches!(subject, "enchanted creature" | "equipped creature" | "~")
        && parts.clone().skip(1).any(|part| {
            let prefix = &text[..part.as_span().start() - start];
            prefix.ends_with(". it ") || prefix.ends_with(", and it ")
        })
    {
        return None;
    }
    let conditional = subject == "each creature you control with toughness greater than its power";
    if conditional && parts.clone().any(|p| p.as_rule() != Rule::toughness_damage) {
        return None;
    }
    let source = if conditional {
        selection::filter("creature you control", false)?
    } else if subject == "it" || subject.starts_with("that ") {
        pronoun?
    } else {
        affected(subject)?
    };
    // CR 105.1, 613.1e, 613.4c. Each color contributes once
    // to each qualifying creature, even in a mixed-color group.
    if let Some(bonus) = parts
        .clone()
        .next()
        .filter(|c| matches!(c.as_rule(), Rule::color_bonus | Rule::color_defense))
    {
        if parts.len() != 1 || !layer_input(&source, false) {
            return None;
        }
        let mut filter = source.clone();
        if let Some(reference) = source["ref"].as_str() {
            filter = json!({"pred":"SAME_AS","ref":reference});
        } else {
            filter.as_object_mut()?.remove("zones")?;
        }
        if bonus.as_rule() == Rule::color_defense {
            let kind = if bonus.as_str().contains("hexproof") {
                "hexproof"
            } else {
                "protection"
            };
            let binder = crate::keywords::Binder::new(vocab);
            return ["white","blue","black","red","green"].into_iter().map(|color|{
                let crate::keywords::Binding::Ability(k)=binder.bind(&format!("{kind} from {color}"),&format!("{id}.color.{color}")) else{return None;};
                Some(json!({"type":"CHAR","layer":"6","affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,{"pred":"HAS_COLOR","value":{"name":color}}]},
                    "modification":{"op":"ADD_ABILITY","ability":AbilityAST::Keyword(k)}}))
            }).collect();
        }
        let mut pt = bonus.into_inner();
        let p = pt.next()?.as_str().parse::<i32>().ok()?;
        let t = pt.next()?.as_str().parse::<i32>().ok()?;
        return Some(["white","blue","black","red","green"].into_iter().map(|color|
            json!({"type":"CHAR","layer":"7c","affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[filter,{"pred":"HAS_COLOR","value":{"name":color}}]},
                "modification":{"op":"MODIFY_PT","power":p,"toughness":t}})
        ).collect());
    }
    let mut effects = Vec::new();
    let mut granted = false;
    for clause in parts {
        let effect = match clause.as_rule() {
            Rule::artifact_body_change => {
                if !effects.is_empty()
                    || !matches!(subject, "enchanted permanent" | "enchanted creature" | "~")
                {
                    return None;
                }
                let text = clause.as_str();
                let mut fields = clause.into_inner().peekable();
                let subtype =
                    fields.next_if(|p| matches!(p.as_rule(), Rule::word | Rule::basic_subtype));
                let category = match subtype.as_ref().map(Pair::as_rule) {
                    Some(Rule::word) => "Artifact",
                    Some(Rule::basic_subtype) => "Land",
                    None => match fields.next()?.as_str() {
                        "enchantment" => "Enchantment",
                        "land" => "Land",
                        _ => return None,
                    },
                    _ => return None,
                };
                let mut modification = json!({"op":"SET_TYPES","cardTypes":[category]});
                if let Some(subtype) = subtype {
                    let kind = selection::subtype(subtype.as_str())?;
                    if !vocab.is_subtype_of(category, kind) {
                        return None;
                    }
                    modification["subtypes"] = json!([kind]);
                }
                effects.push(json!({"type":"CHAR","layer":"4","affected":source,"modification":modification}));
                if text.starts_with("is a colorless ") {
                    effects.push(json!({"type":"CHAR","layer":"5","affected":source,"modification":{"op":"SET_COLORS","colors":[]}}));
                }
                if text.ends_with("abilities") {
                    effects.push(json!({"type":"CHAR","layer":"6","affected":source,"modification":{"op":"REMOVE_ALL_ABILITIES"}}));
                }
                if let Some(grant) = fields.next() {
                    grants(grant, id, &source, span, vocab, &mut effects)?;
                    granted = true;
                }
                continue;
            }
            Rule::strip_except
                if granted
                    && matches!(subject, "enchanted creature" | "equipped creature" | "~") =>
            {
                // CR 613.1f. Remove old abilities first so the ability
                // granted by this very effect survives its own exception.
                let before = effects
                    .iter()
                    .position(|e| e["modification"]["op"] == "ADD_ABILITY")?;
                effects.insert(
                    before,
                    json!({"type":"CHAR","layer":"6","affected":source,
                    "modification":{"op":"REMOVE_ALL_ABILITIES"}}),
                );
                continue;
            }
            Rule::grant => {
                grants(clause, id, &source, span, vocab, &mut effects)?;
                granted = true;
                continue;
            }
            Rule::bonus => bonus(clause, &source)?,
            Rule::lose_creature if source["ref"] == "SELF" => json!({
                "type":"CHAR","layer":"4","affected":source,
                "modification":{"op":"REMOVE_CARD_TYPES","cardTypes":["Creature"]}
            }),
            // CR 115.1, 115.10. A prohibition on targeting is not a
            // keyword grant. Spell and ability sources can differ.
            Rule::targeting_limit => {
                let theirs = clause.as_str().ends_with(" your opponents control");
                for part in clause.into_inner() {
                    let scope = if theirs || part.as_str().ends_with(" your opponents control") {
                        "RULE_OPPONENTS"
                    } else {
                        "ANY"
                    };
                    let kind = if part.as_rule() == Rule::restricted_spells {
                        "SPELL"
                    } else {
                        "ABILITY"
                    };
                    let mut rule = json!({"type":"RULE","kind":"TARGETING_RULE","keyword":"OTHER",
                        "objects":source,"sources":scope,"sourceKind":kind});
                    if let Some(quality) = part.into_inner().next() {
                        rule["quality"] =
                            json!(selection::typed_card(quality.as_str())?.to_string());
                    }
                    effects.push(rule);
                }
                continue;
            }
            // CR 205.1b, 613.6. A land that remains a land and
            // an artifact creature both retain their existing types.
            Rule::fixed_creature => {
                let mut fields = clause.into_inner().peekable();
                let power = fields.next()?.as_str().parse::<i32>().ok()?;
                let toughness = fields.next()?.as_str().parse::<i32>().ok()?;
                let color = fields.next_if(|f| f.as_rule() == Rule::color);
                let ty = selection::subtype(fields.next()?.as_str())?;
                if !vocab.is_subtype_of("Creature", ty) {
                    return None;
                }
                let artifact = fields
                    .next_if(|f| f.as_rule() == Rule::artifact_body)
                    .is_some();
                let keywords = fields.next_if(|f| f.as_rule() == Rule::fixed_grants);
                let keep = fields.next_if(|f| f.as_rule() == Rule::keep_land).is_some();
                let land = subject
                    .strip_prefix("enchanted ")
                    .is_some_and(|n| n == "land" || basic_land(n));
                if (!artifact && !keep)
                    || (keep && !land && subject != "~")
                    || fields.next().is_some()
                {
                    return None;
                }
                let types = if artifact {
                    vec!["Artifact", "Creature"]
                } else {
                    vec!["Creature"]
                };
                effects.push(json!({"type":"CHAR","layer":"4","affected":source,
                    "modification":{"op":"ADD_TYPES","cardTypes":types,"subtypes":[ty]}}));
                if let Some(color) = color {
                    let colors = match color.as_str() {
                        "white" => vec!["W"],
                        "blue" => vec!["U"],
                        "black" => vec!["B"],
                        "red" => vec!["R"],
                        "green" => vec!["G"],
                        "colorless" => vec![],
                        _ => return None,
                    };
                    effects.push(json!({"type":"CHAR","layer":"5","affected":source,
                        "modification":{"op":"SET_COLORS","colors":colors}}));
                }
                if let Some(kw) = keywords {
                    grants(kw, id, &source, span, vocab, &mut effects)?;
                    granted = true;
                }
                effects.push(json!({"type":"CHAR","layer":"7b","affected":source,
                    "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}}));
                continue;
            }
            Rule::reshape => {
                reshape(clause, &source, subject, vocab, &mut effects)?;
                continue;
            }
            Rule::no_put => {
                if clause.as_str().ends_with("it") != source["ref"].is_string() {
                    return None;
                }
                let mut rule = json!({"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS","objects":source});
                if let Some(kind) = clause.into_inner().next() {
                    rule["counterKind"] = json!(kind.as_str());
                }
                rule
            }
            Rule::no_activate
                if !effects.is_empty()
                    && clause.as_str().starts_with("its ") == source["ref"].is_string() =>
            {
                disable(clause.as_str(), &source)
            }
            Rule::no_untap
                if clause.as_str().contains("their controllers")
                    || clause.as_str().contains("its controller")
                    || source["ref"] == "SELF" =>
            {
                json!({"type":"RULE","kind":"UNTAP_RULE","objects":source,"untaps":false})
            }
            Rule::forbid_keyword => forbid_keyword(&source, clause)?,
            Rule::strip_keyword => {
                for item in clause.into_inner() {
                    effects.push(json!({"type":"CHAR","layer":"6","affected":source,
                        "modification":{"op":"REMOVE_KEYWORD","allInstances":true,"keyword":remove_keyword_id(item)}}));
                }
                continue;
            }
            Rule::strip_abilities => {
                json!({"type":"CHAR","layer":"6","affected":source,"modification":{"op":"REMOVE_ALL_ABILITIES"}})
            }
            Rule::single_stat => single_stat(&source, clause)?,
            Rule::scaled_base => scaled_base(clause, &source)?,
            Rule::set_stats => {
                let mut stats = clause.into_inner();
                let power = stats.next()?.as_str().parse::<i32>().ok()?;
                let toughness = stats.next()?.as_str().parse::<i32>().ok()?;
                json!({"type":"CHAR","layer":"7b","affected":source,
                    "modification":{"op":"SET_BASE_PT","power":power,"toughness":toughness}})
            }
            Rule::defending_guard => {
                let attack = clause.as_str().starts_with("can't attack");
                let unless = clause.as_str().contains(" unless ");
                let mut parts = clause.into_inner().peekable();
                let restriction = parts.next_if(|p| p.as_rule() == Rule::blocked_by);
                let test = parts.next()?;
                let mut controls = defender_predicate(test)?;
                if unless {
                    controls = json!({"op":"NOT","condition":controls});
                }
                if attack {
                    json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":source,
                        "attackTarget":{"defendingPlayer":controls}})
                } else if let Some(pair) = restriction {
                    let mut block = block_pair(pair, &source)?;
                    block["defendingPlayer"] = controls;
                    block
                } else {
                    json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":source,"defendingPlayer":controls})
                }
            }
            Rule::must_attack => {
                if clause.as_str().contains(" or block") {
                    effects
                        .push(json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":source}));
                }
                json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":source})
            }
            Rule::toughness_damage => {
                let mut change = json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"TOUGHNESS","objects":source});
                if conditional {
                    change["ifGreater"] = json!(true);
                }
                change
            }
            Rule::as_haste => {
                json!({"type":"RULE","kind":"ATTACK_AS_THOUGH","attackers":source,"ignore":"SUMMONING_SICKNESS"})
            }
            Rule::as_reach => {
                let attackers = selection::filter(clause.into_inner().next()?.as_str(), false)?;
                json!({"type":"RULE","kind":"EVASION","blockers":source,"attackers":attackers,"asReach":true})
            }
            Rule::as_untapped => {
                json!({"type":"RULE","kind":"EVASION","blockers":source,"asUntapped":true})
            }
            Rule::ignore_shadow => {
                json!({"type":"RULE","kind":"EVASION","blockers":source,"ignoreShadow":true})
            }
            Rule::ignore_defender => {
                json!({"type":"RULE","kind":"ATTACK_AS_THOUGH","attackers":source,"ignore":"DEFENDER"})
            }
            Rule::goaded => {
                json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":source,"goaded":true})
            }
            Rule::must_be_blocked => {
                json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","attackers":source,"perAttacker":true})
            }
            Rule::must_block => json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":source}),
            Rule::capacity => {
                if clause.as_str().contains("any number") {
                    json!({"type":"RULE","kind":"BLOCK_CAPACITY","blockers":source,"max":"UNBOUNDED"})
                } else {
                    let additional = if let Some(n) = clause.clone().into_inner().next() {
                        quantity(n.as_str())?
                    } else {
                        quantity(clause.as_str().split_whitespace().nth(2)?)?
                    };
                    json!({"type":"RULE","kind":"BLOCK_CAPACITY","blockers":source,"additional":additional})
                }
            }
            Rule::limited_block => {
                let restriction = clause.into_inner().next()?;
                let both = restriction.as_rule() == Rule::both_block_directions;
                let effect = block_pair(restriction, &source)?;
                if both {
                    effects.push(json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":effect["blockers"],"blockers":source}));
                }
                effect
            }
            Rule::no_blocks => json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":source}),
            Rule::alone => {
                let side = clause.into_inner().next()?.as_rule();
                if side != Rule::block {
                    effects.push(json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":source,"notAlone":true}));
                }
                if side == Rule::attack {
                    continue;
                }
                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":source,"notAlone":true})
            }
            Rule::combat_payment => {
                let reference = source["ref"].as_str()?;
                let mut parts = clause.into_inner().peekable();
                let action = parts.next()?.as_rule();
                let counterpart =
                    if let Some(filter) = parts.next_if(|p| p.as_rule() == Rule::filtered_group) {
                        if action != Rule::block {
                            return None;
                        }
                        Some(selection::filter(filter.as_str(), false)?)
                    } else {
                        None
                    };
                let payer = parts.next()?;
                let mut price = json!({"type":"RULE"});
                if payer.as_rule() == Rule::combat_payer {
                    if payer.as_str() == "you pay" && reference != "SELF" {
                        return None;
                    }
                    let mana = parts.next()?.as_str();
                    if let Some(count) = parts.next() {
                        let n = mana
                            .strip_prefix('{')?
                            .strip_suffix('}')?
                            .parse::<u32>()
                            .ok()?;
                        if n == 0 {
                            return None;
                        }
                        let count = collection_for(count.as_str(), Some(reference))?;
                        price["genericAmount"] =
                            json!({"MATH":{"op":"MUL","lhs":{"LITERAL":n},"rhs":count}});
                    } else {
                        price["cost"] = fixed_mana_price(mana)?;
                    }
                } else {
                    if reference != "SELF"
                        || payer.as_str().contains('~')
                        || payer.as_str().contains("enchanted ")
                    {
                        return None;
                    }
                    let cost = super::activated::cost(payer)?;
                    if cost["count"].is_object() && !cost["count"]["LITERAL"].is_number() {
                        return None;
                    }
                    price["cost"] = json!([cost]);
                }
                if action != Rule::block {
                    let mut attack = price.clone();
                    attack["kind"] = json!("ATTACK_COST");
                    attack["attackers"] = source.clone();
                    effects.push(attack);
                }
                if action == Rule::attack {
                    continue;
                }
                price["kind"] = json!("BLOCK_COST");
                price["blockers"] = source.clone();
                if let Some(attackers) = counterpart {
                    price["attackers"] = attackers;
                }
                price
            }
            Rule::restriction_rule => {
                let attack_you = clause.as_str().starts_with("can't attack you");
                let luminaries = clause.as_str().ends_with(" or luminaries you control");
                let combat = clause.into_inner().next()?;
                let combat_rule = combat.as_rule();
                if combat_rule == Rule::no_crew {
                    effects.push(json!({"type":"RULE","kind":"PAYMENT_METHOD","players":{"players":"ALL_PLAYERS"},"method":"CREW","action":"FORBID","creatures":source}));
                    if combat.as_str() == "crew vehicles" {
                        continue;
                    }
                }
                if matches!(
                    combat_rule,
                    Rule::attack | Rule::both_combat | Rule::no_crew
                ) {
                    let mut restriction = json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":source,"rule":"CANT_ATTACK"});
                    if attack_you {
                        restriction["attackTarget"] = json!({"ref":"CONTROLLER"});
                        if luminaries {
                            restriction["includeControlledLuminaries"] = json!(true);
                        }
                    }
                    effects.push(restriction);
                }
                if combat_rule == Rule::attack {
                    continue;
                }
                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":source,"rule":"CANT_BLOCK"})
            }
            _ => return None,
        };
        effects.push(effect);
    }
    // CR 613.6. A group selected by an ability or keyword in layer six
    // retains those objects in layer seven even if the keyword changed.
    // The affected filter sees a single layer candidate. SHARES
    // requires an earlier board snapshot, available to COUNT only.
    if effects.iter().any(|e| e["type"] == "CHAR") && subject.contains(" that share") {
        return None;
    }
    if effects.iter().any(|e| e["type"] == "CHAR") && !layer_input(&source, false) {
        return None;
    }
    let first = effects.iter().filter_map(|e| e["layer"].as_str()).min();
    if let Some(layer @ ("4" | "5" | "6")) = first
        && (layer != "6" || !layer_input(&source, true))
    {
        let layer = layer.to_owned();
        for effect in &mut effects {
            if effect["layer"].as_str().is_some_and(|s| s > layer.as_str()) {
                effect["affected"] = json!({"sameAsLayer":layer});
            }
        }
    }
    Some(effects)
}

fn alone(reference: &str, state: &str) -> Option<Value> {
    // CR 506.5. Use the current combat state, not the recorded declaration.
    let pred = match state {
        "attacking alone" => "ATTACKING",
        "blocking alone" => "BLOCKING",
        _ => return None,
    };
    let subject = subject_guard(reference, json!({"pred":pred}))?;
    let one = trigger::compare(
        json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":pred}}),
        "one",
    )?;
    Some(json!({"op":"AND","conditions":[subject,one]}))
}

// CR 107.4, 508.1h, 509.1d. Hybrid and life components
// retain their independent choices. Unbound variables cannot be paid.
pub(super) fn fixed_mana_price(symbols: &str) -> Option<Value> {
    use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
    let text = symbols.to_ascii_uppercase();
    let mana = ManaCostDSL::parse(&text).ok()?;
    if mana
        .symbols()
        .iter()
        .any(|s| matches!(s, ManaSymbol::Variable(_)))
        || mana
            .symbols()
            .iter()
            .all(|s| matches!(s, ManaSymbol::Generic(0)))
    {
        return None;
    }
    Some(json!([{"cost":"PAY_MANA","mana":text}]))
}

// CR 508.1h, 509.1d. A mandatory price applies once to a chosen
// attacker or blocker. An unchosen creature incurs no obligation.
pub(super) fn declaration_price(pair: Pair<'_, Rule>, temporary: bool) -> Option<Value> {
    let mut parts = pair.into_inner();
    let payers = parts.next()?.as_str();
    let action = parts.next()?.as_str();
    let price = parts.next()?;
    let unit = parts.next()?.as_str();
    let block = action.starts_with("block");
    if unit != "of those creatures"
        && !matches!(
            (action, unit),
            ("attack", "attacking creature they control")
                | (
                    "block" | "block creatures you control",
                    "blocking creature they control"
                )
                | ("attack you", "creature they control that's attacking you")
                | (
                    "attack luminaries you control",
                    "creature they control that's attacking a luminary you control"
                )
        )
    {
        return None;
    }
    let mut tax = if block {
        json!({"type":"RULE","kind":"BLOCK_COST","per":"EACH_BLOCKER"})
    } else {
        json!({"type":"RULE","kind":"ATTACK_COST","per":"EACH_ATTACKER"})
    };
    if payers != "creatures" {
        tax[if block { "blockers" } else { "attackers" }] = selection::filter(payers, false)?;
    }
    match action {
        "attack" | "block" => (),
        "attack you" | "attack you or luminaries you control" => {
            tax["attackTarget"] = json!({"ref":"CONTROLLER"});
            if action != "attack you" {
                tax["includeControlledLuminaries"] = json!(true);
            }
        }
        "attack luminaries you control" => {
            tax["attackTarget"] = selection::filter("luminary you control", false)?;
        }
        "block creatures you control" => {
            tax["attackers"] = selection::filter("creature you control", false)?;
        }
        _ => return None,
    }
    if price.as_str() == "{x}" {
        tax["genericAmount"] = match parts.next() {
            None if temporary => json!("X"),
            Some(set) if !temporary => collection(set.as_str())?,
            _ => return None,
        };
    } else if price.as_rule() == Rule::number {
        let life = quantity(price.as_str()).filter(|n| *n > 0)?;
        tax["cost"] = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":life}}]);
    } else {
        tax["cost"] = fixed_mana_price(price.as_str())?;
    }
    parts.next().is_none().then_some(tax)
}

fn subject_guard(reference: &str, mut predicate: Value) -> Option<Value> {
    if reference == "SELF" {
        return Some(predicate);
    }
    if predicate["lhs"]["MEMORY"] == "source.counters" {
        predicate["lhs"]["MEMORY"] = json!("attachment.counters");
        return Some(predicate);
    }
    trigger::compare(
        json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"SAME_AS","ref":reference},predicate]}}),
        "one or more",
    )
}

// CR 601.2c, 601.2f. This tests an announced target, not the existence
// of any matching object in a zone. Only a reduction of this spell can
// use this form. The host checks the same filter on the final proposal.
pub(super) fn target_filter(pair: Pair<'_, Rule>) -> Option<Value> {
    let text = pair.as_str();
    if text.split_whitespace().any(|word| word == "x") {
        // The discount context has no binding for an announced X.
        return None;
    }
    let mut parts = pair.into_inner();
    let kind = parts.next()?;
    let name = kind.as_str();
    if kind.as_rule() == Rule::filtered_group {
        return selection::filter(name, false);
    }
    if text.ends_with(" spell") {
        return selection::spell_filter(name);
    }
    let mut selector = selection::typed_card(name)?;
    if let Some(test) = parts.next() {
        let predicate = selection::value_constraint(test.as_str())?;
        if !predicate["value"]["LITERAL"].is_number() {
            return None;
        }
        selector = json!({"op":"AND","conditions":[selector,predicate]});
    }
    selector["zones"] = json!(["GRAVEYARD"]);
    Some(selector)
}

// CR 611.3a, 613.6. A shared prefix governs the whole printed
// ability. Preserve the ordered effects under one generator and require
// both clauses to have identical scope and a complete parse.
pub(super) fn shared_gate(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<AbilityAST> {
    use pest::Parser;
    if !(text.starts_with("as long as ") || text.starts_with("during "))
        || text.contains('"')
        || text.matches(" and ").count() > 8
    {
        return None;
    }
    if let Some(rest) = text.strip_prefix("as long as it's your turn and ") {
        let (gate, body) = rest.split_once(", ")?;
        if gate
            .split(" or ")
            .skip(1)
            .any(|part| !part.starts_with("more ") && !part.starts_with("fewer "))
        {
            return None;
        }
        let AbilityAST::Static(mut combined) = semantic::compile(
            vocab,
            id,
            span,
            None,
            &format!("as long as {gate}, {body}"),
            printed,
        )?
        else {
            return None;
        };
        let turn = trigger::compare(json!({"MEMORY":"turn.controllerActive"}), "1")?;
        let previous = combined.base.condition.take()?;
        combined.base.condition =
            Some(serde_json::from_value(json!({"op":"AND","conditions":[turn,previous]})).ok()?);
        return Some(AbilityAST::Static(combined));
    }
    let prefix = semantic::Core::parse(Rule::gate, text)
        .ok()?
        .next()?
        .as_str();
    let body = text.strip_prefix(prefix)?.strip_suffix('.')?;
    if body.contains('.') {
        return None;
    }
    let mut splits = Vec::new();
    if body == "you and ~ have hexproof" {
        splits.push(("you have hexproof", "~ has hexproof"));
    }
    for (split, _) in body.match_indices(" and ") {
        splits.push((&body[..split], &body[split + 5..]));
    }
    for (left, right) in splits {
        let parse = |key: &str, body: &str| {
            semantic::compile(vocab, key, span, None, &format!("{prefix}{body}."), printed)
        };
        let Some(AbilityAST::Static(mut first)) = parse(id, left) else {
            continue;
        };
        if first.base.condition.is_none() || first.base.link_ids.is_some() {
            continue;
        }
        let Some(AbilityAST::Static(mut next)) = parse(&format!("{id}.next"), right) else {
            continue;
        };
        next.base.ability_id = id.to_owned();
        if next.base != first.base {
            continue;
        }
        first.effects.extend(next.effects);
        return serde_json::from_value(json!(AbilityAST::Static(first))).ok();
    }
    None
}

// CR 611.3a. A printed alternative replaces the entire bonus. Only
// split an unqualified adjustment whose recipient is stated explicitly,
// so no compound instruction can silently lose its guard or another grant.
pub(super) fn attachment_bonuses(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<Vec<AbilityAST>> {
    if text.contains('"') {
        return None;
    }
    let (first, rest) = text.strip_suffix('.')?.split_once(". ")?;
    let (subject, adjustment) = first.split_once(" gets ")?;
    if !matches!(subject, "equipped creature" | "enchanted creature") || adjustment.contains(' ') {
        return None;
    }
    let AbilityAST::Static(mut baseline) =
        semantic::compile(vocab, id, span, None, &format!("{first}."), printed)?
    else {
        return None;
    };
    if baseline.base.condition.is_some() {
        return None;
    }
    let mut bonuses = Vec::new();
    for clause in rest.split(". ") {
        let (guard, body) = if let Some(conditional) = clause
            .strip_prefix("as long as ")
            .or_else(|| clause.strip_prefix("if "))
        {
            let (guard, body) = conditional.split_once(", ")?;
            (guard, body.strip_prefix("it ")?)
        } else {
            let (body, guard) = clause.strip_prefix("it ")?.split_once(" as long as ")?;
            (guard, body)
        };
        let (replacement, change) = if let Some(other) = body.strip_suffix(" instead") {
            let offset = other.strip_prefix("gets ")?;
            if offset.contains(' ') || rest.contains(". ") {
                return None;
            }
            (true, other.to_owned())
        } else if let Some(offset) = body.strip_prefix("gets an additional ") {
            (false, format!("gets {offset}"))
        } else {
            (false, format!("has {}", body.strip_prefix("has ")?))
        };
        let line = format!("{subject} {change} as long as {guard}.");
        let AbilityAST::Static(bonus) = semantic::compile(
            vocab,
            &format!("{id}.bonus.{}", bonuses.len()),
            span,
            None,
            &line,
            printed,
        )?
        else {
            return None;
        };
        let condition = bonus.base.condition.as_ref()?;
        if replacement {
            baseline.base.condition = Some(fineprint_dsl::expr::PredicateAST::Not(Box::new(
                condition.clone(),
            )));
        }
        bonuses.push(AbilityAST::Static(bonus));
    }
    bonuses.insert(0, AbilityAST::Static(baseline));
    Some(bonuses)
}

// CR 611.3a. Both branches use the very same live test. Compile
// each full clause before emitting either ability, and retain the
// original attachment subject in the second clause.
pub(super) fn otherwise(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<Vec<AbilityAST>> {
    let (first, other) = text.strip_suffix('.')?.split_once(". otherwise, it ")?;
    if text.contains('"') || first.contains('.') || other.contains('.') {
        return None;
    }
    let second = if first.starts_with("as long as ") {
        // Repeat the prefix verbatim. "It" must denote the object
        // introduced by that prefix in both branches.
        let (prefix, body) = first.split_once(", ")?;
        body.strip_prefix("it ")?;
        format!("{prefix}, it {other}.")
    } else {
        let subject = [
            "enchanted creature",
            "enchanted permanent",
            "equipped creature",
            "equipped permanent",
            "~",
        ]
        .into_iter()
        .find(|s| {
            first
                .strip_prefix(s)
                .is_some_and(|tail| tail.starts_with(' '))
        })?;
        let gate = if let Some((_, guard)) = first.rsplit_once(" as long as ") {
            format!("as long as {guard}")
        } else if first.ends_with(" during your turn") {
            "during your turn".to_owned()
        } else {
            return None;
        };
        format!("{subject} {other} {gate}.")
    };
    let AbilityAST::Static(yes) =
        semantic::compile(vocab, id, span, None, &format!("{first}."), printed)?
    else {
        return None;
    };
    let AbilityAST::Static(mut no) = semantic::compile(
        vocab,
        &format!("{id}.otherwise"),
        span,
        None,
        &second,
        printed,
    )?
    else {
        return None;
    };
    if yes.base.condition != no.base.condition {
        return None;
    }
    no.base.condition = Some(fineprint_dsl::expr::PredicateAST::Not(Box::new(
        no.base.condition.take()?,
    )));
    Some(vec![AbilityAST::Static(yes), AbilityAST::Static(no)])
}

// CR 508.1g, 607.2h, 701.43d. Keep both abilities on one line.
// Only the linked payment can trigger its consequence. Parse the effect
// in a source-creature trigger context so targets are chosen on placement.
pub(super) fn exert_attack(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<Vec<AbilityAST>> {
    // A standalone optional payment has no link or reflexive trigger.
    if text == "you may exert ~ as it attacks." {
        return Some(vec![semantic::compile(
            vocab, id, span, None, text, printed,
        )?]);
    }
    let body = text.strip_prefix("you may exert ~ as it attacks. when you do, ")?;
    if body.contains("defending player") || body.contains("attacked player") {
        return None;
    }
    let link = format!("{id}.exert");
    let choice = serde_json::from_value(json!({
        "abilityId":id,"textSpan":span,"kind":"STATIC","linkIds":[link],
        "effects":[{"type":"RULE","kind":"ATTACK_COST","keyword":"EXERT","optional":true,
            "linkId":link,"attackers":{"ref":"SELF"},"players":{"ref":"CONTROLLER"}}]
    }))
    .ok()?;
    let consequence = semantic::compile(
        vocab,
        &format!("{id}.paid"),
        span,
        None,
        &format!("whenever ~ attacks, {body}"),
        printed,
    )?;
    let mut ability = serde_json::to_value(consequence).ok()?;
    let event = &mut ability["trigger"]["event"];
    if event["kind"] != "ATTACKS"
        || event["subject"]["ref"] != "SELF"
        || !event["filters"].is_null()
    {
        return None;
    }
    event["kind"] = json!("EXERTED");
    event["filters"] = json!({"paidCost":link});
    ability["linkIds"] = json!([link]);
    Some(vec![choice, serde_json::from_value(ability).ok()?])
}

pub(super) fn apply(
    pair: Pair<'_, Rule>,
    id: &str,
    envelope: &mut Value,
    printed: (Option<&str>, Option<&str>),
    vocab: &RulesVocabulary,
) -> Option<()> {
    let mut parts = pair.into_inner();
    let mut rule = parts.next()?;
    if super::clauses::is_static(rule.as_rule()) {
        return super::clauses::static_ability(&rule, id, envelope, vocab);
    }
    let gate = if rule.as_rule() == Rule::gate {
        let gate = rule;
        rule = parts.next()?;
        Some(gate)
    } else {
        parts.next()
    };
    if parts.next().is_some() {
        return None;
    }
    let announced = gate
        .as_ref()
        .is_some_and(|g| g.as_rule() == Rule::announced_payment);
    let (gate, target) = match gate {
        Some(_) if announced => (None, None),
        Some(g) if g.as_rule() == Rule::cost_target => (None, Some(target_filter(g)?)),
        other => (other, None),
    };
    let mut pronoun = None;
    let mut live_property = None;
    // CR 113.6b, 109.5. This zone clause selects the source's
    // residency. Additional predicates still read the live battlefield.
    let yard = gate
        .as_ref()
        .and_then(|g| g.clone().into_inner().next())
        .filter(|c| c.as_rule() == Rule::yard_gate);
    let from_graveyard = yard.is_some();
    if let Some(zone) = yard {
        if rule.as_rule() != Rule::continuous {
            return None;
        }
        envelope["functionsIn"] = json!(["GRAVEYARD"]);
        if let Some(test) = zone.into_inner().next() {
            envelope["condition"] = trigger::condition(test)?;
        }
    } else if let Some(gate) = gate {
        let prefix = gate.as_rule() == Rule::gate;
        let invert = gate.as_str().starts_with(" unless ");
        if invert
            && (rule.as_rule() != Rule::continuous
                || rule
                    .clone()
                    .into_inner()
                    .skip(1)
                    .any(|part| part.as_rule() != Rule::restriction_rule))
        {
            return None;
        }

        let cond = gate.into_inner().next()?;
        let unique = if rule.as_rule() == Rule::continuous
            && let Some(ty) = rule
                .clone()
                .into_inner()
                .next()?
                .as_str()
                .strip_prefix("that ")
        {
            if !prefix || cond.as_str().strip_prefix("you control exactly one ") != Some(ty) {
                return None;
            }
            true
        } else {
            false
        };
        if cond.as_str().contains(" had ") && !cond.as_str().starts_with("you had ") {
            return None;
        }
        let implicit = cond.as_rule() == Rule::recent_guard && cond.as_str().starts_with("it ")
            || matches!(cond.as_rule(), Rule::attached_guard | Rule::keyword_guard)
                && cond.as_str().starts_with("it")
            || cond.as_str().starts_with("it has ")
            || cond.as_rule() == Rule::equipment_guard && !cond.as_str().starts_with('~');
        let reference = if implicit {
            if prefix || rule.as_rule() != Rule::continuous {
                return None;
            }
            affected(rule.clone().into_inner().next()?.as_str())?["ref"]
                .as_str()?
                .to_owned()
        } else {
            String::from("SELF")
        };
        if prefix
            && (cond.as_str().starts_with("~ is ")
                || cond.as_str().starts_with("~ isn't ")
                || cond.as_str().starts_with("~ has ")
                || cond.as_str().ends_with(" exiled with ~")
                || cond.as_rule() == Rule::combat_source_stat
                || cond.as_rule() == Rule::recent_guard)
        {
            pronoun = Some(json!({"ref":"SELF"}));
        }
        envelope["condition"] = match cond.as_rule() {
            Rule::combat_source_stat => {
                if cond.as_str().starts_with("its ")
                    && (prefix
                        || rule.as_rule() != Rule::continuous
                        || rule.clone().into_inner().next()?.as_str() != "~")
                {
                    return None;
                }
                let cmp = if cond.as_str().ends_with(" or greater") {
                    "GE"
                } else {
                    "LE"
                };
                let mut p = cond.into_inner();
                let stat = p.next()?.as_str().to_ascii_uppercase();
                let n = quantity(p.next()?.as_str())?;
                json!({"pred":stat,"cmp":cmp,"value":{"LITERAL":n}})
            }
            Rule::any_counter_guard => {
                if reference != "SELF" {
                    return None;
                }
                json!({"pred":"HAS_DESIGNATION","kind":"HAS_COUNTERS"})
            }
            Rule::common_color => {
                // CR 105.1–2. A multicolored permanent contributes once
                // to each of its colors. Colorless is not a sixth color.
                let name = cond.into_inner().next()?.as_str();
                let colors = ["white", "blue", "black", "red", "green"];
                if !colors.contains(&name) {
                    return None;
                }
                let count = |color: &str| json!({"COUNT":{"zones":["BATTLEFIELD"],"pred":"HAS_COLOR","value":{"name":color}}});
                let comparisons=colors.into_iter().filter(|other|*other!=name).map(|other|
                    json!({"pred":"COMPARE","cmp":"GE","lhs":count(name),"rhs":count(other)})
                ).collect::<Vec<_>>();
                json!({"op":"AND","conditions":comparisons})
            }
            Rule::devotion_gate => {
                let cmp = if cond.as_str().ends_with(" or greater") {
                    "GE"
                } else {
                    "LT"
                };
                let mut parts = cond.into_inner();
                let value = stat_value(parts.next()?)?;
                let n = quantity(parts.next()?.as_str())?;
                json!({"pred":"COMPARE","cmp":cmp,"lhs":value,"rhs":{"LITERAL":n}})
            }
            Rule::hand_superiority => json!({
                "pred":"COMPARE","cmp":"GT","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"HAND_SIZE"}},
                "rhs":{"MEMORY":"opponent.maxHand"}
            }),
            Rule::cost_window => {
                let key = match cond.as_str() {
                    "during your end step" => "turn.controllerEnd",
                    "during your upkeep" => "turn.controllerUpkeep",
                    "during your draw step" => "turn.controllerDraw",
                    "during your combat phase" => "turn.controllerCombat",
                    "during your main phase" => "turn.controllerMain",
                    _ => return None,
                };
                trigger::compare(json!({"MEMORY":key}), "1")?
            }
            Rule::static_turn | Rule::static_during => trigger::compare(
                json!({"MEMORY":"turn.controllerActive"}),
                if matches!(
                    cond.as_str(),
                    "it isn't your turn" | "during turns other than yours"
                ) {
                    "0"
                } else {
                    "1"
                },
            )?,
            Rule::static_threshold => threshold(cond)?,
            // CR 601.2f, 601.2i. The current spell does not yet count.
            Rule::under_attack => {
                trigger::compare(json!({"MEMORY":"controller.attackedBy"}), "one or more")?
            }
            Rule::another_spell if rule.as_str().starts_with('~') => {
                trigger::compare(collection("spell you've cast this turn")?, "one or more")?
            }
            Rule::full_party => trigger::compare(json!({"MEMORY":"controller.partySize"}), "four")?,
            Rule::linked_guard => {
                let mut predicate = selection::filter(cond.into_inner().next()?.as_str(), false)?;
                predicate.as_object_mut()?.remove("zones")?;
                subject_guard("ATTACHED_TO", predicate)?
            }
            Rule::yard_presence => {
                let ty = cond.into_inner().next()?.as_str();
                let count = collection(&format!("{ty} cards in your graveyard"))?;
                trigger::compare(count, "one or more")?
            }
            Rule::split_control => {
                let mut terms = cond.into_inner();
                let another = selection::filter(terms.next()?.as_str(), true)?;
                let any = selection::filter(terms.next()?.as_str(), false)?;
                json!({"op":"OR","conditions":[{"pred":"CONTROLS","selector":another},{"pred":"CONTROLS","selector":any}]})
            }
            Rule::recent_guard => {
                let text = cond.as_str();
                let predicate = if text.ends_with(" attacked this turn") {
                    json!({"pred":"HAS_DESIGNATION","kind":"attackedThisTurn"})
                } else if text.ends_with(" wasn't cast") {
                    json!({"op":"NOT","condition":{"pred":"WAS_CAST"}})
                } else if text.ends_with(" was cast") {
                    json!({"pred":"WAS_CAST"})
                } else {
                    json!({"pred":"ENTERED_THIS_TURN"})
                };
                subject_guard(&reference, predicate)?
            }
            Rule::attached_control | Rule::attached_alone => {
                let source = affected(cond.clone().into_inner().next()?.as_str())?;
                if prefix {
                    pronoun = Some(source.clone());
                }
                let attached = source["ref"].as_str()?;
                if cond.as_rule() == Rule::attached_control {
                    let controller = if cond.as_str().starts_with("an opponent ") {
                        selection::controlled("EACH_OPPONENT")
                    } else if cond.as_str().starts_with("another player ") {
                        json!({"op":"NOT","condition":selection::controlled("CONTROLLER")})
                    } else {
                        selection::controlled("CONTROLLER")
                    };
                    subject_guard(attached, controller)?
                } else {
                    alone(attached, cond.as_str().split_once(" is ")?.1)?
                }
            }
            Rule::equipment_guard => {
                let state = cond.as_str().split_once(' ')?.1;
                let state = state.strip_prefix("is ").unwrap_or(state);
                let scope = if reference == "SELF" {
                    "source"
                } else {
                    "attachment"
                };
                let equipped = trigger::compare(
                    json!({"MEMORY":format!("{scope}.equipment")}),
                    "one or more",
                )?;
                let enchanted =
                    trigger::compare(json!({"MEMORY":format!("{scope}.auras")}), "one or more")?;
                match state {
                    "monstrous" | "renowned" | "suspected" => {
                        let kind = match state {
                            "monstrous" => "Monstrous",
                            "renowned" => "Renowned",
                            _ => "Suspected",
                        };
                        subject_guard(&reference, json!({"pred":"HAS_DESIGNATION","kind":kind}))?
                    }
                    "stickered" => subject_guard(
                        &reference,
                        json!({"pred":"HAS_DESIGNATION","kind":"STICKERED"}),
                    )?,
                    "modified" => trigger::compare(
                        json!({"MEMORY":format!("{scope}.modified")}),
                        "one or more",
                    )?,
                    "equipped" => equipped,
                    "enchanted" => enchanted,
                    "equipped or enchanted" | "enchanted or equipped" => {
                        json!({"op":"OR","conditions":[equipped,enchanted]})
                    }
                    "attacking alone" | "blocking alone" => alone(&reference, state)?,
                    "untapped" | "tapped" | "blocking" | "attacking" => {
                        subject_guard(&reference, json!({"pred":state.to_ascii_uppercase()}))?
                    }
                    _ => return None,
                }
            }
            Rule::keyword_guard => {
                let source = if implicit {
                    json!({"ref":reference})
                } else {
                    let noun = cond
                        .as_str()
                        .split_once(" has ")
                        .or_else(|| cond.as_str().split_once(" doesn't have "))?
                        .0;
                    affected(noun)?
                };
                if prefix {
                    pronoun = Some(source.clone());
                }
                let negative = cond.as_str().contains(" doesn't have ");
                let word = cond
                    .into_inner()
                    .find(|p| matches!(p.as_rule(), Rule::static_keyword | Rule::tested_keyword))?;
                let mut predicate = json!({"pred":"HAS_KEYWORD","keyword":keyword(word.as_str())});
                if negative {
                    predicate = json!({"op":"NOT","condition":predicate});
                }
                live_property = Some((source.clone(), predicate.clone(), true));
                subject_guard(source["ref"].as_str()?, predicate)?
            }
            Rule::attached_guard => {
                let negative = cond.as_str().contains(" isn't ");
                let source = if implicit {
                    json!({"ref":reference})
                } else {
                    affected(cond.as_str().split_once(" is")?.0)?
                };
                if prefix {
                    pronoun = Some(source.clone());
                }
                let mut clauses = Vec::new();
                for property in cond
                    .into_inner()
                    .filter(|p| p.as_rule() == Rule::attached_property)
                {
                    let part = property.into_inner().next()?;
                    let noun = if part.as_rule() == Rule::attached_state {
                        format!("{} permanent", part.as_str())
                    } else {
                        part.as_str().to_owned()
                    };
                    let mut predicate = selection::filter(&noun, false)?;
                    predicate.as_object_mut()?.remove("zones")?;
                    clauses.push(predicate);
                }
                let mut predicate = match clauses.len() {
                    0 => return None,
                    1 => clauses.pop()?,
                    _ => json!({"op":"OR","conditions":clauses}),
                };
                if negative {
                    // Negate the property within the attachment test. An unattached
                    // source has no matching object even for a negative property.
                    predicate = json!({"op":"NOT", "condition":predicate});
                }
                live_property = Some((source.clone(), predicate.clone(), false));
                subject_guard(source["ref"].as_str()?, predicate)?
            }
            _ => subject_guard(&reference, trigger::condition(cond)?)?,
        };
        // CR 611.3a. The single permanent can change without
        // the condition going false. Keep the exact live selector.
        if unique {
            let c = &envelope["condition"];
            if c["cmp"] != "EQ" || c["rhs"]["LITERAL"] != 1 {
                return None;
            }
            pronoun = Some(c["lhs"].get("COUNT")?.clone());
        }
        if invert {
            envelope["condition"] = json!({"op":"NOT","condition":envelope["condition"]});
        }
    }
    // CR 601.2i. Only spells already cast count at cost lock.
    if rule.as_rule() == Rule::cost_change
        && let Some(first) = rule.clone().into_inner().next()
        && first.as_rule() == Rule::ordered_spell
        && first.into_inner().next().is_none()
    {
        if !envelope["condition"].is_null() {
            return None;
        }
        let n = if rule.as_str().starts_with("the first ") {
            "0"
        } else {
            "1"
        };
        envelope["condition"] = trigger::compare(collection("spell you've cast this turn")?, n)?;
    }
    // CR 601.2f. Cost history becomes available after payment.
    // An own-cost gate cannot test whether this same cast was paid for.
    if rule.as_rule() == Rule::cost_change
        && rule.as_str().starts_with('~')
        && envelope["condition"]["lhs"]["MEMORY"]
            .as_str()
            .is_some_and(|key| key.starts_with("costPaid."))
    {
        return None;
    }
    if matches!(rule.as_rule(), Rule::no_counter | Rule::cost_change)
        && rule.as_str().starts_with('~')
    {
        envelope["functionsIn"] = json!(["STACK"]);
    }
    envelope["kind"] = json!("STATIC");
    let mut effects = match rule.as_rule() {
        Rule::linked_activations => {
            let text = rule.as_str();
            let subject = rule.into_inner().next()?.as_str();
            if matches!(subject, "it" | "that creature")
                || (text.ends_with(" with it") && subject != "~")
            {
                return None;
            }
            let cards = text
                .split_once("all activated abilities of all ")?
                .1
                .split_once("cards exiled with ")?
                .0;
            let link = format!("action.linked.exiled.{id}");
            envelope["linkIds"] = json!([link]);
            let mut grant = json!({"op":"GAIN_LINKED_ACTIVATIONS","linkId":link});
            if !cards.is_empty() {
                grant["cardType"] = json!(match cards.trim() {
                    "creature" => "Creature",
                    "artifact" => "Artifact",
                    "land" => "Land",
                    _ => return None,
                });
            }
            vec![
                json!({"type":"CHAR","layer":"6","affected":affected(subject)?,"modification":grant}),
            ]
        }
        Rule::grave_activations => {
            let donors = collection(rule.into_inner().next()?.as_str())?;
            let cards = donors.get("COUNT")?;
            vec![json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
               "modification":{"op":"GAIN_GRAVEYARD_ACTIVATIONS","cards":cards}})]
        }
        // CR 604.3a: unconditional self definitions of color and subtypes
        // work in all zones, unlike an ordinary static bonus.
        Rule::self_definition => {
            let colorless = rule.as_str() == "~ is colorless";
            let mut subtypes = Vec::new();
            for name in rule.into_inner() {
                if name.as_rule() == Rule::all_creature_types {
                    subtypes.extend(vocab.subtypes_of("Creature").map(str::to_owned));
                    continue;
                }
                let filter = selection::filter(name.as_str(), false)?;
                let kind = filter["value"]["name"].as_str()?;
                if filter["pred"] != "HAS_SUBTYPE" || !vocab.is_subtype_of("Creature", kind) {
                    return None;
                }
                subtypes.push(kind.to_string());
            }
            let (layer, modification) = if subtypes.is_empty() {
                (
                    "5",
                    if colorless {
                        json!({"op":"SET_COLORS","colors":[]})
                    } else {
                        json!({"op":"SET_COLORS","colors":["W","U","B","R","G"]})
                    },
                )
            } else {
                ("4", json!({"op":"ADD_TYPES","subtypes":subtypes}))
            };
            vec![
                json!({"type":"CHAR","layer":layer,"isCDA":true,"affected":{"ref":"SELF"},"modification":modification}),
            ]
        }
        Rule::definition => vec![formula(rule, printed)?],
        Rule::life_price => life_price(rule, id)?,
        Rule::activation_price => vec![activation_price(rule)?],
        Rule::suppress_triggers | Rule::extra_trigger => vec![trigger_change(rule)?],
        Rule::permission
            if rule
                .as_str()
                .starts_with("you may cast ~ as though it had flash") =>
        {
            let mut timing = json!({"type":"RULE","kind":"TIMING_PERMISSION",
                "action":"CAST","timing":"INSTANT","objects":{"ref":"SELF"},
                "player":{"ref":"CONTROLLER"}});
            envelope["functionsIn"] = json!(["STACK"]);
            let mut effects = Vec::new();
            if let Some(suffix) = rule.into_inner().nth(1) {
                match suffix.as_rule() {
                    Rule::flash_payment => {
                        use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
                        let text = suffix.into_inner().next()?.as_str().to_ascii_uppercase();
                        let cost = ManaCostDSL::parse(&text).ok()?;
                        if !cost.symbols().iter().all(|s| {
                            matches!(
                                s,
                                ManaSymbol::Generic(_)
                                    | ManaSymbol::Colored(_)
                                    | ManaSymbol::Snow
                                    | ManaSymbol::Colorless
                            )
                        }) {
                            return None;
                        }
                        let key = format!("ADDITIONAL.{id}");
                        timing["ifAdditional"] = json!(key);
                        effects.push(
                            json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":key,
                            "optional":true,"cost":[{"cost":"PAY_MANA","mana":text}]}),
                        );
                    }
                    Rule::flash_control => {
                        if !envelope["condition"].is_null() {
                            return None;
                        }
                        envelope["condition"] = trigger::condition(suffix)?;
                    }
                    Rule::flash_behold | Rule::flash_tap => {
                        // CR 601.2b, 601.3b. Reuse the exact optional
                        // payment on announcement and final timing checks.
                        let costs = if suffix.as_rule() == Rule::flash_behold {
                            vec![super::activated::cost(suffix.into_inner().next()?)?]
                        } else {
                            let objects = suffix
                                .as_str()
                                .strip_prefix(" by tapping ")?
                                .strip_suffix(" in addition to paying its other costs")?;
                            super::activated::keyword_payments(&format!("tap {objects}"))?
                        };
                        let key = format!("ADDITIONAL.{id}");
                        timing["ifAdditional"] = json!(key);
                        effects.push(json!({"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE",
                            "keyword":key,"optional":true,"cost":costs}));
                    }
                    Rule::cleanup_sacrifice => timing["sacrificeAtCleanup"] = json!(true),
                    _ => return None,
                }
            }
            effects.push(timing);
            effects
        }
        Rule::permission if rule.clone().into_inner().count() != 1 => return None,
        Rule::extra_target_cost => {
            use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
            let text = rule.into_inner().next()?.as_str().to_ascii_uppercase();
            let cost = ManaCostDSL::parse(&text).ok()?;
            if !cost.symbols().iter().all(|s| {
                matches!(
                    s,
                    ManaSymbol::Generic(_)
                        | ManaSymbol::Colored(_)
                        | ManaSymbol::Snow
                        | ManaSymbol::Colorless
                )
            }) {
                return None;
            }
            envelope["functionsIn"] = json!(["STACK"]);
            vec![
                json!({"type":"RULE","kind":"COST_INCREASE","objects":{"ref":"SELF"},"perTargetBeyondFirst":true,
                "cost":[{"cost":"PAY_MANA","mana":text}]}),
            ]
        }
        Rule::control_attachment => vec![
            json!({"type":"CHAR","layer":"2","affected":{"ref":"ENCHANTED"},
            "modification":{"op":"SET_SOURCE_CONTROLLER"}}),
        ],
        Rule::may_assign => vec![
            json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"MAY_AS_UNBLOCKED",
            "objects":{"ref":if rule.as_str().starts_with("you ") {"SELF"} else {"ENCHANTED"}}}),
        ],
        Rule::forbid_regeneration => {
            let subject = rule.into_inner().next()?;
            let objects = match subject.as_str() {
                "~" => json!({"ref":"SELF"}),
                "enchanted creature" | "enchanted permanent" => json!({"ref":"ENCHANTED"}),
                "equipped creature" => json!({"ref":"EQUIPPED"}),
                _ => selection::live_filter(subject.as_str(), false)?,
            };
            vec![
                json!({"type":"RULE","kind":"PROHIBITION","action":"REGENERATE","objects":objects}),
            ]
        }
        Rule::no_prevention => vec![prevent_limit(rule)?],
        Rule::no_get => {
            let (who, _) = rule.as_str().split_once(" can't get ")?;
            let mut stop = json!({"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS","players":player_scope(who)?});
            if let Some(kind) = rule.into_inner().next() {
                stop["counterKind"] = json!(kind.as_str());
            }
            vec![stop]
        }
        Rule::no_put_group => {
            let objects = selection::live_filter(rule.into_inner().next()?.as_str(), false)?;
            vec![
                json!({"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS","objects":objects}),
            ]
        }
        Rule::limited_cast => {
            let mut parts = rule.into_inner();
            let selector = zone_filter(parts.next()?)?;
            let mut grant = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
                "players":{"ref":"CONTROLLER"},"objects":selector,"onceOnYourTurn":true});
            match parts.next() {
                Some(part) if part.as_rule() == Rule::limited_free => {
                    grant["zone"] = json!("HAND");
                    grant["onlyMode"] = json!("WITHOUT_PAYING");
                    let mut grants = vec![grant.clone()];
                    if part.as_str().contains("top of your library") {
                        grant["zone"] = json!("LIBRARY");
                        grants.push(grant);
                    }
                    grants
                }
                Some(_) => {
                    grant["exileOnGraveyard"] = json!(true);
                    vec![grant]
                }
                None => vec![grant],
            }
        }
        Rule::zone_permit => {
            let own = rule.as_str().starts_with("you may cast ~ from ");
            let rules = permissions(rule)?;
            if own {
                envelope["functionsIn"] =
                    json!(rules.iter().map(|v| &v["zone"]).collect::<Vec<_>>());
            }
            rules
        }
        Rule::player_loss if rule.as_str().starts_with("you can't") => vec![
            json!({"type":"RULE","kind":"WIN_LOSE_RULE","action":"CANT_LOSE","players":{"ref":"CONTROLLER"}}),
            json!({"type":"RULE","kind":"WIN_LOSE_RULE","action":"CANT_WIN","players":{"ref":"EACH_OPPONENT"}}),
        ],
        Rule::player_loss => {
            let mut rules = vec![
                json!({"type":"RULE","kind":"WIN_LOSE_RULE","action":"IGNORE_NONPOSITIVE_LIFE","players":{"ref":"CONTROLLER"}}),
            ];
            if rule.as_str().contains("no maximum hand size") {
                rules.push(json!({"type":"RULE","kind":"MAX_HAND_SIZE","players":{"ref":"CONTROLLER"},"unlimited":true}));
            }
            rules
        }
        // CR 609.4, 702.14c. The named instance alone stops imposing
        // its restriction. A matching keyword must still exist on the attacker.
        Rule::ignore_landwalk
            if rule
                .as_str()
                .starts_with("creatures with landwalk abilities ") =>
        {
            vec![json!({"type":"RULE","kind":"EVASION","ignoreLandwalk":"ALL"})]
        }
        Rule::ignore_landwalk => {
            let (walk, repeated) = rule
                .as_str()
                .strip_prefix("creatures with ")?
                .split_once(" can be blocked as though they didn't have ")?;
            if walk != repeated {
                return None;
            }
            let name = walk.strip_suffix("walk")?;
            let land = vocab
                .subtype_groups
                .iter()
                .find(|g| g.group == "land")?
                .subtypes
                .iter()
                .find(|s| s.eq_ignore_ascii_case(name))?;
            vec![json!({"type":"RULE","kind":"EVASION","ignoreLandwalk":land})]
        }
        Rule::optional_exert => vec![json!({"type":"RULE","kind":"ATTACK_COST",
            "keyword":"EXERT","optional":true,"standalone":true,"attackers":{"ref":"SELF"},"players":{"ref":"CONTROLLER"}})],
        Rule::contribution_power => {
            let text = rule.as_str();
            let amount = quantity(rule.into_inner().next()?.as_str()).filter(|n| *n > 0)?;
            let creatures = if text.starts_with("~ ") {
                json!({"ref":"SELF"})
            } else {
                selection::filter("creatures you control", false)?
            };
            let mut rules = Vec::new();
            for (label, method) in [("crews vehicles", "CREW"), ("saddles mounts", "SADDLE")] {
                if text.contains(label) {
                    rules.push(json!({"type":"RULE","kind":"PAYMENT_METHOD","players":{"ref":"CONTROLLER"},"method":method,"action":"ADD_POWER","amount":amount,"creatures":creatures}));
                }
            }
            if text.contains("stations permanents") {
                rules.push(json!({"type":"RULE","kind":"STATION_SUBSTITUTE","players":{"ref":"CONTROLLER"},"action":"ADD_POWER","amount":amount,"creatures":creatures}));
            }
            rules
        }
        Rule::equip_timing => vec![json!({"type":"RULE","kind":"TIMING_PERMISSION",
            "action":"EQUIP","timing":"INSTANT","players":{"ref":"CONTROLLER"}})],
        Rule::activation_haste => vec![json!({"type":"RULE","kind":"TIMING_PERMISSION",
            "action":"ACTIVATION_HASTE","players":{"ref":"CONTROLLER"},
            "objects":selection::filter("creatures you control",false)?})],
        Rule::payment_grant => {
            let text = rule.as_str();
            let mut parts = rule.into_inner();
            let group = parts.next()?;
            if group.as_str() == "~" {
                return None;
            }
            let mut select = if group.as_rule() == Rule::leader_spells {
                json!({"zones":["STACK"],"pred":"HAS_DESIGNATION","kind":"LEADER"})
            } else {
                spells(group, false)?
            };
            let mut method = parts.next()?;
            if method.as_rule() == Rule::cost_value_filter {
                let test = method.into_inner().next()?;
                if test.as_str().split_whitespace().any(|t| t == "x") {
                    return None;
                }
                let quality = selection::value_constraint(test.as_str())?;
                let fields = select.as_object_mut()?;
                fields.remove("zones")?;
                select = if fields.is_empty() {
                    quality
                } else {
                    json!({"op":"AND","conditions":[select,quality]})
                };
                select["zones"] = json!(["STACK"]);
                method = parts.next()?;
            }
            let mut grant = if method.as_rule() == Rule::cast_trigger_keyword {
                let double = method.as_str().starts_with('"');
                let keyword = if double {
                    "CASCADE".to_owned()
                } else {
                    keyword(method.as_str())
                };
                let mut grant = json!({"type":"RULE","kind":"ZONE_RULE","players":{"ref":"CONTROLLER"},
                    "action":"GRANT_CAST_TRIGGER","keyword":keyword,"spells":select});
                if double {
                    grant["count"] = json!(2);
                }
                grant
            } else {
                json!({"type":"RULE","kind":"PAYMENT_METHOD","players":{"ref":"CONTROLLER"},
                    "action":"GRANT_SPELL_METHOD","method":method.as_str(),"spells":select})
            };
            for (origin, zone) in [
                ("from exile", "EXILE"),
                ("from your graveyard", "GRAVEYARD"),
                ("from your hand", "HAND"),
            ] {
                if text.contains(origin) {
                    grant["castOrigin"] = json!(zone);
                }
            }
            vec![grant]
        }
        Rule::reveal_zone => {
            let text = rule.as_str();
            let (who, zone) = if let Some(zone) = text.strip_prefix("play with ") {
                ("you", zone)
            } else {
                text.split_once(" play with ")?
            };
            let (action, zone) = if zone.starts_with("the top card") {
                ("REVEAL_TOP", "LIBRARY")
            } else {
                ("REVEAL_HAND", "HAND")
            };
            vec![
                json!({"type":"RULE","kind":"ZONE_RULE","action":action,"zone":zone,"players":player_scope(who)?}),
            ]
        }
        Rule::top_visibility => vec![
            json!({"type":"RULE","kind":"ZONE_RULE","action":"LOOK_AT_TOP","zone":"LIBRARY","players":{"ref":"CONTROLLER"}}),
        ],
        Rule::offboard_activation => vec![offboard_activation(rule)?],
        // CR 100.2a. Only the check of a deck reads this.
        Rule::deck_limit => {
            let most = match rule.into_inner().next() {
                Some(most) => super::clauses::number(most.as_str())?
                    .get("LITERAL")?
                    .clone(),
                None => json!("ANY"),
            };
            vec![
                json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_LIMIT",
                "max":most}),
            ]
        }
        Rule::linked_name => {
            let (who, _) = rule.as_str().split_once(" can't cast")?;
            let link = format!("action.linked.exiled.{id}");
            envelope["linkIds"] = json!([link]);
            vec![json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
                "players":player_scope(who)?,"objects":{"zones":["STACK"]},"ofLinkedName":link})]
        }
        Rule::named_rule => vec![named_rule(rule)?],
        Rule::cast_limit => cast_limit(rule, envelope)?,
        Rule::player_limit => vec![player_limit(rule)?],
        Rule::untap_limit => {
            let (who, _) = rule.as_str().split_once(" can't")?;
            if (who == "you") != rule.as_str().ends_with("your untap step") {
                return None;
            }
            let mut fields = rule.into_inner();
            let maximum = quantity(fields.next()?.as_str())?;
            let objects = selection::filter(fields.next()?.as_str(), false)?;
            vec![
                json!({"type":"RULE","kind":"UNTAP_RULE","players":player_scope(who)?,"objects":objects,"maximum":maximum}),
            ]
        }
        Rule::other_untap => {
            let objects = if let Some(group) = rule.into_inner().next() {
                selection::live_filter(&group.as_str().replace(" and ", " or "), false)?
            } else {
                json!({"ref":"SELF"})
            };
            vec![json!({"type":"RULE","kind":"UNTAP_RULE","objects":objects,
                "untaps":true,"during":"OTHER"})]
        }
        Rule::optional_untap => vec![
            json!({"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"SELF"},"optional":true}),
        ],
        Rule::shield_player => {
            let hex = rule.as_str().ends_with("hexproof");
            vec![
                json!({"type":"RULE","kind":"TARGETING_RULE","target_player":{"ref":"CONTROLLER"},
                "keyword":if hex {"HEXPROOF"} else {"SHROUD"},"sources":if hex {"OPPONENTS"} else {"ANY"}}),
            ]
        }
        Rule::relative_blocker => vec![block_pair(rule, &json!({"ref":"SELF"}))?],
        Rule::attack_limit | Rule::group_duty => {
            let text = rule.as_str();
            let mut effect = if rule.as_rule() == Rule::attack_limit {
                let maximum = quantity(rule.into_inner().next()?.as_str())?;
                json!({"type":"RULE","kind":"ATTACK_RESTRICTION","maxAttackers":maximum})
            } else {
                let players = if text.starts_with("each opponent") {
                    json!({"ref":"EACH_OPPONENT"})
                } else {
                    json!({"players":"ALL_PLAYERS"})
                };
                json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","players":players,"perDeclaration":true})
            };
            if text.contains("attack you") {
                effect["attackTarget"] = json!({"ref":"CONTROLLER"});
                if text.contains(" or ") {
                    effect["includeControlledLuminaries"] = json!(true);
                }
            }
            vec![effect]
        }
        Rule::attack_tax => vec![declaration_price(rule, false)?],
        Rule::all_block => {
            let mut parts = rule.into_inner();
            let blockers = parts.next()?.as_str();
            let subject = parts.next()?.as_str();
            let selector = affected(subject)?;
            if subject == "it" || !selector["ref"].is_string() {
                return None;
            }
            let mut requirement =
                json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","attackers":selector});
            if blockers != "creatures" {
                requirement["blockers"] = selection::filter(blockers, false)?;
            }
            vec![requirement]
        }
        Rule::disable => {
            let text = rule.as_str();
            let subject = rule.into_inner().next()?.as_str();
            if subject == "it" {
                return None;
            }
            vec![disable(text, &affected(subject)?)]
        }
        Rule::paired => {
            envelope["linkIds"] = json!(["PAIRED"]);
            envelope["condition"] = json!({"pred":"HAS_DESIGNATION","kind":"PAIRED"});
            let both = json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},
                {"pred":"SAME_AS","ref":"LINKED","linkId":"PAIRED"}]});
            let mut changes = Vec::new();
            for part in rule.into_inner() {
                match part.as_rule() {
                    Rule::grant => {
                        grants(part, id, &both, &envelope["textSpan"], vocab, &mut changes)?;
                    }
                    Rule::bonus => changes.push(bonus(part, &both)?),
                    _ => return None,
                }
            }
            changes
        }
        Rule::entry_color => {
            let text = rule.as_str();
            let noun = rule.into_inner().next()?.as_str();
            if noun == "it" {
                return None;
            }
            let selector = affected(noun)?;
            if let Some(color) = text
                .split_once(" has protection from ")
                .and_then(|(_, s)| s.strip_suffix(". this effect doesn't remove ~"))
                .filter(|s| *s != "the chosen color")
            {
                if selector["ref"] != "ENCHANTED" {
                    return None;
                }
                vec![
                    json!({"type":"CHAR","layer":"6","affected":selector,"modification":{"op":"AURA_PROTECTION","color":color}}),
                ]
            } else if text.ends_with(" is the chosen color") {
                vec![
                    json!({"type":"CHAR","layer":"5","affected":selector,"modification":{"op":"SET_COLORS","chosenColor":true}}),
                ]
            } else {
                let keep = text.ends_with("doesn't remove ~");
                if keep && selector["ref"] != "ENCHANTED" {
                    return None;
                }
                vec![
                    json!({"type":"CHAR","layer":"6","affected":selector,"modification":{"op":"PROTECTION_FROM_CHOSEN_COLOR","keepGrantingAura":keep}}),
                ]
            }
        }
        // CR 305.7, 607.2d. Without "in addition" a land keeps none of its other land types.
        Rule::chosen_type => {
            let adds = rule.as_str().contains(" in addition to ");
            let owner = rule.into_inner().next()?.as_str();
            let owner = owner
                .strip_suffix(" is")
                .or_else(|| owner.strip_suffix(" are"))?;
            if !adds && !owner.contains("land") && owner != "~" {
                return None;
            }
            let group = match owner {
                "~" | "enchanted land" | "enchanted creature" | "equipped creature" => {
                    affected(owner)?
                }
                _ => {
                    let noun = owner.strip_prefix("each ").or(owner.strip_prefix("all "));
                    selection::live_filter(noun.unwrap_or(owner), false)?
                }
            };
            let change = if adds {
                json!({"op":"ADD_TYPES","chosenSubtype":true})
            } else {
                json!({"op":"SET_TYPES","chosenLandType":true})
            };
            vec![json!({"type":"CHAR","layer":"4","affected":group,"modification":change})]
        }
        Rule::chosen_group => {
            let key = if rule.as_str().contains(" of the chosen color ") {
                "chosenColor"
            } else {
                "chosenType"
            };
            let mut group = changes(rule, None, id, &envelope["textSpan"], vocab)?;
            for effect in &mut group {
                if effect["affected"]["ref"].is_string() || effect["type"] != "CHAR" {
                    return None;
                }
                effect["modification"]["ofChoice"] = json!(key);
            }
            group
        }
        Rule::continuous => changes(rule, pronoun, id, &envelope["textSpan"], vocab)?,
        Rule::cost_change if rule.as_str().ends_with(" and can't be countered") => {
            if !rule.as_str().contains(" you cast ")
                || rule.as_str().contains(" you cast from ")
                || rule.as_str().contains(" of the chosen type ")
                || rule.as_str().contains(" that target ")
                || target.is_some()
                || announced
            {
                return None;
            }
            let payment = modification(rule)?;
            let prohibit = json!({"type":"RULE","kind":"PROHIBITION","action":"COUNTER","objects":payment["objects"]});
            vec![payment, prohibit]
        }
        _ => vec![modification(rule)?],
    };
    if target.is_some() || announced {
        let effect = effects.first_mut()?;
        if !(effect["kind"] == "COST_REDUCTION"
            || (target.is_some() && effect["kind"] == "COST_INCREASE"))
            || effect["objects"]["ref"] != "SELF"
            || !(effect["genericAmount"]["LITERAL"].is_number()
                || effect["cost"][0]["mana"].is_string())
        {
            return None;
        }
        if let Some(selector) = target {
            effect["ifTargetMatches"] = selector;
        } else {
            effect["ifAdditional"] = json!("BARGAIN");
        }
    }
    if from_graveyard
        && effects.iter().any(|e| {
            e["type"] != "CHAR"
                || !matches!(e["layer"].as_str(), Some("6" | "7c"))
                || e["affected"]["zones"] != json!(["BATTLEFIELD"])
        })
    {
        return None;
    }
    // CR 613.6, 613.8. Read an attached object's type or keyword
    // during the first affected layer. A preliminary board could
    // include the very type being set. Preserve the identity anchor
    // for subsequent layers and let dependency ordering choose when
    // this selector sees another effect's change.
    if let Some((source, predicate, keyword_test)) = live_property
        && let Some(first) = effects.iter().filter_map(|e| e["layer"].as_str()).min()
        && (keyword_test || matches!(first, "4" | "5"))
    {
        if keyword_test && matches!(first, "4" | "5") {
            return None;
        }
        let first = first.to_owned();
        let reference = source["ref"].as_str()?;
        let selector = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
            {"pred":"SAME_AS","ref":reference},predicate]});
        for effect in &mut effects {
            if effect["type"] != "CHAR" {
                return None;
            }
            if effect["affected"] == source {
                effect["affected"] = if effect["layer"] == first {
                    selector.clone()
                } else {
                    json!({"sameAsLayer":first})
                };
            } else if effect["affected"]["sameAsLayer"] != first {
                return None;
            }
        }
        envelope.as_object_mut()?.remove("condition");
    }
    if effects.iter().any(|e| e["type"] == "CHAR") && !layer_input(&envelope["condition"], true) {
        return None;
    }
    if !envelope["condition"].is_null()
        && effects
            .iter()
            .any(|e| e["layer"] == "4" || e["layer"] == "5")
    {
        // CR 613.1d-e. Admit only facts determined before these layers.
        let condition = &envelope["condition"];
        let lhs = &condition["lhs"];
        let early = matches!(
            condition["pred"].as_str(),
            Some("UNTAPPED" | "TAPPED" | "HAS_COUNTER" | "ATTACKING" | "BLOCKING")
        ) || (condition["rhs"]["LITERAL"].is_number()
            && (lhs.get("PLAYER_ATTR").is_some()
                || lhs["MEMORY"] == "turn.controllerActive"
                || (lhs["COUNT"]["zones"] == json!(["GRAVEYARD"])
                    && lhs["COUNT"]["pred"] == "OWNED_BY")));
        if !early {
            return None;
        }
    }
    envelope["effects"] = Value::Array(effects);
    Some(())
}

// CR 702.95, 607.4. A pairing can also be made by another permanent.
// Link printed soulbond to its consumers only when the face has both.
pub(super) fn bind_soulbond(lines: &mut [super::ParsedAbility]) {
    if !lines.iter().flat_map(|l| &l.ast).any(|a| matches!(a,
        AbilityAST::Static(s) if s.base.link_ids.as_ref().is_some_and(|ids| ids.iter().any(|id| id == "PAIRED"))))
    {
        return;
    }
    for a in lines.iter_mut().flat_map(|l| &mut l.ast) {
        if let AbilityAST::Keyword(k) = a
            && k.keyword == "SOULBOND"
        {
            let ids = k.base.link_ids.get_or_insert_with(Vec::new);
            if !ids.iter().any(|id| id == "PAIRED") {
                ids.push("PAIRED".into());
            }
        }
    }
}

// CR 607.1. A reference to a choice names a unique entry ability on this face.
pub(super) fn stores_choice(lines: &[super::ParsedAbility], key: &str) -> bool {
    use fineprint_dsl::ability::{AbilityAST, ReplacementOp};
    use fineprint_dsl::effect::Instruction;
    lines.iter().flat_map(|line|&line.ast).filter(|ability|{
        matches!(ability,AbilityAST::Replacement(a) if a.replace_with.iter().any(|op|matches!(op,ReplacementOp::Choose{store,..} if store==key)))
            // CR 607.2d. An entry trigger can make the choice as well.
            || matches!(ability,AbilityAST::Triggered(a) if matches!(a.effect.as_slice(),[Instruction::NativeEffect(n)]
                if n.id == "native.choice.store" && n.params.get("store").is_some_and(|s| s == key)))
            // CR 601.2b. So can a rule for the spell as it is cast.
            || key=="chosenType" && chooses_type_at_cast(ability)
    }).count()==1
}

/// CR 601.2b. Whether a rule has a creature type chosen as the spell is cast.
pub(super) fn chooses_type_at_cast(ability: &fineprint_dsl::ability::AbilityAST) -> bool {
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    matches!(ability, AbilityAST::Static(a) if a.effects.iter().any(|e| {
        matches!(e, StaticEffect::Rule(r)
            if r.params.get("action").is_some_and(|v| v == "CHOOSE_AT_CAST")
                && r.params.get("choose").is_some_and(|v| v == "CREATURE_TYPE"))
    }))
}

pub(super) fn orphan(line: &super::ParsedAbility, color: bool, ty: bool, name: bool) -> bool {
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    if line.ast.iter().any(|a| {
        use fineprint_dsl::ability::{FilterValue, Trigger};
        let filters = match a {
            AbilityAST::Triggered(t) => {
                let Trigger::Event(m) = &t.trigger else {
                    return false;
                };
                &m.filters
            }
            AbilityAST::Replacement(r) => &r.matcher.filters,
            _ => return false,
        };
        matches!(filters.as_ref().and_then(|f|f.get("ofChoice")), Some(FilterValue::Name(key))
            if (!ty && key=="chosenType") || (!color && key=="chosenColor") || (!name && key=="chosenName"))
    }) {
        return true;
    }
    if !ty && super::activated::needs_stored_type(line) {
        return true;
    }
    line.ast.iter().any(|a| {
        let AbilityAST::Static(s) = a else {
            return false;
        };
        s.effects.iter().any(|e| {
            let params = match e {
                StaticEffect::Char(c)
                    if !color && c.modification.op == "PROTECTION_FROM_CHOSEN_COLOR" =>
                {
                    return true;
                }
                StaticEffect::Char(c) => &c.modification.params,
                StaticEffect::Rule(r) => &r.params,
                _ => return false,
            };
            (!name && params.get("ofChoice").and_then(Value::as_str) == Some("chosenName"))
                || (!ty
                    && (params.contains_key("chosenSubtype")
                        || params.get("ofChoice").and_then(Value::as_str) == Some("chosenType")))
                || (!color
                    && (params.contains_key("chosenColor")
                        || params.get("ofChoice").and_then(Value::as_str) == Some("chosenColor")))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{grammar::Grammar, import::normalize::normalize_card, tokenize::TokenizerConfig};

    fn record(line: &str, p: &str, t: &str) -> crate::import::normalize::NormalizedCardRecord {
        normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000234",
            "layout":"normal","type_line":"Creature","name":"Synthetic Prism",
            "mana_cost":"{3}","power":p,"toughness":t,"oracle_text":line
        }))
        .unwrap()
    }

    fn parse(line: &str, p: &str, t: &str) -> Option<Value> {
        let input = record(line, p, t);
        let parsed = Grammar::new(
            RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&input);
        if !parsed.fully_parsed() {
            return None;
        }
        Some(json!(parsed.abilities[0][0].ast.first()?))
    }

    #[test]
    fn req_ing_006_grant_lists_keep_independent_listener_and_actor_bindings() {
        let text = r#"Enchanted creature has flying and has "When this creature enters or leaves the battlefield, draw a card," and is a Knight in addition to its other types."#;
        let card = parse(text, "1", "2").expect(text);
        let effects = card["effects"].as_array().unwrap();
        assert_eq!(effects.len(), 4);
        let grant = |i: usize| &effects[i]["modification"]["ability"];
        assert_eq!(grant(0)["keyword"], "FLYING");
        assert_eq!(grant(1)["trigger"]["event"]["kind"], "ENTERS");
        assert_eq!(grant(2)["trigger"]["event"]["kind"], "LEAVES_BATTLEFIELD");
        assert_ne!(grant(1)["abilityId"], grant(2)["abilityId"]);
        assert_eq!(effects[3]["layer"], "4");
        let text = r#"Equipped creature has "Whenever this creature attacks a player, if no opponent has more life than that player, draw a card.""#;
        let card = parse(text, "1", "2").expect(text);
        let trigger = &card["effects"][0]["modification"]["ability"];
        assert_eq!(
            trigger["trigger"]["event"]["bind"]["defender"],
            "$eventPlayer"
        );
        assert_eq!(trigger["interveningIf"]["cmp"], "GE");
        assert_eq!(
            trigger["interveningIf"]["lhs"]["PLAYER_ATTR"]["var"],
            "$eventPlayer"
        );
        assert_eq!(
            trigger["interveningIf"]["rhs"]["MEMORY"],
            "opponent.maxLife"
        );
        for bad in [
            r#"Equipped creature has "When this creature enters, draw a card,""#,
            r#"Enchanted creature has "When this creature enters or leaves the battlefield, draw a card. This ability triggers only once each turn.""#,
            r#"Equipped creature has "Whenever this creature attacks, if no opponent has more life than that player, draw a card.""#,
        ] {
            assert!(parse(bad, "1", "2").is_none(), "{bad}");
        }
    }

    #[test]
    fn req_ing_006_detach_distinguishes_grant_and_printed_source() {
        let direct = parse("Unattach Synthetic Prism: Draw a card.", "1", "2").unwrap();
        assert_eq!(
            direct["cost"],
            json!([{"cost":"DETACH","object":{"ref":"SELF"}}])
        );
        let line = r#"Equipped creature has "{T}, Unattach Synthetic Prism: Tap target creature.""#;
        let granted = parse(line, "1", "2").expect(line);
        let ability = &granted["effects"][0]["modification"]["ability"];
        assert_eq!(
            ability["cost"],
            json!([{"cost":"TAP_SOURCE"},{"cost":"DETACH","object":{"ref":"GRANT_SOURCE"}}])
        );
        assert_eq!(ability["targets"].as_array().unwrap().len(), 1);
        for bad in [
            "Unattach equipped creature: Draw a card.",
            "Unattach an Equipment: Draw a card.",
            "Unattach ^: Draw a card.",
            "Unattach Synthetic Prism from another creature: Draw a card.",
        ] {
            assert!(parse(bad, "1", "2").is_none(), "{bad}");
        }
    }

    #[test]
    fn req_ing_006_attachment_name_and_recipient_are_distinct() {
        let grant = |line: &str| {
            parse(line, "1", "2").map(|a| a["effects"][0]["modification"]["ability"].clone())
        };
        let line = r#"Equipped creature has "{T}, Sacrifice Synthetic Prism: Synthetic Prism deals 3 damage to any target.""#;
        let a = grant(line).expect(line);
        assert_eq!(a["cost"][0]["cost"], "TAP_SOURCE");
        assert_eq!(a["cost"][1]["selector"]["ref"], "GRANT_SOURCE");
        assert_eq!(a["effect"][0]["source"]["ref"], "GRANT_SOURCE");
        let line = r#"Equipped creature has "{T}, Sacrifice Synthetic Prism: This creature deals 1 damage to any target.""#;
        let a = grant(line).expect(line);
        assert_eq!(a["effect"][0]["source"]["ref"], "SELF");
        let line = r#"Enchanted creature has "{T}: Tap target creature. Return Synthetic Prism to its owner's hand.""#;
        let a = grant(line).expect(line);
        assert_eq!(a["effect"][1]["objects"]["ref"], "GRANT_SOURCE");
        for line in [
            r#"Equipped creature has "{T}: Return ^ to its owner's hand.""#,
            r#"Equipped creature has "{T}: Sacrifice Synthetic Prism unless the sky changes.""#,
            r#"Creatures you control have "{T}: Return Synthetic Prism to its owner's hand.""#,
        ] {
            assert!(grant(line).is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_006_zone_families_preserve_boundaries_and_ownership() {
        for (phrase, key) in [
            ("card with cycling in your graveyard", "CYCLING"),
            ("creature card with flying in your graveyard", "FLYING"),
            ("card in your opponents' hands", "EACH_OPPONENT"),
            ("artifact and/or enchantment card in your graveyard", "OR"),
        ] {
            let text = format!("Synthetic Prism gets +1/+0 for each {phrase}.");
            let body = parse(&text, "1", "2").unwrap_or_else(|| panic!("{text}"));
            let power = &body["effects"][0]["modification"]["power"];
            assert!(power.to_string().contains(key), "{text}: {power}");
            assert_eq!(power.to_string().matches("COUNT").count(), 1);
        }
        for (guard, key) in [
            ("any player controls a red permanent", "HAS_COLOR"),
            ("an opponent owns a card in exile", "EACH_OPPONENT"),
            ("an opponent owns an artifact card in exile", "FACE_UP"),
            (
                "there are two or more artifact and/or enchantment cards in your graveyard",
                "OR",
            ),
        ] {
            let text = format!("Synthetic Prism gets +1/+0 as long as {guard}.");
            let card = parse(&text, "1", "2").unwrap_or_else(|| panic!("{text}"));
            assert!(
                card["condition"].to_string().contains(key),
                "{text}: {card}"
            );
        }
        for line in [
            "Synthetic Prism gets +1/+0 for each card with invisiblexyz in your graveyard.",
            "Synthetic Prism gets +1/+0 as long as any player controls two artifacts.",
            "Synthetic Prism gets +1/+0 as long as an opponent owns two cards in exile.",
        ] {
            assert!(parse(line, "1", "2").is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_006_exile_counts_distinguish_type_from_ownership() {
        let all = parse("Synthetic Prism's power is equal to the number of cards you own in exile and its toughness is equal to that number plus 1.", "*", "1+*").unwrap();
        let stats = &all["effects"][0]["modification"];
        assert_eq!(stats["power"]["COUNT"]["pred"], "OWNED_BY");
        assert_eq!(stats["toughness"]["MATH"]["rhs"], stats["power"]);
        let typed = parse("Synthetic Prism's power is equal to the total number of instant and sorcery cards you own in exile and in your graveyard.","*","3").unwrap();
        let sum = &typed["effects"][0]["modification"]["power"]["MATH"];
        assert_eq!(sum["op"], "ADD");
        for (slot, zone) in [("lhs", "EXILE"), ("rhs", "GRAVEYARD")] {
            let selection = &sum[slot]["COUNT"];
            assert_eq!(selection["zones"], json!([zone]));
            let text = selection.to_string();
            assert!(
                text.contains("Instant") && text.contains("Sorcery") && text.contains("OWNED_BY")
            );
            assert_eq!(text.contains("FACE_UP"), zone == "EXILE");
        }
        assert!(parse("Synthetic Prism's power is equal to the number of cards you own in exile and in their library.","*","3").is_none());
    }

    /// REQ-ING-006, REQ-LAYER-005. CR 611.3a, 702.29, 702.84, 702.97.
    #[test]
    fn req_ing_006_offboard_activations_bind_zone_and_cost() {
        for text in [
            "Elf cards in your hand have warp {2}{B}.",
            "Each artifact card in your hand has warp {2}{B}.",
        ] {
            let out = parse(text, "2", "3").unwrap_or_else(|| panic!("{text}"));
            let grant = &out["effects"][0];
            assert_eq!(grant["affected"]["zones"][0], "HAND");
            assert_eq!(grant["modification"]["keyword"], "WARP");
        }
        for (line, zone, keyword) in [
            (
                "Each land card in your hand has cycling {2}{B}.",
                "HAND",
                "CYCLING",
            ),
            (
                "Each historic card in your hand has cycling {2}{B}.",
                "HAND",
                "CYCLING",
            ),
            (
                "Each artifact card in your graveyard has unearth {2}{B}.",
                "GRAVEYARD",
                "UNEARTH",
            ),
            (
                "Each creature card in your graveyard that's a Frog, Elf, and/or Bear has unearth {2}{B}.",
                "GRAVEYARD",
                "UNEARTH",
            ),
        ] {
            let out = parse(line, "2", "3").unwrap_or_else(|| panic!("{line}"));
            let part = &out["effects"][0];
            assert_eq!(part["affected"]["zones"][0], zone);
            assert_eq!(part["affected"]["conditions"][0]["pred"], "OWNED_BY");
            assert_eq!(part["modification"]["keyword"], keyword);
            assert_eq!(part["modification"]["params"]["cost"]["mana"], "{2}{B}");
        }
        let own=parse("Each creature card in your graveyard has scavenge. The scavenge cost is equal to its mana cost.","1","2").unwrap();
        assert_eq!(
            own["effects"][0]["modification"]["op"],
            "GRANT_SCAVENGE_AT_MANA_COST"
        );
        for bad in [
            "Each creature card in your hand has unearth {2}.",
            "Elf cards in your graveyard have warp {2}.",
            "Elf cards in your hand have warp {2} if you control a land.",
            "Each creature card in your graveyard has scavenge.",
            "Each unknownxyz card in your hand has cycling {2}.",
            "Each creature card in your graveyard has scavenge. The scavenge cost is equal to its mana cost plus {1}.",
        ] {
            assert!(parse(bad, "1", "2").is_none(), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-EVENT-001. CR 607.2d, 615.1a.
    #[test]
    fn req_ing_006_chosen_prevention_needs_one_matching_provider() {
        for (choice, filter) in [
            ("a color", "of the chosen color"),
            ("a card name", "with the chosen name"),
        ] {
            let rule =
                format!("Prevent all damage that would be dealt to you by sources {filter}.");
            let anchor = format!("As Synthetic Prism enters, choose {choice}.");
            assert!(parse(&rule, "1", "1").is_none());
            assert!(parse(&format!("{anchor}\n{rule}"), "1", "1").is_some());
            assert!(parse(&format!("{anchor}\n{anchor}\n{rule}"), "1", "1").is_none());
        }
        let shield = parse(
            "Prevent all damage that green sources and blue sources would deal this turn.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(shield["effect"][0]["source"]["op"], "OR");
        let players = parse(
            "Prevent all damage that creatures would deal to players this turn.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(players["effect"][0]["recipients"]["players"], "ALL_PLAYERS");
        assert_eq!(players["effect"][0]["liveGroups"], true);
    }

    /// REQ-ING-006, REQ-EVENT-001. CR 615.1a, 509.1.
    #[test]
    fn req_ing_006_standing_prevention_handles_source_and_recipient_roles() {
        let check = |line: &str| parse(line, "2", "2").unwrap_or_else(|| panic!("{line}"));
        let combined = check(
            "Prevent all noncombat damage that would be dealt to you and other permanents you control.",
        );
        assert_eq!(combined["match"]["affected"]["op"], "OR");
        assert_eq!(combined["match"]["filters"]["combat"], false);
        assert!(combined["match"]["affected"].to_string().contains("SELF"));
        let gated = check("During your turn, prevent all damage that would be dealt to you.");
        assert_eq!(gated["condition"]["lhs"]["MEMORY"], "turn.controllerActive");
        let by = check("Prevent all damage that Synthetic Prism would deal to red creatures.");
        assert_eq!(by["match"]["filters"]["source"]["ref"], "SELF");
        for (tail, role) in [
            ("blocking it", "BLOCKS"),
            ("it's blocking", "BLOCKED_BY"),
            ("blocked by it", "BLOCKED_BY"),
        ] {
            let line = format!(
                "Prevent all combat damage that would be dealt to Synthetic Prism by creatures {tail}."
            );
            let value = check(&line);
            let filters = &value["match"]["filters"];
            assert_eq!(filters["sourceZone"], "BATTLEFIELD");
            assert_eq!(
                filters["source"]["conditions"][1],
                json!({"pred":role,"ref":"SELF"})
            );
        }
        assert!(
            parse(
                "Prevent all combat damage that would be dealt to you by creatures blocking it.",
                "1",
                "1"
            )
            .is_none()
        );
    }

    /// REQ-ING-006, REQ-LAYER-003. CR 611.3a, 613.6.
    #[test]
    fn req_ing_006_shared_gate_keeps_distinct_recipients() {
        for subject in ["a Forest", "four or more Mountains", "an Army"] {
            let text = format!(
                "As long as it's your turn and you control {subject}, Synthetic Prism has flying."
            );
            let ability = parse(&text, "1", "1").unwrap_or_else(|| panic!("{text}"));
            assert_eq!(ability["condition"]["op"], "AND");
        }
        for text in [
            "As long as you control a creature, Synthetic Prism gets +2/+2 and creatures you control have vigilance.",
            "During your turn, you and Synthetic Prism have hexproof.",
            "During your turn, creatures you control have flying and artifacts you control have hexproof.",
        ] {
            let ability = parse(text, "1", "1").unwrap_or_else(|| panic!("{text}"));
            assert_eq!(ability["effects"].as_array().unwrap().len(), 2);
            assert!(ability.get("condition").is_some());
        }
        let union=parse("As long as you control two or more lands, Synthetic Prism and creatures you control get +2/+2.","1","1").unwrap();
        assert_eq!(union["effects"][0]["affected"]["op"], "OR");
        assert_eq!(union["effects"].as_array().unwrap().len(), 1);
        let both = parse(
            "As long as it's your turn and you control a creature, Synthetic Prism has flying.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(both["condition"]["op"], "AND");
        assert!(parse("During your turn, Synthetic Prism has flying and goblins you control have unknown magic.","1","1").is_none());
    }

    /// REQ-ING-006, REQ-LAYER-005. CR 123.4, 613.1f.
    #[test]
    fn req_ing_006_stickered_and_ranked_grants() {
        let text =
            "Synthetic Prism has firebending 2 as long as there's a Lesson card in your graveyard.";
        let grant = parse(text, "1", "1").unwrap_or_else(|| panic!("{text}"));
        let ability = &grant["effects"][0]["modification"]["ability"];
        assert_eq!(ability["keyword"], "FIREBENDING");
        assert_eq!(ability["params"]["n"], 2);
        assert!(
            grant["condition"]
                .to_string()
                .to_lowercase()
                .contains("lesson")
        );
        for text in [
            "Synthetic Prism has haste as long as you control a stickered permanent.",
            "Synthetic Prism has haste as long as it's stickered.",
            "Stickered creatures you control have haste.",
        ] {
            let grant = parse(text, "1", "1").unwrap_or_else(|| panic!("{text}"));
            assert!(grant.to_string().contains("STICKERED"));
        }
        for text in [
            "Synthetic Prism has firebending two.",
            "Synthetic Prism has flying as long as there's a nonsenseword card in your graveyard.",
            "Until stickered, Synthetic Prism has flying.",
        ] {
            assert!(parse(text, "1", "1").is_none(), "{text}");
        }
    }

    /// REQ-ING-006, REQ-EVENT-002. CR 103.6b, 603.7b.
    #[test]
    fn req_ing_006_opening_reveal_preserves_controller_and_first_event() {
        let start = "You may reveal Synthetic Prism from your opening hand. If you do,";
        for (clause, when) in [
            (
                "at the beginning of the first upkeep, you gain 4 life.",
                "UPKEEP",
            ),
            (
                "at the beginning of the first upkeep, your life total becomes 24.",
                "UPKEEP",
            ),
            (
                "at the beginning of the first upkeep, each opponent mills six cards.",
                "UPKEEP",
            ),
            (
                "at the beginning of your first main phase of the game, add {R}.",
                "PRECOMBAT_MAIN",
            ),
            ("scry 2 at the beginning of your first upkeep.", "UPKEEP"),
        ] {
            let line = format!("{start} {clause}");
            let marker = parse(&line, "1", "1").unwrap_or_else(|| panic!("{line}"));
            assert_eq!(marker["keyword"], "REVEAL_FROM_OPENING_HAND");
            let pending = &marker["params"]["delayed"];
            assert_eq!(pending["trigger"]["step"], when);
            let actor = if clause.contains("the first upkeep") {
                json!({"players":"ALL_PLAYERS"})
            } else {
                json!({"ref":"CONTROLLER"})
            };
            assert_eq!(pending["trigger"]["whose"], actor);
            assert!(!pending["effect"].as_array().unwrap().is_empty(), "{line}");
        }
        for clause in [
            "at the beginning of your upkeep, draw a card.",
            "at the beginning of the first upkeep, draw a card and make soup.",
            "draw a card at the beginning of each upkeep.",
        ] {
            assert!(parse(&format!("{start} {clause}"), "1", "1").is_none());
        }
    }

    /// REQ-ING-006, REQ-LAYER-003. CR 601.3. The grant has its
    /// own limit. A restriction or cost cannot be silently dropped.
    #[test]
    fn req_ing_006_limited_cast_keeps_quality_and_exile() {
        for condition in [
            "creature spell",
            "Zombie creature spell",
            "Aura or Equipment spell",
            "permanent spell with mana value 2 or less",
            "instant or sorcery spell",
        ] {
            let suffix = if condition == "instant or sorcery spell" {
                " If a spell cast this way would be put into your graveyard, exile it instead."
            } else {
                ""
            };
            let line = format!(
                "Once during each of your turns, you may cast a {condition} from your graveyard.{suffix}"
            );
            let card = parse(&line, "1", "1").unwrap_or_else(|| panic!("{line}"));
            let rule = &card["effects"][0];
            assert_eq!(rule["onceOnYourTurn"], true);
            assert_eq!(rule["zone"], "GRAVEYARD");
            assert_eq!(rule.get("exileOnGraveyard").is_some(), !suffix.is_empty());
        }
        for group in [
            "an instant or sorcery spell",
            "a noncreature or Robot spell",
            "a spell",
        ] {
            let line = format!(
                "Once during each of your turns, you may cast {group} from your hand or the top of your library without paying its mana cost."
            );
            let card = parse(&line, "1", "1").unwrap_or_else(|| panic!("{line}"));
            assert_eq!(card["effects"][0]["zone"], "HAND");
            assert_eq!(card["effects"][1]["zone"], "LIBRARY");
            assert_eq!(card["effects"][1]["onlyMode"], "WITHOUT_PAYING");
        }
        for tail in [
            " by sacrificing a land",
            " without paying its mana cost",
            " with a counter on it",
        ] {
            assert!(parse(&format!("Once during each of your turns, you may cast a creature spell from your graveyard{tail}."),"1","1").is_none());
        }
    }

    /// REQ-ING-006, REQ-ING-009, REQ-LAYER-003. CR 607.2a, 607.4.
    #[test]
    fn req_ing_006_linked_name_uses_the_producer_and_return() {
        let prohibition = "Your opponents can't cast spells with the same name as the exiled card.";
        let departure = "When Synthetic Prism leaves the battlefield, return the exiled card to its owner's hand.";
        let producer = "When Synthetic Prism enters, exile target nonland permanent.";
        for text in [
            format!("{producer}\n{prohibition}"),
            format!("{producer}\n{prohibition}\n{departure}"),
            format!("{producer}\n{departure}\n{prohibition}"),
            format!("When Synthetic Prism enters, exile target spell.\n{prohibition}\n{departure}"),
            format!(
                "When Synthetic Prism enters, exile target creature until Synthetic Prism leaves the battlefield.\n{prohibition}"
            ),
        ] {
            let input = record(&text, "1", "1");
            let parsed = Grammar::new(
                RulesVocabulary::bundled().unwrap(),
                &TokenizerConfig::default(),
            )
            .parse(&input);
            assert!(
                parsed.fully_parsed(),
                "{text}: {:?}",
                parsed.abilities[0]
                    .iter()
                    .map(|a| (&a.residue, json!(a.ast)))
                    .collect::<Vec<_>>()
            );
            let link = &json!(parsed.abilities[0][0].ast[0])["linkIds"][0];
            assert!(link.is_string());
            for line in &parsed.abilities[0][1..] {
                let rule = json!(line.ast[0]);
                assert_eq!(&rule["linkIds"][0], link);
                if rule["kind"] == "STATIC" {
                    assert_eq!(&rule["effects"][0]["ofLinkedName"], link);
                }
            }
        }
        for text in [
            prohibition.to_owned(),
            format!("{producer}\n{producer}\n{prohibition}"),
            format!("{producer}\n{departure}\n{departure}"),
        ] {
            assert!(parse(&text, "1", "1").is_none(), "{text}");
        }
    }

    /// REQ-ING-006, REQ-LAYER-003. CR 201.4, 607.2d.
    #[test]
    fn req_ing_006_named_prohibitions_require_eligible_name_provider() {
        let anchor = "As Synthetic Prism enters, choose a nonland card name.";
        for sentence in [
            "Spells with the chosen name can't be cast.",
            "Your opponents can't cast spells with the chosen name.",
            "Spells with the chosen name you cast cost {2} less to cast.",
            "Spells your opponents cast with the chosen name cost {3} more to cast.",
            "Activated abilities of sources with the chosen name can't be activated unless they're mana abilities.",
            "Activated abilities of sources with the chosen name cost {4} more to activate unless they're mana abilities.",
        ] {
            let value = parse(&format!("{anchor}\n{sentence}"), "1", "1")
                .unwrap_or_else(|| panic!("{sentence}"));
            assert_eq!(
                value["replaceWith"][0]["choice"]["candidates"]["SELECTOR"]["condition"]["value"]["name"],
                "Land"
            );
            assert!(parse(sentence, "1", "1").is_none());
            assert!(parse(&format!("{anchor}\n{anchor}\n{sentence}"), "1", "1").is_none());
        }
        assert!(
            parse(
                "As Synthetic Prism enters, choose a nonland creature card name.",
                "1",
                "1"
            )
            .is_none()
        );
    }

    /// REQ-ING-006, REQ-TURN-002. CR 502.3, 805.4.
    #[test]
    fn req_ing_006_other_untap_keeps_the_live_filter() {
        for group in [
            "Synthetic Prism",
            "all creatures you control",
            "each artifact you control",
            "all creatures and lands you control",
            "all green and/or blue creatures you control",
            "each creature you control with a +1/+1 counter on it",
        ] {
            let text = format!("Untap {group} during each other player's untap step.");
            let a = parse(&text, "2", "3").expect(&text);
            let grant = &a["effects"][0];
            assert_eq!(grant["during"], "OTHER");
            assert_eq!(grant["untaps"], true);
            if group.starts_with("Synthetic") {
                assert_eq!(grant["objects"]["ref"], "SELF");
            } else {
                assert_eq!(grant["objects"]["zones"][0], "BATTLEFIELD");
                assert!(grant["objects"].to_string().contains("CONTROLLED_BY"));
            }
        }
        for bad in [
            "Untap each creature during each other player's untap step.",
            "Untap this creature during each other player's upkeep.",
            "Untap all creatures you control during each other player's untap step if you wish.",
        ] {
            assert!(parse(bad, "1", "1").is_none(), "{bad}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 609.4, 702.122a, 702.171a, 702.184c.
    #[test]
    fn req_ing_006_contribution_power_keeps_each_method_and_source() {
        let one = parse(
            "Synthetic Prism crews Vehicles as though its power were five greater.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(one["effects"][0]["method"], "CREW");
        assert_eq!(one["effects"][0]["amount"], 5);
        assert_eq!(one["effects"][0]["creatures"]["ref"], "SELF");
        let all=parse("Each creature you control crews Vehicles and stations permanents as though its power were 4 greater.","2","3").unwrap();
        assert_eq!(all["effects"][1]["kind"], "STATION_SUBSTITUTE");
        assert_eq!(all["effects"][1]["creatures"]["zones"][0], "BATTLEFIELD");
        let token=parse(r#"{4}, {T}: Create a 2/3 green Pilot creature token with "This creature saddles Mounts and crews Vehicles as though its power were 3 greater.""#,"2","3").unwrap();
        let rules = &token["effect"][0]["inline"]["compiledAbilities"][0]["effects"];
        assert_eq!(rules[0]["method"], "CREW", "{token}");
        assert_eq!(rules[1]["method"], "SADDLE");
        assert_eq!(rules[1]["amount"], 3);
        let limited = parse(
            r#"{4}, {T}, Sacrifice Synthetic Prism: Create a 2/3 colorless Pilot creature token with "This creature saddles Mounts and crews Vehicles as though its power were 3 greater." Activate only as a sorcery."#,
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(limited["timing"], "SORCERY");
        assert_eq!(
            limited["effect"][0]["inline"]["compiledAbilities"][0]["effects"],
            *rules
        );
        assert!(
            parse(
                "This creature crews Vehicles as though its power were 0 greater.",
                "1",
                "1"
            )
            .is_none()
        );
        assert!(
            parse(
                "This creature crews Vehicles as though its power were 2 greater this turn.",
                "1",
                "1"
            )
            .is_none()
        );
    }

    /// REQ-ING-009. CR 118.8, 601.2b, 601.2f.
    #[test]
    fn req_ing_009_optional_payment_links_to_the_applicable_stack_selector() {
        let text = "As an additional cost to cast white permanent spells, you may pay 4 life. Those spells cost {W}{W} less to cast if you paid life this way. This effect reduces only the amount of white mana you pay.";
        let ability = parse(text, "2", "1").unwrap();
        let pair = &ability["effects"];
        assert_eq!(pair[0]["cost"][0]["amount"]["LITERAL"], 4);
        assert_eq!(pair[0]["optional"], true);
        assert_eq!(pair[0]["keyword"], pair[1]["ifAdditional"]);
        assert_eq!(pair[0]["objects"], pair[1]["objects"]);
        assert_eq!(pair[0]["objects"]["zones"][0], "STACK");
        assert_eq!(pair[1]["coloredOnly"], true);
        assert_eq!(pair[1]["cost"][0]["mana"], "{W}{W}");
        for malformed in [
            text.replace("4 life", "0 life"),
            text.replace("white mana", "red mana"),
            text.replace("this way", "somehow"),
        ] {
            assert!(parse(&malformed, "2", "1").is_none());
        }
    }

    /// REQ-ING-006, REQ-ING-009. CR 601.2f. A single adjustment
    /// covering several classes applies once even if two classes match.
    #[test]
    fn req_ing_006_price_preserves_the_union_and_each_counter_scope() {
        let read = |line: &str| parse(line, "1", "5").unwrap_or_else(|| panic!("{line}"));
        for phrase in [
            "Goblin spells and Warrior spells",
            "Cleric, Rogue, Warrior, and Wizard spells",
            "Green spells and blue spells",
        ] {
            let text = format!("{phrase} you cast cost {{3}} less to cast.");
            let root = read(&text);
            assert_eq!(root["effects"].as_array().unwrap().len(), 1);
            let selector = &root["effects"][0]["objects"];
            assert_eq!(selector["conditions"][0]["op"], "OR", "{selector}");
            assert_eq!(
                selector["conditions"][1]["pred"], "CONTROLLED_BY",
                "{selector}"
            );
        }
        let price = read(
            "Artifact spells you cast with mana value 4 or greater cost {2} less to cast and can't be countered.",
        );
        assert_eq!(price["effects"][1]["action"], "COUNTER");
        assert_eq!(
            price["effects"][0]["objects"],
            price["effects"][1]["objects"]
        );
        assert!(price.to_string().contains("MANA_VALUE"));
        let history = read(
            "Creature spells you cast cost {X} less to cast, where X is the amount of life you lost this turn.",
        );
        assert!(history.to_string().contains("LIFE_LOST_THIS_TURN"));
        let zones = read(
            "Synthetic Prism costs {2} less to cast for each artifact you control and each artifact card in your hand.",
        );
        assert!(zones.to_string().contains("HAND") && zones.to_string().contains("BATTLEFIELD"));
        let double = read(
            "Synthetic Prism costs {2} less to cast for each noncreature, nonland card in your graveyard.",
        );
        assert_eq!(double.to_string().matches("NOT").count(), 2);
        assert!(
            parse(
                "Dragon spells and unsupportedkind spells you cast cost {2} less to cast.",
                "1",
                "3"
            )
            .is_none()
        );
    }

    // REQ-ING-010. CR 113.6b. Strict trial play must skip an
    // inactive spell-only rule when installing the permanent's bonus.
    #[test]
    fn req_ing_010_trial_stack_permission_and_battlefield_grant() {
        let input = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000234",
            "layout":"normal","type_line":"Enchantment — Aura","name":"Synthetic Prism",
            "mana_cost":"{2}","keywords":["Enchant"],
            "oracle_text":"You may cast Synthetic Prism as though it had flash if you pay {2} more to cast it.\nEnchant creature\nEnchanted creature gets +2/+3."
        })).unwrap();
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let built =
            crate::status::build(&[input], &grammar, &Default::default(), &Default::default())
                .unwrap();
        let card = built.definitions.values().next().unwrap();
        assert_eq!(
            card.support_status,
            fineprint_dsl::card::SupportStatus::AutoParsed,
            "{:?}",
            card.known_gaps
        );
        crate::tests::run_smoke(card).unwrap();
    }

    // REQ-ING-006, REQ-LAYER-003. CR 113.6b.
    #[test]
    fn req_ing_006_graveyard_grant_is_gated_in_its_own_zone() {
        for condition in ["", " and you control a Forest"] {
            let a = parse(&format!("As long as Synthetic Prism is in your graveyard{condition}, creatures you control have vigilance."), "2", "4").unwrap();
            assert_eq!(a["functionsIn"], json!(["GRAVEYARD"]));
            assert_eq!(a["condition"].is_null(), condition.is_empty());
            assert_eq!(a["effects"][0]["layer"], "6");
        }
        assert!(
            parse(
                "As long as Synthetic Prism is in your graveyard, it gets +3/+2.",
                "2",
                "4"
            )
            .is_none()
        );
        let h = parse(
            "As long as you have more cards in hand than each opponent, this creature gets +1/+2.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(h["condition"]["rhs"]["MEMORY"], "opponent.maxHand");
    }

    /// REQ-ING-006. CR 205.1a, 613.1d-f. A type exception and
    /// an ability exception apply in different layers.
    #[test]
    fn req_ing_006_attachments_retain_newly_granted_abilities() {
        let a=parse("Enchanted permanent is a colorless Food artifact with \"{T}: Add {G}\" and loses all other card types and abilities.","2","3").unwrap();
        let effects = a["effects"].as_array().unwrap();
        assert_eq!(effects[0]["modification"]["subtypes"], json!(["Food"]));
        assert_eq!(effects[1]["modification"]["colors"], json!([]));
        assert_eq!(effects[2]["modification"]["op"], "REMOVE_ALL_ABILITIES");
        assert_eq!(effects[3]["modification"]["op"], "ADD_ABILITY");
        let colorless = parse("Enchanted creature is a colorless enchantment.", "3", "1").unwrap();
        assert_eq!(
            colorless["effects"][0]["modification"]["cardTypes"],
            json!(["Enchantment"])
        );
        assert!(parse("Equipped creature is a land.", "3", "2").is_some());
        let b=parse("Enchanted creature is a green Wizard with base power and toughness 3/4. It has flying and loses all other abilities.","1","2").unwrap();
        assert!(b.to_string().contains("Wizard"));
        assert!(b.to_string().contains("FLYING"));
        assert!(parse("Enchanted creature is a Wizard with base power and toughness 3/4. It has flying and loses all other counters.","1","2").is_none());
        assert!(parse("Enchanted permanent is a Wizard artifact.", "1", "2").is_none());
    }

    /// REQ-ING-006. CR 205.1a-b. A contracted subject must
    /// resolve to the same object as the explicit antecedent.
    #[test]
    fn req_ing_006_contracted_type_changes_preserve_their_scope() {
        for (shape, op) in [
            ("an artifact creature", "ADD_TYPES"),
            ("a land", "SET_TYPES"),
            ("a 3/4 creature in addition to its other types", "ADD_TYPES"),
        ] {
            let line =
                format!("As long as Synthetic Prism has a charge counter on it, it's {shape}.");
            let a = parse(&line, "1", "2").unwrap_or_else(|| panic!("{line}"));
            assert_eq!(a["effects"][0]["modification"]["op"], op);
            assert_eq!(a["effects"][0]["affected"]["ref"], "SELF");
            assert!(a.to_string().contains("HAS_COUNTER"));
        }
        let a = parse(
            "As long as Synthetic Prism isn't a creature, it has vigilance.",
            "2",
            "3",
        )
        .unwrap();
        assert!(a.to_string().contains("NOT"));
        assert!(parse("It's an artifact.", "2", "3").is_none());
        assert!(
            parse(
                "As long as Synthetic Prism is tapped, it's a land without abilities.",
                "2",
                "3"
            )
            .is_none()
        );
    }

    /// REQ-ING-006. CR 309.7, 700.13, 701.9.
    #[test]
    fn req_ing_006_static_history_keeps_player_and_period() {
        for (text, key) in [
            ("you've completed a dungeon", "controller.completedDungeon"),
            (
                "you've committed a crime this turn",
                "controller.crimeThisTurn",
            ),
            (
                "you've discarded a card this turn",
                "controller.discardsThisTurn",
            ),
            ("you've lost life this turn", "LIFE_LOST_THIS_TURN"),
            (
                "you've created a token this turn",
                "controller.tokensCreatedThisTurn",
            ),
            (
                "an opponent lost at least 3 life this turn",
                "opponent.maxLifeLostThisTurn",
            ),
        ] {
            let line = format!("As long as {text}, Synthetic Prism gets +2/+3.");
            let a = parse(&line, "1", "1").unwrap_or_else(|| panic!("{line}"));
            assert!(a.to_string().contains(key), "{line}");
        }
        let none = parse(
            "Synthetic Prism gets +1/+3 as long as no opponent controls a creature.",
            "1",
            "1",
        )
        .unwrap();
        let text = none.to_string();
        assert!(text.contains("EACH_OPPONENT") && text.contains("NOT"));
    }

    /// REQ-ING-006. CR 121.6, 614.5. Keep the draw exception
    /// attached to the original affected player.
    #[test]
    fn req_ing_006_draw_step_exception_and_opposing_beneficiary() {
        let own=parse("If you would draw a card except the first one you draw in each of your draw steps, draw three cards instead.","1","3").unwrap();
        assert_eq!(own["match"]["filters"]["exceptFirstDraw"], true);
        assert_eq!(
            own["replaceWith"][0]["instructions"][0]["count"]["LITERAL"],
            3
        );
        let other=parse("If an opponent would draw a card except the first one they draw in each of their draw steps, instead that player skips that draw and you draw two cards.","1","3").unwrap();
        assert_eq!(other["match"]["filters"]["player"], "OPPONENT");
        assert_eq!(
            other["replaceWith"][0]["instructions"][0]["player"]["ref"],
            "CONTROLLER"
        );
        assert!(parse("If a player would draw a card except the first one they draw each turn, draw a card instead.","1","3").is_none());
    }

    /// REQ-ING-006. CR 701.9, 614.6.
    #[test]
    fn req_ing_006_opposing_discard_binds_cause_and_destination() {
        let effect = |by: &str, how: &str| {
            parse(
                &format!(
                    "If a spell or ability {by} controls causes you to discard Synthetic Prism, put it onto the battlefield{how} instead of putting it into your graveyard."
                ),
                "3",
                "2",
            )
        };
        let plain = effect("an opponent", "").unwrap();
        assert_eq!(plain["functionsIn"], json!(["HAND"]));
        assert_eq!(plain["match"]["filters"]["opposingDiscard"], true);
        assert_eq!(plain["replaceWith"][0]["set"], json!({"to":"BATTLEFIELD"}));
        let changed = effect("an opponent", " with three +1/+1 counters on it").unwrap();
        assert_eq!(changed["replaceWith"][0]["set"]["entryCount"], 3);
        assert!(effect("a teammate", "").is_none());
        assert!(effect("an opponent", " tapped").is_none());
    }

    /// REQ-ING-006. CR 614.6, 615.5, 615.12.
    #[test]
    fn req_ing_006_measured_damage_keeps_the_operation_and_amount() {
        let measured = parse("If combat damage would be dealt to Synthetic Prism while it has a charge counter on it, prevent that damage and remove that many +1/+1 counters from it.", "2", "3").unwrap();
        assert_eq!(measured["match"]["filters"]["combat"], true);
        assert_eq!(measured["condition"]["kind"], "charge");
        assert_eq!(measured["replaceWith"][0]["op"], "PREVENT");
        assert_eq!(
            measured["replaceWith"][1]["set"]["removePerPrevented"],
            "+1/+1"
        );
        let instead = parse("If noncombat damage would be dealt to Synthetic Prism, put that many -1/-1 counters on it instead.", "1", "4").unwrap();
        assert_eq!(instead["match"]["filters"]["combat"], false);
        assert_eq!(
            instead["replaceWith"][0]["set"]["damageToCounters"],
            "-1/-1"
        );
        let gain = parse("If combat damage would be dealt to you, prevent that damage. You gain life equal to the damage prevented this way.", "3", "4").unwrap();
        assert_eq!(gain["replaceWith"][1]["set"]["gainPreventedLife"], true);
        let shield = parse("{T}: Prevent all combat damage target creature would deal this turn. You gain life equal to the damage prevented this way.","1","2").unwrap();
        assert!(shield.to_string().contains("gainPreventedLife"));
        // CR 122.1: a counter can have any name.
        let named = parse("If damage would be dealt to Synthetic Prism, prevent that damage and remove that many eccentricity counters from it.","1","2").unwrap();
        let removal = &named["replaceWith"][1]["instructions"][0];
        assert_eq!(removal["op"], "REMOVE_COUNTERS");
        assert_eq!(removal["kind"], "eccentricity");
        assert_eq!(removal["count"]["MEMORY"], "event.amount");
    }

    // REQ-ING-006. CR 614.1d, 502.2. Never drop an unparsed untap condition.
    #[test]
    fn req_ing_006_prevention_counter_is_not_the_prevention_limit() {
        for (guard, remove) in [
            ("", ". Remove a +1/+1 counter from Synthetic Prism."),
            (
                " while it has a +1/+1 counter on it",
                " and remove a +1/+1 counter from it.",
            ),
        ] {
            let line = format!(
                "If damage would be dealt to Synthetic Prism{guard}, prevent that damage{remove}"
            );
            let a = parse(&line, "3", "4").expect(&line);
            assert_eq!(a["condition"].is_null(), guard.is_empty());
            assert_eq!(a["replaceWith"][1]["set"]["removeCounter"], "+1/+1");
        }
        for tail in [
            " and remove that many +1/+1 counters from another creature.",
            " and remove a +1/+1 counter from it. Then draw a card.",
        ] {
            assert!(
                parse(
                    &format!(
                        "If damage would be dealt to Synthetic Prism, prevent that damage{tail}"
                    ),
                    "3",
                    "4"
                )
                .is_none()
            );
        }
    }

    #[test]
    fn req_ing_006_entry_tap_and_persistent_untap_are_distinct() {
        let begin=parse("If it's neither day nor night, it becomes day as Synthetic Prism enters the battlefield.","2","3").unwrap();
        assert_eq!(begin["replaceWith"][0]["set"]["beginDayIfNeither"], true);
        let night = parse(
            "Synthetic Prism costs {4} less to cast if it's night.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(night["condition"]["lhs"]["MEMORY"], "game.dayNight");
        assert_eq!(night["condition"]["rhs"]["LITERAL"], 2);
        assert!(
            parse(
                "If it's night, it becomes day as Synthetic Prism enters.",
                "2",
                "3"
            )
            .is_none()
        );
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let parsed = grammar.parse(&record(
            "Synthetic Prism enters tapped and doesn't untap during your untap step.",
            "1",
            "2",
        ));
        assert!(parsed.fully_parsed());
        let list = json!(parsed.abilities[0][0].ast);
        assert_eq!(list[0]["replaceWith"][0]["set"]["tapped"], true);
        assert_eq!(list[1]["effects"][0]["untaps"], false);
        assert_ne!(list[0]["abilityId"], list[1]["abilityId"]);
        assert!(parse("Synthetic Prism enters tapped and doesn't untap during your untap step unless you pay {1}.","1","2").is_none());
    }

    // REQ-ING-006, REQ-CORE-006. CR 508.1c, 509.1b.
    #[test]
    fn req_ing_006_combat_gate_binds_pronouns_and_both_directions() {
        for guard in [
            "Synthetic Prism has a +1/+1 counter on it",
            "Synthetic Prism has a counter on it",
            "Synthetic Prism's power is 5 or greater",
        ] {
            let a = parse(
                &format!("As long as {guard}, it can attack as though it didn't have defender."),
                "1",
                "1",
            )
            .expect(guard);
            assert_eq!(a["effects"][0]["kind"], "ATTACK_AS_THOUGH");
            assert_eq!(a["effects"][0]["attackers"]["ref"], "SELF");
        }
        let b = parse(
            "Synthetic Prism can't block if you control an untapped land.",
            "1",
            "1",
        )
        .unwrap();
        assert!(b["condition"].to_string().contains("UNTAPPED"));
        let b = parse(
            "Synthetic Prism can't block or be blocked by creatures with power 4 or greater.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(b["effects"][0]["attackers"]["pred"], "POWER");
        assert_eq!(b["effects"][1]["blockers"]["pred"], "POWER");
        let b = parse(
            "Synthetic Prism can't be blocked except by black creatures.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(b["effects"][0]["kind"], "EVASION");
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.12, 616.1c, 707.9.
    #[test]
    fn req_ing_006_entry_copy_keeps_only_complete_exceptions() {
        let a=parse("You may have Synthetic Prism enter as a copy of any artifact or creature on the battlefield, except it's a Rogue in addition to its other types and it has flying.","1","1").unwrap();
        assert_eq!(a["optional"], true);
        assert_eq!(a["tierHint"], "COPY_ETB");
        let op = &a["replaceWith"][0];
        assert_eq!(op["op"], "COPY_ENTRY");
        assert_eq!(op["selector"]["zones"][0], "BATTLEFIELD");
        assert_eq!(op["except"]["addSubtypes"], json!(["Rogue"]));
        assert_eq!(op["grants"][0]["keyword"], "FLYING");
        let grave=parse("You may have Synthetic Prism enter tapped as a copy of any creature card in your graveyard, except it's an artifact in addition to its other types.","1","1").unwrap();
        assert_eq!(grave["replaceWith"][0]["selector"]["zones"][0], "GRAVEYARD");
        assert_eq!(grave["replaceWith"][0]["tapped"], true);
        assert_eq!(
            grave["replaceWith"][0]["except"]["addCardTypes"],
            json!(["Artifact"])
        );
        let quote=parse("You may have Synthetic Prism enter as a copy of a creature you control, except it has \"{2}: Draw a card.\"","1","1").unwrap();
        assert_eq!(quote["replaceWith"][0]["grants"][0]["kind"], "ACTIVATED");
        let set=parse("You may have Synthetic Prism enter as a copy of a creature you control, except it's an artifact and it has flying.","1","1").unwrap();
        let copy = &set["replaceWith"][0];
        assert_eq!(copy["except"]["cardTypes"], json!(["Artifact"]));
        assert!(copy["except"].get("addCardTypes").is_none());
        assert_eq!(copy["grants"][0]["keyword"], "FLYING");
        for tail in [
            ", except it is a mystery",
            ", except it has flying until end of turn",
            ", except it has \"{3}: Unknown the stack.\"",
            ", except it's a Spuriousnonsense in addition to its other types",
            ", except it also copies its counters",
        ] {
            assert!(parse(&format!("You may have Synthetic Prism enter as a copy of any creature on the battlefield{tail}."),"1","1").is_none(),"{tail}");
        }
    }

    #[test]
    fn req_ing_006_copy_entry_counters_are_not_copiable_values() {
        let read = |tail: &str| {
            parse(
                &format!(
                    "You may have Synthetic Prism enter as a copy of a creature you control, except it enters with {tail}."
                ),
                "2",
                "1",
            )
        };
        for (tail, n) in [
            ("X additional charge counters on it", json!("X")),
            ("an additional charge counter on it", json!({"LITERAL":1})),
        ] {
            let a = read(tail).expect(tail);
            let op = &a["replaceWith"][0];
            assert_eq!(op["entryCounters"]["charge"], n);
            assert!(op.get("except").is_none());
        }
        for invalid in [
            "a charge counter on it if it was red",
            "zero charge counters on it",
            "two shield counters on that creature",
        ] {
            assert!(read(invalid).is_none(), "{invalid}");
        }
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.5, 616.1.
    #[test]
    fn req_ing_006_extra_tokens_are_one_cohort() {
        let extra = |tail: &str| {
            parse(
                &format!(
                    "If one or more tokens would be created under your control, those tokens plus {tail} are created instead."
                ),
                "2",
                "1",
            )
        };
        let food = extra("an additional Food token").unwrap();
        assert_eq!(food["match"]["filters"]["extraToken"], true);
        assert_eq!(food["replaceWith"][0]["instructions"][0]["kind"], "Food");
        let elves = extra("two 1/3 green Elf creature tokens").unwrap();
        assert_eq!(
            elves["replaceWith"][0]["instructions"][0]["count"]["LITERAL"],
            2
        );
        let treasure = parse("If you would create one or more Treasure tokens, instead create those tokens plus two additional Treasure tokens.", "1", "1").unwrap();
        assert_eq!(treasure["match"]["filters"]["tokenSubtype"], "Treasure");
        let per_token = extra("that many 1/2 blue Bird creature tokens").unwrap();
        assert_eq!(per_token["match"]["filters"]["perToken"], true);
        let substitute = parse("If one or more artifact tokens would be created under your control, that many 1/2 blue Bird creature tokens with flying are created instead.", "2","1").unwrap();
        assert_eq!(substitute["match"]["filters"]["artifact"], true);
        assert_eq!(substitute["match"]["filters"]["replaceToken"], true);
        let optional = parse(
            "If you would create one or more tokens, you may create that many Food tokens instead.",
            "2",
            "1",
        )
        .unwrap();
        assert_eq!(optional["optional"], true);
        assert!(optional["match"]["filters"].get("extraToken").is_none());
        assert!(extra("two tapped Food tokens").is_none());
        assert!(extra("two 2/2 green Elf creature tokens that are attacking").is_none());
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.1a.
    #[test]
    fn req_ing_006_damage_redirect_needs_both_constraints() {
        for (by, source) in [
            ("Synthetic Prism", json!(true)),
            ("equipped creature", json!("ATTACHED")),
        ] {
            let rule = parse(
                &format!(
                    "If a creature dealt damage by {by} this turn would die, exile it instead."
                ),
                "1",
                "3",
            )
            .unwrap();
            let filters = &rule["match"]["filters"];
            assert_eq!(filters["from"], "BATTLEFIELD");
            assert_eq!(filters["to"], "GRAVEYARD");
            assert_eq!(filters["damagedBySourceThisTurn"], source);
        }
        assert!(parse("If a creature dealt damage by Synthetic Prism last turn would die, exile it instead.", "2","4").is_none());
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.1a, 701.24c.
    #[test]
    fn req_ing_006_reveal_shuffle_requires_own_destination() {
        let test = |suffix: &str| {
            parse(
                &format!(
                    "If Synthetic Prism would be put into a graveyard from anywhere, {suffix} instead."
                ),
                "2",
                "2",
            )
        };
        let rule = test("reveal Synthetic Prism and shuffle it into its owner's library").unwrap();
        let set = &rule["replaceWith"][0]["set"];
        assert_eq!(set["to"], "LIBRARY");
        assert_eq!(set["revealAndShuffle"], true);
        assert!(test("shuffle it into your library").is_none());
        assert!(test("reveal Synthetic Prism and shuffle your hand into your library").is_none());
    }

    // REQ-ING-006, REQ-LAYER-005. CR 613.6, 613.8.
    #[test]
    fn req_ing_006_attached_property_is_tested_in_layer() {
        let shape=parse("As long as enchanted permanent is a Vehicle, it's a creature in addition to its other types.","2","2").unwrap();
        let effect = &shape["effects"][0];
        assert_eq!(effect["layer"], "4");
        assert_eq!(effect["affected"]["conditions"][0]["ref"], "ENCHANTED");
        assert!(effect["affected"].to_string().contains("Vehicle"));
        assert!(shape.get("condition").is_none());
        let grant = parse(
            "Synthetic Prism has reach as long as it has defender.",
            "2",
            "2",
        )
        .unwrap();
        assert!(
            grant["effects"][0]["affected"]
                .to_string()
                .contains("DEFENDER")
        );
        let guard = parse(
            "As long as equipped creature doesn't have flying, it gets +1/+2.",
            "2",
            "2",
        )
        .unwrap();
        assert!(guard["effects"][0]["affected"].to_string().contains("NOT"));
        assert!(parse("As long as enchanted permanent has flying, it's a creature in addition to its other types.", "2","2").is_none());
    }

    // REQ-ING-006, REQ-CAST-001. CR 702.51, 702.66, 702.126.
    #[test]
    fn req_ing_006_payment_method_grants_keep_zone_and_class() {
        for (kind, method) in [
            ("Creature", "convoke"),
            ("Legendary creature", "convoke"),
            ("Nonartifact", "improvise"),
            ("Multicolored", "convoke"),
            ("Artifact", "convoke"),
        ] {
            let line = format!("{kind} spells you cast from exile have {method}.");
            let a = parse(&line, "3", "2").unwrap_or_else(|| panic!("{line}"));
            let rule = &a["effects"][0];
            assert_eq!(rule["kind"], "PAYMENT_METHOD");
            assert_eq!(rule["method"], method);
            assert_eq!(rule["castOrigin"], "EXILE");
            assert_eq!(rule["spells"]["zones"], json!(["STACK"]));
        }
        assert!(parse("Spells you cast have delve.", "2", "3").is_some());
        assert!(parse("Spells you cast from other zones have convoke.", "2", "3").is_none());
        assert!(parse("Spells you cast have improvised.", "2", "3").is_none());
    }

    // REQ-ING-006, REQ-LAYER-005. CR 702.40, 702.85.
    #[test]
    fn req_ing_006_stack_trigger_grants_keep_multiple_instances() {
        let rule=parse("Colorless spells you cast from your hand with mana value 5 or greater have \"cascade, cascade\".", "2","1").unwrap();
        let effect = &rule["effects"][0];
        assert_eq!(effect["action"], "GRANT_CAST_TRIGGER");
        assert_eq!(effect["keyword"], "CASCADE");
        assert_eq!(effect["count"], 2);
        assert_eq!(effect["castOrigin"], "HAND");
        assert!(effect["spells"].to_string().contains("MANA_VALUE"));
        assert!(parse("Instant and sorcery spells you cast have storm.", "1", "1").is_some());
        assert!(parse("Spells you cast have \"cascade, storm\".", "1", "1").is_none());
        assert!(
            parse(
                "Spells you cast from exile with mana value X or greater have cascade.",
                "1",
                "1"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-EVENT-001. CR 702.138c.
    #[test]
    fn req_ing_006_escape_counters_require_escape_payment() {
        let escaped =
            |tail: &str| parse(&format!("Synthetic Prism escapes with {tail}."), "2", "1");
        let three = escaped("three charge counters on it").unwrap();
        assert_eq!(three["condition"]["lhs"]["MEMORY"], "costPaid.escape");
        assert_eq!(three["replaceWith"][0]["set"]["counterCount"], 3);
        let choice = escaped("your choice of a +1/+1 counter or a flying counter on it").unwrap();
        assert_eq!(choice["condition"], three["condition"]);
        assert_eq!(choice["replaceWith"][0]["op"], "CHOOSE");
        assert!(escaped("X counters on it").is_none());
        assert!(escaped("a charge counter on each creature").is_none());
        assert!(escaped("two charge counters on it unless it was kicked").is_none());
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.12.
    #[test]
    fn req_ing_006_entry_payment_requires_both_destinations() {
        let clause = |payment: &str| {
            parse(
                &format!(
                    "If Synthetic Prism would enter, {payment} instead. If you do, put Synthetic Prism onto the battlefield. If you don't, put it into its owner's graveyard."
                ),
                "1",
                "3",
            )
        };
        let required = clause("sacrifice three untapped artifacts").unwrap();
        let fields = &required["replaceWith"][0]["set"];
        assert_eq!(fields["entryPayment"], "SACRIFICE");
        assert_eq!(fields["paymentCount"], 3);
        assert_eq!(fields["mayDecline"], false);
        assert!(fields["paymentFilter"].to_string().contains("UNTAPPED"));
        let private = clause("you may discard a creature card").unwrap();
        let fields = &private["replaceWith"][0]["set"];
        assert_eq!(fields["entryPayment"], "DISCARD");
        assert_eq!(fields["mayDecline"], true);
        assert!(clause("sacrifice X lands").is_none());
        assert!(clause("sacrifice two permanents at random").is_none());
        assert!(
            parse(
                "If Synthetic Prism would enter, sacrifice a creature instead.",
                "1",
                "3"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_entry_reveal_and_multipliers() {
        let gate = parse(
            "Synthetic Prism enters with two charge counters on it if you cast it from your hand.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(
            gate["match"]["filters"],
            json!({"caster":"CONTROLLER","fromCasterHand":true})
        );
        let half=parse("As long as your life total is less than or equal to half your starting life total, Synthetic Prism has trample.","2","2").unwrap();
        assert_eq!(
            half["condition"]["rhs"]["MEMORY"],
            "controller.startingLife"
        );
        assert_eq!(half["condition"]["lhs"]["MATH"]["op"], "MUL");
        for (count, multiplier) in [
            ("time it was kicked", "KICKER_PAID"),
            ("creature that died this turn", "CREATURES_DIED"),
            ("creature card in your graveyard", "MATCHING_GRAVEYARD"),
            ("other tapped creature you control", "MATCHING_PERMANENTS"),
            ("card in your hand", "MATCHING_HAND"),
        ] {
            let a = parse(
                &format!("Synthetic Prism enters with two charge counters on it for each {count}."),
                "1",
                "1",
            )
            .expect(count);
            let set = &a["replaceWith"][0]["set"];
            assert_eq!(set["counterMultiplier"], multiplier);
            assert_eq!(set["counterCount"], 2);
            assert_eq!(
                set["counterFilter"].is_object(),
                multiplier.starts_with("MATCHING")
            );
        }
        let a=parse("Synthetic Prism enters tapped with a number of charge counters on it equal to the amount of mana spent to cast it.","1","1").unwrap();
        assert_eq!(
            a["replaceWith"][0]["set"]["counterMultiplier"],
            "MANA_SPENT_TO_CAST"
        );
        assert_eq!(a["replaceWith"][0]["set"]["tapped"], true);
        for kind in ["Forest or Plains", "Goblin"] {
            let a=parse(&format!("As Synthetic Prism enters, you may reveal a {kind} card from your hand. If you don't, it enters tapped."),"1","1").expect(kind);
            assert!(a["replaceWith"][0]["set"]["tapUnlessReveal"].is_object());
        }
        for text in [
            "As Synthetic Prism enters, you may reveal a Forest card from your library. If you don't, it enters tapped.",
            "Synthetic Prism enters with X charge counters on it for each creature that died this turn.",
            "Synthetic Prism enters with five charge counters on it for each spell that targeted it.",
        ] {
            assert!(parse(text, "1", "1").is_none(), "{text}");
        }
    }

    // REQ-ING-006. CR 122.1, 613.4.
    #[test]
    fn req_ing_006_counters_and_qualified_collections() {
        let ast = |s: &str| parse(s, "1", "2").expect(s);
        for (quality, marker) in [
            ("with +1/+1 counters on them", "+1/+1"),
            ("with counters on them", "HAS_COUNTERS"),
            ("without a counter on them", "HAS_COUNTERS"),
        ] {
            let a = ast(&format!("Creatures you control {quality} have trample."));
            assert!(a["effects"][0].to_string().contains(marker));
        }
        for count in [
            "other creature on the battlefield with flying",
            "artifact and/or enchantment you control",
            "creature you control with a +1/+1 counter on it",
        ] {
            let a = ast(&format!("This creature gets +2/+1 for each {count}."));
            assert!(a.to_string().contains("COUNT"));
        }
        assert!(
            parse(
                "Creatures you control with two counters on them have reach.",
                "1",
                "1"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-LAYER-003. CR 201.5c, 700.5.
    #[test]
    fn req_ing_006_legendary_short_subject_and_devotion() {
        let input=normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000234",
            "layout":"normal","type_line":"Legendary Enchantment Creature — Spirit",
            "name":"Asterode, Synthetic Beacon","mana_cost":"{2}","power":"2","toughness":"3",
            "oracle_text":"As long as your devotion to blue and green is less than six, Asterode isn't a creature."
        })).unwrap();
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let parsed = grammar.parse(&input);
        assert!(parsed.fully_parsed(), "{:?}", parsed.abilities);
        let ability = json!(parsed.abilities[0][0].ast[0]);
        assert_eq!(ability["condition"]["cmp"], "LT");
        assert_eq!(ability["condition"]["rhs"]["LITERAL"], 6);
        assert_eq!(
            ability["effects"][0]["modification"]["op"],
            "REMOVE_CARD_TYPES"
        );
        assert!(
            parse(
                "As long as you control a creature, this creature isn't a creature.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-CAST-001. CR 118.7, 602.2b.
    #[test]
    fn req_ing_006_activation_price_scopes_and_floor() {
        let other = parse(
            "Equip abilities you activate of other Equipment cost {3} less to activate.",
            "2",
            "1",
        )
        .unwrap();
        let fee = &other["effects"][0];
        assert_eq!(fee["activationKeyword"], "EQUIP");
        assert_eq!(fee["players"]["ref"], "CONTROLLER");
        assert_eq!(fee["objects"], affected("other equipment").unwrap());
        let own = parse(
            "Synthetic Prism's equip ability costs {3} less to activate if it targets a colorless creature.",
            "1",
            "2",
        )
        .unwrap();
        let effect = &own["effects"][0];
        assert_eq!(effect["objects"]["ref"], "SELF");
        assert_eq!(effect["activationKeyword"], "EQUIP");
        assert_eq!(effect["ifTargetMatches"]["zones"][0], "BATTLEFIELD");

        let equip = parse(
            "Equip abilities you activate that target Synthetic Prism cost {2} less to activate.",
            "2",
            "2",
        )
        .unwrap();
        let effect = &equip["effects"][0];
        assert_eq!(effect["activationKeyword"], "EQUIP");
        assert_eq!(effect["ifTargetMatches"]["ref"], "SELF");
        assert_eq!(effect["players"]["ref"], "CONTROLLER");
        assert!(parse("Equip abilities your opponents activate that target players cost {2} less to activate.","1","1").is_none());
        let rule = |line: &str| parse(line, "1", "2").expect(line)["effects"][0].clone();
        let tax =
            rule("Activated abilities cost {3} more to activate unless they're mana abilities.");
        assert_eq!(tax["kind"], "COST_INCREASE");
        assert_eq!(tax["activationOnly"], true);
        assert_eq!(tax["nonmanaOnly"], true);
        let yard = rule(
            "Activated abilities of creature cards in your graveyard cost {2} less to activate.",
        );
        assert_eq!(yard["objects"]["zones"][0], "GRAVEYARD");
        let price = rule(
            "Activated abilities of artifact tokens you control cost {3} less to activate. This effect can't reduce the mana in that cost to less than one mana.",
        );
        assert_eq!(price["minimumRemaining"], 1);
        assert_eq!(price["genericAmount"]["LITERAL"], 3);
        assert!(
            parse(
                "Activated abilities of creatures cost {X} less to activate.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-CORE-006. CR 115.1, 115.10.
    #[test]
    fn req_ing_006_targeting_rule_preserves_origin_and_source_quality() {
        let both = parse(
            "Enchanted creature can't be the target of spells or abilities your opponents control.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(both["effects"][0]["sourceKind"], "SPELL");
        assert_eq!(both["effects"][1]["sourceKind"], "ABILITY");
        for rule in both["effects"].as_array().unwrap() {
            assert_eq!(rule["objects"]["ref"], "ENCHANTED");
            assert_eq!(rule["sources"], "RULE_OPPONENTS");
        }
        let color = parse(
            "This creature can't be the target of blue or red spells your opponents control.",
            "1",
            "2",
        )
        .unwrap();
        assert!(
            color["effects"][0]["quality"]
                .as_str()
                .unwrap()
                .contains("HAS_COLOR")
        );
        let both=parse("Creatures you control can't be the targets of white spells or abilities from white sources.","2","3").unwrap();
        assert_eq!(both["effects"][0]["quality"], both["effects"][1]["quality"]);
        assert!(
            parse(
                "Enchanted creature can't be the target of abilities except mana abilities.",
                "1",
                "3"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-EVENT-001. CR 614.12.
    #[test]
    fn req_ing_006_entry_restriction_tests_all_permanent_types() {
        for noun in [
            "Creatures",
            "Artifacts and nonbasic lands",
            "Artifacts, creatures, and lands",
        ] {
            let line = format!("{noun} your opponents control enter tapped.");
            let a = parse(&line, "1", "2").expect(&line);
            assert_eq!(a["kind"], "REPLACEMENT");
            assert!(a["match"]["affected"].to_string().contains("EACH_OPPONENT"));
            assert_eq!(a["replaceWith"][0]["set"]["tapped"], true);
        }
        assert!(
            parse(
                "Creatures your opponents control enter tapped unless they have flying.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-EVENT-002. CR 603.2c–d.
    #[test]
    fn req_ing_006_trigger_count_keeps_source_and_cause_separate() {
        for (line, kind) in [
            (
                "If a creature dying causes a triggered ability of a permanent you control to trigger, that ability triggers an additional time.",
                "DIES",
            ),
            (
                "If an artifact or creature entering causes a triggered ability of a permanent you control to trigger, that ability triggers an additional time.",
                "ENTERS",
            ),
            (
                "If a creature you control attacking causes a triggered ability of a permanent you control to trigger, that ability triggers an additional time.",
                "ATTACKS",
            ),
        ] {
            let a = parse(line, "1", "2").expect(line);
            let r = &a["effects"][0];
            assert_eq!(r["kinds"], json!([kind]));
            assert_eq!(r["objects"]["zones"][0], "BATTLEFIELD");
            assert_eq!(r["causes"]["zones"][0], "BATTLEFIELD");
        }
        let blocked = parse(
            "Creatures entering or dying don't cause abilities to trigger.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(blocked["effects"][0]["kinds"], json!(["ENTERS", "DIES"]));
        assert_eq!(blocked["effects"][0]["action"], "SUPPRESS");
        let grant=parse("If a triggered ability of equipped creature triggers, that ability triggers an additional time.","1","2").unwrap();
        assert_eq!(grant["effects"][0]["objects"]["ref"], "EQUIPPED");
        assert!(parse("If a triggered ability of equipped creature triggers, it triggers an additional time once per turn.","1","2").is_none());
    }

    // REQ-ING-006. CR 601.2b, 601.3b, 702.8.
    #[test]
    fn req_ing_006_conditional_flash_uses_announcement_cost() {
        let permission = |clause: &str| {
            parse(
                &format!("You may cast Synthetic Prism as though it had flash {clause}."),
                "1",
                "2",
            )
        };
        let guard = permission("if you control an Elf").unwrap();
        assert_eq!(guard["condition"]["pred"], "CONTROLS");
        assert_eq!(guard["functionsIn"], json!(["STACK"]));
        for (clause, kind) in [
            (
                "if you behold a Rogue as an additional cost to cast it",
                "BEHOLD",
            ),
            (
                "by tapping two untapped creatures you control with haste in addition to paying its other costs",
                "TAP_OBJECTS",
            ),
        ] {
            let rule = permission(clause).unwrap_or_else(|| panic!("{clause}"));
            let effects = &rule["effects"];
            assert_eq!(effects[0]["cost"][0]["cost"], kind);
            assert_eq!(effects[0]["optional"], true);
            assert_eq!(effects[1]["ifAdditional"], effects[0]["keyword"]);
            if kind == "TAP_OBJECTS" {
                assert!(
                    effects[0]["cost"][0]["selector"]
                        .to_string()
                        .contains("HASTE")
                );
                assert_eq!(effects[0]["cost"][0]["count"]["LITERAL"], 2);
            }
        }
        assert!(permission("if you control an Elf and pay four life").is_none());
        assert!(permission("by tapping two untapped creatures you control").is_none());
    }

    // REQ-ING-006. CR 702.22c. The granted restriction is
    // distinct from the filter on who receives the grant.
    #[test]
    fn req_ing_006_quality_banding_grant_preserves_both_filters() {
        let grants = |quality: &str| {
            parse(
                &format!(
                    r#"Green legendary creatures you control have "bands with other {quality}.""#
                ),
                "2",
                "2",
            )
        };
        let parsed = grants("red creatures").unwrap();
        let effect = &parsed["effects"][0];
        let recipients = effect["affected"].to_string();
        assert!(recipients.contains("Legendary") && recipients.contains("CONTROLLER"));
        let ability = &effect["modification"]["ability"];
        assert_eq!(ability["keyword"], "BANDING");
        let quality = &ability["params"]["bandsWithOther"];
        assert!(quality.to_string().contains("IS_CREATURE"));
        assert!(!quality.to_string().contains("Legendary"));
        assert!(grants("unknown things").is_none());
    }

    // REQ-ING-006. CR 609.4, 702.14.
    #[test]
    fn req_ing_006_landwalk_exception_validates_both_occurrences() {
        let exception = |a: &str, b: &str| {
            parse(
                &format!(
                    "Creatures with {a}walk can be blocked as though they didn't have {b}walk."
                ),
                "1",
                "3",
            )
        };
        let rule = exception("desert", "desert").unwrap();
        assert_eq!(rule["effects"][0]["ignoreLandwalk"], "Desert");
        assert!(exception("forest", "island").is_none());
        assert!(exception("vapor", "vapor").is_none());
        let attached = parse(
            "Enchanted creature gets +2/+3, has reach, and can block creatures with shadow as though they didn't have shadow.",
            "2","3").unwrap();
        assert_eq!(attached["effects"][2]["ignoreShadow"], true);
        assert_eq!(attached["effects"][2]["blockers"]["ref"], "ENCHANTED");
    }

    // REQ-ING-006, REQ-EVENT-002. CR 508.1g, 607.2h, 701.43d.
    #[test]
    fn req_ing_006_exert_and_activation_permissions_keep_their_scope() {
        let rule = |text: &str| {
            parse(text, "1", "2").unwrap_or_else(|| panic!("{text}"))["effects"][0].clone()
        };
        let exert = rule("You may exert Synthetic Prism as it attacks.");
        assert_eq!(exert["keyword"], "EXERT");
        assert_eq!(exert["optional"], true);
        assert!(exert["linkId"].is_null());
        assert_eq!(exert["standalone"], true);
        let permission = rule(
            "You may activate abilities of creatures you control as though those creatures had haste.",
        );
        assert_eq!(permission["action"], "ACTIVATION_HASTE");
        let group =
            rule("Other Werewolves and Wolves you control get +2/+3.")["affected"].to_string();
        assert!(
            group.contains("Werewolf") && group.contains("Wolf") && group.contains("SAME_AS"),
            "{group}"
        );
        assert!(
            parse(
                "You may exert Synthetic Prism as it attacks if the tide is high.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    /// REQ-ING-006. CR 508.1g, 701.43.
    #[test]
    fn req_ing_006_exerted_has_a_linked_optional_payment() {
        for action in [
            "draw two cards.",
            "it gets +3/+2 until end of turn.",
            "target creature can't block this turn.",
        ] {
            let input = record(
                &format!("You may exert Synthetic Prism as it attacks. When you do, {action}"),
                "2",
                "4",
            );
            let parsed = Grammar::new(
                RulesVocabulary::bundled().unwrap(),
                &TokenizerConfig::default(),
            )
            .parse(&input);
            assert!(parsed.fully_parsed(), "{action}: {:?}", parsed.abilities);
            let abilities = json!(parsed.abilities[0][0].ast);
            assert_eq!(abilities.as_array().unwrap().len(), 2);
            assert_eq!(abilities[0]["effects"][0]["keyword"], "EXERT");
            assert_eq!(abilities[0]["linkIds"], abilities[1]["linkIds"]);
            assert_eq!(abilities[1]["trigger"]["event"]["kind"], "EXERTED");
            assert_eq!(
                abilities[1]["trigger"]["event"]["filters"]["paidCost"],
                abilities[0]["effects"][0]["linkId"]
            );
            if action.starts_with("target") {
                assert_eq!(abilities[1]["targets"].as_array().unwrap().len(), 1);
            }
        }
        assert!(
            parse(
                "You may exert Synthetic Prism as it attacks. When you do, reticulate.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    // REQ-ING-006, REQ-ING-009, REQ-LAYER-003. CR 607.1.
    #[test]
    fn req_ing_006_choices_require_matching_unique_provider() {
        let ty = "As Synthetic Prism enters, choose a creature type.";
        let color = "As Synthetic Prism enters, choose a color.";
        let bonus = "Other creatures you control of the chosen type get +2/+1 and have haste.";
        let red = "Creatures of the chosen color get -1/-1.";
        let aura = parse("Enchanted creature has protection from green. This effect doesn't remove Synthetic Prism.","3","3").unwrap();
        assert_eq!(
            aura["effects"][0]["modification"],
            json!({"op":"AURA_PROTECTION","color":"green"})
        );
        assert!(parse("Equipped creature has protection from red. This effect doesn't remove Synthetic Prism.","3","3").is_none());
        let shield = "Enchanted creature has protection from the chosen color. This effect doesn't remove Synthetic Prism.";
        let paint = "Synthetic Prism is the chosen color.";
        let own = "Synthetic Prism is the chosen type in addition to its other types.";
        let cost = "Creature spells you cast of the chosen type cost {3} less to cast.";
        let entered = "Each other creature you control of the chosen type enters with an additional charge counter on it.";
        for (prefix, effect, success) in [
            (ty, entered, true),
            (color, entered, false),
            (color, shield, true),
            (ty, shield, false),
            (color, paint, true),
            (ty, paint, false),
            (ty, bonus, true),
            (ty, cost, true),
            (color, cost, false),
            (ty, own, true),
            (color, red, true),
            (color, bonus, false),
            (ty, red, false),
            (color, own, false),
            ("", own, false),
            (
                color,
                "Whenever you cast a spell of the chosen color, draw a card.",
                true,
            ),
            (
                ty,
                "Whenever you cast a spell of the chosen color, draw a card.",
                false,
            ),
            (
                ty,
                "Whenever a creature of the chosen type you control enters, draw a card.",
                true,
            ),
            (
                color,
                "Whenever a creature you control of the chosen type enters, draw a card.",
                false,
            ),
            (
                ty,
                "Whenever another creature you control of the chosen type enters, draw a card.",
                true,
            ),
        ] {
            let input = record(&format!("{prefix}\n{effect}"), "1", "1");
            let parsed = Grammar::new(
                RulesVocabulary::bundled().unwrap(),
                &TokenizerConfig::default(),
            )
            .parse(&input);
            let line = parsed.abilities[0].last().unwrap();
            assert_eq!(line.residue.is_empty(), success, "{prefix} {effect}");
            assert_eq!(line.ast.is_empty(), !success);
        }
    }

    // REQ-ING-006, REQ-LAYER-003. CR 502.3, 602.5, 613.6.
    #[test]
    fn req_ing_006_gates_and_group_membership() {
        let ast = |s: &str| parse(s, "2", "4").expect(s);
        let discount = ast(
            "Synthetic Prism costs {1} less to cast for each creature you attacked with this turn.",
        );
        assert_eq!(
            discount["effects"][0]["genericAmount"]["MEMORY"],
            "controller.declaredAttackers"
        );
        let guard = ast("Synthetic Prism gets +4/+1 as long as you have the city's blessing.");
        assert_eq!(
            guard["condition"]["lhs"]["MEMORY"],
            "controller.citysBlessing"
        );
        let died =
            ast("Synthetic Prism costs {3} less to cast for each creature that died this turn.");
        assert_eq!(
            died["effects"][0]["genericAmount"]["MATH"]["rhs"]["HISTORY"]["CREATURES_DIED_THIS_TURN"],
            json!({"where":{"pred":"IS_CREATURE"}})
        );
        let prior =
            ast("Synthetic Prism costs {1} less to cast if you've cast another spell this turn.");
        assert_eq!(
            prior["condition"]["lhs"]["HISTORY"]["SPELLS_CAST_THIS_TURN"]["player"]["ref"],
            "CONTROLLER"
        );
        let colors = ast("Synthetic Prism is all colors.");
        assert_eq!(colors["effects"][0]["isCDA"], true);
        assert_eq!(
            colors["effects"][0]["modification"]["colors"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        let types = ast("Synthetic Prism is also a Frog, Treefolk, and Wizard.");
        assert_eq!(
            types["effects"][0]["modification"]["subtypes"],
            json!(["Frog", "Treefolk", "Wizard"])
        );
        assert!(parse("Synthetic Prism is also a Frog and an artifact.", "1", "1").is_none());
        let animate = ast(
            "Enchanted artifact is a creature with base power and toughness 3/7 in addition to its other types.",
        );
        assert_eq!(animate["effects"][0]["modification"]["op"], "ADD_TYPES");
        assert_eq!(animate["effects"][1]["affected"]["sameAsLayer"], "4");
        let disable = ast("Enchanted creature's activated abilities can't be activated.");
        assert_eq!(disable["effects"][0]["objects"]["ref"], "ENCHANTED");
        let shape = ast(
            "Enchanted creature loses all abilities and is a blue Frog creature with base power and toughness 1/2.",
        );
        assert_eq!(shape["effects"][0]["affected"]["sameAsLayer"], "4");
        assert_eq!(
            shape["effects"][1]["modification"]["subtypes"],
            json!(["Frog"])
        );
        assert_eq!(shape["effects"][2]["modification"]["toughness"], 2);
        assert_eq!(shape["effects"][3]["modification"]["colors"], json!(["U"]));
        let loss = ast("Enchanted creature loses flying and trample.");
        assert_eq!(loss["effects"][1]["modification"]["keyword"], "TRAMPLE");
        let guard = ast("Equipped creature gets +3/+0 as long as it's attacking.");
        assert_eq!(
            guard["condition"]["lhs"]["COUNT"]["conditions"][0]["ref"],
            "EQUIPPED"
        );
        let threshold = ast(
            "As long as there are four or more mana values among cards in your graveyard, Synthetic Prism gets +1/+1.",
        );
        assert_eq!(
            threshold["condition"]["lhs"]["DISTINCT"]["attr"],
            "MANA_VALUE"
        );
        let flag = ast("As long as you're the monarch, Synthetic Prism has flying.");
        assert_eq!(flag["condition"]["lhs"]["MEMORY"], "controller.monarch");
        let marked =
            ast("Equipped creature gets +2/+2 as long as it has three or more counters on it.");
        assert_eq!(marked["condition"]["lhs"]["MEMORY"], "attachment.counters");
        let types = ast("Instant and sorcery spells you cast cost {2} less to cast.");
        assert_eq!(types["effects"][0]["objects"]["conditions"][0]["op"], "OR");
        let flying = ast("Creature spells with flying you cast cost {2} less to cast.");
        assert!(
            flying["effects"][0]["objects"]
                .to_string()
                .contains("FLYING")
        );
        let origin = ast("Spells you cast from your graveyard cost {2} less to cast.");
        assert_eq!(origin["effects"][0]["castFrom"], "YOUR_GRAVEYARD");
        let order = ast("The second spell you cast each turn costs {2} less to cast.");
        assert_eq!(order["condition"]["rhs"]["LITERAL"], 1);
        for (ordinal, label, group) in [
            (1, "first", "instant or sorcery"),
            (2, "second", "legendary creature"),
            (1, "first", "face-down creature"),
        ] {
            let line =
                format!("The {label} {group} spell you cast each turn costs {{4}} less to cast.");
            let price = ast(&line);
            assert_eq!(price["effects"][0]["castOrdinal"], ordinal, "{line}");
            assert_eq!(price["effects"][0]["objects"]["zones"][0], "STACK");
            assert!(price.get("condition").is_none());
            if group.starts_with("face-down") {
                assert!(
                    price["effects"][0]["objects"]
                        .to_string()
                        .contains("FACE_DOWN")
                );
            }
        }
        let turns = ast("During turns other than yours, spells you cast cost {1} less to cast.");
        assert_eq!(turns["condition"]["rhs"]["LITERAL"], 0);
        let party = ast("This spell costs {1} less to cast for each creature in your party.");
        assert_eq!(
            party["effects"][0]["genericAmount"]["MEMORY"],
            "controller.partySize"
        );
        let power = ast(
            "This spell costs {X} less to cast, where X is the greatest power among creatures you control.",
        );
        assert_eq!(
            power["effects"][0]["genericAmount"]["MEMORY"],
            "controller.greatestPower"
        );
        let devotion = ast("This creature gets +X/+X, where X is your devotion to red and blue.");
        assert_eq!(
            devotion["effects"][0]["modification"]["power"]["PLAYER_ATTR"]["attr"]["DEVOTION"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let gate = ast("This creature gets +2/+3 as long as you control an artifact.");
        assert_eq!(gate["condition"]["pred"], "CONTROLS");
        let turn = ast("During your turn, this creature has reach.");
        assert_eq!(turn["condition"]["lhs"]["MEMORY"], "turn.controllerActive");
        let threshold = ast(
            "As long as there are seven or more cards in your graveyard, this creature has trample.",
        );
        assert_eq!(
            threshold["condition"]["lhs"]["COUNT"]["zones"],
            json!(["GRAVEYARD"])
        );
        let lock = ast("Creatures without flying get +2/+1 and have flying.");
        assert_eq!(lock["effects"][0]["affected"]["sameAsLayer"], "6");
        let stop = ast(
            "Enchanted creature can't attack or block, and its activated abilities can't be activated.",
        );
        assert_eq!(stop["effects"][2]["action"], "ACTIVATE");
        assert_eq!(stop["effects"][2]["objects"]["ref"], "ENCHANTED");
        for join in [", and ", ". "] {
            let restriction = ast(&format!(
                "Enchanted permanent can't attack, block, or crew Vehicles{join}its activated abilities can't be activated unless they're mana abilities."
            ));
            let effects = &restriction["effects"];
            assert_eq!(effects[0]["method"], "CREW");
            assert_eq!(effects[0]["creatures"]["ref"], "ENCHANTED");
            assert_eq!(effects[1]["rule"], "CANT_ATTACK");
            assert_eq!(effects[2]["rule"], "CANT_BLOCK");
            assert_eq!(effects[3]["exceptManaAbilities"], true);
        }
        for line in [
            "Enchanted creature can't attack or block, and its activated abilities with {T} in their costs can't be activated.",
            "Creatures with flying can't attack or block, and their activated abilities with {T} in their costs can't be activated.",
            "Activated abilities of creatures you control with {T} in their costs can't be activated.",
        ] {
            let parsed = ast(line);
            assert_eq!(
                parsed["effects"].as_array().unwrap().last().unwrap()["tapSymbolOnly"],
                true,
                "{line}"
            );
        }
        let crew = ast("Vehicles you control have crew 2.");
        assert_eq!(
            crew["effects"][0]["modification"]["ability"]["keyword"],
            "CREW"
        );
        let untap = ast("Enchanted land doesn't untap during its controller's untap step.");
        assert_eq!(untap["effects"][0]["untaps"], false);
        let cost = ast("This spell costs {2} less to cast for each artifact you control.");
        assert_eq!(cost["effects"][0]["genericAmount"]["MATH"]["op"], "MUL");
        let cost = ast("This spell costs {3} less to cast if you control a land.");
        assert_eq!(cost["condition"]["pred"], "CONTROLS");
        let cost = ast(
            "This spell costs {X} less to cast, where X is the number of creatures you control.",
        );
        assert_eq!(
            cost["effects"][0]["genericAmount"]["COUNT"]["zones"],
            json!(["BATTLEFIELD"])
        );
        let state = ast("As long as this creature is equipped, it has flying.");
        assert_eq!(state["condition"]["lhs"]["MEMORY"], "source.equipment");
        let aura = ast("As long as enchanted permanent is a creature, it gets +2/+3.");
        assert_eq!(aura["effects"][0]["affected"]["ref"], "ENCHANTED");
        let attached = ast("This creature gets +2/+1 for each Aura attached to it.");
        assert_eq!(
            attached["effects"][0]["modification"]["toughness"]["MEMORY"],
            "source.auras"
        );
        let cap = ast("This creature can't be blocked by more than one creature.");
        assert_eq!(cap["effects"][0]["maxBlockers"], 1);
        let bound = ast("This creature can't be blocked except by three or more creatures.");
        assert_eq!(bound["effects"][0]["minBlockers"], 3);
        for line in [
            "It has flying.",
            "This spell costs {X} less to cast.",
            "This spell costs {1} less to cast, where X is the number of creatures you control.",
            "As long as this creature is tapped, it has reach as long as you control a land.",
            "Creatures with power 2 or less get +3/+3.",
            "This creature gets +2/+3 as long as this creature was cast with imaginary mana.",
            "Enchanted creature doesn't untap during your untap step.",
        ] {
            assert!(parse(line, "2", "4").is_none(), "{line}");
        }
    }

    // REQ-ING-006/008. CR 604.3, 613.4a. Keep operand references and signs.
    #[test]
    fn req_ing_006_composite_stats_and_grant_parameters() {
        let formula =
            |s: &str| parse(s, "*", "*").expect(s)["effects"][0]["modification"]["power"].clone();
        let count = formula(
            "Synthetic Prism's power and toughness are each equal to twice the number of charge counters on it.",
        );
        assert_eq!(count["MATH"]["op"], "MUL");
        assert_eq!(count["MATH"]["rhs"]["ATTR"]["attr"]["COUNTERS"], "charge");
        let both = formula(
            "Synthetic Prism's power and toughness are each equal to the number of creatures you control plus the number of lands you control.",
        );
        assert_eq!(both["MATH"]["op"], "ADD");
        let life =
            formula("Synthetic Prism's power and toughness are each equal to your life total.");
        assert_eq!(life["PLAYER_ATTR"]["attr"], "LIFE");
        let ast = |s: &str| parse(s, "3", "3").expect(s)["effects"].clone();
        let stats =
            ast("Equipped creature gets +X/-X, where X is the number of lands you control.");
        assert_eq!(
            stats[0]["modification"]["toughness"]["MATH"]["lhs"]["LITERAL"],
            -1
        );
        for (s, k) in [
            ("Equipped creature has ward {2}.", "WARD"),
            ("Enchanted creature has protection from red.", "PROTECTION"),
            (
                "Equipped creature has protection from artifacts and from each color.",
                "PROTECTION",
            ),
            (
                "Equipped creature has protection from elves, from wolves, and from mice.",
                "PROTECTION",
            ),
        ] {
            let ability = &ast(s)[0]["modification"]["ability"];
            assert_eq!(ability["keyword"], k);
            assert!(!ability["params"].is_null());
        }
        let quoted =
            ast(r#"Enchanted creature has "Whenever this creature attacks, draw a card.""#);
        assert_eq!(quoted[0]["modification"]["ability"]["kind"], "TRIGGERED");
        assert!(
            parse(
                r#"Enchanted creature has "Whenever Synthetic Prism attacks, draw a card.""#,
                "2",
                "4"
            )
            .is_none()
        );
        let on_it = ast("Equipped creature gets +1/+1 for each charge counter on it.");
        assert_eq!(on_it[0]["modification"]["power"]["ATTR"]["ref"], "EQUIPPED");
        let on_source =
            ast("Equipped creature gets +1/+1 for each charge counter on this permanent.");
        assert_eq!(on_source[0]["modification"]["power"]["ATTR"]["ref"], "SELF");
        let aura = ast("Enchanted creature gets +2/+2 for each Aura and Equipment attached to it.");
        assert_eq!(
            aura[0]["modification"]["power"]["MATH"]["rhs"]["MEMORY"],
            "attachment.auraOrEquipment"
        );
        assert!(
            parse(
                "Creatures get +1/+1 for each charge counter on it.",
                "2",
                "4"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_entry_choice_fixes_the_number_of_different_kinds() {
        for (choice, n, kinds) in [
            (
                "a trample counter or a reach counter on it",
                1,
                json!(["trample", "reach"]),
            ),
            (
                "a charge, first strike, or menace counter on it",
                1,
                json!(["charge", "first strike", "menace"]),
            ),
            (
                "two different counters on it from among haste, vigilance, and flying",
                2,
                json!(["haste", "vigilance", "flying"]),
            ),
        ] {
            let line = format!("Synthetic Prism enters with your choice of {choice}.");
            let ast = parse(&line, "2", "3").expect(choice);
            let op = &ast["replaceWith"][0];
            assert_eq!(op["choice"]["candidates"]["ENUM"], kinds);
            assert_eq!(op["choice"]["min"]["LITERAL"], n);
            assert_eq!(op["choice"]["max"]["LITERAL"], n);
            assert_eq!(ast["replaceWith"][1]["set"]["counterKindFrom"], op["store"]);
        }
        assert!(parse("Synthetic Prism enters with your choice of a reach counter or a reach counter on it.", "1","3").is_none());
    }

    #[test]
    fn req_ing_006_counter_replacements_bind_recipient_and_kind() {
        let active=parse("If you would put one or more oil counters on an artifact you control, put twice that many oil counters on that artifact instead.","1","3").unwrap();
        assert_eq!(active["match"]["filters"]["byPlayer"]["ref"], "CONTROLLER");
        assert_eq!(active["match"]["filters"]["kind"], "oil");
        let reduced=parse("If one or more charge counters would be put on a land you control, that many charge counters minus two are put on it instead.","1","3").unwrap();
        assert_eq!(reduced["replaceWith"][0]["set"]["add"], -2);
        assert!(parse("If you would put one or more oil counters on a creature, put twice that many oil counters on that land instead.","1","2").is_none());
        let plus = parse("If one or more charge counters would be put on another artifact you control, that many plus three charge counters are put on it instead.", "1","1").unwrap();
        assert_eq!(plus["match"]["event"], "COUNTERS_PUT");
        assert_eq!(plus["match"]["filters"]["kind"], "charge");
        assert!(plus["match"]["affected"].to_string().contains("SAME_AS"));
        assert_eq!(plus["replaceWith"][0]["set"]["add"], 3);
        let twice = parse("If one or more counters would be put on a land you control, twice that many of each of those kinds of counters are put on that land instead.","2","3").unwrap();
        assert!(twice["match"].get("filters").is_none());
        assert_eq!(twice["replaceWith"][0]["set"]["multiply"], 2);
        for text in [
            "If one or more charge counters would be put on an artifact you control, twice that many shield counters are put on it instead.",
            "If one or more counters would be put on a land you control, twice that many of each of those kinds of counters are put on that creature instead.",
            "If one or more shield counters would be put on Synthetic Prism, twice that many shield counters are put on it instead and draw a card.",
        ] {
            assert!(parse(text, "1", "2").is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_006_entry_formula_preserves_the_full_selector() {
        for (quantity, key) in [
            (
                "the number of other creatures on the battlefield",
                "MATCHING_PERMANENTS",
            ),
            (
                "the number of creature cards in your graveyard",
                "MATCHING_GRAVEYARD",
            ),
            (
                "the amount of life you've gained this turn",
                "LIFE_GAINED_THIS_TURN",
            ),
            (
                "the total mana value of instant and sorcery cards in your graveyard",
                "MATCHING_GRAVEYARD",
            ),
            (
                "the greatest power among creatures you control",
                "MATCHING_PERMANENTS",
            ),
        ] {
            let line = format!(
                "Synthetic Prism enters tapped with X charge counters on it, where X is {quantity}."
            );
            let ast = parse(&line, "1", "1").expect(quantity);
            let set = &ast["replaceWith"][0]["set"];
            assert_eq!(set["counterMultiplier"], key);
            assert_eq!(set["tapped"], true);
            assert!(set.get("counterCountFrom").is_none());
            if quantity.contains("other") {
                assert!(set["counterFilter"].to_string().contains("SAME_AS"));
            }
            if quantity.contains("total") {
                assert_eq!(set["counterAggregate"], "SUM");
                assert_eq!(set["counterAttribute"], "MANA_VALUE");
            }
            if quantity.contains("greatest") {
                assert_eq!(set["counterAggregate"], "MAX");
                assert_eq!(set["counterAttribute"], "POWER");
            }
        }
        assert!(parse("Synthetic Prism enters with X charge counters on it, where X is the number of unknown objects.", "1","1").is_none());
    }

    #[test]
    fn req_ing_006_independent_condition_across_color_and_keyword_layers() {
        let ast = parse(r#"As long as there are three or more cards in your graveyard, this creature gets +2/+1, is green, and has "{2}: Draw a card.""#, "2", "2").unwrap();
        assert_eq!(ast["condition"]["lhs"]["COUNT"]["zones"][0], "GRAVEYARD");
        assert_eq!(ast["effects"][0]["affected"]["sameAsLayer"], "5");
        assert_eq!(ast["effects"][1]["modification"]["op"], "SET_COLORS");
        assert_eq!(
            ast["effects"][2]["modification"]["ability"]["kind"],
            "ACTIVATED"
        );
        assert!(
            parse(
                "As long as you control a red creature, this creature is blue.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_history_guards_scope_cast_attack_and_card_types() {
        for (text, expected) in [
            (
                "This creature gets +2/+3 as long as this creature was cast.",
                "WAS_CAST",
            ),
            (
                "This creature has haste and ward {2} as long as it was cast.",
                "WAS_CAST",
            ),
            (
                "As long as this creature attacked this turn, it has flying.",
                "attackedThisTurn",
            ),
            (
                "Equipped creature has reach as long as it attacked this turn.",
                "EQUIPPED",
            ),
            (
                "This creature has flying as long as an artifact card is in your graveyard.",
                "GRAVEYARD",
            ),
            (
                "This creature gets +1/+2 as long as you control another creature or a land.",
                "CONTROLS",
            ),
        ] {
            let ast = parse(text, "2", "3").unwrap_or_else(|| panic!("{text}"));
            assert!(ast["condition"].to_string().contains(expected), "{ast}");
        }
        assert!(
            parse(
                "Creatures you control have haste as long as it was cast.",
                "2",
                "3"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_trigger_keywords_and_controlled_leaders() {
        let grant = "Creatures of the chosen type have shroud.";
        assert!(parse(grant, "3", "4").is_none());
        let anchored = format!("{grant}\nAs Synthetic Prism enters, choose a creature type.");
        let ability = parse(&anchored, "3", "4").unwrap();
        assert_eq!(
            ability["effects"][0]["modification"]["ofChoice"],
            "chosenType"
        );
        let weapon = parse("Each Equipment you control has living weapon.", "3", "4").unwrap();
        assert_eq!(
            weapon["effects"][0]["modification"]["ability"]["keyword"],
            "LIVING_WEAPON"
        );
        for text in [
            "phasing",
            "evolve",
            "mentor",
            "training",
            "dethrone",
            "provoke",
            "banding",
            "extort",
            "outlast {2}{g}",
        ] {
            let clause = format!("Other creatures you control have {text}.");
            let ability = parse(&clause, "3", "4").unwrap_or_else(|| panic!("{clause}"));
            let keyword = ability["effects"][0]["modification"]["ability"]["keyword"]
                .as_str()
                .unwrap();
            assert_eq!(
                keyword,
                text.split_whitespace().next().unwrap().to_uppercase()
            );
        }
        for (desc, creature) in [("Commanders", false), ("Commander creatures", true)] {
            let clause = format!("{desc} you control have menace.");
            let affected = parse(&clause, "3", "4").unwrap()["effects"][0]["affected"].to_string();
            assert!(
                affected.contains("LEADER")
                    && affected.contains("CONTROLLED_BY")
                    && !affected.contains("OWNED_BY")
            );
            assert_eq!(affected.contains("IS_CREATURE"), creature);
        }
        assert!(parse("Other creatures you control have outlast flavor.", "3", "4").is_none());
    }

    /// REQ-ING-006. CR 903.3. Check ownership of the receiving creature.
    #[test]
    fn req_ing_006_leader_creature_grant_uses_ownership() {
        let ast = parse(
            r#"Leader creatures you own have "Whenever this creature attacks, draw a card.""#,
            "2",
            "1",
        )
        .unwrap();
        let effect = &ast["effects"][0];
        assert_eq!(effect["affected"]["conditions"][1]["kind"], "LEADER");
        assert_eq!(effect["affected"]["conditions"][2]["pred"], "OWNED_BY");
        assert_eq!(effect["modification"]["ability"]["kind"], "TRIGGERED");
        assert!(parse("Leader creatures you own on your turn get +3/+1.", "1", "1").is_none());
    }

    #[test]
    fn req_ing_006_singular_enchanted_subtype_binds_only_the_attachment() {
        for land in ["Island", "Mountain", "Forest", "Plains", "Swamp"] {
            let text = format!(
                "{{4}}: Enchanted {land} becomes a 2/5 blue Bird creature with vigilance until end of turn. It's still a land."
            );
            let ability = parse(&text, "1", "1").expect(land);
            let effects = ability["effect"][0]["effects"].as_array().unwrap();
            assert!(effects.len() >= 3);
            assert!(
                effects.iter().all(|e| e["affected"]["ref"] == "ENCHANTED"),
                "{ability}"
            );
        }
    }

    /// REQ-ING-006. CR 604.3a, 608.2h. A union counts a single
    /// object once. Independent zone counts are added.
    #[test]
    fn req_ing_006_disjoint_collections_and_plural_unions() {
        let sum=parse("Synthetic Prism's power and toughness are each equal to the number of wolves you control plus the number of wolf cards in your graveyard.","*","*").expect("joint zones");
        let expr = &sum["effects"][0]["modification"]["power"]["MATH"];
        assert_eq!(expr["op"], "ADD");
        assert_eq!(expr["lhs"]["COUNT"]["zones"][0], "BATTLEFIELD");
        assert_eq!(expr["rhs"]["COUNT"]["zones"][0], "GRAVEYARD");
        let single=parse("Synthetic Prism's toughness is equal to the number of elves, frogs, and/or bears you control.","5","*").expect("type union");
        let expr = &single["effects"][0]["modification"]["toughness"]["COUNT"];
        assert_eq!(expr["conditions"][0]["op"], "OR");
        assert_eq!(
            expr["conditions"][0]["conditions"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        let named=parse("Synthetic Prism gets +1/+2 for each other creature on the battlefield named Synthetic Prism.","1","2").expect("literal selector");
        let selector = named["effects"][0]["modification"]["power"].to_string();
        assert!(
            selector.contains("HAS_NAME") && selector.contains("SAME_AS"),
            "{selector}"
        );
        assert!(parse("Synthetic Prism's power is equal to the number of frogs, unsupportedtermxyz, and/or bears you control.","*","2").is_none());
    }

    /// REQ-ING-006. CR 611.3, 613.4c. The pronoun refers to the
    /// current beneficiary. A general group lacks one such reference.
    #[test]
    fn req_ing_006_counter_aggregate_does_not_count_bearers() {
        let aura = parse(
            "Enchanted creature gets +2/+1 for each charge counter on other creatures you control.",
            "1",
            "2",
        )
        .unwrap();
        let total = &aura["effects"][0]["modification"]["toughness"]["AGGREGATE"];
        assert_eq!(total["attr"], "COUNTERS");
        assert_eq!(total["counterKind"], "charge");
        assert!(total["selector"].to_string().contains("ENCHANTED"));
        let entry=parse("Synthetic Prism enters with a +1/+1 counter on it for each oil counter among other creatures you control.","1","2").unwrap();
        let set = &entry["replaceWith"][0]["set"];
        assert_eq!(set["counterSourceKind"], "oil");
        assert_eq!(set["counterKind"], "+1/+1");
        let cda = parse(
            "Synthetic Prism's power is equal to the number of counters on lands you control.",
            "*",
            "2",
        )
        .unwrap();
        let all = &cda["effects"][0]["modification"]["power"]["AGGREGATE"];
        assert_eq!(all["op"], "SUM");
        assert!(all.get("counterKind").is_none());
        assert!(parse("Synthetic Prism gets +2/+1 for each oil counter among other creatures you control except green ones.","1","2").is_none());
    }
    /// REQ-ING-006. CR 208.2.
    #[test]
    fn req_ing_006_mixed_stat_keeps_its_fixed_component() {
        let rule = |text: &str| {
            parse(text, "1", "2").unwrap_or_else(|| panic!("{text}"))["effects"][0]["modification"]
                .clone()
        };
        let m =
            rule("Equipped creature gets +X/+3, where X is the number of artifacts you control.");
        assert!(m["power"]["COUNT"].is_object());
        assert_eq!(m["toughness"], 3);
        let m = rule(
            "Enchanted creature gets +2/-X, where X is the number of cards in its controller's graveyard.",
        );
        assert_eq!(m["power"], 2);
        assert_eq!(
            m["toughness"]["MATH"]["rhs"]["PLAYER_ATTR"]["of"]["ref"],
            "ENCHANTED"
        );
        let m =
            rule("Equipped creature has base power and toughness X/5, where X is its mana value.");
        assert_eq!(m["power"]["ATTR"]["ref"], "EQUIPPED");
        assert_eq!(m["toughness"], 5);
        assert!(
            parse(
                "Creatures you control get +X/+3, where X is its mana value.",
                "1",
                "2"
            )
            .is_none()
        );
        assert!(
            parse(
                "Equipped creature gets +2/+3, where X is your life total.",
                "1",
                "2"
            )
            .is_none()
        );
    }
    /// REQ-ING-006, REQ-ING-008. CR 604.3.
    #[test]
    fn req_ing_006_variable_stat_preserves_literal_names_and_offsets() {
        let offset = "Synthetic Prism's power and toughness are each equal to 23 minus the highest life total among players.";
        let effect =
            &parse(offset, "23-*", "23-*").unwrap()["effects"][0]["modification"]["power"]["MATH"];
        assert_eq!(effect["op"], "SUB");
        assert_eq!(effect["rhs"]["MEMORY"], "game.maxLife");
        assert!(parse(offset, "23+*", "23+*").is_none());
        assert!(parse(offset, "23-*", "22-*").is_none());
        let named=parse("Synthetic Prism's toughness is equal to the number of creatures named Synthetic Prism on the battlefield.","1","*").unwrap();
        let names = named["effects"][0]["modification"]["toughness"].to_string();
        assert!(
            names.contains("HAS_NAME") && names.contains("Synthetic Prism"),
            "{names}"
        );
        let yard=parse("Synthetic Prism's power is equal to the number of other creature cards in your graveyard.","*","4").unwrap();
        let cards = yard["effects"][0]["modification"]["power"].to_string();
        assert!(
            cards.contains("SAME_AS") && cards.contains("NOT") && cards.contains("GRAVEYARD"),
            "{cards}"
        );
        let old = parse("Play with the top card of your library revealed.", "1", "2").unwrap();
        assert_eq!(
            old,
            parse(
                "You play with the top card of your library revealed.",
                "1",
                "2"
            )
            .unwrap()
        );
    }

    /// REQ-ING-006. CR 720.3, 702.169. Solve once on an end
    /// step. Solved abilities check the proper time for their kind.
    #[test]
    fn req_ing_006_cases_require_both_conditions() {
        let solve = parse("To solve — You control three or more artifacts.", "2", "1").unwrap();
        assert_eq!(solve["trigger"]["step"], "END");
        assert_eq!(solve["interveningIf"]["op"], "AND");
        assert!(solve["interveningIf"].to_string().contains("solved"));
        assert_eq!(solve["effect"][0]["kind"], "solved");
        for (text, scope) in [
            ("Creatures you control get +2/+1.", "condition"),
            (
                "{3}, Sacrifice Synthetic Prism: Draw two cards.",
                "activateOnlyIf",
            ),
            (
                "Whenever you cast a creature spell, you gain 3 life.",
                "condition",
            ),
        ] {
            let line = format!("Solved — {text}");
            let a = parse(&line, "2", "1").expect(&line);
            assert!(a[scope].to_string().contains("solved"), "{a}");
        }
        for bad in [
            "To solve — You control three or more artifacts overnight.",
            "Solved — Draw a card.",
            "To solve — A card is turned sideways.",
        ] {
            assert!(parse(bad, "1", "3").is_none(), "{bad}");
        }
    }

    /// REQ-ING-006. CR 702.178a. Speed gates the granted ability
    /// itself. Its trigger or replacement keeps its own full body.
    #[test]
    fn req_ing_006_speed_grants_typed_abilities() {
        for (text, kind) in [
            ("Synthetic Prism gets +2/+3 and has haste.", "STATIC"),
            (
                "At the beginning of your upkeep, you gain 2 life.",
                "TRIGGERED",
            ),
            (
                "If you would draw a card, draw two cards instead.",
                "REPLACEMENT",
            ),
            ("Artifact spells you cast cost {2} less to cast.", "STATIC"),
        ] {
            let a = parse(&format!("Max speed — {text}"), "2", "3").expect(text);
            let effect = &a["effects"][0];
            assert_eq!(a["condition"]["pred"], "PLAYER_HAS_MAX_SPEED", "{a}");
            assert_eq!(effect["layer"], "6");
            let grant = &effect["modification"]["ability"];
            assert_eq!(grant["kind"], kind);
            assert_ne!(grant["abilityId"], a["abilityId"]);
        }
        assert!(parse("Max speed — Gain 2 life.", "2", "3").is_none());
        assert!(
            parse(
                "Max speed — Synthetic Prism gets +1/+2 and gains unknown emissions.",
                "2",
                "3"
            )
            .is_none()
        );
    }

    /// REQ-ING-006. CR 122.1, 608.2h. The recipient and the
    /// object whose counters are read are the same target.
    #[test]
    fn req_ing_006_continuous_recipient_is_unambiguous() {
        let line = "Target creature gets +3/+2 until end of turn for each +1/+1 counter on it.";
        let a = parse(line, "1", "2").unwrap();
        let effect = &a["effect"][0]["effects"][0];
        let attr = &effect["modification"]["power"]["MATH"]["rhs"]["ATTR"];
        assert_eq!(attr["ref"], "TARGET", "{a}");
        assert_eq!(attr["slot"], effect["affected"]["slot"]);
        assert_eq!(attr["attr"]["COUNTERS"], "+1/+1");
        let ambiguous =
            "Creatures you control get +2/+2 until end of turn for each +1/+1 counter on it.";
        assert!(parse(ambiguous, "1", "2").is_none());
    }

    /// REQ-ING-006. CR 509.1g-h. "Beyond the first" is clamped to
    /// zero and cannot increase a negative boost if all blockers leave.
    #[test]
    fn req_ing_006_blocker_count_tracks_the_recipient() {
        for (line, excess) in [
            (
                "Whenever Synthetic Prism becomes blocked, it gets +2/+3 until end of turn for each creature blocking it.",
                false,
            ),
            (
                "Whenever Synthetic Prism becomes blocked, it gets -2/-2 until end of turn for each creature blocking it beyond the first.",
                true,
            ),
            (
                "Whenever a creature you control becomes blocked, it gets +3/+1 until end of turn for each creature blocking it.",
                false,
            ),
        ] {
            let a = parse(line, "2", "3").expect(line);
            let effect = &a["effect"][0]["effects"][0];
            let power = effect["modification"]["power"].to_string();
            assert!(power.contains("BLOCKER_COUNT"), "{a}");
            assert_eq!(power.contains("MAX"), excess);
            assert_eq!(power.contains("SUB"), excess);
        }
        assert!(parse("Draw a card for each creature blocking it.", "2", "3").is_none());
    }

    /// REQ-ING-006. CR 613.4, 903.8. Resolution may read the final
    /// power of multiple objects. A continuous bonus cannot depend
    /// recursively on those objects' modified power in this evaluator.
    #[test]
    fn req_ing_006_live_collection_keeps_rank_and_command_scope() {
        for line in [
            "Draw a card for each creature you control with power 5 or greater.",
            "You gain 2 life for each creature you control with power 5 or greater.",
        ] {
            let op = parse(line, "2", "3").expect(line).to_string();
            for part in ["COUNT", "POWER", "GE", "CONTROLLER", "LITERAL"] {
                assert!(op.contains(part), "{op}");
            }
        }
        for line in [
            "Creatures you control get +2/+1 for each time you've cast your leader from the command zone this game.",
            "Draw a card for each time you've cast your commander from the command zone this game.",
        ] {
            let op = parse(line, "2", "3").expect(line);
            assert!(op.to_string().contains("controller.commandCasts"), "{op}");
        }
        for bad in [
            "Creatures you control get +1/+1 for each creature you control with power 5 or greater.",
            "Draw a card for each time you've cast your leader this game.",
            "Draw a card for each time you've cast a creature from the command zone this game.",
        ] {
            assert!(parse(bad, "2", "3").is_none(), "{bad}");
        }
    }

    /// REQ-ING-006. CR 606.2, 605.1a. Even a loyalty ability
    /// producing mana must use the ordinary stack and timing checks.
    #[test]
    fn req_ing_006_quoted_loyalty_preserves_activation_kind() {
        for (noun, delta) in [
            ("Luminaries you control have", "+2"),
            ("Enchanted luminary has", "-4"),
            ("Equipped creature has", "0"),
        ] {
            let line = format!(r#"{noun} "[{delta}]: Add {{G}}.""#);
            let a = parse(&line, "1", "2").expect(&line);
            let ability = &a["effects"][0]["modification"]["ability"];
            assert_eq!(ability["isLoyalty"], true, "{a}");
            assert_ne!(ability["isManaAbility"], true);
            assert_eq!(ability["cost"][0]["cost"], "LOYALTY");
            assert_eq!(
                ability["cost"][0]["delta"]["LITERAL"],
                delta.parse::<i32>().unwrap()
            );
        }
        for symbol in ["1", "x", "+x", "{1}", "-4: Draw a card.", "+", ""] {
            let line = format!(r#"Equipped creature has "[{symbol}]: Draw a card.""#);
            assert!(parse(&line, "1", "2").is_none(), "{line}");
        }
    }

    /// REQ-ING-006. CR 614.12. Untapped changes an entry status.
    #[test]
    fn req_ing_006_group_entry_orientation_keeps_its_filter() {
        let a = parse("Lands you control enter untapped.", "1", "2").unwrap();
        assert_eq!(a["replaceWith"][0]["set"]["tapped"], false);
        for scope in ["Land", "CONTROLLER"] {
            assert!(a["match"]["affected"].to_string().contains(scope), "{a}");
        }
        let conditional = parse(
            "As long as Synthetic Prism is untapped, other permanents enter untapped.",
            "1",
            "2",
        )
        .unwrap();
        assert!(!conditional["condition"].is_null());
        assert!(
            conditional["match"]["affected"]
                .to_string()
                .contains("SELF")
        );
        assert!(
            parse(
                "Lands you control enter untapped except during combat.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    /// REQ-ING-006. CR 601.3b, 702.8. A class-wide timing rule
    /// differs from a permission to cast the source card itself.
    #[test]
    fn req_ing_006_flash_duration_keeps_scope() {
        let permanent = parse(
            "Any player may cast creature and enchantment spells as though they had flash.",
            "1",
            "3",
        )
        .unwrap();
        let timing = &permanent["effects"][0];
        assert_eq!(timing["players"]["players"], "ALL_PLAYERS");
        for ty in ["CREATURE", "Enchantment"] {
            assert!(timing["objects"].to_string().contains(ty), "{timing}");
        }
        for (line, duration) in [
            (
                "You may cast creature spells this turn as though they had flash.",
                "UNTIL_END_OF_TURN",
            ),
            (
                "Until your next turn, you may cast creature spells as though they had flash.",
                "UNTIL_YOUR_NEXT_TURN",
            ),
            (
                "{2}, {T}: You may cast creature spells this turn as though they had flash.",
                "UNTIL_END_OF_TURN",
            ),
        ] {
            let ability = parse(line, "1", "3").expect(line);
            let op = &ability["effect"][0];
            assert_eq!(op["duration"]["kind"], duration, "{ability}");
            assert_eq!(op["effects"][0]["kind"], "TIMING_PERMISSION");
            assert_eq!(op["effects"][0]["player"]["ref"], "CONTROLLER");
            assert_eq!(op["effects"][0]["objects"]["pred"], "IS_CREATURE");
        }
        for invalid in [
            "Any player may cast Synthetic Prism as though they had flash.",
            "You may cast spells this turn as though they had flash if you pay {3}.",
            "You may cast creature spells as though it had flash.",
        ] {
            assert!(parse(invalid, "1", "3").is_none(), "{invalid}");
        }
    }

    /// REQ-ING-006. CR 702.6, 702.161. Testing a keyword ignores its
    /// parameter, granting one must retain the parameter.
    #[test]
    fn req_ing_006_tested_keywords_do_not_permit_incomplete_grants() {
        for (noun, keyword) in [
            ("toxic", "TOXIC"),
            ("flashback", "FLASHBACK"),
            ("ward", "WARD"),
        ] {
            let line = format!("Creatures you control with {noun} have lifelink.");
            let a = parse(&line, "2", "1").expect(&line);
            let affected = a["effects"][0]["affected"].to_string();
            assert!(
                affected.contains("HAS_KEYWORD") && affected.contains(keyword),
                "{a}"
            );
            let invalid = format!("Creatures you control have {noun}.");
            assert!(parse(&invalid, "2", "1").is_none(), "{invalid}");
        }
        for rank in ["renown", "poisonous", "rampage", "mobilize"] {
            let line = format!("Other creatures you control have {rank} 3.");
            let a = parse(&line, "2", "1").expect(&line);
            let grant = &a["effects"][0]["modification"]["ability"];
            assert_eq!(grant["keyword"], rank.to_uppercase());
            assert_eq!(grant["params"]["n"], 3);
        }
        let a = parse(
            "Equipment you control have equip {0} as long as you control three or more artifacts.",
            "1",
            "2",
        )
        .unwrap();
        let grant = &a["effects"][0]["modification"]["ability"];
        assert_eq!(grant["keyword"], "EQUIP", "{a}");
        assert!(!grant["params"]["cost"].is_null(), "{a}");
        assert!(a.to_string().contains("COUNT"));
        for line in [
            "Equipment you control have equip.",
            "Equipment you control have equip {0} twice.",
            "Creatures you control with unlisted have flying.",
        ] {
            assert!(parse(line, "1", "2").is_none(), "{line}");
        }
    }

    /// REQ-ING-006. CR 109.2, 611.3a.
    #[test]
    fn req_ing_006_shared_count_tracks_the_beneficiary() {
        for (text, subject, attr) in [
            (
                "Equipped creature gets +2/+1 for each other creature you control that shares a creature type with it.",
                "EQUIPPED",
                "CREATURE_TYPE",
            ),
            (
                "Enchanted creature gets +1/+0 for each other creature on the battlefield that shares a color with it.",
                "ENCHANTED",
                "COLOR",
            ),
            (
                "Synthetic Prism gets +1/+3 for each other creature that shares a name with Synthetic Prism.",
                "SELF",
                "NAME",
            ),
        ] {
            let a = parse(text, "2", "4").unwrap_or_else(|| panic!("{text}"));
            let raw = a["effects"][0]["modification"]["power"].to_string();
            for needle in ["SHARES", "SAME_AS", subject, attr] {
                assert!(raw.contains(needle), "{raw}");
            }
        }
        assert!(parse("Creatures you control get +1/+1 for each other creature that shares a color with it.","2","4").is_none());
    }

    #[test]
    fn req_ing_006_opponent_poison_is_one_players_total() {
        let all = parse(
            "Synthetic Prism gets +2/+1 for each poison counter your opponents have.",
            "1",
            "2",
        )
        .unwrap();
        assert!(all.to_string().contains("opponent.totalPoison"));
        let ast = parse(
            "As long as an opponent has four or more poison counters, Synthetic Prism gets +3/+2.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(ast["condition"]["lhs"]["MEMORY"], "opponent.maxPoison");
        assert_eq!(ast["condition"]["rhs"]["LITERAL"], 4);
    }

    #[test]
    fn req_ing_006_attack_and_block_payment_is_not_a_prohibition() {
        let price = |text: &str| {
            parse(text, "1", "3").unwrap_or_else(|| panic!("{text}"))["effects"][0].clone()
        };
        let discount = price(
            "Creatures can't attack you or luminaries you control unless their controller pays {X} for each of those creatures, where X is the number of red artifacts you control.",
        );
        assert_eq!(discount["includeControlledLuminaries"], true);
        assert!(
            discount["genericAmount"]["COUNT"]
                .to_string()
                .contains("ARTIFACT")
                || discount["genericAmount"]["COUNT"]
                    .to_string()
                    .contains("Artifact")
        );
        let specific = price(
            "Creatures can't attack luminaries you control unless their controller pays {U/P} for each of those creatures.",
        );
        assert_eq!(specific["cost"][0]["mana"], "{U/P}");
        assert!(specific["attackTarget"].to_string().contains("Luminary"));
        let cost = price("Synthetic Prism can't attack unless you sacrifice two artifacts.");
        assert_eq!(cost["cost"][0]["cost"], "SACRIFICE");
        assert_eq!(cost["cost"][0]["count"]["LITERAL"], 2);
        let block = price(
            "Synthetic Prism can't block unless you return a land you control to its owner's hand.",
        );
        assert_eq!(block["cost"][0]["cost"], "RETURN_TO_HAND");
        for invalid in [
            "Synthetic Prism can't block unless you pay {X}.",
            "Creatures can't attack you unless their controller pays {X} for each of those creatures.",
            "Equipped creature can't attack unless you sacrifice a land.",
        ] {
            assert!(parse(invalid, "1", "2").is_none(), "{invalid}");
        }
        let ast = parse("Equipped creature can't attack or block unless its controller pays {2} for each charge counter on it.", "1","1").unwrap();
        for (i, kind) in ["ATTACK_COST", "BLOCK_COST"].into_iter().enumerate() {
            let rule = &ast["effects"][i];
            assert_eq!(rule["kind"], kind);
            assert_eq!(
                rule["genericAmount"]["MATH"]["rhs"]["ATTR"]["ref"],
                "EQUIPPED"
            );
        }
        let block = parse(
            "Synthetic Prism can't block creatures with power 4 or greater unless you pay {3}.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(block["effects"][0]["cost"][0]["mana"], "{3}");
        assert!(
            block["effects"][0]["attackers"]
                .to_string()
                .contains("POWER")
        );
        for text in [
            "Equipped creature can't attack unless you pay {2}.",
            "Synthetic Prism can't attack unless you pay {1} for each attacking creature.",
            "Synthetic Prism can't attack creatures unless you pay {2}.",
        ] {
            assert!(parse(text, "1", "1").is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_006_scoped_grants_keep_costs_types_and_choices() {
        let walk = parse(
            "As long as equipped creature is untapped, it has forestwalk and toxic 3.",
            "2",
            "1",
        )
        .unwrap();
        let granted = |i: usize| &walk["effects"][i]["modification"]["ability"];
        assert_eq!(granted(0)["keyword"], "LANDWALK");
        assert_eq!(granted(0)["params"]["types"], json!(["Forest"]));
        assert_eq!(granted(1)["keyword"], "TOXIC");
        assert_eq!(granted(1)["params"]["n"], 3);
        for line in [
            "{2}: Target creature gains protection from the color of your choice until end of turn.",
            "{1}: Choose a color. Creatures you control gain protection from the chosen color until end of turn.",
            "{3}: Until end of turn, creatures you control gain protection from a color of your choice.",
        ] {
            let a = parse(line, "1", "2").expect(line);
            assert_eq!(a["effect"][0]["op"], "REPEAT", "{a}");
            let choice = &a["effect"][0]["body"][0];
            assert_eq!(choice["op"], "CHOOSE_MODE", "{a}");
            assert_eq!(choice["modes"].as_array().unwrap().len(), 5);
            for m in choice["modes"].as_array().unwrap() {
                let change = &m["effect"][0];
                assert_eq!(change["duration"]["kind"], "UNTIL_END_OF_TURN");
                let k = &change["effects"][0]["modification"]["ability"];
                assert_eq!(k["keyword"], "PROTECTION");
                assert_eq!(k["params"]["from"][0]["value"]["name"], m["id"]);
            }
        }
        for line in [
            "Equipped creature has boardwalk.",
            "Enchanted creature has annihilator.",
            "{3}: Target creature gains protection from the chosen color until end of turn.",
        ] {
            assert!(parse(line, "1", "2").is_none(), "{line}");
        }
    }

    // REQ-ING-006. CR 506.5, 604.1. A broad attachment property
    // must not consume a contracted status or the prefix of "attacking alone".
    #[test]
    fn req_ing_006_contracted_status_preserves_the_whole_guard() {
        for (status, key) in [
            ("equipped", "equipment"),
            ("enchanted", "auras"),
            ("modified", "modified"),
        ] {
            for clause in ["has vigilance", "can't be blocked"] {
                let text = format!("Synthetic Prism {clause} as long as it's {status}.");
                let a = parse(&text, "4", "5").expect(&text);
                assert_eq!(a["condition"]["lhs"]["MEMORY"], format!("source.{key}"));
            }
        }
        let both = parse(
            "Synthetic Prism can't attack or block unless it's equipped.",
            "4",
            "5",
        )
        .unwrap();
        assert_eq!(both["condition"]["op"], "NOT");
        assert_eq!(
            both["condition"]["condition"]["lhs"]["MEMORY"],
            "source.equipment"
        );
        assert_eq!(both["effects"].as_array().unwrap().len(), 2);
        let alone = parse(
            "Enchanted creature can't be blocked as long as it's attacking alone.",
            "4",
            "5",
        )
        .unwrap();
        let tests = &alone["condition"]["conditions"];
        assert_eq!(
            tests[0]["lhs"]["COUNT"]["conditions"][0]["ref"],
            "ENCHANTED"
        );
        assert_eq!(tests[1]["lhs"]["COUNT"]["pred"], "ATTACKING");
        assert!(
            parse(
                "Synthetic Prism has haste as long as it's attacking alone or equipped.",
                "4",
                "5"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_attached_guard_requires_the_current_attachment() {
        for (guard, kind) in [
            ("an opponent controls equipped creature", "EACH_OPPONENT"),
            ("another player controls equipped creature", "NOT"),
            ("equipped creature is blocking alone", "BLOCKING"),
        ] {
            let line = format!("As long as {guard}, it gets +2/+3.");
            let ast = parse(&line, "1", "3").expect(guard);
            let condition = ast["condition"].to_string();
            assert!(
                condition.contains(kind) && condition.contains("EQUIPPED"),
                "{condition}"
            );
            assert_eq!(ast["effects"][0]["affected"]["ref"], "EQUIPPED");
        }
        for (guard, leaf) in [
            ("is untapped", "UNTAPPED"),
            ("is legendary", "HAS_SUPERTYPE"),
            ("is a Wizard or an Elf", "OR"),
            ("isn't red", "NOT"),
        ] {
            let line = format!("As long as equipped creature {guard}, it gets +3/+2.");
            let rule = parse(&line, "2", "1").expect(guard);
            let filter = &rule["condition"]["lhs"]["COUNT"];
            assert_eq!(filter["conditions"][0]["ref"], "EQUIPPED");
            assert!(filter["conditions"][1].to_string().contains(leaf));
            assert_eq!(rule["effects"][0]["affected"]["ref"], "EQUIPPED");
        }
        assert!(
            parse(
                "As long as equipped creature is legendary or an unknown kind, it gets +3/+2.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_aggregate_preserves_subject_and_characteristic() {
        for (phrase, op, attr) in [
            (
                "the total mana value of artifacts you control",
                "SUM",
                "MANA_VALUE",
            ),
            (
                "the greatest toughness among creatures on the battlefield",
                "MAX",
                "TOUGHNESS",
            ),
            (
                "the least power among other creatures you control",
                "MIN",
                "POWER",
            ),
            (
                "the highest mana value among creature cards in your graveyard",
                "MAX",
                "MANA_VALUE",
            ),
            (
                "the greatest mana value among creatures and luminaries you control",
                "MAX",
                "MANA_VALUE",
            ),
        ] {
            let line = format!("This spell costs {{X}} less to cast, where X is {phrase}.");
            let ast = parse(&line, "1", "1").expect(phrase);
            let value = &ast["effects"][0]["genericAmount"]["AGGREGATE"];
            assert_eq!(value["op"], op);
            assert_eq!(value["attr"], attr);
            let zone = if phrase.ends_with("graveyard") {
                "GRAVEYARD"
            } else {
                "BATTLEFIELD"
            };
            assert_eq!(value["selector"]["zones"][0], zone);
        }
        assert!(parse("This creature gets +X/+X, where X is the total mana value of artifacts you control.", "1", "2").is_some());
        // No dependency on this same layer can be silently discarded.
        assert!(
            parse(
                "This creature gets +X/+X, where X is the total power of creatures you control.",
                "1",
                "2"
            )
            .is_none()
        );
        assert!(parse("This spell costs {X} less to cast, where X is the greatest power among creatures you control with an unknown trait.", "1", "2").is_none());
    }

    /// REQ-ING-006, REQ-ING-010. CR 604.3. A missing or duplicate
    /// definition must not produce an apparently valid pair.
    #[test]
    fn req_ing_010_independent_variable_stats() {
        use fineprint_dsl::card::SupportStatus;
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let p = "Synthetic Prism's power is equal to the number of artifacts you control.";
        let t = "Synthetic Prism's toughness is equal to the number of cards in your hand.";
        for (text, complete) in [
            (format!("{t}\n{p}"), true),
            (format!("{p}\n{t}"), true),
            (format!("{p}\n{p}"), false),
            (format!("{p}\n{t}\n{p}"), false),
            (p.to_string(), false),
        ] {
            let source = record(&text, "*", "*");
            assert_eq!(grammar.parse(&source).fully_parsed(), complete, "{text}");
            let built = crate::status::build(
                &[source],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let card = built.definitions.values().next().unwrap();
            assert_eq!(
                card.support_status == SupportStatus::AutoParsed,
                complete,
                "{text}: {:?}",
                card.known_gaps
            );
            if complete {
                assert!(card.faces[0].power.is_none() && card.faces[0].toughness.is_none());
                crate::tests::run_smoke(card).unwrap();
            }
        }
    }

    // REQ-ING-008/010, REQ-LAYER-001. CR 604.3. Registration and a live
    // trial exercise the same expression that accepted the printed stars.
    #[test]
    fn req_ing_010_trial_variable_stats() {
        use fineprint_dsl::card::SupportStatus;
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let text = "Synthetic Prism's power and toughness are each equal to the number of creatures you control.";
        for (printed, expected) in [("*", true), ("?", false), ("1+*", false)] {
            let built = crate::status::build(
                &[record(text, printed, "*")],
                &grammar,
                &Default::default(),
                &Default::default(),
            )
            .unwrap();
            let card = built.definitions.values().next().unwrap();
            assert_eq!(
                card.support_status == SupportStatus::AutoParsed,
                expected,
                "{printed}: {:?}",
                card.known_gaps
            );
            if expected {
                assert!(card.faces[0].power.is_none());
                assert!(card.faces[0].toughness.is_none());
                crate::tests::run_smoke(card).unwrap();
            }
        }
    }

    // REQ-ING-006/008, REQ-LAYER-001. CR 604.3, 613.4a.
    #[test]
    fn req_ing_006_008_stats_need_a_matching_formula() {
        for (text, key) in [
            (
                "the total number of cards in all players' hands",
                "game.handTotal",
            ),
            (
                "the number of cards in the hand of the opponent with the most cards in hand",
                "opponent.largestHand",
            ),
        ] {
            let cda = parse(
                &format!("Synthetic Prism's power and toughness are each equal to {text}."),
                "*",
                "*",
            )
            .unwrap();
            assert_eq!(cda["effects"][0]["modification"]["power"]["MEMORY"], key);
        }
        for text in [
            "other creatures on the battlefield",
            "artifacts and/or enchantments you control",
            "creatures on the battlefield with flying",
        ] {
            let cda = parse(
                &format!("Synthetic Prism's power is equal to the number of {text}."),
                "*",
                "3",
            )
            .unwrap();
            assert_eq!(
                cda["effects"][0]["modification"]["power"]["COUNT"]["zones"],
                json!(["BATTLEFIELD"])
            );
        }
        let text = "Synthetic Prism's power and toughness are each equal to the number of artifacts you control.";
        let cda = parse(text, "*", "*").expect("defining formula");
        let effect = &cda["effects"][0];
        assert_eq!(effect["layer"], "7a");
        assert_eq!(effect["isCDA"], true);
        assert_eq!(
            effect["modification"]["power"]["COUNT"]["zones"],
            json!(["BATTLEFIELD"])
        );
        assert_eq!(
            effect["modification"]["power"],
            effect["modification"]["toughness"]
        );
        for (p, t) in [("1+*", "*"), ("*", "3"), ("?", "*"), ("X", "X"), ("2", "2")] {
            assert!(parse(text, p, t).is_none());
        }
        let power =
            "Synthetic Prism's power is equal to the number of creature cards in your graveyard.";
        let stats = &parse(power, "*", "4").unwrap()["effects"][0]["modification"];
        assert_eq!(stats["power"]["COUNT"]["zones"], json!(["GRAVEYARD"]));
        assert_eq!(stats["toughness"], 4);
        assert!(parse(power, "*", "*").is_none());
        let toughness =
            "Synthetic Prism's toughness is equal to 3 plus the number of cards in your hand.";
        let expr =
            &parse(toughness, "1", "3+*").unwrap()["effects"][0]["modification"]["toughness"];
        assert_eq!(expr["MATH"]["op"], "ADD");
        assert_eq!(expr["MATH"]["rhs"]["COUNT"]["zones"], json!(["HAND"]));
        assert!(parse(toughness, "1", "2+*").is_none());
    }

    // REQ-ING-006/008, REQ-LAYER-003. CR 611.3, 613.1f, 613.4c.
    #[test]
    fn req_ing_006_008_all_attached_changes_or_residue() {
        let changes = |text: &str| parse(text, "2", "3").unwrap()["effects"].clone();
        let all = changes("Equipped creature gets +2/+1 and is every creature type.");
        assert_eq!(all[0]["affected"]["sameAsLayer"], "4");
        assert_eq!(all[1]["affected"]["ref"], "EQUIPPED");
        let subtypes = all[1]["modification"]["subtypes"].as_array().unwrap();
        assert!(subtypes.contains(&json!("Warrior")) && !subtypes.contains(&json!("Forest")));
        let cda = changes("This creature is every creature type.");
        assert_eq!(cda[0]["isCDA"], true);
        assert_eq!(cda[0]["modification"], all[1]["modification"]);
        let land = changes("Enchanted land is an Island.");
        assert_eq!(
            land[0]["modification"],
            json!({"op":"SET_TYPES","subtypes":["Island"]})
        );
        assert!(parse("Equipped creature is a Forest.", "2", "3").is_none());
        let joined = changes(
            "This creature gets +1/+0 for each instant and/or sorcery card in your graveyard.",
        );
        assert!(joined.to_string().contains("Sorcery"));
        let effects = changes(
            "Equipped creature gets +2/-1 for each land you control and has vigilance and trample.",
        );
        assert_eq!(effects.as_array().unwrap().len(), 3);
        for part in effects.as_array().unwrap() {
            assert_eq!(part["affected"]["ref"], "EQUIPPED");
        }
        assert_eq!(
            effects[0]["modification"]["toughness"]["MATH"]["lhs"]["LITERAL"],
            -1
        );
        assert_ne!(
            effects[1]["modification"]["ability"]["abilityId"],
            effects[2]["modification"]["ability"]["abilityId"]
        );
        let granted = changes("Enchanted land has \"{T}: Add {R}{G}.\"");
        assert_eq!(granted[0]["modification"]["ability"]["kind"], "ACTIVATED");
        for text in [
            "Equipped creature gets +1/+1 for each land you control unless something.",
            "Enchanted land has \"{T}: Add {G}, then reticulate.\"",
            "Equipped creature has trample, vigilance, and a mystery.",
            "Enchanted creature gets +3/+3 and has flying for each land you control.",
        ] {
            assert!(parse(text, "2", "3").is_none(), "{text}");
        }
    }

    // REQ-ING-006, REQ-LAYER-003. CR 508.1, 509.1.
    #[test]
    fn req_ing_006_combat_selects_the_restricted_side() {
        let rules = |text: &str| {
            parse(text, "2", "4").unwrap_or_else(|| panic!("{text}"))["effects"].clone()
        };
        let gated = parse("This creature can't block unless it is tapped.", "2", "3").unwrap();
        assert_eq!(
            gated["condition"],
            json!({"op":"NOT","condition":{"pred":"TAPPED"}})
        );
        assert_eq!(gated["effects"][0]["kind"], "BLOCK_RESTRICTION");
        for noun in ["Enchanted", "Equipped", "Modified"] {
            let group = rules(&format!("{noun} creatures you control get +2/+2."));
            assert_eq!(group[0]["affected"]["op"], "AND");
            assert!(
                group[0]["affected"]
                    .to_string()
                    .contains(&noun.to_ascii_uppercase())
            );
        }
        let blocked = rules("This creature can't be blocked by creatures with greater power.");
        assert_eq!(blocked[0]["blockers"]["value"]["ATTR"]["ref"], "SELF");
        assert_eq!(blocked[0]["blockers"]["cmp"], "GT");
        assert_eq!(
            rules("Enchanted creature can't be blocked by creatures with horsemanship.")[0]["blockers"]
                ["keyword"],
            "HORSEMANSHIP"
        );
        let deny = rules("This creature can't have counters put on it.");
        assert_eq!(deny[0]["action"], "PUT_COUNTERS");
        assert!(deny[0].get("counterKind").is_none());
        assert_eq!(
            rules("Creatures you control can't have -1/-1 counters put on them.")[0]["counterKind"],
            "-1/-1"
        );
        let poison = rules("You can't get poison counters.");
        assert_eq!(poison[0]["players"]["ref"], "CONTROLLER");
        assert_eq!(poison[0]["counterKind"], "poison");
        assert_eq!(
            rules("Counters can't be put on artifacts, creatures, or lands.")[0]["objects"]["op"],
            "OR"
        );
        assert!(parse("This creature can't have counters put on them.", "1", "2").is_none());
        let disallow = rules(
            "This creature can't attack if defending player controls an untapped creature with power 4 or greater.",
        );
        assert_eq!(
            disallow[0]["attackTarget"]["defendingPlayer"]["pred"],
            "CONTROLS"
        );
        let bargain = rules("This spell costs {3} less to cast if it's bargained.");
        assert_eq!(bargain[0]["ifAdditional"], "BARGAIN");
        assert!(
            parse(
                "Spells you cast cost {3} less to cast if it's bargained.",
                "1",
                "1"
            )
            .is_none()
        );
        let alone = parse(
            "This creature can't be blocked as long as it's attacking alone.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(alone["condition"]["conditions"][0]["pred"], "ATTACKING");
        assert_eq!(alone["condition"]["conditions"][1]["cmp"], "EQ");
        assert_eq!(
            alone["condition"]["conditions"][1]["lhs"]["COUNT"]["pred"],
            "ATTACKING"
        );
        let evasive =
            rules("This creature can't be blocked except by creatures with flying or reach.");
        assert_eq!(evasive[0]["blockedOnlyBy"]["op"], "OR");
        for kinds in [
            "artifact creatures and/or white creatures",
            "Walls and/or creatures with flying",
            "black and/or red creatures",
        ] {
            let ability = parse(
                &format!("This creature can't be blocked except by {kinds}."),
                "1",
                "1",
            )
            .unwrap();
            let only = &ability["effects"][0]["blockedOnlyBy"];
            assert_eq!(only["zones"], json!(["BATTLEFIELD"]));
            assert!(
                only["op"] == "OR"
                    || only["conditions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|p| p["op"] == "OR")
            );
        }
        let state = parse(
            "As long as this creature is monstrous, it has trample.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(state["condition"]["kind"], "Monstrous");
        let linked = parse(
            "As long as Synthetic Prism is attached to a creature, it gets +2/+1.",
            "1",
            "1",
        )
        .unwrap();
        assert!(linked["condition"].to_string().contains("ATTACHED_TO"));
        let leader = parse(
            "As long as you control your leader, this creature gets +1/+2.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(
            leader["condition"]["lhs"]["MEMORY"],
            "controller.controlsOwnLeader"
        );
        let entries=parse("This creature gets +2/+1 as long as two or more nonland permanents entered the battlefield under your control this turn.","2","3").unwrap();
        assert!(
            entries["condition"]
                .to_string()
                .contains("PERMANENTS_ENTERED_THIS_TURN")
        );
        let fresh = parse(
            "This creature has vigilance as long as it entered this turn.",
            "1",
            "1",
        )
        .unwrap();
        assert_eq!(fresh["condition"]["pred"], "ENTERED_THIS_TURN");
        let large = rules(
            "This creature can't attack or block unless you control another creature with power 4 or greater.",
        );
        assert_eq!(large.as_array().unwrap().len(), 2);
        let unless = parse(
            "This creature can't attack unless you control another artifact.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(unless["condition"]["op"], "NOT");
        let modified = parse(
            "This creature has flying as long as it's modified.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(modified["condition"]["lhs"]["MEMORY"], "source.modified");
        let attack = rules("This creature can't attack unless defending player controls a land.");
        assert_eq!(
            attack[0]["attackTarget"]["defendingPlayer"]["condition"]["pred"],
            "CONTROLS"
        );
        let block = rules(
            "This creature can't be blocked as long as defending player controls a creature.",
        );
        assert_eq!(block[0]["defendingPlayer"]["pred"], "CONTROLS");
        let both = rules("Enchanted creature can't attack or block.");
        assert_eq!(both[0]["attackers"]["ref"], "ENCHANTED");
        assert_eq!(both[1]["blockers"]["ref"], "ENCHANTED");
        let allow = rules("Equipped creature can be blocked only by creatures without reach.");
        assert_eq!(allow[0]["attackers"]["ref"], "EQUIPPED");
        assert_eq!(allow[0]["blockedOnlyBy"]["condition"]["keyword"], "REACH");
        let bypass = rules(
            "You may have Synthetic Prism assign its combat damage as though it weren't blocked.",
        );
        assert_eq!(bypass[0]["assignment"], "MAY_AS_UNBLOCKED");
        let tough = rules(
            "Each creature you control with toughness greater than its power assigns combat damage equal to its toughness rather than its power.",
        );
        assert_eq!(tough[0]["ifGreater"], true);
        let tough = rules(
            "Enchanted creature gets +0/+1 and assigns combat damage equal to its toughness rather than its power.",
        );
        assert_eq!(tough[1]["objects"]["ref"], "ENCHANTED");
        let limit = rules("No more than three creatures can attack you each combat.");
        assert_eq!(limit[0]["maxAttackers"], 3);
        assert_eq!(limit[0]["attackTarget"]["ref"], "CONTROLLER");
        let group = rules(
            "Each opponent must attack you or a luminary you control with at least one creature each combat if able.",
        );
        assert_eq!(group[0]["perDeclaration"], true);
        assert_eq!(group[0]["players"]["ref"], "EACH_OPPONENT");
        assert_eq!(group[0]["includeControlledLuminaries"], true);
        let both = rules("This creature attacks or blocks each combat if able.");
        assert_eq!(both[0]["kind"], "BLOCK_REQUIREMENT");
        assert_eq!(both[1]["kind"], "ATTACK_REQUIREMENT");
        let extra = rules("This creature can block an additional three creatures each combat.");
        assert_eq!(extra[0]["additional"], 3);
        let tax = rules(
            "Creatures can't attack luminaries you control unless their controller pays {3} for each creature they control that's attacking a luminary you control.",
        );
        assert_eq!(tax[0]["kind"], "ATTACK_COST");
        assert!(
            parse(
                "Each opponent must attack with at least two creatures each combat if able.",
                "2",
                "3"
            )
            .is_none()
        );
        let capacity = rules("This creature can block two additional creatures each combat.");
        assert_eq!(capacity[0]["additional"], 2);
        let goad = rules("Enchanted creature gets +1/+2 and is goaded.");
        assert_eq!(goad[1]["goaded"], true);
        let one = rules("This creature must be blocked if able.");
        assert_eq!(one[0]["perAttacker"], true);
        let filtered = rules("All creatures with flying able to block this creature do so.");
        assert!(filtered[0]["blockers"].is_object());
        let reach = rules("This creature can block red creatures as though it had reach.");
        assert_eq!(reach[0]["asReach"], true);
        assert!(reach[0]["attackers"].is_object());
        let untapped =
            rules("Tapped creatures you control can block as though they were untapped.");
        assert_eq!(untapped[0]["asUntapped"], true);
        let haste = rules("Enchanted creature can attack as though it had haste.");
        assert_eq!(haste[0]["ignore"], "SUMMONING_SICKNESS");
        assert!(
            parse(
                "This creature can block as though it had vigilance.",
                "1",
                "2"
            )
            .is_none()
        );
        let all = rules("All creatures able to block this creature do so.");
        assert!(all[0].get("perAttacker").is_none());
        assert_eq!(all[0]["attackers"]["ref"], "SELF");
        let duty = rules("Enchanted creature blocks each combat if able.");
        assert_eq!(duty[0]["kind"], "BLOCK_REQUIREMENT");
        let alone = rules("Enchanted creature can't attack or block alone.");
        assert_eq!(alone[0]["notAlone"], true);
        assert_eq!(alone[1]["notAlone"], true);
        let restricted = rules("This creature can't block creatures with power 2 or less.");
        assert_eq!(restricted[0]["blockers"]["ref"], "SELF");
        assert_eq!(restricted[0]["attackers"]["cmp"], "LE");
        let relative =
            rules("Creatures with toughness greater than Synthetic Prism's power can't block it.");
        assert_eq!(relative[0]["blockers"]["value"]["ATTR"]["attr"], "POWER");
        let any = rules("This creature can block any number of creatures.");
        assert_eq!(any[0]["max"], "UNBOUNDED");
        let tax = rules(
            "Creatures can't attack you unless their controller pays {4} for each creature they control that's attacking you.",
        );
        assert_eq!(tax[0]["attackTarget"]["ref"], "CONTROLLER");
        assert_eq!(tax[0]["cost"][0]["mana"], "{4}");
        for text in [
            "Enchanted creature can't attack or block alone unless tapped.",
            "This creature can't be blocked by creatures with toughness 3 or less unless red.",
            "This creature can block three additional creatures each combat if it is alone.",
        ] {
            assert!(parse(text, "2", "4").is_none(), "{text}");
        }
    }
    // REQ-ING-006, REQ-CORE-006. CR 601.2c, 601.2f.
    #[test]
    fn req_ing_006_target_cost_filters_also_cover_mixed_prices() {
        let mixed = parse(
            "Synthetic Prism costs {1}{G} less to cast if it targets an instant or sorcery spell.",
            "4",
            "3",
        )
        .unwrap();
        assert_eq!(mixed["effects"][0]["cost"][0]["mana"], "{1}{G}");
        assert_eq!(mixed["effects"][0]["ifTargetMatches"]["zones"][0], "STACK");
        for condition in [
            "you have 4 or less life",
            "an opponent has no cards in hand",
            "an opponent controls six or more lands",
            "an opponent controls at least two more artifacts than you",
        ] {
            let line = format!("If {condition}, Synthetic Prism costs {{3}} less to cast.");
            let price = parse(&line, "4", "3").expect(&line);
            assert!(price["condition"].is_object(), "{line}");
            assert_eq!(price["functionsIn"][0], "STACK");
        }
    }

    #[test]
    fn req_ing_006_target_cost_filters_are_distinct_from_global_gates() {
        let tax = parse(
            "Spells your opponents cast that target Synthetic Prism cost {2} more to cast.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(tax["effects"][0]["players"]["ref"], "EACH_OPPONENT");
        assert_eq!(tax["effects"][0]["ifTargetMatches"]["ref"], "SELF");
        let tax = parse(
            "Spells your opponents cast that target a creature you control cost {3} more to cast.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(
            tax["effects"][0]["ifTargetMatches"]["zones"][0],
            "BATTLEFIELD"
        );
        let color = parse("Green spells you cast cost {G} more to cast.", "1", "2").unwrap();
        assert_eq!(color["effects"][0]["cost"][0]["mana"], "{G}");
        let plain = parse("Green spells you cast cost {G} less to cast.", "1", "2").unwrap();
        assert_eq!(plain["effects"][0]["kind"], "COST_REDUCTION");
        assert!(plain["effects"][0].get("coloredOnly").is_none());
        let limited=parse("Artifact spells you cast cost {R}{G}{B} less to cast. This effect reduces only the amount of colored mana you pay.", "1", "2").unwrap();
        assert_eq!(limited["effects"][0]["cost"][0]["mana"], "{R}{G}{B}");
        assert_eq!(limited["effects"][0]["coloredOnly"], true);
        for (mana, limit) in [("{R}", "blue"), ("{C}", "colored"), ("{1}", "colored")] {
            let line = format!(
                "Artifact spells you cast cost {mana} less to cast. This effect reduces only the amount of {limit} mana you pay."
            );
            assert!(parse(&line, "1", "2").is_none());
        }
        let origin = parse(
            "Spells you cast from anywhere other than your hand cost {1} less to cast.",
            "1",
            "2",
        )
        .unwrap();
        assert_eq!(origin["effects"][0]["castFrom"], "OUTSIDE_YOUR_HAND");
        let guard = parse("Artifact spells you control can't be countered.", "1", "2").unwrap();
        assert!(guard["functionsIn"].is_null());
        assert_eq!(guard["effects"][0]["objects"]["zones"][0], "STACK");
        assert_eq!(
            guard["effects"][0]["objects"]["conditions"][1]["pred"],
            "CONTROLLED_BY"
        );
        assert!(
            parse(
                "Artifact spells you control can't be countered by spells.",
                "1",
                "2"
            )
            .is_none()
        );
        let extra = parse(
            "Synthetic Prism costs {2}{U} more to cast for each target beyond the first.",
            "3",
            "4",
        )
        .unwrap();
        assert_eq!(extra["effects"][0]["cost"][0]["mana"], "{2}{U}");
        assert!(
            parse(
                "Synthetic Prism costs {X} more to cast for each target beyond the first.",
                "3",
                "4"
            )
            .is_none()
        );
        for (target, zone) in [
            ("a tapped creature", "BATTLEFIELD"),
            ("an attacking creature", "BATTLEFIELD"),
            ("a creature card with mana value 3 or less", "GRAVEYARD"),
            ("an instant or sorcery spell", "STACK"),
            ("a blue spell", "STACK"),
        ] {
            let line = format!("Synthetic Prism costs {{2}} less to cast if it targets {target}.");
            let a = parse(&line, "3", "2").expect(&line);
            assert!(a["condition"].is_null());
            assert_eq!(a["effects"][0]["ifTargetMatches"]["zones"][0], zone);
            assert_eq!(a["effects"][0]["objects"]["ref"], "SELF");
        }
        let tax = parse(
            "Synthetic Prism costs {2} more to cast if it targets a creature.",
            "3",
            "2",
        )
        .unwrap();
        assert_eq!(tax["effects"][0]["kind"], "COST_INCREASE");
        assert_eq!(
            tax["effects"][0]["ifTargetMatches"]["zones"][0],
            "BATTLEFIELD"
        );
        for bad in [
            "Synthetic Prism costs {2} more to cast if it targets a creature and a spell.",
            "Synthetic Prism costs {2} less to cast if it targets a creature with power X or greater.",
            "Synthetic Prism costs {2} less to cast if it was kicked.",
            "Spells you cast cost {2} less to cast if it targets a creature.",
            "Synthetic Prism costs {2} less to cast if it targets a creature and a player.",
        ] {
            assert!(parse(bad, "3", "2").is_none(), "{bad}");
        }
    }
    // REQ-ING-006/008. CR 702.95. The partner is the actual link,
    // never the set of all other paired creatures a player controls.
    #[test]
    fn req_ing_006_pair_grants_keep_link_identity() {
        let line = "As long as Synthetic Prism is paired with another creature, each of those creatures gets +2/+1 and has flying.";
        let a = parse(line, "2", "4").expect(line);
        assert_eq!(a["condition"]["kind"], "PAIRED");
        assert_eq!(a["linkIds"], json!(["PAIRED"]));
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
        let built = crate::status::build(
            &[record(&format!("Soulbond\n{line}"), "2", "4")],
            &grammar,
            &Default::default(),
            &Default::default(),
        )
        .unwrap();
        let card = built.definitions.values().next().unwrap();
        assert_eq!(
            card.support_status,
            fineprint_dsl::card::SupportStatus::AutoParsed,
            "{:?} {:?}",
            card.known_gaps,
            built.issues
        );
        let pair = json!(&card.faces[0].abilities);
        assert_eq!(pair[0]["linkIds"], json!(["PAIRED"]));
        assert_eq!(pair[1]["linkIds"], json!(["PAIRED"]));
        assert_eq!(a["effects"][0]["affected"], a["effects"][1]["affected"]);
        assert_eq!(
            a["effects"][0]["affected"]["conditions"][1]["linkId"],
            "PAIRED"
        );
        let mana = r#"As long as Synthetic Prism is paired with another creature, both creatures have "{T}: Add {C}.""#;
        assert_eq!(
            parse(mana, "2", "4").expect(mana)["effects"][0]["modification"]["ability"]["kind"],
            "ACTIVATED"
        );
        let bad = "As long as Synthetic Prism is paired with another creature, each of those creatures gets +2/+1 and invents a rule.";
        assert!(parse(bad, "2", "4").is_none());
    }
    #[test]
    fn req_ing_006_filtered_library_permission_reuses_exact_timing_scope() {
        let permission = |text: &str| {
            parse(text, "1", "2").unwrap_or_else(|| panic!("{text}"))["effects"].clone()
        };
        let effects = permission(
            "You may play lands and cast artifact spells with mana value 5 or greater from the top of your library.",
        );
        assert_eq!(effects[0]["kind"], "PLAY_PERMISSION");
        let filter = &effects[1]["objects"];
        assert_eq!(filter["op"], "AND");
        assert_eq!(filter["conditions"][1]["pred"], "MANA_VALUE");
        let rules = permission(
            "You may cast spells with flying or trample from the top of your library. If you cast a spell this way, you may cast it as though it had flash.",
        );
        assert_eq!(rules[0]["objects"]["op"], "OR");
        assert_eq!(rules[0]["objects"], rules[1]["objects"]);
        assert_eq!(rules[1]["zone"], "LIBRARY");
        assert_eq!(rules[1]["kind"], "TIMING_PERMISSION");
        for text in [
            "You may play cards from the top of your library.",
            "You may play the top card of your library.",
        ] {
            let all = permission(text);
            assert_eq!(all[0]["action"], "PLAY_LAND");
            assert_eq!(all[1]["action"], "CAST");
        }
        for text in [
            "You may cast spells with mana value X or greater from your graveyard.",
            "You may cast spells with imaginary from your graveyard.",
        ] {
            assert!(parse(text, "1", "2").is_none(), "{text}");
        }
    }

    #[test]
    fn req_ing_006_player_permissions_keep_zone_and_scope() {
        let skip = parse("Skip your draw step.", "1", "3").unwrap();
        assert_eq!(skip["effects"][0]["kind"], "SKIP");
        assert_eq!(skip["effects"][0]["step"], "DRAW");
        let next = parse("Skip your next draw step.", "1", "3").unwrap();
        assert_ne!(next["kind"], "STATIC");
        assert!(parse("Skip your next two draw steps.", "1", "3").is_none());
        let green = parse(
            "You don't lose unspent green mana as steps and phases end.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(green["effects"][0]["manaType"], "G");
        assert_eq!(green["effects"][0]["players"]["ref"], "CONTROLLER");
        let all = parse(
            "Players don't lose unspent mana as steps and phases end.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(all["effects"][0]["players"]["players"], "ALL_PLAYERS");
        assert!(all["effects"][0].get("manaType").is_none());
        assert!(
            parse(
                "You don't lose unspent snow mana as steps and phases end.",
                "2",
                "3"
            )
            .is_none()
        );
        let cap=parse("As long as Synthetic Prism is untapped, players can't untap more than two artifacts during their untap steps.","1","3").unwrap();
        assert_eq!(cap["effects"][0]["maximum"], 2);
        assert!(!cap["condition"].is_null());
        assert!(
            parse(
                "Players can't untap more than one artifact during your untap step.",
                "1",
                "3"
            )
            .is_none()
        );
        let rules = |text: &str| parse(text, "3", "4").expect(text)["effects"].clone();
        assert_eq!(
            rules("Each player can't cast more than two spells each turn.")[0]["maxSpellsPerTurn"],
            2
        );
        let turn = parse(
            "Your opponents can't cast spells during your turn.",
            "3",
            "4",
        )
        .unwrap();
        assert_eq!(turn["condition"]["lhs"]["MEMORY"], "turn.controllerActive");
        assert_eq!(
            rules("You can't cast creature spells.")[0]["objects"]["pred"],
            "IS_CREATURE"
        );
        assert_eq!(
            rules("Players can't cast spells from graveyards or libraries.")[1]["zone"],
            "LIBRARY"
        );
        let both = parse(
            "During your turn, your opponents can't cast spells or activate abilities of artifacts, creatures, or enchantments.", "3","4"
        ).unwrap();
        assert_eq!(both["condition"]["lhs"]["MEMORY"], "turn.controllerActive");
        assert_eq!(both["effects"][0]["action"], "CAST");
        let activation = &both["effects"][1];
        assert_eq!(activation["action"], "ACTIVATE");
        assert_eq!(activation["players"]["ref"], "EACH_OPPONENT");
        assert_eq!(activation["objects"]["op"], "OR");
        assert_eq!(
            activation["objects"]["conditions"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert!(
            activation["objects"]["zones"]
                .as_array()
                .unwrap()
                .contains(&json!("HAND"))
        );
        assert_eq!(
            rules("You can't cast spells from anywhere other than your hand.")[0]["exceptFrom"],
            json!(["HAND"])
        );
        assert!(
            parse(
                "You can't cast spells or activate abilities of artifacts during combat.",
                "3",
                "4"
            )
            .is_none()
        );
        let both = rules("You may cast Synthetic Prism from your graveyard or from exile.");
        assert_eq!(both[0]["zone"], "GRAVEYARD");
        assert_eq!(both[1]["zone"], "EXILE");
        assert_eq!(
            rules("You may cast Synthetic Prism from your graveyard using its blitz ability.")[0]["onlyMode"],
            "BLITZ"
        );
        let condition = parse(
            "You may cast Synthetic Prism from your graveyard as long as you control a creature.",
            "3",
            "3",
        )
        .unwrap();
        assert_eq!(condition["condition"]["pred"], "CONTROLS");
        assert!(
            parse(
                "You may cast Synthetic Prism from exile using a different ability.",
                "3",
                "3"
            )
            .is_none()
        );
        let size = rules("Each opponent's maximum hand size is reduced by three.");
        assert_eq!(size[0]["players"]["ref"], "EACH_OPPONENT");
        assert_eq!(size[0]["delta"], -3);
        assert_eq!(rules("Your maximum hand size is eleven.")[0]["set"], 11);
        assert_eq!(
            rules("Each player's maximum hand size is increased by 2.")[0]["delta"],
            2
        );
        assert!(
            rules("Creatures you control that are enchanted get +1/+2.")[0]["affected"]
                .to_string()
                .contains("ENCHANTED")
        );
        let lands = rules("All lands are 2/3 creatures that are still lands.");
        assert_eq!(lands[0]["modification"]["op"], "ADD_TYPES");
        assert_eq!(lands[1]["affected"]["sameAsLayer"], "4");
        let types = rules("Each land is a Swamp in addition to its other land types.");
        assert_eq!(types[0]["modification"]["subtypes"], json!(["Swamp"]));
        let machine = rules(
            "If an artifact you control would assemble a Device, it assembles three Devices instead.",
        );
        assert_eq!(machine[0]["count"], 3);
        assert_eq!(
            machine[0]["objects"]["conditions"][1]["pred"],
            "CONTROLLED_BY"
        );

        assert_eq!(rules("You control enchanted artifact.")[0]["layer"], "2");
        assert_eq!(
            rules("Each creature you control with a +1/+1 counter on it has trample.")[0]["layer"],
            "6"
        );
        assert_eq!(
            rules("Synthetic Prism can't block and can't be blocked.")
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(rules("You have hexproof.")[0]["sources"], "OPPONENTS");
        assert_eq!(rules("You have shroud.")[0]["sources"], "ANY");
        assert_eq!(
            rules("You may look at the top card of your library any time.")[0]["kind"],
            "ZONE_RULE"
        );
        assert_eq!(
            rules("Players play with their hands revealed.")[0]["action"],
            "REVEAL_HAND"
        );
        assert_eq!(
            rules("You play with the top card of your library revealed.")[0]["action"],
            "REVEAL_TOP"
        );
        let paid = rules(
            "You may cast Synthetic Prism as though it had flash if you pay {3} more to cast it.",
        );
        assert_eq!(paid[0]["cost"][0]["mana"], "{3}");
        assert_eq!(paid[1]["ifAdditional"], paid[0]["keyword"]);
        let cleanup = rules(
            "You may cast Synthetic Prism as though it had flash. If you cast it any time a sorcery couldn't have been cast, the controller of the permanent it becomes sacrifices it at the beginning of the next cleanup step.",
        );
        assert_eq!(cleanup[0]["sacrificeAtCleanup"], true);
        let both = rules("You may play lands and cast spells from the top of your library.");
        assert_eq!(both[0]["action"], "PLAY_LAND");
        assert_eq!(both[1]["action"], "CAST");
        assert_eq!(both[1]["zone"], "LIBRARY");
        assert_eq!(
            rules("You may play lands from your graveyard.")[0]["zone"],
            "GRAVEYARD"
        );
        assert_eq!(
            rules("You may cast instant and sorcery spells from the top of your library.")[0]["objects"]
                ["op"],
            "OR"
        );
        assert_eq!(
            rules("Each opponent can't draw more than one card each turn.")[0]["maxPerTurn"],
            1
        );
        assert_eq!(
            rules("Your opponents can't gain life.")[0]["players"]["ref"],
            "EACH_OPPONENT"
        );
        assert_eq!(
            rules("You may choose not to untap Synthetic Prism during your untap step.")[0]["optional"],
            true
        );
        let permission = parse(
            "You may cast Synthetic Prism from your graveyard.",
            "2",
            "4",
        )
        .unwrap();
        assert_eq!(permission["functionsIn"], json!(["GRAVEYARD"]));
        assert_eq!(permission["effects"][0]["objects"]["ref"], "SELF");
        let loss = rules("You can't lose the game and your opponents can't win the game.");
        assert_eq!(loss[0]["action"], "CANT_LOSE");
        assert_eq!(loss[1]["players"]["ref"], "EACH_OPPONENT");
        assert_eq!(
            rules("You don't lose the game for having 0 or less life.")[0]["action"],
            "IGNORE_NONPOSITIVE_LIFE"
        );
        for bad in [
            "You may cast Synthetic Prism from the top of your library.",
            "You may play lands from your graveyard only during your turn.",
            "You have shroud from green.",
            "Players can't gain life unless tapped.",
        ] {
            assert!(parse(bad, "2", "4").is_none(), "{bad}");
        }
    }

    #[test]
    fn req_ing_006_zone_price_keeps_entire_payment() {
        for (clause, mode, len) in [
            (
                "paying {3} and sacrificing two creatures rather than paying its mana cost",
                "GRAVEYARD_ALTERNATIVE",
                2,
            ),
            (
                "paying {1}{G} and exiling two other cards from your graveyard rather than paying its mana cost",
                "GRAVEYARD_ALTERNATIVE",
                2,
            ),
            (
                "discarding a card in addition to paying its other costs",
                "GRAVEYARD_ADDITIONAL",
                1,
            ),
            (
                "paying 3 life and sacrificing an artifact or creature in addition to paying its other costs",
                "GRAVEYARD_ADDITIONAL",
                2,
            ),
        ] {
            let line = format!("You may cast Synthetic Prism from your graveyard by {clause}.");
            let ability = parse(&line, "3", "5").expect(&line);
            let price = &ability["effects"][0];
            assert_eq!(price["onlyMode"], mode);
            assert_eq!(price["cost"].as_array().unwrap().len(), len);
            assert_eq!(ability["functionsIn"], json!(["GRAVEYARD"]));
        }
        for line in [
            "You may cast Synthetic Prism from your graveyard by paying {3} instead.",
            "You may cast Synthetic Prism from your graveyard by paying {2} and ignoring wards rather than paying its mana cost.",
            "You may cast Synthetic Prism from your graveyard by sacrificing a creature in addition to paying its other costs unless that creature is tapped.",
        ] {
            assert!(parse(line, "3", "5").is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_006_activated_abilities_only_from_matching_graveyards() {
        let own = parse(
            "Synthetic Prism has all activated abilities of all artifact cards in your graveyard.",
            "1",
            "3",
        )
        .unwrap();
        let grant = &own["effects"][0]["modification"];
        assert_eq!(grant["op"], "GAIN_GRAVEYARD_ACTIVATIONS");
        assert_eq!(grant["cards"]["zones"], json!(["GRAVEYARD"]));
        assert!(grant["cards"].to_string().contains("OWNED_BY"));
        let all=parse("As long as Synthetic Prism is on the battlefield, it has all activated abilities of all land cards in all graveyards.","1","2").unwrap();
        assert_eq!(
            all["effects"][0]["modification"]["cards"]["value"]["name"],
            "Land"
        );
        for bad in [
            "Synthetic Prism has all abilities of all land cards in all graveyards.",
            "Synthetic Prism has all activated abilities of all creature cards in your graveyard except mana abilities.",
            "Synthetic Prism has all activated abilities of all creature cards in exile.",
        ] {
            assert!(parse(bad, "1", "2").is_none(), "{bad}");
        }
    }

    #[test]
    fn req_ing_006_otherwise_rechecks_one_live_condition() {
        let cfg = TokenizerConfig::default();
        let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &cfg);
        for line in [
            "Enchanted creature gets +1/+3 as long as it's red. Otherwise, it gets -3/-1.",
            "Enchanted creature has flying as long as it's an artifact. Otherwise, it can't block.",
            "Equipped creature has menace during your turn. Otherwise, it has vigilance.",
            "As long as you control enchanted creature, it gets +1/+3. Otherwise, it can't block.",
            "As long as equipped creature is attacking alone, it has first strike. Otherwise, it gets +0/+2.",
        ] {
            let parsed = grammar.parse(&record(line, "2", "2"));
            assert!(parsed.fully_parsed(), "{line}");
            let arms = json!(parsed.abilities[0][0].ast);
            assert_eq!(arms.as_array().unwrap().len(), 2);
            assert_ne!(arms[0]["abilityId"], arms[1]["abilityId"]);
            assert_eq!(arms[1]["condition"]["op"], "NOT");
            assert_eq!(arms[1]["condition"]["condition"], arms[0]["condition"]);
        }
        assert!(
            parse(
                "Enchanted creature gets +1/+1 as long as it's black. Otherwise, it sings.",
                "1",
                "2"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_live_cost_gate_and_history() {
        for line in [
            "Synthetic Prism costs {1} less to cast during your turn.",
            "If you weren't the starting player, Synthetic Prism costs {1} less to cast.",
            "Synthetic Prism gets +1/+1 as long as you were the starting player.",
            "Synthetic Prism costs {2} less to cast as long as you control a creature.",
            "Synthetic Prism costs {1} less to cast for each 1 life you gained this turn.",
            "Synthetic Prism costs {1} less to cast for each other spell cast this turn.",
            "Equipped creature gets +1/+2 for each opponent you have.",
        ] {
            assert!(parse(line, "3", "3").is_some(), "{line}");
        }
    }

    /// REQ-ING-006, REQ-ING-009. Sacrifice conditions and quantities
    /// apply to the same turn but need not address the same player.
    #[test]
    fn req_ing_006_sacrifice_history_preserves_the_actor() {
        for line in [
            "Synthetic Prism costs {7} less to cast if you've sacrificed a creature this turn.",
            "Synthetic Prism gets +4/+3 as long as you sacrificed an artifact this turn.",
            "Synthetic Prism costs {1} less to cast for each nonland permanent you've sacrificed this turn.",
            "Synthetic Prism costs {2} less to cast for each creature your opponents sacrificed this turn.",
        ] {
            let ast = parse(line, "2", "3").expect(line);
            assert!(
                ast.to_string().contains("PERMANENTS_SACRIFICED_THIS_TURN"),
                "{line}: {ast}"
            );
            assert!(ast.to_string().contains("CONTROLLED_BY"), "{line}: {ast}");
        }
        let all = parse(
            "Synthetic Prism costs {4} less to cast for each artifact sacrificed this turn.",
            "2",
            "3",
        )
        .unwrap();
        let filter = &all["effects"][0]["genericAmount"]["MATH"]["rhs"]["HISTORY"]["PERMANENTS_SACRIFICED_THIS_TURN"]
            ["where"];
        assert!(filter.is_object() && !filter.to_string().contains("CONTROLLED_BY"));
        for line in [
            "Synthetic Prism costs {1} less to cast if an opponent sacrificed three or more lands this turn.",
            "Synthetic Prism costs {3} less to cast for each card you sacrificed last turn.",
        ] {
            assert!(parse(line, "2", "3").is_none(), "{line}");
        }
    }

    /// REQ-ING-006. Step gates on prices apply during cost determination.
    #[test]
    fn req_ing_006_price_windows_are_not_whole_turns() {
        for (when, key) in [
            ("main phase", "turn.controllerMain"),
            ("upkeep", "turn.controllerUpkeep"),
            ("end step", "turn.controllerEnd"),
            ("draw step", "turn.controllerDraw"),
            ("combat phase", "turn.controllerCombat"),
        ] {
            let line = format!("Synthetic Prism costs {{5}} less to cast during your {when}.");
            let ast = parse(&line, "3", "4").expect(&line);
            assert_eq!(ast["condition"]["lhs"]["MEMORY"], key, "{ast}");
        }
        assert!(
            parse(
                "Synthetic Prism costs {4} less to cast during your next end step.",
                "3",
                "4"
            )
            .is_none()
        );
    }

    // REQ-ING-002, REQ-ING-006. Only catalogued labels may
    // carry numbers across the word boundary.
    #[test]
    fn req_ing_006_numbered_labels_preserve_qualified_words() {
        for line in [
            "As long as you control a Beacon003 luminary, Synthetic Prism has vigilance.",
            "Synthetic Prism gets +1/+1 for each Kin007 you control.",
            "Enchanted creature has protection from Kin002s.",
            "Synthetic Prism gets +1/+1 for each Kin010 counter on it.",
            "Other Kin013s you control get +1/+1.",
        ] {
            assert!(parse(line, "1", "3").is_some(), "{line}");
        }
        for label in [
            "Kin000",
            "Kin090",
            "Kin011p",
            "Kin0179",
            "Card002",
            "Realm083",
            "Beacon088",
        ] {
            let line = format!("Synthetic Prism gets +1/+1 for each {label} counter on it.");
            assert!(parse(&line, "1", "3").is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_006_single_controlled_object_stays_live() {
        let line = "As long as you control exactly one creature, that creature has vigilance.";
        let a = parse(line, "1", "2").unwrap();
        assert_eq!(a["condition"]["cmp"], "EQ");
        assert_eq!(a["condition"]["lhs"]["COUNT"], a["effects"][0]["affected"]);
        for bad in [
            "As long as you control exactly one land, that creature has vigilance.",
            "As long as you control a creature, that creature has haste.",
            "That creature gets +1/+1.",
        ] {
            assert!(parse(bad, "1", "2").is_none(), "{bad}");
        }
    }

    /// REQ-ING-006. CR 508.1c, 509.1b. Bind player conditions
    /// to the proposed attack and retain any separate blocker filter.
    #[test]
    fn req_ing_006_prospective_defender() {
        let attack = |test: &str| {
            parse(
                &format!("Synthetic Prism can't attack unless defending player {test}."),
                "2",
                "3",
            )
            .unwrap()["effects"][0]["attackTarget"]["defendingPlayer"]["condition"]
                .clone()
        };
        assert_eq!(
            attack("has six or more cards in their graveyard")["lhs"]["PLAYER_ATTR"]["ref"],
            "THAT_PLAYER"
        );
        assert_eq!(
            attack("is poisoned")["lhs"]["PLAYER_ATTR"]["attr"]["COUNTERS"],
            "poison"
        );
        assert_eq!(
            attack("is the monarch")["lhs"]["MEMORY"],
            "thatPlayer.monarch"
        );
        assert_eq!(
            attack("controls an artifact or an enchanted permanent")["op"],
            "OR"
        );
        let block=parse("Synthetic Prism can't be blocked by creatures with power 3 or greater as long as defending player controls a snow land.","2","3").unwrap();
        assert_eq!(block["effects"][0]["blockers"]["pred"], "POWER");
        assert_eq!(block["effects"][0]["defendingPlayer"]["pred"], "CONTROLS");
        assert!(
            parse(
                "Synthetic Prism can't attack unless defending player is poisoned or you pay {2}.",
                "2",
                "3"
            )
            .is_none()
        );
    }

    #[test]
    fn req_ing_006_guard_restricts_the_declared_defender_only() {
        let a=parse("Enchanted creature gets +2/+1, has flying, and can't attack you or luminaries you control.","2","3").unwrap();
        let last = a["effects"].as_array().unwrap().last().unwrap();
        assert_eq!(last["attackTarget"]["ref"], "CONTROLLER");
        assert_eq!(last["attackers"]["ref"], "ENCHANTED");
        assert_eq!(last["includeControlledLuminaries"], true);
        let b = parse("Creatures can't attack you.", "2", "3").unwrap();
        assert!(b["effects"][0]["includeControlledLuminaries"].is_null());
        assert!(
            parse(
                "Enchanted creature can't attack you or your allies.",
                "2",
                "3"
            )
            .is_none()
        );
        for gate in [
            "unless its power is 4 or greater",
            "if there's another creature on the battlefield",
            "unless there are six or more lands on the battlefield",
            "if an artifact is on the battlefield",
            "unless there is a forest on the battlefield",
        ] {
            let line = format!("Synthetic Prism can't attack or block {gate}.");
            let card = parse(&line, "1", "3").expect(&line);
            assert_eq!(card["effects"].as_array().unwrap().len(), 2);
            assert!(!card["condition"].is_null());
        }
    }

    #[test]
    fn req_ing_006_quoted_static_has_an_independent_subject() {
        let line = r#"As long as enchanted permanent is an Equipment, it has "Equipped creature gets +1/+3 and has vigilance.""#;
        let ability = parse(line, "1", "2").expect(line);
        let effect = &ability["effects"][0];
        assert_eq!(effect["affected"]["ref"], "ENCHANTED");
        let granted = &effect["modification"]["ability"];
        assert_eq!(granted["kind"], "STATIC");
        assert_eq!(granted["effects"][0]["affected"]["ref"], "EQUIPPED");
        assert!(parse(r#"As long as enchanted permanent is an Equipment, it has "Equipped creature has vigilance except on Sundays.""#,"1","3").is_none());
    }

    /// REQ-ING-006. CR 305.7. Replace only existing land subtypes.
    #[test]
    fn req_ing_006_basic_land_settings_keep_their_scope() {
        for kind in ["Plains", "Islands", "Swamps", "Mountains", "Forests"] {
            let line = format!("Lands you control are {kind}.");
            let ast = parse(&line, "1", "2").unwrap();
            assert_eq!(ast["effects"][0]["modification"]["op"], "SET_TYPES");
            assert!(ast["effects"][0]["modification"].get("cardTypes").is_none());
        }
    }

    #[test]
    fn req_ing_006_land_animation_retains_existing_land_types() {
        let line = "Enchanted Mountain is a 4/7 blue Drake creature with flying and vigilance. It's still a land.";
        let a = parse(line, "1", "3").expect(line);
        let effects = a["effects"].as_array().unwrap();
        assert_eq!(effects[0]["affected"]["ref"], "ENCHANTED");
        assert_eq!(effects[0]["modification"]["op"], "ADD_TYPES");
        assert_eq!(effects[0]["modification"]["subtypes"], json!(["Drake"]));
        assert_eq!(effects.len(), 5);
        assert_eq!(effects[4]["modification"]["toughness"], 7);
        assert_eq!(effects[4]["affected"]["sameAsLayer"], "4");
        assert!(
            parse(
                "Enchanted land is a 3/2 Beast creature that's still a land.",
                "1",
                "3"
            )
            .is_some()
        );
        let all = parse(
            "Lands you control are every basic land type in addition to their other types.",
            "1",
            "3",
        )
        .unwrap();
        assert_eq!(
            all["effects"][0]["modification"]["subtypes"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        for bad in [
            "Enchanted land is a 4/7 blue Drake creature.",
            "Enchanted land is a 2/2 orange Drake creature. It's still a land.",
            "Enchanted creature is every basic land type in addition to its other types.",
        ] {
            assert!(parse(bad, "1", "3").is_none(), "{bad}");
        }
    }

    #[test]
    fn req_ing_006_anthem_alternatives_share_a_recipient() {
        for (line, count) in [
            (
                "Other creatures you control that are Knights and/or tokens get +2/+1.",
                2,
            ),
            (
                "Each creature you control that's an Elf, Rogue, or Knight gets +2/+1.",
                3,
            ),
        ] {
            let a = parse(line, "2", "3").expect(line);
            let conditions = &a["effects"][0]["affected"]["conditions"];
            assert_eq!(conditions[1]["op"], "OR");
            assert_eq!(conditions[1]["conditions"].as_array().unwrap().len(), count);
            assert!(conditions[0].to_string().contains("CONTROLLED_BY"));
        }
        for line in [
            "Creatures you own but don't control have vigilance.",
            "Synthetic Prism has trample and is a Knight in addition to its other creature types.",
            "All Forests are 3/4 creatures that are still lands.",
            "All Islands are Mountains.",
        ] {
            assert!(parse(line, "2", "3").is_some(), "{line}");
        }
        for line in [
            "Creatures you control that are Rogues and/or gizmoes get +2/+1.",
            "Synthetic Prism has trample and is a Dryad in addition to its other land types.",
            "Synthetic Prism has trample and is a Forest in addition to its other creature types.",
            "Creatures you control have protection from each of their colors except blue.",
        ] {
            assert!(parse(line, "2", "3").is_none(), "{line}");
        }
    }

    #[test]
    fn req_ing_006_recipient_color_defenses() {
        for (line, keyword) in [
            (
                "Creatures you control have protection from each of their colors.",
                "PROTECTION",
            ),
            (
                "Equipped creature has hexproof from each of its colors.",
                "HEXPROOF",
            ),
        ] {
            let a = parse(line, "2", "3").expect(line);
            let effects = a["effects"].as_array().unwrap();
            assert_eq!(effects.len(), 5);
            for (effect, color) in effects
                .iter()
                .zip(["white", "blue", "black", "red", "green"])
            {
                assert_eq!(effect["layer"], "6");
                assert_eq!(effect["affected"]["conditions"][1]["value"]["name"], color);
                let ability = &effect["modification"]["ability"];
                assert_eq!(ability["keyword"], keyword);
                assert!(ability["params"].to_string().contains(color));
            }
        }
    }

    #[test]
    fn req_ing_006_type_grants_do_not_drop_unrelated_types() {
        for (line, key, expected) in [
            ("Enchanted land is snow.", "supertypes", "Snow"),
            (
                "Enchanted permanent is legendary.",
                "supertypes",
                "Legendary",
            ),
            (
                "Equipped creature is an artifact in addition to its other types.",
                "cardTypes",
                "Artifact",
            ),
        ] {
            let a = parse(line, "2", "3").expect(line);
            assert_eq!(a["effects"][0]["modification"][key], json!([expected]));
            assert_eq!(a["effects"][0]["modification"]["op"], "ADD_TYPES");
        }
        for (line, key, expected) in [
            (
                "Artifacts you control are Clues in addition to their other types.",
                "subtypes",
                "Clue",
            ),
            (
                "Other creatures are Food artifacts in addition to their other types.",
                "subtypes",
                "Food",
            ),
            (
                "Creatures you control are artifacts in addition to their other types.",
                "cardTypes",
                "Artifact",
            ),
            (
                "Nontoken creatures you control are Forest lands in addition to their other types.",
                "subtypes",
                "Forest",
            ),
        ] {
            let a = parse(line, "2", "3").expect(line);
            assert_eq!(a["effects"][0]["modification"][key], json!([expected]));
        }
        let all = parse(
            "Equipped creature gets +2/+3 and is all creature types.",
            "2",
            "3",
        )
        .unwrap();
        assert!(
            all["effects"][1]["modification"]["subtypes"]
                .as_array()
                .unwrap()
                .len()
                > 100
        );
        let addition=parse("Enchanted artifact is a Golem creature with base power and toughness 3/7 in addition to its other types.","2","3").unwrap();
        assert_eq!(addition["effects"][0]["modification"]["op"], "ADD_TYPES");
        assert_eq!(addition["effects"][1]["modification"]["toughness"], 7);
        assert!(
            parse(
                "Enchanted artifact is a Golem land in addition to its other types.",
                "2",
                "3"
            )
            .is_none()
        );
        let lands = parse("Enchanted land is a Plains, Forest, and Swamp.", "1", "3").unwrap();
        assert_eq!(
            lands["effects"][0]["modification"]["subtypes"],
            json!(["Plains", "Forest", "Swamp"])
        );
    }

    #[test]
    fn req_ing_006_composite_sets_and_color_bonuses() {
        let common = |color: &str| {
            parse(
                &format!(
                    "Synthetic Prism gets +2/+1 as long as {color} is the most common color among all permanents or is tied for most common."
                ),
                "1",
                "3",
            )
        };
        let a = common("blue").unwrap();
        let tests = a["condition"]["conditions"].as_array().unwrap();
        assert_eq!(tests.len(), 4);
        for test in tests {
            assert_eq!(test["cmp"], "GE");
            assert_eq!(test["lhs"]["COUNT"]["value"]["name"], "blue");
            assert_ne!(test["rhs"]["COUNT"]["value"]["name"], "blue");
        }
        assert!(common("colorless").is_none());
        let sum=parse("Synthetic Prism gets +1/+1 for each land you control and each land card in your graveyard.","2","2").unwrap();
        let op = &sum["effects"][0]["modification"]["power"]["MATH"];
        assert_eq!(op["op"], "ADD");
        assert_eq!(op["lhs"]["COUNT"]["zones"], json!(["BATTLEFIELD"]));
        assert_eq!(op["rhs"]["COUNT"]["zones"], json!(["GRAVEYARD"]));
        let colors = parse(
            "Synthetic Prism gets +1/+0 for each color among creatures you control.",
            "2",
            "3",
        )
        .unwrap();
        assert_eq!(
            colors["effects"][0]["modification"]["power"]["DISTINCT"]["attr"],
            "COLOR"
        );
        for line in [
            "Equipped creature gets +1/+1 for each of its colors.",
            "Each other multicolored creature you control gets +2/+0 for each of its colors.",
        ] {
            let a = parse(line, "1", "3").expect(line);
            assert_eq!(a["effects"].as_array().unwrap().len(), 5);
        }
    }
}
