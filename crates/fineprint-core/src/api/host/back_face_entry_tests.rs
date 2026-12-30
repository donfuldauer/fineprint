// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The entry rules of a land played with its back face up (#445). Synthetic cards only (R5).
use super::super::RulesEngine;
use super::super::test_support::{P1, defs};
use super::host_tests::world;
use super::*;
use crate::choice::{ChoiceSession, ChoiceValue, PendingChoiceRequest, Status};
use crate::interp::InterpEnv;
use fineprint_dsl::card::{CardFaceDSL, FaceKind, LayoutBehavior, SupportStatus};
use serde_json::{Value, json};

/// A face with the card types in `types`.
fn face(name: &str, types: &str, subtypes: &[&str], abilities: Value) -> CardFaceDSL {
    let mut f = defs().remove(0).faces.remove(0);
    f.name = name.into();
    f.card_types = types.split(' ').map(Into::into).collect();
    f.subtypes = subtypes.iter().map(|&s| s.into()).collect();
    f.abilities = serde_json::from_value(abilities).unwrap();
    f.mana_cost = None;
    f.power = types
        .contains("Creature")
        .then_some(fineprint_dsl::expr::ValueExpressionAST::Literal(1));
    f.toughness = f.power.clone();
    f
}

fn land(abilities: Value) -> CardFaceDSL {
    face("test.land", "Land", &[], abilities)
}

fn single(face: CardFaceDSL) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = "test.single".into();
    d.faces = vec![face];
    d
}

fn modal(front: CardFaceDSL, mut back: CardFaceDSL) -> CardDefinitionDSL {
    let mut d = single(front);
    d.card_def_id = "test.modal".into();
    d.layout = LayoutBehavior::DfcModal;
    back.name = "test.back".into();
    back.face_kind = FaceKind::Back;
    d.faces.push(back);
    d
}

/// `def` as a new card of P1 in `zone`.
fn put(w: &mut World, def: CardDefinitionDSL, zone: ZoneKind) -> ObjectId {
    let card = w.game.issue_card_id().unwrap();
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(&mut w.ids, card, P1, MoveRequest::new(zone))
        .unwrap();
    if zone == ZoneKind::Battlefield {
        w.permanents.enter(id, P1, 0).unwrap();
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
    }
    id
}

/// Runs `step` for the card `id`; gives the end state, its object there and the questions.
fn drive(
    w: World,
    id: ObjectId,
    step: impl Fn(&mut World, &mut ChoiceContext<'_>) -> Result<(), Interrupt>,
    answer: impl Fn(&PendingChoiceRequest) -> ChoiceResponse,
) -> (World, ObjectId, Vec<PendingChoiceRequest>) {
    let card = w.zones.object(id).unwrap().card;
    let mut session = ChoiceSession::start(w, step).unwrap();
    let mut asked = vec![];
    while let Some(request) = session.pending().cloned() {
        session
            .submit(request.request_id, answer(&request))
            .unwrap();
        asked.push(request);
    }
    let Status::Done { state, .. } = session.status() else {
        panic!("not done")
    };
    let new = state.zones.object_of_card(card).unwrap();
    (state.clone(), new, asked)
}

fn play(
    w: World,
    object: ObjectId,
    face_index: u32,
    answer: impl Fn(&PendingChoiceRequest) -> ChoiceResponse,
) -> (World, ObjectId, Vec<PendingChoiceRequest>) {
    let action = ChoiceResponse::PlayLand { object, face_index };
    drive(w, object, move |w, c| w.perform(P1, &action, c), answer)
}

fn usual(r: &PendingChoiceRequest) -> ChoiceResponse {
    r.default_on_timeout.clone()
}

/// `back` played as the back of `front` and as a single-faced land, in `w` with its other cards.
fn both(
    w: &World,
    front: CardFaceDSL,
    back: &CardFaceDSL,
    answer: impl Fn(&PendingChoiceRequest) -> ChoiceResponse,
) -> [(World, ObjectId, Vec<PendingChoiceRequest>); 2] {
    [(modal(front, back.clone()), 1), (single(back.clone()), 0)].map(|(def, index)| {
        let mut w = w.clone();
        let id = put(&mut w, def, ZoneKind::Hand);
        play(w, id, index, &answer)
    })
}

fn entry(id: &str, set: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":id,
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":set}]})
}

fn tapped() -> Value {
    entry("in", json!({"tapped":true}))
}

fn charge(n: i64) -> Value {
    entry("charge", json!({"counterKind":"charge","counterCount":n}))
}

fn keyword(name: &str, params: Value) -> Value {
    json!({"kind":"KEYWORD","abilityId":"key","keyword":name,"params":params})
}

/// Whether `id` is tapped, and its charge counters.
fn state(w: &World, id: ObjectId) -> (bool, i64) {
    let tapped = w.permanents.get(id).unwrap().status().tapped;
    (tapped, w.events.markers().counter(id, "charge"))
}

fn counter(w: &World, id: ObjectId, kind: &str) -> i64 {
    w.events.markers().counter(id, kind)
}

/// REQ-OBJ-002, REQ-EVENT-001. CR 712.9, 614.1c, 614.1d, 614.12. The table of #445.
#[test]
fn req_event_001_played_back_face_uses_its_own_entry_rules() {
    for (front, back, expected) in [
        (json!([]), json!([tapped()]), (true, 0)),
        (json!([tapped()]), json!([]), (false, 0)),
        (json!([]), json!([charge(2)]), (false, 2)),
        (json!([charge(2)]), json!([]), (false, 0)),
        (json!([tapped()]), json!([charge(2)]), (false, 2)),
    ] {
        let def = modal(land(front.clone()), land(back.clone()));
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, def.clone(), ZoneKind::Hand);
        let (w, id, _) = play(w, id, 1, usual);
        assert_eq!(state(&w, id), expected, "{front} / {back}");
        assert_eq!(w.face(id).unwrap().name, "test.back");
        // The front face keeps its own rules.
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, def, ZoneKind::Hand);
        let (w, id, _) = play(w, id, 0, usual);
        let own = |a: &Value| {
            (
                *a == json!([tapped()]),
                i64::from(*a == json!([charge(2)])) * 2,
            )
        };
        assert_eq!(state(&w, id), own(&front), "{front} / {back}");
    }
}

/// REQ-EVENT-001. CR 614.12, 614.12a. Optional, conditional, `asCreature`, as-enters and keyword
/// rules of the back face.
#[test]
fn req_event_001_every_kind_of_back_face_entry_rule_applies() {
    let mut optional = tapped();
    optional["optional"] = json!(true);
    let mut conditional = charge(1);
    conditional["condition"] = json!({"pred":"IS_LAND"});
    let mut noncreature = entry("no", json!({"counterKind":"odd","counterCount":1}));
    noncreature["match"]["filters"] = json!({"asCreature":false});
    let choose = json!({"kind":"REPLACEMENT","abilityId":"type",
        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
        "replaceWith":[{"op":"CHOOSE","store":"chosenType",
            "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CREATURE_TYPE"}}]});
    let fading = keyword("FADING", json!({"n":3}));
    let back = land(json!([optional, conditional, noncreature, choose, fading]));
    let front = face("test.front", "Creature", &[], json!([charge(5)]));
    let (w, _) = world(0, 0);
    let yes = |r: &PendingChoiceRequest| match usual(r) {
        ChoiceResponse::No => ChoiceResponse::Yes,
        other => other,
    };
    for (w, id, _) in both(&w, front, &back, yes) {
        assert_eq!(state(&w, id), (true, 1));
        assert_eq!(counter(&w, id, "odd"), 1);
        assert_eq!(counter(&w, id, "fade"), 3);
        assert!(w.memories.get(id).unwrap().choice("chosenType").is_some());
    }
}

/// REQ-EVENT-001. CR 702.155b, 715.2d. The chapters are those of the back face.
#[test]
fn req_event_001_back_face_saga_chooses_among_its_own_chapters() {
    let chapter = |n: i64| {
        json!({"kind":"TRIGGERED","abilityId":format!("c{n}"),
            "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT",
                "subject":{"ref":"SELF"},"filters":{"chapter":n}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]})
    };
    let read = json!({"kind":"KEYWORD","abilityId":"key","keyword":"READ_AHEAD"});
    let back = face(
        "test.saga",
        "Enchantment Land",
        &["Saga"],
        json!([read, chapter(1), chapter(2), chapter(3)]),
    );
    let (w, _) = world(0, 0);
    let third = |_: &PendingChoiceRequest| ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Number(3),
    };
    for (w, id, asked) in both(&w, land(json!([])), &back, third) {
        assert_eq!((asked.len(), asked[0].max), (1, 3));
        assert_eq!(counter(&w, id, "lore"), 3);
    }
}

/// REQ-EVENT-001. CR 702.38a, 614.12, 712.6a. The entrant has the creature types of its back face,
/// a card in hand those of its front face.
#[test]
fn req_event_001_back_face_amplify_compares_its_own_creature_types() {
    let (mut w, _) = world(0, 0);
    let bear = put(
        &mut w,
        single(face("test.bear", "Creature", &["Bear"], json!([]))),
        ZoneKind::Hand,
    );
    let elf = face("test.elf", "Creature", &["Elf"], json!([]));
    put(&mut w, single(elf.clone()), ZoneKind::Hand);
    let amplify = keyword("AMPLIFY", json!({"n":2}));
    let back = face("test.den", "Land Creature", &["Bear"], json!([amplify]));
    let show = |_: &PendingChoiceRequest| ChoiceResponse::SubmitObjectSelection {
        objects: vec![bear],
    };
    for (w, id, asked) in both(&w, elf, &back, show) {
        assert_eq!((asked.len(), asked[0].max), (1, 1));
        assert_eq!(counter(&w, id, "+1/+1"), 2);
    }
}

/// REQ-EVENT-001. CR 702.82a, 614.12a. The sacrifice comes before the land enters, so its static
/// ability makes nothing a creature yet.
#[test]
fn req_event_001_back_face_devour_reads_the_live_battlefield() {
    let animate = json!({"kind":"STATIC","abilityId":"animate","effects":[{"type":"CHAR",
        "affected":{"zones":["BATTLEFIELD"],"pred":"IS_LAND"},
        "layer":"4","modification":{"op":"ADD_TYPES","cardTypes":["Creature"]}}]});
    let back = land(json!([keyword("DEVOUR", json!({"n":1})), animate]));
    let (mut w, _) = world(0, 0);
    let other = put(&mut w, single(land(json!([]))), ZoneKind::Battlefield);
    for (w, id, asked) in both(&w, land(json!([])), &back, usual) {
        // Only the creature of `world`, not `other`.
        assert_eq!((asked.len(), asked[0].max), (1, 1));
        assert_eq!(counter(&w, id, "+1/+1"), 0);
        let types = w.object(other).unwrap().characteristics.card_types;
        assert!(types.contains("Creature"), "the static ability works later");
    }
}

/// REQ-EVENT-001. CR 614.12, 707.2, 712.9. A rule that copies its own source copies the back face.
#[test]
fn req_event_001_back_face_copying_itself_stays_the_back_face() {
    let copies = entry("copy", json!({"copyFrom":"SOURCE"}));
    let back = face("test.back", "Land", &[], json!([copies, charge(2)]));
    let (w, _) = world(0, 0);
    for (w, id, _) in both(&w, land(json!([tapped()])), &back, usual) {
        assert_eq!(state(&w, id), (false, 2));
        assert!(
            w.object(id)
                .unwrap()
                .characteristics
                .names
                .contains("test.back")
        );
    }
}

/// REQ-EVENT-001. CR 614.12, 707.2. A rule of another permanent copies that permanent, not the
/// land that enters.
#[test]
fn req_event_001_back_face_copies_the_permanent_whose_rule_says_so() {
    let mut rule = entry("copy", json!({"copyFrom":"SOURCE"}));
    rule["match"]["affected"] = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let watcher = face("test.watcher", "Artifact", &[], json!([rule]));
    let (mut w, _) = world(0, 0);
    put(&mut w, single(watcher), ZoneKind::Battlefield);
    let front = face("test.front", "Creature", &[], json!([]));
    for (w, id, _) in both(&w, front, &land(json!([])), usual) {
        let names = w.object(id).unwrap().characteristics.names;
        assert!(names.contains("test.watcher"), "{names:?}");
        assert_eq!(names.len(), 1, "{names:?}");
    }
}

/// REQ-EVENT-001. CR 614.12. A rule of another permanent sees the land that enters.
#[test]
fn req_event_001_other_permanents_modify_a_played_back_face() {
    let mut rule = tapped();
    rule["match"]["affected"] = json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"});
    let (mut w, _) = world(0, 0);
    put(&mut w, single(land(json!([rule]))), ZoneKind::Battlefield);
    let front = face("test.front", "Creature", &[], json!([]));
    for (w, id, _) in both(&w, front, &land(json!([charge(1)])), usual) {
        assert_eq!(state(&w, id), (true, 1));
    }
}

/// REQ-OBJ-002. CR 712.6a. Until it enters, a card played from the graveyard has the abilities of
/// its front face only.
#[test]
fn req_obj_002_card_in_a_graveyard_keeps_its_front_face() {
    let away = json!({"kind":"REPLACEMENT","abilityId":"away","functionsIn":["GRAVEYARD"],
        "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},
            "filters":{"to":"BATTLEFIELD"}},
        "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]});
    for (front, back, zone) in [
        (json!([away]), json!([]), ZoneKind::Exile),
        (json!([]), json!([away]), ZoneKind::Battlefield),
    ] {
        let (mut w, _) = world(0, 0);
        let id = put(&mut w, modal(land(front), land(back)), ZoneKind::Graveyard);
        let (w, id, _) = play(w, id, 1, usual);
        assert_eq!(w.zones.object(id).unwrap().zone.kind(), zone);
    }
}

/// REQ-OBJ-002, REQ-EVENT-001. CR 712.6a, 712.9. While another card is played with its back face,
/// a card that an effect moves enters with its front face.
#[test]
fn req_obj_002_moved_card_uses_its_front_face_during_a_play() {
    let def = modal(land(json!([tapped()])), land(json!([charge(2)])));
    let (mut w, _) = world(0, 0);
    let played = put(&mut w, def.clone(), ZoneKind::Hand);
    let moved = put(&mut w, def, ZoneKind::Hand);
    w.play.play_back = Some(played);
    let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.put_onto_battlefield(c, P1, moved).map(|_| ())
    };
    let (w, id, _) = drive(w, moved, step, usual);
    assert_eq!(state(&w, id), (true, 0));
    assert_eq!(w.face(id).unwrap().name, "test.land");
    assert_eq!(w.play.play_back, Some(played));
    assert_eq!(w.face(played).unwrap().name, "test.land");
}

/// REQ-EVENT-001. CR 614.12, 712.6e. A back face that was cast enters with its own rules.
#[test]
fn req_event_001_cast_back_face_keeps_its_entry_rules() {
    let thing = |rules| face("test.thing", "Artifact", &[], rules);
    let def = modal(thing(json!([tapped()])), thing(json!([charge(2)])));
    let (mut w, _) = world(0, 0);
    let id = put(&mut w, def, ZoneKind::Hand);
    w.play.play_back = Some(id);
    let spell = w
        .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
        .unwrap();
    assert_eq!(w.play.play_back, None);
    let step = move |w: &mut World, c: &mut ChoiceContext<'_>| {
        w.put_onto_battlefield(c, P1, spell).map(|_| ())
    };
    let (w, id, _) = drive(w, spell, step, usual);
    assert_eq!(state(&w, id), (false, 2));
}

/// REQ-ING-008, REQ-ING-010. CR 712.9, 614.12. The trial of a back-face land judges the back face
/// as it does the same single-faced land; a broken front face is refused for itself.
#[test]
fn req_ing_008_registration_tries_the_entry_rules_of_the_back_face() {
    let status = |def: CardDefinitionDSL| {
        let mut engine = RulesEngine::new();
        let id = def.card_def_id.clone();
        engine.register_parsed(def.seal().unwrap(), None).unwrap();
        engine.card_definition(&id).unwrap().support_status
    };
    let broken = entry(
        "odd",
        json!({"counterKind":"charge","counterCountFrom":"NOPE"}),
    );
    let chapterless = json!({"kind":"KEYWORD","abilityId":"key","keyword":"READ_AHEAD"});
    let amplify = keyword("AMPLIFY", json!({"n":1}));
    for (rules, usable) in [
        (json!([tapped(), charge(2)]), true),
        (json!([amplify]), true),
        (json!([broken]), false),
        (json!([chapterless]), false),
    ] {
        let good = |def| status(def) != SupportStatus::Unsupported;
        assert_eq!(good(single(land(rules.clone()))), usable, "{rules}");
        let back = modal(land(json!([])), land(rules.clone()));
        assert_eq!(good(back), usable, "back {rules}");
        let front = modal(land(rules.clone()), land(json!([])));
        assert_eq!(good(front), usable, "front {rules}");
    }
}
