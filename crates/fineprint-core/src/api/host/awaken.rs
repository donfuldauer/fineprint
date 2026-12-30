// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which awaken ability a spell was cast with (REQ-CAST-001, CR 118.9a, 702.113a, 702.113b).
use super::*;
use crate::casting::{CastKind, CastRequest, Proposal};
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST, RuleKind};
use fineprint_dsl::card::CardFaceDSL;

const AWAKEN: &str = "AWAKEN";

/// Whether `k` is an awaken ability.
pub(super) fn is_awaken(k: &KeywordInstanceAST) -> bool {
    k.keyword.eq_ignore_ascii_case(AWAKEN)
}

fn instances(face: &CardFaceDSL) -> impl Iterator<Item = &str> {
    face.abilities.iter().filter_map(|a| match a {
        AbilityAST::Keyword(k) if is_awaken(k) => Some(k.base.ability_id.as_str()),
        _ => None,
    })
}

impl World {
    /// CR 601.2b, 118.9a. The awaken ability whose cost the alternative cost `alternative` of
    /// `req` is. `None` unless the spell is cast for an awaken cost and has several of them.
    /// Every instance asks for the same target, so before the choice the first one that can be
    /// chosen stands for all (CR 702.113b).
    pub(super) fn awaken_instance(
        &self,
        req: &CastRequest,
        alternative: Option<u32>,
    ) -> Option<String> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return None;
        };
        if cast_mode != AWAKEN {
            return None;
        }
        let mut face = self.spell_face(req.object, *face_index, cast_mode)?.clone();
        face.abilities.extend(self.granted_mode_abilities(req));
        let face = &face;
        let first = instances(face).next()?;
        instances(face).nth(1)?;
        // The same rules in the same order as the costs offered by `keyword_cost_spec`.
        let chosen = self
            .stated_rules(req.object, face)
            .into_iter()
            .filter(|(_, r)| {
                r.kind == RuleKind::AltCostGrant
                    && r.params.get("keyword").is_some_and(|k| k == AWAKEN)
            })
            .nth(alternative.unwrap_or(0) as usize)
            .map(|(id, _)| id);
        Some(chosen.unwrap_or_else(|| first.to_owned()))
    }

    /// CR 601.2b. Keeps the awaken ability chosen for the spell `id`, before paying its costs
    /// can change which of them are offered.
    pub(super) fn note_awaken(&mut self, req: &CastRequest, id: ObjectId, proposal: &Proposal) {
        if let Some(chosen) = self.awaken_instance(req, proposal.costs.alternative) {
            self.play.awaken.insert(id, chosen);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::world;
    use super::*;
    use crate::casting::CopyState;
    use crate::choice::{ChoiceResponse, ChoiceSession, ChoiceTarget};
    use fineprint_dsl::ability::TargetSlotAST;
    use serde_json::json;
    use std::sync::Mutex;

    const TAG: &[u8] = b"awaken-chosen";

    fn encoded(w: &World) -> Vec<u8> {
        let mut out = Vec::new();
        w.play.encode(&w.permanents, &mut out);
        out
    }
    fn tagged(w: &World) -> bool {
        encoded(w).windows(TAG.len()).any(|part| part == TAG)
    }

    /// The state after player 1 casts a sorcery with `instances` awaken abilities for the cost
    /// `alternative` of `mode`, and the spell.
    fn cast(instances: u32, mode: &str, alternative: Option<u32>) -> (World, ObjectId) {
        let p = PlayerId::new(1);
        let (mut w, land) = world(2, 1);
        let object = w.zones.contents(ZoneId::Hand(p))[0];
        for (id, kind) in [(land, "Land"), (object, "Sorcery")] {
            let card = w.zones.object(id).expect("object").card;
            let f = &mut Arc::make_mut(&mut w.defs)
                .get_mut(&card)
                .expect("card")
                .faces[0];
            f.card_types = vec![kind.into()];
            f.subtypes.clear();
            f.mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
            (f.power, f.toughness) = (None, None);
            f.abilities.clear();
            if kind == "Sorcery" {
                let free = json!([{"cost": "PAY_MANA", "mana": "{0}"}]);
                f.abilities = (0..instances)
                    .map(|i| {
                        json!({"kind": "KEYWORD", "abilityId": format!("awaken{i}"),
                        "keyword": "AWAKEN", "params": {"n": i + 1, "cost": free}})
                    })
                    .map(|a| serde_json::from_value(a).expect("ability"))
                    .collect();
            }
        }
        w.game.set_active_player(Some(p)).expect("player");
        w.game.set_turn_number(1);
        w.begin_turn(p).expect("turn");
        w.begin_phase(Phase::PrecombatMain).expect("phase");
        w.play.rules = w.live_rules().expect("rules");
        let action = ChoiceResponse::InitiateCast {
            object,
            face_index: 0,
            cast_mode: mode.into(),
        };
        let seen: Arc<Mutex<Option<World>>> = Arc::default();
        let sink = seen.clone();
        let mut session =
            ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
                let result = w.take_action(p, &action, c);
                *sink.lock().expect("lock") = Some(w.clone());
                result
            })
            .expect("starts");
        while let Some(q) = session.pending().cloned() {
            let mut answer = q.default_on_timeout.clone();
            if let ChoiceResponse::ConfigureCosts { alternative: a, .. } = &mut answer {
                *a = alternative;
            }
            session.submit(q.request_id, answer).expect("answer");
        }
        let w = seen.lock().expect("lock").take().expect("state");
        let id = w.play.stack.last().expect("on the stack").id;
        (w, id)
    }

    /// REQ-CORE-006, REQ-NFR-006, CR 118.9a: the choice is part of the state exactly while a
    /// spell with several awaken abilities, cast for one of them, is on the stack.
    #[test]
    fn req_core_006_only_a_choice_among_several_is_encoded() {
        for (instances, mode, alternative) in [(1, "AWAKEN", Some(0)), (2, "NORMAL", None)] {
            let (w, _) = cast(instances, mode, alternative);
            assert!(
                w.play.awaken.is_empty() && !tagged(&w),
                "{instances} {mode}"
            );
        }
        for index in [0, 1] {
            let (mut w, id) = cast(2, "AWAKEN", Some(index));
            let chosen = format!("awaken{index}");
            assert_eq!(w.play.awaken, BTreeMap::from([(id, chosen)]));
            assert!(tagged(&w));
            let hash = w.state_hash();
            let mut other = w.clone();
            other.play.awaken.insert(id, "another".into());
            assert_ne!(other.state_hash(), hash);
            w.pop_entry(id);
            assert!(!tagged(&w), "it left the stack");
        }
    }

    /// REQ-CAST-001, CR 118.9a, 702.113a: a copy keeps the ability and the target slot.
    #[test]
    fn req_cast_001_a_copy_keeps_the_chosen_ability() {
        let (mut w, id) = cast(2, "AWAKEN", Some(1));
        let proposal = w.stack_object(id).expect("spell").proposal;
        let copy = w.put_copy_on_stack(id, PlayerId::new(1), &proposal);
        assert_eq!(w.play.awaken.get(&copy), w.play.awaken.get(&id));
        assert_eq!(w.play.awaken.len(), 2);
        let slots: &Vec<TargetSlotAST> = &w.play.slots[&copy];
        assert_eq!(
            (slots.len(), &proposal.targets),
            (1, &vec![vec![ChoiceTarget::Object(w.permanents.ids()[0])]])
        );
    }
}
