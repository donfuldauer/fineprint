// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Decoding of [`Instruction`] from buffered JSON (REQ-DSL-010, REQ-NFR-006). Recursion happens
//! only on the buffered, depth-checked value.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use serde_json::Value;

use super::util::{non_empty_vec, opaque_map, opt, opt_bool, req};
use super::{Instruction, NativeEffectAST, RememberSource, TokenSource, instr_list};
use crate::ability::CostAST;
use crate::expr::ObjectSelectorAST;
use crate::expr::json::{
    FromJson, JResult, Obj, array_of, bool_of, check_bound_var, free_str, int_of, str_of, u32_of,
};

/// Decodes the required non-empty instruction list `key` (rule A4).
fn instrs(o: &mut Obj<'_>, key: &str) -> JResult<Vec<Instruction>> {
    instr_list(o.req(key)?, key)
}

/// Decodes the required non-empty cost list `key` (rule A4).
fn costs(o: &mut Obj<'_>, key: &str) -> JResult<Vec<CostAST>> {
    non_empty_vec(o.req(key)?, key)
}

/// Decodes the optional non-empty cost list `key` (rule A4).
fn opt_costs(o: &mut Obj<'_>, key: &str) -> JResult<Option<Vec<CostAST>>> {
    o.opt(key)?.map(|c| non_empty_vec(c, key)).transpose()
}

/// Decodes the required STR member `key` (rule A3).
fn string(o: &mut Obj<'_>, key: &str) -> JResult<String> {
    free_str(o.req(key)?, key)
}

/// Decodes the optional STR member `key` (rule A3).
fn opt_string(o: &mut Obj<'_>, key: &str) -> JResult<Option<String>> {
    o.opt(key)?.map(|s| free_str(s, key)).transpose()
}

/// Decodes the optional non-empty opaque object `key` (rule A5).
fn opt_opaque(o: &mut Obj<'_>, key: &str) -> JResult<Option<BTreeMap<String, Value>>> {
    o.opt(key)?.map(|m| opaque_map(m, true, key)).transpose()
}

/// Decodes `maxIter`: an integer 1..=4294967295 (REQ-DSL-010 loop safety).
fn max_iter(v: &Value) -> JResult<NonZeroU32> {
    let i = int_of(v, "maxIter")?;
    u32::try_from(i)
        .ok()
        .and_then(NonZeroU32::new)
        .ok_or_else(|| format!("maxIter {i} is outside 1..=4294967295"))
}

/// Decodes `captures`: a non-empty object mapping `$` variables to object selectors.
fn captures(v: &Value) -> JResult<BTreeMap<String, ObjectSelectorAST>> {
    let map = v
        .as_object()
        .ok_or_else(|| "captures must be an object".to_owned())?;
    if map.is_empty() {
        return Err("captures must not be an empty object".to_owned());
    }
    map.iter()
        .map(|(k, s)| {
            check_bound_var(k)?;
            Ok((k.clone(), ObjectSelectorAST::from_json(s)?))
        })
        .collect()
}

/// A decoder of one op's members.
type TakeFn = fn(&mut Obj<'_>) -> JResult<Instruction>;

/// The decoder of an op whose members hold instruction lists (directly or through modes), if
/// `op` is one. These are the only ops on the recursion path of a nested instruction tree; each
/// has its own small function so that one nesting level costs a small stack frame even in
/// unoptimised builds.
fn nested_decoder(op: &str) -> Option<TakeFn> {
    Some(match op {
        "CREATE_DELAYED_TRIGGER" => take_delayed_trigger,
        "REFLEXIVE_TRIGGER" => take_reflexive_trigger,
        "IF" => take_if,
        "FOR_EACH" => take_for_each,
        "CHOOSE_FROM" => take_choose_from,
        "FOLLOW_MOVE" => take_follow_move,
        "FOLLOW_DAMAGE" => take_follow_damage,
        "LIBRARY_UNTIL" => take_library_until,
        "RANDOM_TRIAL" => take_random_trial,
        "DEAL_DAMAGE_GROUP" => take_damage_group,
        "REPEAT" => take_repeat,
        "REPEAT_WHILE" => take_repeat_while,
        "MAY" => take_may,
        "UNLESS" => take_unless,
        "CHOOSE_MODE" => take_choose_mode,
        _ => return None,
    })
}

/// Decodes the members of the instruction whose `op` is `op` (everything but `op`).
fn take_op(o: &mut Obj<'_>, op: &str) -> JResult<Instruction> {
    match nested_decoder(op) {
        Some(take) => take(o),
        None => take_flat(o, op),
    }
}

/// `CREATE_DELAYED_TRIGGER` (CR 603.7).
fn take_delayed_trigger(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::CreateDelayedTrigger {
        targets: crate::ability::opt_trigger_targets(o)?,
        trigger: req(o, "trigger")?,
        effect: instrs(o, "effect")?,
        captures: o.opt("captures")?.map(captures).transpose()?,
        // `uses` stands in place of `oneShot`: strict decoding refuses both together.
        one_shot: !o.has("uses") && bool_of(o.req("oneShot")?, "oneShot")?,
        this_turn: opt_bool(o, "thisTurn")?,
        duration: opt(o, "duration")?,
        terms: {
            let terms = super::DelayedTerms {
                uses: o.opt("uses")?.map(|v| u32_of(v, "uses")).transpose()?,
                player: opt(o, "player")?,
                intervening_if: opt(o, "interveningIf")?,
                not_this_turn: opt_bool(o, "notThisTurn")?,
                boon: opt_bool(o, "boon")?,
                or_triggers: (o.opt("orTriggers")?)
                    .map(|v| {
                        array_of(v, "orTriggers")?
                            .iter()
                            .map(crate::ability::Trigger::from_json)
                            .collect::<JResult<Vec<_>>>()
                    })
                    .transpose()?,
            };
            (terms != super::DelayedTerms::default()).then(|| Box::new(terms))
        },
    })
}

/// `REFLEXIVE_TRIGGER` (CR 603.12).
fn take_reflexive_trigger(o: &mut Obj<'_>) -> JResult<Instruction> {
    let payment = opt_costs(o, "payment")?;
    // Leave a conflicting ifActionTaken unconsumed so strict decoding
    // rejects both fields together, even when one list is empty.
    let if_action_taken = if payment.is_some() {
        vec![]
    } else {
        instrs(o, "ifActionTaken")?
    };
    let modes = (o.opt("modes")?)
        .map(crate::ability::ModeSetAST::from_json)
        .transpose()?
        .map(Box::new);
    // With modes, `targets` and `effect` are those of the modes; strict decoding refuses others.
    let (targets, effect) = match &modes {
        Some(_) => (None, vec![]),
        None => (
            crate::ability::opt_trigger_targets(o)?,
            instrs(o, "effect")?,
        ),
    };
    Ok(Instruction::ReflexiveTrigger {
        targets,
        payment,
        if_action_taken,
        effect,
        modes,
    })
}

/// `IF`.
fn take_if(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::If {
        cond: req(o, "cond")?,
        then: instrs(o, "then")?,
        otherwise: match o.opt("else")? {
            Some(e) => Some(instr_list(e, "else")?),
            None => None,
        },
    })
}

/// `DEAL_DAMAGE_GROUP`.
fn take_damage_group(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::DealDamageGroup {
        body: instrs(o, "body")?,
    })
}

/// An optional member that is `true` or absent.
fn only_true(o: &mut Obj<'_>, key: &'static str) -> JResult<bool> {
    match opt_bool(o, key)? {
        Some(false) => Err(format!("{key} is true or absent")),
        given => Ok(given.is_some()),
    }
}

/// `RANDOM_TRIAL`.
fn take_random_trial(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::RandomTrial {
        player: req(o, "player")?,
        action: req(o, "action")?,
        sides: o
            .opt("sides")?
            .map(|v| {
                NonZeroU32::new(u32_of(v, "sides")?)
                    .ok_or_else(|| "sides must be positive".to_owned())
            })
            .transpose()?,
        count: opt(o, "count")?,
        until_loss: opt_bool(o, "untilLoss")?,
        uncalled: opt_bool(o, "uncalled")?,
        keep: opt(o, "keep")?,
        modifier: opt(o, "modifier")?,
        body: o
            .opt("body")?
            .map(|b| instr_list(b, "body"))
            .transpose()?
            .unwrap_or_default(),
    })
}

/// `LIBRARY_UNTIL`.
fn take_library_until(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::LibraryUntil {
        combined: opt_bool(o, "combined")?,
        player: req(o, "player")?,
        filter: req(o, "filter")?,
        count: opt(o, "count")?,
        exile: opt_bool(o, "exile")?,
        body: instrs(o, "body")?,
    })
}

/// `FOLLOW_DAMAGE`.
fn take_follow_damage(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::FollowDamage {
        players: only_true(o, "players")?,
        bind: string(o, "bind")?,
        body: instrs(o, "body")?,
    })
}

/// `FOLLOW_MOVE`.
fn take_follow_move(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::FollowMove {
        before: opt(o, "before")?,
        controller_bind: opt_string(o, "controllerBind")?,
        previous_bind: opt_string(o, "previousBind")?,
        bind_hidden: opt_bool(o, "bindHidden")?,
        arrived_in: opt(o, "arrivedIn")?,
        every_player: only_true(o, "everyPlayer")?,
        bind: string(o, "bind")?,
        body: instrs(o, "body")?,
    })
}

/// `CHOOSE_FROM`.
fn take_choose_from(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::ChooseFrom {
        each_chooser: opt_string(o, "eachChooser")?,
        also_choose: o
            .opt("alsoChoose")?
            .map(|v| non_empty_vec(v, "alsoChoose"))
            .transpose()?,
        start_with_controller: opt_bool(o, "startWithController")?,
        each: only_true(o, "each")?,
        pile_chooser: opt(o, "pileChooser")?,
        choice: req(o, "choice")?,
        bind: string(o, "bind")?,
        body: instrs(o, "body")?,
    })
}

fn optional_binding(o: &mut Obj<'_>) -> JResult<Option<String>> {
    let bind = match o.opt("bind")? {
        Some(b) => {
            let s = str_of(b, "bind")?;
            check_bound_var(s)?;
            Some(s.to_owned())
        }
        None => None,
    };
    Ok(bind)
}

/// `FOR_EACH`.
fn take_for_each(o: &mut Obj<'_>) -> JResult<Instruction> {
    let iterator = req(o, "iterator")?;
    let bind = optional_binding(o)?;
    Ok(Instruction::ForEach {
        iterator,
        bind,
        include_gone: only_true(o, "includeGone")?,
        body: instrs(o, "body")?,
    })
}

/// `REPEAT`.
fn take_repeat(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::Repeat {
        with_x: opt(o, "withX")?,
        times: req(o, "times")?,
        body: instrs(o, "body")?,
    })
}

/// `REPEAT_WHILE` (`maxIter` required).
fn take_repeat_while(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::RepeatWhile {
        cond: req(o, "cond")?,
        max_iter: max_iter(o.req("maxIter")?)?,
        body: instrs(o, "body")?,
    })
}

/// `MAY`.
fn take_may(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::May {
        player: req(o, "player")?,
        bind: optional_binding(o)?,
        body: instrs(o, "body")?,
    })
}

/// `UNLESS`: "\[A\] unless \[B\]" counts as mandatory for loop detection only if no player
/// chooses to pay B (CR 733.6).
fn take_unless(o: &mut Obj<'_>) -> JResult<Instruction> {
    let if_paid = o
        .opt("ifPaid")?
        .map(|items| instr_list(items, "ifPaid"))
        .transpose()?;
    let body = crate::ability::vec_of(o.req("body")?, "body", if_paid.is_none())?;
    let mana_cost_of = opt(o, "manaCostOf")?;
    Ok(Instruction::Unless {
        mandatory: opt_bool(o, "mandatory")?,
        unpaid_bind: opt_string(o, "unpaidBind")?,
        first_payer: opt_string(o, "firstPayer")?,
        cost_x: opt(o, "costX")?,
        cost_times: opt(o, "costTimes")?,
        payer: req(o, "payer")?,
        cost: crate::ability::vec_of(o.req("cost")?, "cost", mana_cost_of.is_none())?,
        mana_cost_of,
        mana_cost_less: o
            .opt("reduceGeneric")?
            .map(|n| u32_of(n, "reduceGeneric"))
            .transpose()?,
        body,
        if_paid,
    })
}

/// `CHOOSE_MODE`.
fn take_choose_mode(o: &mut Obj<'_>) -> JResult<Instruction> {
    Ok(Instruction::ChooseMode {
        hidden: opt_bool(o, "hidden")?,
        random: opt_bool(o, "random")?,
        chooser: req(o, "chooser")?,
        min: u32_of(o.req("min")?, "min")?,
        max: u32_of(o.req("max")?, "max")?,
        modes: non_empty_vec(o.req("modes")?, "modes")?,
    })
}

/// The member `entryCounters` of an entry: the number of counters by kind.
fn entry_counters(
    o: &mut Obj<'_>,
) -> JResult<Option<BTreeMap<String, crate::expr::ValueExpressionAST>>> {
    o.opt("entryCounters")?
        .map(|v| {
            v.as_object()
                .ok_or_else(|| "entryCounters must be an object".to_owned())?
                .iter()
                .map(|(k, v)| Ok((k.clone(), crate::expr::ValueExpressionAST::from_json(v)?)))
                .collect()
        })
        .transpose()
}

/// Decodes the members of an op outside the set that [`nested_decoder`] handles.
#[inline(never)]
fn take_flat(o: &mut Obj<'_>, op: &str) -> JResult<Instruction> {
    use Instruction as I;
    Ok(match op {
        // Zones
        "DRAW" => I::Draw {
            player: req(o, "player")?,
            count: req(o, "count")?,
        },
        "MILL" => I::Mill {
            player: req(o, "player")?,
            count: req(o, "count")?,
        },
        "DISCARD" => I::Discard {
            player: req(o, "player")?,
            count: req(o, "count")?,
            choice: opt(o, "choice")?,
        },
        "MOVE" => I::Move {
            attached_to: opt(o, "attachedTo")?,
            entry_counters: entry_counters(o)?,
            attacking: opt(o, "attacking")?,
            face_down_as: opt(o, "faceDownAs")?,
            enter_as: opt(o, "enterAs")?,
            objects: req(o, "objects")?,
            to_zone: req(o, "toZone")?,
            position: opt(o, "position")?,
            face_down: opt_bool(o, "faceDown")?,
            tapped: opt_bool(o, "tapped")?,
            under_control_of: opt(o, "underControlOf")?,
            transformed: opt_bool(o, "transformed")?,
            choice: opt(o, "choice")?,
        },
        "SEARCH_LIBRARY" => I::SearchLibrary {
            attached_to: opt(o, "attachedTo")?,
            entry_counters: entry_counters(o)?,
            face_down: opt_bool(o, "faceDown")?,
            link_id: opt_string(o, "linkId")?,
            different_names: opt_bool(o, "differentNames")?,
            shares: opt_string(o, "shares")?,
            max_total_mana_value: opt(o, "maxTotalManaValue")?,
            one_of_each: o
                .opt("oneOfEach")?
                .map(|v| non_empty_vec(v, "oneOfEach"))
                .transpose()?,
            named_as_each: opt(o, "namedAsEach")?,
            aura_for: opt(o, "auraFor")?,
            remainder_zone: opt(o, "remainderZone")?,
            split_chooser: opt(o, "splitChooser")?,
            split_count: o
                .opt("splitCount")?
                .map(|n| u32_of(n, "splitCount"))
                .transpose()?,
            remainder_tapped: opt_bool(o, "remainderTapped")?,
            shuffle_first: opt_bool(o, "shuffleFirst")?,
            include_graveyard: opt_bool(o, "includeGraveyard")?,
            include_hand: opt_bool(o, "includeHand")?,
            under_control_of: opt(o, "underControlOf")?,
            tapped: opt_bool(o, "tapped")?,
            reveal: opt_bool(o, "reveal")?,
            player: req(o, "player")?,
            selector: req(o, "selector")?,
            count: req(o, "count")?,
            to_zone: req(o, "toZone")?,
            position: opt(o, "position")?,
            choice: opt(o, "choice")?,
        },
        "SHUFFLE" => I::Shuffle {
            player: req(o, "player")?,
        },
        "REVEAL" => I::Reveal {
            objects: req(o, "objects")?,
            to: opt(o, "to")?,
            choice: opt(o, "choice")?,
        },
        "LOOK_AT" => I::LookAt {
            objects: req(o, "objects")?,
            player: req(o, "player")?,
        },
        "PUT_ON_TOP_OR_BOTTOM" => I::PutOnTopOrBottom {
            objects: req(o, "objects")?,
            player: req(o, "player")?,
            choice: opt(o, "choice")?,
        },
        "EXILE_UNTIL" => I::ExileUntil {
            objects: req(o, "objects")?,
            duration: req(o, "duration")?,
            face_down: opt_bool(o, "faceDown")?,
            host: opt(o, "whileOnBattlefield")?,
        },
        "PLAY_PERMISSION_GRANT" => I::PlayPermissionGrant {
            limit: o.opt("limit")?.map(max_iter).transpose()?,
            until_next_grant: opt_bool(o, "untilNextGrant")?,
            enters_tapped: opt_bool(o, "entersTapped")?,
            only_if: opt(o, "onlyIf")?.map(Box::new),
            objects: req(o, "objects")?,
            duration: req(o, "duration")?,
            who: req(o, "who")?,
            also_as: opt_string(o, "alsoAs")?,
            exile_on_graveyard: opt_bool(o, "exileOnGraveyard")?,
        },
        // Damage and life
        "DEAL_DAMAGE" => I::DealDamage {
            source: req(o, "source")?,
            recipients: req(o, "recipients")?,
            amount: req(o, "amount")?,
            unpreventable: opt_bool(o, "unpreventable")?,
            divided: opt_bool(o, "divided")?,
            excess_to: opt(o, "excessTo")?,
            choice: opt(o, "choice")?,
        },
        "FIGHT" => I::Fight {
            first: req(o, "first")?,
            second: req(o, "second")?,
        },
        "BITE" => I::Bite {
            source: req(o, "source")?,
            target: req(o, "target")?,
        },
        "GAIN_LIFE" => I::GainLife {
            player: req(o, "player")?,
            amount: req(o, "amount")?,
        },
        "LOSE_LIFE" => I::LoseLife {
            player: req(o, "player")?,
            amount: req(o, "amount")?,
        },
        "SET_LIFE" => I::SetLife {
            player: req(o, "player")?,
            amount: req(o, "amount")?,
        },
        "PREVENT" => I::Prevent {
            duration: req(o, "duration")?,
            source: opt(o, "source")?,
            recipients: opt(o, "recipients")?,
            amount: opt(o, "amount")?,
            combat_only: opt_bool(o, "combatOnly")?,
            choose_source: opt_bool(o, "chooseSource")?,
            next_time: opt_bool(o, "nextTime")?,
            live_groups: opt_bool(o, "liveGroups")?,
            include_controller: opt_bool(o, "includeController")?,
            gain_prevented_life: opt_bool(o, "gainPreventedLife")?,
            divided: opt_bool(o, "divided")?,
        },
        "DESTROY" => I::Destroy {
            objects: req(o, "objects")?,
            no_regeneration: opt_bool(o, "noRegeneration")?,
        },
        "SACRIFICE" => I::Sacrifice {
            player: req(o, "player")?,
            selector: req(o, "selector")?,
            count: req(o, "count")?,
            choice: opt(o, "choice")?,
        },
        "REDIRECT_DAMAGE" => I::RedirectDamage {
            from: req(o, "from")?,
            to: req(o, "to")?,
            duration: req(o, "duration")?,
            amount: opt(o, "amount")?,
            live_group: only_true(o, "liveGroup")?,
            optional: only_true(o, "optional")?,
        },
        "EXCHANGE_LIFE" => I::ExchangeLife {
            first: req(o, "first")?,
            second: req(o, "second")?,
        },
        "REMOVE_FROM_COMBAT" => I::RemoveFromCombat {
            objects: req(o, "objects")?,
            unblocks: only_true(o, "unblocks")?,
        },
        "BECOME_BLOCKED" => I::BecomeBlocked {
            objects: req(o, "objects")?,
            by: opt(o, "by")?,
        },
        "PUT_STICKER" => I::PutSticker {
            objects: req(o, "objects")?,
            kind: opt(o, "kind")?,
        },
        "REGENERATE" => I::Regenerate {
            objects: req(o, "objects")?,
            then: match o.opt("then")? {
                Some(v) => Some(instr_list(v, "then")?),
                None => None,
            },
        },
        "COUNTER_SPELL" => I::CounterSpell {
            abilities: opt(o, "abilities")?,
            destination: opt(o, "destination")?,
            generic_unless: opt(o, "genericUnless")?,
            objects: req(o, "objects")?,
            unless: opt_costs(o, "unless")?,
            remember_sources: opt_string(o, "rememberSources")?,
        },
        // Counters and tokens
        "PUT_COUNTERS" => I::PutCounters {
            maximum_total: o
                .opt("maximumTotal")?
                .map(|n| u32_of(n, "maximumTotal"))
                .transpose()?,
            up_to: only_true(o, "upTo")?,
            divided: opt_bool(o, "divided")?,
            objects: req(o, "objects")?,
            kind: crate::expr::counter_kind(o.req("kind")?)?,
            count: req(o, "count")?,
        },
        "REMOVE_COUNTERS" => I::RemoveCounters {
            objects: req(o, "objects")?,
            kind: crate::expr::counter_kind(o.req("kind")?)?,
            count: req(o, "count")?,
        },
        "REMOVE_SELECTED_COUNTERS" => I::RemoveSelectedCounters {
            objects: req(o, "objects")?,
            kind: opt_string(o, "kind")?,
            count: opt(o, "count")?,
            up_to: opt_bool(o, "upTo")?,
        },
        "COPY_COUNTERS" => {
            let each = o
                .opt("each")?
                .map(|n| match u32_of(n, "each")? {
                    0 => Err("each must be at least 1".to_owned()),
                    n => Ok(n),
                })
                .transpose()?;
            let from = opt(o, "from")?;
            let or_remove = opt_bool(o, "orRemove")?;
            if or_remove.is_some_and(|flag| !flag || each.is_none() || from.is_some()) {
                return Err("orRemove is true or absent, and needs each without from".to_owned());
            }
            I::CopyCounters {
                each,
                or_remove: or_remove.is_some(),
                from,
                objects: req(o, "objects")?,
                kind: opt_string(o, "kind")?,
            }
        }
        "MOVE_COUNTERS" => I::MoveCounters {
            from: req(o, "from")?,
            to: req(o, "to")?,
            kind: crate::expr::counter_kind(o.req("kind")?)?,
            count: req(o, "count")?,
        },
        "PROLIFERATE" => I::Proliferate {
            choice: opt(o, "choice")?,
        },
        "CREATE_TOKEN" => I::CreateToken {
            token: TokenSource::take_from(o)?,
            count: req(o, "count")?,
            modifiers: opt_opaque(o, "modifiers")?,
            controller: opt(o, "controller")?,
        },
        "CREATE_EMBLEM" => I::CreateEmblem {
            player: req(o, "player")?,
            abilities: non_empty_vec(o.req("abilities")?, "abilities")?,
            until_end_of_turn: match opt_bool(o, "untilEndOfTurn")? {
                Some(false) => return Err("untilEndOfTurn is true or absent".into()),
                other => other.is_some(),
            },
            linked_to_source: match opt_bool(o, "linkedToSource")? {
                Some(false) => return Err("linkedToSource is true or absent".into()),
                other => other.is_some(),
            },
        },
        "CREATE_PREDEFINED_TOKEN" => I::CreatePredefinedToken {
            kind: string(o, "kind")?,
            count: opt(o, "count")?,
        },
        "CREATE_COPY_TOKEN" => I::CreateCopyToken {
            count: opt(o, "count")?,
            of: req(o, "of")?,
            except: opt_opaque(o, "except")?,
        },
        "POPULATE" => I::Populate,
        "AMASS" => I::Amass {
            player: opt(o, "player")?,
            n: req(o, "n")?,
            subtype: opt_string(o, "subtype")?,
            remember_as: opt_string(o, "rememberAs")?,
        },
        "INCUBATE" => I::Incubate { n: req(o, "n")? },
        // Stack
        "COPY_SPELL_OR_ABILITY" => I::CopySpellOrAbility {
            objects: req(o, "objects")?,
            new_targets: opt_bool(o, "newTargets")?,
            for_each_target: opt(o, "forEachTarget")?,
            copier: opt(o, "copier")?,
            except: opt_opaque(o, "except")?,
            grants: o
                .opt("grants")?
                .map(|v| non_empty_vec(v, "grants"))
                .transpose()?,
        },
        "CHANGE_TARGETS" => {
            let (new_target, to) = (opt(o, "newTarget")?.map(Box::new), opt(o, "to")?);
            if new_target.is_some() && to.is_some() {
                return Err("CHANGE_TARGETS has newTarget or `to`, not both".into());
            }
            I::ChangeTargets {
                objects: req(o, "objects")?,
                choice: opt(o, "choice")?,
                new_target,
                to,
            }
        }
        "CAST_FROM" => I::CastFrom {
            caster: opt(o, "caster")?,
            lands: opt_bool(o, "lands")?,
            max_spells: opt(o, "maxSpells")?,
            max_mana_value: opt(o, "maxManaValue")?,
            offer: opt(o, "offer")?,
            spell_filter: opt(o, "spellFilter")?,
            exile_on_graveyard: opt_bool(o, "exileOnGraveyard")?,
            spend_as: opt(o, "spendAs")?,
            objects: req(o, "objects")?,
            without_paying: opt_bool(o, "withoutPaying")?,
            alt_cost: opt_costs(o, "altCost")?,
            alt_cost_keyword: opt_string(o, "altCostKeyword")?,
            additional_cost: opt_costs(o, "additionalCost")?,
            transformed: opt_bool(o, "transformed")?,
        },
        // State and designations
        "TAP_OR_UNTAP" => I::TapOrUntap {
            objects: req(o, "objects")?,
            action: req(o, "action")?,
        },
        "TRANSFORM" => I::Transform {
            objects: req(o, "objects")?,
        },
        "CONVERT" => I::Convert {
            objects: req(o, "objects")?,
        },
        "TURN_FACE_UP" => I::TurnFaceUp {
            objects: req(o, "objects")?,
            profile: opt_string(o, "profile")?,
        },
        "TURN_FACE_DOWN" => I::TurnFaceDown {
            objects: req(o, "objects")?,
            profile: {
                let listed: Option<super::FaceDownAs> = opt(o, "faceDownAs")?;
                match (opt_string(o, "profile")?, listed) {
                    (None, Some(listed)) => Some(listed.text()?),
                    (Some(_), Some(_)) => return Err("faceDownAs excludes profile".into()),
                    (Some(p), None) if p.starts_with('{') => {
                        return Err("profile is a name; faceDownAs lists characteristics".into());
                    }
                    (named, None) => named,
                }
            },
        },
        "PHASE_OUT" => {
            let objects = req(o, "objects")?;
            let (until_source_leaves, until_source_untaps) =
                match opt_string(o, "until")?.as_deref() {
                    None => (false, false),
                    Some("SOURCE_LEAVES") => (true, false),
                    Some("SOURCE_LEAVES_OR_UNTAPS") => (true, true),
                    Some(_) => {
                        return Err("PHASE_OUT until can only be SOURCE_LEAVES or \
                                    SOURCE_LEAVES_OR_UNTAPS"
                            .into());
                    }
                };
            let tap_on_phase_in = only_true(o, "tapOnPhaseIn")?;
            if tap_on_phase_in && !until_source_leaves {
                return Err("PHASE_OUT tapOnPhaseIn needs until".into());
            }
            let until_visit_roll = (o.opt("untilVisitRoll")?)
                .map(|n| int_of(n, "untilVisitRoll"))
                .transpose()?;
            if until_visit_roll.is_some_and(|n| until_source_leaves || !(1..6).contains(&n)) {
                return Err("PHASE_OUT untilVisitRoll is 1 to 5, without until".into());
            }
            I::PhaseOut {
                objects,
                until_visit_roll,
                until_source_leaves,
                until_source_untaps,
                tap_on_phase_in,
            }
        }
        "ATTACH" => I::Attach {
            objects: req(o, "objects")?,
            to: req(o, "to")?,
        },
        "GAIN_CONTROL" => I::GainControl {
            objects: req(o, "objects")?,
            duration: req(o, "duration")?,
            player: opt(o, "player")?,
        },
        "EXCHANGE_CONTROL" => I::ExchangeControl {
            first: req(o, "first")?,
            second: req(o, "second")?,
        },
        "GOAD" => I::Goad {
            objects: req(o, "objects")?,
            ends: match opt_bool(o, "ends")? {
                None => false,
                Some(true) => true,
                Some(false) => return Err("GOAD ends is true or left out".into()),
            },
        },
        "SET_DESIGNATION" => I::SetDesignation {
            kind: string(o, "kind")?,
            value: req(o, "value")?,
            to: opt(o, "to")?,
        },
        "CHAOS_ENSUES" => I::ChaosEnsues,
        "VENTURE" => I::Venture,
        "RING_TEMPTS" => I::RingTempts,
        "INCREASE_SPEED" => I::IncreaseSpeed {
            player: req(o, "player")?,
            amount: opt(o, "amount")?,
        },
        "EMPOWER_ALLY" => I::EmpowerAlly { n: req(o, "n")? },
        "MELD" => I::Meld {
            objects: req(o, "objects")?,
        },
        "MUTATE_MERGE" => I::MutateMerge {
            objects: req(o, "objects")?,
            onto: req(o, "onto")?,
        },
        "MANIFEST" => I::Manifest {
            player: opt(o, "player")?,
            objects: req(o, "objects")?,
            shuffled: only_true(o, "shuffled")?,
            tapped: only_true(o, "tapped")?,
        },
        "CLOAK" => I::Cloak {
            player: opt(o, "player")?,
            objects: req(o, "objects")?,
            shuffled: only_true(o, "shuffled")?,
            tapped: only_true(o, "tapped")?,
        },
        "EXPLORE" => I::Explore {
            objects: req(o, "objects")?,
        },
        "CONNIVE" => I::Connive {
            objects: req(o, "objects")?,
            n: opt(o, "n")?,
        },
        "DISCOVER" => I::Discover { n: req(o, "n")? },
        "BLIGHT" => I::Blight {
            n: req(o, "n")?,
            player: opt(o, "player")?,
        },
        "WATERBEND" => I::Waterbend {
            cost: costs(o, "cost")?,
        },
        // Continuous effects. No sameAsLayer cross-check here (docs/DECISIONS.md "#14 FP-013 —
        // No lock-in cross-check inside CREATE_CONTINUOUS_EFFECT"); absent lockAffectedSet
        // means true, and false is rejected when any effect is CHAR (CR 611.2c).
        "CREATE_CONTINUOUS_EFFECT" => {
            let effects: Vec<crate::ability::StaticEffect> =
                non_empty_vec(o.req("effects")?, "effects")?;
            let duration = req(o, "duration")?;
            let lock_affected_set = opt_bool(o, "lockAffectedSet")?;
            super::check_lock_in(&effects, lock_affected_set)?;
            I::CreateContinuousEffect {
                effects,
                duration,
                lock_affected_set,
            }
        }
        "VOTE" => I::Vote {
            controller_first: opt_bool(o, "controllerFirst")?,
            voters: req(o, "voters")?,
            voter_bind: opt_string(o, "voterBind")?,
            choice: req(o, "choice")?,
            store: string(o, "store")?,
        },
        "REMEMBER" => I::Remember {
            key: string(o, "key")?,
            into: req(o, "into")?,
            source: RememberSource::take_from(o)?,
        },
        "NATIVE_EFFECT" => I::NativeEffect(NativeEffectAST::take_from(o)?),
        other => return Err(format!("unknown instruction op {other:?}")),
    })
}

impl FromJson for Instruction {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "instruction")?;
        let op = str_of(o.req("op")?, "op")?;
        let out = take_op(&mut o, op)?;
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}
