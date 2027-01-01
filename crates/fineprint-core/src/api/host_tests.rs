// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the engine host adapter (REQ-API-001, REQ-API-002). Synthetic cards only
//! (R5).

use std::collections::BTreeMap;
use std::sync::Arc;

use fineprint_base::ids::{IdGenerator, ObjectId, PlayerId};

use super::super::test_support::{P1, P2, defs, format};
use super::*;
use crate::choice::ChoiceSession;
use crate::format::TimeoutPolicy;
use crate::memory::{LkiStore, MemoryTable};
use crate::permanent::Permanents;
use crate::replacement::ReplacementRegistry;
use crate::sba::StoredSbaEnvironment;
use crate::turn::{StartOptions, TurnState};
use crate::zones::ZonesConfig;

/// A world with `cards` library cards per player, one tapped battlefield permanent for P1 and
/// `hand` hand cards for P1.
pub(super) fn world(cards: u32, hand: u32) -> (World, ObjectId) {
    world_with_seats(cards, hand, 2)
}

pub(super) fn world_with_seats(cards: u32, hand: u32, seats: usize) -> (World, ObjectId) {
    let def = defs().remove(0);
    let mut game = GameState::new(1, seats, 20).expect("game");
    let players = game.turn_order().to_vec();
    let mut zones = Zones::new(&players, ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut map = BTreeMap::new();
    let mut create = |game: &mut GameState, zones: &mut Zones, owner, kind| {
        let card = game.issue_card_id().expect("card");
        map.insert(card, def.clone());
        zones
            .create_object(&mut ids, card, owner, MoveRequest::new(kind))
            .expect("object")
    };
    for &p in &players {
        for _ in 0..cards {
            create(&mut game, &mut zones, p, ZoneKind::Library);
        }
    }
    for _ in 0..hand {
        create(&mut game, &mut zones, P1, ZoneKind::Hand);
    }
    let land = create(&mut game, &mut zones, P1, ZoneKind::Battlefield);
    let mut permanents = Permanents::new();
    permanents.enter(land, P1, 0).expect("enters");
    permanents.set_tapped(land, true).expect("taps");
    let w = World {
        catalog: Default::default(),
        vocabulary: RulesVocabulary::bundled().expect("vocabulary"),
        game,
        zones,
        ids,
        permanents,
        memories: MemoryTable::new(),
        lki: LkiStore::new(),
        events: EventState::new(),
        replacements: ReplacementRegistry::new(),
        sba_env: StoredSbaEnvironment::default(),
        defs: Arc::new(map),
        texts: Default::default(),
        live: Default::default(),
        format: Arc::new(format(TimeoutPolicy::AutoPass)),
        start: StartOptions::default(),
        starting_player: None,
        turn_state: TurnState::new(),
        scheduler: None,
        play: Default::default(),
        game_over: None,
    };
    (w, land)
}

/// Runs `f` with a live choice context (no answers).
pub(super) fn with_choices<T>(w: World, f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> T) -> T
where
    T: Clone,
{
    let out: Arc<Mutex<Option<T>>> = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&out);
    let session = ChoiceSession::start(w, move |w: &mut World, c: &mut ChoiceContext<'_>| {
        let v = f(w, c);
        *sink.lock().expect("lock") = Some(v);
        Ok::<(), Interrupt>(())
    });
    assert!(session.is_ok());
    let v = out.lock().expect("lock").clone();
    v.expect("ran")
}

/// The details of the engine faults that `w` reported since its last decision.
pub(in crate::api) fn faults(w: &World) -> Vec<(String, String)> {
    let fault = |(_, event): &(_, Domain)| match event {
        Domain::EngineFault { kind, details } => Some((kind.clone(), details.clone())),
        _ => None,
    };
    w.play.domain.iter().filter_map(fault).collect()
}

/// Whether `run` was left out for a definition error: one new fault and no other change.
pub(in crate::api) fn left_out(
    w: &mut World,
    run: impl FnOnce(&mut World) -> Result<(), Interrupt>,
) -> bool {
    let (before, hash) = (faults(w).len(), w.state_hash());
    run(w).expect("the match goes on");
    let new = faults(w).split_off(before);
    let one = matches!(&new[..], [(kind, _)] if kind == crate::loops::DEFINITION_ERROR);
    one && w.state_hash() == hash
}

/// Whether `r` says that the host can't do it: as a refused answer (`Some(true)`) or as a broken
/// invariant (`Some(false)`).
fn unsupported_as_refusal(r: &Result<(), Interrupt>) -> Option<bool> {
    let (text, refusal) = match r {
        Err(Interrupt::Error(ChoiceError::Invalid { explanation, .. })) => (explanation, true),
        Err(Interrupt::Error(ChoiceError::Procedure(text))) => (text, false),
        _ => return None,
    };
    text.starts_with(UNSUPPORTED).then_some(refusal)
}

/// REQ-API-002: the operations the host cannot perform yet fail loudly with the
/// `unsupported by the engine host:` prefix. Only the answer of a player is refused; the other calls
/// are broken invariants.
#[test]
fn req_api_002_unsupported_host_operations() {
    let (w, land) = world(2, 0);
    let results = with_choices(w, move |w, c| {
        vec![
            unsupported_as_refusal(&w.perform_pregame_actions(P1, &[land], c)),
            unsupported_as_refusal(&w.resolve_top(c)),
            unsupported_as_refusal(&w.take_action(P1, &ChoiceResponse::PassPriority, c)),
            unsupported_as_refusal(&w.add_lore_counters(&[land], c)),
            unsupported_as_refusal(&w.perform_follow_up(FollowUpId(1), c)),
        ]
    });
    let not_an_answer = Some(false);
    let expected = [
        Some(true),
        not_an_answer,
        not_an_answer,
        not_an_answer,
        not_an_answer,
    ];
    assert_eq!(results, expected);
}

/// REQ-API-002: untap, discard, library order, life and the read-only seams over the real
/// components.
#[test]
fn req_api_002_host_turn_operations() {
    let (w, land) = world(3, 9);
    let (tapped_after, graveyard, hand_after, untap_forced) = with_choices(w, move |w, c| {
        let options = w.untap_options(P1);
        w.untap(P1, &options.forced, c).expect("untap");
        let hand = TurnHost::hand(w, P1);
        w.discard_cards(P1, &hand[..2], &mut ChoiceContext::auto_default())
            .expect("discard");
        (
            w.permanents.get(land).is_some_and(|p| p.status().tapped),
            w.zones.len(ZoneId::Graveyard(P1)),
            TurnHost::hand(w, P1).len(),
            options.forced,
        )
    });
    assert_eq!(untap_forced, vec![land]);
    assert!(!tapped_after);
    assert_eq!(graveyard, 2);
    assert_eq!(hand_after, 7);

    let (mut w, _) = world(3, 0);
    assert_eq!(w.untap_options(P2).forced, Vec::<ObjectId>::new());
    assert_eq!(w.max_hand_size(P1), Some(7));
    assert!(w.sagas_with_chapter_abilities(P1).is_empty());
    assert!(w.pregame_eligible(P1).is_empty());
    assert!(!w.attackers_declared());
    assert_eq!(w.first_turn_draw_rule(), w.format.first_turn_draw_rule);
    assert!(TurnHost::starting_player(&w).is_none());
    assert!(w.stack_is_empty());
    assert!(w.priority_actions(P1).is_empty());
    assert_eq!(w.phase_and_step(), (None, None));
    assert!(
        w.expire_effects(ExpiryPoint::BeginPhase(Phase::Beginning))
            .is_ok()
    );
    assert!(w.empty_mana_pools().is_ok());
    assert!(w.apply_phasing(P1).is_ok());
    assert!(w.check_day_night(None).is_ok());
    assert!(w.end_of_turn_cleanup().is_ok());
    // The library order is a permutation of the library, nothing else.
    let mut lib = w.library(P1);
    lib.reverse();
    assert!(w.set_library(P1, lib.clone()).is_ok());
    assert_eq!(w.library(P1), lib);
    assert!(w.set_library(P1, lib[..1].to_vec()).is_err());
    assert!(w.set_player_life(P1, 7).is_ok());
    assert_eq!(w.game.player(P1).map(|p| p.life()), Some(7));
    assert!(w.set_player_life(PlayerId::new(9), 7).is_err());
    assert!(w.state_hash() != world(3, 0).0.state_hash());
    assert_eq!(Transactional::priority_player(&w), None);
    let restored = World::carry_durable(w.clone(), &w, &w);
    assert_eq!(restored.state_hash(), w.state_hash());
}

/// REQ-API-002: the layer view of the host's objects reads the definitions.
#[test]
fn req_api_002_board_view() {
    let (w, land) = world(1, 0);
    let board = Board::of(&w);
    assert_eq!(board.objects().len(), 3);
    let base = board.base(land).expect("base");
    assert!(base.on_battlefield);
    assert_eq!(base.controller, Some(P1));
    assert!(board.counters(land).is_empty());
    assert!(board.attached_here(land).is_empty());
    assert!(board.base(ObjectId::new(999)).is_none());
}

/// REQ-API-002: the game ends when at most one player has not lost; nobody left is a draw;
/// afterwards nobody is in the game and every host operation does nothing.
#[test]
fn req_api_002_game_end_and_inert_host() {
    let (mut w, _) = world(1, 0);
    w.check_game_over();
    assert!(w.game_over.is_none());
    for p in [P1, P2] {
        if let Some(mut m) = w.game.player_mut(p) {
            m.set_designation(LOST_THE_GAME, crate::state::DesignationValue::Flag);
        }
    }
    w.check_game_over();
    let over = w.game_over.clone().expect("over");
    assert_eq!(over.reason, GameOverReason::Draw);
    assert!(over.winners.is_empty());
    assert_eq!(over.losers, vec![P1, P2]);
    // A second check changes nothing.
    w.check_game_over();
    assert_eq!(w.game_over, Some(over));
    assert!(w.has_left_game(P1));
    assert_eq!(w.max_hand_size(P1), None);
    assert!(w.untap_options(P1).forced.is_empty());
    let before = w.state_hash();
    let quiet = with_choices(w.clone(), |w, c| {
        let ok = w.begin_turn(P1).is_ok()
            && w.begin_phase(Phase::Beginning).is_ok()
            && w.begin_step(Step::Draw).is_ok()
            && w.draw_card(P1, c).is_ok()
            && w.sba_pass(c).is_ok_and(|o| !o.performed)
            && advance(w, c).is_ok();
        (ok, w.state_hash())
    });
    assert_eq!(quiet, (true, before));
}

/// REQ-API-002: the tap helpers read and write the shared slot.
#[test]
fn req_api_002_tap() {
    let tap: Tap = Arc::new(Mutex::new(None));
    assert!(read_tap(&tap).is_none());
    let (w, _) = world(1, 0);
    write_tap(&tap, Some(w));
    assert!(read_tap(&tap).is_some());
    write_tap(&tap, None);
    assert!(read_tap(&tap).is_none());
}

/// REQ-CORE-004: knowing the identity of a library card is insufficient to
/// track it into a hidden hand unless its top position was also known.
#[test]
fn req_core_004_observe_known_draw() {
    for known_position in [true, false] {
        let (mut w, _) = world(2, 0);
        let top = w.library(P1)[0];
        w.play
            .knowledge
            .add_known(&w.zones, top, P2)
            .expect("identity");
        if known_position {
            w.play
                .knowledge
                .set_position_known(&w.zones, P2, P1, 0, top)
                .expect("top");
        }
        w.execute_one(GameEvent::Draw { player: P1 }).expect("draw");
        let card = GameStartHost::hand(&w, P1)[0];
        assert_eq!(
            w.play.knowledge.can_identify(&w.zones, P2, card),
            Ok(known_position)
        );
        assert!(w.play.knowledge.position_known(&w.zones, P2, P1).is_empty());
    }
}

/// REQ-CORE-004: revealing a card as a cost keeps the hand object and
/// grants knowledge to other seats just like a reveal effect.
#[test]
fn req_core_004_reveal_cost() {
    let (mut w, source) = world(2, 1);
    let object = GameStartHost::hand(&w, P1)[0];
    let cost = serde_json::from_value(serde_json::json!({
        "cost":"REVEAL","selector":{"zones":["HAND"]}
    }))
    .expect("reveal cost");
    assert_eq!(
        w.play.knowledge.can_identify(&w.zones, P2, object),
        Ok(false)
    );
    crate::casting::pay_cost_node(&mut w, P1, source, &cost).expect("payment");
    assert_eq!(GameStartHost::hand(&w, P1), vec![object]);
    assert_eq!(
        w.play.knowledge.can_identify(&w.zones, P2, object),
        Ok(true)
    );
}

/// REQ-API-002. Creation goes through the replacement bus, and the resulting
/// token ceases to exist outside the battlefield on the next SBA pass.
#[test]
fn req_api_002_token_replacement_and_cleanup() {
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    use fineprint_base::ids::EffectId;
    for prevent in [true, false] {
        let (mut w, source) = world(3, 0);
        if prevent {
            w.replacements
                .add(ReplacementEffect::new(
                    EffectId::new(1),
                    EventMatcher::new(BusEventKind::CreateToken),
                    Action::Instead(vec![]),
                ))
                .expect("replacement");
        }
        with_choices(w, move |w, choices| {
            let script = serde_json::from_value(serde_json::json!({
                "op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],"power":1,"toughness":1},"count":{"LITERAL":1}
            })).expect("script");
            w.instruction(choices, &environment::context(P1, source), &script)
                .expect("execute");
            if prevent {
                assert_eq!(w.permanents.ids(), vec![source]);
                return;
            }
            let token = w
                .permanents
                .ids()
                .into_iter()
                .find(|id| *id != source)
                .expect("token");
            assert!(w.game.timestamps().object_timestamp(token).is_some());
            w.execute_one(GameEvent::ZoneChange {
                object: token,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Sacrifice,
            })
            .expect("sacrifice");
            let grave = ZoneId::Graveyard(P1);
            assert_eq!(w.zones.contents(grave).len(), 1);
            w.sba_pass(choices).expect("SBA");
            assert!(w.zones.contents(grave).is_empty());
        });
    }
}

/// REQ-API-002. Crossing two chapters with one event queues both. Further lore
/// above the final chapter queues nothing and pending chapters defer sacrifice.
#[test]
fn req_api_002_multi_chapter() {
    let (mut w, source) = world(3, 0);
    let card = w.zones.object(source).expect("source").card;
    Arc::make_mut(&mut w.defs).insert(
        card,
        CardDefinitionDSL::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/demo/lore_draw.json"
        ))
        .expect("saga"),
    );
    with_choices(w, move |w, choices| {
        assert_eq!(w.sagas(P1), vec![source]);
        assert!(w.sagas(P2).is_empty());
        for _ in 0..2 {
            w.execute_one(GameEvent::AddCounters {
                target: crate::events::CounterTarget::Object(source),
                kind: "lore".into(),
                amount: 2,
            })
            .expect("cross");
            assert_eq!(w.play.waiting.len(), 2);
            w.sba_pass(choices).expect("SBA");
            assert!(w.permanents.get(source).is_some());
        }
    });
}

/// REQ-SBA-001. Life and poison are shared, other counters belong to their recipient.
#[test]
// CR 704.6a, 704.6b, 810.9.
fn req_sba_001_paired_shared_thresholds() {
    for poison in [true, false] {
        let (mut w, _) = world(0, 0);
        w.game.add_player(30).unwrap();
        w.game.add_player(30).unwrap();
        w.format = Arc::new(crate::format::paired::preset());
        crate::format::paired::install(&mut w.game);
        assert!(!crate::interp::InterpEnv::opponents(&w, P1, P2));
        assert!(crate::interp::InterpEnv::opponents(
            &w,
            P1,
            PlayerId::new(3)
        ));
        with_choices(w, move |w, c| {
            let mut p = w.game.player_mut(P2).unwrap();
            p.set_life(1);
            p.set_counter("poison", 14);
            p.set_counter("energy", 1);
            let mate = w.game.player(P1).unwrap();
            assert_eq!(
                (mate.life(), mate.counter("poison"), mate.counter("energy")),
                (1, 14, 0)
            );
            w.sba_pass(c).unwrap();
            assert!(w.game_over.is_none());
            let mut p = w.game.player_mut(P1).unwrap();
            if poison {
                p.set_counter("poison", 15);
            } else {
                p.set_life(0);
            }
            w.sba_pass(c).unwrap();
            assert_eq!(w.game_over.as_ref().unwrap().losers, [P1, P2]);
        });
    }
}

impl World {
    /// REQ-API-002. Whether the next step of this world ends with a hard error, as after a broken
    /// invariant.
    pub(in crate::api) fn break_invariant(&mut self, broken: bool) {
        self.play.error = broken.then(|| failure("invariant".into()));
    }

    /// REQ-API-002. The next refresh of the static abilities ends with `e`. No definition is known
    /// that has this effect: a refresh reports what it leaves out. The error waits until the
    /// blessing of `p`, who gets ten permanents for it, is looked at (CR 702.131b).
    pub(in crate::api) fn fail_refresh(&mut self, p: PlayerId, e: Option<ChoiceError>) {
        let mut def = defs().remove(0);
        let ascend = serde_json::json!([{"kind":"KEYWORD","abilityId":"up","keyword":"ASCEND"}]);
        def.faces[0].abilities = serde_json::from_value(ascend).expect("ability");
        for _ in 0..10 {
            let card = self.game.issue_card_id().expect("card");
            Arc::make_mut(&mut self.defs).insert(card, def.clone());
            let request = MoveRequest::new(ZoneKind::Battlefield);
            let id = self
                .zones
                .create_object(&mut self.ids, card, p, request)
                .expect("object");
            self.permanents.enter(id, p, 0).expect("permanent");
        }
        for id in self.permanents.ids() {
            let reason = crate::layers::StampReason::EntersZone;
            self.game.stamp_object(id, reason).expect("stamp");
        }
        self.play.error = e.map(Into::into);
    }

    /// A permanent of `owner` that `controller` controls.
    pub(in crate::api) fn lend_permanent(&mut self, owner: PlayerId, controller: PlayerId) {
        let card = self.game.issue_card_id().expect("card");
        Arc::make_mut(&mut self.defs).insert(card, defs().remove(0));
        let request = MoveRequest {
            controller: Some(controller),
            ..MoveRequest::new(ZoneKind::Battlefield)
        };
        let id = self
            .zones
            .create_object(&mut self.ids, card, owner, request)
            .expect("object");
        self.permanents.enter(id, controller, 0).expect("permanent");
        let reason = crate::layers::StampReason::EntersZone;
        self.game.stamp_object(id, reason).expect("stamp");
    }
}
