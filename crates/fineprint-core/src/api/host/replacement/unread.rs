// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Printed and granted replacement abilities that no part of play reads (REQ-ING-008,
//! REQ-EVENT-001). Each event has its own reader, and a reader passes over a shape that it doesn't
//! know. [`unread`] tells registration about those shapes. It follows the readers one by one, so a
//! change of what one of them takes belongs here too.
use super::{Field, prevention_counter, valid_extra_tokens};
use fineprint_base::ids::PlayerId;
use fineprint_dsl::ability::{
    EventKind, EventSubject, ReplacementAbilityAST, ReplacementOp, StaticEffect,
};
use fineprint_dsl::card::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, Zone};
use std::collections::BTreeMap;

/// The fields that a single MODIFY_EVENT sets.
fn only_change(a: &ReplacementAbilityAST) -> Option<(&str, &Field)> {
    let [ReplacementOp::ModifyEvent { set }] = a.replace_with.as_slice() else {
        return None;
    };
    (set.len() == 1)
        .then(|| set.first_key_value())
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
}

/// The value that a MODIFY_EVENT of `a` gives the field `key`.
fn field<'a>(a: &'a ReplacementAbilityAST, key: &str) -> Option<&'a Field> {
    a.replace_with.iter().find_map(|op| match op {
        ReplacementOp::ModifyEvent { set } => set.get(key),
        _ => None,
    })
}

/// Whether `change` is one of the changes of an amount that the replacement bus carries out.
fn amount(change: Option<(&str, &Field)>) -> bool {
    matches!(
        change,
        Some(("add", Field::Int(_)) | ("multiply" | "amount", Field::Int(0..)))
    )
}

/// Whether the subject of `a` can be a player (`Rule::matches_player`).
fn of_players(a: &ReplacementAbilityAST) -> bool {
    matches!(
        a.matcher.affected,
        EventSubject::Players(_)
            | EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller))
    )
}

/// Whether [`super::World::destruction_effects`] can carry out all of `instructions`.
fn saves(instructions: &[Instruction]) -> bool {
    instructions.iter().all(|i| match i {
        Instruction::Destroy {
            no_regeneration, ..
        } => *no_regeneration != Some(true),
        Instruction::NativeEffect(n) => {
            n.id == "native.damage.remove_all"
                && n.params
                    .get("objects")
                    .is_some_and(|v| serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok())
        }
        _ => false,
    })
}

/// Why `World::printed_damage_replacements` passes over `a`.
fn damage(a: &ReplacementAbilityAST, filters: &BTreeMap<String, Field>) -> Option<&'static str> {
    let change = only_change(a);
    let measured = super::super::prevention::measured_result(a, PlayerId::new(1)).is_some();
    let prevents = match a.replace_with.as_slice() {
        [ReplacementOp::Prevent { amount }] => Some(amount.is_some()),
        _ => None,
    };
    let redirects = matches!(change, Some(("recipient", Field::Name(to)))
        if matches!(to.as_str(), "SELF" | "CONTROLLER" | "EQUIPPED" | "ENCHANTED"));
    let changes = !measured && (amount(change) || redirects);
    if !measured && !changes && prevents.is_none() && prevention_counter(a).is_none() {
        return Some("this change of damage");
    }
    if a.optional == Some(true) {
        return Some("an optional change of damage");
    }
    if a.base
        .functions_in
        .as_ref()
        .is_some_and(|zones| !zones.contains(&Zone::Battlefield))
    {
        return Some("a change of damage outside the battlefield");
    }
    let known = filters
        .iter()
        .all(|(key, value)| match (key.as_str(), value) {
            (_, Field::Any) | ("combat", Field::Bool(_)) | ("source", Field::Predicate(_)) => true,
            ("leaveDamage", Field::Int(1..)) => prevents != Some(true) && !changes,
            ("amountBelow", Field::Int(1..)) => true,
            ("sourceZone", Field::Zone(Zone::Stack | Zone::Battlefield)) => {
                matches!(filters.get("source"), Some(Field::Predicate(_)))
            }
            ("ofChoice", Field::Name(key)) => matches!(key.as_str(), "chosenName" | "chosenColor"),
            _ => false,
        });
    (!known).then_some("this filter of damage")
}

/// REQ-ING-008. Why play never applies the replacement ability `a` of an object, whatever happens in
/// a match: its reader passes over an ability of this shape. `None` if there is a reader for it, even
/// if a value or a condition can still keep it from applying.
pub(in crate::api::host) fn unread(a: &ReplacementAbilityAST) -> Option<String> {
    let none = BTreeMap::new();
    let filters = a.matcher.filters.as_ref().unwrap_or(&none);
    let event = a.matcher.event;
    let ops = a.replace_with.as_slice();
    let what = match event {
        // World::destruction_effects (CR 701.8b, 614.6).
        EventKind::Destroyed => match ops {
            [ReplacementOp::Instead { instructions }] if saves(instructions) => {
                if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                    Some("a player")
                } else if a.optional == Some(true) {
                    Some("an optional change")
                } else {
                    (!filters.is_empty()).then_some("a filter")
                }
            }
            _ => Some("this change"),
        },
        // World::zone_rule_runs. Only the sandbox can make an object skip a move.
        EventKind::ZoneChange => {
            if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                Some("a player")
            } else {
                let runs = matches!(ops, [ReplacementOp::Instead { .. }])
                    || matches!(field(a, "to"), Some(Field::Zone(_)));
                (!runs).then_some("this change")
            }
        }
        // World::replace_draw (CR 121.6, 614.11).
        EventKind::Drawn => {
            let runs = matches!(ops, [ReplacementOp::Skip | ReplacementOp::Instead { .. }])
                || matches!(field(a, "dredge"), Some(Field::Int(1..)))
                || matches!(field(a, "drawSelection"), Some(Field::Name(v)) if v == "LAND_OR_NONLAND");
            if of_players(a) {
                (!runs).then_some("this change")
            } else {
                Some("this subject")
            }
        }
        // World::multiply_tokens (CR 111.2, 614.5). A template has its own check.
        EventKind::TokenCreated => {
            let template =
                filters.contains_key("extraToken") || filters.contains_key("replaceToken");
            let multiplies = a.optional != Some(true)
                && matches!(only_change(a), Some(("multiply", Field::Int(1..))))
                && filters.iter().all(|(key, v)| {
                    matches!(
                        (key.as_str(), v),
                        ("creature" | "effect", Field::Bool(true))
                    )
                });
            if !of_players(a) {
                Some("this subject")
            } else {
                (!multiplies && !(template && valid_extra_tokens(a))).then_some("this change")
            }
        }
        // World::gain_effects (CR 119.9, 616.1).
        EventKind::LifeGained => {
            if !of_players(a) {
                Some("this subject")
            } else if a.optional == Some(true) {
                Some("an optional change")
            } else if !filters.is_empty() {
                Some("a filter")
            } else {
                (!amount(only_change(a))).then_some("this change")
            }
        }
        // World::replace_counters (CR 122.6, 616.1).
        EventKind::CountersPut => {
            let runs = matches!(
                (field(a, "multiply"), field(a, "add")),
                (Some(Field::Int(0..)), None) | (None, Some(Field::Int(_)))
            );
            (!runs).then_some("this change")
        }
        // World::advance_entry (CR 614.12).
        EventKind::Enters => {
            if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                Some("a player")
            } else {
                ops.iter()
                    .any(|op| {
                        matches!(
                            op,
                            ReplacementOp::Skip
                                | ReplacementOp::Instead { .. }
                                | ReplacementOp::Prevent { .. }
                        )
                    })
                    .then_some("this change")
            }
        }
        EventKind::DamageDealt => damage(a, filters),
        _ => Some("this event"),
    }?;
    let ops: Vec<_> = ops.iter().map(ReplacementOp::name).collect();
    Some(format!(
        "a match never replaces {} with {}: {what} isn't supported",
        event.as_str(),
        ops.join(", ")
    ))
}

/// REQ-ING-008, CR 614.12. Why play never applies an entry replacement that `effects` give an object:
/// entry reads the printed abilities of the permanents, so a `standing` static ability gives none, and
/// of those that a resolved effect gives only one about the spell that it is given to.
pub(in crate::api::host) fn unread_entry_grant(
    effects: &[StaticEffect],
    standing: bool,
) -> Option<String> {
    let granted = effects.iter().flat_map(|e| {
        let params = match e {
            StaticEffect::Char(c) => Some(&c.modification.params),
            _ => None,
        };
        let one = params.and_then(|p| p.get("ability"));
        let many = params.and_then(|p| p.get("abilities")?.as_array());
        one.into_iter().chain(many.into_iter().flatten())
    });
    granted
        .filter(|a| a.get("kind").is_some_and(|k| k == "REPLACEMENT"))
        .filter_map(|a| serde_json::from_value(a.clone()).ok())
        .find_map(|a| {
            let AbilityAST::Replacement(a) = a else {
                return None;
            };
            let own = matches!(
                a.matcher.affected,
                EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
            );
            (a.matcher.event == EventKind::Enters && (standing || !own)).then(|| {
                format!(
                    "REPLACEMENT ability {}: a match doesn't apply an entry replacement that an \
                     effect grants this way",
                    a.base.ability_id
                )
            })
        })
}
