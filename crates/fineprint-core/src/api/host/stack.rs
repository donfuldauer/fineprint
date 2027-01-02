// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 707.10: copy announcement decisions and retain the ability source.
use super::*;
use crate::casting::*;
use crate::choice::ChoiceTarget;
use crate::resolve::{EntryKind, TargetRecord};

/// The internal mode of a land play offered beside spells while an instruction resolves.
const PLAY_LAND: &str = "PLAY_LAND";

// CR 113.7a, 608.2h, 707.10. Only a trigger that copies the spell it refers to may use this source.
// Ordinary effects cannot target a spell that has already left the stack.
#[derive(Debug, Clone)]
pub(super) struct StormSnapshot {
    entry: crate::resolve::StackEntry,
    slots: Vec<fineprint_dsl::ability::TargetSlotAST>,
    target_controllers: std::collections::BTreeMap<ObjectId, PlayerId>,
    proposal: Proposal,
    card: CardId,
    /// What a copy of a face-down or prepared spell is, instead of the definition of `card`.
    public: Option<Box<fineprint_dsl::card::CardDefinitionDSL>>,
    back: bool,
    mode: Option<String>,
    memory: Option<crate::memory::Memory>,
    announced: Option<crate::view::Announcement>,
    awaken: Option<String>,
    sneak: Option<Option<crate::permanent::AttackTarget>>,
}

crate::rename::rename_ids!(StormSnapshot { entry, target_controllers, proposal, card, memory, announced, sneak } keep { slots, public, back, mode, awaken });

impl StormSnapshot {
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        use fineprint_base::encode::CanonicalEncode;
        self.card.encode_canonical(out);
        self.entry.controller.encode_canonical(out);
        self.back.encode_canonical(out);
        self.mode.encode_canonical(out);
        self.awaken.encode_canonical(out);
        self.proposal.modes.encode_canonical(out);
        self.proposal.costs.x.encode_canonical(out);
        self.proposal.costs.alternative.encode_canonical(out);
        self.proposal.costs.additional.encode_canonical(out);
        fineprint_base::encode::put_len(out, self.proposal.targets.len());
        for targets in &self.proposal.targets {
            targets.encode_canonical(out);
        }
        for (target, amount) in self.proposal.division.iter().flatten() {
            target.encode_canonical(out);
            amount.encode_canonical(out);
        }
    }
}

/// Whether `v`, an encoded effect, has an instruction that copies the source of the ability, if
/// that is meant (`own`), or an object bound to one of `vars`.
fn has_copy_of(v: &serde_json::Value, own: bool, vars: &[&str]) -> bool {
    match v {
        serde_json::Value::Array(items) => items.iter().any(|v| has_copy_of(v, own, vars)),
        serde_json::Value::Object(map) => {
            let copied = |of: &serde_json::Value| match of["ref"].as_str() {
                Some("SELF") => own,
                Some("BOUND") => of["var"].as_str().is_some_and(|var| vars.contains(&var)),
                _ => false,
            };
            map.get("op")
                .is_some_and(|op| *op == "COPY_SPELL_OR_ABILITY")
                && map.get("objects").is_some_and(copied)
                || map.values().any(|v| has_copy_of(v, own, vars))
        }
        _ => false,
    }
}

/// CR 707.10. Whether the trigger `t` with this `effect` copies `spell`, its source or an object of
/// its event.
fn copies_spell(
    t: &crate::triggers::PendingTrigger,
    effect: &impl serde::Serialize,
    spell: ObjectId,
) -> bool {
    use crate::triggers::EventField;
    let own = t.source == Some(spell);
    if own && t.bindings.contains_key("$storm") {
        return true;
    }
    let names = |field: &EventField| match field {
        EventField::Object(id) => *id == spell,
        EventField::Objects(ids) => ids.contains(&spell),
        _ => false,
    };
    let bound = t.bindings.iter().filter(|(_, field)| names(field));
    let vars: Vec<_> = bound.map(|(var, _)| var.as_str()).collect();
    (own || !vars.is_empty())
        && serde_json::to_value(effect).is_ok_and(|v| has_copy_of(&v, own, &vars))
}

/// CR 608.2h, 707.10. Whether the spell or ability `entry` targets `spell` and copies a target, for
/// example a spell that it countered before.
fn copies_target(entry: &crate::resolve::StackEntry, spell: ObjectId) -> bool {
    fn copies(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Array(all) => all.iter().any(copies),
            serde_json::Value::Object(map) => {
                map.get("op")
                    .is_some_and(|op| *op == "COPY_SPELL_OR_ABILITY")
                    && map.get("objects").is_some_and(|of| of["ref"] == "TARGET")
                    || map.values().any(copies)
            }
            _ => false,
        }
    }
    let target = ChoiceTarget::Object(spell);
    entry.targets.iter().any(|t| t.target == target)
        && serde_json::to_value(&entry.instructions).is_ok_and(|v| copies(&v))
}

impl World {
    /// Whether a trigger on the stack, or one that waits for it, copies `spell`, or a spell or
    /// ability on the stack copies it as its target.
    pub(super) fn has_copy_trigger(&self, spell: ObjectId) -> bool {
        self.play.stack.iter().any(|e| {
            matches!(&e.kind, EntryKind::Triggered(t) if copies_spell(t, &e.instructions, spell))
                || copies_target(e, spell)
        }) || self
            .play
            .waiting
            .iter()
            .any(|(t, ability)| copies_spell(t, ability, spell))
    }

    pub(super) fn departing_storm(&self, id: ObjectId) -> Option<StormSnapshot> {
        if !self.has_copy_trigger(id) && !self.copied_later(id) {
            return None;
        }
        self.spell_snapshot(id)
    }

    /// Everything that a copy of the spell `id` on the stack would need.
    pub(super) fn spell_snapshot(&self, id: ObjectId) -> Option<StormSnapshot> {
        let record = self.zones.object(id)?;
        let public = self.public_spell_definition(id).ok()?;
        let whole = public.is_none();
        Some(StormSnapshot {
            entry: self.play.stack.iter().find(|e| e.id == id)?.clone(),
            slots: self.play.slots.get(&id).cloned().unwrap_or_default(),
            target_controllers: self
                .play
                .target_controllers
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            proposal: self.play.proposals.get(&id).cloned().unwrap_or_default(),
            card: record.card,
            public: public.map(Box::new),
            back: whole && self.play.back_faces.contains(&id),
            mode: self
                .play
                .cost_layers
                .get(&id)
                .filter(|_| whole)
                .map(|(mode, _)| mode.clone()),
            announced: self.play.announced.get(&id).cloned(),
            memory: self.memories.get(id).cloned(),
            awaken: self.play.awaken.get(&id).cloned(),
            sneak: self.play.sneak.get(&id).copied(),
        })
    }

    /// CR 707.2, 708.2, 723.3c. What a copy of the spell `id` is if that isn't its whole card: a
    /// face-down spell has only its public values, and a prepared one only its spell face.
    fn public_spell_definition(
        &self,
        id: ObjectId,
    ) -> Result<Option<fineprint_dsl::card::CardDefinitionDSL>, Interrupt> {
        self.zones
            .object(id)
            .filter(|o| o.face_down || self.events.markers().is_prepare_spell(o.card))
            .map(|_| self.public_copy_definition(id))
            .transpose()
    }

    /// CR 608.2h, 707.10. The spells among `objects`, the source or an object of the event of a
    /// resolving trigger, that left the stack and are copied as they last existed there.
    fn departed_originals(&self, ctx: &EvalContext, objects: &ObjectSelectorAST) -> Vec<ObjectId> {
        use fineprint_dsl::expr::ReferenceAST;
        let named: Vec<_> = match objects {
            ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => ctx.source.into_iter().collect(),
            ObjectSelectorAST::Ref(ReferenceAST::Bound { var }) => ctx
                .bindings
                .get(var)
                .into_iter()
                .flatten()
                .filter_map(|r| match r {
                    interp::Referent::Object(id) => Some(*id),
                    interp::Referent::Player(_) => None,
                })
                .collect(),
            ObjectSelectorAST::Ref(ReferenceAST::Target { slot }) => ctx
                .slot_targets(*slot as usize)
                .filter_map(|r| match r {
                    interp::Referent::Object(id) => Some(id),
                    interp::Referent::Player(_) => None,
                })
                .collect(),
            _ => vec![],
        };
        let gone = |id: &ObjectId| {
            self.play.hooks.storm.contains_key(id) && self.play.stack.iter().all(|e| e.id != *id)
        };
        named.into_iter().filter(gone).collect()
    }

    fn storm_snapshot(&self, id: ObjectId) -> Option<&StormSnapshot> {
        self.play
            .hooks
            .active_storm
            .filter(|&source| source == id)
            .and_then(|_| self.play.hooks.storm.get(&id))
    }
    pub(super) fn copy_entry(&self, id: ObjectId) -> Option<&crate::resolve::StackEntry> {
        self.play
            .stack
            .iter()
            .find(|e| e.id == id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.entry))
    }
    fn copy_slots(&self, id: ObjectId) -> &[fineprint_dsl::ability::TargetSlotAST] {
        self.play
            .slots
            .get(&id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.slots))
            .map_or(&[], Vec::as_slice)
    }
    fn copy_proposal(&self, id: ObjectId) -> Option<&Proposal> {
        self.play
            .proposals
            .get(&id)
            .or_else(|| self.storm_snapshot(id).map(|s| &s.proposal))
    }
}

impl CopyState for World {
    fn can_be_copied(&self, id: ObjectId) -> bool {
        !self.copy_banned(id)
    }
    fn stack_object(&self, id: ObjectId) -> Option<StackObjectView> {
        let entry = self.copy_entry(id)?;
        let targets = self
            .copy_slots(id)
            .iter()
            .map(|s| {
                entry
                    .targets
                    .iter()
                    .filter(|t| t.slot == s.slot)
                    .map(|t| t.target)
                    .collect()
            })
            .collect();
        Some(StackObjectView {
            id,
            kind: if matches!(entry.kind, EntryKind::Spell(_)) {
                StackObjectKind::Spell
            } else {
                StackObjectKind::Ability
            },
            controller: entry.controller,
            proposal: Proposal {
                targets,
                ..self.copy_proposal(id).cloned().unwrap_or_default()
            },
        })
    }
    fn target_slots(&self, id: ObjectId, p: PlayerId) -> Vec<TargetSlotSpec> {
        self.slots_to_target(id, p, false)
    }
    fn copy_target_slots(&self, id: ObjectId, p: PlayerId) -> Vec<TargetSlotSpec> {
        self.slots_to_target(id, p, true)
    }
    fn put_copy_on_stack(
        &mut self,
        original: ObjectId,
        p: PlayerId,
        proposal: &Proposal,
    ) -> ObjectId {
        match self.create_stack_copy(original, p, proposal) {
            Ok(id) => id,
            Err(err) => {
                self.play.error = Some(err);
                original
            }
        }
    }
    fn division_slots(&self, id: ObjectId) -> Vec<usize> {
        let slots = self.copy_slots(id);
        self.copy_entry(id)
            .into_iter()
            .flat_map(|e| &e.instructions)
            .filter_map(|i| super::resolve::divided_slot(i, slots))
            .collect()
    }
    fn retarget(&mut self, id: ObjectId, targets: &[Vec<ChoiceTarget>]) {
        if self.play.target_controllers.contains_key(&id) {
            let declared = self.copy_slots(id).to_vec();
            self.remember_target_controllers(id, &declared, targets);
        }
        let mut slots = self.division_slots(id);
        if let Some(p) = self.play.proposals.get_mut(&id) {
            if let Some(d) = &mut p.division {
                // CR 115.7f. Shares belong to positions within each divided occurrence.
                if slots.is_empty() {
                    slots.extend(
                        p.targets
                            .iter()
                            .position(|ts| ts.iter().eq(d.iter().map(|(t, _)| t))),
                    );
                }
                for ((recipient, _), t) in d.iter_mut().zip(
                    slots
                        .into_iter()
                        .filter_map(|slot| targets.get(slot))
                        .flatten(),
                ) {
                    *recipient = *t;
                }
            }
            p.targets = targets.to_vec();
        }
        if let Some(entry) = self.play.stack.iter_mut().find(|e| e.id == id) {
            let old = std::mem::take(&mut entry.targets);
            entry.targets = self
                .play
                .slots
                .get(&id)
                .into_iter()
                .flatten()
                .zip(targets)
                .flat_map(|(s, ts)| {
                    ts.iter().map(move |&target| TargetRecord {
                        slot: s.slot,
                        target,
                    })
                })
                .collect();
            let controller = entry.controller;
            let new: std::collections::BTreeSet<_> = entry
                .targets
                .iter()
                .filter_map(|r| match r.target {
                    ChoiceTarget::Object(o) if !old.iter().any(|prev| prev.target == r.target) => {
                        Some(o)
                    }
                    _ => None,
                })
                .collect();
            let players = entry
                .targets
                .iter()
                .filter_map(|r| match r.target {
                    ChoiceTarget::Player(p) if !old.iter().any(|prev| prev.target == r.target) => {
                        Some(p)
                    }
                    _ => None,
                })
                .collect();
            // CR 115.7a, 707.10. A copy starts with the targets of the original, which nobody chooses.
            let changed = !old.is_empty();
            let told = self
                .targeted_all(controller, id, new, players, !changed)
                .and_then(|()| {
                    if changed {
                        self.targets_chosen(controller, id, true)
                    } else {
                        Ok(())
                    }
                });
            if let Err(err) = told {
                self.play.error = Some(err);
            }
        }
    }
}

impl World {
    /// The target slots of the object `id` on the stack, or with `copy` those of a copy of it,
    /// for which `id` is another object (CR 115.5, 707.10c).
    fn slots_to_target(&self, id: ObjectId, p: PlayerId, copy: bool) -> Vec<TargetSlotSpec> {
        let Some(entry) = self.copy_entry(id) else {
            return vec![];
        };
        let source = entry.source.unwrap_or(id);
        let mut ctx = super::environment::context(p, source);
        ctx.x = self
            .copy_proposal(id)
            .and_then(|a| a.costs.x)
            .and_then(|x| i64::try_from(x).ok());
        if let EntryKind::Triggered(t) = &entry.kind {
            super::triggers::bind_fields(&mut ctx, &t.bindings);
        }
        if copy {
            ctx.bindings
                .insert(super::resolve::FOR_A_COPY.into(), vec![]);
        }
        let spell = matches!(entry.kind, EntryKind::Spell(_));
        self.copy_slots(id)
            .iter()
            .map(|s| {
                let candidates: Vec<_> = self
                    .script_candidates(&ctx, s, &entry.instructions, spell)
                    .into_iter()
                    .filter(|t| copy || *t != ChoiceTarget::Object(id))
                    .collect();
                let groups = if s.previous.is_some()
                    || s.per_seat()
                    || s.single_graveyard == Some(true)
                    || s.group.is_some()
                {
                    let mut pool = candidates.clone();
                    pool.extend(
                        entry
                            .targets
                            .iter()
                            .filter(|t| t.slot == s.slot)
                            .map(|t| t.target),
                    );
                    if s.per_seat() {
                        self.controller_groups(
                            &pool,
                            self.play
                                .target_controllers
                                .get(&id)
                                .or_else(|| self.storm_snapshot(id).map(|v| &v.target_controllers)),
                        )
                    } else {
                        self.target_partitions(s, &pool)
                    }
                } else {
                    vec![]
                };
                let (mut min, mut max) = self.slot_bounds(&ctx, s);
                if matches!(
                    &s.x_bound,
                    Some(fineprint_dsl::ability::XBound::UpToValue(_))
                ) {
                    // CR 707.2. The number of targets was settled with the original.
                    let chosen = entry.targets.iter().filter(|t| t.slot == s.slot).count();
                    max = max.max(u32::try_from(chosen).unwrap_or(u32::MAX));
                } else if matches!(
                    &s.x_bound,
                    Some(fineprint_dsl::ability::XBound::ExactValue(_))
                ) {
                    let chosen = entry.targets.iter().filter(|t| t.slot == s.slot).count();
                    max = u32::try_from(chosen).unwrap_or(u32::MAX);
                    min = max;
                }
                TargetSlotSpec {
                    distinct_groups: s.distinct_groups(),
                    constraint: self.slot_constraint(
                        s,
                        candidates.iter().copied().chain(
                            entry
                                .targets
                                .iter()
                                .filter(|t| t.slot == s.slot)
                                .map(|t| t.target),
                        ),
                        ctx.x,
                    ),
                    previous: s.previous,
                    groups,
                    min: min.into(),
                    max: max.into(),
                    candidates,
                }
            })
            .collect()
    }
}
/// The exceptions of a copied spell (CR 707.9). Its colors come from its mana cost, so an effect
/// changes them, and the cost itself stays.
pub(super) fn spell_exceptions(
    except: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<crate::layers::CopyException>, Interrupt> {
    // CR 306.5b. A loyalty that is still to be worked out is checked as a number.
    if let Some(loyalty) = except.get(LOYALTY).filter(|v| v.is_object())
        && serde_json::from_value::<fineprint_dsl::expr::ValueExpressionAST>(loyalty.clone())
            .is_ok()
    {
        let mut known = except.clone();
        known.insert(LOYALTY.into(), 0.into());
        return crate::effects::value_exceptions(&known, &["noManaCost"]);
    }
    crate::effects::value_exceptions(except, &["noManaCost"])
}

/// The copy exception that sets the loyalty with which the copy enters.
const LOYALTY: &str = "startingLoyalty";

/// `face` with the types and abilities that `changes` give.
fn changed_face(
    face: &CardFaceDSL,
    changes: &[(
        fineprint_dsl::ability::Layer,
        crate::layers::LayerModification,
    )],
) -> CardFaceDSL {
    use crate::layers::LayerModification as M;
    let mut face = face.clone();
    for (_, change) in changes {
        match change {
            M::SetTypes {
                card_types,
                subtypes,
                ..
            } => {
                if let Some(types) = card_types {
                    face.card_types = types.iter().cloned().collect();
                }
                if let Some(types) = subtypes {
                    face.subtypes = types.iter().cloned().collect();
                }
            }
            M::RemoveAllAbilities => face.abilities.clear(),
            M::RemoveNonmanaAbilities => face.abilities.retain(|a| {
                crate::interp::is_of_kind(a, fineprint_dsl::expr::AbilityKindWanted::Mana)
            }),
            M::AddAbility(a) => face.abilities.push(a.clone()),
            _ => {}
        }
    }
    face
}

impl World {
    /// CR 400.7. Keeps `spell`, whose card is the object `id` in exile now, until it comes back.
    pub(super) fn delay_spell(&mut self, id: ObjectId, spell: StormSnapshot) {
        let mut all = std::mem::take(&mut self.play.delayed_spells);
        all.retain(|id, _| (self.zones.object(*id)).is_some_and(|o| o.zone == ZoneId::Exile));
        all.insert(id, spell);
        self.play.delayed_spells = all;
    }

    /// CR 707.10. The exiled card `id` goes back onto the stack as the spell that it was, with the
    /// modes, targets and values chosen for it then. It is not cast.
    pub(super) fn put_back_spell(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        if (self.zones.object(id)).is_none_or(|o| o.zone != ZoneId::Exile) {
            return Ok(());
        }
        let Some(spell) = self.play.delayed_spells.remove(&id) else {
            return Ok(());
        };
        let p = spell.entry.controller;
        // A face-down spell isn't its card, and its values can't be put on the card.
        if spell.public.is_some() || !self.game.turn_order().contains(&p) {
            return Ok(());
        }
        crate::effects::EffectHost::emit(
            self,
            choices,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object: id,
                request: MoveRequest {
                    controller: Some(p),
                    ..MoveRequest::new(ZoneKind::Stack)
                },
                cause: ZoneChangeCause::Other,
            }]),
        )?;
        let new = (self.zones.object_of_card(spell.card))
            .filter(|new| (self.zones.object(*new)).is_some_and(|o| o.zone == ZoneId::Stack));
        let Some(new) = new else {
            return Ok(());
        };
        if spell.back {
            self.play.back_faces.insert(new);
        }
        if let Some(mode) = &spell.mode {
            self.cost_layer(new, p, mode)?;
        }
        if let Some(memory) = spell.memory {
            let kept = self.memories.get_mut_or_default(new);
            *kept = memory;
            kept.set_copied();
        }
        if let Some(awaken) = spell.awaken {
            self.play.awaken.insert(new, awaken);
        }
        if let Some(sneak) = spell.sneak {
            self.play.sneak.insert(new, sneak);
        }
        if let Some(announced) = spell.announced {
            self.play.announced.insert(new, announced);
        }
        let mut entry = spell.entry;
        entry.id = new;
        entry.source = Some(new);
        entry.targets.clear();
        self.play.stack.push(entry);
        self.play.slots.insert(new, spell.slots);
        if !spell.target_controllers.is_empty() {
            (self.play.target_controllers).insert(new, spell.target_controllers);
        }
        let targets = spell.proposal.targets.clone();
        self.play.proposals.insert(new, spell.proposal);
        self.retarget(new, &targets);
        self.refresh_statics(&[new])
    }

    fn create_stack_copy(
        &mut self,
        original: ObjectId,
        p: PlayerId,
        proposal: &Proposal,
    ) -> Result<ObjectId, Interrupt> {
        let mut entry = self
            .copy_entry(original)
            .cloned()
            .ok_or_else(|| failure("original left stack".into()))?;
        let id = if let EntryKind::Spell(facts) = &mut entry.kind {
            let (original_card, public, back, mode) =
                if let Some(record) = self.zones.object(original) {
                    (
                        record.card,
                        self.public_spell_definition(original)?,
                        self.play.back_faces.contains(&original),
                        self.play
                            .cost_layers
                            .get(&original)
                            .map(|(mode, _)| mode.clone()),
                    )
                } else if let Some(s) = self.storm_snapshot(original) {
                    (s.card, s.public.as_deref().cloned(), s.back, s.mode.clone())
                } else {
                    return Err(failure("missing original".into()));
                };
            let whole = public.is_none();
            let def = match public {
                Some(def) => def,
                None => self
                    .defs
                    .get(&original_card)
                    .cloned()
                    .ok_or_else(|| failure("missing original".into()))?,
            };
            let card = self
                .game
                .issue_card_id()
                .map_err(|e| failure(e.to_string()))?;
            Arc::make_mut(&mut self.defs).insert(card, def);
            let id = self
                .zones
                .create_object(
                    &mut self.ids,
                    card,
                    p,
                    MoveRequest {
                        controller: Some(p),
                        ..MoveRequest::new(ZoneKind::Stack)
                    },
                )
                .map_err(|e| failure(e.to_string()))?;
            self.events.markers_mut().mark_spell_copy(card);
            self.note_double_faced_copy(card);
            if whole && back {
                self.play.back_faces.insert(id);
            }
            if whole && let Some(mode) = mode {
                self.cost_layer(id, p, &mode)?;
            }
            facts.is_copy = true;
            entry.source = Some(id);
            id
        } else {
            self.ids.issue().map_err(|e| failure(e.to_string()))?
        };
        if let Some(memory) = self
            .memories
            .get(original)
            .or_else(|| self.storm_snapshot(original)?.memory.as_ref())
            .cloned()
        {
            let copied = self.memories.get_mut_or_default(id);
            *copied = memory;
            copied.set_copied();
        }
        // CR 707.10. The copy was cast for the same awaken cost.
        let awaken = self.play.awaken.get(&original).cloned();
        if let Some(chosen) =
            awaken.or_else(|| self.storm_snapshot(original).and_then(|s| s.awaken.clone()))
        {
            self.play.awaken.insert(id, chosen);
        }
        self.play.links.entry_copied(original, id);
        // CR 707.10, 702.6e. A copy of an "equip luminary" ability attaches to a luminary too.
        if self.play.equip_luminaries.contains(&original) {
            self.play.equip_luminaries.insert(id);
        }
        // CR 707.10. What the creature returned to pay the original's cost was attacking.
        let sneak = self.play.sneak.get(&original).copied();
        if let Some(target) = sneak.or_else(|| self.storm_snapshot(original).and_then(|s| s.sneak))
        {
            self.play.sneak.insert(id, target);
        }
        // CR 707.10. The copy has the modes of the original. Who may know them stays the same:
        // its new controller may not know the source.
        let announced = self.play.announced.get(&original).cloned();
        if let Some(announced) = announced.or_else(|| {
            self.storm_snapshot(original)
                .and_then(|s| s.announced.clone())
        }) {
            self.play.announced.insert(id, announced);
        }
        entry.targets.clear();
        entry.id = id;
        entry.controller = p;
        entry.owner = p;
        if let EntryKind::Triggered(trigger) = &mut entry.kind {
            trigger.controller = p;
        }
        let spell = matches!(entry.kind, EntryKind::Spell(_));
        self.play.stack.push(entry);
        self.play
            .slots
            .insert(id, self.copy_slots(original).to_vec());
        self.play.proposals.insert(id, proposal.clone());
        if let Some(bindings) = self
            .play
            .target_controllers
            .get(&original)
            .or_else(|| self.storm_snapshot(original).map(|v| &v.target_controllers))
            .filter(|m| !m.is_empty())
            .cloned()
        {
            self.play.target_controllers.insert(id, bindings);
        }
        self.retarget(id, &proposal.targets);
        // CR 707.10. This occurrence has its own stack identity. It does
        // not increment the cast ledger or fire a spell-cast trigger.
        self.detect_events(&[crate::triggers::TriggerEvent::new(vec![
            fineprint_dsl::ability::EventKind::Copied,
        ])
        .with_object(None, Some(id))
        .with_player(p)
        .with_field(
            "spell",
            crate::triggers::EventField::Value(fineprint_dsl::ability::FilterValue::Bool(spell)),
        )])?;
        Ok(id)
    }
}

use crate::interp::{self, EvalContext, InterpEnv, Referent};
use fineprint_dsl::ability::CostAST;
use fineprint_dsl::effect::Instruction;

/// The face index and cast mode of each spell a nested cast may offer.
type Faces = &'static [(u32, &'static str)];
const FRONT_OR_CHOSEN: Faces = &[(0, "NORMAL"), (1, "NORMAL")];
const BACK_UP: Faces = &[(1, super::play::TRANSFORMED)];

/// What a `CAST_FROM` pays instead of the mana cost (CR 118.9).
fn nested_cost(without_paying: Option<bool>, alt: &Option<Vec<CostAST>>) -> Option<Vec<CostAST>> {
    if without_paying == Some(true) {
        Some(vec![])
    } else {
        alt.clone()
    }
}

impl World {
    /// CR 118.9. What casting the card `id` costs in place of its mana cost, if anything does.
    /// `None`: `keyword` names a cost that the card doesn't have.
    #[allow(clippy::option_option)]
    fn cast_from_cost(
        &self,
        id: ObjectId,
        without_paying: Option<bool>,
        alt: &Option<Vec<CostAST>>,
        keyword: Option<&str>,
    ) -> Option<Option<Vec<CostAST>>> {
        let Some(keyword) = keyword else {
            return Some(nested_cost(without_paying, alt));
        };
        self.own_keyword_cost(id, keyword).map(Some)
    }

    // CR 608.2g: no new priority window between the announcement and the
    // remaining instructions on the resolving object.
    pub(super) fn cast_nested(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
    ) -> Result<(), Interrupt> {
        self.cast_nested_as(choices, caster, object, alt, FRONT_OR_CHOSEN, None)
    }

    /// CR 712.2, 111.8. Only a card with a nonmodal double-faced layout of its own can be cast
    /// transformed; a token that left the battlefield never moves again.
    fn may_be_transformed_spell(&self, object: ObjectId) -> bool {
        self.nonmodal_back(object).is_some()
            && self
                .zones
                .object(object)
                .is_some_and(|o| !self.events.markers().is_token(o.card))
    }

    /// CR 608.2d, 608.2g. An optional cast during resolution must have
    /// an available legal face, even if the spell costs no mana.
    pub(super) fn nested_cast_offered(
        &self,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<bool, Interrupt> {
        let Instruction::CastFrom {
            objects, caster, ..
        } = i
        else {
            return Ok(false);
        };
        let mut local = Self::moved_source(ctx, objects);
        let ids = interp::select_objects(self, &local, objects)
            .map_err(broken)?
            .items;
        let (remaining, budget) = self.casting_limits(&local, i)?;
        let Some(caster) = self.caster_of(ctx, caster.as_ref())? else {
            return Ok(false);
        };
        local.controller = caster;
        if remaining == 0 {
            return Ok(false);
        }
        self.cast_candidates(&local, i, &ids, budget)
            .map(|options| !options.is_empty())
    }

    /// Who casts the spells of a CAST_FROM: the controller of the effect unless it names another
    /// player. `None` if that player isn't there.
    fn caster_of(
        &self,
        ctx: &EvalContext,
        caster: Option<&fineprint_dsl::expr::PlayerSelectorAST>,
    ) -> Result<Option<PlayerId>, Interrupt> {
        Ok(match caster {
            None => Some(ctx.controller),
            Some(who) => interp::resolve_players(self, ctx, who)
                .map_err(broken)?
                .items
                .first()
                .copied(),
        })
    }

    // CR 608.2h. A dynamic upper bound is evaluated once, even if
    // a later cast affects the number or characteristics it counted.
    fn casting_limits(
        &self,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(i64, Option<i64>), Interrupt> {
        let Instruction::CastFrom {
            max_spells,
            max_mana_value,
            ..
        } = i
        else {
            return Err(failure("expected casting instruction".into()));
        };
        let read = |n: &fineprint_dsl::expr::ValueExpressionAST| {
            interp::eval_value(self, ctx, n)
                .map(|v| v.max(0))
                .map_err(broken)
        };
        Ok((
            max_spells
                .as_ref()
                .map(read)
                .transpose()?
                .unwrap_or(i64::MAX),
            max_mana_value.as_ref().map(read).transpose()?,
        ))
    }

    // CR 601.3, 608.2g. A spell restriction applies to the chosen
    // face, not the characteristics of the card in its current zone.
    fn cast_candidates(
        &self,
        ctx: &EvalContext,
        i: &Instruction,
        ids: &[ObjectId],
        budget: Option<i64>,
    ) -> Result<Vec<(String, CastRequest)>, Interrupt> {
        let Instruction::CastFrom {
            offer,
            spell_filter,
            without_paying,
            alt_cost,
            alt_cost_keyword,
            transformed,
            spend_as,
            lands,
            additional_cost,
            ..
        } = i
        else {
            return Err(failure("expected casting instruction".into()));
        };
        let mut probe = self.clone();
        probe.play.rules = self.live_rules()?;
        let mut available = vec![];
        for &id in ids {
            let Some(record) = self.zones.object(id) else {
                continue;
            };
            if matches!(record.zone, ZoneId::Stack | ZoneId::Battlefield)
                || (offer.is_some() || spell_filter.is_some())
                    && self
                        .play
                        .knowledge
                        .can_identify(&self.zones, ctx.controller, id)
                        != Ok(true)
            {
                continue;
            }
            let faces = if *transformed == Some(true) {
                if !self.may_be_transformed_spell(id) {
                    continue;
                }
                BACK_UP
            } else {
                FRONT_OR_CHOSEN
            };
            let Some(cost) =
                self.cast_from_cost(id, *without_paying, alt_cost, alt_cost_keyword.as_deref())
            else {
                continue;
            };
            probe.play.nested_cost = cost.map(|cost| (id, cost));
            probe.play.spending = Some((id, *spend_as));
            probe.play.nested_price = additional_cost.clone().map(|cost| (id, cost));
            for (label, req) in probe.nested_options(ctx.controller, id, faces) {
                if spell_filter.is_some() || budget.is_some() {
                    let CastKind::Spell {
                        face_index,
                        cast_mode,
                    } = &req.kind
                    else {
                        continue;
                    };
                    let Some(view) =
                        probe.proposed_view(ctx.controller, id, *face_index, cast_mode)
                    else {
                        continue;
                    };
                    if budget.is_some_and(|limit| view.mana_value > limit) {
                        continue;
                    }
                    if let Some(filter) = spell_filter
                        && !interp::eval_predicate_object(&probe, ctx, filter, &view)
                            .map_err(broken)?
                    {
                        continue;
                    }
                }
                available.push((label, req));
            }
            if *lands == Some(true) {
                available.extend(probe.nested_land(ctx.controller, id));
            }
        }
        Ok(available)
    }

    /// CR 305.2, 305.3, 608.2g. The land faces of `object` that `p` may play while an
    /// instruction resolves: only during that player's turn and with a land play left. The
    /// request's mode is [`PLAY_LAND`], which no spell has.
    fn nested_land(&self, p: PlayerId, object: ObjectId) -> Vec<(String, CastRequest)> {
        use crate::actions::{ACTION_PLAY_LAND, ActionHost};
        if !self.timing(p).is_own_turn()
            || self.play.rules.land_plays_allowed(p) <= self.lands_played_this_turn(p)
            || matches!(
                self.play.rules.query(
                    p,
                    ACTION_PLAY_LAND,
                    fineprint_dsl::ability::RuleKind::PlayPermission
                ),
                crate::layers::Verdict::Prohibited { .. }
            )
        {
            return vec![];
        }
        (0..=1)
            .filter_map(|face_index| {
                let face = self.face_at(object, face_index)?;
                if crate::actions::land_prohibition(self, &self.play.rules, p, object, face_index)
                    .is_some()
                {
                    return None;
                }
                super::play::has_type(face, "Land").then(|| {
                    let kind = CastKind::Spell {
                        face_index,
                        cast_mode: PLAY_LAND.into(),
                    };
                    let req = CastRequest {
                        caster: p,
                        object,
                        kind,
                    };
                    (face.name.clone(), req)
                })
            })
            .collect()
    }

    // CR 608.2g. Lock the referenced cards only once. Each cast can
    // consume resources or otherwise change which spells are legal.
    fn offer_casts(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
        mut ids: Vec<ObjectId>,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::effect::CastOffer;
        let Instruction::CastFrom {
            offer,
            without_paying,
            alt_cost,
            alt_cost_keyword,
            spend_as,
            exile_on_graveyard,
            additional_cost,
            ..
        } = i
        else {
            return Err(failure("expected casting instruction".into()));
        };
        let (mut remaining, mut budget) = self.casting_limits(ctx, i)?;
        while remaining > 0 && !ids.is_empty() {
            let available = self.cast_candidates(
                ctx,
                i,
                if offer.is_some() { &ids } else { &ids[..1] },
                budget,
            )?;
            let Some(req) = Self::select_cast(
                choices,
                ctx.controller,
                ctx.source,
                &available,
                offer.is_some(),
                true,
            )?
            else {
                if offer.is_some() {
                    break;
                }
                ids.remove(0);
                continue;
            };
            let id = req.object;
            ids.retain(|o| *o != id);
            if let CastKind::Spell {
                face_index,
                cast_mode,
            } = &req.kind
                && cast_mode == PLAY_LAND
            {
                self.play_land(choices, ctx.controller, id, *face_index)?;
                remaining -= 1;
                if *offer == Some(CastOffer::One) {
                    break;
                }
                continue;
            }
            let card = self.zones.object(id).map(|o| o.card);
            self.play.rules = self.live_rules()?;
            let previous_limit = self.play.nested_x_limit;
            self.play.nested_x_limit = budget.and_then(|left| {
                let CastKind::Spell {
                    face_index,
                    cast_mode,
                } = &req.kind
                else {
                    return None;
                };
                let face = self.spell_face(id, *face_index, cast_mode)?;
                let n = super::symbols::mana_x_count(face.mana_cost.as_ref()?);
                let fixed = self
                    .proposed_view(ctx.controller, id, *face_index, cast_mode)?
                    .mana_value;
                Some((id, u64::try_from(left - fixed).ok()?.checked_div(n)?))
            });
            let keyword = alt_cost_keyword.as_deref();
            let cost = self.cast_from_cost(id, *without_paying, alt_cost, keyword);
            let price = additional_cost.clone().map(|cost| (id, cost));
            let previous_price = std::mem::replace(&mut self.play.nested_price, price);
            let result = self.with_cast_cost(id, cost.flatten(), *spend_as, |world| {
                world.cast_with_timing(req, choices, true)
            });
            self.play.nested_price = previous_price;
            self.play.nested_x_limit = previous_limit;
            result?;
            let Some(spell) = card
                .and_then(|card| self.zones.object_of_card(card))
                .filter(|new| {
                    *new != id
                        && self
                            .zones
                            .object(*new)
                            .is_some_and(|o| o.zone == ZoneId::Stack)
                })
            else {
                continue;
            };
            remaining -= 1;
            if let Some(left) = &mut budget {
                let value = crate::interp::InterpEnv::object(self, spell)
                    .ok_or_else(|| failure("missing cast spell".into()))?
                    .mana_value;
                if value > *left {
                    return Err(failure("total mana value exceeded".into()));
                }
                *left -= value;
            }
            self.mark_cast_destination(id, card, *exile_on_graveyard);
            if *offer == Some(CastOffer::One) {
                break;
            }
        }
        Ok(())
    }

    fn mark_cast_destination(&mut self, id: ObjectId, card: Option<CardId>, exile: Option<bool>) {
        // CR 400.7. Only the card actually cast by this action
        // receives the replacement. A skipped cast creates none.
        if exile == Some(true)
            && let Some(spell) = card.and_then(|card| self.zones.object_of_card(card))
            && spell != id
            && self
                .zones
                .object(spell)
                .is_some_and(|o| o.zone == ZoneId::Stack)
        {
            self.play.stack_grave_exile.insert(spell);
        }
    }

    /// CR 400.7j. The context in which `objects` finds what SELF became when an earlier
    /// instruction of the same ability moved it.
    fn moved_source(ctx: &EvalContext, objects: &ObjectSelectorAST) -> EvalContext {
        let mut local = ctx.clone();
        if matches!(
            objects,
            ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef)
        ) && let Some([interp::Referent::Object(id)]) = ctx
            .bindings
            .get(super::activated_keywords::MOVED_BY_ABILITY)
            .map(Vec::as_slice)
        {
            local.source = Some(*id);
        }
        local
    }

    fn cast_nested_as(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
        faces: Faces,
        spend_as: Option<fineprint_dsl::effect::SpendAs>,
    ) -> Result<(), Interrupt> {
        let Some(record) = self.zones.object(object) else {
            return Ok(());
        };
        let zone = super::environment::zone(record.zone.kind());
        if matches!(zone, Zone::Stack | Zone::Battlefield) {
            return Ok(());
        }
        let rules = self.live_rules()?;
        if !faces
            .iter()
            .any(|&face| self.may_cast_as(&rules, caster, zone, object, face))
        {
            return Ok(());
        }
        self.play.rules = rules;
        self.with_cast_cost(object, alt, spend_as, |world| {
            world.choose_nested_face(choices, caster, object, faces)
        })
    }

    fn with_cast_cost(
        &mut self,
        object: ObjectId,
        alt: Option<Vec<CostAST>>,
        spend_as: Option<fineprint_dsl::effect::SpendAs>,
        action: impl FnOnce(&mut Self) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        let was_reversed = self.play.reversed;
        let previous = self.play.nested_cost.take();
        self.play.nested_cost = alt.map(|nodes| (object, nodes));
        let previous_spending = self.play.spending.replace((object, spend_as));
        let result = action(self);
        self.play.spending = previous_spending;
        self.play.nested_cost = previous;
        self.play.reversed = was_reversed;
        result
    }

    /// The legal and payable spells among `faces` of `object`, with their names.
    fn nested_options(
        &self,
        caster: PlayerId,
        object: ObjectId,
        faces: Faces,
    ) -> Vec<(String, CastRequest)> {
        let Some(record) = self.zones.object(object) else {
            return vec![];
        };
        let zone = super::environment::zone(record.zone.kind());
        faces
            .iter()
            .filter_map(|&(face_index, mode)| {
                let face = self.spell_face(object, face_index, mode)?;
                // CR 305.9. A land is never cast.
                if super::play::has_type(face, "Land")
                    || !self.may_cast_as(&self.play.rules, caster, zone, object, (face_index, mode))
                {
                    return None;
                }
                let req = CastRequest {
                    caster,
                    object,
                    kind: CastKind::Spell {
                        face_index,
                        cast_mode: mode.into(),
                    },
                };
                self.castable(&req, face).then(|| (face.name.clone(), req))
            })
            .collect()
    }

    fn face_down_request(caster: PlayerId, object: ObjectId) -> CastRequest {
        CastRequest {
            caster,
            object,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "MORPH".into(),
            },
        }
    }

    /// The cards among `ids` that `caster` can cast face down without paying (CR 708.4).
    pub(super) fn face_down_options(
        &self,
        caster: PlayerId,
        mut ids: Vec<ObjectId>,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let mut probe = self.clone();
        probe.play.rules = self.live_rules()?;
        ids.retain(|&id| {
            let Some(record) = probe.zones.object(id) else {
                return false;
            };
            let zone = super::environment::zone(record.zone.kind());
            probe.play.nested_cost = Some((id, vec![]));
            let req = Self::face_down_request(caster, id);
            !matches!(zone, Zone::Stack | Zone::Battlefield)
                && probe.may_cast_as(&probe.play.rules, caster, zone, id, (0, "MORPH"))
                && (probe.face_at(id, 0)).is_some_and(|face| probe.castable(&req, face))
        });
        Ok(ids)
    }

    /// Casts `object` face down without paying. The permanent that a `masked` spell becomes is
    /// turned face up by [`World::unmask`].
    pub(super) fn cast_face_down(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        masked: bool,
    ) -> Result<(), Interrupt> {
        let card = self.zones.object(object).map(|o| o.card);
        self.play.rules = self.live_rules()?;
        let req = Self::face_down_request(caster, object);
        self.with_cast_cost(object, Some(vec![]), None, |world| {
            world.cast_with_timing(&req, choices, true)
        })?;
        if masked
            && let Some(spell) = card.and_then(|card| self.zones.object_of_card(card))
            && let Some((profile, _)) = self.play.cost_layers.get_mut(&spell)
        {
            *profile = super::resolve::MASKED.into();
        }
        Ok(())
    }

    /// CR 305.2, 608.2g. `player` plays `object` as an instruction resolves, as a land or as a
    /// spell for its costs. `false` if no face of it can be played.
    pub(super) fn play_from_effect(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        object: ObjectId,
        source: Option<ObjectId>,
    ) -> Result<bool, Interrupt> {
        self.play.rules = self.live_rules()?;
        let mut probe = self.clone();
        probe.play.nested_cost = None;
        probe.play.spending = Some((object, None));
        let mut options = probe.nested_options(player, object, FRONT_OR_CHOSEN);
        options.extend(probe.nested_land(player, object));
        let chosen = Self::select_cast(choices, player, source, &options, false, true)?;
        let Some(req) = chosen else {
            return Ok(false);
        };
        if let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
            && cast_mode == PLAY_LAND
        {
            self.play_land(choices, player, object, *face_index)?;
        } else {
            self.with_cast_cost(object, None, None, |world| {
                world.cast_with_timing(req, choices, true)
            })?;
        }
        Ok(true)
    }

    /// CR 701.57a. The faces of `object` that `caster` can cast without paying the mana cost, as a
    /// spell with mana value `limit` or less.
    pub(super) fn free_options(
        &self,
        caster: PlayerId,
        object: ObjectId,
        limit: i64,
    ) -> Result<Vec<(String, CastRequest)>, Interrupt> {
        let mut probe = self.clone();
        probe.play.rules = self.live_rules()?;
        probe.play.nested_cost = Some((object, vec![]));
        let mut options = probe.nested_options(caster, object, FRONT_OR_CHOSEN);
        options.retain(|(_, req)| match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => probe
                .proposed_view(caster, object, *face_index, cast_mode)
                .is_some_and(|view| view.mana_value <= limit),
            _ => false,
        });
        Ok(options)
    }

    /// Casts one of the [`World::free_options`] of `object`.
    pub(super) fn cast_free_option(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        options: &[(String, CastRequest)],
    ) -> Result<(), Interrupt> {
        self.play.rules = self.live_rules()?;
        self.with_cast_cost(object, Some(vec![]), None, |world| match Self::select_cast(
            choices,
            caster,
            Some(object),
            options,
            false,
            false,
        )? {
            Some(req) => world.cast_with_timing(req, choices, true),
            None => Ok(()),
        })
    }

    // CR 601.2a. Select only from legal spell faces. A printed land
    // face does not prevent the player from casting the other face.
    fn choose_nested_face(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        object: ObjectId,
        faces: Faces,
    ) -> Result<(), Interrupt> {
        let options = self.nested_options(caster, object, faces);
        let Some(req) = Self::select_cast(choices, caster, Some(object), &options, false, false)?
        else {
            return Ok(());
        };
        self.cast_with_timing(req, choices, true)
    }

    fn select_cast<'a>(
        choices: &mut ChoiceContext<'_>,
        caster: PlayerId,
        source: Option<ObjectId>,
        options: &'a [(String, CastRequest)],
        optional: bool,
        private: bool,
    ) -> Result<Option<&'a CastRequest>, Interrupt> {
        use crate::choice::*;
        if options.is_empty() {
            return Ok(None);
        }
        if !optional && options.len() == 1 {
            return Ok(Some(&options[0].1));
        }
        let mut labels = vec![];
        if optional {
            labels.push("Stop casting".to_owned())
        }
        for (name, req) in options {
            labels.push(if private {
                format!("{} ({})", name, req.object.get())
            } else {
                name.clone()
            });
        }
        let question = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: caster,
            choice_type: ChoiceType::ChooseModes,
            reason: ChoiceReason {
                cr: "CR 601.2a".into(),
                source,
            },
            min: 1,
            max: 1,
            hidden: private,
            reveal_to: if private { vec![caster] } else { vec![] },
            default_on_timeout: ChoiceResponse::SelectModes { modes: vec![0] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseModes {
                labels,
                repeats_allowed: false,
                mode_costs: vec![],
            },
        };
        let answer = choices.ask(question.clone())?;
        question.validate(&answer).map_err(failure)?;
        let ChoiceResponse::SelectModes { modes } = answer else {
            return Err(failure("expected spell face".into()));
        };
        Ok((modes[0] as usize)
            .checked_sub(usize::from(optional))
            .map(|index| &options[index].1))
    }

    // CR 707.10b. Abilities have a separate stack identity but no card
    // in the stack zone. Only include them for an unrestricted stack slot
    // used by an instruction accepting a spell or ability.
    pub(super) fn script_candidates(
        &self,
        ctx: &EvalContext,
        slot: &TargetSlotAST,
        script: &[Instruction],
        spell: bool,
    ) -> Vec<ChoiceTarget> {
        if slot.if_cost.is_some() && slot.max == 0 {
            return vec![];
        }
        let mut out = if spell {
            self.spell_candidates(ctx, slot)
        } else {
            self.candidates(ctx, slot)
        };
        if super::carnival::augment(script) {
            out.retain(|t| matches!(t,ChoiceTarget::Object(id) if self.can_augment(*id)));
        }
        if slot.stack_kind.is_none() && slot.stack_targets.is_none() && let ObjectSelectorAST::Filter(filter)=&slot.selector
            && filter.predicate.is_none() && filter.count.is_none()
            && filter.zones.as_ref().is_some_and(|z|z.contains(&Zone::Stack))
            && script.iter().any(|i|matches!(i,
                Instruction::CopySpellOrAbility{objects:ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target{slot:s}),..}
                | Instruction::ChangeTargets{objects:ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target{slot:s}),..}
                if *s==slot.slot)){
            out.extend(self.play.stack.iter().filter(|e|!matches!(e.kind,EntryKind::Spell(_)) && self.influence(ctx.controller,e.controller)).map(|e|ChoiceTarget::Object(e.id)));
            out.sort();
            out.dedup();
        }
        out
    }

    /// The spells and abilities on the stack that `selector` names. An ability has no object in the
    /// stack zone: only a target or a captured variable can name it (CR 602.2a).
    pub(super) fn stack_entries_of(
        &self,
        ctx: &EvalContext,
        selector: &ObjectSelectorAST,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        use fineprint_dsl::expr::ReferenceAST as R;
        let named: Vec<interp::Referent> = match selector {
            ObjectSelectorAST::Ref(R::Target { slot }) => {
                ctx.slot_targets(*slot as usize).collect()
            }
            ObjectSelectorAST::Ref(R::Bound { var }) => {
                (ctx.bindings.get(var).into_iter().flatten().copied()).collect()
            }
            _ => (interp::select_objects(self, ctx, selector)
                .map_err(broken)?
                .items)
                .into_iter()
                .map(interp::Referent::Object)
                .collect(),
        };
        let mut found: Vec<_> = (named.into_iter())
            .filter_map(|r| match r {
                interp::Referent::Object(id) => Some(id),
                _ => None,
            })
            .filter(|id| self.play.stack.iter().any(|e| e.id == *id))
            .collect();
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }

    /// CR 107.3a. The X of the spell or activated ability `id` becomes `n` if it has one.
    pub(super) fn set_stack_x(&mut self, id: ObjectId, n: i64) {
        let old = self
            .memories
            .get(id)
            .and_then(|m| m.spell_history().cloned());
        if let Some(mut history) = old
            && history.x_value.is_some()
        {
            history.x_value = Some(n);
            self.memories
                .get_mut_or_default(id)
                .set_spell_history(history);
        }
        if let Some(p) = self.play.proposals.get_mut(&id)
            && p.costs.x.is_some()
        {
            p.costs.x = u64::try_from(n).ok();
        }
    }

    pub(super) fn stack_instruction(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        i: &Instruction,
    ) -> Result<(), Interrupt> {
        let objects = match i {
            Instruction::CopySpellOrAbility { objects, .. }
            | Instruction::ChangeTargets { objects, .. }
            | Instruction::CastFrom { objects, .. } => objects,
            _ => return Err(failure("expected stack instruction".into())),
        };
        let moved =
            matches!(i, Instruction::CastFrom { .. }).then(|| Self::moved_source(ctx, objects));
        let ctx = moved.as_ref().unwrap_or(ctx);
        // CR 608.2h, 707.10. The trigger still copies the spell.
        let departed = if matches!(i, Instruction::CopySpellOrAbility { .. }) {
            self.departed_originals(ctx, objects)
        } else {
            vec![]
        };
        let mut direct =
            if let ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Target { slot }) =
                objects
            {
                ctx.slot_targets(*slot as usize)
                    .filter_map(|r| match r {
                        interp::Referent::Object(id)
                            if self.play.stack.iter().any(|e| e.id == id) =>
                        {
                            Some(id)
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            } else if let ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::Bound { var }) =
                objects
                && matches!(
                    i,
                    Instruction::CopySpellOrAbility { .. } | Instruction::ChangeTargets { .. }
                )
            {
                // CR 602.2a. An ability has a stack identity but no card
                // in the stack zone. Never substitute the source card.
                ctx.bindings
                    .get(var)
                    .into_iter()
                    .flatten()
                    .filter_map(|r| match r {
                        interp::Referent::Object(id)
                            if self.play.stack.iter().any(|e| e.id == *id) =>
                        {
                            Some(*id)
                        }
                        _ => None,
                    })
                    .collect()
            } else {
                Vec::new()
            };
        direct.extend(&departed);
        let ids = if !direct.is_empty() {
            direct
        } else {
            interp::select_objects(self, ctx, objects)
                .map_err(broken)?
                .items
        };
        // CR 608.2g. From here on the casting player is meant.
        let cast_by;
        let ctx = if let Instruction::CastFrom {
            caster: Some(who), ..
        } = i
        {
            let Some(caster) = self.caster_of(ctx, Some(who))? else {
                return Ok(());
            };
            let mut local = ctx.clone();
            local.controller = caster;
            cast_by = local;
            &cast_by
        } else {
            ctx
        };
        if matches!(
            i,
            Instruction::CastFrom {
                max_spells: Some(_),
                ..
            } | Instruction::CastFrom {
                max_mana_value: Some(_),
                ..
            } | Instruction::CastFrom { offer: Some(_), .. }
                | Instruction::CastFrom {
                    additional_cost: Some(_),
                    ..
                }
                | Instruction::CastFrom {
                    lands: Some(true),
                    ..
                }
                | Instruction::CastFrom {
                    spell_filter: Some(_),
                    ..
                }
        ) {
            return self.offer_casts(choices, ctx, i, ids);
        }
        // CR 101.4, 707.10. The original effect selects the objects.
        // The copying players choose new targets in APNAP order.
        let copiers = if let Instruction::CopySpellOrAbility { copier, .. } = i {
            let players = match copier {
                Some(selector) => crate::effects::players_of(self, ctx, selector)?,
                None => vec![ctx.controller],
            };
            let copied = ids
                .iter()
                .filter(|&id| departed.contains(id) || self.copy_entry(*id).is_some());
            self.reserve_objects(copied.count().saturating_mul(players.len()))?;
            players
        } else {
            vec![ctx.controller]
        };
        for (copier, id) in copiers
            .into_iter()
            .flat_map(|p| ids.iter().copied().map(move |id| (p, id)))
        {
            match i {
                Instruction::CopySpellOrAbility {
                    new_targets,
                    for_each_target,
                    except,
                    grants,
                    ..
                } => {
                    let previous = self.play.hooks.active_storm;
                    let gone = departed.contains(&id).then_some(id).or(previous);
                    let given = grants
                        .iter()
                        .flatten()
                        .map(|a| self.given_ability(ctx, a))
                        .collect::<Result<Vec<_>, _>>()?;
                    // CR 707.10e. One copy for each other possible target.
                    let mut requests: Vec<NewTargets> = match for_each_target {
                        Some(wanted) => {
                            self.play.hooks.active_storm = gone;
                            let others = self.other_targets(ctx, id, wanted);
                            self.play.hooks.active_storm = previous;
                            self.reserve_objects(others.len())?;
                            others.into_iter().map(NewTargets::Specified).collect()
                        }
                        None if *new_targets == Some(true) => vec![NewTargets::MayChoose],
                        None => vec![NewTargets::Keep],
                    };
                    if !requests.is_empty() {
                        self.play.hooks.active_storm = gone;
                        let more = self.more_copies(copier, id);
                        self.play.hooks.active_storm = previous;
                        self.reserve_objects(more)?;
                        requests.extend((0..more).map(|_| NewTargets::MayChoose));
                    }
                    let mut except = except.clone();
                    if let Some(value) = except.as_mut().and_then(|map| map.get_mut(LOYALTY))
                        && value.is_object()
                    {
                        let amount = serde_json::from_value(value.clone()).map_err(broken)?;
                        let n = interp::eval_value(self, ctx, &amount).map_err(broken)?;
                        *value = n.max(0).into();
                    }
                    let exceptions = except
                        .as_ref()
                        .map(spell_exceptions)
                        .transpose()?
                        .unwrap_or_default();
                    // CR 105.3. The face of the copy keeps its mana cost, so its colors are changed
                    // by an effect.
                    use crate::layers::{CopyException, LayerModification};
                    let colors: Vec<_> = exceptions
                        .iter()
                        .filter_map(|e| match e {
                            CopyException::SetColors(c) => Some(LayerModification::SetColors(*c)),
                            CopyException::AddColors(c) => Some(LayerModification::AddColors(*c)),
                            _ => None,
                        })
                        .collect();
                    let epic = self.epic_original(ctx, objects);
                    for new_targets in requests {
                        self.play.hooks.active_storm = gone;
                        let result = copy_spell_or_ability(
                            self,
                            choices,
                            &CopyRequest {
                                original: id,
                                copier,
                                new_targets,
                            },
                        );
                        self.play.hooks.active_storm = previous;
                        if let CopyOutcome::Copied { copy, .. } = result? {
                            // CR 707.9. An ability has no characteristics to change.
                            if !exceptions.is_empty()
                                && let Some(card) = self.zones.object(copy).map(|o| o.card)
                                && let Some(def) = Arc::make_mut(&mut self.defs).get_mut(&card)
                            {
                                super::tokens::except_copy(def, &exceptions)
                                    .map_err(Interrupt::Error)?;
                            }
                            // CR 611.2a, 611.2c. The permanent that the copy becomes keeps them.
                            if self.zones.object(copy).is_some() {
                                self.give_abilities(copy, copier, &given)?;
                                self.give_abilities(copy, copier, &colors)?;
                            }
                            if epic.is_some() {
                                self.remove_epic(copy)?;
                            }
                        }
                    }
                    self.check_action()?;
                }
                // CR 115.7b. "Change a target of … to this creature."
                Instruction::ChangeTargets {
                    choice,
                    to: Some(to),
                    ..
                } => {
                    let new = interp::select_objects(self, ctx, to).map_err(broken)?.items;
                    let &[new] = new.as_slice() else {
                        continue;
                    };
                    let chooser = match choice {
                        None => Some(ctx.controller),
                        Some(choice) => interp::resolve_players(self, ctx, &choice.chooser)
                            .map_err(broken)?
                            .items
                            .first()
                            .copied(),
                    };
                    if let Some(chooser) = chooser {
                        let target = ChoiceTarget::Object(new);
                        crate::casting::change_target_to(self, choices, id, chooser, target)?;
                        self.check_action()?;
                    }
                }
                Instruction::ChangeTargets {
                    choice, new_target, ..
                } => {
                    let (chooser, mode) = if let Some(choice) = choice {
                        let players =
                            interp::resolve_players(self, ctx, &choice.chooser).map_err(broken)?;
                        let Some(&p) = players.items.first() else {
                            continue;
                        };
                        let one = choice
                            .max
                            .as_ref()
                            .is_some_and(|v| interp::eval_value(self, ctx, v) == Ok(1));
                        (
                            p,
                            if one {
                                ChangeMode::One
                            } else if choice.up_to == Some(true) {
                                ChangeMode::Any
                            } else {
                                ChangeMode::All
                            },
                        )
                    } else {
                        (ctx.controller, ChangeMode::All)
                    };
                    let required = mode == ChangeMode::One
                        && choice
                            .as_ref()
                            .and_then(|c| c.min.as_ref())
                            .is_some_and(|min| interp::eval_value(self, ctx, min) == Ok(1));
                    crate::casting::change_targets_among(
                        self,
                        choices,
                        &ChangeRequest {
                            object: id,
                            chooser,
                            mode,
                        },
                        required,
                        &|w: &World, target| {
                            new_target
                                .as_deref()
                                .is_none_or(|p| w.target_fits(ctx, p, target))
                        },
                    )?;
                    self.check_action()?;
                }
                Instruction::CastFrom {
                    exile_on_graveyard,
                    spend_as,
                    without_paying,
                    alt_cost,
                    alt_cost_keyword,
                    transformed,
                    ..
                } => {
                    let card = self.zones.object(id).map(|o| o.card);
                    let keyword = alt_cost_keyword.as_deref();
                    let cost = self.cast_from_cost(id, *without_paying, alt_cost, keyword);
                    let Some(cost) = cost else {
                        continue;
                    };
                    let faces = if *transformed == Some(true) {
                        if !self.may_be_transformed_spell(id) {
                            continue;
                        }
                        BACK_UP
                    } else {
                        FRONT_OR_CHOSEN
                    };
                    self.cast_nested_as(choices, ctx.controller, id, cost, faces, *spend_as)?;
                    self.mark_cast_destination(id, card, *exile_on_graveyard);
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    /// CR 115.7a. Whether `target` is what the effect that changes targets asks for.
    fn target_fits(
        &self,
        ctx: &EvalContext,
        wanted: &fineprint_dsl::expr::PredicateAST,
        target: ChoiceTarget,
    ) -> bool {
        match target {
            ChoiceTarget::Player(p) => interp::eval_predicate_player(self, ctx, wanted, p),
            ChoiceTarget::Object(o) => match InterpEnv::object(self, o) {
                Some(view) => interp::eval_predicate_object(self, ctx, wanted, &view),
                None => Ok(false),
            },
        }
        .unwrap_or(false)
    }

    /// Gives `id` abilities for as long as it is this object. They are no copiable values of it.
    pub(super) fn give_abilities(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
        given: &[crate::layers::LayerModification],
    ) -> Result<(), Interrupt> {
        for modification in given {
            let timestamp = self
                .game
                .stamp_resolved_effect()
                .map_err(|e| failure(e.to_string()))?;
            let effect = crate::layers::ContinuousEffect {
                source: Some(id),
                controller,
                timestamp,
                layer: match modification {
                    crate::layers::LayerModification::SetColors(_)
                    | crate::layers::LayerModification::AddColors(_) => {
                        fineprint_dsl::ability::Layer::L5
                    }
                    _ => fineprint_dsl::ability::Layer::L6,
                },
                is_cda: false,
                origin: crate::layers::EffectOrigin::Resolved,
                affected: crate::layers::Affected::Objects([id].into()),
                modification: modification.clone(),
            };
            self.game
                .register_effect(effect, None)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    /// CR 707.10e. The objects and players that `wanted` selects and that the stack object `id`
    /// doesn't target. Whether it could target them is judged as each copy is made.
    fn other_targets(
        &self,
        ctx: &EvalContext,
        id: ObjectId,
        wanted: &ObjectSelectorAST,
    ) -> Vec<ChoiceTarget> {
        let slot = fineprint_dsl::ability::TargetSlotAST {
            slot: 0,
            chooser: None,
            selector: wanted.clone(),
            min: 1,
            max: 1,
            x_bound: None,
            single_graveyard: None,
            per_opponent: None,
            per_player: None,
            only_as_chosen: None,
            group: None,
            total: None,
            previous: None,
            stack_kind: None,
            stack_targets: None,
            if_cost: None,
            random: None,
        };
        let mut found = self.raw_candidates(ctx, &slot);
        let entry = self.copy_entry(id);
        found.retain(|t| entry.is_some_and(|e| e.targets.iter().all(|r| r.target != *t)));
        found.sort();
        found.dedup();
        found
    }

    /// CR 201.4, 608.2d. The controller chooses the name of one of the cards `ids` that the source
    /// has not chosen before. `None` once every name was chosen.
    fn choose_named_card(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        ids: Vec<String>,
    ) -> Result<Option<CardDefinitionDSL>, Interrupt> {
        let source = ctx.source.ok_or_else(|| broken("missing source"))?;
        let memory =
            (self.memories.get(source)).or_else(|| self.lki.get(source).map(|last| last.memory()));
        let key = |id: &str| format!("named.{id}");
        let mut left = BTreeMap::new();
        for id in ids {
            let def = self.catalog.get(&id);
            let def = def.ok_or_else(|| broken("a named card that nobody registered"))?;
            let name = def.faces.first().map(|f| f.name.clone());
            let name = name.ok_or_else(|| broken("a named card without a name"))?;
            if memory.is_none_or(|m| m.choice(&key(&id)).is_none())
                && left.insert(name, id).is_some()
            {
                return Err(broken("two named cards with one name"));
            }
        }
        if left.is_empty() {
            return Ok(None);
        }
        let names = left.keys().cloned().collect();
        let name = super::replacement::text(choices, ctx.controller, source, "CARD_NAME", names)?;
        let id = left
            .remove(&name)
            .ok_or_else(|| broken("unknown card name"))?;
        crate::effects::FlowHost::remember(
            self,
            Some(source),
            &key(&id),
            fineprint_dsl::effect::MemoryStore::Memory,
            crate::effects::Remembered::Value(1),
        )
        .map_err(Interrupt::Error)?;
        Ok(self.catalog.get(&id).cloned())
    }

    // CR 707.12: the copy is a separate card in the original zone.
    pub(super) fn cast_card_copy(
        &mut self,
        call: &crate::native::NativeCall<'_>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<crate::native::NativeOutput, Interrupt> {
        let ctx = self
            .play
            .hooks
            .current
            .clone()
            .ok_or_else(|| failure("missing selector context".into()))?;
        let named = call.params.get(crate::support::smoke::NAMED_CARDS);
        let selector: Option<ObjectSelectorAST> = match call.params.get("objects") {
            Some(raw) if named.is_none() => {
                Some(serde_json::from_value(raw.clone()).map_err(broken)?)
            }
            None if named.is_some() => None,
            _ => return Err(broken("one of a copy selector and named cards")),
        };
        let free = match call.params.get("withoutPaying") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| broken("expected withoutPaying boolean"))?,
        };
        let optional = match call.params.get("optional") {
            None => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| broken("expected optional boolean"))?,
        };
        // CR 608.2h. "Any number of the copies" is one offer over all of them.
        let offer: Option<fineprint_dsl::effect::CastOffer> = call
            .params
            .get("offer")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(broken)?;
        let max_mana_value: Option<fineprint_dsl::expr::ValueExpressionAST> = call
            .params
            .get("maxManaValue")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(broken)?;
        // CR 118.9. "You may cast the copy for ..." instead of its mana cost.
        let alt_cost: Option<Vec<CostAST>> = call
            .params
            .get("altCost")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(broken)?;
        if free && alt_cost.is_some() {
            return Err(broken("a copy cast without paying has no other cost"));
        }
        // CR 601.2f. "That copy costs {2} less to cast."
        let less = match call.params.get("less") {
            None => None,
            Some(v) => Some(v.as_i64().ok_or_else(|| broken("expected a price"))?),
        };
        if max_mana_value.is_some() && offer.is_none() {
            return Err(broken("a total mana value without an offer"));
        }
        // CR 707.12. The player who copies the cards and casts the copies.
        let caster = match call.params.get("caster") {
            None => call.controller,
            Some(raw) => {
                let named = serde_json::from_value(raw.clone()).map_err(broken)?;
                match crate::effects::players_of(self, &ctx, &named)?.as_slice() {
                    [one] => *one,
                    [] => return Ok(crate::native::NativeOutput::default()),
                    _ => return Err(broken("a copy has one caster")),
                }
            }
        };
        let mut copies = Vec::new();
        let originals = match (self.encoded_card(call), &selector) {
            (Some(card), _) => vec![card],
            (None, Some(selector)) => {
                interp::select_objects(self, &ctx, selector)
                    .map_err(broken)?
                    .items
            }
            (None, None) => vec![],
        };
        let mut found: Vec<(ZoneKind, CardDefinitionDSL)> = (originals.iter())
            .filter_map(|&id| {
                let (zone, card) = match self.zones.object(id) {
                    Some(o) => (Some(o.zone.kind()), o.card),
                    None => (None, self.lki.get(id)?.card()),
                };
                let def = self.defs.get(&card)?.clone();
                // A token isn't a card, and has no characteristics off the battlefield.
                let token = matches!(
                    def.layout,
                    fineprint_dsl::card::LayoutBehavior::Token
                        | fineprint_dsl::card::LayoutBehavior::DfcToken
                );
                let zone = match zone {
                    // A copy of the card of a permanent, there or gone, is made in exile.
                    None | Some(ZoneKind::Battlefield) if !token => ZoneKind::Exile,
                    zone => zone?,
                };
                Some((zone, def))
            })
            .collect();
        if let Some(named) = named {
            let ids = serde_json::from_value(named.clone()).map_err(broken)?;
            let def = self.choose_named_card(choices, &ctx, ids)?;
            found.extend(def.map(|def| (ZoneKind::Exile, def)));
        }
        self.reserve_objects(found.len())?;
        for (zone, def) in found {
            let card = self
                .game
                .issue_card_id()
                .map_err(|e| failure(e.to_string()))?;
            Arc::make_mut(&mut self.defs).insert(card, def);
            let copy = self
                .with_context(|ec| ec.create_card_copy(card, caster, zone, None))
                .map_err(|e| failure(e.to_string()))?;
            self.note_double_faced_copy(card);
            if offer.is_some() {
                copies.push(copy);
                continue;
            }
            if optional {
                // CR 707.12, 608.2d, 704.5e. The copy exists before the
                // decision. If not cast, it lasts until the next SBA.
                let scope = super::environment::context(caster, copy);
                let cast = Instruction::CastFrom {
                    caster: None,
                    max_spells: None,
                    max_mana_value: None,
                    offer: None,
                    spell_filter: None,
                    objects: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                    without_paying: Some(free),
                    alt_cost: alt_cost.clone(),
                    alt_cost_keyword: None,
                    additional_cost: None,
                    transformed: None,
                    exile_on_graveyard: None,
                    spend_as: None,
                    lands: None,
                };
                let mut offered = false;
                self.with_price_cut(caster, less, |world| {
                    offered = world.nested_cast_offered(&scope, &cast)?;
                    Ok(())
                })?;
                if !offered || !crate::effects::ask_yes_no(choices, &ctx, caster, "CR 707.12")? {
                    continue;
                }
            }
            let cost = nested_cost(Some(free), &alt_cost);
            self.with_price_cut(caster, less, |world| {
                world.cast_nested(choices, caster, copy, cost)
            })?;
        }
        if offer.is_some() {
            // CR 707.12, 704.5e. Every copy exists before the first cast. One that is not cast
            // lasts until the next SBA.
            let cast = Instruction::CastFrom {
                caster: None,
                max_spells: None,
                max_mana_value,
                offer,
                spell_filter: None,
                objects: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef),
                without_paying: Some(free),
                alt_cost: alt_cost.clone(),
                alt_cost_keyword: None,
                additional_cost: None,
                transformed: None,
                exile_on_graveyard: None,
                spend_as: None,
                lands: None,
            };
            let mut ctx = ctx;
            ctx.controller = caster;
            self.offer_casts(choices, &ctx, &cast, copies)?;
        }
        Ok(crate::native::NativeOutput::default())
    }
}

use fineprint_dsl::ability::{AbilityAST, TargetSlotAST};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::expr::{PredicateAST, SelectorFilter, Zone};

impl World {
    pub(super) fn object_host(&self, id: ObjectId) -> AttachTarget {
        if self
            .zones
            .object(id)
            .is_some_and(|obj| matches!(obj.zone, ZoneId::Graveyard(_)))
        {
            AttachTarget::Card(id)
        } else {
            AttachTarget::Permanent(id)
        }
    }

    // CR 115.1b, 303.4a. The keyword supplies the target even on a face
    // without an explicit spell ability. All enchant restrictions apply.
    pub(super) fn enchant_slots(face: &CardFaceDSL) -> Option<Vec<TargetSlotAST>> {
        let mut slots = vec![];
        for ability in &face.abilities {
            let AbilityAST::Keyword(k) = ability else {
                continue;
            };
            if !k.keyword.eq_ignore_ascii_case("ENCHANT") {
                continue;
            }
            let k = crate::keywords::normalized(k);
            let v = k.params.as_ref()?.get("object")?;
            let selector = if v.get("player").is_some() {
                ObjectSelectorAST::Filter(SelectorFilter {
                    predicate: Some(Box::new(PredicateAST::IsPlayer)),
                    zones: None,
                    count: None,
                    ordering: None,
                })
            } else {
                serde_json::from_value(v.clone()).ok()?
            };
            // CR 115.1. Only the choice has to meet it, not the target on resolution.
            let only_as_chosen = match k.params.as_ref()?.get("onlyAsChosen") {
                None => None,
                Some(also) => Some(serde_json::from_value(also.clone()).ok()?),
            };
            slots.push(TargetSlotAST {
                x_bound: None,
                single_graveyard: None,
                per_opponent: None,
                per_player: None,
                only_as_chosen,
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
                selector,
            });
        }
        (!slots.is_empty()).then_some(slots)
    }

    /// Whether the Aura `card` could enter attached to the host that the running search fixes
    /// (CR 303.4g). True for every other card, and without such a host.
    pub(super) fn entry_host_allows(&self, card: ObjectId) -> bool {
        let Some([host]) = self
            .play
            .hooks
            .entering
            .as_ref()
            .and_then(|plan| plan.attached_to.as_deref())
        else {
            return true;
        };
        let (Some(record), Some(face)) = (self.zones.object(card), self.face(card)) else {
            return true;
        };
        if !face.subtypes.iter().any(|s| s == "Aura") {
            return true;
        }
        let mut ctx = EvalContext::new(record.owner);
        ctx.source = Some(card);
        self.enchant_candidates(&ctx, face).into_iter().any(|t| {
            *host
                == match t {
                    ChoiceTarget::Object(o) => AttachTarget::Permanent(o),
                    ChoiceTarget::Player(p) => AttachTarget::Player(p),
                }
        }) && self.attachment_rules_allow(card, *host)
            && self.sba_env.aura_can_enchant(card, *host)
    }

    /// CR 303.4, 702.5. Whether the Aura `aura`, a permanent or a card, could be attached to
    /// `candidate`. A card is asked as if its owner put it onto the battlefield.
    /// CR 303.4, 608.2h. As [`World::aura_could_enchant`], also for a permanent that has gone: its
    /// last known information meets the enchant abilities of the card `aura`.
    pub(super) fn aura_could_have_enchanted(&self, aura: ObjectId, host: ObjectId) -> bool {
        if self.permanents.get(host).is_some() {
            return self.aura_could_enchant(aura, Referent::Object(host));
        }
        let (Some(record), Some(face)) = (self.zones.object(aura), self.face(aura)) else {
            return false;
        };
        let (Some(view), Some(slots)) = (InterpEnv::lki(self, host), Self::enchant_slots(face))
        else {
            return false;
        };
        let mut ctx = EvalContext::new(record.owner);
        ctx.source = Some(aura);
        let meets = |predicate: &PredicateAST| {
            interp::eval_predicate_object(self, &ctx, predicate, &view) == Ok(true)
        };
        face.subtypes.iter().any(|s| s == "Aura")
            && view.zone == Zone::Battlefield
            && slots.iter().all(|slot| {
                let ObjectSelectorAST::Filter(filter) = &slot.selector else {
                    return false;
                };
                let here = |zones: &Vec<Zone>| zones.contains(&Zone::Battlefield);
                filter.zones.as_ref().is_none_or(here)
                    && filter.predicate.as_deref().is_none_or(meets)
                    && slot.only_as_chosen.as_ref().is_none_or(meets)
            })
    }

    pub(super) fn aura_could_enchant(&self, aura: ObjectId, candidate: Referent) -> bool {
        let (host, choice) = match candidate {
            Referent::Object(o) => (AttachTarget::Permanent(o), ChoiceTarget::Object(o)),
            Referent::Player(p) => (AttachTarget::Player(p), ChoiceTarget::Player(p)),
        };
        if self.permanents.get(aura).is_some() {
            return match candidate {
                Referent::Object(o) => {
                    self.permanents.get(o).is_some() && self.attachable_to(aura, o)
                }
                Referent::Player(_) => {
                    self.attachment_rules_allow(aura, host)
                        && self.sba_env.aura_can_enchant(aura, host)
                }
            } && InterpEnv::object(self, aura)
                .is_some_and(|o| o.characteristics.subtypes.contains("Aura"));
        }
        let (Some(record), Some(face)) = (self.zones.object(aura), self.face(aura)) else {
            return false;
        };
        if !face.subtypes.iter().any(|s| s == "Aura") {
            return false;
        }
        let mut ctx = EvalContext::new(record.owner);
        ctx.source = Some(aura);
        self.enchant_candidates(&ctx, face).contains(&choice)
            && self.attachment_rules_allow(aura, host)
            && self.sba_env.aura_can_enchant(aura, host)
    }

    pub(super) fn enchant_candidates(
        &self,
        ctx: &EvalContext,
        face: &CardFaceDSL,
    ) -> Vec<ChoiceTarget> {
        let Some(slots) = Self::enchant_slots(face) else {
            return vec![];
        };
        let mut legal = self.raw_candidates(ctx, &slots[0]);
        for slot in &slots[1..] {
            let matching = self.raw_candidates(ctx, slot);
            legal.retain(|t| matching.contains(t));
        }
        for ability in &face.abilities {
            if let AbilityAST::Keyword(k) = ability
                && k.keyword.eq_ignore_ascii_case("ENCHANT")
                && let Some(player) = k
                    .params
                    .as_ref()
                    .and_then(|p| p.get("object"))
                    .and_then(|v| v.get("player"))
                && player.as_bool() != Some(true)
            {
                let Ok(sel) = serde_json::from_value(player.clone()) else {
                    return vec![];
                };
                let Ok(players) = interp::resolve_players(self, ctx, &sel) else {
                    return vec![];
                };
                legal.retain(|t| matches!(t,ChoiceTarget::Player(p) if players.items.contains(p)));
            }
        }
        legal.sort();
        legal.dedup();
        legal
    }

    // CR 702.65, 701.12a,d–e. An exchange is a single event, not two
    // independent moves. The hand card and the old Aura must have the same
    // owner, and no new attachment choice is made for an attached Aura.
    pub(super) fn resolve_aura_swap(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        entry: &crate::resolve::StackEntry,
    ) -> Result<bool, Interrupt> {
        use crate::choice::*;
        if !matches!(entry.kind, EntryKind::Activated)
            || self
                .memories
                .get(entry.id)
                .and_then(|m| m.choice("activation.auraSwap"))
                != Some(&crate::memory::ChoiceValue::Number(1))
        {
            return Ok(false);
        }
        let player = entry.controller;
        let Some(source) = entry.source else {
            return Ok(true);
        };
        let Some(outgoing) = self
            .zones
            .object(source)
            .filter(|o| o.zone == ZoneId::Battlefield && o.owner == player)
            .map(|o| o.card)
        else {
            return Ok(true);
        };
        let attached = self.permanents.attached_to(source);
        let candidates = self
            .zones
            .contents(ZoneId::Hand(player))
            .into_iter()
            .filter(|card| {
                let Some(face) = self.face(*card) else {
                    return false;
                };
                if !face.subtypes.iter().any(|s| s == "Aura") {
                    return false;
                }
                let mut ctx = EvalContext::new(player);
                ctx.source = Some(*card);
                self.enchant_candidates(&ctx, face)
                    .into_iter()
                    .any(|target| {
                        let host = match target {
                            ChoiceTarget::Player(p) => AttachTarget::Player(p),
                            ChoiceTarget::Object(id) if id != source && id != *card => {
                                self.object_host(id)
                            }
                            _ => return false,
                        };
                        attached.is_none_or(|old| old == host)
                            && self.attachment_rules_allow(*card, host)
                            && self.sba_env.aura_can_enchant(*card, host)
                    })
            })
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return Ok(true);
        }
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: player,
            choice_type: ChoiceType::SelectObjectsFromZone,
            reason: ChoiceReason {
                cr: "CR 702.65a".into(),
                source: Some(source),
            },
            min: 0,
            max: 1,
            hidden: true,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: vec![] },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 0,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::SelectObjectsFromZone { candidates },
        };
        let response = choices.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        let ChoiceResponse::SubmitObjectSelection { objects } = response else {
            return Err(failure("expected an optional Aura exchange".into()));
        };
        let [card] = objects.as_slice() else {
            return Ok(true);
        };
        let Some(incoming) = self.zones.object(*card).map(|o| o.card) else {
            return Ok(true);
        };
        let batch = EventBatch::from_events(vec![
            GameEvent::ZoneChange {
                object: source,
                request: MoveRequest::new(ZoneKind::Hand),
                cause: ZoneChangeCause::Other,
            },
            GameEvent::ZoneChange {
                object: *card,
                request: MoveRequest::new(ZoneKind::Battlefield),
                cause: ZoneChangeCause::Other,
            },
        ]);
        // A replacement can prevent either half. Commit the batch, including
        // triggers and history, only when both moves and the attachment work.
        let mut staged = self.clone();
        staged
            .work_scope(|w| w.emit_batch(choices, batch, attached.map(|host| (incoming, host))))?;
        if let Some(old) = staged.zones.object_of_card(outgoing)
            && staged
                .zones
                .object(old)
                .is_some_and(|o| o.zone == ZoneId::Hand(player))
            && let Some(new) = staged.zones.object_of_card(incoming)
            && let Some(host) = staged.permanents.attached_to(new)
            && attached.is_none_or(|expected| expected == host)
        {
            *self = staged;
        }
        Ok(true)
    }

    // CR 303.4f-g. Choose before moving the Aura, without targeting.
    pub(super) fn choose_aura_hosts(
        &self,
        c: &mut ChoiceContext<'_>,
        batch: EventBatch,
        attachments: &mut Vec<(CardId, AttachTarget)>,
        fixed: &BTreeMap<CardId, AttachTarget>,
    ) -> Result<EventBatch, Interrupt> {
        use crate::choice::*;
        let mut events = Vec::new();
        for instance in batch.events() {
            let entering = match instance.event() {
                GameEvent::ZoneChange {
                    object, request, ..
                    // CR 708.3. A card entering face down is no Aura as it enters.
                } if request.to == ZoneKind::Battlefield && !request.face_down => self
                    .zones
                    .object(*object)
                    .filter(|o| o.zone != ZoneId::Stack)
                    .and_then(|o| {
                        Some((
                            o.card,
                            request.controller.unwrap_or(o.owner),
                            Some(*object),
                            self.face(*object)?,
                        ))
                    }),
                GameEvent::CreateToken {
                    card,
                    owner,
                    controller,
                } => self
                    .defs
                    .get(card)
                    .and_then(|d| d.faces.first())
                    .map(|f| (*card, controller.unwrap_or(*owner), None, f)),
                _ => None,
            };
            // CR 303.4f, 614.12. The effect can make the entrant an Aura.
            let formed = entering.and_then(|(_, _, source, face)| {
                let plan = self.play.hooks.entering.as_ref()?;
                (plan.origins.contains(&source?) && !plan.becomes.is_empty())
                    .then(|| changed_face(face, &plan.becomes))
            });
            let entering = match &formed {
                Some(face) => entering.map(|(card, p, source, _)| (card, p, source, face)),
                None => entering,
            };
            // CR 303.4g, 303.4i. A specified host is mandatory, even
            // when another legal host is available. Restrict the plan to
            // this MOVE's origin IDs, excluding unrelated entry events.
            let specified = entering.and_then(|(_, _, source, _)| {
                let plan = self.play.hooks.entering.as_ref()?;
                if !plan.origins.contains(&source?) {
                    return None;
                }
                plan.attached_to.as_deref()
            });
            let requested = match specified {
                Some([AttachTarget::Player(p)]) if !self.has_lost(*p) => {
                    Some(AttachTarget::Player(*p))
                }
                Some([AttachTarget::Permanent(host)])
                    if self.permanents.get(*host).is_some()
                        && !batch.events().iter().any(|ev| {
                            matches!(ev.event(),
                        GameEvent::ZoneChange {object,..} if object==host)
                        }) =>
                {
                    Some(AttachTarget::Permanent(*host))
                }
                _ => None,
            };
            if let Some((card, chooser, source, face)) = entering
                && face.subtypes.iter().any(|s| s == "Aura")
            {
                if specified.is_some() && requested.is_none() {
                    continue;
                }
                let mut ctx = EvalContext::new(chooser);
                ctx.source = source;
                let mut legal = self.enchant_candidates(&ctx, face);
                // CR 303.4f-g, 702.16c. A token has no live object yet.
                // Check attachment restrictions on a private projection,
                // keeping both the host list and choice IDs in the live world.
                let mut projection;
                let (view, aura) = if let Some(id) = source {
                    (self, id)
                } else {
                    projection = self.clone();
                    projection
                        .with_context(|ctx| ctx.execute(instance.clone()))
                        .map_err(|e| failure(e.to_string()))?;
                    let id = projection
                        .zones
                        .object_of_card(card)
                        .ok_or_else(|| failure("missing Aura projection".into()))?;
                    (&projection, id)
                };
                legal.retain(|t|{
                    let host=match t{
                        ChoiceTarget::Object(o) if Some(*o)!=source && !batch.events().iter().any(|ev|matches!(ev.event(),GameEvent::ZoneChange{object,..} if object==o))=>self.object_host(*o),
                        ChoiceTarget::Player(p)=>AttachTarget::Player(*p),
                        _=>return false
                    };
                    // CR 701.12e. The exchange fixes the host. It cannot
                    // silently move the Aura onto a different object.
                    requested.is_none_or(|fixed| host == fixed)
                        && fixed.get(&card).is_none_or(|requested| host == *requested)
                        && view.attachment_rules_allow(aura,host)
                        && view.sba_env.aura_can_enchant(aura,host)
                });
                let Some(&first) = legal.first() else {
                    continue;
                };
                let selected = if legal.len() == 1 {
                    first
                } else {
                    let req = PendingChoiceRequest {
                        request_id: c.next_request_id(),
                        chooser,
                        choice_type: ChoiceType::ChooseTargets,
                        reason: ChoiceReason {
                            cr: "CR 303.4f".into(),
                            source,
                        },
                        min: 1,
                        max: 1,
                        hidden: false,
                        reveal_to: vec![],
                        default_on_timeout: ChoiceResponse::SelectTargets {
                            targets: vec![vec![first]],
                        },
                        options: ChoiceOptions::Validator(ValidatorContract {
                            min: 1,
                            max: 1,
                            rule: ValidatorRule::Payload,
                        }),
                        payload: ChoicePayload::ChooseTargets {
                            slots: vec![TargetSlot {
                                distinct_groups: false,
                                constraint: None,
                                previous: None,
                                groups: Vec::new(),
                                min: 1,
                                max: 1,
                                legal,
                                current: vec![],
                            }],
                            may_keep_illegal: false,
                        },
                    };
                    let answer = c.ask(req.clone())?;
                    req.validate(&answer).map_err(failure)?;
                    let ChoiceResponse::SelectTargets { targets } = answer else {
                        return Err(failure("expected Aura attachment".into()));
                    };
                    targets[0][0]
                };
                attachments.push((
                    card,
                    match selected {
                        ChoiceTarget::Object(o) => self.object_host(o),
                        ChoiceTarget::Player(p) => AttachTarget::Player(p),
                    },
                ));
            } else if let Some((card, _, Some(id), face)) = entering
                && let Some(AttachTarget::Permanent(host)) = requested
                && face
                    .subtypes
                    .iter()
                    .any(|t| matches!(t.as_str(), "Equipment" | "Fortification"))
                && self.legal_attachment(id, host)
            {
                // CR 301.5, 301.6. A failed attempt to attach a non-Aura
                // still leaves the permanent on the battlefield.
                attachments.push((card, AttachTarget::Permanent(host)));
            }
            events.push(instance.clone());
        }
        Ok(EventBatch::new(events))
    }
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;

impl World {
    // CR 723.3a-c. The designation belongs to the permanent, the
    // alternative characteristics to a separate card copy. Exile
    // permission follows current control, not the owner of the copy.
    pub(super) fn prepare_permanent(
        &mut self,
        id: ObjectId,
        phasing_in: bool,
    ) -> Result<(), Interrupt> {
        use crate::layouts::PREPARED_DESIGNATION as PREPARED;
        let Some(p) = self.permanents.get(id) else {
            return Ok(());
        };
        if p.status().phased_out
            || p.status().face_down
            || p.designation(PREPARED).is_some() != phasing_in
        {
            return Ok(());
        }
        let Some(source) = self.zones.object(id).and_then(|o| self.defs.get(&o.card)) else {
            return Ok(());
        };
        if source.layout != fineprint_dsl::card::LayoutBehavior::Preparation {
            return Ok(());
        }
        let controller = self.live_controller(id).unwrap_or_else(|| p.controller());
        let def = source.clone();
        // Validate the alternative spell before allocating identities.
        crate::layouts::prepare_spell_characteristics(&def, self.vocabulary)
            .map_err(|e| failure(e.to_string()))?;
        self.reserve_objects(1)?;
        let card = self
            .game
            .issue_card_id()
            .map_err(|e| failure(e.to_string()))?;
        self.with_context(|ec| ec.create_card_copy(card, controller, ZoneKind::Exile, Some(id)))
            .map_err(|e| failure(e.to_string()))?;
        Arc::make_mut(&mut self.defs).insert(card, def);
        self.permanents
            .set_designation(id, PREPARED, crate::state::DesignationValue::Flag)
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }
}
