// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Abilities that several one-of-a-kind cards share (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, targeting_allows};
use crate::choice::{ChoiceSession, ChoiceTarget, Status};
use crate::permanent::AttachTarget;
use fineprint_dsl::ability::StepId;
use fineprint_dsl::effect::Instruction;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    let card = w.zones.object(id).unwrap().card;
    Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities =
        serde_json::from_value(abilities).unwrap();
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(2, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(2);
    (w, source)
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
}

fn subtypes(w: &World, name: &str) -> usize {
    w.zones
        .contents(ZoneId::Battlefield)
        .iter()
        .filter(|&&id| w.face(id).unwrap().subtypes.iter().any(|s| s == name))
        .count()
}

/// REQ-EVENT-001. CR 111.2, 614.5, 614.6. One token of each stated kind takes the place of each
/// token that has one of those kinds, and of no other.
#[test]
fn req_event_001_one_token_becomes_one_of_each() {
    let (mut w, source) = main_phase();
    let each = ["Clue", "Food", "Treasure"]
        .map(|kind| json!({"op":"CREATE_PREDEFINED_TOKEN","kind":kind}));
    let rule = json!({"kind":"REPLACEMENT","abilityId":"test.each",
        "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"},
            "filters":{"replaceToken":true,"templateSubtype":true}},
        "replaceWith":[{"op":"INSTEAD","instructions":each}]});
    let double = json!({"kind":"REPLACEMENT","abilityId":"test.double",
        "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]});
    for (abilities, want) in [(json!([rule]), 2), (json!([rule, double]), 4)] {
        let mut w = w.clone();
        set(&mut w, source, abilities);
        run(
            &mut w,
            source,
            json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Food","count":{"LITERAL":2}}),
        );
        for name in ["Clue", "Food", "Treasure"] {
            assert_eq!(subtypes(&w, name), want, "{name}");
        }
    }
    set(&mut w, source, json!([rule]));
    run(
        &mut w,
        source,
        json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Blood"}),
    );
    assert_eq!(subtypes(&w, "Blood"), 1);
    assert_eq!(subtypes(&w, "Food"), 0);
}

/// REQ-EVENT-001. CR 119.3, 120.3a, 614.5. A loss is changed whatever causes it; a gain and the
/// controller's own loss aren't.
#[test]
fn req_event_001_changed_loss_of_life() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"REPLACEMENT","abilityId":"test.loss",
            "match":{"event":"LIFE_LOST","affected":{"ref":"EACH_OPPONENT"}},
            "condition":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.controllerActive"},
                "rhs":{"LITERAL":1}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]}]),
    );
    let life = |w: &World, p| w.game.player(p).unwrap().life();
    let all = json!({"players":"ALL_PLAYERS"});
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":all,"amount":{"LITERAL":3}}),
    );
    assert_eq!((life(&w, P1), life(&w, P2)), (17, 14));
    run(
        &mut w,
        source,
        json!({"op":"DEAL_DAMAGE","target":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":2}}),
    );
    assert_eq!(life(&w, P2), 10);
    run(
        &mut w,
        source,
        json!({"op":"GAIN_LIFE","player":all,"amount":{"LITERAL":1}}),
    );
    assert_eq!((life(&w, P1), life(&w, P2)), (18, 11));
    assert!(w.replacements.loss_only.is_empty());
    w.game.set_active_player(Some(P2)).unwrap();
    run(
        &mut w,
        source,
        json!({"op":"LOSE_LIFE","player":all,"amount":{"LITERAL":1}}),
    );
    assert_eq!((life(&w, P1), life(&w, P2)), (17, 10));
}

/// REQ-ACT-001. CR 305.2, 305.3, 608.2g, 701.18. "Play" offers a land too, as a land play of the
/// turn, and only while one is left.
#[test]
fn req_act_001_land_played_while_an_ability_resolves() {
    let (mut w, source) = main_phase();
    let land = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(land).unwrap().card;
    let mut def = defs().remove(0);
    def.card_def_id = "test.land".into();
    def.faces[0].card_types = vec!["Land".into()];
    def.faces[0].mana_cost = None;
    def.faces[0].abilities = vec![];
    Arc::make_mut(&mut w.defs).insert(card, def);
    let play = |lands: bool| {
        op(
            json!({"op":"CAST_FROM","withoutPaying":true,"offer":"ONE","lands":lands,
            "objects":{"zones":["HAND"],"pred":"IS_LAND","player":{"ref":"CONTROLLER"}}}),
        )
    };
    let go = |w: &World, lands: bool| {
        let step = play(lands);
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.instruction(c, &super::environment::context(P1, source), &step)
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        if let Some(request) = session.pending().cloned() {
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SelectModes { modes: vec![1] },
                )
                .unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("one question at most");
        };
        let entered = state
            .zones
            .object_of_card(card)
            .is_some_and(|id| state.zones.object(id).unwrap().zone == ZoneId::Battlefield);
        (state.clone(), entered)
    };
    let (after, entered) = go(&w, true);
    assert!(entered);
    assert_eq!(after.play.lands.get(&P1), Some(&1));
    assert!(!go(&w, false).1);
    let mut spent = w.clone();
    spent.play.lands.insert(P1, 1);
    assert!(!go(&spent, true).1);
    w.game.set_active_player(Some(P2)).unwrap();
    assert!(!go(&w, true).1);
}

/// REQ-LAYER-003. CR 119.7, 119.8, 702.16b, 702.16c, 702.16e, 702.16j. A player with protection
/// from everything isn't targeted, damaged or enchanted, and a life total that can't change stays.
#[test]
fn req_layer_003_player_with_protection_from_everything() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"STATIC","abilityId":"test.ward","effects":[
            {"type":"RULE","kind":"TARGETING_RULE","keyword":"PROTECTION","sources":"ANY",
                "target_player":{"ref":"CONTROLLER"}},
            {"type":"RULE","kind":"SBA_RULE","rule":"PROTECTION","player":{"ref":"CONTROLLER"}},
            {"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
                "abilityId":"test.shield",
                "match":{"affected":{"ref":"CONTROLLER"},"event":"DAMAGE_DEALT"},
                "replaceWith":[{"op":"PREVENT"}]}}]}]),
    );
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
    for (player, allowed) in [(P1, false), (P2, true)] {
        let req = CastRequest {
            caster: P1,
            object: source,
            kind: CastKind::Ability {
                ability_id: "ability".into(),
            },
        };
        assert_eq!(
            targeting_allows(&w, &req, source, ChoiceTarget::Player(player)),
            allowed
        );
        assert_eq!(
            w.attachment_rules_allow(source, AttachTarget::Player(player)),
            allowed
        );
    }
    run(
        &mut w,
        source,
        json!({"op":"DEAL_DAMAGE","target":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":2}}),
    );
    assert_eq!(w.game.player(P1).unwrap().life(), 20);
    assert_eq!(w.game.player(P2).unwrap().life(), 18);
}

/// REQ-EVENT-002. CR 505.1, 603.7. "Your next main phase" is whichever main phase of that player
/// begins first, once.
#[test]
fn req_event_002_next_main_phase_is_either_one() {
    for first in [StepId::PrecombatMain, StepId::PostcombatMain] {
        let (mut w, source) = main_phase();
        run(
            &mut w,
            source,
            json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                "trigger":{"mode":"PHASE_STEP","step":"MAIN","whose":{"ref":"CONTROLLER"}},
                "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}),
        );
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
        w.phase_triggers(first);
        assert_eq!(w.play.waiting.len(), 1);
        w.phase_triggers(StepId::PostcombatMain);
        assert_eq!(w.play.waiting.len(), 1);
    }
}
