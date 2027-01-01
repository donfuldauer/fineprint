// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the payment-method keyword macros and helpers (REQ-DSL-014; REQ-CAST-001 for the
// CR 601.2h payment seam they feed). One test per macro through the real registry
// (`KeywordRegistry::with_payment`), comparing the generated ability with its exact wire form;
// the method candidates; the apply helpers (CR 702.51a, 702.126a, 702.66a, 702.132a, 701.67a,
// 701.67b), mixed payments and a deterministic property test that no method changes the locked
// total cost (CR 601.2f, 702.51b, 702.126b, 702.66b). Synthetic data only (R5: no card data).

use fineprint_base::ids::ObjectId;
use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, CostAST, RuleKind, RuleModification, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::mana::{Color, ManaCostDSL};
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    Expansion, KeywordError, KeywordFacts, KeywordRegistry, MethodUse, Multiplicity, PAYMENT_IDS,
    PaymentMethod, PaymentMethodError, Pays, apply_assist, apply_method, method_offer, methods_of,
    register_payment, waterbend_portion,
};
use crate::casting::{CostBasis, LockedCost, ManaComponent, ManaPart, determine_total_cost};
use crate::layers::CostStages;
use crate::mana::PaymentMethodOffer;

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.spell_payment_3_3";

/// The expansion of `keyword` with `params` by the full registry; panics on an error.
fn px(keyword: &str, params: Value) -> Expansion {
    KeywordRegistry::with_payment()
        .expand(&kw(CARD, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The mana component of `text` (no X, no hybrid).
fn mc(text: &str) -> ManaComponent {
    let m = ManaCostDSL::parse(text).expect("mana");
    match CostBasis::from_mana_cost(Some(&m), None, &[], vec![])
        .expect("basis")
        .mana
    {
        ManaPart::Payable(c) => c,
        ManaPart::Unpayable => panic!("payable"),
    }
}

/// The locked total cost of the mana cost `text` alone (CR 601.2f).
fn locked_of(text: &ManaCostDSL) -> LockedCost {
    determine_total_cost(
        &CostBasis::from_mana_cost(Some(text), None, &[], vec![]).expect("basis"),
        &[],
        &CostStages::default(),
        &[],
    )
    .expect("total")
}

/// An object id.
fn o(n: u64) -> ObjectId {
    ObjectId::new(n)
}

/// A generic use of object `n` with no colors.
fn g(n: u64) -> MethodUse {
    MethodUse {
        object: o(n),
        colors: vec![],
        pays: Pays::Generic,
    }
}

/// A color use of object `n` having `colors`, paying `c`.
fn col(n: u64, colors: &[Color], c: Color) -> MethodUse {
    MethodUse {
        object: o(n),
        colors: colors.to_vec(),
        pays: Pays::Color(c),
    }
}

/// The expected metadata and RULE params of one macro.
struct Spec {
    id: &'static str,
    name: &'static str,
    cr_ref: &'static str,
    cr_rules: &'static [&'static str],
    multiplicity: Multiplicity,
    method: &'static str,
    action: &'static str,
    object_kind: &'static str,
    pays: &'static [&'static str],
}

/// Asserts the full contract of one macro (REQ-DSL-014): registration, metadata, the exact
/// expansion, its canonical encoding and JSON round trip, and `UnknownParam` on any param.
fn assert_macro(s: &Spec) {
    let id = s.id;
    let r = KeywordRegistry::with_payment();
    let m = r.get(id).expect("registered");
    assert_eq!(m.id, id);
    assert_eq!(m.name, s.name);
    assert_eq!(m.cr_ref, s.cr_ref);
    assert_eq!(m.cr_rules, s.cr_rules);
    assert_eq!(m.multiplicity, s.multiplicity);
    assert!(m.params.is_empty(), "{id} takes no params");

    let e = px(id, Value::Null);
    assert_eq!(e.facts, KeywordFacts::default(), "no fact flag");
    assert_eq!(e.abilities.len(), 1, "one ability");
    let expected = json!({
        "abilityId": format!("{CARD}.a0.k0"),
        "kind": "STATIC",
        "effects": [{
            "type": "RULE",
            "kind": "PAYMENT_METHOD",
            "keyword": id,
            "objects": {"ref": "SELF"},
            "method": s.method,
            "changesTotalCost": false,
            "timing": "AFTER_TOTAL_COST_LOCKED",
            "action": s.action,
            "objectKind": s.object_kind,
            "pays": s.pays,
        }]
    });
    let got = serde_json::to_value(&e.abilities[0]).expect("encode");
    assert_eq!(got, expected, "{id} wire form");
    // Field by field on the typed value too.
    let rules = e.rules();
    assert_eq!(rules.len(), 1);
    let rule = rules[0];
    assert_eq!(rule.kind, RuleKind::PaymentMethod);
    assert!(rule.cost.is_none(), "no cost member");
    assert_eq!(rule.params.len(), 8, "{:?}", rule.params);
    assert_eq!(rule.params["keyword"], json!(id));
    assert_eq!(rule.params["objects"], json!({"ref": "SELF"}));
    assert_eq!(rule.params["method"], json!(s.method));
    assert_eq!(rule.params["changesTotalCost"], json!(false));
    assert_eq!(rule.params["timing"], json!("AFTER_TOTAL_COST_LOCKED"));
    assert_eq!(rule.params["action"], json!(s.action));
    assert_eq!(rule.params["objectKind"], json!(s.object_kind));
    assert_eq!(rule.params["pays"], json!(s.pays));
    assert_eq!(e.abilities[0].base().ability_id, format!("{CARD}.a0.k0"));
    // Round trip.
    to_canonical_vec(&e.abilities[0]).expect("canonical");
    let back: AbilityAST = serde_json::from_value(got).expect("decode");
    assert_eq!(back, e.abilities[0]);
    // The empty params object is the same as no params.
    assert_eq!(px(id, json!({})), e);
    // R12: any param is refused.
    for p in ["cost", "n", "method", "x"] {
        let err = r
            .expand(&kw(CARD, id, json!({p: 1})))
            .expect_err("param refused");
        assert_eq!(
            err,
            KeywordError::UnknownParam {
                keyword: id.to_owned(),
                param: p.to_owned(),
            }
        );
    }
    // The method of the expansion.
    assert_eq!(
        methods_of(&e),
        vec![PaymentMethod::from_keyword_id(id).expect("method")]
    );
}

// ---------------------------------------------------------------------------------------------
// The macros (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 702.51a, 702.51b, 702.51c, 702.51d: CONVOKE.
#[test]
fn convoke_macro() {
    assert_macro(&Spec {
        id: "CONVOKE",
        name: "Convoke",
        cr_ref: "702.51",
        cr_rules: &["702.51a", "702.51b", "702.51c", "702.51d"],
        multiplicity: Multiplicity::Redundant,
        method: "convoke",
        action: "TAP",
        object_kind: "CREATURE",
        pays: &["COLORED", "GENERIC"],
    });
}

/// REQ-DSL-014; CR 702.126a, 702.126b, 702.126c: IMPROVISE.
#[test]
fn improvise_macro() {
    assert_macro(&Spec {
        id: "IMPROVISE",
        name: "Improvise",
        cr_ref: "702.126",
        cr_rules: &["702.126a", "702.126b", "702.126c"],
        multiplicity: Multiplicity::Redundant,
        method: "improvise",
        action: "TAP",
        object_kind: "ARTIFACT",
        pays: &["GENERIC"],
    });
}

/// REQ-DSL-014; CR 702.66a, 702.66b, 702.66c: DELVE.
#[test]
fn delve_macro() {
    assert_macro(&Spec {
        id: "DELVE",
        name: "Delve",
        cr_ref: "702.66",
        cr_rules: &["702.66a", "702.66b", "702.66c"],
        multiplicity: Multiplicity::Redundant,
        method: "delve",
        action: "EXILE",
        object_kind: "CARD_IN_OWN_GRAVEYARD",
        pays: &["GENERIC"],
    });
}

/// REQ-DSL-014; CR 702.132a: ASSIST (no redundancy sub-rule, so Independent).
#[test]
fn assist_macro() {
    assert_macro(&Spec {
        id: "ASSIST",
        name: "Assist",
        cr_ref: "702.132",
        cr_rules: &["702.132a"],
        multiplicity: Multiplicity::Independent,
        method: "assist",
        action: "OTHER_PLAYER_PAYS",
        object_kind: "PLAYER",
        pays: &["GENERIC"],
    });
}

/// REQ-DSL-014; CR 702.51b, 702.126b, 702.66b, 601.2f: no expansion is a cost rule.
#[test]
fn no_expansion_is_a_cost_rule() {
    for id in PAYMENT_IDS {
        let e = px(id, Value::Null);
        assert_eq!(e.rules().len(), e.abilities.len(), "{id}: only RULEs");
        for r in e.rules() {
            assert!(
                !matches!(
                    r.kind,
                    RuleKind::CostIncrease
                        | RuleKind::CostReduction
                        | RuleKind::CostSet
                        | RuleKind::CostMinimum
                        | RuleKind::AltCostGrant
                        | RuleKind::AdditionalCostRequire
                ),
                "{id}: {:?}",
                r.kind
            );
            assert_eq!(r.kind, RuleKind::PaymentMethod);
            assert!(r.cost.is_none());
        }
    }
}

/// REQ-DSL-014; CR 702.51d, 702.126c, 702.66c: redundant instances add nothing; assist
/// instances are independent.
#[test]
fn multiplicity_under_expand_all() {
    let r = KeywordRegistry::with_payment();
    for id in ["CONVOKE", "IMPROVISE", "DELVE"] {
        let e = r
            .expand_all(&[kw(CARD, id, Value::Null), kw(CARD, id, Value::Null)])
            .expect("expand");
        assert_eq!(e.abilities.len(), 1, "{id} redundant");
    }
    let e = r
        .expand_all(&[
            kw(CARD, "ASSIST", Value::Null),
            kw(CARD, "ASSIST", json!({})),
        ])
        .expect("expand");
    assert_eq!(e.abilities.len(), 2, "assist independent");
    assert_eq!(methods_of(&e), vec![PaymentMethod::Assist]);
}

/// REQ-DSL-014: registration, duplicates and the composed registry.
#[test]
fn registration() {
    let mut r = KeywordRegistry::new();
    register_payment(&mut r).expect("first");
    assert_eq!(r.ids(), PAYMENT_IDS.to_vec());
    assert_eq!(
        register_payment(&mut r),
        Err(KeywordError::DuplicateMacro("ASSIST".to_owned()))
    );
    let full = KeywordRegistry::with_payment().ids();
    let costs = KeywordRegistry::with_costs().ids();
    assert_eq!(full.len(), costs.len() + 4);
    assert!(full.windows(2).all(|w| w[0] < w[1]), "ascending");
    for id in PAYMENT_IDS {
        assert!(full.contains(id));
        assert!(!costs.contains(id), "with_costs unchanged");
    }
    assert!(PAYMENT_IDS.windows(2).all(|w| w[0] < w[1]), "ascending");
}

// ---------------------------------------------------------------------------------------------
// PaymentMethod, candidates and methods_of (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 701.67a: ids, labels and their inverse; waterbend has no macro.
#[test]
fn payment_method_names() {
    let all = [
        (PaymentMethod::Assist, "ASSIST", "assist"),
        (PaymentMethod::Convoke, "CONVOKE", "convoke"),
        (PaymentMethod::Delve, "DELVE", "delve"),
        (PaymentMethod::Improvise, "IMPROVISE", "improvise"),
        (PaymentMethod::Waterbend, "WATERBEND", "waterbend"),
    ];
    for (m, id, label) in all {
        assert_eq!(m.keyword_id(), id);
        assert_eq!(m.label(), label);
        assert_eq!(PaymentMethod::from_keyword_id(id), Some(m));
        assert_eq!(PaymentMethod::from_keyword_id(label), None, "exact case");
    }
    assert_eq!(PaymentMethod::from_keyword_id("FLYING"), None);
    assert_eq!(PaymentMethod::from_keyword_id(""), None);
    assert!(KeywordRegistry::with_payment().get("WATERBEND").is_none());
}

/// REQ-DSL-014; SRS PAY_MANA_AND_COSTS: a candidate sorts and dedups its objects.
#[test]
fn method_offer_sorts_and_dedups() {
    let offer = method_offer(PaymentMethod::Convoke, &[o(9), o(2), o(9), o(5), o(2)]);
    assert_eq!(
        offer,
        PaymentMethodOffer {
            label: "convoke".to_owned(),
            eligible: vec![o(2), o(5), o(9)],
        }
    );
    let empty = method_offer(PaymentMethod::Waterbend, &[]);
    assert_eq!(empty.label, "waterbend");
    assert!(empty.eligible.is_empty());
}

/// REQ-DSL-014: `methods_of` is ascending and deduplicated, and reads hand-written RULEs.
#[test]
fn methods_of_ascending_deduplicated() {
    let r = KeywordRegistry::with_payment();
    let e = r
        .expand_all(&[
            kw(CARD, "IMPROVISE", Value::Null),
            kw(CARD, "CONVOKE", Value::Null),
            kw(CARD, "ASSIST", Value::Null),
            kw(CARD, "DELVE", Value::Null),
            kw(CARD, "ASSIST", Value::Null),
            kw(CARD, "FLYING", Value::Null),
        ])
        .expect("expand");
    assert_eq!(
        methods_of(&e),
        vec![
            PaymentMethod::Assist,
            PaymentMethod::Convoke,
            PaymentMethod::Delve,
            PaymentMethod::Improvise,
        ]
    );
    assert!(methods_of(&Expansion::default()).is_empty());
    // Hand-written RULEs: by label, by keyword id; unknown values and other kinds skipped.
    let rule = |kind: RuleKind, pairs: &[(&str, Value)]| {
        let mut m = RuleModification::new(kind);
        for (k, v) in pairs {
            m.params.insert((*k).to_owned(), v.clone());
        }
        StaticEffect::Rule(m)
    };
    let hand = Expansion {
        abilities: vec![AbilityAST::Static(StaticAbilityAST {
            base: AbilityBase::new("test.hand_written.a0"),
            effects: vec![
                rule(RuleKind::PaymentMethod, &[("method", json!("waterbend"))]),
                rule(RuleKind::PaymentMethod, &[("keyword", json!("DELVE"))]),
                rule(RuleKind::PaymentMethod, &[("method", json!("bogus"))]),
                rule(RuleKind::PaymentMethod, &[("method", json!(3))]),
                rule(RuleKind::PaymentMethod, &[]),
                rule(RuleKind::CostReduction, &[("method", json!("convoke"))]),
            ],
        })],
        facts: KeywordFacts::default(),
    };
    assert_eq!(
        methods_of(&hand),
        vec![PaymentMethod::Delve, PaymentMethod::Waterbend]
    );
}

// ---------------------------------------------------------------------------------------------
// apply_method / apply_assist (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 702.51a: convoke pays generic and each of the object's colors.
#[test]
fn convoke_pays_generic_and_colors() {
    let remaining = mc("{2}{W}{U}{B}{R}{G}");
    let uses = [
        g(1),
        col(2, &[Color::White], Color::White),
        col(3, &[Color::Red, Color::Blue], Color::Blue),
        col(4, &[Color::Black], Color::Black),
        col(5, &[Color::Red], Color::Red),
        col(6, &[Color::Green, Color::White], Color::Green),
        // A colored creature may pay generic too.
        MethodUse {
            object: o(7),
            colors: vec![Color::Green],
            pays: Pays::Generic,
        },
    ];
    let out = apply_method(PaymentMethod::Convoke, &uses, &remaining).expect("paid");
    assert!(out.is_zero(), "{out:?}");
    // One at a time.
    let one = apply_method(PaymentMethod::Convoke, &uses[1..2], &remaining).expect("paid");
    assert_eq!(one, mc("{2}{U}{B}{R}{G}"));
}

/// REQ-DSL-014; CR 702.51a: convoke with a color the creature lacks.
#[test]
fn convoke_color_not_held() {
    let remaining = mc("{1}{G}");
    for colors in [&[Color::Red][..], &[]] {
        assert_eq!(
            apply_method(
                PaymentMethod::Convoke,
                &[col(4, colors, Color::Green)],
                &remaining
            ),
            Err(PaymentMethodError::ColorNotHeld {
                object: o(4),
                color: Color::Green,
            })
        );
    }
}

/// REQ-DSL-014; CR 702.126a, 702.66a, 701.67a: the generic-only methods refuse a color.
#[test]
fn generic_only_methods() {
    let remaining = mc("{3}{G}");
    for method in [
        PaymentMethod::Improvise,
        PaymentMethod::Delve,
        PaymentMethod::Waterbend,
    ] {
        assert_eq!(
            apply_method(
                method,
                &[g(1), col(2, &[Color::Green], Color::Green)],
                &remaining
            ),
            Err(PaymentMethodError::GenericOnly {
                method,
                object: o(2)
            })
        );
        let out = apply_method(method, &[g(1), g(2), g(3)], &remaining).expect("paid");
        assert_eq!(out, mc("{G}"), "{method:?}");
    }
}

/// REQ-DSL-014: an object pays at most one mana.
#[test]
fn duplicate_object() {
    let remaining = mc("{5}");
    for method in [
        PaymentMethod::Convoke,
        PaymentMethod::Delve,
        PaymentMethod::Improvise,
        PaymentMethod::Waterbend,
    ] {
        assert_eq!(
            apply_method(method, &[g(1), g(2), g(1)], &remaining),
            Err(PaymentMethodError::DuplicateObject(o(1)))
        );
    }
}

/// REQ-DSL-014: paying a mana that is already 0 is refused, never clamped.
#[test]
fn nothing_to_pay() {
    assert_eq!(
        apply_method(PaymentMethod::Delve, &[g(1), g(2)], &mc("{1}{B}")),
        Err(PaymentMethodError::NothingToPay { object: o(2) })
    );
    assert_eq!(
        apply_method(
            PaymentMethod::Convoke,
            &[col(3, &[Color::Blue], Color::Blue)],
            &mc("{2}{G}")
        ),
        Err(PaymentMethodError::NothingToPay { object: o(3) })
    );
    assert_eq!(
        apply_method(PaymentMethod::Improvise, &[g(1)], &mc("{U}{C}{S}")),
        Err(PaymentMethodError::NothingToPay { object: o(1) })
    );
}

/// REQ-DSL-014: empty uses change nothing; assist is not an object method.
#[test]
fn empty_uses_and_wrong_method() {
    let remaining = mc("{4}{G}{G}");
    for method in [
        PaymentMethod::Convoke,
        PaymentMethod::Delve,
        PaymentMethod::Improvise,
        PaymentMethod::Waterbend,
    ] {
        assert_eq!(apply_method(method, &[], &remaining), Ok(remaining));
    }
    for uses in [&[g(1)][..], &[]] {
        assert_eq!(
            apply_method(PaymentMethod::Assist, uses, &remaining),
            Err(PaymentMethodError::WrongMethod(PaymentMethod::Assist))
        );
    }
}

/// REQ-DSL-014; CR 702.132a: assist pays any amount of the generic mana, and no more.
#[test]
fn assist_amounts() {
    let remaining = mc("{4}{G}{G}");
    assert_eq!(apply_assist(0, &remaining), Ok(remaining));
    assert_eq!(apply_assist(3, &remaining), Ok(mc("{1}{G}{G}")));
    assert_eq!(apply_assist(4, &remaining), Ok(mc("{G}{G}")));
    assert_eq!(
        apply_assist(5, &remaining),
        Err(PaymentMethodError::AssistTooMuch {
            amount: 5,
            generic: 4,
        })
    );
    assert_eq!(
        apply_assist(u64::MAX, &mc("{G}")),
        Err(PaymentMethodError::AssistTooMuch {
            amount: u64::MAX,
            generic: 0,
        })
    );
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.51a, 702.126a, 702.66a, 702.132a, 601.2h: mixed payments
/// with several methods on one remaining, each step reducing by exactly its uses.
#[test]
fn mixed_payments_with_several_methods() {
    let locked = locked_of(&ManaCostDSL::parse("{6}{G}{G}").expect("mana"));
    let before = locked.clone();
    let ManaPart::Payable(start) = *locked.mana() else {
        panic!("payable");
    };
    assert_eq!(start, mc("{6}{G}{G}"));

    // Convoke: one green creature for {G}, one other creature for {1}.
    let a = apply_method(
        PaymentMethod::Convoke,
        &[col(10, &[Color::Green], Color::Green), g(11)],
        &start,
    )
    .expect("convoke");
    assert_eq!(a, mc("{5}{G}"));
    assert_eq!(a.total(), start.total() - 2);
    // Improvise: two artifacts for {2}.
    let b = apply_method(PaymentMethod::Improvise, &[g(20), g(21)], &a).expect("improvise");
    assert_eq!(b, mc("{3}{G}"));
    assert_eq!(b.total(), a.total() - 2);
    // Delve: one graveyard card for {1}.
    let c = apply_method(PaymentMethod::Delve, &[g(30)], &b).expect("delve");
    assert_eq!(c, mc("{2}{G}"));
    assert_eq!(c.total(), b.total() - 1);
    // Assist: another player pays {2}.
    let d = apply_assist(2, &c).expect("assist");
    assert_eq!(d, mc("{G}"));
    assert_eq!(d.total(), c.total() - 2);
    // The rest is paid with mana; the locked total is untouched (CR 601.2f).
    assert_eq!(locked, before);
    assert_eq!(*locked.mana(), ManaPart::Payable(mc("{6}{G}{G}")));
}

/// REQ-DSL-014; CR 701.67a, 701.67b: the waterbend method pays only the waterbend cost's
/// generic mana, never the spell's other generic mana.
#[test]
fn waterbend_limited_to_its_portion() {
    let item = CostAST::Waterbend {
        mana: ManaCostDSL::parse("{6}").expect("mana"),
        creatures_only: false,
    };
    let portion = waterbend_portion(&item).expect("waterbend");
    assert_eq!(
        portion,
        ManaComponent {
            generic: 6,
            ..ManaComponent::default()
        }
    );
    // The spell's {1}{U}{U} plus the additional waterbend {6}.
    let base = CostBasis::from_mana_cost(
        Some(&ManaCostDSL::parse("{1}{U}{U}").expect("mana")),
        None,
        &[],
        vec![],
    )
    .expect("basis");
    let locked = determine_total_cost(
        &base,
        &[CostBasis::free(vec![item.clone()])],
        &CostStages::default(),
        &[],
    )
    .expect("total");
    let before = locked.clone();
    assert_eq!(locked.other(), std::slice::from_ref(&item));
    assert_eq!(*locked.mana(), ManaPart::Payable(mc("{1}{U}{U}")));
    let portion_from_locked: Vec<ManaComponent> = locked
        .other()
        .iter()
        .filter_map(waterbend_portion)
        .collect();
    assert_eq!(portion_from_locked, vec![portion]);

    // Six objects pay the waterbend portion.
    let six: Vec<MethodUse> = (1..=6).map(g).collect();
    let paid = apply_method(PaymentMethod::Waterbend, &six, &portion).expect("six");
    assert!(paid.is_zero());
    // A seventh has nothing to pay: the spell's {1} is out of reach (CR 701.67b).
    let seven: Vec<MethodUse> = (1..=7).map(g).collect();
    assert_eq!(
        apply_method(PaymentMethod::Waterbend, &seven, &portion),
        Err(PaymentMethodError::NothingToPay { object: o(7) })
    );
    // The {1}{U}{U} part is unchanged by it, and the locked total too.
    assert_eq!(*locked.mana(), ManaPart::Payable(mc("{1}{U}{U}")));
    assert_eq!(locked, before);

    // Not a waterbend node.
    assert_eq!(
        waterbend_portion(&CostAST::PayMana {
            mana: ManaCostDSL::parse("{6}").expect("mana")
        }),
        None
    );
    assert_eq!(waterbend_portion(&CostAST::Forage), None);
    // A waterbend cost that needs a choice this helper can't make.
    assert_eq!(
        waterbend_portion(&CostAST::Waterbend {
            mana: ManaCostDSL::parse("{X}").expect("mana"),
            creatures_only: false,
        }),
        None
    );
    assert_eq!(
        waterbend_portion(&CostAST::Waterbend {
            mana: ManaCostDSL::parse("{0}").expect("mana"),
            creatures_only: false,
        }),
        Some(ManaComponent::default())
    );
}

// ---------------------------------------------------------------------------------------------
// Property tests (REQ-DSL-014; CR 601.2f, 702.51b, 702.126b, 702.66b)
// ---------------------------------------------------------------------------------------------

/// A value below `n` (n > 0).
fn below(rng: &mut SplitMix64, n: u64) -> u64 {
    rng.next_u64() % n
}

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(below(rng, u64::try_from(n).unwrap_or(1))).unwrap_or(0)
}

/// The length of a slice as `u64`.
fn len64<T>(v: &[T]) -> u64 {
    u64::try_from(v.len()).unwrap_or(u64::MAX)
}

/// REQ-DSL-014; CR 601.2f, 702.51b, 702.126b, 702.66b, 701.67b: for every method and arbitrary
/// valid uses, the result is component-wise at most the remaining, its total drops by exactly
/// the number of uses, and the locked total cost compares equal before and after.
#[test]
fn property_total_cost_unchanged() {
    let mut rng = SplitMix64::new(0x0073_0071);
    let methods = [
        PaymentMethod::Convoke,
        PaymentMethod::Delve,
        PaymentMethod::Improvise,
        PaymentMethod::Waterbend,
    ];
    for round in 0..2000u64 {
        let remaining = ManaComponent {
            generic: below(&mut rng, 8),
            white: below(&mut rng, 3),
            blue: below(&mut rng, 3),
            black: below(&mut rng, 3),
            red: below(&mut rng, 3),
            green: below(&mut rng, 3),
            colorless: below(&mut rng, 2),
            snow: below(&mut rng, 2),
        };
        let locked = locked_of(&remaining.to_mana_cost().expect("text"));
        let before = locked.clone();
        let ManaPart::Payable(start) = *locked.mana() else {
            panic!("payable");
        };
        assert_eq!(start, remaining);

        let method = methods[idx(&mut rng, methods.len())];
        // Valid uses: distinct objects, each paying a mana still owed.
        let mut owed = start;
        let mut uses = Vec::new();
        for i in 0..below(&mut rng, 10) {
            let colors: Vec<Color> = Color::ALL
                .into_iter()
                .filter(|c| owed.colored(*c) > 0)
                .collect();
            let pick_color = method == PaymentMethod::Convoke
                && !colors.is_empty()
                && (owed.generic == 0 || below(&mut rng, 2) == 0);
            let pays = if pick_color {
                let c = colors[idx(&mut rng, colors.len())];
                match c {
                    Color::White => owed.white -= 1,
                    Color::Blue => owed.blue -= 1,
                    Color::Black => owed.black -= 1,
                    Color::Red => owed.red -= 1,
                    Color::Green => owed.green -= 1,
                }
                Pays::Color(c)
            } else if owed.generic > 0 {
                owed.generic -= 1;
                Pays::Generic
            } else {
                break;
            };
            uses.push(MethodUse {
                object: ObjectId::new(round * 100 + i + 1),
                colors: Color::ALL.to_vec(),
                pays,
            });
        }
        let out = apply_method(method, &uses, &start).expect("valid uses");
        assert_eq!(out, owed);
        for (r, s) in [
            (out.generic, start.generic),
            (out.white, start.white),
            (out.blue, start.blue),
            (out.black, start.black),
            (out.red, start.red),
            (out.green, start.green),
            (out.colorless, start.colorless),
            (out.snow, start.snow),
        ] {
            assert!(r <= s, "{method:?} round {round}");
        }
        assert_eq!(out.total(), start.total() - len64(&uses));
        // Assist on the same remaining.
        let amount = below(&mut rng, start.generic + 2);
        match apply_assist(amount, &start) {
            Ok(a) => {
                assert!(amount <= start.generic);
                assert_eq!(a.total(), start.total() - amount);
                assert!(a.generic <= start.generic);
            }
            Err(e) => assert_eq!(
                e,
                PaymentMethodError::AssistTooMuch {
                    amount,
                    generic: start.generic,
                }
            ),
        }
        // The locked total cost is unchanged (CR 601.2f): no helper can receive it.
        assert_eq!(locked, before);
    }
}

/// REQ-DSL-014; R12: random uses never panic, and a success always pays exactly one mana per
/// use within the remaining.
#[test]
fn random_uses_never_panic() {
    let mut rng = SplitMix64::new(0x7300_0073);
    let methods = [
        PaymentMethod::Assist,
        PaymentMethod::Convoke,
        PaymentMethod::Delve,
        PaymentMethod::Improvise,
        PaymentMethod::Waterbend,
    ];
    for _ in 0..3000 {
        let remaining = ManaComponent {
            generic: below(&mut rng, 4),
            green: below(&mut rng, 2),
            blue: below(&mut rng, 2),
            ..ManaComponent::default()
        };
        let method = methods[idx(&mut rng, methods.len())];
        let n = below(&mut rng, 6);
        let uses: Vec<MethodUse> = (0..n)
            .map(|_| {
                let colors: Vec<Color> = Color::ALL
                    .into_iter()
                    .filter(|_| below(&mut rng, 2) == 0)
                    .collect();
                let pays = if below(&mut rng, 2) == 0 {
                    Pays::Generic
                } else {
                    Pays::Color(Color::ALL[idx(&mut rng, Color::ALL.len())])
                };
                MethodUse {
                    object: ObjectId::new(below(&mut rng, 4)),
                    colors,
                    pays,
                }
            })
            .collect();
        if let Ok(out) = apply_method(method, &uses, &remaining) {
            assert_eq!(out.total(), remaining.total() - len64(&uses));
            assert!(out.generic <= remaining.generic);
        }
        if let Ok(out) = apply_assist(below(&mut rng, 6), &remaining) {
            assert!(out.total() <= remaining.total());
        }
    }
}
