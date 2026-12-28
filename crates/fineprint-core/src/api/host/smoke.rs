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

impl SpellTrial {
    /// Run once with instructions, or as a negative control with the same cast and
    /// targets but no effect. A control still makes the same final zone change.
    pub(crate) fn resolve(self, control: bool) -> Result<Self, String> {
        self.resolve_face(control, 0)
    }

    pub(crate) fn resolve_face(self, control: bool, face_index: u32) -> Result<Self, String> {
        let [spell] = self.zones.contents(ZoneId::Stack)[..] else {
            return Err("expected one spell".into());
        };
        let card = self.zones.object(spell).ok_or("missing spell")?.card;
        let mut world = self.world(card)?;
        world.trial_supplements(card)?;
        world.play.inline_subgames = true;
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
        let (state, asked) = Self::run_trial(ready, &mut 1)?;
        // CR 107.3f. A live match has to be able to carry out every X that a player can choose.
        if (announced || asked)
            && let Ok((ready, _)) = prepared(MAX_CHOSEN_X)
        {
            let mut x = MAX_CHOSEN_X;
            let result = Self::run_trial(ready, &mut x);
            result.map_err(|e| format!("with X = {x}: {e}"))?;
        }
        Ok(Self {
            game: state.game.clone(),
            zones: state.zones.clone(),
            ids: state.ids.clone(),
            permanents: state.permanents.clone(),
            memories: state.memories.clone(),
            lki: state.lki.clone(),
            events: state.events.clone(),
            replacements: state.replacements.clone(),
            defs: Arc::clone(&state.defs),
        })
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
            format: Arc::new(format),
            start: StartOptions {
                starting_player: None,
            },
            starting_player: None,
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
    ) -> Result<(), String> {
        let card = self.zones.object(object).ok_or("missing land")?.card;
        let mut world = self.world(card)?;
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
            None => Ok(()),
        }
    }

    /// Resolves the prepared spell, and whether that asked for an X, which is `x` then, or the
    /// nearest value that is offered.
    fn run_trial(world: World, x: &mut u64) -> Result<(World, bool), String> {
        let mut asked = false;
        // Each choice replay needs its own turn plan, just as in live resolution.
        let mut session = ChoiceSession::start(world, |world, choices| {
            let active = world
                .game
                .turn()
                .active_player()
                .ok_or_else(|| failure("missing trial active player".into()))?;
            let mut plan = TurnScheduler::new(active);
            plan.next_turn(world.game.turn_order(), &|_| true, false)
                .ok_or_else(|| failure("missing trial turn".into()))?;
            choices.plan = Some(plan);
            let outcome = world.resolve_host_top(choices)?;
            // A response can leave its target and copies on the stack.
            // Drain the complete stack through the same resolver and bound
            // self-replicating scripts independently of the prompt budget.
            for _ in 0..64 {
                if world.play.stack.is_empty() {
                    return Ok(outcome);
                }
                world.resolve_host_top(choices)?;
            }
            if world.play.stack.is_empty() {
                Ok(outcome)
            } else {
                Err(failure("trial stack budget exhausted".into()))
            }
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
            return Err(format!("resolution failed: {err:?}"));
        }
        // REQ-ING-008. A match leaves out what exceeds a work limit or can't be carried out;
        // registration refuses it.
        if let Some(fault) = state.work_fault() {
            return Err(fault.to_owned());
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
    fn trial_response_target(&mut self, p: PlayerId, def: CardDefinitionDSL) -> Result<(), String> {
        use fineprint_dsl::{
            ability::TargetSlotAST,
            expr::{PredicateAST, SelectorFilter},
        };
        let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
        let facts = super::resolve::spell_facts(&def.faces[0]);
        Arc::make_mut(&mut self.defs).insert(card, def);
        let id = self
            .zones
            .create_object(&mut self.ids, card, p, MoveRequest::new(ZoneKind::Stack))
            .map_err(|e| e.to_string())?;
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
        let slot = TargetSlotAST {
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
        self.bind(
            id,
            super::resolve::Script {
                slots: vec![slot],
                ..Default::default()
            },
            &[vec![ChoiceTarget::Player(p)]],
        )
        .map_err(|e| format!("trial target binding: {e:?}"))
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
            for s in slots.filter(|s| s.min > 0) {
                let ObjectSelectorAST::Filter(f) = &s.selector else {
                    continue;
                };
                use fineprint_dsl::expr::Zone;
                let Some(zones) = &f.zones else { continue };
                let graveyard = !zones.contains(&Zone::Stack) && zones.contains(&Zone::Graveyard);
                if !graveyard && !zones.contains(&Zone::Stack) {
                    continue;
                }
                let wanted = Wanted::of(&s.selector);
                let own = wanted.as_ref().is_some_and(|w| w.controlled || w.owned);
                let types = wanted
                    .map(|w| w.types)
                    .filter(|t| !t.is_empty() && (graveyard || !t.contains(&"Land")))
                    .unwrap_or(vec!["Instant"]);
                // Different slots can share candidates. Within one slot all
                // targets must be distinct, so use the largest minimum.
                let count = responses.entry((types, own, graveyard)).or_insert(0u32);
                *count = (*count).max(s.min);
            }
            if responses.values().copied().map(u64::from).sum::<u64>() > 64 {
                return Err("trial stack budget exhausted".into());
            }
            for ((types, own, graveyard), count) in responses {
                let opponent = self
                    .game
                    .turn_order()
                    .iter()
                    .copied()
                    .find(|q| *q != p)
                    .ok_or("missing trial opponent")?;
                let subject = self.defs.get(&o.card).ok_or("missing trial subject")?;
                let target = crate::support::smoke::target_of(subject, &types)?;
                let caster = if own { p } else { opponent };
                for _ in 0..count {
                    if graveyard {
                        let card = self.game.issue_card_id().map_err(|e| e.to_string())?;
                        self.zones
                            .create_object(
                                &mut self.ids,
                                card,
                                caster,
                                MoveRequest::new(ZoneKind::Graveyard),
                            )
                            .map_err(|e| e.to_string())?;
                        Arc::make_mut(&mut self.defs).insert(card, target.clone());
                    } else {
                        self.trial_response_target(caster, target.clone())?;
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
                if mode
                    .targets
                    .iter()
                    .flatten()
                    .all(|slot| self.spell_candidates(&ctx, slot).len() >= slot.min as usize)
                {
                    modes.push(index);
                }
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
        let mut script = script.select(&modes);
        let mut targets = Vec::new();
        for slot in &script.slots {
            let mut candidates = self.spell_candidates(&ctx, slot);
            candidates.sort_by_key(|t| matches!(t,ChoiceTarget::Player(q) if *q==p));
            candidates.truncate(slot.min.max(1).min(slot.max) as usize);
            if candidates.len() < slot.min as usize {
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

    // REQ-ING-010a. A graveyard target must be a real, owned card of the requested type.
    #[test]
    fn req_ing_010a_trial_returns_owned_graveyard_target() {
        for kind in ["Creature", "Land", "Sorcery", "Instant"] {
            let mut t = trial(true, "IS_CREATURE");
            let spell = t.zones.contents(ZoneId::Stack)[0];
            let card = t.zones.object(spell).unwrap().card;
            let mut d = t.defs[&card].clone();
            d.faces[0].abilities =
                vec![serde_json::from_value(json!({
                "kind":"SPELL","abilityId":"take",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["GRAVEYARD"],
                    "op":"AND","conditions":[{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}},
                    {"pred":"HAS_CARD_TYPE","value":{"name":kind}}]}}],
                "effect":[{"op":"MOVE","objects":{"ref":"TARGET","slot":0},"toZone":"HAND"}]
            })).unwrap()];
            Arc::make_mut(&mut t.defs).insert(card, d.seal().unwrap());
            let result = t.resolve(false).unwrap();
            let hand = result.zones.contents(ZoneId::Hand(CASTER));
            assert_eq!(hand.len(), 1);
            let helper = result.zones.object(hand[0]).unwrap();
            assert_eq!(result.defs[&helper.card].faces[0].card_types, [kind]);
            assert_eq!(result.zones.contents(ZoneId::Graveyard(CASTER)).len(), 1);
            assert!(result.zones.is_empty(ZoneId::Graveyard(OTHER)));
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
