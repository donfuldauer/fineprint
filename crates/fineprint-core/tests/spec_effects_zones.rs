// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the zone instructions Z1-Z11 of `fineprint_core::effects`
//! (REQ-DSL-010, REQ-DSL-011, REQ-EVENT-001, REQ-CORE-004, REQ-CORE-006), written from the
//! work-item brief only. Synthetic cards only (R5). No `.pzl` scenarios: the reference
//! scenario host cannot resolve stack objects, so every test drives the instruction directly
//! through the real replacement bus in a synthetic host.

mod spec_effects_support;

use std::collections::BTreeSet;

use fineprint_base::ids::{CardId, ObjectId, PlayerId};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::events::{GameEvent, ZoneChangeCause};
use fineprint_core::interp::EvalContext;
use fineprint_core::replacement::{Action, BusEventKind, EventMatcher, Modification, Shield};
use fineprint_core::zones::{Position, ZoneId, ZoneKind};
use spec_effects_support::*;

const ZONE: Family = Family::Zone;
const DAMAGE: Family = Family::Damage;

fn card(h: &Host, o: ObjectId) -> CardId {
    h.card_of(o)
}

fn sorted(os: &[ObjectId]) -> Vec<ObjectId> {
    let mut v = os.to_vec();
    v.sort();
    v
}

fn cards(h: &Host, os: &[ObjectId]) -> Vec<CardId> {
    os.iter().map(|o| h.card_of(*o)).collect()
}

// CR 404.3. Orders name the objects before they move, top card first.
fn graveyard_order(ids: &[ObjectId]) -> ChoiceResponse {
    ChoiceResponse::SubmitOrdering {
        top: vec![],
        bottom: vec![],
        graveyard: ids.to_vec(),
    }
}

fn check_order(r: &Run, index: usize, owner: PlayerId, ids: &[ObjectId]) {
    use fineprint_core::choice::{ChoiceType, OrderDestination};
    let q = &r.requests[index];
    assert_eq!(q.chooser, owner);
    assert_eq!(q.choice_type, ChoiceType::OrderCards);
    assert_eq!(q.reason.cr, "CR 404.3");
    assert_eq!((q.min as usize, q.max as usize), (ids.len(), ids.len()));
    assert!(!q.hidden);
    assert_eq!(
        q.payload,
        ChoicePayload::OrderCards {
            cards: sorted(ids),
            destinations: vec![OrderDestination::Graveyard],
        }
    );
    assert_eq!(r.answers[index], graveyard_order(ids));
    assert_eq!(
        r.after.cards_in(ZoneId::Graveyard(owner)),
        cards(&r.before, ids)
    );
}

fn ordered_zone(
    h: Host,
    c: &EvalContext,
    instr: &Instruction,
    selection: Option<ChoiceResponse>,
    ids: &[ObjectId],
) -> Run {
    let mut answers: Vec<_> = selection.into_iter().collect();
    let index = answers.len();
    answers.push(graveyard_order(ids));
    let r = run_with(h, ZONE, c, instr, &answers).ok();
    assert_eq!(r.requests.len(), answers.len());
    check_order(&r, index, P1, ids);
    r
}

fn draw(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::Draw {
        player,
        count: lit(n),
    }
}

fn mill(player: PlayerSelectorAST, n: i64) -> Instruction {
    Instruction::Mill {
        player,
        count: lit(n),
    }
}

fn discard(player: PlayerSelectorAST, n: i64, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::Discard {
        player,
        count: lit(n),
        choice,
    }
}

fn mv(objects: ObjectSelectorAST, to: Zone) -> Instruction {
    Instruction::Move {
        attached_to: None,
        entry_counters: None,
        attacking: None,
        face_down_as: None,
        enter_as: None,
        objects,
        to_zone: to,
        position: None,
        face_down: None,
        tapped: None,
        under_control_of: None,
        transformed: None,
        choice: None,
    }
}

fn creatures_in_library() -> ObjectSelectorAST {
    filter(Some(vec![Zone::Library]), Some(PredicateAST::IsCreature))
}

fn search(count: i64, to: Zone, choice: Option<ChoiceSpec>) -> Instruction {
    Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
        max_total_mana_value: None,
        one_of_each: None,
        named_as_each: None,
        aura_for: None,
        remainder_zone: None,
        split_chooser: None,
        split_count: None,
        remainder_tapped: None,
        shuffle_first: None,
        include_graveyard: None,
        include_hand: None,
        under_control_of: None,
        tapped: None,
        reveal: None,
        player: you(),
        selector: creatures_in_library(),
        count: lit(count),
        to_zone: to,
        position: None,
        choice,
    }
}

/// The APNAP order of three players for each active player (CR 101.4).
const APNAP: [(PlayerId, [PlayerId; 3]); 3] =
    [(P1, [P1, P2, P3]), (P2, [P2, P3, P1]), (P3, [P3, P1, P2])];

/// The events of the only batch with events that `r` emitted.
fn only_batch(r: &Run) -> Vec<GameEvent> {
    let mut batches: Vec<_> = r.emitted_events();
    batches.retain(|b| !b.is_empty());
    assert_eq!(batches.len(), 1, "one simultaneous batch: {batches:?}");
    batches.remove(0)
}

/// The moved objects of `events`, in order.
fn moved(events: &[GameEvent]) -> Vec<ObjectId> {
    zone_changes(events).iter().map(|z| z.0).collect()
}

/// The owner of every moved object of `events`, in order.
fn owners(r: &Run, events: &[GameEvent]) -> Vec<PlayerId> {
    moved(events)
        .iter()
        .map(|o| r.before.zones.object(*o).expect("before").owner)
        .collect()
}

/// Every player searches their own library.
fn search_all(count: i64, to: Zone, position: Option<DslPosition>) -> Instruction {
    Instruction::SearchLibrary {
        attached_to: None,
        entry_counters: None,
        face_down: None,
        link_id: None,
        different_names: None,
        shares: None,
        max_total_mana_value: None,
        one_of_each: None,
        named_as_each: None,
        aura_for: None,
        remainder_zone: None,
        split_chooser: None,
        split_count: None,
        remainder_tapped: None,
        shuffle_first: None,
        include_graveyard: None,
        include_hand: None,
        under_control_of: None,
        tapped: None,
        reveal: None,
        player: all_players(),
        selector: creatures_in_library(),
        count: lit(count),
        to_zone: to,
        position,
        choice: None,
    }
}

/// Whether each request selects (`S`) or orders (`O`), with its chooser.
fn asked(r: &Run) -> Vec<(char, PlayerId)> {
    r.requests
        .iter()
        .map(|q| match &q.payload {
            ChoicePayload::SelectObjectsFromZone { .. } => ('S', q.chooser),
            ChoicePayload::OrderCards { .. } => ('O', q.chooser),
            other => panic!("unexpected request {other:?}"),
        })
        .collect()
}

fn draws_of(batches: &[Vec<GameEvent>]) -> Vec<PlayerId> {
    batches
        .iter()
        .map(|b| {
            assert_eq!(b.len(), 1, "each draw is its own emitted batch");
            match &b[0] {
                GameEvent::Draw { player } => *player,
                other => panic!("expected a Draw, got {other:?}"),
            }
        })
        .collect()
}

// =============================================================================================
// Z1 DRAW
// =============================================================================================

/// REQ-DSL-010, REQ-EVENT-001: DRAW 2 emits one `Draw` per card, each in its own batch, and
/// the top cards go to the hand.
#[test]
fn z1_draw_one_event_per_card_each_in_its_own_batch() {
    // CR 121.2: cards are drawn one at a time; a draw of several is that many single draws.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant, Card::Creature(2, 2)]);
    let r = run(h, ZONE, &ctx(P1), &draw(you(), 2)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P1, P1]);
    assert_eq!(
        r.executed_events(),
        vec![
            GameEvent::Draw { player: P1 },
            GameEvent::Draw { player: P1 }
        ]
    );
    let hand: BTreeSet<CardId> = r.after.cards_in(ZoneId::Hand(P1)).into_iter().collect();
    assert_eq!(hand, cards(&r.before, &lib[..2]).into_iter().collect());
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &lib[2..])
    );
    assert!(r.calls().is_empty());
}

/// REQ-DSL-010, REQ-CORE-006: several players draw in APNAP order starting with the active
/// player, each finishing all draws first; the active player is not the first seat.
#[test]
fn z1_draw_apnap_order_active_player_first_then_seat_order() {
    // CR 121.2c: the active player performs all of their draws first, then each other player
    // in turn order.
    let mut h = Host::three(P2);
    for p in [P1, P2, P3] {
        h.library(p, &[Card::Land, Card::Land, Card::Land]);
    }
    let r = run(h.clone(), ZONE, &ctx(P1), &draw(all_players(), 2)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P2, P2, P3, P3, P1, P1]);

    // A reference listing the players out of order is still drawn in APNAP order.
    let c = bind(ctx(P1), "ps", rp(&[P1, P3]));
    let r = run(h, ZONE, &c, &draw(psel("ps"), 1)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P3, P1]);
}

/// REQ-DSL-010, REQ-EVENT-001: a draw from an empty library is still emitted, and a
/// replacement of the draw applies.
#[test]
fn z1_draw_from_empty_library_is_emitted_and_replaceable() {
    // CR 121.6a: an effect that replaces a draw applies even with no cards in the library.
    // CR 121.4: the loss for drawing from an empty library is a state-based action (not here).
    let h = Host::new();
    let r = run(h.clone(), ZONE, &ctx(P1), &draw(you(), 1)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P1]);

    let mut h = h;
    h.register(fx(
        1,
        EventMatcher {
            affected_player: Some(P1),
            ..m(BusEventKind::Draw)
        },
        Action::Instead(vec![GameEvent::LifeChange {
            player: P1,
            delta: 1,
        }]),
    ));
    let r = run(h, ZONE, &ctx(P1), &draw(you(), 1)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P1]);
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.life(P1), STARTING_LIFE + 1);
}

/// REQ-DSL-010, REQ-EVENT-001: in a 3-card draw a replacement applies per card, one by one,
/// and each replaced draw is completed before the next draw.
#[test]
fn z1_draw_replacement_applies_per_card_one_by_one() {
    // CR 121.2: each card is its own draw. CR 121.6b: a replacement within a sequence of draws
    // is completed before the sequence resumes. CR 614.6: a replaced event never happens.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant, Card::Artifact, Card::Land]);
    h.register(
        fx(
            1,
            EventMatcher {
                affected_player: Some(P1),
                ..m(BusEventKind::Draw)
            },
            Action::Instead(vec![GameEvent::LifeChange {
                player: P1,
                delta: 1,
            }]),
        )
        .with_shield(Shield::Uses(2)),
    );
    let r = run(h, ZONE, &ctx(P1), &draw(you(), 3)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P1, P1, P1]);
    assert_eq!(r.applications(), vec![eid(1), eid(1)]);
    assert_eq!(r.after.life(P1), STARTING_LIFE + 2);
    // Two draws were replaced; the third drew the top card.
    assert_eq!(
        r.after.cards_in(ZoneId::Hand(P1)),
        vec![card(&r.before, lib[0])]
    );
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &lib[1..])
    );
}

/// REQ-DSL-010: a draw count of 0 or less draws nothing and emits nothing.
#[test]
fn z1_draw_zero_and_negative_emit_nothing() {
    // CR 101.3, CR 609.3: an impossible instruction does nothing.
    let mut h = Host::new();
    h.library(P1, &[Card::Land]);
    for n in [0, -1, -7, i64::MIN] {
        let r = run(h.clone(), ZONE, &ctx(P1), &draw(you(), n)).ok();
        assert!(r.emitted_events().iter().all(Vec::is_empty), "count {n}");
        r.assert_world_unchanged();
    }
}

/// REQ-DSL-010: a player who can't draw is skipped; the others still draw.
#[test]
fn z1_draw_prohibited_player_is_skipped() {
    // CR 101.3, CR 609.3: the impossible part is ignored, the rest is done.
    let mut h = Host::new();
    h.library(P1, &[Card::Land]);
    h.library(P2, &[Card::Land]);
    h.ban(Ban::Draw(P1));
    let r = run(h, ZONE, &ctx(P1), &draw(all_players(), 1)).ok();
    assert_eq!(draws_of(&r.emitted_events()), vec![P2]);
    assert_eq!(r.after.contents(ZoneId::Hand(P1)).len(), 0);
    assert_eq!(r.after.contents(ZoneId::Hand(P2)).len(), 1);
}

// =============================================================================================
// Z2 MILL
// =============================================================================================

/// REQ-DSL-010: MILL 2 puts the top two cards into the graveyard in one batch, top first,
/// cause Mill.
#[test]
fn z2_mill_top_cards_one_batch_top_first() {
    // CR 701.17a: the player puts that many cards from the top of their library into their
    // graveyard.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant, Card::Artifact]);
    let r = ordered_zone(h, &ctx(P1), &mill(you(), 2), None, &lib[..2]);
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1, "one batch");
    let zc = zone_changes(&batches[0]);
    assert_eq!(zc.len(), 2);
    assert_eq!(zc[0].0, lib[0]);
    assert_eq!(zc[1].0, lib[1]);
    for (_, req, cause) in &zc {
        assert_eq!(req.to, ZoneKind::Graveyard);
        assert_eq!(*cause, ZoneChangeCause::Mill);
    }
    let gy: BTreeSet<CardId> = r
        .after
        .cards_in(ZoneId::Graveyard(P1))
        .into_iter()
        .collect();
    assert_eq!(gy, cards(&r.before, &lib[..2]).into_iter().collect());
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        vec![card(&r.before, lib[2])]
    );
}

/// REQ-DSL-010: milling more cards than the library holds mills as many as possible.
#[test]
fn z2_mill_five_from_three_card_library_mills_three() {
    // CR 701.17b: a player can't mill more cards than are in their library; they mill as many
    // as possible. CR 609.3.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant, Card::Artifact]);
    let r = ordered_zone(
        h,
        &ctx(P1),
        &mill(you(), 5),
        None,
        &[lib[1], lib[2], lib[0]],
    );
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.iter().map(|z| z.0).collect::<Vec<_>>(), lib);
    assert!(r.after.contents(ZoneId::Library(P1)).is_empty());
    assert_eq!(r.after.contents(ZoneId::Graveyard(P1)).len(), 3);
}

/// REQ-DSL-010, REQ-EVENT-001, REQ-CORE-006: several players mill in ONE batch, listed by
/// player in APNAP order (P3 active: P3, P1, P2) and top card first within a player.
#[test]
fn z2_mill_all_players_one_batch_in_apnap_order() {
    // CR 101.4, CR 608.2f: the actions happen simultaneously; APNAP order is the primary
    // determination of the order. CR 404.3: each owner arranges their own milled cards.
    let mut h = Host::three(P3);
    let mut libs = Vec::new();
    for p in [P1, P2, P3] {
        libs.push(h.library(p, &[Card::Land, Card::Instant, Card::Land]));
    }
    let r = run(h.clone(), ZONE, &ctx(P1), &mill(all_players(), 1)).ok();
    assert_eq!(
        moved(&only_batch(&r)),
        vec![libs[2][0], libs[0][0], libs[1][0]]
    );
    assert!(
        zone_changes(&only_batch(&r))
            .iter()
            .all(|z| z.2 == ZoneChangeCause::Mill && z.1.to == ZoneKind::Graveyard)
    );

    // Two each: one ordering question per owner, in the same order, answered bottom card first.
    let answers: Vec<_> = [2, 0, 1]
        .map(|i: usize| graveyard_order(&[libs[i][1], libs[i][0]]))
        .into();
    let r = run_with(h, ZONE, &ctx(P1), &mill(all_players(), 2), &answers).ok();
    let want: Vec<ObjectId> = [2, 0, 1]
        .iter()
        .flat_map(|i| libs[*i][..2].to_vec())
        .collect();
    assert_eq!(
        moved(&only_batch(&r)),
        want,
        "top card first within a player"
    );
    for (i, (p, lib)) in [(P3, &libs[2]), (P1, &libs[0]), (P2, &libs[1])]
        .iter()
        .enumerate()
    {
        check_order(&r, i, *p, &[lib[1], lib[0]]);
    }
}

/// REQ-DSL-010, REQ-EVENT-001: the batch order follows the active player, also for a player
/// reference that lists some of the players in another order.
#[test]
fn z2_mill_batch_order_for_every_active_player() {
    // CR 101.4, CR 608.2f.
    for (active, order) in APNAP {
        let mut h = Host::three(active);
        for p in [P1, P2, P3] {
            h.library(p, &[Card::Land, Card::Land]);
        }
        let r = run(h.clone(), ZONE, &ctx(P1), &mill(all_players(), 1)).ok();
        assert_eq!(owners(&r, &only_batch(&r)), order, "active {active:?}");

        let c = bind(ctx(P1), "ps", rp(&[P3, P1]));
        let r = run(h, ZONE, &c, &mill(psel("ps"), 1)).ok();
        let want: Vec<PlayerId> = order.into_iter().filter(|p| *p != P2).collect();
        assert_eq!(owners(&r, &only_batch(&r)), want, "active {active:?}");
    }
}

/// REQ-DSL-010: in an each-player mill a player with a short library mills what they have, one
/// with an empty library nothing, and the others are not affected.
#[test]
fn z2_mill_all_players_short_and_empty_libraries() {
    // CR 701.17b: they mill as many as possible.
    let mut h = Host::three(P2);
    let one = h.library(P3, &[Card::Land]);
    let three = h.library(P1, &[Card::Land, Card::Instant, Card::Artifact]);
    let r = run_with(
        h,
        ZONE,
        &ctx(P1),
        &mill(all_players(), 2),
        &[graveyard_order(&three[..2])],
    )
    .ok();
    assert_eq!(moved(&only_batch(&r)), vec![one[0], three[0], three[1]]);
    check_order(&r, 0, P1, &three[..2]);
    assert!(r.after.contents(ZoneId::Graveyard(P2)).is_empty());
    assert_eq!(r.after.contents(ZoneId::Library(P1)).len(), 1);

    let empty = Host::three(P2);
    let r = run(empty, ZONE, &ctx(P1), &mill(all_players(), 2)).ok();
    assert!(r.executed_events().is_empty());
    r.assert_world_unchanged();
}

/// REQ-DSL-010, REQ-EVENT-001: a mill replacement applies to every player's cards of the one
/// batch.
#[test]
fn z2_mill_all_players_replacement_applies_to_every_card() {
    // CR 101.4, CR 608.2f.
    let mut h = Host::three(P2);
    let mut top = Vec::new();
    for p in [P1, P2, P3] {
        top.extend(h.library(p, &[Card::Land, Card::Land, Card::Land])[..2].to_vec());
    }
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Mill),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let r = run(h, ZONE, &ctx(P1), &mill(all_players(), 2)).ok();
    assert_eq!(only_batch(&r).len(), 6);
    assert_eq!(r.applications(), vec![eid(1); 6]);
    for o in top {
        assert_eq!(r.after.zone_of_card(o), Some(ZoneId::Exile));
    }
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of milled cards' zone change applies.
#[test]
fn z2_mill_replacement_sees_every_milled_card() {
    // CR 614.6: a modified event occurs instead.
    let mut h = Host::new();
    h.library(P1, &[Card::Land, Card::Instant, Card::Artifact]);
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Mill),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let r = run(h, ZONE, &ctx(P1), &mill(you(), 2)).ok();
    assert_eq!(r.applications(), vec![eid(1), eid(1)]);
    assert_eq!(r.after.contents(ZoneId::Exile).len(), 2);
    assert!(r.after.contents(ZoneId::Graveyard(P1)).is_empty());
}

/// REQ-DSL-010: mill 0 or less mills nothing.
#[test]
fn z2_mill_zero_and_negative_do_nothing() {
    // CR 101.3, CR 609.3.
    let mut h = Host::new();
    h.library(P1, &[Card::Land]);
    for n in [0, -3, i64::MIN] {
        let r = run(h.clone(), ZONE, &ctx(P1), &mill(you(), n)).ok();
        assert!(r.executed_events().is_empty(), "count {n}");
        r.assert_world_unchanged();
    }
}

// =============================================================================================
// Z3 DISCARD
// =============================================================================================

/// REQ-DSL-010, REQ-DSL-011: DISCARD 2 of 3 asks the discarding player an OBJECTS question
/// (min = max = 2) over the hand; the chosen cards go to the graveyard, cause Discard.
#[test]
fn z3_discard_player_chooses_from_hand() {
    // CR 701.9a: move it from its owner's hand to that player's graveyard. CR 701.9b: by
    // default the affected player chooses.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Hand, P1, Card::Land);
    let b = h.add(ZoneKind::Hand, P1, Card::Instant);
    let c = h.add(ZoneKind::Hand, P1, Card::Artifact);
    let r = ordered_zone(
        h,
        &ctx(P1),
        &discard(you(), 2, None),
        Some(pick(&[a, c])),
        &[a, c],
    );
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (2, 2));
    assert_eq!(candidates(q), vec![a, b, c]);
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 2);
    for (o, req, cause) in &zc {
        assert!([a, c].contains(o));
        assert_eq!(req.to, ZoneKind::Graveyard);
        assert_eq!(*cause, ZoneChangeCause::Discard);
    }
    let gy: BTreeSet<CardId> = r
        .after
        .cards_in(ZoneId::Graveyard(P1))
        .into_iter()
        .collect();
    assert_eq!(gy, cards(&r.before, &[a, c]).into_iter().collect());
    assert_eq!(r.after.cards_in(ZoneId::Hand(P1)), vec![card(&r.before, b)]);
}

/// REQ-DSL-010: discarding 3 from a 2-card hand discards both with no selection, only ordering.
#[test]
fn z3_discard_more_than_hand_discards_all_without_question() {
    // CR 609.3: it does only as much as possible.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Hand, P1, Card::Land);
    let b = h.add(ZoneKind::Hand, P1, Card::Instant);
    let r = ordered_zone(h, &ctx(P1), &discard(you(), 3, None), None, &[a, b]);
    assert!(r.after.contents(ZoneId::Hand(P1)).is_empty());
    assert_eq!(r.after.contents(ZoneId::Graveyard(P1)).len(), 2);
}

/// REQ-DSL-010, REQ-DSL-011: a spec chooser (another player) chooses the discarded card; the
/// card goes to its owner's graveyard; a hidden spec makes a hidden request.
#[test]
fn z3_discard_spec_chooser_and_hidden_request() {
    // CR 701.9b: some effects allow another player to choose which card is discarded.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Hand, P2, Card::Land);
    let b = h.add(ZoneKind::Hand, P2, Card::Instant);
    let mut s = spec(you(), ChoiceKind::Objects);
    s.hidden = Some(true);
    let c = bind(ctx(P1), "victim", rp(&[P2]));
    let r = run_with(
        h,
        ZONE,
        &c,
        &discard(psel("victim"), 1, Some(s)),
        &[pick(&[b])],
    )
    .ok();
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1, "the spec's chooser decides");
    assert!(q.hidden, "a hidden spec makes a hidden request");
    assert_eq!(candidates(q), vec![a, b]);
    assert_eq!(
        r.after.cards_in(ZoneId::Graveyard(P2)),
        vec![card(&r.before, b)]
    );
    assert!(r.after.contents(ZoneId::Graveyard(P1)).is_empty());
}

/// REQ-DSL-010, REQ-DSL-011, REQ-CORE-006: random selection asks nothing, uses only
/// `random_below`, and is deterministic per seed.
#[test]
fn z3_discard_random_never_suspends_and_is_deterministic() {
    // CR 701.9b: some effects require a random discard.
    let mut h = Host::new();
    for _ in 0..5 {
        h.add(ZoneKind::Hand, P1, Card::Land);
    }
    let mut s = spec(you(), ChoiceKind::Objects);
    s.random = Some(true);
    let instr = discard(you(), 2, Some(s));
    let hand = h.contents(ZoneId::Hand(P1));
    let r1 = drive(h.clone(), ZONE, &ctx(P1), &instr, |i, q| {
        assert_eq!(i, 0);
        let ids = order_cards(q);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(ids.iter().all(|id| hand.contains(id)));
        graveyard_order(&ids)
    })
    .ok();
    let r2 = run_with(h, ZONE, &ctx(P1), &instr, &r1.answers).ok();
    assert_eq!(r1.requests.len(), 1);
    let moves = zone_changes(&r1.emitted_events().concat());
    assert_eq!(moves.len(), 2);
    for (_, request, cause) in &moves {
        assert_eq!(request.to, ZoneKind::Graveyard);
        assert_eq!(*cause, ZoneChangeCause::Discard);
    }
    check_order(&r1, 0, P1, &sorted(&[moves[0].0, moves[1].0]));
    assert_eq!(r1.requests, r2.requests);
    assert_eq!(r1.after.random_calls, r2.after.random_calls);
    assert!(!r1.after.random_calls.is_empty(), "random_below was used");
    assert_eq!(r1.after.contents(ZoneId::Hand(P1)).len(), 3);
    assert_eq!(r1.after.contents(ZoneId::Graveyard(P1)).len(), 2);
    assert_eq!(r1.hash, r2.hash, "same seed, same result");
    assert_eq!(r1.after.emitted, r2.after.emitted);
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the discard zone change applies.
#[test]
fn z3_discard_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    h.add(ZoneKind::Hand, P1, Card::Land);
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Discard),
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let r = run(h, ZONE, &ctx(P1), &discard(you(), 1, None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.contents(ZoneId::Exile).len(), 1);
}

/// REQ-DSL-010: discard 0 or less discards nothing and asks nothing.
#[test]
fn z3_discard_zero_and_negative_do_nothing() {
    // CR 101.3.
    let mut h = Host::new();
    h.add(ZoneKind::Hand, P1, Card::Land);
    h.add(ZoneKind::Hand, P1, Card::Land);
    for n in [0, -2, i64::MIN] {
        let r = run(h.clone(), ZONE, &ctx(P1), &discard(you(), n, None)).ok();
        assert!(r.executed_events().is_empty());
        r.assert_world_unchanged();
    }
}

/// REQ-DSL-011: DISCARD through `ChoiceSession`: bounds, rejection, resume equals replay,
/// suspension leaves the base untouched.
#[test]
fn z3_discard_choice_protocol() {
    // CR 701.9b.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Hand, P1, Card::Land);
    let b = h.add(ZoneKind::Hand, P1, Card::Instant);
    let c = h.add(ZoneKind::Hand, P1, Card::Artifact);
    let instr = discard(you(), 2, None);
    let r = ordered_zone(h.clone(), &ctx(P1), &instr, Some(pick(&[b, c])), &[b, c]);
    let (q, after) = protocol_check(h, ZONE, &ctx(P1), &instr, &r.answers, &pick(&[a]));
    assert_eq!(after.hash(), r.hash);
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (2, 2));
    assert_eq!(after.contents(ZoneId::Hand(P1)), vec![a]);
}

/// REQ-DSL-010, REQ-CORE-001, REQ-ZONE-001: when every player discards, every selection is asked
/// before anything moves, in APNAP order; then the cards leave in ONE batch listed by player in
/// APNAP order; then each owner orders their own cards, in APNAP order.
#[test]
fn z3_discard_all_players_choose_first_then_one_batch() {
    // CR 101.4, CR 608.2e: the choices are made in APNAP order, then the action is processed
    // simultaneously. CR 701.9b, CR 404.3.
    for (active, order) in APNAP {
        let mut h = Host::three(active);
        for p in [P1, P2, P3] {
            for c in [Card::Land, Card::Instant, Card::Artifact] {
                h.add(ZoneKind::Hand, p, c);
            }
        }
        let hand = |p: PlayerId| h.contents(ZoneId::Hand(p));
        // One card each: only the three selections. Everyone discards their last card.
        let answers = order.map(|p| pick(&[hand(p)[2]]));
        let instr = discard(all_players(), 1, None);
        let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
        assert_eq!(asked(&r), order.map(|p| ('S', p)));
        for (q, p) in r.requests.iter().zip(order) {
            assert_eq!((q.min, q.max), (1, 1));
            assert_eq!(candidates(q), sorted(&hand(p)), "nobody has discarded yet");
        }
        let batch = only_batch(&r);
        assert_eq!(moved(&batch), order.map(|p| hand(p)[2]));
        assert!(
            zone_changes(&batch)
                .iter()
                .all(|z| z.2 == ZoneChangeCause::Discard)
        );
        // Bounds, rejection, and the same result answered in one go.
        let bad = pick(&[hand(order[1])[0]]);
        let (_, after) = protocol_check(h.clone(), ZONE, &ctx(P1), &instr, &answers, &bad);
        assert_eq!(after.hash(), r.hash);

        // Two cards each: three selections, then three orderings.
        let mut answers: Vec<_> = order
            .iter()
            .map(|p| pick(&[hand(*p)[0], hand(*p)[2]]))
            .collect();
        answers.extend(
            order
                .iter()
                .map(|p| graveyard_order(&[hand(*p)[2], hand(*p)[0]])),
        );
        let instr = discard(all_players(), 2, None);
        let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
        let mut want: Vec<_> = order.iter().map(|p| ('S', *p)).collect();
        want.extend(order.iter().map(|p| ('O', *p)));
        assert_eq!(asked(&r), want);
        assert_eq!(
            owners(&r, &only_batch(&r)),
            order.iter().flat_map(|p| [*p; 2]).collect::<Vec<_>>()
        );
        for (i, p) in order.iter().enumerate() {
            check_order(&r, 3 + i, *p, &[hand(*p)[2], hand(*p)[0]]);
        }
    }
}

/// REQ-DSL-010: players who must discard their whole hand are not asked, players without cards
/// discard nothing, and all of it is still one batch in APNAP order.
#[test]
fn z3_discard_all_players_uneven_hands_one_batch() {
    // CR 101.4, CR 701.9b.
    let mut h = Host::three(P2);
    let a = h.add(ZoneKind::Hand, P1, Card::Land);
    let b = h.add(ZoneKind::Hand, P2, Card::Land);
    let c = h.add(ZoneKind::Hand, P2, Card::Instant);
    let instr = discard(all_players(), 1, None);
    let r = run_with(h, ZONE, &ctx(P1), &instr, &[pick(&[c])]).ok();
    assert_eq!(asked(&r), vec![('S', P2)]);
    assert_eq!(moved(&only_batch(&r)), vec![c, a]);
    assert_eq!(r.after.contents(ZoneId::Hand(P2)), vec![b]);
}

/// REQ-DSL-010, REQ-CORE-001, REQ-CORE-006: a random discard by every player draws from the
/// state's PRNG player by player in APNAP order, exactly as the same discards one player at a
/// time, moves the cards in one batch, and is the same on a clone.
#[test]
fn z3_discard_all_players_random_uses_the_prng_in_apnap_order() {
    // CR 701.9b: a random discard. CR 101.4, CR 608.2f.
    let mut s = spec(you(), ChoiceKind::Objects);
    s.random = Some(true);
    for (active, order) in APNAP {
        for seed in 0..12 {
            let mut h = Host::with(3, active, seed);
            for (p, n) in [(P1, 5), (P2, 7), (P3, 9)] {
                for _ in 0..n {
                    h.add(ZoneKind::Hand, p, Card::Land);
                }
            }
            let together = discard(all_players(), 1, Some(s.clone()));
            let r = run(h.clone(), ZONE, &ctx(P1), &together).ok();
            assert_eq!(owners(&r, &only_batch(&r)), order);
            assert!(!r.after.random_calls.is_empty(), "random_below was used");
            let again = run(h.clone(), ZONE, &ctx(P1), &together).ok();
            assert_eq!(again.hash, r.hash, "deterministic on a clone");

            let mut one = h;
            let mut picked = Vec::new();
            for p in order {
                let c = bind(ctx(P1), "p", rp(&[p]));
                let single = discard(psel("p"), 1, Some(s.clone()));
                let r = run(one, ZONE, &c, &single).ok();
                picked.extend(moved(&only_batch(&r)));
                one = r.after;
            }
            assert_eq!(moved(&only_batch(&r)), picked, "seed {seed}");
            assert_eq!(r.after.random_calls, one.random_calls, "seed {seed}");
            assert_eq!(
                r.after.game.state_hash(),
                one.game.state_hash(),
                "the PRNG ends in the same state"
            );
        }
    }
}

// =============================================================================================
// Z4 MOVE
// =============================================================================================

/// REQ-DSL-010: MOVE emits one batch of ZoneChanges with the move request; cause Other, or
/// Exile for exile.
#[test]
fn z4_move_one_batch_with_request_and_cause() {
    // CR 400.7: an object that moves to another zone becomes a new object.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let b = h.add(ZoneKind::Battlefield, P1, Card::Artifact);
    let c = bind(ctx(P1), "o", ro(&[a, b]));
    let r = ordered_zone(h.clone(), &c, &mv(sel("o"), Zone::Graveyard), None, &[a, b]);
    let batches = r.emitted_events();
    assert_eq!(batches.len(), 1);
    let zc = zone_changes(&batches[0]);
    assert_eq!(
        zc.iter().map(|z| z.0).collect::<BTreeSet<_>>(),
        [a, b].into()
    );
    for (_, req, cause) in &zc {
        assert_eq!(req.to, ZoneKind::Graveyard);
        assert!(!req.face_down);
        assert_eq!(*cause, ZoneChangeCause::Other);
    }
    assert_eq!(r.after.contents(ZoneId::Graveyard(P1)).len(), 2);
    assert!(r.after.contents(ZoneId::Battlefield).is_empty());

    let r = run(h, ZONE, &c, &mv(sel("o"), Zone::Exile)).ok();
    for (_, req, cause) in zone_changes(&r.emitted_events().concat()) {
        assert_eq!(req.to, ZoneKind::Exile);
        assert_eq!(cause, ZoneChangeCause::Exile);
    }
    assert_eq!(r.after.contents(ZoneId::Exile).len(), 2);
}

/// REQ-DSL-010: a card controlled by one player but owned by another goes to its owner's hand.
#[test]
fn z4_move_to_hand_goes_to_owners_hand() {
    // CR 400.3: an object going to a hand other than its owner's goes to its owner's.
    let mut h = Host::new();
    let a = h.add_controlled(ZoneKind::Battlefield, P2, Some(P1), Card::Creature(1, 1));
    let c = bind(ctx(P1), "o", ro(&[a]));
    let r = run(h, ZONE, &c, &mv(sel("o"), Zone::Hand)).ok();
    assert_eq!(r.after.cards_in(ZoneId::Hand(P2)), vec![card(&r.before, a)]);
    assert!(r.after.contents(ZoneId::Hand(P1)).is_empty());
}

/// REQ-DSL-010: `underControlOf` sets the controller in the move request.
#[test]
fn z4_move_to_battlefield_under_control_of() {
    // CR 610.3c: an object returned to the battlefield returns under its owner's control
    // unless otherwise specified.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Graveyard, P2, Card::Creature(3, 3));
    let c = bind(ctx(P1), "o", ro(&[a]));
    let mut instr = mv(sel("o"), Zone::Battlefield);
    if let Instruction::Move {
        under_control_of, ..
    } = &mut instr
    {
        *under_control_of = Some(you());
    }
    let r = run(h.clone(), ZONE, &c, &instr).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 1);
    assert_eq!(zc[0].1.controller, Some(P1));
    let now = r.after.now(a).expect("on the battlefield");
    assert_eq!(r.after.zones.object(now).expect("rec").controller, P1);
    assert_eq!(r.after.zones.object(now).expect("rec").owner, P2);

    // Unspecified: the owner controls it.
    let r = run(h, ZONE, &c, &mv(sel("o"), Zone::Battlefield)).ok();
    let now = r.after.now(a).expect("on the battlefield");
    assert_eq!(r.after.zones.object(now).expect("rec").controller, P2);
}

/// REQ-DSL-010: `position` and `faceDown` are passed in the move request.
#[test]
fn z4_move_to_library_bottom_and_face_down() {
    // CR 401.4 (position in a library); CR 400.7.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Land]);
    let a = h.add(ZoneKind::Hand, P1, Card::Instant);
    let c = bind(ctx(P1), "o", ro(&[a]));
    let mut instr = mv(sel("o"), Zone::Library);
    if let Instruction::Move { position, .. } = &mut instr {
        *position = Some(DslPosition::Bottom);
    }
    let r = run(h.clone(), ZONE, &c, &instr).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc[0].1.position, Position::Bottom);
    let mut expected = cards(&r.before, &lib);
    expected.push(card(&r.before, a));
    assert_eq!(r.after.cards_in(ZoneId::Library(P1)), expected);

    let b = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let c = bind(ctx(P1), "o", ro(&[b]));
    let mut instr = mv(sel("o"), Zone::Exile);
    if let Instruction::Move { face_down, .. } = &mut instr {
        *face_down = Some(true);
    }
    let r = run(h, ZONE, &c, &instr).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert!(zc[0].1.face_down);
    let now = r.after.now(b).expect("exiled");
    assert!(r.after.zones.object(now).expect("rec").face_down);
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the moved objects' zone change applies.
#[test]
fn z4_move_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    h.register(fx(
        1,
        EventMatcher {
            to: Some(ZoneKind::Graveyard),
            ..m(BusEventKind::ZoneChange)
        },
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let c = bind(ctx(P1), "o", ro(&[a]));
    let r = run(h, ZONE, &c, &mv(sel("o"), Zone::Graveyard)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(a), Some(ZoneId::Exile));
}

/// REQ-DSL-010: a selector naming a gone object ignores it; the others still move.
#[test]
fn z4_move_gone_object_is_ignored_rest_moves() {
    // CR 101.3: any part of an instruction that's impossible to perform is ignored.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(2, 2));
    let gone = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let _ = h.setup_move(gone, ZoneKind::Graveyard);
    let c = bind(ctx(P1), "o", ro(&[gone, a]));
    let r = run(h, ZONE, &c, &mv(sel("o"), Zone::Exile)).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.iter().map(|z| z.0).collect::<Vec<_>>(), vec![a]);
    assert_eq!(r.after.zone_of_card(a), Some(ZoneId::Exile));
    assert_eq!(r.after.zone_of_card(gone), Some(ZoneId::Graveyard(P1)));
}

/// REQ-DSL-010: MOVE with `transformed: true` is unsupported: the error and no change.
#[test]
fn z4_move_transformed_is_unsupported_and_changes_nothing() {
    // CR 101.3 does not cover it: the brief requires the `unsupported by effects:` error.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
    let c = bind(ctx(P1), "o", ro(&[a]));
    let mut instr = mv(sel("o"), Zone::Battlefield);
    if let Instruction::Move { transformed, .. } = &mut instr {
        *transformed = Some(true);
    }
    let r = run(h, ZONE, &c, &instr);
    assert!(
        r.procedure_error().starts_with("unsupported by effects:"),
        "{}",
        r.procedure_error()
    );
    r.assert_world_unchanged();
    assert!(r.executed_events().is_empty());
}

/// REQ-DSL-011: MOVE with a spec through `ChoiceSession`: chooser, bounds, rejection,
/// resume equals replay.
#[test]
fn z4_move_with_spec_choice_protocol() {
    // CR 101.3; CR 400.7.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Graveyard, P1, Card::Creature(1, 1));
    let b = h.add(ZoneKind::Graveyard, P1, Card::Creature(2, 2));
    let x = h.add(ZoneKind::Graveyard, P1, Card::Land);
    let mut s = spec(psel("ch"), ChoiceKind::Objects);
    s.min = Some(lit(1));
    s.max = Some(lit(1));
    let c = bind(bind(ctx(P1), "o", ro(&[a, b])), "ch", rp(&[P2]));
    let mut instr = mv(sel("o"), Zone::Exile);
    if let Instruction::Move { choice, .. } = &mut instr {
        *choice = Some(s);
    }
    let (q, after) = protocol_check(h, ZONE, &c, &instr, &[pick(&[b])], &pick(&[a, b]));
    assert_eq!(q.chooser, P2);
    assert_eq!((q.min, q.max), (1, 1));
    assert_eq!(candidates(&q), vec![a, b]);
    assert_eq!(after.zone_of_card(b), Some(ZoneId::Exile));
    assert_eq!(after.zone_of_card(a), Some(ZoneId::Graveyard(P1)));
    assert_eq!(after.zone_of_card(x), Some(ZoneId::Graveyard(P1)));
}

// =============================================================================================
// Z5 SEARCH_LIBRARY
// =============================================================================================

/// REQ-DSL-010, REQ-DSL-011, REQ-CORE-004: the searcher chooses 0..=min(count, matches) of the
/// matching cards; found cards go to the destination; the searcher (only) knows the library;
/// the found card is not revealed; nothing is shuffled.
#[test]
fn z5_search_finds_up_to_count_and_only_searcher_learns() {
    // CR 701.23a: look at all cards in the zone. CR 701.23b: not required to find cards with a
    // stated quality. CR 701.23e: found cards are not revealed unless instructed.
    let mut h = Host::new();
    let lib = h.library(
        P1,
        &[
            Card::Land,
            Card::Creature(1, 1),
            Card::Creature(2, 2),
            Card::Land,
        ],
    );
    for o in &lib {
        assert!(h.known_to(*o).is_empty());
    }
    let r = run_with(
        h,
        ZONE,
        &ctx(P1),
        &search(1, Zone::Hand, None),
        &[pick(&[lib[2]])],
    )
    .ok();
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (0, 1));
    assert_eq!(candidates(q), sorted(&[lib[1], lib[2]]));
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 1);
    assert_eq!(zc[0].0, lib[2]);
    assert_eq!(zc[0].1.to, ZoneKind::Hand);
    // Found card in hand; the rest of the library in the same order; no shuffle.
    assert_eq!(
        r.after.cards_in(ZoneId::Hand(P1)),
        vec![card(&r.before, lib[2])]
    );
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &[lib[0], lib[1], lib[3]])
    );
    assert!(r.calls().iter().all(|c| !matches!(c, HostCall::Shuffle(_))));
    // Knowledge: the searcher knows every card of the library; nobody else was added.
    for o in r.after.contents(ZoneId::Library(P1)) {
        assert_eq!(r.after.known_to(o), [P1].into());
        assert!(!r.after.can_identify(P2, o));
    }
    let found = r.after.now(lib[2]).expect("in hand");
    assert!(!r.after.known_to(found).contains(&P2));
    assert!(!r.after.can_identify(P2, found), "found card not revealed");
}

/// REQ-DSL-010, REQ-DSL-011: finding 0 is allowed (nothing moves), finding up to the count
/// moves them all.
#[test]
fn z5_search_find_zero_or_up_to_count() {
    // CR 701.23b.
    let mut h = Host::new();
    let lib = h.library(
        P1,
        &[Card::Creature(1, 1), Card::Land, Card::Creature(2, 2)],
    );
    let r = run_with(
        h.clone(),
        ZONE,
        &ctx(P1),
        &search(2, Zone::Hand, None),
        &[pick(&[])],
    )
    .ok();
    assert_eq!((r.requests[0].min, r.requests[0].max), (0, 2));
    assert!(zone_changes(&r.executed_events()).is_empty());
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &lib)
    );

    let selected = [lib[0], lib[2]];
    let r = ordered_zone(
        h.clone(),
        &ctx(P1),
        &search(2, Zone::Graveyard, None),
        Some(pick(&selected)),
        &selected,
    );
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (0, 2));
    assert_eq!(sorted(&candidates(q)), sorted(&selected));
    assert_eq!(r.after.contents(ZoneId::Graveyard(P1)).len(), 2);
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        vec![card(&r.before, lib[1])]
    );

    // Count above the matches: max is the number of matches.
    let q = first_request(h, ZONE, &ctx(P1), &search(5, Zone::Hand, None));
    assert_eq!((q.min, q.max), (0, 2));
}

/// REQ-DSL-010: no matching card: no question and no event.
#[test]
fn z5_search_no_match_no_question_no_event() {
    // CR 701.23b, CR 101.3.
    let mut h = Host::new();
    h.library(P1, &[Card::Land, Card::Land]);
    let r = run(h, ZONE, &ctx(P1), &search(1, Zone::Hand, None)).ok();
    assert!(r.executed_events().is_empty());
    assert!(r.emitted_events().iter().all(Vec::is_empty));
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the found card's move applies.
#[test]
fn z5_search_move_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Creature(1, 1)]);
    h.register(fx(
        1,
        EventMatcher {
            to: Some(ZoneKind::Hand),
            ..m(BusEventKind::ZoneChange)
        },
        Action::Modify(Modification::SetDestination(ZoneKind::Exile)),
    ));
    let r = run_with(
        h,
        ZONE,
        &ctx(P1),
        &search(1, Zone::Hand, None),
        &[pick(&[lib[0]])],
    )
    .ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(lib[0]), Some(ZoneId::Exile));
}

/// REQ-DSL-010: search count 0 or less finds nothing.
#[test]
fn z5_search_zero_and_negative_find_nothing() {
    // CR 101.3.
    let mut h = Host::new();
    h.library(P1, &[Card::Creature(1, 1)]);
    for n in [0, -1, i64::MIN] {
        let r = run_defaults(h.clone(), ZONE, &ctx(P1), &search(n, Zone::Hand, None)).ok();
        assert!(zone_changes(&r.executed_events()).is_empty());
        assert_eq!(r.after.contents(ZoneId::Library(P1)).len(), 1);
    }
}

/// REQ-DSL-011: SEARCH_LIBRARY through `ChoiceSession`.
#[test]
fn z5_search_choice_protocol() {
    // CR 701.23b.
    let mut h = Host::new();
    let lib = h.library(
        P1,
        &[Card::Creature(1, 1), Card::Creature(2, 2), Card::Land],
    );
    let (q, after) = protocol_check(
        h,
        ZONE,
        &ctx(P1),
        &search(1, Zone::Hand, None),
        &[pick(&[lib[1]])],
        &pick(&[lib[0], lib[1]]),
    );
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (0, 1));
    assert_eq!(after.zone_of_card(lib[1]), Some(ZoneId::Hand(P1)));
}

/// REQ-DSL-010, REQ-CORE-001: when every player searches, each looks at their own library, all
/// decide first in APNAP order, and the found cards move in ONE batch in APNAP order.
#[test]
fn z5_search_all_players_choose_first_then_one_batch() {
    // CR 701.23i: the players look at the same time, then decide in APNAP order. CR 101.4.
    for (active, order) in APNAP {
        let mut h = Host::three(active);
        for p in [P1, P2, P3] {
            h.library(p, &[Card::Creature(1, 1), Card::Land, Card::Creature(2, 2)]);
        }
        let lib = |p: PlayerId| h.contents(ZoneId::Library(p));
        let instr = search_all(1, Zone::Hand, None);
        let answers = order.map(|p| pick(&[lib(p)[2]]));
        let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
        assert_eq!(asked(&r), order.map(|p| ('S', p)));
        for (q, p) in r.requests.iter().zip(order) {
            assert_eq!((q.min, q.max), (0, 1));
            assert_eq!(candidates(q), sorted(&[lib(p)[0], lib(p)[2]]));
        }
        assert_eq!(moved(&only_batch(&r)), order.map(|p| lib(p)[2]));
        for p in order {
            assert_eq!(
                r.after.cards_in(ZoneId::Hand(p)),
                vec![card(&r.before, lib(p)[2])]
            );
            for o in r.after.contents(ZoneId::Library(p)) {
                assert_eq!(r.after.known_to(o), [p].into(), "only the searcher knows");
            }
        }
        let bad = pick(&[lib(order[1])[0]]);
        let (_, after) = protocol_check(h.clone(), ZONE, &ctx(P1), &instr, &answers, &bad);
        assert_eq!(after.hash(), r.hash);

        // The second player finds nothing: the others still move together.
        let mut answers = answers;
        answers[1] = pick(&[]);
        let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
        assert_eq!(
            moved(&only_batch(&r)),
            vec![lib(order[0])[2], lib(order[2])[2]]
        );
    }
}

/// REQ-DSL-010, REQ-ZONE-001: several players each putting two searched cards into a graveyard
/// order them after every search, in APNAP order.
#[test]
fn z5_search_all_players_to_graveyard_orders_in_apnap_order() {
    // CR 404.3, CR 101.4, CR 701.23i.
    let order = [P3, P1, P2];
    let mut h = Host::three(P3);
    for p in [P1, P2, P3] {
        h.library(p, &[Card::Creature(1, 1), Card::Land, Card::Creature(2, 2)]);
    }
    let two = |p: PlayerId| {
        let l = h.contents(ZoneId::Library(p));
        [l[0], l[2]]
    };
    let mut answers: Vec<_> = order.iter().map(|p| pick(&two(*p))).collect();
    answers.extend(order.iter().map(|p| graveyard_order(&two(*p))));
    let instr = search_all(2, Zone::Graveyard, None);
    let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
    assert_eq!(
        asked(&r),
        [
            ('S', P3),
            ('S', P1),
            ('S', P2),
            ('O', P3),
            ('O', P1),
            ('O', P2)
        ]
    );
    assert_eq!(only_batch(&r).len(), 6);
    for (i, p) in order.iter().enumerate() {
        check_order(&r, 3 + i, *p, &two(*p));
    }
}

/// REQ-DSL-010, REQ-ZONE-001: several players each putting two searched cards on top (or on the
/// bottom) of their library arrange them after every search, in APNAP order.
#[test]
fn z5_search_all_players_to_library_orders_in_apnap_order() {
    // CR 401.4: the owner may arrange the cards in any order. CR 101.4, CR 701.23i.
    for (active, order) in APNAP {
        for bottom in [false, true] {
            let mut h = Host::three(active);
            for p in [P1, P2, P3] {
                h.library(p, &[Card::Land, Card::Creature(1, 1), Card::Creature(2, 2)]);
            }
            let lib = |p: PlayerId| h.contents(ZoneId::Library(p));
            let position = if bottom {
                DslPosition::Bottom
            } else {
                DslPosition::Top
            };
            // Each player arranges the lower creature first.
            let preferred: Vec<ObjectId> = order
                .iter()
                .flat_map(|p| [lib(*p)[2], lib(*p)[1]])
                .collect();
            let r = drive(
                h.clone(),
                ZONE,
                &ctx(P1),
                &search_all(2, Zone::Library, Some(position)),
                |_, q| match &q.payload {
                    ChoicePayload::SelectObjectsFromZone { .. } => pick(&candidates(q)),
                    _ => order_answer(q, &preferred),
                },
            )
            .ok();
            let mut want: Vec<_> = order.iter().map(|p| ('S', *p)).collect();
            want.extend(order.iter().map(|p| ('O', *p)));
            assert_eq!(asked(&r), want, "active {active:?} bottom {bottom}");
            assert_eq!(only_batch(&r).len(), 6);
            for (q, p) in r.requests[3..].iter().zip(order) {
                assert_eq!(q.reason.cr, "CR 401.4");
                assert_eq!(order_cards(q), sorted(&lib(p)[1..]));
                let l = lib(p);
                let want = if bottom {
                    [l[0], l[2], l[1]]
                } else {
                    [l[2], l[1], l[0]]
                };
                assert_eq!(
                    r.after.cards_in(ZoneId::Library(p)),
                    cards(&r.before, &want)
                );
            }
        }
    }
}

/// REQ-DSL-010, REQ-EVENT-001, REQ-CORE-001: for 200 seeded random three-player boards, an
/// each-player MILL, DISCARD (chosen or random) or SEARCH emits at most one batch, listed by
/// player in APNAP order, asks every selection before every ordering, and leaves every zone and
/// the PRNG as the same instruction applied to one player after another does.
#[test]
fn zone_property_all_players_batch_equals_one_player_after_another() {
    // CR 101.4, CR 608.2e, CR 608.2f, CR 701.23i, CR 404.3.
    let kinds = [Card::Land, Card::Instant, Card::Creature(1, 1)];
    for seed in 0..200_u64 {
        let mut rng = Lcg::new(seed ^ 0x0381);
        let (active, order) = rng.pick(&APNAP);
        let mut h = Host::with(3, active, seed);
        for p in [P1, P2, P3] {
            for _ in 0..rng.below(5) {
                h.add(ZoneKind::Library, p, rng.pick(&kinds));
            }
            for _ in 0..rng.below(5) {
                h.add(ZoneKind::Hand, p, rng.pick(&kinds));
            }
        }
        let n = rng.range(0, 4);
        let which = rng.below(4);
        let to = rng.pick(&[Zone::Hand, Zone::Graveyard, Zone::Library, Zone::Exile]);
        let instr = |player: PlayerSelectorAST| match which {
            0 => mill(player, n),
            1 => discard(player, n, None),
            2 => {
                let mut s = spec(you(), ChoiceKind::Objects);
                s.random = Some(true);
                discard(player, n, Some(s))
            }
            _ => Instruction::SearchLibrary {
                attached_to: None,
                entry_counters: None,
                face_down: None,
                link_id: None,
                different_names: None,
                shares: None,
                max_total_mana_value: None,
                one_of_each: None,
                named_as_each: None,
                aura_for: None,
                remainder_zone: None,
                split_chooser: None,
                split_count: None,
                remainder_tapped: None,
                shuffle_first: None,
                include_graveyard: None,
                include_hand: None,
                under_control_of: None,
                tapped: None,
                reveal: None,
                player,
                selector: creatures_in_library(),
                count: lit(n),
                to_zone: to,
                position: None,
                choice: None,
            },
        };
        // Selections take the first offered cards up to the maximum; orderings the default.
        let answer = |_: usize, q: &PendingChoiceRequest| match &q.payload {
            ChoicePayload::SelectObjectsFromZone { .. } => pick(&candidates(q)[..q.max as usize]),
            _ => q.default_on_timeout.clone(),
        };
        let r = drive(h.clone(), ZONE, &ctx(P1), &instr(all_players()), answer).ok();
        let batches: Vec<_> = r
            .emitted_events()
            .into_iter()
            .filter(|b| !b.is_empty())
            .collect();
        assert!(batches.len() <= 1, "seed {seed}: {batches:?}");
        let rank = |p: &PlayerId| order.iter().position(|o| o == p).expect("a player");
        let moved_by: Vec<usize> = owners(&r, &batches.concat()).iter().map(rank).collect();
        assert!(moved_by.is_sorted(), "seed {seed}: {moved_by:?}");
        // ('S', _) before ('O', _), each group in APNAP order.
        let keys: Vec<_> = asked(&r)
            .iter()
            .map(|(k, p)| (*k == 'O', rank(p)))
            .collect();
        assert!(keys.is_sorted(), "seed {seed}: {keys:?}");

        let mut one = h;
        for p in order {
            let c = bind(ctx(P1), "p", rp(&[p]));
            one = drive(one, ZONE, &c, &instr(psel("p")), answer).ok().after;
        }
        for p in [P1, P2, P3] {
            for z in [ZoneId::Library(p), ZoneId::Hand(p), ZoneId::Graveyard(p)] {
                assert_eq!(r.after.cards_in(z), one.cards_in(z), "seed {seed}: {z:?}");
            }
        }
        assert_eq!(
            r.after.cards_in(ZoneId::Exile),
            one.cards_in(ZoneId::Exile),
            "seed {seed}"
        );
        assert_eq!(r.after.random_calls, one.random_calls, "seed {seed}");
        assert_eq!(
            r.after.game.state_hash(),
            one.game.state_hash(),
            "seed {seed}"
        );
        r.after.assert_zones_consistent();
    }
}

// =============================================================================================
// Z6 SHUFFLE
// =============================================================================================

/// REQ-DSL-010: SHUFFLE calls the host once per player in APNAP order, including 0- and
/// 1-card libraries, and emits no game event.
#[test]
fn z6_shuffle_calls_host_per_player_apnap_even_tiny_libraries() {
    // CR 701.24a: randomize the cards. CR 701.24e: a library of zero or one cards is still
    // shuffled (shuffle triggers still trigger).
    let mut h = Host::three(P2);
    h.library(P1, &[Card::Land, Card::Land, Card::Land]);
    h.library(P3, &[Card::Land]);
    let instr = Instruction::Shuffle {
        player: all_players(),
    };
    let r = run(h, ZONE, &ctx(P1), &instr).ok();
    assert_eq!(
        r.calls(),
        vec![
            HostCall::Shuffle(P2),
            HostCall::Shuffle(P3),
            HostCall::Shuffle(P1)
        ]
    );
    assert!(r.emitted_events().iter().all(Vec::is_empty));
    assert!(r.executed_events().is_empty());
}

// =============================================================================================
// Z7 REVEAL and Z8 LOOK_AT (REQ-CORE-004)
// =============================================================================================

/// REQ-DSL-010, REQ-CORE-004: REVEAL with `to` absent adds every player to `known_to`; the
/// card does not move.
#[test]
fn z7_reveal_to_all_players() {
    // CR 701.20a: show the card to all players. CR 701.20b: it doesn't leave its zone.
    let mut h = Host::three(P1);
    let a = h.add(ZoneKind::Hand, P1, Card::Instant);
    let b = h.add(ZoneKind::Hand, P1, Card::Land);
    let c = bind(ctx(P1), "o", ro(&[a]));
    let instr = Instruction::Reveal {
        objects: sel("o"),
        to: None,
        choice: None,
    };
    let r = run(h, ZONE, &c, &instr).ok();
    assert_eq!(r.after.known_to(a), [P1, P2, P3].into());
    assert!(r.after.can_identify(P3, a));
    assert!(!r.after.can_identify(P2, b), "the other card stays hidden");
    assert_eq!(
        r.after.zones.object(a).expect("still there").zone,
        ZoneId::Hand(P1)
    );
    assert!(zone_changes(&r.emitted_events().concat()).is_empty());
}

/// REQ-DSL-010, REQ-CORE-004: REVEAL `to` a player adds only that player.
#[test]
fn z7_reveal_to_listed_players_only() {
    // CR 701.20a, CR 701.20e.
    let mut h = Host::three(P1);
    let a = h.add(ZoneKind::Hand, P1, Card::Instant);
    let c = bind(bind(ctx(P1), "o", ro(&[a])), "ps", rp(&[P2]));
    let instr = Instruction::Reveal {
        objects: sel("o"),
        to: Some(psel("ps")),
        choice: None,
    };
    let r = run(h, ZONE, &c, &instr).ok();
    assert_eq!(r.after.known_to(a), [P2].into());
    assert!(r.after.can_identify(P2, a));
    assert!(
        !r.after.can_identify(P3, a),
        "an unnamed observer can't identify it"
    );
    assert!(zone_changes(&r.emitted_events().concat()).is_empty());
}

/// REQ-DSL-011, REQ-CORE-004: REVEAL with a spec through `ChoiceSession`: the chooser picks
/// which card is revealed.
#[test]
fn z7_reveal_with_spec_choice_protocol() {
    // CR 701.20a.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Hand, P1, Card::Instant);
    let b = h.add(ZoneKind::Hand, P1, Card::Land);
    let mut s = spec(you(), ChoiceKind::Objects);
    s.min = Some(lit(1));
    s.max = Some(lit(1));
    let c = bind(ctx(P1), "o", ro(&[a, b]));
    let instr = Instruction::Reveal {
        objects: sel("o"),
        to: None,
        choice: Some(s),
    };
    let (q, after) = protocol_check(h, ZONE, &c, &instr, &[pick(&[b])], &pick(&[]));
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (1, 1));
    assert_eq!(candidates(&q), vec![a, b]);
    assert!(after.can_identify(P2, b));
    assert!(!after.can_identify(P2, a));
}

/// REQ-DSL-010, REQ-CORE-004: LOOK_AT adds only the named player; others unchanged.
#[test]
fn z8_look_at_only_named_player_learns() {
    // CR 701.20e: looking at a card shows it only to the specified player.
    let mut h = Host::three(P1);
    let lib = h.library(P1, &[Card::Creature(1, 1), Card::Land]);
    let c = bind(bind(ctx(P1), "o", ro(&[lib[0]])), "ps", rp(&[P2]));
    let instr = Instruction::LookAt {
        objects: sel("o"),
        player: psel("ps"),
    };
    let r = run(h, ZONE, &c, &instr).ok();
    assert_eq!(r.after.known_to(lib[0]), [P2].into());
    assert!(r.after.known_to(lib[1]).is_empty());
    assert!(r.after.can_identify(P2, lib[0]));
    assert!(!r.after.can_identify(P1, lib[0]));
    assert!(!r.after.can_identify(P3, lib[0]));
    assert!(r.executed_events().is_empty());
    assert_eq!(r.after.contents(ZoneId::Library(P1)), lib);
}

// =============================================================================================
// Z9 PUT_ON_TOP_OR_BOTTOM
// =============================================================================================

fn top_or_bottom(var: &str) -> Instruction {
    Instruction::PutOnTopOrBottom {
        objects: sel(var),
        player: you(),
        choice: None,
    }
}

/// Answers OBJECTS with `bottom` and ORDER with the request's cards in `preferred` order.
fn tob_answers(
    bottom: Vec<ObjectId>,
    preferred: Vec<ObjectId>,
) -> impl FnMut(usize, &PendingChoiceRequest) -> ChoiceResponse {
    move |_, req| match &req.payload {
        ChoicePayload::SelectObjectsFromZone { .. } => pick(&bottom),
        ChoicePayload::OrderCards { .. } => order_answer(req, &preferred),
        other => panic!("unexpected request {other:?}"),
    }
}

/// REQ-DSL-010, REQ-DSL-011: the player chooses which cards go to the bottom (0..=n); each
/// group of two or more is ordered by its owner; one batch into the library; the final order
/// follows the answers (each group's answer listed top first).
#[test]
fn z9_put_on_top_or_bottom_final_order_after_each_answer() {
    // CR 401.4: the owner of cards put in a specific position at the same time may arrange
    // them in any order.
    let mut h = Host::new();
    let lib = h.library(
        P1,
        &[
            Card::Land,
            Card::Instant,
            Card::Artifact,
            Card::Creature(1, 1),
        ],
    );
    let (a, b, c, d) = (lib[0], lib[1], lib[2], lib[3]);
    let cx = bind(ctx(P1), "o", ro(&[a, b, c]));

    // b to the bottom; a and c on top, ordered c then a.
    let r = drive(
        h.clone(),
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![b], vec![c, a]),
    )
    .ok();
    let q = &r.requests[0];
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (0, 3));
    assert_eq!(candidates(q), sorted(&[a, b, c]));
    assert_eq!(r.requests.len(), 2, "one ORDER for the two-card top group");
    assert_eq!(r.requests[1].chooser, P1, "the owner orders");
    assert_eq!(order_cards(&r.requests[1]), sorted(&[a, c]));
    assert_eq!(r.emitted().len(), 1, "one batch");
    let zc = zone_changes(&r.emitted_events()[0]);
    assert_eq!(zc.len(), 3);
    for (o, req, _) in &zc {
        assert_eq!(req.to, ZoneKind::Library);
        let want = if *o == b {
            Position::Bottom
        } else {
            Position::Top
        };
        assert_eq!(req.position, want, "position of {o:?}");
    }
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &[c, a, d, b])
    );

    // a and c to the bottom, ordered c then a; b alone on top.
    let r = drive(
        h.clone(),
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![a, c], vec![c, a]),
    )
    .ok();
    assert_eq!(r.requests.len(), 2);
    assert_eq!(order_cards(&r.requests[1]), sorted(&[a, c]));
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &[b, d, c, a])
    );

    // Nothing to the bottom; all three on top ordered b, c, a.
    let r = drive(
        h,
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![], vec![b, c, a]),
    )
    .ok();
    assert_eq!(r.requests.len(), 2);
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P1)),
        cards(&r.before, &[b, c, a, d])
    );
}

/// REQ-DSL-010: cards owned by another player are ordered by their owner and go into the
/// owner's library.
#[test]
fn z9_put_on_top_or_bottom_owner_orders_own_cards() {
    // CR 401.4; CR 400.3.
    let mut h = Host::new();
    let lib = h.library(P2, &[Card::Land, Card::Instant, Card::Artifact]);
    let cx = bind(ctx(P1), "o", ro(&[lib[0], lib[1]]));
    let r = drive(
        h,
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![], vec![lib[1], lib[0]]),
    )
    .ok();
    assert_eq!(
        r.requests[0].chooser, P1,
        "the player decides top or bottom"
    );
    assert_eq!(r.requests[1].chooser, P2, "the owner orders the group");
    assert_eq!(
        r.after.cards_in(ZoneId::Library(P2)),
        cards(&r.before, &[lib[1], lib[0], lib[2]])
    );
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the reposition zone change applies.
#[test]
fn z9_put_on_top_or_bottom_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant]);
    h.register(fx(
        1,
        EventMatcher {
            affected_object: Some(lib[0]),
            ..m(BusEventKind::ZoneChange)
        },
        Action::Modify(Modification::SetDestination(ZoneKind::Graveyard)),
    ));
    let cx = bind(ctx(P1), "o", ro(&[lib[0]]));
    let r = drive(
        h,
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![lib[0]], vec![]),
    )
    .ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    assert_eq!(r.after.zone_of_card(lib[0]), Some(ZoneId::Graveyard(P1)));
}

/// REQ-DSL-011: PUT_ON_TOP_OR_BOTTOM through `ChoiceSession`: bounds, rejection of a
/// non-candidate, resume equals replay and equals an uninterrupted run with the same answers.
#[test]
fn z9_put_on_top_or_bottom_choice_protocol() {
    // CR 401.4.
    let mut h = Host::new();
    let lib = h.library(P1, &[Card::Land, Card::Instant, Card::Artifact]);
    let other = h.add(ZoneKind::Hand, P1, Card::Land);
    let cx = bind(ctx(P1), "o", ro(&[lib[0], lib[1]]));
    let reference = drive(
        h.clone(),
        ZONE,
        &cx,
        &top_or_bottom("o"),
        tob_answers(vec![lib[0], lib[1]], vec![lib[1], lib[0]]),
    )
    .ok();
    let (q, after) = protocol_check(
        h,
        ZONE,
        &cx,
        &top_or_bottom("o"),
        &reference.answers,
        &pick(&[other]),
    );
    assert_eq!(q.chooser, P1);
    assert_eq!((q.min, q.max), (0, 2));
    assert_eq!(after.hash(), reference.hash);
}

// =============================================================================================
// Z10 EXILE_UNTIL
// =============================================================================================

fn exile_until(var: &str, duration: DurationAST, face_down: Option<bool>) -> Instruction {
    Instruction::ExileUntil {
        host: None,
        objects: sel(var),
        duration,
        face_down,
    }
}

fn scheduled(r: &Run) -> Vec<HostCall> {
    let mut got: Vec<HostCall> = r
        .calls()
        .into_iter()
        .filter(|c| matches!(c, HostCall::ScheduleReturn { .. }))
        .collect();
    got.sort_by_key(|c| format!("{c:?}"));
    got
}

/// REQ-DSL-010: EXILE_UNTIL exiles (cause Exile) and schedules one return per moved object
/// with its new id, owner, the zone it left, the source and the duration.
#[test]
fn z10_exile_until_exiles_and_schedules_return() {
    // CR 610.3: an object exiled until an event returns when it occurs. CR 400.7: the exiled
    // object is a new object.
    let mut h = Host::new();
    let src = h.add(ZoneKind::Battlefield, P1, Card::Artifact);
    let a = h.add(ZoneKind::Battlefield, P2, Card::Creature(2, 2));
    let g = h.add(ZoneKind::Graveyard, P2, Card::Instant);
    let cx = bind(ctx_src(P1, src), "o", ro(&[a, g]));
    let dur = DurationAST::WhileSourceOnBattlefield;
    let r = run(h, ZONE, &cx, &exile_until("o", dur.clone(), None)).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert_eq!(zc.len(), 2);
    for (_, req, cause) in &zc {
        assert_eq!(req.to, ZoneKind::Exile);
        assert!(!req.face_down);
        assert_eq!(*cause, ZoneChangeCause::Exile);
    }
    let a_new = r.after.now(a).expect("exiled");
    let g_new = r.after.now(g).expect("exiled");
    assert_ne!(a_new, a);
    assert_ne!(g_new, g);
    let mut want = vec![
        HostCall::ScheduleReturn {
            object: a_new,
            owner: P2,
            return_to: ZoneKind::Battlefield,
            source: Some(src),
            face_down: false,
            duration: dur.clone(),
        },
        HostCall::ScheduleReturn {
            object: g_new,
            owner: P2,
            return_to: ZoneKind::Graveyard,
            source: Some(src),
            face_down: false,
            duration: dur,
        },
    ];
    want.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(scheduled(&r), want);
}

/// REQ-DSL-010: `faceDown: true` exiles face down and passes the flag to the return.
#[test]
fn z10_exile_until_face_down() {
    // CR 406.3: a card exiled face down.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    let cx = bind(ctx(P1), "o", ro(&[a]));
    let r = run(h, ZONE, &cx, &exile_until("o", eot(), Some(true))).ok();
    let zc = zone_changes(&r.emitted_events().concat());
    assert!(zc[0].1.face_down);
    let now = r.after.now(a).expect("exiled");
    assert!(r.after.zones.object(now).expect("rec").face_down);
    assert_eq!(
        scheduled(&r),
        vec![HostCall::ScheduleReturn {
            object: now,
            owner: P1,
            return_to: ZoneKind::Battlefield,
            source: None,
            face_down: true,
            duration: eot(),
        }]
    );
}

/// REQ-DSL-010: when the duration has already ended nothing moves and nothing is scheduled.
#[test]
fn z10_exile_until_duration_already_ended_does_nothing() {
    // CR 610.3a: if the specified event has already occurred, the object doesn't move.
    let mut h = Host::new();
    let src = h.add(ZoneKind::Battlefield, P1, Card::Artifact);
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    h.duration_ended = true;
    let cx = bind(ctx_src(P1, src), "o", ro(&[a]));
    let r = run(
        h,
        ZONE,
        &cx,
        &exile_until("o", DurationAST::WhileSourceOnBattlefield, None),
    )
    .ok();
    assert!(r.executed_events().is_empty());
    assert!(scheduled(&r).is_empty());
    r.assert_world_unchanged();
}

/// REQ-DSL-010, REQ-EVENT-001: a replacement of the exile zone change applies, and the
/// return is scheduled with the id of the object in exile.
#[test]
fn z10_exile_until_replacement_applies() {
    // CR 614.6.
    let mut h = Host::new();
    let a = h.add(ZoneKind::Battlefield, P1, Card::Creature(1, 1));
    h.register(fx(
        1,
        m_cause(ZoneChangeCause::Exile),
        Action::Modify(Modification::SetFaceDown(true)),
    ));
    let cx = bind(ctx(P1), "o", ro(&[a]));
    let r = run(h, ZONE, &cx, &exile_until("o", eot(), None)).ok();
    assert_eq!(r.applications(), vec![eid(1)]);
    let now = r.after.now(a).expect("exiled");
    assert!(r.after.zones.object(now).expect("rec").face_down);
    assert!(
        scheduled(&r)
            .iter()
            .any(|c| matches!(c, HostCall::ScheduleReturn { object, .. } if *object == now))
    );
}

// =============================================================================================
// Z11 PLAY_PERMISSION_GRANT
// =============================================================================================

/// REQ-DSL-010: one grant per (object, who) pair with the duration, `alsoAs`, the granting
/// controller and the source; no event; nothing moves.
#[test]
fn z11_play_permission_grant_one_call_per_pair() {
    // CR 601.3: a player can cast a spell only if a rule or effect allows it. CR 611.2a: the
    // effect lasts as long as stated. CR 609.4: "as though" applies only to the stated effect.
    let mut h = Host::new();
    let src = h.add(ZoneKind::Battlefield, P1, Card::Artifact);
    let e1 = h.add(ZoneKind::Exile, P2, Card::Instant);
    let e2 = h.add(ZoneKind::Exile, P1, Card::Land);
    let cx = bind(ctx_src(P1, src), "o", ro(&[e1, e2]));
    let instr = Instruction::PlayPermissionGrant {
        until_next_grant: None,
        enters_tapped: None,
        only_if: None,
        limit: None,
        exile_on_graveyard: None,
        objects: sel("o"),
        duration: eot(),
        who: all_players(),
        also_as: Some("test.also_as".to_string()),
    };
    let r = run(h, ZONE, &cx, &instr).ok();
    let mut got = r.calls();
    got.sort_by_key(|c| format!("{c:?}"));
    let mut want = Vec::new();
    for o in [e1, e2] {
        for p in [P1, P2] {
            want.push(HostCall::Grant {
                object: o,
                who: p,
                also_as: Some("test.also_as".to_string()),
                source: Some(src),
                granted_by: P1,
                duration: eot(),
            });
        }
    }
    want.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(got, want);
    assert!(r.emitted().is_empty(), "no event emitted");
    r.assert_world_unchanged();
}

// =============================================================================================
// wrong family, determinism, property
// =============================================================================================

/// REQ-DSL-010: a damage-family or unrelated instruction given to the zone entry point is a
/// `wrong instruction family:` error and changes nothing.
#[test]
fn zone_entry_rejects_wrong_family() {
    // CR 101.3 does not apply: a wrong family is a caller error (brief: Procedure error).
    let h = Host::new();
    for instr in [
        Instruction::GainLife {
            player: you(),
            amount: lit(1),
        },
        Instruction::Populate,
    ] {
        let r = run(h.clone(), ZONE, &ctx(P1), &instr);
        assert!(
            r.procedure_error().starts_with("wrong instruction family:"),
            "{}",
            r.procedure_error()
        );
        r.assert_world_unchanged();
    }
    // The damage entry point refuses a zone instruction.
    let r = run(h, DAMAGE, &ctx(P1), &draw(you(), 1));
    assert!(r.procedure_error().starts_with("wrong instruction family:"));
    r.assert_world_unchanged();
}

/// REQ-CORE-006: the same instruction on two clones of the same host gives identical event
/// logs and state hashes.
#[test]
fn zone_instructions_are_deterministic_on_clones() {
    // CR 701.9b (random discard from the state PRNG only, R3); CR 121.2c.
    let mut h = Host::three(P2);
    for p in [P1, P2, P3] {
        h.library(p, &[Card::Land, Card::Creature(1, 1), Card::Instant]);
        h.add(ZoneKind::Hand, p, Card::Land);
        h.add(ZoneKind::Hand, p, Card::Instant);
    }
    let mut s = spec(you(), ChoiceKind::Objects);
    s.random = Some(true);
    let instrs = vec![
        draw(all_players(), 2),
        mill(all_players(), 2),
        discard(all_players(), 1, Some(s)),
        Instruction::Shuffle {
            player: all_players(),
        },
    ];
    for instr in instrs {
        let a = if matches!(instr, Instruction::Mill { .. }) {
            let mut answers = vec![];
            for owner in [P2, P3, P1] {
                answers.push(graveyard_order(&h.contents(ZoneId::Library(owner))[..2]));
            }
            let r = run_with(h.clone(), ZONE, &ctx(P1), &instr, &answers).ok();
            assert_eq!(r.requests.len(), 3);
            for (i, owner) in [P2, P3, P1].into_iter().enumerate() {
                check_order(&r, i, owner, &h.contents(ZoneId::Library(owner))[..2]);
            }
            r
        } else {
            run(h.clone(), ZONE, &ctx(P1), &instr).ok()
        };
        let b = run_with(h.clone(), ZONE, &ctx(P1), &instr, &a.answers).ok();
        assert_eq!(a.requests, b.requests);
        assert_eq!(a.hash, b.hash, "{instr:?}");
        assert_eq!(a.after.emitted, b.after.emitted);
        assert_eq!(bytes(&a.after.events), bytes(&b.after.events));
    }
}

/// A random valid zone instruction for the property test.
fn random_zone_instruction(rng: &mut Lcg, h: &Host) -> (Instruction, EvalContext) {
    let players = [P1, P2, P3];
    let n = rng.range(-2, 6);
    let pl = if rng.below(2) == 0 {
        all_players()
    } else {
        you()
    };
    let controller = rng.pick(&players);
    let mut chosen = Vec::new();
    for o in h.zones.all_object_ids() {
        if rng.below(3) == 0 {
            chosen.push(o);
        }
    }
    let cx = bind(
        bind(ctx(controller), "o", ro(&chosen)),
        "ps",
        rp(&[rng.pick(&players)]),
    );
    let instr = match rng.below(10) {
        0 => draw(pl, n),
        1 => mill(pl, n),
        2 => discard(pl, n, None),
        3 => mv(
            sel("o"),
            rng.pick(&[
                Zone::Graveyard,
                Zone::Exile,
                Zone::Hand,
                Zone::Library,
                Zone::Battlefield,
            ]),
        ),
        4 => search(
            n,
            rng.pick(&[Zone::Hand, Zone::Graveyard, Zone::Battlefield]),
            None,
        ),
        5 => Instruction::Shuffle { player: pl },
        6 => Instruction::Reveal {
            objects: sel("o"),
            to: if rng.below(2) == 0 {
                None
            } else {
                Some(psel("ps"))
            },
            choice: None,
        },
        7 => Instruction::LookAt {
            objects: sel("o"),
            player: psel("ps"),
        },
        8 => top_or_bottom("o"),
        _ => exile_until("o", eot(), Some(rng.below(2) == 0)),
    };
    (instr, cx)
}

/// REQ-CORE-006, REQ-DSL-010: 200 seeded random valid zone instructions never panic, always
/// succeed, are reproducible, and always leave every object in exactly one zone.
#[test]
fn zone_property_random_instructions_keep_zones_consistent() {
    // CR 400.7, CR 101.3: objects move between zones; impossible parts are ignored.
    let kinds = [
        Card::Land,
        Card::Instant,
        Card::Artifact,
        Card::Creature(1, 1),
        Card::Creature(3, 2),
    ];
    for seed in 0..200_u64 {
        let mut rng = Lcg::new(seed);
        let mut h = Host::with(3, rng.pick(&[P1, P2, P3]), seed);
        for p in [P1, P2, P3] {
            for _ in 0..rng.below(5) {
                h.add(ZoneKind::Library, p, rng.pick(&kinds));
            }
            for _ in 0..rng.below(4) {
                h.add(ZoneKind::Hand, p, rng.pick(&kinds));
            }
            for _ in 0..rng.below(3) {
                h.add(ZoneKind::Graveyard, p, rng.pick(&kinds));
            }
            for _ in 0..rng.below(3) {
                h.add(ZoneKind::Battlefield, p, rng.pick(&kinds));
            }
        }
        let (instr, cx) = random_zone_instruction(&mut rng, &h);
        let before_count = h.zones.all_object_ids().len();
        let r = run_defaults(h.clone(), ZONE, &cx, &instr);
        assert!(r.out.is_ok(), "seed {seed}: {instr:?} -> {:?}", r.out);
        r.after.assert_zones_consistent();
        assert_eq!(
            r.after.zones.all_object_ids().len(),
            before_count,
            "seed {seed}: no card appears or vanishes"
        );
        let again = run_defaults(h, ZONE, &cx, &instr);
        assert_eq!(again.hash, r.hash, "seed {seed}: reproducible");
    }
}
