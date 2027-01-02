// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Instruction dispatch, replacement processing and expiry of registered effects.
use super::activated_keywords::SELF_VAR;
use super::*;
use crate::effects::{
    self, EffectHost, ExileReturn, ExpiryHook, PlayPermission, Prohibited, TurnEvent,
};
use crate::interp::{self, EvalContext, InterpEnv};
use crate::knowledge::Knowledge;
use crate::native::{NativeError, NativeRegistry};
use crate::replacement::{BusError, BusReport, process_batch_leaving_out};
use fineprint_base::ids::EffectId;
use fineprint_dsl::ability::{CostAST, ModeSetAST, StepId};
use fineprint_dsl::effect::{DurationAST, EnterAttacking, Instruction, TapAction};
use fineprint_dsl::expr::{ReferenceAST, Zone};

#[derive(Debug, Clone)]
pub(super) struct MoveEntry {
    // None leaves host selection to the ordinary Aura entry rule. A
    // specified selector can resolve to no object, forbidding a fallback.
    pub(super) attached_to: Option<Vec<crate::permanent::AttachTarget>>,
    pub(super) origins: std::collections::BTreeSet<ObjectId>,
    pub(super) counters: Vec<(String, i64)>,
    pub(super) tapped: bool,
    /// What the objects are from their entry on (`enterAs`), by layer.
    pub(super) becomes: Vec<(
        fineprint_dsl::ability::Layer,
        crate::layers::LayerModification,
    )>,
    /// They enter flipped (CR 710.2).
    pub(super) flipped: bool,
    /// Counters for those that enter as creatures.
    pub(super) creature_counters: Vec<(String, i64)>,
}

crate::rename::rename_ids!(MoveEntry { attached_to, origins } keep { counters, tapped, becomes, flipped, creature_counters });

#[derive(Debug, Clone, Default)]
pub(super) struct Hooks {
    pub(super) storm: BTreeMap<ObjectId, super::stack::StormSnapshot>,
    pub(super) active_storm: Option<ObjectId>,
    pub(super) encoded: super::spell_keywords::Encoded,
    // The spells that resolved, by controller and name, among the names of cards with
    // paradigm (CR 702.192a).
    pub(super) resolved_names: std::collections::BTreeSet<(PlayerId, String)>,
    pub(super) assembling_entry: bool,
    /// What follows the entries of the batch that is being carried out.
    pub(super) entered_then: Vec<super::replacement::EntryFollowup>,
    /// What follows a life total that was replaced (CR 614.6).
    pub(super) life_saved: Vec<super::replacement::EntryFollowup>,
    // Only while a MOVE emits its own batch. Restored even when a choice
    // interrupts planning, so no seed survives into a checkpoint.
    pub(super) entering: Option<MoveEntry>,
    // The actor currently putting or removing counters. A recipient
    // can belong to anyone. Never retained across choices.
    pub(super) counter_actor: Option<PlayerId>,
    /// Who taps permanents now to pay a cost or, with `true`, to declare attackers.
    pub(super) tap_actor: Option<(PlayerId, bool)>,
    /// Whether the permanents tapped now pay a teamwork cost.
    pub(super) teamwork: bool,
    /// Who controlled the objects of the control changes that are being observed. Only on the
    /// view before them, so never encoded or hashed.
    pub(super) former_controllers: BTreeMap<ObjectId, PlayerId>,
    /// The counters being put now pay a cost, so no effect puts them (CR 614.16).
    pub(super) counter_cost: bool,
    // CR 701.9. Only a DISCARD instruction supplies a causal actor.
    // Neither cleanup nor a payment for an opposing effect qualifies.
    pub(super) discard_actor: Option<PlayerId>,
    // Only while executing a resolution payment, never between
    // decisions. Pair the source with the local captured attributes.
    pub(super) paid_attributes: Option<(ObjectId, BTreeMap<String, i64>)>,
    // CR 602.2b. Life paid, sacrifice completed and loyalty counters removed during a single
    // nonmana activation. The event copies these before the hook ends.
    pub(super) activation_paid: Option<(i64, bool, i64)>,
    /// The life being lost now is paid. False between two decisions, so never encoded or hashed.
    pub(super) paying_life: bool,
    pub(super) revealed_draws: std::collections::BTreeSet<ObjectId>,
    // Revealed hand-to-library transfers disclose the identity, not an
    // index. Removed when processing the corresponding zone change.
    pub(super) revealed_shuffles: std::collections::BTreeSet<ObjectId>,
    // The replacement abilities whose "instead" body is being carried out (CR 614.5). Empty
    // between two decisions, so it is never encoded or hashed.
    pub(super) replacing: Vec<(ObjectId, String)>,
    // The spell whose final move into a graveyard ends its resolution (CR 608.2n), and the
    // cards revealed as they were drawn (CR 702.94a). Both mark the event that is observed
    // next, so neither outlives one emitted batch.
    pub(super) resolved_spell: Option<ObjectId>,
    pub(super) revealed_on_draw: std::collections::BTreeSet<ObjectId>,
    // CR 701.20a. The first draws that their players chose to show because of a rule.
    pub(super) shown_on_draw: std::collections::BTreeSet<ObjectId>,
    pub(super) current: Option<EvalContext>,
    // The card that is being played as a land (CR 116.2a), only while it enters. Never encoded or
    // hashed: a choice made meanwhile starts the action again.
    pub(super) playing_land: Option<ObjectId>,
    /// CR 728.5. The cards that the restart of the game that is being carried out leaves in exile.
    pub(super) restart_keeps: std::collections::BTreeSet<ObjectId>,
    // The entry of the stack whose instruction is being carried out: a spell that it casts lies
    // above it. Empty between two decisions, so it is never encoded or hashed.
    pub(super) resolving: Option<ObjectId>,
    // The X chosen for the object that is resolving (CR 107.3f). Empty between two decisions, so
    // it is never encoded or hashed.
    pub(super) resolving_x: Option<super::undefined_x::ResolvingX>,
    pub(super) flow: super::flow::Flow,
    // The static abilities that can't be carried out and whose fault was published, by object
    // and ability. Derived: never encoded or hashed, so a loaded match can report them again.
    pub(super) skipped_statics: std::collections::BTreeSet<(ObjectId, String)>,
    // Lore counters of entered Sagas, waiting for the caller that holds the choices.
    pub(super) entry_lore: Vec<GameEvent>,
    // Permanents already chosen to be tapped for the waterbend cost being paid (CR 701.67a).
    pub(super) reserved: std::collections::BTreeSet<ObjectId>,
    // Creatures tapped for harmonize or teamwork as part of the total cost being paid. Mana
    // abilities come first (CR 601.2g), so they cannot use these up. Set only while the total
    // cost of a spell is paid: never encoded or hashed.
    pub(super) tapped_for_cost: std::collections::BTreeSet<ObjectId>,
    // Whether the payment that is being made touched a library so far (CR 734.1); `None` outside
    // one. Like the next two never encoded or hashed: they mean nothing between two decisions.
    pub(super) library_touched: Option<bool>,
    // The last mana ability activated, for a reversal that leaves it in place (CR 734.1).
    pub(super) kept_mana: Option<std::sync::Arc<super::payments::KeptMana>>,
    // While a payment that is not reversed happens again, the card of the reversed spell is in no
    // zone. Nothing that only it holds may be forgotten.
    pub(super) set_aside: bool,
    // The object of the special action that is being paid for (CR 116.2): its cost can't move it.
    // Never encoded or hashed, as above.
    pub(super) special_object: Option<ObjectId>,
    // The permanent that is being sacrificed for the emerge cost of a spell (CR 702.119a). Set just
    // before that payment. Never encoded or hashed, as above.
    pub(super) emerging: Option<ObjectId>,
    pub(super) token_id: Option<String>,
    // A scry was replaced (CR 614.6): what is left of its instructions does nothing. Never encoded
    // or hashed, since they follow in the same resolution.
    pub(super) scry_replaced: bool,
    /// More copies of the same instruction follow, so nothing adds one yet.
    pub(super) copies_held: bool,
    pub(super) token_copies: BTreeMap<CardId, (Option<crate::layers::LayerModification>, bool)>,
    pub(super) shields: Vec<(EffectId, ExpiryHook)>,
    pub(super) returns: Vec<(ExileReturn, ExpiryHook)>,
    // Returns whose "until" event happened, with the event log position after
    // that event. Those of one event move together (CR 610.3d).
    pub(super) due: Vec<(usize, ExileReturn)>,
    pub(super) grants: Vec<(PlayPermission, ExpiryHook)>,
    /// The zones of other players whose cards may be played: `grants` follows what is in them.
    pub(super) open_zones: Vec<(super::open_zones::OpenZone, ExpiryHook)>,
}

crate::rename::rename_ids!(Hooks { former_controllers, storm, active_storm, encoded, entering, paid_attributes, revealed_draws, revealed_shuffles, replacing, resolved_spell, revealed_on_draw, current, resolving, resolving_x, flow, skipped_statics, entry_lore, reserved, tapped_for_cost, special_object, emerging, token_copies, shields, returns, due, grants, open_zones, playing_land, restart_keeps, entered_then, life_saved, shown_on_draw } keep { resolved_names, assembling_entry, counter_actor, tap_actor, teamwork, counter_cost, discard_actor, activation_paid, paying_life, library_touched, kept_mana, set_aside, token_id, scry_replaced, copies_held });

pub(super) use crate::interp::moved_key;

/// The action of a `ZONE_RULE` whose `cost` its players may pay rather than the echo cost of the
/// `objects`.
const ECHO_COST: &str = "ECHO_COST";

impl World {
    /// CR 118.9, 702.30a. The echo cost `cost` of the permanent of `context` as a choice among it
    /// and the costs that rules ([`ECHO_COST`]) let `payer` pay instead.
    pub(super) fn echo_options(
        &self,
        payer: PlayerId,
        cost: &[CostAST],
        context: &EvalContext,
    ) -> Option<Vec<CostAST>> {
        let [printed] = cost else { return None };
        if !context.bindings.contains_key("$echoController")
            || matches!(printed, CostAST::PayOneOf { .. })
        {
            return None;
        }
        let source = context.source?;
        let rules = self.live_rules().ok()?;
        let others = rules
            .applying(fineprint_dsl::ability::RuleKind::ZoneRule, payer)
            .filter(|e| e.action() == Some(ECHO_COST) && self.combat_selects(e, "objects", source))
            .filter_map(|e| e.modification.cost.as_ref()?.first().cloned());
        let mut options = vec![printed.clone()];
        for other in others {
            if !options.contains(&other) {
                options.push(other);
            }
        }
        (options.len() > 1).then(|| vec![CostAST::PayOneOf { options }])
    }
}

/// REQ-ING-008. Why play would never read a rule about the cost of echo.
pub(super) fn echo_cost_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let zone_rule = rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule;
    if !zone_rule || *rule.params.get("action")? != ECHO_COST {
        return None;
    }
    let known = |key: &String| matches!(key.as_str(), "action" | "players" | "objects");
    let sound = matches!(
        rule.cost.as_deref(),
        Some([CostAST::PayMana { .. } | CostAST::PayLife { .. }])
    ) && rule.params.contains_key("objects")
        && rule.params.keys().all(known);
    (!sound).then(|| format!("{ECHO_COST}: a cost of one PAY_MANA or PAY_LIFE, and objects"))
}

impl Hooks {
    /// What outlives one check of the state-based actions: all of it but the work, the context
    /// and the marks of the instruction being carried out, and the faults already published
    /// (REQ-LOOP-001).
    pub(super) fn lasting(&self) -> Hooks {
        let mut out = self.clone();
        out.current = None;
        out.entering = None;
        out.counter_actor = None;
        out.tap_actor = None;
        out.teamwork = false;
        out.counter_cost = false;
        out.discard_actor = None;
        out.paid_attributes = None;
        out.activation_paid = None;
        out.library_touched = None;
        out.kept_mana = None;
        out.special_object = None;
        out.emerging = None;
        out.skipped_statics.clear();
        out.flow.work = Default::default();
        out.flow.begin_resolution(0);
        out
    }

    // REQ-CORE-006, REQ-NFR-006. Scheduled returns (CR 610.3) and the ends of
    // shields change how the match goes on. Written only when there are any.
    pub(super) fn encode_pending(&self, out: &mut Vec<u8>) {
        let exiled = |ret: &ExileReturn, out: &mut Vec<u8>| {
            ret.object.encode_canonical(out);
            ret.owner.encode_canonical(out);
            fineprint_base::encode::put_variant(out, ret.return_to.tag());
            ret.source.encode_canonical(out);
            ret.face_down.encode_canonical(out);
        };
        if !self.returns.is_empty() {
            out.extend_from_slice(b"exile-returns");
            (self.returns.len() as u64).encode_canonical(out);
            for (ret, expiry) in &self.returns {
                exiled(ret, out);
                super::play::encode_expiry(expiry, out);
            }
        }
        if !self.due.is_empty() {
            out.extend_from_slice(b"exile-due");
            (self.due.len() as u64).encode_canonical(out);
            for (at, ret) in &self.due {
                (*at as u64).encode_canonical(out);
                exiled(ret, out);
            }
        }
        if !self.shields.is_empty() {
            out.extend_from_slice(b"shield-expiry");
            (self.shields.len() as u64).encode_canonical(out);
            for (effect, expiry) in &self.shields {
                effect.encode_canonical(out);
                super::play::encode_expiry(expiry, out);
            }
        }
        if !self.resolved_names.is_empty() {
            out.extend_from_slice(b"resolved-names");
            self.resolved_names.encode_canonical(out);
        }
    }
}

/// An instruction that the live host can't run (REQ-ING-008, REQ-DSL-015).
#[derive(Debug)]
pub(super) struct Unsupported<'a> {
    instruction: &'a Instruction,
    why: NativeError,
}

impl std::fmt::Display for Unsupported<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.instruction.name(), self.why)
    }
}

/// The first instruction in `i`, itself included, that the live host can't run, whether or not play
/// would reach it. Play and registration both ask this, so they agree (REQ-ING-008).
fn unsupported_in(i: &Instruction) -> Option<Unsupported<'_>> {
    use Instruction::*;
    match i {
        If {
            then, otherwise, ..
        } => first_unsupported(then.iter().chain(otherwise.iter().flatten())),
        DealDamageGroup { body }
        | LibraryUntil { body, .. }
        | RandomTrial { body, .. }
        | FollowDamage { body, .. }
        | FollowMove { body, .. }
        | ChooseFrom { body, .. }
        | ForEach { body, .. }
        | Repeat { body, .. }
        | RepeatWhile { body, .. }
        | May { body, .. } => first_unsupported(body),
        Unless { body, if_paid, .. } => {
            first_unsupported(body.iter().chain(if_paid.iter().flatten()))
        }
        SearchLibrary {
            tapped: Some(true),
            to_zone,
            ..
        } if *to_zone != Zone::Battlefield => Some(Unsupported {
            instruction: i,
            why: NativeError::Malformed("tapped search must enter the battlefield".into()),
        }),
        ChooseMode { modes, .. } => first_unsupported(modes.iter().flat_map(|m| &m.effect)),
        CreateDelayedTrigger { effect, .. } => first_unsupported(effect),
        Regenerate {
            then: Some(then), ..
        } => first_unsupported(then),
        ReflexiveTrigger {
            if_action_taken,
            effect,
            modes,
            ..
        } => {
            let chosen = modes.iter().flat_map(|set| &set.modes);
            let steps = if_action_taken.iter().chain(effect);
            first_unsupported(steps.chain(chosen.flat_map(|m| &m.effect)))
        }
        CreateEmblem { abilities, .. } => abilities.iter().find_map(|a| match a {
            fineprint_dsl::ability::AbilityAST::Triggered(t) => {
                unsupported_in_script(&t.effect, t.modes.as_ref())
            }
            fineprint_dsl::ability::AbilityAST::Activated(a) => {
                unsupported_in_script(&a.effect, a.modes.as_ref())
            }
            _ => None,
        }),
        NativeEffect(ast) => NativeRegistry::builtin()
            .check_instruction(ast)
            .err()
            .map(|why| Unsupported {
                instruction: i,
                why,
            }),
        // Every other operation has a procedure. A new one doesn't compile before it is listed.
        Vote { .. }
        | Remember { .. }
        | EmpowerAlly { .. }
        | SetDesignation { .. }
        | ChaosEnsues
        | Venture
        | RingTempts
        | IncreaseSpeed { .. }
        | Transform { .. }
        | Convert { .. }
        | TurnFaceUp { .. }
        | TurnFaceDown { .. }
        | PhaseOut { .. }
        | GainControl { .. }
        | ExchangeControl { .. }
        | Meld { .. }
        | MutateMerge { .. }
        | Manifest { .. }
        | Cloak { .. }
        | Explore { .. }
        | Connive { .. }
        | Discover { .. }
        | Blight { .. }
        | Waterbend { .. }
        | CopySpellOrAbility { .. }
        | ChangeTargets { .. }
        | CastFrom { .. }
        | Draw { .. }
        | Attach { .. }
        | Goad { .. }
        | CreateContinuousEffect { .. }
        | CreateToken { .. }
        | CreatePredefinedToken { .. }
        | CreateCopyToken { .. }
        | Populate
        | Amass { .. }
        | Incubate { .. }
        | Mill { .. }
        | Discard { .. }
        | Move { .. }
        | SearchLibrary { .. }
        | Shuffle { .. }
        | Reveal { .. }
        | LookAt { .. }
        | PutOnTopOrBottom { .. }
        | ExileUntil { .. }
        | PlayPermissionGrant { .. }
        | DealDamage { .. }
        | Fight { .. }
        | Bite { .. }
        | GainLife { .. }
        | LoseLife { .. }
        | SetLife { .. }
        | RedirectDamage { .. }
        | ExchangeLife { .. }
        | Prevent { .. }
        | Regenerate { .. }
        | RemoveFromCombat { .. }
        | BecomeBlocked { .. }
        | PutSticker { .. }
        | Destroy { .. }
        | Sacrifice { .. }
        | CounterSpell { .. }
        | PutCounters { .. }
        | RemoveCounters { .. }
        | RemoveSelectedCounters { .. }
        | CopyCounters { .. }
        | MoveCounters { .. }
        | Proliferate { .. }
        | TapOrUntap { .. } => None,
    }
}

/// The first instruction of `body`, or inside of one, that the live host can't run (REQ-ING-008).
pub(super) fn first_unsupported<'a>(
    body: impl IntoIterator<Item = &'a Instruction>,
) -> Option<Unsupported<'a>> {
    body.into_iter().find_map(unsupported_in)
}

/// The first instruction that the live host can't run in what an ability does: in its effect or in
/// one of its modes, chosen or not (REQ-ING-008).
pub(super) fn unsupported_in_script<'a>(
    effect: &'a [Instruction],
    modes: Option<&'a ModeSetAST>,
) -> Option<Unsupported<'a>> {
    let modes = modes.into_iter().flat_map(|set| &set.modes);
    first_unsupported(effect.iter().chain(modes.flat_map(|m| &m.effect)))
}

/// Whether the live host can run `i` and everything in it.
pub(super) fn supported(i: &Instruction) -> bool {
    unsupported_in(i).is_none()
}

/// The memory keys under which the source of a resolving spell or ability finds what its last
/// instruction of a kind acted on, if a card of the match reads them.
pub(super) const BLIGHTED: &str = "action.blighted";
const PROLIFERATED: &str = "action.proliferated";
const CAST: &str = "action.cast";
/// The memory key for the creature that a permanent copied as it entered.
pub(super) const ENTRY_COPIED: &str = "entry.copied";
/// The memory key under which a permanent finds what was tapped this turn to pay for its abilities.
const TAPPED_FOR_ABILITIES: &str = "cost.tappedThisTurn";
/// The memory key for the excess damage that `excessTo` moved elsewhere.
const EXCESS_MOVED: &str = "damage.excessMoved";

use super::replacement::AfterMove;
use super::work_limits::fault_in;

impl World {
    pub(super) fn instruction(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        // What an instruction asks is part of it, also when no resolution surrounds it.
        self.play.decision = None;
        // CR 728.1. The mulligans of a game that restarts here are questions of the instruction:
        // the match goes on from the decision before it.
        let last = self.play.last_decision;
        let result = self.work_scope(|w| {
            w.carry_out(choices, ctx, i)?;
            w.bent(i, ctx.controller)
        });
        self.play.last_decision = last;
        result
    }

    /// Records the world for the question that suspends `result`. The outermost caller writes
    /// last, with the whole unfinished state.
    pub(super) fn record_unfinished<T>(&self, result: &Result<T, Interrupt>) {
        if let (Err(Interrupt::Pending(request)), Some(cell)) = (result, &self.play.unfinished) {
            *cell.lock().unwrap_or_else(PoisonError::into_inner) = Some(super::play::Unfinished {
                request: (**request).clone(),
                memories: self.memories.clone(),
                lki: self.lki.clone(),
                zones: self.zones.clone(),
                permanents: self.permanents.clone(),
                knowledge: self.play.knowledge.clone(),
                defs: Arc::clone(&self.defs),
                restarts: self.play.restarts,
            });
        }
    }

    /// [`World::instruction`] inside its scope. An instruction that exceeds a work limit or whose
    /// definition can't be carried out is left out here, where it was called, so what surrounds or
    /// follows it goes on (REQ-DSL-010, REQ-API-002).
    fn carry_out(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        // Ending the turn can halt or end the game in the middle of a resolution.
        if choices.loop_halted || self.game_over.is_some() || !self.take_step(choices, i) {
            return Ok(());
        }
        let guard = self.instruction_guard(choices, i);
        let old = self.play.hooks.current.clone();
        let result = fault_in(self.carry_out_whole(choices, ctx, i)).unwrap_or_else(|fault| {
            self.leave_out(choices, guard, fault, Some(i.name()), ctx.source);
            Ok(())
        });
        self.play.hooks.current = old;
        result
    }

    /// The instruction `i` and what follows from it before the next one.
    fn carry_out_whole(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let mut local = ctx.clone();
        local.bindings.insert(interp::CARRYING_OUT.into(), vec![]);
        self.follow_source_inside(&mut local);
        self.install_links(&mut local);
        self.determine_x(choices, &mut local, i)?;
        let old = self.play.hooks.current.replace(local.clone());
        let installed = |w: &World| {
            let effects = w.game.effects();
            (effects.len(), effects.iter().last().map(|(id, _)| id))
        };
        let before = installed(self);
        let actor = matches!(
            i,
            Instruction::PutCounters { .. }
                | Instruction::RemoveCounters { .. }
                | Instruction::RemoveSelectedCounters { .. }
                | Instruction::CopyCounters { .. }
                | Instruction::MoveCounters { .. }
                | Instruction::Proliferate { .. }
                | Instruction::Amass { .. }
                | Instruction::Incubate { .. }
                | Instruction::NativeEffect(_)
        )
        .then_some(local.controller);
        let previous = std::mem::replace(&mut self.play.hooks.counter_actor, actor);
        let discard_actor = matches!(i, Instruction::Discard { .. }).then_some(local.controller);
        let previous_discard = std::mem::replace(&mut self.play.hooks.discard_actor, discard_actor);
        // CR 701.61a. Without three cards and a Food nobody forages.
        let foraging = matches!(i, Instruction::If { .. })
            && crate::keywords::is_forage(i)
            && (self
                .zones
                .contents(ZoneId::Graveyard(local.controller))
                .len()
                >= 3
                || !crate::casting::CostHost::foods(self, local.controller).is_empty());
        let blind = matches!(i, Instruction::If { .. })
            && crate::keywords::is_adapt(i)
            && self.takes_blind_adapt(local.source);
        let mut result = match i {
            // CR 701.46a. It adapts as though it had no such counters.
            Instruction::If { then, .. } if blind => then
                .iter()
                .try_for_each(|step| self.dispatch(choices, &local, step)),
            _ => self.dispatch(choices, &local, i),
        };
        // CR 701.55c. All of the chosen option happens before the choice is faced again.
        for _ in 0..self.more_villainous_choices(&local, i) {
            if result.is_ok() {
                result = self.dispatch(choices, &local, i);
            }
        }
        if foraging && result.is_ok() {
            result = self.note_deeds(
                fineprint_dsl::ability::EventKind::Foraged,
                &[(local.controller, None)],
            );
        }
        self.play.hooks.discard_actor = previous_discard;
        self.play.hooks.counter_actor = previous;
        self.play.hooks.current = old;
        self.record_unfinished(&result);
        result?;
        // CR 611.3a, 613.5. A later instruction of the same resolution reads static counts
        // that include the effects this one started or ended.
        if installed(self) != before {
            self.refresh_statics(&[])?;
        }
        self.after_life_saved(choices)?;
        // CR 702.145c, 702.145d. Immediately, before the next instruction.
        self.apply_daybound(choices)?;
        // CR 506.4. A later instruction can give the lost card type back.
        self.leave_combat_by_type()
    }
    fn dispatch(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        use Instruction::*;
        if let SearchLibrary { player, choice, .. } = i {
            let players = interp::resolve_players(self, ctx, player)
                .map_err(broken)?
                .items;
            let searcher = choice
                .as_ref()
                .map(|spec| {
                    interp::resolve_players(self, ctx, &spec.chooser)
                        .map(|who| who.items.first().copied())
                        .map_err(broken)
                })
                .transpose()?
                .flatten();
            for p in players {
                // The special action requires the owner to be searching
                // their own library. Do not open it for someone else's search.
                if searcher.is_none_or(|who| who == p) {
                    self.during_search(p, choices)?;
                }
            }
            self.play.hooks.current = Some(ctx.clone());
        }
        match i {
            EmpowerAlly { n } => self.empower_ally(choices, ctx, n)?,
            ChaosEnsues => self.chaos_ensues()?,
            SetDesignation { .. } | Venture | RingTempts | IncreaseSpeed { .. } => {
                // CR 717.2a–d. Level thresholds are designations of the
                // incarnation, not counters or copyable characteristics.
                // A copied activation can resolve twice, or out of order.
                use fineprint_dsl::{
                    ability::EventSubject,
                    effect::DesignationValue,
                    expr::{ObjectSelectorAST, ReferenceAST},
                };
                if let SetDesignation {
                    kind,
                    value: DesignationValue::Flag(value),
                    to: Some(EventSubject::Object(named)),
                } = i
                    && kind == crate::layouts::PREPARED_DESIGNATION
                {
                    let named = if matches!(named, ObjectSelectorAST::Ref(ReferenceAST::SelfRef)) {
                        ctx.source.into_iter().collect()
                    } else {
                        interp::select_objects(self, ctx, named)
                            .map_err(broken)?
                            .items
                    };
                    for id in named {
                        if *value {
                            self.prepare_permanent(id, false)?;
                        } else if self
                            .permanents
                            .get(id)
                            .is_some_and(|p| !p.status().phased_out)
                        {
                            self.permanents
                                .clear_designation(id, kind)
                                .map_err(|e| failure(e.to_string()))?;
                        }
                    }
                    self.check_action()?;
                    return Ok(());
                }
                if let SetDesignation {
                    kind,
                    value: DesignationValue::Flag(true),
                    to: Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))),
                } = i
                    && matches!(kind.as_str(), "class.level.2" | "class.level.3")
                {
                    use crate::designations::DesignationHost;
                    let Some(id) = ctx.source else { return Ok(()) };
                    let Some(p) = self.permanents.get(id).filter(|p| !p.status().phased_out) else {
                        return Ok(());
                    };
                    let second = p.designation("class.level.2").is_some();
                    let third = p.designation("class.level.3").is_some();
                    if kind == "class.level.2" {
                        if second && !third {
                            return Ok(());
                        }
                        if third {
                            self.set_object_designation(id, "class.level.3", None);
                        }
                    } else if third {
                        return Ok(());
                    } else if !second {
                        self.set_object_designation(
                            id,
                            "class.level.2",
                            Some(crate::state::DesignationValue::Flag),
                        );
                    }
                }
                crate::designations::execute_designation_instruction(self, choices, ctx, i)?;
                self.check_action()?;
            }
            Transform { .. }
            | Convert { .. }
            | TurnFaceUp { .. }
            | TurnFaceDown { .. }
            | PhaseOut { .. }
            | GainControl { .. }
            | ExchangeControl { .. }
            | MutateMerge { .. }
            | Manifest { .. }
            | Cloak { .. }
            | Explore { .. }
            | Connive { .. }
            | Discover { .. }
            | Blight { .. }
            | Waterbend { .. } => {
                // CR 608.2h, 701.57b. The number is determined once, before anything moves.
                let amount = match i {
                    Discover { n } => Some(interp::eval_value(self, ctx, n).map_err(broken)?),
                    _ => None,
                };
                // CR 701.57c. Without a discovered card the number itself stands for its mana value.
                if let (Some(n), Some(source)) = (amount, ctx.source)
                    && self.uses_turn_fact(crate::interp::DISCOVERED)
                {
                    let n = crate::memory::ChoiceValue::Number(n);
                    let record = self.memories.get_mut_or_default(source);
                    record.set_choice(crate::interp::DISCOVERED, n);
                }
                crate::effects::execute_state_instruction(self, choices, ctx, i)?;
                if let Some(n) = amount {
                    self.detect_events(&[crate::triggers::TriggerEvent::new(vec![
                        fineprint_dsl::ability::EventKind::Discovered,
                    ])
                    .with_player(ctx.controller)
                    .with_field(
                        "amount",
                        crate::triggers::EventField::Value(
                            fineprint_dsl::ability::FilterValue::Int(n),
                        ),
                    )])?;
                }
            }
            Meld { objects } => self.meld_cards(choices, ctx, objects, false)?,
            CopySpellOrAbility { .. } | ChangeTargets { .. } => {
                self.stack_instruction(choices, ctx, i)?
            }
            CastFrom { .. } => {
                let there: std::collections::BTreeSet<_> =
                    self.play.stack.iter().map(|e| e.id).collect();
                self.stack_instruction(choices, ctx, i)?;
                // CR 601.2i, 608.2g. The spells that this instruction let a player cast.
                let cast: Vec<_> = (self.play.stack.iter())
                    .filter(|e| matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
                    .map(|e| e.id)
                    .filter(|id| !there.contains(id))
                    .collect();
                self.note_action_objects(CAST, &cast)?;
            }
            // CR 500.7, 608.2b, 614.10. Resolve symbols while the full
            // effect context (including legal targets) is still in scope.
            // The scheduler, replay log and existing numeric native wire
            // format each receive only a concrete player ID.
            NativeEffect(ast)
                if matches!(
                    ast.id.as_str(),
                    "native.turn.extra_turn"
                        | "native.turn.extra_step"
                        | "native.turn.skip"
                        | "native.turn.control_player"
                ) && ast
                    .params
                    .get("player")
                    .is_some_and(serde_json::Value::is_object) =>
            {
                let who = serde_json::from_value(ast.params["player"].clone()).map_err(broken)?;
                let mut bound = ast.clone();
                let registry = NativeRegistry::builtin();
                // Who gets control of the player, if it isn't the controller of the effect.
                if ast.id == "native.turn.control_player"
                    && let Some(raw) = ast.params.get("controller").filter(|v| v.is_object())
                {
                    let named = serde_json::from_value(raw.clone()).map_err(broken)?;
                    let named = effects::players_of(self, ctx, &named)?;
                    let Some(first) = named.first() else {
                        return Ok(());
                    };
                    bound
                        .params
                        .insert("controller".into(), serde_json::Value::from(first.get()));
                }
                for player in effects::players_of(self, ctx, &who)? {
                    bound
                        .params
                        .insert("player".into(), serde_json::Value::from(player.get()));
                    let report =
                        registry.invoke(self, &bound, ctx.controller, ctx.source, choices)?;
                    self.game.record_native(report.record);
                }
            }
            // CR 608.2h, 611.2c. Creatures that the effect names are fixed now, a described group
            // is tested as the attackers are declared.
            NativeEffect(ast)
                if ast.id == "native.turn.extra_phase"
                    && ast.params.contains_key(crate::native::ONLY_ATTACKERS) =>
            {
                use fineprint_dsl::expr::ObjectSelectorAST as Selector;
                let raw = &ast.params[crate::native::ONLY_ATTACKERS];
                let only: Selector = serde_json::from_value(raw.clone()).map_err(broken)?;
                let mut bound = ast.clone();
                let text = raw.to_string();
                let named = ["\"TARGET\"", "\"BOUND\"", "\"REMEMBERED\"", "\"LINKED\""];
                if !matches!(only, Selector::Filter(_)) || named.iter().any(|r| text.contains(r)) {
                    let ids: Vec<u64> = interp::select_objects(self, ctx, &only)
                        .map_err(broken)?
                        .items
                        .iter()
                        .map(|id| id.get())
                        .collect();
                    bound.params.insert(
                        crate::native::ONLY_ATTACKERS.into(),
                        serde_json::json!({ "ids": ids }),
                    );
                }
                let registry = NativeRegistry::builtin();
                let report = registry.invoke(self, &bound, ctx.controller, ctx.source, choices)?;
                self.game.record_native(report.record);
            }
            // CR 611.2c. The creatures that attack in the added combat are fixed now.
            NativeEffect(ast)
                if ast.id == "native.turn.extra_phase"
                    && ast.params.contains_key(crate::native::ATTACK_OTHERS) =>
            {
                let raw = ast.params[crate::native::ATTACK_OTHERS].clone();
                let these: fineprint_dsl::expr::ObjectSelectorAST =
                    serde_json::from_value(raw).map_err(broken)?;
                let ids: Vec<u64> = interp::select_objects(self, ctx, &these)
                    .map_err(broken)?
                    .items
                    .iter()
                    .map(|id| id.get())
                    .collect();
                let mut bound = ast.clone();
                bound.params.insert(
                    crate::native::ATTACK_OTHERS.into(),
                    serde_json::json!({ "ids": ids }),
                );
                let registry = NativeRegistry::builtin();
                let report = registry.invoke(self, &bound, ctx.controller, ctx.source, choices)?;
                self.game.record_native(report.record);
            }
            // CR 728.4, 728.5. Cards in exile stay there, then enter under the controller's control.
            NativeEffect(ast)
                if ast.id == crate::native::RESTART_GAME_ID && !ast.params.is_empty() =>
            {
                let raw = ast
                    .params
                    .get("keepInExile")
                    .filter(|_| ast.params.len() == 1);
                let raw = raw.ok_or_else(|| broken("a restart takes keepInExile alone"))?;
                let kept: fineprint_dsl::expr::ObjectSelectorAST =
                    serde_json::from_value(raw.clone()).map_err(broken)?;
                let ids = interp::select_objects(self, ctx, &kept)
                    .map_err(broken)?
                    .items;
                let exiled = |id: &ObjectId| {
                    self.zones
                        .object(*id)
                        .is_some_and(|o| o.zone == ZoneId::Exile)
                };
                self.play.hooks.restart_keeps = ids.into_iter().filter(exiled).collect();
                let mut plain = ast.clone();
                plain.params.clear();
                let registry = NativeRegistry::builtin();
                let report = registry.invoke(self, &plain, ctx.controller, ctx.source, choices)?;
                self.game.record_native(report.record);
                let ids = std::mem::take(&mut self.play.hooks.restart_keeps);
                if let Some(&first) = ids.first() {
                    let mut own = super::environment::context(ctx.controller, first);
                    let ids = ids.into_iter().map(interp::Referent::Object).collect();
                    own.bindings.insert("$kept".into(), ids);
                    let step = serde_json::json!({"op":"MOVE","toZone":"BATTLEFIELD",
                        "objects":{"ref":"BOUND","var":"$kept"},
                        "underControlOf":{"ref":"CONTROLLER"}});
                    let step = serde_json::from_value(step).map_err(broken)?;
                    self.instruction(choices, &own, &step)?;
                }
            }
            NativeEffect(ast) => {
                let report = crate::native::NativeRegistry::builtin().invoke(
                    self,
                    ast,
                    ctx.controller,
                    ctx.source,
                    choices,
                )?;
                self.game.record_native(report.record);
            }
            Draw { .. }
            | Mill { .. }
            | Discard { .. }
            | Move { .. }
            | SearchLibrary { .. }
            | Shuffle { .. }
            | Reveal { .. }
            | LookAt { .. }
            | PutOnTopOrBottom { .. }
            | ExileUntil { .. }
            | PlayPermissionGrant { .. } => {
                self.move_action(choices, ctx, i)?;
                if let Reveal {
                    objects,
                    choice: None,
                    to: None,
                } = i
                {
                    for object in interp::select_objects(self, ctx, objects)
                        .map_err(broken)?
                        .items
                    {
                        self.publish(Domain::CardRevealed { object });
                    }
                }
                if let LookAt { objects, player } = i {
                    let viewers = interp::resolve_players(self, ctx, player)
                        .map_err(broken)?
                        .items;
                    for id in interp::select_objects(self, ctx, objects)
                        .map_err(broken)?
                        .items
                    {
                        if let Some(zone) = self
                            .zones
                            .object(id)
                            .map(|o| crate::api::domain::zone(o.zone.kind()))
                        {
                            for &player in &viewers {
                                self.publish(Domain::LookedAtCards {
                                    player,
                                    objects: vec![id],
                                    zone,
                                });
                            }
                        }
                        if let Some(ZoneId::Library(owner)) = self.zones.object(id).map(|o| o.zone)
                            && let Some(index) = self.library(owner).iter().position(|&o| o == id)
                        {
                            for &viewer in &viewers {
                                self.play
                                    .knowledge
                                    .set_position_known(&self.zones, viewer, owner, index, id)
                                    .map_err(|e| failure(format!("look: {e:?}")))?;
                            }
                        }
                    }
                }
            }
            DealDamageGroup { .. }
            | DealDamage { .. }
            | Fight { .. }
            | Bite { .. }
            | GainLife { .. }
            | LoseLife { .. }
            | SetLife { .. }
            | RedirectDamage { .. }
            | ExchangeLife { .. }
            | Prevent { .. }
            | Regenerate { .. }
            | Destroy { .. }
            | Sacrifice { .. }
            | CounterSpell {
                remember_sources: None,
                ..
            } => effects::execute_damage_instruction(self, choices, ctx, i)?,
            // CR 608.2c, 701.6a. "Destroy that permanent": the source of what it countered.
            CounterSpell {
                remember_sources: Some(key),
                ..
            } => {
                let before = self.ability_sources();
                let stacked: Vec<_> = self.play.stack.iter().map(|e| e.id).collect();
                effects::execute_damage_instruction(self, choices, ctx, i)?;
                let sources = self.countered_sources(&before);
                // CR 608.2c. How many spells and abilities it countered. The other ones stay.
                let number = format!("{key}.count");
                if self.uses_turn_fact(&number) {
                    let gone = |id: &&ObjectId| self.play.stack.iter().all(|e| e.id != **id);
                    let n = stacked.iter().filter(gone).count() as i64;
                    effects::FlowHost::remember(
                        self,
                        ctx.source,
                        &number,
                        fineprint_dsl::effect::MemoryStore::Memory,
                        effects::Remembered::Value(n),
                    )
                    .map_err(Interrupt::Error)?;
                }
                effects::FlowHost::remember(
                    self,
                    ctx.source,
                    key,
                    fineprint_dsl::effect::MemoryStore::Memory,
                    effects::Remembered::Objects(sources),
                )
                .map_err(Interrupt::Error)?;
            }
            CreateEmblem {
                player,
                abilities,
                until_end_of_turn,
                linked_to_source,
            } => {
                let recipients = effects::players_of(self, ctx, player)?;
                let made = self.give_emblems(&recipients, abilities)?;
                if let Some(source) = ctx.source.filter(|_| *linked_to_source) {
                    for &id in &made {
                        self.memories.get_mut_or_default(id).set_choice(
                            super::tokens::EMBLEM_MAKER,
                            crate::memory::ChoiceValue::Object(source),
                        );
                    }
                }
                if *until_end_of_turn {
                    for id in made {
                        self.memories.get_mut_or_default(id).set_choice(
                            super::tokens::BRIEF_EMBLEM,
                            crate::memory::ChoiceValue::Number(1),
                        );
                    }
                }
            }
            CreatePredefinedToken { .. }
            | CreateCopyToken { .. }
            | Populate
            | Amass { .. }
            | Incubate { .. } => effects::execute_token_instruction(self, choices, ctx, i)?,
            CreateToken { token, .. } => {
                self.play.hooks.token_id = match token {
                    fineprint_dsl::effect::TokenSource::Def(id) => Some(id.clone()),
                    _ => None,
                };
                let result = effects::execute_token_instruction(self, choices, ctx, i);
                self.play.hooks.token_id = None;
                result?;
            }
            CreateContinuousEffect {
                effects: parts,
                duration,
                lock_affected_set,
            } => {
                let effects = self.action_parts(choices, ctx, parts, duration)?;
                if !effects.is_empty() {
                    effects::execute_continuous_instruction(
                        self,
                        choices,
                        ctx,
                        &CreateContinuousEffect {
                            effects,
                            duration: duration.clone(),
                            lock_affected_set: *lock_affected_set,
                        },
                    )?;
                }
            }
            CreateDelayedTrigger { .. } => {
                effects::execute_continuous_instruction(self, choices, ctx, i)?;
            }
            ReflexiveTrigger { .. } => {
                let outer = self.play.hooks.flow.performed.replace(Vec::new());
                let result = effects::execute_continuous_instruction(self, choices, ctx, i);
                let inner = std::mem::replace(&mut self.play.hooks.flow.performed, outer);
                result?;
                for (action, n) in inner.into_iter().flatten() {
                    self.play.hooks.flow.count_action(&action, n);
                }
            }
            // CR 608.2d. An option that can't be carried out isn't offered.
            May { body, .. }
                if matches!(body.as_slice(), [CastFrom { .. }])
                    && !self.nested_cast_offered(ctx, &body[0])? => {}
            If { .. }
            | LibraryUntil { .. }
            | RandomTrial { .. }
            | FollowDamage { .. }
            | FollowMove { .. }
            | ChooseFrom { .. }
            | ForEach { .. }
            | Repeat { .. }
            | RepeatWhile { .. }
            | May { .. }
            | Unless { .. }
            | ChooseMode { .. }
            | Vote { .. }
            | Remember { .. } => {
                let changed = self.replaced_scry(choices, ctx, i)?;
                let i = changed.as_ref().unwrap_or(i);
                effects::execute_flow_instruction(self, choices, ctx, i)?;
            }
            // CR 701.15. The designations go, whoever gave them.
            Goad {
                objects,
                ends: true,
            } => {
                let ids = interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items;
                let players = self.game.turn_order().to_vec();
                for id in ids {
                    if self.permanents.get(id).is_none() {
                        continue;
                    }
                    let names = players.iter().map(|p| format!("goadedBy:{}", p.get()));
                    for key in names.chain(["goadedBy".to_owned()]) {
                        self.permanents
                            .clear_designation(id, &key)
                            .map_err(|e| failure(format!("goad: {e:?}")))?;
                    }
                }
            }
            Goad { objects, .. } => {
                // CR 701.15: each goader is independent and repetition is redundant.
                for id in interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items
                {
                    // Only a creature can be goaded.
                    if self.permanents.get(id).is_some()
                        && self
                            .object(id)
                            .is_some_and(|v| v.characteristics.card_types.contains("Creature"))
                    {
                        self.permanents
                            .set_designation(
                                id,
                                &format!("goadedBy:{}", ctx.controller.get()),
                                crate::state::DesignationValue::Flag,
                            )
                            .map_err(|e| failure(format!("goad: {e:?}")))?;
                        self.play.hooks.flow.noted = true;
                    }
                }
            }
            Attach { objects, to } => {
                let select = |sel| {
                    interp::select_objects(self, ctx, sel)
                        .map(|s| {
                            s.items
                                .into_iter()
                                .filter(|id| self.permanents.get(*id).is_some())
                                .collect::<Vec<_>>()
                        })
                        .map_err(broken)
                };
                let attachments = select(objects)?;
                let destinations = interp::select_objects(self, ctx, to).map_err(broken)?.items;
                let chooser = matches!(to, fineprint_dsl::expr::ObjectSelectorAST::Filter(_))
                    .then_some(ctx.controller);
                self.attach_recipients(choices, ctx, &attachments, &destinations, false, chooser)?;
            }
            PutSticker { objects, kind } => self.place_sticker(choices, ctx, objects, *kind)?,
            BecomeBlocked { objects, by: None } => {
                let ids = interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items;
                self.make_blocked(&ids)?;
            }
            BecomeBlocked {
                objects,
                by: Some(by),
            } => {
                let attackers = interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items;
                let blockers = interp::select_objects(self, ctx, by).map_err(broken)?.items;
                for attacker in attackers {
                    self.put_blocking(&blockers, attacker)?;
                }
            }
            RemoveFromCombat { objects, unblocks } => {
                // CR 506.4. This changes participation only. Regeneration
                // additionally clears marked damage under CR 701.19a.
                for id in interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items
                {
                    if self.permanents.get(id).is_some() {
                        self.permanents
                            .remove_from_combat(id)
                            .map_err(|e| failure(format!("remove from combat: {e}")))?;
                        if *unblocks {
                            self.unblock_from(id)?;
                        }
                    }
                }
            }
            TapOrUntap { objects, action } => {
                let ids = interp::select_objects(self, ctx, objects)
                    .map_err(broken)?
                    .items;
                let batch = ids
                    .into_iter()
                    .filter(|id| {
                        self.permanents
                            .get(*id)
                            .is_some_and(|p| p.status().tapped == (*action == TapAction::Untap))
                    })
                    .map(|object| match action {
                        TapAction::Tap => GameEvent::Tap { object },
                        TapAction::Untap => GameEvent::Untap { object },
                    })
                    .collect();
                self.emit(choices, EventBatch::from_events(batch))?;
            }
            PutCounters { .. }
            | RemoveCounters { .. }
            | RemoveSelectedCounters { .. }
            | CopyCounters { .. }
            | MoveCounters { .. } => effects::execute_counter_instruction(self, choices, ctx, i)?,
            Proliferate { .. } => {
                let kind = fineprint_dsl::ability::EventKind::Proliferated;
                if self.action_instead(choices, kind, None, ctx.controller)? {
                    return self.check_action();
                }
                // CR 701.34. Choosing nothing still completes the action.
                let mark = self.events.log().len() as u64;
                effects::execute_counter_instruction(self, choices, ctx, i)?;
                self.note_proliferated(mark)?;
                self.detect_events(&[crate::triggers::TriggerEvent::new(vec![
                    fineprint_dsl::ability::EventKind::Proliferated,
                ])
                .with_player(ctx.controller)])?;
            }
        }
        self.expire_flow(None)?;
        self.return_exiled(choices)?;
        self.check_action()
    }
    // CR 400.7e. A delayed trigger on a zone change of a captured object can find the new
    // object in a public zone. Only a MOVE reads it: other instructions still refer to the
    // object as it last existed.
    pub(super) fn follow_captured(
        &self,
        ctx: &mut EvalContext,
        t: &crate::triggers::PendingTrigger,
    ) {
        use crate::triggers::{LookBackKind, look_back_kind};
        use fineprint_dsl::ability::{EventSubject, Trigger};
        if t.origin != crate::triggers::TriggerOrigin::Delayed {
            return;
        }
        let Some(Trigger::Event(matcher)) = t.snapshot.as_ref().map(|a| &a.trigger) else {
            return;
        };
        let Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Bound { var }))) =
            &matcher.subject
        else {
            return;
        };
        if !matches!(
            look_back_kind(matcher),
            Some(
                LookBackKind::LeavesBattlefield
                    | LookBackKind::LeavesGraveyard
                    | LookBackKind::Sacrificed
                    | LookBackKind::Countered
            )
        ) {
            return;
        }
        let Some(captured) = ctx.bindings.get(var) else {
            return;
        };
        let found = captured
            .iter()
            .map(|item| match item {
                interp::Referent::Object(id) if self.zones.object(*id).is_none() => {
                    let first = self.moved_before_effect(*id).unwrap_or(*id);
                    let now = self.moves_by_effect(first).0;
                    interp::Referent::Object(self.public_object(now).unwrap_or(*id))
                }
                other => *other,
            })
            .collect();
        ctx.bindings.insert(moved_key(var), found);
    }

    /// The zone changes since the effect being carried out began.
    pub(super) fn effect_moves(&self) -> impl Iterator<Item = crate::zones::Moved> {
        let log = self.events.log();
        let start = self.play.hooks.flow.effect_start.unwrap_or(log.len());
        log.batches_since(start as u64)
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m) if m.old != m.new => Some(m),
                _ => None,
            })
    }

    /// CR 400.7j. What `id` became through public zones since the effect being carried out began,
    /// and the last permanent that it was among those that the effect put onto the battlefield.
    pub(super) fn moves_by_effect(&self, id: ObjectId) -> (ObjectId, Option<ObjectId>) {
        let (mut now, mut permanent) = (id, None);
        for m in self.effect_moves() {
            if m.new == id && m.to == ZoneId::Battlefield {
                permanent = Some(id);
            }
            if m.old == now {
                if matches!(m.to.kind(), ZoneKind::Library | ZoneKind::Hand) {
                    break;
                }
                now = m.new;
                if m.to == ZoneId::Battlefield {
                    permanent = Some(now);
                }
            }
        }
        (now, permanent)
    }

    /// What `id` became when it moved before the effect being carried out began.
    pub(super) fn moved_before_effect(&self, id: ObjectId) -> Option<ObjectId> {
        let log = self.events.log();
        let start = self.play.hooks.flow.effect_start.unwrap_or(log.len());
        let since = log.batches_since(start as u64).len();
        let before = log.batches().iter().rev().skip(since);
        let mut moves = before.flat_map(|b| &b.events);
        moves.find_map(|e| match e.outcome {
            crate::events::Outcome::ZoneChange(m) if m.old == id && m.new != id => Some(m.new),
            _ => None,
        })
    }

    /// `id`, if it is in a public zone.
    pub(super) fn public_object(&self, id: ObjectId) -> Option<ObjectId> {
        let zone = self.zones.object(id)?.zone.kind();
        (!matches!(zone, ZoneKind::Library | ZoneKind::Hand)).then_some(id)
    }

    // The object `old` became in the public zone it moved to, unless that has moved again.
    pub(super) fn public_successor(&self, old: ObjectId) -> Option<ObjectId> {
        let batches = self.events.log().batches();
        let moved = batches
            .iter()
            .rev()
            .flat_map(|b| &b.events)
            .find_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m) if m.old == old && m.new != old => Some(m),
                _ => None,
            })?;
        (!matches!(moved.to.kind(), ZoneKind::Library | ZoneKind::Hand)
            && self.zones.object(moved.new).is_some())
        .then_some(moved.new)
    }

    pub(super) fn move_action(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        if let Instruction::SearchLibrary {
            attached_to: Some(_),
            ..
        }
        | Instruction::SearchLibrary {
            entry_counters: Some(_),
            ..
        }
        | Instruction::SearchLibrary {
            tapped: Some(true),
            to_zone: Zone::Battlefield,
            ..
        }
        | Instruction::SearchLibrary {
            remainder_tapped: Some(true),
            ..
        } = i
        {
            return self.enter_tapped(choices, ctx, i);
        }
        let Instruction::Move {
            objects,
            to_zone,
            tapped,
            transformed,
            ..
        } = i
        else {
            return self.zone_action(choices, ctx, i);
        };
        let mut local = ctx.clone();
        if let ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) = objects
            && let Some(found) = local.bindings.remove(&moved_key(var))
        {
            local.bindings.insert(var.clone(), found);
        }
        if matches!(objects, ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
            && let Some(found) = local.bindings.remove(&moved_key(SELF_VAR))
            && let [interp::Referent::Object(id)] = found.as_slice()
        {
            super::activated_keywords::follow_to(&mut local, *id);
        }
        if *transformed == Some(true) {
            return self.enter_transformed(choices, &local, i);
        }
        if *to_zone != Zone::Battlefield {
            return self.zone_action(choices, &local, i);
        }
        let mut step = i.clone();
        let Instruction::Move {
            attached_to,
            entry_counters,
            attacking,
            tapped: step_tapped,
            face_down_as,
            enter_as,
            ..
        } = &mut step
        else {
            return Err(broken("expected move"));
        };
        if *tapped != Some(true)
            && entry_counters.is_none()
            && !attacking.as_ref().is_some_and(EnterAttacking::attacks)
            && face_down_as.is_none()
            && enter_as.is_none()
            && attached_to.is_none()
        {
            return self.zone_action(choices, &local, i);
        }
        // CR 608.2h. The amounts and initial object identities are fixed
        // before any of the recipients moves or a replacement can intervene.
        let counters = self.entry_amounts(&local, entry_counters.take())?;
        let requested = self.entry_hosts(&local, attached_to.take())?;
        let listed = face_down_as.take().map(|listed| listed.profile());
        let (mut flipped, mut creature_counters) = (false, vec![]);
        let becomes = match enter_as.take() {
            Some(new) => {
                flipped = new.flipped;
                let counters = new.counters_if_creature.clone();
                creature_counters = self.entry_amounts(&local, Some(counters))?;
                self.entry_changes(&local, &new)?
            }
            None => vec![],
        };
        let attacking = match attacking.take() {
            None | Some(EnterAttacking::Any(false)) => None,
            Some(EnterAttacking::Any(true)) => Some(None),
            // CR 508.4a. Without a player to attack, it enters without attacking.
            Some(EnterAttacking::Player(who)) => {
                let players = fineprint_dsl::expr::PlayerSelectorAST::Ref(who);
                let found = interp::resolve_players(self, &local, &players).map_err(broken)?;
                found.items.first().map(|&p| Some(p))
            }
        };
        let tapped = step_tapped.take() == Some(true);
        let origins: std::collections::BTreeSet<_> = interp::select_objects(self, &local, objects)
            .map_err(broken)?
            .items
            .into_iter()
            .collect();
        if origins.is_empty() {
            return Ok(());
        }
        let before = self.clone();
        let mark = self.events.log().len();
        self.assemble_entry(&before, |w| {
            let seed = MoveEntry {
                attached_to: requested.clone(),
                origins: origins.clone(),
                counters: counters.clone(),
                tapped,
                becomes: becomes.clone(),
                flipped,
                creature_counters: creature_counters.clone(),
            };
            let previous = w.play.hooks.entering.replace(seed);
            let moved = w.zone_action(choices, &local, &step);
            w.play.hooks.entering = previous;
            moved?;
            let entered: Vec<_> = w
                .events
                .log()
                .batches_since(mark as u64)
                .iter()
                .flat_map(|b| &b.events)
                .filter_map(|e| match e.outcome {
                    crate::events::Outcome::ZoneChange(m)
                        if origins.contains(&m.old)
                            && m.to == ZoneId::Battlefield
                            && m.from != m.to
                            && w.permanents.get(m.new).is_some() =>
                    {
                        Some(m.new)
                    }
                    _ => None,
                })
                .collect();
            // Face-down cards skip ordinary as-enters replacements. Their
            // explicit entry modifiers still belong to the move itself.
            for &id in &entered {
                if w.zones.object(id).is_some_and(|record| record.face_down) {
                    if let Some(profile) = &listed {
                        crate::effects::StateHost::set_face_down_profile(w, id, profile)
                            .map_err(Interrupt::Error)?;
                    }
                    if tapped {
                        w.permanents
                            .set_tapped(id, true)
                            .map_err(|e| failure(format!("{e:?}")))?;
                    }
                    for (kind, amount) in &counters {
                        w.emit(
                            choices,
                            EventBatch::from_events(vec![GameEvent::AddCounters {
                                target: crate::events::CounterTarget::Object(id),
                                kind: kind.clone(),
                                amount: *amount,
                            }]),
                        )?;
                    }
                }
            }
            if let Some(player) = attacking {
                w.put_attacking(choices, &entered, player)?;
            }
            Ok(())
        })?;
        self.place_entry_lore(choices)
    }

    // The counters of each kind with which a card enters.
    pub(super) fn entry_amounts(
        &self,
        ctx: &EvalContext,
        counters: Option<BTreeMap<String, fineprint_dsl::expr::ValueExpressionAST>>,
    ) -> Result<Vec<(String, i64)>, Interrupt> {
        let mut amounts = Vec::new();
        for (kind, amount) in counters.into_iter().flatten() {
            let amount = interp::eval_value(self, ctx, &amount).map_err(broken)?;
            if amount > 0 {
                amounts.push((kind, amount));
            }
        }
        Ok(amounts)
    }

    // CR 303.4, 303.4b. The permanent or player to which a card enters attached.
    fn entry_hosts(
        &self,
        ctx: &EvalContext,
        selector: Option<ObjectSelectorAST>,
    ) -> Result<Option<Vec<crate::permanent::AttachTarget>>, Interrupt> {
        use crate::permanent::AttachTarget;
        let host = |referent| match referent {
            interp::Referent::Object(id) => AttachTarget::Permanent(id),
            interp::Referent::Player(p) => AttachTarget::Player(p),
        };
        Ok(match selector {
            None => None,
            Some(ObjectSelectorAST::Ref(reference)) => Some(
                interp::resolve_reference(self, ctx, &reference)
                    .map_err(broken)?
                    .items
                    .into_iter()
                    .map(host)
                    .collect(),
            ),
            Some(selector) => Some(
                interp::select_objects(self, ctx, &selector)
                    .map_err(broken)?
                    .items
                    .into_iter()
                    .map(AttachTarget::Permanent)
                    .collect(),
            ),
        })
    }

    // CR 614.12. Keep the seed scoped to the original identities and
    // restore the outer move even on an interrupted nested choice.
    pub(super) fn with_tapped_entries<R>(
        &mut self,
        origins: std::collections::BTreeSet<ObjectId>,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self.play.hooks.entering.replace(MoveEntry {
            origins,
            attached_to: None,
            counters: vec![],
            tapped: true,
            becomes: vec![],
            flipped: false,
            creature_counters: vec![],
        });
        let result = run(self);
        self.play.hooks.entering = previous;
        result
    }

    /// The changes that `new` stands for, in the order in which they get their timestamps.
    fn entry_changes(
        &mut self,
        ctx: &EvalContext,
        new: &fineprint_dsl::effect::EnterAs,
    ) -> Result<
        Vec<(
            fineprint_dsl::ability::Layer,
            crate::layers::LayerModification,
        )>,
        Interrupt,
    > {
        use crate::layers::LayerModification as M;
        use fineprint_dsl::ability::Layer;
        let mut out = vec![];
        if !new.card_types.is_empty() {
            out.push((
                Layer::L4,
                M::SetTypes {
                    supertypes: None,
                    card_types: Some(new.card_types.iter().cloned().collect()),
                    subtypes: Some(new.subtypes.iter().cloned().collect()),
                },
            ));
        }
        if new.lose_other_abilities {
            out.push((Layer::L6, M::RemoveAllAbilities));
        }
        for ability in &new.abilities {
            let given = self.given_ability(ctx, ability)?;
            out.push((Layer::L6, given));
        }
        Ok(out)
    }

    /// What gives an object `ability` (CR 613.1f), as ADD_ABILITY would.
    pub(super) fn given_ability(
        &self,
        ctx: &EvalContext,
        ability: &fineprint_dsl::ability::AbilityAST,
    ) -> Result<crate::layers::LayerModification, Interrupt> {
        let mut m = fineprint_dsl::ability::Modification::new("ADD_ABILITY");
        let json = serde_json::to_value(ability).map_err(broken)?;
        m.params.insert("ability".into(), json);
        crate::effects::ContinuousHost::compile_modification(
            self,
            fineprint_dsl::ability::Layer::L6,
            &m,
            ctx,
        )
        .map_err(Interrupt::Error)
    }

    fn enter_tapped(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        local: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let mut step = i.clone();
        let mut all_tapped = false;
        if let Instruction::Move { tapped, .. } | Instruction::SearchLibrary { tapped, .. } =
            &mut step
        {
            all_tapped = tapped.take() == Some(true);
        }
        let mut counters = Vec::new();
        let mut attached_to = None;
        let mut origins: std::collections::BTreeSet<_> = self
            .game
            .turn_order()
            .iter()
            .flat_map(|&player| self.zones.contents(ZoneId::Library(player)))
            .collect();
        if let Instruction::SearchLibrary {
            attached_to: host,
            entry_counters,
            include_graveyard,
            include_hand,
            ..
        } = &mut step
        {
            // CR 608.2h. The amounts and the host are fixed before the search.
            counters = self.entry_amounts(local, entry_counters.take())?;
            attached_to = self.entry_hosts(local, host.take())?;
            for &player in self.game.turn_order() {
                if *include_graveyard == Some(true) {
                    origins.extend(self.zones.contents(ZoneId::Graveyard(player)));
                }
                if *include_hand == Some(true) {
                    origins.extend(self.zones.contents(ZoneId::Hand(player)));
                }
            }
        }
        // Only the rest goes to the battlefield: a split has two different zones.
        if let Instruction::SearchLibrary {
            remainder_tapped, ..
        } = &mut step
        {
            all_tapped |= remainder_tapped.take() == Some(true);
        }
        // CR 603.2e, 614.12. The permanents enter tapped. They do not become tapped, so the
        // status is set before the entry is observed, without a Tap event.
        let before = self.clone();
        let mark = self.events.log().len();
        self.assemble_entry(&before, |w| {
            let previous = w.play.hooks.entering.replace(MoveEntry {
                origins: origins.clone(),
                attached_to: attached_to.clone(),
                counters: counters.clone(),
                tapped: all_tapped,
                becomes: vec![],
                flipped: false,
                creature_counters: vec![],
            });
            let result = w.zone_action(choices, local, &step);
            w.play.hooks.entering = previous;
            result?;
            let entered: Vec<_> = w
                .events
                .log()
                .batches_since(mark as u64)
                .iter()
                .flat_map(|b| &b.events)
                .filter_map(|e| match e.outcome {
                    crate::events::Outcome::ZoneChange(m)
                        if m.to == ZoneId::Battlefield && m.from != m.to =>
                    {
                        Some(m.new)
                    }
                    _ => None,
                })
                .collect();
            for id in entered {
                if all_tapped
                    && w.permanents.get(id).is_some()
                    && w.zones.object(id).is_some_and(|o| o.face_down)
                {
                    w.permanents
                        .set_tapped(id, true)
                        .map_err(|e| failure(format!("{e:?}")))?;
                }
            }
            Ok(())
        })?;
        self.place_entry_lore(choices)
    }
    // CR 701.3a-b. The executor maintains both sides of the attachment,
    // reattachment timestamps and detach records when either object leaves.

    // CR 702.35a, 702.34a, 702.180a. Register transient, object-specific
    // replacements for this batch, so the bus orders competing destinations.
    fn cost_replacements(
        &mut self,
        registry: &mut ReplacementRegistry,
        batch: &EventBatch,
    ) -> Result<Vec<(EffectId, ObjectId, bool)>, Interrupt> {
        use crate::replacement::{
            Action, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        let mut ids = vec![];
        for instance in batch.events() {
            let GameEvent::ZoneChange { object, cause, .. } = instance.event() else {
                continue;
            };
            let Some(record) = self.zones.object(*object).copied() else {
                continue;
            };
            // CR 614.1a. A permission can send the spell to the bottom of the library instead.
            let to_bottom = record.zone == ZoneId::Stack
                && self.memories.get(*object).is_some_and(|m| {
                    m.choice(super::play::GRAVE_TO_BOTTOM)
                        == Some(&crate::memory::ChoiceValue::Number(1))
                });
            let zone = record.zone;
            let madness = matches!(zone, ZoneId::Hand(_))
                && *cause == ZoneChangeCause::Discard
                && (self
                    .face(*object)
                    .is_some_and(|f| super::play::keyword(f, "MADNESS"))
                    || !self.granted_keywords(*object, &["MADNESS"]).is_empty());
            let leaves = record.zone == ZoneId::Stack
                && self
                    .memories
                    .get(*object)
                    .and_then(|m| m.spell_history())
                    .is_some_and(|h| {
                        ["flashback", "harmonize", "jump_start", "beam_me_up"]
                            .iter()
                            .any(|k| crate::keywords::was_cast_with(h, k))
                    });
            let grave_only =
                record.zone == ZoneId::Stack && self.play.stack_grave_exile.contains(object);
            if to_bottom
                || (record.zone == ZoneId::Stack && self.play.stack_grave_library.contains(object))
            {
                let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
                matcher.affected_object = Some(*object);
                matcher.from = Some(ZoneKind::Stack);
                matcher.to = Some(ZoneKind::Graveyard);
                let id = self.next_effect_id();
                let instead = Action::Modify(Modification::ToLibraryBottom);
                registry
                    .add(ReplacementEffect::new(id, matcher, instead).with_source(*object))
                    .map_err(|e| failure(e.to_string()))?;
                ids.push((id, *object, false));
            }
            if !madness && !leaves && !grave_only {
                continue;
            }
            let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
            matcher.affected_object = Some(*object);
            matcher.from = Some(zone.kind());
            if madness {
                matcher.cause = Some(ZoneChangeCause::Discard)
            } else if grave_only && !leaves {
                // CR 616.1. Reevaluate the destination as other replacements
                // apply. Casting a spell this way does not prevent a bounce.
                matcher.to = Some(ZoneKind::Graveyard);
            }
            let id = self.next_effect_id();
            registry
                .add(
                    ReplacementEffect::new(
                        id,
                        matcher,
                        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
                    )
                    .with_source(*object),
                )
                .map_err(|e| failure(e.to_string()))?;
            ids.push((id, *object, madness));
        }
        Ok(ids)
    }
    // CR 301.5c, 303.4d. A doubled token instruction still moves
    // each attachment at most once. Select all recipients before
    // dispatching the batch of attachment events.
    pub(super) fn attach_recipients(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        attachments: &[ObjectId],
        destinations: &[ObjectId],
        optional: bool,
        chooser: Option<PlayerId>,
    ) -> Result<(), Interrupt> {
        let mut events = Vec::new();
        for &attachment in attachments {
            let Some(view) = self.object(attachment) else {
                continue;
            };
            let Some(controller) = view.controller else {
                continue;
            };
            if self.permanents.get(attachment).is_none() {
                continue;
            }
            let candidates: Vec<_> = destinations
                .iter()
                .copied()
                .filter(|target| self.attachable_to(attachment, *target))
                .collect();
            if candidates.is_empty()
                || optional && !effects::ask_yes_no(choices, ctx, ctx.controller, "CR 608.2d")?
            {
                continue;
            }
            let cr = if chooser.is_some() {
                "CR 608.2d"
            } else if view.characteristics.subtypes.contains("Aura") {
                "CR 303.4d"
            } else {
                "CR 301.5c"
            };
            let recipients = effects::choose_objects(
                self,
                choices,
                ctx,
                effects::ObjectChoice {
                    spec: None,
                    default_chooser: chooser.unwrap_or(controller),
                    candidates,
                    min: 1,
                    max: 1,
                    cr,
                },
            )?;
            // CR 701.3b. The current recipient may be chosen. Staying
            // attached gives neither a new event nor a new timestamp.
            if let [target] = recipients.as_slice()
                && self.permanents.attached_to(attachment) != Some(self.object_host(*target))
            {
                events.push(GameEvent::Attach {
                    attachment,
                    target: self.object_host(*target),
                });
            }
        }
        if !events.is_empty() {
            self.emit(choices, EventBatch::from_events(events))?;
        }
        Ok(())
    }
    pub(super) fn legal_attachment(&self, id: ObjectId, target: ObjectId) -> bool {
        self.permanents.attached_to(id) != Some(self.object_host(target))
            && self.attachable_to(id, target)
    }
    pub(super) fn attachable_to(&self, id: ObjectId, target: ObjectId) -> bool {
        let host = self.object_host(target);
        if id == target {
            return false;
        }
        let (Some(source), Some(dest)) = (self.object(id), self.object(target)) else {
            return false;
        };
        let s = &source.characteristics;
        let types = &dest.characteristics.card_types;
        if !self.attachment_rules_allow(id, host) {
            return false;
        }
        if s.card_types.contains("Creature") && !self.can_reconfigure(id)
            || s.card_types.contains("Battle")
        {
            return false;
        }
        if s.subtypes.contains("Aura") {
            return self.sba_env.aura_can_enchant(id, host);
        }
        if !matches!(host, AttachTarget::Permanent(_)) {
            return false;
        }
        let equip_luminary = types.contains("Luminary")
            && self.play.hooks.current.as_ref().is_some_and(|ctx| {
                ctx.source == Some(id)
                    && ctx.chosen.contains_key("equipLuminary")
                    && dest.controller == Some(ctx.controller)
            });
        ((s.subtypes.contains("Equipment") && (types.contains("Creature") || equip_luminary))
            || (s.subtypes.contains("Fortification") && types.contains("Land")))
            && self.sba_env.equipment_can_attach(id, host)
    }

    // CR 702.5c, 702.16c-d. Re-evaluate each restriction on attachment
    // and again before the ordinary type-based attachment checks in SBAs.
    pub(super) fn attachment_rules_allow(&self, id: ObjectId, host: AttachTarget) -> bool {
        // CR 801.8, 801.9. Recheck attachments when the ring changes.
        if let Some(source) = self.live_controller(id) {
            let target = match host {
                AttachTarget::Player(p) => Some(p),
                AttachTarget::Permanent(o) => self.live_controller(o),
                AttachTarget::Card(o) => self.zones.object(o).map(|card| card.owner),
            };
            if target.is_some_and(|p| !self.influence(source, p)) {
                return false;
            }
        }
        let Ok(rules) = self.live_rules() else {
            return false;
        };
        // REQ-DSL-013. `players` names the controllers whose attachments the rule restricts.
        let holder = self
            .live_controller(id)
            .or_else(|| self.zones.object(id)?.rules_controller());
        let named = |r: &crate::layers::RuleEntry, player| {
            r.modification.params.get("player").is_some_and(|v| {
                v.as_bool() == Some(true)
                    || serde_json::from_value(v.clone()).is_ok_and(|s| {
                        crate::layers::PostLayerEnvironment::matches_player(
                            self,
                            &s,
                            r.controller,
                            r.source,
                            player,
                        )
                    })
            })
        };
        rules
            .entries(fineprint_dsl::ability::RuleKind::SbaRule)
            .iter()
            .filter(|r| holder.is_none_or(|p| r.applies_to(p)))
            .all(|r| {
                let params = &r.modification.params;
                match params.get("rule").and_then(serde_json::Value::as_str) {
                    Some("PROTECTION") => {
                        let target = match host {
                            AttachTarget::Permanent(target) => target,
                            // CR 702.16c. A player's protection from everything.
                            AttachTarget::Player(player) => {
                                return !named(r, player)
                                    || params.contains_key("attachments")
                                        && !self.combat_selects(r, "attachments", id);
                            }
                            AttachTarget::Card(_) => return true,
                        };
                        !self.combat_selects(r, "host", target)
                            // CR 702.16n. What is attached to it already may stay.
                            || self.permanents.attached_to(id) == Some(host)
                                && self.combat_selects(r, "keepAttached", id)
                            || params.contains_key("attachments")
                                && !self.combat_selects(r, "attachments", id)
                    }
                    Some("ENCHANT") if self.combat_selects(r, "attachment", id) => match host {
                        AttachTarget::Permanent(target) | AttachTarget::Card(target) => {
                            self.combat_selects(r, "object", target)
                        }
                        AttachTarget::Player(player) => named(r, player),
                    },
                    _ => true,
                }
            })
    }

    pub(super) fn hook(&self, d: &DurationAST) -> Result<ExpiryHook, ChoiceError> {
        let ctx = self
            .play
            .hooks
            .current
            .as_ref()
            .ok_or_else(|| ChoiceError::Procedure("missing instruction context".into()))?;
        // Only the continuous effects are looked through when an event happens.
        if matches!(d, DurationAST::UntilEvent { .. }) {
            let why = "UNTIL_EVENT is a duration of continuous effects";
            return Err(crate::choice::DefinitionError::new(why).into());
        }
        effects::expiry_hook(self, ctx, d).map_err(super::flow::unasked)
    }
    pub(super) fn fire_hooks(&mut self, event: TurnEvent) -> Result<(), Interrupt> {
        self.play.hooks.flow.delayed.expire_at(&event);
        if let TurnEvent::TurnBegins { player, .. } = &event {
            for id in self.permanents.ids() {
                let _ = self
                    .permanents
                    .clear_designation(id, &format!("goadedBy:{}", player.get()));
            }
        }
        self.expire_flow(Some(&event))?;
        // CR 506.4. The damage of a step comes before the next state-based actions.
        self.leave_combat_by_type()?;
        let absent = match event {
            TurnEvent::TurnBegins { player, .. } if self.has_lost(player) => Some(player),
            _ => None,
        };
        let expired = |h: &ExpiryHook| {
            effects::hook_expires(h, &event)
                || matches!(h,ExpiryHook::BeginningOfStep{player,..}
                    | ExpiryHook::BeginningOfLaterStep{player,..}
                    | ExpiryHook::CleanupOfNextTurnOf{player,..} if Some(*player)==absent)
        };
        self.expire_grants_and_shields(expired);
        let (at, due) = (self.play.cursor, &mut self.play.hooks.due);
        self.play.hooks.returns.retain(|(ret, h)| {
            if expired(h) {
                due.push((at, *ret));
                false
            } else {
                true
            }
        });
        // CR 610.3, 702.26. What was phased out until the source leaves phases in at once.
        if let TurnEvent::LeftBattlefield(source) = event {
            self.phase_in_freed(source)?;
        }
        Ok(())
    }
    pub(super) fn expire_grants_and_shields(&mut self, expired: impl Fn(&ExpiryHook) -> bool) {
        self.play.hooks.grants.retain(|(_, h)| !expired(h));
        self.play.hooks.open_zones.retain(|(_, h)| !expired(h));
        self.play.hooks.shields.retain(|(id, h)| {
            if expired(h) {
                self.replacements.remove(*id);
                false
            } else {
                true
            }
        });
    }
    // CR 610.3, 610.3c-d. The due returns of each event are one batch through
    // the ordinary proposal path, so replacements, printed counters and Aura
    // hosts apply (CR 614.12, 303.4f). No effect is resolving them: scope
    // checks must not use the instruction that ended the duration.
    pub(super) fn return_exiled(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        // An unfinished entry is observed first; its caller comes back here.
        if self.play.hooks.assembling_entry {
            return Ok(());
        }
        while let Some(&(at, _)) = self.play.hooks.due.first() {
            if self.game_over.is_some() {
                break;
            }
            let mut events = Vec::new();
            let zones = &self.zones;
            self.play.hooks.due.retain(|(event, ret)| {
                if *event != at {
                    return true;
                }
                if zones
                    .object(ret.object)
                    .is_some_and(|o| o.zone == ZoneId::Exile)
                {
                    events.push(GameEvent::ZoneChange {
                        object: ret.object,
                        request: MoveRequest::new(ret.return_to),
                        cause: ZoneChangeCause::Other,
                    });
                }
                false
            });
            if events.is_empty() {
                continue;
            }
            let outer = self.play.hooks.current.take();
            let result = self.emit(choices, EventBatch::from_events(events));
            self.play.hooks.current = outer;
            result?;
        }
        Ok(())
    }
    // Turn boundaries and departures carry no choice context. A return that
    // needs a decision waits for the next step that can ask for one.
    pub(super) fn return_exiled_unprompted(&mut self) -> Result<(), Interrupt> {
        if self.play.hooks.due.is_empty() {
            return Ok(());
        }
        let mut next = self.clone();
        match next.return_exiled(&mut ChoiceContext::interactive()) {
            Ok(()) => *self = next,
            Err(Interrupt::Pending(_)) => (),
            Err(e) => return Err(e),
        }
        Ok(())
    }
    // CR 701.43a. The exertions of a player end with that player's untap step, also when nothing
    // untapped in it (docs/DECISIONS.md "#46 FP-045 — Untap call without a choice").
    fn end_untap_restrictions(&mut self) -> Result<(), Interrupt> {
        let Some(active) = self.active_player() else {
            return Ok(());
        };
        let team: Vec<_> = crate::format::paired::members(&self.game, active).collect();
        for player in team {
            // Nothing untapped in this step, so nothing has returned these yet.
            for id in self.untap_returns(player) {
                self.move_card(id, ZoneKind::Hand, None, ZoneChangeCause::Other)?;
            }
            self.clear_untap_restrictions(player)?;
        }
        Ok(())
    }
    pub(super) fn clear_untap_restrictions(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        let exerted = format!("exertedBy:{}", player.get());
        let skipped = format!("skipUntap:{}", player.get());
        for id in self.permanents.ids() {
            for label in [exerted.as_str(), skipped.as_str(), "skipUntap"] {
                if self
                    .permanents
                    .get(id)
                    .is_some_and(|p| p.designation(label).is_some())
                    && (label != "skipUntap" || self.live_controller(id) == Some(player))
                {
                    use crate::state::DesignationValue as Mark;
                    let left = self.permanents.get(id).and_then(|p| p.designation(label));
                    if let Some(Mark::Int(n @ 2..)) = left {
                        let mark = if *n == 2 {
                            Mark::Flag
                        } else {
                            Mark::Int(n - 1)
                        };
                        self.permanents
                            .set_designation(id, label, mark)
                            .map_err(|e| failure(format!("{e:?}")))?;
                        continue;
                    }
                    self.permanents
                        .clear_designation(id, label)
                        .map_err(|e| failure(format!("{e:?}")))?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn expire(&mut self, at: ExpiryPoint) -> Result<(), Interrupt> {
        if self.game_over.is_some() {
            return Ok(());
        }
        let step = match at {
            ExpiryPoint::BeginPhase(Phase::PrecombatMain) => StepId::PrecombatMain,
            ExpiryPoint::BeginPhase(Phase::PostcombatMain) => StepId::PostcombatMain,
            ExpiryPoint::BeginStep(step) => match step {
                Step::Untap => StepId::Untap,
                Step::Upkeep => StepId::Upkeep,
                Step::Draw => StepId::Draw,
                Step::BeginningOfCombat => StepId::BeginningOfCombat,
                Step::DeclareAttackers => StepId::DeclareAttackers,
                Step::DeclareBlockers => StepId::DeclareBlockers,
                Step::FirstStrikeDamage => StepId::FirstStrikeDamage,
                Step::CombatDamage => StepId::CombatDamage,
                Step::EndOfCombat => StepId::EndOfCombat,
                Step::End => StepId::End,
                Step::Cleanup => StepId::Cleanup,
            },
            ExpiryPoint::EndPhase(Phase::Combat) => {
                self.finish_combat();
                // CR 500.5a, 725.2. The phase can end without its end of combat step.
                for pool in self.play.pools.values_mut() {
                    for mut unit in pool.empty() {
                        unit.riders.retain(|r| r.id != "keep_until_end_of_combat");
                        pool.add(unit);
                    }
                }
                self.fire_hooks(TurnEvent::CombatPhaseEnds)?;
                let active = self.game.turn().active_player();
                let active = active.map_or_else(Vec::new, |p| {
                    crate::format::paired::members(&self.game, p).collect()
                });
                self.fire_hooks(TurnEvent::PlayerCombatEnds {
                    active,
                    turn: self.game.turn().turn_number(),
                })?;
                return self.return_exiled_unprompted();
            }
            ExpiryPoint::EndStep(Step::Untap) => return self.end_untap_restrictions(),
            _ => return Ok(()),
        };
        if let Some(active_player) = self.active_player() {
            let turn = self.game.turn().turn_number();
            // CR 805.4. It is the step of every member of the team.
            for active_player in crate::format::paired::members(&self.game, active_player) {
                self.fire_hooks(TurnEvent::StepBegins {
                    step,
                    active_player,
                })?;
                self.fire_hooks(TurnEvent::TurnStepBegins {
                    step,
                    active_player,
                    turn,
                })?;
            }
            self.return_exiled_unprompted()?;
            self.phase_triggers(step);
        } else if self.game.turn().active_player().is_some() {
            // CR 800.4j. The turn of a player who left goes on without an active player.
            self.phase_triggers(step);
        }
        self.check_action()
    }
}
impl World {
    pub(super) fn emit_batch(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
        exchanged: Option<(CardId, AttachTarget)>,
    ) -> Result<BusReport, Interrupt> {
        self.emit_fixed_batch(choices, batch, &exchanged.into_iter().collect())
    }

    pub(super) fn emit_fixed_batch(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
        fixed: &BTreeMap<CardId, AttachTarget>,
    ) -> Result<BusReport, Interrupt> {
        self.emit_proposal(choices, batch, fixed, false, &Default::default())
    }

    pub(super) fn emit_proposal(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
        fixed: &BTreeMap<CardId, AttachTarget>,
        unpreventable: bool,
        tokens_enter: &crate::effects::TokenEntry,
    ) -> Result<BusReport, Interrupt> {
        // The replacement pass consumes this marker before performing
        // nested actions. Keep it only for the outer batch observer.
        self.unmask(
            choices,
            self.masked_in(batch.events().iter().map(|e| e.event())),
        )?;
        let discard_by = self.play.hooks.discard_actor;
        let ceiling = self.replacements.counter_ceiling.take();
        // Nested proposals (e.g. milling for dredge) have already been
        // executed and observed when the rewritten batch is ready.
        let mut entries = Vec::new();
        let mut refused = BTreeMap::new();
        let mut shuffles = Vec::new();
        let batch = self.without_banned_entries(batch)?;
        let batch = self.apply_live_replacements(
            choices,
            batch,
            &mut entries,
            &mut refused,
            &mut shuffles,
        )?;
        let mut inherited = fixed.clone();
        let batch = self.multiply_tokens(choices, batch, &mut inherited)?;
        let batch = self.without_exiled_tokens(batch)?;
        let batch = self.token_entry_prices(choices, batch)?;
        let fixed = &inherited;
        let mut attachments = Vec::new();
        let batch = self.choose_aura_hosts(choices, batch, &mut attachments, fixed)?;
        let mut before = self.clone();
        before.play.hooks.discard_actor = discard_by;
        let mut registry = self.replacements.clone();
        // CR 615.12. Apply the instruction flag only to the submitted
        // damage. The live registry never stores a persistent exception.
        registry.initial_unpreventable = unpreventable;
        registry.counter_ceiling = ceiling;
        registry.command_choices = self.command_choices();
        registry.declined_returns = refused;
        let cost_effects = self.cost_replacements(&mut registry, &batch)?;
        self.recheck_chosen_sources(&mut registry);
        self.prepare_live_prevention(&batch, &mut registry)?;
        let mut protection = self.protection_effects(&batch, &mut registry)?;
        protection.extend(self.life_effects(&batch, &mut registry)?);
        let destroys = batch.events().iter().any(|e| {
            matches!(
                e.event(),
                GameEvent::ZoneChange {
                    cause: ZoneChangeCause::Destroy,
                    ..
                }
            )
        });
        let destruction = if destroys {
            self.destruction_effects(&mut registry)?
        } else {
            vec![]
        };
        let report = self
            .with_context(|ctx| {
                process_batch_leaving_out(ctx, &mut registry, &batch, false, choices, None)
            })
            .map_err(|e| match e {
                BusInterrupt::Error(e)
                    if e.work_limit().is_none() && !matches!(e, BusError::Choice(_)) =>
                {
                    failure(format!("replacement: {e}"))
                }
                e => e.into(),
            })?;
        for limit in &report.left_out {
            self.report_limit(limit);
        }
        let new = report
            .executed
            .iter()
            .flat_map(|b| &b.events)
            .filter(|e| matches!(e.outcome, crate::events::Outcome::TokenCreated { .. }))
            .count();
        // Only an instruction can be left out; outside one the limit of the batch is enough.
        if self.play.hooks.current.is_some()
            && let Err(e) = self.check_objects(new)
        {
            *self = before;
            return Err(e);
        }
        self.count_objects(new);
        self.clear_returned_leaders(choices, &report.executed)?;
        registry.command_choices.clear();
        registry.declined_returns.clear();
        if !self.play.command.leaders.is_empty() {
            for event in batch.events() {
                if let GameEvent::ZoneChange { object, .. } = event.event()
                    && let Ok(p) = self.permanents.get_mut(*object)
                {
                    p.command_returns.clear();
                }
            }
        }
        for (id, old, madness) in cost_effects {
            registry.remove(id);
            if madness
                && report.applications.contains(&id)
                && let Some(record) = before.zones.object(old)
                && let Some(new) = self.zones.object_of_card(record.card)
                && self
                    .zones
                    .object(new)
                    .is_some_and(|r| r.zone == ZoneId::Exile)
            {
                // CR 400.7k, 702.35a. A given madness is used from exile by the same card.
                let given = before.granted_keywords(old, &["MADNESS"]);
                self.keep_granted_abilities(new, record.owner, given)?;
                self.madness_trigger(new, record.owner)?;
            }
        }
        let spent = self.use_damage_rules(&mut registry, &report.applications)?;
        for id in protection {
            registry.remove(id);
        }
        let mut regenerated = std::collections::BTreeSet::new();
        let mut instead = vec![];
        for (id, saved) in destruction {
            registry.remove(id);
            if report.applications.contains(&id) {
                for object in saved.healed {
                    self.events.markers_mut().heal(object);
                }
                regenerated.extend(saved.regenerated);
                instead.extend(saved.instead);
            }
        }
        for (id, group) in &registry.live_prevention {
            registry.damage_targets.remove(id);
            registry.redirects.remove(id);
            if group.source.is_some() {
                registry.damage_sources.remove(id);
            }
        }
        let rewards = std::mem::take(&mut registry.damage_results);
        let consequences = std::mem::take(&mut registry.consequences);
        let handled = std::mem::take(&mut registry.handled);
        registry.initial_unpreventable = false;
        registry.counter_ceiling = None;
        registry.blocked_regeneration.clear();
        registry.unpreventable.clear();
        registry.firm_recipients.clear();
        self.replacements = registry;
        for object in regenerated {
            self.clear_damage_and_remove_from_combat(object)?;
        }
        self.regeneration_followups(&before, |id| report.applications.contains(&id))?;
        if !spent.is_empty() {
            self.expire_flow_with(None, spent)?;
        }
        self.follow_chosen_sources(&before);
        self.reveal_first_draws(choices, &report)?;
        // CR 701.7b. Replacements that duplicate this Aura issue fresh
        // card IDs. Only the same token definition in this batch inherits
        // its specified attachment. Ordinary spells and Auras stay independent.
        if let Some((&original, &target)) = fixed.first_key_value()
            && attachments.contains(&(original, target))
            && batch
                .events()
                .iter()
                .any(|ev| matches!(ev.event(),GameEvent::CreateToken{card,..} if *card==original))
            && let Some(definition) = self.defs.get(&original)
        {
            for event in report.executed.iter().flat_map(|b| &b.events) {
                if let GameEvent::CreateToken { card, .. } = event.instance.event()
                    && !fixed.contains_key(card)
                    && self
                        .defs
                        .get(card)
                        .is_some_and(|d| d.faces == definition.faces)
                {
                    attachments.push((*card, target));
                }
            }
        }
        let mut attached: Vec<ObjectId> = report
            .executed
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.instance.event() {
                GameEvent::Attach { attachment, .. } => Some(*attachment),
                _ => None,
            })
            .collect();
        for (card, target) in attachments {
            if let Some(attachment) = self.zones.object_of_card(card)
                && self.permanents.get(attachment).is_some()
            {
                self.attach_entrant(attachment, target)?;
                attached.push(attachment);
            }
        }
        self.split_stickers(&before, choices)?;
        self.ninja_entry(&before)?;
        self.finish_token_copies()?;
        self.hide_entrants(&report)?;
        self.apply_damage_results_with(&before, choices, rewards)?;
        // CR 603.6a, 603.6d, 614.12. Tokens are planned once they exist and complete the same
        // entry as the planned cards, before anything observes it.
        let created: Vec<_> = report
            .executed
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::TokenCreated { object } => Some(object),
                _ => None,
            })
            .collect();
        if entries.is_empty() && created.is_empty() {
            self.observe_batches(&before)?;
        } else {
            self.assemble_entry(&before, |w| {
                let tokens = w.token_entries(choices, &before, created, tokens_enter)?;
                for (card, plan) in entries {
                    if let Some(id) = w.zones.object_of_card(card)
                        && w.permanents.get(id).is_some()
                    {
                        w.complete_entry(choices, id, plan)?;
                    }
                }
                w.complete_token_entries(choices, tokens)
            })?;
        }
        // CR 701.24c. Shuffle after all simultaneous movers arrive and
        // after observation has recorded the previously visible cards.
        let mut more = Vec::new();
        let mut counted = Vec::new();
        for after in shuffles {
            match after {
                AfterMove::Count(done) => counted.push(done),
                AfterMove::Shuffle(owner) => self.shuffle_library(owner)?,
                AfterMove::Do(done) => more.push(done),
            }
        }
        self.place_entry_lore(choices)?;
        // A countered or moved spell no longer owns targets or a proposal.
        let left: Vec<_> = self
            .play
            .stack
            .iter()
            .filter(|e| {
                matches!(e.kind, crate::resolve::EntryKind::Spell(_))
                    && self.zones.object(e.id).is_none()
            })
            .map(|e| e.id)
            .collect();
        for id in left {
            self.pop_entry(id);
        }
        self.return_exiled(choices)?;
        self.follow_damage(&before, choices, consequences, handled)?;
        for done in more {
            self.after_move(choices, &done)?;
        }
        self.after_entries(choices)?;
        for done in instead {
            self.instead_of_destruction(choices, &done)?;
        }
        for done in counted {
            self.after_count(choices, &done)?;
        }
        for id in attached {
            self.as_becomes(choices, id, fineprint_dsl::ability::EventKind::Attached)?;
        }
        self.damage_was_prevented(&report.prevented_by_target)?;
        Ok(report)
    }
}

impl World {
    /// Whether only the cards in the hand of `p` decide if `cost` can be paid, such as for
    /// "discard a land card". An empty hand is public.
    fn depends_on_hand(&self, p: PlayerId, cost: &crate::casting::LockedCost) -> bool {
        let picky = |item: &CostAST| {
            let text = serde_json::to_string(item).unwrap_or_default();
            text.contains("\"HAND\"")
                || text.contains("\"BEHOLD\"")
                || (text.contains("\"DISCARD\"") && text.contains("\"pred\""))
        };
        !self.zones.contents(ZoneId::Hand(p)).is_empty() && cost.other().iter().any(picky)
    }

    /// Whether the life and the non-mana items of `cost` can be paid. The mana isn't looked at: a
    /// player who is short of it may still make some (CR 118.3).
    fn can_pay_besides_mana(
        &self,
        p: PlayerId,
        source: ObjectId,
        cost: &crate::casting::LockedCost,
    ) -> bool {
        use crate::casting::{Budget, Mana, ManaPart, Outlook, PayState};
        let life = cost.life_payment();
        if life > 0 && self.clone().pay_life(p, life).is_err() {
            return false;
        }
        let items = crate::casting::payment_order(self, p, cost.other());
        if items.is_empty() {
            return true;
        }
        let making = || match cost.mana() {
            ManaPart::Payable(mana) if !mana.is_zero() => Mana::Moves,
            _ => Mana::None,
        };
        let from = self.cost_source(source);
        let mut budget = Budget::answering(true);
        if crate::casting::outlook(self, p, source, from, &items, making, &mut budget)
            != Outlook::Hopeless
        {
            return true;
        }
        // A look at the board can miss what only carrying the items out shows.
        let mut trial = self.clone();
        trial.play.paying_on_resolution = true;
        items
            .iter()
            .all(|item| trial.pay_cost_item(p, source, item).is_ok())
    }

    /// CR 118.12a, 608.2d. Which of several costs `payer` tries to pay, if any. A cost that no
    /// mana ability could make payable isn't offered.
    fn choose_payment<'a>(
        &self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        source: ObjectId,
        options: &'a [CostAST],
    ) -> Result<Option<&'a CostAST>, Interrupt> {
        use crate::casting::PayState;
        use crate::choice::*;
        let mut offered = Vec::new();
        for option in options {
            let possible = matches!(option, CostAST::PayMana { .. })
                || match option {
                    CostAST::PayLife { amount } => u64::try_from(
                        interp::eval_value(self, &self.linked_context(payer, source), amount)
                            .map_err(broken)?,
                    )
                    .is_ok_and(|n| self.clone().pay_life(payer, n).is_ok()),
                    _ => {
                        let mut trial = self.clone();
                        trial.play.paying_on_resolution = true;
                        trial.pay_cost_item(payer, source, option).is_ok()
                    }
                };
            if possible {
                offered.push(option);
            }
        }
        // The payment itself can be declined.
        if offered.len() < 2 {
            return Ok(offered.first().copied());
        }
        let label = |cost: &CostAST| serde_json::to_string(cost).map_err(broken);
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: payer,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: "CR 118.12a".into(),
                source: Some(source),
            },
            min: 0,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SelectModes { modes: vec![] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 0,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels: offered
                    .iter()
                    .copied()
                    .map(label)
                    .collect::<Result<_, _>>()?,
                repeats_allowed: false,
                mode_costs: vec![],
            },
        };
        let answer = choices.ask(request.clone())?;
        request.validate(&answer).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes } = answer else {
            return Err(failure("expected a cost".into()));
        };
        Ok(modes
            .first()
            .and_then(|&index| offered.get(index as usize).copied()))
    }

    fn pay_required_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &CostAST,
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        use crate::casting::PayState;
        let Some(source) = source else {
            return Ok(false);
        };
        // CR 101.2, 118.3. A payment that the effect can't make the player do isn't possible.
        let banned = match cost {
            CostAST::Sacrifice { .. } => self.cause_prohibited("SACRIFICE", payer, None),
            CostAST::Discard { .. } => self.cause_prohibited("DISCARD", payer, None),
            _ => false,
        };
        if banned {
            return Ok(false);
        }
        if matches!(cost, CostAST::PayMana { .. }) {
            use crate::casting::{CostBasis, determine_total_cost, resolution_payment};
            // Only a single fixed mana price passes DSL validation.
            let extra = super::symbols::bases(vec![cost.clone()], None, &mut [].iter());
            let price = determine_total_cost(
                &CostBasis::free(vec![]),
                &extra,
                &crate::layers::CostStages::default(),
                &[],
            )
            .map_err(|e| broken(format!("required payment: {e:?}")))?;
            let outer = std::mem::replace(&mut self.play.paying_on_resolution, true);
            let result = resolution_payment(self, choices, payer, source, &price, true);
            self.play.paying_on_resolution = outer;
            return result;
        }
        // CR 118.12. A named single action can succeed even if a
        // replacement changes the destination. Charge the actual cost
        // instead of inferring its payment from the resulting zone.
        let mut trial = self.clone();
        let outer = std::mem::replace(&mut trial.play.paying_on_resolution, true);
        if trial
            .pay_cost_item_with_choices(choices, payer, source, cost)?
            .is_err()
        {
            return Ok(false);
        }
        trial.play.paying_on_resolution = outer;
        *self = trial;
        Ok(true)
    }
}

impl World {
    /// CR 608.2h. The source of the resolving spell or ability remembers `ids` under `key`, one of
    /// the names above, if a card of the match asks for it. They replace what was there.
    pub(super) fn note_action_objects(
        &mut self,
        key: &str,
        ids: &[ObjectId],
    ) -> Result<(), ChoiceError> {
        let source = self.play.hooks.current.as_ref().and_then(|ctx| ctx.source);
        self.note_objects_for(source, key, ids)
    }

    /// The same for the memory of `source`.
    pub(super) fn note_objects_for(
        &mut self,
        source: Option<ObjectId>,
        key: &str,
        ids: &[ObjectId],
    ) -> Result<(), ChoiceError> {
        if source.is_none() || !self.uses_turn_fact(key) {
            return Ok(());
        }
        let mut ids: Vec<_> = (ids.iter().copied())
            .filter(|id| self.zones.object(*id).is_some())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        effects::FlowHost::remember(
            self,
            source,
            key,
            fineprint_dsl::effect::MemoryStore::Memory,
            effects::Remembered::Objects(ids),
        )
    }

    /// CR 602.2b. `objects` were tapped to pay for an ability of `source`.
    pub(super) fn note_tapped_for(
        &mut self,
        source: ObjectId,
        objects: &[ObjectId],
    ) -> Result<(), ChoiceError> {
        if !self.uses_turn_fact(TAPPED_FOR_ABILITIES) {
            return Ok(());
        }
        let mut before = EvalContext::new(PlayerId::new(0));
        self.install_links_of(&mut before, source);
        let mut ids = objects.to_vec();
        for one in before
            .linked
            .get(TAPPED_FOR_ABILITIES)
            .into_iter()
            .flatten()
        {
            if let interp::Referent::Object(id) = one {
                ids.push(*id);
            }
        }
        self.note_objects_for(Some(source), TAPPED_FOR_ABILITIES, &ids)
    }

    /// A new turn begins, so nothing was tapped in it yet.
    pub(super) fn forget_tapped_for(&mut self) -> Result<(), ChoiceError> {
        let links = self.play.hooks.flow.links.iter();
        let noted: Vec<ObjectId> = links
            .filter(|(_, names)| names.contains_key(TAPPED_FOR_ABILITIES))
            .map(|(source, _)| *source)
            .collect();
        for source in noted {
            self.note_objects_for(Some(source), TAPPED_FOR_ABILITIES, &[])?;
        }
        Ok(())
    }

    /// CR 701.34a. The permanents that got a counter since `mark`, when a proliferation began.
    fn note_proliferated(&mut self, mark: u64) -> Result<(), ChoiceError> {
        let mut given = Vec::new();
        for batch in self.events.log().batches_since(mark) {
            for entry in &batch.events {
                if let GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(id),
                    ..
                } = entry.instance.event()
                {
                    given.push(*id);
                }
            }
        }
        self.note_action_objects(PROLIFERATED, &given)
    }
}

impl EffectHost for World {
    fn note_deeds(
        &mut self,
        kind: fineprint_dsl::ability::EventKind,
        deeds: &[(PlayerId, Option<ObjectId>)],
    ) -> Result<(), Interrupt> {
        if kind == fineprint_dsl::ability::EventKind::Fought
            && let [(_, Some(a)), (_, Some(b))] = deeds
        {
            self.play.fights.insert((*a, *b));
        }
        if kind == fineprint_dsl::ability::EventKind::Fought
            && self.uses_turn_fact("foughtThisTurn")
        {
            let fighters = deeds.iter().filter_map(|&(_, object)| object);
            self.play.chronicle.fought.extend(fighters);
        }
        let events: Vec<_> = deeds
            .iter()
            .map(|&(player, object)| {
                crate::triggers::TriggerEvent::new(vec![kind])
                    .with_player(player)
                    .with_object(object, object)
            })
            .collect();
        self.detect_events(&events)
    }
    fn ante_card(&mut self, card: ObjectId) -> Result<(), Interrupt> {
        self.ante_from_library(card)
    }
    fn radiation_gives_life(&self, player: PlayerId) -> bool {
        self.life_rule(player, super::rules::RADIATION_GIVES_LIFE)
    }
    fn combat_ahead(&self, player: PlayerId) -> bool {
        use crate::events::Phase;
        !self.play.first_combat_finished
            && self.events.phase() < Some(Phase::Combat)
            && crate::format::paired::members(
                &self.game,
                crate::combat::attack::AttackHost::attacking_player(self),
            )
            .any(|p| p == player)
    }

    fn supports_live_prevention(&self) -> bool {
        true
    }
    fn referenced_damage_sources(&self) -> Vec<ObjectId> {
        self.damage_references()
    }
    fn other_cards(&self, id: ObjectId) -> Vec<ObjectId> {
        self.events.other_cards(id).to_vec()
    }
    fn stack_ability_controller(&self, id: ObjectId) -> Option<PlayerId> {
        self.play
            .stack
            .iter()
            .find(|e| e.id == id && !matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
            .map(|e| e.controller)
    }
    fn stack_abilities(&self, ctx: &EvalContext) -> Vec<ObjectId> {
        let stack = &self.play.stack;
        // CR 608.2n. The resolving ability is still on top of the stack.
        let resolves = |i: usize, e: &crate::resolve::StackEntry| {
            i + 1 == stack.len() && e.controller == ctx.controller && e.source == ctx.source
        };
        stack
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                !matches!(e.kind, crate::resolve::EntryKind::Spell(_)) && !resolves(*i, e)
            })
            .map(|(_, e)| e.id)
            .collect()
    }
    fn counter_stack_ability(&mut self, id: ObjectId) {
        if let Some(player) = self.stack_ability_controller(id) {
            self.play.hooks.flow.countered.insert(id, player);
        }
        self.pop_entry(id);
    }

    fn excess_of(&self, source: ObjectId, target: ObjectId, amount: i64) -> Option<i64> {
        let markers = self.events.markers();
        let deathtouch = self
            .combat_object(source)
            .map(|c| c.characteristics)
            .or_else(|| self.lki.get(source).map(|r| r.characteristics().clone()))
            // A spell has what it was given on the stack.
            .or_else(|| {
                super::Board::of(self)
                    .live_value(source)
                    .map(|v| v.characteristics)
            })
            .is_some_and(|c| crate::events::damage_keywords(&c).deathtouch);
        Some(crate::events::excess_damage(
            &self.combat_object(target)?.characteristics,
            |kind| markers.counter(target, kind),
            markers.damage(target),
            0,
            deathtouch,
            amount,
        ))
    }
    fn record_excess_moved(&mut self, amount: i64) {
        if self.uses_turn_fact(EXCESS_MOVED)
            && let Some(source) = self.play.hooks.current.as_ref().and_then(|ctx| ctx.source)
        {
            self.memories
                .get_mut_or_default(source)
                .set_choice(EXCESS_MOVED, crate::memory::ChoiceValue::Number(amount));
        }
    }
    fn record_life_lost(&mut self, amount: i64) {
        self.play.hooks.flow.life_lost = amount;
    }
    fn zones(&self) -> &Zones {
        &self.zones
    }
    fn knowledge(&self) -> &Knowledge {
        &self.play.knowledge
    }
    fn exile_found(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        searcher: PlayerId,
        found: &[ObjectId],
    ) -> Result<bool, Interrupt> {
        self.exile_found_cards(choices, searcher, found)
    }
    fn searched_library(&mut self, searcher: PlayerId, owner: PlayerId) -> Result<(), Interrupt> {
        use crate::triggers::{EventField, TriggerEvent};
        use fineprint_dsl::ability::{EventKind, FilterValue};
        if self.uses_turn_fact("SEARCHED_LIBRARY_THIS_TURN") {
            let key = (searcher, searcher == owner);
            let n = self.play.chronicle.searches.entry(key).or_default();
            *n = n.saturating_add(1);
            self.refresh_counts()?;
        }
        self.detect_events(&[TriggerEvent::new(vec![EventKind::SearchedLibrary])
            .with_player(searcher)
            .with_field("owner", EventField::Player(owner))
            .with_field(
                "ownLibrary",
                EventField::Value(FilterValue::Bool(searcher == owner)),
            )])
    }
    fn announce_search_reveal(&mut self, object: ObjectId) {
        self.publish(Domain::CardRevealed { object });
    }
    fn knowledge_mut(&mut self) -> &mut Knowledge {
        &mut self.play.knowledge
    }
    fn emit(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        let draws = self.play.hooks.current.is_some()
            && batch
                .events()
                .iter()
                .any(|e| matches!(e.event(), GameEvent::Draw { .. }));
        let report = self.work_scope(|w| w.emit_batch(choices, batch, None))?;
        // REQ-ZONE-001, CR 121.2, 401.5. An instruction to draw several cards draws them one at a
        // time, so a player who may look at the top card, or who sees it revealed, has seen the next
        // card before it is drawn. Nothing resolves in the middle of a cast or an activation.
        if draws {
            self.refresh_library_look()?;
        }
        Ok(report)
    }
    fn emit_unpreventable(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<BusReport, Interrupt> {
        self.work_scope(|w| {
            w.emit_proposal(choices, batch, &BTreeMap::new(), true, &Default::default())
        })
    }
    fn reserve_objects(&self, more: usize) -> Result<(), Interrupt> {
        self.check_objects(more)
    }
    fn cards_to_draw(&mut self, player: PlayerId, count: usize) -> usize {
        self.whole_draw(player, count)
    }
    fn whole_draw_replaced(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        n: usize,
    ) -> Result<bool, Interrupt> {
        self.whole_draw_instead(choices, player, n)
    }
    fn cards_to_mill(&mut self, player: PlayerId, count: usize) -> usize {
        self.whole_mill(player, count)
    }
    fn draw_could_be_replaced(&mut self, player: PlayerId) -> bool {
        World::draw_could_be_replaced(self, player)
    }
    fn registry_mut(&mut self) -> &mut ReplacementRegistry {
        &mut self.replacements
    }
    fn next_effect_id(&mut self) -> EffectId {
        self.game.issue_effect_id().unwrap_or_else(|e| {
            self.play.error = Some(failure(e.to_string()));
            EffectId::new(0)
        })
    }
    fn random_below(&mut self, n: u64) -> u64 {
        self.game.prng_mut().next_bounded(n).unwrap_or_default()
    }
    fn shuffle_library(&mut self, p: PlayerId) -> Result<(), ChoiceError> {
        let mut cards = self.library(p);
        self.game.prng_mut().shuffle(&mut cards);
        self.set_library(p, cards).map_err(super::flow::unasked)?;
        self.library_shuffled(p).map_err(super::flow::unasked)
    }
    fn shuffle_except_top(
        &mut self,
        player: PlayerId,
        found: &[ObjectId],
    ) -> Result<(), ChoiceError> {
        let mut cards = self.library(player);
        let excluded: std::collections::BTreeSet<_> = found.iter().copied().collect();
        let size = cards.len();
        cards.retain(|id| !excluded.contains(id));
        if cards.len() + found.len() != size {
            return Err(ChoiceError::Procedure("invalid library exclusion".into()));
        }
        self.game.prng_mut().shuffle(&mut cards);
        let order = found.iter().copied().chain(cards).collect();
        self.set_library(player, order)
            .map_err(super::flow::unasked)?;
        self.library_shuffled(player).map_err(super::flow::unasked)
    }
    fn may_be_found(&self, card: ObjectId) -> bool {
        self.entry_host_allows(card)
    }
    fn cant_search(&self, player: PlayerId) -> bool {
        self.search_prohibited(player)
    }
    fn aura_could_go_on(&self, aura: ObjectId, host: ObjectId) -> bool {
        self.aura_could_have_enchanted(aura, host)
    }
    fn search_master(&self, searcher: PlayerId) -> Option<PlayerId> {
        self.controls_searches(searcher)
    }
    fn search_depth(&self, searcher: PlayerId) -> Option<usize> {
        self.searched_top(searcher)
    }
    fn can_put_counter(&self, object: ObjectId, kind: &str) -> bool {
        self.counter_placement_allowed(crate::events::CounterTarget::Object(object), kind)
    }
    fn replace_countering(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        spells: Vec<ObjectId>,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        self.exile_instead_of_countering(choices, player, spells)
    }
    fn prohibited(&self, what: &Prohibited) -> bool {
        match *what {
            Prohibited::GainLife(p) => self.life_prohibited(p, 1),
            Prohibited::LoseLife(p) => self.life_prohibited(p, -1),
            Prohibited::Draw(p) => self.draw_prohibited(p),
            Prohibited::Sacrifice(id) => self
                .live_controller(id)
                .is_some_and(|p| self.cause_prohibited("SACRIFICE", p, Some(id))),
            Prohibited::Discard(p) => self.cause_prohibited("DISCARD", p, None),
            Prohibited::Counter(id) if self.play.protected_spells.contains(&id) => true,
            Prohibited::Counter(id) => self.live_rules().is_ok_and(|rules| {
                rules
                    .entries(fineprint_dsl::ability::RuleKind::Prohibition)
                    .iter()
                    .any(|entry| {
                        entry.action() == Some("COUNTER")
                            && !entry.modification.params.contains_key("nextCast")
                            && (!entry.modification.params.contains_key("castThisTurn")
                                || self.play.cast.iter().any(|(caster, view)| {
                                    view.id == id && entry.players.contains(caster)
                                }))
                            && (self.combat_selects(entry, "objects", id)
                                // CR 701.6a. The activated and triggered abilities of `players`.
                                || entry.modification.params.contains_key("abilities")
                                    && self.play.stack.iter().any(|e| {
                                        e.id == id
                                            && !matches!(e.kind, crate::resolve::EntryKind::Spell(_))
                                            && entry.players.contains(&e.controller)
                                    }))
                            // CR 101.2. Only what these spells and abilities do is stopped.
                            && (!entry.modification.params.contains_key("by")
                                || self
                                    .play
                                    .hooks
                                    .current
                                    .as_ref()
                                    .and_then(|ctx| ctx.source)
                                    .is_some_and(|by| self.combat_selects(entry, "by", by)))
                    })
            }),
            // CR 702.12b, 613.1f. The ability it has now, not the printed one.
            Prohibited::Destroy(id) => self
                .combat_object(id)
                .is_some_and(|o| super::combat::has(&o, "INDESTRUCTIBLE")),
            _ => false,
        }
    }
    fn duration_already_ended(&self, d: &DurationAST, source: Option<ObjectId>) -> bool {
        matches!(d, DurationAST::WhileSourceOnBattlefield)
            && source.is_none_or(|o| self.permanents.get(o).is_none())
    }
    fn end_previous_grants(&mut self, source: Option<ObjectId>) {
        let ends =
            |g: &PlayPermission| g.until_next_grant && g.source.is_some() && g.source == source;
        self.play.hooks.grants.retain(|(g, _)| !ends(g));
    }
    fn next_play_group(&self) -> u64 {
        let used = self.play.hooks.grants.iter().filter_map(|(g, _)| g.limit);
        used.map(|(group, _)| group)
            .max()
            .map_or(0, |n| n.saturating_add(1))
    }
    fn grant_play_permission(
        &mut self,
        g: PlayPermission,
        d: &DurationAST,
    ) -> Result<(), ChoiceError> {
        let hook = self.hook(d)?;
        self.play.hooks.grants.push((g, hook));
        Ok(())
    }
    fn schedule_exile_return(
        &mut self,
        r: ExileReturn,
        d: &DurationAST,
    ) -> Result<(), ChoiceError> {
        // CR 610.3. The source was among the exiled objects: the "until" event has happened too.
        if self.duration_already_ended(d, r.source) {
            self.play.hooks.due.push((self.play.cursor, r));
            return Ok(());
        }
        let hook = self.hook(d)?;
        self.play.hooks.returns.push((r, hook));
        Ok(())
    }
    fn expire_effect(&mut self, e: EffectId, d: &DurationAST) -> Result<(), ChoiceError> {
        // A shield isn't looked through when an event happens; the effects of layers and rules are.
        let hook = match d {
            DurationAST::UntilEvent { .. } if self.is_flow_effect(e) => {
                let missing = || ChoiceError::Procedure("missing instruction context".into());
                let ctx = self.play.hooks.current.clone().ok_or_else(missing)?;
                effects::expiry_hook(self, &ctx, d).map_err(super::flow::unasked)?
            }
            _ => self.hook(d)?,
        };
        if !self.expire_flow_effect(e, &hook)? {
            self.play.hooks.shields.push((e, hook));
        }
        Ok(())
    }
    fn clear_damage_and_remove_from_combat(&mut self, id: ObjectId) -> Result<(), ChoiceError> {
        // CR 701.19a: the replacement itself submitted the tap event.
        if self.permanents.get(id).is_some() {
            self.permanents
                .remove_from_combat(id)
                .map_err(|e| ChoiceError::Procedure(e.to_string()))?;
            self.events.markers_mut().heal(id);
            if self.asks_for(&[crate::interp::REGENERATED]) {
                let n = self.play.chronicle.regenerated.entry(id).or_default();
                *n = n.saturating_add(1);
            }
        }
        Ok(())
    }
    fn pay_resolution_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        payer: PlayerId,
        cost: &[CostAST],
        mandatory: bool,
        context: &mut EvalContext,
    ) -> Result<bool, Interrupt> {
        let Some(source) = context.source else {
            return Ok(false);
        };
        let echo = self.echo_options(payer, cost, context);
        let cost = echo.as_deref().unwrap_or(cost);
        if let [CostAST::PayOneOf { options }] = cost {
            let Some(chosen) = self.choose_payment(choices, payer, source, options)? else {
                return Ok(false);
            };
            return self.pay_resolution_cost(
                choices,
                payer,
                std::slice::from_ref(chosen),
                mandatory,
                context,
            );
        }
        // CR 702.24a. The choice is made for each repetition, before the whole cost is paid.
        if cost.len() > 1 && cost.iter().all(|c| matches!(c, CostAST::PayOneOf { .. })) {
            let mut whole = Vec::new();
            for item in cost {
                let CostAST::PayOneOf { options } = item else {
                    return Ok(false);
                };
                let Some(chosen) = self.choose_payment(choices, payer, source, options)? else {
                    return Ok(false);
                };
                whole.push(chosen.clone());
            }
            return self.pay_resolution_cost(choices, payer, &whole, mandatory, context);
        }
        // CR 118.12, 603.3. The offer and its actual payment share
        // this occurrence's amount, even when a choice suspends execution.
        use fineprint_dsl::expr::ValueExpressionAST as Expr;
        let concrete;
        let cost = if let [
            CostAST::PayLife {
                amount: amount @ Expr::Memory(key),
            },
        ] = cost
            && key == "event.amount"
        {
            let n = interp::eval_value(self, context, amount)
                .map_err(|_| broken("missing amount for life payment"))?;
            concrete = [CostAST::PayLife {
                amount: Expr::Literal(n),
            }];
            &concrete[..]
        } else {
            cost
        };
        let outer = self
            .play
            .hooks
            .paid_attributes
            .replace((source, BTreeMap::new()));
        // The symbol planner reads the active instruction context.
        // Restore it even if choosing a mana ability suspends resolution.
        let enclosing = self.play.hooks.current.replace(context.clone());
        let result = if mandatory {
            if let [item] = cost {
                self.pay_required_cost(choices, payer, item, Some(source))
            } else {
                Err(broken("mandatory payment needs one cost"))
            }
        } else {
            self.pay_unless_cost(choices, payer, cost, Some(source))
        };
        self.play.hooks.current = enclosing;
        if matches!(result, Ok(true)) {
            self.upkeep_paid(payer)?;
        }
        let capture = std::mem::replace(&mut self.play.hooks.paid_attributes, outer);
        // CR 702.30a. Only the trigger of echo has this binding.
        if matches!(result, Ok(true)) && context.bindings.contains_key("$echoController") {
            let paid = fineprint_dsl::ability::EventKind::EchoPaid;
            self.note_deeds(paid, &[(payer, Some(source))])?;
        }
        if matches!(result, Ok(true))
            && let Some((_, attrs)) = capture
        {
            for (key, amount) in attrs {
                context
                    .chosen
                    .insert(key, interp::ChosenValue::Number(amount));
            }
            super::payments::bind_sacrificed(context);
        }
        result
    }

    fn pay_unless_cost(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        items: &[CostAST],
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        use crate::casting::{CostBasis, determine_total_cost, optional_payment};
        let Some(source) = source else {
            return Ok(false);
        };
        let items = &self.payable_with_life(p, items.to_vec())[..];
        // CR 118.12a. Resolve hybrid and LifePaid choices before
        // asking the player whether to pay the optional cost.
        let answers = super::symbols::ask_symbols(
            choices,
            p,
            source,
            super::symbols::labels(items, false),
            "CR 118.12a",
        )?;
        let extra = super::symbols::bases(
            items.to_vec(),
            self.payment_x().and_then(|x| u64::try_from(x).ok()),
            &mut answers.iter(),
        );
        let cost = determine_total_cost(
            &CostBasis::free(vec![]),
            &extra,
            &crate::layers::CostStages::default(),
            &[],
        )
        .map_err(|e| broken(format!("payment: {e:?}")))?;
        // CR 733.6. The optional payment is an alternative to the loop,
        // even when it is affordable. Restore the scope on suspension too.
        let outer = std::mem::replace(&mut choices.paying_unless, true);
        let resolving = std::mem::replace(&mut self.play.paying_on_resolution, true);
        let with_x = std::mem::replace(&mut self.play.paying_x, super::symbols::has_x(items));
        // CR 601.2h, 118.3. The items are paid one by one, but the source's own {T} and {Q} belong
        // to the whole cost, as in the cost of an activated ability.
        let symbols = crate::casting::OwnSymbols::of(self.cost_source(source), cost.other());
        let paying = self.play.own_symbols.replace(symbols);
        // What a mana ability does for the payment is not the action of a REFLEXIVE_TRIGGER.
        let performed = self.play.hooks.flow.performed.take();
        // CR 118.3. Nobody is asked to pay what can't be paid; the result is as if declined. A
        // missing question must not tell the others what the hand lacks (REQ-CORE-004).
        let result =
            if self.depends_on_hand(p, &cost) || self.can_pay_besides_mana(p, source, &cost) {
                optional_payment(self, choices, p, source, &cost)
            } else {
                Ok(false)
            };
        self.play.hooks.flow.performed = performed;
        self.play.own_symbols = paying;
        self.play.paying_on_resolution = resolving;
        self.play.paying_x = with_x;
        choices.paying_unless = outer;
        result
    }
}
