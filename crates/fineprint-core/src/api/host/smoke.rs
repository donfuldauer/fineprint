// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve a single pre-paid spell in an isolated copy of a scenario. Both generated
//! smoke tests and client tests share the same script, targets and resolver as live play.
use super::*;
use crate::casting::{CastKind, CastRequest};
use crate::choice::{ChoiceSession, ChoiceTarget, Status};
use crate::resolve::{EntryKind, ResolveOutcome, StackEntry, resolve_top};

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
        let format = crate::format::preset("modern").ok_or("missing format preset")?;
        let mut world = World {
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
        };
        world.prepare_trial(control, face_index)?;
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
            resolve_top(world, choices)
        })
        .map_err(|e| e.to_string())?;
        for _ in 0..64 {
            let Some(request) = session.pending() else {
                break;
            };
            session
                .submit_default(request.request_id)
                .map_err(|e| e.to_string())?;
        }
        let Status::Done {
            state,
            output: ResolveOutcome::Resolved { .. },
        } = session.status()
        else {
            return Err("spell failed to resolve within the trial budget".into());
        };
        if let Some(err) = &state.play.error {
            return Err(format!("resolution failed: {err:?}"));
        }
        if !state.zones.is_empty(ZoneId::Stack) {
            return Err("trial spell remained on stack".into());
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
}

impl World {
    fn prepare_trial(&mut self, control: bool, face_index: u32) -> Result<(), String> {
        let [id] = self.zones.contents(ZoneId::Stack)[..] else {
            return Err("expected one spell".into());
        };
        let o = *self.zones.object(id).ok_or("missing spell")?;
        let p = o.controller;
        if face_index == 1 {
            self.play.back_faces.insert(id);
        }
        let face = self.face_at(id, face_index).ok_or("missing spell face")?;
        if !self.spell_supported(p, id, face) {
            return Err("unsupported spell or missing legal targets".into());
        }
        let facts = super::resolve::spell_facts(face);
        let req = CastRequest {
            caster: p,
            object: id,
            kind: CastKind::Spell {
                face_index,
                cast_mode: "NORMAL".into(),
            },
        };
        let script = self.script(&req);
        let ctx = environment::context(p, id);
        let mut modes = Vec::new();
        if let Some(set) = &script.modes {
            // Prefer exercising a mode even when choosing none is legal.
            let count = set.min.max(1).min(set.max) as usize;
            for (index, mode) in set.modes.iter().enumerate() {
                if modes.len() >= count {
                    break;
                }
                if mode
                    .targets
                    .iter()
                    .flatten()
                    .all(|slot| self.candidates(&ctx, slot).len() >= slot.min as usize)
                {
                    modes.push(u32::try_from(index).map_err(|e| e.to_string())?);
                }
            }
            if modes.len() < set.min as usize {
                return Err("no legal modes".into());
            }
        }
        let mut script = script.select(&modes);
        let mut targets = Vec::new();
        for slot in &script.slots {
            let mut candidates = self.candidates(&ctx, slot);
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
        self.bind(id, script, &targets)
            .map_err(|e| format!("trial binding failed: {e:?}"))
    }
}
