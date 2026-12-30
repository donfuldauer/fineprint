// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Abilities that several one-of-a-kind cards share (REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::casting::{CastKind, CastRequest, PayState, targeting_allows};
use crate::choice::{ChoiceSession, ChoiceTarget, Status};
use crate::interp::InterpEnv;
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
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"EACH_OPPONENT"},"amount":{"LITERAL":2}}),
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

/// REQ-ACT-001. CR 305.2, 305.3, 608.2g, 701.18b. "Play" offers a land too, as a land play of the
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
            "objects":{"zones":["HAND"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}),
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
    run(
        &mut w,
        source,
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_YOUR_NEXT_TURN"},"effects":[
            {"type":"RULE","kind":"TARGETING_RULE","keyword":"PROTECTION","sources":"ANY",
                "target_player":{"ref":"CONTROLLER"}},
            {"type":"RULE","kind":"SBA_RULE","rule":"PROTECTION","player":{"ref":"CONTROLLER"}},
            {"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
                "abilityId":"test.shield",
                "match":{"affected":{"ref":"CONTROLLER"},"event":"DAMAGE_DEALT"},
                "replaceWith":[{"op":"PREVENT"}]}}]}),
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
        json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"players":"ALL_PLAYERS"},"amount":{"LITERAL":2}}),
    );
    assert_eq!(w.game.player(P1).unwrap().life(), 20);
    assert_eq!(w.game.player(P2).unwrap().life(), 18);
}

/// REQ-EVENT-002. CR 505.1a, 603.7. "Your next main phase" is whichever main phase of that player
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

/// A permanent of P1 that `{T}` turns into `mana`, and P1's pool after it is tapped for mana.
fn tapped_for(w: &World, mana: &str) -> usize {
    let mut w = w.clone();
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.card_def_id = "test.source".into();
    def.faces[0].card_types = vec!["Land".into()];
    def.faces[0].subtypes = vec!["Island".into()];
    def.faces[0].mana_cost = None;
    def.faces[0].abilities = serde_json::from_value(json!([{"kind":"ACTIVATED",
        "abilityId":"test.tap","isManaAbility":true,"cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":mana,"player":{"ref":"CONTROLLER"}}}]}]))
    .unwrap();
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(
            &mut w.ids,
            card,
            P1,
            MoveRequest::new(ZoneKind::Battlefield),
        )
        .unwrap();
    w.permanents.enter(id, P1, 0).unwrap();
    w.game
        .stamp_object(id, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
    w.activate_mana_ability(P1, id, "test.tap").unwrap();
    w.mana_pool(P1).len()
}

/// REQ-CAST-004. CR 106.12, 605.1b, 605.4a, 614.1a. What permanents produce when they are tapped
/// is multiplied, and added to only for the mana that an ability names.
#[test]
fn req_cast_004_multiplied_and_additional_mana() {
    let (w, source) = main_phase();
    let mine =
        json!({"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}});
    let with = |abilities: Value| {
        let mut w = w.clone();
        set(&mut w, source, abilities);
        w
    };
    let law = |factor: u64| {
        json!({"kind":"STATIC","abilityId":format!("test.law{factor}"),"effects":[
            {"type":"RULE","kind":"MANA_RULE","action":"MULTIPLY_OUTPUT","objects":mine,
                "factor":factor}]})
    };
    assert_eq!(tapped_for(&w, "{U}"), 1);
    assert_eq!(tapped_for(&with(json!([law(3)])), "{U}{C}"), 6);
    assert_eq!(tapped_for(&with(json!([law(2), law(3)])), "{U}"), 6);
    let more = |filters: Value, mana: &str| {
        json!([{"kind":"TRIGGERED","abilityId":"test.more","isManaAbility":true,
            "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":mine,
                "filters":filters}},
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                "params":{"mana":mana,"player":{"ref":"THAT_PLAYER"}}}]}])
    };
    let same = json!({"tappedForMana":true,"matchProducedType":true});
    assert_eq!(tapped_for(&with(more(same.clone(), "{C}")), "{C}{C}"), 3);
    assert_eq!(tapped_for(&with(more(same, "{C}")), "{U}"), 1);
    let chosen = json!({"tappedForMana":true,"onlyChosenColor":true});
    let mut picked = with(more(chosen, "{U}"));
    assert_eq!(tapped_for(&picked, "{U}"), 1, "no color was chosen");
    for (color, want) in [("U", 2), ("R", 1)] {
        picked.memories.get_mut_or_default(source).set_choice(
            "chosenColor",
            crate::memory::ChoiceValue::Color(color.into()),
        );
        assert_eq!(tapped_for(&picked, "{U}"), want, "{color}");
    }
}

/// REQ-CAST-004. CR 603.7, 605.1b. A trigger that lasts for the turn adds its mana at once.
#[test]
fn req_cast_004_additional_mana_for_a_turn() {
    let (mut w, source) = main_phase();
    run(
        &mut w,
        source,
        json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":false,"thisTurn":true,
            "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED",
                "subject":{"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Island"}},
                "filters":{"tappedForMana":true}}},
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                "params":{"mana":"{U}","player":{"ref":"THAT_PLAYER"}}}]}),
    );
    assert_eq!(tapped_for(&w, "{U}"), 2);
}

/// REQ-SBA-001. CR 101.2, 704.5j. The "legend rule" skips only the permanents an effect names.
#[test]
fn req_sba_001_legend_rule_exemption() {
    let (mut w, source) = main_phase();
    let mut ids = vec![];
    for _ in 0..2 {
        let card = w.game.issue_card_id().unwrap();
        let mut def = defs().remove(0);
        def.card_def_id = "test.legend".into();
        def.faces[0].supertypes = vec!["Legendary".into()];
        def.faces[0].card_types = vec!["Artifact".into()];
        def.faces[0].abilities = vec![];
        Arc::make_mut(&mut w.defs).insert(card, def);
        let id = w
            .zones
            .create_object(
                &mut w.ids,
                card,
                P1,
                MoveRequest::new(ZoneKind::Battlefield),
            )
            .unwrap();
        w.permanents.enter(id, P1, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        ids.push(id);
    }
    let left = |w: &World, player: &str| {
        let mut w = w.clone();
        set(
            &mut w,
            source,
            json!([{"kind":"STATIC","abilityId":"test.legends","effects":[{"type":"RULE",
                "kind":"SBA_RULE","rule":"NO_LEGEND_RULE","objects":{"zones":["BATTLEFIELD"],
                    "pred":"CONTROLLED_BY","player":{"ref":player}}}]}]),
        );
        w.rebuild_statics().unwrap();
        w.sba_pass(&mut ChoiceContext::auto_default()).unwrap();
        let board = w.zones.contents(ZoneId::Battlefield);
        ids.iter().filter(|id| board.contains(id)).count()
    };
    assert_eq!(left(&w, "CONTROLLER"), 2);
    assert_eq!(left(&w, "EACH_OPPONENT"), 1);
}

/// REQ-CAST-004, REQ-DSL-003. CR 903.4. The colors of a leader's identity, and mana that notices
/// a creature spell sharing a creature type with the leader.
#[test]
fn req_dsl_003_leader_identity_and_creature_types() {
    let (mut w, _) = main_phase();
    let hand = w.zones.contents(ZoneId::Hand(P1));
    let mut cards = vec![];
    for (&id, kind) in hand.iter().zip(["Goblin", "Elf"]) {
        let card = w.zones.object(id).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.color_identity = fineprint_dsl::card::ColorBitmask::new(0b1_0010).unwrap();
        def.faces[0].card_types = vec!["Creature".into()];
        def.faces[0].subtypes = vec![kind.into()];
        cards.push((id, card));
    }
    assert_eq!(w.condition_fact(P1, "controller.leaderColors"), Some(0));
    w.play.command.leaders.insert(cards[0].1, P1);
    assert_eq!(w.condition_fact(P1, "controller.leaderColors"), Some(2));
    assert_eq!(w.condition_fact(P2, "controller.leaderColors"), Some(0));
    let inside = ["W", "U", "B", "R", "G"].map(|letter| {
        w.condition_fact(P1, &format!("controller.leaderColor.{letter}"))
            .unwrap()
    });
    assert_eq!(inside.iter().sum::<i64>(), 2);
    for ((id, _), like) in cards.iter().zip([true, false]) {
        let tags = PayState::purpose(&w, P1, *id).tags;
        assert_eq!(tags.contains("spell:creature-like-leader"), like);
    }
}

/// REQ-EFFECT-001. CR 701.40a. "Its controller manifests the top card of their library."
#[test]
fn req_effect_001_another_player_manifests() {
    let (mut w, source) = main_phase();
    let top = |player: &str| {
        json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":{"ref":player},
            "count":{"LITERAL":1},"ordering":{"by":"ZONE_POSITION","direction":"ASC"}})
    };
    run(
        &mut w,
        source,
        json!({"op":"MANIFEST","player":{"ref":"EACH_OPPONENT"},"objects":top("EACH_OPPONENT")}),
    );
    let new = *w.zones.contents(ZoneId::Battlefield).last().unwrap();
    assert_eq!(w.live_controller(new), Some(P2));
    assert!(w.zones.object(new).unwrap().face_down);
}

/// REQ-CAST-004. CR 106.6. Mana in a leader's colors can carry one benefit, the same for each.
#[test]
fn req_cast_004_leader_colors_with_a_benefit() {
    let ability = |benefits: [Option<&str>; 5]| {
        let modes: Vec<_> = ["W", "U", "B", "R", "G"]
            .iter()
            .zip(benefits)
            .map(|(color, benefit)| {
                let mut params = json!({"chosenColor":color,"onlyLeaderColor":true});
                if let Some(text) = benefit {
                    params["spellBenefit"] = json!(text);
                }
                json!({"id":color,"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
                    "version":1,"params":params}]})
            })
            .collect();
        serde_json::from_value::<fineprint_dsl::ability::ActivatedAbilityAST>(json!({
            "kind":"ACTIVATED","abilityId":"test.colors","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"CHOOSE_MODE",
                "chooser":{"ref":"CONTROLLER"},"min":1,"max":1,"modes":modes}]}))
        .unwrap()
    };
    let scry = Some("trigger:scry:1:spell:creature-like-leader");
    assert!(World::leader_modes(&ability([scry; 5])).is_some());
    assert!(World::output_benefit(&ability([scry; 5])).is_some());
    assert!(World::leader_modes(&ability([None; 5])).is_some());
    assert!(World::leader_modes(&ability([scry, scry, None, scry, scry])).is_none());
    assert!(World::leader_modes(&ability([Some("trigger:win:1:spell"); 5])).is_none());
}

/// REQ-CAST-004. CR 118.5, 602.5b, 605.1a. A mana ability can cost {0}; its limits still count.
#[test]
fn req_cast_004_mana_for_nothing() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        json!([{"kind":"ACTIVATED","abilityId":"test.free","isManaAbility":true,
            "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"timing":"YOUR_TURN",
            "limits":[{"perTurn":1}],"effect":[{"op":"NATIVE_EFFECT",
                "id":"native.mana.add","version":1,
                "params":{"mana":"{U}","player":{"ref":"CONTROLLER"}}}]}]),
    );
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
    let before = w.mana_pool(P1).len();
    w.activate_mana_ability(P1, source, "test.free").unwrap();
    assert_eq!(w.mana_pool(P1).len(), before + 1);
    assert!(w.activate_mana_ability(P1, source, "test.free").is_err());
}

/// REQ-EVENT-002. CR 603.7c, 608.2h. A delayed ability of a spell knows what the spell noted, although
/// the spell has left the stack since.
#[test]
fn req_event_002_delayed_ability_reads_what_its_spell_noted() {
    use crate::resolve::{EntryKind, StackEntry};
    let (mut w, _) = main_phase();
    let held = w.zones.contents(ZoneId::Hand(P1))[0];
    let card = w.zones.object(held).unwrap().card;
    let mut def = defs().remove(0);
    def.card_def_id = "test.instant".into();
    def.faces[0].card_types = vec!["Instant".into()];
    (def.faces[0].power, def.faces[0].toughness) = (None, None);
    def.faces[0].abilities = vec![];
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .move_object(&mut w.ids, held, MoveRequest::new(ZoneKind::Stack))
        .unwrap()
        .new;
    let steps = [
        json!({"op":"REMEMBER","key":"amount","into":"MEMORY","value":{"LITERAL":3}}),
        json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
            "trigger":{"mode":"PHASE_STEP","step":"MAIN","whose":{"ref":"CONTROLLER"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"MEMORY":"amount"}}]}),
    ];
    w.play.stack.push(StackEntry {
        id,
        source: Some(id),
        owner: P1,
        controller: P1,
        kind: EntryKind::Spell(super::resolve::spell_facts(w.face(id).unwrap())),
        targets: vec![],
        instructions: vec![],
        has_intervening_if: false,
    });
    let script = super::resolve::Script {
        effect: steps.map(op).to_vec(),
        ..Default::default()
    };
    w.bind(id, script, &[]).unwrap();
    let mut session = ChoiceSession::start(w, |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.resolve_host_top(c)?;
        w.phase_triggers(StepId::PostcombatMain);
        assert_eq!(w.place_triggers(&[P1, P2], c)?.stacked.len(), 1);
        w.resolve_host_top(c)
    })
    .unwrap();
    while let Some(request) = session.pending().cloned() {
        session
            .submit(request.request_id, request.default_on_timeout)
            .unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("resolved");
    };
    assert_eq!(state.game.player(P1).unwrap().life(), 23);
}
