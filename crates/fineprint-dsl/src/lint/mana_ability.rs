// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `FPL-MANA-ABILITY` (REQ-ING-009): a declared `isManaAbility: true` must be consistent with
//! CR 605.1a (activated) and CR 605.1b (triggered). Only typed abilities are checked; `None` and
//! `false` are never findings. Production is checked structurally (CR-043).

use serde_json::Value;

use super::walk::{AbilityFacts, CardFacts};
use super::{Lint, LintId, Severity, push};
use crate::ability::{
    AbilityAST, ActivatedAbilityAST, CostAST, EventKind, ModeSetAST, TargetSlotAST, Trigger,
    TriggeredAbilityAST,
};
use crate::card::CardDefinitionDSL;
use crate::expr::Zone;

/// Instruction ops that move a card to or from a library wherever they appear (CR 605.1a).
const LIBRARY_OPS: [&str; 4] = ["SEARCH_LIBRARY", "MILL", "DRAW", "PUT_ON_TOP_OR_BOTTOM"];

/// Checks every typed ability that declares `isManaAbility: true`.
pub(super) fn check(_def: &CardDefinitionDSL, facts: &CardFacts<'_>, out: &mut Vec<Lint>) {
    for a in &facts.abilities {
        let typed = a.typed;
        if typed.base().is_mana_ability != Some(true) {
            continue;
        }
        let mut fail = |message: String| {
            push(
                out,
                LintId::MANA_ABILITY,
                Severity::Error,
                a.location(),
                message,
            );
        };
        match typed {
            AbilityAST::Activated(act) => activated(act, a, &mut fail),
            AbilityAST::Triggered(trig) => triggered(trig, &mut fail),
            // Keyword macros expand later; their abilities are checked after expansion.
            AbilityAST::Keyword(_) => {}
            // CR 605.1: only activated and triggered abilities can be mana abilities.
            other => fail(format!(
                "isManaAbility is true on a {} ability; only activated and triggered abilities \
                 can be mana abilities (CR 605.1)",
                other.kind()
            )),
        }
    }
}

/// Whether the ability requires a target: any target slot, top-level or in a mode
/// (CR 115.6: it counts even when zero targets may be chosen).
fn requires_target(targets: Option<&Vec<TargetSlotAST>>, modes: Option<&ModeSetAST>) -> bool {
    targets.is_some_and(|t| !t.is_empty())
        || modes.is_some_and(|m| {
            m.modes
                .iter()
                .any(|mode| mode.targets.as_ref().is_some_and(|t| !t.is_empty()))
        })
}

/// Only instructions executable during this resolution count (CR 605.1a, 605.1b).
fn produces(effect: &[crate::effect::Instruction], modes: Option<&ModeSetAST>) -> bool {
    use crate::effect::Instruction;
    let mut stack: Vec<_> = effect.iter().collect();
    if let Some(modes) = modes {
        stack.extend(modes.modes.iter().flat_map(|m| &m.effect));
    }
    while let Some(i) = stack.pop() {
        match i {
            Instruction::NativeEffect(n) if n.produces_mana() => return true,
            Instruction::If {
                then, otherwise, ..
            } => {
                stack.extend(then);
                stack.extend(otherwise.iter().flatten());
            }
            Instruction::ForEach { body, .. }
            | Instruction::Repeat { body, .. }
            | Instruction::RepeatWhile { body, .. }
            | Instruction::May { body, .. } => stack.extend(body),
            Instruction::Unless { body, if_paid, .. } => {
                stack.extend(body.iter().chain(if_paid.iter().flatten()))
            }
            Instruction::ChooseMode { modes, .. } => {
                stack.extend(modes.iter().flat_map(|m| &m.effect))
            }
            Instruction::ReflexiveTrigger {
                if_action_taken, ..
            } => stack.extend(if_action_taken),
            _ => {}
        }
    }
    false
}

/// Whether a cost node (COMPOSITE included) satisfies `pred`, walked iteratively.
fn any_cost(costs: &[CostAST], pred: impl Fn(&CostAST) -> bool) -> bool {
    let mut stack: Vec<&CostAST> = costs.iter().collect();
    while let Some(c) = stack.pop() {
        if pred(c) {
            return true;
        }
        if let CostAST::Composite { costs } = c {
            stack.extend(costs.iter());
        }
    }
    false
}

/// Whether the raw JSON under `roots` holds an instruction that moves a card to or from a
/// library (CR 605.1a): an op of [`LIBRARY_OPS`], a `MOVE` whose `toZone` is `LIBRARY` or
/// whose `objects` selector names the `LIBRARY` zone, or an `EXILE_UNTIL` whose `objects`
/// selector names the `LIBRARY` zone.
///
/// Inline branches (`IF`/`ELSE` bodies, modes, `FOR_EACH` bodies and every other nested
/// instruction list) are followed. The body of a `CREATE_DELAYED_TRIGGER` is not: the delayed
/// trigger is a separate ability that resolves later (CR 603.7), so its `trigger` and `effect`
/// are not part of this ability's effect. The same goes for the `effect` of a `REFLEXIVE_TRIGGER`
/// (CR 603.12), but its `ifActionTaken` is carried out now and is followed. Nor is the `params` member of a `NATIVE_EFFECT`:
/// it is opaque data handed to the registered native effect (REQ-DSL-015, SRS §14.8), not an
/// instruction list.
fn moves_library_card(roots: &[Option<&Value>]) -> bool {
    let mut stack: Vec<&Value> = roots.iter().flatten().copied().collect();
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(map) => {
                match map.get("op").and_then(Value::as_str) {
                    Some(op) if LIBRARY_OPS.contains(&op) => return true,
                    Some("MOVE")
                        if map.get("toZone").and_then(Value::as_str)
                            == Some(Zone::Library.as_str())
                            || map.get("objects").is_some_and(names_library_zone) =>
                    {
                        return true;
                    }
                    // CR 605.1a: exiling a card taken from a library moves it from a library.
                    Some("EXILE_UNTIL") if map.get("objects").is_some_and(names_library_zone) => {
                        return true;
                    }
                    // CR 603.7: a delayed trigger is a separate ability; its body is not walked.
                    Some("CREATE_DELAYED_TRIGGER") => continue,
                    // CR 603.12: so is a reflexive trigger, but not what it depends on.
                    Some("REFLEXIVE_TRIGGER") => {
                        stack.extend(map.get("ifActionTaken"));
                        continue;
                    }
                    // REQ-DSL-015 (SRS §14.8): a native effect's `params` are opaque data, not
                    // instructions, so only its other members are walked (gate 06-turn R16).
                    Some("NATIVE_EFFECT") => {
                        stack.extend(
                            map.iter()
                                .filter(|(key, _)| key.as_str() != "params")
                                .map(|(_, v)| v),
                        );
                        continue;
                    }
                    _ => {}
                }
                stack.extend(map.values());
            }
            Value::Array(items) => stack.extend(items.iter()),
            _ => {}
        }
    }
    false
}

/// Whether a selector (raw JSON) lists `LIBRARY` in a `zones` member at any depth, i.e. its
/// objects are taken from a library.
fn names_library_zone(selector: &Value) -> bool {
    let mut stack = vec![selector];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(map) => {
                if map
                    .get("zones")
                    .and_then(Value::as_array)
                    .is_some_and(|zones| {
                        zones
                            .iter()
                            .any(|z| z.as_str() == Some(Zone::Library.as_str()))
                    })
                {
                    return true;
                }
                stack.extend(map.values());
            }
            Value::Array(items) => stack.extend(items.iter()),
            _ => {}
        }
    }
    false
}

/// CR 605.1a criteria for an activated ability declared a mana ability.
fn activated(act: &ActivatedAbilityAST, a: &AbilityFacts<'_>, fail: &mut impl FnMut(String)) {
    // CR 605.1a, CR 115.6: it doesn't require a target.
    if requires_target(act.targets.as_ref(), act.modes.as_ref()) {
        fail("isManaAbility is true but the ability requires a target (CR 605.1a)".to_owned());
    }
    // CR 605.1a: it's not a loyalty ability.
    if act.is_loyalty == Some(true) || any_cost(&act.cost, |c| matches!(c, CostAST::Loyalty { .. }))
    {
        fail("isManaAbility is true but the ability is a loyalty ability (CR 605.1a)".to_owned());
    }
    // CR 605.1a: its cost and effect don't move any card to or from a library.
    let library_cost = any_cost(&act.cost, |c| {
        matches!(
            c,
            CostAST::Mill { .. }
                | CostAST::PutInLibrary { .. }
                | CostAST::PutManyInLibrary { .. }
                | CostAST::ExileFromZone {
                    zone: Zone::Library,
                    ..
                }
        )
    });
    if library_cost || moves_library_card(&[a.raw.get("effect"), a.raw.get("modes")]) {
        fail(
            "isManaAbility is true but its cost or effect moves a card to or from a library \
             (CR 605.1a)"
                .to_owned(),
        );
    }
    // CR 605.1a: it could add mana; with no instruction at all it cannot.
    if !produces(&act.effect, act.modes.as_ref()) {
        fail(
            "isManaAbility is true but the ability has no mana-producing instruction (CR 605.1a)"
                .to_owned(),
        );
    }
}

/// CR 605.1b criteria for a triggered ability declared a mana ability. The loyalty and library
/// criteria of CR 605.1a do not apply.
fn triggered(trig: &TriggeredAbilityAST, fail: &mut impl FnMut(String)) {
    // CR 605.1b, CR 115.6: it doesn't require a target.
    if requires_target(trig.targets.as_ref(), trig.modes.as_ref()) {
        fail("isManaAbility is true but the ability requires a target (CR 605.1b)".to_owned());
    }
    // CR 605.1b: it triggers from the activation or resolution of an activated mana ability.
    // The event set has no "mana added" event, so only ACTIVATED and RESOLVED qualify.
    let from_activation = matches!(
        &trig.trigger,
        Trigger::Event(m) if matches!(m.kind, EventKind::Activated | EventKind::Resolved)
    );
    if !from_activation {
        fail(
            "isManaAbility is true but the trigger is not an ACTIVATED or RESOLVED event \
             (CR 605.1b)"
                .to_owned(),
        );
    }
    // CR 605.1b: it could add mana; with no instruction at all it cannot.
    if !produces(&trig.effect, trig.modes.as_ref()) {
        fail(
            "isManaAbility is true but the ability has no mana-producing instruction (CR 605.1b)"
                .to_owned(),
        );
    }
}
