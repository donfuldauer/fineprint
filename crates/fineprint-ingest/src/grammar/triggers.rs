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
    let verb = parts.next()?.as_str();
    let kind = match verb.split(' ').next()? {
        "enters" | "enter" => "ENTERS",
        "dies" | "die" => "DIES",
        "leaves" | "leave" => "LEAVES_BATTLEFIELD",
        "attacks" | "attack" => "ATTACKS",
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
    Some(json!({"mode":"EVENT","event":event}))
}

fn phase(pair: Pair<'_, Rule>) -> Option<Value> {
    let mut parts = pair.into_inner();
    let whose = match parts.next()?.as_str() {
        "each " => json!({"players":"ALL_PLAYERS"}),
        "your " => json!({"ref":"CONTROLLER"}),
        "each opponent's " => json!({"ref":"EACH_OPPONENT"}),
        _ => return None,
    };
    let step = match parts.next()?.as_str() {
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
    envelope["trigger"] = if pattern.as_rule() == Rule::event {
        event(pattern)?
    } else {
        phase(pattern)?
    };
    if let Some(intervening) = parts.next() {
        envelope["interveningIf"] = condition(intervening.into_inner().next()?)?;
    }
    Some(())
}
