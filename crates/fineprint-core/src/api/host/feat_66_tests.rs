// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Procedures of several steps: guesses, offers, piles, exchanged blocks, control of spells, Auras
//! that return together, and permissions for one play each turn (REQ-DSL-010, REQ-CAST-001).
//! Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::combat::AttackState;
use crate::interp::{EvalContext, InterpEnv, ObjectView, Referent};
use crate::permanent::{AttachTarget, AttackTarget};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
}

/// Whether a card of this type with `abilities` is refused, when it is read, registered or tried out.
fn refused(card_type: &str, abilities: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = abilities;
    let Ok(mut def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    if card_type != "Creature" {
        let f = &mut def.faces[0];
        f.card_types = vec![card_type.into()];
        f.subtypes = vec![];
        (f.power, f.toughness) = (None, None);
    }
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn live(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    live(w);
}

fn rule(rule: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.rule","effects":[rule]}])
}

/// A world in the first main phase of P1's turn, and P1's permanent.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(3, 1);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    live(&mut w);
    (w, source)
}

/// A new card without abilities: a 2/2 creature, or a card of another type without a size.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, card_type: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    let f = &mut def.faces[0];
    f.card_types = vec![card_type.into()];
    f.subtypes = vec![];
    f.abilities = vec![];
    f.mana_cost = None;
    let size = (card_type == "Creature").then_some(ValueExpressionAST::Literal(2));
    (f.power, f.toughness) = (size.clone(), size);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, owner, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, owner, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    live(w);
    id
}

fn run_as(w: &mut World, ctx: &EvalContext, step: Value) {
    w.instruction(&mut ChoiceContext::auto_default(), ctx, &op(step))
        .unwrap();
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    run_as(w, &super::environment::context(P1, source), step);
}

/// What `f` makes of `w`. Each question gets the answer of `answer`, or its default.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut session = ChoiceSession::start(w.clone(), f).unwrap();
    while let Some(q) = session.pending().cloned() {
        let response = answer(&q).unwrap_or(q.default_on_timeout);
        session.submit(q.request_id, response).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    state.clone()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn view(w: &World, id: ObjectId) -> ObjectView {
    InterpEnv::object(w, id).unwrap()
}

fn card(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).unwrap().card
}

fn counters(w: &World, id: ObjectId, kind: &str) -> i64 {
    view(w, id).counters.get(kind).copied().unwrap_or(0)
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn bound(name: &str) -> Value {
    json!({"ref":"BOUND","var":name})
}

/// The context of an ability of P1's `source` with names for objects.
fn with(source: ObjectId, names: &[(&str, Vec<ObjectId>)]) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    for (name, ids) in names {
        let ids = ids.iter().map(|id| Referent::Object(*id)).collect();
        ctx.bindings.insert((*name).into(), ids);
    }
    ctx
}

/// An ability of an artifact or a creature with one instruction.
fn effect(step: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[step]}])
}

fn memory(w: &World, source: ObjectId, key: &str) -> Option<i64> {
    match w.memories.get(source)?.choice(key)? {
        crate::memory::ChoiceValue::Number(n) => Some(*n),
        _ => None,
    }
}

fn zone_of(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).unwrap();
    w.zones.object(id).unwrap().zone
}

fn remembered(key: &str) -> Value {
    json!({"ref":"REMEMBERED","key":key})
}

fn aura(w: &mut World, zone: ZoneKind) -> ObjectId {
    let id = put(w, P1, zone, "Enchantment");
    face(w, id).subtypes = vec!["Aura".into()];
    set(
        w,
        id,
        json!([{"kind":"KEYWORD","abilityId":"test.enchant","keyword":"ENCHANT",
            "params":{"object":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}]),
    );
    id
}

/// Two attackers of P1 and two blockers of P2, each blocking one of them.
fn blocks(w: &mut World) -> [ObjectId; 4] {
    let [a, b] = [P1, P1].map(|p| put(w, p, ZoneKind::Battlefield, "Creature"));
    let [c, d] = [P2, P2].map(|p| put(w, p, ZoneKind::Battlefield, "Creature"));
    w.begin_phase(Phase::Combat).unwrap();
    w.begin_step(Step::DeclareBlockers).unwrap();
    for (attacker, blocker) in [(a, c), (b, d)] {
        AttackState::set_attacking(w, attacker, AttackTarget::Player(P2));
        w.permanents.set_blocked(attacker, true).unwrap();
        w.permanents.set_blocking(blocker, &[attacker]).unwrap();
    }
    [a, b, c, d]
}

/// REQ-DSL-010. CR 608.2d. A number that was chosen before isn't chosen again, and the guess is
/// compared with the secret number.
#[test]
fn req_dsl_010_secret_number_and_guess() {
    let step = native(
        "native.choice.guess",
        json!({"store":"pick","min":1,"max":2}),
    );
    round_trip(&step);
    assert!(!refused("Enchantment", effect(step.clone())));
    let (mut w, source) = main_phase();
    // The defaults are the least number left for the secret and the least of all for the guess.
    run(&mut w, source, step.clone());
    assert_eq!(memory(&w, source, "pick.made"), Some(1));
    assert_eq!(memory(&w, source, "pick.right"), Some(1));
    assert_eq!(memory(&w, source, "pick.guessed"), Some(1));
    run(&mut w, source, step.clone());
    assert_eq!(memory(&w, source, "pick.right"), Some(0));
    run(&mut w, source, step);
    assert_eq!(memory(&w, source, "pick.made"), Some(0));
}

/// REQ-DSL-010. Chance offers some of the modes, and the player takes one of these.
#[test]
fn req_dsl_010_offers_at_random() {
    let gains = |n: i64| {
        json!({"id":format!("gain{n}"),"effect":[{"op":"GAIN_LIFE","player":me(),
            "amount":{"LITERAL":n}}]})
    };
    let step = native(
        "native.choice.offer",
        json!({"offered":2,"modes":[gains(1), gains(2), gains(4)]}),
    );
    assert!(!refused("Artifact", effect(step.clone())));
    let (w, source) = main_phase();
    let before = w.game.player(P1).unwrap().life();
    let ctx = super::environment::context(P1, source);
    let mut offered = 0;
    let after = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        |q| {
            if let crate::choice::ChoicePayload::ChooseOptionOrValue {
                allowed: crate::choice::AllowedValues::Texts(words),
                ..
            } = &q.payload
            {
                offered = words.len();
            }
            None
        },
    );
    assert_eq!(offered, 2);
    let gained = after.game.player(P1).unwrap().life() - before;
    assert!([1, 2, 4].contains(&gained));
}

/// REQ-DSL-010. CR 700.3. Every permanent lands in one of the two groups.
#[test]
fn req_dsl_010_piles_chosen_by_opponents() {
    let lands = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}});
    let step = native(
        "native.zone.split_piles",
        json!({"players":{"players":"ALL_PLAYERS"},"objects":lands,"chosen":"doomed",
            "others":"spared"}),
    );
    assert!(!refused("Artifact", effect(step.clone())));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let all = [P1, P1, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Land"));
    run(&mut w, source, step);
    run(
        &mut w,
        source,
        json!({"op":"DESTROY","objects":remembered("doomed")}),
    );
    run(
        &mut w,
        source,
        json!({"op":"TAP_OR_UNTAP","action":"TAP","objects":remembered("spared")}),
    );
    for id in all {
        assert!(w.permanents.get(id).is_none() || view(&w, id).tapped);
    }
}

/// REQ-DSL-010. CR 509.1b. Two blockers change places, unless one couldn't make the block.
#[test]
fn req_dsl_010_blockers_change_places() {
    let step = native(
        "native.combat.exchange_blocks",
        json!({"objects":bound("$both")}),
    );
    for able in [true, false] {
        let (mut w, source) = main_phase();
        let [a, b, c, d] = blocks(&mut w);
        if !able {
            set(
                &mut w,
                a,
                json!([{"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}]),
            );
        }
        run_as(
            &mut w,
            &with(source, &[("$both", vec![c, d])]),
            step.clone(),
        );
        let blocked = |id| crate::combat::DamageHost::blocking(&w, id);
        let (to_c, to_d) = if able { (b, a) } else { (a, b) };
        assert!(blocked(c).contains(&to_c) && blocked(d).contains(&to_d));
    }
}

/// REQ-DSL-010. CR 509.1h. The blockers of two attackers change places, and both stay blocked.
#[test]
fn req_dsl_010_attackers_change_blockers() {
    let step = native(
        "native.combat.exchange_blocks",
        json!({"objects":bound("$both")}),
    );
    let (mut w, source) = main_phase();
    let [a, b, c, d] = blocks(&mut w);
    run_as(&mut w, &with(source, &[("$both", vec![a, b])]), step);
    let blocked = |id| crate::combat::DamageHost::blocking(&w, id);
    assert!(blocked(c).contains(&b) && blocked(d).contains(&a));
    assert!(w.permanents.blocked(a) && w.permanents.blocked(b));
}

/// REQ-DSL-010. CR 303.4f. Auras return together, each with a host. One without a host stays.
#[test]
fn req_dsl_010_auras_return_to_hosts() {
    let step = native(
        "native.attach.return_auras",
        json!({"objects":bound("$auras"),"store":"back",
            "hosts":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}),
    );
    let mut whole = step.clone();
    whole["params"]["objects"] = json!({"zones":["GRAVEYARD"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}});
    assert!(!refused("Artifact", effect(whole)));
    let (mut w, source) = main_phase();
    let host = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let auras = [
        aura(&mut w, ZoneKind::Graveyard),
        aura(&mut w, ZoneKind::Graveyard),
    ];
    let stays = put(&mut w, P1, ZoneKind::Graveyard, "Enchantment");
    let cards = auras.map(|id| card(&w, id));
    let ctx = with(source, &[("$auras", vec![auras[0], auras[1], stays])]);
    run_as(&mut w, &ctx, step);
    for card in cards {
        let id = w.zones.object_of_card(card).unwrap();
        let on = w.permanents.attached_to(id);
        let hosts = [host, source].map(|id| Some(AttachTarget::Permanent(id)));
        assert!(hosts.contains(&on), "{on:?}");
    }
    assert!(w.permanents.get(stays).is_none());
}

/// REQ-DSL-010. CR 110.2a. The new controller of a spell controls the permanent it becomes, also in
/// exchange for a permanent.
#[test]
fn req_dsl_010_control_of_a_spell() {
    for exchange in [false, true] {
        let (mut w, source) = main_phase();
        let given = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
        let spell = put(&mut w, P2, ZoneKind::Hand, "Creature");
        face(&mut w, spell).mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
        let of = card(&w, spell);
        let ctx = super::environment::context(P2, spell);
        let cast = json!({"op":"CAST_FROM","objects":{"ref":"SELF"},"withoutPaying":true});
        run_as(&mut w, &ctx, cast);
        let on_stack = w.zones.object_of_card(of).unwrap();
        assert_eq!(zone_of(&w, of), ZoneId::Stack);
        let mut params = json!({"objects":bound("$spell")});
        if exchange {
            params["exchange"] = bound("$given");
        }
        let step = native("native.control.spell", params);
        let names = [("$spell", vec![on_stack]), ("$given", vec![given])];
        run_as(&mut w, &with(source, &names), step);
        w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
        let there = w.zones.object_of_card(of).unwrap();
        assert_eq!(view(&w, there).controller, Some(P1));
        let holder = if exchange { P2 } else { P1 };
        assert_eq!(view(&w, given).controller, Some(holder));
    }
}

/// REQ-DSL-010. CR 610.3. The creature returns tapped with its counters, and its Aura with it.
#[test]
fn req_dsl_010_exile_with_noted_counters() {
    let step = native("native.zone.exile_noted", json!({"objects":bound("$it")}));
    let (mut w, _) = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let host = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let worn = aura(&mut w, ZoneKind::Battlefield);
    w.permanents
        .attach(worn, AttachTarget::Permanent(host))
        .unwrap();
    let ctx = with(source, &[("$it", vec![host])]);
    let add = json!({"op":"PUT_COUNTERS","objects":bound("$it"),"kind":"charge",
        "count":{"LITERAL":2}});
    run_as(&mut w, &ctx, add);
    let cards = [host, worn].map(|id| card(&w, id));
    run_as(&mut w, &ctx, step);
    assert!(cards.iter().all(|c| zone_of(&w, *c) == ZoneId::Exile));
    let gone = json!({"op":"DESTROY","objects":{"ref":"SELF"}});
    run(&mut w, source, gone);
    let w = answered(
        &w,
        |w, c| {
            w.place_triggers(&[P1, P2], c)?;
            w.resolve_top(c).map(|_| ())
        },
        |_| None,
    );
    let [host, worn] = cards.map(|c| w.zones.object_of_card(c).unwrap());
    assert!(view(&w, host).tapped);
    assert_eq!(counters(&w, host, "charge"), 2);
    assert_eq!(
        w.permanents.attached_to(worn),
        Some(AttachTarget::Permanent(host))
    );
}

/// REQ-TURN-002. CR 508.1c, 508.1d. The creatures attack in the added combat, but not the player.
#[test]
fn req_turn_002_creatures_attack_others_in_an_added_combat() {
    let step = native(
        "native.turn.extra_phase",
        json!({"after":"CURRENT","phase":"Combat","attackOthers":bound("$these")}),
    );
    round_trip(&step);
    // The variable has no meaning in an ability of its own.
    let own = native(
        "native.turn.extra_phase",
        json!({"after":"CURRENT","phase":"Combat","attackOthers":{"zones":["BATTLEFIELD"],
            "pred":"IS_CREATURE"}}),
    );
    assert!(!refused("Artifact", effect(own)));
}

/// REQ-CAST-001. CR 305.1, 601.3. One land or spell from the graveyard each turn, and what
/// happens to it.
#[test]
fn req_cast_001_one_play_each_turn_with_a_follow_up() {
    let then = json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
        "effects":[{"type":"CHAR","layer":"6","affected":bound("$played"),
            "modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}}]}]);
    let permission = |kind: &str, action: &str, objects: Value| {
        json!({"type":"RULE","kind":kind,"action":action,"zone":"GRAVEYARD","players":me(),
            "onceOnYourTurn":true,"objects":objects,"then":then})
    };
    let both = json!([{"kind":"STATIC","abilityId":"test.rule","effects":[
        permission("PLAY_PERMISSION", "PLAY_LAND",
            json!({"zones":["GRAVEYARD"],"pred":"HAS_CARD_TYPE","value":{"name":"Land"}})),
        permission("CAST_PERMISSION", "CAST",
            json!({"zones":["GRAVEYARD"],"pred":"IS_CREATURE"}))]}]);
    assert!(!refused("Enchantment", both.clone()), "{both}");
    let (mut w, source) = main_phase();
    set(&mut w, source, both);
    let land = put(&mut w, P1, ZoneKind::Graveyard, "Land");
    let spell = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    face(&mut w, spell).mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    live(&mut w);
    let play = ChoiceResponse::PlayLand {
        object: land,
        face_index: 0,
    };
    let cast = ChoiceResponse::InitiateCast {
        object: spell,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let offered = |w: &World| [&play, &cast].map(|a| w.priority_actions(P1).contains(a));
    assert_eq!(offered(&w), [true, true]);
    for (action, played) in [(&play, land), (&cast, spell)] {
        let of = card(&w, played);
        let action = action.clone();
        let mut after = answered(
            &w,
            move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
            |_| None,
        );
        live(&mut after);
        assert_eq!(offered(&after), [false, false]);
        if played == spell {
            after
                .resolve_top(&mut ChoiceContext::auto_default())
                .unwrap();
            live(&mut after);
        }
        let there = after.zones.object_of_card(of).unwrap();
        let abilities = view(&after, there).characteristics.abilities;
        assert_eq!(abilities.len(), 1, "{abilities:?}");
    }
}

/// REQ-ZONE-002. CR 701.23b. One card for each permanent with the same name, and no more.
#[test]
fn req_zone_002_search_for_namesakes_one_each() {
    let step = json!({"op":"SEARCH_LIBRARY","player":me(),"shares":"ONE_PER_NAMESAKE",
        "selector":{"pred":"SHARES","attr":"NAME","withAny":bound("$these")},
        "count":{"LITERAL":9},"toZone":"HAND"});
    round_trip(&step);
    let (mut w, source) = main_phase();
    let these = [P2, P2].map(|p| put(&mut w, p, ZoneKind::Battlefield, "Creature"));
    let cards: Vec<CardId> = (0..4)
        .map(|_| {
            let id = put(&mut w, P1, ZoneKind::Library, "Creature");
            card(&w, id)
        })
        .collect();
    for id in these {
        face(&mut w, id).name = "Test Twin".into();
    }
    for &card in &cards {
        let id = w.zones.object_of_card(card).unwrap();
        face(&mut w, id).name = "Test Twin".into();
    }
    live(&mut w);
    let ctx = with(source, &[("$these", these.to_vec())]);
    let after = answered(
        &w,
        move |w, c| w.instruction(c, &ctx, &op(step.clone())),
        |q| match &q.payload {
            crate::choice::ChoicePayload::SelectObjectsFromZone { candidates } => {
                Some(ChoiceResponse::SubmitObjectSelection {
                    objects: candidates.iter().copied().take(1).collect(),
                })
            }
            _ => None,
        },
    );
    let found = cards
        .iter()
        .filter(|c| zone_of(&after, **c) == ZoneId::Hand(P1));
    assert_eq!(found.count(), 2);
}

/// REQ-CORE-006. CR 510.1c. A rule lets the defending player divide the damage of attackers.
#[test]
fn req_core_006_defender_assigns_damage() {
    let permission = rule(json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT",
        "assignment":"BY_DEFENDER","players":me(),
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}));
    assert!(!refused("Enchantment", permission.clone()));
    let (mut w, _) = main_phase();
    let [a, ..] = blocks(&mut w);
    let chooser = |w: &World| crate::combat::DamageHost::banding_chooser(w, a);
    assert_eq!(chooser(&w), None);
    let law = put(&mut w, P2, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, law, permission);
    assert_eq!(chooser(&w), Some(P2));
}

/// REQ-FMT-004. A token that is a copy of a random registered card.
#[test]
fn req_fmt_004_token_of_a_random_card() {
    let step = |more: Value| {
        let mut params = json!({"kind":"CONJURE_RANDOM","objects":{"pred":"IS_CREATURE"},
            "token":true});
        for (key, v) in more.as_object().unwrap() {
            params[key] = v.clone();
        }
        native("native.digital", params)
    };
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    let mut def = defs().remove(0);
    def.card_def_id = "test.beast".into();
    def.support_status = fineprint_dsl::card::SupportStatus::AutoParsed;
    def.faces[0].abilities = vec![];
    Arc::make_mut(&mut w.catalog).clear();
    Arc::make_mut(&mut w.catalog).insert("test.beast".into(), def.seal().unwrap());
    let outside = native(
        "native.digital",
        json!({"kind":"DUPLICATE_OUTSIDE","filter":{"pred":"IS_CREATURE"},"count":{"LITERAL":2}}),
    );
    assert!(!refused("Artifact", effect(outside.clone())));
    // Nothing outside the game matches.
    let hand = w.zones.contents(ZoneId::Hand(P1)).len();
    run(&mut w, source, outside);
    assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), hand);
    let before = w.permanents.ids().len();
    run(&mut w, source, step(json!({"count":{"LITERAL":2}})));
    assert_eq!(w.permanents.ids().len(), before + 2);
}

/// REQ-ING-008. Parameters that can't be read are refused at load.
#[test]
fn req_ing_008_malformed_shapes_of_these_procedures() {
    let gains = json!({"id":"a","effect":[{"op":"GAIN_LIFE","player":me(),
        "amount":{"LITERAL":1}}]});
    for (id, params) in [
        (
            "native.choice.guess",
            json!({"store":"a.b","min":1,"max":5}),
        ),
        ("native.choice.guess", json!({"store":"a","min":5,"max":1})),
        ("native.choice.offer", json!({"offered":2,"modes":[gains]})),
        (
            "native.choice.offer",
            json!({"offered":2,"modes":[gains, gains]}),
        ),
        (
            "native.zone.split_piles",
            json!({"players":me(),"objects":{"ref":"SELF"},"chosen":"a","others":"a"}),
        ),
        (
            "native.attach.return_auras",
            json!({"objects":{"ref":"SELF"}}),
        ),
        ("native.control.spell", json!({})),
        (
            "native.combat.exchange_blocks",
            json!({"objects":{"ref":"SELF"},"count":2}),
        ),
        ("native.zone.exile_noted", json!({"objects":3})),
        (
            "native.zone.return_noted",
            json!({"objects":{"ref":"SELF"}}),
        ),
        ("native.choice.bid", json!({"store":"bid","start":"ONE"})),
        (
            "native.turn.extra_phase",
            json!({"after":"CURRENT","phase":"Ending","attackOthers":{"ref":"SELF"}}),
        ),
    ] {
        assert!(
            refused("Artifact", effect(native(id, params.clone()))),
            "{id} {params}"
        );
    }
    let permission = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST",
            "zone":"GRAVEYARD","players":me(),"objects":{"pred":"IS_CREATURE"}});
        for (key, v) in more.as_object().unwrap() {
            law[key] = v.clone();
        }
        rule(law)
    };
    for bad in [
        json!({"then":[{"op":"SHUFFLE","player":me()}]}),
        json!({"onceOnYourTurn":true,"then":[]}),
        json!({"kind":"PLAY_PERMISSION","action":"PLAY_LAND","zone":"HAND",
            "onceOnYourTurn":true}),
    ] {
        assert!(refused("Enchantment", permission(bad.clone())), "{bad}");
    }
}
