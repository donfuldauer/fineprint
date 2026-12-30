// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The permanent container (REQ-ZONE-001 item 3, REQ-CORE-006).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::encode::{CanonicalEncode, put_len};
use fineprint_base::ids::{ObjectId, PlayerId};

use super::error::PermanentError;
use super::types::{AttachTarget, AttackState, AttackTarget, CombatState, Permanent};
use crate::state::DesignationValue;

/// The non-characteristic state of every permanent on the battlefield (REQ-ZONE-001 item 3).
///
/// Keyed by [`ObjectId`] in a `BTreeMap`, so every iteration is in ascending id order
/// (REQ-CORE-006). Attachment links never form a cycle. An operation that returns an error
/// leaves the container unchanged. `clone()` gives an independent copy; equality compares
/// values.
///
/// **Omniscient state.** The accessors and the canonical encoding expose face-down status and
/// every designation; the container stays behind the redacted per-player view (REQ-CORE-004,
/// REQ-API-004).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permanents {
    pub(crate) layer_change: crate::layers::LayerChange,
    pub(super) permanents: BTreeMap<ObjectId, Permanent>,
    // Not a field of Permanent: removing the attacker must not erase this association.
    defenders: BTreeMap<ObjectId, PlayerId>,
    // CR 509.1h. Before blockers are declared an attacker has neither status.
    unblocked: BTreeSet<ObjectId>,
}

crate::rename::rename_ids!(Permanents { permanents, defenders, unblocked } keep { layer_change });

impl Permanents {
    /// An empty container.
    #[must_use]
    pub fn new() -> Permanents {
        Permanents::default()
    }

    pub(crate) fn get_mut(&mut self, id: ObjectId) -> Result<&mut Permanent, PermanentError> {
        let p = self
            .permanents
            .get_mut(&id)
            .ok_or(PermanentError::UnknownObject(id))?;
        self.layer_change.mark(crate::layers::Invalidation::Status);
        Ok(p)
    }

    /// Records that object `id` entered the battlefield under `controller`'s control on turn
    /// `turn`: untapped, unflipped, face up and phased in (CR 110.5b), with no designations, no
    /// attachment and default combat state, controlled since `turn` (CR 110.1, CR 110.2).
    ///
    /// # Errors
    ///
    /// [`PermanentError::AlreadyPresent`] if `id` is already held.
    pub fn enter(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
        turn: u64,
    ) -> Result<(), PermanentError> {
        if self.permanents.contains_key(&id) {
            return Err(PermanentError::AlreadyPresent(id));
        }
        // Even a reconstructed battlefield reusing a departed id starts fresh.
        self.unblocked.remove(&id);
        self.defenders.remove(&id);
        self.layer_change
            .mark(crate::layers::Invalidation::ZoneChange);
        // CR 110.1, CR 110.2, CR 110.5b: a new permanent with default status.
        self.permanents
            .insert(id, Permanent::new(id, controller, turn));
        Ok(())
    }

    /// Removes permanent `id` as it leaves the battlefield and returns its pre-removal value
    /// (CR 110.1, CR 400.7); it is removed from combat with it (CR 506.4). Then every permanent
    /// attached to it becomes unattached (CR 701.3d), its id is removed from every other
    /// permanent's blocking set, and every attacker attacking it becomes `Attacking(None)`
    /// (CR 506.4, CR 506.4c). Other permanents' `blocked` flags are not changed (CR 509.1h).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn leave(&mut self, id: ObjectId) -> Result<Permanent, PermanentError> {
        // CR 400.7: the object stops being this permanent; nothing of it remains.
        let removed = self
            .permanents
            .remove(&id)
            .ok_or(PermanentError::UnknownObject(id))?;
        self.unblocked.remove(&id);
        for other in self.permanents.values_mut() {
            // CR 701.3d: attachments to an object that leaves the battlefield end.
            if other.attached_to == Some(AttachTarget::Permanent(id)) {
                other.attached_to = None;
            }
            // CR 506.4: the leaving permanent is removed from combat; blockers no longer block
            // it. CR 509.1h: the attacker's `blocked` flag (here, its own) is untouched.
            other.combat.blocking.remove(&id);
        }
        self.redirect_attackers_of(id);
        self.layer_change
            .mark(crate::layers::Invalidation::ZoneChange);
        Ok(removed)
    }

    /// CR 506.4, CR 506.4c: every permanent other than `id` attacking permanent `id` keeps
    /// attacking, but attacks nothing.
    fn redirect_attackers_of(&mut self, id: ObjectId) {
        let attacked = AttackState::Attacking(Some(AttackTarget::Permanent(id)));
        for (other_id, other) in self.permanents.iter_mut() {
            if *other_id != id && other.combat.attack == attacked {
                other.combat.attack = AttackState::Attacking(None);
            }
        }
    }

    /// The state of permanent `id`, if held.
    #[must_use]
    pub fn get(&self, id: ObjectId) -> Option<&Permanent> {
        self.permanents.get(&id)
    }

    /// Every held id, ascending.
    #[must_use]
    pub fn ids(&self) -> Vec<ObjectId> {
        self.permanents.keys().copied().collect()
    }

    /// The number of permanents held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.permanents.len()
    }

    /// Whether no permanent is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.permanents.is_empty()
    }

    /// Taps (`true`) or untaps (`false`) permanent `id`. Never touches combat state
    /// (CR 506.4b).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_tapped(&mut self, id: ObjectId, v: bool) -> Result<(), PermanentError> {
        // CR 110.5, CR 506.4b.
        self.get_mut(id)?.status.tapped = v;
        Ok(())
    }

    /// Flips (`true`) or unflips (`false`) permanent `id` (CR 110.5).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_flipped(&mut self, id: ObjectId, v: bool) -> Result<(), PermanentError> {
        // CR 110.5.
        self.get_mut(id)?.status.flipped = v;
        Ok(())
    }

    /// Turns permanent `id` face down (`true`) or face up (`false`) (CR 110.5).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_face_down(&mut self, id: ObjectId, v: bool) -> Result<(), PermanentError> {
        // CR 110.5.
        let permanent = self.get_mut(id)?;
        // CR 731.2f: turning, unlike merging, changes every component.
        if permanent.status.face_down != v {
            permanent.hidden_parts.clear();
            if v {
                permanent
                    .hidden_parts
                    .extend(permanent.components.iter().copied());
            }
            permanent.status.face_down = v;
        }
        Ok(())
    }

    /// Phases permanent `id` out (`true`) or in (`false`) (CR 110.5). A phased-in permanent
    /// that phases out is also removed from combat, exactly as by
    /// [`Permanents::remove_from_combat`] (CR 702.26b, CR 506.4). Setting `true` when already
    /// phased out, or setting `false`, changes only the flag. Never changes the controller or
    /// the controlled-since turn (CR 702.26d).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_phased_out(&mut self, id: ObjectId, v: bool) -> Result<(), PermanentError> {
        let permanent = self.get_mut(id)?;
        let phases_out = v && !permanent.status.phased_out;
        // CR 110.5; CR 702.26d: no control or zone change.
        permanent.status.phased_out = v;
        if phases_out {
            // CR 702.26b, CR 506.4: a permanent that phases out is removed from combat.
            self.remove_from_combat(id)?;
        }
        Ok(())
    }

    /// Gives permanent `id` designation `key` with `value`, replacing any previous value. Any
    /// string is a valid key (an open registry).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_designation(
        &mut self,
        id: ObjectId,
        key: &str,
        value: DesignationValue,
    ) -> Result<(), PermanentError> {
        self.get_mut(id)?.designations.insert(key.to_owned(), value);
        self.layer_change
            .mark(crate::layers::Invalidation::Designation);
        Ok(())
    }

    /// Removes designation `key` from permanent `id`, returning its previous value.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn clear_designation(
        &mut self,
        id: ObjectId,
        key: &str,
    ) -> Result<Option<DesignationValue>, PermanentError> {
        let old = self.get_mut(id)?.designations.remove(key);
        self.layer_change
            .mark(crate::layers::Invalidation::Designation);
        Ok(old)
    }

    /// Gives control of permanent `id` to `new_controller` on turn `turn` (CR 613.1b, the
    /// result of layer 2). For a different player the controller becomes `new_controller`, the
    /// controlled-since turn becomes `turn` (stored as given, even if not above the old value),
    /// and the permanent is removed from combat exactly as by
    /// [`Permanents::remove_from_combat`] (CR 506.4). For the same player this is a complete
    /// no-op.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_controller(
        &mut self,
        id: ObjectId,
        new_controller: PlayerId,
        turn: u64,
    ) -> Result<(), PermanentError> {
        let permanent = self.get_mut(id)?;
        if permanent.controller == new_controller {
            return Ok(());
        }
        // CR 613.1b, CR 302.6: a new controller restarts continuous-control tracking.
        permanent.controller = new_controller;
        permanent.controlled_since = turn;
        // CR 701.54a: the designation ends when another player gains control.
        if permanent
            .designations
            .remove(crate::designations::RING_BEARER)
            .is_some()
        {
            self.layer_change
                .mark(crate::layers::Invalidation::Designation);
        }
        // CR 506.4: a permanent whose controller changes is removed from combat.
        self.remove_from_combat(id)?;
        self.layer_change
            .mark(crate::layers::Invalidation::ControlChange);
        Ok(())
    }

    /// Attaches permanent `id` to `target`, replacing any previous link; attaching to the
    /// current target changes nothing (CR 701.3b). Player targets are not validated.
    ///
    /// Checks, in order: `id` is held; a `Permanent(x)` target is held; `x != id`; following
    /// attachment links from `x` through permanent targets never reaches `id`.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] for an unheld `id` or target permanent;
    /// [`PermanentError::SelfAttach`] if the target is `id` itself;
    /// [`PermanentError::AttachmentCycle`] if the link would close a cycle. The container is
    /// unchanged on error.
    pub fn attach(&mut self, id: ObjectId, target: AttachTarget) -> Result<(), PermanentError> {
        if !self.permanents.contains_key(&id) {
            return Err(PermanentError::UnknownObject(id));
        }
        if let AttachTarget::Card(x) = target {
            if id == x {
                return Err(PermanentError::SelfAttach(id));
            }
            if self.permanents.contains_key(&x) {
                return Err(PermanentError::UnknownObject(x));
            }
        }
        if let AttachTarget::Permanent(x) = target {
            if !self.permanents.contains_key(&x) {
                return Err(PermanentError::UnknownObject(x));
            }
            if x == id {
                return Err(PermanentError::SelfAttach(id));
            }
            if self.chain_reaches(x, id) {
                return Err(PermanentError::AttachmentCycle {
                    object: id,
                    target: x,
                });
            }
        }
        // CR 701.3b: attaching to the current target is no change; the assignment is then
        // idempotent.
        self.get_mut(id)?.attached_to = Some(target);
        self.layer_change
            .mark(crate::layers::Invalidation::Attachment);
        Ok(())
    }

    /// Whether following attachment links from `start` through permanent targets reaches
    /// `goal`. The walk is bounded by `len() + 1` steps, so it terminates even on a malformed
    /// graph.
    fn chain_reaches(&self, start: ObjectId, goal: ObjectId) -> bool {
        let mut current = start;
        for _ in 0..=self.permanents.len() {
            if current == goal {
                return true;
            }
            match self.permanents.get(&current).and_then(|p| p.attached_to) {
                Some(AttachTarget::Permanent(next)) => current = next,
                _ => return false,
            }
        }
        false
    }

    /// Unattaches permanent `id`, returning what it was attached to.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn detach(&mut self, id: ObjectId) -> Result<Option<AttachTarget>, PermanentError> {
        let old = self.get_mut(id)?.attached_to.take();
        self.layer_change
            .mark(crate::layers::Invalidation::Attachment);
        Ok(old)
    }

    /// What permanent `id` is attached to; `None` if it is unattached or not held.
    #[must_use]
    pub fn attached_to(&self, id: ObjectId) -> Option<AttachTarget> {
        self.permanents.get(&id).and_then(|p| p.attached_to)
    }

    /// Every permanent attached to `target`, ascending.
    #[must_use]
    pub fn attachments_of(&self, target: AttachTarget) -> Vec<ObjectId> {
        self.permanents
            .iter()
            .filter(|(_, p)| p.attached_to == Some(target))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Sets what permanent `id` is attacking (CR 508.1k). The target is not validated (attack
    /// legality, CR 506.3, belongs to the combat unit); `removed_from_combat` is not changed.
    /// A permanent target defaults to its stored controller. For battles and layer-evaluated
    /// control, use [`Self::attack_permanent`] to supply the actual defender.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_attack(&mut self, id: ObjectId, attack: AttackState) -> Result<(), PermanentError> {
        self.get_mut(id)?.combat.attack = attack;
        if matches!(attack, AttackState::NotAttacking) {
            self.unblocked.remove(&id);
        }
        if let AttackState::Attacking(Some(target)) = attack {
            let player = match target {
                AttackTarget::Player(p) => Some(p),
                AttackTarget::Permanent(o) => self.get(o).map(Permanent::controller),
            };
            if let Some(p) = player {
                self.defenders.insert(id, p);
            } else {
                // A synthetic declaration may name a missing object. Never reuse an
                // unrelated previous defender for that new attack.
                self.defenders.remove(&id);
            }
        }
        Ok(())
    }

    /// Declares an attack on a permanent, recording the evaluated controller of a
    /// luminary or the protector of a battle before either object can leave combat.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if the attacker is not held.
    pub fn attack_permanent(
        &mut self,
        attacker: ObjectId,
        target: ObjectId,
        defender: PlayerId,
    ) -> Result<(), PermanentError> {
        self.get_mut(attacker)?.combat.attack =
            AttackState::Attacking(Some(AttackTarget::Permanent(target)));
        self.defenders.insert(attacker, defender);
        Ok(())
    }

    /// The defender from the last attack this combat (CR 508.5), even if the attacker
    /// left the battlefield or its attack target disappeared (CR 506.4c).
    #[must_use]
    pub fn defending_player(&self, attacker: ObjectId) -> Option<PlayerId> {
        self.defenders.get(&attacker).copied()
    }

    // CR 508.7a. A change of destination takes effect immediately.
    pub(crate) fn attack_target(&self, attacker: ObjectId) -> Option<AttackTarget> {
        match self.get(attacker)?.combat().attack {
            AttackState::Attacking(target) => target,
            AttackState::NotAttacking => None,
        }
    }

    // CR 509.1g-h. Keep live assignments separate from blocked
    // status. Removing the last blocker does not unblock an attacker.
    pub(crate) fn blocks(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.get(blocker)
            .is_some_and(|p| p.combat().blocking.contains(&attacker))
            && self
                .get(attacker)
                .is_some_and(|p| matches!(p.combat().attack, AttackState::Attacking(_)))
    }
    pub(crate) fn unblocked(&self, attacker: ObjectId) -> bool {
        self.unblocked.contains(&attacker)
    }
    pub(crate) fn blocked(&self, attacker: ObjectId) -> bool {
        self.get(attacker).is_some_and(|p| {
            p.combat().blocked && matches!(p.combat().attack, AttackState::Attacking(_))
        })
    }

    // CR 509.1g-h. Count live assignments, not the historical status
    // of being blocked or combat-damage assignment permissions.
    pub(crate) fn blocker_count(&self, attacker: ObjectId) -> i64 {
        let n = self
            .permanents
            .values()
            .filter(|p| p.combat().blocking.contains(&attacker))
            .count();
        i64::try_from(n).unwrap_or(i64::MAX)
    }

    /// Replaces the set of attackers permanent `id` blocks (CR 509.1g); duplicates collapse.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] naming `id`, or the first listed attacker that is not
    /// held. The container is unchanged on error.
    pub fn set_blocking(
        &mut self,
        id: ObjectId,
        attackers: &[ObjectId],
    ) -> Result<(), PermanentError> {
        if !self.permanents.contains_key(&id) {
            return Err(PermanentError::UnknownObject(id));
        }
        if let Some(missing) = attackers.iter().find(|a| !self.permanents.contains_key(a)) {
            return Err(PermanentError::UnknownObject(*missing));
        }
        let set: BTreeSet<ObjectId> = attackers.iter().copied().collect();
        self.get_mut(id)?.combat.blocking = set;
        Ok(())
    }

    /// Marks permanent `id` blocked (`true`) or unblocked (`false`) (CR 509.1h).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn set_blocked(&mut self, id: ObjectId, v: bool) -> Result<(), PermanentError> {
        let state = &mut self.get_mut(id)?.combat;
        state.blocked = v;
        if !v && matches!(state.attack, AttackState::Attacking(_)) {
            self.unblocked.insert(id);
        } else {
            self.unblocked.remove(&id);
        }
        Ok(())
    }

    /// Removes permanent `id` from combat (CR 506.4): it stops attacking, blocks nothing, is not
    /// blocked, and is marked removed from combat. Every other permanent attacking `id` becomes
    /// `Attacking(None)` (CR 506.4c). Other permanents' blocking sets and `blocked` flags are
    /// not changed (CR 509.1h).
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if `id` is not held.
    pub fn remove_from_combat(&mut self, id: ObjectId) -> Result<(), PermanentError> {
        self.stop_fighting(id)?;
        self.get_mut(id)?.combat.removed_from_combat = true;
        // CR 506.4, CR 506.4c.
        self.redirect_attackers_of(id);
        Ok(())
    }

    /// Permanent `id` stops being an attacking, blocking, blocked or unblocked creature
    /// (CR 506.4) but can still be attacked (CR 506.4d).
    pub(crate) fn stop_fighting(&mut self, id: ObjectId) -> Result<(), PermanentError> {
        let combat = &mut self.get_mut(id)?.combat;
        combat.attack = AttackState::NotAttacking;
        combat.blocking.clear();
        combat.blocked = false;
        self.unblocked.remove(&id);
        Ok(())
    }

    /// Permanent `id` stops being attacked (CR 506.4c) but can still be a blocking creature
    /// (CR 506.4d).
    pub(crate) fn stop_being_attacked(&mut self, id: ObjectId) {
        self.redirect_attackers_of(id);
    }

    /// Resets permanent `id`'s combat state to the default (end of combat, CR 508.1k,
    /// CR 509.1g); no other permanent changes.
    ///
    /// # Errors
    ///
    /// [`PermanentError::UnknownObject`] if neither the permanent nor a retained
    /// defender for `id` is held.
    pub fn clear_combat(&mut self, id: ObjectId) -> Result<(), PermanentError> {
        let retained = self.defenders.remove(&id);
        self.unblocked.remove(&id);
        if let Some(permanent) = self.permanents.get_mut(&id) {
            permanent.combat = CombatState::default();
            self.layer_change.mark(crate::layers::Invalidation::Status);
        } else if retained.is_none() {
            return Err(PermanentError::UnknownObject(id));
        }
        Ok(())
    }

    /// Resets every permanent's combat state to the default (end of combat, CR 508.1k,
    /// CR 509.1g).
    pub fn clear_all_combat(&mut self) {
        self.defenders.clear();
        self.unblocked.clear();
        self.layer_change.mark(crate::layers::Invalidation::Status);
        for permanent in self.permanents.values_mut() {
            permanent.combat = CombatState::default();
        }
    }

    // The API hash predates this container owning the map. Keep the records and
    // defender map at their original positions in that encoding.
    pub(crate) fn encode_records(&self, out: &mut Vec<u8>) {
        // The record stream is also embedded directly in match and loop hashes.
        // put_len never emits the escaped short length followed by a small u64.
        if !self.unblocked.is_empty() {
            out.extend_from_slice(&u32::MAX.to_le_bytes());
            out.extend_from_slice(&1_u64.to_le_bytes());
            self.unblocked.encode_canonical(out);
        }
        put_len(out, self.permanents.len());
        for permanent in self.permanents.values() {
            permanent.encode_canonical(out);
        }
    }

    pub(crate) fn encode_defenders(&self, out: &mut Vec<u8>) {
        self.defenders.encode_canonical(out);
    }
}

impl CanonicalEncode for Permanents {
    /// Ascending permanent records, prefixed by the sorted attacker-to-defender map
    /// when present (REQ-CORE-006). An escaped zero is never emitted by [`put_len`],
    /// so the extended form cannot alias a legacy record count. With no defenders
    /// or explicitly unblocked attackers,
    /// bytes are unchanged, including when the encoding is embedded in another value.
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        if !self.defenders.is_empty() {
            out.extend_from_slice(&u32::MAX.to_le_bytes());
            out.extend_from_slice(&0_u64.to_le_bytes());
            self.encode_defenders(out);
        }
        self.encode_records(out);
    }
}
