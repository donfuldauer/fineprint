// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The turn-control natives (REQ-DSL-015, REQ-TURN-003): restart the game and control another
//! player, thin wrappers over the procedures of [`crate::turn`].

use fineprint_base::ids::PlayerId;

use super::{NativeCall, NativeError, NativeHost, NativeOutput};
use crate::choice::{ChoiceContext, DefinitionError, Interrupt, definition_errors};
use crate::turn::{PlayerControl, RestartHost, restart_game};

/// The id of the restart-the-game native (frozen; version 1).
pub const RESTART_GAME_ID: &str = "native.turn.restart_game";

/// The id of the control-another-player native (frozen; version 1).
pub const CONTROL_PLAYER_ID: &str = "native.turn.control_player";

/// The member of the control-player params that names the controlled player.
const PLAYER_PARAM: &str = "player";

/// The optional member of the control-player params: who gets control, instead of the controller of
/// the effect.
const CONTROLLER_PARAM: &str = "controller";

/// A [`NativeError`] as a definition error ([`definition_errors`]).
fn interrupt(e: &NativeError) -> Interrupt {
    DefinitionError::new(e.to_string()).into()
}

/// A [`NativeError::BadParams`] interrupt for `call`.
fn bad_params(call: &NativeCall<'_>, message: impl Into<String>) -> Interrupt {
    interrupt(&NativeError::BadParams {
        key: call.key.clone(),
        message: message.into(),
    })
}

/// Restarts the game (REQ-TURN-003). `params` must be empty. It runs
/// [`restart_game`](crate::turn::restart_game) with `call.controller` as the restarter
/// (CR 728.1a: "The starting player in the new game is the player who controlled the spell or
/// ability that restarted the game"); the game ends with no result (CR 728.1) and the restarting
/// effect finishes just before the first untap step (CR 728.4). The procedure's changes go
/// through the [`RestartHost`] seam, not through `GameEvent`s, so [`NativeOutput::bus`] is
/// empty; the `RestartReport` is dropped.
///
/// # Errors
/// [`NativeError::BadParams`] (as a [`ChoiceError::Procedure`](crate::choice::ChoiceError::Procedure)) for non-empty params, before any
/// host call; any error or [`Interrupt::Pending`] of the procedure, unchanged.
pub fn run_restart_game<H: RestartHost + ?Sized>(
    host: &mut H,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    definition_errors(false, None, restart(host, call, choices))
}

/// [`run_restart_game`], with definition errors told apart.
fn restart<H: RestartHost + ?Sized>(
    host: &mut H,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    if !call.params.is_empty() {
        return Err(bad_params(call, "expected no params"));
    }
    // CR 728.1a: the restarter is the controller of the restarting spell or ability.
    restart_game(host, call.controller, choices)?;
    choices.restart_plan(call.controller);
    Ok(NativeOutput::default())
}

/// Gives `call.controller` control of another player's next turn (REQ-TURN-003). `params` must
/// be exactly `{"player": n}` with `n` a non-negative integer that fits `u64`, naming a player
/// in `players`. CR 724.1: "This effect applies to the next turn that the affected player
/// actually takes." CR 724.1a: "The last one to be created is the one that works." A
/// self-control effect is accepted ([`PlayerControl`] handles it). [`NativeOutput::bus`] is
/// empty.
///
/// # Errors
/// [`NativeError::BadParams`] (as a [`ChoiceError::Procedure`](crate::choice::ChoiceError::Procedure)) for any other params shape or a
/// player not in `players`; `control` is then unchanged.
pub fn run_control_player(
    control: &mut PlayerControl,
    players: &[PlayerId],
    call: &NativeCall<'_>,
) -> Result<NativeOutput, Interrupt> {
    definition_errors(false, None, control_player(control, players, call))
}

/// [`run_control_player`], with definition errors told apart.
fn control_player(
    control: &mut PlayerControl,
    players: &[PlayerId],
    call: &NativeCall<'_>,
) -> Result<NativeOutput, Interrupt> {
    let other = call.params.get(CONTROLLER_PARAM);
    // CR 724.1. "During their next combat phase."
    let combat = call.params.get("phase");
    if combat.is_some_and(|phase| phase != "Combat") {
        return Err(bad_params(call, "\"phase\" can only be \"Combat\""));
    }
    if call.params.len() != 1 + usize::from(other.is_some()) + usize::from(combat.is_some()) {
        return Err(bad_params(
            call,
            "expected the member \"player\", and \"controller\" if another player gets control",
        ));
    }
    let n = call
        .params
        .get(PLAYER_PARAM)
        .ok_or_else(|| bad_params(call, "expected exactly the member \"player\""))?
        .as_u64()
        .ok_or_else(|| bad_params(call, "\"player\" must be a non-negative integer"))?;
    let player = PlayerId::new(n);
    if !players.contains(&player) {
        return Err(bad_params(call, format!("player {n} is not in the game")));
    }
    let controller = match other {
        None => call.controller,
        Some(v) => v
            .as_u64()
            .map(PlayerId::new)
            .filter(|p| players.contains(p))
            .ok_or_else(|| bad_params(call, "\"controller\" must be a player in the game"))?,
    };
    // CR 724.1, CR 724.1a: a pending effect on the player's next turn; the last one wins.
    if combat.is_some() {
        control.add_combat_control(player, controller);
    } else {
        control.add_control_effect(player, controller);
    }
    Ok(NativeOutput::default())
}

/// The registered restart native: the host's [`NativeHost::restart_host`] seam, then
/// [`run_restart_game`].
pub(super) fn restart_game_native(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let Some(seam) = host.restart_host() else {
        return Err(missing_seam(call, "restart host"));
    };
    restart(seam, call, choices)
}

/// The registered control native: the host's players, then its
/// [`NativeHost::player_control_mut`] seam, then [`run_control_player`].
pub(super) fn control_player_native(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    let players = host.players();
    let Some(control) = host.player_control_mut() else {
        return Err(missing_seam(call, "player control"));
    };
    control_player(control, &players, call)
}

/// The error of a host without the seam a native needs.
fn missing_seam(call: &NativeCall<'_>, seam: &str) -> Interrupt {
    DefinitionError::new(format!(
        "native effect {}: the host has no {seam}",
        call.key
    ))
    .into()
}

pub(super) const TURN_EFFECTS: [&str; 6] = [
    "native.turn.extra_turn",
    "native.turn.extra_phase",
    "native.turn.extra_step",
    "native.turn.skip",
    "native.turn.end_turn",
    "native.turn.end_combat",
];

/// The member of `native.turn.extra_phase` with the only creatures that can attack in the phase: a
/// selector that stays live, or `{"ids":[...]}` for the objects that the effect fixed.
pub(crate) const ONLY_ATTACKERS: &str = "onlyAttackers";

/// CR 508.1c, 611.2c. The restriction on every creature that `only` does not name, for one combat.
/// Fixed objects go into the bindings of `context`.
fn only_attackers(
    only: &serde_json::Value,
    context: &mut crate::interp::EvalContext,
) -> Result<fineprint_dsl::effect::Instruction, serde_json::Error> {
    use crate::interp::Referent;
    let selector = match only.get("ids") {
        Some(ids) => {
            let ids: Vec<u64> = serde_json::from_value(ids.clone())?;
            let ids = ids
                .into_iter()
                .map(|id| Referent::Object(fineprint_base::ids::ObjectId::new(id)));
            context.bindings.insert("$only".into(), ids.collect());
            serde_json::json!({"ref":"BOUND","var":"$only"})
        }
        None => only.clone(),
    };
    serde_json::from_value(serde_json::json!({
        "op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_COMBAT"},
        "effects":[{"type":"RULE","kind":"ATTACK_RESTRICTION",
            "attackers":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "exceptAttackers":selector}]
    }))
}

/// The member of `native.turn.extra_phase` with creatures that attack in the phase if able, but not
/// the controller of the effect or a luminary of theirs. The effect fixes the objects.
pub(crate) const ATTACK_OTHERS: &str = "attackOthers";

/// CR 508.1c, 508.1d, 611.2c. The requirement and the restriction for the objects of
/// [`ATTACK_OTHERS`], for one combat.
fn attack_others(
    raw: &serde_json::Value,
    context: &mut crate::interp::EvalContext,
) -> Option<fineprint_dsl::effect::Instruction> {
    use crate::interp::Referent;
    let ids: Vec<u64> = serde_json::from_value(raw.get("ids")?.clone()).ok()?;
    let ids = ids
        .into_iter()
        .map(|id| Referent::Object(fineprint_base::ids::ObjectId::new(id)));
    context.bindings.insert("$again".into(), ids.collect());
    let these = serde_json::json!({"ref":"BOUND","var":"$again"});
    serde_json::from_value(serde_json::json!({
        "op":"CREATE_CONTINUOUS_EFFECT",
        "duration":{"kind":"UNTIL_END_OF_COMBAT"},
        "effects":[
            {"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":these},
            {"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":these,
                "attackTarget":{"defendingPlayer":{"pred":"SAME_AS","ref":"CONTROLLER"}}}]
    }))
    .ok()
}

/// The parameter of `native.turn.extra_phase` with what happens as the phase begins.
const AT_BEGINNING: &str = "atBeginning";

/// The instructions of [`AT_BEGINNING`]: at least one, none of them native, no variable of the
/// ability that added the phase.
fn opening(raw: &serde_json::Value) -> Option<Vec<fineprint_dsl::effect::Instruction>> {
    fn refers(raw: &serde_json::Value) -> bool {
        match raw {
            serde_json::Value::Object(map) => {
                map.get("op").is_some_and(|op| op == "NATIVE_EFFECT")
                    || map
                        .get("ref")
                        .is_some_and(|r| r == "BOUND" || r == "TARGET")
                    || map.values().any(refers)
            }
            serde_json::Value::Array(all) => all.iter().any(refers),
            _ => false,
        }
    }
    let effect: Vec<_> = serde_json::from_value(raw.clone()).ok()?;
    (!effect.is_empty() && !refers(raw)).then_some(effect)
}

/// REQ-ING-008. What keeps the instructions of an added phase from being carried out.
pub(crate) fn phase_opening_fault(
    call: &serde_json::Map<String, serde_json::Value>,
) -> Option<String> {
    if call.get("id")? == CONTROL_PLAYER_ID {
        let phase = call.get("params")?.get("phase")?;
        return (phase != "Combat").then(|| "`phase` can only be Combat".into());
    }
    if call.get("id")? != "native.turn.extra_phase" {
        return None;
    }
    let params = call.get("params")?.as_object()?;
    if let Some(these) = params.get(ATTACK_OTHERS) {
        let is = |key: &str, value: &str| params.get(key).is_some_and(|v| v == value);
        let objects: Result<fineprint_dsl::expr::ObjectSelectorAST, _> =
            serde_json::from_value(these.clone());
        let sound =
            params.len() == 3 && is("after", "CURRENT") && is("phase", "Combat") && objects.is_ok();
        return (!sound)
            .then(|| "attackOthers needs objects, `after` CURRENT and `phase` Combat".into());
    }
    let begin = params.get(AT_BEGINNING)?;
    let known = |key: &str| {
        params.get(key).is_some_and(|raw| {
            serde_json::from_value::<crate::events::Phase>(raw.clone()).is_ok()
                || key == "after"
                    && matches!(raw.as_str(), Some("CURRENT" | "THIS_MAIN" | "THIS_COMBAT"))
        })
    };
    let sound = params.len() == 3 && known("phase") && known("after") && opening(begin).is_some();
    (!sound).then(|| "atBeginning needs `phase`, `after` and instructions without variables".into())
}

// CR 500.7, CR 500.8, CR 500.9, CR 614.10, CR 725.1 and CR 725.2.
// Validate the complete shape before touching the plan or invoking a host.
pub(super) fn drive_native(
    host: &mut dyn NativeHost,
    call: &NativeCall<'_>,
    choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    use crate::turn::{control::SkipWindow, end_the_combat_phase, end_the_turn};
    let mut filtered;
    let mut follow_up = None;
    let params = if matches!(call.key.id(), "native.turn.skip" | "native.turn.extra_turn")
        && call.params.contains_key("then")
    {
        filtered = call.params.clone();
        let effect: Vec<fineprint_dsl::effect::Instruction> =
            serde_json::from_value(filtered.remove("then").unwrap_or_default())
                .map_err(|_| bad_params(call, "invalid follow-up of a turn"))?;
        if effect.is_empty()
            || effect
                .iter()
                .any(|i| matches!(i, fineprint_dsl::effect::Instruction::NativeEffect(_)))
        {
            return Err(bad_params(call, "expected nonempty ordinary instructions"));
        }
        let mut context = crate::interp::EvalContext::new(call.controller);
        context.source = call.source;
        follow_up = Some((context, effect));
        &filtered
    } else {
        call.params
    };
    let has =
        |keys: &[&str]| params.len() == keys.len() && keys.iter().all(|k| params.contains_key(*k));
    let invalid = || bad_params(call, "invalid turn effect parameters");
    let player = || {
        let p = PlayerId::new(
            params
                .get("player")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(invalid)?,
        );
        host.players().contains(&p).then_some(p).ok_or_else(invalid)
    };
    match call.key.id() {
        // CR 500.7. After the next turn that the player actually takes.
        "native.turn.extra_turn" if has(&["player", "afterNextTurn"]) && follow_up.is_none() => {
            if params["afterNextTurn"] != serde_json::Value::Bool(true) {
                return Err(invalid());
            }
            let recipient = player()?;
            choices.edit_turn(|plan, _| {
                plan.add_turn_after_next(recipient);
                Ok(())
            })?;
        }
        // CR 500.7, 614.10. An extra turn with fewer steps, or with something to do as it begins.
        "native.turn.extra_turn" if follow_up.is_some() || params.contains_key("without") => {
            let mut allowed = 0;
            let recipient = if params.contains_key("player") {
                allowed += 1;
                player()?
            } else {
                call.controller
            };
            let without: Vec<crate::events::Step> = match params.get("without") {
                Some(steps) => {
                    allowed += 1;
                    serde_json::from_value(steps.clone()).map_err(|_| invalid())?
                }
                None => Vec::new(),
            };
            if params.len() != allowed || without.contains(&crate::events::Step::Cleanup) {
                return Err(invalid());
            }
            choices.edit_turn(|plan, _| {
                plan.add_special_turn(recipient, without, follow_up);
                Ok(())
            })?;
        }
        "native.turn.extra_turn" if has(&[]) || has(&["player"]) => {
            let recipient = if params.is_empty() {
                call.controller
            } else {
                player()?
            };
            choices.edit_turn(|plan, _| {
                plan.add_extra_turn(recipient);
                Ok(())
            })?;
        }
        "native.turn.extra_phase" if has(&["after", "phase"]) => {
            use crate::events::Phase;
            let phase = serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?;
            let relative = params["after"]
                .as_str()
                .filter(|s| matches!(*s, "CURRENT" | "THIS_MAIN" | "THIS_COMBAT"));
            let concrete = if relative.is_none() {
                Some(serde_json::from_value(params["after"].clone()).map_err(|_| invalid())?)
            } else {
                None
            };
            choices.edit_turn(|plan, _| {
                if let Some(after) = concrete {
                    plan.add_extra_phase(after, phase, Some(call.controller));
                } else if let Some(current) = plan.current_phase() {
                    // CR 500.8, 500.10a. “There is” adds to the current
                    // turn, even on another player's turn. Never look ahead.
                    let here = match relative {
                        Some("THIS_MAIN") => {
                            matches!(current, Phase::PrecombatMain | Phase::PostcombatMain)
                        }
                        Some("THIS_COMBAT") => current == Phase::Combat,
                        _ => true,
                    };
                    if here {
                        plan.add_extra_phase(current, phase, None);
                    }
                }
                Ok(())
            })?;
        }
        // CR 500.8, 508.1c. "Only … can attack during that combat phase."
        "native.turn.extra_phase" if has(&["after", "phase", ONLY_ATTACKERS]) => {
            use crate::events::Phase;
            let phase: Phase =
                serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?;
            let relative = params["after"]
                .as_str()
                .filter(|s| matches!(*s, "CURRENT" | "THIS_MAIN" | "THIS_COMBAT"))
                .ok_or_else(invalid)?;
            if phase != Phase::Combat {
                return Err(invalid());
            }
            let mut context = crate::interp::EvalContext::new(call.controller);
            context.source = call.source;
            let effect =
                only_attackers(&params[ONLY_ATTACKERS], &mut context).map_err(|_| invalid())?;
            choices.edit_turn(|plan, _| {
                if let Some(current) = plan.current_phase()
                    && match relative {
                        "THIS_MAIN" => {
                            matches!(current, Phase::PrecombatMain | Phase::PostcombatMain)
                        }
                        "THIS_COMBAT" => current == Phase::Combat,
                        _ => true,
                    }
                {
                    plan.add_extra_phase_with(current, phase, context, vec![effect]);
                }
                Ok(())
            })?;
        }
        // CR 500.8, 508.1d. "Each of those creatures attacks that combat if able."
        "native.turn.extra_phase" if has(&["after", "phase", ATTACK_OTHERS]) => {
            use crate::events::Phase;
            if params["after"] != "CURRENT" || params["phase"] != "Combat" {
                return Err(invalid());
            }
            let mut context = crate::interp::EvalContext::new(call.controller);
            context.source = call.source;
            let effect = attack_others(&params[ATTACK_OTHERS], &mut context).ok_or_else(invalid)?;
            choices.edit_turn(|plan, _| {
                if let Some(current) = plan.current_phase() {
                    plan.add_extra_phase_with(current, Phase::Combat, context, vec![effect]);
                }
                Ok(())
            })?;
        }
        // CR 500.8, 603.7. "At the beginning of that phase, …", carried out as the phase begins.
        "native.turn.extra_phase" if has(&["after", "phase", AT_BEGINNING]) => {
            use crate::events::Phase;
            let phase: Phase =
                serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?;
            let effect = opening(&params[AT_BEGINNING]).ok_or_else(invalid)?;
            let relative = params["after"]
                .as_str()
                .filter(|s| matches!(*s, "CURRENT" | "THIS_MAIN" | "THIS_COMBAT"));
            let concrete: Option<Phase> = match relative {
                Some(_) => None,
                None => {
                    Some(serde_json::from_value(params["after"].clone()).map_err(|_| invalid())?)
                }
            };
            let mut context = crate::interp::EvalContext::new(call.controller);
            context.source = call.source;
            choices.edit_turn(|plan, _| {
                if let Some(after) = concrete {
                    plan.add_extra_phase_with(after, phase, context, effect);
                } else if let Some(current) = plan.current_phase()
                    && match relative {
                        Some("THIS_MAIN") => {
                            matches!(current, Phase::PrecombatMain | Phase::PostcombatMain)
                        }
                        Some("THIS_COMBAT") => current == Phase::Combat,
                        _ => true,
                    }
                {
                    plan.add_extra_phase_with(current, phase, context, effect);
                }
                Ok(())
            })?;
        }
        // CR 500.9, 500.10a. "That player gets an additional step", if it is their turn.
        "native.turn.extra_step" if has(&["after", "step", "player"]) => {
            let after = serde_json::from_value(params["after"].clone()).map_err(|_| invalid())?;
            let step = serde_json::from_value(params["step"].clone()).map_err(|_| invalid())?;
            let recipient = player()?;
            choices.edit_turn(|plan, _| {
                plan.add_extra_step_after(after, step, Some(recipient));
                Ok(())
            })?;
        }
        "native.turn.extra_step" if has(&["after", "step"]) => {
            let after = serde_json::from_value(params["after"].clone()).map_err(|_| invalid())?;
            let step = serde_json::from_value(params["step"].clone()).map_err(|_| invalid())?;
            choices.edit_turn(|plan, _| {
                plan.add_extra_step_after(after, step, Some(call.controller));
                Ok(())
            })?;
        }
        "native.turn.extra_step" if has(&["afterPhase", "step"]) => {
            let after =
                serde_json::from_value(params["afterPhase"].clone()).map_err(|_| invalid())?;
            let step = serde_json::from_value(params["step"].clone()).map_err(|_| invalid())?;
            choices.edit_turn(|plan, _| {
                plan.add_extra_step_after_phase(after, step, Some(call.controller));
                Ok(())
            })?;
        }
        // CR 614.10. Every such phase of the next turn, also one that an effect adds.
        "native.turn.skip" if has(&["player", "phase", "allOfNextTurn"]) && follow_up.is_none() => {
            let p = player()?;
            let phase = serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?;
            if params["allOfNextTurn"] != serde_json::Value::Bool(true) {
                return Err(invalid());
            }
            choices.edit_turn(|plan, _| {
                plan.add_whole_turn_skip(p, phase);
                Ok(())
            })?;
        }
        // CR 614.10. Every such phase that is still to come in this turn.
        "native.turn.skip" if has(&["player", "phase", "allOfThisTurn"]) && follow_up.is_none() => {
            let p = player()?;
            let phase = serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?;
            if params["allOfThisTurn"] != serde_json::Value::Bool(true) {
                return Err(invalid());
            }
            choices.edit_turn(|plan, _| {
                plan.add_present_turn_skip(p, phase);
                Ok(())
            })?;
        }
        "native.turn.skip" => {
            let p = player()?;
            let window = if has(&["player", "phase"]) {
                SkipWindow::Phase(
                    serde_json::from_value(params["phase"].clone()).map_err(|_| invalid())?,
                )
            } else if has(&["player", "step"]) {
                SkipWindow::Step(
                    serde_json::from_value(params["step"].clone()).map_err(|_| invalid())?,
                )
            } else if has(&["player"]) {
                SkipWindow::Turn
            } else {
                return Err(invalid());
            };
            choices.edit_turn(|plan, _| {
                let follow = follow_up.map(|(ctx, effects)| plan.bind_follow_up(ctx, effects));
                plan.install_skip(
                    &fineprint_dsl::ability::ReplacementOp::Skip,
                    p,
                    window,
                    follow,
                )
            })?;
        }
        "native.turn.end_turn" | "native.turn.end_combat" if params.is_empty() => {
            let h = host
                .end_turn_host()
                .ok_or_else(|| missing_seam(call, "end turn host"))?;
            choices.edit_turn(|plan, c| {
                if call.key.id() == "native.turn.end_turn" {
                    end_the_turn(h, plan, c)?;
                } else {
                    end_the_combat_phase(h, plan, c)?;
                }
                Ok(())
            })?;
        }
        _ => return Err(invalid()),
    }
    Ok(NativeOutput::default())
}
