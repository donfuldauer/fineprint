// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Permissions, prices and benefits of mana that belong to other objects, and what a payment leaves
//! for later (REQ-CAST-001, REQ-DSL-015). Synthetic cards only (R5).
use super::super::test_support::{P1, P2, defs};
use super::host_tests::world;
use super::*;
use crate::api::IRulesEngine;
use crate::casting::PayState;
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceSession, Status};
use crate::interp::EvalContext;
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

fn mana(params: Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":params})
}

fn gain(amount: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":me(),"amount":amount})
}

fn of(zone: &str, player: &str) -> Value {
    json!({"zones":[zone],"pred":player,"player":me()})
}

fn activated(cost: Value, effect: Value) -> Value {
    json!([{"kind":"ACTIVATED","abilityId":"test.act","cost":cost,"effect":effect}])
}

fn activation(object: ObjectId) -> ChoiceResponse {
    ChoiceResponse::Activate {
        object,
        ability_id: "test.act".into(),
    }
}

fn can_activate(w: &World, object: ObjectId) -> bool {
    w.priority_actions(P1).contains(&activation(object))
}

fn can_cast(w: &World, object: ObjectId, mode: &str) -> bool {
    w.priority_actions(P1).contains(&cast_of(object, 0, mode))
}

/// A static ability with this rule and more members.
fn law(kind: &str, more: Value) -> Value {
    let mut out = json!({"type":"RULE","kind":kind});
    let members = out.as_object_mut().unwrap();
    members.extend(more.as_object().unwrap().clone());
    rule(out)
}

fn typed(zone: &str, card_type: &str) -> Value {
    json!({"zones":[zone],"pred":"HAS_CARD_TYPE","value":{"name":card_type}})
}

fn spell(effect: Value) -> Value {
    json!([{"kind":"SPELL","abilityId":"test.spell","effect":effect}])
}

/// REQ-CAST-001. CR 601.3, 609.4b. One spell each own turn from any graveyard, which has another
/// type in addition, and mana from snow sources of any color.
#[test]
fn req_cast_001_permissions_for_cards_of_others() {
    let from = |more: Value| {
        let mut out = json!({"zone":"GRAVEYARD","action":"CAST","players":me(),
            "objects":typed("GRAVEYARD", "Sorcery")});
        let members = out.as_object_mut().unwrap();
        members.extend(more.as_object().unwrap().clone());
        law("CAST_PERMISSION", out)
    };
    for more in [
        json!({"anyGraveyard":true,"onceOnYourTurn":true}),
        json!({"anyGraveyard":true,"asYours":true}),
        json!({"addSubtypes":["Zombie"]}),
        json!({"spendAs":"SNOW_AS_ANY_COLOR"}),
    ] {
        assert!(!refused("Creature", from(more.clone())), "{more}");
    }
    for more in [
        json!({"asYours":true}),
        json!({"addSubtypes":["Nonsense"]}),
        json!({"addSubtypes":[]}),
        json!({"spendAs":"SNOW"}),
    ] {
        assert!(refused("Creature", from(more.clone())), "{more}");
    }
    let (mut w, source) = main_phase();
    let theirs = put(&mut w, P2, ZoneKind::Graveyard, "Sorcery");
    let other = put(&mut w, P2, ZoneKind::Graveyard, "Sorcery");
    for id in [theirs, other] {
        cost(&mut w, id, "{G}");
    }
    add_mana(&mut w, ManaType::Green, 2);
    let once = json!({"anyGraveyard":true,"onceOnYourTurn":true});
    set(&mut w, source, from(once));
    assert!(can_cast(&w, theirs, "NORMAL"));
    let mut w = act(&w, cast_of(theirs, 0, "NORMAL"));
    resolve(&mut w);
    assert!(!can_cast(&w, other, "NORMAL"), "one spell each turn");
}

/// REQ-CAST-001. CR 305.1, 601.3. A land played uses up the same permission as a spell cast.
#[test]
fn req_cast_001_one_land_or_spell_each_turn() {
    let both = |own: bool| {
        let limit = if own {
            json!({"onceOnYourTurn":true})
        } else {
            json!({"oncePerTurn":"EACH"})
        };
        let part = |kind: &str, action: &str| {
            let mut out = json!({"type":"RULE","kind":kind,"action":action,"zone":"EXILE",
                "players":me(),"objects":of("EXILE", "OWNED_BY")});
            let members = out.as_object_mut().unwrap();
            members.extend(limit.as_object().unwrap().clone());
            out
        };
        json!([{"kind":"STATIC","abilityId":"test.both","effects":[
            part("PLAY_PERMISSION", "PLAY_LAND"), part("CAST_PERMISSION", "CAST")]}])
    };
    assert!(!refused("Creature", both(false)));
    let (mut w, source) = main_phase();
    set(&mut w, source, both(false));
    let land = put(&mut w, P1, ZoneKind::Exile, "Land");
    let card = put(&mut w, P1, ZoneKind::Exile, "Sorcery");
    cost(&mut w, card, "{G}");
    add_mana(&mut w, ManaType::Green, 1);
    let play = ChoiceResponse::PlayLand {
        object: land,
        face_index: 0,
    };
    assert!(can_cast(&w, card, "NORMAL"));
    assert!(w.priority_actions(P1).contains(&play));
    let after = act(&w, play);
    assert!(!can_cast(&after, card, "NORMAL"));
}

/// REQ-DSL-004. CR 607.2a. Cards that a player's own ability exiled.
#[test]
fn req_dsl_004_cards_exiled_by_a_player() {
    let mine = |more: Value| {
        let mut out = json!({"zones":["EXILE"],"pred":"EXILED_BY","player":me()});
        let members = out.as_object_mut().unwrap();
        members.extend(more.as_object().unwrap().clone());
        spell(json!([gain(json!({"COUNT":out}))]))
    };
    assert!(!refused("Sorcery", mine(json!({}))));
    assert!(!refused("Sorcery", mine(json!({"byAbility":true}))));
    assert!(refused("Sorcery", mine(json!({"byAbility":false}))));
}

/// REQ-DSL-015. CR 118.6, 602.2b. An activation that costs the mana cost of another object.
#[test]
fn req_dsl_015_activation_for_the_mana_cost_of_another() {
    let ability = |price: Value| {
        let mut out = activated(
            json!([{"cost":"PAY_MANA","mana":"{0}"}]),
            json!([gain(json!({"LITERAL":1}))]),
        );
        out[0]["activationPrice"] = price;
        out
    };
    let copied = ability(json!({"op":"INCREASE","manaCostOf":{"ref":"SELF"}}));
    assert!(!refused("Creature", copied.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, copied);
    cost(&mut w, source, "{1}{G}");
    add_mana(&mut w, ManaType::Green, 1);
    assert!(!can_activate(&w, source), "{{1}}{{G}} is needed");
    add_mana(&mut w, ManaType::Green, 1);
    assert!(can_activate(&w, source));
    let w = act(&w, activation(source));
    assert!(w.mana_pool(P1).is_empty());
}

/// REQ-CAST-001. CR 702.170a. The top card of the library can be plotted.
#[test]
fn req_cast_001_plotting_from_the_library() {
    let plots = law(
        "ZONE_RULE",
        json!({"action":"PLOT_FROM_TOP","zone":"LIBRARY","players":me(),
            "objects":of("LIBRARY", "OWNED_BY")}),
    );
    assert!(!refused("Creature", plots));
}

/// REQ-CAST-001. CR 118.9, 702.62a. A spell cast for its suspend cost.
#[test]
fn req_cast_001_casting_for_the_suspend_cost() {
    let step = |keyword: &str| {
        spell(
            json!([{"op":"CAST_FROM","altCostKeyword":keyword,"objects":{"zones":["HAND"],
            "op":"AND","conditions":[{"pred":"OWNED_BY","player":me()},
                {"pred":"HAS_KEYWORD","keyword":"SUSPEND"}]}}]),
        )
    };
    assert!(!refused("Sorcery", step("SUSPEND")));
    assert!(refused("Sorcery", step("FLYING")));
}

/// REQ-DSL-015. CR 605.1a. As much mana as tokens were tapped for the cost.
#[test]
fn req_dsl_015_number_tapped_for_a_cost() {
    let ability = activated(
        json!([{"cost":"TAP_OBJECTS","selector":of("BATTLEFIELD", "CONTROLLED_BY"),
            "count":{"LITERAL":9},"group":"UP_TO"}]),
        json!([gain(json!({"MEMORY":"cost.object.tapped.count"}))]),
    );
    assert!(!refused("Artifact", ability.clone()));
    let (mut w, source) = main_phase();
    set(&mut w, source, ability);
    let helpers = [(); 2].map(|()| put(&mut w, P1, ZoneKind::Battlefield, "Artifact"));
    let before = life(&w, P1);
    let mut w = act_with(&w, activation(source), move |q| match q.payload {
        ChoicePayload::SelectObjectsFromZone { .. } => {
            Some(ChoiceResponse::SubmitObjectSelection {
                objects: helpers.to_vec(),
            })
        }
        _ => pay(q),
    });
    resolve(&mut w);
    assert_eq!(life(&w, P1), before + 2);
}

/// REQ-DSL-015. CR 602.2b. How much mana of a type an activation cost was paid with.
#[test]
fn req_dsl_015_type_of_the_mana_spent_on_an_activation() {
    let ability = |of: &str| {
        activated(
            json!([{"cost":"PAY_MANA","mana":"{2}"}]),
            json!([gain(json!({"MEMORY":format!("activation.manaSpent.{of}")}))]),
        )
    };
    let (mut w, source) = main_phase();
    add_mana(&mut w, ManaType::Green, 1);
    add_mana(&mut w, ManaType::Colorless, 1);
    let before = life(&w, P1);
    for (of, n) in [("G", 1), ("C", 1), ("R", 0)] {
        assert!(!refused("Creature", ability(of)));
        set(&mut w, source, ability(of));
        let mut w = act(&w, activation(source));
        resolve(&mut w);
        assert_eq!(life(&w, P1), before + n, "{of}");
    }
}

/// REQ-CAST-001. CR 106.6, 118.9. Only mana of certain sources pays an alternative cost.
#[test]
fn req_cast_001_mana_for_an_alternative_cost() {
    let only = |mode: &str| {
        json!([{"kind":"STATIC","abilityId":"test.only","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"PROHIBITION","action":"CAST","objects":{"ref":"SELF"},
                "manaOnlyFrom":"treasure","castMode":mode}]}])
    };
    assert!(!refused("Creature", only("ALTERNATIVE")));
    assert!(refused("Creature", only("SIDEWAYS")));
    let (mut w, _) = main_phase();
    let card = put(&mut w, P1, ZoneKind::Hand, "Creature");
    cost(&mut w, card, "{G}");
    set(&mut w, card, only("ALTERNATIVE"));
    add_mana(&mut w, ManaType::Green, 1);
    assert!(
        can_cast(&w, card, "NORMAL"),
        "the printed cost is free of it"
    );
}

/// REQ-DSL-014. CR 702.85a. A keyword for the first spell each turn paid with certain mana.
#[test]
fn req_dsl_014_keyword_for_spells_paid_with_certain_mana() {
    let grant = |quality: &str| {
        law(
            "ZONE_RULE",
            json!({"action":"GRANT_CAST_TRIGGER","players":me(),"keyword":"CASCADE",
                "castOrdinal":1,"manaFrom":quality,"spells":{"zones":["STACK"]}}),
        )
    };
    assert!(!refused("Enchantment", grant("treasure")));
    assert!(refused("Enchantment", grant("planet")));
}

/// REQ-DSL-015. CR 118.9, 702.30a. Another cost in the place of an echo cost.
#[test]
fn req_dsl_015_another_echo_cost() {
    let instead = |cost: Value| {
        law(
            "ZONE_RULE",
            json!({"action":"ECHO_COST","players":me(),"cost":cost,
                "objects":of("BATTLEFIELD", "CONTROLLED_BY")}),
        )
    };
    let free = instead(json!([{"cost":"PAY_MANA","mana":"{0}"}]));
    assert!(!refused("Enchantment", free.clone()));
    assert!(refused("Enchantment", instead(json!([]))));
    let (mut w, source) = main_phase();
    let wall = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, wall, free);
    let echo = op(
        json!({"op":"UNLESS","payer":me(),"cost":[{"cost":"PAY_MANA","mana":"{5}"}],
        "body":[{"op":"SACRIFICE","player":me(),"selector":{"ref":"SELF"},
            "count":{"LITERAL":1}}]}),
    );
    for (marked, options) in [(false, 1), (true, 2)] {
        let mut ctx = super::environment::context(P1, source);
        if marked {
            let me = vec![crate::interp::Referent::Player(P1)];
            ctx.bindings.insert("$echoController".into(), me);
        }
        let Instruction::Unless { cost, .. } = &echo else {
            panic!("an UNLESS");
        };
        let found = w.echo_options(P1, cost, &ctx);
        let n = found.map_or(1, |list| match list.as_slice() {
            [fineprint_dsl::ability::CostAST::PayOneOf { options }] => options.len(),
            _ => 0,
        });
        assert_eq!(n, options);
    }
}

/// REQ-CAST-001. CR 118.8, 614.1c. Mana paid beyond the cost makes a creature enter with counters.
#[test]
fn req_cast_001_counters_for_mana_paid_beyond_the_cost() {
    let offer = |more: Value| {
        let mut out = json!({"keyword":"ADDITIONAL","optional":true,"repeatable":true,
            "players":me(),"objects":typed("STACK", "Creature"),
            "cost":[{"cost":"PAY_MANA","mana":"{1}"}],"countersPerPayment":"+1/+1"});
        let members = out.as_object_mut().unwrap();
        members.extend(more.as_object().unwrap().clone());
        law("ADDITIONAL_COST_REQUIRE", out)
    };
    assert!(!refused("Enchantment", offer(json!({}))));
    assert!(refused("Enchantment", offer(json!({"optional":false}))));
    assert!(refused(
        "Enchantment",
        offer(json!({"countersPerPayment":1}))
    ));
}

/// REQ-CAST-001. CR 118.8, 601.2f. Spells and activated abilities cost sacrifices too.
#[test]
fn req_cast_001_sacrifices_that_rules_impose() {
    let toll = |more: Value| {
        let mut out = json!({"players":{"players":"ALL_PLAYERS"},
            "cost":[{"cost":"SACRIFICE","selector":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"HAS_CARD_TYPE","value":{"name":"Land"}},
                {"pred":"CONTROLLED_BY","player":me()}]},"count":{"LITERAL":1}}]});
        let members = out.as_object_mut().unwrap();
        members.extend(more.as_object().unwrap().clone());
        law("COST_INCREASE", out)
    };
    let per_symbol = toll(
        json!({"objects":{"zones":["STACK"]},"times":{"AGGREGATE":{"op":"SUM",
        "attr":"MANA_SYMBOLS","color":{"name":"black"},"selector":{"zones":["STACK"],"pred":"SAME_AS",
            "ref":"BOUND","var":"$castSpell"}}}}),
    );
    assert!(!refused("Enchantment", per_symbol));
    let activations = toll(json!({"activationOnly":true,
        "objects":typed("BATTLEFIELD", "Creature")}));
    assert!(!refused("Enchantment", activations.clone()));
    let (mut w, _) = main_phase();
    let wall = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    let helper = put(&mut w, P1, ZoneKind::Battlefield, "Creature");
    let mut ability = activated(
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
        json!([mana(json!({"mana":"{G}","player":me()}))]),
    );
    ability[0]["isManaAbility"] = json!(true);
    set(&mut w, helper, ability);
    let costs = |w: &World| w.activation(helper, "test.act").unwrap().cost.len();
    assert_eq!(costs(&w), 1);
    set(&mut w, wall, activations);
    assert_eq!(costs(&w), 2);
}

/// REQ-CAST-001. CR 106.6. Mana whose spending copies the spell or ability, or offers its exile.
#[test]
fn req_cast_001_mana_that_copies_or_exiles_what_it_pays_for() {
    let source = |benefit: &str| {
        let mut out = activated(
            json!([{"cost":"TAP_SOURCE"}]),
            json!([mana(
                json!({"mana":"{U}","player":me(),"spellBenefit":benefit})
            )]),
        );
        out[0]["isManaAbility"] = json!(true);
        out
    };
    for fine in [
        "trigger:copy:1:spell-or-ability",
        "trigger:exile-as-resolves:1:spell:instant-or-sorcery+spell:mv-le:3",
    ] {
        assert!(!refused("Artifact", source(fine)), "{fine}");
    }
    for bad in [
        "trigger:draw:1:spell-or-ability",
        "trigger:exile-as-resolves:2:spell:instant-or-sorcery",
        "trigger:exile-as-resolves:1:spell:mv-le:x",
    ] {
        assert!(refused("Artifact", source(bad)), "{bad}");
    }
}

/// REQ-CAST-001. CR 106.12, 614.1a. Mana that any ability adds comes as another color.
#[test]
fn req_cast_001_other_color_for_all_mana_added() {
    let white = |any: Value| {
        law(
            "MANA_RULE",
            json!({"action":"PRODUCE_INSTEAD","mana":"{W}","sameAmount":true,"onlyColored":true,
                "anyAbility":any,"objects":of("BATTLEFIELD", "CONTROLLED_BY")}),
        )
    };
    assert!(!refused("Enchantment", white(json!(true))));
    assert!(refused("Enchantment", white(json!(1))));
    let (mut w, source) = main_phase();
    let wall = put(&mut w, P1, ZoneKind::Battlefield, "Enchantment");
    set(&mut w, wall, white(json!(true)));
    run(&mut w, source, mana(json!({"mana":"{G}{C}","player":me()})));
    let pool = w.mana_pool(P1);
    assert_eq!(pool.count(ManaType::White), 1);
    assert_eq!(pool.count(ManaType::Colorless), 1);
}

/// REQ-DSL-010. CR 607.2a. An emblem that reads the cards exiled with what made it.
#[test]
fn req_dsl_010_emblem_linked_to_its_maker() {
    let emblem = |linked: Value| {
        json!({"op":"CREATE_EMBLEM","player":me(),"linkedToSource":linked,"abilities":[
            {"kind":"STATIC","abilityId":"test.emblem","functionsIn":["COMMAND"],
                "effects":[{"type":"RULE","kind":"MAX_HAND_SIZE","set":9,
                    "players":me()}]}]})
    };
    assert!(serde_json::from_value::<Instruction>(emblem(json!(false))).is_err());
    let (mut w, source) = main_phase();
    let before = w.zones.contents(ZoneId::Command);
    run(&mut w, source, emblem(json!(true)));
    let now = w.zones.contents(ZoneId::Command);
    let made = now.into_iter().find(|id| !before.contains(id)).unwrap();
    let maker = w.memories.get(made).unwrap();
    assert_eq!(
        maker.choice(super::tokens::EMBLEM_MAKER),
        Some(&crate::memory::ChoiceValue::Object(source))
    );
}

/// REQ-DSL-004. CR 202.3, 702.6a. An equip cost from the mana value of the object that gets it.
#[test]
fn req_dsl_004_equip_for_the_mana_value() {
    let equip = |params: Value| {
        json!([{"kind":"STATIC","abilityId":"test.equip","functionsIn":["BATTLEFIELD"],
            "effects":[{"type":"CHAR","layer":"6",
                "affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
                "modification":{"op":"ADD_KEYWORD","keyword":"EQUIP","params":params}}]}])
    };
    assert!(!refused(
        "Artifact",
        equip(json!({"costFromManaValue":true}))
    ));
    assert!(refused("Artifact", equip(json!({"costFromManaValue":2}))));
}
