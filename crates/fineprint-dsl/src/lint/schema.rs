// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `FPL-SCHEMA` (REQ-ING-009 schema validity; REQ-DSL-003, REQ-DSL-010, REQ-DSL-012): every AST
//! position holds a valid value of its real DSL type.
//!
//! The AST positions of a [`CardDefinitionDSL`] are the real typed ASTs, so a decoded definition
//! never has an invalid position: invalid content is refused when it is decoded
//! ([`CardDefinitionDSL::from_json`] returns `Schema`). What remains is a hand-built value that
//! breaks an invariant of its type (its fields are public): such a position does not encode,
//! and every one is reported with the encoder's (clipped) message (docs/DECISIONS.md, "#232
//! FP-164 — Lint schema check after typed storage").

use super::walk::CardFacts;
use super::{CLIP_MESSAGE, Lint, LintId, LintLocation, Severity, clip, push};
use crate::canonical;
use crate::card::CardDefinitionDSL;
use serde_json::Value;
use std::collections::BTreeSet;

/// In a created ability, TARGET is local. Its captures and the reflexive action
/// run before the ability is created and keep the surrounding scope. Walk the
/// already encoded values iteratively, leaving opaque and inline definitions alone.
fn missing_nested_target(raw: &Value) -> Option<u64> {
    let mut scopes: Vec<BTreeSet<u64>> = Vec::new();
    let mut stack = vec![(raw, None::<usize>)];
    while let Some((value, scope)) = stack.pop() {
        match value {
            Value::Array(list) => stack.extend(list.iter().map(|item| (item, scope))),
            Value::Object(map) => {
                if let Some(scope) = scope
                    && value["ref"] == "TARGET"
                    && let Some(slot) = value["slot"].as_u64()
                    && !scopes[scope].contains(&slot)
                {
                    return Some(slot);
                }
                let created = matches!(
                    value["op"].as_str(),
                    Some("CREATE_DELAYED_TRIGGER" | "REFLEXIVE_TRIGGER")
                );
                for (key, child) in map {
                    if matches!(
                        key.as_str(),
                        "params" | "tokenDef" | "abilities" | "ability"
                    ) {
                        continue;
                    }
                    if created && key == "effect" {
                        let slots = value["targets"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|slot| slot["slot"].as_u64())
                            .collect();
                        stack.push((child, Some(scopes.len())));
                        scopes.push(slots);
                    } else if key == "modes" && value["op"] == "CHOOSE_MODE" && scope.is_some() {
                        // Instruction modes choose their own targets on resolution.
                        stack.push((child, None));
                    } else {
                        stack.push((child, scope));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// One Error per position whose typed value does not encode, with the encoder's (clipped)
/// message.
pub(super) fn check(def: &CardDefinitionDSL, facts: &CardFacts<'_>, out: &mut Vec<Lint>) {
    let mut fail = |location: LintLocation, message: &str| {
        push(
            out,
            LintId::SCHEMA,
            Severity::Error,
            location,
            clip(message, CLIP_MESSAGE),
        );
    };
    for (i, face) in def.faces.iter().enumerate() {
        if let Some(Err(e)) = face.power.as_ref().map(canonical::to_checked_value) {
            fail(LintLocation::face(i, ".power"), &e.to_string());
        }
        if let Some(Err(e)) = face.toughness.as_ref().map(canonical::to_checked_value) {
            fail(LintLocation::face(i, ".toughness"), &e.to_string());
        }
        if let Err(e) = canonical::to_checked_value(&face.text) {
            fail(LintLocation::face(i, ".text"), &e.to_string());
        }
    }
    for a in &facts.abilities {
        if let Some(e) = a.error {
            fail(a.location(), e);
        } else if let Some(slot) = missing_nested_target(a.raw) {
            fail(
                a.location(),
                &format!("created ability refers to undeclared target slot {slot}"),
            );
        }
    }
    for p in &facts.partners {
        if let Some(e) = p.error {
            fail(p.location(), e);
        }
    }
}
