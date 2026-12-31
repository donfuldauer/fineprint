// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a match writes down for the questions about past events that the event log can't answer
//! (REQ-DSL-003, CR 608.2i). A record is made only in a match with a card that asks for it.
use fineprint_base::encode::CanonicalEncode;
use fineprint_base::ids::{ObjectId, PlayerId};
use std::collections::{BTreeMap, BTreeSet};

/// Who attacked whom in one turn: the creature and the player it attacked directly.
pub type Attacks = BTreeSet<(ObjectId, Option<PlayerId>)>;

/// The deed of tapping a land for mana (CR 106.12), as `LANDS_TAPPED_FOR_MANA_THIS_TURN` counts it.
pub(crate) const LANDS_TAPPED: &str = "LANDS_TAPPED_FOR_MANA_THIS_TURN";

/// The records of one match.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chronicle {
    /// CR 702.122, 702.171. This turn's permanents with the creatures tapped to crew or saddle.
    pub(crate) crewed: BTreeSet<(ObjectId, ObjectId)>,
    /// The permanents of which a crew or saddle ability has resolved this turn.
    pub(crate) crews_resolved: BTreeSet<ObjectId>,
    /// CR 122.6. The counters put on each object this turn, by kind and by who put them.
    pub(crate) counters: BTreeMap<(ObjectId, String, Option<PlayerId>), i64>,
    /// How often each player scried (`false`) or surveilled (`true`) this turn.
    pub(crate) looks: BTreeMap<(PlayerId, bool), i64>,
    /// CR 701.23. How often each player searched a library this turn, and whether it was their own.
    pub(crate) searches: BTreeMap<(PlayerId, bool), i64>,
    /// CR 115.1. The objects that became targets this turn.
    pub(crate) targeted: BTreeSet<ObjectId>,
    /// CR 508.1. The declared attacks of each player's last ended turn.
    pub(crate) attacks: BTreeMap<PlayerId, Attacks>,
    /// CR 702.140. How often each permanent has mutated.
    pub(crate) mutations: BTreeMap<ObjectId, i64>,
    /// CR 120.1. The sources that have dealt damage, with whether it was combat damage.
    pub(crate) dealt: BTreeSet<(ObjectId, bool)>,
    /// CR 500.9. How many upkeep steps (`false`) and end steps (`true`) this turn has had.
    pub(crate) steps: BTreeMap<bool, i64>,
    /// CR 701.52a. How many venues each player has visited this turn.
    pub(crate) venues: BTreeMap<PlayerId, i64>,
    /// CR 508.1. This turn's declared attackers with who declared each and which player it
    /// attacked: directly, or (`true`) a planeswalker of that player.
    pub(crate) attacks_now: BTreeSet<(ObjectId, PlayerId, (PlayerId, bool))>,
    /// Every creature declared as an attacker this turn, whatever it attacked, and its controller.
    pub(crate) attacked_for: BTreeSet<(ObjectId, PlayerId)>,
    /// CR 508.1. The creatures declared as attackers of a battle this turn.
    pub(crate) attacked_battle: BTreeSet<ObjectId>,
    /// CR 508.1. How often each object was declared as an attacker in the whole match.
    pub(crate) attacks_ever: BTreeMap<ObjectId, i64>,
    /// CR 701.14a. The creatures that fought this turn.
    pub(crate) fought: BTreeSet<ObjectId>,
    /// The players who attacked with a leader this turn.
    pub(crate) led: BTreeSet<PlayerId>,
    /// CR 706.3. How many dice each player has rolled this turn.
    pub(crate) dice: BTreeMap<PlayerId, i64>,
    /// CR 701.26. The permanents that became tapped this turn.
    pub(crate) tapped: BTreeSet<ObjectId>,
    /// CR 701.25a. The cards that were put into a graveyard this turn by surveilling.
    pub(crate) surveilled: BTreeSet<ObjectId>,
    /// CR 702.110. This turn's creatures with exploit, with the creatures that they exploited.
    pub(crate) exploited: BTreeSet<(ObjectId, ObjectId)>,
    /// The life total of each player as the last turn ended.
    pub(crate) life: BTreeMap<PlayerId, i64>,
    /// How often each player did what a memory key counts, in this turn.
    pub(crate) deeds: BTreeMap<(PlayerId, String), i64>,
    /// The same for the whole match.
    pub(crate) deeds_ever: BTreeMap<(PlayerId, String), i64>,
    /// CR 508.1. How often each creature was declared as an attacker this turn.
    pub(crate) attack_counts: BTreeMap<ObjectId, i64>,
    /// CR 508.1, 509.1. The creatures that attacked or blocked since the last upkeep step of each
    /// player began, and between that step and the one before.
    pub(crate) struggles: BTreeMap<PlayerId, (BTreeSet<ObjectId>, BTreeSet<ObjectId>)>,
    /// CR 509.1. The same for the creatures that blocked or became blocked.
    pub(crate) blocks: BTreeMap<PlayerId, (BTreeSet<ObjectId>, BTreeSet<ObjectId>)>,
    /// CR 700.2. The abilities whose modes were chosen in the last combat of their controller, and
    /// whether that combat still goes on.
    pub(crate) combat_choices: BTreeMap<(ObjectId, String), bool>,
    /// CR 602.2. How often each player activated an ability of each object this turn, and whether
    /// that object was a card in a graveyard (`true`).
    pub(crate) activations: BTreeMap<(PlayerId, ObjectId, bool), i64>,
    /// CR 606.3. How often loyalty abilities of each permanent were activated this turn.
    pub(crate) loyalty_uses: BTreeMap<ObjectId, i64>,
    /// CR 701.19a. How often each permanent regenerated this turn.
    pub(crate) regenerated: BTreeMap<ObjectId, i64>,
    /// CR 116.2d. Who paid this turn to ignore a static ability of which object, by its name.
    pub(crate) ignored: BTreeMap<ObjectId, BTreeSet<(PlayerId, String)>>,
    /// The past facts that hold for everything, in a trial of a card only.
    pub(crate) deemed: BTreeSet<String>,
    /// CR 508.1. The attackers of the last combat in which each player declared attackers.
    pub(crate) last_combat: BTreeMap<PlayerId, Attacks>,
    /// CR 700.3. The spells and abilities that made a player guess or make piles this turn.
    pub(crate) divisions: BTreeSet<ObjectId>,
    /// CR 601.2i. The spells cast lately: the turn, who cast it, and the spell.
    pub(crate) casts: BTreeSet<(u64, PlayerId, ObjectId)>,
    /// How many of this turn's blocks are older than the present combat phase.
    pub(crate) old_blocks: usize,
    /// CR 702.143. The turn in which each foretold card, as the object in exile, was foretold.
    pub(crate) foretold: BTreeMap<ObjectId, u64>,
    /// Whose spell, ability or cost exiled each card, as the object in exile, and whether an ability
    /// did.
    pub(crate) exilers: BTreeMap<ObjectId, (PlayerId, bool)>,

    /// CR 115.1. This turn's announced targets: the spell or activated ability, who announced it,
    /// whether it is a spell, and the object.
    pub(crate) aims: BTreeSet<(ObjectId, (PlayerId, bool), ObjectId)>,
}

crate::rename::rename_ids!(Chronicle { crewed, crews_resolved, counters, targeted, attacks, mutations, dealt, attacks_now, fought, tapped, surveilled, exploited, attack_counts, struggles, blocks, combat_choices, activations, loyalty_uses, attacked_battle, attacks_ever, aims, regenerated, ignored, last_combat, casts, foretold, exilers, divisions, attacked_for } keep { looks, searches, steps, venues, led, dice, life, deeds, deeds_ever, deemed, old_blocks });

impl Chronicle {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Chronicle::default()
    }

    /// Forgets what counts for one turn only.
    pub(crate) fn begin_turn(&mut self) {
        self.crewed.clear();
        self.crews_resolved.clear();
        self.counters.clear();
        self.looks.clear();
        self.searches.clear();
        self.targeted.clear();
        self.steps.clear();
        self.venues.clear();
        self.attacks_now.clear();
        self.attacked_for.clear();
        self.attacked_battle.clear();
        self.fought.clear();
        self.led.clear();
        self.dice.clear();
        self.tapped.clear();
        self.surveilled.clear();
        self.exploited.clear();
        self.deeds.clear();
        self.attack_counts.clear();
        self.activations.clear();
        self.loyalty_uses.clear();
        self.aims.clear();
        self.regenerated.clear();
        self.ignored.clear();
        self.divisions.clear();
        self.old_blocks = 0;
    }

    /// Whether `object` attacked or blocked between the last two upkeep steps of `player`.
    pub(crate) fn struggled(&self, player: PlayerId, object: ObjectId) -> bool {
        self.struggles
            .get(&player)
            .is_some_and(|(_, before)| before.contains(&object))
    }

    /// Whether `object` blocked or became blocked between the last two upkeep steps of `player`.
    pub(crate) fn in_blocks(&self, player: PlayerId, object: ObjectId) -> bool {
        self.blocks
            .get(&player)
            .is_some_and(|(_, before)| before.contains(&object))
    }

    /// CR 602.2. How often `player` activated an ability of a card in a graveyard this turn.
    pub(crate) fn graveyard_activations(&self, player: PlayerId) -> i64 {
        self.activations
            .iter()
            .filter(|((p, _, buried), _)| *p == player && *buried)
            .fold(0, |sum, (_, n)| sum.saturating_add(*n))
    }

    /// The number of counters put on `object` this turn, of `kind` and by one of `by` if given.
    pub(crate) fn counters_on(
        &self,
        object: ObjectId,
        kind: Option<&str>,
        by: Option<&[PlayerId]>,
    ) -> i64 {
        self.counters
            .iter()
            .filter(|((id, k, who), _)| {
                *id == object
                    && kind.is_none_or(|kind| kind == k)
                    && by.is_none_or(|by| who.is_some_and(|p| by.contains(&p)))
            })
            .fold(0, |sum, (_, n)| sum.saturating_add(*n))
    }

    /// Whether `object` attacked during the last ended turn of `player`.
    pub(crate) fn attacked_last_turn(&self, player: PlayerId, object: ObjectId) -> bool {
        self.attacks
            .get(&player)
            .is_some_and(|all| all.iter().any(|(id, _)| *id == object))
    }

    /// The designations that `object` has by these records under the control of `controller`.
    pub(crate) fn designations(
        &self,
        object: ObjectId,
        controller: Option<PlayerId>,
    ) -> Vec<&'static str> {
        let mut out = Vec::new();
        if controller.is_some_and(|p| self.attacked_last_turn(p, object)) {
            out.push("attackedLastTurn");
        }
        if self.attacked_battle.contains(&object) {
            out.push("attackedBattleThisTurn");
        }
        let combat = self.dealt.contains(&(object, true));
        if combat {
            out.push("dealtCombatDamage");
        }
        if combat || self.dealt.contains(&(object, false)) {
            out.push("dealtDamage");
        }
        if self.fought.contains(&object) {
            out.push("foughtThisTurn");
        }
        out
    }
}

impl CanonicalEncode for Chronicle {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.crewed.encode_canonical(out);
        self.crews_resolved.encode_canonical(out);
        self.counters.encode_canonical(out);
        self.looks.encode_canonical(out);
        self.targeted.encode_canonical(out);
        self.attacks.encode_canonical(out);
        self.mutations.encode_canonical(out);
        self.dealt.encode_canonical(out);
        if !self.steps.is_empty() {
            out.extend_from_slice(b"STEPS");
            self.steps.encode_canonical(out);
        }
        if !self.venues.is_empty() {
            out.extend_from_slice(b"VENUES");
            self.venues.encode_canonical(out);
        }
        if !self.searches.is_empty() {
            out.extend_from_slice(b"SEARCHES");
            self.searches.encode_canonical(out);
        }
        if !self.attacked_for.is_empty() {
            out.extend_from_slice(b"attacked-for");
            self.attacked_for.encode_canonical(out);
        }
        if !self.attacks_now.is_empty() {
            out.extend_from_slice(b"ATTACKS-NOW");
            self.attacks_now.encode_canonical(out);
        }
        if !self.attacked_battle.is_empty() {
            out.extend_from_slice(b"BATTLES");
            self.attacked_battle.encode_canonical(out);
        }
        if !self.attacks_ever.is_empty() {
            out.extend_from_slice(b"ATTACKS-EVER");
            self.attacks_ever.encode_canonical(out);
        }
        if !self.fought.is_empty() {
            out.extend_from_slice(b"FOUGHT");
            self.fought.encode_canonical(out);
        }
        if !self.led.is_empty() {
            out.extend_from_slice(b"LED");
            self.led.encode_canonical(out);
        }
        if !self.dice.is_empty() {
            out.extend_from_slice(b"DICE");
            self.dice.encode_canonical(out);
        }
        if !self.tapped.is_empty() {
            out.extend_from_slice(b"TAPPED");
            self.tapped.encode_canonical(out);
        }
        if !self.surveilled.is_empty() {
            out.extend_from_slice(b"SURVEILLED");
            self.surveilled.encode_canonical(out);
        }
        if !self.exploited.is_empty() {
            out.extend_from_slice(b"EXPLOITED");
            self.exploited.encode_canonical(out);
        }
        if !self.life.is_empty() {
            out.extend_from_slice(b"LIFE");
            self.life.encode_canonical(out);
        }
        if !self.deeds.is_empty() {
            out.extend_from_slice(b"DEEDS");
            self.deeds.encode_canonical(out);
        }
        if !self.deeds_ever.is_empty() {
            out.extend_from_slice(b"EVER");
            self.deeds_ever.encode_canonical(out);
        }
        if !self.attack_counts.is_empty() {
            out.extend_from_slice(b"ATTACK-COUNTS");
            self.attack_counts.encode_canonical(out);
        }
        if !self.struggles.is_empty() {
            out.extend_from_slice(b"STRUGGLES");
            self.struggles.encode_canonical(out);
        }
        if !self.blocks.is_empty() {
            out.extend_from_slice(b"BLOCKS-SINCE");
            self.blocks.encode_canonical(out);
        }
        if !self.combat_choices.is_empty() {
            out.extend_from_slice(b"COMBAT-CHOICES");
            self.combat_choices.encode_canonical(out);
        }
        if !self.activations.is_empty() {
            out.extend_from_slice(b"ACTIVATIONS");
            self.activations.encode_canonical(out);
        }
        if !self.loyalty_uses.is_empty() {
            out.extend_from_slice(b"LOYALTY-USES");
            self.loyalty_uses.encode_canonical(out);
        }
        if !self.deemed.is_empty() {
            out.extend_from_slice(b"DEEMED");
            self.deemed.encode_canonical(out);
        }
        if !self.last_combat.is_empty() {
            out.extend_from_slice(b"LAST-COMBAT");
            self.last_combat.encode_canonical(out);
        }
        if !self.casts.is_empty() {
            out.extend_from_slice(b"CASTS");
            self.casts.encode_canonical(out);
        }
        if self.old_blocks > 0 {
            out.extend_from_slice(b"OLD-BLOCKS");
            fineprint_base::encode::put_len(out, self.old_blocks);
        }
        if !self.foretold.is_empty() {
            out.extend_from_slice(b"FORETOLD");
            self.foretold.encode_canonical(out);
        }
        if !self.exilers.is_empty() {
            out.extend_from_slice(b"EXILERS");
            self.exilers.encode_canonical(out);
        }
        if !self.aims.is_empty() {
            out.extend_from_slice(b"AIMS");
            self.aims.encode_canonical(out);
        }
        if !self.regenerated.is_empty() {
            out.extend_from_slice(b"REGENERATED");
            self.regenerated.encode_canonical(out);
        }
        if !self.ignored.is_empty() {
            out.extend_from_slice(b"IGNORED");
            self.ignored.encode_canonical(out);
        }
        if !self.divisions.is_empty() {
            out.extend_from_slice(b"DIVISIONS");
            self.divisions.encode_canonical(out);
        }
    }
}
