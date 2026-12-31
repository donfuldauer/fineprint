// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Targets that another player chooses, players who become targets, grants for the next spell,
//! borrowed activated abilities, mode sets by X or at random, and votes (REQ-DSL-015). Synthetic
//! cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{ActivateState, CastKind, CastRequest, CastState, PayState, Proposal};
use crate::choice::{ChoicePayload, ChoiceSession, ChoiceTarget, PendingChoiceRequest, Status};
use crate::interp::InterpEnv;
use crate::mana::{ManaRestriction, ManaType, ManaUnit};
use crate::memory::ChoiceValue;
use fineprint_dsl::ability::{AbilityAST, ModeSetAST, TargetSlotAST};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

/// A new free 2/2 creature card of `owner` in `zone`, with the abilities `abilities`.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, abilities: Value) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.faces[0].mana_cost = ManaCostDSL::parse("{0}").ok();
    def.faces[0].abilities = serde_json::from_value(abilities).unwrap();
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
    refresh(w);
    id
}

fn refresh(w: &mut World) {
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

/// A world in the first main phase of P1's turn.
fn main_phase() -> World {
    let (mut w, _) = world(3, 0);
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w
}

/// `w` after `f`, each question answered with `answer` or its default.
fn answered(
    w: &World,
    f: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
    mut answer: impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse>,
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

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
    w.refresh_rules().unwrap();
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn gain(n: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":n})
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn here(w: &World, id: ObjectId) -> bool {
    w.zones
        .object(id)
        .is_some_and(|o| o.zone == ZoneId::Battlefield)
}

fn request(object: ObjectId) -> CastRequest {
    CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: "NORMAL".into(),
        },
    }
}

fn place(w: &mut World, c: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    let placed = w.place_triggers(&[P1, P2], c)?;
    for _ in placed.stacked {
        w.resolve_host_top(c)?;
    }
    Ok(())
}

/// An ability of P1 that triggers when they gain life.
fn on_life(more: Value) -> Value {
    let mut ability = json!({"kind":"TRIGGERED","abilityId":"test.life",
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED","subject":me()}},"effect":[]});
    for (key, value) in more.as_object().unwrap() {
        ability[key] = value.clone();
    }
    ability
}

/// The definition with `ability` is refused, when it is read or when it is registered.
fn refused(ability: Value) -> bool {
    let mut def = serde_json::to_value(defs().remove(0)).unwrap();
    def["cardDefId"] = json!("test.refused");
    def["faces"][0]["abilities"] = json!([ability]);
    let Ok(def) = serde_json::from_value::<CardDefinitionDSL>(def) else {
        return true;
    };
    let Ok(def) = def.seal() else {
        return true;
    };
    let mut engine = crate::api::RulesEngine::new();
    let report = engine.register_card_definitions(vec![def]);
    !report.rejected.is_empty() || !engine.get_card_support_report().remove(0).faults.is_empty()
}

/// A creature of the player who chooses.
fn chosen_by_opponent() -> Value {
    json!({"slot":0,"chooser":{"ref":"EACH_OPPONENT"},"min":1,"max":1,
        "selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":{"ref":"BOUND","var":"$chooser"}}]}})
}

/// REQ-DSL-011, REQ-CAST-001. CR 601.2c, 603.3d. An opponent chooses the target of a trigger and of
/// a spell of P1, among the creatures that they control.
#[test]
fn req_dsl_011_another_player_chooses_the_target() {
    let destroy = json!([{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]);
    for spell in [false, true] {
        let mut w = main_phase();
        let trigger = on_life(json!({"targets":[chosen_by_opponent()],"effect":destroy}));
        let own = put(&mut w, P1, ZoneKind::Battlefield, json!([trigger]));
        let spared = put(&mut w, P2, ZoneKind::Battlefield, json!([]));
        let picked = put(&mut w, P2, ZoneKind::Battlefield, json!([]));
        let held = put(
            &mut w,
            P1,
            ZoneKind::Hand,
            json!([{"kind":"SPELL","abilityId":"test.spell","targets":[chosen_by_opponent()],
                "effect":destroy}]),
        );
        face(&mut w, held).card_types = vec!["Sorcery".into()];
        refresh(&mut w);
        let mut asked = 0;
        let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            if spell {
                w.cast(&request(held), c)?;
                return w.resolve_host_top(c).map(|_| ());
            }
            let ctx = super::environment::context(P1, own);
            w.instruction(c, &ctx, &op(gain(json!({"LITERAL":1}))))?;
            place(w, c)
        };
        let w = answered(&w, step, |q| {
            let ChoicePayload::ChooseTargets { slots, .. } = &q.payload else {
                return None;
            };
            asked += 1;
            assert_eq!(q.chooser, P2);
            assert_eq!(
                slots[0].legal,
                [spared, picked].map(ChoiceTarget::Object).to_vec()
            );
            Some(ChoiceResponse::SelectTargets {
                targets: vec![vec![ChoiceTarget::Object(picked)]],
            })
        });
        assert_eq!(asked, 1, "{spell}");
        assert!(here(&w, own) && here(&w, spared) && !here(&w, picked));
        assert!(w.play.target_choosers.is_empty());
    }
}

/// REQ-DSL-011. A slot keeps its chooser in JSON, and refuses one that nobody can settle.
#[test]
fn req_dsl_011_chooser_of_a_slot_in_json() {
    let slot: TargetSlotAST = serde_json::from_value(chosen_by_opponent()).unwrap();
    assert_eq!(serde_json::to_value(&slot).unwrap(), chosen_by_opponent());
    for (key, value) in [
        ("chooser", json!({"ref":"SELF"})),
        ("chooser", json!({"ref":"TARGET","slot":0})),
        ("chooser", json!("EACH_OPPONENT")),
        ("previous", json!("DIFFERENT")),
    ] {
        let mut bad = chosen_by_opponent();
        bad[key] = value;
        assert!(
            serde_json::from_value::<TargetSlotAST>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

/// REQ-DSL-011. CR 601.2c. Exactly as many targets as a value says, all of one controller.
#[test]
fn req_dsl_011_exact_number_of_targets_of_one_controller() {
    let mut w = main_phase();
    let trigger = on_life(json!({"targets":[{"slot":0,"min":0,"max":u32::MAX,
        "xBound":{"exact":{"LITERAL":2}},"group":"SAME_CONTROLLER",
        "selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]}));
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([trigger]));
    let theirs = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, json!([])));
    run(&mut w, source, gain(json!({"LITERAL":1})));
    let mut session = ChoiceSession::start(w, place).unwrap();
    let q = session.pending().cloned().unwrap();
    let ChoicePayload::ChooseTargets { slots, .. } = &q.payload else {
        panic!("targets")
    };
    assert_eq!((slots[0].min, slots[0].max), (2, 2));
    let pick = |ids: &[ObjectId]| ChoiceResponse::SelectTargets {
        targets: vec![ids.iter().copied().map(ChoiceTarget::Object).collect()],
    };
    assert!(session.submit(q.request_id, pick(&theirs[..1])).is_err());
    let mixed = pick(&[source, theirs[0]]);
    assert!(session.submit(q.request_id, mixed).is_err());
    session.submit(q.request_id, pick(&theirs)).unwrap();
    // CR 404.3. The order of the two cards in the graveyard.
    while let Some(q) = session.pending().cloned() {
        assert!(matches!(q.payload, ChoicePayload::OrderCards { .. }));
        session.submit_default(q.request_id).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("unfinished");
    };
    assert!(here(state, source) && !theirs.iter().any(|&id| here(state, id)));
}

fn until_end_of_turn(rule: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[rule]})
}

/// REQ-DSL-014. CR 601.2i, 611.2. A keyword for the next spell of the turn: the first spell uses it
/// up.
#[test]
fn req_dsl_014_next_spell_has_a_keyword() {
    let mut w = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    let held = [0, 1].map(|_| put(&mut w, P1, ZoneKind::Hand, json!([])));
    let common = |mut rule: Value| {
        rule["type"] = json!("RULE");
        rule["players"] = me();
        rule["spells"] = json!({"zones":["STACK"]});
        rule["nextCast"] = json!(true);
        until_end_of_turn(rule)
    };
    run(
        &mut w,
        source,
        common(json!({"kind":"PAYMENT_METHOD","action":"GRANT_SPELL_METHOD","method":"convoke"})),
    );
    run(
        &mut w,
        source,
        common(json!({"kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER","keyword":"CASCADE"})),
    );
    assert!(super::host_tests::faults(&w).is_empty());
    // A printed rule has no next spell to end with.
    let printed = |more: Value| {
        let mut rule = json!({"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER",
            "keyword":"CASCADE","players":me(),"spells":{"zones":["STACK"]}});
        for (key, value) in more.as_object().unwrap() {
            rule[key] = value.clone();
        }
        json!({"kind":"STATIC","abilityId":"test.printed","effects":[rule]})
    };
    assert!(!refused(printed(json!({}))));
    assert!(refused(printed(json!({"nextCast":true}))));
    for (held, first) in held.into_iter().zip([true, false]) {
        let req = request(held);
        let proposal = Proposal::default();
        let history = w.base_history(&req, held, &proposal);
        let id = w.put_on_stack(&req);
        w.finish_entry(&req, id, &proposal).unwrap();
        let cost = {
            use crate::casting::{CostBasis, determine_total_cost};
            let stages = crate::layers::CostStages::default();
            determine_total_cost(&CostBasis::free(vec![]), &[], &stages, &[]).unwrap()
        };
        assert_eq!(w.payment_methods(P1, id, &cost).len(), usize::from(first));
        w.consume_spell_prices(P1, id).unwrap();
        w.record_cast(P1, id, history);
        let before = w.play.waiting.len();
        w.queue_cast_triggers(P1, id);
        assert_eq!(w.play.waiting.len() - before, usize::from(first));
    }
}

/// REQ-LAYER-003. CR 613.1f. A permanent has the activated abilities of other permanents,
/// as long as they are there.
#[test]
fn req_layer_003_activated_abilities_of_other_permanents() {
    let borrow = |cards: Value| {
        json!({"kind":"STATIC","abilityId":"test.borrow","effects":[{"type":"CHAR","layer":"6",
            "affected":{"ref":"SELF"},"modification":{"op":"GAIN_ACTIVATIONS","cards":cards}}]})
    };
    let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let mut w = main_phase();
    let source = put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([borrow(creatures)]),
    );
    let activated = |w: &World| {
        let abilities = w.object(source).unwrap().characteristics.abilities;
        let of = |a: &&AbilityAST| matches!(a, AbilityAST::Activated(_));
        abilities.iter().filter(of).count()
    };
    assert_eq!(activated(&w), 0);
    let tap = json!({"kind":"ACTIVATED","abilityId":"test.tap","cost":[{"cost":"TAP_SOURCE"}],
        "effect":[gain(json!({"LITERAL":1}))]});
    let donor = put(
        &mut w,
        P2,
        ZoneKind::Battlefield,
        json!([
            tap,
            on_life(json!({
        "effect":[gain(json!({"LITERAL":1}))]}))
        ]),
    );
    assert_eq!(activated(&w), 1);
    w.move_card(donor, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
        .unwrap();
    refresh(&mut w);
    assert_eq!(activated(&w), 0);
    assert!(!refused(borrow(
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
    )));
    assert!(refused(borrow(
        json!({"zones":["HAND"],"pred":"IS_CREATURE"})
    )));
    assert!(refused(borrow(
        json!({"zones":["LIBRARY"],"pred":"IS_CREATURE"})
    )));
}

/// REQ-EVENT-002. CR 115.1, 603.2c. A player becomes a target as an object does; a trigger without a
/// subject still hears objects alone.
#[test]
fn req_event_002_player_becomes_a_target() {
    let mine = json!({"op":"OR","conditions":[
        {"op":"AND","conditions":[{"pred":"IS_PLAYER"},{"pred":"SAME_AS","ref":"CONTROLLER"}]},
        {"op":"AND","conditions":[{"pred":"IS_PERMANENT"},
            {"pred":"CONTROLLED_BY","player":me()}]}]});
    for (subject, batch, want) in [
        (Some(me()), None, [1, 0, 1]),
        (Some(mine.clone()), None, [1, 0, 2]),
        (Some(mine), Some("ONE_OR_MORE"), [1, 0, 1]),
        (None, None, [0, 0, 1]),
    ] {
        let mut event = json!({"kind":"BECAME_TARGET"});
        if let Some(subject) = subject {
            event["subject"] = subject;
        }
        if let Some(batch) = batch {
            event["batch"] = json!(batch);
        }
        let mut w = main_phase();
        let source = put(
            &mut w,
            P1,
            ZoneKind::Battlefield,
            json!([{"kind":"TRIGGERED","abilityId":"test.aimed",
                "trigger":{"mode":"EVENT","event":event},
                "effect":[gain(json!({"LITERAL":1}))]}]),
        );
        let by = put(&mut w, P2, ZoneKind::Battlefield, json!([]));
        let groups = [
            vec![vec![ChoiceTarget::Player(P1)]],
            vec![vec![ChoiceTarget::Player(P2)]],
            vec![
                vec![ChoiceTarget::Player(P1)],
                vec![ChoiceTarget::Object(source)],
            ],
        ];
        for (targets, want) in groups.into_iter().zip(want) {
            let mut w = w.clone();
            w.announced_targets(P2, by, &targets).unwrap();
            assert_eq!(w.play.waiting.len(), want, "{event} {targets:?}");
        }
    }
}

/// REQ-DSL-003, REQ-CAST-001. CR 400.7d, 702.51a. A permanent knows the creatures that convoked it.
#[test]
fn req_dsl_003_creatures_that_convoked_it() {
    let mut w = main_phase();
    let [one, two, other] = [0, 1, 2].map(|_| put(&mut w, P1, ZoneKind::Battlefield, json!([])));
    let held = put(
        &mut w,
        P1,
        ZoneKind::Hand,
        json!([{"kind":"KEYWORD","abilityId":"test.convoke","keyword":"CONVOKE"},
            {"kind":"TRIGGERED","abilityId":"test.enter",
                "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
                "effect":[{"op":"PUT_COUNTERS","kind":"+1/+1","count":{"LITERAL":1},
                    "objects":{"ref":"REMEMBERED","key":"cast.convokers"}}]}]),
    );
    face(&mut w, held).mana_cost = ManaCostDSL::parse("{2}").ok();
    refresh(&mut w);
    let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.cast(&request(held), c)?;
        w.resolve_host_top(c)?;
        place(w, c)
    };
    let w = answered(&w, step, |q| {
        matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| {
            ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: vec![(0, vec![one, two])],
                mana_abilities: vec![],
            }
        })
    });
    let counters = |id| w.events.markers().counter(id, "+1/+1");
    assert_eq!([one, two, other].map(counters), [1, 1, 0]);
}

/// REQ-CAST-004. CR 106.6. Mana for abilities of the chosen creature type.
#[test]
fn req_cast_004_mana_for_abilities_of_the_chosen_type() {
    let mut w = main_phase();
    let land = put(
        &mut w,
        P1,
        ZoneKind::Battlefield,
        json!([{"kind":"ACTIVATED","abilityId":"test.mana","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT",
                "id":"native.mana.add","version":1,
                "params":{"mana":"{G}","spendOnly":"ability:of-chosen-type"}}]}]),
    );
    let limit = |w: &World| w.output_restriction(land, "test.mana");
    assert_eq!(limit(&w), Some(ManaRestriction::only_for([])));
    w.memories
        .get_mut_or_default(land)
        .set_choice("chosenType", ChoiceValue::CreatureType("Goblin".into()));
    let goblins = ManaRestriction::only_for(["ability:subtype:goblin"]);
    assert_eq!(limit(&w), Some(goblins));
}

/// A mode that gains `n` life.
fn mode(id: &str, n: i64) -> Value {
    json!({"id":id,"effect":[gain(json!({"LITERAL":n}))]})
}

/// REQ-CAST-001, REQ-DSL-010. CR 601.2b, 107.3a. X is the number of modes of a spell, and is chosen
/// first.
#[test]
fn req_cast_001_number_of_modes_is_x() {
    let set = json!({"min":0,"max":3,"xBound":"EXACT",
        "modes":[mode("a", 1), mode("b", 10), mode("c", 100)]});
    let mut w = main_phase();
    let held = put(
        &mut w,
        P1,
        ZoneKind::Hand,
        json!([{"kind":"SPELL","abilityId":"test.modes","effect":[],"modes":set}]),
    );
    face(&mut w, held).card_types = vec!["Sorcery".into()];
    face(&mut w, held).mana_cost = ManaCostDSL::parse("{X}").ok();
    refresh(&mut w);
    let from = w.permanents.ids()[0];
    for _ in 0..2 {
        w.mana_pool_mut(P1)
            .add(ManaUnit::new(ManaType::Green, from));
    }
    let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.cast(&request(held), c)?;
        w.resolve_host_top(c).map(|_| ())
    };
    let mut order = vec![];
    let done = answered(&w, step, |q| match &q.payload {
        ChoicePayload::ChooseCostsAndX { .. } => {
            order.push("x");
            Some(ChoiceResponse::ConfigureCosts {
                alternative: None,
                additional: vec![],
                x: Some(2),
                symbol_options: vec![],
                harmonize: None,
            })
        }
        ChoicePayload::ChooseModes { .. } => {
            order.push("modes");
            assert_eq!((q.min, q.max), (2, 2));
            Some(ChoiceResponse::SelectModes { modes: vec![0, 2] })
        }
        ChoicePayload::PayManaAndCosts { .. } => Some(ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        }),
        _ => None,
    });
    assert_eq!(order, ["x", "modes"]);
    assert_eq!(life(&done, P1), 121);
}

/// REQ-DSL-010, REQ-CORE-006. CR 603.3c. A trigger with modes chosen at random asks nobody, and
/// repeats its choice for the same seed.
#[test]
fn req_dsl_010_modes_at_random() {
    let mut w = main_phase();
    let trigger = json!({"kind":"TRIGGERED","abilityId":"test.random","modes":set_of_modes(),"effect":[],
        "trigger":{"mode":"EVENT","event":{"kind":"DRAWN","subject":me()}}});
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([trigger]));
    let draw = json!({"op":"DRAW","player":me(),"count":{"LITERAL":1}});
    let play = || {
        let (draw, ctx) = (draw.clone(), super::environment::context(P1, source));
        let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.instruction(c, &ctx, &op(draw.clone()))?;
            place(w, c)
        };
        answered(&w, step, |q| {
            assert!(!matches!(q.payload, ChoicePayload::ChooseModes { .. }));
            None
        })
    };
    let done = play();
    assert!(
        [31, 121, 130].contains(&life(&done, P1)),
        "{}",
        life(&done, P1)
    );
    assert_eq!(done.state_hash(), play().state_hash());
    for (key, value) in [
        ("min", json!(1)),
        ("random", json!(false)),
        ("xBound", json!("EXACT")),
    ] {
        let mut bad = set_of_modes();
        bad[key] = value;
        assert!(
            serde_json::from_value::<ModeSetAST>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

fn set_of_modes() -> Value {
    json!({"min":2,"max":2,"random":true,"modes":[mode("a", 1), mode("b", 10), mode("c", 100)]})
}

/// REQ-DSL-010, REQ-DSL-011. CR 701.38a. Each voter votes for a player other than themselves, and
/// the votes received count for each player.
#[test]
fn req_dsl_010_votes_received_by_each_player() {
    let mut w = main_phase();
    let source = put(&mut w, P1, ZoneKind::Battlefield, json!([]));
    let everyone = json!({"players":"ALL_PLAYERS"});
    let vote = json!({"op":"VOTE","voters":everyone,"voterBind":"$voter","store":"test.vote",
        "choice":{"chooser":me(),"kind":"PLAYER",
            "candidates":{"SELECTOR":{"op":"NOT",
                "condition":{"pred":"SAME_AS","ref":"BOUND","var":"$voter"}}}}});
    assert_eq!(serde_json::to_value(op(vote.clone())).unwrap(), vote);
    run(&mut w, source, vote);
    run(
        &mut w,
        source,
        json!({"op":"FOR_EACH","iterator":everyone,"bind":"$p","body":[
            {"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},
                "amount":{"MEMORY":"test.vote.received.$p"}}]}),
    );
    assert_eq!((life(&w, P1), life(&w, P2)), (19, 19));
    run(
        &mut w,
        source,
        gain(json!({"MEMORY":"test.vote.mostVotes"})),
    );
    assert_eq!(life(&w, P1), 20);
}

/// REQ-DSL-010, REQ-DSL-011. CR 701.38a. The objects with the most votes or tied for them; a voter
/// for "up to one" can pass.
#[test]
fn req_dsl_010_objects_with_the_most_votes() {
    let destroy = json!({"op":"DESTROY","objects":{"ref":"REMEMBERED","key":"test.vote.winners"}});
    let vote = json!({"op":"VOTE","voters":{"players":"ALL_PLAYERS"},"store":"test.vote",
        "choice":{"chooser":me(),"kind":"OBJECTS","min":{"LITERAL":0},"max":{"LITERAL":1},
            "candidates":{"SELECTOR":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}}}});
    for pass in [false, true] {
        let mut w = main_phase();
        let act = json!({"kind":"ACTIVATED","abilityId":"test.act",
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[vote, destroy]});
        let source = put(&mut w, P1, ZoneKind::Battlefield, json!([act]));
        let [a, b] = [0, 1].map(|_| put(&mut w, P2, ZoneKind::Battlefield, json!([])));
        let ctx = super::environment::context(P1, source);
        let (vote, destroy) = (op(vote.clone()), op(destroy.clone()));
        let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let mut ctx = ctx.clone();
            w.instruction(c, &ctx, &vote)?;
            w.install_links(&mut ctx);
            w.instruction(c, &ctx, &destroy)
        };
        let w = answered(&w, step, |q| {
            // CR 404.3. The order of the cards that go to one graveyard together.
            if matches!(q.payload, ChoicePayload::OrderCards { .. }) {
                return None;
            }
            assert_eq!(q.min, 0);
            let objects = match (q.chooser == P1, pass) {
                (true, _) => vec![a],
                (false, true) => vec![],
                (false, false) => vec![b],
            };
            Some(ChoiceResponse::SubmitObjectSelection { objects })
        });
        assert!(here(&w, source) && !here(&w, a));
        assert_eq!(here(&w, b), pass);
    }
}
