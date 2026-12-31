// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-DSL-010, REQ-DSL-011, REQ-DSL-003. CR 101.2, 701.15, 701.21a, 701.48a, 701.50a, 701.57a,
//! 701.68b: what each player sacrifices when the count is about that player, the castable face of a
//! discovered card, and instructions that a "can't" or a missing object leaves undone.

#[path = "spec_api_board_support.rs"]
mod board;
use board::*;
use fineprint_core::api::IRulesEngine;
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, ChoiceType, PendingChoiceRequest};
use fineprint_core::view::Viewer;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use serde_json::{Value, json};

type Seen = Vec<PendingChoiceRequest>;

/// Activates `id` and answers with `f` (falling back to the scripted answer) until P1 has
/// priority with an empty stack again. Returns the non-priority questions.
fn run(
    g: &mut Game,
    id: &str,
    f: impl Fn(&PendingChoiceRequest) -> Option<ChoiceResponse>,
) -> Seen {
    let req = pending(&g.e, g.s).unwrap();
    let ChoicePayload::PriorityAction { actions, .. } = &req.payload else {
        panic!()
    };
    let a = actions
        .iter()
        .find(|a| matches!(a, ChoiceResponse::Activate { ability_id, .. } if ability_id == id))
        .unwrap_or_else(|| panic!("{id} not offered"))
        .clone();
    respond(&mut g.e, g.s, req.chooser, req.request_id, a).unwrap();
    let mut seen = vec![];
    for _ in 0..100 {
        let req = pending(&g.e, g.s).unwrap();
        if matches!(
            req.payload,
            ChoicePayload::PriorityAction {
                can_propose_shortcut: _,
                ..
            }
        ) && !format!("{:?}", req.reason).contains("701.57a")
        {
            let empty = g.view()["zones"]["stack"].as_array().unwrap().is_empty();
            if empty && req.chooser == P1 {
                return seen;
            }
        } else {
            seen.push(req.clone());
        }
        let a = f(&req).unwrap_or_else(|| scripted_answer(&req));
        respond(&mut g.e, g.s, req.chooser, req.request_id, a).unwrap();
    }
    panic!("unsettled")
}

fn none(_: &PendingChoiceRequest) -> Option<ChoiceResponse> {
    None
}

fn foe() -> Value {
    json!({"ref":"EACH_OPPONENT"})
}

fn gain(n: Value) -> Value {
    json!({"op":"GAIN_LIFE","player":you(),"amount":n})
}

fn lit(n: i64) -> Value {
    json!({"LITERAL":n})
}

fn hub(abilities: Vec<Value>) -> CardDefinitionDSL {
    card("test.hub", &["Artifact"], None, abilities)
}

fn token(player: Value, count: i64) -> Value {
    json!({"op":"CREATE_TOKEN","controller":player,"count":lit(count),
        "inline":{"cardTypes":["Creature"],"subtypes":["Fish"],"colors":["blue"],"power":2,"toughness":2}})
}

fn controllers(g: &Game) -> Vec<String> {
    let v = g.e.get_player_view(g.s, Viewer::Player(P1)).unwrap();
    let mut out: Vec<String> = v
        .zones
        .battlefield
        .iter()
        .map(|o| o.controller_id.clone())
        .collect();
    out.sort();
    out
}

fn hand(g: &Game, seat: &str) -> usize {
    g.view()["zones"]["hands"][seat].as_array().unwrap().len()
}

fn sacrificed(selector_count: Value, players: Value) -> Vec<String> {
    let mut g = Game::new(vec![hub(vec![
        act("make", free(), json!([token(you(), 2), token(foe(), 1)])),
        act(
            "sac",
            free(),
            json!([{"op":"SACRIFICE","player":players,"selector":creatures(),
            "count":{"COUNT":selector_count}}]),
        ),
    ])]);
    g.cast("test.hub");
    run(&mut g, "make", none);
    assert_eq!(controllers(&g).len(), 4);
    run(&mut g, "sac", none);
    controllers(&g)
}

fn theirs() -> Value {
    json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"CONTROLLED_BY","player":{"ref":"BOUND","var":"$effectRecipient"}}]})
}

#[test]
fn each_player_sacrifices_a_common_number() {
    assert_eq!(
        sacrificed(creatures(), json!({"players":"ALL_PLAYERS"})),
        ["PLAYER_1"]
    );
}

#[test]
fn each_player_sacrifices_all_they_control() {
    assert_eq!(
        sacrificed(theirs(), json!({"players":"ALL_PLAYERS"})),
        ["PLAYER_1"]
    );
}

#[test]
fn an_opponent_sacrifices_all_they_control() {
    assert_eq!(sacrificed(theirs(), foe()), ["PLAYER_1"; 3]);
}

/// Discovers a two-faced card; `front_target` makes the front face need a target nobody has.
/// The second face costs `back_cost`.
fn discovered(
    layout: LayoutBehavior,
    kinds: [FaceKind; 2],
    front_target: bool,
    back_cost: &str,
) -> (Game, Seen) {
    let sorcery = |id: &str, abilities| card(id, &["Sorcery"], None, abilities);
    let spell = |n: i64| json!({"kind":"SPELL","abilityId":"s","effect":[gain(lit(n))]});
    let aimed = json!({"kind":"SPELL","abilityId":"s",
        "targets":[{"slot":0,"min":1,"max":1,"selector":creatures()}],
        "effect":[{"op":"DESTROY","objects":{"ref":"TARGET","slot":0}}]});
    let adventurer = layout == LayoutBehavior::Adventurer;
    let mut two = if adventurer {
        let aura = json!({"kind":"KEYWORD","abilityId":"v","keyword":"VIGILANCE"});
        card("test.two", &["Creature"], Some((2, 2)), vec![aura])
    } else {
        sorcery(
            "test.two",
            vec![if front_target { aimed } else { spell(10) }],
        )
    };
    let mut back = sorcery("test.back", vec![spell(100)]).faces.remove(0);
    if adventurer {
        back.subtypes = vec!["Adventure".into()];
    }
    back.face_kind = kinds[1];
    back.mana_cost = Some(fineprint_dsl::mana::ManaCostDSL::parse(back_cost).unwrap());
    two.faces[0].face_kind = kinds[0];
    two.faces.push(back);
    two.layout = layout;
    let two = two.seal().unwrap();
    let mut g = Game::new(vec![
        hub(vec![act(
            "find",
            free(),
            json!([
            {"op":"MOVE","objects":{"zones":["HAND"],"pred":"OWNED_BY","player":you()},"toZone":"LIBRARY"},
            {"op":"DISCOVER","n":lit(5)}]),
        )]),
        two,
    ]);
    g.cast("test.hub");
    let seen = run(&mut g, "find", |r| match &r.payload {
        _ if r.choice_type == ChoiceType::ChooseOptionalTrigger
            && r.validate(&ChoiceResponse::Yes).is_ok() =>
        {
            Some(ChoiceResponse::Yes)
        }
        ChoicePayload::PriorityAction { actions, .. }
            if format!("{:?}", r.reason).contains("701.57a") =>
        {
            Some(actions[0].clone())
        }
        ChoicePayload::ChooseModes { labels, .. } => {
            let i = labels.iter().position(|l| l == "test.back").unwrap();
            Some(ChoiceResponse::SelectModes {
                modes: vec![i as _],
            })
        }
        _ => None,
    });
    (g, seen)
}
const SPLIT: [FaceKind; 2] = [FaceKind::LeftHalf, FaceKind::RightHalf];
const MODAL: [FaceKind; 2] = [FaceKind::Main, FaceKind::Back];
#[test]
fn either_castable_face_of_a_discovered_card_can_be_cast() {
    for front_target in [false, true] {
        let (g, seen) = discovered(LayoutBehavior::Split, SPLIT, front_target, "{0}");
        assert_eq!(g.life(), 119, "{seen:#?}");
        let (g, seen) = discovered(LayoutBehavior::DfcModal, MODAL, front_target, "{0}");
        assert_eq!(g.life(), 119, "{seen:#?}");
    }
    let kinds = [FaceKind::Main, FaceKind::Adventure];
    let (g, seen) = discovered(LayoutBehavior::Adventurer, kinds, false, "{0}");
    assert_eq!(g.life(), 119, "{seen:#?}");
}

#[test]
fn a_discovered_face_above_the_limit_cannot_be_cast() {
    let (g, seen) = discovered(LayoutBehavior::DfcModal, MODAL, true, "{5}");
    assert_eq!(g.life(), 119, "{seen:#?}");
    let (g, seen) = discovered(LayoutBehavior::DfcModal, MODAL, true, "{6}");
    assert_eq!(g.life(), 19, "{seen:#?}");
    assert_eq!(hand(&g, "PLAYER_1"), 1);
}

fn blighted(with_other: bool) -> (Game, Seen) {
    let guard = card(
        "test.guard",
        &["Creature"],
        Some((3, 3)),
        vec![json!({"kind":"STATIC",
        "abilityId":"no","effects":[{"type":"RULE","kind":"PROHIBITION","action":"PUT_COUNTERS",
        "objects":{"ref":"SELF"}}]})],
    );
    let blight = act(
        "blight",
        free(),
        json!([{"op":"REFLEXIVE_TRIGGER",
        "ifActionTaken":[{"op":"BLIGHT","n":lit(1)}],"effect":[gain(lit(10))]}]),
    );
    let mut cards = vec![hub(vec![blight]), guard];
    if with_other {
        cards.push(bear());
    }
    let ids: Vec<String> = cards.iter().map(|c| c.card_def_id.clone()).collect();
    let mut g = Game::new(cards);
    for id in &ids {
        g.cast(id);
    }
    let seen = run(&mut g, "blight", none);
    (g, seen)
}

#[test]
fn a_creature_without_counters_is_not_blighted() {
    let (g, seen) = blighted(true);
    assert_eq!(g.power("test.ref_bear"), 1, "life {} {seen:#?}", g.life());
}

#[test]
fn no_blight_without_a_creature_that_can_have_counters() {
    let (g, _) = blighted(false);
    assert_eq!(g.power("test.guard"), 3);
    // One life was paid for the activation, and nothing was gained for "if you do".
    assert_eq!(g.life(), 19);
}

#[test]
fn no_copies_forget_the_earlier_ones() {
    let seeds = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"op":"NOT","condition":{"pred":"IS_TOKEN"}}]});
    let make = act(
        "make",
        free(),
        json!([
        {"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"count":{"COUNT":seeds},"except":{"rememberAs":"made"}},
        gain(json!({"COUNT":{"ref":"REMEMBERED","key":"made"}}))]),
    );
    let drop = act(
        "drop",
        free(),
        json!([{"op":"SACRIFICE","player":you(),"selector":creatures(),"count":lit(1)}]),
    );
    let mut g = Game::new(vec![hub(vec![make, drop]), bear()]);
    g.cast("test.hub");
    g.cast("test.ref_bear");
    // The copies are of an artifact, so the bear alone is counted.
    run(&mut g, "make", none);
    assert_eq!(g.life(), 20, "19 + the one copy");
    run(&mut g, "drop", none);
    assert_eq!(g.life(), 19);
    run(&mut g, "make", none);
    assert_eq!(g.life(), 18, "no copy was made this time");
}

fn ban(causes: &str) -> Value {
    json!({"kind":"STATIC","abilityId":"ban","effects":[{"type":"RULE","kind":"PROHIBITION",
        "action":"DISCARD","causes":causes,"players":{"ref":"CONTROLLER"}}]})
}
/// P2 controls a creature with the ban; P1's ability runs `step` on it.
fn drawn_by_foe(step: Value) -> i64 {
    let give = act(
        "give",
        free(),
        json!([{"op":"GAIN_CONTROL","objects":{"ref":"SELF"},"player":foe(),
        "duration":{"kind":"PERMANENT"}}]),
    );
    let warden = card(
        "test.warden",
        &["Creature"],
        Some((2, 2)),
        vec![ban("OPPONENTS"), give],
    );
    let mut g = Game::new(vec![hub(vec![act("go", free(), step)]), warden]);
    g.cast("test.hub");
    g.cast("test.warden");
    run(&mut g, "give", none);
    assert_eq!(controllers(&g), ["PLAYER_1", "PLAYER_2"]);
    let before = hand(&g, "PLAYER_2") as i64;
    run(&mut g, "go", none);
    hand(&g, "PLAYER_2") as i64 - before
}

#[test]
fn a_player_who_cannot_discard_keeps_the_card() {
    assert_eq!(
        drawn_by_foe(json!([{"op":"DISCARD","player":foe(),"count":lit(1)}])),
        0
    );
}

#[test]
fn connive_discards_nothing_for_a_player_who_cannot() {
    assert_eq!(
        drawn_by_foe(json!([{"op":"CONNIVE","objects":creatures()}])),
        1
    );
}

#[test]
fn learn_offers_no_discard_to_a_player_who_cannot() {
    let learn = act(
        "learn",
        free(),
        json!([{"op":"NATIVE_EFFECT","id":"native.action.learn","version":1,"params":{}}]),
    );
    let mut g = Game::new(vec![hub(vec![learn, ban("CONTROLLER")]), bear()]);
    g.cast("test.hub");
    let seen = run(&mut g, "learn", |r| match &r.payload {
        ChoicePayload::SelectObjectsFromZone { .. } => panic!("offered a discard: {r:?}"),
        _ => None,
    });
    assert!(seen.is_empty(), "{seen:#?}");
}

#[test]
fn a_noncreature_permanent_is_not_goaded() {
    let goad = json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[{"op":"GOAD","objects":{"ref":"SELF"}}],
        "effect":[gain(lit(10))]});
    let animate = json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":[{"type":"CHAR","layer":"4",
        "affected":{"ref":"SELF"},"modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}},
        {"type":"CHAR","layer":"7b","affected":{"ref":"SELF"},"modification":{"op":"SET_BASE_PT","power":3,"toughness":3}}],
        "duration":{"kind":"UNTIL_END_OF_TURN"}});
    let marked = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"IS_CREATURE"},
        {"pred":"HAS_DESIGNATION","kind":"GOADED"}]}});
    let mut g = Game::new(vec![hub(vec![
        act("goad", free(), json!([goad])),
        act("animate", free(), json!([animate])),
        act("count", free(), json!([gain(marked)])),
    ])]);
    g.cast("test.hub");
    run(&mut g, "goad", none);
    let noncreature = g.life() - 19;
    run(&mut g, "animate", none);
    let a = g.life();
    run(&mut g, "count", none);
    let goaded = g.life() - a + 1;
    assert_eq!((noncreature, goaded), (0, 0));
}
