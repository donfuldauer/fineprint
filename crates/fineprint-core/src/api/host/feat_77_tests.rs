// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Choices made in the open or as something enters, rules that an object keeps for others, and
//! triggers for each object in a state (REQ-EVENT-001, REQ-EVENT-002, REQ-LAYER-001). Synthetic
//! cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, PendingChoiceRequest, Status};
use crate::effects::{EffectHost, FlowHost};
use crate::events::{DamageTarget, GameEvent};
use crate::interp::{EvalContext, InterpEnv};
use crate::permanent::AttachTarget;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn about(source: ObjectId, id: ObjectId) -> EvalContext {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![crate::interp::Referent::Object(id)]);
    ctx
}

/// The permanents of a type, or those of one player.
fn permanents(card_type: &str, whose: Option<Value>) -> Value {
    let kind = json!({"pred":"HAS_CARD_TYPE","value":{"name":card_type}});
    match whose {
        None => json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":card_type}}),
        Some(p) => json!({"zones":["BATTLEFIELD"],"op":"AND",
            "conditions":[kind,{"pred":"CONTROLLED_BY","player":p}]}),
    }
}

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!({"type":"CHAR","layer":layer,"affected":affected,"modification":modification})
}

fn as_enters(affected: Value, filters: Value, ops: Value) -> Value {
    let mut matcher = json!({"event":"ENTERS","affected":affected});
    if !filters.is_null() {
        matcher["filters"] = filters;
    }
    json!([{"kind":"REPLACEMENT","abilityId":"test.enters","match":matcher,"replaceWith":ops}])
}

fn native(id: &str, params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

fn at_entry(effect: Value) -> Value {
    json!([{"kind":"TRIGGERED","abilityId":"test.come",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":itself()}},
        "effect":[effect]}])
}

fn has(w: &World, id: ObjectId, name: &str) -> bool {
    let view = InterpEnv::object(w, id).unwrap();
    let list = &view.characteristics.abilities;
    list.iter()
        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == name))
}

fn size(w: &World, id: ObjectId) -> (Option<i64>, Option<i64>) {
    let view = InterpEnv::object(w, id).unwrap();
    (view.power, view.toughness)
}

/// Says yes to what is no by default, and pays what can be paid.
fn agree(q: &PendingChoiceRequest) -> Option<ChoiceResponse> {
    if matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }) {
        return Some(ChoiceResponse::PayCosts {
            auto_pay: true,
            methods: vec![],
            mana_abilities: vec![],
        });
    }
    (q.default_on_timeout == ChoiceResponse::No).then_some(ChoiceResponse::Yes)
}

/// `id` enters under its owner's control. The object that it has become.
fn enter(
    w: &World,
    id: ObjectId,
    answer: impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> (World, ObjectId) {
    let card = w.zones.object(id).unwrap().card;
    let entry = GameEvent::ZoneChange {
        object: id,
        request: MoveRequest::new(ZoneKind::Battlefield),
        cause: ZoneChangeCause::Other,
    };
    let mut w = emitted(w, vec![entry], answer);
    live(&mut w);
    let id = w.zones.object_of_card(card).unwrap();
    (w, id)
}

fn emitted(
    w: &World,
    events: Vec<GameEvent>,
    answer: impl FnMut(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    answered(
        w,
        move |w, c| {
            w.emit(c, EventBatch::from_events(events.clone()))
                .map(|_| ())
        },
        answer,
    )
}

fn harm(w: &World, source: ObjectId, target: DamageTarget, amount: i64) -> GameEvent {
    GameEvent::Damage {
        source: Some(source),
        source_controller: w.live_controller(source),
        target,
        amount,
        combat: false,
    }
}

/// REQ-LAYER-001. CR 613.1f. Keywords of the creature cards in every graveyard.
#[test]
fn req_layer_001_keywords_of_cards_in_graveyards() {
    let cards = |zone: &str| json!({"zones":[zone],"pred":"IS_CREATURE"});
    let ability = |zone: &str| {
        rule(change(
            "6",
            itself(),
            json!({"op":"GAIN_KEYWORDS","cards":cards(zone),"keywords":["FLYING","REACH"]}),
        ))
    };
    assert!(!refused("Creature", ability("GRAVEYARD")));
    assert!(refused("Creature", ability("LIBRARY")));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability("GRAVEYARD"));
    let dead = put(&mut w, P2, ZoneKind::Graveyard, "Creature");
    assert!(!has(&w, source, "FLYING"));
    let flying = json!([{"kind":"KEYWORD","abilityId":"test.k","keyword":"FLYING"}]);
    set(&mut w, dead, flying);
    assert!(has(&w, source, "FLYING") && !has(&w, source, "REACH"));
}

/// REQ-LAYER-001. CR 607.2a. Only the triggered abilities of linked cards.
#[test]
fn req_layer_001_only_triggered_abilities_of_linked_cards() {
    const LINK: &str = "action.linked.exiled.test";
    let ability = |more: Value| {
        let mut m = json!({"op":"GAIN_LINKED_ACTIVATIONS","linkId":LINK});
        for (key, v) in more.as_object().unwrap() {
            m[key] = v.clone();
        }
        rule(change("6", itself(), m))
    };
    let (mut w, source) = main_phase();
    let donor = put(&mut w, P1, ZoneKind::Exile, "Artifact");
    let gain = json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}});
    let mut both = at_entry(gain.clone());
    let using = json!({"kind":"ACTIVATED","abilityId":"test.use",
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}],"effect":[gain]});
    both.as_array_mut().unwrap().push(using);
    set(&mut w, donor, both);
    let linked = crate::effects::Remembered::Objects(vec![donor]);
    let store = fineprint_dsl::effect::MemoryStore::Linked;
    w.remember(Some(source), LINK, store, linked).unwrap();
    let kinds = |w: &World| {
        let view = InterpEnv::object(w, source).unwrap();
        let list = &view.characteristics.abilities;
        let triggered = |a: &&AbilityAST| matches!(a, AbilityAST::Triggered(_));
        let count = list.iter().filter(triggered).count();
        (w.activated_abilities(source, None).len(), count)
    };
    set(&mut w, source, ability(json!({})));
    assert_eq!(kinds(&w), (1, 0));
    set(&mut w, source, ability(json!({"onlyTriggered":true})));
    assert_eq!(kinds(&w), (0, 1));
    for more in [
        json!({"onlyTriggered":false}),
        json!({"onlyTriggered":true,"andTriggered":true}),
        json!({"onlyTriggered":true,"oncePerTurn":true}),
    ] {
        assert!(refused("Artifact", ability(more.clone())), "{more}");
    }
}

/// REQ-DSL-013. CR 702.16c. Protection keeps what the controller of its giver has attached.
#[test]
fn req_dsl_013_protection_keeps_attachments_of_the_givers_controller() {
    let of_giver = json!({"ref":"CONTROLLER_OF","of":{"ref":"GRANT_SOURCE"}});
    let gives = rule(change(
        "6",
        json!({"ref":"ENCHANTED"}),
        json!({"op":"ADD_KEYWORD","keyword":"PROTECTION","params":{
            "from":[{"pred":"HAS_CARD_TYPE","value":{"name":"Enchantment"}}],
            "keepAttached":permanents("Enchantment", Some(of_giver))}}),
    ));
    assert!(!refused("Enchantment", gives.clone()));
    let mut chosen = gives.clone();
    chosen[0]["effects"][0]["modification"]["params"]["from"] =
        json!([{"pred":"HAS_COLOR","value":{"textToken":"chosenColor"}}]);
    assert!(!refused("Enchantment", chosen));
    // Nobody gives what an object has by itself.
    let mut own = gives.clone();
    own[0]["effects"][0]["affected"] = itself();
    assert!(refused("Enchantment", own));
    let (mut w, source) = main_phase();
    let host = AttachTarget::Permanent(source);
    let [giver, theirs] = [P1, P2].map(|p| {
        let aura = put(&mut w, p, ZoneKind::Battlefield, "Enchantment");
        face(&mut w, aura).subtypes = vec!["Aura".into()];
        w.permanents.attach(aura, host).unwrap();
        aura
    });
    set(&mut w, giver, gives);
    assert!(w.attachment_rules_allow(giver, host));
    assert!(!w.attachment_rules_allow(theirs, host));
}

/// REQ-EVENT-002. CR 603.2c. One trigger for each object that deals damage, however many it hurts.
#[test]
fn req_event_002_one_trigger_for_each_source_of_damage() {
    let ability = |kind: &str| {
        json!([{"kind":"TRIGGERED","abilityId":"test.hurt","trigger":{"mode":"EVENT",
            "event":{"kind":kind,"batch":"ONE_OR_MORE","batchBy":"SOURCE",
                "subject":permanents("Creature", Some(me()))}},
            "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}])
    };
    assert!(!refused("Enchantment", ability("DAMAGE_DEALT")));
    assert!(refused("Enchantment", ability("ATTACKS")));
    let (mut w, source) = main_phase();
    let watcher = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, watcher, ability("DAMAGE_DEALT"));
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let hurt = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let events = vec![
        harm(&w, source, DamageTarget::Player(P2), 1),
        harm(&w, source, DamageTarget::Object(hurt), 1),
        harm(&w, other, DamageTarget::Player(P2), 1),
    ];
    let before = w.play.waiting.len();
    let w = emitted(&w, events, |_| None);
    assert_eq!(w.play.waiting.len() - before, 2);
}

/// REQ-EVENT-002. CR 603.2c. Several kinds of looking for cards are one event of a group.
#[test]
fn req_event_002_kinds_of_searching_in_one_trigger() {
    let ability = |more: &str| {
        json!([{"kind":"TRIGGERED","abilityId":"test.seek","trigger":{"mode":"EVENT",
            "event":{"kind":"DISCOVERED","batch":"ONE_OR_MORE","subject":me(),
                "orKinds":["INVESTIGATED","SCRY","SURVEIL",more]}},
            "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}])
    };
    assert!(!refused("Enchantment", ability("SOUGHT")));
    assert!(refused("Enchantment", ability("ATTACKS")));
}

/// REQ-DSL-010. CR 101.4, 607.2d. Players choose in the open, and creatures follow the choice of
/// their controllers.
#[test]
fn req_dsl_010_words_chosen_in_the_open() {
    let step = |open: Value| {
        native(
            "native.choice.each",
            json!({"players":{"players":"ALL_PLAYERS"},"store":"side","open":open,
                "choice":{"chooser":me(),"kind":"MODE",
                    "candidates":{"ENUM":["hush","speak"]}}}),
        )
    };
    let chosen = |word: &str| json!({"MEMORY":format!("side.chose.{word}.$affected")});
    let mut abilities = rule(change(
        "7c",
        permanents("Creature", None),
        json!({"op":"MODIFY_PT","power":{"MATH":{"op":"MUL","lhs":{"LITERAL":3},
            "rhs":chosen("hush")}},"toughness":chosen("speak")}),
    ));
    let entry = json!([{"op":"INSTEAD","instructions":[step(json!(true))]}]);
    let entry = as_enters(itself(), Value::Null, entry);
    abilities
        .as_array_mut()
        .unwrap()
        .push(entry.as_array().unwrap()[0].clone());
    assert!(!refused("Enchantment", abilities.clone()));
    assert!(refused("Enchantment", at_entry(step(json!("yes")))));
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
    let old = size(&w, source);
    let card = put(&mut w, P1, ZoneKind::Hand, "Enchantment");
    set(&mut w, card, abilities);
    let (w, _) = enter(&w, card, |q| {
        assert!(!q.hidden);
        let modes = vec![u32::from(q.chooser == P2)];
        Some(ChoiceResponse::SelectModes { modes })
    });
    assert_eq!(size(&w, source), (old.0.map(|n| n + 3), old.1));
    assert_eq!(size(&w, theirs), (Some(2), Some(3)));
}

/// REQ-EVENT-001. CR 303.4f, 614.12a. What a permanent is attached to as it enters.
#[test]
fn req_event_001_enters_attached_to_a_chosen_creature() {
    let ability = |more: Value| {
        let mut choice = json!({"chooser":me(),"kind":"OBJECTS",
            "candidates":{"SELECTOR":permanents("Creature", Some(me()))}});
        for (key, v) in more.as_object().unwrap() {
            choice[key] = v.clone();
        }
        as_enters(
            itself(),
            Value::Null,
            json!([{"op":"CHOOSE","store":"attachedTo","choice":choice}]),
        )
    };
    assert!(!refused("Artifact", ability(json!({}))));
    assert!(refused("Artifact", ability(json!({"min":{"LITERAL":1}}))));
    let (mut w, _) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let gear = put(&mut w, P1, ZoneKind::Hand, "Artifact");
    face(&mut w, gear).subtypes = vec!["Equipment".into()];
    set(&mut w, gear, ability(json!({})));
    let (w, gear) = enter(&w, gear, |_| {
        Some(ChoiceResponse::SubmitObjectSelection {
            objects: vec![bear],
        })
    });
    let host = w.permanents.attached_to(gear);
    assert_eq!(host, Some(AttachTarget::Permanent(bear)));
}

/// REQ-DSL-010. CR 706.3. An offer that can change each of the dice once.
#[test]
fn req_dsl_010_offers_to_change_each_die() {
    let offer = |each: Value| {
        rule(
            json!({"type":"RULE","kind":"ZONE_RULE","action":"CHANGE_ROLL","eachRoll":each,
            "players":me(),"costs":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]}),
        )
    };
    assert!(!refused("Artifact", offer(json!(true))));
    assert!(refused("Artifact", offer(json!(false))));
    let (mut w, source) = main_phase();
    set(&mut w, source, offer(json!(true)));
    let before = life(&w, P1);
    let w = answered(
        &w,
        |w, c| {
            let mut results = [3, 5];
            w.offer_changed_rolls(c, P1, &mut results)?;
            assert_eq!(results, [4, 6]);
            Ok(())
        },
        agree,
    );
    assert_eq!(life(&w, P1), before - 2);
}

/// REQ-EVENT-001. CR 614.9. A player may have damage dealt to them instead.
#[test]
fn req_event_001_damage_redirected_if_the_player_wants() {
    let step = |live: bool| {
        let mut step = json!({"op":"REDIRECT_DAMAGE","from":permanents("Creature", None),
            "to":me(),"duration":{"kind":"UNTIL_END_OF_TURN"},"optional":true});
        if live {
            step["liveGroup"] = json!(true);
        }
        step
    };
    let read = |v: Value| serde_json::from_value::<Instruction>(v);
    assert_eq!(serde_json::to_value(op(step(true))).unwrap(), step(true));
    assert!(read(step(false)).is_err() || refused("Creature", at_entry(step(false))));
    let (mut w, source) = main_phase();
    let bear = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    run(&mut w, source, step(true));
    let before = life(&w, P1);
    for wanted in [false, true] {
        let hit = vec![harm(&w, source, DamageTarget::Object(bear), 1)];
        let mut asked = 0;
        let after = emitted(&w, hit, |_| {
            asked += 1;
            Some(if wanted {
                ChoiceResponse::Yes
            } else {
                ChoiceResponse::No
            })
        });
        assert_eq!(asked, 1);
        let marked = after.events.markers().damage(bear);
        assert_eq!(marked, i64::from(!wanted));
        assert_eq!(life(&after, P1), before - i64::from(wanted));
    }
}

/// REQ-EVENT-002. CR 603.8. A state trigger for each object that is in the state.
#[test]
fn req_event_002_state_trigger_for_each_object() {
    let marked = json!({"zones":["BATTLEFIELD"],"pred":"HAS_COUNTER","kind":"fuse",
        "cmp":"GE","value":{"LITERAL":2}});
    let ability = |trigger: Value| {
        json!([{"kind":"TRIGGERED","abilityId":"test.state","trigger":trigger,
            "effect":[{"op":"DESTROY","objects":it()}]}])
    };
    let good = ability(json!({"mode":"STATE","each":marked,"bind":"$it"}));
    assert!(!refused("Enchantment", good.clone()));
    assert!(refused(
        "Enchantment",
        ability(json!({"mode":"STATE","each":marked}))
    ));
    let (mut w, source) = main_phase();
    let watcher = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, watcher, good);
    let bears = [2, 1, 2].map(|n| {
        let bear = put(&mut w, P2, ZoneKind::Battlefield, "Creature");
        let step = json!({"op":"PUT_COUNTERS","objects":it(),"kind":"fuse","count":{"LITERAL":n}});
        run_as(&mut w, &about(source, bear), step);
        bear
    });
    let place = |w: &mut World| {
        w.place_triggers(&[P1, P2], &mut ChoiceContext::auto_default())
            .unwrap();
        w.play.stack.len()
    };
    assert_eq!(place(&mut w), 2);
    // Neither triggers again while its instance is on the stack.
    assert_eq!(place(&mut w), 2);
    for _ in 0..2 {
        w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    }
    let alive = bears.map(|b| w.permanents.get(b).is_some());
    assert_eq!(alive, [false, true, false]);
}

/// REQ-LAYER-003. CR 101.2. Other players can't gain control of some permanents.
#[test]
fn req_layer_003_control_that_others_cannot_gain() {
    let ban = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"PROHIBITION","action":"GAIN_CONTROL"});
        for (key, v) in more.as_object().unwrap() {
            law[key] = v.clone();
        }
        rule(law)
    };
    let kept = json!({"objects":permanents("Creature", Some(me()))});
    assert!(!refused("Enchantment", ban(kept.clone())));
    assert!(refused("Enchantment", ban(json!({}))));
    let (mut w, source) = main_phase();
    let law = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let step = json!({"op":"GAIN_CONTROL","objects":itself(),"player":{"ref":"EACH_OPPONENT"},
        "duration":{"kind":"PERMANENT"}});
    for (abilities, want) in [(ban(kept), P1), (json!([]), P2)] {
        set(&mut w, law, abilities);
        run(&mut w, source, step.clone());
        assert_eq!(w.live_controller(source), Some(want));
    }
}

/// REQ-EVENT-001. CR 614.12. What happens after an entry that met a condition before it.
#[test]
fn req_event_001_more_after_an_entry_that_met_a_condition() {
    let that = || json!({"ref":"THAT_PLAYER"});
    let count = |p: Value| json!({"COUNT":permanents("Land", Some(p))});
    let ops = json!([
        {"op":"MODIFY_EVENT","set":{"thenIf":{"pred":"COMPARE","cmp":"GE",
            "lhs":count(that()),"rhs":count(me())}}},
        {"op":"INSTEAD","instructions":[{"op":"SACRIFICE","player":that(),
            "selector":permanents("Land", Some(that())),"count":{"LITERAL":1}}]}]);
    let ability = as_enters(
        permanents("Land", None),
        json!({"controller":"OPPONENT"}),
        ops.clone(),
    );
    assert!(!refused("Enchantment", ability.clone()));
    assert!(refused(
        "Enchantment",
        as_enters(itself(), Value::Null, ops)
    ));
    for (mine, left) in [(1, 1), (2, 2)] {
        let (mut w, _) = main_phase();
        let law = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
        set(&mut w, law, ability.clone());
        for _ in 0..mine {
            put(&mut w, P1, ZoneKind::Battlefield, "Land");
        }
        let old = put(&mut w, P2, ZoneKind::Battlefield, "Land");
        let new = put(&mut w, P2, ZoneKind::Hand, "Land");
        let card = w.zones.object(new).unwrap().card;
        let (w, _) = enter(&w, new, |_| None);
        let new = w.zones.object_of_card(card).unwrap();
        let stays = |id: &&ObjectId| w.permanents.get(**id).is_some();
        assert_eq!([old, new].iter().filter(stays).count(), left);
    }
}

/// REQ-EVENT-001. CR 614.12a, 707.5. A copy of one of two cards, with counters for the other.
#[test]
fn req_event_001_counters_for_what_was_not_copied() {
    let exiled = json!({"zones":["EXILE"],"pred":"IS_CREATURE"});
    let others = json!({"zones":["EXILE"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$copied"}}]});
    let gain = json!({"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}});
    let first = json!({"op":"INSTEAD","instructions":[gain]});
    let copy = json!({"op":"COPY_ENTRY","selector":exiled});
    let grow = json!({"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","counterCount":1,
        "counterMultiplier":"VALUE",
        "counterValue":{"AGGREGATE":{"op":"SUM","attr":"POWER","selector":others}}}});
    let ability = |ops: Value| {
        let mut ability = as_enters(itself(), Value::Null, ops);
        ability[0]["tierHint"] = json!("COPY_ETB");
        ability
    };
    let good = ability(json!([first, copy, grow]));
    assert!(!refused("Creature", good.clone()));
    assert!(refused("Creature", ability(json!([copy, grow, first]))));
    let (mut w, _) = main_phase();
    let [model, other] = [5, 3].map(|n| {
        let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
        face(&mut w, card).power = Some(ValueExpressionAST::Literal(n));
        card
    });
    let shape = put(&mut w, P1, ZoneKind::Hand, "Creature");
    set(&mut w, shape, good);
    let before = life(&w, P1);
    let (w, shape) = enter(&w, shape, |q| {
        agree(q).or(Some(ChoiceResponse::SubmitObjectSelection {
            objects: vec![model],
        }))
    });
    assert_eq!(life(&w, P1), before + 1);
    assert!(w.zones.object(other).is_some());
    assert_eq!(w.events.markers().counter(shape, "+1/+1"), 3);
    assert_eq!(size(&w, shape), (Some(8), Some(5)));
}
