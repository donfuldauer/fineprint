// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spending tags, limits of X, one-shot permissions, costs that depend on the spell, and mana
//! abilities with instructions of their own (REQ-CAST-001, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::actions::ActionHost;
use crate::api::IRulesEngine;
use crate::casting::{CastKind, CastRequest, CastState, PayState};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::effects::FlowHost;
use crate::interp::{EvalContext, Referent, eval_value};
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

fn everyone() -> Value {
    json!({"players":"ALL_PLAYERS"})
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

fn request(object: ObjectId, mode: &str) -> CastRequest {
    CastRequest {
        caster: P1,
        object,
        kind: CastKind::Spell {
            face_index: 0,
            cast_mode: mode.into(),
        },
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

fn resolved(rule: Value) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
        "effects":[rule]})
}

fn mana(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})
}

/// REQ-DSL-012. CR 715.2. Only a card with an Adventure has one.
#[test]
fn req_dsl_012_cards_with_an_adventure() {
    let (mut w, source) = main_phase();
    let [plain, story] = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Exile, "Creature"));
    let card = w.zones.object(story).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
    let mut half = def.faces[0].clone();
    half.face_kind = fineprint_dsl::card::FaceKind::Adventure;
    half.card_types = vec!["Sorcery".into()];
    half.subtypes = vec!["Adventure".into()];
    (half.power, half.toughness) = (None, None);
    def.faces.push(half);
    def.layout = fineprint_dsl::card::LayoutBehavior::Adventurer;
    live(&mut w);
    let selector = json!({"zones":["EXILE"],"pred":"HAS_ADVENTURE"});
    let ast: fineprint_dsl::expr::ObjectSelectorAST =
        serde_json::from_value(selector.clone()).unwrap();
    assert_eq!(serde_json::to_value(&ast).unwrap(), selector);
    let ctx = super::environment::context(P1, source);
    let found = crate::interp::select_objects(&w, &ctx, &ast).unwrap().items;
    assert!(found.contains(&story) && !found.contains(&plain));
}

/// REQ-CAST-001. CR 106.6. Mana for expensive spells, for costs with {C}, and for spells that come
/// from elsewhere or belong to another player.
#[test]
fn req_cast_001_more_spending_tags() {
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let found = put(&mut w, P2, ZoneKind::Exile, "Creature");
    cost(&mut w, held, "{3}{G}");
    cost(&mut w, found, "{C}{4}");
    let restriction = |params: Value| {
        let Instruction::NativeEffect(call) = op(mana(params)) else {
            panic!("a call");
        };
        World::mana_restriction(&call, false)
    };
    for (tag, first, second) in [
        ("spell:mv-ge:5", false, true),
        ("spell:mv-ge:4", true, true),
        ("cost:has-c", false, true),
        ("spell:nonhand", false, true),
        ("spell:not-owned", false, true),
    ] {
        let only = restriction(json!({"mana":"{C}","spendOnly":tag}));
        let only = only.unwrap().unwrap();
        for (id, allowed) in [(held, first), (found, second)] {
            let purpose = PayState::purpose(&w, P1, id);
            assert_eq!(only.allows(&purpose), allowed, "{tag}");
        }
    }
    for tag in [
        "spell:mv-ge:0",
        "spell:mv-ge:21",
        "spell:mv-ge:04",
        "spell:mv-ge:",
    ] {
        assert!(restriction(json!({"mana":"{C}","spendOnly":tag})).is_err());
    }
    assert!(restriction(json!({"mana":"{C}","spendOnly":"special:unlock"})).is_ok());
}

/// REQ-DSL-015. CR 608.2h. An ability reads how many counters its cost removed.
#[test]
fn req_dsl_015_number_of_counters_removed_as_a_cost() {
    let (mut w, source) = main_phase();
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[
        {"cost":"REMOVE_COUNTERS","kind":"charge","amount":{"LITERAL":2},"from":{"ref":"SELF"}}],
        "effect":[{"op":"GAIN_LIFE","player":me(),
            "amount":{"MEMORY":"cost.object.countersRemoved"}}]}]);
    assert!(!refused("Creature", ability.clone()));
    set(&mut w, source, ability);
    run(
        &mut w,
        source,
        json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":{"LITERAL":3}}),
    );
    let before = life(&w, P1);
    let mut w = act(
        &w,
        ChoiceResponse::Activate {
            object: source,
            ability_id: "test.use".into(),
        },
    );
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 2);
}

/// REQ-DSL-015. CR 608.2h. A spell reads a color and a supertype of the sacrificed permanent.
#[test]
fn req_dsl_015_color_and_supertype_of_the_sacrificed_permanent() {
    for key in ["color.green", "type.legendary"] {
        let test = json!({"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":format!("cost.object.sacrificed.{key}")},
            "rhs":{"LITERAL":1}});
        let ability = json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[
            {"cost":"SACRIFICE","count":{"LITERAL":1},"selector":{"zones":["BATTLEFIELD"],
                "op":"AND","conditions":[{"pred":"IS_LAND"},
                    {"pred":"CONTROLLED_BY","player":me()}]}}],
            "effect":[{"op":"IF","cond":test,"then":[
                {"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":3}}]}]}]);
        for fits in [true, false] {
            let (mut w, source) = main_phase();
            let lost = put(&mut w, P1, ZoneKind::Battlefield, "Land");
            if fits {
                let f = face(&mut w, lost);
                f.color_indicator = fineprint_dsl::card::ColorBitmask::new(16);
                f.supertypes = vec!["Legendary".into()];
            }
            set(&mut w, source, ability.clone());
            let before = life(&w, P1);
            let action = ChoiceResponse::Activate {
                object: source,
                ability_id: "test.use".into(),
            };
            let mut w = act(&w, action);
            resolve(&mut w);
            assert_eq!(life(&w, P1) - before, if fits { 3 } else { 0 }, "{key}");
        }
    }
}

/// REQ-DSL-015. CR 602.1, 603.7a, 605.3b. An instruction after the mana reads how often the ability
/// has been activated this turn.
#[test]
fn req_dsl_015_mana_ability_that_counts_its_activations() {
    let (mut w, source) = main_phase();
    let later = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"trigger":{
        "mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
        "effect":[{"op":"SACRIFICE","player":me(),"selector":{"ref":"SELF"},
            "count":{"LITERAL":1}}]});
    let ability = json!([{"kind":"ACTIVATED","abilityId":"test.mana","isManaAbility":true,
        "cost":[{"cost":"PAY_LIFE","amount":{"LITERAL":1}}],"effect":[
            mana(json!({"mana":"{B}","player":me()})),
            {"op":"IF","cond":{"pred":"COMPARE","cmp":"GE",
                "lhs":{"MEMORY":"ability.activationThisTurn.test.mana"},"rhs":{"LITERAL":2}},
                "then":[later]}]}]);
    set(&mut w, source, ability);
    let count = |w: &World| {
        let ctx = super::environment::context(P1, source);
        let key = ValueExpressionAST::Memory("ability.activationThisTurn.test.mana".into());
        eval_value(w, &ctx, &key).unwrap()
    };
    for n in 1..=2 {
        w = answered(
            &w,
            move |w, c| {
                w.activate_mana_atomically(c, P1, source, "test.mana", None)?
                    .map(|_| ())
                    .map_err(|e| failure(format!("{e:?}")))
            },
            pay,
        );
        assert_eq!(count(&w), n);
        assert_eq!(w.mana_pool(P1).count(ManaType::Black), n as usize);
        assert_eq!(
            w.play.hooks.flow.delayed.registrations().len(),
            usize::from(n == 2)
        );
    }
}

/// REQ-CAST-001. CR 601.3b. The next spell of the turn uses the timing up.
#[test]
fn req_cast_001_timing_for_the_next_spell_only() {
    let (mut w, source) = main_phase();
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Hand, "Creature"));
    for id in cards {
        cost(&mut w, id, "{0}");
    }
    let law = json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"CAST","timing":"INSTANT",
        "players":me(),"nextCast":true});
    run(&mut w, source, resolved(law.clone()));
    live(&mut w);
    let kept = |w: &World| {
        w.play
            .rules
            .applying(fineprint_dsl::ability::RuleKind::TimingPermission, P1)
            .filter(|e| e.modification.params.contains_key("nextCast"))
            .count()
    };
    assert_eq!(kept(&w), 1);
    let w = act(&w, cast_of(cards[0], 0, "NORMAL"));
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(kept(&w), 0);
    assert!(refused("Creature", rule(law)), "nothing uses it up");
}

/// REQ-CAST-001. CR 601.3. Once each turn, a spell from the top of the library.
#[test]
fn req_cast_001_one_spell_from_the_library_each_turn() {
    let (mut w, source) = main_phase();
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Library, "Creature"));
    for id in cards {
        cost(&mut w, id, "{0}");
    }
    let law = |more: &str| {
        rule(
            json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
            "zone":"LIBRARY","oncePerTurn":more,
            "objects":{"zones":["LIBRARY"],"pred":"IS_CREATURE"}}),
        )
    };
    assert!(!refused("Creature", law("EACH")));
    assert!(refused("Creature", law("OFTEN")));
    set(&mut w, source, law("EACH"));
    let open = |w: &World| -> Vec<ObjectId> {
        let all = w.zones.contents(ZoneId::Library(P1));
        all.into_iter()
            .filter(|id| offers(w, *id, "NORMAL"))
            .collect()
    };
    let top = open(&w);
    assert!(!top.is_empty());
    let mut w = act(&w, cast_of(top[0], 0, "NORMAL"));
    resolve(&mut w);
    assert!(open(&w).is_empty(), "the permission is used up");
}

/// REQ-CAST-001. CR 702.138a. The cost of escape contains the mana cost of the card.
#[test]
fn req_cast_001_escape_for_the_mana_cost_and_more() {
    let escape = |cost: Value| {
        json!([{"kind":"KEYWORD","abilityId":"test.escape","keyword":"ESCAPE",
            "params":{"costFromMana":true,"cost":cost}}])
    };
    let life = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":2}}]);
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Graveyard, "Creature");
    face(&mut w, card).abilities = serde_json::from_value(escape(life.clone())).unwrap();
    cost(&mut w, card, "{G}");
    let before = self::life(&w, P1);
    assert!(!offers(&w, card, "ESCAPE"), "the mana is missing");
    add_mana(&mut w, ManaType::Green, 1);
    let w = act(&w, cast_of(card, 0, "ESCAPE"));
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(self::life(&w, P1), before - 2);
    assert_eq!(w.mana_pool(P1).count(ManaType::Green), 0);
    let twice = json!([{"cost":"PAY_MANA","mana":"{1}"}]);
    assert!(refused("Creature", escape(twice)));
}

fn exile_grant(w: &mut World, source: ObjectId, card: ObjectId, also: &str) {
    let mut ctx = super::environment::context(P1, source);
    ctx.bindings
        .insert("$it".into(), vec![Referent::Object(card)]);
    w.instruction(
        &mut ChoiceContext::auto_default(),
        &ctx,
        &op(
            json!({"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$it"},
            "who":me(),"duration":{"kind":"UNTIL_END_OF_TURN"},"alsoAs":also}),
        ),
    )
    .unwrap();
    live(w);
}

/// REQ-CAST-001. CR 118.9. A spell cast for life equal to its mana value.
#[test]
fn req_cast_001_exiled_card_for_life_equal_to_its_mana_value() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    cost(&mut w, card, "{2}{G}");
    exile_grant(&mut w, source, card, "CAST_PAYING_LIFE");
    assert!(!offers(&w, card, "NORMAL"));
    let before = life(&w, P1);
    let w = act(&w, cast_of(card, 0, "PAYING_LIFE"));
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(life(&w, P1), before - 3);
    let unknown = json!([{"kind":"SPELL","abilityId":"test.spell","effect":[
        {"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],"pred":"IS_CREATURE"},
            "who":me(),"duration":{"kind":"UNTIL_END_OF_TURN"},"alsoAs":"CAST_PAYING_HALF"}]}]);
    assert!(refused("Sorcery", unknown));
}

/// REQ-CAST-001. CR 715.3a. A card that may only be cast as an Adventure.
#[test]
fn req_cast_001_exiled_card_as_an_adventure() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
    cost(&mut w, card, "{0}");
    let id = w.zones.object(card).unwrap().card;
    let def = Arc::make_mut(&mut w.defs).get_mut(&id).unwrap();
    let mut half = def.faces[0].clone();
    half.face_kind = fineprint_dsl::card::FaceKind::Adventure;
    half.card_types = vec!["Sorcery".into()];
    half.subtypes = vec!["Adventure".into()];
    (half.power, half.toughness) = (None, None);
    def.faces.push(half);
    def.layout = fineprint_dsl::card::LayoutBehavior::Adventurer;
    exile_grant(&mut w, source, card, "CAST_AS_ADVENTURE");
    let actions = w.priority_actions(P1);
    assert!(!actions.contains(&cast_of(card, 0, "NORMAL")));
    assert!(actions.contains(&cast_of(card, 1, "NORMAL")));
}

fn x_rule(more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
        "objects":{"ref":"SELF"}});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    json!([{"kind":"STATIC","abilityId":"test.x","functionsIn":["STACK"],"effects":[law]}])
}

/// REQ-CAST-001. CR 107.3a, 601.2b. A spell bounds its X and says which mana may pay for it.
#[test]
fn req_cast_001_limits_of_x() {
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{X}{R}");
    add_mana(&mut w, ManaType::Red, 1);
    add_mana(&mut w, ManaType::Black, 5);
    let range = |w: &World| w.cost_spec(&request(card, "NORMAL"), &[]).x_range;
    let set_rule = |w: &mut World, more: Value| {
        face(w, card).abilities = serde_json::from_value(x_rule(more)).unwrap();
        live(w);
    };
    assert_eq!(range(&w), Some((0, 6)), "all the mana there is");
    set_rule(&mut w, json!({"xMin":2,"xMax":{"LITERAL":3}}));
    assert_eq!(range(&w), Some((2, 3)));
    assert!(offers(&w, card, "NORMAL"), "a limit is no prohibition");
    set_rule(&mut w, json!({"xMin":60}));
    assert!(!offers(&w, card, "NORMAL"), "X can't be 60");
    // Only one color pays for X.
    let paid = |color: &str| {
        let mut w = w.clone();
        set_rule(&mut w, json!({"xMin":1,"xOnly":color}));
        offers(&w, card, "NORMAL")
    };
    assert!(paid("B"));
    assert!(!paid("G"));
}

/// REQ-ING-008. A rule about X that play doesn't read is refused.
#[test]
fn req_ing_008_malformed_limits_of_x() {
    for more in [
        json!({"xMin":0}),
        json!({"xMin":1,"action":"PLAY_LAND"}),
        json!({"xMin":1,"action":"ACTIVATE"}),
        json!({"xMin":1,"ability":"test.other"}),
        json!({"xOnly":"C"}),
        json!({"xMin":1,"players":everyone()}),
    ] {
        assert!(refused("Creature", x_rule(more.clone())), "{more}");
    }
    assert!(!refused("Creature", x_rule(json!({"xMin":1}))));
}

/// REQ-CAST-001. CR 106.6, 614.12. A creature that the mana is spent on enters with a counter.
#[test]
fn req_cast_001_mana_that_adds_a_counter_to_a_creature() {
    let (mut w, _) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    let ability = |benefit: &str| {
        json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
            "cost":[{"cost":"TAP_SOURCE"}],"effect":[
                mana(json!({"mana":"{G}","player":me(),"spellBenefit":benefit}))]}])
    };
    assert!(!refused("Artifact", ability("creature_counter")));
    assert!(refused("Artifact", ability("creature_counters")));
    set(&mut w, land, ability("creature_counter"));
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    // The land is tapped first. Then the mana in the pool pays.
    let mut w = act_with(&w, cast_of(card, 0, "NORMAL"), |q| match &q.payload {
        ChoicePayload::PayManaAndCosts {
            auto_pay: false, ..
        } => Some(ChoiceResponse::PayCosts {
            auto_pay: false,
            methods: vec![],
            mana_abilities: vec![(land, "test.tap".into())],
        }),
        _ => pay(q),
    });
    assert_eq!(w.play.stack.len(), 1);
    let known = w.permanents.ids();
    resolve(&mut w);
    let now = w.permanents.ids();
    let new = now.iter().find(|id| !known.contains(id)).unwrap();
    assert_eq!(w.events.markers().counter(*new, "+1/+1"), 1);
}

/// REQ-CAST-001. CR 118.9, 202.3. The price of a card on top of the library is life equal to its
/// mana value.
#[test]
fn req_cast_001_library_card_for_life_equal_to_its_mana_value() {
    let value = |var: &str| json!({"ATTR":{"ref":"BOUND","var":var,"attr":"MANA_VALUE"}});
    let law = |var: &str| {
        rule(
            json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
            "zone":"LIBRARY","cost":[{"cost":"PAY_LIFE","amount":value(var)}]}),
        )
    };
    assert!(!refused("Creature", law("$castSpell")));
    assert!(refused("Creature", law("$other")));
    let (mut w, source) = main_phase();
    for id in w.zones.contents(ZoneId::Library(P1)) {
        cost(&mut w, id, "{3}{G}");
    }
    let card = put(&mut w, P1, ZoneKind::Library, "Creature");
    cost(&mut w, card, "{3}{G}");
    set(&mut w, source, law("$castSpell"));
    let before = life(&w, P1);
    let actions = w.priority_actions(P1);
    let action = actions
        .into_iter()
        .find(|a| {
            matches!(a, ChoiceResponse::InitiateCast { object, .. }
            if w.zones.object(*object).is_some_and(|o| o.zone == ZoneId::Library(P1)))
        })
        .expect("a price in life");
    let w = act(&w, action);
    assert_eq!(w.play.stack.len(), 1);
    assert_eq!(life(&w, P1), before - 4);
}

/// REQ-CAST-001. CR 601.3. A resolved permission for one spell among several cards.
#[test]
fn req_cast_001_one_spell_among_the_exiled_cards() {
    let (mut w, source) = main_phase();
    let cards = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Exile, "Creature"));
    for id in cards {
        cost(&mut w, id, "{0}");
    }
    let law = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
        "zone":"EXILE","limit":1,"objects":{"zones":["EXILE"],"pred":"IS_CREATURE"}});
    assert!(refused("Creature", rule(law.clone())), "nothing counts it");
    run(&mut w, source, resolved(law));
    live(&mut w);
    assert!(cards.iter().all(|id| offers(&w, *id, "NORMAL")));
    let mut w = act(&w, cast_of(cards[0], 0, "NORMAL"));
    resolve(&mut w);
    assert!(!offers(&w, cards[1], "NORMAL"), "the permission is used up");
}

/// REQ-CAST-001. CR 601.2f. A reduction for spells from the cards that the source has exiled reads
/// the spell itself.
#[test]
fn req_cast_001_reduction_that_reads_the_spell() {
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{3}{G}");
    let power = json!({"ATTR":{"ref":"BOUND","var":"$castSpell","attr":"POWER"}});
    set(
        &mut w,
        source,
        rule(
            json!({"type":"RULE","kind":"COST_REDUCTION","action":"CAST","players":me(),
            "genericAmount":power}),
        ),
    );
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!offers(&w, card, "NORMAL"));
    add_mana(&mut w, ManaType::Colorless, 1);
    assert!(offers(&w, card, "NORMAL"), "the 2/2 costs {{1}}{{G}}");
}

/// REQ-ING-008. CR 118.7. A reduction of the cost of one keyword is refused for other keywords.
#[test]
fn req_ing_008_reductions_for_one_keyword() {
    let law = |keyword: &str, more: Value| {
        let mut law = json!({"type":"RULE","kind":"COST_REDUCTION","players":me(),
            "costKeyword":keyword,"genericAmount":{"LITERAL":2}});
        for (key, value) in more.as_object().unwrap() {
            law[key] = value.clone();
        }
        rule(law)
    };
    for keyword in ["DASH", "BUYBACK", "UNLOCK"] {
        assert!(!refused("Creature", law(keyword, json!({}))), "{keyword}");
    }
    assert!(refused("Creature", law("ECHO", json!({}))));
    assert!(refused(
        "Creature",
        law("DASH", json!({"kind":"COST_INCREASE"}))
    ));
    // It changes no other cost.
    let (mut w, source) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{2}{G}");
    set(&mut w, source, law("DASH", json!({})));
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!offers(&w, card, "NORMAL"));
    face(&mut w, card).abilities = serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"test.dash","keyword":"DASH",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{2}{G}"}]}}]))
    .unwrap();
    live(&mut w);
    assert!(offers(&w, card, "DASH"));
    assert!(!offers(&w, card, "NORMAL"));
}

/// REQ-CAST-001. CR 607.2a, 702.66a. The cards exiled with delve are exiled with the permanent.
#[test]
fn req_cast_001_cards_exiled_with_delve() {
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    face(&mut w, card).abilities = serde_json::from_value(json!([
        {"kind":"KEYWORD","abilityId":"test.delve","keyword":"DELVE","linkIds":["paid"]}]))
    .unwrap();
    cost(&mut w, card, "{2}");
    let fuel = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Graveyard, "Artifact"));
    let mut w = act_with(&w, cast_of(card, 0, "NORMAL"), |q| {
        matches!(q.payload, ChoicePayload::PayManaAndCosts { .. }).then(|| {
            ChoiceResponse::PayCosts {
                auto_pay: false,
                methods: vec![(0, fuel.to_vec())],
                mana_abilities: vec![],
            }
        })
    });
    assert_eq!(w.play.stack.len(), 1);
    let known = w.permanents.ids();
    resolve(&mut w);
    let now = w.permanents.ids();
    let new = *now.iter().find(|id| !known.contains(id)).unwrap();
    let mut ctx = super::environment::context(P1, new);
    w.install_links(&mut ctx);
    let linked: fineprint_dsl::expr::ReferenceAST =
        serde_json::from_value(json!({"ref":"LINKED","linkId":"paid"})).unwrap();
    let found = crate::interp::resolve_reference(&w, &ctx, &linked).unwrap();
    assert_eq!(found.items.len(), 2);
}

/// REQ-CORE-004. CR 406.3. A permission for face-down exiled cards shows them to its player only.
#[test]
fn req_core_004_face_down_exiled_cards_with_a_permission() {
    let law = |more: Value| {
        let mut law = json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","players":me(),
            "zone":"EXILE","faceDown":true,"objects":{"ref":"LINKED","linkId":"kept"}});
        for (key, value) in more.as_object().unwrap() {
            law[key] = value.clone();
        }
        rule(law)
    };
    for more in [
        json!({"faceDown":false}),
        json!({"zone":"GRAVEYARD"}),
        json!({"objects":{"zones":["EXILE"],"pred":"IS_CREATURE"}}),
    ] {
        assert!(refused("Creature", law(more.clone())), "{more}");
    }
    let (mut w, source) = main_phase();
    let [linked, other] = [(); 2].map(|()| {
        let id = put(&mut w, P2, ZoneKind::Library, "Creature");
        cost(&mut w, id, "{0}");
        let mut request = MoveRequest::new(ZoneKind::Exile);
        request.face_down = true;
        w.zones.move_object(&mut w.ids, id, request).unwrap().new
    });
    w.remember(
        Some(source),
        "kept",
        fineprint_dsl::effect::MemoryStore::Linked,
        crate::effects::Remembered::Objects(vec![linked]),
    )
    .unwrap();
    let knows = |w: &World, p, id| w.play.knowledge.can_identify(&w.zones, p, id) == Ok(true);
    let offered = |w: &World, id| w.cast_candidates(P1).iter().any(|c| c.object == id);
    live(&mut w);
    assert!(!knows(&w, P1, linked) && !offered(&w, linked));
    let mut open = w.clone();
    set(&mut open, source, law(json!({})));
    assert!(knows(&open, P1, linked) && offered(&open, linked));
    assert!(
        !knows(&open, P2, linked),
        "only the player of the permission"
    );
    assert!(!knows(&open, P1, other) && !offered(&open, other));
}

/// REQ-DSL-004. CR 122.1. The counters of all players together.
#[test]
fn req_dsl_004_counters_of_all_players() {
    let (mut w, source) = main_phase();
    for (p, kind, n) in [(P1, "energy", 2), (P2, "poison", 3)] {
        w.game.player_mut(p).unwrap().set_counter(kind, n);
    }
    let ctx = super::environment::context(P1, source);
    let key = ValueExpressionAST::Memory("game.playerCounters".into());
    assert_eq!(eval_value(&w, &ctx, &key).unwrap(), 5);
}

/// REQ-DSL-012. CR 602.1a. A trigger for abilities with {T} in their costs.
#[test]
fn req_dsl_012_activations_that_tap_the_source() {
    for (cost, more) in [
        (json!({"cost":"TAP_SOURCE"}), 1),
        (json!({"cost":"PAY_LIFE","amount":{"LITERAL":1}}), 0),
    ] {
        let (mut w, source) = main_phase();
        let relic = put(&mut w, P1, ZoneKind::Battlefield, "Artifact");
        set(
            &mut w,
            relic,
            json!([{"kind":"ACTIVATED","abilityId":"test.use","cost":[cost],
                "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]),
        );
        set(
            &mut w,
            source,
            json!([{"kind":"TRIGGERED","abilityId":"test.watch","trigger":{"mode":"EVENT",
                "event":{"kind":"ACTIVATED","subject":{"zones":["BATTLEFIELD"]},
                    "filters":{"tapInCost":true}}},
                "effect":[{"op":"GAIN_LIFE","player":me(),"amount":{"LITERAL":1}}]}]),
        );
        let w = act(
            &w,
            ChoiceResponse::Activate {
                object: relic,
                ability_id: "test.use".into(),
            },
        );
        assert_eq!(w.play.waiting.len() + w.play.stack.len(), 1 + more);
    }
}
