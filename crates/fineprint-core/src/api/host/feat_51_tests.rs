// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What mana does for the spell it pays for, keywords and prices given to spells, mana abilities that
//! trigger or produce something else, and facts about costs and decks (REQ-CAST-001, REQ-CAST-004,
//! REQ-DSL-003). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::{CastState, CostHost, PayState};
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

/// Mana for P1 with the benefit `text` for the spell that it pays for.
fn helpful_mana(w: &mut World, text: &str) {
    let source = w.permanents.ids()[0];
    let Instruction::NativeEffect(call) = op(json!({"op":"NATIVE_EFFECT","id":"native.mana.add",
        "version":1,"params":{"mana":"{G}","spellBenefit":text}}))
    else {
        panic!("a call");
    };
    let rider = World::mana_benefit(&call).unwrap();
    let mut unit = ManaUnit::new(ManaType::Green, source);
    unit.riders.push(rider);
    w.mana_pool_mut(P1).add(unit);
}

fn plus_counters(w: &World, id: ObjectId) -> i64 {
    let view = crate::interp::InterpEnv::object(w, id).unwrap();
    view.counters.get("+1/+1").copied().unwrap_or(0)
}

/// The permanent that the card of `id` is now.
fn permanent_of(w: &World, card: CardId) -> ObjectId {
    let id = w.zones.object_of_card(card).unwrap();
    assert_eq!(w.zones.object(id).unwrap().zone, ZoneId::Battlefield);
    id
}

/// REQ-CAST-004. CR 106.6. Mana that gives the creature a counter and hexproof for a while.
#[test]
fn req_cast_004_mana_for_a_counter_and_hexproof() {
    let made = json!([{"kind":"ACTIVATED","abilityId":"test.tap","isManaAbility":true,
        "cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add",
        "version":1,"params":{"mana":"{G}","spellBenefit":"creature_counter_hexproof:elf"}}]}]);
    assert!(!refused("Artifact", made));
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    let card = w.zones.object(held).unwrap().card;
    cost(&mut w, held, "{G}");
    helpful_mana(&mut w, "creature_counter_hexproof");
    let mut w = act(&w, cast_of(held, 0, "NORMAL"));
    resolve(&mut w);
    let id = permanent_of(&w, card);
    assert_eq!(plus_counters(&w, id), 1);
    let hexproof = json!({"pred":"HAS_KEYWORD","keyword":"HEXPROOF"});
    assert_eq!(found(&w, id, hexproof), [id]);
}

/// REQ-CAST-004. CR 903.8. Mana that gives a leader a counter for each cast from the command zone.
#[test]
fn req_cast_004_mana_for_counters_on_a_leader() {
    for (own, counters) in [(true, 3), (false, 0)] {
        let (mut w, _) = main_phase();
        let held = put(&mut w, P1, ZoneKind::Command, "Creature");
        let card = w.zones.object(held).unwrap().card;
        cost(&mut w, held, "{G}");
        w.format = Arc::new(crate::format::leader());
        w.play.command.leaders.insert(card, P1);
        w.play.command.casts.insert(card, 2);
        let mut w = if own {
            add_mana(&mut w, ManaType::Green, 4);
            helpful_mana(&mut w, "leader_counters");
            act(&w, cast_of(held, 0, "NORMAL"))
        } else {
            let other = put(&mut w, P1, ZoneKind::Hand, "Creature");
            cost(&mut w, other, "{G}");
            helpful_mana(&mut w, "leader_counters");
            act(&w, cast_of(other, 0, "NORMAL"))
        };
        resolve(&mut w);
        let id = *w.zones.contents(ZoneId::Battlefield).last().unwrap();
        assert_eq!(plus_counters(&w, id), counters);
    }
}

/// REQ-DSL-003. CR 107.4h. Mana from snow sources of a color that the spell has.
#[test]
fn req_dsl_003_snow_mana_of_the_colors_of_a_spell() {
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let mut history = crate::memory::SpellHistory::default();
    for (key, n) in [
        (("green", "snow"), 2),
        (("green", ""), 4),
        (("red", "snow"), 8),
    ] {
        history
            .mana_spent
            .insert((key.0.to_owned(), key.1.to_owned()), n);
    }
    w.memories.get_mut_or_default(id).set_spell_history(history);
    let spent = json!({"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF",
        "source":"snowOfItsColors"}}});
    cost(&mut w, id, "{0}");
    assert_eq!(value(&w, id, spent.clone()), 0);
    cost(&mut w, id, "{G}");
    assert_eq!(value(&w, id, spent), 2);
}

/// REQ-TRIG-001. CR 602.2b. Which mana paid for an activated ability.
#[test]
fn req_trig_001_ability_paid_with_mana_from_a_treasure() {
    let (mut w, source) = main_phase();
    set(
        &mut w,
        source,
        activated(
            "test.gain",
            json!([{"cost":"PAY_MANA","mana":"{G}"}]),
            gain(exactly(1)),
        ),
    );
    watch(
        &mut w,
        json!({"kind":"ACTIVATED","filters":{"manaFrom":"treasure"}}),
    );
    for treasure in [false, true] {
        let mut w = w.clone();
        let mut unit = ManaUnit::new(ManaType::Green, source);
        if treasure {
            unit.riders
                .push(crate::mana::ManaRider::new("manaFrom.treasure"));
        }
        w.mana_pool_mut(P1).add(unit);
        let w = act(&w, use_of(source, "test.gain"));
        assert_eq!(triggered(&w), usize::from(treasure));
    }
}

/// REQ-TRIG-001. CR 702.119a. A permanent sacrificed for the emerge cost of a spell.
#[test]
fn req_trig_001_sacrificed_for_emerge() {
    let own = json!([{"kind":"TRIGGERED","abilityId":"test.own",
        "trigger":{"mode":"EVENT","event":{"kind":"SACRIFICED","subject":{"ref":"SELF"},
            "filters":{"emergeCost":true}}},"effect":gain(exactly(1))}]);
    assert!(!refused("Creature", own.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, own);
    let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, held, "{9}");
    set(
        &mut w,
        held,
        json!([{"kind":"KEYWORD","abilityId":"test.e","keyword":"EMERGE",
            "params":{"cost":{"cost":"PAY_MANA","mana":"{0}"}}}]),
    );
    let after = act(&w, cast_of(held, 0, "EMERGE"));
    assert_eq!(triggered(&after), 1);
    run(
        &mut w,
        source,
        json!({"op":"SACRIFICE","player":me(),"selector":{"ref":"SELF"},"count":exactly(1)}),
    );
    assert_eq!(triggered(&w), 0);
}

/// REQ-DSL-010. CR 607.2a, 702.138a. An escape ability with a link to the cards exiled for it.
#[test]
fn req_dsl_010_cards_exiled_for_a_linked_escape_cost() {
    let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","count":exactly(1),
        "selector":{"zones":["GRAVEYARD"],"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}});
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    for linked in [false, true] {
        let mut escape = json!([{"kind":"KEYWORD","abilityId":"test.e","keyword":"ESCAPE",
            "params":{"cost":[{"cost":"PAY_MANA","mana":"{0}"},exile]}}]);
        if linked {
            escape[0]["linkIds"] = json!(["escaped"]);
        }
        assert!(!refused("Creature", escape.clone()), "{escape}");
        set(&mut w, card, escape);
        let mut w = w.clone();
        let spell = w.put_on_stack(&crate::casting::CastRequest {
            caster: P1,
            object: card,
            kind: crate::casting::CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        });
        let item = serde_json::from_value(exile.clone()).unwrap();
        w.begin_linked_cost(spell, &item);
        assert_eq!(w.play.links.crafting.contains_key(&spell), linked);
    }
}

/// REQ-FMT-002. CR 903.4. A leader that allows cards of any color identity.
#[test]
fn req_fmt_002_cards_of_any_color_identity() {
    let allows = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_IDENTITY",
        "anyIdentity":[{"types":["Creature"],"minManaValue":7},
            {"types":["Land"],"supertypes":["Basic"]}]}),
    );
    assert!(!refused("Creature", allows.clone()));
    let effects: Vec<fineprint_dsl::ability::StaticEffect> =
        serde_json::from_value(allows[0]["effects"].clone()).unwrap();
    let [fineprint_dsl::ability::StaticEffect::Rule(rule)] = effects.as_slice() else {
        panic!("a rule");
    };
    let exceptions = crate::format::stated_identity_exceptions(rule).unwrap();
    let mut face = defs().remove(0).faces.remove(0);
    for (mana, types, supertypes, allowed) in [
        ("{7}", "Creature", None, true),
        ("{6}", "Creature", None, false),
        ("{7}", "Sorcery", None, false),
        ("{0}", "Land", Some("Basic"), true),
        ("{0}", "Land", None, false),
    ] {
        face.mana_cost = ManaCostDSL::parse(mana).ok();
        face.card_types = vec![types.into()];
        face.supertypes = supertypes.map(str::to_owned).into_iter().collect();
        assert_eq!(exceptions.iter().any(|e| e.admits(&face)), allowed);
    }
}

/// REQ-CAST-001. CR 601.2b. Two printed costs that can each be paid any number of times.
#[test]
fn req_cast_001_printed_costs_paid_any_number_of_times() {
    let price = |id: &str, name: &str, mana: &str| {
        json!({"kind":"STATIC","abilityId":id,"functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"ADDITIONAL_COST_REQUIRE","keyword":format!("ADDITIONAL.{id}"),
            "optional":true,"repeatable":true,"costInstance":format!("repeatable.{name}"),
            "cost":[{"cost":"PAY_MANA","mana":mana}]}]})
    };
    let paid = |name: &str| json!({"MEMORY":format!("costPaid.repeatable.{name}")});
    let card = json!([price("test.a", "red", "{R}"), price("test.b", "green", "{G}"),
        {"kind":"SPELL","abilityId":"test.s","effect":[
            {"op":"GAIN_LIFE","player":me(),"amount":paid("red")},
            {"op":"GAIN_LIFE","player":me(),"amount":paid("green")}]}]);
    assert!(!refused("Sorcery", card.clone()));
    let (mut w, _) = main_phase();
    let held = put(&mut w, P1, ZoneKind::Hand, "Sorcery");
    cost(&mut w, held, "{0}");
    set(&mut w, held, card);
    add_mana(&mut w, ManaType::Red, 2);
    add_mana(&mut w, ManaType::Green, 1);
    let before = life(&w, P1);
    let mut w = act_with(&w, cast_of(held, 0, "NORMAL"), |q| {
        let mut answer = q.default_on_timeout.clone();
        if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
            // Red, green, and red once more.
            *additional = vec![0, 1, 2];
            return Some(answer);
        }
        pay(q)
    });
    assert!(w.mana_pool(P1).is_empty());
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 3);
}

/// REQ-CAST-001. CR 701.4a. A card in exile can be chosen, if the cost names that zone.
#[test]
fn req_cast_001_behold_among_exiled_cards() {
    for (zones, count) in [
        (json!(["HAND", "BATTLEFIELD"]), 0),
        (json!(["HAND", "BATTLEFIELD", "EXILE"]), 1),
    ] {
        let price = json!([{"cost":"BEHOLD","exile":false,
            "selector":{"zones":zones,"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]);
        let ability = activated("test.b", price.clone(), gain(exactly(1)));
        assert!(!refused("Enchantment", ability), "{zones}");
        let (mut w, source) = main_phase();
        put(&mut w, P1, ZoneKind::Exile, "Artifact");
        put(&mut w, P2, ZoneKind::Exile, "Artifact");
        let item: fineprint_dsl::ability::CostAST =
            serde_json::from_value(price[0].clone()).unwrap();
        let fineprint_dsl::ability::CostAST::Behold { selector, .. } = item else {
            panic!("a behold cost");
        };
        let action = crate::casting::CostAction::Behold { exile: false };
        let found = w.eligible(P1, source, &action, Some(&selector));
        assert_eq!(found.len(), count);
    }
}

/// REQ-DSL-003. CR 903.3. The greatest mana value among the leaders of a player, in any zone.
#[test]
fn req_dsl_003_greatest_mana_value_among_leaders() {
    let greatest = json!({"MEMORY":"controller.greatestLeaderManaValue"});
    let grow = json!([{"kind":"STATIC","abilityId":"test.grow","effects":[{"type":"CHAR",
        "layer":"7c","affected":{"ref":"SELF"},
        "modification":{"op":"MODIFY_PT","power":greatest,"toughness":greatest}}]}]);
    assert!(!refused("Creature", grow.clone()));
    let (mut w, _) = main_phase();
    let id = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    for (zone, mana, owner) in [
        (ZoneKind::Command, "{3}{G}", P1),
        (ZoneKind::Library, "{X}{5}", P1),
        (ZoneKind::Command, "{9}", P2),
    ] {
        let leader = put(&mut w, owner, zone, "Creature");
        cost(&mut w, leader, mana);
        let card = w.zones.object(leader).unwrap().card;
        w.play.command.leaders.insert(card, owner);
    }
    set(&mut w, id, grow);
    assert_eq!(value(&w, id, greatest), 5);
    let view = crate::interp::InterpEnv::object(&w, id).unwrap();
    assert_eq!(view.power, Some(7));
}

/// REQ-DSL-010. CR 606.3. A loyalty ability of a luminary as a target.
#[test]
fn req_dsl_010_target_loyalty_ability() {
    let loyalty = json!({"zones":["STACK"],"pred":"HAS_DESIGNATION",
        "kind":"LUMINARY_LOYALTY_ABILITY"});
    let counter = json!([{"kind":"SPELL","abilityId":"test.s",
        "targets":[{"slot":0,"min":1,"max":1,"selector":loyalty}],
        "effect":[{"op":"COUNTER_SPELL","objects":{"ref":"TARGET","slot":0},
            "abilities":true}]}]);
    assert!(!refused("Instant", counter.clone()), "{counter}");
    let (mut w, _) = main_phase();
    let spell = put(&mut w, P1, ZoneKind::Hand, "Instant");
    set(&mut w, spell, counter);
    let ability = |loyal: bool| {
        let mut all = activated("test.a", json!([{"cost":"TAP_SOURCE"}]), gain(exactly(1)));
        if loyal {
            all[0]["cost"] = json!([{"cost":"LOYALTY","delta":exactly(1)}]);
            all[0]["isLoyalty"] = json!(true);
        }
        all
    };
    let test = serde_json::from_value(json!({"pred":"HAS_DESIGNATION",
        "kind":"LUMINARY_LOYALTY_ABILITY"}))
    .unwrap();
    for loyal in [false, true] {
        let mut w = w.clone();
        let luminary = put(&mut w, P1, ZoneKind::Battlefield, "Luminary");
        set(&mut w, luminary, ability(loyal));
        let ctx = super::environment::context(P1, luminary);
        let marks = json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"loyalty",
            "count":exactly(3)});
        run_as(&mut w, &ctx, marks);
        live(&mut w);
        let action = use_of(luminary, "test.a");
        assert!(w.priority_actions(P1).contains(&action), "{loyal}");
        let w = act(&w, action);
        let ctx = super::environment::context(P1, spell);
        let entry = w.play.stack.last().unwrap();
        assert_eq!(w.stack_selector_admits(&ctx, entry, Some(&test)), loyal);
    }
}

/// REQ-DSL-014. CR 702.175a. Offspring that a rule gives to spells.
#[test]
fn req_dsl_014_offspring_given_to_spells() {
    let grant = rule(
        json!({"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER",
        "players":me(),"spells":{"zones":["STACK"],"pred":"IS_CREATURE"},"keyword":"OFFSPRING",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{2}"}]}}),
    );
    assert!(!refused("Enchantment", grant.clone()));
    for paid in [false, true] {
        let (mut w, source) = main_phase();
        set(&mut w, source, grant.clone());
        let held = put(&mut w, P1, ZoneKind::Hand, "Creature");
        cost(&mut w, held, "{0}");
        add_mana(&mut w, ManaType::Green, 2);
        let mut w = act_with(&w, cast_of(held, 0, "NORMAL"), move |q| {
            let mut answer = q.default_on_timeout.clone();
            if let ChoiceResponse::ConfigureCosts { additional, .. } = &mut answer {
                *additional = if paid { vec![0] } else { vec![] };
                return Some(answer);
            }
            pay(q)
        });
        assert_eq!(triggered(&w), 0);
        resolve(&mut w);
        assert_eq!(triggered(&w), usize::from(paid));
    }
}

/// REQ-DSL-003. CR 107.3. The announced X, or 0 if nothing that was paid has one.
#[test]
fn req_dsl_003_announced_x_or_zero() {
    let (w, source) = main_phase();
    let x = json!({"MEMORY":"announced.x"});
    assert_eq!(value(&w, source, x.clone()), 0);
    let mut ctx = super::environment::context(P1, source);
    ctx.x = Some(4);
    let ast = serde_json::from_value(x.clone()).unwrap();
    assert_eq!(crate::interp::eval_value(&w, &ctx, &ast).unwrap(), 4);
    let card = json!([{"kind":"SPELL","abilityId":"test.s","effect":gain(x)}]);
    assert!(!refused("Sorcery", card));
}

/// REQ-CAST-001. CR 601.2f. A permission to cast a card can make that spell cost more.
#[test]
fn req_cast_001_spells_of_a_permission_cost_more() {
    for also in ["CAST_ONLY:MORE_2", "PLAY:MORE_2"] {
        let (mut w, source) = main_phase();
        let card = put(&mut w, P1, ZoneKind::Exile, "Creature");
        cost(&mut w, card, "{1}");
        permit(&mut w, source, card, also);
        add_mana(&mut w, ManaType::Green, 2);
        assert!(!offers(&w, card, "NORMAL"), "{also}");
        add_mana(&mut w, ManaType::Green, 1);
        let w = act(&w, cast_of(card, 0, "NORMAL"));
        assert_eq!(w.play.stack.len(), 1, "{also}");
        assert!(w.mana_pool(P1).is_empty(), "{also}");
    }
}

fn output_rule(more: Value) -> Value {
    let mut law = json!({"type":"RULE","kind":"MANA_RULE","action":"PRODUCE_INSTEAD",
        "objects":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"}});
    for (key, value) in more.as_object().unwrap() {
        law[key] = value.clone();
    }
    law
}

/// The mana that P1 has after tapping `land`.
fn tapped(w: &World, land: ObjectId) -> Vec<ManaType> {
    let mut w = w.clone();
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    let pool = w.mana_pool(P1);
    let all = ManaType::ALL.into_iter();
    all.flat_map(|t| std::iter::repeat_n(t, pool.count(t)))
        .collect()
}

/// REQ-CAST-004. CR 106.12, 614.1a. One type of mana in the place of another, and one mana of a
/// chosen color in the place of any amount.
#[test]
fn req_cast_004_other_output_by_type_or_amount() {
    use ManaType::{Colorless, Green, White};
    let swap = output_rule(json!({"from":"{W}","mana":"{C}","sameAmount":true}));
    let one = output_rule(json!({"mana":"CHOSEN","atLeast":1}));
    let (mut w, _) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, tap_for("{W}{G}{G}"));
    assert_eq!(tapped(&w, land), [White, Green, Green]);
    for law in [&swap, &one] {
        assert!(!refused("Enchantment", rule(law.clone())), "{law}");
    }
    let mut swapped = w.clone();
    run(&mut swapped, land, resolved(swap));
    live(&mut swapped);
    assert_eq!(tapped(&swapped, land), [Green, Green, Colorless]);
    let law = serde_json::from_value(one).unwrap();
    let fineprint_dsl::ability::StaticEffect::Rule(law) = law else {
        panic!("a rule");
    };
    assert_eq!(super::payments::land_output::output_law_fault(&law), None);
}

fn land_trigger(params: Value, optional: bool, tail: Value) -> Value {
    let mut effect = vec![
        json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
        "params":params}),
    ];
    effect.extend(tail.as_array().unwrap().iter().cloned());
    let mut out = json!([{"kind":"TRIGGERED","abilityId":"test.more","isManaAbility":true,
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED",
            "subject":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
            "filters":{"tappedForMana":true}}},"effect":effect}]);
    if optional {
        out[0]["optional"] = json!(true);
    }
    out
}

/// REQ-CAST-004. CR 605.4a, 502.3. A land that stays tapped after it made additional mana.
#[test]
fn req_cast_004_additional_mana_and_a_land_that_stays_tapped() {
    let mana = json!({"mana":"{G}","player":{"ref":"THAT_PLAYER"}});
    let stay = |var: &str| {
        json!([{"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
            {"type":"RULE","kind":"UNTAP_RULE","objects":{"ref":"BOUND","var":var},
            "untaps":false,"nextUntap":"OBJECT_CONTROLLER"}]}])
    };
    let ability = land_trigger(mana.clone(), false, stay("$triggerSubject"));
    assert!(!refused("Enchantment", ability.clone()));
    assert!(refused(
        "Enchantment",
        land_trigger(mana, false, stay("$other"))
    ));
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, tap_for("{U}"));
    set(&mut w, source, ability);
    w.activate_mana_ability(P1, land, "test.tap").unwrap();
    assert_eq!(w.mana_pool(P1).len(), 2);
    assert!(
        w.permanents
            .get(land)
            .unwrap()
            .designation("skipUntap")
            .is_some()
    );
}

/// REQ-CAST-004. CR 605.1b, 106.6. Additional mana that the player may add, for one kind of cost.
#[test]
fn req_cast_004_optional_additional_mana_for_one_purpose() {
    let mana = json!({"mana":"{U}","player":{"ref":"THAT_PLAYER"},
        "spendOnly":"cost:cumulative-upkeep"});
    let ability = land_trigger(mana, true, json!([]));
    assert!(!refused("Enchantment", ability.clone()));
    let (mut w, source) = main_phase();
    let land = put(&mut w, P1, ZoneKind::Battlefield, "Land");
    set(&mut w, land, tap_for("{G}"));
    set(&mut w, source, ability);
    for (pick, blue) in [(0, 1), (1, 0)] {
        let after = answered(
            &w,
            move |w, c| {
                w.activate_mana_atomically(c, P1, land, "test.tap", None)?
                    .map(|_| ())
                    .map_err(|e| failure(format!("{e:?}")))
            },
            |q| {
                matches!(q.payload, ChoicePayload::ChooseModes { .. })
                    .then(|| ChoiceResponse::SelectModes { modes: vec![pick] })
            },
        );
        let pool = after.mana_pool(P1);
        assert_eq!(
            (pool.count(ManaType::Green), pool.count(ManaType::Blue)),
            (1, blue)
        );
        let limited = pool.units().iter().filter(|u| !u.restrictions.is_empty());
        assert_eq!(limited.count(), blue);
    }
}

/// REQ-CAST-001. CR 601.3. One spell each turn from among the cards in all graveyards.
#[test]
fn req_cast_001_one_spell_each_turn_from_any_graveyard() {
    let permission = rule(
        json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
        "players":me(),"onceOnYourTurn":true,"anyGraveyard":true,
        "objects":{"zones":["GRAVEYARD"],"pred":"IS_CREATURE"}}),
    );
    assert!(!refused("Enchantment", permission.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, permission);
    let cards = [P2, P1].map(|p| put(&mut w, p, ZoneKind::Graveyard, "Creature"));
    for id in cards {
        cost(&mut w, id, "{0}");
    }
    assert!(cards.iter().all(|&id| offers(&w, id, "NORMAL")));
    let mut w = act(&w, cast_of(cards[0], 0, "NORMAL"));
    resolve(&mut w);
    assert!(!offers(&w, cards[1], "NORMAL"));
}

/// REQ-DSL-003. CR 121.1. The last card that a player drew this turn.
#[test]
fn req_dsl_003_last_card_drawn_this_turn() {
    let last = json!({"zones":["HAND"],"pred":"HAS_DESIGNATION","kind":"lastCardDrawnThisTurn"});
    let ability = activated(
        "test.d",
        json!([{"cost":"DISCARD","selector":last,"count":exactly(1)}]),
        gain(exactly(1)),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    for _ in 0..2 {
        put(&mut w, P1, ZoneKind::Library, "Creature");
    }
    let marked = |w: &World| -> Vec<ObjectId> {
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let has = |id: &ObjectId| {
            let view = crate::interp::InterpEnv::object(w, *id).unwrap();
            view.designations.contains("lastCardDrawnThisTurn")
        };
        hand.into_iter().filter(has).collect()
    };
    assert!(marked(&w).is_empty());
    for _ in 0..2 {
        run(
            &mut w,
            source,
            json!({"op":"DRAW","player":me(),"count":exactly(1)}),
        );
        assert_eq!(
            marked(&w),
            w.zones
                .contents(ZoneId::Hand(P1))
                .last()
                .copied()
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
    let w = act(&w, use_of(source, "test.d"));
    assert!(marked(&w).is_empty());
}

/// REQ-ING-008. Members of the new shapes that can't be read are refused at load.
#[test]
fn req_ing_008_new_shapes_that_cannot_be_read() {
    let deck = |all: Value| {
        json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_IDENTITY",
        "anyIdentity":all})
    };
    for bad in [
        deck(json!([])),
        deck(json!([{"minManaValue":7}])),
        deck(json!([{"types":["Creature"],"color":"red"}])),
        output_rule(json!({"mana":"{C}","from":"{W}"})),
        output_rule(json!({"mana":"{C}","from":"{W}{W}","sameAmount":true})),
        output_rule(json!({"mana":"CHOSEN"})),
        json!({"type":"RULE","kind":"ZONE_RULE","action":"GRANT_CAST_TRIGGER","players":me(),
            "spells":{"zones":["STACK"]},"keyword":"OFFSPRING"}),
        json!({"type":"RULE","kind":"CAST_PERMISSION","action":"CAST","zone":"GRAVEYARD",
            "players":me(),"onceOnYourTurn":true,"topOnly":true,"objects":{"pred":"IS_CREATURE"}}),
    ] {
        assert!(refused("Enchantment", rule(bad.clone())), "{bad}");
    }
    for (kind, filters) in [
        ("SACRIFICED", json!({"emergeCost":false})),
        ("DIES", json!({"emergeCost":true})),
        ("ACTIVATED", json!({"manaFrom":"snowOfItsColors"})),
        ("CAST", json!({"manaFrom":"treasure"})),
    ] {
        let ability = json!([{"kind":"TRIGGERED","abilityId":"test.t","trigger":{"mode":"EVENT",
            "event":{"kind":kind,"filters":filters}},"effect":gain(exactly(1))}]);
        assert!(refused("Enchantment", ability), "{kind} {filters}");
    }
    for also in ["PLAY:MORE_0", "CAST_WITHOUT_PAYING:MORE_2"] {
        let grant = json!([{"kind":"SPELL","abilityId":"test.s","effect":[
            {"op":"PLAY_PERMISSION_GRANT","objects":{"zones":["EXILE"],"pred":"IS_CREATURE"},"who":me(),
            "duration":{"kind":"UNTIL_END_OF_TURN"},"alsoAs":also}]}]);
        assert!(refused("Sorcery", grant), "{also}");
    }
    let mana = json!({"mana":"{U}","player":{"ref":"THAT_PLAYER"},"spendOnly":"cost:nothing"});
    assert!(refused("Enchantment", land_trigger(mana, false, json!([]))));
}
