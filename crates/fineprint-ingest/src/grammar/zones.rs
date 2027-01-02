// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Zone-specific selectors, destinations, entry modifiers and attachments.
use super::{
    modal,
    semantic::{Rule, Targets},
};
use pest::iterators::{Pair, Pairs};
use serde_json::{Value, json};

type Parts<'a> = std::iter::Peekable<Pairs<'a, Rule>>;

/// A search describes cards in the searched zones. The player and zone
/// are constrained by the search instruction, independently of this predicate.
fn search_term(targets: &mut Targets, term: Pair<'_, Rule>) -> Option<(Value, bool)> {
    let mut matching = None;
    let (mut kind, mut quality, mut name) = ("", "", "");
    for field in term.into_inner() {
        match field.as_rule() {
            Rule::types | Rule::search_pair | Rule::hand_filter => kind = field.as_str(),
            Rule::quality => quality = field.as_str(),
            Rule::search_name => name = field.as_str().strip_prefix(" named ")?,
            Rule::search_match
                if matches!(field.as_str(), " with that name" | " with the chosen name") =>
            {
                if !targets.declared_card_name {
                    return None;
                }
                matching = Some((
                    json!({"pred":"HAS_NAME","value":{"chosen":"$chosenName"}}),
                    false,
                ));
            }
            Rule::search_match => {
                let noun = field.as_str().strip_prefix(" with the same name as ")?;
                // CR 608.2h. A previous move does not make a second
                // target. Use the last known name of the original one.
                let reference = if let Some(previous) = noun.strip_prefix("that ")
                    && targets.recent_object.is_some()
                {
                    targets.prior_relation(previous)?
                } else {
                    targets.reference(noun)?
                };
                reference.get("ref")?;
                matching = Some((
                    json!({"pred":"SHARES","attr":"NAME","with":reference}),
                    noun.ends_with("creature")
                        || noun.ends_with("land")
                        || noun.ends_with("artifact"),
                ));
            }
            _ => return None,
        }
    }
    let kind = kind.replace(" and/or ", " or ");
    let kind = kind.as_str();
    let permanent = !kind.is_empty()
        && !kind
            .split([' ', ','])
            .any(|w| matches!(w, "instant" | "sorcery"));
    if let Some((predicate, named_permanent)) = matching {
        if kind.is_empty() {
            return Some((predicate, named_permanent));
        }
        let filter = inspected_card(kind, "")?;
        return Some((
            json!({"op":"AND","conditions":[filter,predicate]}),
            permanent,
        ));
    }
    if name.is_empty() {
        if kind.is_empty() && quality.is_empty() {
            return Some((json!({}), false));
        }
        return Some((inspected_card(kind, quality)?, permanent));
    }
    let marker = if name == "~" {
        name.to_owned()
    } else {
        format!("~named {name}")
    };
    let named = json!({"pred":"HAS_NAME","value":{"name":marker}});
    if kind.is_empty() {
        return Some((named, true));
    }
    let kind = inspected_card(kind, "")?;
    Some((json!({"op":"AND","conditions":[kind,named]}), permanent))
}

impl Targets {
    /// CR 701.23. Do not reveal cards implicitly. A separate shuffle runs
    /// even on a failed search, but never after declining the entire action.
    pub(super) fn search(&mut self, pair: Pair<'_, Rule>) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let up_to = text.contains(" for up to ");
        let mut parts = pair.into_inner().peekable();
        let actor = parts.next_if(|p| matches!(p.as_rule(), Rule::player | Rule::search_other));
        let foreign = actor
            .as_ref()
            .is_some_and(|p| p.as_rule() == Rule::search_other);
        let other = actor.is_some();
        let three_zones = foreign
            && actor
                .as_ref()?
                .as_str()
                .ends_with(" graveyard, hand, and library");
        let optional = other && text.contains(" may search their library");
        let group = optional && actor.as_ref()?.as_str().starts_with("each ");
        let who = if let Some(actor) = actor {
            let name = if foreign {
                actor
                    .as_str()
                    .strip_prefix("search ")?
                    .strip_suffix(if three_zones {
                        "'s graveyard, hand, and library"
                    } else {
                        "'s library"
                    })?
            } else {
                actor.as_str()
            };
            self.reference(name)?
        } else {
            json!({"ref":"CONTROLLER"})
        };
        let player = if group {
            json!({"ref":"BOUND","var":"$searching"})
        } else {
            who.clone()
        };
        let both = parts
            .next_if(|p| p.as_rule() == Rule::search_yard)
            .is_some();
        let amount = parts.next()?;
        let unbounded = amount.as_rule() == Rule::search_all;
        let any = unbounded && amount.as_str().starts_with("any ");
        let count = if unbounded {
            let zones = if three_zones {
                json!(["GRAVEYARD", "HAND", "LIBRARY"])
            } else {
                json!(["LIBRARY"])
            };
            json!({"COUNT":{"zones":zones,"pred":"OWNED_BY","player":player}})
        } else {
            if amount.as_rule() == Rule::event_quantity && amount.as_str() != "that many" {
                return None;
            }
            self.expression(amount, None)?
        };
        let (mut selector, mut permanent) = search_term(self, parts.next()?)?;
        if let Some(other_term) = parts.next_if(|p| p.as_rule() == Rule::search_term) {
            let (alternative, ok) = search_term(self, other_term)?;
            if selector == json!({}) || alternative == json!({}) {
                return None;
            }
            selector = json!({"op":"OR","conditions":[selector,alternative]});
            permanent &= ok;
        }
        let different = parts
            .next_if(|p| p.as_rule() == Rule::search_distinct)
            .is_some();
        // CR 107.3. The text defines its own X, which only the quantity may use.
        let count = if let Some(part) = parts.next_if(|p| p.as_rule() == Rule::search_where) {
            if count != json!("X") || selector.to_string().contains("\"X\"") {
                return None;
            }
            self.expression(part.into_inner().next()?, None)?
        } else {
            count
        };
        let reveal = parts
            .next_if(|p| p.as_rule() == Rule::search_reveal)
            .is_some();
        let movement = parts.next()?;
        let mut remainder = None;
        let mut split_chooser = None;
        let dest = if movement.as_rule() == Rule::search_split {
            if other
                || both
                || count == json!({"LITERAL":1})
                || movement.as_str().contains("the other") && count != json!({"LITERAL":2})
            {
                return None;
            }
            if movement.as_str().starts_with("target opponent") {
                if !reveal {
                    return None;
                }
                split_chooser = Some(self.reference("target opponent")?);
            }
            let mut fields = movement.into_inner();
            let first = fields.next()?.as_str();
            let second = fields.next()?.as_str();
            if first == second {
                return None;
            }
            remainder = Some(if second.ends_with("hand") {
                "HAND"
            } else {
                "GRAVEYARD"
            });
            first
        } else {
            movement.as_str()
        };
        let zone = if dest.starts_with("then shuffle") {
            "LIBRARY"
        } else if dest.starts_with("exile ") {
            "EXILE"
        } else if dest.contains("into ") {
            if (dest.contains("into their ") || dest.contains("into that player's ")) != other {
                return None;
            }
            if dest.ends_with("hand") {
                "HAND"
            } else {
                "GRAVEYARD"
            }
        } else if permanent {
            "BATTLEFIELD"
        } else {
            return None;
        };
        let controller = if let Some((_, who)) = dest.split_once(" under ") {
            let name = match who {
                "your control" => "you",
                "target player's control" => "target player",
                "target opponent's control" => "target opponent",
                _ => return None,
            };
            Some(self.reference(name)?)
        } else {
            None
        };
        if different && (both || three_zones || zone == "LIBRARY") {
            return None;
        }
        if zone != "LIBRARY" {
            let ending = parts.next()?.as_str();
            if foreign != ending.contains(" player shuffles")
                || foreign
                    && !(zone == "EXILE"
                        || !three_zones
                            && (zone == "GRAVEYARD"
                                || zone == "BATTLEFIELD" && controller.is_some()))
                || both != ending.starts_with(". if ")
                || (other && ending.contains("your "))
                || (!other && ending.contains("their "))
            {
                return None;
            }
        } else if foreign || both || dest.starts_with("then shuffles") != other {
            return None;
        }
        if parts.next().is_some() {
            return None;
        }
        // A quantity with "up to" is voluntary even when the card
        // description is empty. The default chooser is each searcher.
        if (up_to || any) && selector == json!({}) {
            selector = json!({"pred":"IS_CARD_OR_TOKEN"});
        }
        selector["zones"] = json!(["LIBRARY"]);
        let mut action = json!({"op":"SEARCH_LIBRARY","selector":selector,"player":player,"count":count,"toZone":zone});
        if three_zones {
            action["includeHand"] = json!(true);
            action["includeGraveyard"] = json!(true);
        }
        if different {
            action["differentNames"] = json!(true);
        }
        if let Some(other) = remainder {
            action["remainderZone"] = json!(other);
        }
        if let Some(chooser) = split_chooser {
            action["splitChooser"] = chooser;
        }
        if reveal {
            action["reveal"] = json!(true);
        }
        if let Some(who) = &controller {
            action["underControlOf"] = who.clone();
        }
        if dest.split(" under ").next()?.ends_with(" tapped") {
            action["tapped"] = json!(true);
        }
        if foreign {
            let mut choice = json!({"kind":"OBJECTS","hidden":true,"chooser":{"ref":"CONTROLLER"},
                "revealTo":{"ref":"CONTROLLER"},"max":count});
            if up_to || any {
                choice["upTo"] = json!(true);
            }
            action["choice"] = choice;
        }
        if (up_to || any) && both {
            action["choice"] =
                json!({"kind":"OBJECTS","upTo":true,"hidden":true,"chooser":player,"max":count});
        }
        let body = if zone == "LIBRARY" {
            action["shuffleFirst"] = json!(true);
            action["position"] = json!("TOP");
            vec![action]
        } else {
            let shuffle = json!({"op":"SHUFFLE","player":player});
            if both {
                // CR 701.23b-d. The graveyard is public and its matches
                // count toward the minimum. Announce no modes at casting.
                if unbounded
                    || !matches!(zone, "HAND" | "BATTLEFIELD")
                    || controller.is_some()
                    || selector.get("pred").is_none() && selector.get("op").is_none()
                {
                    return None;
                }
                let mut choice = json!({"kind":"OBJECTS","chooser":player,"max":count});
                if up_to {
                    choice["upTo"] = json!(true);
                } else {
                    choice["min"] = count;
                }
                selector.as_object_mut()?.remove("zones");
                let mut yard = json!({"op":"MOVE","toZone":zone,"choice":choice,
                    "objects":{"zones":["GRAVEYARD"],"op":"AND","conditions":[{"pred":"OWNED_BY","player":player},selector]}});
                if zone == "BATTLEFIELD" {
                    yard["underControlOf"] = player.clone();
                    if action["tapped"] == true {
                        yard["tapped"] = json!(true);
                    }
                }
                let mut dual = action.clone();
                dual["includeGraveyard"] = json!(true);
                vec![
                    json!({"op":"REPEAT","times":{"LITERAL":1},"body":[{"op":"CHOOSE_MODE",
                    "chooser":player,"min":1,"max":1,"modes":[
                        {"id":"library","effect":[action,shuffle]},
                        {"id":"graveyard","effect":[yard]},
                        {"id":"both","effect":[dual,shuffle]}]}]}),
                ]
            } else {
                vec![action, shuffle]
            }
        };
        if !optional {
            return Some(body);
        }
        let mut may = json!({"op":"MAY","player":who,"body":body});
        if group {
            may["bind"] = json!("$searching");
        }
        Some(vec![may])
    }
}

/// CR 201.5. A printed "card named ..." refers to the printed name
/// even if the source later changes its own name or becomes a copy.
pub(super) fn bind_search_name(
    ast: Vec<fineprint_dsl::ability::AbilityAST>,
    line: &crate::tokenize::TokenizedAbility,
    face: &crate::import::normalize::NormalizedFace,
) -> Option<Vec<fineprint_dsl::ability::AbilityAST>> {
    let text = line.original.to_ascii_lowercase();
    if !text.contains("named ") && !text.contains(", a legendary ") {
        return Some(ast);
    }
    let mut nodes = serde_json::to_value(&ast).ok()?;
    let mut work = vec![&mut nodes];
    while let Some(node) = work.pop() {
        match node {
            Value::Object(fields) if fields.get("pred").is_some_and(|p| p == "HAS_NAME") => {
                let value = fields.get_mut("value")?;
                if value["name"] == "~" {
                    if face.name.is_empty()
                        || !text.contains(&format!("named {}", face.name.to_ascii_lowercase()))
                    {
                        return None;
                    }
                    value["name"] = json!(face.name);
                } else if let Some(marker) = value["name"].as_str()
                    && marker.starts_with("~named ")
                {
                    value["name"] =
                        json!(super::tokens::printed_name(&line.original, &text, marker)?);
                }
            }
            Value::Object(fields) => {
                if let Some(name) = fields.get_mut("name")
                    && let Some(marker) = name.as_str()
                    && (marker.starts_with("~create ") || marker.starts_with("~named "))
                {
                    *name = json!(super::tokens::printed_name(&line.original, &text, marker)?);
                }
                work.extend(fields.values_mut());
            }
            Value::Array(items) => work.extend(items),
            _ => {}
        }
    }
    serde_json::from_value(nodes).ok()
}

/// Intersect the card description with the intended hand. Never enumerate
/// other hands or let a chooser pick something in the library instead.
/// One filter representation for a card seen in a hand or among a
/// fixed set of library cards. The caller supplies the zone and identity.
pub(super) fn inspected_card(kind: &str, quality: &str) -> Option<Value> {
    let mut filter = if matches!(kind, "noncreature, nonland" | "nonland, noncreature") {
        let mut terms = vec![
            super::selection::typed_card("noncreature")?,
            super::selection::typed_card("nonland")?,
        ];
        if !quality.is_empty() {
            terms.push(super::selection::library_card("", quality, true)?);
            terms.last_mut()?.as_object_mut()?.remove("zones");
        }
        json!({"op":"AND","conditions":terms})
    } else {
        super::selection::library_card(kind, quality, true)?
    };
    filter.as_object_mut()?.remove("zones");
    Some(filter)
}

pub(super) fn permanent_kind(kind: &str) -> bool {
    kind.replace(", or ", " or ")
        .replace(", ", " or ")
        .split(" or ")
        .all(|item| {
            item.split_whitespace().any(|w| {
                matches!(
                    w,
                    "land"
                        | "permanent"
                        | "creature"
                        | "artifact"
                        | "enchantment"
                        | "battle"
                        | "luminary"
                ) || subtype_implies_permanent(w)
            })
        })
}

// CR 205.3. Only subtypes exclusive to permanent types imply a
// permanent card. In particular, Kindred spells can have creature types.
fn subtype_implies_permanent(word: &str) -> bool {
    let Some(name) = super::selection::subtype(word) else {
        return false;
    };
    fineprint_dsl::vocab::RulesVocabulary::bundled().is_ok_and(|vocab| {
        ["Land", "Artifact", "Enchantment", "Battle", "Luminary"]
            .into_iter()
            .any(|group| vocab.subtypes_of(group).any(|subtype| subtype == name))
    })
}

fn return_card(
    objects: Value,
    destination: Pair<'_, Rule>,
    own: bool,
    group: bool,
) -> Option<Value> {
    if destination.as_rule() == Rule::return_hand {
        if destination.as_str().ends_with("your hand") && !own {
            return None;
        }
        return Some(json!({"op":"MOVE","objects":objects,"toZone":"HAND"}));
    }
    let mut op = json!({"op":"MOVE","objects":objects,"toZone":"BATTLEFIELD"});
    let mut controller = own;
    let mut state = false;
    for modifier in destination.into_inner() {
        match modifier.as_rule() {
            Rule::entry_mod if !state => {
                entry_modifier(&mut op, modifier, group)?;
                state = true;
            }
            Rule::incoming_counters => entry_modifier(&mut op, modifier, group)?,
            Rule::control_clause => controller = modifier.as_str() == " under your control",
            _ => return None,
        }
    }
    if controller {
        op["underControlOf"] = json!({"ref":"CONTROLLER"});
    }
    Some(op)
}

/// CR 608.2d. An unspecified single graveyard cannot be silently
/// interpreted as a union of several players' graveyards.
fn choose_return(
    selected: Pair<'_, Rule>,
    origin: &str,
    destination: Pair<'_, Rule>,
) -> Option<Value> {
    let text = selected.as_str();
    let mut parts = selected.into_inner().peekable();
    let n = parts
        .next_if(|p| p.as_rule() == Rule::quantity)
        .map(super::semantic::literal);
    let choice = if text.starts_with("all ") {
        None
    } else {
        Some(hand_choice(&n??, text.starts_with("up to "), false))
    };
    let single = choice
        .as_ref()
        .is_some_and(|choice| choice["max"]["LITERAL"] == 1);
    let kind = parts
        .next_if(|p| p.as_rule() == Rule::spell_kind)
        .map_or("", |p| p.as_str());
    if destination.as_rule() == Rule::battlefield_destination && !permanent_kind(kind) {
        return None;
    }
    let mut objects = inspected_card(kind, parts.next().map_or("", |p| p.as_str()))?;
    let own = origin == " from your graveyard";
    match origin {
        " from your graveyard" | " from an opponent's graveyard" if own || single => {
            let owner = if own { "CONTROLLER" } else { "EACH_OPPONENT" };
            objects = json!({"op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":owner}},objects]});
        }
        " from a graveyard" if single => {}
        " from graveyards" | " from all graveyards" => {}
        _ => return None,
    }
    objects["zones"] = json!(["GRAVEYARD"]);
    let mut op = return_card(objects, destination, own, !single)?;
    if let Some(choice) = choice {
        op["choice"] = choice;
    }
    Some(op)
}

fn hand_cards(owner: &Value, kind: &str, quality: &str) -> Option<Value> {
    let owned = json!({"pred":"OWNED_BY","player":owner});
    let filter = inspected_card(kind, quality)?;
    Some(json!({"zones":["HAND"],"op":"AND","conditions":[owned,filter]}))
}

fn hand_choice(n: &Value, up_to: bool, private: bool) -> Value {
    let mut choice = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"max":n});
    if up_to {
        choice["upTo"] = json!(true);
    } else {
        choice["min"] = n.clone();
    }
    if private {
        choice["hidden"] = json!(true);
    }
    choice
}

fn shown_edit(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    edit: Pair<'_, Rule>,
    objects: Value,
) -> Option<Value> {
    super::digital::perpetual(
        vocab,
        json!({"kind":"PERPETUAL","objects":objects,"power":0,"toughness":0}),
        edit.into_inner(),
    )
}

fn choose_edited(
    vocab: &fineprint_dsl::vocab::RulesVocabulary,
    edit: Pair<'_, Rule>,
    cards: Value,
    optional: bool,
    private: bool,
) -> Option<Value> {
    if edit.as_str().contains("if you do") && !optional {
        return None;
    }
    let mut choice = hand_choice(&json!({"LITERAL":1}), optional, private);
    choice["candidates"] = json!({"SELECTOR":cards});
    let edit = shown_edit(vocab, edit, json!({"ref":"BOUND","var":"$edited"}))?;
    Some(json!({"op":"CHOOSE_FROM","bind":"$edited","choice":choice,"body":[edit]}))
}

// CR 701.9b. The instruction controller chooses from the inspected
// subset. The hand owner is still the player who discards the card.
fn hand_removal(
    owner: Value,
    selector: Value,
    n: Value,
    up_to: bool,
    private: bool,
    optional: bool,
    result: &str,
) -> Value {
    let mut choice = hand_choice(&n, up_to, private);
    let step = if result.contains("exile ") {
        json!({"op":"MOVE","toZone":"EXILE","objects":selector,"choice":choice})
    } else {
        choice["candidates"] = json!({"SELECTOR":selector});
        json!({"op":"DISCARD","player":owner,"count":n,"choice":choice})
    };
    if optional {
        json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":[step]})
    } else {
        step
    }
}

// CR 122.6. These are part of the move, before any triggered ability
// observes the resulting object. Additional counters do not replace the
// permanent's own printed entry instructions.
fn entry_modifier(op: &mut Value, part: Pair<'_, Rule>, group: bool) -> Option<()> {
    match part.as_rule() {
        Rule::entry_mod => {
            for key in part.as_str().trim().split(" and ") {
                if op.get(key).is_some() {
                    return None;
                }
                op[key] = json!(true);
            }
        }
        Rule::incoming_counters => {
            if group == part.as_str().ends_with(" on it") {
                return None;
            }
            for counter in part.into_inner() {
                let mut parts = counter.into_inner();
                let n = super::semantic::literal(parts.next()?)?;
                let kind = parts.next()?.as_str();
                if op["entryCounters"].get(kind).is_some() {
                    return None;
                }
                op["entryCounters"][kind] = n;
            }
        }
        _ => return None,
    }
    Some(())
}

impl Targets {
    /// CR 608.2d, 118.12. The owner may choose zero cards, including
    /// when no matching card is available. Test that decision before
    /// moving the selected card, independently of replacements.
    pub(super) fn hand_outcome(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let mut fields = pair.into_inner();
        let mut action = self.hand_action(vocab, fields.next()?)?.pop()?;
        if action["op"] != "MOVE"
            || action["toZone"] != "BATTLEFIELD"
            || action["choice"]["min"]["LITERAL"] != 1
            || action["choice"]["max"]["LITERAL"] != 1
        {
            return None;
        }
        let positive = match fields.next()?.as_str() {
            "if you do, " => true,
            "if you don't, " => false,
            _ => return None,
        };
        let payoff = self.sequence(vocab, fields.next()?)?;
        let selected = json!({"ref":"BOUND","var":"$fromHand"});
        let mut choice = hand_choice(&json!({"LITERAL":1}), true, true);
        choice["candidates"] = json!({"SELECTOR":action["objects"]});
        action["objects"] = selected.clone();
        action.as_object_mut()?.remove("choice");
        let mut branch = json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":selected},"rhs":{"LITERAL":0}},"then":[action]});
        if positive {
            branch["then"].as_array_mut()?.extend(payoff);
        } else {
            branch["else"] = json!(payoff);
        }
        Some(json!({"op":"CHOOSE_FROM","choice":choice,"bind":"$fromHand","body":[branch]}))
    }

    /// CR 608.2f. Both private decisions precede the simultaneous entry.
    pub(super) fn hand_pair(&self, pair: Pair<'_, Rule>) -> Option<Value> {
        let mut fields = pair.into_inner();
        let owner = json!({"ref":"CONTROLLER"});
        let mut option = |key: &str| {
            let kind = fields.next()?.as_str();
            if !permanent_kind(kind) {
                return None;
            }
            let mut selector = hand_cards(&owner, kind, "")?;
            if key == "$secondHand" {
                selector["conditions"].as_array_mut()?.push(json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$firstHand"}}));
            }
            let mut choice = hand_choice(&json!({"LITERAL":1}), true, true);
            choice["candidates"] = json!({"SELECTOR":selector});
            Some(json!({"op":"CHOOSE_FROM","bind":key,"choice":choice}))
        };
        let mut a = option("$firstHand")?;
        let mut b = option("$secondHand")?;
        let mut movement = json!({"op":"MOVE","toZone":"BATTLEFIELD","objects":{"zones":["HAND"],"op":"OR","conditions":[
            {"pred":"SAME_AS","ref":"BOUND","var":"$firstHand"},{"pred":"SAME_AS","ref":"BOUND","var":"$secondHand"}]}});
        if let Some(modifier) = fields.next() {
            if modifier.as_str() != " tapped" {
                return None;
            }
            movement["tapped"] = json!(true);
        }
        b["body"] = json!([movement]);
        a["body"] = json!([b]);
        Some(a)
    }

    pub(super) fn hand_action(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let action = pair.into_inner().next()?;
        let text = action.as_str();
        let rule = action.as_rule();
        let mut parts = action.into_inner().peekable();
        let player = if parts.peek().is_some_and(|p| p.as_rule() == Rule::player) {
            Some(parts.next()?.as_str())
        } else {
            None
        };
        let owner = match player {
            Some(name) => self.reference(name)?,
            None => json!({"ref":"CONTROLLER"}),
        };
        let hand = json!({"zones":["HAND"],"pred":"OWNED_BY","player":owner});
        if rule == Rule::flexible_discard {
            let count = if let Some(amount) = parts.next() {
                super::semantic::literal(amount)?
            } else {
                json!({"COUNT":hand})
            };
            return Some(vec![json!({"op":"DISCARD","player":owner,"count":count,
                "choice":{"kind":"OBJECTS","chooser":owner,"upTo":true,"max":count,"hidden":true}})]);
        }
        if rule == Rule::discard_hand {
            // The combined count is at least each participant's hand size.
            // DISCARD clamps separately and batches all moves simultaneously.
            let mut actions = vec![json!({"op":"DISCARD","player":owner,"count":{"COUNT":hand}})];
            if let Some(redraw) = parts.next() {
                let n = super::semantic::literal(redraw.into_inner().next()?)?;
                actions.push(json!({"op":"DRAW","player":owner,"count":n}));
            }
            return Some(actions);
        }
        if matches!(rule, Rule::hand_put | Rule::hand_transfer) {
            let any = text.contains(" any number of ");
            let all = text.starts_with("exile all ");
            let n = if any || all {
                json!({"COUNT":hand})
            } else {
                super::semantic::literal(parts.next()?)?
            };
            let kind = parts
                .next_if(|p| matches!(p.as_rule(), Rule::spell_kind | Rule::hand_filter))
                .map_or("", |p| p.as_str());
            if rule == Rule::hand_put && !permanent_kind(kind) {
                return None;
            }
            let mut objects = hand_cards(
                &owner,
                kind,
                parts
                    .next_if(|p| p.as_rule() == Rule::quality)
                    .map_or("", |p| p.as_str()),
            )?;
            if let Some(limit) = parts.next_if(|p| p.as_rule() == Rule::hand_damage_limit) {
                if !self.event {
                    return None;
                }
                let cmp = if limit.as_str().contains("less") {
                    "LE"
                } else {
                    "EQ"
                };
                objects["conditions"]
                    .as_array_mut()?
                    .push(json!({"pred":"MANA_VALUE","cmp":cmp,"value":{"MEMORY":"event.amount"}}));
            }
            if let Some(alt) = parts.next_if(|p| p.as_rule() == Rule::library_alternative) {
                if n["LITERAL"] != 1 {
                    return None;
                }
                let mut terms = alt.into_inner();
                let other = terms.next()?.as_str();
                if !permanent_kind(other) {
                    return None;
                }
                let quality = terms.next().map_or("", |p| p.as_str());
                let second = inspected_card(other, quality)?;
                let first = objects["conditions"].as_array_mut()?.split_off(1);
                objects["conditions"]
                    .as_array_mut()?
                    .push(json!({"op":"OR","conditions":[{"op":"AND","conditions":first},second]}));
            }
            let choice = hand_choice(&n, any || text.contains(" up to "), true);
            if rule == Rule::hand_transfer {
                let mut step = if text.starts_with("reveal ") {
                    json!({"op":"REVEAL","objects":objects})
                } else if text.starts_with("exile ") {
                    let mut move_card = json!({"op":"MOVE","objects":objects,"toZone":"EXILE"});
                    if text.ends_with(" face down") {
                        move_card["faceDown"] = json!(true);
                    }
                    move_card
                } else {
                    // CR 401.4. The normal zone-change procedure asks the
                    // owner for a private ordering of the selected block.
                    let position = if text.contains(" on top ") {
                        "TOP"
                    } else {
                        "BOTTOM"
                    };
                    json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":position})
                };
                if !all {
                    step["choice"] = choice;
                }
                return Some(vec![step]);
            }
            let mut action =
                json!({"op":"MOVE","objects":objects,"toZone":"BATTLEFIELD","choice":choice});
            for modifier in parts {
                if modifier.as_str() == " transformed" {
                    return None;
                }
                if modifier.as_rule() == Rule::entry_host {
                    action["attachedTo"] = self.entry_host(modifier)?;
                } else {
                    entry_modifier(&mut action, modifier, n["LITERAL"] != 1)?;
                }
            }
            return Some(vec![action]);
        }
        if rule == Rule::exposed_hand {
            let name = player?;
            if name.starts_with("each ") {
                return None;
            }
            let exposure = parts.next()?;
            let random = exposure.as_str().contains(" at random ");
            let all = exposure.as_rule() == Rule::exposed_all;
            let mut fields = exposure.into_inner();
            let n = if all {
                None
            } else {
                Some(self.expression(fields.next()?, None)?)
            };
            let kind = fields.next().map_or("", |p| p.as_str());
            let cards = hand_cards(&owner, kind, "")?;
            let seen = if all {
                cards.clone()
            } else {
                json!({"ref":"BOUND","var":"$shown"})
            };
            let mut body = vec![json!({"op":"REVEAL","objects":seen})];
            if let Some(edit) = parts.next_if(|p| p.as_rule() == Rule::shown_edit) {
                if n != Some(json!({"LITERAL":1})) || edit.as_str().contains("if you do") {
                    return None;
                }
                body.push(shown_edit(vocab, edit, seen)?);
            } else if let Some(use_value) = parts.next_if(|p| p.as_rule() == Rule::exposed_value) {
                if n != Some(json!({"LITERAL":1})) {
                    return None;
                }
                // CR 608.2h. Use only the revealed identity, before
                // it can move. An empty hand cannot supply this value.
                let value = json!({"ATTR":{"ref":"BOUND","var":"$shown","attr":"MANA_VALUE"}});
                let action = if use_value.as_str().starts_with(". you gain life ") {
                    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":value})
                } else if use_value.as_str().starts_with(". that player loses life ") {
                    json!({"op":"LOSE_LIFE","player":owner,"amount":value})
                } else if use_value.as_str().starts_with(". ~ deals damage ") {
                    json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":owner,"amount":value})
                } else {
                    let mut action = self.instruction(vocab, use_value.into_inner().next()?)?;
                    let mut bound = false;
                    for part in action.get_mut("effects")?.as_array_mut()? {
                        if part["modification"]["op"] == "MODIFY_PT" {
                            for field in ["power", "toughness"] {
                                bound |= super::amounts::bind_x(
                                    &mut part["modification"][field],
                                    &value,
                                );
                            }
                        }
                    }
                    if !bound {
                        return None;
                    }
                    action
                };
                body.push(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"COUNT":seen},"rhs":{"LITERAL":1}},"then":[action]}));
            } else if let Some(pick) = parts.next() {
                let optional = pick.as_str().starts_with(". you may choose ");
                let action = pick.into_inner().next()?;
                let result = action.as_str();
                if result.contains("that opponent") && !name.ends_with("opponent")
                    || result.contains("if you do") && !optional
                    || result.ends_with("those cards")
                    || result.ends_with("them")
                {
                    return None;
                }
                body.push(if action.as_rule() == Rule::shown_edit {
                    choose_edited(vocab, action, seen, optional, false)?
                } else {
                    hand_removal(
                        owner.clone(),
                        seen,
                        json!({"LITERAL":1}),
                        false,
                        false,
                        optional,
                        result,
                    )
                });
            }
            let Some(n) = n else { return Some(body) };
            let mut choice = hand_choice(&n, false, true);
            choice["chooser"] = owner;
            choice["candidates"] = json!({"SELECTOR":cards});
            if random {
                choice["random"] = json!(true);
            }
            return Some(vec![
                json!({"op":"CHOOSE_FROM","bind":"$shown","choice":choice,"body":body}),
            ]);
        }
        let private = text.starts_with("look at ");
        let mut actions = vec![if private {
            json!({"op":"LOOK_AT","objects":hand,"player":{"ref":"CONTROLLER"}})
        } else {
            json!({"op":"REVEAL","objects":hand})
        }];
        let Some(pick) = parts.next() else {
            return Some(actions);
        };
        let name = player?;
        if name.starts_with("each ") {
            return None;
        }
        if pick.as_rule() == Rule::hand_sweep {
            let text = pick.as_str();
            if private && text.starts_with(" and discards") {
                return None;
            }
            let mut parts = pick.into_inner().peekable();
            let amount = parts.next_if(|p| p.as_rule() == Rule::quantity);
            let kind = parts
                .next_if(|p| p.as_rule() == Rule::hand_filter)
                .map_or("", |p| p.as_str());
            let quality = if text.ends_with(" with that name") {
                if !self.declared_card_name {
                    return None;
                }
                " with the chosen name"
            } else {
                parts.next().map_or("", |p| p.as_str())
            };
            let cards = hand_cards(&owner, kind, quality)?;
            let count = match amount {
                Some(n) => super::semantic::literal(n)?,
                None => json!({"COUNT":cards}),
            };
            let mut choice = hand_choice(&count, false, private);
            choice["candidates"] = json!({"SELECTOR":cards});
            if !text.ends_with(" of your choice") {
                choice["chooser"] = owner.clone();
            }
            if text.ends_with(" at random") {
                choice["random"] = json!(true);
            }
            actions.push(json!({"op":"DISCARD","player":owner,"count":count,"choice":choice}));
            return Some(actions);
        }
        let optional = pick.as_str().starts_with(". you may choose ");
        let up_to = pick.as_str().contains("up to ");
        let mut args = pick.into_inner();
        let n = super::semantic::literal(args.next()?)?;
        let (mut kind, mut quality) = ("", "");
        let mut exclude_basic = false;
        let mut include_yard = false;
        let result = loop {
            let part = args.next()?;
            match part.as_rule() {
                Rule::hand_filter | Rule::types => kind = part.as_str(),
                Rule::quality if quality.is_empty() => quality = part.as_str(),
                Rule::hand_not_basic => exclude_basic = true,
                Rule::exposed_zones => include_yard = true,
                Rule::shown_edit
                    if n == json!({"LITERAL":1}) && !exclude_basic && !up_to && !include_yard =>
                {
                    let selector = hand_cards(&owner, kind, quality)?;
                    actions.push(choose_edited(vocab, part, selector, optional, private)?);
                    return Some(actions);
                }
                Rule::hand_result | Rule::hand_extract | Rule::picked_library => {
                    break part.as_str();
                }
                _ => return None,
            }
        };
        if result.contains("that opponent") && !name.ends_with("opponent")
            || result.contains("if you do") && !optional
        {
            return None;
        }
        let mut selector = hand_cards(&owner, kind, quality)?;
        if include_yard {
            if !matches!(result, " and exile it" | ". exile it" | ". exile that card")
                || n != json!({"LITERAL":1})
                || up_to
            {
                return None;
            }
            selector["zones"] = json!(["HAND", "GRAVEYARD"]);
        }
        if exclude_basic {
            let basic = inspected_card("basic land", "")?;
            selector["conditions"]
                .as_array_mut()?
                .push(json!({"op":"NOT","condition":basic}));
        }
        if result.ends_with(" library") {
            if n != json!({"LITERAL":1}) || up_to || include_yard {
                return None;
            }
            // CR 401.2, 701.21. Preserve the private look and do not
            // shuffle a library if no object was selected in the hand.
            let chosen = json!({"ref":"BOUND","var":"$handPick"});
            let mut choice = hand_choice(&n, optional, private);
            choice["candidates"] = json!({"SELECTOR":selector});
            let position = if result.contains(" on the bottom of ") {
                "BOTTOM"
            } else {
                "TOP"
            };
            let mut body =
                vec![json!({"op":"MOVE","objects":chosen,"toZone":"LIBRARY","position":position})];
            if result.contains("shuffles ") {
                body.push(json!({"op":"SHUFFLE","player":owner}));
            }
            actions.push(json!({"op":"CHOOSE_FROM","bind":"$handPick","choice":choice,
                "body":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":chosen},"rhs":{"LITERAL":0}},
                    "then":body}]}));
            return Some(actions);
        }
        if let Some(rider) = args.next() {
            if n != json!({"LITERAL":1}) || up_to {
                return None;
            }
            let selected = json!({"ref":"BOUND","var":"$handPick"});
            let mut choice = hand_choice(&n, optional, private);
            choice["candidates"] = json!({"SELECTOR":selector});
            let follow = match rider.as_rule() {
                Rule::exile_duration if result.contains("exile ") => {
                    json!({"op":"EXILE_UNTIL","objects":selected,"duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}})
                }
                Rule::discard_draw
                    if optional && result.contains("discards ") && result.contains("if you do") =>
                {
                    let draw = super::semantic::literal(rider.into_inner().next()?)?;
                    let discard = hand_removal(
                        owner.clone(),
                        selected.clone(),
                        n,
                        false,
                        private,
                        false,
                        result,
                    );
                    let actions = json!([discard,{"op":"DRAW","player":owner,"count":draw}]);
                    json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":selected},"rhs":{"LITERAL":0}},
                            "then":actions})
                }
                Rule::hand_declined if optional && result.contains("if you do") => {
                    if !name.ends_with("opponent") && rider.as_str().contains("that opponent") {
                        return None;
                    }
                    // The choice is made before the move. A replacement that
                    // redirects a discard doesn't undo the affirmative choice.
                    let previous = self.declared_player.replace(owner.clone());
                    let fallback = self.sequence(vocab, rider.into_inner().next()?)?;
                    self.declared_player = previous;
                    let action =
                        hand_removal(owner, selected.clone(), n, false, false, false, result);
                    json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":selected},"rhs":{"LITERAL":0}},
                        "then":[action],"else":fallback})
                }
                _ => return None,
            };
            actions.push(
                json!({"op":"CHOOSE_FROM","bind":"$handPick","choice":choice,"body":[follow]}),
            );
        } else if result.starts_with(". search ") {
            if optional || up_to || n != json!({"LITERAL":1}) {
                return None;
            }
            // Only a selected name authorizes the second private search.
            // Empty hands neither open the library nor cause a shuffle.
            let reference = json!({"ref":"BOUND","var":"$namedCard"});
            let count = json!({"COUNT":{"zones":["GRAVEYARD","HAND","LIBRARY"],"pred":"OWNED_BY","player":owner}});
            let mut search = json!({"op":"SEARCH_LIBRARY","player":owner,"includeHand":true,
                "includeGraveyard":true,"count":count,"toZone":"EXILE",
                "selector":{"zones":["LIBRARY"],"pred":"SHARES","attr":"NAME","with":reference},
                "choice":{"kind":"OBJECTS","hidden":true,"chooser":{"ref":"CONTROLLER"},
                    "revealTo":{"ref":"CONTROLLER"},"max":count}});
            if result.contains("any number of") {
                search["choice"]["upTo"] = json!(true);
            }
            let mut choice = hand_choice(&n, false, private);
            choice["candidates"] = json!({"SELECTOR":selector});
            actions.push(json!({"op":"CHOOSE_FROM","bind":"$namedCard","choice":choice,
                "body":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"GT","lhs":{"COUNT":reference},"rhs":{"LITERAL":0}},
                    "then":[search,{"op":"SHUFFLE","player":owner}]}]}));
        } else {
            actions.push(hand_removal(
                owner, selector, n, up_to, private, optional, result,
            ));
        }
        Some(actions)
    }

    pub(super) fn graveyard(&mut self, target: Pair<'_, Rule>, origin: &str) -> Option<Value> {
        if target.as_rule() != Rule::yard_target {
            if origin != " from your graveyard" {
                return None;
            }
            return self.reference(target.as_str());
        }
        let text = target.as_str().replace(" cards each with ", " cards with ");
        let reference = self.reference(&text)?;
        let slot = self.slots.last_mut()?;
        if origin.ends_with("a single graveyard") {
            slot["singleGraveyard"] = json!(true);
        }
        let predicate = &mut slot["selector"];
        if !origin.ends_with("your graveyard") {
            if origin.ends_with("an opponent's graveyard") {
                predicate["conditions"][0]["player"]["ref"] = json!("EACH_OPPONENT");
            } else {
                let conditions = predicate["conditions"].as_array_mut()?;
                conditions.remove(0);
                if conditions.len() == 1 {
                    let mut item = conditions.pop()?;
                    item["zones"] = json!(["GRAVEYARD"]);
                    *predicate = item;
                }
            }
        }
        Some(reference)
    }

    /// CR 608.2c, 611.2c. Control can invalidate the original selector
    /// immediately. Untap and grant to the same specific objects.
    pub(super) fn control_series(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let position = pair.as_span().start();
        let mut parts = pair.into_inner();
        let who = parts.next()?.as_str();
        let mut objects = self.reference(who)?;
        let next = parts.next()?;
        let group = objects.get("ref").is_none();
        let plural = group
            || objects["slot"]
                .as_u64()
                .is_some_and(|n| self.slots[n as usize]["max"] != 1);
        if plural != (next.as_rule() == Rule::take_group) {
            return None;
        }
        for noun in ["creature", "artifact"] {
            if next.as_str().contains(noun) && !who.contains(noun) {
                return None;
            }
        }
        let mut steps = vec![];
        if group {
            let key = format!("control.members.{position}");
            steps.push(json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":objects}));
            objects = json!({"ref":"REMEMBERED","key":key});
        }
        let duration = json!({"kind":"UNTIL_END_OF_TURN"});
        steps.push(json!({"op":"GAIN_CONTROL","objects":objects,"duration":duration}));
        steps.push(json!({"op":"TAP_OR_UNTAP","action":"UNTAP","objects":objects}));
        let grants = parts.next()?;
        if plural != grants.as_str().starts_with("gain ") {
            return None;
        }
        let mut changes = vec![];
        let mut choice = super::forms::ColorGrant::default();
        for word in grants.into_inner() {
            super::forms::grant(vocab, word, &objects, position, &mut changes, &mut choice)?;
        }
        steps.push(choice.finish(duration, changes)?);
        Some(steps)
    }

    fn entry_host(&mut self, clause: Pair<'_, Rule>) -> Option<Value> {
        let host = clause.as_str().strip_prefix(" attached to ")?;
        if matches!(host, "that creature" | "that permanent") {
            return (self.event && self.immediate_subject)
                .then(|| json!({"ref":"BOUND","var":"$triggerSubject"}));
        }
        self.reference(host)
    }

    pub(super) fn zone_effect(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        rule: Rule,
        text: &str,
        parts: Parts<'_>,
    ) -> Option<Value> {
        if rule == Rule::library_choice {
            let mut terms = parts;
            let objects = match terms.next() {
                None => self.singular_source("it")?,
                Some(item) if item.as_rule() == Rule::yard_target => {
                    self.graveyard(item, terms.next()?.as_str())?
                }
                Some(item) if item.as_rule() == Rule::mixed_library_target => {
                    // CR 110.1, 112.1. Across these zones a permanent
                    // must meet the stated quality. Spells and any named
                    // graveyard cards form the nonpermanent branch.
                    let yard = item.as_str().ends_with("in a graveyard");
                    let mut kind =
                        super::selection::live_filter(item.into_inner().next()?.as_str(), false)?;
                    kind.as_object_mut()?.remove("zones");
                    let mut zones = vec!["STACK", "BATTLEFIELD"];
                    if yard {
                        zones.push("GRAVEYARD");
                    }
                    let selector = json!({"zones":zones,"op":"OR","conditions":[
                        {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},kind]},
                        {"op":"AND","conditions":[{"pred":"IS_CARD_OR_TOKEN"},
                            {"op":"NOT","condition":{"pred":"IS_PERMANENT"}}]}]});
                    let slot = self.slots.len();
                    self.slots
                        .push(json!({"slot":slot,"selector":selector,"min":1,"max":1}));
                    json!({"ref":"TARGET","slot":slot})
                }
                Some(item) if self.departure && item.as_str() == "~" => {
                    json!({"ref":"BOUND","var":"$triggerSubject"})
                }
                Some(item) => self.singular_source(item.as_str())?,
            };
            if let Some(i) = objects["slot"].as_u64()
                && self.slots.get(usize::try_from(i).ok()?)?["max"] != 1
            {
                return None;
            }
            let player = if text.starts_with("put ") {
                json!({"ref":"CONTROLLER"})
            } else {
                json!({"ref":"OWNER_OF","of":objects})
            };
            return Some(json!({"op":"PUT_ON_TOP_OR_BOTTOM","objects":objects,"player":player}));
        }
        if rule == Rule::player_exiles {
            // CR 608.2d, 609.3. Only the player is targeted. They select
            // their own cards on resolution and must choose as many as
            // possible for an exact count, even from a smaller zone.
            let mut parts = parts;
            let who = self.reference(parts.next()?.as_str())?;
            let n = super::semantic::literal(parts.next()?)?;
            let origin = parts.next()?;
            let hidden = origin.as_rule() == Rule::exile_from_hand;
            let mut choice = hand_choice(&n, text.contains(" up to "), hidden);
            choice["chooser"] = who.clone();
            let objects = match origin.as_rule() {
                Rule::exile_from_hand => hand_cards(&who, "", "")?,
                Rule::exile_from_yard => {
                    let kind = origin.into_inner().next().map_or("", |k| k.as_str());
                    let mut objects = hand_cards(&who, kind, "")?;
                    objects["zones"] = json!(["GRAVEYARD"]);
                    objects
                }
                Rule::exile_controlled => {
                    let noun = origin.into_inner().next()?.as_str();
                    let mut filter = super::selection::filter(noun, false)?;
                    filter.as_object_mut()?.remove("zones");
                    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                        {"pred":"CONTROLLED_BY","player":who},filter]})
                }
                _ => return None,
            };
            let mut step = json!({"op":"MOVE","objects":objects,"toZone":"EXILE","choice":choice});
            if text.ends_with(" face down") {
                step["faceDown"] = json!(true);
            }
            return Some(step);
        }
        let edit = (rule == Rule::yard_move)
            .then(|| parts.clone().find(|p| p.as_rule() == Rule::shown_edit))
            .flatten();
        let host = (rule == Rule::yard_move)
            .then(|| parts.clone().find(|p| p.as_rule() == Rule::entry_host))
            .flatten();
        let mut step = self.zone_instruction(rule, text, parts)?;
        if let Some(host) = host {
            if step["op"] != "MOVE" || step["toZone"] != "BATTLEFIELD" {
                return None;
            }
            step["attachedTo"] = self.entry_host(host)?;
        }
        if let Some(edit) = edit {
            if edit.as_str().starts_with(". if you do")
                || step["op"] != "MOVE"
                || step["toZone"] != "BATTLEFIELD"
                || !(step["objects"]["ref"] == "SELF"
                    || step["objects"]["slot"]
                        .as_u64()
                        .and_then(|n| self.slots.get(n as usize))
                        .is_some_and(|slot| slot["min"] == 1 && slot["max"] == 1))
            {
                return None;
            }
            // CR 400.7j. Follow the card only after it actually entered.
            let change = shown_edit(vocab, edit, json!({"ref":"BOUND","var":"$returned"}))?;
            return Some(json!({"op":"FOLLOW_MOVE","bind":"$returned","body":[step,change]}));
        }
        Some(step)
    }

    fn zone_instruction(&mut self, rule: Rule, text: &str, mut parts: Parts<'_>) -> Option<Value> {
        // CR 601.2c. Bind a named recipient in printed order before
        // creating any destination object slots. Last-known recipients
        // refer to the previous instruction, never the following target.
        let player = if parts.peek()?.as_rule() == Rule::control_recipient {
            Some(match parts.next()?.as_str() {
                "the player to your left" => json!({"players":"PLAYER_ON_LEFT"}),
                "the player to your right" => json!({"players":"PLAYER_ON_RIGHT"}),
                who => self.reference(who)?,
            })
        } else {
            None
        };
        let first = parts.next()?;
        let object = first.as_str();
        if first.as_rule() == Rule::parallel_yard {
            let scope = parts.next()?.as_str();
            let destination = parts.next()?;
            if !scope.ends_with("your graveyard") {
                return None;
            }
            let mut selected = vec![];
            for target in first.into_inner() {
                if destination.as_rule() == Rule::battlefield_destination
                    && target
                        .as_str()
                        .split_whitespace()
                        .any(|w| matches!(w, "instant" | "sorcery"))
                {
                    return None;
                }
                let mut predicate = self.graveyard(target, scope)?;
                if predicate["ref"] != "TARGET" {
                    return None;
                }
                predicate["pred"] = json!("SAME_AS");
                selected.push(predicate);
            }
            // CR 115.3, 608.2b. A card chosen by two different slots
            // is moved only once. An unfilled or illegal slot contributes
            // no objects, without stopping other legal targets.
            let objects = json!({"zones":["GRAVEYARD"],"op":"OR","conditions":selected});
            return return_card(objects, destination, true, true);
        }
        if first.as_rule() == Rule::yard_selection {
            return choose_return(first, parts.next()?.as_str(), parts.next()?);
        }
        if first.as_rule() == Rule::return_choice {
            // CR 608.2d. This choice belongs to the resolving instruction,
            // so a permanent with shroud is still an available choice.
            let (article, noun) = object.split_once(' ')?;
            let selector = super::selection::filter(noun, article == "another")?;
            return Some(json!({"op":"MOVE", "objects":selector, "toZone":"HAND",
                "choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},
                "min":{"LITERAL":1},"max":{"LITERAL":1}}}));
        }
        let grave_subject =
            self.grave_source && (object == "~" || object == "it" && self.slots.is_empty());
        // CR 400.3. "Your hand/library" and the owner's zone coincide
        // only for a target known to be owned by the resolving controller.
        let own_target = object.ends_with(" you own") && object.contains("target ");
        if !grave_subject
            && !own_target
            && (rule == Rule::bounce && text.ends_with(" to your hand")
                    // CR 400.3. A card that just left the battlefield goes to its owner's
                    // hand whoever the sentence calls "your".
                    && !((self.departure || self.event_dies) && matches!(object, "it" | "~"))
                || rule == Rule::move_library
                    && first.as_rule() != Rule::yard_target
                    && text.ends_with(" of your library"))
        {
            return None;
        }
        let from_yard = matches!(rule, Rule::yard_exile | Rule::yard_move)
            || rule == Rule::move_library && first.as_rule() == Rule::yard_target;
        let objects = if first.as_rule() == Rule::spell_permanent {
            self.spell_or_permanent(object)?
        } else if first.as_rule() == Rule::joined_targets {
            self.joined_targets(first)?
        } else if first.as_rule() == Rule::self_and_other {
            self.self_and_other(first)?
        } else if (grave_subject
            && matches!(
                rule,
                Rule::bounce | Rule::move_library | Rule::reentry | Rule::exile
            ))
            || (rule == Rule::attach && object == "it" && self.event_self && self.slots.is_empty())
        {
            json!({"ref":"SELF"})
        } else if self.departure
            && object == "~"
            && matches!(
                rule,
                Rule::yard_move | Rule::reentry | Rule::exile | Rule::bounce
            )
        {
            if from_yard && parts.next()?.as_str() != " from your graveyard" {
                return None;
            }
            json!({"ref":"BOUND","var":"$triggerSubject"})
        } else if from_yard {
            let scope = parts.next()?.as_str();
            self.graveyard(first, scope)?
        } else {
            self.reference(object)?
        };
        Some(match rule {
            Rule::exile if parts.next().is_some() => {
                json!({"op":"EXILE_UNTIL","objects":objects,"duration":{"kind":"WHILE_SOURCE_ON_BATTLEFIELD"}})
            }
            Rule::exile | Rule::yard_exile => {
                json!({"op":"MOVE","objects":objects,"toZone":"EXILE"})
            }
            Rule::bounce => json!({"op":"MOVE","objects":objects,"toZone":"HAND"}),
            Rule::move_library => {
                let position = parts.next()?.as_str().to_ascii_uppercase();
                if from_yard {
                    // CR 400.3, 401.4. MOVE puts a card into its owner's
                    // library. Keep the existing graveyard restrictions and
                    // reject mismatched wording or another player's ordering.
                    let own = text.contains("your graveyard");
                    let opponent = text.contains("an opponent's graveyard");
                    let single = self.slots.last()?["max"] == 1;
                    match parts.next()?.as_str() {
                        "your library" if own => {}
                        "their library" if opponent && single => {}
                        "its owner's library" if single => {}
                        "their owners' libraries" if !single => {}
                        _ => return None,
                    }
                    if !own && text.ends_with(" in any order") {
                        return None;
                    }
                }
                json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":position})
            }
            Rule::yard_move | Rule::reentry => {
                let destination = parts.next()?;
                if destination.as_rule() == Rule::battlefield_destination
                    && object
                        .split_whitespace()
                        .any(|w| matches!(w, "instant" | "sorcery"))
                {
                    return None;
                }
                let group = objects["slot"]
                    .as_u64()
                    .and_then(|n| self.slots.get(n as usize))
                    .is_some_and(|slot| slot["max"] != 1);
                return return_card(
                    objects,
                    destination,
                    grave_subject || from_yard && text.contains("your graveyard"),
                    group,
                );
            }
            Rule::attach => {
                let recipient = parts.next()?;
                let to = if recipient.as_rule() == Rule::attach_selection {
                    super::selection::live_filter(recipient.as_str().split_once(' ')?.1, false)?
                } else {
                    // CR 701.3a. Nothing attaches to itself, so after one target "it" is the
                    // permanent whose own event this is.
                    if recipient.as_str() == "it"
                        && self.event_self
                        && objects["ref"] == "TARGET"
                        && self.slots.len() == self.first_slot + 1
                    {
                        json!({"ref":"SELF"})
                    } else {
                        self.reference(recipient.as_str())?
                    }
                };
                json!({"op":"ATTACH","objects":objects,"to":to})
            }
            Rule::phase_out => json!({"op":"PHASE_OUT","objects":objects}),
            Rule::exchange_control => {
                let size = |slots: &[Value], reference: &Value| -> Option<u64> {
                    let Some(slot) = reference["slot"].as_u64() else {
                        return reference.get("ref").map(|_| 1);
                    };
                    let slot = slots.get(usize::try_from(slot).ok()?)?;
                    (slot["min"] == slot["max"])
                        .then(|| slot["min"].as_u64())
                        .flatten()
                };
                let second = if let Some(second) = parts.next() {
                    let other = self.reference(second.as_str())?;
                    if size(&self.slots, &objects)? != 1 || size(&self.slots, &other)? != 1 {
                        return None;
                    }
                    other
                } else {
                    if size(&self.slots, &objects)? != 2 {
                        return None;
                    }
                    objects.clone()
                };
                json!({"op":"EXCHANGE_CONTROL","first":objects,"second":second})
            }
            Rule::control_change => {
                let term = parts.next_if(|p| p.as_rule() != Rule::spell_retarget);
                let retarget = parts.next().is_some();
                // CR 110.2, 112.2. A spell isn't a permanent: its controller changes
                // while it is on the stack, for as long as it is there.
                let zones = (objects["slot"].as_u64())
                    .and_then(|n| self.slots.get(usize::try_from(n).ok()?))
                    .and_then(|slot| slot["selector"]["zones"].as_array());
                if object == "that spell" || zones.is_some_and(|z| z.contains(&json!("STACK"))) {
                    if term.is_some() || player.is_some() || zones.is_some_and(|z| z.len() != 1) {
                        return None;
                    }
                    let mut params = json!({"objects":objects});
                    if retarget {
                        params["newTargets"] = json!(true);
                    }
                    return Some(
                        json!({"op":"NATIVE_EFFECT","id":"native.spell.gain_control",
                        "version":1,"params":params}),
                    );
                }
                if retarget {
                    return None;
                }
                let duration = if let Some(d) = term {
                    modal::duration(d)?
                } else {
                    json!({"kind":"PERMANENT"})
                };
                let mut transfer =
                    json!({"op":"GAIN_CONTROL","objects":objects,"duration":duration});
                if let Some(player) = player {
                    transfer["player"] = player;
                }
                transfer
            }
            Rule::transform_object => {
                let action = if text.starts_with("turn ") {
                    if text.ends_with(" face up") {
                        "TURN_FACE_UP"
                    } else if text.ends_with(" face down") {
                        "TURN_FACE_DOWN"
                    } else {
                        return None;
                    }
                } else {
                    if text.ends_with(" face up") || text.ends_with(" face down") {
                        return None;
                    }
                    if text.starts_with("convert ") {
                        "CONVERT"
                    } else {
                        "TRANSFORM"
                    }
                };
                json!({"op":action,"objects":objects})
            }
            _ => return None,
        })
    }
}

impl Targets {
    pub(super) fn blink(
        &mut self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let key = format!("action.reentry.exiled.{}", pair.as_span().start());
        let mut parts = pair.into_inner().peekable();
        let who = parts.next()?;
        let subset = who.as_rule() == Rule::blink_subset;
        let objects = if subset {
            super::selection::live_filter(who.as_str().strip_prefix("any number of ")?, false)?
        } else {
            self.reference(who.as_str())?
        };
        let during = parts.next_if(|p| p.as_rule() == Rule::blink_edit);
        let early = parts.next_if(|p| p.as_rule() == Rule::blink_when);
        let pronoun = parts.next()?.as_str();
        let group = subset
            || who.as_str().starts_with("all ")
            || who.as_str().starts_with("each ")
            || objects
                .get("slot")
                .and_then(Value::as_u64)
                .and_then(|n| self.slots.get(n as usize))
                .is_some_and(|slot| slot["max"].as_u64().is_some_and(|n| n > 1));
        if group && during.is_some()
            || pronoun == "~" && who.as_str() != "~"
            || group != matches!(pronoun, "them" | "those cards" | "the exiled cards")
        {
            return None;
        }
        let destination = parts.next()?;
        let late = parts.next();
        if early.is_some() && late.is_some() {
            return None;
        }
        let when = early.or(late);
        let saved = json!({"ref":"REMEMBERED","key":key});
        let linked = if when.is_some() {
            json!({"ref":"BOUND","var":"$returning"})
        } else if subset {
            json!({"ref":"BOUND","var":"$exiledNow"})
        } else {
            saved.clone()
        };
        let mut back = json!({"op":"MOVE","objects":linked,"toZone":"BATTLEFIELD"});
        for part in destination.into_inner() {
            match part.as_rule() {
                Rule::entry_mod if back.get(part.as_str().trim()).is_none() => {
                    if part.as_str() == " transformed" && who.as_str() != "~" {
                        return None;
                    }
                    entry_modifier(&mut back, part, group)?;
                }
                Rule::incoming_counters => entry_modifier(&mut back, part, group)?,
                Rule::control_clause => {
                    if part.as_str() == " under your control" {
                        back["underControlOf"] = json!({"ref":"CONTROLLER"});
                    }
                }
                _ => return None,
            }
        }
        if let Some(when) = when {
            let whose = if when.as_str().contains("your next") {
                json!({"ref":"CONTROLLER"})
            } else {
                json!({"players":"ALL_PLAYERS"})
            };
            let capture = if subset {
                json!({"ref":"BOUND","var":"$exiledNow"})
            } else {
                json!({"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key})
            };
            back = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"END","whose":whose},
                "captures":{"$returning":capture},
                "effect":[back]});
        }
        if subset {
            // CR 400.7j, 603.7c. Select before moving, then retain only
            // new card identities that reached exile, never old tokens.
            return Some(vec![
                json!({"op":"CHOOSE_FROM","bind":"$departing","choice":{
                    "kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"upTo":true,
                    "max":{"COUNT":objects},"candidates":{"SELECTOR":objects}
                },"body":[{"op":"FOLLOW_MOVE","bind":"$exiledNow","body":[
                    {"op":"MOVE","objects":{"ref":"BOUND","var":"$departing"},"toZone":"EXILE"},back
                ]}]}),
            ]);
        }
        let mut steps = vec![
            json!({"op":"REMEMBER","into":"MEMORY","key":key,"objects":objects}),
            json!({"op":"MOVE","objects":saved,"toZone":"EXILE"}),
        ];
        if let Some(edit) = during {
            steps.push(shown_edit(vocab, edit, saved)?);
        }
        steps.push(back);
        Some(steps)
    }
}

impl Targets {
    // CR 701. Shuffle the owner's library even if a replacement redirected
    // the move. OWNER_OF resolves the former incarnation using LKI.
    pub(super) fn shuffle_object(&mut self, pair: Pair<'_, Rule>) -> Option<[Value; 2]> {
        let text = pair.as_str();
        let mut parts = pair.into_inner();
        let moves = |objects: Value, player: Value| {
            [
                json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":"TOP"}),
                json!({"op":"SHUFFLE","player":player}),
            ]
        };
        if text.starts_with("shuffle all ") && text.contains("cards from ")
            || parts
                .clone()
                .next()
                .is_some_and(|p| p.as_rule() == Rule::shuffle_player_target)
        {
            let who = parts
                .clone()
                .find(|p| p.as_rule() == Rule::shuffle_player_target);
            let player = if let Some(who) = who {
                self.reference(who.as_str())?
            } else {
                json!({"ref":"CONTROLLER"})
            };
            let cards =
                if let Some(target) = parts.clone().find(|p| p.as_rule() == Rule::yard_target) {
                    self.require_anchor(true)?;
                    let selected = self.graveyard(target, " from a graveyard")?;
                    self.slots.last_mut()?["previous"] = json!("OWNED_BY");
                    selected
                } else {
                    let kind = parts
                        .find(|p| p.as_rule() == Rule::spell_kind)
                        .map_or("", |p| p.as_str());
                    let filter = super::selection::typed_card(kind)?;
                    json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
                    {"pred":"OWNED_BY","player":player}, filter]})
                };
            return Some(moves(cards, player));
        }
        if text.ends_with("graveyard into their library")
            || text.ends_with("graveyard into your library") && text.starts_with("shuffle your ")
        {
            let player = if let Some(who) = parts.next() {
                self.reference(who.as_str())?
            } else {
                json!({"ref":"CONTROLLER"})
            };
            let zones = if text.contains("hand and graveyard") {
                json!(["HAND", "GRAVEYARD"])
            } else {
                json!(["GRAVEYARD"])
            };
            return Some(moves(
                json!({"zones":zones,"pred":"OWNED_BY","player":player}),
                player,
            ));
        }
        if text == "~'s owner shuffles it into their library" {
            return Some(moves(json!({"ref":"SELF"}), json!({"ref":"OWNER"})));
        }
        let object = parts.next()?;
        if text.ends_with("from your graveyard into your library") {
            return Some(moves(
                self.graveyard(object, " from your graveyard")?,
                json!({"ref":"CONTROLLER"}),
            ));
        }
        let who = if object.as_rule() == Rule::yard_target {
            self.graveyard(object, parts.next()?.as_str())?
        } else if self.departure && object.as_str() == "~" {
            json!({"ref":"BOUND","var":"$triggerSubject"})
        } else {
            self.reference(object.as_str())?
        };
        match who["ref"].as_str()? {
            "TARGET" => {
                let slot = self
                    .slots
                    .get(usize::try_from(who["slot"].as_u64()?).ok()?)?;
                if slot["min"] != 1 || slot["max"] != 1 {
                    return None;
                }
            }
            "SELF" | "BOUND" => (),
            _ => return None,
        }
        let owner = json!({"ref":"OWNER_OF","of":who});
        Some(moves(who, owner))
    }
}

pub(super) const RETURN_LINK: &str = "action.linked.exiled.";

/// CR 607.2a. Only complete departure abilities are linked. An orphaned
/// return is rejected by bind_linked_returns once all producers are known.
pub(super) fn linked_return(
    text: &str,
    id: &str,
    span: (u32, u32),
) -> Option<fineprint_dsl::ability::AbilityAST> {
    let text = text.strip_suffix('.').unwrap_or(text);
    let (head, body) = text.split_once(", ")?;
    let kind = match head {
        "when ~ leaves the battlefield" => "LEAVES_BATTLEFIELD",
        "when ~ dies" => "DIES",
        _ => return None,
    };
    let (card, rest) = if let Some(destination) = body.strip_prefix("return the exiled ") {
        destination.split_once(" to ")?
    } else if matches!(
        body,
        "each player returns to the battlefield all cards they own exiled with it"
            | "each player returns to the battlefield all cards they own exiled with ~"
    ) {
        ("cards", "the battlefield")
    } else {
        let (verb, tail) = body.split_once(" all cards exiled with ")?;
        let (source, destination) = tail.split_once(' ')?;
        if !matches!(source, "~" | "it") {
            return None;
        }
        let rest = match verb {
            "return" => destination.strip_prefix("to ")?,
            "put" => destination
                .strip_prefix("onto ")
                .or_else(|| destination.strip_prefix("into "))?,
            _ => return None,
        };
        ("cards", rest)
    };
    let (zone, tapped, controller) = match (card, rest) {
        ("card", "its owner's hand") | ("cards", "their owners' hands" | "their owner's hand") => {
            ("HAND", false, false)
        }
        ("card", "its owner's graveyard")
        | ("cards", "their owners' graveyards" | "their owner's graveyard") => {
            ("GRAVEYARD", false, false)
        }
        ("card" | "cards", s) if s.starts_with("the battlefield") => {
            let end = s.strip_prefix("the battlefield")?;
            let tapped = end.starts_with(" tapped");
            let ctrl = match (card, end.strip_prefix(" tapped").unwrap_or(end)) {
                (_, " under your control") => true,
                (_, "")
                | ("card", " under its owner's control")
                | ("cards", " under their owners' control" | " under their owner's control") => {
                    false
                }
                _ => return None,
            };
            ("BATTLEFIELD", tapped, ctrl)
        }
        _ => return None,
    };
    let link = format!("{RETURN_LINK}{id}");
    let mut action = json!({"op":"MOVE","objects":{"ref":"LINKED","linkId":link},"toZone":zone});
    if tapped {
        action["tapped"] = json!(true);
    }
    if controller {
        action["underControlOf"] = json!({"ref":"CONTROLLER"});
    }
    serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":id,"textSpan":span,"functionsIn":["BATTLEFIELD"],
        "linkIds":[link],"trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}},
        "effect":[action]
    })).ok()
}

pub(super) fn link_producer(
    producer: &mut super::ParsedAbility,
    link: &str,
    chosen: bool,
) -> Option<()> {
    // Multiple events on a single line share the same exile source.
    // Only mutate the line after every producer has been verified.
    if producer.ast.is_empty() {
        return None;
    }
    let mut linked = producer.ast.clone();
    for ability in &mut linked {
        link_one(ability, link, chosen)?;
    }
    producer.ast = linked;
    Some(())
}

/// Whether `i` moves no card, so that the cards exiled before it stay the ones that are linked.
fn keeps_linked_cards(i: &fineprint_dsl::effect::Instruction) -> bool {
    use fineprint_dsl::effect::Instruction;
    match i {
        Instruction::PutCounters { .. }
        | Instruction::CreatePredefinedToken { .. }
        | Instruction::CreateToken { .. }
        | Instruction::Draw { .. }
        | Instruction::GainLife { .. }
        | Instruction::LoseLife { .. }
        | Instruction::LookAt { .. }
        | Instruction::PlayPermissionGrant { .. } => true,
        Instruction::NativeEffect(call) => call.id == "native.mana.add",
        Instruction::May { body, .. } | Instruction::ForEach { body, .. } => {
            body.iter().all(keeps_linked_cards)
        }
        Instruction::If {
            then, otherwise, ..
        } => then
            .iter()
            .chain(otherwise.iter().flatten())
            .all(keeps_linked_cards),
        _ => false,
    }
}

/// Whether `i` comes before an exile action without being part of it: cards that are revealed,
/// looked at or drawn, damage, life, and a number that is noted.
fn precedes_exile(i: &fineprint_dsl::effect::Instruction) -> bool {
    use fineprint_dsl::effect::{Instruction, RememberSource};
    matches!(
        i,
        Instruction::Reveal { .. }
            | Instruction::LookAt { .. }
            | Instruction::Draw { .. }
            | Instruction::DealDamage { .. }
            | Instruction::GainLife { .. }
            | Instruction::LoseLife { .. }
            | Instruction::Remember {
                source: RememberSource::Value(_),
                ..
            }
    )
}

/// `chosen` also accepts an exile action that picks its cards while it resolves.
fn link_one(
    producer: &mut fineprint_dsl::ability::AbilityAST,
    link: &str,
    chosen: bool,
) -> Option<()> {
    use fineprint_dsl::ability::AbilityAST;
    use fineprint_dsl::expr::Zone;
    let (base, effect) = match producer {
        AbilityAST::Triggered(a) => (&mut a.base, &mut a.effect),
        AbilityAST::Activated(a) => (&mut a.base, &mut a.effect),
        // CR 607.2a, 614.12a. What is exiled as the permanent enters, or instead of another event.
        AbilityAST::Replacement(a) if chosen && a.base.link_ids.is_none() => {
            use fineprint_dsl::ability::ReplacementOp;
            let mut parts = a.replace_with.iter_mut().filter_map(|op| match op {
                ReplacementOp::Instead { instructions } => Some(instructions),
                _ => None,
            });
            let (Some(instructions), None) = (parts.next(), parts.next()) else {
                return None;
            };
            link_exile(instructions, link, chosen)?;
            a.base.link_ids = Some(vec![link.into()]);
            return Some(());
        }
        // CR 607.2q. The cards exiled to pay an additional cost of the spell.
        AbilityAST::Static(a) => {
            use fineprint_dsl::ability::{CostAST, RuleKind, StaticEffect};
            let [StaticEffect::Rule(rule)] = a.effects.as_slice() else {
                return None;
            };
            let exiles = |c: &CostAST| {
                matches!(
                    c,
                    CostAST::Behold { exile: true, .. }
                        | CostAST::ExileFromZone {
                            zone: Zone::Hand | Zone::Graveyard | Zone::Battlefield,
                            ..
                        }
                )
            };
            if rule.kind != RuleKind::AdditionalCostRequire
                || rule.cost.iter().flatten().filter(|c| exiles(c)).count() != 1
                || a.base.link_ids.is_some()
            {
                return None;
            }
            a.base.link_ids = Some(vec![link.into()]);
            return Some(());
        }
        _ => return None,
    };
    if base.link_ids.is_some() {
        return None;
    }
    link_exile(effect, link, chosen)?;
    base.link_ids = Some(vec![link.into()]);
    Some(())
}

/// Whether `i` makes cards in another zone than exile, which the instructions after it exile.
fn makes_card(i: Option<&fineprint_dsl::effect::Instruction>) -> bool {
    use fineprint_dsl::effect::Instruction;
    let Some(Instruction::NativeEffect(call)) = i else {
        return false;
    };
    let text = |key: &str| call.params.get(key).and_then(serde_json::Value::as_str);
    call.id == "native.digital"
        && matches!(
            text("kind"),
            Some("DRAFT" | "CONJURE" | "CONJURE_FROM_BOOK" | "DUPLICATE" | "SEEK")
        )
        && !matches!(text("zone"), Some("EXILE" | "EXILE_FACE_DOWN"))
        && text("thenMoveTo").is_none()
}

/// Makes the one exile action of `effect` file its cards under `link`.
fn link_exile(
    effect: &mut Vec<fineprint_dsl::effect::Instruction>,
    link: &str,
    chosen: bool,
) -> Option<()> {
    use fineprint_dsl::effect::{Instruction, MemoryStore, RememberSource};
    use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, Zone};
    // What comes first adds nothing to what is exiled.
    let mut start = if chosen {
        effect.iter().take_while(|i| precedes_exile(i)).count()
    } else {
        0
    };
    // CR 607.2a. A permission, a selection or each player's part of the action.
    let around = effect.get(start + 1..).unwrap_or_default();
    let alone = around.is_empty() || chosen && around.iter().all(keeps_linked_cards);
    if let Some(
        Instruction::May { .. }
        | Instruction::ForEach { .. }
        | Instruction::ChooseFrom {
            also_choose: None,
            pile_chooser: None,
            ..
        },
    ) = effect.get(start)
    {
        let single = matches!(effect[start], Instruction::May { .. });
        if !alone || !(chosen || single) {
            return None;
        }
        return match &mut effect[start] {
            Instruction::May { body, .. }
            | Instruction::ForEach { body, .. }
            | Instruction::ChooseFrom { body, .. } => link_exile(body, link, chosen),
            _ => None,
        };
    }
    // CR 607.2a. A card that is made first and then exiled.
    if let Some(Instruction::FollowMove { body, .. }) = effect.get_mut(start)
        && chosen
        && alone
        && makes_card(body.first())
    {
        let mut then = body.split_off(1);
        link_exile(&mut then, link, chosen)?;
        body.append(&mut then);
        return Some(());
    }
    let sequence = effect;
    // The cards that a search finds are known only after it.
    if let [
        Instruction::SearchLibrary {
            to_zone: Zone::Exile,
            remainder_zone: None,
            link_id,
            ..
        },
        rest @ ..,
    ] = &mut sequence.as_mut_slice()[start..]
        && chosen
        && link_id.is_none()
        && rest.iter().all(|i| {
            matches!(
                i,
                Instruction::Shuffle { .. } | Instruction::GainLife { .. }
            )
        })
    {
        *link_id = Some(link.into());
        return Some(());
    }
    // Cards of a library are named before they are exiled. That name is only for the move.
    if let [
        Instruction::Remember {
            key: named,
            into: MemoryStore::Memory,
            source: RememberSource::Objects(_),
        },
        Instruction::Move {
            objects: ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }),
            to_zone: Zone::Exile,
            ..
        },
        rest @ ..,
    ] = &sequence.as_slice()[start..]
        && named == key
    {
        // A permission to play or look at the cards finds them in exile, so it can still read the
        // name.
        let others: Vec<_> = rest
            .iter()
            .filter(|i| {
                !matches!(
                    i,
                    Instruction::PlayPermissionGrant { .. } | Instruction::LookAt { .. }
                )
            })
            .collect();
        let read = serde_json::to_string(&others).ok()?;
        if !chosen || read.contains(&format!("\"{key}\"")) {
            return None;
        }
        start += 1;
    }
    let decided = matches!(
        sequence.get(start),
        Some(Instruction::Move {
            choice: Some(_),
            ..
        })
    );
    if decided && !chosen {
        return None;
    }
    let exile = sequence.get_mut(start..)?;
    // The exile action stays the first one of its body, so its cards are named before both.
    let exile = match exile {
        [Instruction::FollowMove { body, .. }, rest @ ..]
            if chosen && rest.iter().all(keeps_linked_cards) =>
        {
            body.as_mut_slice()
        }
        _ => exile,
    };
    let [
        Instruction::Move {
            objects,
            to_zone: Zone::Exile,
            ..
        }
        | Instruction::ExileUntil {
            objects,
            face_down: None | Some(false),
            ..
        },
        rest @ ..,
    ] = exile
    else {
        return None;
    };
    if !rest.iter().all(keeps_linked_cards) {
        return None;
    }
    // A selector is resolved once. The host records only new incarnations
    // that actually reached exile, including on a repeated activation.
    let key = format!(
        "action.linked.selection.{}",
        link.strip_prefix(RETURN_LINK)?
    );
    let saved = ObjectSelectorAST::Ref(ReferenceAST::Remembered { key: key.clone() });
    let source = RememberSource::Objects(std::mem::replace(objects, saved));
    sequence.insert(
        start,
        Instruction::Remember {
            key,
            into: MemoryStore::Memory,
            source,
        },
    );
    Some(())
}

pub(super) fn bind_linked_returns(
    lines: &mut [super::ParsedAbility],
    face: &crate::tokenize::TokenizedFace,
) {
    let returns: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let [ability] = line.ast.as_slice() else {
                return None;
            };
            let [link] = ability.base().link_ids.as_deref()? else {
                return None;
            };
            (link.starts_with(RETURN_LINK) && !link.starts_with(super::compound::SHARED))
                .then(|| (index, link.clone()))
        })
        .collect();
    if returns.is_empty() {
        return;
    }
    let producers: Vec<_> = face
        .abilities
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            let text = crate::tokenize::render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            (text.starts_with("exile ") || text.contains(" exile ")).then_some(i)
        })
        .collect();
    if let ([(reader, link)], [provider]) = (returns.as_slice(), producers.as_slice())
        && reader != provider
        && link_producer(&mut lines[*provider], link, true).is_some()
    {
        return;
    }
    // CR 607.2a, 702.66a. Delve exiles cards too, though the word stands for the instruction.
    if let ([(reader, link)], []) = (returns.as_slice(), producers.as_slice()) {
        let mut delves = lines
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| i != reader)
            .flat_map(|(_, line)| &mut line.ast)
            .filter_map(|a| match a {
                fineprint_dsl::ability::AbilityAST::Keyword(k)
                    if k.keyword == "DELVE" && k.base.link_ids.is_none() =>
                {
                    Some(k)
                }
                _ => None,
            });
        if let (Some(delve), None) = (delves.next(), delves.next()) {
            delve.base.link_ids = Some(vec![link.clone()]);
            return;
        }
    }
    // CR 607.2a, 607.4. The departure trigger and the prohibition
    // may read the same exile action. Never merge unrelated returns.
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    if let ([a, b], [provider]) = (returns.as_slice(), producers.as_slice()) {
        for ((i, own), (j, link)) in [(a, b), (b, a)] {
            if i == provider
                || j == provider
                || !matches!(lines[*j].ast[0], AbilityAST::Triggered(_))
            {
                continue;
            }
            let AbilityAST::Static(mut ability) = lines[*i].ast[0].clone() else {
                continue;
            };
            let [StaticEffect::Rule(rule)] = ability.effects.as_mut_slice() else {
                continue;
            };
            if rule
                .params
                .get("ofLinkedName")
                .and_then(serde_json::Value::as_str)
                != Some(own.as_str())
            {
                continue;
            }
            if link_producer(&mut lines[*provider], link, false).is_some() {
                ability.base.link_ids = Some(vec![link.clone()]);
                rule.params.insert("ofLinkedName".into(), json!(link));
                lines[*i].ast[0] = AbilityAST::Static(ability);
                return;
            }
        }
    }
    for (i, _) in returns {
        let line = &mut lines[i];
        line.ast.clear();
        line.confidence = 0;
        line.residue = face.abilities[i].original.clone();
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        grammar::{Grammar, ParsedCard},
        import::normalize::normalize_card,
        tokenize::TokenizerConfig,
    };
    use serde_json::json;

    /// REQ-ING-009. CR 601.2c, 608.2b, 611.2c. The new controller and
    /// the object may be separate targets or references to previous events.
    #[test]
    fn req_ing_009_control_recipient_is_not_the_transferred_subject() {
        use super::super::tests::{reject, snapshot};
        let a = snapshot("Sacrifice a creature: Target opponent gains control of Synthetic Probe.");
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["player"], json!({"ref":"TARGET","slot":0}));
        assert_eq!(a["effect"][0]["objects"]["ref"], "SELF");
        let b = snapshot(
            "Target player gains control of target artifact until end of turn. That player draws a card.",
        );
        assert_eq!(b["targets"].as_array().unwrap().len(), 2);
        assert_eq!(b["effect"][0]["player"]["slot"], 0);
        assert_eq!(b["effect"][0]["objects"]["slot"], 1);
        assert_eq!(b["effect"][0]["duration"]["kind"], "UNTIL_END_OF_TURN");
        assert_eq!(b["effect"][1]["player"]["slot"], 0);
        let c = snapshot(
            "At the beginning of each player's upkeep, that player gains control of Synthetic Probe.",
        );
        assert_eq!(c["effect"][0]["op"], "GAIN_CONTROL");
        assert!(!c["effect"][0]["player"].is_null());
        let d = snapshot(
            "{T}: Destroy target artifact. That permanent's controller gains control of Synthetic Probe.",
        );
        assert_eq!(
            d["effect"][1]["player"],
            json!({"ref":"CONTROLLER_OF","of":{"ref":"TARGET","slot":0}})
        );
        reject(&[
            "That player gains control of target land.",
            "Its controller gains control of target artifact.",
        ]);
    }

    /// REQ-ING-009. CR 103.1. A neighboring player is never a target.
    #[test]
    fn req_ing_009_adjacent_controller_is_selected_by_seat() {
        use super::super::tests::{reject, snapshot};
        for (side, group) in [("left", "PLAYER_ON_LEFT"), ("right", "PLAYER_ON_RIGHT")] {
            let card = snapshot(&format!(
                "{{2}}, {{T}}: Draw a card. The player to your {side} gains control of Synthetic Probe."
            ));
            assert_eq!(card["effect"][1]["player"]["players"], group);
            assert_eq!(card["effect"][1]["objects"]["ref"], "SELF");
            assert!(card["targets"].is_null());
        }
        reject(&["The player to their left gains control of target creature."]);
    }

    #[test]
    fn req_ing_009_attached_entry_uses_an_existing_or_announced_host() {
        use super::super::tests::{reject, snapshot};
        let card = snapshot(
            "When a creature with mana value 5 or greater enters, you may return Synthetic Probe from your graveyard to the battlefield attached to that creature.",
        );
        assert_eq!(card["functionsIn"], json!(["GRAVEYARD"]));
        assert!(card.to_string().contains("attachedTo"));
        assert!(card.to_string().contains("$triggerSubject"));
        let card = snapshot(
            "Return target Aura card from your graveyard to the battlefield attached to target creature you control.",
        );
        assert_eq!(
            card["effect"][0]["attachedTo"],
            json!({"ref":"TARGET","slot":1})
        );
        assert_eq!(card["targets"].as_array().unwrap().len(), 2);
        let card = snapshot(
            "Put an Equipment card from your hand onto the battlefield attached to target creature.",
        );
        assert_eq!(
            card["effect"][0]["attachedTo"],
            json!({"ref":"TARGET","slot":0})
        );
        reject(&[
            "Return target Aura card from your graveyard to your hand attached to target creature.",
            "Return target Aura card from your graveyard to the battlefield attached to that creature.",
            "Put an Equipment card from your hand onto the battlefield attached to each creature.",
        ]);
    }

    fn parse(text: &str) -> ParsedCard {
        let record = normalize_card(&json!({
            "oracle_id":"00000000-0000-0000-0000-000000000098","name":"Synthetic Probe",
            "layout":"normal","type_line":"Artifact","mana_cost":"{3}","oracle_text":text
        }))
        .unwrap();
        Grammar::new(
            fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap(),
            &TokenizerConfig::default(),
        )
        .parse(&record)
    }

    #[test]
    fn req_ing_009_distinct_graveyard_targets_move_simultaneously() {
        let text = "Return target creature card, up to one target artifact card, and up to one target enchantment card from your graveyard to the battlefield tapped.";
        let card = parse(text);
        assert!(card.fully_parsed(), "{card:?}");
        let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
        assert_eq!(a["targets"].as_array().unwrap().len(), 3);
        assert_eq!(a["targets"][0]["min"], 1);
        assert_eq!(a["targets"][1]["min"], 0);
        assert_eq!(a["effect"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["objects"]["op"], "OR");
        assert_eq!(a["effect"][0]["objects"]["conditions"][2]["slot"], 2);
        assert_eq!(a["effect"][0]["tapped"], true);
        assert!(!parse(&text.replace("your graveyard", "a single graveyard")).fully_parsed());
        let text = "Return up to two target cards with cycling from your graveyard to your hand.";
        let card = parse(text);
        assert!(card.fully_parsed(), "{card:?}");
        let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
        assert!(a["targets"][0]["selector"].to_string().contains("CYCLING"));
        assert!(!parse(&text.replace("cycling", "unrecognized")).fully_parsed());
        assert!(parse("Return two target creature cards each with mana value 3 or less from your graveyard to your hand.").fully_parsed());
        assert!(parse("Return up to two target lands to their owner's hand.").fully_parsed());
    }

    #[test]
    fn req_ing_009_search_shuffle_first() {
        for text in [
            "Search your library for a basic land card, reveal it, then shuffle and put that card on top.",
            "Search your library for a card, then shuffle and put it on top. You gain 2 life.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            let op = &a["effect"][0];
            assert_eq!(op["toZone"], "LIBRARY");
            assert_eq!(op["position"], "TOP");
            assert_eq!(op["shuffleFirst"], true);
            assert_eq!(op["reveal"] == true, text.contains("reveal"));
            assert!(
                a["effect"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|i| i["op"] != "SHUFFLE")
            );
        }
        assert!(!parse("Search your library for a card, then shuffle and put it on top unless a condition holds.").fully_parsed());
    }

    /// REQ-ING-006, REQ-ING-009. CR 400.3, 401.4. The targeted
    /// zone, owner and destination are independent of the ability form.
    #[test]
    fn req_ing_009_graveyard_targets_move_to_the_correct_library_end() {
        for (head, card, origin, place, owner, who) in [
            (
                "{4}, {T}: ",
                "card",
                "a graveyard",
                "the bottom",
                "its owner's library",
                "",
            ),
            (
                "",
                "creature card",
                "your graveyard",
                "top",
                "your library",
                "CONTROLLER",
            ),
            (
                "When Synthetic Probe enters, ",
                "artifact card",
                "an opponent's graveyard",
                "the bottom",
                "their library",
                "EACH_OPPONENT",
            ),
            (
                "{2}: ",
                "instant or sorcery card",
                "your graveyard",
                "top",
                "your library",
                "CONTROLLER",
            ),
        ] {
            let text = format!("{head}Put target {card} from {origin} on {place} of {owner}.");
            let parsed = parse(&text);
            assert!(parsed.fully_parsed(), "{text}: {parsed:?}");
            let a = json!(parsed.abilities[0][0].ast[0]);
            let selector = &a["targets"][0]["selector"];
            assert_eq!(selector["zones"], json!(["GRAVEYARD"]));
            assert_eq!(selector.to_string().contains("OWNED_BY"), !who.is_empty());
            assert!(selector.to_string().contains(who));
            assert_eq!(a["effect"][0]["objects"]["ref"], "TARGET");
            assert_eq!(a["effect"][0]["toZone"], "LIBRARY");
            assert_eq!(
                a["effect"][0]["position"],
                if place == "top" { "TOP" } else { "BOTTOM" }
            );
        }
        let many = parse(
            "Put up to three target cards from your graveyard on the bottom of your library in any order.",
        );
        assert!(many.fully_parsed(), "{many:?}");
        let slot = &json!(many.abilities[0][0].ast[0])["targets"][0];
        assert_eq!(slot["max"], 3);
        assert_eq!(slot["min"], 0);
        for unsupported in [
            "Put target card from a graveyard on top of your library.",
            "Put target card from your graveyard on the bottom of their library.",
            "Put up to two target cards from an opponent's graveyard on top of their library in any order.",
        ] {
            assert!(!parse(unsupported).fully_parsed(), "{unsupported}");
        }
    }

    #[test]
    fn req_ing_009_named_search_is_printed_name() {
        for qty in ["a card", "up to three cards", "any number of cards"] {
            let (obj, pronoun) = if qty == "a card" {
                ("it", "it")
            } else {
                ("them", "those cards")
            };
            let text = format!(
                "When Synthetic Probe enters, search your library for {qty} named Synthetic Probe, reveal {obj}, put {pronoun} into your hand, then shuffle."
            );
            let card = parse(&text);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            let op = &a["effect"][0];
            assert_eq!(op["selector"]["value"]["name"], "Synthetic Probe");
            assert_eq!(op["selector"]["pred"], "HAS_NAME");
            assert_eq!(op["reveal"], true);
            assert_eq!(a["effect"][1]["op"], "SHUFFLE");
            assert_eq!(op["count"].get("COUNT").is_some(), qty.starts_with("any "));
        }
        assert!(!parse("Search your library for a card named this artifact, reveal it, put it into your hand, then shuffle.").fully_parsed());
    }

    /// REQ-ING-009, REQ-ING-010. Separate choices on resolution
    /// from player targets and preserve every printed name exactly.
    #[test]
    fn req_ing_009_combined_search() {
        let text = "Search your library and/or graveyard for a card named Synthetic Guide, Bold Herald, reveal it, and put it into your hand. If you search your library this way, shuffle.";
        let card = parse(text);
        assert!(card.fully_parsed(), "{card:?}");
        let a = json!(card.abilities[0][0].ast[0]);
        let modes = &a["effect"][0]["body"][0]["modes"];
        assert_eq!(modes.as_array().unwrap().len(), 3);
        assert_eq!(
            modes[0]["effect"][0]["selector"]["value"]["name"],
            "Synthetic Guide, Bold Herald"
        );
        assert_eq!(modes[0]["effect"][1]["op"], "SHUFFLE");
        assert!(modes[0]["effect"][0].get("includeGraveyard").is_none());
        assert_eq!(modes[1]["effect"].as_array().unwrap().len(), 1);
        let movement = &modes[1]["effect"][0];
        assert_eq!(movement["objects"]["zones"], json!(["GRAVEYARD"]));
        assert_eq!(movement["objects"]["conditions"][0]["pred"], "OWNED_BY");
        assert_eq!(modes[2]["effect"][0]["includeGraveyard"], true);
        assert_eq!(modes[2]["effect"][1]["op"], "SHUFFLE");
        for invalid in [
            "Search your library for a card named a creature you control, reveal it, put it into your hand, then shuffle.",
            "Search your library and/or graveyard for a land card, reveal it, put it into your hand, then shuffle.",
            "Target player searches their library for a card, put it into your hand, then shuffle.",
        ] {
            assert!(!parse(invalid).fully_parsed(), "{invalid}");
        }
    }

    #[test]
    fn req_ing_009_hand_selection_branches_use_one_owner() {
        use super::super::tests::{reject, snapshot};
        let ast = snapshot(
            "Target player reveals their hand. You may choose a creature or enchantment card from it. If you do, that player discards that card. If you don't, that player discards three cards.",
        );
        assert_eq!(ast["targets"].as_array().unwrap().len(), 1);
        let pick = &ast["effect"][1];
        assert_eq!(pick["choice"]["upTo"], true);
        let decision = &pick["body"][0];
        let accepted = &decision["then"][0];
        assert_eq!(accepted["player"]["slot"], 0);
        assert_eq!(
            accepted["choice"]["candidates"]["SELECTOR"]["var"],
            pick["bind"]
        );
        assert_eq!(decision["else"][0]["player"]["slot"], 0);
        assert_eq!(decision["else"][0]["count"]["LITERAL"], 3);
        let ast = snapshot(
            "When Synthetic Probe enters, target player reveals their hand. Choose an enchantment card from it. Exile that card until Synthetic Probe leaves the battlefield.",
        );
        let retained = &ast["effect"][1];
        assert_eq!(retained["body"][0]["op"], "EXILE_UNTIL");
        assert_eq!(retained["body"][0]["objects"]["var"], retained["bind"]);
        reject(&[
            "Target opponent reveals their hand. Choose a card from it. That player discards it until Synthetic Probe leaves the battlefield.",
            "Target opponent reveals their hand. Choose a card from it. That player discards it. If you don't, draw a card.",
        ]);
    }

    #[test]
    fn req_ing_009_discard_after_reveal_preserves_criteria() {
        use super::super::tests::{reject, snapshot};
        let ast = snapshot("Target player reveals their hand and discards all nonland cards.");
        let discard = &ast["effect"][1];
        assert_eq!(
            discard["choice"]["candidates"]["SELECTOR"],
            discard["count"]["COUNT"]
        );
        let ast = snapshot(
            "Target opponent reveals their hand and discards two creature cards at random.",
        );
        assert_eq!(ast["effect"][1]["choice"]["random"], true);
        assert_eq!(ast["effect"][1]["count"]["LITERAL"], 2);
        for (word, quality, key) in [
            ("a color", "of that color", "$chosenColor"),
            ("a card name", "with that name", "$chosenName"),
        ] {
            let ast = snapshot(&format!(
                "Choose {word}. Target opponent reveals their hand and discards all cards {quality}."
            ));
            let named = &ast["effect"][0];
            assert_eq!(named["bind"], key);
            assert!(named["body"][1]["count"].to_string().contains(key));
        }
        reject(&[
            "Target player reveals their hand and discards all cards with that name.",
            "Target player reveals their hand and discards all cards of that color.",
            "Target player reveals their hand and discards two creature cards at your whim.",
        ]);
    }

    #[test]
    fn req_ing_009_hand_destination_keeps_choice_private_and_local() {
        use super::super::tests::{reject, snapshot};
        let top = snapshot(
            "Look at target player's hand and choose a card from it. Put that card on top of that player's library.",
        );
        let pick = &top["effect"][1];
        assert_eq!(pick["choice"]["hidden"], true);
        assert_eq!(pick["body"][0]["then"][0]["position"], "TOP");
        let shuffled = snapshot(
            "Target player reveals their hand. Choose a creature card from it. That player shuffles that card into their library.",
        );
        let body = &shuffled["effect"][1]["body"][0];
        assert_eq!(body["cond"]["lhs"]["COUNT"]["var"], "$handPick");
        assert_eq!(body["then"][1]["op"], "SHUFFLE");
        let exchange = snapshot(
            "Target player reveals their hand. You may choose a creature card from it. If you do, that player discards that card, then draws two cards.",
        );
        let draw = &exchange["effect"][1]["body"][0]["then"][1];
        assert_eq!(draw["player"], json!({"ref":"TARGET","slot":0}));
        assert_eq!(draw["count"]["LITERAL"], 2);
        reject(&[
            "Look at target player's hand and choose two cards from it. Put that card on top of that player's library.",
        ]);
    }

    #[test]
    fn req_ing_009_exposed_hand_scopes_values_and_combined_zones() {
        use super::super::tests::{reject, snapshot};
        for (tail, op) in [
            (
                "You gain life equal to that card's mana value.",
                "GAIN_LIFE",
            ),
            (
                "Synthetic Probe deals damage equal to the revealed card's mana value to that player.",
                "DEAL_DAMAGE",
            ),
            (
                "Target creature gets -X/-X until end of turn, where X is that card's mana value.",
                "CREATE_CONTINUOUS_EFFECT",
            ),
        ] {
            let input = format!("Target opponent reveals a card at random from their hand. {tail}");
            let card = snapshot(&input);
            let action = &card["effect"][0]["body"][1];
            assert_eq!(action["cond"]["lhs"]["COUNT"]["var"], "$shown");
            assert_eq!(action["then"][0]["op"], op);
            assert!(action["then"][0].to_string().contains("$shown"));
        }
        let sample = snapshot(
            "Target player reveals two cards from their hand and you choose one of them. That player discards it.",
        );
        assert!(sample["effect"][0]["choice"].get("random").is_none());
        let combined = snapshot(
            "Target opponent reveals their hand. Choose an artifact card from that player's hand or graveyard and exile it.",
        );
        let selector = &combined["effect"][1]["objects"];
        assert_eq!(selector["zones"], json!(["HAND", "GRAVEYARD"]));
        assert_eq!(selector["conditions"][0]["player"]["slot"], 0);
        reject(&[
            "Target player reveals two cards from their hand. You gain life equal to that card's mana value.",
        ]);
        reject(&[
            "Target player reveals their hand. Choose a card from that player's graveyard or hand. That player discards it.",
        ]);
    }

    #[test]
    fn req_ing_009_exposed_hand_preserves_chooser_scope_and_name() {
        use super::super::tests::{reject, snapshot};
        let ast = snapshot(
            "When Synthetic Probe enters, target player reveals a number of cards from their hand equal to the number of creatures in your party. Choose one of them. That player discards it.",
        );
        let step = &ast["effect"][0];
        assert_eq!(step["choice"]["chooser"]["slot"], 0);
        assert_eq!(step["choice"]["hidden"], true);
        assert_eq!(step["choice"]["min"]["MEMORY"], "controller.partySize");
        assert_eq!(step["body"][0]["objects"]["var"], "$shown");
        assert_eq!(step["body"][1]["choice"]["chooser"]["ref"], "CONTROLLER");
        assert_eq!(
            step["body"][1]["choice"]["candidates"]["SELECTOR"]["var"],
            "$shown"
        );
        let random = snapshot(
            "Target opponent reveals three cards at random from their hand. You choose one of those cards. Exile it.",
        );
        assert_eq!(random["effect"][0]["choice"]["random"], true);
        assert_eq!(random["effect"][0]["body"][1]["objects"]["var"], "$shown");
        let ast = snapshot(
            "Look at target player's hand. Choose a card other than a basic land card from it. Search that player's graveyard, hand, and library for any number of cards with the same name as the chosen card and exile them. Then that player shuffles.",
        );
        let choose = &ast["effect"][1];
        assert_eq!(choose["choice"]["hidden"], true);
        let sequence = &choose["body"][0]["then"];
        assert_eq!(sequence[0]["selector"]["with"]["var"], "$namedCard");
        assert_eq!(sequence[0]["choice"]["upTo"], true);
        assert_eq!(sequence[1]["player"]["slot"], 0);
        reject(&[
            "Each opponent reveals two cards at random from their hand. Choose one of them. That player discards it.",
        ]);
        reject(&[
            "Target player reveals all creature cards in their hand. Choose one of them. That opponent discards it.",
        ]);
        reject(&[
            "Target opponent reveals their hand. You choose a nonland card from it. If you do, exile it.",
        ]);
    }

    /// REQ-ING-009. CR 201.2, 608.2h, 701.23. A reference to the
    /// name and last controller survives moving the one explicit target.
    #[test]
    fn req_ing_009_search_all_zones_by_last_known_name() {
        use super::super::tests::{reject, snapshot};
        for (first, noun, amount) in [
            ("Exile target artifact", "artifact", "all"),
            ("Counter target spell", "spell", "all"),
            ("Exile target nonbasic land", "land", "any number of"),
            ("Exile target enchantment", "enchantment", "any number of"),
        ] {
            let text = format!(
                "{first}. Search its controller's graveyard, hand, and library for {amount} cards with the same name as that {noun} and exile them. Then that player shuffles."
            );
            let ability = snapshot(&text);
            assert_eq!(ability["targets"].as_array().unwrap().len(), 1);
            let search = &ability["effect"][1];
            assert_eq!(search["op"], "SEARCH_LIBRARY");
            assert_eq!(search["includeHand"], true);
            assert_eq!(search["includeGraveyard"], true);
            assert_eq!(search["toZone"], "EXILE");
            assert_eq!(search["player"]["ref"], "CONTROLLER_OF");
            assert_eq!(search["selector"]["pred"], "SHARES");
            assert_eq!(search["selector"]["attr"], "NAME");
            assert_eq!(search["selector"]["with"], json!({"ref":"TARGET","slot":0}));
            assert_eq!(search["selector"]["with"], search["player"]["of"]);
            assert_eq!(
                search["count"]["COUNT"]["zones"],
                json!(["GRAVEYARD", "HAND", "LIBRARY"])
            );
            assert_eq!(search["choice"]["upTo"] == true, amount != "all");
            assert_eq!(search["choice"]["chooser"]["ref"], "CONTROLLER");
            assert_eq!(ability["effect"][2]["player"], search["player"]);
        }
        let named = snapshot(
            "Choose a card name. Search target opponent's graveyard, hand, and library for any number of cards with that name and exile them. Then that player shuffles.",
        );
        let choice = &named["effect"][0];
        assert_eq!(choice["choice"]["kind"], "CARD_NAME");
        assert_eq!(
            choice["body"][0]["selector"]["value"]["chosen"],
            choice["bind"]
        );
        assert_eq!(choice["body"][0]["player"]["slot"], 0);
        for (word, kind) in [
            ("a nonland", "Land"),
            ("a creature", "Creature"),
            ("an artifact", "Artifact"),
        ] {
            let a = snapshot(&format!(
                "Choose {word} card name. Search target player's graveyard, hand, and library for all cards with the chosen name and exile them. Then that player shuffles."
            ));
            let choice = &a["effect"][0];
            let p = &choice["choice"]["candidates"]["SELECTOR"];
            let ty = if word == "a nonland" {
                assert_eq!(p["op"], "NOT");
                &p["condition"]
            } else {
                p
            };
            assert_eq!(ty["value"]["name"], kind);
            assert_eq!(
                choice["body"][0]["selector"]["value"]["chosen"],
                choice["bind"]
            );
            assert_eq!(choice["body"][1]["op"], "SHUFFLE");
        }
        reject(&[
            "Exile target artifact. Search its owner's graveyard, hand, and library for all cards with the same name as that creature and exile them. Then that player shuffles.",
            "Search its controller's graveyard, hand, and library for all cards with the same name as that spell and exile them. Then that player shuffles.",
            "Search target opponent's graveyard, hand, and library for any number of cards with that name and exile them. Then that player shuffles.",
            "Search your library for that many cards, put them into your hand, then shuffle.",
        ]);
    }

    /// REQ-ING-009. CR 115.1a, 701.23. A library search can use an
    /// announced target, a previous event quantity or a named card.
    #[test]
    fn req_ing_009_search_announcement_and_live_amount() {
        use super::super::tests::snapshot;
        let a = snapshot(
            "Search your library for a card with the same name as target nontoken creature, put that card onto the battlefield, then shuffle.",
        );
        assert_eq!(a["targets"].as_array().unwrap().len(), 1);
        assert_eq!(a["effect"][0]["selector"]["with"]["slot"], 0);
        assert_eq!(a["effect"][0]["toZone"], "BATTLEFIELD");
        let b = snapshot(
            "Whenever Synthetic Probe deals combat damage to a player, you may search your library for up to that many land cards, put them onto the battlefield tapped, then shuffle.",
        );
        let action = &b["effect"][0]["body"][0];
        assert_eq!(action["count"]["MEMORY"], "event.amount");
        assert_eq!(action["tapped"], true);
        let c = snapshot(
            "Search target opponent's library for up to three creature cards and put them into their graveyard. Then that player shuffles.",
        );
        assert_eq!(c["effect"][0]["toZone"], "GRAVEYARD");
        assert_eq!(c["effect"][0]["choice"]["chooser"]["ref"], "CONTROLLER");
        assert!(c["effect"][0].get("includeHand").is_none());
        let d = snapshot(
            "Search your library for a land card with a basic land type, reveal it, then put it into your hand, then shuffle.",
        );
        assert_eq!(d["effect"][0]["reveal"], true);
        assert!(
            d["effect"][0]["selector"]
                .to_string()
                .contains("HAS_SUBTYPE")
        );
    }

    #[test]
    fn req_ing_009_search_shared_selector() {
        for text in [
            "Search your library for an instant card or a card with flash, reveal it, put it into your hand, then shuffle.",
            "Search your library for a basic land card or Gate card, put it onto the battlefield tapped, then shuffle.",
            "Search your library for an Aura, Equipment, or Vehicle card, reveal it, put it into your hand, then shuffle.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            let a = json!(card.abilities[0][0].ast[0]);
            assert_eq!(a["effect"][0]["selector"]["op"], "OR", "{text}: {a}");
        }
        for text in [
            "Search your library for two cards, then shuffle and put them on top in any order.",
            "Search your library for a basic Plains card, reveal it, put it into your hand, then shuffle.",
            "Destroy target land. Its controller may search their library for a basic land card, put it onto the battlefield tapped, then shuffle.",
            "Target player searches their library for a card, then shuffles and puts that card on top.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            let a = json!(card.abilities[0][0].ast[0]);
            if text.starts_with("Destroy") {
                assert_eq!(a["targets"].as_array().unwrap().len(), 1);
                let may = &a["effect"][1];
                assert_eq!(may["op"], "MAY");
                assert_eq!(may["player"]["ref"], "CONTROLLER_OF");
                assert_eq!(may["player"]["of"]["slot"], 0);
                assert_eq!(may["player"], may["body"][0]["player"]);
                assert_eq!(may["player"], may["body"][1]["player"]);
            }
        }
    }

    #[test]
    fn req_ing_009_search_group_chooses_before_searching() {
        let text = "Each player may search their library for up to two basic land cards, put them onto the battlefield tapped, then shuffle.";
        let card = parse(text);
        assert!(card.fully_parsed(), "{card:?}");
        let a = json!(card.abilities[0][0].ast[0]);
        let may = &a["effect"][0];
        assert_eq!(may["bind"], "$searching");
        assert_eq!(may["body"][0]["player"]["var"], "$searching");
        assert_eq!(may["body"][0]["player"], may["body"][1]["player"]);
        assert_eq!(may["body"][0]["tapped"], true);
        assert_eq!(may["body"][0]["count"]["LITERAL"], 2);
    }

    /// REQ-ING-010. Resolution choices are usable in the host smoke trial.
    #[test]
    fn req_ing_010_hand_actions_smoke() {
        let config = TokenizerConfig::default();
        let grammar = Grammar::new(
            fineprint_dsl::vocab::RulesVocabulary::bundled().unwrap(),
            &config,
        );
        for text in [
            "Search your library and/or graveyard for a card named Synthetic Guide, reveal it, and put it into your hand. If you search your library this way, shuffle.",
            "Each player may search their library for a basic land card, put it onto the battlefield tapped, then shuffle.",
            "Destroy target land. Its controller may search their library for a basic land card, put it onto the battlefield tapped, then shuffle.",
            "Target opponent reveals their hand. You choose a nonland card from it. That player discards that card.",
            "Each player discards their hand, then draws two cards.",
            "You may put a land card from your hand onto the battlefield tapped.",
            "Look at target player's hand and choose a card from it. Exile that card.",
        ] {
            let card = normalize_card(&json!({
                "oracle_id":"00000000-0000-0000-0000-000000000098","name":"Synthetic Hand Probe",
                "layout":"normal","type_line":"Sorcery","mana_cost":"{3}","oracle_text":text,
                "legalities":{"modern":"legal"}
            }))
            .unwrap();
            let build = crate::status::build(
                std::slice::from_ref(&card),
                &grammar,
                &crate::status::Overrides::default(),
                &std::collections::BTreeMap::new(),
            )
            .unwrap();
            assert_eq!(
                build.definitions[&card.card_def_id].support_status,
                fineprint_dsl::card::SupportStatus::AutoParsed,
                "{text}: {:?}",
                build.issues
            );
        }
    }

    #[test]
    fn req_ing_009_blink_conditional_and_new_incarnation() {
        use super::super::tests::{reject, snapshot};
        let ast = snapshot(
            "You may exile target artifact you control. If you do, return that card to the battlefield under its owner's control at the beginning of the next end step.",
        );
        assert_eq!(ast["targets"][0]["max"], 1);
        let maybe = &ast["effect"][0];
        assert_eq!(maybe["op"], "MAY");
        assert_eq!(maybe["body"][2]["op"], "CREATE_DELAYED_TRIGGER");
        let ast = snapshot(
            "Exile target creature you control, then return it to the battlefield under your control. It gains vigilance until end of turn.",
        );
        let steps = &ast["effect"];
        assert_ne!(steps[0]["key"], steps[2]["key"]);
        assert_eq!(steps[2]["objects"]["key"], steps[0]["key"]);
        assert_eq!(steps[3]["objects"]["key"], steps[2]["key"]);
        assert!(steps[4].to_string().contains("action.entered."));
        reject(&[
            "Exile target creature. If you do, return it to the battlefield.",
            "You may exile target artifact. If you do, return those cards to the battlefield.",
            "Exile target creature. Return it to the battlefield at the beginning of the next end step. It gains haste until end of turn.",
        ]);
    }

    #[test]
    fn req_ing_009_blink_target_and_chosen_subsets() {
        use super::super::tests::snapshot;
        let target = snapshot(
            "Exile up to four target artifacts you control, then return those cards to the battlefield under their owner's control.",
        );
        assert_eq!(target["targets"][0]["max"], 4);
        let other = snapshot(
            "Exile any number of other target creatures. Return those cards to the battlefield under their owners' control at the beginning of the next end step.",
        );
        assert!(other["targets"][0].to_string().contains("SELF"));
        assert_eq!(other["effect"][2]["op"], "CREATE_DELAYED_TRIGGER");
        let chosen = snapshot(
            "Exile any number of other creatures you control. Return the exiled cards to the battlefield tapped under their owners' control at the beginning of the next end step.",
        );
        assert!(chosen.get("targets").is_none());
        let follow = &chosen["effect"][0]["body"][0];
        assert_eq!(follow["op"], "FOLLOW_MOVE");
        assert_eq!(
            follow["body"][1]["captures"]["$returning"]["var"],
            follow["bind"]
        );
        assert_eq!(follow["body"][1]["effect"][0]["tapped"], true);
        assert!(
            !parse("Exile any number of creatures. Return that card to the battlefield.")
                .fully_parsed()
        );
    }

    #[test]
    fn req_ing_009_hand_outcomes_and_simultaneous_selectors() {
        use super::super::tests::snapshot as parsed;
        let a = parsed(
            "You may put an Equipment card from your hand onto the battlefield. If you don't, draw two cards.",
        );
        assert_eq!(a["effect"][0]["choice"]["hidden"], true);
        assert_eq!(a["effect"][0]["body"][0]["else"][0]["op"], "DRAW");
        let b = parsed(
            "You may put an artifact card and/or a land card from your hand onto the battlefield tapped.",
        );
        let second = &b["effect"][0]["body"][0];
        assert_eq!(
            second["choice"]["candidates"]["SELECTOR"]["conditions"][2]["op"],
            "NOT"
        );
        assert_eq!(second["body"][0]["tapped"], true);
        let c = parsed(
            "You may put a red creature card or an artifact creature card from your hand onto the battlefield.",
        );
        assert!(c.to_string().contains("HAS_COLOR"));
        let d = parsed(
            "Whenever ~ deals combat damage to a player, you may put a land card with mana value less than or equal to that damage from your hand onto the battlefield.",
        );
        assert_eq!(d["trigger"]["event"]["bind"]["amount"], "$eventAmount");
        for line in [
            "You may put a creature card and/or an instant card from your hand onto the battlefield.",
            "You may put a land card with mana value equal to that damage from your hand onto the battlefield.",
        ] {
            assert!(!parse(line).fully_parsed(), "{line}");
        }
    }

    #[test]
    fn req_ing_009_hand_actions() {
        let parsed = |text: &str| {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text}: {card:?}");
            serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap()
        };
        for text in [
            "Discard your hand, then draw two cards.",
            "Each player discards their hand, then draws three cards.",
            "Target player discards their hand and draws a card.",
        ] {
            let a = parsed(text);
            let op = &a["effect"][0];
            assert_eq!(op["op"], "DISCARD");
            assert_eq!(op["count"]["COUNT"]["player"], op["player"]);
            assert_eq!(a["effect"][1]["op"], "DRAW");
            assert_eq!(a["effect"][1]["player"], op["player"]);
        }
        let a = parsed(
            "When Synthetic Probe enters, you may put a creature card with mana value 3 or less from your hand onto the battlefield tapped.",
        );
        let op = &a["effect"][0]["body"][0];
        assert_eq!(op["objects"]["zones"][0], "HAND");
        assert_eq!(op["choice"]["hidden"], true);
        assert_eq!(op["tapped"], true);
        assert!(op["objects"].to_string().contains("MANA_VALUE"));
        assert!(a.get("targets").is_none());
        let a = parsed("Look at target opponent's hand. That player loses 1 life.");
        assert_eq!(
            a["effect"][1]["player"],
            a["effect"][0]["objects"]["player"]
        );
        let a = parsed("Put up to two permanent cards from your hand onto the battlefield.");
        assert_eq!(a["effect"][0]["choice"]["upTo"], true);
        for kind in [
            "",
            "nonland ",
            "creature or luminary ",
            "noncreature, nonland ",
            "instant or sorcery ",
        ] {
            let a = parsed(&format!(
                "Target opponent reveals their hand. You choose a {kind}card from it. That player discards that card."
            ));
            assert_eq!(a["targets"].as_array().unwrap().len(), 1);
            let reveal = &a["effect"][0];
            assert_eq!(reveal["op"], "REVEAL");
            let discard = &a["effect"][1];
            assert_eq!(discard["op"], "DISCARD");
            assert_eq!(discard["player"], reveal["objects"]["player"]);
            assert_eq!(discard["choice"]["chooser"]["ref"], "CONTROLLER");
            assert_eq!(
                discard["choice"]["candidates"]["SELECTOR"]["zones"][0],
                "HAND"
            );
        }
        let a = parsed(
            "Look at target player's hand and choose a card from it with mana value 4 or greater and exile that card.",
        );
        assert_eq!(a["effect"][0]["op"], "LOOK_AT");
        assert_eq!(a["effect"][1]["choice"]["hidden"], true);
        assert_eq!(a["effect"][1]["toZone"], "EXILE");
        let redraw = parsed("Discard your hand, then draw that many cards.");
        assert_eq!(
            redraw["effect"][0]["body"][1]["count"]["MEMORY"],
            "resolution.action.discarded.card"
        );
        for text in [
            "Target player reveals their hand. You choose an unknown card from it. That player discards that card.",
            "Each player reveals their hand. You choose a card from it. That player discards that card.",
        ] {
            assert!(!parse(text).fully_parsed(), "{text}");
        }
    }

    #[test]
    fn req_ing_006_another_target_uses_announcement() {
        for text in [
            "Return another target creature you control to its owner's hand.",
            "When Synthetic Probe enters, return another target permanent you control to its owner's hand.",
            "{1}, {T}: Return another target creature you control to its owner's hand.",
            "Return target spell to its owner's hand.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text} {card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            assert_eq!(a["targets"][0]["min"], 1, "{a}");
            assert_eq!(a["effect"][0]["objects"]["ref"], "TARGET");
            assert!(a["effect"][0].get("choice").is_none());
            if text.contains("another") {
                assert!(a["targets"][0]["selector"].to_string().contains("SAME_AS"));
            } else {
                assert_eq!(a["targets"][0]["selector"]["zones"][0], "STACK");
            }
        }
    }

    #[test]
    fn req_ing_006_resolution_return_and_owner_shuffle() {
        for (noun, other) in [("a land", false), ("another creature", true)] {
            let text = format!(
                "When Synthetic Probe enters, return {noun} you control to its owner's hand."
            );
            let card = parse(&text);
            assert!(card.fully_parsed(), "{card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            assert!(a.get("targets").is_none());
            let op = &a["effect"][0];
            assert_eq!(op["choice"]["min"]["LITERAL"], 1);
            assert_eq!(op["choice"]["max"]["LITERAL"], 1);
            assert_eq!(op["toZone"], "HAND");
            assert_eq!(op["objects"].to_string().contains("SAME_AS"), other);
        }
        for text in [
            "Shuffle target creature into its owner's library.",
            "Choose target artifact or enchantment. Its owner shuffles it into their library.",
            "The owner of target creature shuffles it into their library.",
            "Shuffle target card from a graveyard into its owner's library.",
            "When Synthetic Probe dies, shuffle it into its owner's library.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text} {card:?}");
            let a = serde_json::to_value(&card.abilities[0][0].ast[0]).unwrap();
            assert_eq!(a["effect"][0]["toZone"], "LIBRARY");
            assert_eq!(a["effect"][1]["op"], "SHUFFLE");
            assert_eq!(a["effect"][1]["player"]["ref"], "OWNER_OF");
            assert_eq!(a["effect"][1]["player"]["of"], a["effect"][0]["objects"]);
        }
        for text in [
            "Shuffle your graveyard into your library.",
            "Shuffle up to two target cards from your graveyard into your library.",
            "Each player shuffles their hand and graveyard into their library.",
            "Target player shuffles their graveyard into their library.",
            "When Synthetic Probe is put into a graveyard from anywhere, its owner shuffles their graveyard into their library.",
        ] {
            let card = parse(text);
            assert!(card.fully_parsed(), "{text} {card:?}");
        }
        for text in [
            "Shuffle all creatures into its owner's library.",
            "Shuffle up to two target creatures into its owner's library.",
            "Return a nonexistent permanent you control to its owner's hand.",
        ] {
            assert!(!parse(text).fully_parsed(), "{text}");
        }
    }

    #[test]
    fn req_ing_009_link_exiled_and_returned_generations() {
        let leave = "When Synthetic Probe leaves the battlefield, return the exiled card to its owner's hand.";
        let enter = "When Synthetic Probe enters, exile target creature.";
        let card = parse(&format!("{enter}\n{leave}"));
        assert!(card.fully_parsed(), "{card:?}");
        let set =
            serde_json::to_value(card.abilities[0].iter().map(|a| &a.ast).collect::<Vec<_>>())
                .unwrap();
        for body in [
            "put all cards exiled with it onto the battlefield",
            "return all cards exiled with Synthetic Probe to their owners' hands",
            "each player returns to the battlefield all cards they own exiled with it",
        ] {
            let line = format!("{enter}\nWhen Synthetic Probe leaves the battlefield, {body}.");
            assert!(parse(&line).fully_parsed(), "{line}");
        }
        let save = &set[0][0];
        let back = &set[1][0];
        assert_eq!(save["linkIds"], back["linkIds"]);
        assert_eq!(save["effect"][0]["op"], "REMEMBER");
        assert_eq!(
            save["effect"][1]["objects"]["key"],
            save["effect"][0]["key"]
        );
        assert_eq!(back["effect"][0]["objects"]["linkId"], save["linkIds"][0]);
        assert_eq!(back["effect"][0]["toZone"], "HAND");
        assert!(parse("When Synthetic Probe enters, you may exile target creature.\nWhen Synthetic Probe leaves the battlefield, return the exiled card to the battlefield tapped under its owner's control.").fully_parsed());
        for text in [
            leave.to_string(),
            format!("{enter}\n{enter}\n{leave}"),
            format!("{enter}\n{leave} Extra clause."),
        ] {
            let card = parse(&text);
            assert!(!card.fully_parsed(), "{text}");
            assert!(!card.abilities[0].last().unwrap().residue.is_empty());
        }
    }

    /// REQ-ING-009. CR 607.2a. What precedes or follows an exile action, or is around it, doesn't
    /// keep its cards from being linked. A second exile action does.
    #[test]
    fn req_ing_009_linked_exiles_in_other_places() {
        let exile = json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$c"},"toZone":"EXILE"});
        let draw = json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}});
        let own = json!({"zones":["GRAVEYARD"],"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
        let link = format!("{}test", super::RETURN_LINK);
        let linked = |effect: serde_json::Value| {
            let mut effect = serde_json::from_value(effect).unwrap();
            super::link_exile(&mut effect, &link, true).map(|()| json!(effect))
        };
        for effect in [
            json!([draw, exile, draw]),
            json!([{"op":"FOR_EACH","iterator":own,"bind":"$c","body":[exile]}, draw]),
        ] {
            let out = linked(effect.clone()).unwrap().to_string();
            assert!(out.contains("action.linked.selection.test"), "{out}");
        }
        let follow = json!([{"op":"FOLLOW_MOVE","bind":"$m","body":[exile, draw]}]);
        let out = linked(follow).unwrap();
        assert_eq!(out[0]["op"], "REMEMBER");
        assert_eq!(out[1]["body"][0]["objects"]["ref"], "REMEMBERED");
        assert!(linked(json!([exile, exile])).is_none());
        assert!(linked(json!([draw])).is_none());
    }

    #[test]
    fn req_ing_009_donor_links_require_one_complete_exile_origin() {
        let producer = "{2}: Exile target creature card from your graveyard and put a +1/+1 counter on Synthetic Probe.";
        let reader =
            "Synthetic Probe has all activated abilities of all creature cards exiled with it.";
        let card = parse(&format!("{producer}\n{reader}"));
        assert!(card.fully_parsed());
        let give = json!(card.abilities[0][0].ast[0]);
        let receive = json!(card.abilities[0][1].ast[0]);
        assert_eq!(give["linkIds"], receive["linkIds"]);
        assert_eq!(give["effect"][2]["op"], "PUT_COUNTERS");
        assert_eq!(
            receive["effects"][0]["modification"]["cardType"],
            "Creature"
        );
        assert!(!parse(reader).fully_parsed());
        assert!(!parse(&format!("{producer}\n{reader}\n{producer}")).fully_parsed());
    }
}
