// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! Physical leaders, command-zone casts, optional returns and damage (REQ-FMT-002).
use super::*;
use crate::choice::ChoicePayload;
use crate::format::{DeckSubmission, FormatConfig, community};
#[derive(Default, Debug, Clone)]
pub(crate) struct Command {
    pub(super) leaders: BTreeMap<CardId, PlayerId>,
    pub(super) signatures: BTreeMap<CardId, String>,
    pub(super) casts: BTreeMap<CardId, u64>,
    pub(super) announcing: BTreeMap<ObjectId, CardId>,
    pub(super) on_stack: BTreeMap<ObjectId, (ObjectId, CardId)>,
    checked: BTreeMap<CardId, ObjectId>,
    /// The colors chosen before the game for the leaders that ask for one, as masks.
    pub(crate) colors: BTreeMap<CardId, u8>,
    pub(crate) damage: BTreeMap<PlayerId, BTreeMap<CardId, i64>>,
}

crate::rename::rename_ids!(Command { leaders, signatures, casts, announcing, on_stack, checked, colors, damage } keep {});
impl Command {
    pub(in crate::api) fn select(
        &mut self,
        p: PlayerId,
        c: CardId,
        d: &DeckSubmission,
        id: &str,
        f: &FormatConfig,
        color: Option<u8>,
    ) {
        if community::active(f)
            && let Some(pair) = d.command_zone.chunks_exact(2).find(|x| x[1] == id)
        {
            self.signatures.insert(c, pair[0].clone());
        } else {
            self.leaders.insert(c, p);
            if let Some(color) = color {
                self.colors.insert(c, color);
            }
        }
    }
    /// The new cards of a restarted game have no state-based offer behind them.
    pub(super) fn forget_checked(&mut self) {
        self.checked.clear();
    }
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if self.leaders.is_empty() {
            return;
        }
        out.extend_from_slice(b"command-zone");
        self.leaders.encode_canonical(out);
        self.signatures.encode_canonical(out);
        self.casts.encode_canonical(out);
        self.checked.encode_canonical(out);
        self.damage.encode_canonical(out);
        if !self.colors.is_empty() {
            out.extend_from_slice(b"leader-colors");
            self.colors.encode_canonical(out);
        }
    }
}
/// The action of the rule of a card whose tax in the command zone is paid with life.
const TAX_LIFE: &str = "COMMAND_TAX_IN_LIFE";

/// REQ-ING-008. Why the tax of a card would not be read as `rule` states it.
pub(super) fn tax_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if rule.params.get("action").is_none_or(|v| v != TAX_LIFE) {
        return None;
    }
    let amount = rule
        .params
        .get("amount")
        .and_then(serde_json::Value::as_u64);
    let sound = rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && amount.is_some_and(|n| (1..=99).contains(&n))
        && rule.params.len() == 2
        && rule.cost.is_none();
    (!sound).then(|| format!("{TAX_LIFE} is a ZONE_RULE with an amount of life only"))
}

impl World {
    // CR 903.3, 903.8. Count successful announcements from command
    // across both leaders, never signature spells or the tax paid.
    pub(super) fn leader_cast_count(&self, player: PlayerId) -> i64 {
        let command = &self.play.command;
        command
            .leaders
            .iter()
            .filter(|(_, owner)| **owner == player)
            .filter_map(|(card, _)| command.casts.get(card))
            .fold(0i64, |sum, &n| {
                sum.saturating_add(i64::try_from(n).unwrap_or(i64::MAX))
            })
    }

    /// CR 202.3, 903.3. The greatest mana value among the leaders of `player`, by the front faces of
    /// the cards wherever they are; 0 without a leader.
    pub(super) fn greatest_leader(&self, player: PlayerId) -> i64 {
        let leaders = self.play.command.leaders.iter();
        leaders
            .filter(|(_, owner)| **owner == player)
            .filter_map(|(card, _)| self.defs.get(card)?.faces.first())
            .map(crate::format::printed_mana_value)
            .max()
            .unwrap_or(0)
    }

    pub(super) fn is_leader(&self, id: ObjectId) -> bool {
        !self.play.command.leaders.is_empty()
            && self
                .parts(id)
                .iter()
                .any(|c| self.play.command.leaders.contains_key(c))
    }
    pub(super) fn can_cast_command(&self, id: ObjectId, p: PlayerId) -> bool {
        let Some(o) = self.zones.object(id) else {
            return false;
        };
        if o.owner != p || o.zone != ZoneId::Command {
            return false;
        }
        let command = &self.play.command;
        if command.leaders.get(&o.card) == Some(&p) {
            return true;
        }
        let Some(key) = command.signatures.get(&o.card) else {
            return false;
        };
        self.zones
            .contents(ZoneId::Battlefield)
            .into_iter()
            .any(|obj| {
                self.live_controller(obj) == Some(p)
                    && self.parts(obj).into_iter().any(|c| {
                        command.leaders.get(&c) == Some(&p)
                            && self.defs.get(&c).is_some_and(|d| &d.card_def_id == key)
                    })
            })
    }
    /// The card that `id` is or was in the command zone, and how often it was cast from there.
    pub(super) fn taxed_card(&self, id: ObjectId) -> Option<(CardId, u64)> {
        let command = &self.play.command;
        let card = command.announcing.get(&id).copied().or_else(|| {
            self.zones
                .object(id)
                .filter(|o| o.zone == ZoneId::Command)
                .map(|o| o.card)
        })?;
        Some((card, command.casts.get(&card).copied().unwrap_or_default()))
    }
    /// The life that `card` asks for each earlier cast in place of the mana.
    fn tax_life(&self, card: CardId) -> Option<u64> {
        use fineprint_dsl::ability::{AbilityAST, RuleKind, StaticEffect};
        let abilities = &self.defs.get(&card)?.faces.first()?.abilities;
        abilities.iter().find_map(|a| {
            let AbilityAST::Static(a) = a else {
                return None;
            };
            a.effects.iter().find_map(|e| match e {
                StaticEffect::Rule(r) if r.kind == RuleKind::ZoneRule => {
                    (r.params.get("action")? == TAX_LIFE)
                        .then(|| r.params.get("amount")?.as_u64())?
                }
                _ => None,
            })
        })
    }
    /// CR 903.8. The payment of life that takes the place of the tax, if there is any to pay.
    pub(super) fn command_tax_in_life(
        &self,
        id: ObjectId,
    ) -> Option<fineprint_dsl::ability::CostAST> {
        self.format.leader.as_ref()?;
        let (card, n) = self.taxed_card(id).filter(|(_, n)| *n > 0)?;
        let life = i64::try_from(n.saturating_mul(self.tax_life(card)?)).ok()?;
        Some(fineprint_dsl::ability::CostAST::PayLife {
            amount: fineprint_dsl::expr::ValueExpressionAST::Literal(life),
        })
    }
    pub(super) fn command_tax(&self, id: ObjectId) -> u64 {
        let Some((card, n)) = self.taxed_card(id) else {
            return 0;
        };
        if self.tax_life(card).is_some() {
            return 0;
        }
        n.saturating_mul(
            self.format
                .leader
                .as_ref()
                .map_or(0, |cfg| u64::from(cfg.tax_per_cast)),
        )
    }
    fn choose_command(
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        p: PlayerId,
    ) -> Result<bool, Interrupt> {
        Ok(replacement::ask(
            choices,
            p,
            id,
            ChoicePayload::ChooseOptionalTrigger {
                description: "Return this card to the command zone?".into(),
            },
            ChoiceResponse::No,
        )? == ChoiceResponse::Yes)
    }
    pub(super) fn command_choices(&self) -> BTreeMap<ObjectId, (PlayerId, bool)> {
        let extended = community::active(&self.format);
        self.play
            .command
            .leaders
            .iter()
            .filter_map(|(&card, &owner)| {
                let id = self.zones.object_of_card(card)?;
                (self.parts(id).len() == 1).then_some((id, (owner, extended)))
            })
            .collect()
    }
    /// The leaders among the components of each merged permanent, with whether they can also
    /// return from the graveyard and exile (SpellLeader 906.10).
    pub(super) fn component_choices(&self) -> BTreeMap<ObjectId, (Vec<(CardId, PlayerId)>, bool)> {
        let leaders = &self.play.command.leaders;
        if leaders.is_empty() {
            return BTreeMap::new();
        }
        let extended = community::active(&self.format);
        self.permanents
            .ids()
            .into_iter()
            .filter_map(|id| {
                let parts = self.parts(id);
                let found: Vec<_> = parts
                    .iter()
                    .filter_map(|card| Some((*card, *leaders.get(card)?)))
                    .collect();
                (parts.len() > 1 && !found.is_empty()).then_some((id, (found, extended)))
            })
            .collect()
    }
    /// Offers to clear the perpetual changes of each leader that `executed` put into the command
    /// zone, in a format that has them.
    pub(super) fn clear_returned_leaders(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        executed: &[crate::events::ExecutedBatch],
    ) -> Result<(), Interrupt> {
        if self
            .format
            .leader
            .as_ref()
            .is_some_and(|c| c.remove_perpetual_on_command_zone)
        {
            for event in executed.iter().flat_map(|b| &b.events) {
                if let crate::events::Outcome::ZoneChange(m) = event.outcome
                    && m.to == ZoneId::Command
                    && self.is_leader(m.new)
                {
                    self.digital_clear(choices, m.new)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn command_redirect(
        &self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        m: MoveRequest,
    ) -> Result<MoveRequest, Interrupt> {
        let Some(o) = self.zones.object(id) else {
            return Ok(m);
        };
        if self.play.command.signatures.contains_key(&o.card) && m.to != ZoneKind::Stack {
            return Ok(MoveRequest::new(ZoneKind::Command));
        }
        if self.is_leader(id)
            && self.parts(id).len() == 1
            && (matches!(m.to, ZoneKind::Hand | ZoneKind::Library)
                || community::active(&self.format)
                    && matches!(m.to, ZoneKind::Graveyard | ZoneKind::Exile))
            && Self::choose_command(c, id, o.owner)?
        {
            return Ok(MoveRequest::new(ZoneKind::Command));
        }
        Ok(m)
    }
    pub(super) fn component_returns(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        to: ZoneKind,
    ) -> Result<(), Interrupt> {
        // SpellLeader 906.10. Each merged leader has its own replacement.
        let eligible = matches!(to, ZoneKind::Hand | ZoneKind::Library)
            || community::active(&self.format)
                && matches!(to, ZoneKind::Graveyard | ZoneKind::Exile);
        if !eligible || !self.is_leader(id) {
            return Ok(());
        }
        let parts = self.parts(id);
        if parts.len() < 2 {
            return Ok(());
        }
        for card in parts {
            if let Some(&owner) = self.play.command.leaders.get(&card)
                && Self::choose_command(c, id, owner)?
            {
                self.permanents
                    .get_mut(id)
                    .map_err(|e| failure(e.to_string()))?
                    .command_returns
                    .insert(card);
            }
        }
        Ok(())
    }
    pub(super) fn command_returns(&mut self, c: &mut ChoiceContext<'_>) -> Result<bool, Interrupt> {
        if self.play.command.leaders.is_empty() || community::active(&self.format) {
            return Ok(false);
        }
        let mut moved = false;
        let mut order = self.game.turn_order().to_vec();
        if let Some(i) = order
            .iter()
            .position(|p| Some(*p) == self.game.turn().active_player())
        {
            order.rotate_left(i)
        }
        for p in order {
            if self.has_lost(p) {
                continue;
            }
            for (card, owner) in self.play.command.leaders.clone() {
                if owner != p {
                    continue;
                }
                let Some(id) = self.zones.object_of_card(card) else {
                    continue;
                };
                if self.play.command.checked.get(&card) == Some(&id) {
                    continue;
                }
                let Some(o) = self.zones.object(id) else {
                    continue;
                };
                if matches!(o.zone.kind(), ZoneKind::Graveyard | ZoneKind::Exile) {
                    self.play.command.checked.insert(card, id);
                    if Self::choose_command(c, id, owner)? {
                        self.digital_clear(c, id)?;
                        self.move_card(id, ZoneKind::Command, None, ZoneChangeCause::Other)?;
                        moved = true;
                    }
                }
            }
        }
        Ok(moved)
    }
    pub(super) fn command_losses(
        &mut self,
        out: &mut SbaOutcome,
        live: &mut super::replacement::LiveRedirects<'_>,
    ) {
        let Some(limit) = self
            .format
            .leader
            .as_ref()
            .filter(|s| s.enabled && s.damage_threshold != 0)
            .map(|s| i64::from(s.damage_threshold))
        else {
            return;
        };
        for (&p, damage) in &self.play.command.damage {
            if !self.has_lost(p)
                && !self.sba_env.cannot_lose.contains(&p)
                && damage.values().any(|&n| n >= limit)
                && !(live.replace_loss(p) && {
                    out.performed = true;
                    true
                })
                && let Some(mut s) = self.game.player_mut(p)
            {
                s.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
                out.lost_players.push(p);
                out.performed = true;
            }
        }
        out.lost_players.sort_unstable();
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::{with_choices, world};
    use super::*;
    use crate::api::{
        IRulesEngine, PlayerAction, RulesEngine,
        test_support::{GREEN, P1, P2, RED, config, defs, mixed_deck, scripted},
    };
    use crate::choice::{ChoiceSession, Status};
    use crate::format::{self, TimeoutPolicy};
    use fineprint_dsl::card::ColorBitmask;

    #[test]
    fn req_fmt_002_command_draw_hidden() {
        use crate::effects::EffectHost;
        for yes in [false, true] {
            let (mut w, _) = world(3, 0);
            let top = w.zones.contents(ZoneId::Library(P1))[0];
            let card = w.zones.object(top).unwrap().card;
            w.play.command.leaders.insert(card, P1);
            w.format = Arc::new(format::leader());
            let mut session =
                ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
                    w.emit(
                        c,
                        EventBatch::from_events(vec![GameEvent::Draw { player: P1 }]),
                    )?;
                    Ok::<_, Interrupt>(())
                })
                .unwrap();
            let p = session.pending().unwrap();
            assert_eq!(p.chooser, P1);
            assert!(p.hidden);
            assert!(p.reason.source.is_none());
            session
                .submit(
                    p.request_id,
                    if yes {
                        ChoiceResponse::Yes
                    } else {
                        ChoiceResponse::No
                    },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("extra choice")
            };
            assert_eq!(state.zones.len(ZoneId::Library(P1)), 2);
            assert_eq!(state.zones.len(ZoneId::Hand(P1)), usize::from(!yes));
            assert_eq!(state.zones.len(ZoneId::Command), usize::from(yes));
            assert_eq!(
                matches!(
                    state.events.log().batches()[0].events[0].instance.event(),
                    GameEvent::Draw { .. }
                ),
                !yes
            );
        }
    }
    #[test]
    fn req_fmt_002_005_command_replacement_bus() {
        use crate::effects::EffectHost;
        use crate::replacement::{
            Action, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        for with_signature in [false, true] {
            for accept in [false, true] {
                let (mut w, id) = world(2, 0);
                let card = w.zones.object(id).unwrap().card;
                w.format = Arc::new(if with_signature {
                    community::spell_leader()
                } else {
                    format::leader()
                });
                w.play.command.leaders.insert(card, P1);
                w.permanents.set_controller(id, P2, 0).unwrap();
                if !with_signature {
                    let mut matcher = EventMatcher::new(BusEventKind::ZoneChange);
                    matcher.affected_object = Some(id);
                    matcher.to = Some(ZoneKind::Graveyard);
                    let effect = ReplacementEffect::new(
                        w.game.issue_effect_id().unwrap(),
                        matcher,
                        Action::Modify(Modification::SetDestination(ZoneKind::Hand)),
                    );
                    w.replacements.add(effect).unwrap();
                }
                let mut session =
                    ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
                        w.emit(
                            c,
                            EventBatch::from_events(vec![GameEvent::ZoneChange {
                                object: id,
                                request: MoveRequest::new(ZoneKind::Graveyard),
                                cause: ZoneChangeCause::Destroy,
                            }]),
                        )?;
                        assert!(!w.command_returns(c)?);
                        Ok::<_, Interrupt>(())
                    })
                    .unwrap();
                let pending = session.pending().unwrap().clone();
                assert_eq!(pending.chooser, P1);
                session
                    .submit(
                        pending.request_id,
                        if accept {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("duplicate return prompt")
                };
                let actual = state.zones.object_of_card(card).unwrap();
                let expected = if accept {
                    ZoneId::Command
                } else if with_signature {
                    ZoneId::Graveyard(P1)
                } else {
                    ZoneId::Hand(P1)
                };
                assert_eq!(state.zones.object(actual).unwrap().zone, expected);
                assert_eq!(
                    state
                        .events
                        .log()
                        .batches()
                        .iter()
                        .flat_map(|b| &b.events)
                        .filter(|e| matches!(e.outcome, crate::events::Outcome::ZoneChange(_)))
                        .count(),
                    1
                );
            }
        }
    }
    #[test]
    fn req_fmt_002_005_command_tax_and_control() {
        use crate::casting::{CastKind, CastRequest, CastState, PayState};
        let (mut w, leader) = world(2, 1);
        w.format = Arc::new(community::spell_leader());
        let card = w.zones.object(leader).unwrap().card;
        w.play.command.leaders.insert(card, P1);
        let sig = w.zones.contents(ZoneId::Hand(P1))[0];
        let sig = w
            .move_card(sig, ZoneKind::Command, None, ZoneChangeCause::Other)
            .unwrap();
        let signature = w.zones.object(sig).unwrap().card;
        w.play
            .command
            .signatures
            .insert(signature, w.defs[&card].card_def_id.clone());
        assert!(w.can_cast_command(sig, P1));
        assert!(!w.can_cast_command(sig, P2));
        w.permanents.set_controller(leader, P2, 1).unwrap();
        assert!(!w.can_cast_command(sig, P1));
        w.permanents.set_controller(leader, P1, 2).unwrap();
        let mut current = sig;
        for (n, zone) in [
            ZoneKind::Hand,
            ZoneKind::Graveyard,
            ZoneKind::Library,
            ZoneKind::Exile,
        ]
        .into_iter()
        .enumerate()
        {
            let req = CastRequest {
                caster: P1,
                object: current,
                kind: CastKind::Spell {
                    face_index: 0,
                    cast_mode: "NORMAL".into(),
                },
            };
            let tax = 2 * n as u64;
            assert_eq!(w.command_tax(current), tax);
            let stack = w.put_on_stack(&req);
            assert_ne!(stack, current);
            assert_eq!(w.command_tax(current), tax);
            w.record_cast(P1, stack, crate::memory::SpellHistory::default());
            w.play.stack.pop();
            current = w
                .move_card(stack, zone, None, ZoneChangeCause::Other)
                .unwrap();
            assert_eq!(w.zones.object(current).unwrap().zone, ZoneId::Command);
            assert_eq!(w.command_tax(current), tax + 2);
            assert_eq!(w.command_tax(leader), 0);
        }
        let leader = w
            .move_card(leader, ZoneKind::Command, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.command_tax(leader), 0);
        assert!(!w.can_cast_command(current, P1));
    }
    /// REQ-FMT-002. CR 118.9d, 702.37c, 903.8: a face-down cast from the command zone costs
    /// the tax too, and counts for the next one.
    #[test]
    fn req_fmt_002_face_down_command_cast_is_taxed() {
        use crate::casting::{ActivateState, CastKind, CastRequest, CastState, ManaPart, PayState};
        let (mut w, leader) = world(1, 0);
        let card = w.zones.object(leader).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
            serde_json::from_value(serde_json::json!([
                {"kind":"KEYWORD","abilityId":"morph","keyword":"MORPH",
                 "params":{"cost":{"cost":"PAY_MANA","mana":"{0}"}}}]))
            .unwrap();
        w.format = Arc::new(crate::format::preset("leader").unwrap());
        w.play.command.leaders.insert(card, P1);
        let id = w
            .move_card(leader, ZoneKind::Command, None, ZoneChangeCause::Other)
            .unwrap();
        w.play.command.casts.insert(card, 1);
        let req = CastRequest {
            caster: P1,
            object: id,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "MORPH".into(),
            },
        };
        let stack = w.put_on_stack(&req);
        let basis = w.cost_basis(&req, stack, &crate::casting::Proposal::default());
        let ManaPart::Payable(mana) = basis.mana else {
            panic!("unpayable")
        };
        assert_eq!(mana.generic, 3 + 2);
        w.record_cast(P1, stack, crate::memory::SpellHistory::default());
        assert_eq!(w.play.command.casts[&card], 2);
    }
    #[test]
    fn req_fmt_002_command_count_modifies_static_power_and_toughness() {
        use crate::interp::InterpEnv;
        let (mut w, source) = world(1, 0);
        let card = w.zones.object(source).unwrap().card;
        let leader = w.zones.object(w.library(P1)[0]).unwrap().card;
        let n = serde_json::json!({"MEMORY":"controller.commandCasts"});
        let effect = serde_json::from_value(serde_json::json!({
            "kind":"STATIC","abilityId":"rally","effects":[{
                "type":"CHAR","layer":"7c",
                "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
                "modification":{"op":"MODIFY_PT","power":n,"toughness":n}
            }]
        }))
        .unwrap();
        std::sync::Arc::make_mut(&mut w.defs)
            .get_mut(&card)
            .unwrap()
            .faces[0]
            .abilities
            .push(effect);
        w.play.command.leaders.insert(leader, P1);
        w.game
            .stamp_object(source, crate::layers::StampReason::EntersZone)
            .unwrap();
        for count in [0, 2, 3] {
            w.play.command.casts.insert(leader, count);
            w.refresh_statics(&[source]).unwrap();
            let view = InterpEnv::object(&w, source).unwrap();
            let stat = Some(2 + i64::try_from(count).unwrap());
            assert_eq!((view.power, view.toughness), (stat, stat));
        }
    }

    #[test]
    fn req_fmt_002_command_count_tracks_physical_leaders() {
        use crate::interp::{EvalContext, eval_value};
        let (mut w, leader) = world(3, 0);
        let ids = w.library(P1);
        let first = w.zones.object(leader).unwrap().card;
        let second = w.zones.object(ids[0]).unwrap().card;
        let other = w.zones.object(ids[1]).unwrap().card;
        let signature = w.zones.object(ids[2]).unwrap().card;
        w.play
            .command
            .leaders
            .extend([(first, P1), (second, P1), (other, P2)]);
        w.play
            .command
            .casts
            .extend([(first, 3), (second, 1), (other, 5), (signature, 9)]);
        let n = serde_json::from_value(serde_json::json!({"MEMORY":"controller.commandCasts"}))
            .unwrap();
        assert_eq!(eval_value(&w, &EvalContext::new(P1), &n).unwrap(), 4);
        assert_eq!(eval_value(&w, &EvalContext::new(P2), &n).unwrap(), 5);
        w.move_card(leader, ZoneKind::Command, None, ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(eval_value(&w, &EvalContext::new(P1), &n).unwrap(), 4);
    }

    #[test]
    fn req_fmt_002_005_command_cast() {
        for mut f in [
            format::leader(),
            format::short_leader(),
            community::spell_leader(),
        ] {
            let with_signature = community::active(&f);
            let mut e = RulesEngine::new();
            let mut cards = defs();
            for c in &mut cards {
                c.color_identity = ColorBitmask::NONE;
            }
            let face = &mut cards[0].faces[0];
            face.supertypes = vec!["Legendary".into()];
            face.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
            if with_signature {
                face.card_types = vec!["Luminary".into()];
                face.subtypes.clear();
                face.power = None;
                face.toughness = None;
                face.loyalty = Some(3);
                let sig = &mut cards[1].faces[0];
                sig.card_types = vec!["Instant".into()];
                sig.subtypes.clear();
                sig.power = None;
                sig.toughness = None;
                sig.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").unwrap());
            }
            let r =
                e.register_card_definitions(cards.into_iter().map(|d| d.seal().unwrap()).collect());
            assert!(r.rejected.is_empty(), "{r:?}");
            let mut cfg = config(TimeoutPolicy::AutoPass);
            f.deck.min_main = 5;
            f.deck.max_main = Some(5);
            f.starting_hand_size = 1;
            cfg.starting_player = Some(P1);
            cfg.format = f;
            let mut deck = mixed_deck();
            assert!(!e.validate_deck(&deck, &cfg.format).valid);
            deck.command_zone = vec![GREEN.into()];
            if with_signature {
                deck.command_zone.push(RED.into());
            }
            let result = e.validate_deck(&deck, &cfg.format);
            assert!(result.valid, "{result:?}");
            cfg.decks = vec![deck; 2];
            let mut session = e.create_match(cfg, 7).unwrap();
            let mut casts = 0;
            for _ in 0..48 {
                let Some(req) = e.get_pending_choice(session).unwrap() else {
                    break;
                };
                let mut action = scripted(&e, session).unwrap().1;
                if req.chooser == P1
                    && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
                {
                    let offers: Vec<_> = actions
                        .iter()
                        .filter(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
                        .collect();
                    if let Some(a) = offers.first() {
                        assert_eq!(offers.len(), 1);
                        let saved = e.serialize_state(session).unwrap();
                        session = e.deserialize_state(&saved).unwrap();
                        assert_eq!(e.get_pending_choice(session).unwrap().unwrap(), req);
                        action = PlayerAction::Respond {
                            request_id: req.request_id,
                            response: (*a).clone(),
                        };
                        casts += 1;
                    }
                }
                e.submit_action(session, req.chooser, action).unwrap();
                if casts == if with_signature { 2 } else { 1 } {
                    break;
                }
            }
            assert_eq!(casts, if with_signature { 2 } else { 1 });
        }
    }

    #[test]
    // CR 704.6c.
    fn req_fmt_002_003_command_damage() {
        let (mut w, id) = world(2, 0);
        let card = w.zones.object(id).unwrap().card;
        w.format = Arc::new(format::leader());
        w.play.command.leaders.insert(card, P1);
        w.game.player_mut(P2).unwrap().set_life(40);
        with_choices(w, |w, c| {
            for combat in [false, true] {
                let old = w.clone();
                w.execute_one(GameEvent::Damage {
                    source: Some(id),
                    source_controller: Some(P1),
                    target: crate::events::DamageTarget::Player(P2),
                    amount: if combat { 21 } else { 1 },
                    combat,
                })
                .unwrap();
                w.apply_damage_results(&old, c).unwrap();
                assert_eq!(w.play.command.damage.contains_key(&P2), combat);
            }
            assert_eq!(w.play.command.damage[&P2][&card], 21);
            let result = w.sba_pass(c).unwrap();
            assert!(result.lost_players.contains(&P2));
        });
    }

    #[test]
    fn req_fmt_002_merged_component_returns() {
        use crate::effects::EffectHost;
        for primary in [false, true] {
            let (mut w, id) = world(2, 1);
            let other = w.zones.contents(ZoneId::Hand(P1))[0];
            let a = w.zones.object(id).unwrap().card;
            let b = w.zones.object(other).unwrap().card;
            w.zones.fold_component(other).unwrap();
            w.permanents.get_mut(id).unwrap().components = vec![a, b];
            let (leader, normal) = if primary { (a, b) } else { (b, a) };
            w.play.command.leaders.insert(leader, P1);
            w.format = Arc::new(format::leader());
            let session = ChoiceSession::replay(
                w,
                |w: &mut World, c: &mut ChoiceContext<'_>| {
                    w.emit(
                        c,
                        EventBatch::from_events(vec![GameEvent::ZoneChange {
                            object: id,
                            request: MoveRequest::new(ZoneKind::Hand),
                            cause: ZoneChangeCause::Other,
                        }]),
                    )?;
                    Ok::<_, Interrupt>(())
                },
                &[ChoiceResponse::Yes],
            )
            .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("extra choice")
            };
            for (card, zone) in [(leader, ZoneId::Command), (normal, ZoneId::Hand(P1))] {
                assert_eq!(
                    state
                        .zones
                        .object(state.zones.object_of_card(card).unwrap())
                        .unwrap()
                        .zone,
                    zone
                );
            }
        }
    }

    #[test]
    fn req_fmt_002_command_returns() {
        for kind in [
            ZoneKind::Graveyard,
            ZoneKind::Exile,
            ZoneKind::Hand,
            ZoneKind::Library,
        ] {
            let (mut w, id) = world(2, 0);
            let card = w.zones.object(id).unwrap().card;
            w.format = Arc::new(format::leader());
            w.play.command.leaders.insert(card, P1);
            for answer in [ChoiceResponse::Yes, ChoiceResponse::No] {
                let session = ChoiceSession::replay(
                    w.clone(),
                    |w: &mut World, c: &mut ChoiceContext<'_>| {
                        let request = w.command_redirect(c, id, MoveRequest::new(kind))?;
                        let new = w.move_card(id, request.to, None, ZoneChangeCause::Other)?;
                        if matches!(kind, ZoneKind::Graveyard | ZoneKind::Exile) {
                            assert_ne!(new, id);
                            w.command_returns(c)?;
                            assert!(!w.command_returns(c)?);
                        }
                        Ok::<_, Interrupt>(())
                    },
                    std::slice::from_ref(&answer),
                )
                .unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("extra choice")
                };
                let new = state.zones.object_of_card(card).unwrap();
                assert!(state.is_leader(new));
                assert_eq!(
                    state.zones.object(new).unwrap().zone.kind(),
                    if answer == ChoiceResponse::Yes {
                        ZoneKind::Command
                    } else {
                        kind
                    }
                );
            }
        }
    }

    // REQ-FMT-005. SpellLeader 906.10, CR 731.3.
    #[test]
    fn req_fmt_005_component_replacement() {
        use crate::effects::EffectHost;
        for destination in [ZoneKind::Exile, ZoneKind::Graveyard] {
            for first in [true, false] {
                let (mut w, id) = world(2, 1);
                let other = w.zones.contents(ZoneId::Hand(P1))[0];
                let a = w.zones.object(id).unwrap().card;
                let b = w.zones.object(other).unwrap().card;
                w.zones.fold_component(other).unwrap();
                w.permanents.get_mut(id).unwrap().components = vec![a, b];
                let leader = if first { a } else { b };
                w.play.command.leaders.insert(leader, P1);
                w.format = Arc::new(community::spell_leader());
                for answer in [ChoiceResponse::Yes, ChoiceResponse::No] {
                    let session = ChoiceSession::replay(
                        w.clone(),
                        |w: &mut World, c: &mut ChoiceContext<'_>| {
                            w.emit(
                                c,
                                EventBatch::from_events(vec![GameEvent::ZoneChange {
                                    object: id,
                                    request: MoveRequest::new(destination),
                                    cause: ZoneChangeCause::Other,
                                }]),
                            )?;
                            Ok::<_, Interrupt>(())
                        },
                        std::slice::from_ref(&answer),
                    )
                    .unwrap();
                    let Status::Done { state, .. } = session.status() else {
                        panic!("extra choice")
                    };
                    assert!(state.permanents.get(id).is_none());
                    for card in [a, b] {
                        let zone = state
                            .zones
                            .object(state.zones.object_of_card(card).unwrap())
                            .unwrap()
                            .zone
                            .kind();
                        assert_eq!(
                            zone,
                            if card == leader && answer == ChoiceResponse::Yes {
                                ZoneKind::Command
                            } else {
                                destination
                            }
                        );
                    }
                }
            }
        }
    }
}
