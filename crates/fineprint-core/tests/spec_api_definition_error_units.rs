// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The other units that are left out alone when they cannot be carried out: replacement effects,
//! entry rules, static abilities, and events outside a resolution (REQ-EVENT-001, REQ-CAST-002,
//! REQ-NET-004, REQ-API-002). By analogy with CR 101.3 and 609.3. Public API only; synthetic cards
//! only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const BEAR: &str = "test.bear";
const LAND: &str = "test.land";
const OTHER: &str = "test.other";
const BODY: &str = "test.body";

fn instead(instructions: Value) -> Value {
    json!([{"op": "INSTEAD", "instructions": instructions}])
}
fn modify(set: Value) -> Value {
    json!([{"op": "MODIFY_EVENT", "set": set}])
}
/// The setting of a counter count from a source that does not exist.
fn bad_count() -> Value {
    modify(json!({"counterKind": "charge", "counterCountFrom": "NOPE"}))
}
fn good_count(kind: &str) -> Value {
    modify(json!({"counterKind": kind, "counterCount": 1}))
}
/// "If a creature would be put into a graveyard, ..."
fn dying(id: &str, affected: Value, with: Value) -> Value {
    let mut r = replacing(id, "ZONE_CHANGE", affected, with);
    r["match"]["filters"] = json!({"to": "GRAVEYARD"});
    r
}
fn move_self(zone: &str) -> Value {
    json!({"op": "MOVE", "objects": itself(), "toZone": zone})
}

// ---------------------------------------------------------------------------------------------
// Replacement effects.

/// REQ-EVENT-001, REQ-API-002, CR 614.6 ("impossible instructions are ignored"), 608.2c: the draw
/// of a turn is replaced; the bad instruction does nothing, the others are carried out and the
/// original draw never happens. The effect stays: it applies again in the next turn.
#[test]
fn req_event_001_a_replaced_draw_with_a_bad_instruction() {
    for (what, v) in bad_values() {
        let r = replacing(
            "r",
            "DRAWN",
            you(),
            instead(json!([gain(1), gains(v), gain(2)])),
        );
        let mut l = open(&[thing(json!([r]))]);
        l.play(THING);
        let hand = l.t.view()["players"][0]["handCount"].clone();
        for (turn, life, faults) in [(3, 23, 1), (5, 26, 2)] {
            l.until(turn, "PRECOMBAT_MAIN", P1, false);
            assert_eq!(l.t.life(1), life, "{what}");
            assert_eq!(l.counted(), (faults, 0), "{what}");
            assert_eq!(l.t.view()["players"][0]["handCount"], hand, "{what}");
        }
        // Player 2 still draws.
        assert_eq!(l.t.view()["players"][1]["handCount"], 3, "{what}");
        l.goes_on();
    }
}

/// REQ-EVENT-001, REQ-NET-004, CR 614.6: the same for the draws of a resolving spell: two draws
/// are replaced, and the resolution reports one fault.
#[test]
fn req_net_004_two_replaced_draws_of_a_spell_report_once() {
    let r = replacing(
        "r",
        "DRAWN",
        you(),
        instead(json!([gain(1), gains(unbound()), gain(2)])),
    );
    let mut l = open(&[
        thing(json!([r])),
        ritual("test.ritual", json!([draw(lit(2)), gain(10)])),
    ]);
    l.play(THING);
    l.play("test.ritual");
    assert_eq!((l.t.life(1), l.counted()), (36, (1, 0)));
    assert_eq!(l.t.view()["players"][0]["handCount"], 1);
    l.goes_on();
}

/// REQ-EVENT-001, CR 614.6: a creature that would go to the graveyard: the event is replaced, so
/// the creature stays, whatever happens to the instructions.
#[test]
fn req_event_001_a_replaced_zone_change_with_a_bad_instruction() {
    for (what, v) in bad_values() {
        let with = instead(json!([gain(1), gains(v), gain(2)]));
        let mut l = open(&[
            thing(json!([dying("r", json!({"pred": "IS_CREATURE"}), with)])),
            bear(BEAR, json!([])),
            ritual(
                "test.kill",
                json!([{"op": "DESTROY", "objects": of_type("Creature")}, gain(10)]),
            ),
        ]);
        l.play(THING);
        l.play(BEAR);
        for n in 1..=2 {
            l.play("test.kill");
            assert_eq!(l.t.life(1), 20 + 13 * n, "{what}");
            assert_eq!(l.t.count("battlefield", BEAR), 1, "{what}");
            assert_eq!(l.t.count("graveyards", BEAR), 0, "{what}");
            assert_eq!(l.counted(), (usize::try_from(n).unwrap(), 0), "{what}");
        }
        l.goes_on();
    }
}

/// REQ-EVENT-001, REQ-API-002, CR 101.3: "enters with counters" of another permanent that has no
/// number is left out alone: each card enters, a good effect next to it applies, in both timestamp
/// orders, and the bad effect stays and is met again by the next card.
#[test]
fn req_event_001_an_entry_effect_of_another_permanent() {
    let bad = thing(json!([replacing("r", "ENTERS", anything(), bad_count())]));
    let good = card(
        OTHER,
        "Artifact",
        &[],
        "{0}",
        json!([replacing(
            "g",
            "ENTERS",
            has_type("Creature"),
            good_count("storage")
        )]),
    );
    for order in [[THING, OTHER], [OTHER, THING]] {
        let mut l = open(&[
            bad.clone(),
            good.clone(),
            bear(BEAR, json!([])),
            bear(BODY, json!([])),
        ]);
        for id in order {
            l.play(id);
        }
        // A card that enters after the bad effect meets it.
        let before = usize::from(order[0] == THING);
        assert_eq!(l.counted(), (before, 0), "{order:?}");
        for (n, id) in [(1, BEAR), (2, BODY)] {
            l.play(id);
            assert_eq!(
                l.permanent(id)["counters"],
                json!({"storage": 1}),
                "{order:?}"
            );
            assert_eq!(l.counted(), (before + n, 0), "{order:?}");
        }
        l.goes_on();
    }
}

/// REQ-API-002, REQ-EVENT-001: a printed shield whose amount has no value prevents nothing, and
/// the match goes on. Whether it is read at all is #406, so no fault is demanded here.
#[test]
fn req_api_002_a_shield_without_an_amount_prevents_nothing() {
    for (what, v) in bad_values() {
        let r = replacing(
            "r",
            "DAMAGE_DEALT",
            json!({"pred": "IS_PLAYER"}),
            json!([{"op": "PREVENT", "amount": v}]),
        );
        let mut l = open(&[
            thing(json!([r])),
            ritual("test.bolt", json!([damage(foes(), lit(3)), gain(1)])),
        ]);
        l.play(THING);
        for n in 1..=2 {
            l.play("test.bolt");
            assert_eq!(l.life(), (20 + n, 20 - 3 * n), "{what}");
        }
        l.goes_on();
    }
}

/// REQ-API-002, REQ-EVENT-001: a replacement effect whose condition has no value does not apply.
#[test]
fn req_api_002_a_replacement_condition_without_a_value() {
    for (what, v) in bad_values() {
        let mut r = replacing("r", "DRAWN", you(), json!([{"op": "SKIP"}]));
        r["condition"] = json!({"pred": "COMPARE", "cmp": "GE", "lhs": v, "rhs": lit(0)});
        let mut l = open(&[thing(json!([r]))]);
        l.play(THING);
        let hand = l.t.view()["players"][0]["handCount"].as_u64().unwrap();
        l.until(3, "PRECOMBAT_MAIN", P1, false);
        assert_eq!(l.t.view()["players"][0]["handCount"], hand + 1, "{what}");
        l.goes_on();
    }
}

// ---------------------------------------------------------------------------------------------
// Entry rules of the object itself.

/// REQ-EVENT-001, REQ-API-002, CR 101.3, 609.3: the permanent enters without the one entry rule
/// that cannot be followed; another one applies, in both printed orders. A format let the card in.
#[test]
fn req_event_001_a_bad_entry_rule_is_left_out() {
    let choose =
        json!([{"op": "CHOOSE", "store": "k", "choice": {"chooser": you(), "kind": "YES_NO"}}]);
    for (what, with) in [("count", bad_count()), ("choice", choose)] {
        let bad = replacing("bad", "ENTERS", itself(), with);
        let good = replacing("good", "ENTERS", itself(), good_count("storage"));
        for rules in [json!([bad, good]), json!([good, bad])] {
            let mut all = rules.as_array().unwrap().clone();
            all.push(enters(json!([gain(1)])));
            let mut l = open(&[thing(json!(all))]);
            l.play(THING);
            assert_eq!(
                l.permanent(THING)["counters"],
                json!({"storage": 1}),
                "{what}"
            );
            assert_eq!((l.t.life(1), l.counted()), (21, (1, 0)), "{what}");
            l.goes_on();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Static abilities.

/// Static abilities that no layer can apply.
fn bad_statics() -> Vec<(String, Value)> {
    let mut held = anthem("bad", lit(1));
    held["condition"] = bad_condition();
    let with = |affected: Value, m: Value, layer: &str| {
        let mut s = fixed(
            "bad",
            json!([{"type": "CHAR", "layer": layer, "affected": affected, "modification": m}]),
        );
        s["functionsIn"] = json!(["BATTLEFIELD"]);
        s
    };
    let plus = json!({"op": "MODIFY_PT", "power": 1, "toughness": 0});
    vec![
        ("an unbound value".into(), anthem("bad", unbound())),
        ("an unknown token".into(), anthem("bad", unknown_token())),
        ("a condition without a value".into(), held),
        (
            "an unknown operation".into(),
            with(of_type("Creature"), json!({"op": "NONSENSE"}), "6"),
        ),
        (
            "a selector comparing an unbound object's power".into(),
            with(within("BATTLEFIELD", bad_condition()), plus, "7c"),
        ),
    ]
}
fn land(id: &str, abilities: Value) -> CardDefinitionDSL {
    card(id, "Land", &[], "", abilities)
}

/// REQ-API-002, REQ-NET-004. A tapped selector changes only the tapped
/// creature, and stops applying when that creature untaps.
#[test]
fn req_api_002_tapped_selects_only_tapped_permanents() {
    let mut bonus = anthem("tapped", lit(1));
    bonus["effects"][0]["affected"] = json!({"zones": ["BATTLEFIELD"], "pred": "TAPPED"});
    let tap_self = json!({"op": "TAP_OR_UNTAP", "objects": itself(), "action": "TAP"});
    let mut l = open(&[
        thing(json!([bonus])),
        bear(BEAR, json!([enters(json!([tap_self]))])),
        bear(BODY, json!([])),
    ]);
    l.play(THING);
    l.play(BODY);
    l.play(BEAR);
    assert_eq!(l.permanent(BEAR)["status"]["tapped"], true);
    assert_eq!(l.permanent(BODY)["status"]["tapped"], false);
    assert_eq!(l.power(BEAR), 3);
    assert_eq!(l.power(BODY), 2);
    assert_eq!(l.counted(), (0, 0));
    l.until(3, "PRECOMBAT_MAIN", P1, false);
    assert_eq!(l.permanent(BEAR)["status"]["tapped"], false);
    assert_eq!(l.power(BEAR), 2);
    assert_eq!(l.counted(), (0, 0));
    l.goes_on();
}

/// REQ-API-002, REQ-NET-004, CR 101.3: a land with a bad static ability is played. It is on the
/// battlefield, the other static ability works in both printed orders, and the fault is reported
/// once, not with every refresh.
#[test]
fn req_api_002_a_land_with_a_bad_static_is_played() {
    let mut cases = vec![];
    for (what, bad) in bad_statics() {
        let good = anthem("good", lit(1));
        cases.push((format!("{what}, first"), json!([bad, good])));
        cases.push((format!("{what}, last"), json!([good, bad])));
    }
    each_case(cases, |abilities| {
        let mut l = open(&[
            land(LAND, abilities),
            bear(BEAR, json!([])),
            thing(json!([])),
        ]);
        l.play(BEAR);
        let it = in_hand(&mut l.t, LAND);
        l.take(it);
        assert_eq!(l.t.count("battlefield", LAND), 1);
        assert_eq!(l.power(BEAR), 3);
        assert_eq!(l.counted(), (1, 0));
        l.play(THING);
        l.until(3, "PRECOMBAT_MAIN", P1, false);
        assert_eq!(l.power(BEAR), 3);
        assert_eq!(l.counted(), (1, 0));
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-API-002, CR 608.2c: the instruction that puts such a land, a good one and a
/// creature onto the battlefield is innocent: all enter, the good static ability works in both
/// timestamp orders, and the rest of the ability is carried out.
#[test]
fn req_cast_002_an_innocent_move_is_not_undone() {
    let mut cases = vec![];
    for (what, bad) in bad_statics() {
        // Before the bad land, together with it, after it.
        for order in 0..3 {
            cases.push((format!("{what}, {order}"), (bad.clone(), order)));
        }
    }
    let put = |predicate: Value| json!({"op": "MOVE", "objects": within("HAND", predicate), "toZone": "BATTLEFIELD"});
    let named = |id: &str, kind: &str, i: Value| card(id, kind, &[], "{0}", json!([between(&i)]));
    each_case(cases, |(bad, order)| {
        let mut l = open(&[
            land(LAND, json!([bad])),
            land(OTHER, json!([anthem("good", lit(1))])),
            bear(BEAR, json!([])),
            bear(BODY, json!([])),
            named(
                THING,
                "Artifact",
                put(json!({"op": "OR", "conditions":
                [has_type("Land"), has_type("Creature")]})),
            ),
        ]);
        l.play(BODY);
        let both_lands = match order {
            0 => vec![vec![OTHER], vec![LAND, BEAR]],
            1 => vec![vec![LAND, OTHER, BEAR]],
            _ => vec![vec![LAND, BEAR], vec![OTHER]],
        };
        let mut life = 20;
        for lands in both_lands {
            for id in lands {
                in_hand(&mut l.t, id);
            }
            l.play(THING);
            life += 3;
            assert_eq!(l.t.life(1), life);
        }
        for id in [LAND, OTHER, BEAR, BODY] {
            assert_eq!(l.t.count("battlefield", id), 1, "{id}");
        }
        assert_eq!((l.power(BEAR), l.power(BODY)), (json!(3), json!(3)));
        assert_eq!(l.counted(), (1, 0));
        l.goes_on();
    });
}

/// REQ-NET-004: the fault belongs to the object: a second land with the same definition is a new
/// report.
#[test]
fn req_net_004_a_second_object_is_reported_too() {
    let mut l = open(&[land(LAND, json!([anthem("bad", unbound())]))]);
    for n in 1..=2 {
        l.until(2 * n - 1, "PRECOMBAT_MAIN", P1, false);
        let it = in_hand(&mut l.t, LAND);
        l.take(it);
        let n = usize::try_from(n).unwrap();
        assert_eq!(l.t.count("battlefield", LAND), n);
        assert_eq!(l.counted(), (n, 0));
    }
    l.goes_on();
}

/// REQ-CAST-002, REQ-API-002, CR 608.3: a permanent spell with a bad static ability, let in by a
/// format, still becomes a permanent whose other abilities work.
#[test]
fn req_cast_002_a_permanent_with_a_bad_static_enters() {
    each_case(bad_statics(), |bad| {
        let mut l = open(&[
            thing(json!([
                bad,
                anthem("good", lit(1)),
                enters(json!([gain(1)]))
            ])),
            bear(BEAR, json!([])),
        ]);
        l.play(BEAR);
        l.play(THING);
        assert_eq!(l.t.count("battlefield", THING), 1);
        assert_eq!((l.t.life(1), l.power(BEAR)), (21, json!(3)));
        assert_eq!(l.counted(), (1, 0));
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-API-002: turning a card over to a face with a bad static ability is
/// innocent as well.
#[test]
fn req_cast_002_a_back_face_with_a_bad_static() {
    let turn = json!({"op": "TRANSFORM", "objects": itself()});
    let mut d = thing(json!([between(&turn)]));
    let mut back = d.faces[0].clone();
    back.face_kind = fineprint_dsl::card::FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities =
        serde_json::from_value(json!([anthem("bad", unbound()), anthem("good", lit(1))])).unwrap();
    d.faces.push(back);
    d.layout = fineprint_dsl::card::LayoutBehavior::DfcNonmodal;
    let mut l = open(&[d.seal().unwrap(), bear(BEAR, json!([]))]);
    l.play(BEAR);
    l.play(THING);
    assert_eq!((l.t.life(1), l.power(BEAR)), (23, json!(3)));
    assert_eq!(l.counted(), (1, 0));
    l.goes_on();
}

/// REQ-API-002: a bad static ability that an effect or another static ability grants does nothing,
/// and the match goes on. Today that is silent, and the design adds no fault by name.
#[test]
fn req_api_002_a_granted_bad_static_does_nothing() {
    let bad = anthem("bad", unbound());
    let grant = json!({"op": "ADD_ABILITY", "ability": bad});
    let by_static = {
        let mut s = fixed(
            "s",
            json!([{"type": "CHAR", "layer": "6", "affected": of_type("Artifact"),
                "modification": grant}]),
        );
        s["functionsIn"] = json!(["BATTLEFIELD"]);
        json!([s, enters(json!([gain(3)]))])
    };
    let by_effect = json!([between(&change("6", itself(), grant))]);
    for (what, abilities) in [("effect", by_effect), ("static", by_static)] {
        let mut l = open(&[thing(abilities), bear(BEAR, json!([]))]);
        l.play(BEAR);
        l.play(THING);
        assert_eq!((l.t.life(1), l.power(BEAR)), (23, json!(2)), "{what}");
        l.until(3, "PRECOMBAT_MAIN", P1, false);
        assert_eq!(l.t.count("battlefield", THING), 1, "{what}");
    }
}

// ---------------------------------------------------------------------------------------------
// Outside a resolution.

/// REQ-EVENT-001, REQ-NET-004, CR 614.6, 704.3: a state-based action meets a bad instruction: the
/// dying creature is exiled as its own text says, the other one dies, and the pass reports once.
#[test]
fn req_event_001_a_state_based_action_with_a_bad_instruction() {
    let own = |bad: Value| {
        json!([dying(
            "r",
            itself(),
            instead(json!([gain(1), bad, move_self("EXILE")]))
        )])
    };
    for (what, v) in bad_values() {
        let mut l = open(&[
            bear(THING, own(gains(v))),
            bear(BEAR, json!([])),
            ritual(
                "test.bolt",
                json!([damage(of_type("Creature"), lit(2)), gain(10)]),
            ),
        ]);
        // A permanent has to stay for the unknown token to be compared with.
        field(&mut l.t, FILLER);
        l.play(BEAR);
        l.play(THING);
        l.play("test.bolt");
        assert_eq!(l.t.life(1), 31, "{what}");
        assert_eq!(l.t.count("exile", THING), 1, "{what}");
        assert_eq!(l.t.count("graveyards", BEAR), 1, "{what}");
        assert_eq!(l.counted(), (1, 0), "{what}");
        l.goes_on();
    }
}

/// REQ-EVENT-001, REQ-API-002, CR 614.6: the same during the combat damage step: both creatures
/// deal their damage, and the turn goes on.
#[test]
fn req_api_002_a_combat_death_with_a_bad_instruction() {
    let r = dying(
        "r",
        itself(),
        instead(json!([gain(1), gains(unbound()), move_self("EXILE")])),
    );
    let mut l = open(&[
        bear(THING, json!([haste(), r])),
        bear(BEAR, json!([haste()])),
    ]);
    l.play(THING);
    l.play(BEAR);
    put(&mut l.t, BEAR, ZoneId::Battlefield, P2);
    let mine = found(&l.t, "battlefield", THING);
    for _ in 0..40 {
        let q = l.t.request();
        match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
                l.send(R::SubmitAttackers { attacks });
            }
            ChoicePayload::DeclareBlockers { blockers } => {
                l.send(R::SubmitBlockers {
                    blocks: vec![(blockers[0].0, vec![mine])],
                });
            }
            _ if l.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN" => break,
            _ => l.advance(),
        }
    }
    assert_eq!(l.life(), (21, 18));
    assert_eq!(l.t.count("exile", THING), 1);
    assert_eq!(l.counted(), (1, 0));
    // Player 2's bear died, player 1's did not.
    assert_eq!(l.t.count("battlefield", BEAR), 1);
    l.goes_on();
}
