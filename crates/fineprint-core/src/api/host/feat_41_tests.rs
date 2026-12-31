// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Terms of permissions, costs for the next spell, what mana was spent on, and facts about costs and
//! casts (REQ-CAST-001, REQ-DSL-003). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::{EvalContext, Referent};
use crate::mana::{ManaType, ManaUnit};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::ValueExpressionAST;
use fineprint_dsl::mana::ManaCostDSL;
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

fn life(w: &World, p: PlayerId) -> i64 {
    w.game.player(p).unwrap().life()
}

fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

fn pay(q: &crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse> {
    matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| ChoiceResponse::PayCosts {
        auto_pay: true,
        methods: vec![],
        mana_abilities: vec![],
    })
}

fn cost(w: &mut World, id: ObjectId, mana: &str) {
    face(w, id).mana_cost = Some(ManaCostDSL::parse(mana).unwrap());
    live(w);
}

fn add_mana(w: &mut World, kind: ManaType, n: usize) {
    let source = w.permanents.ids()[0];
    for _ in 0..n {
        w.mana_pool_mut(P1).add(ManaUnit::new(kind, source));
    }
}

fn cast_of(object: ObjectId, face_index: u32, mode: &str) -> ChoiceResponse {
    ChoiceResponse::InitiateCast {
        object,
        face_index,
        cast_mode: mode.into(),
    }
}

fn offers(w: &World, id: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(id, 0, mode))
}

fn act(w: &World, action: ChoiceResponse) -> World {
    act_with(w, action, pay)
}

/// As [`act`], with the answers of `answer`.
fn act_with(
    w: &World,
    action: ChoiceResponse,
    answer: impl FnMut(&crate::choice::PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> World {
    let mut w = answered(
        w,
        move |w, c| w.try_take_action(P1, &action, c).map(|_| ()),
        answer,
    );
    live(&mut w);
    w
}

fn resolve(w: &mut World) {
    w.resolve_top(&mut ChoiceContext::auto_default()).unwrap();
    live(w);
}

fn law(kind: &str, more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":kind,"players":me()});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

fn add_counters(w: &mut World, id: ObjectId, kind: &str, n: i64) {
    run(
        w,
        id,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":kind,"count":{"LITERAL":n}}),
    );
}

fn activated(id: &str, cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":id,"cost":cost,"effect":effect}])
}

fn use_of(object: ObjectId, id: &str) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: id.into(),
    }
}

fn gain(amount: Value) -> Value {
    json!([{"op":"GAIN_LIFE","player":me(),"amount":amount}])
}

fn found(w: &World, source: ObjectId, test: Value) -> Vec<ObjectId> {
    let selector = json!({"zones":["BATTLEFIELD"],"pred":test["pred"]});
    let mut selector = selector;
    for (key, value) in test.as_object().unwrap() {
        selector[key] = value.clone();
    }
    let ast: fineprint_dsl::expr::ObjectSelectorAST =
        serde_json::from_value(selector.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), selector);
    let ctx = super::environment::context(P1, source);
    crate::interp::select_objects(w, &ctx, &ast).unwrap().items
}

fn tap_for(mana: &str) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],
        "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":mana}}]}])
}
fn exactly(amount: i64) -> Value {
    json!({"LITERAL":amount})
}

/// A permanent of P1 with an ability that triggers on `event`.
fn watch(w: &mut World, event: Value) {
    let watcher = put(w, P1, ZoneKind::Battlefield, "Enchantment");
    let ability = json!([{"kind":"TRIGGERED","abilityId":"test.watch",
        "trigger":{"mode":"EVENT","event":event},"effect":gain(exactly(1))}]);
    assert!(!refused("Enchantment", ability.clone()), "{ability}");
    set(w, watcher, ability);
}

/// How often abilities triggered that aren't on the stack yet, or are.
fn triggered(w: &World) -> usize {
    let on_stack = w
        .play
        .stack
        .iter()
        .filter(|e| matches!(e.kind, crate::resolve::EntryKind::Triggered(_)));
    w.play.waiting.len() + on_stack.count()
}

fn value(w: &World, source: ObjectId, raw: Value) -> i64 {
    let ast: ValueExpressionAST = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), raw);
    let ctx = super::environment::context(P1, source);
    crate::interp::eval_value(w, &ctx, &ast).unwrap()
}

/// P1 may cast `card`, which is in exile, on the terms `also`.
fn permit(w: &mut World, source: ObjectId, card: ObjectId, also: &str) {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(card)]);
    let step = json!({"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$it"},
        "who":me(),"duration":{"kind":"PERMANENT"},"alsoAs":also});
    run_as(w, &ctx, step);
    live(w);
}

fn resolved(law: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[law]})
}

/// REQ-CAST-001. CR 601.2f. A permission to cast a card can make that spell cost less.
#[test]
fn req_cast_001_spells_of_a_permission_cost_less() {
    for (also, less) in [
        ("CAST_ONLY:LESS_2", 2),
        ("PLAY:LESS_1", 1),
        ("CAST_ONLY:UNDAUNTED", 1),
        ("CAST_ONLY:AFFINITY_ARTIFACT", 3),
    ] {
        let (mut w, source) = main_phase();
        for _ in 0..3 {
            put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        }
        put(&mut w, P2, ZoneKind::Battlefield, "Artifact");
        let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
        cost(&mut w, card, "{4}");
        permit(&mut w, source, card, also);
        add_mana(&mut w, ManaType::Green, 3 - less);
        assert!(!offers(&w, card, "NORMAL"), "{also}");
        add_mana(&mut w, ManaType::Green, 1);
        let w = act(&w, cast_of(card, 0, "NORMAL"));
        assert_eq!(w.play.stack.len(), 1, "{also}");
        assert!(w.mana_pool(P1).is_empty(), "{also}");
    }
}

/// REQ-CAST-001. CR 601.3. A permission for the card only as a creature spell.
#[test]
fn req_cast_001_permission_for_a_creature_spell_only() {
    for (card_type, allowed) in [("Creature", true), ("Sorcery", false)] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, ZoneKind::Exile, card_type);
        cost(&mut w, card, "{0}");
        permit(&mut w, source, card, "CAST_ONLY:IF_CREATURE");
        assert_eq!(offers(&w, card, "NORMAL"), allowed, "{card_type}");
    }
}

/// REQ-CAST-001. CR 118.9. Another cost for the next spell that fits: whichever cost is paid for it,
/// the offer ends with it.
#[test]
fn req_cast_001_alternative_cost_for_the_next_spell() {
    let free = json!({"type":"RULE","kind":"ALT_COST_GRANT","keyword":"ALTERNATIVE","players":me(),
        "spells":{"zones":["STACK"],"pred":"IS_CREATURE"},"nextCast":true,
        "cost":[{"cost":"PAY_MANA","mana":"{0}"}]});
    let (mut w, source) = main_phase();
    let cards = ["Creature", "Creature", "Sorcery"].map(|t| put(&mut w, P1, ZoneKind::Hand, t));
    for id in cards {
        cost(&mut w, id, "{5}");
    }
    run(&mut w, source, resolved(free.clone()));
    live(&mut w);
    assert!(!offers(&w, cards[2], "ALTERNATIVE"));
    assert!(offers(&w, cards[1], "ALTERNATIVE"));
    let mut w = act(&w, cast_of(cards[0], 0, "ALTERNATIVE"));
    assert_eq!(w.play.stack.len(), 1);
    resolve(&mut w);
    assert!(!offers(&w, cards[1], "ALTERNATIVE"));
    assert!(refused("Creature", rule(free)), "nothing uses it up");
}

/// REQ-CAST-001. CR 118.9. A static permission for cards in exile, for life instead of mana.
#[test]
fn req_cast_001_exiled_cards_for_life_by_a_static_permission() {
    for (zone, kind) in [
        ("EXILE", ZoneKind::Exile),
        ("GRAVEYARD", ZoneKind::Graveyard),
    ] {
        let law = law(
            "CAST_PERMISSION",
            json!({"action":"CAST","zone":zone,"objects":{"zones":[zone],"pred":"IS_CREATURE"},
                "cost":[{"cost":"PAY_LIFE","amount":{"ATTR":{"ref":"BOUND","var":"$castSpell",
                    "attr":"MANA_VALUE"}}}]}),
        );
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, kind, "Creature");
        cost(&mut w, card, "{2}{G}");
        assert!(!refused("Enchantment", rule(law.clone())), "{zone}");
        set(&mut w, source, rule(law));
        add_mana(&mut w, ManaType::Green, 3);
        assert!(!offers(&w, card, "NORMAL"), "{zone}");
        let before = life(&w, P1);
        let w = act(&w, cast_of(card, 0, "ALTERNATIVE"));
        assert_eq!(w.play.stack.len(), 1, "{zone}");
        assert_eq!(life(&w, P1), before - 3, "{zone}");
    }
}

/// REQ-DSL-003. CR 701.25a. A card that surveilling put into a graveyard this turn, and no other.
#[test]
fn req_dsl_003_cards_put_into_a_graveyard_by_surveilling() {
    let (mut w, source) = main_phase();
    let test = json!({"zones":["GRAVEYARD"],"pred":"PUT_INTO_ZONE_THIS_TURN","cause":"SURVEIL"});
    let reads = gain(json!({"COUNT":test}));
    let ability = activated("test.use", json!([{"cost":"TAP_SOURCE"}]), reads);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Library, "Creature"));
    let key = "action.surveil.looked";
    for (card, looked) in cards.into_iter().zip([true, false]) {
        let mut ctx = super::environment::context(P1, source);
        ctx.bindings
            .insert("$it".into(), vec![Referent::Object(card)]);
        run_as(
            &mut w,
            &ctx,
            json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$it"},"toZone":"GRAVEYARD"}),
        );
        if looked {
            ctx.linked.insert(key.into(), vec![Referent::Object(card)]);
            let close = json!({"op":"PUT_ON_TOP_OR_BOTTOM","player":me(),
                "objects":{"zones":["LIBRARY"],"pred":"SAME_AS","ref":"REMEMBERED","key":key}});
            run_as(&mut w, &ctx, close);
        }
    }
    assert_eq!(value(&w, source, json!({"COUNT":test})), 1);
}

/// REQ-DSL-003. CR 106.12. How often a player tapped a land for mana this turn.
#[test]
fn req_dsl_003_lands_tapped_for_mana_this_turn() {
    let (mut w, source) = main_phase();
    let count = |who: Value| json!({"HISTORY":{"LANDS_TAPPED_FOR_MANA_THIS_TURN":{"player":who}}});
    let tapper = json!({"pred":"COMPARE","cmp":"GE",
        "lhs":count(json!({"ref":"AFFECTED"})),"rhs":exactly(1)});
    let lose = json!([{"op":"CHOOSE_FROM","choice":{"kind":"PLAYER","chooser":me(),
        "min":exactly(1),"max":exactly(1),"candidates":{"SELECTOR":tapper}},"bind":"$p",
        "body":[{"op":"LOSE_LIFE","player":{"ref":"BOUND","var":"$p"},"amount":exactly(1)}]}]);
    let ability = activated("test.use", json!([{"cost":"TAP_SOURCE"}]), lose);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    for kind in ["Land", "Artifact"] {
        let id = put(&mut w, P1, ZoneKind::Battlefield, kind);
        set(&mut w, id, tap_for("{G}"));
        w = act(&w, use_of(id, "test.tap"));
    }
    assert_eq!(value(&w, source, count(me())), 1);
    assert_eq!(value(&w, source, count(json!({"ref":"EACH_OPPONENT"}))), 0);
}

/// REQ-EVENT-002. CR 602.2b. Abilities by the mana spent and the loyalty removed to activate them.
#[test]
fn req_event_002_abilities_by_what_was_paid() {
    for (filter, price, mana) in [
        ("minManaSpent", json!([{"cost":"PAY_MANA","mana":"{2}"}]), 2),
        (
            "minLoyaltyRemoved",
            json!([{"cost":"LOYALTY","delta":exactly(-2)}]),
            0,
        ),
    ] {
        for (least, heard) in [(2, 1), (3, 0)] {
            let (mut w, _) = main_phase();
            let id = put(&mut w, P1, ZoneKind::Battlefield, "Luminary");
            add_counters(&mut w, id, "loyalty", 5);
            set(
                &mut w,
                id,
                activated("test.use", price.clone(), gain(exactly(1))),
            );
            watch(&mut w, json!({"kind":"ACTIVATED","filters":{filter:least}}));
            add_mana(&mut w, ManaType::Green, mana);
            let w = act(&w, use_of(id, "test.use"));
            assert_eq!(triggered(&w), heard, "{filter} {least}");
        }
    }
}

/// REQ-DSL-003. CR 107.4, 202.1. Different mana costs among permanents.
#[test]
fn req_dsl_003_different_mana_costs() {
    let (mut w, source) = main_phase();
    for mana in ["{1}{G}", "{1}{G}", "{2}"] {
        let id = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        cost(&mut w, id, mana);
    }
    let mine = json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    let raw = json!({"DISTINCT":{"attr":"MANA_COST","selector":mine}});
    assert_eq!(value(&w, source, raw), 2);
}

/// REQ-LAYER-001. CR 107.4. A creature grows by the white symbols in its own mana cost.
#[test]
fn req_layer_001_size_from_symbols_of_the_changed_object() {
    let (mut w, source) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    cost(&mut w, id, "{W}{W}{G}");
    let symbols = json!({"AGGREGATE":{"op":"SUM","attr":"MANA_SYMBOLS","color":{"name":"white"},
        "selector":{"zones":["BATTLEFIELD"],"pred":"SAME_AS","ref":"AFFECTED"}}});
    let grow = json!([{"kind":"STATIC","abilityId":"test.grow","effects":[{"type":"CHAR",
        "layer":"7c","affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
        "modification":{"op":"MODIFY_PT","power":symbols,"toughness":symbols}}]}]);
    assert!(!refused("Enchantment", grow.clone()));
    set(&mut w, source, grow);
    assert_eq!(
        crate::interp::InterpEnv::object(&w, id).unwrap().power,
        Some(4)
    );
}

/// REQ-CAST-001. CR 903.8. A tax in the command zone that is paid with life.
#[test]
fn req_cast_001_command_tax_in_life() {
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Command, "Creature");
    cost(&mut w, id, "{0}");
    let card = w.zones.object(id).unwrap().card;
    w.format = Arc::new(crate::format::leader());
    w.play.command.leaders.insert(card, P1);
    w.play.command.casts.insert(card, 2);
    assert!(!offers(&w, id, "NORMAL"));
    let tax = json!({"type":"RULE","kind":"ZONE_RULE","action":"COMMAND_TAX_IN_LIFE","amount":2});
    assert!(!refused("Creature", rule(tax.clone())));
    set(&mut w, id, rule(tax));
    let before = life(&w, P1);
    let w = act(&w, cast_of(id, 0, "NORMAL"));
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(life(&w, P1), before - 4);
}

/// REQ-DSL-003. CR 702.185a. A permanent whose spell was cast for its warp cost.
#[test]
fn req_dsl_003_permanent_cast_for_its_warp_cost() {
    for (mode, warped) in [("WARP", 1), ("NORMAL", 0)] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
        cost(&mut w, card, "{0}");
        set(
            &mut w,
            card,
            json!([{"kind":"KEYWORD","abilityId":"test.warp","keyword":"WARP",
                "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}}]),
        );
        let mut w = act(&w, cast_of(card, 0, mode));
        resolve(&mut w);
        let test = json!({"pred":"HAS_DESIGNATION","kind":"castForWarp"});
        assert_eq!(found(&w, source, test).len(), warped, "{mode}");
    }
}

/// REQ-DSL-010. CR 701.57c. The mana value of the discovered card.
#[test]
fn req_dsl_010_mana_value_of_the_discovered_card() {
    let (mut w, source) = main_phase();
    let raw = json!({"MEMORY":"discovered.manaValue"});
    let effect = json!([{"op":"DISCOVER","n":exactly(9)},
        {"op":"GAIN_LIFE","player":me(),"amount":raw}]);
    let ability = activated("test.use", json!([{"cost":"TAP_SOURCE"}]), effect);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    let card = put(&mut w, P1, ZoneKind::Library, "Creature");
    cost(&mut w, card, "{3}");
    let top = w.library(P1).first().copied();
    run(&mut w, source, json!({"op":"DISCOVER","n":exactly(9)}));
    let found = value(&w, source, raw);
    assert!(top != Some(card) || found == 3, "{found}");
}

/// REQ-EVENT-002. CR 702.167a. A creature exiled to pay for a craft ability, or otherwise.
#[test]
fn req_event_002_exiled_to_pay_for_craft() {
    let (mut w, source) = main_phase();
    let other = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    watch(
        &mut w,
        json!({"kind":"EXILED","filters":{"craftCost":true}}),
    );
    let ability = json!([{"kind":"KEYWORD","abilityId":"test.craft","keyword":"CRAFT",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}],"materials":[{"pred":"IS_CREATURE"}]}}]);
    face(&mut w, source).card_types = vec!["Artifact".into()];
    set(&mut w, source, ability);
    let ctx = super::environment::context(P1, other);
    run_as(
        &mut w,
        &ctx,
        json!({"op":"MOVE","objects":{"ref":"SELF"},"toZone":"EXILE"}),
    );
    assert_eq!(triggered(&w), 0);
    let name = w.activated_abilities(source, None)[0]
        .base
        .ability_id
        .clone();
    let w = act(&w, use_of(source, &name));
    assert!(triggered(&w) > 0);
}

/// REQ-CAST-001. CR 106.6, 202.1. What a spell or a cost is, for mana that can be spent only on it.
#[test]
fn req_cast_001_new_purposes_of_mana() {
    for tag in [
        "cost:disturb",
        "cost:cumulative-upkeep",
        "cost:morph",
        "special:manifest-up",
        "spell:not-in-starting-deck",
    ] {
        let mana = json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],
            "effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                "params":{"mana":"{G}","spendOnly":tag}}]}]);
        assert!(!refused("Artifact", mana), "{tag}");
    }
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let tags = |w: &World| PayState::purpose(w, P1, card).tags;
    let outside = tags(&w).contains("spell:not-in-starting-deck");
    assert_eq!(
        outside,
        !w.in_starting_deck(w.zones.object(card).unwrap().card)
    );
}

/// REQ-DSL-005. CR 702.148a. Different targets for the cleave cost and for every other cost.
#[test]
fn req_dsl_005_targets_by_the_cleave_cost() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, card, "{0}");
    let slot = |n: i64, when: &str, value: &str| {
        json!({"slot":n,"ifCost":when,"min":1,"max":1,
            "selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":value}}})
    };
    let spell = json!([
        {"kind":"KEYWORD","abilityId":"test.cleave","keyword":"CLEAVE",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}},
        {"kind":"SPELL","abilityId":"test.spell",
            "targets":[slot(0, "NOT_CLEAVED", "Artifact"), slot(1, "CLEAVED", "Creature")],
            "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}},
                {"op":"DESTROY","objects":{"ref":"TARGET","slot":1}}]}]);
    face(&mut w, source).card_types = vec!["Creature".into()];
    set(&mut w, card, spell);
    assert!(!offers(&w, card, "NORMAL"));
    assert!(offers(&w, card, "CLEAVE"));
}

/// REQ-ING-008. Malformed members are refused.
#[test]
fn req_ing_008_malformed_terms_are_refused() {
    let grant = |also: &str| {
        json!([{"kind":"SPELL","abilityId":"test.spell","effect":[
            {"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],"pred":"IS_CREATURE"},
                "who":me(),"duration":{"kind":"UNTIL_END_OF_TURN"},"alsoAs":also}]}])
    };
    assert!(!refused("Sorcery", grant("CAST_ONLY:LESS_2")));
    for wrong in [
        "CAST_ONLY:LESS_0",
        "CAST_ONLY:LESS_02",
        "CAST_ONLY:AFFINITY",
        "PLAY:IF_CREATURE",
        "CAST_WITHOUT_PAYING:LESS_1",
    ] {
        assert!(refused("Sorcery", grant(wrong)), "{wrong}");
    }
    for more in [
        json!({}),
        json!({"amount":0}),
        json!({"amount":2,"players":me()}),
    ] {
        let mut tax = json!({"type":"RULE","kind":"ZONE_RULE","action":"COMMAND_TAX_IN_LIFE"});
        for (key, value) in more.as_object().unwrap() {
            tax[key] = value.clone();
        }
        assert!(refused("Creature", rule(tax)), "{more}");
    }
    let history = json!({"HISTORY":{"LANDS_TAPPED_FOR_MANA_THIS_TURN":{}}});
    assert!(serde_json::from_value::<ValueExpressionAST>(history).is_err());
}
