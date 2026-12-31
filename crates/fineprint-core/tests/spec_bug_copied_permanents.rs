// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Copies of double-faced, flipped and melded permanents, and of cards in other zones: mana value,
//! faces and exceptions (REQ-OBJ-002, REQ-LAYER-001, REQ-DSL-015; CR 202.3b, 202.3c, 707.2, 707.8a,
//! 707.9b, 710.2).

#[path = "spec_api_casting_leads_support.rs"]
mod support;
use fineprint_base::ids::ObjectId;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior};
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

const DFC: &str = "test.dfc";
const COPIER: &str = "test.copier";
const VANILLA: &str = "test.vanilla";

fn sub(zone: &str, s: &str) -> Value {
    within(zone, json!({"pred":"HAS_SUBTYPE","value":{"name":s}}))
}
fn copy_token(of: Value, except: Value) -> Value {
    let mut i = json!({"op":"CREATE_COPY_TOKEN","of":of});
    if !except.is_null() {
        i["except"] = except;
    }
    json!([i])
}
fn become_copy(who: &str, of: &str, except: Value) -> Value {
    let mut p = json!({"objects":sub("BATTLEFIELD",who),"of":sub("BATTLEFIELD",of),"duration":{"kind":"PERMANENT"}});
    if !except.is_null() {
        p["except"] = except;
    }
    json!([{"op":"NATIVE_EFFECT","id":"native.permanent.become_copy","version":1,"params":p}])
}
/// Front "test.dfc" 2/9 Elf cost {3}; other face "test.back" 5/9 Elf without a cost.
fn two(layout: LayoutBehavior, kind: FaceKind) -> CardDefinitionDSL {
    let mut c = with_power(card(DFC, "Creature", &["Elf"], "{3}", json!([])), 2);
    let mut b = with_power(card("test.back", "Creature", &["Elf"], "{0}", json!([])), 5)
        .faces
        .remove(0);
    b.face_kind = kind;
    b.mana_cost = None;
    c.faces.push(b);
    c.layout = layout;
    c.seal().unwrap()
}
fn dfc() -> CardDefinitionDSL {
    two(LayoutBehavior::DfcNonmodal, FaceKind::Back)
}
fn others() -> Vec<CardDefinitionDSL> {
    vec![
        with_power(card(COPIER, "Creature", &["Goblin"], "{1}", json!([])), 1),
        with_power(card(VANILLA, "Creature", &["Bear"], "{4}", json!([])), 3),
    ]
}
fn turn() -> Value {
    json!([{"op":"TRANSFORM","objects":sub("BATTLEFIELD","Elf")}])
}
fn newest(t: &Table) -> Value {
    let v = t.view();
    let b = v["zones"]["battlefield"].as_array().unwrap().clone();
    b.into_iter()
        .max_by_key(|o| o["objectId"].as_str().unwrap()[4..].parse::<u64>().unwrap())
        .unwrap()
}
fn by_id(t: &Table, id: ObjectId) -> Value {
    let v = t.view();
    v["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["objectId"] == format!("OBJ_{}", id.get()))
        .unwrap()
        .clone()
}
fn ch(o: &Value, k: &str) -> Value {
    o["evaluatedCharacteristics"][k].clone()
}
fn count(t: &Table) -> usize {
    t.view()["zones"]["battlefield"].as_array().unwrap().len()
}
/// Like `game`, but player 1's opening hand is one of each of `cards`.
fn dealt(cards: Vec<CardDefinitionDSL>) -> Table {
    use fineprint_core::api::{IRulesEngine, RulesEngine};
    let mut engine = RulesEngine::new();
    let ids: Vec<String> = cards.iter().map(|c| c.card_def_id.clone()).collect();
    let mut all = cards;
    all.push(card(FILLER, "Artifact", &[], "{99}", json!([])));
    let r = engine.register_card_definitions(all);
    assert!(r.rejected.is_empty(), "{r:?}");
    let mut c = cfg();
    c.format.deck.min_main = 1;
    c.format.deck.max_copies = 100;
    c.format.deck.max_main = Some(100);
    c.format.starting_hand_size = ids.len() as u32;
    c.format.card_policy.on_unsupported = fineprint_core::format::PolicyAction::Warn;
    c.starting_player = Some(P1);
    let mine: Vec<(&str, u32)> = ids.iter().map(|i| (i.as_str(), 1)).collect();
    c.decks = vec![deck(&mine), deck(&[(FILLER, 20)])];
    let session = start(&mut engine, c, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "PRECOMBAT_MAIN");
    t
}
fn play(t: &mut Table, id: &str, n: usize) -> ObjectId {
    pool(t, units(n, &[]));
    let h = found(t, "hands", id);
    cast(t, h, "NORMAL");
    complete(t);
    found(t, "battlefield", id)
}
fn press(t: &mut Table, c: ObjectId, id: &str) {
    activate(t, c, id);
    complete(t);
}

fn copied_back_mana_value(except: Value) -> Value {
    let mut cards = others();
    cards.extend([
        dfc(),
        console(&[
            ("turn", turn()),
            ("copy", become_copy("Goblin", "Elf", except)),
        ]),
    ]);
    let mut t = game(cards);
    let d = field(&mut t, DFC);
    let g = field(&mut t, COPIER);
    let c = field(&mut t, CONSOLE);
    press(&mut t, c, "turn");
    assert_eq!(ch(&by_id(&t, d), "name"), "test.back");
    assert_eq!(ch(&by_id(&t, d), "manaValue"), 3, "the original");
    press(&mut t, c, "copy");
    let o = by_id(&t, g);
    assert_eq!(ch(&o, "name"), "test.back");
    ch(&o, "manaValue")
}
#[test]
fn copy_of_a_back_face_has_mana_value_0() {
    assert_eq!(copied_back_mana_value(Value::Null), 0);
}
#[test]
fn copy_of_a_back_face_with_an_exception_has_mana_value_0() {
    assert_eq!(copied_back_mana_value(json!({"addSubtypes":["Goblin"]})), 0);
}
#[test]
fn melded_permanent_has_the_mana_value_of_its_fronts_and_its_copy_0() {
    let load = |s: &str| -> CardDefinitionDSL {
        let mut d: CardDefinitionDSL = serde_json::from_str(s).unwrap();
        d.faces[0].mana_cost = Some(ManaCostDSL::parse("{2}").unwrap());
        for f in &mut d.faces {
            f.subtypes = vec!["Elf".into()];
            f.abilities.clear();
        }
        d.seal().unwrap()
    };
    let meld = json!([{"op":"FOLLOW_MOVE","bind":"$m","body":[
        {"op":"MOVE","objects":sub("BATTLEFIELD","Elf"),"toZone":"EXILE"},
        {"op":"MELD","objects":{"ref":"BOUND","var":"$m"}}]}]);
    let mut cards = others();
    cards.extend([
        load(include_str!(
            "../../../tests/fixtures/cards/layouts/pair_one.json"
        )),
        load(include_str!(
            "../../../tests/fixtures/cards/layouts/pair_two.json"
        )),
        console(&[
            ("meld", meld),
            ("copy", become_copy("Goblin", "Elf", Value::Null)),
        ]),
    ]);
    let mut t = dealt(cards);
    play(&mut t, "test.pair_one", 2);
    play(&mut t, "test.pair_two", 2);
    let g = play(&mut t, COPIER, 1);
    let c = play(&mut t, CONSOLE, 0);
    press(&mut t, c, "meld");
    let m = newest(&t);

    press(&mut t, c, "copy");
    let o = by_id(&t, g);
    assert_eq!(ch(&o, "name"), ch(&m, "name"));
    assert_eq!(ch(&o, "manaValue"), 0, "the copy");
    assert_eq!(ch(&m, "manaValue"), 4, "the original");
}

fn transformed_token(zone: Option<ZoneId>) {
    let name = if zone.is_some() {
        "GRAVEYARD"
    } else {
        "BATTLEFIELD"
    };
    let mut t = game(vec![
        dfc(),
        console(&[
            ("turn", turn()),
            ("copy", copy_token(sub(name, "Elf"), Value::Null)),
        ]),
    ]);
    match zone {
        Some(z) => {
            put(&mut t, DFC, z, P1);
        }
        None => {
            field(&mut t, DFC);
        }
    }
    let c = field(&mut t, CONSOLE);
    press(&mut t, c, "copy");
    assert_eq!(ch(&newest(&t), "name"), DFC);
    press(&mut t, c, "turn");
    assert_eq!(ch(&newest(&t), "name"), "test.back", "the token transforms");
}
#[test]
fn token_copy_of_a_graveyard_card_has_both_faces() {
    transformed_token(Some(ZoneId::Graveyard(P1)));
}
#[test]
fn token_copy_of_a_permanent_has_both_faces() {
    transformed_token(None);
}

fn copy_of_flip_card(flip: bool, by_become: bool) {
    let f = json!([{"op":"NATIVE_EFFECT","id":"native.permanent.flip","version":1,"params":{"objects":sub("BATTLEFIELD","Elf")}}]);
    let mut cards = others();
    cards.extend([
        two(LayoutBehavior::Flip, FaceKind::Flipped),
        console(&[
            ("flip", f),
            ("copy", copy_token(sub("BATTLEFIELD", "Elf"), Value::Null)),
            ("become", become_copy("Goblin", "Elf", Value::Null)),
        ]),
    ]);
    let mut t = game(cards);
    let d = field(&mut t, DFC);
    let g = field(&mut t, COPIER);
    let c = field(&mut t, CONSOLE);
    if flip {
        press(&mut t, c, "flip");
        assert_eq!(ch(&by_id(&t, d), "name"), "test.back");
    }
    let o = if by_become {
        press(&mut t, c, "become");
        by_id(&t, g)
    } else {
        press(&mut t, c, "copy");
        newest(&t)
    };
    assert_eq!(
        (
            ch(&o, "name"),
            ch(&o, "power"),
            o["status"]["flipped"].clone()
        ),
        (json!(DFC), json!(2), json!(false))
    );
}
#[test]
fn token_copy_of_a_flipped_permanent_is_unflipped() {
    copy_of_flip_card(true, false);
}
#[test]
fn becoming_a_copy_of_a_flipped_permanent_is_unflipped() {
    copy_of_flip_card(true, true);
}
#[test]
fn token_copy_of_an_unflipped_permanent() {
    copy_of_flip_card(false, false);
}

fn token_faces(of: &str, except: Value, key: &str, turned: bool) -> (Value, Value) {
    let mut cards = others();
    cards.extend([
        dfc(),
        console(&[
            ("turn", turn()),
            ("copy", copy_token(sub("BATTLEFIELD", of), except)),
        ]),
    ]);
    let mut t = game(cards);
    field(&mut t, if of == "Elf" { DFC } else { VANILLA });
    let c = field(&mut t, CONSOLE);
    if turned {
        press(&mut t, c, "turn");
    }
    press(&mut t, c, "copy");
    let first = ch(&newest(&t), key);
    press(&mut t, c, "turn");
    (first, ch(&newest(&t), key))
}
fn black() -> Value {
    json!({"colors":["black"]})
}
#[test]
fn color_exception_of_a_one_faced_token() {
    let (a, _) = token_faces("Bear", black(), "colors", false);
    assert!(a.to_string().contains('B'), "{a}");
}
fn on_both_faces(except: Value, turned: bool) {
    let want = token_faces("Bear", except.clone(), "colors", false).0;
    assert_eq!(
        token_faces("Elf", except, "colors", turned),
        (want.clone(), want)
    );
}
#[test]
fn color_exception_on_both_faces() {
    on_both_faces(black(), false);
}
#[test]
fn color_exception_on_both_faces_of_a_transformed_token() {
    on_both_faces(black(), true);
}
#[test]
fn added_color_on_both_faces() {
    on_both_faces(json!({"addColors":["black"]}), false);
}
#[test]
fn power_exception_on_both_faces() {
    assert_eq!(
        token_faces("Elf", json!({"power":7}), "power", false),
        (json!(7), json!(7))
    );
}

fn token_of_a_copy(turned: bool) {
    let mut cards = others();
    cards.extend([
        dfc(),
        console(&[
            ("turn", turn()),
            ("become", become_copy("Elf", "Bear", Value::Null)),
            // The changed permanent is the only tapped one.
            (
                "copy",
                copy_token(
                    within(
                        "BATTLEFIELD",
                        both(&[json!({"pred":"TAPPED"}), json!({"pred":"IS_CREATURE"})]),
                    ),
                    Value::Null,
                ),
            ),
            (
                "tap",
                json!([{"op":"TAP_OR_UNTAP","action":"TAP","objects":sub("BATTLEFIELD","Elf")}]),
            ),
        ]),
    ]);
    let mut t = game(cards);
    let d = field(&mut t, DFC);
    field(&mut t, VANILLA);
    let c = field(&mut t, CONSOLE);
    if turned {
        press(&mut t, c, "turn");
    }
    press(&mut t, c, "tap");
    press(&mut t, c, "become");
    let o = by_id(&t, d);
    assert_eq!(
        (ch(&o, "name"), ch(&o, "manaValue")),
        (json!(VANILLA), json!(4)),
        "the original"
    );
    let n = count(&t);
    press(&mut t, c, "copy");
    assert_eq!(count(&t), n + 1);
    let o = newest(&t);
    assert_eq!(
        (ch(&o, "name"), ch(&o, "manaValue")),
        (json!(VANILLA), json!(4)),
        "the token: {o}"
    );
}
#[test]
fn token_copy_of_a_turned_copy_keeps_the_mana_value() {
    token_of_a_copy(true);
}
#[test]
fn token_copy_of_a_copy_keeps_the_mana_value() {
    token_of_a_copy(false);
}
/// A copy of the token has its colors too, on both faces.
#[test]
fn color_exception_survives_a_copy_of_the_token() {
    for except in [black(), json!({"addColors":["black"]})] {
        let mut cards = others();
        let tapped = within(
            "BATTLEFIELD",
            both(&[json!({"pred":"TAPPED"}), json!({"pred":"IS_CREATURE"})]),
        );
        let token = both(&[
            json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}}),
            json!({"op":"NOT","condition":{"pred":"TAPPED"}}),
        ]);
        cards.extend([dfc(), console(&[
            ("tap", json!([{"op":"TAP_OR_UNTAP","action":"TAP","objects":sub("BATTLEFIELD","Elf")}])),
            ("copy", copy_token(tapped, except)),
            ("again", copy_token(within("BATTLEFIELD", token), Value::Null)),
            ("turn", turn()),
        ])]);
        let mut t = game(cards);
        field(&mut t, DFC);
        let c = field(&mut t, CONSOLE);
        for button in ["tap", "copy", "again"] {
            press(&mut t, c, button);
        }
        assert_eq!(count(&t), 4);
        assert_eq!(ch(&newest(&t), "colors"), json!(["B"]));
        press(&mut t, c, "turn");
        assert_eq!(ch(&newest(&t), "name"), "test.back");
        assert_eq!(ch(&newest(&t), "colors"), json!(["B"]));
    }
}
