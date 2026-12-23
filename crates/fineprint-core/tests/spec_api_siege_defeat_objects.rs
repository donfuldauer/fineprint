// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001, REQ-OBJ-002, REQ-CAST-001: which permanents have the intrinsic ability of a Siege
//! (copies, type changes, ability removal), which object the ability finds, who casts it, and the
//! costs that still apply (CR 310.12b, 400.7, 707.2, 613.1). Live matches, synthetic cards.
#[path = "spec_api_siege_defeat_support.rs"]
mod s;

use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior};
use s::*;
use serde_json::{Value, json};

const YOU: &str = "PLAYER_1";
const THEM: &str = "PLAYER_2";

fn defeat() -> (&'static str, Value) {
    ("defeat", json!([pull(DEFENSE)]))
}
fn battles() -> Value {
    of_type("Battle")
}
fn no_abilities() -> Value {
    char_effect("6", battles(), json!({"op": "REMOVE_ALL_ABILITIES"}))
}
/// "Battles are Sieges in addition to their other types."
fn all_sieges() -> CardDefinitionDSL {
    law(char_effect(
        "4",
        battles(),
        json!({"op": "ADD_TYPES", "subtypes": ["Siege"]}),
    ))
}
/// A nonmodal double-faced battle that is no Siege, with the back face of the Siege under test.
fn fort() -> CardDefinitionDSL {
    double(
        battle("test.fort", &[], Some(DEFENSE as u32), "{3}", json!([])),
        creature_back(),
        LayoutBehavior::DfcNonmodal,
    )
}

// ---------------------------------------------------------------------------------------------
// Copies.

/// A Siege with "Enchantments enter as a copy of this" and "Pay 1 life: Remove the defense
/// counters from this", which its copies have too.
fn model() -> CardDefinitionDSL {
    let mut c = siege(creature_back());
    c.faces[0].abilities = serde_json::from_value(json!([
        {"kind": "REPLACEMENT", "abilityId": "copy", "tierHint": "COPY_ETB",
            "match": {"event": "ENTERS", "affected": {"zones": ["BATTLEFIELD"],
                "pred": "HAS_CARD_TYPE", "value": {"name": "Enchantment"}}},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"copyFrom": "SOURCE"}}]},
        {"kind": "ACTIVATED", "abilityId": "crumble",
            "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}],
            "effect": [{"op": "REMOVE_COUNTERS", "objects": itself(), "kind": "defense",
                "count": lit(DEFENSE)}]}
    ]))
    .unwrap();
    c.seal().unwrap()
}

/// Uses "crumble" of the permanent `object` and resolves only it.
fn crumble(t: &mut Table, object: &Value) {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("{:?}", t.request())
    };
    let action = actions
        .iter()
        .find(|a| {
            matches!(a, R::Activate { object: o, ability_id }
                if ability_id == "crumble" && *object == format!("OBJ_{}", o.get()))
        })
        .unwrap_or_else(|| panic!("{object}: {actions:?}"))
        .clone();
    submit(t, action);
    let own = stack(t)[0]["objectId"].clone();
    while stack(t).iter().any(|o| o["objectId"] == own) {
        submit(t, R::PassPriority);
    }
}

/// Player 1's match with the model on the battlefield and `copier` having entered as its copy.
fn copied(copier: CardDefinitionDSL) -> (Table, Value) {
    let id = copier.card_def_id.clone();
    let put = json!([put_from_hand(you(), "Enchantment")]);
    let mut t = deployed(
        vec![model(), copier, console(&[deploy(), ("enter", put)])],
        &[],
    );
    let card = t.objects("hands", &id)[0]["cardId"].clone();
    fire(&mut t, "enter");
    settle(&mut t, true);
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "battlefield");
    assert_eq!(shows(&o).0, SIEGE, "it entered as a copy: {o}");
    assert_eq!(shows(&o).1, ["BATTLE"]);
    assert_eq!(o["counters"]["defense"], DEFENSE, "{o}");
    (t, card)
}

fn copier(id: &str) -> CardDefinitionDSL {
    card(id, "Enchantment", &[], "{4}", json!([]))
}

/// REQ-SBA-001, REQ-OBJ-002; CR 310.12b, 707.2, 712.7: a single-faced or modal card that became a
/// copy of a Siege has the ability; it is exiled and stays there, and nothing is asked.
#[test]
fn req_sba_001_copy_on_another_layout_is_exiled_without_a_question() {
    let single = copier("test.copier");
    let modal = double(
        copier("test.copier"),
        card("test.copier_back", "Creature", &[], "{0}", json!([])),
        LayoutBehavior::DfcModal,
    );
    for def in [single, modal] {
        let layout = def.layout;
        let (mut t, card) = copied(def);
        let object = place(&t, &card).1["objectId"].clone();
        crumble(&mut t, &object);
        assert_one_trigger(&t, &card, YOU);
        assert_eq!(settle(&mut t, true), [], "{layout}: no question");
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "exile", "{layout}");
        // The copy effect ended with the permanent (CR 400.7).
        assert_eq!(shows(&o).0, "test.copier", "{layout}");
        // The Siege that was copied is untouched.
        let model = permanent_card(&t, SIEGE);
        assert_eq!(place(&t, &model).1["counters"]["defense"], DEFENSE);
    }
}

/// REQ-SBA-001, REQ-OBJ-002; CR 310.12b, 707.2, 712.8a, 202.3b: a nonmodal double-faced card that
/// became a copy of a Siege is cast with its own back face and the mana value of its own front.
#[test]
fn req_obj_002_copy_on_a_nonmodal_card_is_cast_with_its_own_back_face() {
    let own_back = card("test.copier_back", "Creature", &[], "{0}", json!([]));
    let def = double(copier("test.copier"), own_back, LayoutBehavior::DfcNonmodal);
    let (mut t, card) = copied(def);
    let object = place(&t, &card).1["objectId"].clone();
    crumble(&mut t, &object);
    assert_one_trigger(&t, &card, YOU);
    assert_eq!(offer(&mut t).chooser, P1);
    submit(&mut t, R::Yes);
    finish(&mut t, true);
    let expected = face("test.copier_back", "Creature", 4);
    assert_spell(&t, &card, YOU, &expected);
    settle(&mut t, true);
    let (zone, o) = place(&t, &card);
    assert_eq!((zone.as_str(), shows(&o)), ("battlefield", expected));
}

/// REQ-SBA-001; CR 310.12b, 111.7, 111.8, 707.8a: a token that is a copy of a Siege (double-faced
/// or not) triggers, is exiled and ceases to exist; nothing is asked and nothing is cast.
#[test]
fn req_sba_001_token_copy_ceases_to_exist() {
    let single = siege_front(SIEGE);
    for def in [single, siege(creature_back())] {
        let layout = def.layout;
        let tokens = json!({"zones": ["BATTLEFIELD"], "pred": "IS_TOKEN"});
        // The added counters keep the token alive whether or not it entered with its own.
        let copy = json!([
            {"op": "CREATE_COPY_TOKEN", "of": battles()},
            {"op": "PUT_COUNTERS", "objects": tokens, "kind": "defense", "count": lit(1)}
        ]);
        let kill = json!([{"op": "REMOVE_COUNTERS", "kind": "defense", "count": lit(20),
            "objects": tokens}]);
        let mut t = deployed(
            vec![def, console(&[deploy(), ("copy", copy), ("kill", kill)])],
            &[],
        );
        let original = permanent_card(&t, SIEGE);
        fire(&mut t, "copy");
        settle(&mut t, true);
        let before = board(&t);
        assert_eq!(before.len(), 3, "console, Siege and token: {before:?}");
        fire(&mut t, "kill");
        assert_eq!(stack(&t).len(), 1, "{layout}: the token's ability");
        let life = t.life(1);
        assert_eq!(settle(&mut t, true), [], "{layout}: no question");
        assert_eq!(board(&t).len(), 2, "{layout}: {:?}", board(&t));
        assert_eq!(t.view()["zones"]["exile"], json!([]), "{layout}");
        assert_eq!(t.life(1), life);
        let (zone, o) = place(&t, &original);
        assert_eq!(zone, "battlefield");
        assert_eq!(o["counters"]["defense"], DEFENSE);
    }
}
fn board(t: &Table) -> Vec<Value> {
    let v = t.view();
    v["zones"]["battlefield"].as_array().unwrap().clone()
}

// ---------------------------------------------------------------------------------------------
// Which permanents have the ability.

/// REQ-SBA-001; CR 310.12b, 613.1f, 704.5v: a Siege that lost all abilities does not trigger; it
/// is put into the graveyard. The effect may be older or newer than the Siege.
#[test]
fn req_sba_001_siege_without_abilities_goes_to_the_graveyard() {
    for older in [true, false] {
        let mute = law(no_abilities());
        let first: &[&str] = if older { &["test.law"] } else { &[] };
        let mut t = deployed(
            vec![siege(creature_back()), mute, console(&[deploy(), defeat()])],
            first,
        );
        let card = permanent_card(&t, SIEGE);
        if !older {
            t.act("test.law", None);
        }
        assert_eq!(place(&t, &card).1["counters"]["defense"], DEFENSE);
        fire(&mut t, "defeat");
        assert_eq!(stack(&t), Vec::<Value>::new(), "older: {older}");
        assert_eq!(settle(&mut t, true), [], "older: {older}");
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "graveyards", "older: {older}");
        assert_eq!(shows(&o), front_face());
    }
}

/// REQ-SBA-001; CR 113.7a, 310.12b: abilities lost after the trigger do not stop it.
#[test]
fn req_sba_001_abilities_lost_after_the_trigger_do_not_matter() {
    let mut t = deployed(
        vec![
            siege(creature_back()),
            console(&[
                deploy(),
                defeat(),
                ("mute", json!([this_turn(no_abilities())])),
            ]),
        ],
        &[],
    );
    let card = permanent_card(&t, SIEGE);
    fire(&mut t, "defeat");
    fire(&mut t, "mute");
    assert_one_trigger(&t, &card, YOU);
    offer(&mut t);
    settle(&mut t, true);
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "battlefield");
    assert_eq!(shows(&o), face(BACK, "Creature", FRONT_MV));
}

/// REQ-SBA-001; CR 310.12b, 613.1d, 704.5v, 704.5w: the ability follows the evaluated subtype. A
/// battle that is no Siege does not trigger and goes to the graveyard; the same battle that an
/// effect made a Siege triggers and is cast transformed.
#[test]
fn req_sba_001_ability_follows_the_evaluated_subtype() {
    for made_siege in [false, true] {
        let mut t = deployed(
            vec![fort(), all_sieges(), console(&[deploy(), defeat()])],
            &[],
        );
        let card = permanent_card(&t, "test.fort");
        if made_siege {
            t.act("test.law", None);
        }
        fire(&mut t, "defeat");
        if made_siege {
            assert_one_trigger(&t, &card, YOU);
            offer(&mut t);
            settle(&mut t, true);
            let (zone, o) = place(&t, &card);
            assert_eq!(zone, "battlefield");
            assert_eq!(shows(&o), face(BACK, "Creature", FRONT_MV));
        } else {
            assert_eq!(stack(&t), Vec::<Value>::new());
            assert_eq!(settle(&mut t, true), []);
            assert_eq!(zone_of(&t, &card), "graveyards");
        }
    }
}

/// REQ-SBA-001; CR 310.12b, 613.1d, 613.1f: with both a type change and an effect that removes all
/// abilities, the removal wins (layer 6 after layer 4), whichever effect is older.
#[test]
fn req_sba_001_removal_beats_a_gained_siege_subtype_in_both_orders() {
    for order in [["types", "mute"], ["mute", "types"]] {
        let types = char_effect(
            "4",
            battles(),
            json!({"op": "ADD_TYPES", "subtypes": ["Siege"]}),
        );
        let mut t = deployed(
            vec![
                fort(),
                console(&[
                    deploy(),
                    defeat(),
                    ("types", json!([this_turn(types)])),
                    ("mute", json!([this_turn(no_abilities())])),
                ]),
            ],
            &[],
        );
        let card = permanent_card(&t, "test.fort");
        for ability in order {
            fire(&mut t, ability);
        }
        fire(&mut t, "defeat");
        assert_eq!(stack(&t), Vec::<Value>::new(), "{order:?}");
        assert_eq!(settle(&mut t, true), [], "{order:?}");
        assert_eq!(zone_of(&t, &card), "graveyards", "{order:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// What the ability finds.

/// REQ-SBA-001; CR 310.12b, 400.7, 400.7j: something else moved the Siege before the ability
/// resolves: nothing happens, wherever the card is now (also in exile), and nothing is asked.
#[test]
fn req_sba_001_departed_siege_is_not_cast() {
    for (zone, place_name) in [
        ("EXILE", "exile"),
        ("GRAVEYARD", "graveyards"),
        ("HAND", "hands"),
        ("LIBRARY", "libraries"),
    ] {
        let mut t = deployed(
            vec![
                siege(creature_back()),
                console(&[deploy(), defeat(), ("away", json!([send_battles(zone)]))]),
            ],
            &[],
        );
        let card = permanent_card(&t, SIEGE);
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        fire(&mut t, "away");
        assert_eq!(stack(&t).len(), 1, "{zone}: the trigger is still there");
        let object = place(&t, &card);
        assert_eq!(object.0, place_name);
        assert_eq!(settle(&mut t, true), [], "{zone}: no question");
        let now = place(&t, &card);
        assert_eq!(now.0, place_name);
        assert_eq!(now.1["objectId"], object.1["objectId"], "{zone}: not moved");
    }
}

/// REQ-SBA-001; CR 310.12b, 400.7: the Siege left and came back before the ability resolves: the
/// permanent is a new object, which the ability does not find.
#[test]
fn req_sba_001_returned_siege_is_another_object() {
    let back = json!({"op": "MOVE", "toZone": "BATTLEFIELD", "objects": {"zones": ["EXILE"]}});
    let blink = json!([send_battles("EXILE"), back]);
    let mut t = deployed(
        vec![
            siege(creature_back()),
            console(&[deploy(), defeat(), ("blink", blink)]),
        ],
        &[],
    );
    let card = permanent_card(&t, SIEGE);
    let old = place(&t, &card).1["objectId"].clone();
    fire(&mut t, "defeat");
    fire(&mut t, "blink");
    let (zone, new) = place(&t, &card);
    assert_eq!(zone, "battlefield");
    assert_ne!(new["objectId"], old);
    let asked = settle(&mut t, true);
    assert!(!asked.iter().any(is_offer), "{asked:?}");
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "battlefield");
    assert_eq!(shows(&o), front_face());
    assert_eq!(o["counters"]["defense"], DEFENSE);
}

/// REQ-SBA-001; CR 310.12b, 704.5v, 704.5w: while the trigger is on the stack the permanent stops
/// being a Siege. Still a battle, it goes to the graveyard at once and nothing is cast. No battle
/// any more, it stays, is exiled by the ability and may be cast.
#[test]
fn req_sba_001_siege_that_changes_type_under_its_trigger() {
    for (types, still_battle) in [
        (json!({"op": "SET_TYPES", "subtypes": []}), true),
        (
            json!({"op": "SET_TYPES", "cardTypes": ["Artifact"], "subtypes": []}),
            false,
        ),
    ] {
        for yes in [true, false] {
            let change = json!([this_turn(char_effect("4", battles(), types.clone()))]);
            let mut t = deployed(
                vec![
                    siege(creature_back()),
                    console(&[deploy(), defeat(), ("change", change)]),
                ],
                &[],
            );
            let card = permanent_card(&t, SIEGE);
            fire(&mut t, "defeat");
            assert_one_trigger(&t, &card, YOU);
            fire(&mut t, "change");
            assert_eq!(stack(&t).len(), 1, "the trigger is still on the stack");
            if still_battle {
                assert_eq!(zone_of(&t, &card), "graveyards", "at once");
                assert_eq!(settle(&mut t, yes), [], "no question");
                assert_eq!(zone_of(&t, &card), "graveyards");
                continue;
            }
            assert_eq!(zone_of(&t, &card), "battlefield");
            assert_eq!(offer(&mut t).chooser, P1);
            settle(&mut t, yes);
            let (zone, o) = place(&t, &card);
            let expected = if yes {
                ("battlefield", face(BACK, "Creature", FRONT_MV))
            } else {
                ("exile", front_face())
            };
            assert_eq!((zone.as_str(), shows(&o)), expected);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Who casts.

/// REQ-SBA-001, REQ-CAST-001; CR 113.8, 603.3a, 310.12b: the player who controlled the Siege when
/// the ability triggered casts it. Control given away before the trigger moves the offer; control
/// given away after it does not.
#[test]
fn req_sba_001_controller_at_trigger_time_casts() {
    for before in [true, false] {
        for yes in [true, false] {
            let give = json!([hand_over(opponent(), "Battle")]);
            let mut t = deployed(
                vec![
                    siege(creature_back()),
                    console(&[deploy(), defeat(), ("give", give)]),
                ],
                &[],
            );
            let card = permanent_card(&t, SIEGE);
            if before {
                fire(&mut t, "give");
            }
            fire(&mut t, "defeat");
            let (caster, name) = if before { (P2, THEM) } else { (P1, YOU) };
            assert_one_trigger(&t, &card, name);
            if !before {
                fire(&mut t, "give");
            }
            assert_eq!(place(&t, &card).1["controllerId"], THEM);
            assert_eq!(offer(&mut t).chooser, caster, "given before: {before}");
            submit(&mut t, if yes { R::Yes } else { R::No });
            finish(&mut t, true);
            if yes {
                assert_spell(&t, &card, name, &face(BACK, "Creature", FRONT_MV));
            }
            settle(&mut t, true);
            let (zone, o) = place(&t, &card);
            assert_eq!(o["ownerId"], YOU);
            if yes {
                assert_eq!(zone, "battlefield");
                assert_eq!(o["controllerId"], name, "given before: {before}");
                assert_eq!(shows(&o), face(BACK, "Creature", FRONT_MV));
            } else {
                assert_eq!(zone, "exile");
            }
        }
    }
}

/// REQ-SBA-001, REQ-CAST-001; CR 310.12b, 400.3: another player owns the card: it is exiled as its
/// owner's card, the caster controls the spell and the permanent, and a countered or resolved
/// card goes to its owner's graveyard.
#[test]
fn req_sba_001_owner_is_not_the_caster() {
    for (accept, countered) in [(true, false), (true, true), (false, false)] {
        let steal = json!([put_from_hand(opponent(), "Battle")]);
        let mut t = table(vec![
            siege(creature_back()),
            console(&[
                ("steal", steal),
                defeat(),
                ("counter", json!([counter("Creature")])),
            ]),
        ]);
        t.act(CONSOLE, None);
        fire(&mut t, "steal");
        settle(&mut t, true);
        let card = permanent_card(&t, SIEGE);
        let o = place(&t, &card).1;
        assert_eq!(
            (&o["ownerId"], &o["controllerId"]),
            (&json!(THEM), &json!(YOU))
        );
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        assert_eq!(offer(&mut t).chooser, P1);
        submit(&mut t, if accept { R::Yes } else { R::No });
        finish(&mut t, true);
        if accept {
            assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
        }
        if countered {
            fire(&mut t, "counter");
        }
        settle(&mut t, true);
        let (zone, o) = place(&t, &card);
        assert_eq!(o["ownerId"], THEM);
        if !accept {
            assert_eq!(zone, "exile");
        } else if countered {
            assert_eq!(zone, "graveyards");
            let v = t.view();
            let theirs = v["zones"]["graveyards"][THEM].as_array().unwrap();
            assert!(theirs.iter().any(|g| g["cardId"] == card), "{theirs:?}");
        } else {
            assert_eq!(zone, "battlefield");
            assert_eq!(o["controllerId"], YOU);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Costs.

/// "As an additional cost to cast this spell, pay 2 life."
fn additional() -> Value {
    json!({"kind": "STATIC", "abilityId": "more", "effects": [
        {"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE", "keyword": "EXTRA",
            "optional": false, "cost": [{"cost": "PAY_LIFE", "amount": lit(2)}]}]})
}

/// REQ-CAST-001; CR 118.9d, 601.2f, 712.8c: a mandatory additional cost of the back face is paid;
/// one printed on the front face is not.
#[test]
fn req_cast_001_additional_cost_of_the_back_face_applies() {
    for on_back in [true, false] {
        let mut def = siege(card(BACK, "Creature", &[], "{0}", json!([])));
        def.faces[usize::from(on_back)].abilities =
            serde_json::from_value(json!([additional()])).unwrap();
        let def = def.seal().unwrap();
        let mut t = deployed(vec![def, console(&[deploy(), defeat()])], &[]);
        let card = permanent_card(&t, SIEGE);
        fire(&mut t, "defeat");
        let life = t.life(1);
        offer(&mut t);
        submit(&mut t, R::Yes);
        finish(&mut t, true);
        assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
        let paid = if on_back { 2 } else { 0 };
        assert_eq!(t.life(1), life - paid, "on the back face: {on_back}");
        settle(&mut t, true);
        assert_eq!(zone_of(&t, &card), "battlefield");
    }
}

/// REQ-CAST-001, REQ-OBJ-002; CR 712.6b, 712.8a, 118.9d: an ability of the back face that is stated
/// to work on the stack has a use there, so the definition has no fault, and it applies.
#[test]
fn req_cast_001_back_face_ability_that_works_on_the_stack_is_supported() {
    let mut more = additional();
    more["functionsIn"] = json!(["STACK"]);
    let back = card(BACK, "Creature", &[], "{0}", json!([more]));
    let mut t = deployed(vec![siege(back), console(&[deploy(), defeat()])], &[]);
    let card = permanent_card(&t, SIEGE);
    fire(&mut t, "defeat");
    let life = t.life(1);
    offer(&mut t);
    settle(&mut t, true);
    assert_eq!(zone_of(&t, &card), "battlefield");
    assert_eq!(t.life(1), life - 2);
}

/// REQ-CAST-001; CR 118.9d, 601.2f, 712.8c: "as an additional cost to cast creature spells, pay 2
/// life" of another permanent applies to the creature back face, and the same for battle spells
/// does not.
#[test]
fn req_cast_001_additional_cost_of_a_permanent_sees_the_back_face() {
    for (kind, paid) in [("Creature", 2), ("Battle", 0)] {
        let demand = law(json!({"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE",
            "keyword": "EXTRA", "optional": false,
            "cost": [{"cost": "PAY_LIFE", "amount": lit(2)}],
            "objects": {"zones": ["STACK"], "pred": "HAS_CARD_TYPE", "value": {"name": kind}}}));
        let back = card(BACK, "Creature", &[], "{0}", json!([]));
        let mut t = deployed(
            vec![siege(back), demand, console(&[deploy(), defeat()])],
            &["test.law"],
        );
        let card = permanent_card(&t, SIEGE);
        fire(&mut t, "defeat");
        let life = t.life(1);
        offer(&mut t);
        settle(&mut t, true);
        assert_eq!(zone_of(&t, &card), "battlefield", "{kind}");
        assert_eq!(t.life(1), life - paid, "{kind}");
    }
}

/// REQ-CAST-001; CR 118.9d, 601.2f, 608.2g: a cost increase applies to the cast without paying:
/// with a source of {1} it is paid; without one the card cannot be cast and stays in exile.
#[test]
fn req_cast_001_cost_increase_applies() {
    for mana in [true, false] {
        let mut t = deployed(
            vec![
                siege(creature_back()),
                rock("{C}"),
                tax(),
                console(&[deploy(), defeat()]),
            ],
            &[],
        );
        let card = permanent_card(&t, SIEGE);
        if mana {
            t.act("test.rock", None);
        }
        t.act("test.law", None);
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        settle(&mut t, true);
        let (zone, o) = place(&t, &card);
        if mana {
            assert_eq!(zone, "battlefield");
            assert_eq!(shows(&o), face(BACK, "Creature", FRONT_MV));
            let rock = permanent_card(&t, "test.rock");
            assert_eq!(place(&t, &rock).1["status"]["tapped"], true, "it paid");
        } else {
            assert_eq!(zone, "exile");
            assert_eq!(shows(&o), front_face());
        }
    }
}

/// REQ-CAST-001, REQ-OBJ-002; CR 107.3b, 118.9, 202.3b: X is 0, on the front face (whose cost
/// gives the mana value) and on the back face, however much mana there is.
#[test]
fn req_cast_001_x_is_zero() {
    for back_cost in [None, Some("{X}{G}")] {
        let mut effect = json!([gain(10)]);
        if back_cost.is_some() {
            let more = json!({"op": "GAIN_LIFE", "player": you(), "amount": "X"});
            effect.as_array_mut().unwrap().push(more);
        }
        let mut def = with_cost(siege(spell_back("Sorcery", effect)), 0, "{X}{2}");
        if let Some(cost) = back_cost {
            def = with_cost(def, 1, cost);
        }
        let mut t = deployed(
            vec![def, rock("{C}{C}{G}{G}"), console(&[deploy(), defeat()])],
            &["test.rock"],
        );
        let card = permanent_card(&t, SIEGE);
        fire(&mut t, "defeat");
        offer(&mut t);
        submit(&mut t, R::Yes);
        for q in finish(&mut t, true) {
            if let ChoicePayload::ChooseCostsAndX { x_range, .. } = &q.payload {
                assert!(matches!(x_range, None | Some((0, 0))), "{q:?}");
            }
        }
        assert_spell(&t, &card, YOU, &face(BACK, "Sorcery", 2));
        let life = t.life(1);
        settle(&mut t, true);
        assert_eq!(t.life(1), life + 10, "{back_cost:?}");
        let rock = permanent_card(&t, "test.rock");
        assert_eq!(
            place(&t, &rock).1["status"]["tapped"],
            false,
            "nothing paid"
        );
    }
}

/// REQ-CAST-001; CR 118.9a: only one alternative cost applies: the one the back face has itself is
/// neither offered nor paid.
#[test]
fn req_cast_001_no_other_alternative_cost() {
    let alternative = json!({"kind": "STATIC", "abilityId": "alt",
        "effects": [{"type": "RULE", "kind": "ALT_COST_GRANT", "keyword": "EVOKE",
            "cost": [{"cost": "PAY_LIFE", "amount": lit(4)}]}]});
    let back = card(BACK, "Creature", &[], "{0}", json!([alternative]));
    let mut t = deployed(vec![siege(back), console(&[deploy(), defeat()])], &[]);
    let card = permanent_card(&t, SIEGE);
    fire(&mut t, "defeat");
    let life = t.life(1);
    offer(&mut t);
    submit(&mut t, R::Yes);
    for q in finish(&mut t, true) {
        if let ChoicePayload::ChooseCostsAndX {
            alternative_costs, ..
        } = &q.payload
        {
            let text = format!("{alternative_costs:?}").to_uppercase();
            assert!(!text.contains("LIFE"), "{text}");
        }
    }
    assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
    assert_eq!(t.life(1), life);
}
