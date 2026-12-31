// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies that enter with more than the original has, links given to other objects, searches,
//! countered spells and conjured cards (REQ-DSL-010). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::choice::{ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, InterpEnv, ObjectView, Referent};
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn round_trip(v: &Value) {
    assert_eq!(serde_json::to_value(op(v.clone())).unwrap(), *v);
}

fn unreadable(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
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

fn change(layer: &str, affected: Value, modification: Value) -> Value {
    json!([{"kind":"STATIC","abilityId":"test.change","effects":[{"type":"CHAR","layer":layer,
        "affected":affected,"modification":modification}]}])
}

fn named(id: ObjectId) -> impl Fn(ObjectId) -> EvalContext {
    move |source| {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$it".into(), vec![Referent::Object(id)]);
        ctx
    }
}

fn it() -> Value {
    json!({"ref":"BOUND","var":"$it"})
}

fn digital(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params})
}

fn give(to: Value, objects: Value, link: &str) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.link.give","version":1,
        "params":{"to":to,"objects":objects,"linkId":link}})
}

fn view(w: &World, id: ObjectId) -> ObjectView {
    InterpEnv::object(w, id).unwrap()
}

fn zone(w: &World, card: CardId) -> ZoneId {
    let id = w.zones.object_of_card(card).unwrap();
    w.zones.object(id).unwrap().zone
}

fn card(w: &World, id: ObjectId) -> CardId {
    w.zones.object(id).unwrap().card
}

/// An ability that lets a creature enter as a copy of an artifact, with these members.
fn copying(more: Value) -> Value {
    let mut copy = json!({"op":"COPY_ENTRY","selector":{"zones":["BATTLEFIELD"],
        "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}});
    for (key, v) in more.as_object().unwrap() {
        copy[key] = v.clone();
    }
    json!([{"kind":"REPLACEMENT","abilityId":"test.copy","tierHint":"COPY_ETB",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},"replaceWith":[copy]}])
}

/// A 2/2 creature that entered as a copy of a 5/5 artifact creature with flying and two counters.
fn copied(more: Value) -> (World, ObjectId) {
    assert!(!refused("Creature", copying(more.clone())), "{more}");
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    let f = face(&mut w, relic);
    f.card_types.push("Creature".into());
    f.power = Some(ValueExpressionAST::Literal(5));
    f.toughness = Some(ValueExpressionAST::Literal(5));
    set(
        &mut w,
        relic,
        json!([{"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}]),
    );
    run_as(
        &mut w,
        &named(relic)(source),
        json!({"op":"PUT_COUNTERS","objects":it(),"kind":"charge","count":{"LITERAL":2}}),
    );
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let own = card(&w, held);
    set(&mut w, held, copying(more));
    let enter = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.put_onto_battlefield(c, P1, held).map(|_| ())
    };
    let w = answered(&w, enter, |_| None);
    let id = w.zones.object_of_card(own).unwrap();
    (w, id)
}

fn has(w: &World, id: ObjectId, keyword: &str) -> bool {
    let abilities = view(w, id).characteristics.abilities;
    abilities
        .iter()
        .any(|a| matches!(a, AbilityAST::Keyword(k) if k.keyword == keyword))
}

fn haste() -> Value {
    json!([{"kind":"KEYWORD","abilityId":"test.haste","keyword":"HASTE"}])
}

/// REQ-OBJ-002. CR 614.12, 707.9. A copy enters with the counters of what it copies.
#[test]
fn req_obj_002_entry_copy_with_the_counters() {
    let (w, id) = copied(json!({"copyCounters":true}));
    assert_eq!(view(&w, id).counters.get("charge"), Some(&2));
    let (w, id) = copied(json!({}));
    assert_eq!(view(&w, id).counters.get("charge"), None);
}

/// REQ-OBJ-002. CR 707.9c. A copy keeps the size of the object itself.
#[test]
fn req_obj_002_entry_copy_with_its_own_size() {
    let (w, id) = copied(json!({"except":{"power":"OWN","toughness":"OWN"}}));
    let seen = view(&w, id);
    assert_eq!((seen.power, seen.toughness), (Some(2), Some(2)));
    assert!(seen.characteristics.card_types.contains("Artifact"));
}

/// REQ-OBJ-002. CR 707.9. What a copy gains until end of turn ends then, and so does a copy that
/// lasts until end of turn.
#[test]
fn req_obj_002_entry_copy_for_this_turn() {
    let (mut w, id) = copied(json!({"gainsThisTurn":haste()}));
    assert!(has(&w, id, "HASTE") && has(&w, id, "FLYING"));
    w.end_of_turn_cleanup().unwrap();
    assert!(!has(&w, id, "HASTE") && has(&w, id, "FLYING"));
    let (mut w, id) = copied(json!({"thisTurn":true,"grants":haste()}));
    assert!(has(&w, id, "HASTE") && has(&w, id, "FLYING"));
    w.end_of_turn_cleanup().unwrap();
    assert!(!has(&w, id, "HASTE") && !has(&w, id, "FLYING"));
}

/// REQ-OBJ-002. CR 707.9. A copy token without a keyword, without the ability that makes it, and
/// with another starting loyalty.
#[test]
fn req_obj_002_copy_tokens_without_something() {
    let copy = |except: Value| json!({"op":"CREATE_COPY_TOKEN","of":it(),"except":except});
    let (mut w, source) = main_phase();
    let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    set(
        &mut w,
        relic,
        json!([{"kind":"KEYWORD","abilityId":"test.fly","keyword":"FLYING"}]),
    );
    let before = w.permanents.ids();
    let step = copy(json!({"withoutKeywords":["FLYING"],"startingLoyalty":1}));
    round_trip(&step);
    run_as(&mut w, &named(relic)(source), step);
    let new: Vec<_> = w.permanents.ids().into_iter().collect();
    let new: Vec<_> = new.into_iter().filter(|id| !before.contains(id)).collect();
    assert_eq!(new.len(), 1);
    assert!(!has(&w, new[0], "FLYING") && has(&w, relic, "FLYING"));
    let trigger = json!([{"kind":"TRIGGERED","abilityId":"test.enter",
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "effect":[{"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},
            "except":{"withoutThisAbility":true}}]}]);
    assert!(!refused("Creature", trigger));
}

/// REQ-DSL-010. CR 607.2a. An effect names cards for an ability of another object.
#[test]
fn req_dsl_010_links_given_to_another_object() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
    let gone = put(&mut w, P1, ZoneKind::Exile, "Creature");
    let left = card(&w, gone);
    let mut ctx = named(gone)(source);
    ctx.bindings
        .insert("$other".into(), vec![Referent::Object(other)]);
    let step = give(json!({"ref":"BOUND","var":"$other"}), it(), "test.link");
    round_trip(&step);
    run_as(&mut w, &ctx, step);
    let back = json!({"op":"MOVE","objects":{"ref":"LINKED","linkId":"test.link"},
        "toZone":"GRAVEYARD"});
    run(&mut w, source, back.clone());
    assert_eq!(zone(&w, left), ZoneId::Exile);
    run(&mut w, other, back);
    assert_eq!(zone(&w, left), ZoneId::Graveyard(P1));
    run(
        &mut w,
        source,
        give(json!({"ref":"SELF"}), json!({"ref":"SELF"}), "chosenObject"),
    );
    let memory = w.memories.get(source).unwrap();
    assert!(memory.choice("chosenObject").is_some());
}

fn search(more: Value) -> Value {
    let mut step = json!({"op":"SEARCH_LIBRARY","player":me(),"selector":{"pred":"IS_CREATURE"},
        "count":{"LITERAL":2},"toZone":"HAND","reveal":true});
    for (key, v) in more.as_object().unwrap() {
        step[key] = v.clone();
    }
    step
}

/// `w` after `step` of P1, in which each question picks the first `n` cards.
fn searched(w: &World, source: ObjectId, step: Value, n: usize) -> World {
    let ctx = super::environment::context(P1, source);
    let step = op(step);
    answered(
        w,
        move |w, c| w.instruction(c, &ctx, &step),
        move |q| match &q.payload {
            crate::choice::ChoicePayload::SelectObjectsFromZone { candidates } => {
                Some(ChoiceResponse::SubmitObjectSelection {
                    objects: candidates.iter().copied().take(n).collect(),
                })
            }
            _ => None,
        },
    )
}

/// REQ-ZONE-002. CR 208.1, 701.23b. The found cards have different powers, and a part of them stays
/// in the library.
#[test]
fn req_zone_002_search_for_different_powers() {
    let (mut w, source) = main_phase();
    let cards: Vec<_> = [7, 7, 8]
        .into_iter()
        .map(|n| {
            let id = put(&mut w, P1, ZoneKind::Library, "Creature");
            face(&mut w, id).power = Some(ValueExpressionAST::Literal(n));
            card(&w, id)
        })
        .collect();
    live(&mut w);
    let step = search(json!({"shares":"NO_POWER","count":{"LITERAL":9}}));
    let after = searched(&w, source, step, 1);
    let found = |n: usize| zone(&after, cards[n]) == ZoneId::Hand(P1);
    assert!(found(2) && (found(0) != found(1)));
    let split = search(
        json!({"shares":"NO_POWER","toZone":"LIBRARY","remainderZone":"HAND",
        "splitChooser":{"ref":"EACH_OPPONENT"}}),
    );
    round_trip(&split);
}

/// REQ-ZONE-002. CR 701.23b. A search of the library and the graveyard for different names, with an
/// opponent's split, and one for two cards or none.
#[test]
fn req_zone_002_split_searches() {
    let split = json!({"differentNames":true,"includeGraveyard":true,"toZone":"LIBRARY",
        "remainderZone":"BATTLEFIELD","splitChooser":{"ref":"EACH_OPPONENT"}});
    round_trip(&search(split));
    let pair = search(json!({"shares":"ALL_OR_NONE","differentNames":true,
        "remainderZone":"GRAVEYARD","splitChooser":{"ref":"EACH_OPPONENT"}}));
    round_trip(&pair);
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Library, "Creature");
    let hand = w.zones.contents(ZoneId::Hand(P1)).len();
    // All cards have one name, so there are no two cards to find.
    let mut relics = pair;
    relics["selector"] = json!({"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}});
    let after = searched(&w, source, relics, 0);
    assert_eq!(after.zones.contents(ZoneId::Hand(P1)).len(), hand);
}

/// REQ-ZONE-002. CR 101.2, 701.23. Another player makes the choices of a player who searches.
#[test]
fn req_zone_002_searches_that_an_opponent_controls() {
    let law = json!({"type":"RULE","kind":"ZONE_RULE","action":"CONTROL_SEARCHES",
        "players":{"ref":"EACH_OPPONENT"}});
    assert!(!refused("Creature", rule(law.clone())));
    let mut more = law.clone();
    more["optional"] = json!(true);
    assert!(refused("Creature", rule(more)));
    let (mut w, source) = main_phase();
    set(&mut w, source, rule(law));
    let master = |w: &World, p| crate::effects::EffectHost::search_master(w, p);
    assert_eq!((master(&w, P2), master(&w, P1)), (Some(P1), None));
}

/// REQ-DSL-010. CR 701.6a. A countered spell is put onto the battlefield, and an effect knows how
/// many spells and abilities it countered.
#[test]
fn req_dsl_010_countered_spells() {
    let step = json!({"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},
        "destination":"BATTLEFIELD"});
    round_trip(&step);
    let ability = json!([{"kind":"SPELL","abilityId":"test.counter",
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["STACK"]}}],"effect":[step]}]);
    assert!(!refused("Instant", ability));
    let (mut w, source) = main_phase();
    let foe = put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
    for id in [901, 902] {
        w.play.stack.push(StackEntry {
            id: ObjectId::new(id),
            controller: P2,
            owner: P2,
            source: Some(foe),
            kind: EntryKind::Activated,
            has_intervening_if: false,
            instructions: vec![],
            targets: vec![],
        });
    }
    let count = json!({"op":"GAIN_LIFE","player":me(),"amount":{"MEMORY":"gone.count"}});
    let all = json!({"op":"COUNTER_SPELL","abilities":true,"rememberSources":"gone",
        "objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}});
    let spell = json!([{"kind":"SPELL","abilityId":"test.all","effect":[all, count]}]);
    assert!(!refused("Instant", spell.clone()));
    set(&mut w, source, spell);
    let before = w.game.player(P1).unwrap().life();
    run(&mut w, source, all);
    run(&mut w, source, count);
    assert_eq!(w.game.player(P1).unwrap().life(), before + 2);
}

/// REQ-ZONE-002. CR 404.2. The cards of a graveyard are put in a random order.
#[test]
fn req_zone_002_graveyard_in_a_random_order() {
    let step = json!({"op":"NATIVE_EFFECT","id":"native.zone.reorder_graveyard","version":1,
        "params":{"random":true}});
    round_trip(&step);
    let (mut w, source) = main_phase();
    let mut cards: Vec<_> = (0..4)
        .map(|_| put(&mut w, P1, ZoneKind::Graveyard, "Artifact"))
        .collect();
    run(&mut w, source, step);
    let mut after = w.zones.contents(ZoneId::Graveyard(P1));
    after.sort_unstable();
    cards.sort_unstable();
    assert_eq!(after, cards);
}

/// REQ-FMT-004. CR 303.4f, 508.4, 607.2a. Conjured cards enter attached or attacking, and exiled
/// duplicates are linked to their source.
#[test]
fn req_fmt_004_conjured_cards_attached_attacking_and_linked() {
    let conjure = |more: Value| {
        let mut params = json!({"kind":"CONJURE","definition":"test.card","count":{"LITERAL":1}});
        for (key, v) in more.as_object().unwrap() {
            params[key] = v.clone();
        }
        let v: Result<crate::format::digital_2::Action, _> = serde_json::from_value(params);
        v.is_ok()
    };
    assert!(conjure(json!({"zone":"BATTLEFIELD","attachedTo":it()})));
    assert!(conjure(json!({"zone":"BATTLEFIELD_ATTACKING"})));
    assert!(!conjure(json!({"zone":"BATTLEFIELD","attached":it()})));
    let (mut w, source) = main_phase();
    w.format = Arc::new(crate::format::digital_1::preset());
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let exiled = w.zones.contents(ZoneId::Exile).len();
    let copy = digital(json!({"kind":"DUPLICATE","objects":it(),"zone":"EXILE",
        "linkId":"test.link"}));
    run_as(&mut w, &named(dead)(source), copy);
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), exiled + 1);
    let back = json!({"op":"MOVE","objects":{"ref":"LINKED","linkId":"test.link"},
        "toZone":"BATTLEFIELD"});
    run(&mut w, source, back);
    assert_eq!(w.zones.contents(ZoneId::Exile).len(), exiled);
}

/// REQ-EVENT-001. CR 614.12a. Counters for a revealed card or a permanent of that kind.
#[test]
fn req_event_001_counter_if_revealed_or_controlled() {
    let ability = json!([{"kind":"REPLACEMENT","abilityId":"test.reveal",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"+1/+1","counterCount":1,
            "counterIfRevealOrControl":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}}]}]);
    assert!(!refused("Creature", ability.clone()));
    for controlled in [false, true] {
        let (mut w, source) = main_phase();
        if controlled {
            put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        }
        let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
        let own = card(&w, held);
        set(&mut w, held, ability.clone());
        let step = json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD"});
        run_as(&mut w, &named(held)(source), step);
        let id = w.zones.object_of_card(own).unwrap();
        let got = view(&w, id).counters.get("+1/+1").copied().unwrap_or(0);
        assert_eq!(got, i64::from(controlled));
    }
}

/// REQ-DSL-010. CR 614.12, 710.2. A card returns flipped, or with counters if it is a creature.
#[test]
fn req_dsl_010_enters_flipped_or_with_counters_for_a_creature() {
    let back =
        |form: Value| json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD","enterAs":form});
    round_trip(&back(json!({"flipped":true})));
    let grow = back(json!({"countersIfCreature":{"+1/+1":{"LITERAL":1}}}));
    round_trip(&grow);
    for (kind, expected) in [("Creature", 1), ("Artifact", 0)] {
        let (mut w, source) = main_phase();
        let dead = put(&mut w, P1, ZoneKind::Graveyard, kind);
        let own = card(&w, dead);
        run_as(&mut w, &named(dead)(source), grow.clone());
        let id = w.zones.object_of_card(own).unwrap();
        let got = view(&w, id).counters.get("+1/+1").copied().unwrap_or(0);
        assert_eq!(got, expected, "{kind}");
    }
    let (mut w, source) = main_phase();
    let dead = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    let own = card(&w, dead);
    let id = w.zones.object(dead).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&id).unwrap();
    def.layout = fineprint_dsl::card::LayoutBehavior::Flip;
    let mut other = def.faces[0].clone();
    other.face_kind = fineprint_dsl::card::FaceKind::Flipped;
    def.faces.push(other);
    run_as(&mut w, &named(dead)(source), back(json!({"flipped":true})));
    let id = w.zones.object_of_card(own).unwrap();
    assert!(w.permanents.get(id).unwrap().status().flipped);
}

/// REQ-LAYER-001. CR 613.1f, 702.16. An object loses the protection from one quality only.
#[test]
fn req_layer_001_loses_protection_from_one_quality() {
    let color = |name: &str| json!({"pred":"HAS_COLOR","value":{"name":name}});
    let lose = change(
        "6",
        json!({"ref":"SELF"}),
        json!({"op":"REMOVE_KEYWORD","keyword":"PROTECTION","from":color("black")}),
    );
    assert!(!refused("Creature", lose.clone()));
    let (mut w, source) = main_phase();
    for (from, left) in [
        (json!([color("black")]), 0),
        (json!([color("black"), color("red")]), 1),
        (json!([color("red")]), 1),
    ] {
        let mut abilities = lose.clone();
        abilities
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"KEYWORD",
            "abilityId":"test.protect","keyword":"PROTECTION","params":{"from":from}}));
        set(&mut w, source, abilities);
        let kept = view(&w, source).characteristics.abilities;
        let kept: Vec<_> = kept
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Keyword(k) => k.params.as_ref()?.get("from")?.as_array(),
                _ => None,
            })
            .collect();
        assert_eq!(kept.len(), left);
        assert!(kept.iter().all(|from| **from == [color("red")]));
    }
}

/// REQ-DSL-009. Members with a wrong value are refused.
#[test]
fn req_dsl_009_malformed_shapes_are_refused() {
    for bad in [
        json!({"copyCounters":false}),
        json!({"thisTurn":1}),
        json!({"gainsThisTurn":[]}),
        json!({"except":{"power":"MINE"}}),
        json!({"except":{"withoutKeywords":[]}}),
        json!({"except":{"startingLoyalty":-1}}),
    ] {
        assert!(refused("Creature", copying(bad.clone())), "{bad}");
    }
    for bad in [
        json!({"flipped":false}),
        json!({"countersIfCreature":{}}),
        json!({"flipped":true,"subtypes":["Elf"]}),
    ] {
        unreadable(json!({"op":"MOVE","objects":it(),"toZone":"BATTLEFIELD","enterAs":bad}));
    }
    unreadable(search(json!({"shares":"NO_NAME"})));
    unreadable(search(json!({"shares":"NO_POWER","differentNames":true})));
}
