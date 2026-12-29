// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the cost and cast-modifying keyword macros (REQ-DSL-014; REQ-CAST-001 and
// REQ-CORE-007 for the seams they feed). One behavioural test per macro through the real
// registry (`KeywordRegistry::with_costs`), comparing every generated ability with its exact
// wire form; combinations of an alternative cost with additional costs through the real
// CR 601.2f calculator (`casting::determine_total_cost`); the cost-choice check (CR 118.9a,
// 601.2b) and the spell history record (CR 601.2i, 400.7d, 607.2i); then the registry,
// vocabulary, parameter, multiplicity, determinism and hostile-input tests. Synthetic keyword
// instances on synthetic cards with neutral ids only (R5: no card data).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::ability::{AbilityAST, CostAST, RuleKind, RuleModification};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::expr::{PredicateAST, ValueExpressionAST};
use fineprint_dsl::mana::ManaCostDSL;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    AdditionalPayment, COMBAT_IDS, COST_IDS, CostChoiceError, CostKind, EVERGREEN_IDS, Expansion,
    KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, check_cost_choice, cost_kind,
    paid_times, record_spell_history, register_combat, register_costs, register_evergreen,
    was_cast_with,
};
use crate::casting::{CostBasis, ManaPart, ReductionStep, determine_total_cost};
use crate::layers::{CostStages, RuleEntry};
use crate::memory::{Memory, SpellHistory};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.spell_2_2";

/// The expansion of `keyword` with `params` by the evergreen + combat + cost registry; panics on
/// an error (test helper).
fn cx(keyword: &str, params: Value) -> Expansion {
    KeywordRegistry::with_costs()
        .expand(&kw(CARD, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The error of expanding `keyword` with `params`; panics if it expands.
fn cerr(keyword: &str, params: Value) -> KeywordError {
    match KeywordRegistry::with_costs().expand(&kw(CARD, keyword, params.clone())) {
        Ok(_) => panic!("{keyword} {params} should not expand"),
        Err(e) => e,
    }
}

/// The ability id of the `n`-th generated ability.
fn id(n: usize) -> String {
    format!("{CARD}.a0.k{n}")
}

/// A mana cost list in CostAST wire form.
fn mana(text: &str) -> Value {
    json!([{"cost": "PAY_MANA", "mana": text}])
}

/// The test cost of most macros.
fn c() -> Value {
    mana("{1}{R}")
}

/// `{"ref":"SELF"}`.
fn s() -> Value {
    json!({"ref": "SELF"})
}

/// "Its [key] cost was paid".
fn paid(key: &str) -> Value {
    json!({"pred": "COMPARE", "cmp": "GE", "lhs": {"MEMORY": format!("costPaid.{key}")},
           "rhs": {"LITERAL": 1}})
}

/// A STATIC ability `n` with one RULE effect `rule` (members besides `type`).
fn static_rule(n: usize, rule: Value) -> Value {
    let mut r = rule;
    r["type"] = json!("RULE");
    json!({"abilityId": id(n), "kind": "STATIC", "effects": [r]})
}

/// "When this permanent enters, if its [key] cost was paid, `effect`".
fn enters_if_paid(n: usize, key: &str, effect: Value) -> Value {
    json!({"abilityId": id(n), "kind": "TRIGGERED",
           "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": s()}},
           "interveningIf": paid(key), "effect": effect})
}

/// The REPLACEMENT "exile instead of leaving the stack" gated on `key`.
fn leave_stack_exile(n: usize, key: &str) -> Value {
    json!({"abilityId": id(n), "kind": "REPLACEMENT", "condition": paid(key),
           "match": {"event": "ZONE_CHANGE", "filters": {"from": "STACK"}, "affected": s()},
           "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "EXILE"}}]})
}

/// The one-shot delayed trigger at the next end step, capturing SELF as `var`.
fn next_end_step(var: &str, effect: Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER",
           "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": {"players": "ALL_PLAYERS"}},
           "effect": [effect], "captures": {var: s()}, "oneShot": true})
}

/// Asserts the expansion is exactly `expected` (wire form of each ability, in order), has no
/// facts, encodes canonically and decodes back equal (REQ-DSL-014).
fn assert_expansion(e: &Expansion, expected: &[Value]) {
    assert_eq!(e.facts, KeywordFacts::default(), "no macro sets a fact");
    let got: Vec<Value> = e
        .abilities
        .iter()
        .map(|a| serde_json::to_value(a).expect("encode"))
        .collect();
    assert_eq!(got.len(), expected.len(), "{got:#?}");
    for (g, x) in got.iter().zip(expected) {
        assert_eq!(g, x);
    }
    for (n, a) in e.abilities.iter().enumerate() {
        assert_eq!(a.base().ability_id, id(n), "ids .k0, .k1, ...");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST =
            serde_json::from_value(serde_json::to_value(a).expect("encode")).expect("decode");
        assert_eq!(&back, a);
    }
}

/// The registered macro's multiplicity is Independent (REQ-DSL-014).
fn assert_independent(keyword: &str) {
    let r = KeywordRegistry::with_costs();
    let m = r.get(keyword).expect("registered");
    assert_eq!(m.multiplicity, Multiplicity::Independent, "{keyword}");
}

// ---------------------------------------------------------------------------------------------
// One behavioural test per macro (pinned skeleton and exact wire form)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 702.27a: buyback is an optional additional cost and a replacement that puts
/// the resolving spell into its owner's hand instead of the graveyard if it was paid.
#[test]
fn req_dsl_014_buyback_expansion() {
    let e = cx("BUYBACK", json!({"cost": c()}));
    assert_expansion(
        &e,
        &[
            static_rule(
                0,
                json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "BUYBACK", "objects": s(),
                       "cost": c(), "optional": true}),
            ),
            json!({"abilityId": id(1), "kind": "REPLACEMENT", "condition": paid("buyback"),
                   "match": {"event": "ZONE_CHANGE", "affected": s(),
                             "filters": {"from": "STACK", "to": "GRAVEYARD", "resolving": true}},
                   "replaceWith": [{"op": "MODIFY_EVENT", "set": {"to": "HAND"}}]}),
        ],
    );
    assert_eq!(e.replacements().len(), 1);
    assert_independent("BUYBACK");
}

/// REQ-DSL-014; CR 702.33a, 702.33c, 702.33d: kicker is an optional additional cost; with
/// `multi` (multikicker) it is repeatable; nothing else is generated.
#[test]
fn req_dsl_014_kicker_and_multikicker_expansion() {
    for (params, repeatable) in [
        (json!({"cost": c()}), false),
        (json!({"cost": c(), "multi": false}), false),
        (json!({"cost": c(), "multi": true}), true),
    ] {
        assert_expansion(
            &cx("KICKER", params),
            &[static_rule(
                0,
                json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "KICKER", "objects": s(),
                       "cost": c(), "optional": true, "repeatable": repeatable}),
            )],
        );
    }
    assert_independent("KICKER");
}

/// REQ-DSL-014; CR 702.153a: casualty N is an optional sacrifice of a creature with power N or
/// greater, and a cast trigger copying the spell if it was paid.
#[test]
fn req_dsl_014_casualty_expansion() {
    let e = cx("CASUALTY", json!({"n": 2}));
    let sac = json!([{"cost": "SACRIFICE", "count": {"LITERAL": 1},
                      "selector": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                          {"pred": "IS_CREATURE"},
                          {"pred": "POWER", "cmp": "GE", "value": {"LITERAL": 2}}]}}]);
    assert_expansion(
        &e,
        &[
            static_rule(
                0,
                json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "CASUALTY", "objects": s(),
                       "cost": sac, "optional": true}),
            ),
            json!({"abilityId": id(1), "kind": "TRIGGERED",
                   "trigger": {"mode": "EVENT", "event": {"kind": "CAST", "subject": s()}},
                   "interveningIf": paid("casualty"),
                   "effect": [{"op": "COPY_SPELL_OR_ABILITY", "objects": s(),
                               "newTargets": true}]}),
        ],
    );
    assert_independent("CASUALTY");
}

/// REQ-DSL-014; CR 702.157a: squad is a repeatable optional additional cost and an ETB trigger
/// creating one token copy per payment.
#[test]
fn req_dsl_014_squad_expansion() {
    assert_expansion(
        &cx("SQUAD", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "SQUAD", "objects": s(),
                       "cost": c(), "optional": true, "repeatable": true}),
            ),
            enters_if_paid(
                1,
                "squad",
                json!([{"op": "REPEAT", "times": {"MEMORY": "costPaid.squad"},
                        "body": [{"op": "CREATE_COPY_TOKEN", "of": s()}]}]),
            ),
        ],
    );
    assert_independent("SQUAD");
}

/// REQ-DSL-014; CR 702.166a: bargain is an optional sacrifice of an artifact, enchantment or
/// token; nothing else is generated.
#[test]
fn req_dsl_014_bargain_expansion() {
    let sac = json!([{"cost": "SACRIFICE", "count": {"LITERAL": 1},
                      "selector": {"zones": ["BATTLEFIELD"], "op": "OR", "conditions": [
                          {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}},
                          {"pred": "HAS_CARD_TYPE", "value": {"name": "Enchantment"}},
                          {"pred": "IS_TOKEN"}]}}]);
    assert_expansion(
        &cx("BARGAIN", Value::Null),
        &[static_rule(
            0,
            json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "BARGAIN", "objects": s(),
                   "cost": sac, "optional": true}),
        )],
    );
    assert_independent("BARGAIN");
}

/// REQ-DSL-014; CR 702.174a, 702.174b, 702.174d-i: gift chooses an opponent as an optional
/// additional cost; on a permanent, an ETB trigger gives the chosen player the gift.
#[test]
fn req_dsl_014_gift_expansion_every_kind() {
    let chosen = json!({"ref": "CHOSEN", "key": "gift"});
    let creature = |sub: &str, pt: i64| {
        json!({"cardTypes": ["Creature"], "subtypes": [sub], "colors": ["blue"],
               "power": pt, "toughness": pt})
    };
    let effects = [
        (
            "FOOD",
            json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": "Food"}),
        ),
        (
            "CARD",
            json!({"op": "DRAW", "player": chosen, "count": {"LITERAL": 1}}),
        ),
        (
            "TAPPED_FISH",
            json!({"op": "CREATE_TOKEN", "inline": creature("Fish", 1),
                   "count": {"LITERAL": 1}, "modifiers": {"tapped": true}, "controller": chosen}),
        ),
        (
            "EXTRA_TURN",
            json!({"op": "NATIVE_EFFECT", "id": "native.turn.extra_turn", "version": 1,
                   "params": {"player": chosen}}),
        ),
        (
            "TREASURE",
            json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": "Treasure"}),
        ),
        (
            "OCTOPUS",
            json!({"op": "CREATE_TOKEN", "inline": creature("Octopus", 8),
                   "count": {"LITERAL": 1}, "controller": chosen}),
        ),
    ];
    for (kind, effect) in effects {
        let k0 = static_rule(
            0,
            json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "GIFT", "objects": s(),
                   "optional": true, "chooseOpponent": true, "gift": kind}),
        );
        // An instant or sorcery: only the cost (seam gap 5, CR 702.174j).
        assert_expansion(
            &cx("GIFT", json!({"kind": kind})),
            std::slice::from_ref(&k0),
        );
        assert_expansion(
            &cx("GIFT", json!({"kind": kind, "permanent": false})),
            std::slice::from_ref(&k0),
        );
        assert_expansion(
            &cx("GIFT", json!({"kind": kind, "permanent": true})),
            &[k0, enters_if_paid(1, "gift", json!([effect]))],
        );
    }
    assert_independent("GIFT");
}

/// REQ-DSL-014; CR 702.175a: offspring is an optional additional cost and an ETB trigger
/// creating a 1/1 token copy if it was paid.
#[test]
fn req_dsl_014_offspring_expansion() {
    assert_expansion(
        &cx("OFFSPRING", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "OFFSPRING", "objects": s(),
                       "cost": c(), "optional": true}),
            ),
            enters_if_paid(
                1,
                "offspring",
                json!([{"op": "CREATE_COPY_TOKEN", "of": s(),
                        "except": {"power": 1, "toughness": 1}}]),
            ),
        ],
    );
    assert_independent("OFFSPRING");
}

/// REQ-DSL-014; CR 702.42a: entwine is an optional additional cost to choose all modes.
#[test]
fn req_dsl_014_entwine_expansion() {
    assert_expansion(
        &cx("ENTWINE", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "ENTWINE", "objects": s(),
                   "cost": c(), "optional": true, "allModes": true}),
        )],
    );
    assert_independent("ENTWINE");
}

/// REQ-DSL-014; CR 702.120a: escalate is a non-optional cost per mode beyond the first.
#[test]
fn req_dsl_014_escalate_expansion() {
    assert_expansion(
        &cx("ESCALATE", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "ESCALATE", "objects": s(),
                   "cost": c(), "optional": false, "perExtraMode": true}),
        )],
    );
    assert_independent("ESCALATE");
}

/// REQ-DSL-014; CR 702.172a: spree prices the chosen modes; no cost of its own.
#[test]
fn req_dsl_014_spree_expansion() {
    assert_expansion(
        &cx("SPREE", Value::Null),
        &[static_rule(
            0,
            json!({"kind": "ADDITIONAL_COST_REQUIRE", "keyword": "SPREE", "objects": s(),
                   "optional": false, "modeCosts": true}),
        )],
    );
    assert_independent("SPREE");
}

/// REQ-DSL-014; CR 702.34a: flashback is an alternative cost from the graveyard for instants and
/// sorceries, and an exile-instead replacement on leaving the stack if it was paid.
#[test]
fn req_dsl_014_flashback_expansion() {
    let granted = cx("FLASHBACK", json!({"costFromMana":true}));
    assert_eq!(granted.rules()[0].params["costFromMana"], true);
    assert!(granted.rules()[0].cost.is_none());
    cerr("FLASHBACK", json!({"costFromMana":true,"cost":c()}));
    cerr("FLASHBACK", json!({"costFromMana":false}));
    cerr(
        "FLASHBACK",
        json!({"cost":c(),"discountByGreatestManaValue":{"zones":["HAND"]}}),
    );
    let e = cx("FLASHBACK", json!({"cost": c()}));
    assert_expansion(
        &e,
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "FLASHBACK", "objects": s(),
                       "cost": c(), "from": ["GRAVEYARD"], "spellTypes": ["Instant", "Sorcery"]}),
            ),
            leave_stack_exile(1, "flashback"),
        ],
    );
    assert_independent("FLASHBACK");
}

/// REQ-DSL-014; CR 702.35a, 702.35b: madness exiles a discarded card instead, then its owner may
/// cast it for the madness cost or puts it into the graveyard.
#[test]
fn req_dsl_014_madness_expansion() {
    assert_expansion(
        &cx("MADNESS", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "MADNESS", "objects": s(),
                       "cost": c(), "from": ["EXILE"]}),
            ),
            json!({"abilityId": id(1), "kind": "REPLACEMENT",
                   "match": {"event": "DISCARDED", "affected": s()},
                   "replaceWith": [{"op": "MODIFY_EVENT",
                                    "set": {"to": "EXILE", "madness": true}}]}),
            json!({"abilityId": id(2), "kind": "TRIGGERED",
                   "trigger": {"mode": "EVENT", "event": {"kind": "EXILED", "subject": s(),
                                                          "filters": {"madness": true}}},
                   "effect": [
                       {"op": "MAY", "player": {"ref": "OWNER"},
                        "body": [{"op": "CAST_FROM", "objects": s(), "altCost": c()}]},
                       {"op": "IF",
                        "cond": {"pred": "COMPARE", "cmp": "GE",
                                 "lhs": {"COUNT": {"zones": ["EXILE"], "pred": "SAME_AS",
                                                   "ref": "SELF"}},
                                 "rhs": {"LITERAL": 1}},
                        "then": [{"op": "MOVE", "objects": s(), "toZone": "GRAVEYARD"}]}]}),
        ],
    );
    assert_independent("MADNESS");
}

/// REQ-DSL-014; CR 702.74a: evoke is an alternative cost (no zone restriction) and an ETB
/// sacrifice if it was paid.
#[test]
fn req_dsl_014_evoke_expansion() {
    assert_expansion(
        &cx("EVOKE", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "EVOKE", "objects": s(),
                       "cost": c()}),
            ),
            enters_if_paid(
                1,
                "evoke",
                json!([{"op": "SACRIFICE", "player": {"ref": "CONTROLLER"}, "selector": s(),
                        "count": {"LITERAL": 1}}]),
            ),
        ],
    );
    assert_independent("EVOKE");
}

/// REQ-DSL-014; CR 702.96a, 702.96b: overload is an alternative cost that needs no targets.
#[test]
fn req_dsl_014_overload_expansion() {
    assert_expansion(
        &cx("OVERLOAD", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ALT_COST_GRANT", "keyword": "OVERLOAD", "objects": s(), "cost": c(),
                   "noTargets": true}),
        )],
    );
    assert_independent("OVERLOAD");
}

/// REQ-DSL-014; CR 702.103a: bestow is an alternative cost cast bestowed.
#[test]
fn req_dsl_014_bestow_expansion() {
    assert_expansion(
        &cx("BESTOW", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ALT_COST_GRANT", "keyword": "BESTOW", "objects": s(), "cost": c(),
                   "castMode": "BESTOW"}),
        )],
    );
    assert_independent("BESTOW");
}

/// REQ-DSL-014; CR 702.109a, 608.3g: dash is an alternative cost, a return to hand at the next
/// end step and haste while it was paid.
#[test]
fn req_dsl_014_dash_expansion() {
    let e = cx("DASH", json!({"cost": c()}));
    assert_expansion(
        &e,
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "DASH", "objects": s(), "cost": c()}),
            ),
            enters_if_paid(
                1,
                "dash",
                json!([next_end_step(
                    "$dashPermanent",
                    json!({"op": "MOVE", "objects": {"ref": "BOUND", "var": "$dashPermanent"},
                           "toZone": "HAND"})
                )]),
            ),
            json!({"abilityId": id(2), "kind": "STATIC", "condition": paid("dash"),
                   "effects": [{"type": "RULE", "kind": "HASTE_AS_THOUGH", "keyword": "DASH",
                                "objects": s()}]}),
        ],
    );
    assert_eq!(e.rules()[1].kind, RuleKind::HasteAsThough);
    assert_independent("DASH");
}

/// REQ-DSL-014; CR 702.152a, 608.3g: blitz is an alternative cost, a sacrifice at the next end
/// step, haste and a dies-draw while it was paid.
#[test]
fn req_dsl_014_blitz_expansion() {
    assert_expansion(
        &cx("BLITZ", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "BLITZ", "objects": s(), "cost": c()}),
            ),
            enters_if_paid(
                1,
                "blitz",
                json!([next_end_step(
                    "$blitzPermanent",
                    json!({"op": "SACRIFICE", "player": {"ref": "CONTROLLER"},
                           "selector": {"ref": "BOUND", "var": "$blitzPermanent"},
                           "count": {"LITERAL": 1}})
                )]),
            ),
            json!({"abilityId": id(2), "kind": "STATIC", "condition": paid("blitz"),
                   "effects": [{"type": "RULE", "kind": "HASTE_AS_THOUGH", "keyword": "BLITZ",
                                "objects": s()}]}),
            json!({"abilityId": id(3), "kind": "TRIGGERED", "condition": paid("blitz"),
                   "trigger": {"mode": "EVENT",
                               "event": {"kind": "PUT_INTO_GRAVEYARD", "subject": s(),
                                         "filters": {"from": "BATTLEFIELD"}}},
                   "effect": [{"op": "DRAW", "player": {"ref": "CONTROLLER"},
                               "count": {"LITERAL": 1}}]}),
        ],
    );
    assert_independent("BLITZ");
}

/// REQ-DSL-014; CR 702.138a, 702.138c: escape is an alternative cost from the graveyard; with
/// `counters` it enters with them if it escaped. No exile rider (the baseline CR has none).
#[test]
fn req_dsl_014_escape_expansion_no_exile_rider() {
    let k0 = static_rule(
        0,
        json!({"kind": "ALT_COST_GRANT", "keyword": "ESCAPE", "objects": s(), "cost": c(),
               "from": ["GRAVEYARD"]}),
    );
    let plain = cx("ESCAPE", json!({"cost": c()}));
    assert_expansion(&plain, std::slice::from_ref(&k0));
    assert!(plain.replacements().is_empty(), "no exile rider");
    let with = cx(
        "ESCAPE",
        json!({"cost": c(), "counters": {"kind": "+1/+1", "count": 2}}),
    );
    assert_expansion(
        &with,
        &[
            k0,
            json!({"abilityId": id(1), "kind": "REPLACEMENT", "condition": paid("escape"),
                   "match": {"event": "ENTERS", "affected": s()},
                   "replaceWith": [{"op": "MODIFY_EVENT",
                                    "set": {"counterKind": "+1/+1", "counterCount": 2}}]}),
        ],
    );
    // The one replacement is about entering, not about leaving the stack.
    let r = with.replacements();
    assert_eq!(r.len(), 1);
    assert_ne!(
        serde_json::to_value(&r[0].matcher).expect("encode")["event"],
        json!("ZONE_CHANGE")
    );
    assert_independent("ESCAPE");
}

/// REQ-DSL-014; CR 702.143a, 702.143b: foretell is an alternative cost from exile for a foretold
/// card; the {2} special action is carried on the grant.
#[test]
fn req_dsl_014_foretell_expansion() {
    assert_expansion(
        &cx("FORETELL", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ALT_COST_GRANT", "keyword": "FORETELL", "objects": s(), "cost": c(),
                   "from": ["EXILE"], "requires": "FORETOLD", "afterTurnForetold": true,
                   "specialAction": {"action": "FORETELL", "cost": mana("{2}"),
                                     "from": ["HAND"], "timing": "YOUR_TURN",
                                     "faceDown": true}}),
        )],
    );
    assert_independent("FORETELL");
}

/// REQ-DSL-014; CR 702.146a: disturb is an alternative cost from the graveyard, cast
/// transformed. No exile rider (the baseline CR has none).
#[test]
fn req_dsl_014_disturb_expansion_no_exile_rider() {
    let e = cx("DISTURB", json!({"cost": c()}));
    assert_expansion(
        &e,
        &[static_rule(
            0,
            json!({"kind": "ALT_COST_GRANT", "keyword": "DISTURB", "objects": s(), "cost": c(),
                   "from": ["GRAVEYARD"], "castMode": "TRANSFORMED"}),
        )],
    );
    assert!(e.replacements().is_empty(), "no exile rider");
    assert_independent("DISTURB");
}

/// REQ-DSL-014; CR 702.173a: freerunning is an alternative cost with a combat-damage condition.
#[test]
fn req_dsl_014_freerunning_expansion() {
    assert_expansion(
        &cx("FREERUNNING", json!({"cost": c()})),
        &[static_rule(
            0,
            json!({"kind": "ALT_COST_GRANT", "keyword": "FREERUNNING", "objects": s(),
                   "cost": c(), "requires": "COMBAT_DAMAGE_BY_ASSASSIN_OR_LEADER"}),
        )],
    );
    assert_independent("FREERUNNING");
}

/// REQ-DSL-014; CR 702.176a: impending is an alternative cost, enters with N time counters, is
/// not a creature while it has one, and removes one at the beginning of your end step.
#[test]
fn req_dsl_014_impending_expansion() {
    let gate = json!({"op": "AND", "conditions": [
        paid("impending"),
        {"pred": "COMPARE", "cmp": "GE",
         "lhs": {"ATTR": {"ref": "SELF", "attr": {"COUNTERS": "time"}}},
         "rhs": {"LITERAL": 1}}]});
    assert_expansion(
        &cx("IMPENDING", json!({"n": 4, "cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "IMPENDING", "objects": s(),
                       "cost": c()}),
            ),
            json!({"abilityId": id(1), "kind": "REPLACEMENT", "condition": paid("impending"),
                   "match": {"event": "ENTERS", "affected": s()},
                   "replaceWith": [{"op": "MODIFY_EVENT",
                                    "set": {"counterKind": "time", "counterCount": 4}}]}),
            json!({"abilityId": id(2), "kind": "STATIC", "condition": gate,
                   "effects": [{"type": "CHAR", "layer": "4", "affected": s(),
                                "modification": {"op": "REMOVE_CARD_TYPES",
                                                 "cardTypes": ["Creature"]}}]}),
            json!({"abilityId": id(3), "kind": "TRIGGERED",
                   "trigger": {"mode": "PHASE_STEP", "step": "END",
                               "whose": {"ref": "CONTROLLER"}},
                   "interveningIf": gate,
                   "effect": [{"op": "REMOVE_COUNTERS", "objects": s(), "kind": "time",
                               "count": {"LITERAL": 1}}]}),
        ],
    );
    assert_independent("IMPENDING");
}

/// REQ-DSL-014; CR 702.180a, 702.180b: harmonize is an alternative cost from the graveyard with
/// up to one creature tapped, a generic reduction equal to its power, and an exile-instead
/// replacement.
#[test]
fn req_dsl_014_harmonize_expansion() {
    let e = cx("HARMONIZE", json!({"cost": c()}));
    assert_expansion(
        &e,
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "HARMONIZE", "objects": s(),
                       "cost": c(), "from": ["GRAVEYARD"], "tapUpToOneCreature": true}),
            ),
            static_rule(
                1,
                json!({"kind": "COST_REDUCTION", "keyword": "HARMONIZE", "objects": s(),
                       "onlyWithAlternative": "HARMONIZE",
                       "genericAmount": {"MATH": {"op": "MAX",
                                                  "lhs": {"MEMORY": "harmonize.tappedPower"},
                                                  "rhs": {"LITERAL": 0}}}}),
            ),
            leave_stack_exile(2, "harmonize"),
        ],
    );
    assert_independent("HARMONIZE");
}

/// REQ-DSL-014; CR 702.185a, 702.185b, 608.3g: warp is an alternative cost from the hand, an exile
/// at the next end step, and a cast permission from exile after this turn.
#[test]
fn req_dsl_014_warp_expansion() {
    assert_expansion(
        &cx("WARP", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "WARP", "objects": s(), "cost": c(),
                       "from": ["HAND"]}),
            ),
            enters_if_paid(
                1,
                "warp",
                json!([next_end_step(
                    "$warpPermanent",
                    json!({"op": "MOVE", "objects": {"ref": "BOUND", "var": "$warpPermanent"},
                           "toZone": "EXILE"})
                )]),
            ),
            static_rule(
                2,
                json!({"kind": "CAST_PERMISSION", "keyword": "WARP", "objects": s(),
                       "from": ["EXILE"], "afterTurnEnded": true, "requires": "WARPED"}),
            ),
        ],
    );
    assert_independent("WARP");
}

/// REQ-DSL-014; CR 702.170a, 702.170b, 702.170d: plot is a special action carried on a grant to
/// cast the plotted card from exile without paying its mana cost, plus a sorcery-timed cast
/// permission after the turn it became plotted.
#[test]
fn req_dsl_014_plot_expansion() {
    assert_expansion(
        &cx("PLOT", json!({"cost": c()})),
        &[
            static_rule(
                0,
                json!({"kind": "ALT_COST_GRANT", "keyword": "PLOT", "objects": s(),
                       "withoutMana": true, "from": ["EXILE"], "requires": "PLOTTED",
                       "specialAction": {"action": "PLOT", "cost": c(), "from": ["HAND"],
                                         "timing": "SORCERY"}}),
            ),
            static_rule(
                1,
                json!({"kind": "CAST_PERMISSION", "keyword": "PLOT", "objects": s(),
                       "from": ["EXILE"], "timing": "SORCERY", "afterTurnBecamePlotted": true,
                       "requires": "PLOTTED"}),
            ),
        ],
    );
    assert_independent("PLOT");
}

/// REQ-DSL-014; CR 107.3a: a cost with X is copied verbatim, unevaluated.
#[test]
fn req_dsl_014_cost_with_x_stays_unevaluated() {
    let x = json!([{"cost": "PAY_MANA", "mana": "{X}{R}"},
                   {"cost": "PAY_LIFE", "amount": "X"}]);
    let e = cx("KICKER", json!({"cost": x}));
    let rule = serde_json::to_value(e.rules()[0]).expect("encode");
    assert_eq!(rule["cost"], x);
}

// ---------------------------------------------------------------------------------------------
// Combinations through the CR 601.2f calculator
// ---------------------------------------------------------------------------------------------

/// The `cost` member of the first RULE of `keyword`'s expansion with `params`.
fn rule_cost(keyword: &str, params: Value) -> Vec<CostAST> {
    cx(keyword, params).rules()[0]
        .cost
        .clone()
        .unwrap_or_else(|| panic!("{keyword} has a cost"))
}

/// A cost basis from a cost list: its first PAY_MANA (if any) is the mana part, the other items
/// stay in order.
fn basis(costs: &[CostAST]) -> CostBasis {
    let mut mana_cost = None;
    let mut other = Vec::new();
    for item in costs {
        match item {
            CostAST::PayMana { mana } if mana_cost.is_none() => mana_cost = Some(mana.clone()),
            _ => other.push(item.clone()),
        }
    }
    match mana_cost {
        Some(m) => CostBasis::from_mana_cost(Some(&m), None, &[], other).expect("basis"),
        None => CostBasis::free(other),
    }
}

/// The payable mana part of `text`.
fn mana_part(text: &str) -> ManaPart {
    let m = ManaCostDSL::parse(text).expect("mana");
    CostBasis::from_mana_cost(Some(&m), None, &[], vec![])
        .expect("basis")
        .mana
}

/// A COST_REDUCTION entry reducing `text` (the instantiated harmonize reduction).
fn reduction(n: u64, text: &str) -> RuleEntry {
    let mut m = RuleModification::new(RuleKind::CostReduction);
    m.cost = Some(vec![CostAST::PayMana {
        mana: ManaCostDSL::parse(text).expect("mana"),
    }]);
    RuleEntry {
        id: EffectId::new(n),
        players: BTreeSet::from([PlayerId::new(1)]),
        controller: PlayerId::new(1),
        source: Some(ObjectId::new(10)),
        timestamp: Timestamp::new(n),
        modification: m,
    }
}

/// REQ-DSL-014, REQ-CAST-001; CR 601.2f, 118.8, 118.8d, 118.9, 118.9d: every alternative cost
/// (taken from its macro) plus additional costs (taken from theirs: kicker once and three times
/// as multikicker, buyback, squad twice, casualty, bargain) locks in as the alternative's mana
/// plus every additional mana, with the non-mana items appended in order.
#[test]
fn req_dsl_014_alternative_plus_additional_costs_total() {
    let alt_cost = json!([{"cost": "PAY_MANA", "mana": "{2}{U}"},
                          {"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}]);
    let kicker = rule_cost("KICKER", json!({"cost": mana("{1}{G}")}));
    let multikicker = rule_cost("KICKER", json!({"cost": mana("{1}"), "multi": true}));
    let buyback = rule_cost("BUYBACK", json!({"cost": mana("{3}")}));
    let squad = rule_cost("SQUAD", json!({"cost": mana("{2}")}));
    let casualty = rule_cost("CASUALTY", json!({"n": 3}));
    let bargain = rule_cost("BARGAIN", Value::Null);
    let alternatives = [
        ("FLASHBACK", json!({"cost": alt_cost})),
        ("EVOKE", json!({"cost": alt_cost})),
        ("DASH", json!({"cost": alt_cost})),
        ("WARP", json!({"cost": alt_cost})),
        ("HARMONIZE", json!({"cost": alt_cost})),
        ("FREERUNNING", json!({"cost": alt_cost})),
        ("IMPENDING", json!({"cost": alt_cost, "n": 2})),
    ];
    let stages = CostStages::default();
    for (alt, params) in alternatives {
        let base = basis(&rule_cost(alt, params));
        let additional = vec![
            basis(&kicker),
            basis(&multikicker),
            basis(&multikicker),
            basis(&multikicker),
            basis(&buyback),
            basis(&squad),
            basis(&squad),
            basis(&casualty),
            basis(&bargain),
        ];
        let locked = determine_total_cost(&base, &additional, &stages, &[]).expect("total");
        // {2}{U} + {1}{G} + 3 x {1} + {3} + 2 x {2} = {13}{U}{G}.
        assert_eq!(*locked.mana(), mana_part("{13}{U}{G}"), "{alt}");
        let mut other = vec![CostAST::PayLife {
            amount: ValueExpressionAST::Literal(2),
        }];
        other.extend(casualty.iter().cloned());
        other.extend(bargain.iter().cloned());
        assert_eq!(locked.other(), other.as_slice(), "{alt}");
        // The alternative alone is the alternative's cost (CR 118.9c: not the mana cost).
        let alone = determine_total_cost(&base, &[], &stages, &[]).expect("total");
        assert_eq!(*alone.mana(), mana_part("{2}{U}"), "{alt}");
    }
    // PLOT: cast without paying its mana cost, a free basis ({0}) plus the additional costs.
    let plot = cx("PLOT", json!({"cost": mana("{1}{R}")}));
    assert!(plot.rules()[0].cost.is_none(), "plot grants no mana cost");
    let locked = determine_total_cost(
        &CostBasis::free(vec![]),
        &[basis(&kicker), basis(&squad), basis(&bargain)],
        &stages,
        &[],
    )
    .expect("total");
    assert_eq!(*locked.mana(), mana_part("{3}{G}"));
    assert_eq!(locked.other(), bargain.as_slice());
    let free = determine_total_cost(&CostBasis::free(vec![]), &[], &stages, &[]).expect("total");
    assert_eq!(*free.mana(), mana_part("{0}"));
}

/// REQ-DSL-014, REQ-CAST-001; CR 702.180a, 601.2f, 118.9d: the harmonize reduction (instantiated
/// for a tapped creature of power 2) reduces generic mana and never below {0}; with no creature
/// tapped the reduction is 0.
#[test]
fn req_dsl_014_harmonize_reduction_never_below_zero() {
    let alt = |text: &str| basis(&rule_cost("HARMONIZE", json!({"cost": mana(text)})));
    let stages = CostStages {
        reductions: vec![reduction(1, "{2}")],
        ..CostStages::default()
    };
    let step = [ReductionStep {
        id: EffectId::new(1),
        hybrid_halves: vec![],
    }];
    let reduced = determine_total_cost(&alt("{4}{G}"), &[], &stages, &step).expect("total");
    assert_eq!(*reduced.mana(), mana_part("{2}{G}"));
    let floor = determine_total_cost(&alt("{1}"), &[], &stages, &step).expect("total");
    assert_eq!(*floor.mana(), mana_part("{0}"));
    // With a kicker added, the reduction applies to the total (CR 118.9d).
    let kicker = rule_cost("KICKER", json!({"cost": mana("{1}")}));
    let kicked =
        determine_total_cost(&alt("{1}"), &[basis(&kicker)], &stages, &step).expect("total");
    assert_eq!(*kicked.mana(), mana_part("{0}"));
    // No creature tapped: no reduction entry, or one of {0}.
    let none =
        determine_total_cost(&alt("{4}{G}"), &[], &CostStages::default(), &[]).expect("total");
    assert_eq!(*none.mana(), mana_part("{4}{G}"));
    let zero = CostStages {
        reductions: vec![reduction(2, "{0}")],
        ..CostStages::default()
    };
    let zero_step = [ReductionStep {
        id: EffectId::new(2),
        hybrid_halves: vec![],
    }];
    let same = determine_total_cost(&alt("{4}{G}"), &[], &zero, &zero_step).expect("total");
    assert_eq!(*same.mana(), mana_part("{4}{G}"));
}

// ---------------------------------------------------------------------------------------------
// Cost choices (CR 118.9a, 601.2b, 118.8a)
// ---------------------------------------------------------------------------------------------

/// The alternative-cost keywords.
const ALTERNATIVES: [&str; 15] = [
    "BESTOW",
    "BLITZ",
    "DASH",
    "DISTURB",
    "ESCAPE",
    "EVOKE",
    "FLASHBACK",
    "FORETELL",
    "FREERUNNING",
    "HARMONIZE",
    "IMPENDING",
    "MADNESS",
    "OVERLOAD",
    "PLOT",
    "WARP",
];

/// The additional-cost keywords.
const ADDITIONALS: [&str; 8] = [
    "BARGAIN",
    "BUYBACK",
    "CASUALTY",
    "ENTWINE",
    "GIFT",
    "KICKER",
    "OFFSPRING",
    "SQUAD",
];

/// One payment of `keyword`, `times` times.
fn pay(keyword: &str, times: u64) -> AdditionalPayment {
    AdditionalPayment {
        keyword: keyword.to_owned(),
        times,
    }
}

/// The repeatable keywords as pinned.
fn repeatable(k: &str) -> bool {
    matches!(k, "KICKER" | "SQUAD" | "ESCALATE" | "SPREE")
}

/// REQ-DSL-014; CR 601.2b, 118.8, 118.9: every cost id has its pinned kind; other ids none.
#[test]
fn req_dsl_014_cost_kind_classification() {
    for k in ALTERNATIVES {
        assert_eq!(cost_kind(k), Some(CostKind::Alternative), "{k}");
    }
    for k in ADDITIONALS {
        assert_eq!(cost_kind(k), Some(CostKind::Additional), "{k}");
    }
    for k in ["ESCALATE", "SPREE"] {
        assert_eq!(cost_kind(k), Some(CostKind::ModeCost), "{k}");
    }
    assert_eq!(ALTERNATIVES.len() + ADDITIONALS.len() + 2, COST_IDS.len());
    for k in COST_IDS {
        assert!(cost_kind(k).is_some(), "{k}");
    }
    for k in ["FLYING", "WARD", "kicker", "", "MULTIKICKER"] {
        assert_eq!(cost_kind(k), None, "{k}");
    }
}

/// REQ-DSL-014; CR 118.9a, 601.2b, 702.152b: two alternative costs are refused, listing every
/// id in input order, for every ordered pair (including two instances of one keyword).
#[test]
fn req_dsl_014_two_alternatives_rejected_every_pair() {
    for a in ALTERNATIVES {
        for b in ALTERNATIVES {
            assert_eq!(
                check_cost_choice(&[a, b], &[]),
                Err(CostChoiceError::MultipleAlternatives(vec![
                    a.to_owned(),
                    b.to_owned()
                ])),
                "{a}+{b}"
            );
        }
    }
    for (a, b) in [
        ("FLASHBACK", "EVOKE"),
        ("ESCAPE", "OVERLOAD"),
        ("DASH", "BLITZ"),
        ("BLITZ", "BLITZ"),
        ("WARP", "HARMONIZE"),
        ("IMPENDING", "FREERUNNING"),
    ] {
        assert_eq!(
            check_cost_choice(&[a, b], &[pay("KICKER", 1)]),
            Err(CostChoiceError::MultipleAlternatives(vec![
                a.to_owned(),
                b.to_owned()
            ]))
        );
    }
    assert_eq!(
        check_cost_choice(&["WARP", "DASH", "PLOT"], &[]),
        Err(CostChoiceError::MultipleAlternatives(vec![
            "WARP".to_owned(),
            "DASH".to_owned(),
            "PLOT".to_owned()
        ]))
    );
}

/// REQ-DSL-014; CR 118.8a, 118.9d: any alternative cost (or none) with any set of additional
/// costs is accepted; there is no other exclusion.
#[test]
fn req_dsl_014_alternative_with_additional_costs_accepted() {
    let all: Vec<AdditionalPayment> = ADDITIONALS.iter().map(|k| pay(k, 1)).collect();
    assert_eq!(check_cost_choice(&[], &[]), Ok(()));
    assert_eq!(check_cost_choice(&[], &all), Ok(()));
    for a in ALTERNATIVES {
        assert_eq!(check_cost_choice(&[a], &[]), Ok(()), "{a}");
        // Every subset of the additional costs (by bitmask).
        for mask in 0u32..(1 << ADDITIONALS.len()) {
            let subset: Vec<AdditionalPayment> = ADDITIONALS
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, k)| pay(k, 1))
                .collect();
            assert_eq!(check_cost_choice(&[a], &subset), Ok(()), "{a} {mask}");
        }
    }
    // Repeatable payments.
    assert_eq!(
        check_cost_choice(
            &["DASH"],
            &[
                pay("KICKER", 3),
                pay("SQUAD", 2),
                pay("ESCALATE", 2),
                pay("SPREE", 3)
            ]
        ),
        Ok(())
    );
    // Two instances of casualty (or offspring) are two entries (CR 702.153b, 702.175b).
    assert_eq!(
        check_cost_choice(
            &[],
            &[
                pay("CASUALTY", 1),
                pay("CASUALTY", 1),
                pay("OFFSPRING", 1),
                pay("OFFSPRING", 1)
            ]
        ),
        Ok(())
    );
}

/// REQ-DSL-014; CR 601.2b: each refusal of `check_cost_choice`, and the order of the checks.
#[test]
fn req_dsl_014_cost_choice_errors_and_order() {
    use CostChoiceError as E;
    assert_eq!(
        check_cost_choice(&["FLYING"], &[]),
        Err(E::UnknownKeyword("FLYING".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&[], &[pay("WARD", 1)]),
        Err(E::UnknownKeyword("WARD".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&["KICKER"], &[]),
        Err(E::NotAlternative("KICKER".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&["SPREE"], &[]),
        Err(E::NotAlternative("SPREE".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&[], &[pay("FLASHBACK", 1)]),
        Err(E::NotAdditional("FLASHBACK".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&[], &[pay("KICKER", 0)]),
        Err(E::ZeroTimes("KICKER".to_owned()))
    );
    for k in [
        "BARGAIN",
        "BUYBACK",
        "CASUALTY",
        "ENTWINE",
        "GIFT",
        "OFFSPRING",
    ] {
        assert_eq!(
            check_cost_choice(&[], &[pay(k, 2)]),
            Err(E::NotRepeatable {
                keyword: k.to_owned(),
                times: 2
            }),
            "{k}"
        );
    }
    // Order: unknown (even in `additional`) before not-alternative and multiple alternatives.
    assert_eq!(
        check_cost_choice(&["KICKER", "DASH", "BLITZ"], &[pay("NOPE", 0)]),
        Err(E::UnknownKeyword("NOPE".to_owned()))
    );
    // Not-alternative before multiple alternatives.
    assert_eq!(
        check_cost_choice(&["DASH", "KICKER"], &[]),
        Err(E::NotAlternative("KICKER".to_owned()))
    );
    // Multiple alternatives before not-additional, zero times and not-repeatable.
    assert_eq!(
        check_cost_choice(&["DASH", "BLITZ"], &[pay("WARP", 0), pay("GIFT", 2)]),
        Err(E::MultipleAlternatives(vec![
            "DASH".to_owned(),
            "BLITZ".to_owned()
        ]))
    );
    // Not-additional before zero times; zero times before not-repeatable (whole input).
    assert_eq!(
        check_cost_choice(&[], &[pay("GIFT", 0), pay("WARP", 1)]),
        Err(E::NotAdditional("WARP".to_owned()))
    );
    assert_eq!(
        check_cost_choice(&[], &[pay("GIFT", 2), pay("KICKER", 0)]),
        Err(E::ZeroTimes("KICKER".to_owned()))
    );
}

/// REQ-DSL-014; CR 118.9a, 601.2b (property): over bounded random selections of cost ids,
/// `check_cost_choice` accepts exactly the choices with at most one alternative (all ids known,
/// alternatives only among `alternative`, times in range).
#[test]
fn req_dsl_014_property_at_most_one_alternative() {
    let mut rng = Lcg(0x0072_0070);
    for _ in 0..3000 {
        let n_alt = rng.below(4);
        let alts: Vec<&str> = (0..n_alt).map(|_| rng.pick(&ALTERNATIVES)).collect();
        let adds: Vec<AdditionalPayment> = (0..rng.below(5))
            .map(|_| {
                let k = if rng.below(4) == 0 {
                    rng.pick(&["KICKER", "SQUAD", "ESCALATE", "SPREE"])
                } else {
                    rng.pick(&ADDITIONALS)
                };
                let times = if repeatable(k) { 1 + rng.below(4) } else { 1 };
                pay(k, times)
            })
            .collect();
        let result = check_cost_choice(&alts, &adds);
        assert_eq!(result.is_ok(), alts.len() <= 1, "{alts:?} {adds:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Spell history (CR 601.2i, 400.7d, 607.2i)
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014, REQ-CORE-007; CR 601.2i, 400.7d, 607.2i, 702.33d: kicked once and three times
/// (multikicker), gifted, buyback and squad counts are recorded; `x_value` and `mana_spent` are
/// untouched; the history round-trips through Memory.
#[test]
fn req_dsl_014_spell_history_additional_costs() {
    let mut h = SpellHistory {
        x_value: Some(3),
        mana_spent: BTreeMap::from([(("red".to_owned(), "nonsnow".to_owned()), 2)]),
        ..SpellHistory::default()
    };
    let before = h.clone();
    record_spell_history(
        &mut h,
        None,
        &[
            pay("KICKER", 3),
            pay("GIFT", 1),
            pay("BUYBACK", 1),
            pay("SQUAD", 2),
        ],
    );
    assert_eq!(paid_times(&h, "kicker"), 3);
    assert_eq!(paid_times(&h, "gift"), 1);
    assert_eq!(paid_times(&h, "buyback"), 1);
    assert_eq!(paid_times(&h, "squad"), 2);
    assert_eq!(paid_times(&h, "offspring"), 0);
    for k in ["kicker", "gift", "buyback", "squad"] {
        assert!(was_cast_with(&h, k), "{k}");
        assert_eq!(h.additional_costs.get(k), Some(&true), "{k}");
    }
    assert!(!was_cast_with(&h, "offspring"));
    assert_eq!(
        h.costs_paid,
        [
            "kicker", "kicker", "kicker", "gift", "buyback", "squad", "squad"
        ]
    );
    assert_eq!(h.x_value, before.x_value);
    assert_eq!(h.mana_spent, before.mana_spent);
    assert_eq!(h.cast_face, None);
    // Kicked once.
    let mut once = SpellHistory::default();
    record_spell_history(&mut once, None, &[pay("KICKER", 1)]);
    assert_eq!(paid_times(&once, "kicker"), 1);
    assert!(was_cast_with(&once, "kicker"));
    // Memory round trip (CR 400.7d).
    let mut m = Memory::default();
    m.set_spell_history(h.clone());
    assert_eq!(m.spell_history(), Some(&h));
}

/// REQ-DSL-014, REQ-CORE-007; CR 601.2i, 400.7d, 702.138b, 702.185c, 702.103a, 702.146a: the
/// alternative cost is a cost paid (not an additional cost); bestow and disturb set the cast
/// face, others leave it untouched.
#[test]
fn req_dsl_014_spell_history_alternative_costs() {
    for (alt, face) in [
        ("WARP", None),
        ("ESCAPE", None),
        ("BESTOW", Some("bestow")),
        ("DISTURB", Some("disturb")),
        ("FLASHBACK", None),
    ] {
        let key = alt.to_ascii_lowercase();
        let mut h = SpellHistory::default();
        record_spell_history(&mut h, Some(alt), &[]);
        assert_eq!(h.costs_paid, std::slice::from_ref(&key), "{alt}");
        assert!(h.additional_costs.is_empty(), "{alt}");
        assert_eq!(h.cast_face.as_deref(), face, "{alt}");
        assert_eq!(paid_times(&h, &key), 1);
        assert!(was_cast_with(&h, &key), "{alt}");
    }
    // An existing cast face is left alone by a non-face alternative.
    let mut h = SpellHistory {
        cast_face: Some("adventure".to_owned()),
        ..SpellHistory::default()
    };
    record_spell_history(&mut h, Some("WARP"), &[pay("KICKER", 1)]);
    assert_eq!(h.cast_face.as_deref(), Some("adventure"));
    assert_eq!(h.costs_paid, ["warp", "kicker"]);
    // A declared additional cost with no costs_paid entry still counts (CR 607.2i).
    let mut declared = SpellHistory::default();
    declared.additional_costs.insert("bargain".to_owned(), true);
    assert!(was_cast_with(&declared, "bargain"));
    assert_eq!(paid_times(&declared, "bargain"), 0);
    declared.additional_costs.insert("gift".to_owned(), false);
    assert!(!was_cast_with(&declared, "gift"));
    // Calling twice appends.
    let mut twice = SpellHistory::default();
    record_spell_history(&mut twice, Some("DASH"), &[]);
    record_spell_history(&mut twice, Some("DASH"), &[]);
    assert_eq!(paid_times(&twice, "dash"), 2);
}

/// REQ-DSL-014, REQ-CORE-007; R3: two histories built from the same payments in different orders
/// have equal (ordered) `additional_costs`.
#[test]
fn req_dsl_014_spell_history_order_independent_map() {
    let mut a = SpellHistory::default();
    let mut b = SpellHistory::default();
    record_spell_history(
        &mut a,
        Some("EVOKE"),
        &[pay("KICKER", 2), pay("BARGAIN", 1), pay("GIFT", 1)],
    );
    record_spell_history(
        &mut b,
        Some("EVOKE"),
        &[pay("GIFT", 1), pay("BARGAIN", 1), pay("KICKER", 2)],
    );
    assert_eq!(a.additional_costs, b.additional_costs);
    assert_eq!(
        a.additional_costs.keys().collect::<Vec<_>>(),
        ["bargain", "gift", "kicker"]
    );
    assert_ne!(a.costs_paid, b.costs_paid, "costs_paid keeps payment order");
}

// ---------------------------------------------------------------------------------------------
// Registry, vocabulary
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: COST_IDS is the 25 ids, ascending; `with_costs` is evergreen + combat + costs
/// with no duplicate; registering the family twice is `DuplicateMacro`; the families compose in
/// any order.
#[test]
fn req_dsl_014_cost_registry_composition() {
    let expected = [
        "BARGAIN",
        "BESTOW",
        "BLITZ",
        "BUYBACK",
        "CASUALTY",
        "DASH",
        "DISTURB",
        "ENTWINE",
        "ESCALATE",
        "ESCAPE",
        "EVOKE",
        "FLASHBACK",
        "FORETELL",
        "FREERUNNING",
        "GIFT",
        "HARMONIZE",
        "IMPENDING",
        "KICKER",
        "MADNESS",
        "OFFSPRING",
        "OVERLOAD",
        "PLOT",
        "SPREE",
        "SQUAD",
        "WARP",
    ];
    assert_eq!(COST_IDS, expected);
    let r = KeywordRegistry::with_costs();
    let mut all: Vec<&str> = EVERGREEN_IDS
        .iter()
        .chain(COMBAT_IDS)
        .chain(COST_IDS)
        .copied()
        .collect();
    all.sort_unstable();
    assert_eq!(r.ids(), all);
    assert_eq!(
        KeywordRegistry::with_combat().ids().len() + COST_IDS.len(),
        r.ids().len()
    );
    let mut twice = KeywordRegistry::new();
    register_costs(&mut twice).expect("first");
    assert_eq!(
        register_costs(&mut twice),
        Err(KeywordError::DuplicateMacro("BARGAIN".to_owned()))
    );
    let mut reversed = KeywordRegistry::new();
    register_costs(&mut reversed).expect("costs");
    register_combat(&mut reversed).expect("combat");
    register_evergreen(&mut reversed).expect("evergreen");
    assert_eq!(reversed.ids(), r.ids());
    // Unchanged constructors.
    assert!(KeywordRegistry::with_combat().get("KICKER").is_none());
    assert!(KeywordRegistry::evergreen().get("KICKER").is_none());
}

/// REQ-DSL-014; SRS 14.7: every cost macro is a RulesVocabulary keyword ability with the same
/// name and heading rule; its cr_rules are sub-rules of that heading; all are Independent.
#[test]
fn req_dsl_014_cost_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    let mut r = KeywordRegistry::new();
    register_costs(&mut r).expect("register");
    assert_eq!(r.ids(), COST_IDS);
    for m in r.iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(k.name, m.name, "{}", m.id);
        assert_eq!(k.rule_ref, m.cr_ref, "{}", m.id);
        assert!(!m.cr_rules.is_empty(), "{}", m.id);
        for rule in m.cr_rules {
            let rest = rule.strip_prefix(m.cr_ref).unwrap_or("");
            assert!(
                rest.len() == 1 && rest.chars().all(|ch| ch.is_ascii_lowercase()),
                "{} cites {rule}",
                m.id
            );
        }
        assert_eq!(m.multiplicity, Multiplicity::Independent, "{}", m.id);
    }
}

/// REQ-DSL-014; CR 702.33b, 702.152b, 702.157b: two instances of a cost keyword are independent:
/// `expand_all` keeps both, with distinct ability ids per instance.
#[test]
fn req_dsl_014_two_instances_are_independent() {
    let reg = KeywordRegistry::with_costs();
    let first = kw(CARD, "KICKER", json!({"cost": mana("{1}")}));
    let mut second = kw(CARD, "KICKER", json!({"cost": mana("{1}")}));
    second.base.ability_id = format!("{CARD}.a1");
    let e = reg.expand_all(&[first.clone(), second]).expect("expand");
    assert_eq!(e.abilities.len(), 2);
    let ids: Vec<&str> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.as_str())
        .collect();
    assert_eq!(ids, [format!("{CARD}.a0.k0"), format!("{CARD}.a1.k0")]);
    // Equal instances still both add: Independent.
    let same = reg.expand_all(&[first.clone(), first]).expect("expand");
    assert_eq!(same.abilities.len(), 2);
    for k in ["BLITZ", "SQUAD", "OFFSPRING", "CASUALTY"] {
        let p = if k == "CASUALTY" {
            json!({"n": 1})
        } else {
            json!({"cost": c()})
        };
        let one = cx(k, p.clone()).abilities.len();
        let inst = kw(CARD, k, p);
        let both = reg
            .expand_all(&[inst.clone(), inst])
            .expect("expand")
            .abilities
            .len();
        assert_eq!(both, 2 * one, "{k}");
    }
}

/// REQ-DSL-014: the instance's own condition is kept on the generated abilities and combined
/// with the "cost paid" gate.
#[test]
fn req_dsl_014_instance_condition_is_kept() {
    let mut k = kw(CARD, "DASH", json!({"cost": c()}));
    k.base.condition = Some(PredicateAST::IsCreature);
    let e = KeywordRegistry::with_costs().expand(&k).expect("expand");
    let k0 = serde_json::to_value(&e.abilities[0]).expect("encode");
    assert_eq!(k0["condition"], json!({"pred": "IS_CREATURE"}));
    let k2 = serde_json::to_value(&e.abilities[2]).expect("encode");
    assert_eq!(
        k2["condition"],
        json!({"op": "AND", "conditions": [{"pred": "IS_CREATURE"}, paid("dash")]})
    );
}

// ---------------------------------------------------------------------------------------------
// Parameter errors
// ---------------------------------------------------------------------------------------------

/// Whether `e` is a BadParam on `param`.
fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: p, .. } if p == param)
}

/// REQ-DSL-014; R12: missing, unknown and malformed `cost` parameters of every cost-taking macro.
#[test]
fn req_dsl_014_cost_param_errors() {
    let takes_cost: Vec<&str> = COST_IDS
        .iter()
        .copied()
        .filter(|k| !matches!(*k, "BARGAIN" | "CASUALTY" | "GIFT" | "SPREE"))
        .collect();
    assert_eq!(takes_cost.len(), 21);
    for k in takes_cost {
        let extra = if k == "IMPENDING" {
            json!({"n": 1})
        } else {
            json!({})
        };
        let with = |cost: Value| {
            let mut p = extra.clone();
            p["cost"] = cost;
            p
        };
        assert_eq!(
            cerr(k, extra.clone()),
            KeywordError::MissingParam {
                keyword: k.to_owned(),
                param: "cost".to_owned()
            },
            "{k}"
        );
        for bad in [
            Value::Null,
            json!({"cost": "PAY_MANA", "mana": "{1}"}),
            json!([]),
            json!([1]),
            json!([{"type": "PAY_LIFE", "amount": 3}]),
            json!("{1}"),
        ] {
            assert!(is_bad(&cerr(k, with(bad.clone())), "cost"), "{k} {bad}");
        }
        let mut unknown = with(c());
        unknown["bogus"] = json!(1);
        assert_eq!(
            cerr(k, unknown),
            KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "bogus".to_owned()
            },
            "{k}"
        );
    }
    for k in ["BARGAIN", "SPREE"] {
        assert_eq!(
            cerr(k, json!({"cost": c()})),
            KeywordError::UnknownParam {
                keyword: k.to_owned(),
                param: "cost".to_owned()
            }
        );
    }
}

/// REQ-DSL-014; R12: `n` (casualty, impending), `multi` (kicker), `kind`/`permanent` (gift) and
/// `counters` (escape) errors, including the bounds 0 and 2^53.
#[test]
fn req_dsl_014_other_param_errors() {
    for (k, base) in [
        ("CASUALTY", json!({})),
        ("IMPENDING", json!({"cost": mana("{1}")})),
    ] {
        assert_eq!(
            cerr(k, base.clone()),
            KeywordError::MissingParam {
                keyword: k.to_owned(),
                param: "n".to_owned()
            }
        );
        for bad in [
            json!(0),
            json!(-1),
            json!(9_007_199_254_740_992_u64),
            json!(1.5),
            json!("2"),
            Value::Null,
            json!(true),
            json!([1]),
        ] {
            let mut p = base.clone();
            p["n"] = bad.clone();
            assert!(is_bad(&cerr(k, p), "n"), "{k} {bad}");
        }
        let mut max = base.clone();
        max["n"] = json!(9_007_199_254_740_991_u64);
        assert!(
            KeywordRegistry::with_costs()
                .expand(&kw(CARD, k, max))
                .is_ok()
        );
    }
    for bad in [Value::Null, json!(1), json!("true"), json!({})] {
        assert!(
            is_bad(&cerr("KICKER", json!({"cost": c(), "multi": bad})), "multi"),
            "{bad}"
        );
    }
    assert_eq!(
        cerr("GIFT", json!({})),
        KeywordError::MissingParam {
            keyword: "GIFT".to_owned(),
            param: "kind".to_owned()
        }
    );
    for bad in [
        json!("food"),
        json!("FISH"),
        json!(""),
        Value::Null,
        json!(1),
        json!(["FOOD"]),
    ] {
        assert!(is_bad(&cerr("GIFT", json!({"kind": bad})), "kind"), "{bad}");
    }
    assert!(is_bad(
        &cerr("GIFT", json!({"kind": "FOOD", "permanent": "yes"})),
        "permanent"
    ));
    for bad in [
        Value::Null,
        json!(2),
        json!([]),
        json!({}),
        json!({"kind": "+1/+1"}),
        json!({"count": 1}),
        json!({"kind": "", "count": 1}),
        json!({"kind": 1, "count": 1}),
        json!({"kind": "+1/+1", "count": 0}),
        json!({"kind": "+1/+1", "count": 9_007_199_254_740_992_u64}),
        json!({"kind": "+1/+1", "count": "1"}),
        json!({"kind": "+1/+1", "count": 1, "extra": true}),
        json!({"kind": "EXILE", "count": 1}),
        json!({"kind": "\u{FFFF}", "count": 1}),
    ] {
        assert!(
            is_bad(
                &cerr("ESCAPE", json!({"cost": c(), "counters": bad})),
                "counters"
            ),
            "{bad}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Determinism and hostile input
// ---------------------------------------------------------------------------------------------

/// The sample instances of every macro.
fn samples() -> Vec<(&'static str, Value)> {
    COST_IDS
        .iter()
        .map(|k| {
            let p = match *k {
                "BARGAIN" | "SPREE" => Value::Null,
                "CASUALTY" => json!({"n": 3}),
                "GIFT" => json!({"kind": "OCTOPUS", "permanent": true}),
                "IMPENDING" => json!({"n": 2, "cost": c()}),
                "KICKER" => json!({"cost": c(), "multi": true}),
                "ESCAPE" => json!({"cost": c(), "counters": {"kind": "+1/+1", "count": 1}}),
                _ => json!({"cost": c()}),
            };
            (*k, p)
        })
        .collect()
}

/// REQ-DSL-014; R3 (property): expansion is a pure function of the instance: ten expansions of
/// each sample are equal and have equal canonical JSON.
#[test]
fn req_dsl_014_cost_expansion_is_deterministic() {
    for (k, p) in samples() {
        let first = cx(k, p.clone());
        let bytes: Vec<Vec<u8>> = first
            .abilities
            .iter()
            .map(|a| to_canonical_vec(a).expect("canonical"))
            .collect();
        for _ in 0..10 {
            let again = cx(k, p.clone());
            assert_eq!(again, first, "{k}");
            let b: Vec<Vec<u8>> = again
                .abilities
                .iter()
                .map(|a| to_canonical_vec(a).expect("canonical"))
                .collect();
            assert_eq!(b, bytes, "{k}");
        }
    }
}

/// A small deterministic generator (R3: no clock, no OS randomness).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        let n = u64::try_from(items.len()).unwrap_or(1);
        items[usize::try_from(self.below(n)).unwrap_or(0)]
    }
}

/// A random JSON value of bounded depth, biased toward the shapes the macros read.
fn random_value(rng: &mut Lcg, depth: u32) -> Value {
    const WORDS: [&str; 14] = [
        "cost",
        "PAY_MANA",
        "mana",
        "{1}",
        "{X}",
        "kind",
        "count",
        "FOOD",
        "OCTOPUS",
        "+1/+1",
        "",
        "PAY_LIFE",
        "amount",
        "SACRIFICE",
    ];
    match rng.below(if depth == 0 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(i64::try_from(rng.next()).unwrap_or(0) - (1 << 30)),
        3 => Value::String(rng.pick(&WORDS).to_owned()),
        4 => json!(1.25),
        5 | 6 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_value(rng, depth - 1))
                .collect(),
        ),
        _ => Value::Object(
            (0..rng.below(4))
                .map(|_| (rng.pick(&WORDS).to_owned(), random_value(rng, depth - 1)))
                .collect(),
        ),
    }
}

/// REQ-DSL-014; R12: random JSON params and params decoded from random bytes (bounded run, fixed
/// seed) never panic any cost macro; every success encodes and decodes back.
#[test]
fn req_dsl_014_random_cost_params_never_panic() {
    let reg = KeywordRegistry::with_costs();
    let mut rng = Lcg(0x0072_0072);
    let names = [
        "cost",
        "n",
        "multi",
        "kind",
        "permanent",
        "counters",
        "extra",
    ];
    let mut expanded = 0usize;
    for round in 0..6000 {
        let id = rng.pick(COST_IDS);
        let mut params = BTreeMap::new();
        if round % 3 == 0 {
            // Random bytes, kept only if they parse as a JSON object.
            let bytes: Vec<u8> = (0..rng.below(24))
                .map(|_| u8::try_from(rng.below(256)).unwrap_or(0))
                .collect();
            if let Ok(Value::Object(m)) = serde_json::from_slice::<Value>(&bytes) {
                params = m.into_iter().collect();
            }
        } else {
            for _ in 0..rng.below(3) {
                let name = rng.pick(&names);
                params.insert(name.to_owned(), random_value(&mut rng, 4));
            }
        }
        let mut k = kw(CARD, id, Value::Null);
        k.params = Some(params);
        match reg.expand(&k) {
            Ok(e) => {
                for a in &e.abilities {
                    let v = serde_json::to_value(a).expect("encode");
                    let back: AbilityAST = serde_json::from_value(v).expect("decode");
                    assert_eq!(&back, a);
                }
                expanded += 1;
            }
            Err(e) => assert!(!e.to_string().is_empty()),
        }
        let _ = reg.expand_all(std::slice::from_ref(&k));
    }
    assert!(expanded > 0);
}

/// REQ-DSL-014. Repeated payments are counted separately, including two
/// independent conspire instances on a single spell.
#[test]
fn req_dsl_014_extended_cost_instances() {
    let more = [
        pay("REPLICATE", 3),
        pay("CONSPIRE", 1),
        pay("CONSPIRE", 1),
        pay("SPLICE", 1),
        pay("OFFERING", 1),
        pay("JUMP_START", 1),
        pay("TEAMWORK", 1),
        pay("TIERED", 1),
    ];
    for alt in [
        "AWAKEN",
        "SURGE",
        "EMERGE",
        "PROWL",
        "SPECTACLE",
        "MUTATE",
        "CLEAVE",
        "MORE_THAN_MEETS_THE_EYE",
        "DISGUISE",
        "WEB_SLINGING",
        "SNEAK",
        "BEAM_ME_UP",
        "MAYHEM",
    ] {
        check_cost_choice(&[alt], &more).expect("valid choices");
        let mut history = SpellHistory::default();
        record_spell_history(&mut history, Some(alt), &more);
        assert_eq!(paid_times(&history, &alt.to_ascii_lowercase()), 1);
        assert_eq!(paid_times(&history, "replicate"), 3);
        assert_eq!(paid_times(&history, "conspire"), 2);
    }
    assert!(check_cost_choice(&[], &[pay("CONSPIRE", 2)]).is_err());
}
