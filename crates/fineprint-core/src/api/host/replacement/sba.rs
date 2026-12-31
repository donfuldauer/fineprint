// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live zone-change replacements of the moves of a state-based-action pass (REQ-SBA-001,
//! REQ-EVENT-001).
//!
//! An effect rewrites its events before the bus sees them ([`World::apply_live_replacements`]).
//! All state-based actions of a pass are one event (CR 704.3), so their replacements join the
//! bus instead: it orders the choices, keeps every move in the one batch and undoes everything
//! while a choice is pending. What an "instead" body does besides moving objects follows the
//! batch (docs/DECISIONS.md "#408 — Extra actions of an "instead" body").
use super::*;
use crate::replacement::{
    Action, BusEventKind, BusReport, EventMatcher, Modification, Redirect, ReplacementEffect,
};
use crate::sba::PassReplacements;
use fineprint_base::ids::EffectId;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::Zone;

/// One part of an "instead" body.
#[derive(Clone)]
enum Step {
    /// A move of the ability's own source that is part of the batch.
    SourceMoves,
    /// Captured before the permanent leaves, independent of control.
    Shuffle(PlayerId),
    /// The second part of a replaced move.
    AfterMove(Box<MoveFollowup>),
    /// Carried out after the batch.
    Do(Box<Instruction>),
}

/// What an applied ability still has to do after the batch.
#[derive(Clone)]
pub(in crate::api::host) struct Followup {
    rule: Rule,
    steps: Vec<Step>,
}

/// The zone-change abilities that function in `world`, the state before the pass.
pub(in crate::api::host) struct LiveRedirects<'w> {
    world: &'w World,
    added: BTreeMap<EffectId, Option<Followup>>,
    /// The bodies of the applied abilities, in the order the bus applied them.
    pub(in crate::api::host) followups: Vec<Followup>,
    /// The work limits that made the bus leave out an effect of the pass.
    pub(in crate::api::host) limits: Vec<crate::choice::WorkLimit>,
    /// The abilities that can't be carried out, with the permanents each affects.
    broken: Vec<(DefinitionError, BTreeSet<ObjectId>)>,
}

impl<'w> LiveRedirects<'w> {
    pub(in crate::api::host) fn new(world: &'w World) -> LiveRedirects<'w> {
        LiveRedirects {
            world,
            added: BTreeMap::new(),
            followups: vec![],
            limits: vec![],
            broken: vec![],
        }
    }

    /// CR 614.6. Whether something else happens instead of `player` losing, which then follows.
    pub(in crate::api::host) fn replace_loss(&mut self, player: PlayerId) -> bool {
        let found = self.world.loss_followup(player);
        let replaced = found.is_some();
        self.followups.extend(found.flatten());
        replaced
    }

    /// The abilities left out of the pass that `executed`: those that would have replaced the
    /// move of a permanent.
    pub(in crate::api::host) fn left_out_of(
        &self,
        executed: &[crate::events::ExecutedBatch],
    ) -> Vec<DefinitionError> {
        let moved: BTreeSet<ObjectId> = executed
            .iter()
            .flat_map(|b| &b.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m) if m.from == ZoneId::Battlefield => {
                    Some(m.old)
                }
                _ => None,
            })
            .collect();
        self.broken
            .iter()
            .filter(|(_, affected)| !affected.is_disjoint(&moved))
            .map(|(e, _)| e.clone())
            .collect()
    }
}

impl PassReplacements for LiveRedirects<'_> {
    fn install(
        &mut self,
        registry: &mut crate::replacement::ReplacementRegistry,
    ) -> Result<(), BusInterrupt> {
        let w = self.world;
        registry.component_choices = w.component_choices();
        let mut effects = Vec::new();
        for rule in w.rules_for(EventKind::ZoneChange) {
            if !w.zone_rule_runs(&rule, None, ZoneKind::Battlefield) {
                continue;
            }
            let (action, followup) = match rule.ability.replace_with.as_slice() {
                [ReplacementOp::Skip] => (Action::Skip, None),
                [ReplacementOp::Instead { instructions }] => {
                    let (events, steps) = w.split_instead(&rule, instructions);
                    let rule = rule.clone();
                    (Action::Instead(events), Some(Followup { rule, steps }))
                }
                _ => {
                    let Some(Field::Zone(to)) = rule.field("to") else {
                        continue;
                    };
                    let to = match crate::effects::destination("MODIFY_EVENT", *to) {
                        Ok(to) => to,
                        Err(why) => {
                            self.broken.push((
                                rule.fault(&format!("unsupported destination: {why}")),
                                rule.affected_permanents(w).into_iter().collect(),
                            ));
                            continue;
                        }
                    };
                    (Action::Modify(Modification::SetDestination(to)), None)
                }
            };
            for object in rule.affected_permanents(w) {
                let destinations = match rule.filter("to") {
                    None | Some(Field::Any) => vec![None],
                    Some(Field::Zone(to)) => match crate::effects::zone_kind(*to) {
                        Some(to) => vec![Some(to)],
                        None => vec![],
                    },
                    Some(Field::Name(n)) if n == "HAND_OR_LIBRARY" && w.marked_leader(object) => {
                        vec![Some(ZoneKind::Hand), Some(ZoneKind::Library)]
                    }
                    _ => vec![],
                };
                // CR 701.24c. The face-up source is already public. Capture
                // its owner for the shuffle, even if a later replacement
                // moves it somewhere else (e.g. to the command zone).
                let followup = if rule.reveal_and_shuffle() {
                    w.zones.object(object).map(|card| Followup {
                        rule: rule.clone(),
                        steps: vec![Step::Shuffle(card.owner)],
                    })
                } else if moved_and_more(&rule.ability).is_some()
                    && let Some(Field::Zone(to)) = rule.field("to")
                    && let Some(to) = crate::effects::zone_kind(*to)
                {
                    let done = MoveFollowup {
                        rule: rule.clone(),
                        object,
                        to,
                    };
                    Some(Followup {
                        rule: rule.clone(),
                        steps: vec![Step::AfterMove(Box::new(done))],
                    })
                } else {
                    followup.clone()
                };
                for to in destinations {
                    let matcher = EventMatcher {
                        affected_object: Some(object),
                        from: Some(ZoneKind::Battlefield),
                        to,
                        ..EventMatcher::new(BusEventKind::ZoneChange)
                    };
                    effects.push((rule.clone(), matcher, action.clone(), followup.clone()));
                }
            }
        }
        // The effects take one ascending block below the other effects of this pass, so a chooser
        // is offered them in the order an effect's move offers them.
        let top = registry
            .ids()
            .into_iter()
            .map(EffectId::get)
            .find(|&id| id > u64::MAX / 2)
            .unwrap_or(u64::MAX);
        let mut next = top.saturating_sub(effects.len() as u64);
        for (rule, matcher, action, followup) in effects {
            let id = EffectId::new(next);
            next = next.saturating_add(1);
            let ability = rule.ability.base.ability_id.clone();
            let effect = ReplacementEffect::new(id, matcher, action)
                .with_source(rule.source)
                .with_tier(rule.tier())
                .with_description(format!("{}:{ability}", rule.source.get()));
            registry.add(effect)?;
            registry.redirects.insert(
                id,
                Redirect {
                    source: rule.source,
                    optional: (rule.ability.optional == Some(true)).then_some(ability),
                    asks: None,
                    reoffer: rule.ability.overrides_614_5 == Some(true),
                },
            );
            self.added.insert(id, followup);
        }
        Ok(())
    }

    fn settle(
        &mut self,
        registry: &mut crate::replacement::ReplacementRegistry,
        report: &BusReport,
    ) -> bool {
        registry.component_choices.clear();
        for &id in self.added.keys() {
            registry.remove(id);
        }
        self.followups = report
            .applications
            .iter()
            .filter_map(|id| self.added.get(id).cloned().flatten())
            .collect();
        !report.applications.is_empty()
    }

    fn loss_replaced(&mut self, player: PlayerId) -> bool {
        self.replace_loss(player)
    }

    fn left_out(&mut self, limits: &[crate::choice::WorkLimit]) {
        self.limits.extend_from_slice(limits);
    }
}

impl Rule {
    /// The permanents this ability affects, ascending: [`Rule::matches`] for all of them, with
    /// one evaluation of the subject.
    fn affected_permanents(&self, w: &World) -> Vec<ObjectId> {
        let mut found: BTreeSet<ObjectId> = if self.self_only() {
            [self.source].into()
        } else {
            let EventSubject::Object(sel) = &self.ability.matcher.affected else {
                return vec![];
            };
            let mut sel = sel.clone();
            if let ObjectSelectorAST::Filter(filter) = &mut sel {
                filter.zones.get_or_insert_with(|| vec![Zone::Battlefield]);
            }
            let ctx = w.linked_context(self.controller, self.source);
            crate::interp::select_objects(w, &ctx, &sel)
                .map(|set| set.items.into_iter().collect())
                .unwrap_or_default()
        };
        found.retain(|&id| {
            w.permanents.get(id).is_some_and(|p| {
                let controller = w.live_controller(id).unwrap_or(p.controller());
                w.influence(self.controller, controller) && self.matches_damage_history(w, id)
            })
        });
        found.into_iter().collect()
    }
}

impl World {
    /// CR 614.1a, 614.6. What happens instead of `player` losing the game: `None` if nothing
    /// replaces the loss, `Some(None)` if the replacement of a teammate's loss stands for both.
    /// Of several abilities the first applies.
    pub(in crate::api::host) fn loss_followup(&self, player: PlayerId) -> Option<Option<Followup>> {
        let rules = self.rules_for(EventKind::PlayerLost);
        let find = |seat: PlayerId| {
            rules.iter().find_map(|r| {
                let [ReplacementOp::Instead { instructions }] = r.ability.replace_with.as_slice()
                else {
                    return None;
                };
                (r.matches_player(self, seat)
                    && self.rule_condition_holds(r)
                    && instructions
                        .iter()
                        .all(super::super::instructions::supported))
                .then(|| Followup {
                    rule: r.clone(),
                    steps: instructions
                        .iter()
                        .map(|i| Step::Do(Box::new(i.clone())))
                        .collect(),
                })
            })
        };
        if let Some(own) = find(player) {
            return Some(Some(own));
        }
        let mate = crate::format::paired::partner(&self.game, player)?;
        find(mate).map(|_| None)
    }

    /// Splits an "instead" body into the moves that join the batch (CR 614.6, 704.3), read from
    /// the state before it, and the rest. A move joins if nothing before it waits, or if it moves
    /// the source itself; one with a choice or onto the battlefield always waits.
    fn split_instead(&self, rule: &Rule, body: &[Instruction]) -> (Vec<GameEvent>, Vec<Step>) {
        let mut ctx = environment::context(rule.controller, rule.source);
        self.install_links(&mut ctx);
        let (mut events, mut steps) = (vec![], vec![]);
        for i in body {
            let waits = steps.iter().any(|s| matches!(s, Step::Do(_)));
            let left = steps.iter().any(|s| matches!(s, Step::SourceMoves));
            match self.batch_move(&ctx, i) {
                Some((own, moves)) if if own { !left } else { !waits } => {
                    events.extend(moves);
                    if own {
                        steps.push(Step::SourceMoves);
                    }
                }
                _ => steps.push(Step::Do(Box::new(i.clone()))),
            }
        }
        (events, steps)
    }

    /// The events of a MOVE that needs no choice and no entry, and whether it names the source.
    fn batch_move(
        &self,
        ctx: &crate::interp::EvalContext,
        i: &Instruction,
    ) -> Option<(bool, Vec<GameEvent>)> {
        let Instruction::Move {
            attached_to: None,
            entry_counters: None,
            attacking: None | Some(fineprint_dsl::effect::EnterAttacking::Any(false)),
            face_down_as: None,
            enter_as: None,
            objects,
            to_zone,
            position,
            face_down,
            tapped: None | Some(false),
            under_control_of: None,
            transformed: None | Some(false),
            choice: None,
        } = i
        else {
            return None;
        };
        let to = crate::effects::zone_kind(*to_zone)?;
        if matches!(to, ZoneKind::Battlefield | ZoneKind::Stack) {
            return None;
        }
        let request = MoveRequest {
            position: match position {
                Some(fineprint_dsl::effect::Position::Bottom) => Position::Bottom,
                _ => Position::Top,
            },
            face_down: *face_down == Some(true),
            ..MoveRequest::new(to)
        };
        let cause = if to == ZoneKind::Exile {
            ZoneChangeCause::Exile
        } else {
            ZoneChangeCause::Other
        };
        let events = crate::interp::select_objects(self, ctx, objects)
            .ok()?
            .items
            .into_iter()
            .filter(|&id| self.zones.object(id).is_some())
            .map(|object| GameEvent::ZoneChange {
                object,
                request,
                cause,
            })
            .collect();
        let own = matches!(objects, ObjectSelectorAST::Ref(ReferenceAST::SelfRef));
        Some((own, events))
    }

    /// CR 614.6, 121.7. Carries out what the applied "instead" bodies do besides the moves of the
    /// pass, once each. Before its source moved a body reads it as it last existed (CR 608.2h);
    /// afterwards it finds the object it became in a public zone (CR 400.7j).
    pub(in crate::api::host) fn finish_instead(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        followups: Vec<Followup>,
    ) -> Result<(), Interrupt> {
        for Followup { rule, steps } in followups {
            if self.game_over.is_some() || self.work_spent() {
                break;
            }
            // CR 800.4a. Nothing of a player who left the game happens any more.
            if self.has_lost(rule.controller) {
                continue;
            }
            self.use_up_rule(&rule)?;
            // CR 614.5. As in `run_instead`, the ability can't replace its own body.
            self.play
                .hooks
                .replacing
                .push((rule.source, rule.ability.base.ability_id.clone()));
            let mut ctx = environment::context(rule.controller, rule.source);
            let mut follows = false;
            let outcome: Result<(), Interrupt> = steps.iter().try_for_each(|step| {
                match step {
                    Step::SourceMoves => follows = true,
                    Step::Shuffle(owner) => self.shuffle_library(*owner)?,
                    Step::AfterMove(done) => self.after_move(choices, done)?,
                    Step::Do(i) => self.instruction(choices, &ctx, i)?,
                }
                if follows
                    && let Some(old) = ctx.source
                    && self.zones.object(old).is_none()
                    && let Some(new) = self.public_successor(old)
                {
                    ctx.source = Some(new);
                }
                Ok(())
            });
            self.play.hooks.replacing.pop();
            outcome?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "sba_tests.rs"]
mod tests;
