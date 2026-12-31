// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which keyword instances can work (REQ-ING-007, REQ-ING-008, REQ-DSL-014, CR 702). Synthetic
//! instances only.

use std::borrow::Cow;
use std::collections::BTreeSet;

use fineprint_dsl::ability::KeywordInstanceAST;
use fineprint_dsl::canonical::MAX_DEPTH;
use serde_json::{Map, Value, json};

use super::instance::EngineKeywords;
use super::test_support::kw;
use super::{
    ALL_KEYWORDS, DEFERRED_KEYWORDS, KeywordRegistry, Multiplicity, check_instance, normalized,
};

const CARD: &str = "test.instance";

fn check(keyword: &str, params: Value) -> Result<(), String> {
    check_instance(&kw(CARD, keyword, params))
}

/// Asserts that the instance is refused with a reason that names the keyword and the parameter.
fn refused(id: &str, keyword: &str, params: &Value) {
    let why = check(keyword, params.clone()).expect_err(keyword);
    assert!(why.contains(id), "{keyword} {params}: {why}");
    assert!(why.contains("parameter"), "{keyword} {params}: {why}");
}

/// REQ-DSL-014, REQ-ING-008, CR 702. A standalone instance must meet every requirement,
/// including alternatives. No macro takes an undeclared parameter or a suffix on its name.
#[test]
fn req_dsl_014_every_macro_alone_with_a_stranger_and_with_text() {
    let mut alone = 0;
    for m in ALL_KEYWORDS.iter() {
        // CR 702.34a. A printed cost and the granted mana-cost price are mutually
        // exclusive. Neither parameter alone is mandatory, but omitting both is invalid.
        // CR 702.45a. A number or the expression that says what X is, never neither.
        if ["FLASHBACK", "BUSHIDO"].contains(&m.id) || m.params.iter().any(|p| p.required) {
            refused(m.id, m.id, &Value::Null);
            refused(m.id, m.id, &json!({}));
        } else {
            alone += 1;
            assert_eq!(check(m.id, Value::Null), Ok(()), "{}", m.id);
            assert_eq!(check(m.id, json!({})), Ok(()), "{}", m.id);
        }
        refused(m.id, m.id, &json!({"stranger": 1}));
        for text in ["1", "FROM_RED", "_"] {
            refused(m.id, &format!("{}_{text}", m.id), &Value::Null);
        }
    }
    assert!(alone > 50, "{alone}");
}

/// REQ-DSL-014: the longest keyword at a word boundary counts, and a registered name is never
/// read as another one with text.
#[test]
fn req_dsl_014_text_after_a_keyword_starts_at_a_word_boundary() {
    refused("FIRST_STRIKE", "FIRST_STRIKE_2", &Value::Null);
    for name in ["FLASHES", "WARDEN", "WARDEN_WARD", "FIRST", "STRIKE_1"] {
        assert_eq!(check(name, Value::Null), Ok(()), "{name}");
    }
    assert_eq!(check("LIVING_WEAPON", Value::Null), Ok(()));
}

/// REQ-ING-008: a name that no macro has stays accepted, also the keywords that the host reads
/// without a macro. What is malformed is left to the DSL.
#[test]
fn req_ing_008_other_names_are_accepted() {
    let host = [
        "X",
        "NO_SUCH_KEYWORD",
        "HOST",
        "ANTE_ONLY",
        "DOUBLE_AGENDA",
        "DUNGEON_LAYOUT",
        "BEGIN_ON_BATTLEFIELD",
        "REVEAL_FROM_OPENING_HAND",
    ];
    for name in DEFERRED_KEYWORDS.iter().map(|d| d.id).chain(host) {
        assert_eq!(check(name, Value::Null), Ok(()), "{name}");
        assert_eq!(check(name, json!({"n": 1})), Ok(()), "{name}");
    }
    for name in ["", "1ST", "ward_2", "WARD\u{2014}PAY_2", "WARD_\u{c9}", "_"] {
        assert_eq!(check(name, Value::Null), Ok(()), "{name:?}");
    }
}

/// REQ-ING-007, REQ-ING-008, CR 116.2, 702.5a: every form of a parameter that the host reads stays
/// accepted, although the macro has another one. A cost that can't be read is refused in each form.
#[test]
fn req_ing_007_forms_that_the_host_reads_stay_accepted() {
    let with = |id: &str, cost: Value| match id {
        "SUSPEND" => json!({"n": 2, "cost": cost}),
        _ => json!({"cost": cost}),
    };
    let node = json!({"cost": "PAY_MANA", "mana": "{2}"});
    let bad = json!({"cost": "NO_SUCH_COST"});
    for id in ["MORPH", "DISGUISE", "SUSPEND", "PLOT", "FORETELL"] {
        for cost in [
            json!("{2}"),
            node.clone(),
            json!([node]),
            json!([node, node]),
        ] {
            assert_eq!(check(id, with(id, cost.clone())), Ok(()), "{id} {cost}");
        }
        for cost in [
            json!("two"),
            json!(2),
            json!([]),
            bad.clone(),
            json!([node, bad]),
        ] {
            refused(id, id, &with(id, cost));
        }
    }
    refused("SUSPEND", "SUSPEND", &json!({"n": 0, "cost": "{2}"}));
    refused("SUSPEND", "SUSPEND", &json!({"cost": "{2}"}));
    refused(
        "MORPH",
        "MORPH",
        &json!({"cost": "{2}", "megamorph": "yes"}),
    );
    assert_eq!(check("EQUIP", json!({"cost": "{2}"})), Ok(()));
    refused("EQUIP", "EQUIP", &json!({"cost": node}));
    for params in [
        json!({"what": "CREATURE"}),
        json!({"object": {"player": true}}),
        json!({"object": {"pred": "IS_CREATURE"}}),
    ] {
        assert_eq!(check("ENCHANT", params.clone()), Ok(()), "{params}");
    }
    refused("ENCHANT", "ENCHANT", &json!({"what": "LAND"}));
    refused(
        "ENCHANT",
        "ENCHANT",
        &json!({"what": "CREATURE", "object": {"pred": "IS_CREATURE"}}),
    );
}

/// Every keyword with short forms, the parameters it has besides the short one, and each short
/// form that is accepted with the long form that its macro takes.
fn short_forms() -> Vec<(&'static str, Value, Value, Value)> {
    let node = json!({"cost": "PAY_MANA", "mana": "{1}{X}"});
    let life = json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 2}});
    let text = json!("{1}{X}");
    let both = json!({"cost": "COMPOSITE", "costs": [node, life]});
    let cost = |v: &Value| json!({ "cost": v });
    let list = |v: &Value| json!({ "cost": [v] });
    let creature = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    let restriction = json!({"pred": "IS_CREATURE"});
    let mut out = vec![(
        "ENCHANT",
        json!({}),
        json!({"what": "CREATURE"}),
        json!({"object": creature}),
    )];
    for (id, others) in [
        ("WARD", json!({})),
        ("EQUIP", json!({})),
        (
            "EQUIP",
            json!({"luminary": true, "restriction": restriction}),
        ),
        ("PLOT", json!({})),
        ("FORETELL", json!({})),
        ("DISGUISE", json!({})),
    ] {
        out.push((id, others, cost(&text), list(&node)));
    }
    for id in ["PLOT", "FORETELL"] {
        out.push((id, json!({}), cost(&node), list(&node)));
    }
    for (id, others) in [
        ("MORPH", json!({})),
        ("MORPH", json!({"megamorph": true})),
        ("SUSPEND", json!({"n": 2})),
    ] {
        out.push((id, others.clone(), cost(&text), cost(&node)));
        out.push((id, others.clone(), list(&node), cost(&node)));
        out.push((id, others, json!({"cost": [node, life]}), cost(&both)));
    }
    out
}

/// A keyword of a card with a condition, so that what surrounds the parameters is seen to stay.
fn instance(id: &str, others: &Value, params: &Value) -> KeywordInstanceAST {
    let mut all = others.clone();
    let all_params = all.as_object_mut().expect("parameters");
    all_params.extend(params.as_object().expect("parameters").clone());
    let mut k = kw(CARD, id, all);
    k.base.condition = serde_json::from_value(json!({"pred": "IS_CREATURE"})).ok();
    assert!(k.base.condition.is_some());
    k
}

/// REQ-DSL-014, REQ-ING-010a, CR 702.5a, 702.6a, 702.21a, 702.37a, 702.62a, 702.143a, 702.168a,
/// 702.170a: every short form expands like the long form, alone and among others. The macro itself
/// doesn't take it, so a place that hands it the instance as written would leave the keyword out.
#[test]
fn req_dsl_014_every_short_form_expands_like_the_long_one() {
    let registry = KeywordRegistry::with_all();
    let mut ids = BTreeSet::new();
    for (id, others, short, long) in short_forms() {
        let what = format!("{id} {short}");
        ids.insert(id);
        let (short, long) = (instance(id, &others, &short), instance(id, &others, &long));
        assert!(registry.expand(&short).is_err(), "{what}");
        let expected = registry.expand(&long).expect(&what);
        assert!(!expected.abilities.is_empty(), "{what}");
        assert_eq!(
            ALL_KEYWORDS.expand(&short).as_ref(),
            Ok(&expected),
            "{what}"
        );
        assert_eq!(ALL_KEYWORDS.expand(&long).as_ref(), Ok(&expected), "{what}");
        let twice = registry.expand_all(&[long.clone(), long.clone()]);
        assert_eq!(
            ALL_KEYWORDS.expand_all(&[short.clone(), long.clone()]),
            twice,
            "{what}"
        );
        assert_eq!(check_instance(&short), Ok(()), "{what}");
        // The long form is what is written out, and it is never copied.
        assert_eq!(*normalized(&short), long, "{what}");
        assert!(matches!(normalized(&short), Cow::Owned(_)), "{what}");
        assert!(matches!(normalized(&long), Cow::Borrowed(_)), "{what}");
    }
    let all = [
        "DISGUISE", "ENCHANT", "EQUIP", "FORETELL", "MORPH", "PLOT", "SUSPEND", "WARD",
    ];
    assert!(ids.iter().eq(all.iter()), "{ids:?}");
}

/// REQ-DSL-014: two forms of the same parameters are the same parameters, so the second instance of
/// a keyword whose instances are redundant adds nothing. No built-in macro with a short form is
/// one, hence a registry of its own.
#[test]
fn req_dsl_014_forms_are_equal_before_redundancy_is_judged() {
    let mut plot = *ALL_KEYWORDS.get("PLOT").expect("plot");
    plot.multiplicity = Multiplicity::Redundant;
    let mut registry = KeywordRegistry::new();
    registry.register(plot).expect("registered");
    let node = json!({"cost": "PAY_MANA", "mana": "{1}"});
    let long = kw(CARD, "PLOT", json!({"cost": [node]}));
    let one = registry.expand(&long);
    let engine = EngineKeywords(registry);
    for short in [json!("{1}"), node] {
        let short = kw(CARD, "PLOT", json!({ "cost": short }));
        for two in [[short.clone(), long.clone()], [long.clone(), short]] {
            assert_eq!(engine.expand_all(&two), one);
        }
    }
}

/// REQ-ING-008, REQ-ING-010a: nothing but a short form is written out, nor copied. What is refused
/// stays refused.
#[test]
fn req_ing_008_nothing_else_is_written_out() {
    let node = json!({"cost": "PAY_MANA", "mana": "{1}"});
    let same = |id: &str, params: &Value| {
        let k = kw(CARD, id, params.clone());
        assert!(matches!(normalized(&k), Cow::Borrowed(_)), "{id} {params}");
    };
    for (id, params) in [
        ("FLYING", Value::Null),
        ("PLOT", Value::Null),
        ("KICKER", json!({"cost": "{1}"})),
        ("CYCLING", json!({"cost": node})),
        ("DISGUISE", json!({"cost": node})),
        (
            "NO_SUCH_KEYWORD",
            json!({"cost": "{1}", "what": "CREATURE"}),
        ),
    ] {
        same(id, &params);
    }
    for id in ["WARD", "EQUIP"] {
        same(id, &json!({"cost": node}));
        refused(id, id, &json!({"cost": node}));
    }
    for params in [
        json!({"what": "LAND"}),
        json!({"what": 1}),
        json!({"what": "CREATURE", "object": {"pred": "IS_CREATURE"}}),
        json!({}),
    ] {
        same("ENCHANT", &params);
        refused("ENCHANT", "ENCHANT", &params);
    }
    refused("ENCHANT", "ENCHANT", &json!({"what": "CREATURE", "x": 1}));
    let single = ["MORPH", "SUSPEND"];
    for id in single {
        same(id, &json!({"cost": []}));
    }
    let lists = ["WARD", "EQUIP", "DISGUISE", "PLOT", "FORETELL"];
    for id in single.into_iter().chain(lists) {
        for cost in [
            json!(""),
            json!("two"),
            json!("{2"),
            json!(2),
            Value::Null,
            json!([]),
            json!({}),
            json!(["{2}"]),
            json!([[node]]),
            json!([node, {"cost": "NO_SUCH_COST"}]),
        ] {
            refused(id, id, &json!({"n": 2, "cost": cost}));
            if id != "SUSPEND" {
                refused(id, id, &json!({ "cost": cost }));
            }
        }
    }
}

/// REQ-ING-008: card definitions are untrusted. Huge and deeply nested parameters are read in
/// one pass (a list of costs was once copied for each of its members), and random ones never panic.
#[test]
fn req_ing_008_hostile_parameters() {
    let node = json!({"cost": "PAY_MANA", "mana": "{1}"});
    let costs = json!(vec![node; 60_000]);
    let text = "{1}".repeat(60_000);
    // Far beyond `MAX_DEPTH`. Built and moved without `json!` or a clone in the test, both of
    // which recurse over every level and would overflow the test thread's stack.
    let deep = || (0..5_000).fold(json!("{1}"), |v, _| Value::Array(vec![v]));
    for id in [
        "MORPH", "SUSPEND", "PLOT", "DISGUISE", "FORETELL", "EQUIP", "WARD",
    ] {
        let with = |cost: Value| {
            let mut params = Map::from_iter([("cost".to_owned(), cost)]);
            if id == "SUSPEND" {
                params.insert("n".to_owned(), json!(2));
            }
            Value::Object(params)
        };
        assert_eq!(check(id, with(costs.clone())), Ok(()), "{id}");
        let _ = check(id, with(json!(text)));
        let why = check(id, with(deep())).expect_err(id);
        assert!(why.contains(id), "{id}: {why}");
        assert!(why.contains("parameter"), "{id}: {why}");
    }
    // A linear congruential generator, so that every run is the same.
    let mut seed = 450_u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % n
    };
    let atoms = [
        json!("{1}"),
        json!("CREATURE"),
        json!("\u{0}\u{fffe}{"),
        json!(-1),
        json!({}),
        json!([]),
        Value::Null,
        json!(true),
        json!({"cost": "COMPOSITE", "costs": []}),
    ];
    let ids = [
        "MORPH", "SUSPEND", "PLOT", "DISGUISE", "FORETELL", "EQUIP", "WARD", "ENCHANT",
    ];
    for _ in 0..20_000 {
        let mut value = atoms[next(atoms.len())].clone();
        for _ in 0..next(4) {
            let other = atoms[next(atoms.len())].clone();
            value = match next(3) {
                0 => json!([value, other]),
                1 => json!([value]),
                _ => json!({"cost": value, "mana": other, "costs": [other]}),
            };
        }
        let name = ["cost", "what", "object", "n"][next(4)];
        let id = ids[next(ids.len())];
        let k = kw(
            CARD,
            id,
            json!({name: value, "cost": atoms[next(atoms.len())]}),
        );
        let once = normalized(&k).into_owned();
        assert!(matches!(normalized(&once), Cow::Borrowed(_)), "{k:?}");
        assert_eq!(check_instance(&k).is_ok(), ALL_KEYWORDS.expand(&k).is_ok());
    }
}

/// REQ-ING-008, R12: cloning a parameter recurses, so an instance with a parameter nested deeper
/// than a definition may have it is not written out. Every parameter counts, and every level of
/// arrays and objects.
#[test]
fn req_ing_008_too_deep_parameters_are_not_written_out() {
    let arrays = |levels: usize| (0..levels).fold(json!("{1}"), |v, _| Value::Array(vec![v]));
    let objects = |levels: usize| {
        (0..levels).fold(json!("{1}"), |v, _| {
            Value::Object(Map::from_iter([("k".to_owned(), v)]))
        })
    };
    let written_out = |params: Vec<(&str, Value)>| {
        let params = params.into_iter().map(|(name, v)| (name.to_owned(), v));
        let k = kw(CARD, "MORPH", Value::Object(params.collect()));
        matches!(normalized(&k), Cow::Owned(_))
    };
    // A list of one cost is written out as that cost.
    assert!(written_out(vec![("cost", arrays(MAX_DEPTH))]));
    assert!(!written_out(vec![("cost", arrays(MAX_DEPTH + 1))]));
    for nested in [&arrays as &dyn Fn(usize) -> Value, &objects] {
        // A mana string is written out, unless another parameter is too deep.
        let beside = |levels| vec![("cost", json!("{1}")), ("extra", nested(levels))];
        assert!(written_out(beside(MAX_DEPTH)));
        assert!(!written_out(beside(MAX_DEPTH + 1)));
    }
}
