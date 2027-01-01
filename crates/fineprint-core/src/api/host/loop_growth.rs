// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Chains of state-based actions in which only numbers grow (REQ-LOOP-001; CR 104.4b, 704.3;
//! docs/DECISIONS.md "#422 — Endless chains of state-based actions", decision 1).
//!
//! A run of checks is a mandatory loop when a check starts from the same position as an earlier
//! one of the run, apart from life totals that grew and counters without a meaning in the rules,
//! and nothing that functions reads such a number ([`super::loop_reads`]). In doubt it is not.
use super::*;
use crate::events::CounterTarget;
use crate::loops::{GrowthRun, LoopComponents, LoopDraw, Seen, rules_relevant_hash};
use fineprint_dsl::ability::AbilityAST;
use std::collections::BTreeSet;

/// The counter kinds outside the vocabulary that the rules read, or that a cost or a procedure of
/// the rules names: CR 107.14 (energy), 107.17a (ticket), 702.24a (age), 702.32a (fade), 702.62a,
/// 702.63a and 702.176a (time), 702.87a and 711.2a (level), 704.5s (lore). "Experience" isn't
/// cleared, so it stays excluded too.
const RULES_KINDS: [&str; 8] = [
    "age",
    "energy",
    "experience",
    "fade",
    "level",
    "lore",
    "ticket",
    "time",
];

impl World {
    /// [`HeartbeatHost::loop_growth`]. The costly parts run only while nothing but growing
    /// numbers is logged, and the search for a reader once for each position that comes back.
    pub(super) fn judge_growth(
        &self,
        run: &mut GrowthRun,
        request: u64,
        step: u64,
    ) -> Option<LoopDraw> {
        let log = self.events.log();
        let end = log.len() as u64;
        // "Repeating a sequence of events with no way to stop": a question is a way to stop.
        if run.request != Some(request) || run.logged > end {
            run.restart(request, end);
            return None;
        }
        for event in log.batches_since(run.logged).iter().flat_map(|b| &b.events) {
            match self.grown_number(event.instance.event()) {
                None => {
                    run.restart(request, end);
                    return None;
                }
                Some(Some(kind)) if !run.kinds.contains(kind) => {
                    run.kinds.insert(kind.to_owned());
                }
                Some(_) => {}
            }
        }
        run.logged = end;
        let hash = self.position_without_growth()?;
        let Some(seen) = run.seen.get_mut(&hash) else {
            run.seen.insert(hash, Seen { step, read: false });
            return None;
        };
        if seen.read {
            return None;
        }
        if self.growth_is_read(&run.kinds) {
            seen.read = true;
            return None;
        }
        Some(LoopDraw {
            hash,
            first_seen_step: seen.step,
            repeated_at_step: step,
        })
    }

    /// Whether `event` only makes a number grow: `Some(None)` for a life total, `Some(Some(kind))`
    /// for counters of a kind without a meaning in the rules on an object.
    fn grown_number<'e>(&self, event: &'e GameEvent) -> Option<Option<&'e str>> {
        match event {
            GameEvent::LifeChange { player: _, delta } => (*delta > 0).then_some(None),
            GameEvent::AddCounters {
                target: CounterTarget::Object(id),
                kind,
                amount,
            } => (*amount > 0 && !self.counter_has_meaning(*id, kind)).then_some(Some(kind)),
            GameEvent::AddCounters {
                target: CounterTarget::Player(_),
                ..
            }
            | GameEvent::ZoneChange { .. }
            | GameEvent::Draw { .. }
            | GameEvent::Damage { .. }
            | GameEvent::RemoveCounters { .. }
            | GameEvent::Tap { .. }
            | GameEvent::Untap { .. }
            | GameEvent::CreateToken { .. }
            | GameEvent::TurnBegins { .. }
            | GameEvent::PhaseBegins { .. }
            | GameEvent::StepBegins { .. }
            | GameEvent::Attach { .. }
            | GameEvent::Unattach { .. }
            | GameEvent::UnattachFrom { .. }
            | GameEvent::BecomeCopy { .. }
            | GameEvent::TurnFaceUp { .. }
            | GameEvent::TurnFaceDown { .. } => None,
        }
    }

    /// CR 122.1a-j and [`RULES_KINDS`]; CR 722.2a, 702.184a: charge counters on a station card.
    /// Spelling variants of such a kind aren't cleared either.
    pub(super) fn counter_has_meaning(&self, id: ObjectId, kind: &str) -> bool {
        let lowered = kind.trim().to_lowercase();
        let first = lowered.split(' ').next().unwrap_or_default();
        lowered.is_empty()
            || lowered.starts_with(['+', '-'])
            || lowered.contains('/')
            || RULES_KINDS.contains(&lowered.as_str())
            || self.vocabulary.counter_kind(&lowered).is_some()
            // CR 122.1b: "as well as any variants of those keywords".
            || self.vocabulary.counter_kind(first).is_some()
            || crate::layers::keyword_counter_keyword(&lowered).is_some()
            || (lowered == "charge" && self.is_station(id))
    }

    /// CR 702.184a, 722.2a. By the layout of a component that players can see, or by the keyword.
    /// A face-down object has neither (CR 708.2, 406.3a), nor does a card in a hand or library
    /// say so: that would tell the players about it (REQ-CORE-004). Nothing reads the counters
    /// there, because both abilities are those of a permanent that has them.
    fn is_station(&self, id: ObjectId) -> bool {
        use fineprint_dsl::card::LayoutBehavior;
        let zone = self.zones.object(id).map(|o| o.zone);
        if matches!(zone, Some(ZoneId::Hand(_) | ZoneId::Library(_))) {
            return false;
        }
        let permanent = self.permanents.get(id);
        // CR 731.2e. A face-up permanent can have face-down components.
        let seen = |card: &CardId| permanent.is_none_or(|p| !p.hidden_parts.contains(card));
        let layout = !self.is_face_down(id)
            && self
                .parts(id)
                .iter()
                .filter(|&card| seen(card))
                .any(|card| {
                    self.defs
                        .get(card)
                        .is_none_or(|d| d.layout == LayoutBehavior::Station)
                });
        layout
            || self.functioning_abilities(id).iter().any(
                |a| matches!(a, AbilityAST::Keyword(k) if k.keyword.eq_ignore_ascii_case("STATION")),
            )
    }

    /// The digest of everything that can decide how the checks go on, without the numbers that
    /// may grow: a life total counts only up to 1, because CR 704.5a reads no more of it, and
    /// counters without a meaning in the rules are left out. Unlike
    /// [`World::loop_position`](super::loop_state) it caps no count, so what is used up one by
    /// one never looks alike; waiting triggers are a set, because what waits can only spare its
    /// source, however often it triggered (CR 704.3, 704.5v; see [`super::loop_reads`]).
    /// The event log and the history are left out as well: what reads them is a reader.
    ///
    /// The digest is compared within one run only and never saved. It holds hidden cards, but
    /// they can't change during a run, so whether two digests are equal says nothing about them.
    fn position_without_growth(&self) -> Option<Digest> {
        let World {
            // The definitions and the format of a match never change during a check.
            catalog: _,
            vocabulary: _,
            defs: _,
            texts: _,
            live: _,
            format: _,
            start: _,
            starting_player: _,
            // Nothing is created or leaves its zone while only numbers grow.
            ids: _,
            lki: _,
            play,
            game,
            zones,
            permanents,
            memories,
            events,
            replacements,
            sba_env,
            turn_state,
            scheduler,
            game_over,
        } = self;
        if game_over.is_some() {
            return None;
        }
        let mut game = game.clone();
        for player in game.turn_order().to_vec() {
            let life = game.player(player)?.life();
            game.player_mut(player)?.set_life(life.min(1));
        }
        let markers = events
            .markers()
            .without_counters(|id, kind| !self.counter_has_meaning(id, kind));
        let mut out = LoopComponents::new();
        // Every part has only ordered containers, so equal values print alike.
        let mut put = |name: &str, value: &dyn std::fmt::Debug| {
            out.insert(name.into(), format!("{value:?}").into_bytes());
        };
        put("zones", zones);
        put("permanents", permanents);
        put("memories", memories);
        put("markers", &markers);
        put(
            "step",
            &(events.phase(), events.step(), events.empty_library_draws()),
        );
        put("replacements", replacements);
        put("sba", sba_env);
        put("turn", &(turn_state, scheduler));
        self.put_play(play, &mut put)?;
        rules_relevant_hash(&game, &out).ok()
    }

    /// The parts of `play` that can decide how the checks go on; `None` after an error.
    fn put_play(
        &self,
        play: &play::Play,
        put: &mut dyn FnMut(&str, &dyn std::fmt::Debug),
    ) -> Option<()> {
        let play::Play {
            // Bookkeeping of the session, the answers and the published events, which no check
            // reads, or which follows from the rest.
            child_checkpoint: _,
            restarts: _,
            deals: _,
            unfinished: _,
            decision: _,
            // Which question the run came from, and what a recorded world adds for the match
            // checkpoint and for forks (CR-098). No check and nothing that a check carries out
            // reads them.
            last_decision: _,
            open: _,
            given: _,
            decided: _,
            viewers: _,
            trigger_modes: _,
            announced: _,
            child_seed: _,
            inline_subgames: _,
            returned_children: _,
            child_losers: _,
            resumed: _,
            reveal_offers: _,
            parent_cards: _,
            nested_departures: _,
            involved: _,
            loop_paused: _,
            opening: _,
            suspended: _,
            injections: _,
            told_injections: _,
            interventions: _,
            checkpoints: _,
            resume: _,
            domain: _,
            cursor: _,
            reversed: _,
            melding: _,
            rules: _,
            costs: _,
            empty: _,
            error,
            waiting,
            inherent,
            hooks,
            variants,
            agenda_reveals,
            ante,
            command,
            digital,
            top_reveals,
            extra_turns,
            lessons,
            brought,
            sticker_sheets,
            chosen_sheets,
            stickers,
            companion_options,
            companions,
            seats_at_turn_start,
            drawn,
            last_players,
            departed,
            color_words,
            delayed_spells,
            sneak,
            own_symbols,
            cost_actions,
            items_ahead,
            previewed,
            life_for_mana,
            activating,
            paying_on_resolution,
            paying_x,
            paying_kicker,
            paying_alternative,
            protected_spells,
            announced_sacrifices,
            spliced,
            read_ahead,
            entry_x,
            grave_count,
            prowl,
            freerunning,
            discarded,
            upkeep_control,
            suspend_haste,
            phased_under,
            previous_casts,
            track_previous_casts,
            cleanup_spells,
            stack_grave_exile,
            stack_grave_library,
            stack_enters_tapped,
            attack_history,
            block_pairs,
            chronicle,
            combat_declarations,
            combat_power,
            attacking_players,
            crimes,
            targeted_by,
            chosen_modes,
            ability_resolutions,
            dilemmas,
            first_combat_finished,
            face_down_effects,
            day_night,
            speed_turn,
            sourceless,
            flips,
            flip_snapshot,
            entry,
            control,
            equip_luminaries,
            injected_replacements,
            injected_layers,
            injected,
            suppress_triggers,
            back_faces,
            play_back,
            combat,
            exiled,
            cast,
            sacrificed,
            died,
            fights,
            entered,
            entered_last,
            assailants,
            turns,
            lands,
            pools,
            used_turn,
            loyalty_again,
            used_game,
            kind_uses,
            loyalty,
            attacked,
            awaken,
            cycling,
            stack,
            nested_cost,
            nested_price,
            nested_x_limit,
            spending,
            permission_price,
            proposals,
            slots,
            target_controllers,
            target_choosers,
            cost_layers,
            delayed_costs,
            knowledge,
            state_triggers,
            state_keys,
            links,
        } = play;
        if error.is_some() {
            return None;
        }
        // CR 603.3b, 704.3. They wait until no state-based action is performed. That one waits can
        // matter (CR 704.5s, 704.5v), but not how many.
        let waiting: BTreeSet<String> = waiting.iter().map(|t| format!("{t:?}")).collect();
        let inherent: BTreeSet<String> = inherent.iter().map(|t| format!("{t:?}")).collect();
        if !sticker_sheets.is_empty() {
            put("stickerSheets", &(sticker_sheets, chosen_sheets));
            if !stickers.is_empty() {
                put("stickerPlacements", stickers);
            }
        }
        put("waiting", &(waiting, inherent));
        put("stack", &(stack, proposals, slots, cost_layers));
        if !target_controllers.is_empty() {
            put("targetControllers", target_controllers);
        }
        if !target_choosers.is_empty() {
            put("targetChoosers", target_choosers);
        }
        put(
            "uses",
            &(used_turn, used_game, loyalty, state_triggers, state_keys),
        );
        if !kind_uses.is_empty() {
            put("kindUses", kind_uses);
        }
        if !loyalty_again.is_empty() {
            put("loyaltyAgain", loyalty_again);
        }
        put(
            "formats",
            &(
                variants,
                agenda_reveals,
                ante,
                command,
                digital,
                top_reveals,
                (lessons, brought),
                extra_turns,
            ),
        );
        put(
            "players",
            &(
                (companion_options, companions, seats_at_turn_start, drawn),
                (last_players, departed, turns, lands, pools, control),
                (day_night, previous_casts, track_previous_casts, speed_turn),
            ),
        );
        put(
            "objects",
            &(
                (
                    (color_words, delayed_spells),
                    sneak,
                    read_ahead,
                    entry_x,
                    grave_count,
                    prowl,
                    freerunning,
                ),
                (discarded, upkeep_control, suspend_haste, phased_under),
                (face_down_effects, sourceless, flips, flip_snapshot, entry),
                (equip_luminaries, back_faces, play_back, combat, exiled),
                (
                    cast,
                    died,
                    (entered, entered_last, assailants, sacrificed),
                    (
                        attacked,
                        (
                            cleanup_spells,
                            stack_grave_exile,
                            stack_grave_library,
                            stack_enters_tapped,
                        ),
                        attack_history,
                        combat_declarations,
                        combat_power,
                        (attacking_players, crimes),
                        targeted_by,
                        (
                            chosen_modes,
                            ability_resolutions,
                            dilemmas,
                            first_combat_finished,
                        ),
                    ),
                    awaken,
                    cycling,
                    knowledge,
                    links,
                ),
            ),
        );
        put(
            "injected",
            &(
                injected_replacements,
                injected_layers,
                injected,
                suppress_triggers,
            ),
        );
        put(
            "costs",
            &(
                (
                    own_symbols,
                    cost_actions,
                    activating,
                    nested_cost,
                    spending,
                    permission_price,
                ),
                (items_ahead, previewed, life_for_mana),
                (
                    paying_on_resolution,
                    paying_x,
                    announced_sacrifices,
                    spliced,
                    delayed_costs,
                ),
            ),
        );
        if !chronicle.is_empty() {
            put("chronicle", chronicle);
        }
        if !fights.is_empty() {
            put("fights", fights);
        }
        if !block_pairs.is_empty() {
            put("block_pairs", block_pairs);
        }
        if nested_price.is_some() {
            put("nested_price", nested_price);
        }
        if nested_x_limit.is_some() {
            put("nested_x_limit", nested_x_limit);
        }
        if !protected_spells.is_empty() {
            put("protected_spells", protected_spells);
        }
        if paying_kicker.is_some() {
            put("paying_kicker", paying_kicker);
        }
        if paying_alternative.is_some() {
            put("paying_alternative", paying_alternative);
        }
        // Counts exactly what remains of shields, delayed triggers and scheduled returns.
        put("hooks", &hooks.lasting());
        Some(())
    }
}
