// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An undefined X of triggered abilities and of copies, and the cases in which X has a value and
//! nobody is asked (REQ-CAST-001, REQ-CAST-002, REQ-CAST-003; CR 107.2, 107.3a, 107.3f, 107.3j,
//! 107.3m, 107.3n, 603.3c-d, 707.10). Black-box, issue #394. Synthetic cards only.

#[path = "spec_api_undefined_x_support.rs"]
mod support;

use support::*;

const WATCHER: &str = "test.watcher";
const BELL: &str = "test.bell";
const TRINKET: &str = "test.trinket";

/// "You lose 1 life", at instant speed.
fn bell() -> CardDefinitionDSL {
    let effect = json!([{"op": "LOSE_LIFE", "player": you(), "amount": lit(1)}]);
    spell_of(BELL, "Instant", "{0}", json!({ "effect": effect }))
}
/// "Whenever a player loses life, `effect`", with `targets` if it has any.
fn watcher(targets: Value, effect: Value) -> CardDefinitionDSL {
    let mut w = triggered(
        "w",
        json!({"kind": "LIFE_LOST", "subject": {"players": "ALL_PLAYERS"}}),
        effect,
    );
    if !targets.is_null() {
        w["targets"] = targets;
    }
    card(WATCHER, "Artifact", &[], "{0}", json!([w]))
}
fn aimed_watcher() -> CardDefinitionDSL {
    let effect = json!([destroy_target(), gain_x()]);
    watcher(json!([target(0, sized("EQ"))]), effect)
}
/// Player 1, with priority, rings the bell; it is on the stack.
fn ring(t: &mut Table) {
    assert_eq!(t.request().chooser, P1);
    let it = in_hand(t, BELL);
    cast(t, it, "NORMAL");
    finish(t);
    assert_eq!(stack(t), 1);
}
/// Player 1 has priority with an empty stack while `active` is the active player.
fn turn_of(t: &mut Table, active: PlayerId) {
    if active == P2 {
        until(t, 2, "PRECOMBAT_MAIN", None, P2);
        submit(t, R::PassPriority);
        assert_eq!((t.request().chooser, stack(t)), (P1, 0));
    }
}

// ---------------------------------------------------------------------------------------------
// Triggered abilities.

/// REQ-CAST-001, REQ-CAST-002, CR 107.3f, 603.3b, 608.2d: each player chooses the X of their own
/// trigger while it resolves. The active player's trigger is put on the stack first, so it
/// resolves last.
#[test]
fn req_cast_001_each_player_chooses_for_their_own_trigger() {
    for active in [P1, P2] {
        let mut t = game(vec![bell(), watcher(Value::Null, json!([gain_x()]))]);
        for owner in [P1, P2] {
            put(&mut t, WATCHER, ZoneId::Battlefield, owner);
        }
        turn_of(&mut t, active);
        ring(&mut t);
        let (one, two) = ((P1, 5), (P2, 8));
        let order = if active == P1 { [two, one] } else { [one, two] };
        resolve(&mut t, &order);
        assert_eq!((t.life(1), t.life(2)), (24, 28), "active: {active:?}");
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    }
}

/// REQ-CAST-001, CR 107.3f, 603.3b, 603.3d, 107.3i: with a target filter that needs X, each player
/// chooses X as their trigger is put on the stack, the active player first; the value decides the
/// legal targets and is used on resolution without another question.
#[test]
fn req_cast_001_trigger_with_a_target_chooses_x_when_put_on_the_stack() {
    for active in [P1, P2] {
        let mut all = creatures();
        all.extend([bell(), aimed_watcher()]);
        let mut t = game(all);
        let two = field(&mut t, "test.power_2");
        let three = field(&mut t, "test.power_3");
        for owner in [P1, P2] {
            put(&mut t, WATCHER, ZoneId::Battlefield, owner);
        }
        turn_of(&mut t, active);
        ring(&mut t);
        // Player 1 aims at power 2 and player 2 at power 3.
        let mut choosers = vec![];
        let mut passes = 0;
        for _ in 0..40 {
            let q = t.request();
            if has_priority(&t) {
                if stack(&t) == 2 {
                    break;
                }
                passes += 1;
                submit(&mut t, R::PassPriority);
            } else if number(&q).is_some() {
                choosers.push(q.chooser);
                submit(&mut t, value(if q.chooser == P1 { 2 } else { 3 }));
            } else if let ChoicePayload::ChooseTargets { slots, .. } = &q.payload {
                let mine = if q.chooser == P1 { two } else { three };
                assert_eq!(slots[0].legal, [ChoiceTarget::Object(mine)], "{q:?}");
                choose_targets(&mut t, &[mine]);
            } else {
                submit(&mut t, reply(&q, true));
            }
        }
        let other = if active == P1 { P2 } else { P1 };
        assert_eq!(choosers, [active, other], "active player first");
        assert_eq!(passes, 2, "only the bell has resolved");
        assert_eq!((t.life(1), t.life(2)), (19, 20));
        resolve(&mut t, &[]);
        assert_eq!((t.life(1), t.life(2)), (21, 23));
        for id in ["test.power_2", "test.power_3"] {
            assert_eq!(t.count("graveyards", id), 1, "{id}");
        }
        until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 603.3d: a trigger for which no X gives a legal target is removed
/// and the match goes on.
#[test]
fn req_cast_001_trigger_without_a_legal_choice_is_removed() {
    let mut all = creatures();
    all.extend([bell(), aimed_watcher()]);
    let mut t = game(all);
    field(&mut t, WATCHER);
    ring(&mut t);
    // Should an X be asked although none works, any answer will do.
    for _ in 0..20 {
        if has_priority(&t) && stack(&t) == 0 {
            break;
        }
        let q = t.request();
        let a = if has_priority(&t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(&mut t, a);
    }
    assert!(has_priority(&t) && stack(&t) == 0, "{:?}", t.request());
    assert_eq!((t.life(1), t.life(2)), (19, 20), "only the bell");
    goes_on(&mut t);
}

/// REQ-CAST-001, REQ-API-002, CR 603.3d, 608.2d: an X without a legal target is not in the range,
/// is refused with the question unchanged, or removes the trigger; the match goes on. One with a
/// target can be chosen, up to the greatest X the engine has.
#[test]
fn req_cast_001_trigger_x_without_a_target_never_strands_the_match() {
    let greatest = greatest_x();
    for (id, strength) in [("test.power_3", 3), ("test.giant", greatest)] {
        for x in [0, 4, strength] {
            let mut all = creatures();
            all.extend([bell(), aimed_watcher(), creature("test.giant", greatest)]);
            let mut t = game(all);
            field(&mut t, WATCHER);
            field(&mut t, id);
            ring(&mut t);
            let q = until_number(&mut t);
            let (min, max) = number(&q).unwrap();
            let needed = i64::from(strength);
            assert!((min..=max).contains(&needed), "{needed} in {min}..={max}");
            let answer = value(x.into());
            let r = respond(&mut t.engine, t.session, P1, q.request_id, answer);
            let removed = r.is_ok() && x != strength;
            if r.is_err() {
                assert_ne!(x, strength, "{r:?}");
                assert_eq!(t.request(), q);
                submit(&mut t, value(needed));
            }
            resolve(&mut t, &[]);
            let gained = if removed { 0 } else { needed };
            assert_eq!(t.life(1), 19 + gained, "{id}, X = {x}");
            assert_eq!(t.count("graveyards", id), usize::from(!removed));
            goes_on(&mut t);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Copies.

/// "1 life: copy target spell", for either player.
fn copier() -> CardDefinitionDSL {
    let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
    let copy = json!([{"op": "COPY_SPELL_OR_ABILITY", "objects": {"ref": "TARGET", "slot": 0}}]);
    let mut go = activated("go", cost, copy);
    go["targets"] = json!([target(0, json!({"zones": ["STACK"]}))]);
    card(DEVICE, "Artifact", &[], "{0}", json!([go]))
}
/// `player` copies the spell on the stack; the copy is on top of it.
fn copy_by(t: &mut Table, player: PlayerId, device: ObjectId) {
    let original = found(t, "stack", SPELL);
    if player == P2 {
        submit(t, R::PassPriority);
    }
    assert_eq!(t.request().chooser, player);
    activate(t, device, "go");
    while !has_priority(t) {
        let q = t.request();
        if matches!(q.payload, ChoicePayload::ChooseTargets { .. }) {
            choose_targets(t, &[original]);
        } else {
            submit(t, reply(&q, true));
        }
    }
    // Both players pass: only the copying ability resolves.
    submit(t, R::PassPriority);
    submit(t, R::PassPriority);
    assert!(has_priority(t), "a copy asks nothing: {:?}", t.request());
    assert_eq!(stack(t), 2, "the spell and its copy");
}

/// REQ-CAST-003, REQ-CAST-002, CR 707.10, 107.3f: a choice made on resolution is not copied. The
/// controller of the copy, who may be the opponent, chooses its X, and the original's controller
/// chooses X for the original.
#[test]
fn req_cast_003_copy_has_its_own_resolution_x() {
    for (copying, one, two) in [(P1, 20 - 1 + 2 + 5, 20), (P2, 25, 20 - 1 + 2)] {
        let mut t = game(vec![plain("{0}", json!([gain_x()])), copier()]);
        let device = put(&mut t, DEVICE, ZoneId::Battlefield, copying);
        let it = in_hand(&mut t, SPELL);
        cast(&mut t, it, "NORMAL");
        finish(&mut t);
        copy_by(&mut t, copying, device);
        // The copy resolves first.
        resolve(&mut t, &[(copying, 2), (P1, 5)]);
        assert_eq!((t.life(1), t.life(2)), (one, two), "{copying:?} copies");
        goes_on(&mut t);
    }
}

/// REQ-CAST-003, CR 707.10: an X chosen on announcement is copied, so neither the copy nor the
/// original asks.
#[test]
fn req_cast_003_announced_x_is_copied() {
    for (copying, one, two) in [(P1, 20 - 1 + 3 + 3, 20), (P2, 23, 20 - 1 + 3)] {
        let mut all = creatures();
        all.extend([aimed("{0}", "EQ", json!([gain_x()])), copier()]);
        let mut t = game(all);
        field(&mut t, "test.power_3");
        let device = put(&mut t, DEVICE, ZoneId::Battlefield, copying);
        let it = in_hand(&mut t, SPELL);
        cast(&mut t, it, "NORMAL");
        choose_x(&mut t, 3);
        finish(&mut t);
        copy_by(&mut t, copying, device);
        resolve(&mut t, &[]);
        assert_eq!((t.life(1), t.life(2)), (one, two), "{copying:?} copies");
        goes_on(&mut t);
    }
}

// ---------------------------------------------------------------------------------------------
// X has a value: nobody is asked.

/// "At the beginning of the end step, you gain X life", once.
fn later() -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [gain_x()],
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}})
}
/// Goes to player 2's turn, answering nothing but defaults; no number may be asked.
fn on_to_the_next_turn(t: &mut Table) {
    for _ in 0..80 {
        let q = t.request();
        assert!(number(&q).is_none() && !announces_x(&q), "{q:?}");
        if has_priority(t) && t.view()["turnInfo"]["turnNumber"] == 2 {
            return;
        }
        let a = if has_priority(t) {
            R::PassPriority
        } else {
            reply(&q, true)
        };
        submit(t, a);
    }
    panic!("not reached");
}

/// REQ-CAST-002, CR 107.3a, 107.3m: control. An X announced for a cost is used by the spell and by
/// the entry trigger of the permanent it becomes.
#[test]
fn req_cast_002_announced_x_is_never_asked_again() {
    let enters = triggered(
        "in",
        json!({"kind": "ENTERS", "subject": itself()}),
        json!([gain_x()]),
    );
    announced(vec![
        (plain("{X}", json!([gain_x()])), 3),
        (card(SPELL, "Artifact", &[], "{X}", json!([enters])), 3),
    ]);
}

/// REQ-CAST-002, CR 107.3n: a delayed trigger has the X announced for the spell that created it.
#[test]
fn req_cast_002_delayed_trigger_inherits_the_announced_x() {
    announced(vec![
        (plain("{X}", json!([later()])), 3),
        (plain("{X}", json!([gain_x(), later()])), 6),
    ]);
}
/// Casts each spell with X = 3 and goes to the next turn: that much life is gained in all.
fn announced(cases: Vec<(CardDefinitionDSL, i64)>) {
    for (d, gained) in cases {
        let what = format!("{:?}", d.faces[0].abilities);
        let mut t = game(vec![d]);
        pool(&mut t, units(3, &[]));
        let it = in_hand(&mut t, SPELL);
        cast(&mut t, it, "NORMAL");
        assert_eq!(x_range(&t), Some((0, 3)), "limited by the mana");
        choose_x(&mut t, 3);
        resolve(&mut t, &[]);
        on_to_the_next_turn(&mut t);
        assert_eq!(t.life(1), 20 + gained, "{what}");
    }
}

/// REQ-CAST-002, CR 107.3a, 602.2b: control. An X in a cost other than mana is announced and not
/// asked again.
#[test]
fn req_cast_002_x_of_an_activation_cost_is_not_asked_again() {
    let cost = json!([mana("{X}")]);
    let twice = json!([gain_x(), gain_x()]);
    let device = card(
        DEVICE,
        "Artifact",
        &[],
        "{0}",
        json!([activated("go", cost, twice)]),
    );
    let mut t = game(vec![device]);
    pool(&mut t, units(3, &[]));
    let it = field(&mut t, DEVICE);
    activate(&mut t, it, "go");
    choose_x(&mut t, 2);
    resolve(&mut t, &[]);
    assert_eq!((t.life(1), mana_left(&t)), (24, 1));
}

/// REQ-CAST-002, CR 107.3f, 107.3n: a delayed trigger has the X that was chosen while the spell
/// that created it resolved.
#[test]
fn req_cast_002_delayed_trigger_inherits_the_chosen_x() {
    let mut t = begin_spell(vec![plain("{0}", json!([gain_x(), later()]))], 0);
    resolve(&mut t, &[(P1, 4)]);
    assert_eq!(t.life(1), 24);
    on_to_the_next_turn(&mut t);
    assert_eq!(t.life(1), 28);
}

/// REQ-CAST-002, REQ-API-002, CR 107.3j: in an ability gained from another object that does not
/// define X, X is 0; nobody is asked.
#[test]
fn req_cast_002_x_of_a_gained_ability_is_zero() {
    let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
    let gained = activated("got", cost, json!([gain_x(), gain(10)]));
    let lender = card(
        "test.lender",
        "Enchantment",
        &[],
        "{0}",
        json!([fixed(
            "give",
            json!([{"type": "CHAR", "layer": "6",
            "affected": of_type("Artifact"),
            "modification": {"op": "ADD_ABILITY", "ability": gained}}])
        )]),
    );
    let trinket = card(TRINKET, "Artifact", &[], "{0}", json!([]));
    let mut t = game(vec![lender, trinket]);
    let it = field(&mut t, TRINKET);
    field(&mut t, "test.lender");
    let action = actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::Activate { object, .. } if *object == it))
        .expect("the gained ability is offered");
    submit(&mut t, action);
    resolve(&mut t, &[]);
    assert_eq!(t.life(1), 29, "X is 0");
    goes_on(&mut t);
}

/// A match with `extra` and a creature of power 1 on the battlefield, and the card `first`.
fn with_creature(first: CardDefinitionDSL, extra: Vec<CardDefinitionDSL>) -> Table {
    let id = first.card_def_id.clone();
    let mut all = creatures();
    all.push(first);
    all.extend(extra);
    let mut t = game(all);
    field(&mut t, "test.power_1");
    field(&mut t, &id);
    t
}
fn shown_power(t: &Table, id: &str) -> Value {
    t.objects("battlefield", id)[0]["evaluatedCharacteristics"]["power"].clone()
}

/// REQ-CAST-002, REQ-API-002, REQ-ING-008, CR 107.2: an undefined X of a static ability is 0. A form
/// the engine cannot run is refused at registration; one that it accepts works in a match.
#[test]
fn req_cast_002_x_of_a_static_ability_is_zero_or_refused() {
    let selected = |x: &Value| within("BATTLEFIELD", power("GE", x.clone()));
    let up = |affected: Value, amount: Value| {
        json!({"type": "CHAR", "layer": "7c", "affected": affected,
            "modification": {"op": "MODIFY_PT", "power": amount, "toughness": 0}})
    };
    let x = json!("X");
    let sum = json!({"MATH": {"op": "ADD", "lhs": x, "rhs": lit(2)}});
    let mut gated = fixed("up", json!([up(of_type("Creature"), json!(2))]));
    gated["condition"] = json!({"pred": "COMPARE", "cmp": "EQ", "lhs": x, "rhs": lit(0)});
    // With X = 0 a creature of power 1 gets this much.
    let forms = [
        (fixed("up", json!([up(of_type("Creature"), sum)])), 2),
        (fixed("up", json!([up(selected(&x), json!(2))])), 2),
        (
            fixed(
                "up",
                json!([up(of_type("Creature"), json!({ "COUNT": selected(&x) }))]),
            ),
            1,
        ),
        (gated, 2),
    ];
    for (ability, more) in forms {
        let anthem = card("test.anthem", "Enchantment", &[], "{0}", json!([ability]));
        let (supported, faults) = registered(anthem.clone());
        assert_eq!(supported, faults.is_empty(), "{ability}: {faults:?}");
        if supported {
            let mut t = with_creature(anthem, vec![]);
            assert_eq!(shown_power(&t, "test.power_1"), 1 + more, "{ability}");
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-002, REQ-API-002, REQ-ING-008, CR 107.2: an undefined X of a characteristic, printed or
/// given by a characteristic-defining ability, is 0; a form the engine cannot run is refused at
/// registration.
#[test]
fn req_cast_002_x_of_a_characteristic_is_zero_or_refused() {
    let printed = {
        let mut odd = card("test.odd", "Creature", &[], "{0}", json!([]));
        let mut face = json!(odd.faces[0]);
        face["power"] = json!("X");
        face["toughness"] = lit(4);
        odd.faces[0] = serde_json::from_value(face).unwrap();
        odd.seal().unwrap()
    };
    assert_eq!(registered(printed.clone()), (true, vec![]));
    let sum = json!({"MATH": {"op": "ADD", "lhs": "X", "rhs": lit(2)}});
    let counted = json!({"COUNT": within("BATTLEFIELD", power("GE", json!("X")))});
    let defined = |value: Value| {
        let base = fixed(
            "s",
            json!([{"type": "CHAR", "layer": "7a", "affected": itself(), "isCDA": true,
                "modification": {"op": "SET_BASE_PT", "power": value, "toughness": 4}}]),
        );
        card("test.odd", "Creature", &[], "{0}", json!([base]))
    };
    // The power itself, or 2 for the two creatures on the battlefield.
    for (odd, expected) in [(printed, 0), (defined(sum), 2), (defined(counted), 2)] {
        let what = json!(odd.faces[0].abilities);
        let (supported, faults) = registered(odd.clone());
        assert_eq!(supported, faults.is_empty(), "{what}: {faults:?}");
        if supported {
            let mut t = with_creature(odd, vec![]);
            assert_eq!(shown_power(&t, "test.odd"), expected, "{what}");
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-002, REQ-API-002, CR 107.2: an undefined X of a replacement effect is 0. The literals
/// are controls.
#[test]
fn req_cast_002_x_of_a_replacement_effect_is_zero() {
    for (x, expected) in [(lit(0), 2), (lit(5), 1), (json!("X"), 2)] {
        // "Twice as many counters are put on a creature with power X or greater instead."
        let affected = within(
            "BATTLEFIELD",
            both(&[json!({"pred": "IS_CREATURE"}), power("GE", x.clone())]),
        );
        let twice = json!([{"kind": "REPLACEMENT", "abilityId": "r",
            "match": {"event": "COUNTERS_PUT", "affected": affected},
            "replaceWith": [{"op": "MODIFY_EVENT", "set": {"multiply": 2}}]}]);
        let charge = json!([{"op": "PUT_COUNTERS", "objects": of_type("Creature"),
            "kind": "charge", "count": lit(1)}]);
        let doubler = card("test.doubler", "Artifact", &[], "{0}", twice);
        let mut t = with_creature(doubler, vec![plain("{0}", charge)]);
        let it = in_hand(&mut t, SPELL);
        cast(&mut t, it, "NORMAL");
        resolve(&mut t, &[]);
        let counters = &t.objects("battlefield", "test.power_1")[0]["counters"];
        assert_eq!(counters["charge"], expected, "{x}");
        goes_on(&mut t);
    }
}
