// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trigger matches, including batch grouping and intervening conditions.
use super::{selection, semantic::Rule};
use pest::iterators::Pair;
use serde_json::{Value, json};

pub(super) fn condition(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let another = parts.next()?.as_str() == "another ";
    let selector = selection::filter(parts.next()?.as_str(), another)?;
    Some(json!({"pred":"CONTROLS","selector":selector}))
}

fn event(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let subject = parts.next()?;
    let verb_pair = parts.next()?;
    let verb = verb_pair.as_str();
    let kind = match verb.split(' ').next()? {
        "enters" | "enter" => "ENTERS",
        "dies" | "die" => "DIES",
        "leaves" | "leave" => "LEAVES_BATTLEFIELD",
        "attacks" | "attack" if verb.ends_with(" alone") => "ATTACKS_ALONE",
        "attacks" | "attack" => "ATTACKS",
        "becomes" | "become" if verb.ends_with(" tapped") => "TAPPED",
        "becomes" | "become" if verb.ends_with(" untapped") => "UNTAPPED",
        "becomes" | "become" => "BECOMES_BLOCKED",
        "deals" | "deal" => "DAMAGE_DEALT",
        "blocks" | "block" => "BLOCKS",
        _ => return None,
    };
    let mut event = json!({"kind":kind});
    event["subject"] = if subject.as_str() == "~" {
        json!({"ref":"SELF"})
    } else {
        let prefix = subject.clone().into_inner().next()?;
        if prefix.as_rule() == Rule::batch {
            event["batch"] = json!("ONE_OR_MORE");
        }
        let another = prefix.as_str().contains("other");
        let mut filter =
            selection::filter(subject.as_str().strip_prefix(prefix.as_str())?, another)?;
        // Match event subjects, including objects leaving the battlefield.
        filter.as_object_mut()?.remove("zones");
        filter
    };
    if kind == "DAMAGE_DEALT" {
        event["filters"] = json!({"combat":true,"recipient":{"pred":"IS_PLAYER"}});
    }
    if let Some(entry) = verb_pair.into_inner().next() {
        let controller = if entry.as_str() == " under your control" {
            "CONTROLLER"
        } else {
            "EACH_OPPONENT"
        };
        event["subject"] =
            json!({"op":"AND","conditions":[event["subject"],selection::controlled(controller)]});
    }
    Some(json!({"mode":"EVENT","event":event}))
}

fn player_event(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<Value> {
    let mut parts = pair.into_inner();
    let actor = parts.next()?.as_str();
    let action = parts.next()?;
    let who = match actor {
        "you" => Some("CONTROLLER"),
        "an opponent" => Some("EACH_OPPONENT"),
        "a player" => None,
        _ => return None,
    };
    let kind = match action.as_str().split(' ').next()? {
        "gain" | "gains" => "LIFE_GAINED",
        "lose" | "loses" => "LIFE_LOST",
        "draw" | "draws" => "DRAWN",
        "discard" | "discards" => "DISCARDED",
        "cast" | "casts" => "CAST",
        _ => return None,
    };
    let mut event = json!({"kind":kind});
    if action.as_str().ends_with(" ~") {
        if actor != "you" {
            return None;
        }
        event["subject"] = json!({"ref":"SELF"});
        envelope["functionsIn"] = json!(["STACK"]);
    } else if let Some(card_type) = action.into_inner().next() {
        let mut predicate = selection::spell_filter(card_type.as_str())?;
        predicate.as_object_mut()?.remove("zones");
        event["subject"] = if let Some(reference) = who {
            json!({"op":"AND","conditions":[predicate,selection::controlled(reference)]})
        } else {
            predicate
        };
    } else if let Some(reference) = who {
        event["subject"] = json!({"ref":reference});
    }
    Some(json!({"mode":"EVENT","event":event}))
}

fn phase(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let first = parts.next()?;
    let whose = match first.as_str() {
        "each " | "combat on each turn" => json!({"players":"ALL_PLAYERS"}),
        "your " | "combat on your turn" => json!({"ref":"CONTROLLER"}),
        "each opponent's " | "combat on each opponent's turn" => json!({"ref":"EACH_OPPONENT"}),
        _ => return None,
    };
    let step = match if first.as_rule() == Rule::combat_turn {
        "combat"
    } else {
        parts.next()?.as_str()
    } {
        "upkeep" => "UPKEEP",
        "draw step" => "DRAW",
        "combat" => "BEGINNING_OF_COMBAT",
        "end step" => "END",
        _ => return None,
    };
    Some(json!({"mode":"PHASE_STEP","step":step,"whose":whose}))
}

pub(super) fn apply(pair: Pair<'_, Rule>, envelope: &mut Value) -> Option<()> {
    let mut parts = pair.into_inner();
    let pattern = parts.next()?;
    envelope["kind"] = json!("TRIGGERED");
    envelope["functionsIn"] = json!(["BATTLEFIELD"]);
    envelope["trigger"] = match pattern.as_rule() {
        Rule::event => event(pattern)?,
        Rule::player_event => player_event(pattern, envelope)?,
        _ => phase(pattern)?,
    };
    if let Some(intervening) = parts.next() {
        envelope["interveningIf"] = condition(intervening.into_inner().next()?)?;
    }
    Some(())
}
