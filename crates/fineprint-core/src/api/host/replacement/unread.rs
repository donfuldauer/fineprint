// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Printed and granted replacement abilities that no part of play reads (REQ-ING-008,
//! REQ-EVENT-001). Each event has its own reader, and a reader passes over a shape that it doesn't
//! know. [`unread`] tells registration about those shapes. It follows the readers one by one, so a
//! change of what one of them takes belongs here too.
use super::{
    ENTRY_SIZES, Field, face_up_change, is_entry_tally, prevention_counter, unsound_entry_changes,
    valid_extra_tokens,
};
use crate::api::host::entry_choices::settles;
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

/// Whether a change of a gain or loss of life can use `filters`: none, or for a gain that it comes
/// from a spell or ability of the player who gains the life.
pub(super) fn life_filters(event: EventKind, filters: &BTreeMap<String, Field>) -> bool {
    let known = |(key, v): (&String, &Field)| {
        event == EventKind::LifeGained && key == "byController" && matches!(v, Field::Bool(true))
    };
    filters.iter().all(known)
}

/// Whether `op` exchanges text boxes, but not of the entrant itself or not alone.
fn unsound_exchange(op: &ReplacementOp, own: bool) -> bool {
    matches!(op, ReplacementOp::ModifyEvent { set }
    if set.get(super::EXCHANGE_TEXT).is_some_and(|v| {
        !own || set.len() != 1 || !matches!(v, Field::Predicate(_))
    }))
}

/// Whether `change` halves damage, or raises it to the power of the object.
fn measured_amount(change: Option<(&str, &Field)>) -> bool {
    matches!(change, Some(("half", Field::Name(v))) if v == "UP" || v == "DOWN")
        || matches!(change, Some(("raiseTo", Field::Name(v))) if v == "POWER")
}

/// Whether `i` makes a player gain life, also in an instruction within it.
fn gains_life(i: &Instruction) -> bool {
    serde_json::to_string(i).is_ok_and(|text| text.contains("\"GAIN_LIFE\""))
}

/// Whether the subject of `a` can be a player (`Rule::matches_player`).
fn of_players(a: &ReplacementAbilityAST) -> bool {
    matches!(
        a.matcher.affected,
        EventSubject::Players(_)
            | EventSubject::Object(ObjectSelectorAST::Ref(
                ReferenceAST::Controller | ReferenceAST::EachOpponent | ReferenceAST::Enchanted
            ))
    ) || matches!(
        &a.matcher.affected,
        EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }))
            if crate::memory::chosen_player_key(key)
    )
}

/// Whether `i` names the object of the replaced event.
fn names_replaced(i: &Instruction) -> bool {
    serde_json::to_string(i).is_ok_and(|text| text.contains("$replacedObject"))
}

/// Whether [`super::World::instead_of_destruction`] can carry out all of `instructions`. A
/// regeneration belongs to the event itself.
fn follows(instructions: &[Instruction]) -> bool {
    !instructions.is_empty()
        && instructions.iter().all(|i| {
            !matches!(i, Instruction::Regenerate { .. }) && super::super::instructions::supported(i)
        })
}

/// Whether [`super::World::destruction_effects`] can carry out all of `instructions`.
pub(super) fn saves(instructions: &[Instruction]) -> bool {
    instructions.iter().all(|i| match i {
        // One that names the permanent it saves follows the batch.
        _ if names_replaced(i) => false,
        Instruction::Destroy {
            no_regeneration, ..
        } => *no_regeneration != Some(true),
        Instruction::NativeEffect(n) => {
            n.id == "native.damage.remove_all"
                && n.params
                    .get("objects")
                    .is_some_and(|v| serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok())
        }
        Instruction::Regenerate { then, .. } => then.is_none(),
        Instruction::RemoveCounters { .. } => true,
        _ => false,
    })
}

/// The first filter of `a` that the reader of its event can't use, for the events that read filters
/// one by one (`World::zone_rule_runs`, `redirect`, `replace_draw`, `replace_counters`,
/// `advance_entry`, `Rule::matches` and `matches_player`). Play would drop such a filter and apply
/// the ability too often, or never apply it (REQ-ING-008).
fn unknown_filter<'a>(
    a: &ReplacementAbilityAST,
    filters: &'a BTreeMap<String, Field>,
) -> Option<&'a str> {
    let damaged = |v: &Field| {
        matches!(v, Field::Bool(true)) || matches!(v, Field::Name(by) if by == "ATTACHED")
    };
    let side = |v: &Field| {
        matches!(v, Field::Any)
            || matches!(v, Field::Name(p) if matches!(p.as_str(), "CONTROLLER" | "OPPONENT"))
    };
    let own = matches!(
        a.matcher.affected,
        EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
    );
    let extra = super::super::event_clauses::draw_addition(&a.replace_with).is_some();
    let copies = a
        .replace_with
        .iter()
        .any(|op| matches!(op, ReplacementOp::CopyEntry { .. }));
    let known = |key: &str, v: &Field| match a.matcher.event {
        EventKind::ZoneChange => match key {
            "from" | "castFrom" => matches!(v, Field::Zone(_) | Field::Any),
            "to" => {
                matches!(v, Field::Zone(_) | Field::Any)
                    || matches!(v, Field::Name(to) if to == "HAND_OR_LIBRARY")
            }
            "resolving" => matches!(v, Field::Bool(_) | Field::Any),
            "cycled" => {
                matches!(v, Field::Bool(_))
                    && matches!(filters.get("to"), Some(Field::Zone(Zone::Graveyard)))
            }
            "opposingDiscard" => own && matches!(v, Field::Bool(true)),
            "discardCause" => {
                matches!(v, Field::Name(by) if matches!(by.as_str(), "EFFECT" | "OPPONENT"))
                    && matches!(filters.get("from"), Some(Field::Zone(Zone::Hand)))
            }
            "damagedBySourceThisTurn" => {
                damaged(v) || matches!(v, Field::Name(by) if by == "CONTROLLED")
            }
            "cast" => {
                matches!(v, Field::Bool(_))
                    && matches!(filters.get("to"), Some(Field::Zone(Zone::Battlefield)))
            }
            _ => false,
        },
        EventKind::Drawn => match key {
            "player" => side(v),
            // The addition to a whole instruction doesn't look at the single draws.
            "exceptFirstDraw" => !extra && matches!(v, Field::Bool(_) | Field::Any),
            // CR 702.29a. The card whose cycling ability causes the draw.
            super::CYCLING_OF => {
                matches!(v, Field::Predicate(_))
                    && matches!(a.replace_with.as_slice(), [ReplacementOp::Instead { .. }])
            }
            // It looks at the whole instruction, so nothing about a single draw goes with it.
            super::AT_LEAST => {
                matches!(v, Field::Int(2..))
                    && filters.keys().all(|k| k == key || k == "player")
                    && matches!(a.replace_with.as_slice(), [ReplacementOp::Instead { .. }])
            }
            "firstThisTurn" => {
                !extra
                    && matches!(v, Field::Bool(true))
                    && matches!(filters.get("exceptFirstDraw"), Some(Field::Bool(true)))
            }
            _ => false,
        },
        EventKind::CountersPut => match key {
            "kind" => matches!(v, Field::Name(_) | Field::Any),
            "byPlayer" => matches!(v, Field::Predicate(_) | Field::Any),
            "effect" => matches!(v, Field::Bool(true)),
            "keyword" => {
                matches!(v, Field::Name(word) if crate::keywords::ALL_KEYWORDS.get(word).is_some())
            }
            "player" => of_players(a) && side(v),
            "damagedBySourceThisTurn" => !of_players(a) && damaged(v),
            _ => false,
        },
        EventKind::Enters => match key {
            "from" => matches!(v, Field::Zone(_) | Field::Any),
            "caster" => matches!(v, Field::Name(p) if p == "CONTROLLER"),
            "fromCasterHand" | "asCreature" => matches!(v, Field::Bool(_) | Field::Any),
            "controller" => side(v),
            "ofChoice" => matches!(v, Field::Name(slot) if slot == "chosenType"),
            "exileCopied" => copies && matches!(v, Field::Bool(_)),
            _ => false,
        },
        _ => true,
    };
    filters
        .iter()
        .find(|(key, v)| !known(key, v))
        .map(|(key, _)| key.as_str())
}

/// Why `World::printed_damage_replacements` passes over `a`.
fn damage(a: &ReplacementAbilityAST, filters: &BTreeMap<String, Field>) -> Option<&'static str> {
    let change = only_change(a);
    let measured = super::super::prevention::measured_result(a, PlayerId::new(1)).is_some();
    let prevents = match a.replace_with.as_slice() {
        [
            ReplacementOp::Prevent { amount },
            ReplacementOp::Instead { .. },
        ]
        | [ReplacementOp::Prevent { amount }] => Some(amount.is_some()),
        _ => None,
    };
    let redirects = matches!(change, Some(("recipient", Field::Name(to)))
        if matches!(to.as_str(), "SELF" | "CONTROLLER" | "EQUIPPED" | "ENCHANTED"));
    let redirects = redirects
        || matches!(
            change,
            Some((
                "recipient",
                Field::Predicate(fineprint_dsl::expr::PredicateAST::SameAs { .. })
            ))
        );
    let context = crate::interp::EvalContext::new(PlayerId::new(1));
    let followed = super::super::damage_rules::consequence(a, &context).is_some();
    let adds = matches!(
        a.replace_with.as_slice(),
        [ReplacementOp::ChangeAmount { .. }]
    );
    let changes = !measured && (amount(change) || measured_amount(change) || redirects || adds);
    if !followed && !measured && !changes && prevents.is_none() && prevention_counter(a).is_none() {
        return Some("this change of damage");
    }
    if a.optional == Some(true) && !super::may_prevent(a) {
        return Some("an optional change of damage");
    }
    if a.base
        .functions_in
        .as_ref()
        .is_some_and(|zones| !zones.contains(&Zone::Battlefield) && **zones != [Zone::Command])
    {
        return Some("a change of damage outside the battlefield");
    }
    let known = filters
        .iter()
        .all(|(key, value)| match (key.as_str(), value) {
            (_, Field::Any) | ("combat", Field::Bool(_)) | ("source", Field::Predicate(_)) => true,
            ("leaveDamage", Field::Int(1..)) => prevents != Some(true) && !changes,
            ("leaveHalf", Field::Name(rounded)) => {
                matches!(rounded.as_str(), "UP" | "DOWN") && prevents == Some(false)
            }
            // It has a limit of its own.
            ("amountBelow", _) if matches!(change, Some(("raiseTo", _))) => false,
            ("amountBelow" | "amountAtLeast", Field::Int(1..)) => true,
            (super::super::combat::SOURCE_OF_RECIPIENT, Field::Predicate(_))
            | (super::super::combat::CAUSE_TARGETS_RECIPIENT, Field::Bool(true)) => true,
            ("sourceZone", Field::Zone(Zone::Stack | Zone::Battlefield)) => {
                matches!(filters.get("source"), Some(Field::Predicate(_)))
            }
            ("ofChoice", Field::Name(key)) => {
                matches!(key.as_str(), "chosenName" | "chosenColor" | "chosenType")
            }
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
    // World::saving_life (CR 614.1a, 614.6).
    if super::saves_life(a).is_some() {
        return None;
    }
    let what = match event {
        // World::scry_instead, whole_mill and coins_added (CR 614.1a, 614.6).
        EventKind::Scry
        | EventKind::Milled
        | EventKind::FlippedCoin
        | EventKind::Proliferated
        | EventKind::EmpoweredAlly
        | EventKind::Learned => {
            let instead = matches!(ops, [ReplacementOp::Instead { .. }]);
            let runs = match (event, only_change(a)) {
                (EventKind::Scry, Some(("add", Field::Int(1..=64)))) => true,
                (
                    EventKind::Milled,
                    Some(("add", Field::Int(1..=64)) | ("multiply", Field::Int(2..=16))),
                )
                | (
                    EventKind::FlippedCoin,
                    Some(
                        ("extraCoins", Field::Int(1..=16))
                        | ("firstComeUpHeads", Field::Bool(true)),
                    ),
                ) => a.optional != Some(true),
                (
                    EventKind::Scry
                    | EventKind::Proliferated
                    | EventKind::EmpoweredAlly
                    | EventKind::Learned,
                    None,
                ) => instead,
                _ => false,
            };
            if !of_players(a) {
                Some("this subject")
            } else if !filters.is_empty() {
                Some("a filter")
            } else {
                (!runs).then_some("this change")
            }
        }
        // World::action_instead (CR 614.6, 701.44a, 701.50a).
        EventKind::Explore | EventKind::Connived => match ops {
            [ReplacementOp::Instead { .. }] => {
                if matches!(a.matcher.affected, EventSubject::Object(_)) {
                    (!filters.is_empty()).then_some("a filter")
                } else {
                    Some("a player")
                }
            }
            _ => Some("this change"),
        },
        // World::destruction_effects (CR 701.8b, 614.6).
        EventKind::Destroyed => match ops {
            [ReplacementOp::Instead { instructions }]
                if saves(instructions) || follows(instructions) =>
            {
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
        // World::untap (CR 502.3, 614.6). Only as the untap step untaps permanents.
        EventKind::Untapped => {
            let step = filters.len() == 1
                && matches!(filters.get("duringUntapStep"), Some(Field::Bool(true)));
            if !step {
                Some("this filter")
            } else if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                Some("a player")
            } else {
                (!matches!(ops, [ReplacementOp::Instead { .. }])).then_some("this change")
            }
        }
        // World::zone_rule_runs. Only the sandbox can make an object skip a move.
        EventKind::ZoneChange => {
            let unsound = |op: &ReplacementOp| matches!(op, ReplacementOp::ModifyEvent { set } if unsound_entry_changes(set));
            if ops.iter().any(unsound) {
                Some("an added type that is no word, or a base size that is not two numbers")
            } else if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                Some("a player")
            } else {
                let extra = ops.len() > 1
                    && ops
                        .iter()
                        .any(|op| matches!(op, ReplacementOp::Instead { .. }));
                let runs = matches!(ops, [ReplacementOp::Instead { .. }])
                    || matches!(field(a, "to"), Some(Field::Zone(to))
                        if !extra || (super::moved_and_more(a).is_some() && *to != Zone::Battlefield));
                (!runs).then_some("this change")
            }
        }
        // World::replace_draw (CR 121.6, 614.11).
        EventKind::Drawn => {
            // World::whole_draw applies an addition by itself, so it can't be declined.
            let extra = a.optional != Some(true)
                && super::super::event_clauses::draw_addition(ops).is_some();
            let runs = extra
                || matches!(ops, [ReplacementOp::Skip | ReplacementOp::Instead { .. }])
                || matches!(field(a, "dredge"), Some(Field::Int(1..)))
                || matches!(field(a, "drawSelection"), Some(Field::Name(v)) if v == "LAND_OR_NONLAND");
            if of_players(a) {
                (!runs).then_some("this change")
            } else {
                Some("this subject")
            }
        }
        // World::dice_added (CR 614.1a).
        EventKind::RolledDie => {
            let adds = a.optional != Some(true)
                && filters.is_empty()
                && super::super::event_clauses::dice_addition(ops).is_some();
            let runs = of_players(a) && (adds || super::super::event_clauses::exchanges_result(a));
            (!runs).then_some("this change")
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
        // World::life_effects (CR 119.9, 120.3a, 616.1).
        EventKind::LifeGained | EventKind::LifeLost => {
            if !of_players(a) {
                Some("this subject")
            } else if a.optional == Some(true) {
                Some("an optional change")
            } else if !life_filters(event, filters) {
                Some("a filter")
            } else if let (EventKind::LifeGained, [ReplacementOp::Instead { instructions }]) =
                (event, ops)
            {
                // CR 614.5, 614.6. It would replace a gain that it causes itself.
                instructions
                    .iter()
                    .any(gains_life)
                    .then_some("a gain of life")
            } else {
                // "Lose that much life instead" (World::life_adjustments).
                let turned = event == EventKind::LifeGained
                    && matches!(only_change(a), Some(("multiply", Field::Int(-1))));
                (!turned && !amount(only_change(a))).then_some("this change")
            }
        }
        // World::loss_followup (CR 614.1a, 614.6).
        EventKind::PlayerLost => {
            if !of_players(a) {
                Some("this subject")
            } else if a.optional == Some(true) {
                Some("an optional change")
            } else if !filters.is_empty() {
                Some("a filter")
            } else {
                (!matches!(ops, [ReplacementOp::Instead { .. }])).then_some("this change")
            }
        }
        // World::replace_counters (CR 122.6, 616.1).
        EventKind::CountersPut => {
            let runs = matches!(
                (field(a, "multiply"), field(a, "add"), field(a, "divide")),
                (Some(Field::Int(0..)), None, None) | (None, Some(Field::Int(_)), None)
            ) || matches!(only_change(a), Some(("divide", Field::Int(2..))))
                || super::fixes_counters(a, of_players(a));
            (!runs).then_some("this change")
        }
        // World::advance_entry (CR 614.12).
        EventKind::Enters => {
            let unvalued = ops.iter().any(|op| {
                matches!(op, ReplacementOp::ModifyEvent { set }
                    if set.contains_key("counterValue")
                        != matches!(set.get("counterMultiplier"), Some(Field::Name(n)) if n == "VALUE"))
            });
            let own = matches!(
                a.matcher.affected,
                EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
            );
            // A tally is only there once instructions have run.
            let mut acted = false;
            let mut untallied = false;
            let mut missized = false;
            let revealed = |n: &str| {
                n == "entry.revealed"
                    && ops.iter().any(|op| matches!(op, ReplacementOp::Choose { store, .. } if store.as_str() == n))
            };
            // The names of the tallies begin alike, so that a misspelt one is found.
            let unknown = ops.iter().any(|op| {
                matches!(op, ReplacementOp::ModifyEvent { set }
                    if matches!(set.get("counterMultiplier"), Some(Field::Name(n))
                        if n.starts_with("entry.") && !is_entry_tally(n) && !revealed(n)))
            });
            let unsound = |op: &ReplacementOp| matches!(op, ReplacementOp::ModifyEvent { set } if unsound_entry_changes(set));
            for op in ops {
                acted |= matches!(op, ReplacementOp::Instead { .. });
                untallied |= !acted
                    && matches!(op, ReplacementOp::ModifyEvent { set }
                        if matches!(set.get("counterMultiplier"), Some(Field::Name(n))
                            if is_entry_tally(n))
                            || ENTRY_SIZES.iter().any(|m| set.contains_key(*m)));
                missized |= matches!(op, ReplacementOp::ModifyEvent { set }
                    if ENTRY_SIZES.iter().any(|m| set.get(*m).is_some_and(|v| !matches!(v, Field::Name(n)
                        if own && is_entry_tally(n)))));
            }
            if !matches!(a.matcher.affected, EventSubject::Object(_)) {
                Some("a player")
            } else if ops.iter().any(|op| unsound_exchange(op, own)) {
                Some("`exchangeText` that is no condition for another permanent, or more than it")
            } else if ops.iter().any(unsound) {
                Some("an added type that is no word, or a base size that is not two numbers")
            } else if unknown {
                Some("a tally that no instruction leaves")
            } else if missized {
                Some("a size that no tally gives")
            } else if untallied {
                Some("a tally without instructions before it")
            } else if unvalued {
                Some("`counterValue` without the multiplier VALUE")
            } else {
                ops.iter()
                    .any(|op| {
                        matches!(op, ReplacementOp::Skip | ReplacementOp::Prevent { .. })
                            || (!own
                                && matches!(op, ReplacementOp::Instead { .. })
                                && super::entered_and_more(a).is_none())
                            || matches!(op, ReplacementOp::ModifyEvent { set }
                                if set.contains_key("thenIf"))
                                && (own || super::entered_and_more(a).is_none())
                    })
                    .then_some("this change")
            }
        }
        // World::face_up_counters (CR 614.1e).
        // World::as_becomes.
        EventKind::TurnedFaceUp => {
            (face_up_change(a).is_none() && !settles(a)).then_some("this change")
        }
        EventKind::Transformed | EventKind::Converted | EventKind::Attached => {
            (!settles(a)).then_some("this change")
        }
        EventKind::DamageDealt => damage(a, filters),
        _ => Some("this event"),
    };
    let ops: Vec<_> = ops.iter().map(ReplacementOp::name).collect();
    let what = match what {
        Some(what) => what.to_owned(),
        None => format!("the filter {}", unknown_filter(a, filters)?),
    };
    Some(format!(
        "a match never replaces {} with {}: {what} isn't supported",
        event.as_str(),
        ops.join(", ")
    ))
}

/// REQ-ING-008, CR 614.12. Why play never applies an entry replacement that `effects` give an object:
/// what a `standing` static ability gives about other objects is read like a printed ability of the
/// permanent (`World::rules_for_entrant`). One about the receiving object itself has no filters, and
/// a resolved effect gives only that, about the spell that it is given to.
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
            // `World::granted_entry_rules` reads those without filters.
            let filtered = a.matcher.filters.as_ref().is_some_and(|f| !f.is_empty());
            if standing && !own && a.matcher.event == EventKind::Enters {
                return unread(&a);
            }
            (a.matcher.event == EventKind::Enters && (!own || standing && filtered)).then(|| {
                format!(
                    "REPLACEMENT ability {}: a match doesn't apply an entry replacement that an \
                     effect grants this way",
                    a.base.ability_id
                )
            })
        })
}
