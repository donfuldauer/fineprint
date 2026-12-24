// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The cards exiled to craft a permanent, as its own abilities refer to them (REQ-DSL-014,
//! REQ-ZONE-001, CR 702.167c): a `linkIds` entry on the CRAFT ability, read with
//! `{"ref":"LINKED","linkId":…}`. Black-box: public engine API and DSL 2.0 JSON only.

#[path = "spec_api_384_support.rs"]
mod support;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::fork::UnknownCardPrior;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::*;

/// The card with craft.
const HERO: &str = "test.hero";
const BEAR: &str = "test.bear";
const WOLF: &str = "test.wolf";
/// What the "enters" trigger of the back face gains for each exiled card.
const ON_ENTRY: i64 = 100;
/// What that trigger gains in any case, which shows that it ran.
const ENTERED: i64 = 1000;

fn linked() -> Value {
    json!({"ref": "LINKED", "linkId": "m"})
}
fn materials() -> Value {
    json!({ "COUNT": linked() })
}
/// An artifact with "Craft with a Bear and a Wolf {0}". Its back face counts the exiled cards
/// used to craft it: as it enters, and with a free ability. Another ability moves them to the
/// graveyard, which shows which cards they are.
fn hero() -> CardDefinitionDSL {
    let craft = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "CRAFT", "linkIds": ["m"],
        "params": {"materials": [has_subtype("Bear"), has_subtype("Wolf")],
            "cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let mut d = card(HERO, "Artifact", &["Clue"], "{0}", json!([craft]));
    d.layout = LayoutBehavior::DfcNonmodal;
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.hero_back".into();
    back.mana_cost = None;
    let each = json!({"MATH": {"op": "MUL", "lhs": lit(ON_ENTRY), "rhs": materials()}});
    back.abilities = serde_json::from_value(json!([
        button("count", &[], json!([gain(materials())])),
        button("release", &[], json!([move_to(linked(), "GRAVEYARD")])),
        triggered(
            "enter",
            on_event("ENTERS", itself()),
            json!([gain(lit(ENTERED)), gain(each)])
        ),
    ]))
    .unwrap();
    d.faces.push(back);
    d.seal().unwrap()
}

/// The `subtype` cards in `zones` that player 1 owns.
fn mine(zones: &[&str], subtype: &str) -> Value {
    json!({"zones": zones, "op": "AND",
        "conditions": [has_subtype(subtype), {"pred": "OWNED_BY", "player": you()}]})
}
/// Player 1 has a console that stages everything; each seat has a hero, a bear and a wolf.
fn table() -> Game {
    let all = ["HAND", "LIBRARY", "GRAVEYARD", "EXILE"];
    let to = |id: &str, from: &[&str], kin: &str, zone: &str| {
        button(id, &[], json!([move_to(mine(from, kin), zone)]))
    };
    // It enters with its front face up and then transforms.
    let turn = |whose: Value| {
        json!({"op": "TRANSFORM", "objects": {"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [has_subtype("Clue"), whose]}})
    };
    let own = json!({"pred": "OWNED_BY", "player": you()});
    let foreign = json!({"op": "NOT", "condition": own});
    let mut borrow = move_to(
        json!({"zones": ["HAND", "LIBRARY"], "op": "AND",
            "conditions": [has_subtype("Clue"), foreign]}),
        "BATTLEFIELD",
    );
    borrow["underControlOf"] = you();
    let flip = json!([move_to(mine(&all, "Clue"), "BATTLEFIELD"), turn(own)]);
    let token = |id: &str, kin: &str| {
        button(
            id,
            &[],
            json!([{"op": "CREATE_TOKEN", "count": lit(1), "inline": {"cardTypes": ["Creature"],
                "subtypes": [kin], "power": 1, "toughness": 1}}]),
        )
    };
    let buttons = vec![
        to("hero", &all, "Clue", "BATTLEFIELD"),
        to(
            "bear",
            &["HAND", "LIBRARY", "GRAVEYARD"],
            "Bear",
            "BATTLEFIELD",
        ),
        to("wolf", &["HAND", "LIBRARY"], "Wolf", "GRAVEYARD"),
        to("free_bear", &["EXILE"], "Bear", "GRAVEYARD"),
        to("exile_bear", &["GRAVEYARD"], "Bear", "EXILE"),
        to("bounce", &["BATTLEFIELD"], "Clue", "HAND"),
        button("flip", &[], flip),
        button("borrow", &[], json!([borrow, turn(foreign)])),
        token("token", "Bear"),
        token("wolf_token", "Wolf"),
        button(
            "copy",
            &[],
            json!([{"op": "CREATE_COPY_TOKEN", "of": kin("Clue")}]),
        ),
    ];
    let cards = vec![
        hero(),
        card(BEAR, "Creature", &["Bear"], "{0}", json!([])),
        card(WOLF, "Creature", &["Wolf"], "{0}", json!([])),
    ];
    Game::new(2, cards, buttons)
}
/// The hero, a bear on the battlefield (from `bear`) and a wolf in the graveyard.
fn staged(bear: &str) -> Game {
    let mut g = table();
    for b in ["hero", bear, "wolf"] {
        g.press(b, &[]);
    }
    g
}
/// The craft ability of the hero is on the stack; its cost is paid.
fn announce(g: &mut Game) {
    g.take(HERO, Some("k.k0"), &[]);
    assert_eq!(g.permanents(HERO).len(), 0, "exiled as a cost");
}
/// What player 1 gains while `act` runs and the stack empties.
fn gained(g: &mut Game, act: impl FnOnce(&mut Game)) -> i64 {
    let life = g.life(1);
    act(g);
    g.settle();
    g.life(1) - life
}
/// The hero, crafted with a bear and a wolf.
fn crafted() -> Game {
    let mut g = staged("bear");
    announce(&mut g);
    g.settle();
    assert_eq!(g.permanents(HERO).len(), 1);
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    g
}
fn exiled(g: &Game) -> Vec<String> {
    let v = g.t.view();
    let all = v["zones"]["exile"].as_array().unwrap().iter();
    let mut names: Vec<_> = all
        .map(|o| o["cardDefId"].as_str().unwrap_or("token").to_owned())
        .collect();
    names.sort();
    names
}
/// What the free ability "count" of the permanent `id` gains.
fn count_of(g: &mut Game, id: ObjectId) -> i64 {
    g.until("priority of player 1", |g| {
        g.has_priority() && g.t.request().chooser == P1
    });
    gained(g, |g| {
        let request = g.t.request();
        let ChoicePayload::PriorityAction { actions, .. } = &request.payload else {
            unreachable!()
        };
        let action = actions
            .iter()
            .find(|a| {
                matches!(a, R::Activate { object, ability_id }
                    if *object == id && ability_id == "count")
            })
            .unwrap_or_else(|| panic!("the back face is not up: {actions:?}"));
        g.answer(action.clone());
    })
}
fn count(g: &mut Game) -> i64 {
    let id = g.id(HERO);
    count_of(g, id)
}

/// REQ-DSL-014, REQ-ZONE-001, CR 702.167c, 702.167b. The abilities of the crafted permanent
/// refer to both materials, the permanent and the card from the graveyard, already as it
/// enters, and not to the card with craft itself.
#[test]
fn req_dsl_014_crafted_permanent_refers_to_its_materials() {
    let mut g = staged("bear");
    let entry = gained(&mut g, announce);
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    // Control: the ability "count" works and gains nothing by itself.
    let id = g.id(HERO);
    assert_eq!(count_of(&mut g, id), 2);
    assert_eq!(entry, ENTERED + 2 * ON_ENTRY, "as it enters");

    g.take(HERO, Some("release"), &[]);
    g.settle();
    assert_eq!(g.permanents(HERO).len(), 1, "it does not refer to itself");
    assert_eq!(exiled(&g), [""; 0]);
    for name in [BEAR, WOLF] {
        assert_eq!(g.held("graveyards", 1, name), 1, "{name}");
    }
    assert_eq!(count(&mut g), 0, "they are not in exile any more");
}

/// REQ-ZONE-001, CR 702.167c, 400.7. "Cards in exile": a material that left exile does not
/// count, also not once it is exiled again as a new object.
#[test]
fn req_zone_001_material_that_left_exile_stops_counting() {
    let mut g = crafted();
    assert_eq!(count(&mut g), 2);
    g.press("free_bear", &[]);
    assert_eq!(count(&mut g), 1);
    g.press("exile_bear", &[]);
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    assert_eq!(count(&mut g), 1, "another visit to exile");
}

/// REQ-ZONE-001, CR 702.167c, 400.7. The same when the material leaves exile before the craft
/// ability resolves.
#[test]
fn req_zone_001_material_that_left_exile_in_response_does_not_count() {
    let mut g = staged("bear");
    announce(&mut g);
    g.press("free_bear", &[]);
    g.press("exile_bear", &[]);
    g.settle();
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    assert_eq!(count(&mut g), 1);
}

/// REQ-ZONE-001, CR 702.167c, 111.7. A token is no card and is not in exile any more.
#[test]
fn req_zone_001_token_material_never_counts() {
    let mut g = staged("token");
    let entry = gained(&mut g, announce);
    assert_eq!(g.permanents(HERO).len(), 1, "crafted with a token");
    assert_eq!(exiled(&g), [WOLF]);
    assert_eq!(count(&mut g), 1);
    assert_eq!(entry, ENTERED + ON_ENTRY, "as it enters");
}

/// REQ-DSL-014, CR 702.167c. A permanent that a craft ability did not put onto the battlefield
/// refers to no card, whatever another permanent with the same abilities was crafted with.
#[test]
fn req_dsl_014_permanent_that_was_not_crafted_has_no_materials() {
    let mut g = table();
    g.press("flip", &[]);
    assert_eq!(count(&mut g), 0);

    let mut g = crafted();
    let own = g.id(HERO);
    g.press("borrow", &[]);
    let ids = heroes(&g);
    assert_eq!(ids.len(), 2);
    for id in ids {
        assert_eq!(count_of(&mut g, id), if id == own { 2 } else { 0 });
    }
}
/// The permanents of the hero card and the tokens that copy it.
fn heroes(g: &Game) -> Vec<ObjectId> {
    let v = g.t.view();
    let all = v["zones"]["battlefield"].as_array().unwrap().iter();
    all.filter(|o| {
        let kinds = &o["evaluatedCharacteristics"]["subtypes"];
        kinds.to_string().contains("Clue")
    })
    .map(|o| ObjectId::new(o["objectId"].as_str().unwrap()[4..].parse().unwrap()))
    .collect()
}

/// REQ-ZONE-001, CR 702.167c, 400.7. The permanent that comes back is a new object without
/// materials, although the cards are still in exile. Crafted again, it refers to the new ones.
#[test]
fn req_zone_001_returned_permanent_has_no_materials() {
    let mut g = crafted();
    g.press("bounce", &[]);
    g.press("flip", &[]);
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    assert_eq!(count(&mut g), 0);

    let mut g = crafted();
    g.press("bounce", &[]);
    g.press("free_bear", &[]);
    // The wolf stays in exile. The new materials are the same bear and a token.
    g.press("bear", &[]);
    g.press("hero", &[]);
    g.press("wolf_token", &[]);
    announce(&mut g);
    g.settle();
    assert_eq!(exiled(&g), [BEAR, WOLF]);
    assert_eq!(count(&mut g), 1, "the bear only");
}

/// REQ-DSL-014, CR 702.167c, 707.2, 607.2a. A token that copies the crafted permanent was not
/// put onto the battlefield by a craft ability.
#[test]
fn req_dsl_014_token_copy_has_no_materials() {
    let mut g = crafted();
    let own = g.id(HERO);
    let entry = gained(&mut g, |g| g.press("copy", &[]));
    assert_eq!(entry, ENTERED, "it enters with its back face up");
    let ids = heroes(&g);
    assert_eq!(ids.len(), 2);
    for id in ids {
        assert_eq!(count_of(&mut g, id), if id == own { 2 } else { 0 });
    }
}

/// Runs `f` in the session `id` and comes back.
fn within<T>(g: &mut Game, id: MatchSessionId, f: impl FnOnce(&mut Game) -> T) -> T {
    let live = std::mem::replace(&mut g.t.session, id);
    let out = f(g);
    g.t.session = live;
    out
}
/// Copies of the match: a plain fork, a fork sampled for each seat, and a restored save.
fn copies(g: &mut Game) -> Vec<MatchSessionId> {
    let believed: BTreeMap<_, _> = [HERO, BEAR, WOLF, CONSOLE]
        .map(|id| (id.to_owned(), 10))
        .into();
    let mut out: Vec<_> = [None, Some(P1), Some(P2)]
        .into_iter()
        .map(|viewer: Option<PlayerId>| {
            let lists = [P1, P2]
                .into_iter()
                .filter(|p| Some(*p) != viewer)
                .map(|p| (p, believed.clone()))
                .collect();
            let options = ForkOptions {
                determinize_for: viewer,
                fork_salt: Some(3),
                unknown_card_prior: UnknownCardPrior { lists },
            };
            g.t.engine.fork_match(g.t.session, options).unwrap()
        })
        .collect();
    let saved = g.t.engine.serialize_state(g.t.session).unwrap();
    out.push(g.t.engine.deserialize_state(&saved).unwrap());
    out
}

/// REQ-API-004, REQ-CORE-007, CR 702.167c. Forks and restored saves refer to the same cards,
/// whether they are made while the craft ability is on the stack or after it resolved.
#[test]
fn req_api_004_materials_survive_forks_and_saves() {
    let mut g = staged("bear");
    announce(&mut g);
    for id in copies(&mut g) {
        let got = within(&mut g, id, |g| {
            g.settle();
            count(g)
        });
        assert_eq!(got, 2, "copied with the ability on the stack");
    }
    g.settle();
    for id in copies(&mut g) {
        let got = within(&mut g, id, |g| {
            let both = count(g);
            g.press("free_bear", &[]);
            (both, count(g))
        });
        assert_eq!(got, (2, 1), "copied after the resolution");
    }
    assert_eq!(count(&mut g), 2, "the live match");
}
