// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What the priority menu counts as payable: mana abilities with a counted amount, with a
//! sacrificed source of any color, and with a triggered choice of color; and how often a payment
//! can be repeated (REQ-CAST-001, REQ-API-002; CR 601.2f, 601.2g, 605.3a, 605.4a, 608.2h,
//! 702.33c, 702.51a). Every offered spell is also paid for by hand.

#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceValue};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};

fn mana(m: &str) -> Value {
    json!({"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":m}})
}
fn mana_ability(id: &str, sacrifice: bool, effect: &Value) -> Value {
    let mut cost = vec![json!({"cost":"TAP_SOURCE"})];
    if sacrifice {
        cost.push(json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}));
    }
    json!({"kind":"ACTIVATED","abilityId":id,"isManaAbility":true,"cost":cost,"effect":[effect]})
}
fn any_color(who: &str) -> Value {
    let modes = ["W", "U", "B", "R", "G"].map(|c| {
        let mut e = mana(&format!("{{{c}}}"));
        if who == "THAT_PLAYER" {
            e["params"]["player"] = json!({"ref":who});
        }
        json!({"id":c,"effect":[e]})
    });
    json!({"op":"CHOOSE_MODE","chooser":{"ref":who},"min":1,"max":1,"modes":modes})
}
fn sorcery(id: &str, cost: &str, mut abilities: Vec<Value>) -> CardDefinitionDSL {
    abilities.push(json!({"kind":"SPELL","abilityId":"s","effect":[
        {"op":"GAIN_LIFE","player":you(),"amount":{"LITERAL":5}}]}));
    let mut c = card(id, &["Sorcery"], None, abilities);
    c.faces[0].mana_cost = Some(ManaCostDSL::parse(cost).unwrap());
    c.seal().unwrap()
}
fn sacrifice_an_artifact() -> Value {
    json!({"kind":"STATIC","abilityId":"extra","functionsIn":["STACK"],"effects":[{"type":"RULE",
        "kind":"ADDITIONAL_COST_REQUIRE","keyword":"ADDITIONAL.extra","optional":false,
        "cost":[{"cost":"SACRIFICE","count":{"LITERAL":1},"selector":{"zones":["BATTLEFIELD"],
            "pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}]}]})
}
fn device(id: &str, ability: &str, sacrifice: bool, effect: &Value) -> CardDefinitionDSL {
    card(
        id,
        &["Artifact"],
        None,
        vec![mana_ability(ability, sacrifice, effect)],
    )
}
fn bears(n: usize) -> Vec<CardDefinitionDSL> {
    (0..n)
        .map(|n| {
            card(
                &format!("test.bear{n}"),
                &["Creature"],
                Some((2, 2)),
                vec![],
            )
        })
        .collect()
}
/// `board` is cast, `spells` stay in hand.
fn table(board: Vec<CardDefinitionDSL>, spells: Vec<CardDefinitionDSL>) -> Game {
    let ids: Vec<String> = board.iter().map(|c| c.card_def_id.clone()).collect();
    let mut g = Game::new(board.into_iter().chain(spells).collect());
    for id in ids {
        g.cast(&id);
    }
    g
}
fn cast_action(g: &Game, id: &str) -> Option<ChoiceResponse> {
    let v = g.view();
    let hand = v["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
    let object = hand.iter().find(|o| o["cardDefId"] == id).unwrap()["objectId"].clone();
    let ChoicePayload::PriorityAction { actions, .. } = pending(&g.e, g.s).unwrap().payload else {
        panic!()
    };
    actions.into_iter().find(|a| {
        matches!(a, ChoiceResponse::InitiateCast { object: o, .. }
            if json!(format!("OBJ_{}", o.get())) == object)
    })
}
fn offered(g: &Game, id: &str) -> bool {
    cast_action(g, id).is_some()
}
fn begin(g: &mut Game, id: &str) {
    let action = cast_action(g, id).expect("offered");
    let req = pending(&g.e, g.s).unwrap();
    respond(&mut g.e, g.s, req.chooser, req.request_id, action).unwrap();
}
/// Casts `id`, activating the mana abilities `taps` one by one with the choices `picks`.
fn pay_by_hand(g: &mut Game, id: &str, taps: &[&str], picks: &[u32]) {
    let life = g.life();
    let (mut taps, mut picks) = (taps.iter(), picks.iter());
    begin(g, id);
    for _ in 0..50 {
        let req = pending(&g.e, g.s).unwrap();
        let answer = match &req.payload {
            ChoicePayload::PriorityAction { .. } => break,
            ChoicePayload::PayManaAndCosts {
                auto_pay: false,
                mana_abilities,
                ..
            } => {
                let name = taps.next().expect("one more ability");
                let ability = mana_abilities.iter().find(|(_, a)| a == name).unwrap();
                ChoiceResponse::PayCosts {
                    auto_pay: false,
                    methods: vec![],
                    mana_abilities: vec![ability.clone()],
                }
            }
            ChoicePayload::ChooseOptionOrValue { .. } => ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Number(u64::from(*picks.next().unwrap()).try_into().unwrap()),
            },
            ChoicePayload::ChooseModes { .. } => ChoiceResponse::SelectModes {
                modes: vec![*picks.next().unwrap()],
            },
            _ => scripted_answer(&req),
        };
        respond(&mut g.e, g.s, req.chooser, req.request_id, answer).unwrap();
    }
    g.idle();
    assert_eq!(g.life(), life + 5, "{id} was paid for and resolved");
}

/// {G} for each creature that `which` selects.
fn counted(which: &Value) -> Value {
    json!({"op":"REPEAT","times":{"COUNT":which},"body":[mana("{G}")]})
}

#[test]
fn a_counted_mana_ability_makes_a_spell_castable() {
    let mut board = vec![device("test.altar", "count", false, &counted(&creatures()))];
    board.extend(bears(3));
    let spells = vec![
        sorcery("test.three", "{2}{G}", vec![]),
        sorcery("test.four", "{3}{G}", vec![]),
    ];
    let mut g = table(board, spells);
    assert!(offered(&g, "test.three"));
    assert!(!offered(&g, "test.four"));
    pay_by_hand(&mut g, "test.three", &["count"], &[]);
}

/// The amount is counted with {T} paid: the source itself isn't untapped then.
#[test]
fn a_counted_amount_is_that_after_the_cost() {
    let untapped = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
        {"pred":"IS_CREATURE"},{"pred":"UNTAPPED"}]});
    let effect = counted(&untapped);
    let mut source = card(
        "test.elder",
        &["Artifact", "Creature"],
        Some((1, 1)),
        vec![
            mana_ability("count", false, &effect),
            json!({"kind":"KEYWORD","keyword":"HASTE","abilityId":"h"}),
        ],
    );
    source = source.seal().unwrap();
    let mut board = vec![source];
    board.extend(bears(2));
    let spells = vec![
        sorcery("test.two", "{1}{G}", vec![]),
        sorcery("test.three", "{2}{G}", vec![]),
    ];
    let mut g = table(board, spells);
    assert!(
        !offered(&g, "test.three"),
        "only two creatures stay untapped"
    );
    assert!(offered(&g, "test.two"));
    pay_by_hand(&mut g, "test.two", &["count"], &[]);
}

/// Of two mana abilities, one sacrifices what the other counts: that one has to come first.
#[test]
fn a_counted_ability_goes_before_a_sacrifice() {
    let artifacts =
        json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
    let board = vec![
        device("test.gem", "gem", true, &any_color("CONTROLLER")),
        device("test.forge", "count", false, &counted(&artifacts)),
    ];
    let spells = vec![
        sorcery("test.three", "{3}", vec![]),
        sorcery("test.four", "{4}", vec![]),
    ];
    let mut g = table(board, spells);
    assert!(!offered(&g, "test.four"));
    assert!(offered(&g, "test.three"));
    pay_by_hand(&mut g, "test.three", &["count", "gem"], &[0]);
}

fn meadow(spells: Vec<CardDefinitionDSL>) -> Game {
    let land = card(
        "test.meadow",
        &["Land"],
        None,
        vec![mana_ability("tap", false, &mana("{G}"))],
    );
    let growth = card(
        "test.growth",
        &["Enchantment"],
        None,
        vec![json!({
        "kind":"TRIGGERED","abilityId":"more","isManaAbility":true,"effect":[any_color("THAT_PLAYER")],
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","filters":{"tappedForMana":true},
            "subject":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"}}}})],
    );
    let mut g = table(vec![growth], std::iter::once(land).chain(spells).collect());
    g.act("land", |a| matches!(a, ChoiceResponse::PlayLand { .. }));
    g
}

#[test]
fn a_triggered_choice_of_color_makes_a_spell_castable() {
    let spells = || {
        ["{G}", "{1}{G}", "{G}{W}", "{W}", "{W}{W}", "{2}{G}"]
            .map(|cost| sorcery(&format!("test.{cost}"), cost, vec![]))
            .to_vec()
    };
    let g = meadow(spells());
    assert!(!offered(&g, "test.{W}{W}"), "only one mana of any color");
    assert!(!offered(&g, "test.{2}{G}"));
    for (cost, pick) in [("{G}", 3), ("{1}{G}", 1), ("{G}{W}", 0), ("{W}", 0)] {
        let mut g = meadow(spells());
        let id = format!("test.{cost}");
        assert!(offered(&g, &id), "{cost}");
        pay_by_hand(&mut g, &id, &["tap"], &[pick]);
    }
}

fn gems(n: usize, spells: Vec<CardDefinitionDSL>) -> Game {
    let gem = |i: usize| {
        device(
            &format!("test.gem{i}"),
            "gem",
            true,
            &any_color("CONTROLLER"),
        )
    };
    table((0..n).map(gem).collect(), spells)
}

#[test]
fn a_sacrificed_source_of_any_color_makes_a_spell_castable() {
    let spells = vec![
        sorcery("test.two", "{U}{R}", vec![]),
        sorcery("test.three", "{2}{G}", vec![]),
    ];
    let mut g = gems(2, spells);
    assert!(!offered(&g, "test.three"));
    assert!(offered(&g, "test.two"));
    pay_by_hand(&mut g, "test.two", &["gem", "gem"], &[1, 3]);
    assert!(g.board_ids().is_empty(), "both were sacrificed");
}

/// A gem that makes mana is gone and can't be the artifact to sacrifice too, however many ways
/// there are to choose the colors.
#[test]
fn a_sacrificed_source_pays_only_once() {
    let spells = || {
        vec![
            sorcery("test.two", "{2}", vec![sacrifice_an_artifact()]),
            sorcery("test.three", "{3}", vec![sacrifice_an_artifact()]),
        ]
    };
    assert!(!offered(&gems(2, spells()), "test.two"));
    let mut g = gems(3, spells());
    assert!(
        !offered(&g, "test.three"),
        "125 ways to choose colors, and none pays"
    );
    assert!(offered(&g, "test.two"));
    pay_by_hand(&mut g, "test.two", &["gem", "gem"], &[1, 3]);
}

fn kicks(helpers: usize, extra: Vec<Value>) -> usize {
    let mut abilities = vec![json!({"kind":"KEYWORD","keyword":"KICKER","abilityId":"k",
        "params":{"cost":[{"cost":"PAY_MANA","mana":"{1}"}],"multi":true}})];
    abilities.extend(extra);
    let mut board = vec![device("test.rock", "tap", false, &mana("{G}"))];
    board.extend(bears(helpers));
    let mut g = table(board, vec![sorcery("test.spell", "{G}", abilities)]);
    begin(&mut g, "test.spell");
    match pending(&g.e, g.s).unwrap().payload {
        ChoicePayload::ChooseCostsAndX {
            additional_costs, ..
        } => additional_costs.len(),
        q => panic!("{q:?}"),
    }
}

#[test]
fn convoke_and_reductions_pay_for_more_kicks() {
    let convoke = json!({"kind":"KEYWORD","keyword":"CONVOKE","abilityId":"c"});
    assert!(kicks(4, vec![convoke]) >= 4);
    let less = |n: u32| {
        json!({"kind":"STATIC","abilityId":"price","functionsIn":["STACK"],"effects":[
            {"type":"RULE","kind":"COST_REDUCTION","objects":{"ref":"SELF"},
                "cost":[{"cost":"PAY_MANA","mana":format!("{{{n}}}")}]}]})
    };
    assert!(kicks(0, vec![less(3)]) >= 3);
    assert!(
        kicks(0, vec![less(1_000_000)]) <= 100,
        "the question stays small"
    );
}
