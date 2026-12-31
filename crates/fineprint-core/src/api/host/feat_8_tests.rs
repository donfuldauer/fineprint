// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Searches that say how a card enters, granted suspend, shared names and choices of payment
//! (REQ-DSL-010, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::silent_shapes::silent;
use super::*;
use crate::actions::ActionHost;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceSession, Status};
use crate::events::Phase;
use crate::interp::InterpEnv;
use crate::permanent::AttachTarget;
use fineprint_dsl::ability::{AbilityAST, CostAST};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::PredicateAST;
use serde_json::{Value, json};

fn op(v: Value) -> Instruction {
    serde_json::from_value(v).unwrap()
}

fn refused(v: Value) {
    assert!(
        serde_json::from_value::<Instruction>(v.clone()).is_err(),
        "{v}"
    );
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn owned(zone: &str) -> Value {
    json!({"zones":[zone],"pred":"OWNED_BY","player":me()})
}

fn face(w: &mut World, id: ObjectId) -> &mut fineprint_dsl::card::CardFaceDSL {
    let card = w.zones.object(id).unwrap().card;
    &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
}

fn set(w: &mut World, id: ObjectId, abilities: Value) {
    face(w, id).abilities = serde_json::from_value(abilities).unwrap();
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
}

/// A new card of `owner` in `zone`, named `name`.
fn put(w: &mut World, owner: PlayerId, zone: ZoneKind, name: &str) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    let mut def = defs().remove(0);
    def.faces[0].name = name.into();
    def.faces[0].mana_cost = fineprint_dsl::mana::ManaCostDSL::parse("{0}").ok();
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
        w.rebuild_statics().unwrap();
    }
    id
}

fn aura(w: &mut World, owner: PlayerId, name: &str, enchant: Value) -> ObjectId {
    let id = put(w, owner, ZoneKind::Library, name);
    let f = face(w, id);
    f.card_types = vec!["Enchantment".into()];
    f.subtypes = vec!["Aura".into()];
    (f.power, f.toughness) = (None, None);
    f.abilities = serde_json::from_value(json!([{"kind":"KEYWORD","abilityId":"test.enchant",
        "keyword":"ENCHANT","params":{"object":enchant}}]))
    .unwrap();
    id
}

/// A world in the first main phase of P1's turn, and P1's permanent, a 2/2 creature.
fn main_phase() -> (World, ObjectId) {
    let (mut w, source) = world(4, 1);
    w.game
        .stamp_object(source, crate::layers::StampReason::EntersZone)
        .unwrap();
    w.game.set_active_player(Some(P1)).unwrap();
    w.game.set_turn_number(1);
    w.begin_turn(P1).unwrap();
    w.begin_phase(Phase::PrecombatMain).unwrap();
    w.refresh_rules().unwrap();
    (w, source)
}

fn run(w: &mut World, source: ObjectId, step: Value) {
    let ctx = super::environment::context(P1, source);
    w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
        .unwrap();
    w.refresh_rules().unwrap();
}

/// `step` on `w`: a selection takes all it can, a choice of modes takes `mode`, a
/// cost is paid and an offer is taken.
fn answered(
    w: World,
    mode: Option<u32>,
    step: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt> + 'static,
) -> World {
    let mut session = ChoiceSession::start(w, step).unwrap();
    while let Some(q) = session.pending().cloned() {
        let mut answer = q.default_on_timeout.clone();
        match (&q.payload, &mut answer) {
            (
                ChoicePayload::SelectObjectsFromZone { candidates, .. },
                ChoiceResponse::SubmitObjectSelection { objects },
            ) => {
                let n = usize::try_from(q.max).unwrap().min(candidates.len());
                *objects = candidates[..n].to_vec();
            }
            (ChoicePayload::ChooseModes { .. }, ChoiceResponse::SelectModes { modes })
                if mode.is_some() =>
            {
                *modes = mode.into_iter().collect();
            }
            (ChoicePayload::PayManaAndCosts { .. }, answer) => {
                *answer = ChoiceResponse::PayCosts {
                    auto_pay: true,
                    methods: vec![],
                    mana_abilities: vec![],
                };
            }
            (_, answer @ ChoiceResponse::No) => *answer = ChoiceResponse::Yes,
            _ => {}
        }
        session.submit(q.request_id, answer).unwrap();
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not finished")
    };
    state.clone()
}

fn play(w: &World, source: ObjectId, mode: Option<u32>, step: Value) -> World {
    let step = op(step);
    let ctx = super::environment::context(P1, source);
    let mut w = answered(w.clone(), mode, move |w, c| w.instruction(c, &ctx, &step));
    w.refresh_rules().unwrap();
    w
}

fn cast(w: World, object: ObjectId) -> World {
    let action = ChoiceResponse::InitiateCast {
        object,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    answered(w, None, move |w, c| {
        w.try_take_action(P1, &action, c).map(|_| ())
    })
}

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn count(w: &World, zone: ZoneId) -> usize {
    w.zones.contents(zone).len()
}

fn search(to: &str, name: &str) -> Value {
    json!({"op":"SEARCH_LIBRARY","player":me(),"count":{"LITERAL":1},"toZone":to,
        "selector":{"zones":["LIBRARY"],"pred":"HAS_NAME","value":{"name":name}}})
}

fn with(mut step: Value, key: &str, value: Value) -> Value {
    step[key] = value;
    step
}

fn offered(w: &World, p: PlayerId, id: ObjectId) -> bool {
    w.cast_candidates(p).iter().any(|c| c.object == id)
}

/// REQ-DSL-010. CR 303.4g, 608.2h, 701.23. A card that is searched for enters with counters, or
/// attached to a permanent or a player; an Aura that can't be is not found.
#[test]
fn req_dsl_010_search_says_how_the_card_enters() {
    let (mut w, source) = main_phase();
    put(&mut w, P1, ZoneKind::Library, "Test Vessel");
    let step = with(
        search("BATTLEFIELD", "Test Vessel"),
        "entryCounters",
        json!({"charge":{"LITERAL":7}}),
    );
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    let after = play(&w, source, None, step);
    let new = *after.permanents.ids().last().unwrap();
    assert_ne!(new, source);
    let counters = InterpEnv::object(&after, new).unwrap().counters;
    assert_eq!(counters.get("charge"), Some(&7));

    let creature = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
    let land = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let on_source = AttachTarget::Permanent(source);
    for (name, enchant, host, want) in [
        (
            "Test Wrap",
            creature.clone(),
            json!({"ref":"SELF"}),
            Some(on_source),
        ),
        ("Test Moss", land, json!({"ref":"SELF"}), None),
        (
            "Test Hex",
            json!({"player":true}),
            json!({"ref":"EACH_OPPONENT"}),
            Some(AttachTarget::Player(P2)),
        ),
        ("Test Bind", creature, json!({"ref":"EACH_OPPONENT"}), None),
    ] {
        let mut w = w.clone();
        aura(&mut w, P1, name, enchant);
        let step = with(search("BATTLEFIELD", name), "attachedTo", host);
        let after = play(&w, source, None, step);
        let new = after
            .permanents
            .ids()
            .last()
            .copied()
            .filter(|&n| n != source);
        assert_eq!(new.is_some(), want.is_some(), "{name}");
        let host = new.and_then(|id| after.permanents.get(id).unwrap().attached_to());
        assert_eq!(host, want, "{name}");
    }
    let charge = json!({"charge":{"LITERAL":1}});
    refused(with(search("HAND", "A"), "entryCounters", charge));
    refused(with(search("BATTLEFIELD", "A"), "entryCounters", json!({})));
    refused(with(
        search("EXILE", "A"),
        "attachedTo",
        json!({"ref":"SELF"}),
    ));
}

/// REQ-DSL-010. CR 406.3, 701.23. A card exiled face down by a search is known to the searcher only.
#[test]
fn req_dsl_010_search_exiles_face_down() {
    let (mut w, source) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Library, "Test Secret");
    let card = w.zones.object(id).unwrap().card;
    let step = with(search("EXILE", "Test Secret"), "faceDown", json!(true));
    let after = play(&w, source, None, step.clone());
    let exiled = after.zones.object_of_card(card).unwrap();
    let object = after.zones.object(exiled).unwrap();
    assert_eq!(object.zone, ZoneId::Exile);
    assert!(object.face_down);
    refused(with(step.clone(), "faceDown", json!(false)));
    refused(with(step.clone(), "toZone", json!("HAND")));
    refused(with(step, "reveal", json!(true)));
}

/// REQ-DSL-014. CR 702.62. Suspend given to a card in exile counts down and casts the card.
#[test]
fn req_dsl_014_exiled_card_gains_suspend() {
    let (mut w, source) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Exile, "Test Later");
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$card".into(), vec![crate::interp::Referent::Object(id)]);
    let card = json!({"ref":"BOUND","var":"$card"});
    let gain = |params: Value| {
        json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
            {"type":"CHAR","layer":"6","affected":card,"modification":
                {"op":"ADD_KEYWORD","keyword":"SUSPEND","params":params}}]})
    };
    for step in [
        json!({"op":"PUT_COUNTERS","objects":card,"kind":"time","count":{"LITERAL":1}}),
        gain(json!({"countersOnly":true})),
    ] {
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op(step))
            .unwrap();
    }
    w.refresh_rules().unwrap();
    assert!(
        InterpEnv::object(&w, id)
            .unwrap()
            .keywords
            .contains("SUSPEND")
    );
    w.phase_triggers(fineprint_dsl::ability::StepId::Upkeep);
    assert_eq!(w.play.waiting.len(), 1);
    let check = |params: Value| {
        let node = json!({"kind":"KEYWORD","abilityId":"a","keyword":"SUSPEND","params":params});
        let AbilityAST::Keyword(k) = serde_json::from_value(node).unwrap() else {
            panic!("a keyword")
        };
        crate::keywords::check_instance(&k).is_ok()
    };
    assert!(check(json!({"countersOnly":true})));
    assert!(!check(json!({"countersOnly":true,"n":2})));
    assert!(!check(json!({"countersOnly":false})));
    assert!(!check(json!({"n":2})));
}

/// REQ-DSL-005. CR 201.2. One of several other objects is enough to share a name with.
#[test]
fn req_dsl_005_shares_a_name_with_any_of_a_group() {
    let (mut w, source) = main_phase();
    let shares = json!({"pred":"SHARES","attr":"NAME","withAny":owned("GRAVEYARD")});
    let pred: PredicateAST = serde_json::from_value(shares.clone()).unwrap();
    assert_eq!(serde_json::to_value(&pred).unwrap(), shares);
    let one = put(&mut w, P1, ZoneKind::Exile, "Test Twin");
    let shared = |w: &World| {
        let step = json!({"op":"GAIN_LIFE","player":me(),"amount":{"COUNT":
            with(shares.clone(), "zones", json!(["EXILE"]))}});
        let mut w = w.clone();
        run(&mut w, source, step);
        life(&w, P1) - 20
    };
    put(&mut w, P1, ZoneKind::Graveyard, "Test Other");
    put(&mut w, P2, ZoneKind::Graveyard, "Test Twin");
    assert_eq!(shared(&w), 0);
    put(&mut w, P1, ZoneKind::Graveyard, "Test Twin");
    assert_eq!(shared(&w), 1);
    assert!(w.zones.object(one).is_some());
    let mut both = shares.clone();
    both["with"] = json!({"ref":"SELF"});
    assert!(serde_json::from_value::<PredicateAST>(both).is_err());
}

/// REQ-DSL-010. CR 118.12a. "Unless they discard a card or pay life" asks which of the payable costs
/// is paid, and paying none runs the body.
#[test]
fn req_dsl_010_unless_one_of_several_costs() {
    let (w, source) = main_phase();
    let discard = json!({"cost":"DISCARD","selector":{"zones":["HAND"]},"count":{"LITERAL":1}});
    let pay = json!({"cost":"PAY_LIFE","amount":{"LITERAL":2}});
    let step = |cost: Value| {
        json!({"op":"UNLESS","payer":me(),"cost":cost,
            "body":[{"op":"LOSE_LIFE","player":me(),"amount":{"LITERAL":5}}]})
    };
    let one = json!({"cost":"PAY_ONE_OF","options":[discard, pay]});
    let state = |w: World| (life(&w, P1), count(&w, ZoneId::Hand(P1)));
    let go = |mode| state(play(&w, source, mode, step(json!([one]))));
    assert_eq!(go(None), (15, 1));
    assert_eq!(go(Some(0)), (20, 0));
    assert_eq!(go(Some(1)), (18, 1));
    refused(step(json!([one, pay])));
}

/// REQ-CAST-002. CR 601.3, 614.1c. A permission that ends with the next one of its source, and one
/// after which the permanent enters tapped.
#[test]
fn req_cast_002_permissions_that_end_or_tap() {
    let (mut w, source) = main_phase();
    let [a, b] = ["Test First", "Test Second"].map(|n| put(&mut w, P1, ZoneKind::Exile, n));
    let grant = |name: &str, key: &str| {
        let step = json!({"op":"PLAY_PERMISSION_GRANT","who":me(),
            "objects":{"zones":["EXILE"],"pred":"HAS_NAME","value":{"name":name}},
            "duration":{"kind":"PERMANENT"}});
        with(step, key, json!(true))
    };
    let mut next = w.clone();
    run(&mut next, source, grant("Test First", "untilNextGrant"));
    assert!(offered(&next, P1, a) && !offered(&next, P1, b));
    run(&mut next, source, grant("Test Second", "untilNextGrant"));
    assert!(!offered(&next, P1, a) && offered(&next, P1, b));

    for (keys, want) in [
        (vec!["entersTapped"], true),
        (vec!["entersTapped", "untilNextGrant"], false),
    ] {
        let mut w = w.clone();
        for key in keys {
            run(&mut w, source, grant("Test First", key));
        }
        let mut w = cast(w, a);
        assert_eq!(w.play.stack.len(), 1);
        w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
        let new = *w.permanents.ids().last().unwrap();
        assert_ne!(new, source);
        assert_eq!(w.permanents.get(new).unwrap().status().tapped, want);
        assert!(w.play.stack_enters_tapped.is_empty());
    }
    for key in ["untilNextGrant", "entersTapped"] {
        refused(with(grant("A", key), key, json!(false)));
    }
}

/// REQ-ING-008. `entersTapped` of a standing permission is read only with its limit of one a turn.
#[test]
fn req_ing_008_tapped_entry_of_a_standing_permission() {
    let rule = |once: bool| {
        let mut rule = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST",
            "zone":"GRAVEYARD","players":me(),"objects":owned("GRAVEYARD"),"entersTapped":true});
        if once {
            rule["onceOnYourTurn"] = json!(true);
        }
        json!([{"kind":"STATIC","abilityId":"test.play","effects":[rule]}])
    };
    let read = |v: Value| silent(&v[0], true);
    assert!(read(rule(true)).is_none());
    assert!(read(rule(false)).is_some());
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Test Return");
    set(&mut w, source, rule(true));
    assert!(offered(&w, P1, card));
    let mut w = cast(w, card);
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    let new = *w.permanents.ids().last().unwrap();
    assert_ne!(new, source);
    assert!(w.permanents.get(new).unwrap().status().tapped);
}

/// REQ-CAST-002. CR 608.2g. An effect lets another player cast a card.
#[test]
fn req_cast_002_another_player_casts() {
    let (mut w, source) = main_phase();
    put(&mut w, P2, ZoneKind::Exile, "Test Gift");
    let step = json!({"op":"CAST_FROM","caster":{"ref":"EACH_OPPONENT"},"withoutPaying":true,
        "objects":{"zones":["EXILE"],"pred":"HAS_NAME","value":{"name":"Test Gift"}}});
    assert_eq!(serde_json::to_value(op(step.clone())).unwrap(), step);
    let mut after = play(&w, source, None, step);
    assert_eq!(after.play.stack.len(), 1);
    after
        .resolve_top(&mut ChoiceContext::auto_default())
        .unwrap();
    let new = *after.permanents.ids().last().unwrap();
    assert_ne!(new, source);
    assert_eq!(InterpEnv::object(&after, new).unwrap().controller, Some(P2));
}

/// REQ-CAST-001. CR 118.3. A card that an opponent owns goes from exile to its owner's
/// graveyard as a cost.
#[test]
fn req_cast_001_card_from_exile_to_the_graveyard() {
    let (mut w, source) = main_phase();
    let cost: CostAST = serde_json::from_value(json!({"cost":"EXILE_TO_GRAVEYARD",
        "selector":{"zones":["EXILE"],"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}}}))
    .unwrap();
    let pay = |w: &mut World| {
        w.pay_cost_item_with_choices(&mut ChoiceContext::auto_default(), P1, source, &cost)
            .unwrap()
            .is_ok()
    };
    put(&mut w, P1, ZoneKind::Exile, "Test Mine");
    assert!(!pay(&mut w.clone()));
    put(&mut w, P2, ZoneKind::Exile, "Test Theirs");
    assert!(pay(&mut w));
    assert_eq!(count(&w, ZoneId::Graveyard(P2)), 1);
    assert_eq!(count(&w, ZoneId::Exile), 1);
}

/// REQ-LAYER-003. CR 607.2a, 613.1f. A condition on the keyword of a card exiled with the source.
#[test]
fn req_layer_003_keyword_of_a_linked_card() {
    let link = json!({"pred":"SAME_AS","ref":"LINKED","linkId":"action.linked.exiled.shared"});
    let has = |second: Value| {
        json!([{"kind":"STATIC","abilityId":"test.copy",
            "condition":{"pred":"COMPARE","cmp":"GE","rhs":{"LITERAL":1},"lhs":{"COUNT":
                {"zones":["EXILE"],"op":"AND","conditions":[link, second]}}},
            "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_KEYWORD","keyword":"FLYING"}}]}])
    };
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Test Bird");
    face(&mut w, card).abilities = serde_json::from_value(
        json!([{"kind":"KEYWORD","abilityId":"test.flying","keyword":"FLYING"}]),
    )
    .unwrap();
    let flies = |w: &World| {
        InterpEnv::object(w, source)
            .unwrap()
            .keywords
            .contains("FLYING")
    };
    let second = json!({"pred":"HAS_KEYWORD","keyword":"FLYING"});
    set(&mut w, source, has(second));
    assert!(!flies(&w));
    crate::effects::FlowHost::remember(
        &mut w,
        Some(source),
        "action.linked.exiled.shared",
        fineprint_dsl::effect::MemoryStore::Linked,
        crate::effects::Remembered::Objects(vec![card]),
    )
    .unwrap();
    w.rebuild_statics().unwrap();
    w.refresh_rules().unwrap();
    assert!(flies(&w));
}
