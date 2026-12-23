// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Payable activation costs are offered and can be paid in a live game (REQ-CAST-001,
//! REQ-DSL-007; CR 601.2g, 601.2h, 602.2b), driven through the public API.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const P1: PlayerId = PlayerId::new(1);

/// A free permanent with one activated ability "go": gain 1 life for `cost`.
fn permanent(card_type: &str, cost: Value) -> CardDefinitionDSL {
    let mut c = def(GREEN_2_2);
    c.card_def_id = "test.activation_cost".into();
    let f = &mut c.faces[0];
    f.card_types = vec![card_type.into()];
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    if card_type != "Creature" {
        f.power = None;
        f.toughness = None;
        f.subtypes.clear();
    }
    f.abilities = vec![
        serde_json::from_value(json!({
            "kind":"ACTIVATED","abilityId":"go","cost":cost,
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        }))
        .expect("ability"),
    ];
    c.seal().expect("seal")
}

/// P1's main phase of turn 3 with `copies` of the card and maybe one land on the battlefield.
struct Game {
    engine: RulesEngine,
    session: MatchSessionId,
}

impl Game {
    fn new(card: CardDefinitionDSL, copies: u32, land: bool) -> Game {
        let id = card.card_def_id.clone();
        let mut engine = RulesEngine::new();
        let mut defs = library();
        defs.push(card);
        let report = engine.register_card_definitions(defs);
        assert!(report.rejected.is_empty(), "{report:?}");
        let mut config = cfg();
        config.starting_player = Some(P1);
        config.format.deck.max_copies = 8;
        // The opening hand is the whole deck: nobody draws from an empty library before the
        // draw step of turn 2 (P2 has a bigger deck) or turn 3 (P1 has one spare card).
        config.format.starting_hand_size = copies + u32::from(land);
        config.format.deck.min_main = 1;
        config.format.deck.max_main = Some(20);
        let mut main = vec![(id.as_str(), if land { copies } else { 8 })];
        if land {
            main.push((ID_LAND_GREEN, 1));
        }
        config.decks = vec![deck(&main), deck(&[(ID_LAND_GREEN, 8)])];
        let session = start(&mut engine, config, 5);
        let mut game = Game { engine, session };
        // With a land the whole hand is played in turn 1; without one, a creature's {T} needs
        // the turn cycle.
        let turn = if land { 1 } else { 3 };
        let wanted = usize::try_from(copies + u32::from(land)).expect("small");
        for _ in 0..600 {
            let req = game.request();
            let mut answer = scripted_answer(&req);
            if req.chooser == P1
                && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            {
                let view = game.view();
                let board = view["zones"]["battlefield"].as_array().expect("board");
                if board.len() < wanted {
                    if let Some(play) = actions.iter().find(|a| {
                        matches!(
                            a,
                            ChoiceResponse::InitiateCast { .. } | ChoiceResponse::PlayLand { .. }
                        )
                    }) {
                        answer = play.clone();
                    }
                } else if view["turnInfo"]["turnNumber"].as_u64() >= Some(turn)
                    && view["turnInfo"].to_string().contains("PRECOMBAT_MAIN")
                    && view["zones"]["stack"].as_array().is_some_and(Vec::is_empty)
                {
                    return game;
                }
            }
            game.answer(answer);
        }
        panic!("state not reached");
    }
    fn request(&self) -> PendingChoiceRequest {
        pending(&self.engine, self.session).expect("game running")
    }
    fn view(&self) -> Value {
        json!(
            self.engine
                .get_player_view(self.session, Viewer::Player(P1))
                .expect("view")
        )
    }
    fn answer(&mut self, answer: ChoiceResponse) {
        let req = self.request();
        respond(
            &mut self.engine,
            self.session,
            req.chooser,
            req.request_id,
            answer,
        )
        .expect("answer");
    }
    /// The offered "go" activations.
    fn offered(&self) -> Vec<ChoiceResponse> {
        let ChoicePayload::PriorityAction { actions, .. } = self.request().payload else {
            panic!("P1 has priority");
        };
        actions
            .into_iter()
            .filter(
                |a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == "go"),
            )
            .collect()
    }
    /// The tapped battlefield objects' number and P1's life once the stack is empty again.
    fn settle(&mut self) -> (usize, i64) {
        for _ in 0..20 {
            let view = self.view();
            if matches!(self.request().payload, ChoicePayload::PriorityAction { .. })
                && view["zones"]["stack"].as_array().is_some_and(Vec::is_empty)
            {
                let board = view["zones"]["battlefield"].as_array().expect("board");
                let tapped = board
                    .iter()
                    .filter(|o| o["status"]["tapped"] == true)
                    .count();
                return (tapped, view["players"][0]["life"].as_i64().expect("life"));
            }
            let answer = scripted_answer(&self.request());
            self.answer(answer);
        }
        panic!("the ability did not resolve");
    }
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}
fn one() -> Value {
    json!({"LITERAL":1})
}

/// Every offered activation is paid in full with the default answers and resolves.
fn assert_payable(cost: &Value, copies: u32, offers: usize) {
    for i in 0..offers {
        let mut game = Game::new(permanent("Creature", cost.clone()), copies, false);
        let offered = game.offered();
        assert_eq!(offered.len(), offers, "{cost}: {offered:?}");
        game.answer(offered[i].clone());
        assert_eq!(game.settle().1, 21, "{cost}: activation {i} was not paid");
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 602.2b: costs are paid in any order, so tapping
/// a creature never uses up the source that still has to pay its own {T}.
#[test]
fn req_cast_001_tap_objects_leaves_the_source_for_its_tap_symbol() {
    let cost = json!([
        {"cost":"TAP_OBJECTS","selector":creatures(),"count":one()},
        {"cost":"TAP_SOURCE"}
    ]);
    assert_payable(&cost, 2, 2);
    // Alone, the source can't pay both items.
    let game = Game::new(permanent("Creature", cost), 1, false);
    assert!(game.offered().is_empty());
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 602.2b: the creature sacrificed is never the source while
/// its own {T} is still to pay.
#[test]
fn req_cast_001_sacrifice_leaves_the_source_for_its_tap_symbol() {
    let cost = json!([
        {"cost":"SACRIFICE","selector":creatures(),"count":one()},
        {"cost":"TAP_SOURCE"}
    ]);
    assert_payable(&cost, 2, 2);
}

fn waterbend(mana: &str) -> Value {
    json!([{"cost":"WATERBEND","mana":mana}])
}

/// The window opens for a waterbend cost; paying with the land taps only the land.
fn assert_paid_by_the_land(card_type: &str, cost: Value, auto_pay_at_once: bool) {
    let mut game = Game::new(permanent(card_type, cost), 1, true);
    let offered = game.offered();
    assert_eq!(offered.len(), 1);
    game.answer(offered[0].clone());
    let ChoicePayload::PayManaAndCosts {
        mana_abilities,
        auto_pay,
        ..
    } = game.request().payload
    else {
        panic!("no mana-ability window: {:?}", game.request());
    };
    assert_eq!(auto_pay, auto_pay_at_once);
    assert_eq!(mana_abilities.len(), 1);
    let source: ObjectId = mana_abilities[0].0;
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    let ChoicePayload::PayManaAndCosts { auto_pay, .. } = game.request().payload else {
        panic!("the window stays open after an activation");
    };
    assert!(auto_pay, "the pool pays the waterbend cost");
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    });
    let board = game.view()["zones"]["battlefield"].clone();
    let tapped: Vec<_> = board
        .as_array()
        .expect("board")
        .iter()
        .filter(|o| o["status"]["tapped"] == true)
        .collect();
    assert_eq!(tapped.len(), 1, "only {source:?}: {board}");
    assert_eq!(tapped[0]["cardDefId"], ID_LAND_GREEN);
    assert_eq!(game.settle(), (1, 21));
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2g, 701.67a: a waterbend cost is a mana payment, so the
/// ability is offered when an untapped land can pay and the mana-ability window opens.
#[test]
fn req_cast_001_waterbend_is_payable_with_mana_abilities() {
    assert_paid_by_the_land("Enchantment", waterbend("{1}"), false);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2g, 701.67a: the window also opens when the cost could be
/// paid by tapping, so the player can keep the permanent untapped.
#[test]
fn req_cast_001_waterbend_window_opens_with_a_tapper() {
    assert_paid_by_the_land("Artifact", waterbend("{1}"), true);
}

/// REQ-CAST-001, CR 601.2g, 701.67a: a land and a tapped artifact pay together; more generic mana
/// than both make is not payable.
#[test]
fn req_cast_001_waterbend_combines_mana_and_taps() {
    let mut game = Game::new(permanent("Artifact", waterbend("{1}{G}")), 1, true);
    let offered = game.offered();
    assert_eq!(offered.len(), 1);
    game.answer(offered[0].clone());
    let ChoicePayload::PayManaAndCosts {
        mana_abilities,
        auto_pay,
        ..
    } = game.request().payload
    else {
        panic!("no mana-ability window");
    };
    assert!(!auto_pay, "the colored mana is missing");
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    });
    assert_eq!(game.settle(), (2, 21));
    let game = Game::new(permanent("Artifact", waterbend("{3}")), 1, true);
    assert!(game.offered().is_empty());
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 701.67a: the source pays its own {T}, so it is not tapped
/// for the waterbend mana listed before it.
#[test]
fn req_cast_001_waterbend_leaves_the_source_for_its_tap_symbol() {
    let cost = json!([{"cost":"WATERBEND","mana":"{1}"}, {"cost":"TAP_SOURCE"}]);
    let mut game = Game::new(permanent("Artifact", cost), 1, true);
    let offered = game.offered();
    assert_eq!(offered.len(), 1);
    game.answer(offered[0].clone());
    let ChoicePayload::PayManaAndCosts {
        mana_abilities,
        auto_pay,
        ..
    } = game.request().payload
    else {
        panic!("no mana-ability window");
    };
    assert!(!auto_pay, "only the land can pay the mana");
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    game.answer(ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    });
    assert_eq!(game.settle(), (2, 21));
}
