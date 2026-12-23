// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-SBA-001, REQ-OBJ-002, REQ-CAST-001: the intrinsic ability of a Siege (CR 310.12b) in live
//! matches: when it triggers, the offer to cast the card transformed, what is cast and what
//! happens when nothing is cast. The cards are synthetic and print no such ability.
#[path = "spec_api_siege_defeat_support.rs"]
mod s;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_dsl::card::LayoutBehavior;
use s::*;
use serde_json::{Value, json};

const YOU: &str = "PLAYER_1";

/// Ways to defeat a Siege of defense 3 with one effect.
fn defeats() -> Vec<(&'static str, Value)> {
    vec![
        ("damage", json!([hit(DEFENSE)])),
        ("excess damage", json!([hit(DEFENSE + 4)])),
        ("removal", json!([pull(DEFENSE)])),
        ("one by one", json!([pull(1), pull(1), pull(1)])),
        ("mixed", json!([hit(2), pull(1)])),
    ]
}

/// A deployed Siege with this back face, and the console with `defeat` and `more`. `others` are
/// cast before it is deployed.
fn game(
    back: fineprint_dsl::card::CardDefinitionDSL,
    defeat: Value,
    more: &[(&str, Value)],
    others: Vec<fineprint_dsl::card::CardDefinitionDSL>,
) -> (Table, Value) {
    let mut abilities = vec![deploy(), ("defeat", defeat)];
    abilities.extend_from_slice(more);
    let first: Vec<String> = others.iter().map(|c| c.card_def_id.clone()).collect();
    let mut cards = vec![siege(back), console(&abilities)];
    cards.extend(others);
    let first: Vec<&str> = first.iter().map(String::as_str).collect();
    let t = deployed(cards, &first);
    let card = permanent_card(&t, SIEGE);
    assert_eq!(shows(&place(&t, &card).1), front_face());
    assert_eq!(place(&t, &card).1["counters"]["defense"], DEFENSE);
    (t, card)
}

/// REQ-SBA-001, REQ-OBJ-002, REQ-CAST-001; CR 310.12b, 310.6, 120.3h, 603.2c, 608.2g, 712.6b,
/// 712.8a, 712.10, 202.3b. However the last counter goes, there is one trigger; its controller is
/// offered the cast; the spell has the back face and the mana value of the front face; it enters
/// with its back face up and does not transform.
#[test]
fn req_sba_001_defeated_siege_is_cast_transformed() {
    for (how, effect) in defeats() {
        let flip = json!([{"op": "TRANSFORM", "objects": of_type("Creature")}]);
        let (mut t, card) = game(
            creature_back(),
            effect,
            &[("flip", flip)],
            vec![transform_watcher()],
        );
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        let life = t.life(1);

        let q = offer(&mut t);
        assert_eq!(q.chooser, P1, "{how}");
        submit(&mut t, R::Yes);
        // Player 1 has no mana source, so any payment asked for must be of nothing.
        for q in finish(&mut t, true) {
            if let ChoicePayload::PayManaAndCosts { auto_pay, .. } = q.payload {
                assert!(auto_pay, "{how}: {q:?}");
            }
        }
        // The first priority after the answer finds the spell on the stack.
        assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
        assert_eq!(t.request().chooser, P1, "{how}");
        assert_eq!(t.life(1), life, "{how}: nothing was paid");

        assert_eq!(settle(&mut t, true), [], "{how}: no further question");
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "battlefield", "{how}");
        assert_eq!(shows(&o), face(BACK, "Creature", FRONT_MV), "{how}");
        assert_eq!(o["evaluatedCharacteristics"]["power"], 2, "{how}");
        assert_eq!(o["controllerId"], YOU, "{how}");
        assert_eq!(o["counters"], json!({}), "{how}");
        // The back face saw itself enter (10); nothing transformed (100).
        assert_eq!(t.life(1), life + 10, "{how}");

        // The watcher works: it sees a real transformation. The front face up again is a Siege
        // that never had a defense counter: no trigger, graveyard (CR 704.5v).
        let life = t.life(1);
        fire(&mut t, "flip");
        assert_eq!(settle(&mut t, true), [], "{how}");
        assert_eq!(t.life(1), life - 1 + TRANSFORM_BOUNTY, "{how}");
        assert_eq!(zone_of(&t, &card), "graveyards", "{how}");
    }
}

/// REQ-SBA-001; CR 310.12b: removing a counter that is not the last one triggers nothing, and
/// the last one triggers later.
#[test]
fn req_sba_001_only_the_last_counter_triggers() {
    let (mut t, card) = game(
        creature_back(),
        json!([pull(1)]),
        &[("hit", json!([hit(1)]))],
        vec![],
    );
    for (ability, left) in [("defeat", 2), ("hit", 1)] {
        fire(&mut t, ability);
        assert_eq!(stack(&t).len(), 0, "{ability}");
        assert_eq!(place(&t, &card).1["counters"]["defense"], left);
    }
    fire(&mut t, "hit");
    assert_one_trigger(&t, &card, YOU);
}

/// REQ-SBA-001; CR 310.12b, 510.2, 603.2c: combat damage of several creatures is dealt at once
/// and gives one trigger. The spell is a creature cast in the combat damage step: the cast has no
/// timing restriction (CR 608.2g).
#[test]
fn req_sba_001_simultaneous_combat_damage_triggers_once() {
    let haste = json!([keyword("HASTE", json!({}))]);
    let raiders = ["test.raider_a", "test.raider_b", "test.raider_c"];
    let others: Vec<_> = raiders
        .iter()
        .map(|id| card(id, "Creature", &[], "{0}", haste.clone()))
        .collect();
    let (mut t, card) = game(creature_back(), json!([pull(1)]), &[], others);
    let target = place(&t, &card).1["objectId"].clone();
    for _ in 0..40 {
        let q = t.request();
        if let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload {
            assert_eq!(attackers.len(), 3);
            let attacks: Vec<_> = attackers
                .iter()
                .map(|(attacker, targets)| {
                    let battle = targets.iter().copied().find(|t| {
                        matches!(t, ChoiceTarget::Object(o) if target == format!("OBJ_{}", o.get()))
                    });
                    (*attacker, battle.expect("the Siege can be attacked"))
                })
                .collect();
            submit(&mut t, R::SubmitAttackers { attacks });
        } else if !stack(&t).is_empty() {
            break;
        } else {
            submit(&mut t, sensible(&q, true));
        }
    }
    // 6 damage from three sources to a battle with defense 3.
    assert_one_trigger(&t, &card, YOU);
    let phase = t.view()["turnInfo"].to_string();
    assert!(phase.contains("COMBAT"), "{phase}");
    offer(&mut t);
    submit(&mut t, R::Yes);
    finish(&mut t, true);
    assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
    settle(&mut t, true);
    assert_eq!(shows(&place(&t, &card).1), face(BACK, "Creature", FRONT_MV));
    assert_eq!(zone_of(&t, &card), "battlefield");
}

/// REQ-SBA-001, REQ-CAST-001; CR 310.12b, 608.2g: the Siege is defeated in the opponent's turn;
/// its controller still casts a creature or a sorcery.
#[test]
fn req_cast_001_defeat_in_the_opponents_turn_has_no_timing_restriction() {
    for (kind, back) in [
        ("Creature", creature_back()),
        ("Sorcery", spell_back("Sorcery", json!([gain(10)]))),
    ] {
        let cards = [
            siege(back),
            console(&[deploy(), ("defeat", json!([pull(DEFENSE)]))]),
        ];
        let cards: Vec<_> = cards.into_iter().map(|c| (c, 2)).collect();
        // Two of four cards stay in each library; a shuffle that gives player 1 one of each.
        let mut t = (1..60)
            .map(|seed| Table::seeded(&cards, 2, 2, seed))
            .find(|t| t.count("hands", SIEGE) == 1)
            .expect("a hand with both cards");
        t.act(CONSOLE, None);
        fire(&mut t, "deploy");
        settle(&mut t, true);
        let card = permanent_card(&t, SIEGE);
        t.advance_to(2, "PRECOMBAT_MAIN");
        assert_eq!(t.view()["turnInfo"]["activePlayerId"], "PLAYER_2");
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        let life = t.life(1);
        assert_eq!(offer(&mut t).chooser, P1);
        submit(&mut t, R::Yes);
        finish(&mut t, true);
        assert_spell(&t, &card, YOU, &face(BACK, kind, FRONT_MV));
        settle(&mut t, true);
        assert_eq!(t.life(1), life + 10, "{kind}");
    }
}

/// REQ-SBA-001, REQ-OBJ-002; CR 310.12b, 712.6a: the player declines: the card stays in exile
/// with its front face, and there is no second offer or permission to cast it later.
#[test]
fn req_sba_001_declined_siege_stays_in_exile() {
    let (mut t, card) = game(creature_back(), json!([pull(DEFENSE)]), &[], vec![]);
    fire(&mut t, "defeat");
    offer(&mut t);
    submit(&mut t, R::No);
    assert_eq!(finish(&mut t, true), []);
    assert_eq!(settle(&mut t, true), []);
    for _ in 0..8 {
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "exile");
        assert_eq!(shows(&o), front_face());
        let q = t.request();
        let ChoicePayload::PriorityAction { actions, .. } = &q.payload else {
            break; // Combat: nothing more to offer in the main phase.
        };
        let offered = actions.iter().any(
            |a| matches!(a, R::InitiateCast { object, .. } if o["objectId"] == format!("OBJ_{}", object.get())),
        );
        assert!(!offered, "no permission remains: {actions:?}");
        if !t.view()["turnInfo"].to_string().contains("PRECOMBAT_MAIN") {
            break;
        }
        submit(&mut t, R::PassPriority);
    }
}

/// REQ-CAST-001, REQ-SBA-001; CR 101.2, 601.3, 601.3e, 712.8c: "can't cast" is checked against the
/// back face. One that names the type of the back face stops the cast, and the card stays in
/// exile; one that names only the type of the front face does not.
#[test]
fn req_cast_001_prohibitions_see_only_the_back_face() {
    for (banned, castable) in [("Creature", false), ("Battle", true)] {
        let (mut t, card) = game(
            creature_back(),
            json!([pull(DEFENSE)]),
            &[],
            vec![cannot_cast(banned)],
        );
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        settle(&mut t, true);
        let expected = if castable {
            ("battlefield", face(BACK, "Creature", FRONT_MV))
        } else {
            ("exile", front_face())
        };
        let (zone, o) = place(&t, &card);
        assert_eq!((zone.as_str(), shows(&o)), expected, "no {banned} spells");
    }
}

/// REQ-OBJ-002, REQ-CAST-001; CR 712.6a, 712.6b: the transformed spell is countered: the card is
/// in the graveyard with the characteristics of its front face.
#[test]
fn req_obj_002_countered_transformed_spell_is_its_front_face_in_the_graveyard() {
    let (mut t, card) = game(
        creature_back(),
        json!([pull(DEFENSE)]),
        &[("counter", json!([counter("Creature")]))],
        vec![transform_watcher()],
    );
    fire(&mut t, "defeat");
    offer(&mut t);
    submit(&mut t, R::Yes);
    finish(&mut t, true);
    assert_spell(&t, &card, YOU, &face(BACK, "Creature", FRONT_MV));
    let life = t.life(1);
    fire(&mut t, "counter");
    assert_eq!(settle(&mut t, true), []);
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "graveyards");
    assert_eq!(shows(&o), front_face());
    assert_eq!(t.life(1), life - 1, "it neither entered nor transformed");
}

/// REQ-CAST-001, REQ-OBJ-002; CR 310.12b, 608.2g, 712.6b, 712.8c: an instant or sorcery back face
/// is cast during the resolution, does what the back face says and goes to the graveyard, where
/// the front face applies again.
#[test]
fn req_cast_001_instant_and_sorcery_back_faces() {
    for kind in ["Instant", "Sorcery"] {
        let (mut t, card) = game(
            spell_back(kind, json!([gain(7)])),
            json!([hit(DEFENSE)]),
            &[],
            vec![],
        );
        fire(&mut t, "defeat");
        let life = t.life(1);
        offer(&mut t);
        submit(&mut t, R::Yes);
        finish(&mut t, true);
        assert_spell(&t, &card, YOU, &face(BACK, kind, FRONT_MV));
        assert_eq!(t.life(1), life, "{kind}: it has not resolved yet");
        settle(&mut t, true);
        assert_eq!(t.life(1), life + 7, "{kind}");
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "graveyards", "{kind}");
        assert_eq!(shows(&o), front_face(), "{kind}");
    }
}

/// REQ-CAST-001; CR 601.2c, 608.2g: the back face's target is chosen while it is cast during the
/// resolution.
#[test]
fn req_cast_001_back_face_chooses_its_targets() {
    let mut run = spell(json!([{"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}}]));
    run["targets"] = json!([{"slot": 0, "min": 1, "max": 1,
        "selector": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}]);
    let back = card(BACK, "Sorcery", &[], "{0}", json!([run]));
    let victim = card("test.victim", "Creature", &[], "{0}", json!([]));
    let (mut t, siege) = game(back, json!([pull(DEFENSE)]), &[], vec![victim]);
    let victim = permanent_card(&t, "test.victim");
    fire(&mut t, "defeat");
    offer(&mut t);
    submit(&mut t, R::Yes);
    let mut targeted = 0;
    while !has_priority(&t) {
        let q = t.request();
        if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
            assert_eq!(q.chooser, P1);
            let targets = vec![vec![slots[0].legal[0]]];
            submit(&mut t, R::SelectTargets { targets });
            targeted += 1;
        } else {
            submit(&mut t, sensible(&q, true));
        }
    }
    assert_eq!(targeted, 1);
    assert_spell(&t, &siege, YOU, &face(BACK, "Sorcery", FRONT_MV));
    settle(&mut t, true);
    assert_eq!(zone_of(&t, &victim), "graveyards");
    assert_eq!(zone_of(&t, &siege), "graveyards");
}

/// REQ-CAST-001, REQ-OBJ-002; CR 305.9, 712.8c: a land back face cannot be cast, also when it has
/// another card type; the front face is no fallback. The card stays in exile.
#[test]
fn req_cast_001_land_back_face_is_not_cast() {
    for extra in [None, Some("Creature")] {
        let mut back = card(BACK, "Land", &[], "{0}", json!([]));
        if let Some(kind) = extra {
            back = creature_back();
            back.faces[0].card_types = vec!["Land".into(), kind.into()];
        }
        let (mut t, card) = game(back, json!([pull(DEFENSE)]), &[], vec![]);
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        settle(&mut t, true);
        let (zone, o) = place(&t, &card);
        assert_eq!(zone, "exile", "land and {extra:?}");
        assert_eq!(shows(&o), front_face());
    }
}

/// REQ-SBA-001; CR 310.12b, 712.7: a Siege that is a single-faced or a modal double-faced card is
/// exiled and stays there; nothing is asked.
#[test]
fn req_sba_001_other_layouts_stay_in_exile_without_a_question() {
    let single = siege_front(SIEGE);
    let modal = double(
        siege_front(SIEGE),
        creature_back(),
        LayoutBehavior::DfcModal,
    );
    for def in [single, modal] {
        let layout = def.layout;
        let mut t = deployed(
            vec![
                def,
                console(&[deploy(), ("defeat", json!([pull(DEFENSE)]))]),
            ],
            &[],
        );
        let card = permanent_card(&t, SIEGE);
        fire(&mut t, "defeat");
        assert_one_trigger(&t, &card, YOU);
        assert_eq!(settle(&mut t, true), [], "{layout}: no question");
        assert_eq!(zone_of(&t, &card), "exile", "{layout}");
    }
}

/// REQ-SBA-001; CR 704.5v, 122.2: a Siege that never had a defense counter does not trigger; it
/// is put into the graveyard.
#[test]
fn req_sba_001_siege_that_never_had_counters_does_not_trigger() {
    let bare = double(
        battle(SIEGE, &["Siege"], None, "{3}", json!([])),
        creature_back(),
        LayoutBehavior::DfcNonmodal,
    );
    let mut t = table(vec![bare, console(&[deploy()])]);
    t.act(CONSOLE, None);
    let card = t.objects("hands", SIEGE)[0]["cardId"].clone();
    fire(&mut t, "deploy");
    assert_eq!(stack(&t).len(), 0, "no trigger");
    assert_eq!(settle(&mut t, true), [], "no question");
    let (zone, o) = place(&t, &card);
    assert_eq!(zone, "graveyards");
    assert_eq!(shows(&o), front_face());
}

/// REQ-SBA-001; CR 603.2c, 603.3b, 608.2g: two Sieges are defeated by one effect: each triggers
/// once and each ability casts its own card, in both orders of the triggers and whichever offer
/// is accepted.
#[test]
fn req_sba_001_two_sieges_defeated_at_once() {
    let mut first = std::collections::BTreeSet::new();
    for order in [[0, 1], [1, 0]] {
        for accept in [[true, true], [true, false], [false, true]] {
            let other = double(
                battle("test.other", &["Siege"], Some(1), "{5}", json!([])),
                card("test.other_back", "Artifact", &[], "{0}", json!([])),
                LayoutBehavior::DfcNonmodal,
            );
            let mut t = deployed(
                vec![
                    siege(creature_back()),
                    other,
                    console(&[deploy(), ("defeat", json!([pull(DEFENSE)]))]),
                ],
                &[],
            );
            let cards = [permanent_card(&t, SIEGE), permanent_card(&t, "test.other")];
            let backs = [
                face(BACK, "Creature", FRONT_MV),
                face("test.other_back", "Artifact", 5),
            ];
            t.begin(CONSOLE, Some("defeat"));
            submit(&mut t, R::PassPriority);
            submit(&mut t, R::PassPriority);
            let q = t.request();
            let ChoicePayload::OrderSimultaneousTriggers { triggers } = &q.payload else {
                panic!("{q:?}")
            };
            assert_eq!(triggers.len(), 2, "{triggers:?}");
            submit(
                &mut t,
                R::OrderTriggers {
                    order: order.to_vec(),
                },
            );
            assert_eq!(stack(&t).len(), 2);
            let mut seen: Vec<usize> = vec![];
            for yes in accept {
                assert_eq!(offer(&mut t).chooser, P1);
                submit(&mut t, if yes { R::Yes } else { R::No });
                finish(&mut t, true);
                // The ability moved its own source only.
                let target = if yes { "stack" } else { "exile" };
                let now = (0..2)
                    .find(|i| !seen.contains(i) && zone_of(&t, &cards[*i]) == target)
                    .expect("one Siege was moved");
                if seen.is_empty() {
                    assert_eq!(zone_of(&t, &cards[1 - now]), "battlefield");
                }
                seen.push(now);
                if yes {
                    let (_, o) = place(&t, &cards[now]);
                    assert_eq!(shows(&o), backs[now]);
                    // Resolve the spell before the other ability.
                    let own = o["objectId"].clone();
                    while stack(&t).iter().any(|s| s["objectId"] == own) {
                        submit(&mut t, R::PassPriority);
                    }
                    assert_eq!(zone_of(&t, &cards[now]), "battlefield");
                }
            }
            assert_eq!(settle(&mut t, true), []);
            for (i, yes) in seen.iter().zip(accept) {
                let zone = if yes { "battlefield" } else { "exile" };
                assert_eq!(zone_of(&t, &cards[*i]), zone);
            }
            first.insert((order, seen[0]));
        }
    }
    // The order the controller chose decides which one resolves first.
    assert_eq!(first.len(), 2, "{first:?}");
    let mut firsts: Vec<usize> = first.iter().map(|f| f.1).collect();
    firsts.sort_unstable();
    assert_eq!(firsts, [0, 1]);
}

/// REQ-SBA-001; CR 310.12b, 400.7j: the card is really exiled before it is cast: "whenever a
/// card is exiled" sees it once, also when it is cast at once.
#[test]
fn req_sba_001_the_siege_is_exiled_before_it_is_cast() {
    let watcher = card(
        "test.exile_watcher",
        "Enchantment",
        &[],
        "{0}",
        json!([{"kind": "TRIGGERED", "abilityId": "seen", "trigger": {"mode": "EVENT",
            "event": {"kind": "EXILED", "subject": {"zones": ["EXILE"]}}},
            "effect": [gain(1000)]}]),
    );
    for yes in [true, false] {
        let (mut t, card) = game(
            creature_back(),
            json!([pull(DEFENSE)]),
            &[],
            vec![watcher.clone()],
        );
        fire(&mut t, "defeat");
        let life = t.life(1);
        settle(&mut t, yes);
        let (zone, entered) = if yes {
            ("battlefield", 10)
        } else {
            ("exile", 0)
        };
        assert_eq!(zone_of(&t, &card), zone);
        assert_eq!(t.life(1), life + 1000 + entered);
    }
}

/// REQ-API-001, REQ-CORE-006; CR 608.2g: the match is saved and restored at every question of the
/// resolving ability and while the spell is on the stack: the same request, identical bytes, and
/// the same end for both copies, for each answer.
#[test]
fn req_api_001_save_and_restore_while_the_choice_is_pending() {
    for yes in [true, false] {
        let (mut t, card) = game(creature_back(), json!([pull(DEFENSE)]), &[], vec![]);
        fire(&mut t, "defeat");
        let q = offer(&mut t);
        let mut saved = 0;
        // `a` always continues in the engine it started in, `t` in the latest restored one.
        let mut answers = vec![];
        let start = bytes(&t.engine, t.session);
        let mut a = {
            let mut engine = RulesEngine::new();
            let session = engine.deserialize_state(&start).expect("restore");
            assert_eq!(pending(&engine, session), Some(q));
            assert_eq!(bytes(&engine, session), start);
            (engine, session)
        };
        while !stack(&t).is_empty() || !has_priority(&t) {
            let q = t.request();
            let before = bytes(&t.engine, t.session);
            let mut engine = RulesEngine::new();
            let session = engine.deserialize_state(&before).expect("restore");
            assert_eq!(pending(&engine, session), Some(q.clone()));
            assert_eq!(bytes(&engine, session), before);
            saved += 1;
            let answer = if has_priority(&t) {
                R::PassPriority
            } else {
                sensible(&q, yes)
            };
            submit(&mut t, answer.clone());
            respond(
                &mut engine,
                session,
                q.chooser,
                q.request_id,
                answer.clone(),
            )
            .expect("the restored match takes the same answer");
            assert_eq!(bytes(&engine, session), bytes(&t.engine, t.session));
            t.engine = engine;
            t.session = session;
            answers.push((q.chooser, answer));
        }
        assert!(saved >= 1);
        for (chooser, answer) in answers {
            let q = pending(&a.0, a.1).unwrap();
            respond(&mut a.0, a.1, chooser, q.request_id, answer).unwrap();
        }
        assert_eq!(bytes(&a.0, a.1), bytes(&t.engine, t.session));
        let expected = if yes {
            ("battlefield", face(BACK, "Creature", FRONT_MV))
        } else {
            ("exile", front_face())
        };
        let (zone, o) = place(&t, &card);
        assert_eq!((zone.as_str(), shows(&o)), expected);
    }
}
