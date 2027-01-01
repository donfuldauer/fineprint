// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests of the payment-method keyword family (REQ-DSL-014, REQ-CAST-001, REQ-DOC-001;
//! SRS 14.7, 7.1 step 8): the ASSIST, CONVOKE, DELVE and IMPROVISE macros (registration,
//! metadata, expansion shape, multiplicity), the pure payment helpers (`apply_method`,
//! `apply_assist`, `method_offer`, `methods_of`, `waterbend_portion`), mixed payments with
//! several methods, the waterbend limit and the invariant that no method changes the locked
//! total cost (CR 601.2f, 702.51b, 702.126b, 702.66b).
//!
//! Black-box: written from the #73 FP-071 Independent Tester brief only (its pinned contract).
//! CR text: CR-2026-11-06 as quoted in that brief. Synthetic costs and object ids only (R5).
//!
//! No `.pzl` scenario: the reference scenario host refuses every priority action
//! (`take_action` is unsupported), so no cast can be driven by the scenario format today.
//! Property tests are seeded deterministic loops (the crate has no proptest dev-dependency;
//! DECISIONS "#73 FP-071 — Independent Tester: payment-method spec-test readings").

#[path = "spec_keywords_payment_family_support.rs"]
mod pay;

use std::collections::BTreeSet;

use fineprint_base::ids::ObjectId;
use fineprint_core::casting::{CostBasis, ManaComponent, ManaPart};
use fineprint_core::keywords::{
    Expansion, KeywordError, KeywordFacts, KeywordRegistry, MethodUse, Multiplicity, PAYMENT_IDS,
    PaymentMethod, PaymentMethodError, Pays, apply_assist, apply_method, method_offer, methods_of,
    register_payment, waterbend_portion,
};
use fineprint_core::mana::PaymentMethodOffer;
use fineprint_dsl::ability::{AbilityAST, CostAST, RuleKind, StaticEffect};
use fineprint_dsl::mana::{Color, ManaCostDSL};
use pay::*;
use serde_json::{Value, json};

/// Every `PaymentMethod`, in declaration order.
const ALL_METHODS: [PaymentMethod; 5] = [
    PaymentMethod::Assist,
    PaymentMethod::Convoke,
    PaymentMethod::Delve,
    PaymentMethod::Improvise,
    PaymentMethod::Waterbend,
];

/// The methods that pay through `apply_method` (every method but assist).
const USE_METHODS: [PaymentMethod; 4] = [
    PaymentMethod::Convoke,
    PaymentMethod::Delve,
    PaymentMethod::Improvise,
    PaymentMethod::Waterbend,
];

const G: Color = Color::Green;
const W: Color = Color::White;
const U: Color = Color::Blue;

// =============================================================================================
// Registration and metadata (semantics items 1 and 4)
// =============================================================================================

/// REQ-DSL-014: `PAYMENT_IDS` is exactly the four ids, ascending; `with_payment()` is
/// `with_costs()` plus those four ids, ascending; `with_costs()` is unchanged (no payment id).
#[test]
fn req_dsl_014_payment_ids_and_with_payment_registry() {
    assert_eq!(PAYMENT_IDS.to_vec(), PAYMENT.to_vec());
    let costs = KeywordRegistry::with_costs();
    for id in PAYMENT {
        assert!(costs.get(id).is_none(), "with_costs() must not hold {id}");
    }
    let mut want: Vec<&str> = costs.ids();
    want.extend(PAYMENT);
    want.sort_unstable();
    let got = KeywordRegistry::with_payment().ids();
    assert_eq!(got, want);
    let mut sorted = got.clone();
    sorted.sort_unstable();
    assert_eq!(got, sorted, "ids() ascending");
    let mut fresh = KeywordRegistry::new();
    register_payment(&mut fresh).expect("register_payment on an empty registry");
    assert_eq!(fresh.ids(), PAYMENT.to_vec());
}

/// REQ-DSL-014: `register_payment` on a registry that already holds one of the ids is
/// `DuplicateMacro`.
#[test]
fn req_dsl_014_register_payment_duplicate_is_refused() {
    for id in PAYMENT {
        let full = KeywordRegistry::with_payment();
        let m = *full.get(id).expect("registered");
        let mut r = KeywordRegistry::new();
        r.register(m).expect("first registration");
        assert_eq!(
            register_payment(&mut r),
            Err(KeywordError::DuplicateMacro(id.to_owned())),
            "{id}"
        );
    }
    let mut twice = KeywordRegistry::with_payment();
    assert!(matches!(
        register_payment(&mut twice),
        Err(KeywordError::DuplicateMacro(_))
    ));
}

/// REQ-DSL-014 (CR 702.51, 702.126, 702.66, 702.132): name, cr_ref, cr_rules, no params and
/// the multiplicity of each macro (redundant per 702.51d, 702.126c, 702.66c; assist has no
/// multiple-instance sub-rule).
#[test]
fn req_dsl_014_cr_702_51d_702_126c_702_66c_702_132a_metadata() {
    let r = reg();
    for m in &METAS {
        let got = r.get(m.id).unwrap_or_else(|| panic!("{} registered", m.id));
        assert_eq!(got.id, m.id);
        assert_eq!(got.name, m.name, "{}", m.id);
        assert_eq!(got.cr_ref, m.cr_ref, "{}", m.id);
        assert_eq!(got.cr_rules.to_vec(), m.cr_rules.to_vec(), "{}", m.id);
        assert!(got.params.is_empty(), "{}: no params", m.id);
        let want = if m.redundant {
            Multiplicity::Redundant
        } else {
            Multiplicity::Independent
        };
        assert_eq!(got.multiplicity, want, "{}", m.id);
    }
}

/// REQ-DSL-014 (CR 701.67a): waterbend is a keyword action, not a macro: `get` is None and
/// expanding it is `UnknownKeyword`.
#[test]
fn req_dsl_014_cr_701_67a_waterbend_has_no_macro() {
    let r = reg();
    assert!(r.get("WATERBEND").is_none());
    assert_eq!(
        r.expand(&inst("p1", "WATERBEND", None)),
        Err(KeywordError::UnknownKeyword("WATERBEND".to_owned()))
    );
}

/// REQ-DSL-014: any parameter on any of the four macros is `UnknownParam`.
#[test]
fn req_dsl_014_any_param_is_unknown_param() {
    let r = reg();
    for id in PAYMENT {
        for (name, v) in [
            ("n", json!(1)),
            ("cost", json!([{"cost": "PAY_MANA", "mana": "{1}"}])),
            ("method", json!("convoke")),
            ("x", json!(null)),
        ] {
            let mut p = serde_json::Map::new();
            p.insert(name.to_owned(), v);
            assert_eq!(
                r.expand(&inst("p1", id, Some(Value::Object(p)))),
                Err(KeywordError::UnknownParam {
                    keyword: id.to_owned(),
                    param: name.to_owned(),
                }),
                "{id} with {name}"
            );
        }
    }
}

// =============================================================================================
// Expansion shape (semantics item 2)
// =============================================================================================

/// REQ-DSL-014 (CR 702.51a-b, 702.126a-b, 702.66a-b, 702.132a): each macro expands to exactly
/// one STATIC ability `<id>.k0` with one PAYMENT_METHOD RULE, no `cost` member, the exact params
/// of the brief, and no facts.
#[test]
fn req_dsl_014_cr_702_51b_702_126b_702_66b_702_132a_expansion_shape() {
    for m in &METAS {
        let e = expand(m.id);
        assert_eq!(e.facts, KeywordFacts::default(), "{}: no facts", m.id);
        assert_eq!(e.abilities.len(), 1, "{}: one ability", m.id);
        let AbilityAST::Static(s) = &e.abilities[0] else {
            panic!("{}: a STATIC ability, got {:?}", m.id, e.abilities[0]);
        };
        assert_eq!(s.base.ability_id, "p1.k0", "{}", m.id);
        assert_eq!(s.effects.len(), 1, "{}: one effect", m.id);
        let StaticEffect::Rule(rule) = &s.effects[0] else {
            panic!("{}: a RULE effect", m.id);
        };
        assert_eq!(rule.kind, RuleKind::PaymentMethod, "{}", m.id);
        assert_eq!(rule.cost, None, "{}: no cost member", m.id);
        let got: Value = serde_json::to_value(&rule.params).expect("params serialize");
        let want = json!({
            "keyword": m.id,
            "objects": {"ref": "SELF"},
            "method": m.label,
            "changesTotalCost": false,
            "timing": "AFTER_TOTAL_COST_LOCKED",
            "action": m.action,
            "objectKind": m.object_kind,
            "pays": m.pays,
        });
        assert_eq!(got, want, "{}: params", m.id);
        assert_eq!(rule.params.len(), 8, "{}: exactly eight params", m.id);
    }
}

/// REQ-DSL-014: the generated ability id follows the instance ability id.
#[test]
fn req_dsl_014_generated_ability_id_follows_the_instance() {
    for id in PAYMENT {
        let e = reg().expand(&inst("zz9", id, None)).expect("expands");
        let ids: Vec<String> = e
            .abilities
            .iter()
            .map(|a| match a {
                AbilityAST::Static(s) => s.base.ability_id.clone(),
                other => panic!("{id}: not STATIC: {other:?}"),
            })
            .collect();
        assert_eq!(ids, vec!["zz9.k0".to_owned()], "{id}");
    }
}

/// True for the rule kinds that change the total cost or the cost basis.
fn is_cost_kind(k: RuleKind) -> bool {
    let s = k.as_str();
    s.starts_with("COST_") || s == "ALT_COST_GRANT" || s == "ADDITIONAL_COST_REQUIRE"
}

/// REQ-DSL-014 (CR 702.51b, 702.126b, 702.66b: not an additional or alternative cost): no
/// expansion has a COST_*, ALT_COST_GRANT or ADDITIONAL_COST_REQUIRE rule, nor any RULE other
/// than PAYMENT_METHOD.
#[test]
fn req_dsl_014_cr_702_51b_702_126b_702_66b_no_cost_node_generated() {
    for id in PAYMENT {
        let e = expand(id);
        let rs = rules(&e);
        assert_eq!(rs.len(), 1, "{id}");
        for r in &rs {
            assert!(!is_cost_kind(r.kind), "{id}: {:?}", r.kind);
            assert_eq!(r.kind, RuleKind::PaymentMethod, "{id}");
        }
        assert!(e.triggered().is_empty(), "{id}");
        assert!(e.activated().is_empty(), "{id}");
        assert!(e.replacements().is_empty(), "{id}");
    }
}

/// REQ-DSL-014: every expansion round-trips the DSL JSON encoding.
#[test]
fn req_dsl_014_expansions_round_trip_json() {
    for id in PAYMENT {
        assert_round_trips(&expand(id), id);
    }
    let all: Vec<_> = PAYMENT
        .iter()
        .enumerate()
        .map(|(i, id)| inst(&format!("p{i}"), id, None))
        .collect();
    let e = reg().expand_all(&all).expect("expand_all");
    assert_round_trips(&e, "all four");
}

// =============================================================================================
// Multiplicity (semantics item 3)
// =============================================================================================

/// REQ-DSL-014; CR 702.51d, 702.126c, 702.66c: two instances of convoke, improvise or delve with
/// equal params give one ability; CR 702.132a has no redundancy rule: two assist give two.
#[test]
fn req_dsl_014_cr_702_51d_702_126c_702_66c_redundant_assist_independent() {
    let r = reg();
    for id in ["CONVOKE", "IMPROVISE", "DELVE"] {
        let two = [inst("p1", id, None), inst("p2", id, None)];
        let e = r.expand_all(&two).expect("expand_all");
        assert_eq!(e.abilities.len(), 1, "{id}: redundant");
        assert_eq!(rules(&e).len(), 1, "{id}");
        let three = [
            inst("p1", id, None),
            inst("p2", id, None),
            inst("p3", id, None),
        ];
        assert_eq!(r.expand_all(&three).expect("expand_all").abilities.len(), 1);
        assert_eq!(
            methods_of(&e),
            vec![PaymentMethod::from_keyword_id(id).expect("a method")]
        );
    }
    let two = [inst("p1", "ASSIST", None), inst("p2", "ASSIST", None)];
    let e = r.expand_all(&two).expect("expand_all");
    assert_eq!(e.abilities.len(), 2, "assist: independent");
    let ids: BTreeSet<String> = e
        .abilities
        .iter()
        .map(|a| match a {
            AbilityAST::Static(s) => s.base.ability_id.clone(),
            other => panic!("not STATIC: {other:?}"),
        })
        .collect();
    let want: BTreeSet<String> = ["p1.k0".to_owned(), "p2.k0".to_owned()].into();
    assert_eq!(ids, want);
    assert_eq!(methods_of(&e), vec![PaymentMethod::Assist], "deduplicated");
}

// =============================================================================================
// PaymentMethod, method_offer, methods_of (semantics item 8)
// =============================================================================================

/// REQ-DSL-014: keyword ids, labels and the inverse lookup of every method.
#[test]
fn req_dsl_014_payment_method_ids_and_labels() {
    let table = [
        (PaymentMethod::Assist, "ASSIST", "assist"),
        (PaymentMethod::Convoke, "CONVOKE", "convoke"),
        (PaymentMethod::Delve, "DELVE", "delve"),
        (PaymentMethod::Improvise, "IMPROVISE", "improvise"),
        (PaymentMethod::Waterbend, "WATERBEND", "waterbend"),
    ];
    for (m, id, label) in table {
        assert_eq!(m.keyword_id(), id);
        assert_eq!(m.label(), label);
        assert_eq!(PaymentMethod::from_keyword_id(id), Some(m));
    }
    for junk in [
        "",
        "convoke",
        "FLYING",
        "KICKER",
        "CONVOKE ",
        "PAYMENT_METHOD",
    ] {
        assert_eq!(PaymentMethod::from_keyword_id(junk), None, "{junk:?}");
    }
    let mut sorted = ALL_METHODS.to_vec();
    sorted.sort();
    assert_eq!(
        sorted,
        ALL_METHODS.to_vec(),
        "declaration order is Ord order"
    );
}

/// REQ-DSL-014 (SRS 7.1 step 8): `method_offer` labels the method and lists the eligible
/// objects ascending and deduplicated.
#[test]
fn req_dsl_014_method_offer_label_and_sorted_eligible() {
    for m in ALL_METHODS {
        let o = method_offer(m, &[oid(9), oid(2), oid(9), oid(5), oid(2)]);
        assert_eq!(
            o,
            PaymentMethodOffer {
                label: m.label().to_owned(),
                eligible: vec![oid(2), oid(5), oid(9)],
            }
        );
        let empty = method_offer(m, &[]);
        assert_eq!(empty.label, m.label());
        assert!(empty.eligible.is_empty());
    }
}

/// REQ-DSL-014: `methods_of` reads the PAYMENT_METHOD rules of an expansion, ascending and
/// deduplicated; a non-payment expansion has none.
#[test]
fn req_dsl_014_methods_of_reads_payment_rules() {
    let r = reg();
    // Reverse order input, with a repeat.
    let ks = [
        inst("p1", "IMPROVISE", None),
        inst("p2", "DELVE", None),
        inst("p3", "CONVOKE", None),
        inst("p4", "ASSIST", None),
        inst("p5", "ASSIST", None),
    ];
    let e = r.expand_all(&ks).expect("expand_all");
    assert_eq!(
        methods_of(&e),
        vec![
            PaymentMethod::Assist,
            PaymentMethod::Convoke,
            PaymentMethod::Delve,
            PaymentMethod::Improvise,
        ]
    );
    for id in PAYMENT {
        assert_eq!(
            methods_of(&expand(id)),
            vec![PaymentMethod::from_keyword_id(id).expect("method")]
        );
    }
    assert!(methods_of(&Expansion::default()).is_empty());
    let flying = r.expand(&inst("p1", "FLYING", None)).expect("FLYING");
    assert!(methods_of(&flying).is_empty());
    let mixed = r
        .expand_all(&[inst("p1", "FLYING", None), inst("p2", "DELVE", None)])
        .expect("expand_all");
    assert_eq!(methods_of(&mixed), vec![PaymentMethod::Delve]);
}

// =============================================================================================
// apply_method: convoke (semantics item 5)
// =============================================================================================

/// REQ-DSL-014; CR 702.51a: on a {2}{G}{G} remaining, two green creatures pay {G}{G}.
#[test]
fn req_dsl_014_cr_702_51a_convoke_green_creatures_pay_green() {
    let rem = mana("{2}{G}{G}");
    let got = apply_method(
        PaymentMethod::Convoke,
        &[c(1, &[G], G), c(2, &[G, W], G)],
        &rem,
    )
    .expect("convoke pays green");
    assert_eq!(got, mana("{2}"));
}

/// REQ-DSL-014; CR 702.51a: two non-green creatures pay the {2} generic.
#[test]
fn req_dsl_014_cr_702_51a_convoke_non_green_creatures_pay_generic() {
    let rem = mana("{2}{G}{G}");
    let got = apply_method(PaymentMethod::Convoke, &[g_col(1, &[W]), g(2)], &rem)
        .expect("convoke pays generic");
    assert_eq!(got, mana("{G}{G}"));
    // Four creatures pay it all.
    let all = apply_method(
        PaymentMethod::Convoke,
        &[g_col(1, &[W]), c(2, &[G], G), g(3), c(4, &[G], G)],
        &rem,
    )
    .expect("convoke pays all");
    assert_eq!(all, ManaComponent::default());
}

/// REQ-DSL-014; CR 702.51a: a creature paying a color it lacks is `ColorNotHeld`.
#[test]
fn req_dsl_014_cr_702_51a_convoke_color_not_held_is_refused() {
    let rem = mana("{2}{G}{G}");
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[c(7, &[W, U], G)], &rem),
        Err(PaymentMethodError::ColorNotHeld {
            object: oid(7),
            color: G
        })
    );
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[c(8, &[], G)], &rem),
        Err(PaymentMethodError::ColorNotHeld {
            object: oid(8),
            color: G
        }),
        "a colorless creature pays no colored mana"
    );
    // A valid use first, then the refused one: the call fails as a whole.
    assert_eq!(
        apply_method(
            PaymentMethod::Convoke,
            &[c(1, &[G], G), c(3, &[W], G)],
            &rem
        ),
        Err(PaymentMethodError::ColorNotHeld {
            object: oid(3),
            color: G
        })
    );
}

/// REQ-DSL-014; CR 702.51a, 702.51c: a creature tapped once cannot convoke twice
/// (`DuplicateObject`).
#[test]
fn req_dsl_014_cr_702_51a_convoke_same_creature_twice_is_refused() {
    let rem = mana("{2}{G}{G}");
    assert_eq!(
        apply_method(
            PaymentMethod::Convoke,
            &[c(4, &[G], G), c(4, &[G], G)],
            &rem
        ),
        Err(PaymentMethodError::DuplicateObject(oid(4)))
    );
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[g(4), c(5, &[G], G), g(4)], &rem),
        Err(PaymentMethodError::DuplicateObject(oid(4)))
    );
}

/// REQ-DSL-014; CR 702.51a: a summoning-sick creature is accepted: the helper sees only an
/// object id and its colors (convoke is not a {T} cost; the helper has no summoning-sickness
/// concept). Object 11 stands for a creature that came under control this turn.
#[test]
fn req_dsl_014_cr_702_51a_convoke_summoning_sick_creature_accepted() {
    let rem = mana("{1}{G}");
    let sick = 11;
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[c(sick, &[G], G)], &rem),
        Ok(mana("{1}"))
    );
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[g(sick)], &rem),
        Ok(mana("{G}"))
    );
}

/// REQ-DSL-014; CR 702.51a: paying a mana already 0 is `NothingToPay` (strict, never clamps):
/// a third green use on {G}{G}, and a generic use when no generic is left.
#[test]
fn req_dsl_014_cr_702_51a_convoke_nothing_to_pay() {
    let rem = mana("{2}{G}{G}");
    assert_eq!(
        apply_method(
            PaymentMethod::Convoke,
            &[c(1, &[G], G), c(2, &[G], G), c(3, &[G], G)],
            &rem
        ),
        Err(PaymentMethodError::NothingToPay { object: oid(3) })
    );
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[g(1), g(2), g(3)], &rem),
        Err(PaymentMethodError::NothingToPay { object: oid(3) }),
        "generic never spills into colored"
    );
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[c(1, &[W], W)], &rem),
        Err(PaymentMethodError::NothingToPay { object: oid(1) }),
        "no white in the cost"
    );
}

/// REQ-DSL-014; CR 601.2h: empty `uses` returns `remaining` unchanged for every method that
/// pays through `apply_method`.
#[test]
fn req_dsl_014_cr_601_2h_empty_uses_is_identity() {
    let rem = mana("{3}{W}{U}{C}{S}");
    for m in USE_METHODS {
        assert_eq!(apply_method(m, &[], &rem), Ok(rem), "{m:?}");
    }
    let zero = ManaComponent::default();
    for m in USE_METHODS {
        assert_eq!(apply_method(m, &[], &zero), Ok(zero), "{m:?}");
    }
}

/// REQ-DSL-014; CR 702.51a: colorless `{C}` and snow `{S}` are neither colored nor generic: no
/// method touches them.
#[test]
fn req_dsl_014_cr_702_51a_colorless_and_snow_untouched() {
    let rem = mana("{1}{C}{S}");
    for m in USE_METHODS {
        let got = apply_method(m, &[g(1)], &rem).expect("one generic");
        assert_eq!(got, mana("{C}{S}"), "{m:?}");
        assert_eq!(
            apply_method(m, &[g(1), g(2)], &rem),
            Err(PaymentMethodError::NothingToPay { object: oid(2) }),
            "{m:?}"
        );
    }
}

// =============================================================================================
// apply_method: improvise, delve, waterbend, assist (semantics item 5)
// =============================================================================================

/// REQ-DSL-014; CR 702.126a, 702.66a, 701.67a: improvise, delve and waterbend pay generic mana
/// only; a color use is `GenericOnly{method, object}` even when the object has that color.
#[test]
fn req_dsl_014_cr_702_126a_702_66a_generic_only() {
    let rem = mana("{3}{U}{U}");
    for m in [
        PaymentMethod::Improvise,
        PaymentMethod::Delve,
        PaymentMethod::Waterbend,
    ] {
        assert_eq!(
            apply_method(m, &[g(1), g_col(2, &[U]), g(3)], &rem),
            Ok(mana("{U}{U}")),
            "{m:?}"
        );
        assert_eq!(
            apply_method(m, &[c(5, &[U], U)], &rem),
            Err(PaymentMethodError::GenericOnly {
                method: m,
                object: oid(5)
            }),
            "{m:?}"
        );
        assert_eq!(
            apply_method(m, &[g(1), c(6, &[], U)], &rem),
            Err(PaymentMethodError::GenericOnly {
                method: m,
                object: oid(6)
            }),
            "{m:?}"
        );
        assert_eq!(
            apply_method(m, &[g(1), g(2), g(3), g(4)], &rem),
            Err(PaymentMethodError::NothingToPay { object: oid(4) }),
            "{m:?}"
        );
        assert_eq!(
            apply_method(m, &[g(1), g(1)], &rem),
            Err(PaymentMethodError::DuplicateObject(oid(1))),
            "{m:?}"
        );
    }
}

/// REQ-DSL-014; CR 702.132a: assist is not paid through objects: `apply_method(Assist, ..)` with
/// a use is `WrongMethod(Assist)`.
#[test]
fn req_dsl_014_cr_702_132a_apply_method_assist_is_wrong_method() {
    let rem = mana("{3}{G}");
    assert_eq!(
        apply_method(PaymentMethod::Assist, &[g(1)], &rem),
        Err(PaymentMethodError::WrongMethod(PaymentMethod::Assist))
    );
    assert_eq!(
        apply_method(PaymentMethod::Assist, &[g(1), g(2)], &rem),
        Err(PaymentMethodError::WrongMethod(PaymentMethod::Assist))
    );
}

/// REQ-DSL-014; CR 601.2h: the first failing use (in `uses` order) gives the error.
#[test]
fn req_dsl_014_cr_601_2h_error_follows_uses_order() {
    let rem = mana("{1}{G}");
    // Use 2 is generic-only, use 3 has nothing to pay: use 2 wins.
    assert_eq!(
        apply_method(PaymentMethod::Delve, &[g(1), c(2, &[G], G), g(3)], &rem),
        Err(PaymentMethodError::GenericOnly {
            method: PaymentMethod::Delve,
            object: oid(2)
        })
    );
    // Use 2 has nothing to pay, use 3 is generic-only: use 2 wins.
    assert_eq!(
        apply_method(PaymentMethod::Delve, &[g(1), g(2), c(3, &[G], G)], &rem),
        Err(PaymentMethodError::NothingToPay { object: oid(2) })
    );
    // Convoke: color not held (use 1) before a duplicate (use 3).
    assert_eq!(
        apply_method(PaymentMethod::Convoke, &[c(1, &[W], G), g(2), g(2)], &rem),
        Err(PaymentMethodError::ColorNotHeld {
            object: oid(1),
            color: G
        })
    );
}

/// The object a `PaymentMethodError` names, if any. An exhaustive match with no wildcard: it
/// stops compiling if the pinned (exhaustive, not `#[non_exhaustive]`) enum gains or loses a
/// variant.
fn error_object(e: &PaymentMethodError) -> Option<ObjectId> {
    match e {
        PaymentMethodError::DuplicateObject(o) => Some(*o),
        PaymentMethodError::GenericOnly { method: _, object }
        | PaymentMethodError::ColorNotHeld { object, color: _ }
        | PaymentMethodError::NothingToPay { object } => Some(*object),
        PaymentMethodError::WrongMethod(_) | PaymentMethodError::AssistTooMuch { .. } => None,
    }
}

/// REQ-DSL-014: the error enum is exactly the six pinned variants (exhaustive match).
#[test]
fn req_dsl_014_payment_method_error_variants() {
    let all = [
        PaymentMethodError::DuplicateObject(oid(1)),
        PaymentMethodError::GenericOnly {
            method: PaymentMethod::Delve,
            object: oid(2),
        },
        PaymentMethodError::ColorNotHeld {
            object: oid(3),
            color: G,
        },
        PaymentMethodError::NothingToPay { object: oid(4) },
        PaymentMethodError::WrongMethod(PaymentMethod::Assist),
        PaymentMethodError::AssistTooMuch {
            amount: 2,
            generic: 1,
        },
    ];
    let objs: Vec<Option<ObjectId>> = all.iter().map(error_object).collect();
    assert_eq!(
        objs,
        vec![
            Some(oid(1)),
            Some(oid(2)),
            Some(oid(3)),
            Some(oid(4)),
            None,
            None
        ]
    );
}

/// REQ-DSL-014; CR 702.132a: assist amounts 0, partial, exactly the generic, one more.
#[test]
fn req_dsl_014_cr_702_132a_assist_amounts() {
    let rem = mana("{4}{G}{G}");
    assert_eq!(apply_assist(0, &rem), Ok(rem));
    assert_eq!(apply_assist(1, &rem), Ok(mana("{3}{G}{G}")));
    assert_eq!(apply_assist(3, &rem), Ok(mana("{1}{G}{G}")));
    assert_eq!(apply_assist(4, &rem), Ok(mana("{G}{G}")));
    assert_eq!(
        apply_assist(5, &rem),
        Err(PaymentMethodError::AssistTooMuch {
            amount: 5,
            generic: 4
        })
    );
    assert_eq!(
        apply_assist(u64::MAX, &rem),
        Err(PaymentMethodError::AssistTooMuch {
            amount: u64::MAX,
            generic: 4
        })
    );
    let colored = mana("{G}");
    assert_eq!(apply_assist(0, &colored), Ok(colored));
    assert_eq!(
        apply_assist(1, &colored),
        Err(PaymentMethodError::AssistTooMuch {
            amount: 1,
            generic: 0
        }),
        "assist never pays colored mana"
    );
}

// =============================================================================================
// Mixed payments (acceptance criterion)
// =============================================================================================

/// One step of a mixed payment.
#[derive(Clone)]
enum Step {
    Method(PaymentMethod, Vec<MethodUse>),
    Assist(u64),
}

impl Step {
    fn count(&self) -> u64 {
        match self {
            Step::Method(_, u) => u.len() as u64,
            Step::Assist(n) => *n,
        }
    }

    fn apply(&self, rem: &ManaComponent) -> Result<ManaComponent, PaymentMethodError> {
        match self {
            Step::Method(m, u) => apply_method(*m, u, rem),
            Step::Assist(n) => apply_assist(*n, rem),
        }
    }
}

/// Every permutation of `items` (Heap's algorithm, deterministic order).
fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    fn heap<T: Clone>(k: usize, a: &mut Vec<T>, out: &mut Vec<Vec<T>>) {
        if k <= 1 {
            out.push(a.clone());
            return;
        }
        for i in 0..k {
            heap(k - 1, a, out);
            if k.is_multiple_of(2) {
                a.swap(i, k - 1);
            } else {
                a.swap(0, k - 1);
            }
        }
    }
    let mut a = items.to_vec();
    let mut out = Vec::new();
    heap(a.len(), &mut a, &mut out);
    out
}

/// Applies the steps in order, checking every intermediate result.
fn run(steps: &[Step], start: &ManaComponent) -> ManaComponent {
    let mut rem = *start;
    for s in steps {
        let next = s
            .apply(&rem)
            .unwrap_or_else(|e| panic!("step fails: {e:?}"));
        assert!(leq(&next, &rem), "a step never increases any component");
        assert_eq!(next.total(), rem.total() - s.count());
        rem = next;
    }
    rem
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.51a, 702.126a, 702.66a, 702.132a: convoke (green), improvise,
/// delve and assist on one {3}{G}{G} remaining, in all 24 orders: always {G} left, total
/// = start - sum(uses).
#[test]
fn req_dsl_014_req_cast_001_mixed_four_methods_every_order() {
    let start = mana("{3}{G}{G}");
    let steps = vec![
        Step::Method(PaymentMethod::Convoke, vec![c(1, &[G], G)]),
        Step::Method(PaymentMethod::Improvise, vec![g(2)]),
        Step::Method(PaymentMethod::Delve, vec![g(3)]),
        Step::Assist(1),
    ];
    let used: u64 = steps.iter().map(Step::count).sum();
    let orders = permutations(&steps);
    assert_eq!(orders.len(), 24);
    for order in orders {
        let end = run(&order, &start);
        assert_eq!(end, mana("{G}"));
        assert_eq!(end.total(), start.total() - used);
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.51a, 702.126a, 702.66a: every permutation of three methods
/// (convoke generic, improvise, delve) on {3}{G}{G} leaves exactly {G}{G}: colored mana is never
/// reduced by generic-only methods, and the methods together pay the whole generic.
#[test]
fn req_dsl_014_req_cast_001_mixed_three_methods_every_order() {
    let start = mana("{3}{G}{G}");
    let steps = vec![
        Step::Method(PaymentMethod::Convoke, vec![g_col(1, &[G])]),
        Step::Method(PaymentMethod::Improvise, vec![g(2)]),
        Step::Method(PaymentMethod::Delve, vec![g(3)]),
    ];
    for order in permutations(&steps) {
        let end = run(&order, &start);
        assert_eq!(end, mana("{G}{G}"));
    }
    // Convoke green + improvise + delve(2) + assist(0): {G} left whatever the order.
    let steps = vec![
        Step::Method(PaymentMethod::Convoke, vec![c(1, &[G], G)]),
        Step::Method(PaymentMethod::Improvise, vec![g(2)]),
        Step::Method(PaymentMethod::Delve, vec![g(3), g(4)]),
        Step::Assist(0),
    ];
    for order in permutations(&steps) {
        assert_eq!(run(&order, &start), mana("{G}"));
    }
    // Two convoke green + improvise 2 + assist 1: everything paid.
    let steps = vec![
        Step::Method(PaymentMethod::Convoke, vec![c(1, &[G], G), c(2, &[G], G)]),
        Step::Method(PaymentMethod::Improvise, vec![g(3), g(4)]),
        Step::Assist(1),
    ];
    for order in permutations(&steps) {
        assert_eq!(run(&order, &start), ManaComponent::default());
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.126a, 702.66a, 702.132a: once the generic is gone, a later
/// generic-only method has nothing to pay and the colored part is intact; assisting more than
/// what is left is refused.
#[test]
fn req_dsl_014_req_cast_001_mixed_generic_exhausted() {
    let start = mana("{3}{G}{G}");
    let after = run(
        &[
            Step::Assist(2),
            Step::Method(PaymentMethod::Delve, vec![g(1)]),
        ],
        &start,
    );
    assert_eq!(after, mana("{G}{G}"));
    assert_eq!(
        apply_method(PaymentMethod::Improvise, &[g(2)], &after),
        Err(PaymentMethodError::NothingToPay { object: oid(2) })
    );
    assert_eq!(
        apply_assist(1, &after),
        Err(PaymentMethodError::AssistTooMuch {
            amount: 1,
            generic: 0
        })
    );
    // Convoke can still pay the green.
    assert_eq!(
        apply_method(
            PaymentMethod::Convoke,
            &[c(9, &[G], G), c(8, &[G], G)],
            &after
        ),
        Ok(ManaComponent::default())
    );
}

/// REQ-DSL-014: each `apply_method` call is independent: the same object id in two different
/// calls is not detected (duplicates are detected only within one call).
#[test]
fn req_dsl_014_duplicates_only_within_one_call() {
    let start = mana("{2}{G}");
    let a = apply_method(PaymentMethod::Convoke, &[g(1)], &start).expect("first call");
    let b = apply_method(PaymentMethod::Improvise, &[g(1)], &a).expect("second call");
    assert_eq!(b, mana("{G}"));
}

// =============================================================================================
// Waterbend limit (semantics item 7)
// =============================================================================================

fn waterbend(text: &str) -> CostAST {
    CostAST::Waterbend {
        mana: ManaCostDSL::parse(text).expect("mana"),
        creatures_only: false,
    }
}

/// REQ-DSL-014; CR 701.67a: `waterbend_portion` is the mana part of a WATERBEND node, None for
/// any other node.
#[test]
fn req_dsl_014_cr_701_67a_waterbend_portion() {
    let six = waterbend_portion(&waterbend("{6}")).expect("a waterbend node");
    assert_eq!(
        six,
        ManaComponent {
            generic: 6,
            ..ManaComponent::default()
        }
    );
    assert_eq!(waterbend_portion(&waterbend("{2}")), Some(mana("{2}")));
    assert_eq!(
        waterbend_portion(&CostAST::PayMana {
            mana: ManaCostDSL::parse("{6}").expect("mana")
        }),
        None
    );
    assert_eq!(waterbend_portion(&CostAST::TapSource), None);
    assert_eq!(waterbend_portion(&CostAST::UntapSource), None);
    assert_eq!(waterbend_portion(&CostAST::Forage), None);
}

/// REQ-DSL-014, REQ-CAST-001; CR 701.67a-b, 601.2f: a spell with mana part {1}{U}{U} and the
/// additional cost waterbend {6}: up to six taps pay the {6}; a seventh is `NothingToPay`; the
/// {1}{U}{U} mana part of the locked total cost is never touched; a color use is `GenericOnly`.
#[test]
fn req_dsl_014_req_cast_001_cr_701_67b_waterbend_limit() {
    let b = basis("{1}{U}{U}", Vec::new());
    let extra = CostBasis::free(vec![waterbend("{6}")]);
    let locked = lock(&b, std::slice::from_ref(&extra));
    let before = locked.clone();
    let portions: Vec<ManaComponent> = locked
        .other()
        .iter()
        .filter_map(waterbend_portion)
        .collect();
    assert_eq!(
        portions.len(),
        1,
        "one waterbend item in the locked total cost"
    );
    let portion = portions[0];
    assert_eq!(portion, mana("{6}"));

    for k in 0..=6u64 {
        let uses: Vec<MethodUse> = (1..=k).map(g).collect();
        let got = apply_method(PaymentMethod::Waterbend, &uses, &portion)
            .unwrap_or_else(|e| panic!("{k} taps: {e:?}"));
        assert_eq!(got.generic, 6 - k);
        assert_eq!(got.total(), 6 - k);
    }
    let seven: Vec<MethodUse> = (1..=7).map(g).collect();
    assert_eq!(
        apply_method(PaymentMethod::Waterbend, &seven, &portion),
        Err(PaymentMethodError::NothingToPay { object: oid(7) })
    );
    assert_eq!(
        apply_method(PaymentMethod::Waterbend, &[c(1, &[U], U)], &portion),
        Err(PaymentMethodError::GenericOnly {
            method: PaymentMethod::Waterbend,
            object: oid(1)
        })
    );
    // The mana part stays exactly {1}{U}{U}, and the locked cost is unchanged.
    assert_eq!(locked, before);
    assert_eq!(locked.mana(), &ManaPart::Payable(mana("{1}{U}{U}")));
}

/// REQ-DSL-014; CR 701.67b: with a {2} waterbend portion, only two generic are payable by
/// waterbend even when other generic exists elsewhere in the total cost.
#[test]
fn req_dsl_014_cr_701_67b_waterbend_portion_is_the_bound() {
    let portion = waterbend_portion(&waterbend("{2}")).expect("waterbend");
    assert_eq!(
        apply_method(PaymentMethod::Waterbend, &[g(1), g(2)], &portion),
        Ok(ManaComponent::default())
    );
    assert_eq!(
        apply_method(PaymentMethod::Waterbend, &[g(1), g(2), g(3)], &portion),
        Err(PaymentMethodError::NothingToPay { object: oid(3) })
    );
}

// =============================================================================================
// Total cost unchanged by every method (acceptance criterion; semantics item 9)
// =============================================================================================

/// REQ-DSL-014, REQ-CAST-001; CR 601.2f, 702.51b, 702.126b, 702.66b: a `LockedCost` from
/// `determine_total_cost` is `==` before and after every helper call made with its mana part.
#[test]
fn req_dsl_014_req_cast_001_cr_601_2f_locked_cost_unchanged_by_every_helper() {
    let b = basis("{3}{G}{G}", Vec::new());
    let extra = CostBasis::free(vec![waterbend("{2}")]);
    let locked = lock(&b, std::slice::from_ref(&extra));
    let before = locked.clone();
    let m = locked_mana(&locked);
    let _ = apply_method(PaymentMethod::Convoke, &[c(1, &[G], G), g(2)], &m);
    let _ = apply_method(PaymentMethod::Improvise, &[g(3)], &m);
    let _ = apply_method(PaymentMethod::Delve, &[g(4), g(5), g(6)], &m);
    let _ = apply_method(PaymentMethod::Assist, &[g(7)], &m);
    let _ = apply_method(PaymentMethod::Delve, &[c(8, &[G], G)], &m);
    let _ = apply_assist(2, &m);
    let _ = apply_assist(99, &m);
    for item in locked.other() {
        if let Some(p) = waterbend_portion(item) {
            let _ = apply_method(PaymentMethod::Waterbend, &[g(9), g(10)], &p);
        }
    }
    let _ = method_offer(PaymentMethod::Convoke, &[oid(1), oid(2)]);
    let _ = methods_of(&expand("CONVOKE"));
    assert_eq!(locked, before);
    assert_eq!(locked_mana(&locked), mana("{3}{G}{G}"));
}

/// The pinned error variants, as a reference model (semantics item 5). Returns the first failing
/// use's conditions (in the within-use precedence order) or the result.
fn model(
    method: PaymentMethod,
    uses: &[MethodUse],
    remaining: &ManaComponent,
) -> Result<ManaComponent, Vec<PaymentMethodError>> {
    let mut rem = *remaining;
    let mut seen: BTreeSet<ObjectId> = BTreeSet::new();
    for u in uses {
        let mut conds = Vec::new();
        if seen.contains(&u.object) {
            conds.push(PaymentMethodError::DuplicateObject(u.object));
        }
        if method == PaymentMethod::Assist {
            conds.push(PaymentMethodError::WrongMethod(PaymentMethod::Assist));
        } else if matches!(u.pays, Pays::Color(_)) && method != PaymentMethod::Convoke {
            conds.push(PaymentMethodError::GenericOnly {
                method,
                object: u.object,
            });
        }
        if let Pays::Color(col) = u.pays
            && method == PaymentMethod::Convoke
            && !u.colors.contains(&col)
        {
            conds.push(PaymentMethodError::ColorNotHeld {
                object: u.object,
                color: col,
            });
        }
        let slot = match u.pays {
            Pays::Generic => &mut rem.generic,
            Pays::Color(Color::White) => &mut rem.white,
            Pays::Color(Color::Blue) => &mut rem.blue,
            Pays::Color(Color::Black) => &mut rem.black,
            Pays::Color(Color::Red) => &mut rem.red,
            Pays::Color(Color::Green) => &mut rem.green,
        };
        if *slot == 0 {
            conds.push(PaymentMethodError::NothingToPay { object: u.object });
        }
        if !conds.is_empty() {
            return Err(conds);
        }
        *slot -= 1;
        seen.insert(u.object);
    }
    Ok(rem)
}

/// REQ-DSL-014, REQ-CAST-001; CR 601.2f, 702.51a-b, 702.126a-b, 702.66a-b, 701.67a-b
/// (property, seeded): for arbitrary small `remaining`, every method and arbitrary valid or
/// invalid uses: success means result <= remaining component-wise and total = start - uses;
/// the input and a locked total cost built from it are unchanged; the outcome agrees with the
/// pinned semantics (the exact error is checked only where one condition holds).
#[test]
fn req_dsl_014_req_cast_001_cr_601_2f_prop_total_cost_unchanged_by_every_method() {
    let mut oks = 0u64;
    let mut errs = 0u64;
    for seed in SEEDS {
        let mut rng = Gen::new(seed);
        for i in 0..400 {
            let remaining = rng.remaining();
            let copy = remaining;
            let b = CostBasis {
                mana: ManaPart::Payable(remaining),
                life_payment: 0,
                other: Vec::new(),
            };
            let locked = lock(&b, &[]);
            let before = locked.clone();
            for method in ALL_METHODS {
                let uses = rng.uses(6, 5);
                let got = apply_method(method, &uses, &locked_mana(&locked));
                assert_eq!(remaining, copy, "input untouched");
                assert_eq!(locked, before, "locked total cost untouched");
                let want = model(method, &uses, &remaining);
                let ctx = format!("seed {seed:#x} iter {i} {method:?} {remaining:?}");
                if method == PaymentMethod::Assist && uses.is_empty() {
                    // Not pinned (DECISIONS #73 tester): either Ok(remaining) or WrongMethod.
                    assert!(
                        got == Ok(remaining)
                            || got == Err(PaymentMethodError::WrongMethod(PaymentMethod::Assist)),
                        "{ctx}: {got:?}"
                    );
                    continue;
                }
                match (&got, &want) {
                    (Ok(r), Ok(w)) => {
                        oks += 1;
                        assert_eq!(r, w, "{ctx}");
                        assert!(leq(r, &remaining), "{ctx}");
                        assert_eq!(r.total(), remaining.total() - uses.len() as u64, "{ctx}");
                        assert_eq!(r.colorless, remaining.colorless, "{ctx}");
                        assert_eq!(r.snow, remaining.snow, "{ctx}");
                    }
                    (Err(e), Err(conds)) => {
                        errs += 1;
                        if conds.len() == 1 {
                            assert_eq!(e, &conds[0], "{ctx}");
                        } else {
                            assert!(conds.contains(e), "{ctx}: {e:?} not in {conds:?}");
                        }
                    }
                    _ => panic!("{ctx}: got {got:?}, want {want:?} for {uses:?}"),
                }
            }
            // apply_assist: generic reduced by exactly `amount`, nothing else.
            let amount = rng.below(remaining.generic + 2);
            match apply_assist(amount, &locked_mana(&locked)) {
                Ok(r) => {
                    assert!(amount <= remaining.generic);
                    assert_eq!(r.generic, remaining.generic - amount);
                    assert_eq!(
                        ManaComponent {
                            generic: remaining.generic,
                            ..r
                        },
                        remaining
                    );
                }
                Err(e) => {
                    assert!(amount > remaining.generic);
                    assert_eq!(
                        e,
                        PaymentMethodError::AssistTooMuch {
                            amount,
                            generic: remaining.generic
                        }
                    );
                }
            }
            assert_eq!(locked, before);
        }
    }
    assert!(
        oks > 100 && errs > 100,
        "both outcomes exercised: {oks} ok, {errs} err"
    );
}

/// REQ-DSL-014; CR 702.51b, 702.126b, 702.66b (property): every expansion of the family, alone
/// or combined, holds only PAYMENT_METHOD rules with `"changesTotalCost": false`, never a
/// COST_*, ALT_COST_GRANT or ADDITIONAL_COST_REQUIRE rule.
#[test]
fn req_dsl_014_cr_702_51b_prop_expansions_never_change_cost() {
    let r = reg();
    for seed in SEEDS {
        let mut rng = Gen::new(seed ^ 0x55);
        for _ in 0..100 {
            let n = 1 + rng.below(6);
            let ks: Vec<_> = (0..n)
                .map(|i| inst(&format!("p{i}"), PAYMENT[rng.below(4) as usize], None))
                .collect();
            let e = r.expand_all(&ks).expect("expand_all");
            for rule in rules(&e) {
                assert!(!is_cost_kind(rule.kind));
                assert_eq!(rule.kind, RuleKind::PaymentMethod);
                assert_eq!(rule.cost, None);
                assert_eq!(rule.params.get("changesTotalCost"), Some(&json!(false)));
            }
            let want: BTreeSet<PaymentMethod> = ks
                .iter()
                .filter_map(|k| PaymentMethod::from_keyword_id(&k.keyword))
                .collect();
            assert_eq!(methods_of(&e), want.into_iter().collect::<Vec<_>>());
        }
    }
}

/// REQ-DSL-014 (R12): random JSON and random bytes as `params` never panic; any non-empty
/// params map is `UnknownParam` naming one of its keys.
#[test]
fn req_dsl_014_prop_random_params_never_panic() {
    let r = reg();
    for seed in SEEDS {
        let mut rng = Gen::new(seed ^ 0x12);
        for _ in 0..300 {
            for id in PAYMENT {
                let v = rng.json(3);
                let k = inst("p1", id, Some(v.clone()));
                let got = r.expand(&k);
                if let Some(map) = k.params.as_ref().filter(|m| !m.is_empty()) {
                    match got {
                        Err(KeywordError::UnknownParam { keyword, param }) => {
                            assert_eq!(keyword, id);
                            assert!(map.contains_key(&param), "{param:?} of {v}");
                        }
                        other => panic!("{id} {v}: {other:?}"),
                    }
                }
                let bytes = rng.bytes(48);
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    let _ = r.expand(&inst("p1", id, Some(v)));
                }
                let _ = r.expand_all(&[k.clone(), inst("p2", id, None)]);
            }
        }
    }
}

// =============================================================================================
// CR citations (REQ-DOC-001)
// =============================================================================================

/// REQ-DSL-014, REQ-DOC-001: every cr_ref and cr_rules entry of the four macros is a key of
/// docs/cr-citations.json.
#[test]
fn req_dsl_014_req_doc_001_payment_macro_rules_are_indexed() {
    let index = citations();
    let r = reg();
    let mut missing = Vec::new();
    for id in PAYMENT {
        let m = r.get(id).expect("registered");
        for rule in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
            if !index.contains_key(*rule) {
                missing.push(format!("{id}: {rule}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not in docs/cr-citations.json: {missing:?}"
    );
}
