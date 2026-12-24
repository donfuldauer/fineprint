// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An X that no cost announces and nothing defines (REQ-CAST-001, REQ-CAST-002, CR 107.3f).
//!
//! The controller chooses it: on announcement if the targets or a division need it, otherwise
//! while the object resolves, at the first instruction that needs it. The value chosen during a
//! resolution belongs to that resolution alone: it is kept in [`super::instructions::Hooks`],
//! which no copy reads (CR 707.10), and never becomes part of the object.
use super::resolve::Script;
use super::undefined_x_bound::greatest_x;
use super::undefined_x_limits::casting_cost_has_x;
use super::*;
use crate::choice::*;
use crate::interp::{ChosenValue, EvalContext};
use crate::triggers::{EventField, PendingTrigger, XAnnouncement};
use fineprint_dsl::ability::{AbilityAST, FilterValue, TriggeredAbilityAST};
use fineprint_dsl::effect::Instruction;
use serde_json::Value;

/// The greatest value that can be chosen for such an X. The rules set no bound (CR 107.1b only
/// excludes negative numbers). This one is below the announcement probe budget, so every value is
/// searched. Until #409, [`super::undefined_x_bound`] can lower it.
pub(super) const MAX_CHOSEN_X: u64 = 255;

/// The rule named by the question for such an X.
pub(super) const UNDEFINED_X_RULE: &str = "CR 107.3f";

/// The trigger field that holds the X of a triggered ability.
pub(super) const TRIGGER_X: &str = "$entryX";

/// Marks the evaluation contexts of the resolving object while its X is not known.
const UNDEFINED: &str = "$undefinedX";

/// The X of the resolving object `entry`, which `chooser` chooses.
#[derive(Clone, Debug)]
pub(super) struct ResolvingX {
    entry: ObjectId,
    chooser: PlayerId,
    source: ObjectId,
    value: Option<i64>,
    // #409: always MAX_CHOSEN_X then.
    max: u64,
}

/// Whether evaluating `node` reads the X of the object it belongs to. An ability inside it has
/// its own X (CR 107.3j), and so does another spell's alternative cost.
pub(super) fn uses_x(node: &impl serde::Serialize) -> bool {
    fn read(v: &Value) -> bool {
        match v {
            Value::Object(map) if map.contains_key("abilityId") => false,
            Value::Object(map) => map.iter().any(|(key, v)| match (key.as_str(), v) {
                (
                    "count" | "amount" | "n" | "times" | "lhs" | "rhs" | "delta" | "minTotalMV"
                    | "min" | "max",
                    Value::String(s),
                ) => s == "X",
                // A word or a name can also stand under `value`.
                ("value", Value::String(s)) => {
                    s == "X"
                        && (map.contains_key("cmp")
                            || map.get("op").is_some_and(|op| op == "REMEMBER"))
                }
                ("mana", Value::String(s)) => map.contains_key("cost") && s.contains("{X}"),
                ("altCost", _) => false,
                ("params", _) if map.contains_key("keyword") => false,
                _ => read(v),
            }),
            Value::Array(items) => items.iter().any(read),
            _ => false,
        }
    }
    serde_json::to_value(node).is_ok_and(|v| match &v {
        Value::String(s) => s == "X",
        _ => read(&v),
    })
}

/// Whether carrying out `i` reads X before any instruction inside it is carried out.
fn needs_x(i: &Instruction) -> bool {
    use Instruction::*;
    match i {
        If { cond, .. } | RepeatWhile { cond, .. } => uses_x(cond),
        ForEach { iterator, .. } => uses_x(iterator),
        Repeat { times, .. } => uses_x(times),
        May { .. } => false,
        Unless { cost, .. } => uses_x(cost),
        ChooseMode { modes, .. } => modes.iter().any(|m| uses_x(&m.targets)),
        // CR 603.12. The reflexive ability uses the X of the object that creates it.
        ReflexiveTrigger { effect, .. } => uses_x(effect),
        _ => uses_x(i),
    }
}

/// CR 107.3f. Asks `chooser` for the X of `source`, from `min` to `max`.
fn ask_x(
    choices: &mut ChoiceContext<'_>,
    chooser: PlayerId,
    source: Option<ObjectId>,
    (min, max): (u64, u64),
) -> Result<(RequestId, i64), Interrupt> {
    let default = ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Number(min as i64),
    };
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser,
        choice_type: default.choice_type(),
        reason: ChoiceReason {
            cr: UNDEFINED_X_RULE.into(),
            source,
        },
        min,
        max,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: default,
        options: ChoiceOptions::Validator(ValidatorContract {
            min,
            max,
            rule: ValidatorRule::IntegerRange,
        }),
        payload: ChoicePayload::ChooseOptionOrValue {
            option_type: "NUMBER".into(),
            allowed: AllowedValues::Range,
        },
    };
    let answer = choices.ask(request.clone())?;
    request.validate(&answer).map_err(failure)?;
    match answer {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(n),
        } => Ok((request.request_id, n)),
        _ => Err(failure("expected a number for X".into())),
    }
}

fn bind_x(t: &mut PendingTrigger, x: i64) {
    t.bindings
        .insert(TRIGGER_X.into(), EventField::Value(FilterValue::Int(x)));
}

impl World {
    /// Whether the controller chooses an X that nothing defines in an ability of `source` with
    /// this effect. CR 107.3f excludes an X that the mana cost has, and CR 107.3j makes the X of
    /// an ability that `source` gained 0.
    pub(super) fn chooses_x(&self, source: ObjectId, effect: &[Instruction]) -> bool {
        if self.x_in_mana_cost(source) {
            return false;
        }
        let mut gained = false;
        for (ability, origin) in self.ability_origins(source) {
            let same = match &ability {
                AbilityAST::Triggered(t) => t.effect == effect,
                AbilityAST::Activated(a) => a.effect == effect,
                _ => false,
            };
            if same && origin.is_none() {
                return true;
            }
            gained |= same;
        }
        !gained
    }

    fn x_in_mana_cost(&self, source: ObjectId) -> bool {
        self.face(source)
            .and_then(|f| f.mana_cost.as_ref())
            .is_some_and(super::symbols::mana_has_x)
    }

    /// Gives the triggered ability `a` of `source` an X of 0, seen from the world it triggered
    /// in, if it uses an X that is neither defined nor chosen (CR 107.2, 107.3j). With an {X} in
    /// some cost to cast `source`, that spell's X is the only one it can have (CR 107.3f, 107.3m).
    pub(super) fn default_trigger_x(
        &self,
        source: ObjectId,
        a: &TriggeredAbilityAST,
        fields: &mut BTreeMap<String, EventField>,
    ) {
        if !fields.contains_key(TRIGGER_X)
            && (uses_x(&a.effect) || uses_x(&a.targets) || uses_x(&a.modes))
            && (!self.chooses_x(source, &a.effect)
                || self
                    .face(source)
                    .is_some_and(|f| casting_cost_has_x(f, true)))
        {
            fields.insert(TRIGGER_X.into(), EventField::Value(FilterValue::Int(0)));
        }
    }

    /// CR 107.3n, 603.12. A delayed or reflexive trigger has the X of the object that creates it.
    pub(super) fn pass_on_x(
        &self,
        a: &TriggeredAbilityAST,
        fields: &mut BTreeMap<String, EventField>,
    ) {
        if uses_x(&a.effect) {
            let x = self.payment_x().unwrap_or(0);
            fields.insert(TRIGGER_X.into(), EventField::Value(FilterValue::Int(x)));
        }
    }

    /// CR 107.3f, 608.2d. Before `i` of the stack object `e` is carried out: starts the choice of
    /// its X, if nothing defines it.
    pub(super) fn begin_undefined_x(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &mut EvalContext,
        e: &crate::resolve::StackEntry,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let source = e.source.unwrap_or(e.id);
        if ctx.x.is_some() || !uses_x(i) || self.x_in_mana_cost(source) {
            return Ok(());
        }
        let known = &mut self.play.hooks.resolving_x;
        if known.as_ref().is_none_or(|x| x.entry != e.id) {
            *known = Some(ResolvingX {
                entry: e.id,
                chooser: e.controller,
                source,
                value: None,
                max: greatest_x(&e.instructions),
            });
        }
        ctx.chosen.insert(UNDEFINED.into(), ChosenValue::Number(0));
        self.determine_x(choices, ctx, i)
    }

    /// CR 107.3i, 608.2d. Puts the X of the resolving object into `ctx`, asking for it if `i` is
    /// the first instruction that needs it.
    pub(super) fn determine_x(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &mut EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        if ctx.x.is_some() || !ctx.chosen.contains_key(UNDEFINED) {
            return Ok(());
        }
        let Some(known) = &mut self.play.hooks.resolving_x else {
            return Ok(());
        };
        if known.value.is_none() {
            if !needs_x(i) {
                return Ok(());
            }
            known.value =
                Some(ask_x(choices, known.chooser, Some(known.source), (0, known.max))?.1);
        }
        ctx.x = known.value;
        ctx.chosen.remove(UNDEFINED);
        Ok(())
    }

    /// CR 107.3f, 603.3c, 603.3d. X of a triggered ability whose targets or division need it,
    /// for the ability itself or for its chosen modes.
    pub(super) fn announce_trigger_x(
        &self,
        choices: &mut ChoiceContext<'_>,
        t: &PendingTrigger,
        modes: &[u32],
    ) -> Result<XAnnouncement, Interrupt> {
        if !self.trigger_needs_x(t, modes) {
            return Ok(XAnnouncement::NotNeeded);
        }
        let max = self.greatest_trigger_x(t, modes);
        let Some(min) = (0..=max).find(|&x| self.trigger_with_x(t, modes, x).is_some()) else {
            return Ok(XAnnouncement::NoLegalValue);
        };
        let (request_id, x) = ask_x(choices, t.controller, t.source, (min, max))?;
        // The answer is refused, and the question stays, like an illegal set of targets.
        match self.trigger_with_x(t, modes, x as u64) {
            Some(t) => Ok(XAnnouncement::Chosen(Box::new(t))),
            None => Err(Interrupt::Error(ChoiceError::Invalid {
                request_id,
                explanation: format!("no legal targets with X = {x}"),
            })),
        }
    }

    /// Whether the mode `mode` of `t` can be chosen with some X (CR 603.3c).
    pub(super) fn trigger_mode_opens(&self, t: &PendingTrigger, mode: u32) -> bool {
        self.trigger_needs_x(t, &[mode])
            && (0..=self.greatest_trigger_x(t, &[mode]))
                .any(|x| self.trigger_with_x(t, &[mode], x).is_some())
    }

    pub(super) fn trigger_needs_x(&self, t: &PendingTrigger, modes: &[u32]) -> bool {
        !t.bindings.contains_key(TRIGGER_X)
            && t.snapshot.as_ref().is_some_and(|a| {
                Script::new(t.targets.clone(), t.modes.clone(), a.effect.clone())
                    .select(modes)
                    .announces_x()
            })
    }

    /// `t` with this X, if every required target of it and of `modes` can be chosen then.
    fn trigger_with_x(&self, t: &PendingTrigger, modes: &[u32], x: u64) -> Option<PendingTrigger> {
        use crate::triggers::PlacementEnv;
        let mut t = t.clone();
        bind_x(&mut t, x as i64);
        let ability = t.snapshot.clone()?;
        self.cap_trigger_divisions(&mut t, &ability);
        let fills = |mode: Option<usize>, slots: &[fineprint_dsl::ability::TargetSlotAST]| {
            slots.iter().enumerate().all(|(i, s)| {
                s.min == 0 || self.legal_targets(&t, mode, i, &[]).len() >= s.min as usize
            })
        };
        let legal = fills(None, &t.targets)
            && modes.iter().all(|&m| {
                t.modes
                    .as_ref()
                    .and_then(|set| set.modes.get(m as usize))
                    .is_some_and(|mode| {
                        fills(Some(m as usize), mode.targets.as_deref().unwrap_or(&[]))
                    })
            });
        legal.then_some(t)
    }
}
