// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What is left out when a definition cannot be carried out: the smallest instruction that fails,
//! with a public fault, and never the match (REQ-CAST-002, REQ-NET-004, REQ-API-002). By analogy
//! with CR 101.3 ("Any part of an instruction that's impossible to perform is ignored."), 609.3 and
//! 608.2c. Public API only; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

/// Instructions that nothing can carry out, and that change nothing when they are left out.
fn impossible() -> Vec<(String, Value)> {
    let me = you();
    let artifact = json!({"name": "Thing", "cardTypes": ["Artifact"]});
    let vote = |kind: &str| {
        json!({"op": "VOTE", "voters": {"players": "ALL_PLAYERS"}, "store": "v",
            "choice": {"chooser": me, "kind": kind}})
    };
    let copy = |except: Value| json!({"op": "CREATE_COPY_TOKEN", "of": itself(), "except": except});
    let no_ability = json!({"kind": "ACTIVATED", "abilityId": {"no": 1}, "cost": [], "effect": []});
    let mode = json!([{"id": "m", "effect": [gain(1)]}]);
    let mut all: Vec<(String, Value)> = [
        (
            "an inline token with an unknown member",
            json!({"op": "CREATE_TOKEN", "count": lit(1),
                "inline": {"name": "Thing", "cardTypes": ["Artifact"], "nonsense": 1}}),
        ),
        (
            "an inline token with an ability object",
            json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": {"name": "Thing",
                "cardTypes": ["Artifact"],
                "abilities": [activated("x", json!([tap()]), json!([gain(1)]))]}}),
        ),
        (
            "an unknown token modifier",
            json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": artifact,
                "modifiers": {"nonsense": 1}}),
        ),
        (
            "an unknown token definition",
            json!({"op": "CREATE_TOKEN", "count": lit(1), "tokenDef": "test.no_such_token"}),
        ),
        (
            "an unknown predefined token",
            json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": "Nonsense", "count": lit(1)}),
        ),
        (
            "an unknown exception of a copy",
            copy(json!({"nonsense": 1})),
        ),
        (
            "an object where a copy has text",
            copy(json!({"addSubtypes": {"ability": no_ability}})),
        ),
        (
            "an added ability that is none",
            change(
                "6",
                itself(),
                json!({"op": "ADD_ABILITIES", "abilities": [no_ability]}),
            ),
        ),
        (
            "an effect of a shield without an amount",
            json!({"op": "PREVENT", "duration": {"kind": "UNTIL_END_OF_TURN"},
                "amount": unbound()}),
        ),
        (
            "a sacrifice of nobody",
            json!({"op": "SACRIFICE", "player": nobody(), "count": lit(1),
                "selector": {"zones": ["BATTLEFIELD"]}}),
        ),
        (
            "a mode chosen by nobody",
            json!({"op": "CHOOSE_MODE", "chooser": nobody(), "min": 1, "max": 1, "modes": mode}),
        ),
        ("a vote over objects without candidates", vote("OBJECTS")),
        ("a vote over modes without candidates", vote("MODE")),
        ("a vote over a number", vote("NUMBER")),
        (
            "a draw of nobody",
            json!({"op": "DRAW", "player": nobody(), "count": lit(1)}),
        ),
        (
            "an offer to nobody",
            json!({"op": "MAY", "player": nobody(), "body": [gain(5)]}),
        ),
        (
            "a condition without a value",
            json!({"op": "IF", "cond": bad_condition(), "then": [gain(5)], "else": [gain(7)]}),
        ),
        (
            "a repetition without a number",
            repeat(unbound(), json!([gain(5)])),
        ),
        (
            "a loop over nothing defined",
            json!({"op": "FOR_EACH", "iterator": nobody(), "body": [gain(5)]}),
        ),
        (
            "a loop whose condition never had a value",
            json!({"op": "REPEAT_WHILE", "cond": bad_condition(), "maxIter": 3,
                "body": [gain(5)]}),
        ),
        (
            "a tax on nobody",
            json!({"op": "UNLESS", "payer": nobody(), "body": [gain(5)],
                "cost": [{"cost": "PAY_LIFE", "amount": lit(1)}]}),
        ),
    ]
    .map(|(name, i)| (name.to_owned(), i))
    .into();
    for (what, v) in bad_values() {
        for (name, i) in [
            ("life gained", gains(v.clone())),
            ("life lost", loses(v.clone())),
            ("damage", damage(foes(), v.clone())),
            ("cards", draw(v.clone())),
            ("tokens", things(v.clone())),
            ("counters", put_on_self("charge", v.clone())),
        ] {
            all.push((format!("{name}: {what}"), i));
        }
    }
    all
}
/// The thing is there without counters, no token is, and nobody was dealt damage or drew a card.
#[track_caller]
fn assert_only(l: &Live, life: i64) {
    assert_eq!(l.life(), (life, 20));
    assert_eq!(l.tokens(), 0);
    assert_eq!(l.t.view()["players"][0]["handCount"], 1);
}

/// REQ-CAST-002, REQ-NET-004, REQ-API-002, CR 101.3, 608.2c: the instruction does nothing, the
/// ones before and after it are carried out, and every viewer is told of one fault. The match goes
/// on, whether registration accepted the definition or a format let a refused one in.
#[test]
fn req_cast_002_an_impossible_instruction_is_left_out() {
    each_case(impossible(), |i| {
        let mut l = open(&[thing(json!([between(&i)]))]);
        l.play(THING);
        assert_only(&l, 23);
        assert_eq!(l.permanent(THING)["counters"], json!({}));
        assert_eq!(l.counted(), (1, 0));
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-API-002, CR 608.2n: the same in a spell, which then reaches its owner's
/// graveyard.
#[test]
fn req_cast_002_a_spell_with_an_impossible_instruction_resolves() {
    let mut all = impossible();
    let before = all.len();
    // A spell is no permanent, so the instructions about the source itself are left out here.
    all.retain(|(_, i)| !i.to_string().contains("\"SELF\""));
    assert_eq!((before, all.len()), (33, 26));
    each_case(all, |i| {
        let mut l = open(&[ritual("test.ritual", json!([gain(1), i, gain(2)]))]);
        // Something to read the unknown text token for.
        field(&mut l.t, FILLER);
        l.play("test.ritual");
        assert_only(&l, 23);
        assert_eq!(l.counted(), (1, 0));
        assert_eq!(l.t.count("graveyards", "test.ritual"), 1);
        l.goes_on();
    });
}

/// REQ-CAST-002, REQ-API-002: the costs of an activated ability stay paid, and the player may do
/// it again with the same result.
#[test]
fn req_cast_002_costs_stay_paid() {
    each_case(impossible(), |i| {
        let cost = json!([{"cost": "PAY_LIFE", "amount": lit(2)}]);
        let a = activated("x", cost, json!([gain(1), i, gain(2)]));
        let mut l = open(&[thing(json!([a]))]);
        l.play(THING);
        let it = found(&l.t, "battlefield", THING);
        for n in 1..=2 {
            l.activate(it, "x");
            assert_eq!(l.t.life(1), 20 + 3 * (n - 1) - 2 - (n - 1) * 2);
            l.resolve();
            assert_only(&l, 20 + n);
            assert_eq!(l.counted(), (usize::try_from(n).unwrap(), 0));
        }
        l.goes_on();
    });
}

/// REQ-CAST-002: an instruction fails as a whole, although a part of it could have
/// been carried out. A nested instruction that fails takes only itself along.
#[test]
fn req_cast_002_the_smallest_instruction_is_left_out_whole() {
    let effects = |first: Value, second: Value| {
        let part = |layer: &str, m: Value| {
            json!({"type": "CHAR", "layer": layer, "affected": itself(),
            "modification": m})
        };
        json!({"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "UNTIL_END_OF_TURN"},
            "effects": [part("7c", first), part("7c", second)]})
    };
    let good = json!({"op": "MODIFY_PT", "power": 1, "toughness": 1});
    let bad = json!({"op": "MODIFY_PT", "power": unbound(), "toughness": 1});
    let broken = gains(unbound());
    let cases = [
        ("good, bad", effects(good.clone(), bad.clone()), 23, 2),
        ("bad, good", effects(bad, good.clone()), 23, 2),
        ("good, good", effects(good.clone(), good), 23, 4),
        (
            "in a repetition",
            repeat(lit(3), json!([gain(1), broken, gain(1)])),
            29,
            2,
        ),
        (
            "for each player",
            json!({"op": "FOR_EACH", "iterator": {"players": "ALL_PLAYERS"},
                "body": [gain(1), broken]}),
            25,
            2,
        ),
        ("in an offer", may(json!([gain(1), broken, gain(1)])), 25, 2),
        (
            "in a branch",
            json!({"op": "IF", "cond": always(true), "then": [broken, gain(1)]}),
            24,
            2,
        ),
    ];
    each_case(
        cases.map(|(what, i, life, power)| (what.to_owned(), (what, i, life, power))),
        |(what, i, life, power)| {
            let mut l = open(&[bear(THING, json!([between(&i)]))]);
            l.play(THING);
            assert_eq!(l.t.life(1), life);
            assert_eq!(l.power(THING), power);
            // Once in the resolution, however often it is met.
            assert_eq!(l.counted(), (usize::from(what != "good, good"), 0));
            l.goes_on();
        },
    );
}

/// REQ-CAST-002: a loop whose condition stops having a value ends; what it did stays. The second
/// part of the condition is only read once the first is false.
#[test]
fn req_cast_002_a_loop_keeps_its_iterations() {
    let life = json!({"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}});
    let low = json!({"pred": "COMPARE", "cmp": "LT", "lhs": life, "rhs": lit(24)});
    let cond = json!({"op": "OR", "conditions": [low, bad_condition()]});
    let i = json!({"op": "REPEAT_WHILE", "cond": cond, "maxIter": 50, "body": [gain(1)]});
    let mut l = open(&[thing(json!([between(&i)]))]);
    l.play(THING);
    assert_eq!((l.t.life(1), l.counted()), (26, (1, 0)));
    l.goes_on();
}

/// REQ-NET-004: one resolution reports each kind once, however many instructions fail; the next
/// one reports again.
#[test]
fn req_net_004_a_resolution_reports_each_kind_once() {
    let bad = gains(unbound());
    let worse = gains(unknown_token());
    let many = things(lit(5000));
    for (effect, counts) in [
        (json!([bad, gain(1), worse, bad]), (1, 0)),
        (json!([bad, many, gain(1)]), (1, 1)),
        (json!([many, gain(1), bad, many, worse]), (1, 1)),
        (json!([many, gain(1)]), (0, 1)),
    ] {
        let a = activated("x", json!([{"cost": "PAY_LIFE", "amount": lit(1)}]), effect);
        let mut l = open(&[thing(json!([a]))]);
        l.play(THING);
        let it = found(&l.t, "battlefield", THING);
        for n in 1..=2 {
            l.activate(it, "x");
            l.resolve();
            assert_only(&l, 20);
            assert_eq!(l.counted(), (n * counts.0, n * counts.1));
        }
        l.goes_on();
    }
}

/// REQ-CAST-002, REQ-API-002: "You may do this. If you do, gain 10 life.": an instruction that was
/// left out is an action not performed.
#[test]
fn req_dsl_010_if_you_do_sees_an_action_not_performed() {
    for (action, life, faults) in [(gain(1), 34, 0), (gains(unbound()), 23, 1)] {
        let i = json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [action],
            "effect": [gain(10)]});
        let mut l = open(&[thing(json!([between(&i)]))]);
        l.play(THING);
        assert_eq!((l.t.life(1), l.counted()), (life, (faults, 0)));
        l.goes_on();
    }
}

/// REQ-CAST-002, REQ-NET-004, REQ-API-002: what happened before the failure stays, a question
/// after it is still asked, and the fault is reported with the answer that ends the resolution.
#[test]
fn req_cast_002_questions_around_a_failure_are_asked() {
    const TOP: &str = "test.top";
    let effect = json!([
        draw(lit(1)),
        may(json!([gain(10)])),
        gains(unbound()),
        may(json!([gain(100)])),
        gain(1)
    ]);
    for (first, second, life) in [
        (R::Yes, R::Yes, 131),
        (R::Yes, R::No, 31),
        (R::No, R::Yes, 121),
    ] {
        let mut l = open(&[
            ritual("test.ritual", effect.clone()),
            card(TOP, "Artifact", &[], "{99}", json!([])),
        ]);
        on_top(&mut l.t, TOP);
        l.begin("test.ritual");
        l.advance();
        l.advance();
        for a in [first, second] {
            assert!(!has_priority(&l.t));
            assert_eq!(l.counted(), (0, 0));
            l.refused(&R::PassPriority);
            l.send(a);
        }
        assert!(has_priority(&l.t));
        assert_eq!((l.t.life(1), l.counted()), (life, (1, 0)));
        assert_eq!(l.t.count("hands", TOP), 1, "the drawn card stays");
        l.goes_on();
    }
}

// ---------------------------------------------------------------------------------------------
// Triggers and costs that cannot be read.

/// REQ-API-002, REQ-CAST-002: a condition, a step or a target filter that has no value stops only
/// its own trigger; the good one next to it is put on the stack, in both printed orders.
#[test]
fn req_api_002_only_the_bad_trigger_is_left_out() {
    let good = enters(json!([gain(1)]));
    let named = |mut a: Value| {
        a["abilityId"] = json!("bad");
        a
    };
    for (what, v) in bad_values() {
        let bad = json!({"pred": "COMPARE", "cmp": "GE", "lhs": v, "rhs": lit(0)});
        let mut held = named(enters(json!([gain(10)])));
        held["interveningIf"] = bad.clone();
        let state = json!({"kind": "TRIGGERED", "abilityId": "bad", "effect": [gain(10)],
            "trigger": {"mode": "STATE", "state": bad}});
        let mut aimed = named(enters(json!([gain(10)])));
        aimed["targets"] = json!([target(0, within("BATTLEFIELD", power("GE", v)))]);
        let step = json!({"kind": "TRIGGERED", "abilityId": "bad", "effect": [gain(10)],
            "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": nobody()}});
        for (kind, a) in [
            ("if", held),
            ("state", state),
            ("target", aimed),
            ("step", step),
        ] {
            for abilities in [json!([good, a]), json!([a, good])] {
                let mut l = open(&[thing(abilities)]);
                l.play(THING);
                assert_eq!(l.t.life(1), 21, "{kind}: {what}");
                l.until(3, "PRECOMBAT_MAIN", P1, false);
                assert_eq!(l.t.life(1), 21, "{kind}: {what}");
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, by analogy with CR 601.2h and 602.5: an ability whose cost or
/// condition has no value is never offered; the ability next to it is, and the match goes on.
#[test]
fn req_cast_001_a_cost_without_a_value_is_not_offered() {
    let good = activated("good", json!([tap()]), json!([gain(1)]));
    for (what, v) in bad_values() {
        let bad = |cost: Value| activated("bad", json!([cost]), json!([gain(10)]));
        let mut held = bad(tap());
        held["activateOnlyIf"] = json!({"pred": "COMPARE", "cmp": "GE", "lhs": v, "rhs": lit(0)});
        for a in [
            bad(json!({"cost": "PAY_LIFE", "amount": v})),
            bad(json!({"cost": "SACRIFICE", "selector": {"zones": ["BATTLEFIELD"]}, "count": v})),
            bad(
                json!({"cost": "REMOVE_COUNTERS", "from": itself(), "kind": "charge", "amount": v}),
            ),
            held,
        ] {
            let mut l = open(&[thing(json!([a, good]))]);
            l.play(THING);
            let it = found(&l.t, "battlefield", THING);
            assert!(!ability_offered(&l.t, it, "bad"), "{what}: {a}");
            l.activate(it, "good");
            l.resolve();
            assert_eq!(l.t.life(1), 21, "{what}: {a}");
            assert_eq!(l.counted(), (0, 0));
            l.goes_on();
        }
    }
}

/// REQ-CAST-002, REQ-API-002: "unless you pay" with a cost that has no value. The design does not
/// name it: either the cost counts as not paid, as before (28), or the whole instruction is left
/// out as a flow instruction whose own part fails, with the fault (23).
#[test]
fn req_cast_002_an_unless_cost_without_a_value_ends() {
    for (what, v) in bad_values() {
        let i = json!({"op": "UNLESS", "payer": you(), "body": [gain(5)],
            "cost": [{"cost": "PAY_LIFE", "amount": v}]});
        let mut l = open(&[thing(json!([between(&i)]))]);
        l.play(THING);
        let (life, faults) = (l.t.life(1), l.counted());
        assert!(
            (life == 28 && faults.0 <= 1) || (life == 23 && faults.0 == 1),
            "{what}: {life} {faults:?}"
        );
        assert_eq!(faults.1, 0);
        l.goes_on();
    }
}

// ---------------------------------------------------------------------------------------------
// Continuous effects of an activated ability, and copies.

/// REQ-ING-008, REQ-CAST-002, REQ-API-005: an effect that no layer can apply is either refused at
/// registration, with a fault, or left out with one public fault. In both cases the match goes on
/// and can be saved and loaded.
#[test]
fn req_ing_008_an_effect_no_layer_can_apply() {
    let creatures = || of_type("Creature");
    let one = |layer: &str, m: Value| change(layer, creatures(), m);
    let grants = |ability: Value| one("6", json!({"op": "ADD_ABILITY", "ability": ability}));
    let words = |category: &str, from: &str, to: &str| {
        one(
            "3",
            json!({"op": "REPLACE_TEXT_WORD", "category": category, "from": from, "to": to}),
        )
    };
    let copy =
        |except: Value| json!({"op": "CREATE_COPY_TOKEN", "of": creatures(), "except": except});
    let cases = [
        (
            "an ability without an id",
            grants(json!({"kind": "KEYWORD", "keyword": "FLYING"})),
        ),
        (
            "an ability with a bad keyword name",
            grants(json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "double-strike"})),
        ),
        ("an empty word", words("COLOR_WORD", "", "blue")),
        ("an empty new word", words("COLOR_WORD", "red", "")),
        ("a card name as the word", words("CARD_NAME", "red", "blue")),
        (
            "types that are no list",
            one("4", json!({"op": "SET_TYPES", "cardTypes": "Artifact"})),
        ),
        ("no types", one("4", json!({"op": "SET_TYPES"}))),
        (
            "a number as a type",
            one("4", json!({"op": "ADD_TYPES", "cardTypes": [1]})),
        ),
        (
            "an unknown color",
            one("5", json!({"op": "SET_COLORS", "colors": ["nope"]})),
        ),
        ("no colors", one("5", json!({"op": "SET_COLORS"}))),
        (
            "a number as a keyword",
            one("6", json!({"op": "REMOVE_KEYWORD", "keyword": 7})),
        ),
        ("no keyword", one("6", json!({"op": "REMOVE_KEYWORD"}))),
        ("an unknown operation", one("6", json!({"op": "NONSENSE"}))),
        (
            "power in the layer of types",
            one("4", json!({"op": "MODIFY_PT", "power": 1, "toughness": 0})),
        ),
        (
            "colors in the layer of power",
            one("7c", json!({"op": "SET_COLORS", "colors": ["B"]})),
        ),
        (
            "types in the layer of abilities",
            one("6", json!({"op": "ADD_TYPES", "cardTypes": ["Artifact"]})),
        ),
        (
            "a link to a layer that is not there",
            change(
                "7b",
                json!({"sameAsLayer": "4"}),
                json!({"op": "SET_BASE_PT", "power": 3, "toughness": 3}),
            ),
        ),
        (
            "a copy with an empty type",
            copy(json!({"cardTypes": [""]})),
        ),
        (
            "a copy with an ability name",
            copy(json!({"abilities": ["flying"]})),
        ),
        (
            "a copy with an ability",
            copy(json!({"abilities": [activated("q", json!([tap()]), json!([gain(1)]))]})),
        ),
        (
            "a copy with a number for abilities",
            copy(json!({"abilities": 7})),
        ),
    ];
    each_case(cases.map(|(n, i)| (n.to_owned(), i)), |i| {
        let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
        let cards = [
            thing(json!([activated("x", cost, json!([gain(1), i, gain(2)]))])),
            bear("test.bear", json!([])),
        ];
        // A clean registration never stalls; one with a fault may be let in by a format.
        let mut l = open(&cards);
        l.play("test.bear");
        let plain = l.permanent("test.bear")["evaluatedCharacteristics"].clone();
        l.play(THING);
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, "x");
        l.resolve();
        assert_only(&l, 22);
        assert_eq!(l.permanent("test.bear")["evaluatedCharacteristics"], plain);
        assert_eq!(l.counted(), (1, 0));
        let mut copy = l.restored();
        assert_eq!(copy.hash(), l.hash());
        l.goes_on();
        copy.goes_on();
        assert_eq!(copy.hash(), l.hash());
        assert_eq!(l.restored().hash(), l.hash());
    });
}
