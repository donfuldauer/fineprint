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
use super::undefined_x_limits::casting_cost_has_x;
use super::*;
use crate::choice::*;
use crate::interp::{ChosenValue, EvalContext};
use crate::triggers::{EventField, PendingTrigger, XAnnouncement};
use fineprint_dsl::ability::{
    AbilityAST, EventKind, EventMatcher, FilterValue, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::effect::Instruction;
use serde_json::Value;

/// The greatest value that can be chosen for such an X. The rules set no bound (CR 107.1b only
/// excludes negative numbers). This one is below the announcement probe budget, so every value is
/// searched. Every value is offered: an instruction that exceeds a work limit with it is left out
/// ([`super::work_limits`]).
pub(super) const MAX_CHOSEN_X: u64 = 255;

/// The rule named by the question for such an X.
pub(super) const UNDEFINED_X_RULE: &str = "CR 107.3f";

/// The trigger field that holds the X of a triggered ability.
pub(super) const TRIGGER_X: &str = "$entryX";

/// CR 107.3f, 603.3d. The X of the triggered ability `t`, unless it is 0: an undetermined number
/// is 0 too, so the two play alike.
pub(super) fn nonzero_trigger_x(t: &PendingTrigger) -> Option<i64> {
    match t.bindings.get(TRIGGER_X) {
        Some(EventField::Value(FilterValue::Int(x))) if *x != 0 => Some(*x),
        _ => None,
    }
}

/// Marks the evaluation contexts of the resolving object while its X is not known.
const UNDEFINED: &str = "$undefinedX";

/// The X of the resolving object `entry`, which `chooser` chooses.
#[derive(Clone, Debug)]
pub(super) struct ResolvingX {
    entry: ObjectId,
    chooser: PlayerId,
    source: ObjectId,
    value: Option<i64>,
}

crate::rename::rename_ids!(ResolvingX { entry, source } keep { chooser, value });

/// Whether evaluating `node` reads the X of the object it belongs to. An ability inside it has
/// its own X (CR 107.3j), and so does another spell's alternative cost.
pub(super) fn uses_x(node: &impl serde::Serialize) -> bool {
    fn read(v: &Value) -> bool {
        match v {
            Value::Object(map) if map.contains_key("abilityId") => false,
            Value::Object(map)
                if map.contains_key("withX") && map.get("op").is_some_and(|op| op == "REPEAT") =>
            {
                ["times", "withX"]
                    .iter()
                    .any(|&key| map[key] == "X" || read(&map[key]))
            }
            Value::Object(map)
                if map.contains_key("costX") && map.get("op").is_some_and(|op| op == "UNLESS") =>
            {
                map["costX"] == "X" || read(&map["costX"])
            }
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
                ("xBound", Value::String(s))
                    if map.contains_key("selector") && map.contains_key("slot") =>
                {
                    matches!(s.as_str(), "EXACT" | "UP_TO")
                }
                ("xBound", Value::String(_)) if map.contains_key("modes") => true,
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
        LibraryUntil {
            player,
            filter,
            count,
            ..
        } => uses_x(player) || uses_x(filter) || uses_x(count),
        RandomTrial {
            player,
            modifier,
            count,
            ..
        } => uses_x(player) || uses_x(modifier) || uses_x(count),
        ChooseFrom { choice, .. } => uses_x(choice),
        ForEach { iterator, .. } => uses_x(iterator),
        Repeat { times, with_x, .. } => uses_x(times) || with_x.as_ref().is_some_and(uses_x),
        FollowDamage { .. } | FollowMove { .. } | May { .. } => false,
        Unless {
            cost,
            cost_x,
            cost_times,
            ..
        } => {
            cost_x.as_ref().map_or_else(|| uses_x(cost), uses_x)
                || cost_times.as_ref().is_some_and(uses_x)
        }
        ChooseMode { modes, .. } => modes.iter().any(|m| uses_x(&m.targets)),
        // CR 603.12. The reflexive ability uses the X of the object that creates it.
        ReflexiveTrigger {
            effect,
            targets,
            modes,
            ..
        } => uses_x(effect) || uses_x(targets) || modes.as_ref().is_some_and(uses_x),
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
    /// this effect. CR 107.3f excludes an X that a cost to cast `source` has, paid or not, and
    /// CR 107.3j makes the X of an ability that `source` gained 0.
    pub(super) fn chooses_x(&self, source: ObjectId, effect: &[Instruction]) -> bool {
        !self.x_in_casting_cost(source) && self.has_itself(source, effect)
    }

    /// Whether `source` didn't gain its ability with this effect (CR 107.3j).
    fn has_itself(&self, source: ObjectId, effect: &[Instruction]) -> bool {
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

    /// CR 107.3f, 107.3i. For a spell on the stack this is the face it was cast with.
    fn x_in_casting_cost(&self, source: ObjectId) -> bool {
        let on_stack = self.play.stack.iter().any(|e| e.id == source);
        let cast = self
            .memories
            .get(source)
            .filter(|_| on_stack)
            .and_then(|m| m.spell_history()?.cast_face.as_deref())
            .and_then(|index| self.face_at(source, index.parse().ok()?));
        cast.or_else(|| self.face(source))
            .is_some_and(casting_cost_has_x)
    }

    /// CR 107.3a, 107.3i. The X announced for the spell `source`, for a triggered ability of it
    /// with this effect, while it is on the stack. It is 0 if the {X} is only in a cost that wasn't
    /// paid.
    fn spell_x(&self, source: ObjectId, effect: &[Instruction]) -> Option<i64> {
        let spell = |e: &crate::resolve::StackEntry| {
            e.id == source && matches!(e.kind, crate::resolve::EntryKind::Spell(_))
        };
        if !self.play.stack.iter().any(spell)
            || !self.x_in_casting_cost(source)
            || !self.has_itself(source, effect)
        {
            return None;
        }
        // As on resolution. The history exists before the cast triggers, the proposal only after
        // them. Without an {X} that is paid, `paid_x` has made the value 0.
        let history = self.memories.get(source).and_then(|m| m.spell_history());
        history.and_then(|h| h.x_value).or_else(|| {
            let x = self.play.proposals.get(&source)?.costs.x?;
            i64::try_from(x).ok()
        })
    }

    /// The X that the source of `a` has for this ability as it triggers: the X announced for a
    /// source that is a spell on the stack, the X of the spell that became the source only for an
    /// ability about entering the battlefield (CR 107.3m), and the X of a "becomes monstrous"
    /// ability (CR 701.37c). It is bound to the ability, so it survives the source (CR 113.7a).
    pub(super) fn trigger_x(&self, source: ObjectId, a: &TriggeredAbilityAST) -> Option<i64> {
        let to_battlefield = |e: &EventMatcher| {
            e.filters
                .as_ref()
                .and_then(|f| f.get("to"))
                .and_then(|to| serde_json::to_value(to).ok())
                .is_some_and(|to| to == "BATTLEFIELD")
        };
        let entering = match &a.trigger {
            Trigger::Event(e) => {
                e.kind == EventKind::Enters || e.kind == EventKind::ZoneChange && to_battlefield(e)
            }
            _ => false,
        };
        // CR 702.37f. The X chosen to turn this permanent face up (CR 107.3d).
        let turned = matches!(&a.trigger, Trigger::Event(e) if e.kind == EventKind::TurnedFaceUp);
        let face_up_x = || match self.memories.get(source)?.choice("X") {
            Some(crate::memory::ChoiceValue::Number(x)) => Some(*x),
            _ => None,
        };
        self.monstrous_x(source)
            .or_else(|| turned.then(face_up_x).flatten())
            .or_else(|| self.play.entry_x.get(&source).copied().filter(|_| entering))
            .or_else(|| self.spell_x(source, &a.effect))
    }

    /// Gives the triggered ability `a` of `source` the X of that spell or else 0, seen from the
    /// world it triggered in, if it uses an X that is neither defined nor chosen (CR 107.2, 107.3f, 107.3j).
    pub(super) fn default_trigger_x(
        &self,
        source: ObjectId,
        a: &TriggeredAbilityAST,
        fields: &mut BTreeMap<String, EventField>,
    ) {
        if !fields.contains_key(TRIGGER_X)
            && (uses_x(&a.effect) || uses_x(&a.targets) || uses_x(&a.modes))
            && !self.chooses_x(source, &a.effect)
        {
            let x = self.spell_x(source, &a.effect).unwrap_or(0);
            fields.insert(TRIGGER_X.into(), EventField::Value(FilterValue::Int(x)));
        }
    }

    /// CR 107.3n, 603.12. A delayed or reflexive trigger has the X of the object that creates it.
    pub(super) fn pass_on_x(
        &self,
        a: &TriggeredAbilityAST,
        fields: &mut BTreeMap<String, EventField>,
    ) {
        if uses_x(&a.effect) || uses_x(&a.targets) {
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
        if ctx.x.is_some() || !uses_x(i) {
            return Ok(());
        }
        // CR 107.2, 107.3f. A cost to cast the object has the {X}, but it gave no value.
        if self.x_in_casting_cost(source) {
            ctx.x = Some(0);
            return Ok(());
        }
        let known = &mut self.play.hooks.resolving_x;
        if known.as_ref().is_none_or(|x| x.entry != e.id) {
            *known = Some(ResolvingX {
                entry: e.id,
                chooser: e.controller,
                source,
                value: None,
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
            let range = (0, MAX_CHOSEN_X);
            known.value = Some(ask_x(choices, known.chooser, Some(known.source), range)?.1);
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
        let mut every = 0..=MAX_CHOSEN_X;
        let Some(min) = every.find(|&x| self.trigger_with_x(t, modes, x).is_some()) else {
            return Ok(XAnnouncement::NoLegalValue);
        };
        let (request_id, x) = ask_x(choices, t.controller, t.source, (min, MAX_CHOSEN_X))?;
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
            && (0..=MAX_CHOSEN_X).any(|x| self.trigger_with_x(t, &[mode], x).is_some())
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
