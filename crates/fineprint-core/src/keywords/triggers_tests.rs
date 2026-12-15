// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the triggered and static keyword macros (REQ-DSL-014; REQ-DOC-001 for the CR
// citations). One behavioural test per macro through the real registry
// (`KeywordRegistry::with_triggers`), comparing every generated ability with its exact wire form
// and checking the macro's multiplicity through `expand_all`; registration, parameter errors,
// the new damage-result facts and a seeded property test over random instance sequences and
// hostile params. Synthetic data only (R5: no card data).

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    COMBAT_IDS, COST_IDS, EVERGREEN_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry,
    Multiplicity, PAYMENT_IDS, TRIGGER_IDS, register_triggers,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.trigger_2_2";

/// The expansion of `keyword` with `params` by the full registry; panics on an error.
fn tx(keyword: &str, params: Value) -> Expansion {
    KeywordRegistry::with_triggers()
        .expand(&kw(CARD, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The error of expanding `keyword` with `params`.
fn terr(keyword: &str, params: Value) -> KeywordError {
    match KeywordRegistry::with_triggers().expand(&kw(CARD, keyword, params.clone())) {
        Ok(_) => panic!("{keyword} {params} should fail"),
        Err(e) => e,
    }
}

/// Two instances of `keyword` with `params` on one card (ability ids `a0` and `a1`), expanded
/// together.
fn twice(keyword: &str, params: Value) -> Expansion {
    let first = kw(CARD, keyword, params.clone());
    let mut second = kw(CARD, keyword, params);
    second.base.ability_id = format!("{CARD}.a1");
    KeywordRegistry::with_triggers()
        .expand_all(&[first, second])
        .expect("expand_all")
}

/// The wire form of every generated ability.
fn wire(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("encode")
}

/// The ability ids of the generated abilities.
fn ids(e: &Expansion) -> Vec<String> {
    e.abilities
        .iter()
        .map(|a| match a {
            AbilityAST::Triggered(t) => t.base.ability_id.clone(),
            AbilityAST::Static(s) => s.base.ability_id.clone(),
            AbilityAST::Replacement(r) => r.base.ability_id.clone(),
            AbilityAST::Activated(x) => x.base.ability_id.clone(),
            other => panic!("unexpected ability {other:?}"),
        })
        .collect()
}

/// The DSL encode/decode round trip of every generated ability: it encodes, has a canonical
/// form and decodes back equal.
fn round_trip(e: &Expansion) {
    for a in &e.abilities {
        let v = serde_json::to_value(a).expect("encode");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST = serde_json::from_value(v).expect("decode");
        assert_eq!(&back, a);
    }
}

/// Checks the exact expansion of one instance (`want` is the wire form of its abilities, `facts`
/// its facts) and the multiplicity of two instances: an independent macro gives both instances'
/// abilities (`.a0.kN` then `.a1.kN`), a redundant one only the first.
fn check(keyword: &str, params: Value, want: &Value, facts: KeywordFacts) {
    let e = tx(keyword, params.clone());
    assert_eq!(&wire(&e), want, "{keyword} wire form");
    assert_eq!(e.facts, facts, "{keyword} facts");
    round_trip(&e);
    let n = e.abilities.len();
    let expected_ids: Vec<String> = (0..n).map(|i| format!("{CARD}.a0.k{i}")).collect();
    assert_eq!(ids(&e), expected_ids, "{keyword} ability ids");
    let m = KeywordRegistry::with_triggers()
        .get(keyword)
        .map(|m| m.multiplicity)
        .expect("registered");
    let two = twice(keyword, params);
    match m {
        Multiplicity::Independent => {
            assert_eq!(two.abilities.len(), 2 * n, "{keyword}: each instance adds");
            let mut both = expected_ids.clone();
            both.extend((0..n).map(|i| format!("{CARD}.a1.k{i}")));
            assert_eq!(ids(&two), both, "{keyword}: input order");
        }
        Multiplicity::Redundant => {
            assert_eq!(two, e, "{keyword}: a second equal instance adds nothing");
        }
    }
}

/// `{"ref":"SELF"}`.
fn self_json() -> Value {
    json!({"ref": "SELF"})
}

/// `{"LITERAL":1}`.
fn one() -> Value {
    json!({"LITERAL": 1})
}

/// The TRIGGERED wire form `{"kind":"TRIGGERED","abilityId":<id>,"trigger":{"mode":"EVENT",
/// "event": event}, extra..., "effect": effect}`.
fn trig(k: usize, event: Value, extra: Value, effect: Value) -> Value {
    let mut t = json!({
        "kind": "TRIGGERED",
        "abilityId": format!("{CARD}.a0.k{k}"),
        "trigger": {"mode": "EVENT", "event": event},
        "effect": effect,
    });
    if let (Some(o), Value::Object(x)) = (t.as_object_mut(), extra) {
        o.extend(x);
    }
    t
}

/// `PUT_COUNTERS{objects, kind, count}`.
fn put(objects: Value, kind: &str, count: Value) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": objects, "kind": kind, "count": count})
}

/// A KeywordFacts with nothing set.
fn none() -> KeywordFacts {
    KeywordFacts::default()
}

fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: x, .. } if x == param)
}

// =============================================================================================
// One behavioural test per macro
// =============================================================================================

/// REQ-DSL-014; CR 702.40a, 702.40b, 601.2i, 707.10, 707.10c: storm is one CAST trigger of this
/// spell copying it once per other spell cast this turn (copies are not cast), new targets
/// allowed; two instances trigger separately.
#[test]
fn req_dsl_014_storm() {
    let want = json!([trig(
        0,
        json!({"kind": "CAST", "subject": self_json()}),
        json!({}),
        json!([{"op": "REPEAT",
                "times": {"MATH": {"op": "SUB",
                                   "lhs": {"HISTORY": {"SPELLS_CAST_THIS_TURN": {}}},
                                   "rhs": one()}},
                "body": [{"op": "COPY_SPELL_OR_ABILITY", "objects": self_json(),
                          "newTargets": true}]}]),
    )]);
    check("STORM", Value::Null, &want, none());
    let t = tx("STORM", Value::Null).triggered()[0].clone();
    assert!(t.intervening_if.is_none() && t.optional.is_none());
}

/// REQ-DSL-014; CR 702.41a, 702.41b, 601.2f: affinity is one STATIC COST_REDUCTION of this
/// spell on the stack, {1} less for each object matching the quality that you control; two
/// instances each apply.
#[test]
fn req_dsl_014_affinity() {
    let quality = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}});
    let want = json!([{
        "kind": "STATIC",
        "abilityId": format!("{CARD}.a0.k0"),
        "effects": [{
            "type": "RULE", "kind": "COST_REDUCTION",
            "keyword": "AFFINITY",
            "objects": self_json(),
            "functionsIn": ["STACK"],
            "quality": quality.clone(),
            "genericAmount": {"COUNT": {
                "zones": ["BATTLEFIELD"], "op": "AND",
                "conditions": [quality.clone(),
                               {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]}}
        }]
    }]);
    check("AFFINITY", json!({"quality": quality}), &want, none());
    let e = tx("AFFINITY", json!({"quality": {"pred": "IS_CREATURE"}}));
    assert_eq!(e.rules().len(), 1);
    assert!(
        e.rules()[0].cost.is_none(),
        "no cost member (#72 genericAmount form)"
    );
}

/// REQ-DSL-014; CR 702.41a: a quality with zones keeps them; a reference quality becomes
/// SAME_AS on the battlefield; a quality without a predicate is "you control" only.
#[test]
fn req_dsl_014_affinity_quality_forms() {
    let amount = |q: Value| {
        let e = tx("AFFINITY", json!({"quality": q}));
        Value::Object(e.rules()[0].params.clone().into_iter().collect())["genericAmount"].clone()
    };
    let yours = json!({"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}});
    assert_eq!(
        amount(json!({"zones": ["BATTLEFIELD", "STACK"], "pred": "IS_LAND"})),
        json!({"COUNT": {"zones": ["BATTLEFIELD", "STACK"], "op": "AND",
                         "conditions": [{"pred": "IS_LAND"}, yours.clone()]}})
    );
    assert_eq!(
        amount(json!({"ref": "SELF"})),
        json!({"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND",
                         "conditions": [{"pred": "SAME_AS", "ref": "SELF"}, yours]}})
    );
    assert_eq!(
        amount(json!({"zones": ["GRAVEYARD"]})),
        json!({"COUNT": {"zones": ["GRAVEYARD"], "pred": "CONTROLLED_BY",
                         "player": {"ref": "CONTROLLER"}}})
    );
}

/// REQ-DSL-014; CR 702.86a, 702.86b: annihilator N is one ATTACKS trigger making the defending
/// player sacrifice N permanents; two instances trigger separately.
#[test]
fn req_dsl_014_annihilator() {
    let want = json!([trig(
        0,
        json!({"kind": "ATTACKS", "subject": self_json()}),
        json!({}),
        json!([{"op": "SACRIFICE", "player": {"ref": "DEFENDING_PLAYER"},
                "selector": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
                    {"pred": "IS_PERMANENT"},
                    {"pred": "CONTROLLED_BY", "player": {"ref": "DEFENDING_PLAYER"}}]},
                "count": {"LITERAL": 3}}]),
    )]);
    check("ANNIHILATOR", json!({"n": 3}), &want, none());
}

/// REQ-DSL-014; CR 702.85a, 702.85c, 202.3e, 608.2g: cascade is one CAST trigger of this spell
/// (not optional): EXILE_UNTIL the first nonland card with lesser mana value, CAST_FROM exile
/// without paying (lesser mana value, strictly), then MOVE the rest to the bottom.
#[test]
fn req_dsl_014_cascade() {
    let lt_this = json!({"pred": "MANA_VALUE", "cmp": "LT",
                         "value": {"ATTR": {"ref": "SOURCE_LKI", "attr": "MANA_VALUE"}}});
    let nonland = json!({"op": "NOT", "condition": {"pred": "IS_LAND"}});
    let exiled = json!({"pred": "SAME_AS", "ref": "REMEMBERED", "key": "cascade.exiled"});
    let want = json!([trig(
        0,
        json!({"kind": "CAST", "subject": self_json()}),
        json!({}),
        json!([
            {"op": "EXILE_UNTIL",
             "objects": {"zones": ["LIBRARY"], "count": one(),
                         "ordering": {"by": "ZONE_POSITION", "direction": "ASC"},
                         "op": "AND", "conditions": [
                             {"pred": "OWNED_BY", "player": {"ref": "CONTROLLER"}},
                             nonland.clone(), lt_this.clone()]},
             "duration": {"kind": "PERMANENT"}},
            {"op": "CAST_FROM",
             "objects": {"zones": ["EXILE"], "op": "AND",
                         "conditions": [exiled, nonland, lt_this]},
             "withoutPaying": true},
            {"op": "MOVE",
             "objects": {"zones": ["EXILE"], "pred": "SAME_AS", "ref": "REMEMBERED",
                         "key": "cascade.exiled"},
             "toZone": "LIBRARY", "position": "BOTTOM"}
        ]),
    )]);
    check("CASCADE", Value::Null, &want, none());
    let t = tx("CASCADE", Value::Null).triggered()[0].clone();
    assert!(t.optional.is_none() && t.intervening_if.is_none());
}

/// REQ-DSL-014; CR 702.73a, 604.3, 613.3, 613.1d: changeling is one STATIC with one layer 4 CDA
/// on SELF (every creature type).
#[test]
fn req_dsl_014_changeling() {
    let want = json!([{
        "kind": "STATIC",
        "abilityId": format!("{CARD}.a0.k0"),
        "effects": [{"type": "CHAR", "layer": "4", "affected": self_json(),
                     "modification": {"op": "ADD_ALL_CREATURE_TYPES"}, "isCDA": true}]
    }]);
    check("CHANGELING", Value::Null, &want, none());
}

/// REQ-DSL-014; CR 702.114a, 604.3, 613.3, 613.1e: devoid is one STATIC with one layer 5 CDA on
/// SELF (no colors).
#[test]
fn req_dsl_014_devoid() {
    let want = json!([{
        "kind": "STATIC",
        "abilityId": format!("{CARD}.a0.k0"),
        "effects": [{"type": "CHAR", "layer": "5", "affected": self_json(),
                     "modification": {"op": "SET_COLORS", "colors": []}, "isCDA": true}]
    }]);
    check("DEVOID", Value::Null, &want, none());
}

/// REQ-DSL-014; CR 702.100a, 702.100d, 603.4, 603.6a: evolve is one ENTERS trigger on a creature
/// you control, intervening if its power or toughness is greater, one +1/+1 counter on SELF.
#[test]
fn req_dsl_014_evolve() {
    let gt = |attr: &str| {
        json!({"pred": "COMPARE", "cmp": "GT",
               "lhs": {"ATTR": {"ref": "BOUND", "var": "$evolveCreature", "attr": attr}},
               "rhs": {"ATTR": {"ref": "SELF", "attr": attr}}})
    };
    let want = json!([trig(
        0,
        json!({"kind": "ENTERS",
               "subject": {"op": "AND", "conditions": [
                   {"pred": "IS_CREATURE"},
                   {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]},
               "bind": {"object": "$evolveCreature"}}),
        json!({"interveningIf": {"op": "OR", "conditions": [gt("POWER"), gt("TOUGHNESS")]}}),
        json!([put(self_json(), "+1/+1", one())]),
    )]);
    check("EVOLVE", Value::Null, &want, none());
}

/// REQ-DSL-014; CR 702.191a, 702.191b, 603.4; SRS 14.7 row: increment is one CAST trigger on any
/// spell you cast, intervening if SELF is a creature and the mana spent on that spell is greater
/// than its power or toughness, one +1/+1 counter on SELF.
#[test]
fn req_dsl_014_increment() {
    let spent = json!({"HISTORY": {"MANA_SPENT_TO_CAST":
                                   {"ref": "BOUND", "var": "$incrementSpell"}}});
    let gt = |attr: &str| {
        json!({"pred": "COMPARE", "cmp": "GT", "lhs": spent.clone(),
               "rhs": {"ATTR": {"ref": "SELF", "attr": attr}}})
    };
    let is_creature = json!({"pred": "COMPARE", "cmp": "GE",
        "lhs": {"COUNT": {"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
            {"pred": "SAME_AS", "ref": "SELF"}, {"pred": "IS_CREATURE"}]}},
        "rhs": one()});
    let want = json!([trig(
        0,
        json!({"kind": "CAST",
               "subject": {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}},
               "bind": {"object": "$incrementSpell"}}),
        json!({"interveningIf": {"op": "AND", "conditions": [
            is_creature,
            {"op": "OR", "conditions": [gt("POWER"), gt("TOUGHNESS")]}]}}),
        json!([put(self_json(), "+1/+1", one())]),
    )]);
    check("INCREMENT", Value::Null, &want, none());
}

/// REQ-DSL-014; CR 702.43a, 702.43b, 603.6d, 603.10a: modular N is a REPLACEMENT "enters with N
/// +1/+1 counters" (k0) and an optional DIES trigger (k1) moving the last-known +1/+1 counter
/// count to target artifact creature; two instances work separately.
#[test]
fn req_dsl_014_modular() {
    let want = json!([
        {"kind": "REPLACEMENT",
         "abilityId": format!("{CARD}.a0.k0"),
         "match": {"event": "ENTERS", "affected": self_json()},
         "replaceWith": [{"op": "MODIFY_EVENT",
                          "set": {"counterKind": "+1/+1", "counterCount": 2}}]},
        trig(
            1,
            json!({"kind": "DIES", "subject": self_json()}),
            json!({"optional": true,
                   "targets": [{"slot": 0, "min": 1, "max": 1,
                                "selector": {"zones": ["BATTLEFIELD"], "op": "AND",
                                             "conditions": [
                                                 {"pred": "IS_CREATURE"},
                                                 {"pred": "HAS_CARD_TYPE",
                                                  "value": {"name": "Artifact"}}]}}]}),
            json!([put(json!({"ref": "TARGET", "slot": 0}), "+1/+1",
                       json!({"ATTR": {"ref": "SOURCE_LKI", "attr": {"COUNTERS": "+1/+1"}}}))]),
        )
    ]);
    check("MODULAR", json!({"n": 2}), &want, none());
}

/// The persist/undying wire form with counter kind `kind`.
fn returns_with(kind: &str) -> Value {
    json!([trig(
        0,
        json!({"kind": "DIES", "subject": self_json()}),
        json!({"interveningIf": {"pred": "COMPARE", "cmp": "EQ",
                                 "lhs": {"ATTR": {"ref": "SOURCE_LKI",
                                                  "attr": {"COUNTERS": kind}}},
                                 "rhs": {"LITERAL": 0}}}),
        json!([
            {"op": "MOVE", "objects": self_json(), "toZone": "BATTLEFIELD",
             "underControlOf": {"ref": "OWNER"}},
            put(self_json(), kind, one())
        ]),
    )])
}

/// REQ-DSL-014; CR 702.79a, 603.4, 603.10a: persist is one DIES trigger, intervening if it had no
/// -1/-1 counters (last known information), returning it under its owner's control with a -1/-1
/// counter.
#[test]
fn req_dsl_014_persist() {
    check("PERSIST", Value::Null, &returns_with("-1/-1"), none());
}

/// REQ-DSL-014; CR 702.93a, 603.4, 603.10a: undying is persist with +1/+1 counters.
#[test]
fn req_dsl_014_undying() {
    check("UNDYING", Value::Null, &returns_with("+1/+1"), none());
}

/// REQ-DSL-014; CR 702.108a, 702.108b: prowess is one CAST trigger on a noncreature spell you
/// cast, +1/+1 until end of turn; two instances trigger separately.
#[test]
fn req_dsl_014_prowess() {
    let want = json!([trig(
        0,
        json!({"kind": "CAST",
               "subject": {"op": "AND", "conditions": [
                   {"op": "NOT", "condition": {"pred": "IS_CREATURE"}},
                   {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}]}}),
        json!({}),
        json!([{"op": "CREATE_CONTINUOUS_EFFECT",
                "effects": [{"type": "CHAR", "layer": "7c", "affected": self_json(),
                             "modification": {"op": "MODIFY_PT", "power": 1, "toughness": 1}}],
                "duration": {"kind": "UNTIL_END_OF_TURN"}}]),
    )]);
    check("PROWESS", Value::Null, &want, none());
}

/// REQ-DSL-014; CR 702.80a, 702.80d, 120.3d: wither is the wither fact only; two instances are
/// redundant.
#[test]
fn req_dsl_014_wither() {
    let facts = KeywordFacts {
        wither: true,
        ..KeywordFacts::default()
    };
    check("WITHER", Value::Null, &json!([]), facts);
}

/// REQ-DSL-014; CR 702.90a, 702.90f, 120.3b, 120.3d: infect is the infect fact only; two
/// instances are redundant.
#[test]
fn req_dsl_014_infect() {
    let facts = KeywordFacts {
        infect: true,
        ..KeywordFacts::default()
    };
    check("INFECT", Value::Null, &json!([]), facts);
    let both = KeywordRegistry::with_triggers()
        .expand_all(&[
            kw(CARD, "WITHER", Value::Null),
            kw(CARD, "INFECT", Value::Null),
        ])
        .expect("expand_all");
    assert!(both.facts.wither && both.facts.infect && both.abilities.is_empty());
}

/// REQ-DSL-014; CR 702.164a, 702.164b, 702.164c, 120.3g: toxic N is the toxic fact N only; two
/// instances sum to the total toxic value.
#[test]
fn req_dsl_014_toxic() {
    let facts = KeywordFacts {
        toxic: 2,
        ..KeywordFacts::default()
    };
    check("TOXIC", json!({"n": 2}), &json!([]), facts);
    assert_eq!(twice("TOXIC", json!({"n": 2})).facts.toxic, 4);
    let mixed = KeywordRegistry::with_triggers()
        .expand_all(&[
            kw(CARD, "TOXIC", json!({"n": 1})),
            kw(CARD, "TOXIC", json!({"n": 3})),
            kw(CARD, "TOXIC", json!({"n": 1})),
        ])
        .expect("expand_all");
    assert_eq!(mixed.facts.toxic, 5, "CR 702.164b: the sum of all N");
}

// =============================================================================================
// Registration and metadata
// =============================================================================================

/// One row of the metadata table: id, name, CR heading, sub-rules, multiplicity, params.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Multiplicity,
    &'static [&'static str],
);

/// REQ-DSL-014, REQ-DOC-001: the metadata of every macro (id, name, CR heading, sub-rules,
/// multiplicity, parameters).
#[test]
fn req_dsl_014_trigger_metadata() {
    use Multiplicity::{Independent as I, Redundant as R};
    let r = KeywordRegistry::with_triggers();
    let table: [Row; 15] = [
        (
            "AFFINITY",
            "Affinity",
            "702.41",
            &["702.41a", "702.41b"],
            I,
            &["quality"],
        ),
        (
            "ANNIHILATOR",
            "Annihilator",
            "702.86",
            &["702.86a", "702.86b"],
            I,
            &["n"],
        ),
        (
            "CASCADE",
            "Cascade",
            "702.85",
            &["702.85a", "702.85b", "702.85c"],
            I,
            &[],
        ),
        ("CHANGELING", "Changeling", "702.73", &["702.73a"], I, &[]),
        ("DEVOID", "Devoid", "702.114", &["702.114a"], I, &[]),
        (
            "EVOLVE",
            "Evolve",
            "702.100",
            &["702.100a", "702.100b", "702.100c", "702.100d"],
            I,
            &[],
        ),
        (
            "INCREMENT",
            "Increment",
            "702.191",
            &["702.191a", "702.191b"],
            I,
            &[],
        ),
        (
            "INFECT",
            "Infect",
            "702.90",
            &[
                "702.90a", "702.90b", "702.90c", "702.90d", "702.90e", "702.90f",
            ],
            R,
            &[],
        ),
        (
            "MODULAR",
            "Modular",
            "702.43",
            &["702.43a", "702.43b"],
            I,
            &["n"],
        ),
        ("PERSIST", "Persist", "702.79", &["702.79a"], I, &[]),
        (
            "PROWESS",
            "Prowess",
            "702.108",
            &["702.108a", "702.108b"],
            I,
            &[],
        ),
        ("STORM", "Storm", "702.40", &["702.40a", "702.40b"], I, &[]),
        (
            "TOXIC",
            "Toxic",
            "702.164",
            &["702.164a", "702.164b", "702.164c"],
            I,
            &["n"],
        ),
        ("UNDYING", "Undying", "702.93", &["702.93a"], I, &[]),
        (
            "WITHER",
            "Wither",
            "702.80",
            &["702.80a", "702.80b", "702.80c", "702.80d"],
            R,
            &[],
        ),
    ];
    let listed: Vec<&str> = table.iter().map(|t| t.0).collect();
    assert_eq!(listed, TRIGGER_IDS);
    for (id, name, cr_ref, rules, mult, params) in table {
        let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
        assert_eq!((m.id, m.name, m.cr_ref), (id, name, cr_ref));
        assert_eq!(m.cr_rules, rules, "{id}");
        assert_eq!(m.multiplicity, mult, "{id}");
        let names: Vec<&str> = m.params.iter().map(|p| p.name).collect();
        assert_eq!(names, params, "{id}");
        assert!(m.params.iter().all(|p| p.required), "{id}");
    }
}

/// REQ-DSL-014: TRIGGER_IDS is ascending and is exactly the full registry minus the earlier
/// families; register_triggers twice is DuplicateMacro; with_triggers holds every earlier id
/// once; the families compose in any order.
#[test]
fn req_dsl_014_trigger_registration() {
    assert!(TRIGGER_IDS.windows(2).all(|w| w[0] < w[1]), "ascending");
    let full = KeywordRegistry::with_triggers();
    let earlier: Vec<&str> = EVERGREEN_IDS
        .iter()
        .chain(COMBAT_IDS)
        .chain(COST_IDS)
        .chain(PAYMENT_IDS)
        .copied()
        .collect();
    let rest: Vec<&str> = full
        .ids()
        .into_iter()
        .filter(|id| !earlier.contains(id))
        .collect();
    assert_eq!(rest, TRIGGER_IDS);
    for id in &earlier {
        assert!(full.get(id).is_some(), "{id} kept");
    }
    assert_eq!(
        full.ids().len(),
        earlier.len() + TRIGGER_IDS.len(),
        "no duplicate"
    );
    let mut again = KeywordRegistry::with_triggers();
    assert_eq!(
        register_triggers(&mut again),
        Err(KeywordError::DuplicateMacro("AFFINITY".to_owned()))
    );
    let mut alone = KeywordRegistry::new();
    register_triggers(&mut alone).expect("register on an empty registry");
    assert_eq!(alone.ids(), TRIGGER_IDS);
    assert_eq!(
        register_triggers(&mut alone),
        Err(KeywordError::DuplicateMacro("AFFINITY".to_owned()))
    );
    let mut first = KeywordRegistry::new();
    register_triggers(&mut first).expect("triggers first");
    super::register_payment(&mut first).expect("then payment");
    super::register_costs(&mut first).expect("then costs");
    super::register_combat(&mut first).expect("then combat");
    super::register_evergreen(&mut first).expect("then evergreen");
    assert_eq!(first.ids(), full.ids());
}

/// REQ-DSL-014; SRS 14.7: every macro of the family is a RulesVocabulary keyword ability with the
/// same name and heading rule, and its cr_rules are sub-rules of that heading.
#[test]
fn req_dsl_014_trigger_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    let mut r = KeywordRegistry::new();
    register_triggers(&mut r).expect("register");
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
                rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_lowercase()),
                "{}: {rule} under {}",
                m.id,
                m.cr_ref
            );
        }
    }
}

/// REQ-DOC-001, REQ-DSL-014: every macro's cr_ref and cr_rules are in docs/cr-citations.json,
/// cited from keywords/triggers.
#[test]
fn req_doc_001_every_trigger_macro_rule_is_indexed() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cr-citations.json");
    let text = std::fs::read_to_string(&path).expect("read docs/cr-citations.json");
    let index: Value = serde_json::from_str(&text).expect("citation index JSON");
    let mut r = KeywordRegistry::new();
    register_triggers(&mut r).expect("register");
    for m in r.iter() {
        for rule in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
            let locations = index["citations"][*rule]["locations"]
                .as_array()
                .unwrap_or_else(|| panic!("{}: {rule} is not in the citation index", m.id));
            assert!(
                locations.iter().any(|l| l
                    .as_str()
                    .is_some_and(|s| s.starts_with("crates/fineprint-core/src/keywords/triggers"))),
                "{}: {rule} is not cited from keywords/triggers",
                m.id
            );
        }
    }
}

// =============================================================================================
// Parameters
// =============================================================================================

/// REQ-DSL-014; R12: `n` of annihilator, modular and toxic is required and an integer from 1 to
/// 2^53 - 1; anything else is BadParam "n" (or MissingParam "n").
#[test]
fn req_dsl_014_trigger_n_errors() {
    for id in ["ANNIHILATOR", "MODULAR", "TOXIC"] {
        let missing = KeywordError::MissingParam {
            keyword: id.to_owned(),
            param: "n".to_owned(),
        };
        assert_eq!(terr(id, Value::Null), missing);
        assert_eq!(terr(id, json!({})), missing);
        for bad in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!(2.0),
            json!("2"),
            json!(null),
            json!(true),
            json!([1]),
            json!({"n": 1}),
            json!(9_007_199_254_740_992_u64),
            json!(u64::MAX),
        ] {
            let e = terr(id, json!({"n": bad.clone()}));
            assert!(is_bad(&e, "n"), "{id} n={bad}: {e:?}");
        }
        assert!(
            KeywordRegistry::with_triggers()
                .expand(&kw(CARD, id, json!({"n": 9_007_199_254_740_991_u64})))
                .is_ok(),
            "{id}: 2^53 - 1 is allowed"
        );
        assert_eq!(
            terr(id, json!({"n": 1, "extra": 1})),
            KeywordError::UnknownParam {
                keyword: id.to_owned(),
                param: "extra".to_owned()
            }
        );
    }
}

/// REQ-DSL-014; R12: `quality` of affinity is required and one ObjectSelectorAST; anything else
/// is BadParam "quality".
#[test]
fn req_dsl_014_affinity_quality_errors() {
    assert_eq!(
        terr("AFFINITY", Value::Null),
        KeywordError::MissingParam {
            keyword: "AFFINITY".to_owned(),
            param: "quality".to_owned()
        }
    );
    for bad in [
        json!(null),
        json!("Artifact"),
        json!(1),
        json!([]),
        json!({}),
        json!({"pred": "NO_SUCH_PREDICATE"}),
        json!({"ref": "NOWHERE"}),
        json!([{"pred": "IS_CREATURE"}]),
    ] {
        let e = terr("AFFINITY", json!({"quality": bad.clone()}));
        assert!(is_bad(&e, "quality"), "quality={bad}: {e:?}");
    }
    assert_eq!(
        terr(
            "AFFINITY",
            json!({"quality": {"pred": "IS_CREATURE"}, "n": 1})
        ),
        KeywordError::UnknownParam {
            keyword: "AFFINITY".to_owned(),
            param: "n".to_owned()
        }
    );
}

/// REQ-DSL-014: the parameterless macros refuse any parameter as UnknownParam; empty params
/// equal absent ones.
#[test]
fn req_dsl_014_trigger_no_param_errors() {
    for id in [
        "CASCADE",
        "CHANGELING",
        "DEVOID",
        "EVOLVE",
        "INCREMENT",
        "INFECT",
        "PERSIST",
        "PROWESS",
        "STORM",
        "UNDYING",
        "WITHER",
    ] {
        assert_eq!(
            terr(id, json!({"n": 1})),
            KeywordError::UnknownParam {
                keyword: id.to_owned(),
                param: "n".to_owned()
            }
        );
        assert_eq!(tx(id, json!({})), tx(id, Value::Null), "{id}");
    }
}

// =============================================================================================
// Facts
// =============================================================================================

/// REQ-DSL-014; CR 702.80d, 702.90f, 702.164b: the new facts default to false, false, 0; merge
/// ORs wither and infect and sums toxic, saturating.
#[test]
fn req_dsl_014_damage_result_facts_merge() {
    let d = KeywordFacts::default();
    assert!(!d.wither && !d.infect);
    assert_eq!(d.toxic, 0);
    let mut a = KeywordFacts {
        wither: true,
        toxic: 2,
        ..KeywordFacts::default()
    };
    a.merge(&KeywordFacts {
        infect: true,
        toxic: 3,
        ..KeywordFacts::default()
    });
    assert!(a.wither && a.infect);
    assert_eq!(a.toxic, 5);
    a.merge(&KeywordFacts::default());
    assert!(a.wither && a.infect);
    assert_eq!(a.toxic, 5, "merging nothing keeps the sum");
    a.merge(&KeywordFacts {
        toxic: u64::MAX,
        ..KeywordFacts::default()
    });
    assert_eq!(a.toxic, u64::MAX, "saturating");
    let mut w = KeywordFacts::default();
    w.merge(&KeywordFacts {
        wither: true,
        ..KeywordFacts::default()
    });
    assert!(w.wither && !w.infect && w.toxic == 0);
}

/// REQ-DSL-014: every macro but wither, infect and toxic has default facts; those three have no
/// ability.
#[test]
fn req_dsl_014_facts_only_where_stated() {
    let reg = KeywordRegistry::with_triggers();
    for id in TRIGGER_IDS {
        let params = match *id {
            "ANNIHILATOR" | "MODULAR" | "TOXIC" => json!({"n": 1}),
            "AFFINITY" => json!({"quality": {"pred": "IS_CREATURE"}}),
            _ => Value::Null,
        };
        let e = reg.expand(&kw(CARD, id, params)).expect("expand");
        let facts_only = matches!(*id, "WITHER" | "INFECT" | "TOXIC");
        assert_eq!(e.abilities.is_empty(), facts_only, "{id}");
        assert_eq!(e.facts == KeywordFacts::default(), !facts_only, "{id}");
    }
}

// =============================================================================================
// Property tests
// =============================================================================================

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(rng.next_u64() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
}

/// Valid params for `id`, varied by `rng`.
fn valid_params(rng: &mut SplitMix64, id: &str) -> Value {
    match id {
        "ANNIHILATOR" | "MODULAR" | "TOXIC" => json!({"n": 1 + rng.next_u64() % 9}),
        "AFFINITY" => {
            let qs = [
                json!({"pred": "IS_CREATURE"}),
                json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}}),
                json!({"zones": ["BATTLEFIELD"], "pred": "IS_LAND"}),
                json!({"ref": "SELF"}),
            ];
            json!({"quality": qs[idx(rng, qs.len())].clone()})
        }
        _ => Value::Null,
    }
}

/// REQ-DSL-014; R3; CR 113.2c, 702.80d, 702.90f, 702.164b: random sequences of instances (each on
/// its own ability id) expand in input order with sequential `.kN` ids per instance,
/// deterministically; a redundant instance equal to an earlier one adds nothing; toxic sums.
#[test]
fn property_trigger_sequences_in_order_and_deterministic() {
    let reg = KeywordRegistry::with_triggers();
    let mut rng = SplitMix64::new(0x0074_0072);
    for _ in 0..400 {
        let len = idx(&mut rng, 7);
        let mut ks: Vec<KeywordInstanceAST> = Vec::new();
        for i in 0..len {
            let id = TRIGGER_IDS[idx(&mut rng, TRIGGER_IDS.len())];
            let params = valid_params(&mut rng, id);
            let mut k = kw(CARD, id, params);
            k.base.ability_id = format!("{CARD}.a{i}");
            ks.push(k);
        }
        let all = reg.expand_all(&ks).expect("expand_all");
        assert_eq!(reg.expand_all(&ks).expect("again"), all, "deterministic");
        let mut want_ids: Vec<String> = Vec::new();
        let mut toxic = 0_u64;
        let mut seen: Vec<&str> = Vec::new();
        for k in &ks {
            let m = reg.get(&k.keyword).expect("registered");
            if m.multiplicity == Multiplicity::Redundant {
                if seen.contains(&k.keyword.as_str()) {
                    continue;
                }
                seen.push(&k.keyword);
            }
            let one = reg.expand(k).expect("expand");
            toxic += one.facts.toxic;
            want_ids
                .extend((0..one.abilities.len()).map(|n| format!("{}.k{n}", k.base.ability_id)));
        }
        assert_eq!(ids(&all), want_ids);
        assert_eq!(all.facts.toxic, toxic);
        round_trip(&all);
    }
}

/// A random JSON value of bounded depth (hostile params).
fn hostile(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 { idx(rng, 6) } else { idx(rng, 8) };
    match pick {
        0 => Value::Null,
        1 => json!(rng.next_u64().is_multiple_of(2)),
        2 => json!(rng.next_u64()),
        3 => json!(-i64::try_from(rng.next_u64() >> 2).unwrap_or(0)),
        4 => serde_json::from_str(&format!("{}.5", rng.next_u64() >> 40)).unwrap_or(Value::Null),
        5 => json!(["n", "quality", "pred", "ref", "SELF", "IS_CREATURE", ""][idx(rng, 7)]),
        6 => Value::Array((0..idx(rng, 4)).map(|_| hostile(rng, depth - 1)).collect()),
        _ => {
            let keys = [
                "n",
                "quality",
                "pred",
                "ref",
                "zones",
                "op",
                "conditions",
                "x",
            ];
            Value::Object(
                (0..idx(rng, 4))
                    .map(|_| {
                        (
                            keys[idx(rng, keys.len())].to_owned(),
                            hostile(rng, depth - 1),
                        )
                    })
                    .collect(),
            )
        }
    }
}

/// REQ-DSL-014; R12: random hostile params (wrong types, huge numbers, nested values, empty
/// objects) and very deep nesting never panic: every expansion is Ok or a KeywordError.
#[test]
fn property_trigger_hostile_params_never_panic() {
    let reg = KeywordRegistry::with_triggers();
    let mut rng = SplitMix64::new(0x7400_7200);
    for _ in 0..3000 {
        let id = TRIGGER_IDS[idx(&mut rng, TRIGGER_IDS.len())];
        let params = hostile(&mut rng, 4);
        if let Ok(e) = reg.expand(&kw(CARD, id, params)) {
            round_trip(&e);
        }
    }
    let mut deep = json!({"pred": "IS_CREATURE"});
    for _ in 0..300 {
        deep = json!({"op": "NOT", "condition": deep});
    }
    let e = reg.expand(&kw(CARD, "AFFINITY", json!({"quality": deep})));
    assert!(matches!(e, Err(ref x) if is_bad(x, "quality")), "{e:?}");
}
