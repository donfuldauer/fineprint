// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve a single pre-paid spell in an isolated copy of a scenario. Both generated
//! smoke tests and client tests share the same script, targets and resolver as live play.
use super::resolve::Announce;
use super::undefined_x::{MAX_CHOSEN_X, UNDEFINED_X_RULE};
use super::*;
use crate::casting::{ActivateState, CastKind, CastRequest, Proposal};
use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceTarget, ChoiceValue, Status};
use crate::resolve::{EntryKind, ResolveOutcome, StackEntry};
use crate::support::smoke::Wanted;

pub(crate) struct SpellTrial {
    pub(crate) game: GameState,
    pub(crate) zones: Zones,
    pub(crate) ids: IdGenerator<ObjectId>,
    pub(crate) permanents: Permanents,
    pub(crate) memories: MemoryTable,
    pub(crate) lki: LkiStore,
    pub(crate) events: EventState,
    pub(crate) replacements: ReplacementRegistry,
    pub(crate) defs: Arc<BTreeMap<CardId, CardDefinitionDSL>>,
}

/// Who runs a trial. Only a scenario checks state-based actions after the spell, and only a generated
/// one has permanents that did this turn whatever the card on trial asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrialRun {
    Registration,
    Client,
    Generated,
}

/// Why a trial ended without a result.
enum TrialError {
    /// Play would leave out a part of the definition, or stop at a work limit.
    Fault {
        /// The part can't be carried out at all ([`DEFINITION_ERROR`]).
        definition: bool,
        why: String,
    },
    /// Anything else, a state that the trial can't set up included.
    Other(String),
}

impl TrialError {
    fn text(self) -> String {
        match self {
            TrialError::Fault { why, .. } | TrialError::Other(why) => why,
        }
    }
}

impl From<String> for TrialError {
    fn from(why: String) -> Self {
        TrialError::Other(why)
    }
}

impl From<&str> for TrialError {
    fn from(why: &str) -> Self {
        TrialError::Other(why.to_owned())
    }
}

impl SpellTrial {
    /// Run once with instructions, or as a negative control with the same cast and
    /// targets but no effect. A control still makes the same final zone change.
    pub(crate) fn replay(self, control: bool, run: TrialRun) -> Result<Self, String> {
        self.resolve_face(control, 0, &BTreeMap::new(), [], run)
    }

    #[cfg(test)]
    fn resolve(self, control: bool) -> Result<Self, String> {
        self.replay(control, TrialRun::Client)
    }

    pub(crate) fn resolve_face<'a>(
        self,
        control: bool,
        face_index: u32,
        catalog: &BTreeMap<String, CardDefinitionDSL>,
        helpers: impl IntoIterator<Item = (ObjectId, &'a crate::support::smoke::TrialPermanent)>,
        run: TrialRun,
    ) -> Result<Self, String> {
        let world = self.staged(face_index, catalog, helpers, run)?;
        let check_state = run != TrialRun::Registration;
        let prepared = |x| {
            let mut ready = world.clone();
            ready
                .prepare_trial(control, face_index, x)
                .map(|undefined| (ready, undefined))
        };
        // CR 601.2b, 107.3a. An effect does something with X = 1; a target may need X = 0.
        let (ready, announced) = prepared(1).or_else(|error| {
            prepared(0)
                .or_else(|_| {
                    prepared(MAX_CHOSEN_X)
                        .and_then(|(w, free)| free.then_some((w, free)).ok_or(String::new()))
                })
                .map_err(|_| error)
        })?;
        let (state, asked) =
            Self::run_trial(ready, &mut 1, check_state).map_err(TrialError::text)?;
        // CR 107.3f. A live match has to be able to carry out every X that a player can choose.
        if (announced || asked)
            && let Ok((ready, _)) = prepared(MAX_CHOSEN_X)
        {
            let mut x = MAX_CHOSEN_X;
            let result = Self::run_trial(ready, &mut x, check_state);
            result.map_err(|e| format!("with X = {x}: {}", e.text()))?;
        }
        Ok(Self::capture(&state))
    }

    /// REQ-ING-010a, CR 602.2, 603.3. Resolves the script of the spell of this trial as an activated or
    /// triggered ability of `source`, an object in a zone of this kind, with its costs paid, its
    /// condition met and what `setup` says. Gives the fault if play can't carry out its definition, and
    /// nothing if it can or if the trial has no legal target or another state that the ability needs.
    pub(crate) fn resolve_ability<'a>(
        self,
        (source, zone, setup): (ObjectId, ZoneKind, &crate::support::smoke::Setup),
        catalog: &BTreeMap<String, CardDefinitionDSL>,
        helpers: impl IntoIterator<Item = (ObjectId, &'a crate::support::smoke::TrialPermanent)>,
    ) -> Option<String> {
        let world = self
            .staged(0, catalog, helpers, TrialRun::Registration)
            .ok()?;
        // CR 601.2b, 107.3a. As in [`Self::resolve_face`].
        let mut world = [1, 0].into_iter().find_map(|x| {
            let mut ready = world.clone();
            ready.prepare_trial(false, 0, x).ok()?;
            Some(ready)
        })?;
        // What went wrong before has nothing to do with this ability.
        if world.work_fault().is_some() {
            return None;
        }
        let source = world.trial_source(source, zone, setup)?;
        let kind = world.trial_kind(source, setup)?;
        if world.work_fault().is_some() {
            return None;
        }
        let entry = world.play.stack.last_mut()?;
        entry.source = Some(source);
        entry.kind = kind;
        match Self::run_trial(world, &mut 1, false) {
            Err(TrialError::Fault {
                definition: true,
                why,
            }) => Some(why),
            _ => None,
        }
    }

    /// The live world with the spell of this trial on the stack and every helper as its test needs it.
    fn staged<'a>(
        self,
        face_index: u32,
        catalog: &BTreeMap<String, CardDefinitionDSL>,
        helpers: impl IntoIterator<Item = (ObjectId, &'a crate::support::smoke::TrialPermanent)>,
        run: TrialRun,
    ) -> Result<World, String> {
        let [spell] = self.zones.contents(ZoneId::Stack)[..] else {
            return Err("expected one spell".into());
        };
        let card = self.zones.object(spell).ok_or("missing spell")?.card;
        let mut world = self.world(card)?;
        if !catalog.is_empty() {
            Arc::make_mut(&mut world.catalog).extend(catalog.clone());
        }
        world.deem_past_facts();
        for (id, helper) in helpers {
            for (kind, &amount) in &helper.counters {
                world
                    .execute_one(crate::events::GameEvent::AddCounters {
                        target: crate::events::CounterTarget::Object(id),
                        kind: kind.clone(),
                        amount,
                    })
                    .map_err(|e| e.to_string())?;
            }
            world.trial_deeds(id);
            if let Some(hit) = helper.prior_hit(id) {
                world.execute_one(hit).map_err(|e| e.to_string())?;
            }
        }
        // The setup of a generated scenario has installed everything else of its helpers.
        if run == TrialRun::Generated {
            for id in world.zones.contents(ZoneId::Battlefield) {
                world.trial_deeds(id);
            }
            world.trial_blocks();
        }
        world.trial_attacks(spell);
        // A bare registration trial has no scenario phase. Match the
        // exported setup for a spell that ends combat. A client-supplied
        // phase, including a main phase, must always take precedence.
        if run == TrialRun::Registration
            && world.events.phase().is_none()
            && world.events.step().is_none()
            && world
                .face_at(spell, face_index)
                .is_some_and(|face| crate::support::smoke::ends_combat(&face.abilities))
        {
            world
                .execute_one(crate::events::GameEvent::StepBegins {
                    step: crate::events::Step::DeclareBlockers,
                })
                .map_err(|e| e.to_string())?;
        }
        world.trial_name_catalog(card, face_index)?;
        world.trial_supplements(card)?;
        world.play.inline_subgames = true;
        Ok(world)
    }

    fn capture(state: &World) -> Self {
        Self {
            game: state.game.clone(),
            zones: state.zones.clone(),
            ids: state.ids.clone(),
            permanents: state.permanents.clone(),
            memories: state.memories.clone(),
            lki: state.lki.clone(),
            events: state.events.clone(),
            replacements: state.replacements.clone(),
            defs: Arc::clone(&state.defs),
        }
    }

    /// Read a newly entered permanent after applying its continuous effects and counters,
    /// before the scenario host performs state-based actions.
    pub(crate) fn entrant(self, card: CardId) -> Result<crate::interp::ObjectView, String> {
        let object = self.zones.object_of_card(card).ok_or("missing entrant")?;
        crate::interp::InterpEnv::object(&self.world(card)?, object)
            .ok_or_else(|| "cannot evaluate entrant".into())
    }

    /// The live world of this trial of `card`.
    fn world(self, card: CardId) -> Result<World, String> {
        let subject = self.defs.get(&card).ok_or("missing trial subject")?;
        let variants = crate::format::required_variants(subject);
        if variants.len() > 1 {
            return Err("incompatible variant requirements".into());
        }
        let format = crate::format::preset(if let Some(&variant) = variants.first() {
            variant
        } else if self.defs.values().any(crate::format::subgames::requires) {
            "subgame"
        } else if self.defs.values().any(|d| d.digital_only) {
            "digital"
        } else {
            "open-duel"
        })
        .ok_or("missing format preset")?;
        // CR 103.1. The isolated prepaid game skips the pregame choices.
        // Its first seat starts, including when a later trial changes priority.
        let starting_player = self.game.turn_order().first().copied();
        Ok(World {
            catalog: Arc::new(
                self.defs
                    .values()
                    .map(|d| (d.card_def_id.clone(), d.clone()))
                    .collect(),
            ),
            vocabulary: RulesVocabulary::bundled().map_err(|e| e.to_string())?,
            game: self.game,
            zones: self.zones,
            ids: self.ids,
            permanents: self.permanents,
            memories: self.memories,
            lki: self.lki,
            events: self.events,
            replacements: self.replacements,
            defs: self.defs,
            play: Default::default(),
            sba_env: StoredSbaEnvironment::default(),
            texts: Default::default(),
            live: Default::default(),
            format: Arc::new(format),
            start: StartOptions { starting_player },
            starting_player,
            turn_state: TurnState::new(),
            scheduler: None,
            game_over: None,
        })
    }

    /// REQ-ING-008, REQ-ING-010a. Puts the land `object` of `player` onto the battlefield with the
    /// face `face_index` up, as play does, so that its entry rules and static abilities apply once.
    pub(crate) fn enter_land(
        self,
        object: ObjectId,
        player: PlayerId,
        face_index: u32,
        catalog: &BTreeMap<String, CardDefinitionDSL>,
    ) -> Result<Self, String> {
        let card = self.zones.object(object).ok_or("missing land")?.card;
        let mut world = self.world(card)?;
        if !catalog.is_empty() {
            Arc::make_mut(&mut world.catalog).extend(catalog.clone());
        }
        world.trial_name_catalog(card, face_index)?;
        if face_index == 1 {
            world.play.play_back = Some(object);
        }
        let mut session = ChoiceSession::start(world, |world, choices| {
            world.put_onto_battlefield(choices, player, object)
        })
        .map_err(|e| e.explain())?;
        for _ in 0..64 {
            let Some(request) = session.pending() else {
                break;
            };
            let (id, answer) = (request.request_id, request.default_on_timeout.clone());
            session.submit(id, answer).map_err(|e| e.explain())?;
        }
        let Status::Done { state, .. } = session.status() else {
            return Err("land failed to enter within the trial budget".into());
        };
        if let Some(err) = &state.play.error {
            return Err(format!("the land's entry failed: {err:?}"));
        }
        match state.work_fault() {
            Some(fault) => Err(fault.to_owned()),
            None => Ok(Self::capture(state)),
        }
    }

    /// Resolves the prepared spell, and whether that asked for an X, which is `x` then, or the
    /// nearest value that is offered.
    fn run_trial(
        world: World,
        x: &mut u64,
        check_state: bool,
    ) -> Result<(World, bool), TrialError> {
        let mut asked = false;
        // Each choice replay needs its own turn plan, just as in live resolution.
        let mut session = ChoiceSession::start(world, move |world, choices| {
            let active = world
                .game
                .turn()
                .active_player()
                .ok_or_else(|| failure("missing trial active player".into()))?;
            let mut plan = TurnScheduler::new(active);
            plan.next_turn(world.game.turn_order(), &|_| true, false)
                .ok_or_else(|| failure("missing trial turn".into()))?;
            // CR 725.2g. Restore the same segment in the scheduler
            // and the event state. Play consumes the segment before
            // offering priority, so a replay must do the same.
            use crate::turn::{control::PlanItem, steps::Segment};
            let segment = match (world.events.phase(), world.events.step()) {
                (_, Some(step)) => Segment::Step(step),
                (Some(crate::events::Phase::PostcombatMain), _) => Segment::PostcombatMain,
                _ => Segment::PrecombatMain,
            };
            loop {
                match plan.next_item() {
                    Some(PlanItem::Segment(step)) if step == segment => break,
                    None => return Err(failure("trial segment unavailable".into())),
                    _ => (),
                }
            }
            choices.plan = Some(plan);
            let outcome = world.resolve_host_top(choices)?;
            // A response can leave its target and copies on the stack.
            // Drain the complete stack through the same resolver and bound
            // self-replicating scripts independently of the prompt budget.
            for _ in 0..64 {
                if world.play.stack.is_empty() {
                    break;
                }
                world.resolve_host_top(choices)?;
            }
            if !world.play.stack.is_empty() {
                return Err(failure("trial stack budget exhausted".into()));
            }
            // CR 704.3–4. A live replacement can redirect lethal damage's
            // zone change. Check after all instructions, before discarding
            // the live host. Registration separately inspects the entrant
            // at the instant of entry (before state-based actions).
            if check_state && !crate::turn::heartbeat::check_after_resolution(world, choices)? {
                return Err(failure("trial state-based checks did not settle".into()));
            }
            Ok(outcome)
        })
        .map_err(|e| e.explain())?;
        for _ in 0..64 {
            let Some(request) = session.pending() else {
                break;
            };
            let id = request.request_id;
            // The other questions about a number keep their default.
            let answer = if request.reason.cr == UNDEFINED_X_RULE {
                asked = true;
                *x = (*x).max(request.min).min(request.max);
                ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Number(*x as i64),
                }
            } else {
                request.default_on_timeout.clone()
            };
            session.submit(id, answer).map_err(|e| e.explain())?;
        }
        let Status::Done { state, output } = session.status() else {
            return Err("spell failed to resolve within the trial budget".into());
        };
        if let Some(err) = &state.play.error {
            return Err(format!("resolution failed: {err:?}").into());
        }
        // REQ-ING-008. A match leaves out what exceeds a work limit or can't be carried out;
        // registration refuses it.
        if let Some((definition, why)) = state.left_out() {
            return Err(TrialError::Fault {
                definition,
                why: why.to_owned(),
            });
        }
        if !matches!(output, ResolveOutcome::Resolved { .. }) {
            return Err("spell failed to resolve within the trial budget".into());
        }
        if !state.zones.is_empty(ZoneId::Stack) {
            return Err("trial spell remained on stack".into());
        }
        Ok((state.clone(), asked))
    }
}

impl World {
    /// A new permanent of `player` with this definition, for the trial of an ability.
    fn trial_permanent(&mut self, d: &CardDefinitionDSL, player: PlayerId) -> Option<ObjectId> {
        let card = self.game.issue_card_id().ok()?;
        Arc::make_mut(&mut self.defs).insert(card, d.clone());
        let request = MoveRequest::new(ZoneKind::Battlefield);
        let id = self
            .zones
            .create_object(&mut self.ids, card, player, request)
            .ok()?;
        self.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .ok()?;
        self.permanents.enter(id, player, 0).ok()?;
        Some(id)
    }

    /// REQ-ING-010a. Attaches the object `source` of a trial to its host, or moves it onto the stack if
    /// its ability functions there. Gives the object that it is then.
    fn trial_source(
        &mut self,
        source: ObjectId,
        zone: ZoneKind,
        setup: &crate::support::smoke::Setup,
    ) -> Option<ObjectId> {
        let player = self.zones.object(source)?.owner;
        let other = match &setup.host {
            Some(other) => Some(self.trial_permanent(other, player)?),
            None => None,
        };
        if zone == ZoneKind::Stack {
            let request = MoveRequest {
                controller: Some(player),
                ..MoveRequest::new(ZoneKind::Stack)
            };
            let id = self
                .zones
                .move_object(&mut self.ids, source, request)
                .ok()?
                .new;
            self.game
                .stamp_object(id, crate::layers::StampReason::EntersZone)
                .ok()?;
            return Some(id);
        }
        if let Some(host) = other.filter(|_| zone == ZoneKind::Battlefield) {
            let target = crate::permanent::AttachTarget::Permanent(host);
            self.permanents.attach(source, target).ok()?;
        }
        Some(source)
    }

    /// REQ-ING-010a, CR 603.2, 603.3. What the trial's entry on the stack is: an activated ability of
    /// `source`, or a triggered one whose event has the values that its matcher binds.
    fn trial_kind(
        &mut self,
        source: ObjectId,
        setup: &crate::support::smoke::Setup,
    ) -> Option<EntryKind> {
        use crate::triggers::{EventField, PendingTrigger, TriggerOrigin, WaitingTrigger};
        use fineprint_dsl::ability::{FilterValue, Trigger};
        let Some(event) = &setup.event else {
            return Some(EntryKind::Activated);
        };
        let player = self.zones.object(source)?.owner;
        let mut order = self.game.turn_order().iter().copied();
        let opponent = order.find(|&p| p != player)?;
        let subject = match &event.subject {
            None => source,
            Some((d, opposing)) => {
                self.trial_permanent(d, if *opposing { opponent } else { player })?
            }
        };
        let bound = match &event.ability.trigger {
            Trigger::Event(m) => m.bind.clone().unwrap_or_default(),
            Trigger::StateEach { bind, .. } => BTreeMap::from([("object".into(), bind.clone())]),
            Trigger::PhaseStep { .. } | Trigger::State(_) => BTreeMap::new(),
        };
        let number = || EventField::Value(FilterValue::Int(1));
        let colors = bound.get(crate::triggers::COLOR_NUMBERS).cloned();
        let mut bindings: BTreeMap<_, _> = bound
            .into_iter()
            .map(|(field, var)| {
                let value = match field.as_str() {
                    "player" | "controller" | "eventController" | "byPlayer" | "by" | "caster"
                    | "helper" | "defendingPlayer" | "attackingPlayer" => {
                        EventField::Player(player)
                    }
                    "recipient" | "defender" | "causedBy" => EventField::Player(opponent),
                    "amount"
                    | "batchCount"
                    | "totalPower"
                    | "totalToughness"
                    | "hurtPlayers"
                    | "greatestManaValue"
                    | "toBottom"
                    | "highestResult"
                    | "rollTotal"
                    | "castX"
                    | "remaining"
                    | "turnOrdinal"
                    | "targetCount"
                    | "matchingTargets"
                    | "modeCount"
                    | "kickCount"
                    | "earlierInstantsAndSorceries"
                    | "ownEarlierInstantsAndSorceries" => number(),
                    "defenders" => EventField::Players(vec![opponent]),
                    "kind" => EventField::Value(FilterValue::Name("+1/+1".into())),
                    _ => EventField::Object(subject),
                };
                (var, value)
            })
            .collect();
        if let Some(var) = colors {
            for t in crate::mana::ManaType::ALL {
                bindings.insert(crate::triggers::color_number_key(&var, t), number());
            }
        }
        // What the host captures for a step trigger of an attached object.
        if let Some(crate::permanent::AttachTarget::Permanent(host)) =
            self.permanents.attached_to(source)
        {
            bindings.insert("$stepEnchanted".into(), EventField::Object(host));
        }
        // CR 603.5. The trial takes the optional effect.
        let mut ability = event.ability.clone();
        ability.optional = None;
        let waiting = WaitingTrigger {
            source,
            controller: player,
            ability_id: ability.base.ability_id.clone(),
            look_back: None,
            event_indices: vec![],
            bindings,
        };
        let trigger = PendingTrigger::from_waiting(waiting, &ability, TriggerOrigin::Event);
        Some(EntryKind::Triggered(trigger))
    }

    // REQ-ING-010a, CR 201.4. Isolated trials often contain only the subject
    // spell. Supply a public face for each otherwise empty class of card names.
    // No card is added to a zone or to the registered definitions. This keeps
    // the normal resolution choice and its type checks in both trial paths.
    fn trial_name_catalog(&mut self, subject: CardId, face: u32) -> Result<(), String> {
        use fineprint_dsl::ability::{AbilityAST, ReplacementOp};
        use fineprint_dsl::effect::Instruction as I;

        let base = self.defs.get(&subject).ok_or("missing trial subject")?;
        let Some(side) = base.faces.get(face as usize) else {
            return Err("missing trial face".into());
        };
        let mut pending = Vec::new();
        let mut filters = Vec::new();
        for a in &side.abilities {
            if let AbilityAST::Spell(spell) = a {
                pending.extend(&spell.effect);
                if let Some(set) = &spell.modes {
                    pending.extend(set.modes.iter().flat_map(|m| &m.effect));
                }
            }
            // CR 614.1c. A permanent can ask for a name as it enters.
            if let AbilityAST::Replacement(rule) = a {
                filters.extend(rule.replace_with.iter().filter_map(|op| match op {
                    ReplacementOp::Choose { choice, .. } => choice.card_name_type(),
                    _ => None,
                }));
            }
        }
        while let Some(i) = pending.pop() {
            match i {
                I::ChooseFrom { choice, body, .. } => {
                    if let Some(filter) = choice.card_name_type() {
                        filters.push(filter);
                    }
                    pending.extend(body);
                }
                I::If {
                    then, otherwise, ..
                } => {
                    pending.extend(then);
                    pending.extend(otherwise.iter().flatten());
                }
                I::ForEach { body, .. }
                | I::Repeat { body, .. }
                | I::RepeatWhile { body, .. }
                | I::May { body, .. } => pending.extend(body),
                I::Unless { body, if_paid, .. } => {
                    pending.extend(body);
                    pending.extend(if_paid.iter().flatten());
                }
                I::ChooseMode { modes, .. } => pending.extend(modes.iter().flat_map(|m| &m.effect)),
                _ => (),
            }
        }
        for filter in filters {
            if !self.registered_face_names(Some(filter)).is_empty() {
                continue;
            }
            let types = [
                "Artifact",
                "Creature",
                "Land",
                "Enchantment",
                "Instant",
                "Sorcery",
                "Luminary",
                "Battle",
            ];
            let fits = |ty: &str, more: &[&str]| {
                let more: Vec<String> = more.iter().map(|&s| s.to_owned()).collect();
                fineprint_dsl::choice::face_fits(filter, &[ty.to_owned()], &more)
            };
            let supertypes: [&[&str]; 3] = [&[], &["Basic"], &["Legendary"]];
            let Some((ty, more)) = supertypes
                .into_iter()
                .flat_map(|more| types.into_iter().map(move |ty| (ty, more)))
                .find(|(ty, more)| fits(ty, more))
            else {
                continue;
            };
            let mut helper = crate::support::smoke::target(base, ty)?;
            helper.card_def_id.push_str(&format!("-catalog-{ty}"));
            helper.faces[0].supertypes = more.iter().map(|&s| s.to_owned()).collect();
            helper.faces[0].name = format!("Synthetic {ty} Name");
            let helper = helper.seal().map_err(|e| e.to_string())?;
            Arc::make_mut(&mut self.catalog)
                .entry(helper.card_def_id.clone())
                .or_insert(helper);
        }
        Ok(())
    }

    // CR 901.5–6, 904.9, 701.45a, 701.51. Give variant actions real
    // supplementary inputs, without registering any synthetic helper cards.
    fn trial_supplements(&mut self, subject: CardId) -> Result<(), String> {
        use fineprint_dsl::card::LayoutBehavior;
        let active = self
            .game
            .turn()
            .active_player()
            .ok_or("missing trial active player")?;
        let supplements: &[_] = match self.format.format_id.as_str() {
            "world-tour" => &[
                ("Plane", LayoutBehavior::Planar, None),
                ("Plane", LayoutBehavior::Planar, None),
            ],
            "raid-boss" => &[("Scheme", LayoutBehavior::Scheme, None)],
            "carnival" => &[
                ("Artifact", LayoutBehavior::Venue, Some("Venue")),
                ("Artifact", LayoutBehavior::Normal, Some("Device")),
            ],
            _ => return Ok(()),
        };
        for &(kind, layout, subtype) in supplements {
            let base = self.defs.get(&subject).ok_or("missing trial subject")?;
            let mut helper = crate::support::smoke::target(base, kind)?;
            helper.layout = layout;
            if let Some(subtype) = subtype {
                helper.faces[0].subtypes.push(subtype.into());
            }
            let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
            helper.card_def_id.push_str(&format!("-{}", card.get()));
            Arc::make_mut(&mut self.defs).insert(card, helper.seal().map_err(|e| e.to_string())?);
            self.play
                .variants
                .decks
                .entry(active)
                .or_default()
                .push(card);
        }
        self.planar_turn(active)
            .map_err(|e| format!("trial planar setup: {e:?}"))
    }

    // CR 115.5. A pre-paid response needs another spell on the stack.
    // Give the synthetic spell a legal player target so the trial can
    // exercise a change of target as well as a direct copy or counter.
    /// CR 601.2a. The spell comes from the zone `from`, if a target has to have been cast from there.
    fn trial_response_target(
        &mut self,
        p: PlayerId,
        def: CardDefinitionDSL,
        from: Option<ZoneKind>,
    ) -> Result<(), String> {
        let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
        let facts = super::resolve::spell_facts(&def.faces[0]);
        Arc::make_mut(&mut self.defs).insert(card, def);
        let start = MoveRequest::new(from.unwrap_or(ZoneKind::Stack));
        let mut id = self
            .zones
            .create_object(&mut self.ids, card, p, start)
            .map_err(|e| e.to_string())?;
        if from.is_some() {
            id = self
                .move_card(id, ZoneKind::Stack, Some(p), ZoneChangeCause::Other)
                .map_err(|e| format!("trial cast: {e:?}"))?;
        }
        self.play.stack.push(StackEntry {
            id,
            source: Some(id),
            owner: p,
            controller: p,
            kind: EntryKind::Spell(facts),
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        // CR 601.2a. Only a spell that was cast has a zone that it was cast from.
        if from.is_some()
            && let Some(view) = crate::interp::InterpEnv::object(self, id)
        {
            self.play.cast.push((p, view));
        }
        self.trial_cast_order(id);
        Ok(())
    }

    // CR 115.9. Construct a real target announcement for the latest
    // synthetic stack entry. Repeated occurrences use separate slots.
    fn trial_stack_targets(
        &mut self,
        controller: PlayerId,
        source: ObjectId,
        restriction: Option<&fineprint_dsl::ability::StackTargets>,
    ) -> Result<(), String> {
        use fineprint_dsl::{
            ability::{StackTargets, TargetSlotAST},
            expr::{PredicateAST, SelectorFilter},
        };
        let entry = self.play.stack.last().ok_or("missing trial stack entry")?;
        let (id, p) = (entry.id, entry.controller);
        let mut slot = TargetSlotAST {
            x_bound: None,
            single_graveyard: None,
            per_opponent: None,
            per_player: None,
            only_as_chosen: None,
            group: None,
            total: None,
            previous: None,
            stack_kind: None,
            chooser: None,
            stack_targets: None,
            if_cost: None,
            random: None,
            slot: 0,
            min: 1,
            max: 1,
            selector: ObjectSelectorAST::Filter(SelectorFilter {
                predicate: Some(Box::new(PredicateAST::IsPlayer)),
                zones: None,
                count: None,
                ordering: None,
            }),
        };
        let (count, target) = match restriction {
            Some(StackTargets::Source(test)) => {
                use crate::interp::InterpEnv;
                let ctx = environment::context(controller, source);
                let origin = self
                    .zones
                    .contents(ZoneId::Battlefield)
                    .into_iter()
                    .find(|id| {
                        self.object(*id).is_some_and(|o| {
                            crate::interp::eval_predicate_object(self, &ctx, test, &o) == Ok(true)
                        })
                    })
                    .ok_or("missing trial ability source")?;
                let entry = self
                    .play
                    .stack
                    .last_mut()
                    .ok_or("missing trial stack entry")?;
                entry.source = Some(origin);
                if let EntryKind::Triggered(t) = &mut entry.kind {
                    t.source = Some(origin);
                }
                return Ok(());
            }
            Some(StackTargets::Count(n)) if *n > 64 => {
                return Err("trial stack target budget exhausted".into());
            }
            Some(StackTargets::Count(n)) => (*n, ChoiceTarget::Player(p)),
            None => (1, ChoiceTarget::Player(p)),
            Some(StackTargets::Matches(pred) | StackTargets::Only(pred)) => {
                let mut check = slot.clone();
                let ObjectSelectorAST::Filter(filter) = &mut check.selector else {
                    unreachable!()
                };
                filter.predicate = Some(pred.clone());
                let options =
                    self.raw_candidates(&environment::context(controller, source), &check);
                let ctx = environment::context(p, id);
                let mut found = None;
                for current in options {
                    let ObjectSelectorAST::Filter(filter) = &mut slot.selector else {
                        unreachable!()
                    };
                    filter.predicate = Some(Box::new(match current {
                        ChoiceTarget::Player(_) => PredicateAST::IsPlayer,
                        ChoiceTarget::Object(_) => PredicateAST::IsPermanent,
                    }));
                    if self.candidates(&ctx, &slot).contains(&current) {
                        found = Some(current);
                        break;
                    }
                }
                (1, found.ok_or("missing matching inner target")?)
            }
        };
        self.bind(
            id,
            super::resolve::Script {
                slots: (0..count)
                    .map(|i| TargetSlotAST {
                        slot: i,
                        ..slot.clone()
                    })
                    .collect(),
                ..Default::default()
            },
            &vec![vec![target]; count as usize],
        )
        .map_err(|e| format!("trial target binding: {e:?}"))
    }

    // CR 113.9. A real response target with no zone object. Using a
    // synthetic spell here would fail to exercise the ability path.
    fn trial_stack_ability(&mut self, p: PlayerId, triggered: bool) -> Result<(), String> {
        let id = self.ids.issue().map_err(|e| e.to_string())?;
        let kind = if triggered {
            EntryKind::Triggered(crate::triggers::PendingTrigger {
                snapshot: None,
                occurrences: vec![],
                origin: crate::triggers::TriggerOrigin::Event,
                controller: p,
                source: None,
                ability_id: "trial.trigger".into(),
                bindings: BTreeMap::new(),
                optional: false,
                responds_to_trigger: false,
                targets: vec![],
                modes: None,
            })
        } else {
            EntryKind::Activated
        };
        self.play.stack.push(StackEntry {
            id,
            source: None,
            owner: p,
            controller: p,
            kind,
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        Ok(())
    }

    /// CR 606.3. An activated ability on the stack that remembers that it is a loyalty ability of a
    /// luminary.
    fn trial_loyalty_ability(&mut self, p: PlayerId) -> Result<(), String> {
        self.trial_stack_ability(p, false)?;
        let entry = self.play.stack.last().ok_or("missing trial stack entry")?;
        let noted = crate::memory::ChoiceValue::Number(1);
        let record = self.memories.get_mut_or_default(entry.id);
        record.set_choice(super::event_clauses::LUMINARY_LOYALTY, noted);
        Ok(())
    }

    // A trial starts after the cost has been paid. Build an eligible
    // payment in a separate world so the cost's last known attributes
    // are real, but the helper never becomes a target in the scenario.
    // Live casting records the same attributes in payments.rs.
    fn trial_paid_attributes(
        &mut self,
        req: &CastRequest,
        modes: &[u32],
        face_index: u32,
    ) -> Result<(), String> {
        use crate::interp::InterpEnv;
        use fineprint_dsl::{
            ability::CostAST,
            expr::{ValueExpressionAST::Literal, Zone},
        };
        let id = req.object;
        for cost in self.extra_nodes(req, modes, &Default::default()) {
            if matches!(cost.ungrouped(), CostAST::Discard { .. }) {
                self.memories.get_mut_or_default(id).set_choice(
                    super::payments::DISCARDED_VALUE,
                    crate::memory::ChoiceValue::Number(1),
                );
            }
            // Any number of permanents leaves totals.
            if matches!(cost.ungrouped(), CostAST::Sacrifice { .. }) {
                let record = self.memories.get_mut_or_default(id);
                for key in super::payments::SACRIFICE_TOTALS {
                    record.set_choice(key, crate::memory::ChoiceValue::Number(1));
                }
            }
            let (verb, kind, selector) = match &cost {
                CostAST::ReturnToHand { selector } => ("returned", ZoneKind::Battlefield, selector),
                CostAST::Sacrifice {
                    count: Literal(1),
                    selector,
                } => ("sacrificed", ZoneKind::Battlefield, selector),
                CostAST::Discard {
                    count: Literal(1),
                    selector,
                    ..
                } => ("discarded", ZoneKind::Hand, selector),
                CostAST::TapObjects {
                    count: Literal(1),
                    selector,
                } => ("tapped", ZoneKind::Battlefield, selector),
                shown if crate::casting::shown_choice(shown).is_some() => continue,
                CostAST::Reveal { selector } => ("revealed", ZoneKind::Hand, selector),
                CostAST::Behold {
                    selector,
                    exile: false,
                } => ("beheld", ZoneKind::Battlefield, selector),
                CostAST::ExileFromZone {
                    zone,
                    count: Some(Literal(1)),
                    selector,
                    ..
                } => {
                    let from = match zone {
                        Zone::Graveyard => ZoneKind::Graveyard,
                        Zone::Hand => ZoneKind::Hand,
                        Zone::Battlefield => ZoneKind::Battlefield,
                        _ => continue,
                    };
                    ("exiled", from, selector)
                }
                CostAST::RollDie { .. } => {
                    self.memories.get_mut_or_default(id).set_choice(
                        super::payments::ROLLED,
                        crate::memory::ChoiceValue::Number(1),
                    );
                    continue;
                }
                CostAST::RemoveCounters { .. } => {
                    self.memories.get_mut_or_default(id).set_choice(
                        super::payments::COUNTERS_REMOVED,
                        crate::memory::ChoiceValue::Number(0),
                    );
                    continue;
                }
                _ => continue,
            };
            let face = self.face_at(id, face_index).ok_or("missing prepaid face")?;
            let subject = self.zones.object(id).ok_or("missing prepaid subject")?.card;
            // A cost of any card has no condition.
            let any = matches!(selector, ObjectSelectorAST::Filter(f) if f.predicate.is_none());
            let wanted = Wanted::of(selector, &face.text);
            let Some(mut wanted) = wanted.or_else(|| any.then(Wanted::default)) else {
                continue;
            };
            if wanted.types.is_empty() && kind == ZoneKind::Battlefield {
                wanted.types.push("Creature");
            }
            let helper = wanted.off_board(
                self.defs
                    .get(&subject)
                    .ok_or("missing prepaid definition")?,
                true,
            )?;
            let mut payment = self.clone();
            let card = payment.game.issue_card_id().map_err(|e| e.to_string())?;
            Arc::make_mut(&mut payment.defs).insert(card, helper);
            let object = payment
                .zones
                .create_object(&mut payment.ids, card, req.caster, MoveRequest::new(kind))
                .map_err(|e| e.to_string())?;
            if kind == ZoneKind::Battlefield {
                payment
                    .permanents
                    .enter(object, req.caster, 0)
                    .map_err(|e| e.to_string())?;
            }
            let ctx = environment::context(req.caster, id);
            let fits = |payment: &World| {
                crate::interp::select_objects(payment, &ctx, selector)
                    .is_ok_and(|found| found.items.contains(&object))
            };
            if !fits(&payment) {
                // CR 700.9. The cost can ask for a modified permanent.
                if kind != ZoneKind::Battlefield {
                    continue;
                }
                payment
                    .execute_one(GameEvent::AddCounters {
                        target: crate::events::CounterTarget::Object(object),
                        kind: "+1/+1".into(),
                        amount: 1,
                    })
                    .map_err(|e| e.to_string())?;
                if !fits(&payment) {
                    continue;
                }
            }
            let mut view = payment.object(object).ok_or("missing trial payment")?;
            let modified = fineprint_dsl::expr::PredicateAST::HasDesignation {
                kind: "MODIFIED".into(),
            };
            if crate::interp::eval_predicate_object(&payment, &ctx, &modified, &view) == Ok(true) {
                view.designations.insert("Modified".into());
            }
            let record = self.memories.get_mut_or_default(id);
            if verb == "sacrificed" {
                for key in super::payments::SACRIFICE_TOTALS {
                    record.set_choice(key, crate::memory::ChoiceValue::Number(1));
                }
            }
            for (paid, key) in [
                ("sacrificed", super::payments::SACRIFICED_CARD),
                ("sacrificed", super::payments::SACRIFICED_PERMANENT),
                ("exiled", super::payments::EXILED_CARD),
                ("exiled", super::payments::EXILED_PERMANENT),
                ("tapped", super::payments::TAPPED_PERMANENT),
                ("beheld", super::payments::BEHELD_OBJECT),
            ] {
                if verb == paid {
                    record.set_choice(key, crate::memory::ChoiceValue::Number(0));
                }
            }
            for (stat, amount) in [
                ("power", view.power.unwrap_or_default()),
                ("toughness", view.toughness.unwrap_or_default()),
                ("manaValue", view.mana_value),
                (
                    "colorCount",
                    i64::from(view.characteristics.colors.bits().count_ones()),
                ),
            ]
            .into_iter()
            .chain(super::payments::symbols_of(&view))
            {
                record.set_choice(
                    &format!("cost.object.{verb}.{stat}"),
                    crate::memory::ChoiceValue::Number(amount),
                );
            }
            for quality in super::payments::qualities_of(&view) {
                record.set_choice(
                    &format!("cost.object.{verb}.{quality}"),
                    crate::memory::ChoiceValue::Number(1),
                );
            }
        }
        Ok(())
    }

    /// CR 400.7. A card of `owner` that an event of this turn puts from a zone of this kind into the
    /// graveyard.
    fn trial_put_card(
        &mut self,
        owner: PlayerId,
        definition: CardDefinitionDSL,
        kind: ZoneKind,
        cause: ZoneChangeCause,
    ) -> Result<(), String> {
        let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
        Arc::make_mut(&mut self.defs).insert(card, definition);
        let object = self
            .zones
            .create_object(&mut self.ids, card, owner, MoveRequest::new(kind))
            .map_err(|e| e.to_string())?;
        if kind == ZoneKind::Battlefield {
            self.permanents
                .enter(object, owner, 0)
                .map_err(|e| e.to_string())?;
        }
        self.execute_one(GameEvent::ZoneChange {
            object,
            request: MoveRequest::new(ZoneKind::Graveyard),
            cause,
        })
        .map_err(|e| format!("trial move: {e:?}"))
    }

    /// CR 509.1. For a target that has to have blocked or been blocked this turn, records a block of
    /// every creature on the battlefield with one that fits the predicate.
    fn trial_block_pairs(
        &mut self,
        spell: ObjectId,
        face_index: u32,
        predicate: Option<&fineprint_dsl::expr::PredicateAST>,
    ) -> Result<(), String> {
        use crate::interp::InterpEnv;
        use fineprint_dsl::expr::{BlockRole, PredicateAST, SelectorFilter};
        let mut parts = vec![];
        positive_parts(predicate, &mut parts);
        for part in parts {
            let PredicateAST::BlockPairThisTurn { role, with, .. } = part else {
                continue;
            };
            let face = self
                .face_at(spell, face_index)
                .ok_or("missing trial face")?;
            let selector = ObjectSelectorAST::Filter(SelectorFilter {
                predicate: with.clone(),
                zones: None,
                count: None,
                ordering: None,
            });
            let mut wanted = Wanted::of(&selector, &face.text).unwrap_or_default();
            if !wanted.types.contains(&"Creature") {
                wanted.types.push("Creature");
            }
            let subject = self.zones.object(spell).ok_or("missing trial spell")?.card;
            let subject = self.defs.get(&subject).ok_or("missing trial subject")?;
            let other = wanted.off_board(subject, true)?;
            for id in self.zones.contents(ZoneId::Battlefield) {
                let Some(target) = self.object(id) else {
                    continue;
                };
                let types = &target.characteristics.card_types;
                if !types.iter().any(|t| t == "Creature") {
                    continue;
                }
                let mut players = self.game.turn_order().iter().copied();
                let player = players
                    .find(|p| Some(*p) != target.controller)
                    .ok_or("missing trial opponent")?;
                // Its own world has the creature, which is no longer there when the spell is cast.
                let mut past = self.clone();
                let card = past.game.issue_card_id().map_err(|e| e.to_string())?;
                Arc::make_mut(&mut past.defs).insert(card, other.clone());
                let object = past
                    .zones
                    .create_object(
                        &mut past.ids,
                        card,
                        player,
                        MoveRequest::new(ZoneKind::Battlefield),
                    )
                    .map_err(|e| e.to_string())?;
                past.permanents
                    .enter(object, player, 0)
                    .map_err(|e| e.to_string())?;
                let view = past.object(object).ok_or("missing trial creature")?;
                self.play.block_pairs.push(match role {
                    BlockRole::Blocked => (view, target),
                    BlockRole::BlockedBy | BlockRole::Either => (target, view),
                });
            }
        }
        Ok(())
    }

    /// Announces the trial's spell with X = `x`, if one of its costs has an X, and with targets
    /// that are legal then. Returns whether no cost has that X (CR 107.3f).
    fn prepare_trial(&mut self, control: bool, face_index: u32, x: u64) -> Result<bool, String> {
        let [id] = self.zones.contents(ZoneId::Stack)[..] else {
            return Err("expected one spell".into());
        };
        let o = *self.zones.object(id).ok_or("missing spell")?;
        let p = o.controller;
        if face_index == 1 {
            self.play.back_faces.insert(id);
        }
        let req = CastRequest {
            caster: p,
            object: id,
            kind: CastKind::Spell {
                face_index,
                cast_mode: "NORMAL".into(),
            },
        };
        let script = self.script(&req);
        // A legal mode may need no target. Do not put an unrelated spell
        // on the stack just because another mode could respond to one.
        let every: Vec<u32> = (0u32..)
            .take(script.modes.as_ref().map_or(0, |set| set.modes.len()))
            .collect();
        let any_x = self.announced_x(&req, &every, Some(x));
        if !matches!(self.announce_at(&req, any_x), Announce::Legal(_)) {
            let slots = script.slots.iter().chain(
                script
                    .modes
                    .iter()
                    .flat_map(|set| &set.modes)
                    .flat_map(|mode| mode.targets.iter().flatten()),
            );
            let mut responses = BTreeMap::new();
            // A number of targets that the cast settles is settled before the helpers are made.
            let settled = environment::context(p, id);
            let slots: Vec<_> = slots
                .map(|slot| {
                    let mut slot = slot.clone();
                    self.settle_slot(&settled, &mut slot);
                    slot
                })
                .collect();
            for s in slots.iter().filter(|s| {
                s.min > 0
                    && !s
                        .if_cost
                        .is_some_and(|condition| condition.requires_payment())
            }) {
                let ObjectSelectorAST::Filter(f) = &s.selector else {
                    continue;
                };
                use fineprint_dsl::expr::Zone;
                let Some(zones) = &f.zones else { continue };
                if zones.contains(&Zone::Battlefield) {
                    self.trial_block_pairs(id, face_index, f.predicate.as_deref())?;
                }
                let exile = zones.as_slice() == [Zone::Exile];
                let graveyard =
                    exile || !zones.contains(&Zone::Stack) && zones.contains(&Zone::Graveyard);
                if !graveyard && !zones.contains(&Zone::Stack) {
                    continue;
                }
                // CR 606.3. The target is no spell: a loyalty ability of a luminary.
                if matches!(f.predicate.as_deref(),
                    Some(fineprint_dsl::expr::PredicateAST::HasDesignation { kind })
                        if kind == super::event_clauses::LUMINARY_LOYALTY)
                {
                    let mut order = self.game.turn_order().iter().copied();
                    let opponent = order.find(|q| *q != p).ok_or("missing trial opponent")?;
                    for _ in 0..s.min {
                        self.trial_loyalty_ability(opponent)?;
                    }
                    continue;
                }
                let face = self.face_at(id, face_index).ok_or("missing trial face")?;
                let mut wanted = Wanted::of(&s.selector, &face.text).unwrap_or_default();
                wanted.satisfy_group(s.group);
                let mut origin = f.predicate.as_deref().and_then(put_from);
                if !graveyard {
                    let cast = f.predicate.as_deref().and_then(cast_from);
                    origin = cast.map(|zone| (zone, ZoneChangeCause::Other));
                }
                if matches!(origin, Some((ZoneKind::Battlefield, _))) && wanted.types.is_empty() {
                    wanted.types.push("Creature");
                }
                let own = wanted.controlled || wanted.owned;
                // Different slots can share candidates. Within one slot all
                // targets must be distinct, so use the largest minimum.
                let key = s
                    .stack_targets
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let kept = format!("{key:?} {origin:?}");
                let (_, _, count) = responses
                    .entry((wanted, own, (graveyard, exile), s.stack_kind, kept))
                    .or_insert((s.stack_targets.as_ref(), origin, 0u32));
                *count = (*count).max(s.min);
            }
            if responses
                .values()
                .map(|(_, _, n)| u64::from(*n))
                .sum::<u64>()
                > 64
            {
                return Err("trial stack budget exhausted".into());
            }
            for ((wanted, own, (graveyard, exile), stack_kind, _), (restriction, origin, count)) in
                responses
            {
                let opponent = self
                    .game
                    .turn_order()
                    .iter()
                    .copied()
                    .find(|q| *q != p)
                    .ok_or("missing trial opponent")?;
                let caster = if own { p } else { opponent };
                if let Some(scope) = stack_kind {
                    use fineprint_dsl::ability::StackTargetKind as K;
                    if !matches!(scope, K::Spell | K::SpellOrAbility) {
                        for _ in 0..count {
                            self.trial_stack_ability(caster, scope == K::Triggered)?;
                            if restriction.is_some() {
                                self.trial_stack_targets(p, id, restriction)?;
                            }
                        }
                        continue;
                    }
                }
                let subject = self.defs.get(&o.card).ok_or("missing trial subject")?;
                let target = wanted.off_board(subject, graveyard)?;
                for _ in 0..count {
                    if graveyard && let Some((kind, cause)) = origin {
                        self.trial_put_card(caster, target.clone(), kind, cause)?;
                    } else if graveyard {
                        let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
                        self.zones
                            .create_object(
                                &mut self.ids,
                                card,
                                caster,
                                MoveRequest::new(if exile {
                                    ZoneKind::Exile
                                } else {
                                    ZoneKind::Graveyard
                                }),
                            )
                            .map_err(|e| e.to_string())?;
                        Arc::make_mut(&mut self.defs).insert(card, target.clone());
                    } else {
                        self.trial_response_target(caster, target.clone(), origin.map(|(z, _)| z))?;
                        self.trial_stack_targets(p, id, restriction)?;
                    }
                }
            }
        }
        let face = self.face_at(id, face_index).ok_or("missing spell face")?;
        if !matches!(
            self.spell_announce_at(p, id, face, any_x),
            Announce::Legal(_)
        ) {
            return Err("unsupported spell or missing legal targets".into());
        }
        let facts = super::resolve::spell_facts(face);

        let mut ctx = environment::context(p, id);
        let value = |x: Option<u64>| x.and_then(|x| i64::try_from(x).ok());
        let mut modes = Vec::new();
        if let Some(set) = &script.modes {
            // Prefer exercising a mode even when choosing none is legal.
            let count = set.min.max(1).min(set.max) as usize;
            for (index, mode) in set.modes.iter().enumerate() {
                if modes.len() >= count {
                    break;
                }
                let index = u32::try_from(index).map_err(|e| e.to_string())?;
                ctx.x = value(self.announced_x(&req, &[index], any_x));
                if mode.targets.iter().flatten().all(|slot| {
                    slot.if_cost
                        .is_some_and(|condition| condition.requires_payment())
                        || self.spell_candidates(&ctx, slot).len()
                            >= self.slot_bounds(&ctx, slot).0 as usize
                }) {
                    modes.push(index);
                }
            }
            if set.repeats_allowed == Some(true)
                && let Some(last) = modes.last().copied()
            {
                modes.resize(count, last);
            }
            if modes.len() < set.min as usize {
                return Err("no legal modes".into());
            }
        }
        // CR 107.3a. The cast this trial stands for announces X only if one of its costs has one.
        // Its targets, its effect and the check on resolution (CR 608.2b) all use that X.
        let x = self.announced_x(&req, &modes, any_x);
        ctx.x = value(x);
        let undefined = self.announces_undefined_x(&req, &modes);
        self.trial_paid_attributes(&req, &modes, face_index)?;
        let mut script = script.select(&modes);
        // CR 601.2b-c. The regular trial has not announced any optional
        // additional payment. A conditional follower cannot require a
        // second distinct target or displace the first slot's selection.
        script.freeze_optional_targets(false);
        let mut targets = Vec::new();
        for (slot_index, slot) in script.slots.iter().enumerate() {
            let (min, max) = self.slot_bounds(&ctx, slot);
            let mut candidates = self.spell_candidates(&ctx, slot);
            candidates.sort_by_key(|t| matches!(t,ChoiceTarget::Player(q) if *q==p));
            if slot.per_seat() {
                let groups = self.controller_groups(&candidates, None);
                let expected = self.seat_target_count(slot, p, groups.len());
                if min > 0 && groups.len() != expected {
                    return Err("missing a legal target for an opponent".into());
                }
                targets.push(
                    groups
                        .into_iter()
                        .filter_map(|g| g.first().copied())
                        .collect(),
                );
                continue;
            }
            if slot.previous.is_some() {
                let Some(i) = slot_index.checked_sub(1) else {
                    return Err("missing prior target".into());
                };
                let start = crate::choice::TargetSlot::related_from(
                    |j| script.slots.get(j).and_then(|s| s.previous),
                    slot_index,
                );
                if start < i {
                    // CR 115.3. A chain of targets that all differ.
                    let chain = |least: u32| -> Vec<_> {
                        (start..=slot_index)
                            .map(|j| {
                                let slot = &script.slots[j];
                                let (min, max) = self.slot_bounds(&ctx, slot);
                                let min = if j == slot_index { least } else { min };
                                crate::choice::TargetSlot {
                                    min: u64::from(min),
                                    max: u64::from(max),
                                    legal: self.spell_candidates(&ctx, slot),
                                    current: vec![],
                                    groups: vec![],
                                    previous: slot.previous.filter(|_| j > start),
                                    distinct_groups: false,
                                    constraint: None,
                                }
                            })
                            .collect()
                    };
                    let found = [min.max(1).min(max), min]
                        .into_iter()
                        .find_map(|n| crate::choice::TargetSlot::minimum_answer(&chain(n)))
                        .ok_or("no compatible targets")?;
                    targets.truncate(start);
                    targets.extend(found);
                    continue;
                }
                let prior = &script.slots[i];
                let s = crate::choice::TargetSlot {
                    min: u64::from(min),
                    max: u64::from(max),
                    legal: candidates,
                    current: vec![],
                    groups: self.target_partitions(slot, &self.spell_candidates(&ctx, slot)),
                    previous: slot.previous,
                    distinct_groups: false,
                    constraint: None,
                };
                let (first, second) = self
                    .spell_candidates(&ctx, prior)
                    .into_iter()
                    .filter_map(|target| {
                        let mut selected: Vec<_> = s
                            .legal
                            .iter()
                            .copied()
                            .filter(|item| s.follows(Some(&[target]), &[*item]))
                            .collect();
                        selected.truncate(min.max(1).min(max) as usize);
                        (selected.len() >= min as usize && s.follows(Some(&[target]), &selected))
                            .then_some((target, selected))
                    })
                    .max_by_key(|(_, selected)| selected.len())
                    .ok_or_else(|| "no compatible targets".to_owned())?;
                targets[i] = vec![first];
                targets.push(second);
                continue;
            }
            if let Some(crate::choice::TargetConstraint::Total {
                max: cap, values, ..
            }) = self.slot_constraint(slot, candidates.iter().copied(), ctx.x)
            {
                // CR 601.2c. The default probe picks at most one for
                // these optional slots. It must fit on its own.
                candidates.retain(|t| values.get(t).is_some_and(|n| *n <= cap));
            }
            if slot.group.is_some() && slot.distinct_groups() {
                candidates = self
                    .target_partitions(slot, &candidates)
                    .into_iter()
                    .filter_map(|g| g.into_iter().next())
                    .collect();
            } else if slot.single_graveyard == Some(true) || slot.group.is_some() {
                candidates = self
                    .target_partitions(slot, &candidates)
                    .into_iter()
                    .find(|g| g.len() >= min as usize)
                    .unwrap_or_default();
            }
            candidates.truncate(min.max(1).min(max) as usize);
            if candidates.len() < min as usize {
                return Err("no legal targets".into());
            }
            targets.push(candidates);
        }
        if control {
            script.effect.clear();
        }
        self.play.stack.push(StackEntry {
            id,
            source: Some(id),
            controller: p,
            owner: o.owner,
            kind: EntryKind::Spell(facts),
            targets: vec![],
            instructions: vec![],
            has_intervening_if: false,
        });
        if x.is_some() {
            let mut proposal = Proposal::default();
            proposal.costs.x = x;
            let history = self.base_history(&req, id, &proposal);
            self.memories
                .get_mut_or_default(id)
                .set_spell_history(history);
            self.play.proposals.insert(id, proposal);
        }
        self.bind(id, script, &targets)
            .map_err(|e| format!("trial binding failed: {e:?}"))?;
        Ok(undefined)
    }
}

/// The predicates that an object which [`Wanted`] describes has to fulfil.
fn positive_parts<'a>(
    predicate: Option<&'a fineprint_dsl::expr::PredicateAST>,
    out: &mut Vec<&'a fineprint_dsl::expr::PredicateAST>,
) {
    use fineprint_dsl::expr::PredicateAST;
    match predicate {
        Some(PredicateAST::And(all)) => all.iter().for_each(|p| positive_parts(Some(p), out)),
        Some(PredicateAST::Or(options)) => positive_parts(options.first(), out),
        Some(p) => out.push(p),
        None => (),
    }
}

/// The zone that a spell has to have been cast from.
fn cast_from(predicate: &fineprint_dsl::expr::PredicateAST) -> Option<ZoneKind> {
    use fineprint_dsl::expr::{PredicateAST, Zone};
    let mut parts = vec![];
    positive_parts(Some(predicate), &mut parts);
    parts.into_iter().find_map(|p| match p {
        PredicateAST::CastFromZone { zone, .. } => match zone {
            Zone::Graveyard => Some(ZoneKind::Graveyard),
            Zone::Hand => Some(ZoneKind::Hand),
            Zone::Library => Some(ZoneKind::Library),
            Zone::Exile => Some(ZoneKind::Exile),
            _ => None,
        },
        _ => None,
    })
}

/// Where a card that has to have been put into the graveyard this turn came from, and why.
fn put_from(predicate: &fineprint_dsl::expr::PredicateAST) -> Option<(ZoneKind, ZoneChangeCause)> {
    use fineprint_dsl::expr::{PredicateAST, PutCause, Zone};
    let mut parts = vec![];
    positive_parts(Some(predicate), &mut parts);
    parts.into_iter().find_map(|p| {
        let PredicateAST::PutIntoZoneThisTurn {
            from,
            not_from,
            cause,
            ..
        } = p
        else {
            return None;
        };
        let (usual, why) = match cause {
            Some(PutCause::Discard) => (ZoneKind::Hand, ZoneChangeCause::Discard),
            Some(PutCause::Mill) => (ZoneKind::Library, ZoneChangeCause::Mill),
            Some(PutCause::Sacrifice) => (ZoneKind::Battlefield, ZoneChangeCause::Sacrifice),
            Some(PutCause::Surveil) => (ZoneKind::Library, ZoneChangeCause::Other),
            None if *not_from == Some(Zone::Hand) => (ZoneKind::Library, ZoneChangeCause::Other),
            None => (ZoneKind::Hand, ZoneChangeCause::Other),
        };
        let kind = match from {
            Some(Zone::Battlefield) => ZoneKind::Battlefield,
            Some(Zone::Library) => ZoneKind::Library,
            Some(Zone::Hand) => ZoneKind::Hand,
            Some(Zone::Exile) => ZoneKind::Exile,
            _ => usual,
        };
        Some((kind, why))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CASTER: PlayerId = PlayerId::new(1);
    const OTHER: PlayerId = PlayerId::new(2);

    fn trial(counter_only: bool, predicate: &str) -> SpellTrial {
        trial_with_count(counter_only, predicate, 1)
    }

    fn trial_with_count(counter_only: bool, predicate: &str, count: u32) -> SpellTrial {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/cards/demo/counter_or_draw.json"
        ))
        .unwrap();
        let modes = value["faces"][0]["abilities"][0]["modes"]["modes"]
            .as_array_mut()
            .unwrap();
        modes[1]["targets"][0]["selector"]["pred"] = json!(predicate);
        modes[1]["targets"][0]["min"] = json!(count);
        modes[1]["targets"][0]["max"] = json!(count);
        if counter_only {
            modes.remove(0);
        }
        let def = serde_json::from_value::<CardDefinitionDSL>(value)
            .unwrap()
            .seal()
            .unwrap();
        let mut game = GameState::new(1, 2, 20).unwrap();
        game.set_active_player(Some(CASTER)).unwrap();
        let mut zones = Zones::new(game.turn_order(), Default::default());
        let mut ids = IdGenerator::new();
        let mut defs = BTreeMap::new();
        for kind in [ZoneKind::Stack, ZoneKind::Library] {
            let card = game.issue_card_id().unwrap();
            zones
                .create_object(&mut ids, card, CASTER, MoveRequest::new(kind))
                .unwrap();
            defs.insert(card, def.clone());
        }
        SpellTrial {
            game,
            zones,
            ids,
            defs: Arc::new(defs),
            permanents: Default::default(),
            memories: Default::default(),
            lki: Default::default(),
            events: Default::default(),
            replacements: Default::default(),
        }
    }

    /// REQ-ING-010a. A condition about the starting player must
    /// resolve in a prepaid trial even when the game start was skipped.
    #[test]
    fn req_ing_010a_prepaid_starting_player_is_the_first_seat() {
        for expected in [0, 1] {
            let mut t = trial(true, "IS_CREATURE");
            let id = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(id).unwrap().card;
            let mut d = t.defs[&card].clone();
            d.faces[0].abilities=serde_json::from_value(json!([{
                "kind":"SPELL","abilityId":"opening-turn",
                "effect":[{"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ",
                    "lhs":{"MEMORY":"controller.startedGame"},"rhs":{"LITERAL":expected}},
                    "then":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}]}]
            }])).unwrap();
            Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
            let result = t.resolve(false).unwrap();
            assert_eq!(
                result.game.player(CASTER).unwrap().life(),
                20 + 3 * expected
            );
        }
    }

    /// REQ-ING-010a. Snapshot the object matching a required additional
    /// cost without leaving its helper on the battlefield or in a yard.
    #[test]
    fn req_ing_010a_prepaid_object_attributes() {
        for (cost, zone, verb) in [
            ("SACRIFICE", "BATTLEFIELD", "sacrificed"),
            ("EXILE_FROM_ZONE", "GRAVEYARD", "exiled"),
            ("DISCARD", "HAND", "discarded"),
        ] {
            let mut t = trial(true, "IS_CREATURE");
            let id = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(id).unwrap().card;
            let mut d = t.defs[&card].clone();
            let mut fee = json!({"cost":cost,"count":{"LITERAL":1},"selector":{"pred":"IS_CREATURE","zones":[zone]}});
            if cost == "EXILE_FROM_ZONE" {
                fee["zone"] = json!(zone);
            }
            let spell = json!({"kind":"SPELL","abilityId":"paid-stat","effect":[
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":format!("cost.object.{verb}.power")}}
            ]});
            let additional = json!({"kind":"STATIC","abilityId":"extra","functionsIn":["STACK"],"effects":[{
                    "type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","cost":[fee],"keyword":"ADDITIONAL.extra","optional":false
            }]});
            d.faces[0].abilities = serde_json::from_value(json!([additional, spell])).unwrap();
            Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
            let before = t.game.player(CASTER).unwrap().life();
            let cards = t.defs.len();
            let out = t.resolve(false).unwrap();
            assert_eq!(out.game.player(CASTER).unwrap().life(), before + 1);
            assert_eq!(out.defs.len(), cards);
            assert_eq!(out.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
        }
    }

    // REQ-ING-010a. The normal cast returns the single selected card.
    // The paid route is exercised separately by the casting tests.
    #[test]
    fn req_ing_010a_trial_unpaid_follower_does_not_take_a_target() {
        let mut t = trial(true, "IS_CREATURE");
        let spell = t.zones.contents(ZoneId::Stack)[0];
        let card = t.zones.object(spell).unwrap().card;
        let mut d = t.defs[&card].clone();
        let sel = json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
            {"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},{"pred":"IS_CREATURE"}]});
        d.faces[0].abilities=serde_json::from_value(json!([
            {"kind":"KEYWORD","abilityId":"fee","keyword":"KICKER",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}},
            {"kind":"SPELL","abilityId":"paired","targets":[
                {"slot":0,"min":1,"max":1,"selector":sel},
                {"slot":1,"min":1,"max":1,"selector":sel,"previous":"DIFFERENT","ifCost":"KICKED"}],
            "effect":[
                {"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"HAND"},
                {"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.kicker"},"rhs":{"LITERAL":1}},
                "then":[{"op":"MOVE","objects":{"ref":"TARGET","slot":1},"toZone":"HAND"}]}]}
        ])).unwrap();
        Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
        let result = t.resolve(false).unwrap();
        assert_eq!(result.zones.contents(ZoneId::Hand(CASTER)).len(), 1);
        assert_eq!(result.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
    }

    // REQ-ING-010a. A graveyard target must be a real, owned card of the requested type.
    #[test]
    fn req_ing_010a_trial_returns_owned_graveyard_target() {
        for (kind, count) in [
            ("Creature", 1),
            ("Land", 1),
            ("Sorcery", 1),
            ("Instant", 1),
            ("Creature", 2),
            ("Artifact", 3),
        ] {
            let mut t = trial(true, "IS_CREATURE");
            let spell = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(spell).unwrap().card;
            let mut d = t.defs[&card].clone();
            d.faces[0].abilities =
                vec![serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"take",
                "targets":[{"slot":0,"min":count,"max":count,"selector":{"zones":["GRAVEYARD"],
                    "op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                    {"pred":"HAS_CARD_TYPE","value":{"name":kind}}]}}],
                "effect":[{"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"HAND"}]
            })).unwrap()];
            Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
            let result = t.resolve(false).unwrap();
            let hand = result.zones.contents(ZoneId::Hand(CASTER));
            assert_eq!(hand.len(), count);
            for id in hand {
                let helper = result.zones.object(id).unwrap();
                assert_eq!(result.defs[&helper.card].faces[0].card_types, [kind]);
            }
            assert_eq!(result.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
            assert!(result.zones.is_empty(ZoneId::Graveyard(OTHER)));
        }
    }

    /// REQ-ING-010a, CR 201.4. A type-filtered choice sees a public
    /// name without fabricating a matching object in the library.
    #[test]
    fn req_ing_010a_trial_filtered_name_domains() {
        for (kind, required) in [("Creature", true), ("Artifact", true), ("Instant", false)] {
            let mut t = trial(false, "IS_CREATURE");
            let spell = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(spell).unwrap().card;
            let mut predicate = json!({"pred":"HAS_CARD_TYPE","value":{"name":kind}});
            if !required {
                predicate = json!({"op":"NOT","condition":predicate});
            }
            let mut def = t.defs[&card].clone();
            def.faces[0].card_types = vec!["Instant".into()];
            def.faces[0].abilities=vec![serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"select","effect":[{
                    "op":"CHOOSE_FROM","choice":{"chooser":{"ref":"CONTROLLER"},
                        "kind":"CARD_NAME","candidates":{"SELECTOR":predicate}},
                    "bind":"$word","body":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
                }]
            })).unwrap()];
            let def = def.seal().unwrap();
            for slot in Arc::make_mut(&mut t.defs).values_mut() {
                *slot = def.clone();
            }
            let n = t.defs.len();
            let result = t.resolve(false).unwrap();
            assert_eq!(result.defs.len(), n);
            assert_eq!(result.zones.contents(ZoneId::Hand(CASTER)).len(), 1);
        }
    }

    /// REQ-ING-010a, REQ-TEST-001, CR 614.1c. Trials share the entry choices of live spells.
    #[test]
    fn req_ing_010a_trial_as_enters_choice() {
        let mut t = trial(false, "IS_CREATURE");
        let spell = t.zones.contents(ZoneId::Stack)[0];
        let card = t.zones.object(spell).unwrap().card;
        let def = CardDefinitionDSL::from_json(include_bytes!(
            "../../../../../tests/fixtures/cards/replacement/choose_entry.json"
        ))
        .unwrap();
        Arc::make_mut(&mut t.defs).insert(card, def);
        let result = t.resolve(false).unwrap();
        let object = result.zones.object_of_card(card).unwrap();
        assert_eq!(
            result.zones.object(object).unwrap().zone,
            ZoneId::Battlefield
        );
        assert!(matches!(
            result
                .memories
                .get(object)
                .and_then(|m| m.choice("chosenType")),
            Some(crate::memory::ChoiceValue::CreatureType(_))
        ));
    }

    /// REQ-ING-010a. Color and card name choices keep distinct memory types.
    #[test]
    fn trial_entry_stores_color_and_registered_card_name() {
        for kind in ["COLOR", "CARD_NAME"] {
            let mut trial = trial(false, "IS_CREATURE");
            let spell = trial.zones.contents(ZoneId::Stack)[0];
            let card = trial.zones.object(spell).unwrap().card;
            let mut def = CardDefinitionDSL::from_json(include_bytes!(
                "../../../../../tests/fixtures/cards/replacement/choose_entry.json"
            ))
            .unwrap();
            let mut ability = serde_json::json!(def.faces[0].abilities[0]);
            ability["replaceWith"][0]["choice"]["kind"] = serde_json::json!(kind);
            def.faces[0].abilities[0] = serde_json::from_value(ability).unwrap();
            Arc::make_mut(&mut trial.defs).insert(card, def.seal().unwrap());
            let result = trial.resolve(false).unwrap();
            let object = result.zones.object_of_card(card).unwrap();
            let selected = result
                .memories
                .get(object)
                .and_then(|m| m.choice("chosenType"))
                .unwrap();
            use crate::memory::ChoiceValue;
            match selected {
                ChoiceValue::Color(value) => {
                    assert_eq!(kind, "COLOR");
                    assert_eq!(value, "W");
                }
                ChoiceValue::CardName(value) => {
                    assert_eq!(kind, "CARD_NAME");
                    assert!(
                        result
                            .defs
                            .values()
                            .flat_map(|def| &def.faces)
                            .any(|face| face.name == *value)
                    );
                }
                _ => panic!("unexpected entry choice"),
            }
        }
    }

    /// REQ-ING-010a, REQ-CAST-003. A trial counter must see a real target
    /// announcement, including the subject seat, not a relaxed predicate.
    #[test]
    fn req_ing_010a_trial_stack_target_restrictions() {
        for filter in [
            json!({"count":2}),
            json!({"matches":{"pred":"SAME_AS","ref":"CONTROLLER"}}),
            json!({"only":{"pred":"IS_PLAYER"}}),
        ] {
            let mut t = trial(true, "IS_CREATURE");
            let spell = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(spell).unwrap().card;
            let mut d = t.defs[&card].clone();
            d.faces[0].abilities=vec![serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"object",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]},"stackKind":"SPELL","stackTargets":filter}],
                "effect":[{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0}}]
            })).unwrap()];
            Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
            let result = t.resolve(false).unwrap();
            assert!(result.zones.is_empty(ZoneId::Stack));
            assert_eq!(result.zones.contents(ZoneId::Graveyard(OTHER)).len(), 1);
        }
    }

    /// CR 601.2c. The trial budget bounds the number of fixtures.
    /// REQ-ING-010a, REQ-TEST-001. Allow distinct targets up to the drain limit.
    #[test]
    fn req_ing_010a_trial_stack_target_count() {
        for n in [2, 64] {
            let result = trial_with_count(true, "IS_CREATURE", n)
                .resolve(true)
                .unwrap();
            assert_eq!(result.zones.contents(ZoneId::Battlefield).len(), n as usize);
            assert!(result.zones.is_empty(ZoneId::Stack));
        }
        assert!(
            trial_with_count(true, "IS_CREATURE", 65)
                .resolve(true)
                .is_err_and(|e| e.contains("budget"))
        );
    }

    // CR 700.2a, 700.2c, 121.1.
    // REQ-ING-010a, REQ-NFR-004, REQ-TEST-001. Check both players' zones.
    #[test]
    fn req_ing_010a_modal_draw_needs_no_response_fixture() {
        let result = trial(false, "IS_CREATURE").resolve(false).unwrap();
        assert_eq!(result.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
        assert_eq!(result.zones.contents(ZoneId::Hand(CASTER)).len(), 1);
        assert!(result.zones.is_empty(ZoneId::Graveyard(OTHER)));
        assert_eq!(result.defs.len(), 2);
    }

    // CR 700.2a, 601.2c, 115.5, 701.6a.
    // REQ-ING-010a. A required response counters a real opposing spell.
    #[test]
    fn req_ing_010a_response_needs_a_legal_stack_object() {
        let result = trial(true, "IS_CREATURE").resolve(false).unwrap();
        assert_eq!(result.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
        assert!(result.zones.is_empty(ZoneId::Hand(CASTER)));
        assert_eq!(result.zones.contents(ZoneId::Graveyard(OTHER)).len(), 1);
        assert!(result.zones.is_empty(ZoneId::Battlefield));
        let control = trial(true, "IS_CREATURE").resolve(true).unwrap();
        assert_eq!(control.zones.contents(ZoneId::Battlefield).len(), 1);
        assert!(trial(true, "IS_LAND").resolve(false).is_err());
    }
}

// CR 701.31, 701.32, 701.33, 701.45a, 701.51, 701.52.
// REQ-DSL-014, REQ-DSL-015. Registration resolves the actual native,
// including the sprocket decision, without weakening ordinary deck policy.
#[test]
fn req_dsl_015_variant_spell_registration_runs_in_matching_trial() {
    use crate::api::{IRulesEngine, RulesEngine};
    use fineprint_dsl::card::SupportStatus;
    use serde_json::json;
    for id in [
        "native.action.travel",
        "native.action.set_in_motion",
        "native.action.abandon",
        "native.action.assemble",
        "native.action.assemble_a_device",
        "native.action.open_a_venue",
        "native.action.roll_to_visit_your_venues",
        "native.action.activate",
    ] {
        let mut spell = crate::api::test_support::defs().remove(0);
        let face = &mut spell.faces[0];
        face.card_types = vec!["Instant".into()];
        face.subtypes.clear();
        face.supertypes.clear();
        face.power = None;
        face.toughness = None;
        face.abilities = vec![
            serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"variant","effect":[
                    {"op":"NATIVE_EFFECT","id":id,"version":1,"params":{}}
                ]
            }))
            .unwrap(),
        ];
        let mut engine = RulesEngine::new();
        let name = spell.card_def_id.clone();
        let report = engine.register_card_definitions(vec![spell.seal().unwrap()]);
        assert!(report.rejected.is_empty(), "{id}: {report:?}");
        assert_eq!(
            engine.card_definition(&name).unwrap().support_status == SupportStatus::Unsupported,
            id == "native.action.activate",
            "{id}: {:?}",
            engine.get_card_support_report()
        );
    }
}
