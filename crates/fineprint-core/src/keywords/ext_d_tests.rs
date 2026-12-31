// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Tests for keyword family ext_d (REQ-DSL-014; REQ-DOC-001 for the CR citations): the keyword
//! macros of CR 702.137 to 702.171. Per macro: registration against the interface table (id,
//! vocabulary name and CR heading, cr_rules present in `cr-cache/rules.txt`, params, multiplicity),
//! the expansion shape, the parameter errors and the multiplicity of two equal instances. Then
//! the family surface and seeded property tests (determinism, no panic on hostile params).
//! Synthetic data only (R5: no card data).

use std::collections::BTreeSet;

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    EXT_D_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind,
    register_ext_d,
};

// ---------------------------------------------------------------------------------------------
// The interface table (REQ-DSL-014)
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.ext_d_2_2";

/// One row of the interface table.
struct Row {
    /// The vocab id.
    id: &'static str,
    /// The vocabulary name.
    name: &'static str,
    /// The CR heading rule.
    cr_ref: &'static str,
    /// The sub-rules the macro implements.
    cr_rules: &'static [&'static str],
    /// The declared params: (name, kind, required).
    params: &'static [(&'static str, ParamKind, bool)],
    /// The multiplicity.
    multiplicity: Multiplicity,
    /// The ability kinds the expansion must contain ("any": just non-empty).
    kinds: &'static [&'static str],
}

/// The required cost parameter of the table.
const C: (&str, ParamKind, bool) = ("cost", ParamKind::Cost, true);
/// The required n parameter of the table.
const NP: (&str, ParamKind, bool) = ("n", ParamKind::Count, true);
/// Independent.
const IND: Multiplicity = Multiplicity::Independent;

/// The interface table of the brief, in ascending id order.
const TABLE: &[Row] = &[
    Row {
        id: "ARM_REINFORCEMENTS",
        name: "Arm Reinforcements",
        cr_ref: "702.163",
        cr_rules: &["702.163a"],
        params: &[],
        multiplicity: IND,
        kinds: &["TRIGGERED"],
    },
    Row {
        id: "BACKUP",
        name: "Backup",
        cr_ref: "702.165",
        cr_rules: &["702.165a", "702.165c"],
        params: &[NP, ("ability", ParamKind::Instructions, false)],
        multiplicity: IND,
        kinds: &["TRIGGERED"],
    },
    Row {
        id: "BOAST",
        name: "Boast",
        cr_ref: "702.142",
        cr_rules: &["702.142a"],
        params: &[C, ("effect", ParamKind::Instructions, true)],
        multiplicity: IND,
        kinds: &["ACTIVATED"],
    },
    Row {
        id: "CLEAVE",
        name: "Cleave",
        cr_ref: "702.148",
        cr_rules: &["702.148a", "702.148b"],
        params: &[C],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "COMPANION",
        name: "Companion",
        cr_ref: "702.139",
        cr_rules: &["702.139a", "702.139b"],
        params: &[("condition", ParamKind::Name, true)],
        multiplicity: IND,
        kinds: &[],
    },
    Row {
        id: "CRAFT",
        name: "Craft",
        cr_ref: "702.167",
        cr_rules: &["702.167a", "702.167b"],
        params: &[
            C,
            ("materials", ParamKind::QualityList, true),
            ("atLeast", ParamKind::Count, false),
            ("sharingCardType", ParamKind::Count, false),
        ],
        multiplicity: IND,
        kinds: &["ACTIVATED"],
    },
    Row {
        id: "DAYBOUND_AND_NIGHTBOUND",
        name: "Daybound and Nightbound",
        cr_ref: "702.145",
        cr_rules: &[
            "702.145a", "702.145b", "702.145c", "702.145d", "702.145e", "702.145f", "702.145g",
        ],
        params: &[],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "DECAYED",
        name: "Decayed",
        cr_ref: "702.147",
        cr_rules: &["702.147a"],
        params: &[],
        multiplicity: IND,
        kinds: &["STATIC", "TRIGGERED"],
    },
    Row {
        id: "DEMONSTRATE",
        name: "Demonstrate",
        cr_ref: "702.144",
        cr_rules: &["702.144a"],
        params: &[],
        multiplicity: IND,
        kinds: &["TRIGGERED"],
    },
    Row {
        id: "DISGUISE",
        name: "Disguise",
        cr_ref: "702.168",
        cr_rules: &["702.168a", "702.168b", "702.168c", "702.168d"],
        params: &[C],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "ENCORE",
        name: "Encore",
        cr_ref: "702.141",
        cr_rules: &["702.141a"],
        params: &[C],
        multiplicity: IND,
        kinds: &["ACTIVATED"],
    },
    Row {
        id: "ENLIST",
        name: "Enlist",
        cr_ref: "702.154",
        cr_rules: &["702.154a", "702.154b", "702.154c", "702.154d"],
        params: &[],
        multiplicity: IND,
        kinds: &["STATIC", "TRIGGERED"],
    },
    Row {
        id: "LIVING_METAL",
        name: "Living Metal",
        cr_ref: "702.161",
        cr_rules: &["702.161a"],
        params: &[],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "MORE_THAN_MEETS_THE_EYE",
        name: "More Than Meets the Eye",
        cr_ref: "702.162",
        cr_rules: &["702.162a"],
        params: &[C],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "MUTATE",
        name: "Mutate",
        cr_ref: "702.140",
        cr_rules: &["702.140a", "702.140c"],
        params: &[C],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "PROTOTYPE",
        name: "Prototype",
        cr_ref: "702.160",
        cr_rules: &["702.160a"],
        params: &[
            C,
            ("power", ParamKind::Count, true),
            ("toughness", ParamKind::Count, true),
        ],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "RAVENOUS",
        name: "Ravenous",
        cr_ref: "702.156",
        cr_rules: &["702.156a"],
        params: &[],
        multiplicity: IND,
        kinds: &["REPLACEMENT", "TRIGGERED"],
    },
    Row {
        id: "READ_AHEAD",
        name: "Read Ahead",
        cr_ref: "702.155",
        cr_rules: &["702.155a", "702.155b", "702.155c"],
        params: &[],
        multiplicity: Multiplicity::Redundant,
        kinds: &[],
    },
    Row {
        id: "RECONFIGURE",
        name: "Reconfigure",
        cr_ref: "702.151",
        cr_rules: &["702.151a", "702.151b"],
        params: &[C],
        multiplicity: IND,
        kinds: &["ACTIVATED"],
    },
    Row {
        id: "REMADE",
        name: "Remade",
        cr_ref: "702.150",
        cr_rules: &["702.150a"],
        params: &[],
        multiplicity: IND,
        kinds: &[],
    },
    Row {
        id: "SADDLE",
        name: "Saddle",
        cr_ref: "702.171",
        cr_rules: &["702.171a", "702.171b"],
        params: &[NP],
        multiplicity: IND,
        kinds: &["ACTIVATED"],
    },
    Row {
        id: "SOLVED",
        name: "Solved",
        cr_ref: "702.169",
        cr_rules: &["702.169a", "702.169b", "702.169c", "702.169d"],
        params: &[("ability", ParamKind::Instructions, true)],
        multiplicity: IND,
        kinds: &[],
    },
    Row {
        id: "SPACE_SCULPTOR",
        name: "Space Sculptor",
        cr_ref: "702.158",
        cr_rules: &["702.158b", "702.158c"],
        params: &[],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
    Row {
        id: "SPECTACLE",
        name: "Spectacle",
        cr_ref: "702.137",
        cr_rules: &["702.137a"],
        params: &[C],
        multiplicity: IND,
        kinds: &["STATIC"],
    },
];

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

/// A `PAY_MANA` cost object.
fn mana(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// A synthetic instruction: the controller draws `n`.
fn draw(n: i64) -> Value {
    json!({"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": n}})
}

/// A synthetic STATIC ability (a RULE with an opaque member).
fn static_ability() -> Value {
    json!({"kind": "STATIC", "abilityId": "test.ext_d_2_2.p0",
           "effects": [{"type": "RULE", "kind": "MAX_HAND_SIZE", "delta": 1}]})
}

/// A synthetic ACTIVATED ability: {T}: draw one.
fn activated_ability() -> Value {
    json!({"kind": "ACTIVATED", "abilityId": "test.ext_d_2_2.p1",
           "cost": [{"cost": "TAP_SOURCE"}], "effect": [draw(1)]})
}

/// A synthetic TRIGGERED ability: when this enters, draw one.
fn triggered_ability() -> Value {
    json!({"kind": "TRIGGERED", "abilityId": "test.ext_d_2_2.p2",
           "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
           "effect": [draw(1)]})
}

/// Valid params for `id` (the first variant).
fn valid(id: &str) -> Value {
    match id {
        "BACKUP" => json!({"n": 1}),
        "BOAST" => json!({"cost": mana("{1}{R}"), "effect": [draw(1)]}),
        "COMPANION" => json!({"condition": "test.condition.even_mana_values"}),
        "CRAFT" => json!({"cost": mana("{3}"), "materials": [{"pred": "IS_CREATURE"}]}),
        "PROTOTYPE" => json!({"cost": mana("{2}{G}"), "power": 2, "toughness": 3}),
        "SADDLE" => json!({"n": 2}),
        "SOLVED" => json!({"ability": static_ability()}),
        "CLEAVE"
        | "DISGUISE"
        | "ENCORE"
        | "MORE_THAN_MEETS_THE_EYE"
        | "MUTATE"
        | "RECONFIGURE"
        | "SPECTACLE" => json!({"cost": mana("{2}{B}")}),
        _ => Value::Null,
    }
}

/// Wrong-shape or out-of-range values per parameter name (each must be BadParam).
fn bad_values(param: &str) -> Vec<Value> {
    match param {
        "cost" => vec![
            json!(null),
            json!("PAY_MANA"),
            json!(3),
            json!([]),
            json!({}),
            json!({"cost": "NOT_A_COST"}),
            json!([{"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}]),
        ],
        "n" => vec![
            json!(0),
            json!(-1),
            json!(1.5),
            json!("2"),
            json!(null),
            json!(true),
            json!([1]),
            json!(9_007_199_254_740_992_u64),
            json!(u64::MAX),
        ],
        "power" | "toughness" => vec![
            json!(-1),
            json!(1.5),
            json!("2"),
            json!(null),
            json!(9_007_199_254_740_992_u64),
        ],
        "condition" => vec![json!(""), json!(1), json!(null), json!(["x"]), json!({})],
        "effect" => vec![
            json!([]),
            json!(draw(1)),
            json!("DRAW"),
            json!([{"op": "NO_SUCH_OP"}]),
            json!(null),
        ],
        "ability" => vec![
            json!(null),
            json!([]),
            json!({}),
            json!({"kind": "SPELL", "abilityId": "test.x", "effect": []}),
            json!({"kind": "STATIC", "abilityId": "test.x", "effects": []}),
        ],
        "materials" => vec![
            json!([]),
            json!({"pred": "IS_CREATURE"}),
            json!([{"pred": "NO_SUCH"}]),
            json!([{"zones": ["HAND"], "pred": "IS_CREATURE"}]),
            json!([{"zones": ["BATTLEFIELD"], "count": {"LITERAL": 1}, "pred": "IS_CREATURE"}]),
        ],
        _ => vec![],
    }
}

/// The registry with only the ext_d family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_d(&mut r).expect("register_ext_d");
    r
}

/// The expansion of `keyword` with `params`; panics on an error.
fn ex(keyword: &str, params: Value) -> Expansion {
    reg()
        .expand(&kw(CARD, keyword, params))
        .unwrap_or_else(|e| panic!("{keyword} should expand: {e}"))
}

/// The error of expanding `keyword` with `params`.
fn err(keyword: &str, params: Value) -> KeywordError {
    match reg().expand(&kw(CARD, keyword, params.clone())) {
        Ok(_) => panic!("{keyword} {params} should fail"),
        Err(e) => e,
    }
}

/// The wire form of the `i`-th generated ability.
fn wire(e: &Expansion, i: usize) -> Value {
    serde_json::to_value(&e.abilities[i]).expect("encode")
}

/// The kinds of the generated abilities, in order.
fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// The DSL encode/decode round trip of every generated ability.
fn round_trip(e: &Expansion) {
    for a in &e.abilities {
        let v = serde_json::to_value(a).expect("encode");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST = serde_json::from_value(v).expect("decode");
        assert_eq!(&back, a);
    }
}

/// Whether `e` is BadParam for `param`.
fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: x, .. } if x == param)
}

/// The CR text of the cached rules file, `None` when the cache is absent.
fn rules_text() -> Option<String> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../cr-cache/rules.txt");
    let text = std::fs::read_to_string(path).ok();
    // FINEPRINT_REQUIRE_CR_CACHE=1 (the `cr` workflow) makes a missing cache a failure.
    assert!(
        text.is_some() || std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
        "cr-cache/rules.txt is missing: run `cargo xtask cr fetch` (FINEPRINT_REQUIRE_CR_CACHE=1)"
    );
    text
}

/// Whether the rule `r` (e.g. "702.137" or "702.137a") starts a line of the CR text.
fn rule_exists(text: &str, r: &str) -> bool {
    text.lines().any(|l| {
        l.strip_prefix(r)
            .is_some_and(|rest| rest.starts_with(' ') || rest.starts_with('.'))
    })
}

/// The table row of `id`.
fn row(id: &str) -> &'static Row {
    TABLE
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is not in the table"))
}

/// The registration, parameter and multiplicity contract of one macro (REQ-DSL-014):
/// (a) registered with the table's id, name, cr_ref, cr_rules (all in the CR text), params and
/// multiplicity; (b) the valid expansion has the table's kinds, `.kN` ids, default facts, and
/// round-trips; (c) MissingParam for each required param, UnknownParam, BadParam per param;
/// (d) two equal instances give two ability sets (Independent) or one (Redundant).
fn contract(id: &str) {
    let row = row(id);
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} registered"));
    // (a)
    assert_eq!(m.id, row.id);
    assert_eq!(m.name, row.name, "{id} name");
    assert_eq!(m.cr_ref, row.cr_ref, "{id} cr_ref");
    assert_eq!(m.cr_rules, row.cr_rules, "{id} cr_rules");
    assert!(
        m.cr_rules.iter().all(|s| s.starts_with(m.cr_ref)),
        "{id}: every sub-rule is under the heading"
    );
    let params: Vec<_> = m
        .params
        .iter()
        .map(|p| (p.name, p.kind, p.required))
        .collect();
    assert_eq!(params, row.params.to_vec(), "{id} params");
    assert_eq!(m.multiplicity, row.multiplicity, "{id} multiplicity");
    match rules_text() {
        Some(text) => {
            for r in std::iter::once(&m.cr_ref).chain(m.cr_rules.iter()) {
                assert!(
                    rule_exists(&text, r),
                    "{id}: {r} is not in cr-cache/rules.txt"
                );
            }
            // Pin the complete source heading where the vocabulary uses a distinct name.
            // The interface table above independently checks the exported name.
            let source_digest = match id {
                "REMADE" => {
                    Some("8b1bed816e1f560479221a391f08a314f59ac79b65aa105b9f09dff663be89c8")
                }
                "ARM_REINFORCEMENTS" => {
                    Some("79d84bdbaa6ea852a10327250eed6e7a2d6aaa81af022469671e8f4d03061bb7")
                }
                _ => None,
            };
            let prefix = format!("{}. ", m.cr_ref);
            let heading = format!("{prefix}{}", m.name);
            assert!(
                text.lines().map(str::trim_end).any(|line| {
                    line.starts_with(&prefix)
                        && match source_digest {
                            Some(pin) => {
                                fineprint_base::hash::sha256(line.as_bytes()).to_hex() == pin
                            }
                            None => line == heading,
                        }
                }),
                "{id}: heading {heading:?}"
            );
        }
        None => eprintln!("cr-cache/rules.txt is absent: skipping the CR text check for {id}"),
    }
    // (b)
    let e = ex(id, valid(id));
    assert!(!e.abilities.is_empty(), "{id}: some ability");
    let ks = kinds(&e);
    for k in row.kinds {
        assert!(ks.contains(k), "{id}: {k} in {ks:?}");
    }
    let want_ids: Vec<String> = (0..e.abilities.len())
        .map(|i| format!("{CARD}.a0.k{i}"))
        .collect();
    let got_ids: Vec<String> = e
        .abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect();
    assert_eq!(got_ids, want_ids, "{id} ability ids");
    assert_eq!(e.facts, KeywordFacts::default(), "{id}: no facts");
    round_trip(&e);
    assert_eq!(ex(id, valid(id)), e, "{id}: deterministic");
    // (c)
    let base = match valid(id) {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    for (p, _, required) in row.params {
        let mut without = base.clone();
        without.remove(*p);
        let res = reg().expand(&kw(CARD, id, Value::Object(without)));
        if *required {
            assert_eq!(
                res,
                Err(KeywordError::MissingParam {
                    keyword: id.to_owned(),
                    param: (*p).to_owned()
                }),
                "{id}: missing {p}"
            );
        } else {
            assert!(res.is_ok(), "{id}: {p} is optional");
        }
        for bad in bad_values(p) {
            let mut with = base.clone();
            with.insert((*p).to_owned(), bad.clone());
            let e = err(id, Value::Object(with));
            assert!(is_bad(&e, p), "{id} {p}={bad}: {e:?}");
        }
    }
    let mut extra = base.clone();
    extra.insert("zz_undeclared".to_owned(), json!(1));
    assert_eq!(
        err(id, Value::Object(extra)),
        KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "zz_undeclared".to_owned()
        }
    );
    // (d)
    let first = kw(CARD, id, valid(id));
    let mut second = kw(CARD, id, valid(id));
    second.base.ability_id = format!("{CARD}.a1");
    let two = r.expand_all(&[first, second]).expect("expand_all");
    match row.multiplicity {
        Multiplicity::Independent => {
            assert_eq!(
                two.abilities.len(),
                2 * e.abilities.len(),
                "{id}: each adds"
            );
            assert_eq!(&two.abilities[..e.abilities.len()], &e.abilities[..]);
        }
        Multiplicity::Redundant => assert_eq!(two, e, "{id}: a second equal one adds nothing"),
    }
}

/// One contract test per macro, named `req_dsl_014_<keyword>_contract`.
macro_rules! contract_tests {
    ($($name:ident => $id:literal;)*) => {
        $(
            /// REQ-DSL-014, REQ-DOC-001: registration (CR heading, cr_rules in the CR text),
            /// params, expansion kinds, parameter errors and multiplicity (CR 113.2c) of the
            /// macro, against the interface table.
            #[test]
            fn $name() {
                contract($id);
            }
        )*
    };
}

contract_tests! {
    req_dsl_014_backup_contract => "BACKUP";
    req_dsl_014_boast_contract => "BOAST";
    req_dsl_014_cleave_contract => "CLEAVE";
    req_dsl_014_companion_contract => "COMPANION";
    req_dsl_014_remade_contract => "REMADE";
    req_dsl_014_craft_contract => "CRAFT";
    req_dsl_014_daybound_and_nightbound_contract => "DAYBOUND_AND_NIGHTBOUND";
    req_dsl_014_decayed_contract => "DECAYED";
    req_dsl_014_demonstrate_contract => "DEMONSTRATE";
    req_dsl_014_disguise_contract => "DISGUISE";
    req_dsl_014_encore_contract => "ENCORE";
    req_dsl_014_enlist_contract => "ENLIST";
    req_dsl_014_arm_reinforcements_contract => "ARM_REINFORCEMENTS";
    req_dsl_014_living_metal_contract => "LIVING_METAL";
    req_dsl_014_more_than_meets_the_eye_contract => "MORE_THAN_MEETS_THE_EYE";
    req_dsl_014_mutate_contract => "MUTATE";
    req_dsl_014_prototype_contract => "PROTOTYPE";
    req_dsl_014_ravenous_contract => "RAVENOUS";
    req_dsl_014_read_ahead_contract => "READ_AHEAD";
    req_dsl_014_reconfigure_contract => "RECONFIGURE";
    req_dsl_014_saddle_contract => "SADDLE";
    req_dsl_014_solved_contract => "SOLVED";
    req_dsl_014_space_sculptor_contract => "SPACE_SCULPTOR";
    req_dsl_014_spectacle_contract => "SPECTACLE";
}

// ---------------------------------------------------------------------------------------------
// Family surface
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: EXT_D_IDS equals the ids register_ext_d registers and the table's ids, is
/// ascending and has no duplicates; VISIT (CR 702.159, deferred) is not registered.
#[test]
fn req_dsl_014_ext_d_ids_match_registration() {
    let r = reg();
    assert_eq!(r.ids(), EXT_D_IDS.to_vec());
    let table: Vec<&str> = TABLE.iter().map(|r| r.id).collect();
    assert_eq!(EXT_D_IDS.to_vec(), table);
    assert!(
        EXT_D_IDS
            .windows(2)
            .all(|w| w[0].as_bytes() < w[1].as_bytes())
    );
    assert_eq!(
        EXT_D_IDS.iter().collect::<BTreeSet<_>>().len(),
        EXT_D_IDS.len()
    );
    assert_eq!(EXT_D_IDS.len(), 24);
    assert!(r.get("VISIT").is_none());
}

/// REQ-DSL-014: registering the family twice is DuplicateMacro (the registry keeps one macro
/// per id).
#[test]
fn req_dsl_014_ext_d_register_twice_is_duplicate() {
    let mut r = reg();
    assert_eq!(
        register_ext_d(&mut r),
        Err(KeywordError::DuplicateMacro(EXT_D_IDS[0].to_owned()))
    );
    assert_eq!(r.ids(), EXT_D_IDS.to_vec());
}

/// REQ-DSL-014; CR 702.155c: only read ahead is Redundant in this family.
#[test]
fn req_dsl_014_read_ahead_only_redundant() {
    let r = reg();
    for m in r.iter() {
        let redundant = m.multiplicity == Multiplicity::Redundant;
        assert_eq!(redundant, m.id == "READ_AHEAD", "{}", m.id);
    }
}

// ---------------------------------------------------------------------------------------------
// Expansion shapes, one per macro
// ---------------------------------------------------------------------------------------------

/// The single RULE effect of the static ability `i`.
fn rule_of(e: &Expansion, i: usize) -> Value {
    let w = wire(e, i);
    assert_eq!(w["kind"], "STATIC");
    assert_eq!(w["effects"].as_array().map(Vec::len), Some(1));
    w["effects"][0].clone()
}

/// REQ-DSL-014; CR 702.137a: one STATIC ALT_COST_GRANT on the stack, gated on an opponent's
/// life loss this turn, with the cost given.
#[test]
fn req_dsl_014_spectacle_expansion() {
    let e = ex("SPECTACLE", valid("SPECTACLE"));
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = wire(&e, 0);
    assert_eq!(w["functionsIn"], json!(["STACK"]));
    assert_eq!(
        w["condition"]["lhs"],
        json!({"HISTORY": {"LIFE_LOST_THIS_TURN": {"player": {"ref": "EACH_OPPONENT"}}}})
    );
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["keyword"], "SPECTACLE");
    assert_eq!(r["objects"], json!({"ref": "SELF"}));
    assert_eq!(r["cost"], json!([mana("{2}{B}")]));
    // A cost array is accepted too, and gives the same node.
    let arr = ex("SPECTACLE", json!({"cost": [mana("{2}{B}")]}));
    assert_eq!(arr, e);
}

/// REQ-DSL-014; CR 702.139a, 702.139b: one STATIC ZONE_RULE carrying the condition and the {3}
/// special action from outside the game, once per game.
#[test]
fn req_dsl_014_companion_expansion() {
    let e = ex("COMPANION", valid("COMPANION"));
    assert_eq!(kinds(&e), ["STATIC"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ZONE_RULE");
    assert_eq!(r["condition"], "test.condition.even_mana_values");
    assert_eq!(r["startingDeck"], "AFTER_SIDEBOARD");
    let sa = &r["specialAction"];
    assert_eq!(sa["cost"], json!([mana("{3}")]));
    assert_eq!(sa["from"], "OUTSIDE_GAME");
    assert_eq!(sa["to"], "HAND");
    assert_eq!(sa["perGame"], 1);
    assert_eq!(sa["usesStack"], false);
}

/// REQ-DSL-014; CR 702.140a, 702.140c: a STATIC ALT_COST_GRANT on the stack targeting a
/// non-Human creature with the same owner, and a REPLACEMENT merging instead of entering.
#[test]
fn req_dsl_014_mutate_expansion() {
    let e = ex("MUTATE", valid("MUTATE"));
    assert_eq!(kinds(&e), ["STATIC", "REPLACEMENT"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["castMode"], "MUTATE");
    let target = r["target"].to_string();
    assert!(
        target.contains("Human") && target.contains("OWNED_BY"),
        "{target}"
    );
    assert_eq!(wire(&e, 0)["functionsIn"], json!(["STACK"]));
    let k1 = wire(&e, 1);
    assert_eq!(k1["match"]["event"], "ENTERS");
    assert_eq!(k1["condition"]["lhs"], json!({"MEMORY": "costPaid.mutate"}));
    assert_eq!(k1["replaceWith"][0]["op"], "INSTEAD");
    assert_eq!(
        k1["replaceWith"][0]["instructions"][0]["op"],
        "MUTATE_MERGE"
    );
}

/// REQ-DSL-014; CR 702.141a: an ACTIVATED graveyard ability at sorcery speed whose cost adds
/// exiling this card; one token copy per opponent, haste, sacrificed at the next end step.
#[test]
fn req_dsl_014_encore_expansion() {
    let e = ex("ENCORE", valid("ENCORE"));
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = wire(&e, 0);
    assert_eq!(w["functionsIn"], json!(["GRAVEYARD"]));
    assert_eq!(w["timing"], "SORCERY");
    assert_eq!(w["cost"][0], mana("{2}{B}"));
    assert_eq!(w["cost"][1]["cost"], "EXILE_FROM_ZONE");
    assert_eq!(w["cost"][1]["zone"], "GRAVEYARD");
    let ops: Vec<&str> = w["effect"]
        .as_array()
        .expect("effect")
        .iter()
        .filter_map(|i| i["op"].as_str())
        .collect();
    assert_eq!(
        ops,
        [
            "FOR_EACH",
            "CREATE_CONTINUOUS_EFFECT",
            "CREATE_DELAYED_TRIGGER"
        ]
    );
    assert_eq!(w["effect"][0]["iterator"], json!({"ref": "EACH_OPPONENT"}));
    assert_eq!(w["effect"][0]["body"][0]["op"], "CREATE_COPY_TOKEN");
    assert!(w["effect"][1].to_string().contains("HASTE"));
    assert_eq!(w["effect"][2]["trigger"]["step"], "END");
}

/// REQ-DSL-014; CR 702.142a: an ACTIVATED ability with the given cost and effect, once each
/// turn, only if this creature attacked this turn.
#[test]
fn req_dsl_014_boast_expansion() {
    let e = ex(
        "BOAST",
        json!({"cost": mana("{1}{R}"), "effect": [draw(2)]}),
    );
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = wire(&e, 0);
    assert_eq!(w["cost"], json!([mana("{1}{R}")]));
    assert_eq!(w["effect"], json!([draw(2)]));
    assert_eq!(w["limits"], json!([{"perTurn": 1}]));
    assert!(w.get("timing").is_none(), "any time it could be activated");
    assert!(w["activateOnlyIf"].to_string().contains("attackedThisTurn"));
}

/// REQ-DSL-014; CR 702.144a: a CAST trigger of this spell; "you may" copy it, then the
/// opponent's copy.
#[test]
fn req_dsl_014_demonstrate_expansion() {
    let e = ex("DEMONSTRATE", Value::Null);
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = wire(&e, 0);
    assert_eq!(w["trigger"]["event"]["kind"], "CAST");
    assert_eq!(w["trigger"]["event"]["subject"], json!({"ref": "SELF"}));
    assert_eq!(w["effect"][0]["op"], "MAY");
    assert_eq!(w["effect"][0]["body"].as_array().map(Vec::len), Some(2));
    assert_eq!(w["effect"][0]["body"][0]["op"], "COPY_SPELL_OR_ABILITY");
    assert_eq!(w["effect"][0]["body"][0]["newTargets"], true);
}

/// REQ-DSL-014; CR 702.145b-g: the night entry replacement, then the daybound pair gated on the
/// front face and the nightbound pair gated on the back face.
#[test]
fn req_dsl_014_daybound_and_nightbound_expansion() {
    let e = ex("DAYBOUND_AND_NIGHTBOUND", Value::Null);
    assert_eq!(
        kinds(&e),
        ["REPLACEMENT", "STATIC", "STATIC", "STATIC", "STATIC"]
    );
    let k0 = wire(&e, 0);
    assert_eq!(k0["match"]["event"], "ENTERS");
    assert_eq!(k0["replaceWith"][0]["set"], json!({"transformed": true}));
    assert!(k0["condition"].to_string().contains("NIGHT"));
    let k1 = rule_of(&e, 1);
    assert_eq!(k1["kind"], "SBA_RULE");
    assert_eq!(k1["transformWhen"], "NIGHT");
    assert_eq!(k1["becomeIfNeither"], "DAY");
    assert_eq!(k1["stateBased"], false);
    assert_eq!(rule_of(&e, 2)["exceptBy"], "DAYBOUND");
    let k3 = rule_of(&e, 3);
    assert_eq!(k3["transformWhen"], "DAY");
    assert_eq!(k3["onlyIfNoDaybound"], true);
    assert_eq!(rule_of(&e, 4)["exceptBy"], "NIGHTBOUND");
    // The front pair and the back pair have opposite conditions.
    let front = wire(&e, 1)["condition"].clone();
    let back = wire(&e, 3)["condition"].clone();
    assert_eq!(front, json!({"op": "NOT", "condition": back}));
}

/// REQ-DSL-014; CR 702.147a: "can't block" and an attack trigger that sacrifices it at end of
/// combat.
#[test]
fn req_dsl_014_decayed_expansion() {
    let e = ex("DECAYED", Value::Null);
    assert_eq!(kinds(&e), ["STATIC", "TRIGGERED"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "BLOCK_RESTRICTION");
    assert_eq!(r["blockers"], json!({"ref": "SELF"}));
    let t = wire(&e, 1);
    assert_eq!(t["trigger"]["event"]["kind"], "ATTACKS");
    let d = &t["effect"][0];
    assert_eq!(d["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(d["trigger"]["step"], "END_OF_COMBAT");
    assert_eq!(d["oneShot"], true);
    assert_eq!(d["effect"][0]["op"], "SACRIFICE");
}

/// REQ-DSL-014; CR 702.148a, 702.148b: the alternative cost on the stack and, when it was paid,
/// a layer 3 text-changing effect on this spell.
#[test]
fn req_dsl_014_cleave_expansion() {
    let e = ex("CLEAVE", valid("CLEAVE"));
    assert_eq!(kinds(&e), ["STATIC", "STATIC"]);
    assert_eq!(rule_of(&e, 0)["kind"], "ALT_COST_GRANT");
    let k1 = wire(&e, 1);
    assert_eq!(k1["functionsIn"], json!(["STACK"]));
    assert_eq!(k1["condition"]["lhs"], json!({"MEMORY": "costPaid.cleave"}));
    assert_eq!(k1["effects"][0]["type"], "CHAR");
    assert_eq!(k1["effects"][0]["layer"], "3");
    assert_eq!(
        k1["effects"][0]["modification"]["op"],
        "REMOVE_BRACKETED_TEXT"
    );
}

/// REQ-DSL-014; CR 702.150a: a REPLACEMENT on entering, when LifePaid mana was paid with life,
/// reducing the loyalty counters by two per symbol.
#[test]
fn req_dsl_014_remade_expansion() {
    let e = ex("REMADE", Value::Null);
    assert_eq!(kinds(&e), ["REPLACEMENT"]);
    let w = wire(&e, 0);
    assert_eq!(w["match"]["event"], "ENTERS");
    assert_eq!(w["replaceWith"][0]["set"]["counterKind"], "loyalty");
    assert_eq!(w["replaceWith"][0]["set"]["counterReductionPerSymbol"], 2);
    assert_eq!(w["condition"]["lhs"], json!({"MEMORY": "lifePayment"}));
}

/// REQ-DSL-014; CR 702.151a, 702.151b: attach (sorcery, another target creature you control),
/// unattach (only while attached to a creature), and not a creature while attached.
#[test]
fn req_dsl_014_reconfigure_expansion() {
    let e = ex("RECONFIGURE", valid("RECONFIGURE"));
    assert_eq!(kinds(&e), ["ACTIVATED", "ACTIVATED", "STATIC"]);
    let k0 = wire(&e, 0);
    assert_eq!(k0["timing"], "SORCERY");
    assert_eq!(k0["effect"][0]["op"], "ATTACH");
    let target = k0["targets"][0]["selector"].to_string();
    assert!(
        target.contains("NOT") && target.contains("CONTROLLED_BY"),
        "{target}"
    );
    let k1 = wire(&e, 1);
    assert_eq!(k1["timing"], "SORCERY");
    assert!(k1["activateOnlyIf"].to_string().contains("ATTACHED_TO"));
    assert_eq!(k1["effect"][0]["op"], "NATIVE_EFFECT");
    let k2 = wire(&e, 2);
    assert_eq!(k2["effects"][0]["layer"], "4");
    assert_eq!(k2["effects"][0]["modification"]["op"], "REMOVE_CARD_TYPES");
    assert_eq!(k2["condition"], k1["activateOnlyIf"]);
}

/// REQ-DSL-014; CR 702.154a-d: a linked optional attack cost tapping another eligible creature,
/// and its trigger giving +X/+0, X the tapped creature's power; each instance has its own link.
#[test]
fn req_dsl_014_enlist_expansion() {
    let e = ex("ENLIST", Value::Null);
    assert_eq!(kinds(&e), ["STATIC", "TRIGGERED"]);
    let link = json!([format!("{CARD}.a0.enlist")]);
    assert_eq!(wire(&e, 0)["linkIds"], link);
    assert_eq!(wire(&e, 1)["linkIds"], link);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ATTACK_COST");
    assert_eq!(r["optional"], true);
    assert_eq!(r["cost"][0]["cost"], "TAP_OBJECTS");
    let sel = r["cost"][0]["selector"].to_string();
    for needle in [
        "UNTAPPED",
        "ATTACKING",
        "HASTE",
        "ENTERED_THIS_TURN",
        "SAME_AS",
    ] {
        assert!(sel.contains(needle), "{needle} in {sel}");
    }
    let t = wire(&e, 1);
    assert_eq!(t["trigger"]["event"]["kind"], "TAPPED");
    let pump = &t["effect"][0]["effects"][0]["modification"];
    assert_eq!(pump["op"], "MODIFY_PT");
    assert_eq!(
        pump["power"],
        json!({"ATTR": {"ref": "BOUND", "var": "$enlisted", "attr": "POWER"}})
    );
    assert_eq!(pump["toughness"], 0);
    // CR 702.154d: a second instance links to its own cost.
    let mut second = kw(CARD, "ENLIST", Value::Null);
    second.base.ability_id = format!("{CARD}.a1");
    let e2 = reg().expand(&second).expect("expand");
    assert_eq!(
        wire(&e2, 1)["linkIds"],
        json!([format!("{CARD}.a1.enlist")])
    );
}

/// REQ-DSL-014; CR 702.155a-c: the chapter-trigger prohibition and the lore counter choice on
/// entering; a second equal instance adds nothing.
#[test]
fn req_dsl_014_read_ahead_expansion() {
    let e = ex("READ_AHEAD", Value::Null);
    assert_eq!(kinds(&e), ["STATIC", "REPLACEMENT"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "PROHIBITION");
    assert_eq!(r["action"], "CHAPTER_TRIGGER");
    let k1 = wire(&e, 1);
    assert_eq!(k1["replaceWith"][0]["set"]["counterKind"], "lore");
    assert_eq!(
        k1["replaceWith"][0]["set"]["choose"],
        "ONE_TO_FINAL_CHAPTER"
    );
}

/// REQ-DSL-014; CR 702.156a, 107.3m, 603.4: enters with X +1/+1 counters, and an entering
/// trigger with the intervening "if X is 5 or more" that draws a card.
#[test]
fn req_dsl_014_ravenous_expansion() {
    let e = ex("RAVENOUS", Value::Null);
    assert_eq!(kinds(&e), ["REPLACEMENT", "TRIGGERED"]);
    let k0 = wire(&e, 0);
    assert_eq!(k0["replaceWith"][0]["set"]["counterKind"], "+1/+1");
    assert_eq!(k0["replaceWith"][0]["set"]["counterCountFrom"], "X");
    let k1 = wire(&e, 1);
    assert_eq!(k1["trigger"]["event"]["kind"], "ENTERS");
    assert_eq!(
        k1["interveningIf"],
        json!({"pred": "COMPARE", "cmp": "GE", "lhs": "X", "rhs": {"LITERAL": 5}})
    );
    assert_eq!(k1["effect"][0]["op"], "DRAW");
}

/// REQ-DSL-014; CR 702.158b, 702.158c, 704.5u: one STATIC SBA_RULE giving sector designations
/// to creatures without one.
#[test]
fn req_dsl_014_space_sculptor_expansion() {
    let e = ex("SPACE_SCULPTOR", Value::Null);
    assert_eq!(kinds(&e), ["STATIC"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "SBA_RULE");
    assert_eq!(r["values"], json!(["alpha", "beta", "gamma"]));
    assert_eq!(r["copiable"], false);
    assert!(r["creatures"].to_string().contains("sector"));
}

/// REQ-DSL-014; CR 702.160a: one STATIC CAST_PERMISSION with the alternative mana cost, power
/// and toughness; 0 is a legal power or toughness.
#[test]
fn req_dsl_014_prototype_expansion() {
    let e = ex("PROTOTYPE", valid("PROTOTYPE"));
    assert_eq!(kinds(&e), ["STATIC"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "CAST_PERMISSION");
    assert_eq!(r["castMode"], "PROTOTYPED");
    assert_eq!(r["cost"], json!([mana("{2}{G}")]));
    assert_eq!(
        (r["power"].clone(), r["toughness"].clone()),
        (json!(2), json!(3))
    );
    let zero = ex(
        "PROTOTYPE",
        json!({"cost": mana("{1}"), "power": 0, "toughness": 0}),
    );
    assert_eq!(rule_of(&zero, 0)["power"], 0);
    let max = ex(
        "PROTOTYPE",
        json!({"cost": mana("{1}"), "power": 9_007_199_254_740_991_u64, "toughness": 1}),
    );
    round_trip(&max);
}

/// REQ-DSL-014; CR 702.161a, 613.1d: during your turn (SELF controlled by the active player),
/// a layer 4 effect adding Artifact and Creature.
#[test]
fn req_dsl_014_living_metal_expansion() {
    let e = ex("LIVING_METAL", Value::Null);
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = wire(&e, 0);
    assert_eq!(
        w["condition"]["lhs"],
        json!({"MEMORY": "turn.controllerActive"})
    );
    assert_eq!(w["effects"][0]["layer"], "4");
    assert_eq!(
        w["effects"][0]["modification"],
        json!({"op": "ADD_TYPES", "cardTypes": ["Artifact", "Creature"]})
    );
}

/// REQ-DSL-014; CR 702.162a: one STATIC ALT_COST_GRANT casting it converted, no zone limit.
#[test]
fn req_dsl_014_more_than_meets_the_eye_expansion() {
    let e = ex("MORE_THAN_MEETS_THE_EYE", valid("MORE_THAN_MEETS_THE_EYE"));
    assert_eq!(kinds(&e), ["STATIC"]);
    assert!(wire(&e, 0).get("functionsIn").is_none());
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["castMode"], "CONVERTED");
}

/// REQ-DSL-014; CR 702.163a: an entering trigger creating a 2/2 red Rebel creature token, then
/// attaching this Equipment to it.
#[test]
fn req_dsl_014_arm_reinforcements_expansion() {
    let e = ex("ARM_REINFORCEMENTS", Value::Null);
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = wire(&e, 0);
    assert_eq!(w["trigger"]["event"]["kind"], "ENTERS");
    let token = &w["effect"][0];
    assert_eq!(token["op"], "CREATE_TOKEN");
    assert_eq!(token["inline"]["subtypes"], json!(["Rebel"]));
    assert_eq!(token["inline"]["colors"], json!(["red"]));
    assert_eq!(
        (
            token["inline"]["power"].clone(),
            token["inline"]["toughness"].clone()
        ),
        (json!(2), json!(2))
    );
    assert_eq!(w["effect"][1]["op"], "ATTACH");
    assert_eq!(
        w["effect"][1]["to"],
        json!({"ref": "REMEMBERED", "key": "armReinforcements.token"})
    );
}

/// REQ-DSL-014; CR 702.165a, 702.165c: an entering trigger with one creature target getting N
/// +1/+1 counters; with an ability, another target gains it until end of turn.
#[test]
fn req_dsl_014_backup_expansion() {
    let e = ex("BACKUP", json!({"n": 3}));
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = wire(&e, 0);
    assert_eq!(w["targets"][0]["min"], 1);
    assert_eq!(
        w["effect"],
        json!([{"op": "PUT_COUNTERS", "objects": {"ref": "TARGET", "slot": 0},
                "kind": "+1/+1", "count": {"LITERAL": 3}}])
    );
    let g = ex("BACKUP", json!({"n": 1, "ability": static_ability()}));
    let w = wire(&g, 0);
    assert_eq!(w["effect"][1]["op"], "IF");
    let grant = &w["effect"][1]["then"][0];
    assert_eq!(grant["duration"], json!({"kind": "UNTIL_END_OF_TURN"}));
    assert_eq!(grant["effects"][0]["layer"], "6");
    let abilities = grant["effects"][0]["modification"]["abilities"].clone();
    let back: AbilityAST = serde_json::from_value(abilities[0].clone()).expect("decode");
    let want: AbilityAST = serde_json::from_value(static_ability()).expect("decode");
    assert_eq!(back, want);
}

/// REQ-DSL-014; CR 702.167a, 702.167b: an ACTIVATED sorcery-speed ability exiling this permanent
/// and one object per material (a permanent you control or a card in your graveyard), returning
/// it transformed under its owner's control.
#[test]
fn req_dsl_014_craft_expansion() {
    let e = ex(
        "CRAFT",
        json!({"cost": mana("{3}"),
               "materials": [{"pred": "IS_CREATURE"}, {"ref": "TARGET", "slot": 0},
                             {"zones": ["GRAVEYARD"]}]}),
    );
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = wire(&e, 0);
    assert_eq!(w["timing"], "SORCERY");
    let cost = w["cost"].as_array().expect("cost");
    assert_eq!(cost.len(), 5, "cost, this permanent, three materials");
    assert_eq!(cost[1]["zone"], "BATTLEFIELD");
    assert_eq!(cost[1]["selector"], json!({"ref": "SELF"}));
    for m in &cost[2..] {
        assert_eq!(m["cost"], "EXILE_FROM_ZONE");
        assert_eq!(m["selector"]["zones"], json!(["BATTLEFIELD", "GRAVEYARD"]));
    }
    assert!(cost[3]["selector"].to_string().contains("TARGET"));
    assert_eq!(w["effect"][0]["op"], "MOVE");
    assert_eq!(w["effect"][0]["transformed"], true);
    assert_eq!(w["effect"][0]["underControlOf"], json!({"ref": "OWNER"}));
}

/// REQ-DSL-014; CR 702.168a-d: one STATIC ALT_COST_GRANT paying {3} face down, with the turn
/// face up special action for the disguise cost.
#[test]
fn req_dsl_014_disguise_expansion() {
    let e = ex("DISGUISE", valid("DISGUISE"));
    assert_eq!(kinds(&e), ["STATIC"]);
    let r = rule_of(&e, 0);
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["cost"], json!([mana("{3}")]));
    assert_eq!(r["faceDown"], true);
    assert_eq!(r["profile"], "DISGUISE");
    assert_eq!(r["specialAction"]["action"], "TURN_FACE_UP");
    assert_eq!(r["specialAction"]["cost"], json!([mana("{2}{B}")]));
}

/// REQ-DSL-014; CR 702.169a-d: the given ability as k0, gated on this Case being solved: in
/// its condition (static, triggered) or in activateOnlyIf (activated).
#[test]
fn req_dsl_014_solved_expansion() {
    let s = ex("SOLVED", json!({"ability": static_ability()}));
    assert_eq!(kinds(&s), ["STATIC"]);
    let w = wire(&s, 0);
    assert_eq!(w["abilityId"], format!("{CARD}.a0.k0"));
    assert!(w["condition"].to_string().contains("solved"));
    assert_eq!(w["effects"], static_ability()["effects"]);
    let t = ex("SOLVED", json!({"ability": triggered_ability()}));
    assert_eq!(kinds(&t), ["TRIGGERED"]);
    assert!(wire(&t, 0)["condition"].to_string().contains("solved"));
    assert!(wire(&t, 0).get("interveningIf").is_none());
    let x = ex("SOLVED", json!({"ability": activated_ability()}));
    assert_eq!(kinds(&x), ["ACTIVATED"]);
    assert!(wire(&x, 0)["activateOnlyIf"].to_string().contains("solved"));
    assert!(wire(&x, 0).get("condition").is_none());
    // An own condition and restriction are kept (AND).
    let mut own = activated_ability();
    own["activateOnlyIf"] = json!({"pred": "IS_CREATURE"});
    own["condition"] = json!({"pred": "IS_LAND"});
    own["abilityWord"] = json!("test_word");
    own["functionsIn"] = json!(["BATTLEFIELD"]);
    own["linkIds"] = json!(["test.link"]);
    own["isManaAbility"] = json!(false);
    own["textSpan"] = json!([1, 2]);
    let y = wire(&ex("SOLVED", json!({"ability": own})), 0);
    assert_eq!(y["activateOnlyIf"]["op"], "AND");
    assert_eq!(y["condition"], json!({"pred": "IS_LAND"}));
    assert_eq!(y["abilityWord"], "test_word");
    assert_eq!(y["linkIds"], json!(["test.link"]));
    // Replacement and keyword abilities are gated in their condition.
    let rep = json!({"kind": "REPLACEMENT", "abilityId": "test.r",
                     "match": {"event": "ENTERS", "affected": {"ref": "SELF"}},
                     "replaceWith": [{"op": "SKIP"}]});
    let r = ex("SOLVED", json!({"ability": rep}));
    assert!(wire(&r, 0)["condition"].to_string().contains("solved"));
    let k = ex(
        "SOLVED",
        json!({"ability": {"kind": "KEYWORD", "abilityId": "test.k", "keyword": "FLYING"}}),
    );
    assert_eq!(kinds(&k), ["KEYWORD"]);
    assert!(wire(&k, 0)["condition"].to_string().contains("solved"));
}

/// REQ-DSL-014; CR 702.171a, 702.171b: an ACTIVATED sorcery-speed ability tapping other
/// untapped creatures you control, total power N, making this permanent saddled.
#[test]
fn req_dsl_014_saddle_expansion() {
    let e = ex("SADDLE", json!({"n": 4}));
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = wire(&e, 0);
    assert_eq!(w["timing"], "SORCERY");
    assert_eq!(w["cost"][0]["cost"], "TAP_OBJECTS");
    assert_eq!(w["cost"][0]["count"], "X");
    assert_eq!(w["activateOnlyIf"]["rhs"], json!({"LITERAL": 4}));
    assert_eq!(
        w["effect"][0],
        json!({"op": "SET_DESIGNATION", "kind": "saddled", "value": true, "to": {"ref": "SELF"}})
    );
    assert_ne!(ex("SADDLE", json!({"n": 5})), e, "n changes the node");
}

// ---------------------------------------------------------------------------------------------
// Property tests (R3, R12)
// ---------------------------------------------------------------------------------------------

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(rng.next_u64() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
}

/// A random JSON value of bounded depth (hostile params).
fn hostile(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 {
        idx(rng, 7)
    } else {
        idx(rng, 10)
    };
    match pick {
        0 => Value::Null,
        1 => json!(rng.next_u64().is_multiple_of(2)),
        2 => json!(rng.next_u64()),
        3 => json!(-i64::try_from(rng.next_u64() >> 2).unwrap_or(0)),
        4 => serde_json::from_str(&format!("{}.5", rng.next_u64() >> 40)).unwrap_or(Value::Null),
        5 => {
            let words = [
                "cost",
                "PAY_MANA",
                "{3}",
                "SELF",
                "IS_CREATURE",
                "",
                "\u{fffe}",
                "STATIC",
                "DRAW",
            ];
            json!(words[idx(rng, words.len())])
        }
        6 => [mana("{1}"), draw(1), static_ability(), activated_ability()][idx(rng, 4)].clone(),
        7 => json!(1 + rng.next_u64() % 5),
        8 => Value::Array((0..idx(rng, 4)).map(|_| hostile(rng, depth - 1)).collect()),
        _ => {
            let keys = [
                "cost",
                "n",
                "effect",
                "ability",
                "materials",
                "condition",
                "power",
                "toughness",
                "pred",
                "ref",
                "op",
                "kind",
                "mana",
            ];
            Value::Object(
                (0..idx(rng, 5))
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

/// REQ-DSL-014; R12, R3: seeded random params (wrong types, huge numbers, nested values,
/// noncharacters, half-valid objects) for every macro never panic; every expansion is Ok or a
/// KeywordError, is the same when repeated, and an Ok expansion round-trips.
#[test]
fn property_ext_d_hostile_params_never_panic_and_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_0074_000D);
    let mut oks = 0_u32;
    for i in 0..6000 {
        let id = EXT_D_IDS[i % EXT_D_IDS.len()];
        let params = hostile(&mut rng, 4);
        let k = kw(CARD, id, params);
        let first = r.expand(&k);
        assert_eq!(r.expand(&k), first, "{id}: deterministic");
        if let Ok(e) = first {
            round_trip(&e);
            oks += 1;
        }
    }
    assert!(oks > 0, "some hostile params are accepted");
    // Very deep nesting is refused by the depth-bounded decoders, never a stack overflow.
    let mut deep = json!({"pred": "IS_CREATURE"});
    for _ in 0..300 {
        deep = json!({"op": "NOT", "condition": deep});
    }
    let e = r.expand(&kw(
        CARD,
        "CRAFT",
        json!({"cost": mana("{1}"), "materials": [deep]}),
    ));
    assert!(matches!(e, Err(ref x) if is_bad(x, "materials")), "{e:?}");
    let mut deep_ab = draw(1);
    for _ in 0..300 {
        deep_ab = json!({"op": "MAY", "player": {"ref": "CONTROLLER"}, "body": [deep_ab]});
    }
    let e = r.expand(&kw(
        CARD,
        "BOAST",
        json!({"cost": mana("{1}"), "effect": [deep_ab]}),
    ));
    assert!(matches!(e, Err(ref x) if is_bad(x, "effect")), "{e:?}");
}

/// Valid params for `id`, varied by `rng`.
fn varied(rng: &mut SplitMix64, id: &str) -> Value {
    let costs = [
        mana("{1}"),
        mana("{X}{R}"),
        json!([mana("{2}"), {"cost": "TAP_SOURCE"}]),
    ];
    let cost = costs[idx(rng, costs.len())].clone();
    let n = 1 + rng.next_u64() % 9;
    match id {
        "BACKUP" if rng.next_u64().is_multiple_of(2) => {
            let ability = [static_ability(), triggered_ability()][idx(rng, 2)].clone();
            json!({"n": n, "ability": ability})
        }
        "BACKUP" | "SADDLE" => json!({"n": n}),
        "BOAST" => {
            let effect: Vec<Value> = [draw(1), draw(2)][..1 + idx(rng, 2)].to_vec();
            json!({"cost": cost, "effect": effect})
        }
        "COMPANION" => json!({"condition": format!("test.condition.{n}")}),
        "CRAFT" => {
            let all = [json!({"pred": "IS_LAND"}), json!({"ref": "SELF"})];
            let materials: Vec<Value> = all[..1 + idx(rng, 2)].to_vec();
            json!({"cost": cost, "materials": materials})
        }
        "PROTOTYPE" => json!({"cost": cost, "power": n - 1, "toughness": n}),
        "SOLVED" => {
            let all = [static_ability(), triggered_ability(), activated_ability()];
            json!({"ability": all[idx(rng, all.len())].clone()})
        }
        "CLEAVE"
        | "DISGUISE"
        | "ENCORE"
        | "MORE_THAN_MEETS_THE_EYE"
        | "MUTATE"
        | "RECONFIGURE"
        | "SPECTACLE" => json!({"cost": cost}),
        _ => Value::Null,
    }
}

/// REQ-DSL-014; R3; CR 113.2c, 702.155c: random sequences of valid instances (each its own
/// ability id) expand in input order with `.kN` ids per instance, deterministically; a read
/// ahead equal to an earlier one adds nothing, every other instance adds.
#[test]
fn property_ext_d_sequences_in_order_and_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_0074_00D0);
    for _ in 0..300 {
        let len = idx(&mut rng, 6);
        let mut ks: Vec<KeywordInstanceAST> = Vec::new();
        for i in 0..len {
            let id = EXT_D_IDS[idx(&mut rng, EXT_D_IDS.len())];
            let params = varied(&mut rng, id);
            let mut k = kw(CARD, id, params);
            k.base.ability_id = format!("{CARD}.a{i}");
            ks.push(k);
        }
        let all = r.expand_all(&ks).expect("expand_all");
        assert_eq!(r.expand_all(&ks).expect("again"), all, "deterministic");
        let mut want: Vec<String> = Vec::new();
        let mut seen_read_ahead = false;
        for k in &ks {
            if k.keyword == "READ_AHEAD" {
                if seen_read_ahead {
                    continue;
                }
                seen_read_ahead = true;
            }
            let one = r.expand(k).expect("expand");
            want.extend((0..one.abilities.len()).map(|n| format!("{}.k{n}", k.base.ability_id)));
        }
        let got: Vec<String> = all
            .abilities
            .iter()
            .map(|a| a.base().ability_id.clone())
            .collect();
        assert_eq!(got, want);
        round_trip(&all);
    }
}
