// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Read-only chooser hints (REQ-API-001, REQ-API-002, REQ-NET-003).
use super::{
    ApiError, ChoiceResponse, MatchSessionId, PendingChoiceRequest, PlayerId, RequestId,
    RulesEngine, Session, Viewer, World,
};
use crate::casting::{CostBasis, ManaComponent, ManaPart};
use crate::choice::ChoicePayload;
use crate::knowledge::HandView;
use crate::mana::AutoTapSolution;
use crate::view::{
    HandEntryView, ObjectEntryView, RedactedZonesView, ViewSource, card_wire, hand_slot_wire,
    object_wire, omniscient_state, player_wire, project_view,
};
use fineprint_dsl::mana::ManaCostDSL;
use std::collections::BTreeSet;

/// Categories of priority windows in which a client may opt to pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassWindow {
    /// No other actions.
    Empty,
    /// Only intrinsic taps for mana.
    Mana,
    /// Only activations, including at least one other ability.
    Abilities,
}

impl PassWindow {
    /// Stable category name for bindings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Mana => "mana",
            Self::Abilities => "abilities",
        }
    }
}

/// Suggestions for one request. No answer has been submitted.
#[derive(Debug, Default)]
pub struct ChoiceAdvice {
    /// The applicable priority yield category, if any.
    pub pass_window: Option<PassWindow>,
    /// A single payment step, if safe to suggest.
    pub payment: Option<ChoiceResponse>,
    /// Whether another mulligan is allowed.
    pub can_mulligan: bool,
    /// What the unfinished resolution has shown the chooser, each with its zone. The player view
    /// is that from before the resolution and lacks these cards.
    pub shown: Vec<ShownCard>,
}

/// A card that the chooser sees by now, as the open question finds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownCard {
    /// The name of the zone, as in the zones of a player view.
    pub zone: &'static str,
    /// Its entry, redacted for the chooser.
    pub card: ObjectEntryView,
}

/// The identified cards of a view.
fn identified(zones: RedactedZonesView) -> Vec<ShownCard> {
    let hands = zones.hands.into_values().flatten().filter_map(|h| match h {
        HandEntryView::Visible(card) => Some(*card),
        HandEntryView::Hidden(_) => None,
    });
    let mut out: Vec<ShownCard> = Vec::new();
    let mut add = |zone, cards: Vec<ObjectEntryView>| {
        let known = cards.into_iter().filter(|c| c.card_def_id.is_some());
        out.extend(known.map(|card| ShownCard { zone, card }));
    };
    add("hands", hands.collect());
    add(
        "graveyards",
        zones.graveyards.into_values().flatten().collect(),
    );
    add("battlefield", zones.battlefield);
    add("exile", zones.exile);
    add("command", zones.command);
    out
}

fn classify(world: &World, actions: &[ChoiceResponse]) -> Option<PassWindow> {
    let mut window = PassWindow::Empty;
    for action in actions {
        match action {
            ChoiceResponse::PassPriority => {}
            ChoiceResponse::Activate { object, ability_id } => {
                if !world.intrinsic_tap(*object, ability_id) {
                    window = PassWindow::Abilities;
                } else if window == PassWindow::Empty {
                    window = PassWindow::Mana;
                }
            }
            _ => return None,
        }
    }
    Some(window)
}

// CR 601.2f. Only accept a complete fixed mana total. No symbol choices,
// variable costs or additional cost text can be inferred from a display.
fn fixed_mana(text: &str) -> Option<ManaComponent> {
    let cost = ManaCostDSL::parse(text).ok()?;
    match CostBasis::from_mana_cost(Some(&cost), None, &[], vec![])
        .ok()?
        .mana
    {
        ManaPart::Payable(mana) => Some(mana),
        ManaPart::Unpayable => None,
    }
}

/// What the open question of `s` has shown `chooser` beyond the player view (REQ-CORE-004,
/// CR 400.2): cards that the unfinished resolution moved, and the hand of another player whose
/// cards the chooser knows. An opponent's hand shows only the known cards, and the engine's object
/// id only for those that the question itself names.
fn shown(s: &Session, chooser: PlayerId) -> Result<Vec<ShownCard>, ApiError> {
    let w = &s.live;
    let Some(q) = s.chunk.as_ref().and_then(super::Chunk::pending) else {
        return Ok(Vec::new());
    };
    let now = w
        .unfinished(q)
        // A restart gave every card another id (CR 728.2).
        .filter(|now| now.restarts == w.play.restarts);
    let offered: BTreeSet<_> = match &q.payload {
        ChoicePayload::SelectObjectsFromZone { candidates } => candidates.iter().copied().collect(),
        _ => BTreeSet::new(),
    };
    let zones = now.as_ref().map_or(&w.zones, |n| &n.zones);
    let in_other_hand = offered.iter().any(|&id| {
        zones.object(id).is_some_and(|o| {
            o.zone.kind() == crate::zones::ZoneKind::Hand
                && !w.play.control.viewing_players(chooser).contains(&o.owner)
        })
    });
    if now.is_none() && !in_other_hand {
        return Ok(Vec::new());
    }
    let knowledge = now.as_ref().map_or(&w.play.knowledge, |n| &n.knowledge);
    let source = ViewSource::new(
        &w.game,
        zones,
        now.as_ref().map_or(&w.permanents, |n| &n.permanents),
        &w.memories,
        knowledge,
        now.as_ref().map_or(&w.defs, |n| &n.defs),
    )
    .with_control(&w.play.control)
    .with_events(&w.events)
    .with_back_faces(&w.play.back_faces)
    .with_format(&w.format);
    let view = |source: &ViewSource<'_>| {
        project_view(source, Viewer::Player(chooser)).map_err(super::internal)
    };
    let mut out = Vec::new();
    if now.is_some() {
        let base = s.view_source(MatchSessionId(0), &w.play.knowledge);
        let seen: BTreeSet<String> = identified(view(&base)?.zones)
            .into_iter()
            .map(|c| c.card.object_id)
            .collect();
        out = identified(view(&source)?.zones);
        out.retain(|c| !seen.contains(&c.card.object_id));
    }
    let known = |knowledge: &crate::knowledge::Knowledge, zones| {
        let zv = knowledge.project_controlled(zones, chooser, &w.play.control);
        let players = zv.map_err(super::internal)?.players.into_iter();
        Ok::<_, ApiError>(
            players
                .filter_map(|(p, z)| match z.hand {
                    HandView::Opponent { known_cards, .. } => Some((p, known_cards)),
                    HandView::Own(_) => None,
                })
                .collect::<Vec<_>>(),
        )
    };
    let before = known(&w.play.knowledge, &w.zones)?;
    let mut all = None;
    for (owner, cards) in known(knowledge, zones)? {
        let asked = offered
            .iter()
            .any(|&id| zones.object(id).is_some_and(|o| o.owner == owner));
        if cards.is_empty()
            || (!asked && before.iter().any(|(p, old)| *p == owner && *old == cards))
        {
            continue;
        }
        if all.is_none() {
            all = Some(
                omniscient_state(&source)
                    .map_err(super::internal)?
                    .zones
                    .hands,
            );
        }
        let hand = all.as_ref().and_then(|h| h.get(&player_wire(owner)));
        let cards: BTreeSet<_> = cards.into_iter().map(card_wire).collect();
        let ids: BTreeSet<_> = offered.iter().map(|&id| object_wire(id)).collect();
        let known = hand
            .into_iter()
            .flatten()
            .filter(|c| c.card_id.as_ref().is_some_and(|id| cards.contains(id)));
        for (slot, card) in known.enumerate() {
            let mut card = card.clone();
            if !ids.contains(&card.object_id) {
                card.object_id = hand_slot_wire(owner, slot);
            }
            out.push(ShownCard {
                zone: "hands",
                card,
            });
        }
    }
    Ok(out)
}

impl RulesEngine {
    /// Read suggestions for the current answering seat only. The client
    /// decides whether to submit an answer or wait for manual input.
    ///
    /// # Errors
    /// Unknown session or player, no pending decision, stale request or wrong seat.
    pub fn choice_advice(
        &self,
        session: MatchSessionId,
        chooser: PlayerId,
        request_id: RequestId,
    ) -> Result<ChoiceAdvice, ApiError> {
        let s = self.session(session)?;
        s.check_player(chooser)?;
        let q = s.pending().ok_or(ApiError::NoPendingChoice)?;
        if q.request_id != request_id {
            return Err(ApiError::StaleRequest);
        }
        // CR 724.5. Authorize the routed seat, retain the original payer.
        s.control
            .check_answerer(&q, chooser)
            .map_err(|_| ApiError::NotYourChoice)?;
        let mut advice = ChoiceAdvice::default();
        match &q.payload {
            ChoicePayload::PriorityAction {
                can_pass: true,
                actions,
                ..
            } => {
                advice.pass_window = classify(&s.live, actions);
            }
            ChoicePayload::MulliganDecision { .. } => {
                // CR 103.5. The request accounts for any free mulligans.
                advice.can_mulligan = q.validate(&ChoiceResponse::TakeMulligan).is_ok();
            }
            ChoicePayload::PayManaAndCosts {
                optional: false,
                cancellable: true,
                methods,
                auto_pay,
                locked_total,
                ..
            } if !q.hidden && q.reason.source.is_some() && methods.is_empty() => {
                if let Some(cost) = fixed_mana(locked_total) {
                    advice.payment = self.payment_step(session, &q, *auto_pay, &cost)?;
                }
            }
            _ => {}
        }
        advice.shown = shown(s, chooser)?;
        Ok(advice)
    }

    // CR 601.2g-h. Suggest one step only. The next request must be checked
    // again before paying, even if this plan supplied all the needed mana.
    fn payment_step(
        &self,
        session: MatchSessionId,
        q: &PendingChoiceRequest,
        auto_pay: bool,
        cost: &ManaComponent,
    ) -> Result<Option<ChoiceResponse>, ApiError> {
        let validated = |mana_abilities| {
            let answer = ChoiceResponse::PayCosts {
                auto_pay,
                methods: vec![],
                mana_abilities,
            };
            // Also verifies each (source, ability id) against this exact offer.
            q.validate(&answer).is_ok().then_some(answer)
        };
        if auto_pay {
            return Ok(validated(vec![]));
        }
        let world = &self.session(session)?.live;
        let usable = |plan: AutoTapSolution| {
            if plan.activations.is_empty()
                || !plan
                    .activations
                    .iter()
                    .all(|a| a.output == 0 && world.intrinsic_tap(a.source, &a.ability_id))
            {
                return None;
            }
            validated(
                plan.activations
                    .into_iter()
                    .map(|a| (a.source, a.ability_id))
                    .collect(),
            )
        };
        self.auto_taps(session, q.chooser, cost, |plans| {
            plans.fuse().find_map(usable)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ-API-001, REQ-API-002, REQ-NET-003. CR 724.5.
    #[test]
    fn only_the_routed_seat_can_read_advice() {
        use crate::api::{IRulesEngine, test_support};
        use crate::format::TimeoutPolicy;

        let (mut engine, id) = test_support::started(TimeoutPolicy::AutoPass, 42);
        test_support::play(&mut engine, id, 2);
        let q = engine.get_pending_choice(id).unwrap().unwrap();
        let s = engine.session_mut(id).unwrap();
        let controller = *s.players.iter().find(|&&p| p != q.chooser).unwrap();
        s.control.add_control_effect(q.chooser, controller);
        s.control.begin_turn(q.chooser);
        let routed = engine.get_pending_choice(id).unwrap().unwrap();
        assert_eq!(routed.chooser, controller);
        assert!(matches!(
            engine.choice_advice(id, q.chooser, q.request_id),
            Err(ApiError::NotYourChoice)
        ));
        engine
            .choice_advice(id, routed.chooser, routed.request_id)
            .unwrap();
    }

    // REQ-CAST-001, REQ-API-002. CR 601.2f.
    #[test]
    fn only_fixed_mana_can_be_suggested() {
        assert_eq!(fixed_mana("{0}"), Some(ManaComponent::default()));
        assert_eq!(
            fixed_mana("{2}{C}{S}{U}{U}"),
            Some(ManaComponent {
                generic: 2,
                colorless: 1,
                snow: 1,
                blue: 2,
                ..ManaComponent::default()
            })
        );
        for text in [
            "",
            "{X}",
            "{W/U}",
            "{G/P}",
            "{1} + 2 life",
            "cost {R}",
            "{1}{",
        ] {
            assert_eq!(fixed_mana(text), None, "{text}");
        }
    }
}
