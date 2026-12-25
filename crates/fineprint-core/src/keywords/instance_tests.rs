// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which keyword instances can work (REQ-ING-007, REQ-ING-008, REQ-DSL-014, CR 702). Synthetic
//! instances only.

use serde_json::{Value, json};

use super::test_support::kw;
use super::{ALL_KEYWORDS, DEFERRED_KEYWORDS, KeywordRegistry, check_instance, normalized};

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

/// REQ-DSL-014, REQ-ING-008, CR 702: a macro without required parameters can stand alone, every
/// other one can't. No macro takes a parameter it doesn't declare, and none reads its name on.
#[test]
fn req_dsl_014_every_macro_alone_with_a_stranger_and_with_text() {
    let mut alone = 0;
    for m in ALL_KEYWORDS.iter() {
        if m.params.iter().any(|p| p.required) {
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

/// REQ-ING-010a: the short forms that a printed keyword can have expand like the long ones, and
/// nothing else changes.
#[test]
fn req_ing_010a_short_forms_are_written_out() {
    let registry = KeywordRegistry::with_all();
    let creature = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    let mana = json!([{"cost": "PAY_MANA", "mana": "{1}"}]);
    for (id, short, long) in [
        (
            "ENCHANT",
            json!({"what": "CREATURE"}),
            json!({"object": creature}),
        ),
        ("PLOT", json!({"cost": "{1}"}), json!({"cost": mana})),
        ("FORETELL", json!({"cost": "{1}"}), json!({"cost": mana})),
        ("EQUIP", json!({"cost": "{1}"}), json!({"cost": mana})),
    ] {
        let (short, long) = (kw(CARD, id, short), kw(CARD, id, long));
        assert!(registry.expand(&short).is_err(), "{id}");
        assert_eq!(*normalized(&short), long, "{id}");
        assert_eq!(*normalized(&long), long, "{id}");
        assert!(registry.expand(&long).is_ok(), "{id}");
    }
    for (id, params) in [
        ("MORPH", json!({"cost": "{1}"})),
        ("FLYING", Value::Null),
        ("ENCHANT", json!({"what": "LAND"})),
    ] {
        let k = kw(CARD, id, params);
        assert_eq!(*normalized(&k), k, "{id}");
    }
}
