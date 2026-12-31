// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Tests for keyword family ext_b (REQ-DSL-014; REQ-DOC-001 for the CR citations): the keyword
//! macros of CR 702.64 to 702.99. For every macro: registration (id, CR heading name, cr_ref and
//! cr_rules, each present in the CR text cache, params, multiplicity), the MissingParam,
//! UnknownParam and BadParam errors, and the multiplicity of two identical instances through
//! `expand_all`; one expansion-shape test per macro on the wire form; the family id list; and
//! seeded property tests (random valid instance sequences, hostile params). Synthetic data only
//! (R5: no card data; the card is `test.ext_b_2_2`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::expr::PredicateAST;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    EXT_B_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind,
    register_ext_b,
};

// ---------------------------------------------------------------------------------------------
// The interface table (the brief's)
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.ext_b_2_2";

/// One parameter: (name, kind, required).
type Param = (&'static str, ParamKind, bool);

/// One row of the interface table.
struct Spec {
    /// The vocab id.
    id: &'static str,
    /// The CR heading name.
    name: &'static str,
    /// The CR heading rule.
    cr_ref: &'static str,
    /// The sub-rules implemented.
    cr_rules: &'static [&'static str],
    /// The parameters.
    params: &'static [Param],
    /// The multiplicity.
    multiplicity: Multiplicity,
    /// The ability kinds the expansion must contain ("S", "T", "A", "R", "P").
    kinds: &'static [&'static str],
}

/// `n` (required count).
const N: Param = ("n", ParamKind::Count, true);
/// `cost` (required cost).
const C: Param = ("cost", ParamKind::Cost, true);
/// Independent.
const IND: Multiplicity = Multiplicity::Independent;

/// Shorthand for a spec row.
const fn row(
    id: &'static str,
    name: &'static str,
    cr_ref: &'static str,
    cr_rules: &'static [&'static str],
    params: &'static [Param],
    multiplicity: Multiplicity,
    kinds: &'static [&'static str],
) -> Spec {
    Spec {
        id,
        name,
        cr_ref,
        cr_rules,
        params,
        multiplicity,
        kinds,
    }
}

/// Every macro of the family, ascending by id.
const SPECS: &[Spec] = &[
    row(
        "ABSORB",
        "Absorb",
        "702.64",
        &["702.64a", "702.64b", "702.64c"],
        &[N],
        IND,
        &["R"],
    ),
    row(
        "AURA_SWAP",
        "Aura Swap",
        "702.65",
        &["702.65a", "702.65b"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "BATTLE_CRY",
        "Battle Cry",
        "702.91",
        &["702.91a", "702.91b"],
        &[],
        IND,
        &["T"],
    ),
    row(
        "CHAMPION",
        "Champion",
        "702.72",
        &["702.72a", "702.72b", "702.72c"],
        &[("quality", ParamKind::Quality, true)],
        IND,
        &["T"],
    ),
    row(
        "CIPHER",
        "Cipher",
        "702.99",
        &["702.99a", "702.99b", "702.99c"],
        &[],
        IND,
        &["P"],
    ),
    row(
        "CONSPIRE",
        "Conspire",
        "702.78",
        &["702.78a", "702.78b"],
        &[],
        IND,
        &["S", "T"],
    ),
    row(
        "DEVOUR",
        "Devour",
        "702.82",
        &["702.82a", "702.82b", "702.82c"],
        &[
            N,
            ("timesDevoured", ParamKind::Flag, false),
            ("quality", ParamKind::Quality, false),
        ],
        IND,
        &["R"],
    ),
    row(
        "FORTIFY",
        "Fortify",
        "702.67",
        &["702.67a", "702.67c"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "FRENZY",
        "Frenzy",
        "702.68",
        &["702.68a", "702.68b"],
        &[N],
        IND,
        &["T"],
    ),
    row(
        "GRAVESTORM",
        "Gravestorm",
        "702.69",
        &["702.69a", "702.69b"],
        &[],
        IND,
        &["T"],
    ),
    row(
        "HIDEAWAY",
        "Hideaway",
        "702.75",
        &["702.75a"],
        &[N],
        IND,
        &["T"],
    ),
    row(
        "LEVEL_UP",
        "Level Up",
        "702.87",
        &["702.87a"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "LIVING_WEAPON",
        "Living Weapon",
        "702.92",
        &["702.92a"],
        &[],
        IND,
        &["T"],
    ),
    row(
        "MIRACLE",
        "Miracle",
        "702.94",
        &["702.94a", "702.94b"],
        &[C],
        IND,
        &["S", "T"],
    ),
    row(
        "POISONOUS",
        "Poisonous",
        "702.70",
        &["702.70a", "702.70b"],
        &[N],
        IND,
        &["T"],
    ),
    row("PROWL", "Prowl", "702.76", &["702.76a"], &[C], IND, &["S"]),
    row(
        "REBOUND",
        "Rebound",
        "702.88",
        &["702.88a", "702.88b", "702.88c"],
        &[],
        Multiplicity::Redundant,
        &[],
    ),
    row(
        "REINFORCE",
        "Reinforce",
        "702.77",
        &["702.77a", "702.77b"],
        &[N, C],
        IND,
        &["A"],
    ),
    row(
        "RETRACE",
        "Retrace",
        "702.81",
        &["702.81a"],
        &[],
        IND,
        &["S"],
    ),
    row(
        "SCAVENGE",
        "Scavenge",
        "702.97",
        &["702.97a"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "SOULBOND",
        "Soulbond",
        "702.95",
        &["702.95a", "702.95b", "702.95c", "702.95d"],
        &[],
        IND,
        &["T"],
    ),
    row(
        "TRANSFIGURE",
        "Transfigure",
        "702.71",
        &["702.71a"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "UMBRA_ARMOR",
        "Umbra Armor",
        "702.89",
        &["702.89a"],
        &[],
        IND,
        &["R"],
    ),
    row(
        "UNEARTH",
        "Unearth",
        "702.84",
        &["702.84a"],
        &[C],
        IND,
        &["A"],
    ),
    row(
        "UNLEASH",
        "Unleash",
        "702.98",
        &["702.98a"],
        &[],
        IND,
        &["R"],
    ),
];

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The spec row of `id`.
fn spec(id: &str) -> &'static Spec {
    SPECS
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no spec for {id}"))
}

/// A registry with only the ext_b family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_b(&mut r).expect("register_ext_b");
    r
}

/// A sample cost: `{"cost":"PAY_MANA","mana":"{2}{W}"}`.
fn cost() -> Value {
    json!({"cost": "PAY_MANA", "mana": "{2}{W}"})
}

/// A sample quality: a creature subtype the CR defines.
fn quality() -> Value {
    json!({"pred": "HAS_SUBTYPE", "value": {"name": "Goblin"}})
}

/// Valid params for `id` (every required param; `n` = 3).
fn valid(id: &str) -> Value {
    let mut m = serde_json::Map::new();
    for (param, _, required) in spec(id).params {
        if !required {
            continue;
        }
        let v = match *param {
            "n" => json!(3),
            "cost" => cost(),
            _ => quality(),
        };
        m.insert((*param).to_owned(), v);
    }
    if m.is_empty() {
        Value::Null
    } else {
        Value::Object(m)
    }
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

/// The wire form of every generated ability.
fn wire(e: &Expansion) -> Value {
    serde_json::to_value(&e.abilities).expect("encode")
}

/// The member at JSON pointer `p` of `v`; panics when absent.
fn at<'a>(v: &'a Value, p: &str) -> &'a Value {
    v.pointer(p).unwrap_or_else(|| panic!("no {p} in {v}"))
}

/// The ability kind letters of an expansion, in order.
fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities
        .iter()
        .map(|a| match a {
            AbilityAST::Static(_) => "S",
            AbilityAST::Triggered(_) => "T",
            AbilityAST::Activated(_) => "A",
            AbilityAST::Replacement(_) => "R",
            AbilityAST::Spell(_) => "P",
            AbilityAST::Keyword(_) => "K",
        })
        .collect()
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
            AbilityAST::Spell(x) => x.base.ability_id.clone(),
            AbilityAST::Keyword(x) => x.base.ability_id.clone(),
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

/// Whether `e` is a BadParam for `param`.
fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: x, .. } if x == param)
}

/// The CR text cache (`cr-cache/rules.txt` at the workspace root), if present.
fn rules_text() -> Option<&'static str> {
    static TEXT: OnceLock<Option<String>> = OnceLock::new();
    TEXT.get_or_init(|| {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cr-cache/rules.txt");
        let text = std::fs::read_to_string(path).ok();
        // FINEPRINT_REQUIRE_CR_CACHE=1 (the `cr` workflow) makes a missing cache a failure.
        assert!(
            text.is_some() || std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
            "cr-cache/rules.txt is missing: run `cargo xtask cr fetch` (FINEPRINT_REQUIRE_CR_CACHE=1)"
        );
        text
    })
    .as_deref()
}

/// Whether the CR text has a rule line numbered `rule` (`"702.64. "` heading or `"702.64a "`
/// sub-rule).
fn rule_exists(text: &str, rule: &str) -> bool {
    let heading = format!("{rule}. ");
    let sub = format!("{rule} ");
    text.lines()
        .any(|l| l.starts_with(&heading) || l.starts_with(&sub))
}

/// Two instances of `keyword` with `params` on one card (ability ids `a0` and `a1`), expanded
/// together.
fn twice(keyword: &str, params: Value) -> Expansion {
    let first = kw(CARD, keyword, params.clone());
    let mut second = kw(CARD, keyword, params);
    second.base.ability_id = format!("{CARD}.a1");
    reg().expand_all(&[first, second]).expect("expand_all")
}

// ---------------------------------------------------------------------------------------------
// The per-macro checks (a), (b) kinds, (c) and (d)
// ---------------------------------------------------------------------------------------------

/// (a) and (b): registered with the spec's id, name, cr_ref, cr_rules (each in the CR text),
/// params and multiplicity; the vocab agrees; valid params expand to the required kinds with
/// `.a0.kN` ids, no facts, and every ability round-trips.
fn check_registration(id: &str) {
    let s = spec(id);
    let r = reg();
    let m = r.get(id).unwrap_or_else(|| panic!("{id} not registered"));
    assert_eq!(m.id, s.id);
    assert_eq!(m.name, s.name, "{id} name");
    assert_eq!(m.cr_ref, s.cr_ref, "{id} cr_ref");
    assert_eq!(m.cr_rules, s.cr_rules, "{id} cr_rules");
    assert_eq!(m.multiplicity, s.multiplicity, "{id} multiplicity");
    let params: Vec<Param> = m
        .params
        .iter()
        .map(|p| (p.name, p.kind, p.required))
        .collect();
    assert_eq!(params, s.params, "{id} params");
    // SRS 14.7: the vocab keyword ability with the same name and heading rule.
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    let k = vocab
        .keyword_ability(id)
        .unwrap_or_else(|| panic!("{id} is not a vocab keyword ability"));
    assert_eq!(k.name, m.name, "{id} vocab name");
    assert_eq!(k.rule_ref, m.cr_ref, "{id} vocab rule");
    // REQ-DOC-001: cr_ref and every cr_rules entry exist in the CR text.
    for rule in m.cr_rules {
        assert!(
            rule.starts_with(m.cr_ref),
            "{id}: {rule} under {}",
            m.cr_ref
        );
        assert_eq!(rule.len(), m.cr_ref.len() + 1, "{id}: {rule} is a sub-rule");
    }
    match rules_text() {
        None => eprintln!("cr-cache/rules.txt absent: skipping the CR text check for {id}"),
        Some(text) => {
            assert!(
                rule_exists(text, m.cr_ref),
                "{id}: {} not in the CR",
                m.cr_ref
            );
            for rule in m.cr_rules {
                assert!(rule_exists(text, rule), "{id}: {rule} not in the CR");
            }
        }
    }
    let e = ex(id, valid(id));
    assert!(!e.abilities.is_empty(), "{id}: some ability");
    let got = kinds(&e);
    for k in s.kinds {
        assert!(got.contains(k), "{id}: {k} in {got:?}");
    }
    let want_ids: Vec<String> = (0..e.abilities.len())
        .map(|i| format!("{CARD}.a0.k{i}"))
        .collect();
    assert_eq!(ids(&e), want_ids, "{id} ability ids");
    assert_eq!(e.facts, KeywordFacts::default(), "{id}: no facts");
    round_trip(&e);
}

/// Wrong-shaped or out-of-range values for a parameter of `kind`.
fn bad_values(kind: ParamKind) -> Vec<Value> {
    match kind {
        ParamKind::Count => vec![
            json!(0),
            json!(-1),
            json!("3"),
            json!(1.5),
            json!(1_u64 << 53),
            json!(u64::MAX),
            json!(null),
        ],
        ParamKind::Cost => vec![
            json!(7),
            json!("{2}"),
            json!({"cost": "NO_SUCH_COST"}),
            json!([cost()]),
            json!({}),
        ],
        _ => vec![
            json!(5),
            json!("IS_CREATURE"),
            json!({}),
            json!({"pred": "NO_SUCH_PRED"}),
            json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE", "count": {"LITERAL": 1}}),
            json!({"zones": ["BATTLEFIELD"], "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}}),
        ],
    }
}

/// (c): every required param missing is MissingParam; an undeclared param is UnknownParam; every
/// wrong-shaped or out-of-range value is BadParam for that param.
fn check_param_errors(id: &str) {
    let s = spec(id);
    let full = valid(id);
    for (name, _, required) in s.params {
        if !required {
            continue;
        }
        let mut p = full.clone();
        p.as_object_mut().expect("params").remove(*name);
        assert_eq!(
            err(id, p),
            KeywordError::MissingParam {
                keyword: id.to_owned(),
                param: (*name).to_owned(),
            },
            "{id} missing {name}"
        );
    }
    let mut extra = full.as_object().cloned().unwrap_or_default();
    extra.insert("zz_undeclared".to_owned(), json!(1));
    assert_eq!(
        err(id, Value::Object(extra)),
        KeywordError::UnknownParam {
            keyword: id.to_owned(),
            param: "zz_undeclared".to_owned(),
        },
        "{id} unknown param"
    );
    for (name, kind, _) in s.params {
        for bad in bad_values(*kind) {
            let mut p = full.as_object().cloned().unwrap_or_default();
            p.insert((*name).to_owned(), bad.clone());
            let e = err(id, Value::Object(p));
            assert!(is_bad(&e, name), "{id} {name}={bad}: {e:?}");
        }
    }
}

/// (d): two identical instances give two ability sets (Independent, in input order) or one
/// (Redundant).
fn check_multiplicity(id: &str) {
    let one = ex(id, valid(id));
    let n = one.abilities.len();
    let two = twice(id, valid(id));
    let first: Vec<String> = (0..n).map(|i| format!("{CARD}.a0.k{i}")).collect();
    match spec(id).multiplicity {
        Multiplicity::Independent => {
            let mut both = first;
            both.extend((0..n).map(|i| format!("{CARD}.a1.k{i}")));
            assert_eq!(ids(&two), both, "{id}: each instance adds");
        }
        Multiplicity::Redundant => {
            assert_eq!(ids(&two), first, "{id}: the second instance adds nothing");
        }
    }
}

/// Generates the three per-macro tests of one keyword.
macro_rules! per_macro {
    ($($id:literal => $reg:ident, $params:ident, $mult:ident;)*) => {
        $(
            /// REQ-DSL-014, REQ-DOC-001: the macro's registration matches the interface table
            /// and its CR rules exist in the CR text.
            #[test]
            fn $reg() {
                check_registration($id);
            }

            /// REQ-DSL-014; R12: MissingParam, UnknownParam and BadParam for this macro.
            #[test]
            fn $params() {
                check_param_errors($id);
            }

            /// REQ-DSL-014; CR 113.2c and the macro's own multiple-instances rule: two
            /// identical instances through expand_all.
            #[test]
            fn $mult() {
                check_multiplicity($id);
            }
        )*
    };
}

per_macro! {
    "ABSORB" => req_dsl_014_absorb_registration, req_dsl_014_absorb_param_errors,
        req_dsl_014_absorb_multiplicity;
    "AURA_SWAP" => req_dsl_014_aura_swap_registration, req_dsl_014_aura_swap_param_errors,
        req_dsl_014_aura_swap_multiplicity;
    "BATTLE_CRY" => req_dsl_014_battle_cry_registration, req_dsl_014_battle_cry_param_errors,
        req_dsl_014_battle_cry_multiplicity;
    "CHAMPION" => req_dsl_014_champion_registration, req_dsl_014_champion_param_errors,
        req_dsl_014_champion_multiplicity;
    "CIPHER" => req_dsl_014_cipher_registration, req_dsl_014_cipher_param_errors,
        req_dsl_014_cipher_multiplicity;
    "CONSPIRE" => req_dsl_014_conspire_registration, req_dsl_014_conspire_param_errors,
        req_dsl_014_conspire_multiplicity;
    "DEVOUR" => req_dsl_014_devour_registration, req_dsl_014_devour_param_errors,
        req_dsl_014_devour_multiplicity;
    "FORTIFY" => req_dsl_014_fortify_registration, req_dsl_014_fortify_param_errors,
        req_dsl_014_fortify_multiplicity;
    "FRENZY" => req_dsl_014_frenzy_registration, req_dsl_014_frenzy_param_errors,
        req_dsl_014_frenzy_multiplicity;
    "GRAVESTORM" => req_dsl_014_gravestorm_registration, req_dsl_014_gravestorm_param_errors,
        req_dsl_014_gravestorm_multiplicity;
    "HIDEAWAY" => req_dsl_014_hideaway_registration, req_dsl_014_hideaway_param_errors,
        req_dsl_014_hideaway_multiplicity;
    "LEVEL_UP" => req_dsl_014_level_up_registration, req_dsl_014_level_up_param_errors,
        req_dsl_014_level_up_multiplicity;
    "LIVING_WEAPON" => req_dsl_014_living_weapon_registration,
        req_dsl_014_living_weapon_param_errors, req_dsl_014_living_weapon_multiplicity;
    "MIRACLE" => req_dsl_014_miracle_registration, req_dsl_014_miracle_param_errors,
        req_dsl_014_miracle_multiplicity;
    "POISONOUS" => req_dsl_014_poisonous_registration, req_dsl_014_poisonous_param_errors,
        req_dsl_014_poisonous_multiplicity;
    "PROWL" => req_dsl_014_prowl_registration, req_dsl_014_prowl_param_errors,
        req_dsl_014_prowl_multiplicity;
    "REBOUND" => req_dsl_014_rebound_registration, req_dsl_014_rebound_param_errors,
        req_dsl_014_rebound_multiplicity;
    "REINFORCE" => req_dsl_014_reinforce_registration, req_dsl_014_reinforce_param_errors,
        req_dsl_014_reinforce_multiplicity;
    "RETRACE" => req_dsl_014_retrace_registration, req_dsl_014_retrace_param_errors,
        req_dsl_014_retrace_multiplicity;
    "SCAVENGE" => req_dsl_014_scavenge_registration, req_dsl_014_scavenge_param_errors,
        req_dsl_014_scavenge_multiplicity;
    "SOULBOND" => req_dsl_014_soulbond_registration, req_dsl_014_soulbond_param_errors,
        req_dsl_014_soulbond_multiplicity;
    "TRANSFIGURE" => req_dsl_014_transfigure_registration,
        req_dsl_014_transfigure_param_errors, req_dsl_014_transfigure_multiplicity;
    "UMBRA_ARMOR" => req_dsl_014_umbra_armor_registration,
        req_dsl_014_umbra_armor_param_errors, req_dsl_014_umbra_armor_multiplicity;
    "UNEARTH" => req_dsl_014_unearth_registration, req_dsl_014_unearth_param_errors,
        req_dsl_014_unearth_multiplicity;
    "UNLEASH" => req_dsl_014_unleash_registration, req_dsl_014_unleash_param_errors,
        req_dsl_014_unleash_multiplicity;
}

// ---------------------------------------------------------------------------------------------
// (e) The family surface
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014: EXT_B_IDS is exactly the ids register_ext_b registers and the interface table's
/// ids, ascending without duplicates; registering twice is DuplicateMacro.
#[test]
fn req_dsl_014_ext_b_ids_match_registration() {
    let r = reg();
    assert_eq!(r.ids(), EXT_B_IDS.to_vec());
    let table: Vec<&str> = SPECS.iter().map(|s| s.id).collect();
    assert_eq!(EXT_B_IDS.to_vec(), table);
    assert!(
        EXT_B_IDS.windows(2).all(|w| w[0] < w[1]),
        "ascending, distinct"
    );
    let distinct: BTreeSet<&str> = EXT_B_IDS.iter().copied().collect();
    assert_eq!(distinct.len(), 25);
    let mut again = reg();
    assert_eq!(
        register_ext_b(&mut again),
        Err(KeywordError::DuplicateMacro("ABSORB".to_owned()))
    );
    assert_eq!(again.ids(), EXT_B_IDS.to_vec(), "unchanged");
}

// ---------------------------------------------------------------------------------------------
// (b) One expansion-shape test per macro
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-014; CR 702.64a, 702.64b, 615.1: absorb N prevents N of each damage event dealt to
/// this creature, from any source.
#[test]
fn req_dsl_014_absorb_expansion_shape() {
    let w = wire(&ex("ABSORB", json!({"n": 4})));
    assert_eq!(at(&w, "/0/kind"), "REPLACEMENT");
    assert_eq!(at(&w, "/0/match/event"), "DAMAGE_DEALT");
    assert_eq!(
        at(&w, "/0/match/filters/recipient"),
        &json!({"pred": "SAME_AS", "ref": "SELF"})
    );
    assert_eq!(
        at(&w, "/0/match/affected/zones").as_array().map(Vec::len),
        Some(9)
    );
    assert_eq!(
        at(&w, "/0/replaceWith"),
        &json!([{"op": "PREVENT", "amount": {"LITERAL": 4}}])
    );
}

/// REQ-DSL-014; CR 702.65a, 702.65b: aura swap is an activated ability exchanging this
/// permanent with an Aura card in your hand, only if both halves can be completed.
#[test]
fn req_dsl_014_aura_swap_expansion_shape() {
    let w = wire(&ex("AURA_SWAP", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/kind"), "ACTIVATED");
    assert_eq!(at(&w, "/0/cost"), &json!([cost()]));
    assert!(w[0].get("timing").is_none(), "instant timing");
    let swap = at(&w, "/0/effect/0");
    assert_eq!(at(swap, "/op"), "IF");
    let s = swap.to_string();
    assert!(
        s.contains(r#""OWNED_BY""#) && s.contains(r#""Aura""#),
        "{s}"
    );
    assert_eq!(at(swap, "/then/0/op"), "MAY");
    assert_eq!(at(swap, "/then/0/body/0/toZone"), "BATTLEFIELD");
    assert_eq!(at(swap, "/then/0/body/0/objects/zones"), &json!(["HAND"]));
    assert_eq!(
        at(swap, "/then/0/body/1"),
        &json!({"op": "MOVE", "objects": {"ref": "SELF"}, "toZone": "HAND"})
    );
}

/// REQ-DSL-014; CR 702.91a: battle cry pumps each other attacking creature +1/+0 until end of
/// turn when this creature attacks.
#[test]
fn req_dsl_014_battle_cry_expansion_shape() {
    let w = wire(&ex("BATTLE_CRY", Value::Null));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "ATTACKS");
    assert_eq!(at(&w, "/0/trigger/event/subject"), &json!({"ref": "SELF"}));
    let fx = at(&w, "/0/effect/0");
    assert_eq!(at(fx, "/op"), "CREATE_CONTINUOUS_EFFECT");
    assert_eq!(at(fx, "/duration/kind"), "UNTIL_END_OF_TURN");
    assert_eq!(at(fx, "/effects/0/layer"), "7c");
    assert_eq!(at(fx, "/effects/0/modification/power"), 1);
    assert_eq!(at(fx, "/effects/0/modification/toughness"), 0);
    assert_eq!(
        at(fx, "/effects/0/affected/conditions"),
        &json!([{"pred": "IS_CREATURE"}, {"pred": "ATTACKING"},
            {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}}])
    );
}

/// REQ-DSL-014; CR 702.72a, 702.72b, 702.72c, 607: champion is two linked triggers: sacrifice
/// it unless you exile another [quality] you control; return the exiled card when it leaves.
#[test]
fn req_dsl_014_champion_expansion_shape() {
    let w = wire(&ex("CHAMPION", json!({"quality": quality()})));
    let link = json!([format!("{CARD}.a0.link")]);
    assert_eq!(at(&w, "/0/linkIds"), &link);
    assert_eq!(at(&w, "/1/linkIds"), &link);
    assert_eq!(at(&w, "/0/trigger/event/kind"), "ENTERS");
    let unless = at(&w, "/0/effect/0");
    assert_eq!(at(unless, "/op"), "UNLESS");
    assert_eq!(at(unless, "/cost/0/cost"), "EXILE_FROM_ZONE");
    assert_eq!(
        at(unless, "/cost/0/selector/conditions"),
        &json!([quality(), {"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}])
    );
    assert_eq!(at(unless, "/body/0/op"), "SACRIFICE");
    assert_eq!(at(unless, "/body/0/selector"), &json!({"ref": "SELF"}));
    assert_eq!(at(&w, "/1/trigger/event/kind"), "LEAVES_BATTLEFIELD");
    assert_eq!(
        at(&w, "/1/effect/0/objects"),
        &json!({"ref": "LINKED", "linkId": format!("{CARD}.a0.link")})
    );
    assert_eq!(at(&w, "/1/effect/0/toZone"), "BATTLEFIELD");
    // A reference quality is SAME_AS that reference.
    let r = wire(&ex("CHAMPION", json!({"quality": {"ref": "ENCHANTED"}})));
    assert_eq!(
        at(&r, "/0/effect/0/cost/0/selector/conditions/0"),
        &json!({"pred": "SAME_AS", "ref": "ENCHANTED"})
    );
}

/// REQ-DSL-014; CR 702.99a, 702.99b, 702.99c: cipher is a spell ability encoding the card on a
/// creature you control and a static ability (in exile) granting that creature the
/// combat-damage trigger that casts a copy for free.
#[test]
fn req_dsl_014_cipher_expansion_shape() {
    let w = wire(&ex("CIPHER", Value::Null));
    let link = format!("{CARD}.a0.link");
    assert_eq!(at(&w, "/0/kind"), "SPELL");
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["STACK"]));
    assert_eq!(at(&w, "/0/effect/0/op"), "IF");
    let body = at(&w, "/0/effect/0/then/0/body");
    assert_eq!(at(body, "/0/op"), "REMEMBER");
    assert_eq!(at(body, "/0/into"), "LINKED");
    assert_eq!(at(body, "/0/key"), &json!(link));
    assert_eq!(at(body, "/1/toZone"), "EXILE");
    assert_eq!(at(&w, "/1/kind"), "STATIC");
    assert_eq!(at(&w, "/1/functionsIn"), &json!(["EXILE"]));
    let grant = at(&w, "/1/effects/0");
    assert_eq!(at(grant, "/layer"), "6");
    assert_eq!(
        at(grant, "/affected"),
        &json!({"ref": "LINKED", "linkId": link})
    );
    assert_eq!(at(grant, "/modification/op"), "ADD_ABILITY");
    let t = at(grant, "/modification/ability");
    let granted: AbilityAST = serde_json::from_value(t.clone()).expect("granted ability decodes");
    assert!(matches!(granted, AbilityAST::Triggered(_)));
    assert_eq!(at(t, "/trigger/event/kind"), "DAMAGE_DEALT");
    assert_eq!(at(t, "/trigger/event/filters/combat"), true);
    assert_eq!(at(t, "/effect/0/body/0/params/withoutPaying"), true);
}

/// REQ-DSL-014; CR 702.78a, 702.78b, 603.4, 707.10c: conspire is an optional additional cost
/// (tap two untapped creatures you control sharing a color with it) and a cast trigger that
/// copies the spell if that cost was paid.
#[test]
fn req_dsl_014_conspire_expansion_shape() {
    let w = wire(&ex("CONSPIRE", Value::Null));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["STACK"]));
    let rule = at(&w, "/0/effects/0");
    assert_eq!(at(rule, "/kind"), "ADDITIONAL_COST_REQUIRE");
    assert_eq!(at(rule, "/optional"), true);
    assert_eq!(at(rule, "/cost/0/cost"), "TAP_OBJECTS");
    assert_eq!(at(rule, "/cost/0/count"), &json!({"LITERAL": 2}));
    let shares = at(rule, "/cost/0/selector/conditions/3/conditions");
    assert_eq!(shares.as_array().map(Vec::len), Some(5), "one per color");
    assert_eq!(at(&w, "/1/trigger/event/kind"), "CAST");
    assert_eq!(
        at(&w, "/1/interveningIf/lhs"),
        &json!({"MEMORY": format!("costPaid.conspire@{CARD}.a0.k0")})
    );
    assert_eq!(
        at(&w, "/1/effect"),
        &json!([{"op": "COPY_SPELL_OR_ABILITY", "objects": {"ref": "SELF"}, "newTargets": true}])
    );
}

/// REQ-DSL-014; CR 702.82a, 702.82b, 702.82c, 614.1c: devour N is an as-enters replacement
/// (sacrifice any number of creatures, or of [quality] permanents, N +1/+1 counters each).
#[test]
fn req_dsl_014_devour_expansion_shape() {
    let w = wire(&ex("DEVOUR", json!({"n": 2})));
    assert_eq!(
        at(&w, "/0/match"),
        &json!({"event": "ENTERS", "affected": {"ref": "SELF"}})
    );
    let choose = at(&w, "/0/replaceWith/0");
    assert_eq!(at(choose, "/op"), "CHOOSE");
    assert_eq!(at(choose, "/store"), "devour.devoured");
    assert_eq!(at(choose, "/choice/kind"), "OBJECTS");
    assert_eq!(at(choose, "/choice/min"), &json!({"LITERAL": 0}));
    let candidates = at(choose, "/choice/candidates/SELECTOR");
    assert_eq!(at(candidates, "/zones"), &json!(["BATTLEFIELD"]));
    assert_eq!(
        at(candidates, "/conditions"),
        &json!([{"pred": "IS_CREATURE"}, {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}])
    );
    assert_eq!(
        at(&w, "/0/replaceWith/1"),
        &json!({"op": "MODIFY_EVENT", "set": {"counterKind": "+1/+1", "counterCount": 2,
            "counterMultiplier": "devour.devoured", "sacrifice": "devour.devoured"}})
    );
    let q = wire(&ex("DEVOUR", json!({"n": 2, "quality": quality()})));
    assert_eq!(
        at(&q, "/0/replaceWith/0/choice/candidates/SELECTOR/conditions"),
        &json!([{"pred": "IS_PERMANENT"}, quality(),
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}])
    );
    let any = wire(&ex(
        "DEVOUR",
        json!({"n": 2, "quality": {"zones": ["BATTLEFIELD"]}}),
    ));
    assert_eq!(
        at(
            &any,
            "/0/replaceWith/0/choice/candidates/SELECTOR/conditions/1"
        ),
        &json!({"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}})
    );
}

/// REQ-DSL-014; CR 702.67a: fortify attaches this Fortification to target land you control,
/// as a sorcery.
#[test]
fn req_dsl_014_fortify_expansion_shape() {
    let w = wire(&ex("FORTIFY", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/kind"), "ACTIVATED");
    assert_eq!(at(&w, "/0/timing"), "SORCERY");
    assert_eq!(at(&w, "/0/cost"), &json!([cost()]));
    assert_eq!(
        at(&w, "/0/targets/0/selector/conditions"),
        &json!([{"pred": "IS_LAND"}, {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}])
    );
    assert_eq!(
        at(&w, "/0/effect"),
        &json!([{"op": "ATTACH", "objects": {"ref": "SELF"}, "to": {"ref": "TARGET", "slot": 0}}])
    );
}

/// REQ-DSL-014; CR 702.68a: frenzy N gives +N/+0 until end of turn when this creature attacks
/// and isn't blocked.
#[test]
fn req_dsl_014_frenzy_expansion_shape() {
    let w = wire(&ex("FRENZY", json!({"n": 5})));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "ATTACKER_UNBLOCKED");
    assert_eq!(at(&w, "/0/trigger/event/subject"), &json!({"ref": "SELF"}));
    let m = at(&w, "/0/effect/0/effects/0/modification");
    assert_eq!(m, &json!({"op": "MODIFY_PT", "power": 5, "toughness": 0}));
    assert_eq!(at(&w, "/0/effect/0/duration/kind"), "UNTIL_END_OF_TURN");
}

/// REQ-DSL-014; CR 702.69a, 707.10, 707.10c: gravestorm copies the spell once per counted
/// permanent, from the stack, through storm's copy builder.
#[test]
fn req_dsl_014_gravestorm_expansion_shape() {
    let w = wire(&ex("GRAVESTORM", Value::Null));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["STACK"]));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "CAST");
    assert_eq!(at(&w, "/0/trigger/event/subject"), &json!({"ref": "SELF"}));
    assert_eq!(
        at(&w, "/0/effect"),
        &json!([{"op": "REPEAT", "times": {"HISTORY": {"CREATURES_DIED_THIS_TURN": {}}},
            "body": [{"op": "COPY_SPELL_OR_ABILITY", "objects": {"ref": "SELF"},
                "newTargets": true}]}])
    );
}

/// REQ-DSL-014; CR 702.75a: hideaway N looks at the top N, exiles one face down (linked), and
/// puts the rest on the bottom.
#[test]
fn req_dsl_014_hideaway_expansion_shape() {
    let w = wire(&ex("HIDEAWAY", json!({"n": 4})));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "ENTERS");
    assert_eq!(at(&w, "/0/linkIds"), &json!([format!("{CARD}.a0.link")]));
    let ops: Vec<&str> = at(&w, "/0/effect")
        .as_array()
        .expect("effect")
        .iter()
        .map(|i| i["op"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(ops, ["REMEMBER", "LOOK_AT", "MOVE", "REMEMBER", "MOVE"]);
    assert_eq!(at(&w, "/0/effect/0/objects/count"), &json!({"LITERAL": 4}));
    assert_eq!(at(&w, "/0/effect/0/objects/ordering/by"), "ZONE_POSITION");
    assert_eq!(at(&w, "/0/effect/2/toZone"), "EXILE");
    assert_eq!(at(&w, "/0/effect/2/faceDown"), true);
    assert_eq!(at(&w, "/0/effect/3/into"), "LINKED");
    assert_eq!(at(&w, "/0/effect/4/position"), "BOTTOM");
}

/// REQ-DSL-014; CR 702.87a: level up puts a level counter on this permanent, as a sorcery.
#[test]
fn req_dsl_014_level_up_expansion_shape() {
    let w = wire(&ex("LEVEL_UP", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/timing"), "SORCERY");
    assert_eq!(
        at(&w, "/0/effect"),
        &json!([{"op": "PUT_COUNTERS", "objects": {"ref": "SELF"}, "kind": "level",
            "count": {"LITERAL": 1}}])
    );
}

/// REQ-DSL-014; CR 702.92a: living weapon creates a 0/0 black Augmented Germ token and attaches
/// this Equipment to it.
#[test]
fn req_dsl_014_living_weapon_expansion_shape() {
    let w = wire(&ex("LIVING_WEAPON", Value::Null));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "ENTERS");
    let token = at(&w, "/0/effect/0");
    assert_eq!(at(token, "/op"), "CREATE_TOKEN");
    assert_eq!(
        at(token, "/inline"),
        &json!({"cardTypes": ["Creature"], "colors": ["black"], "power": 0,
            "subtypes": ["Augmented", "Germ"], "toughness": 0})
    );
    assert_eq!(at(&w, "/0/effect/1/op"), "ATTACH");
    assert_eq!(
        at(&w, "/0/effect/1/to"),
        &json!({"ref": "REMEMBERED", "key": "livingWeapon.germ"})
    );
}

/// REQ-DSL-014; CR 702.94a, 702.94b: miracle is a static reveal permission linked to a draw
/// trigger that may cast the card for its miracle cost.
#[test]
fn req_dsl_014_miracle_expansion_shape() {
    let w = wire(&ex("MIRACLE", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/kind"), "STATIC");
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["HAND"]));
    assert_eq!(at(&w, "/0/effects/0/kind"), "DRAW_RULE");
    assert_eq!(at(&w, "/0/effects/0/firstDrawThisTurn"), true);
    assert_eq!(at(&w, "/0/linkIds"), at(&w, "/1/linkIds"));
    assert_eq!(at(&w, "/1/trigger/event/kind"), "DRAWN");
    assert_eq!(at(&w, "/1/trigger/event/filters/miracle"), true);
    assert_eq!(at(&w, "/1/effect/0/body/0/op"), "CAST_FROM");
    assert_eq!(at(&w, "/1/effect/0/body/0/altCost"), &json!([cost()]));
}

/// REQ-DSL-014; CR 702.70a, 104.3d: poisonous N gives the damaged player N poison counters on
/// combat damage to a player.
#[test]
fn req_dsl_014_poisonous_expansion_shape() {
    let w = wire(&ex("POISONOUS", json!({"n": 2})));
    assert_eq!(at(&w, "/0/trigger/event/kind"), "DAMAGE_DEALT");
    assert_eq!(
        at(&w, "/0/trigger/event/filters"),
        &json!({"combat": true, "recipient": {"pred": "IS_PLAYER"}})
    );
    assert_eq!(
        at(&w, "/0/effect"),
        &json!([{"op": "PUT_COUNTERS", "objects": {"ref": "THAT_PLAYER"}, "kind": "poison",
            "count": {"LITERAL": 2}}])
    );
}

/// REQ-DSL-014; CR 702.76a: prowl grants an alternative cost on the stack, gated by the prowl
/// condition.
#[test]
fn req_dsl_014_prowl_expansion_shape() {
    let w = wire(&ex("PROWL", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["STACK"]));
    assert_eq!(
        at(&w, "/0/condition/lhs"),
        &json!({"MEMORY": "prowl.dealtCombatDamage"})
    );
    assert_eq!(at(&w, "/0/effects/0/kind"), "ALT_COST_GRANT");
    assert_eq!(at(&w, "/0/effects/0/cost"), &json!([cost()]));
    assert_eq!(at(&w, "/0/effects/0/keyword"), "PROWL");
}

/// REQ-DSL-014; CR 702.88a, 702.88b: rebound exiles the resolving spell cast from hand and
/// creates a one-shot upkeep trigger that may cast it without paying its mana cost.
#[test]
fn req_dsl_014_rebound_expansion_shape() {
    let w = wire(&ex("REBOUND", Value::Null));
    assert_eq!(at(&w, "/0/kind"), "REPLACEMENT");
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["STACK"]));
    assert_eq!(
        at(&w, "/0/match/filters"),
        &json!({"castFrom": "HAND", "from": "STACK", "resolving": true, "to": "GRAVEYARD"})
    );
    let instead = at(&w, "/0/replaceWith/0/instructions");
    assert_eq!(at(instead, "/0/toZone"), "EXILE");
    assert_eq!(at(instead, "/1/op"), "CREATE_DELAYED_TRIGGER");
    assert_eq!(at(instead, "/1/trigger/step"), "UPKEEP");
    assert_eq!(
        at(instead, "/1/trigger/whose"),
        &json!({"ref": "CONTROLLER"})
    );
    assert_eq!(at(instead, "/1/oneShot"), true);
    assert_eq!(at(instead, "/1/effect/0/body/0/withoutPaying"), true);
}

/// REQ-DSL-014; CR 702.77a, 702.77b: reinforce N is activated from hand, discarding this card,
/// putting N +1/+1 counters on target creature.
#[test]
fn req_dsl_014_reinforce_expansion_shape() {
    let w = wire(&ex("REINFORCE", json!({"n": 2, "cost": cost()})));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["HAND"]));
    assert_eq!(
        at(&w, "/0/cost"),
        &json!([cost(), {"cost": "DISCARD", "selector": {"ref": "SELF"}, "count": {"LITERAL": 1}}])
    );
    assert!(w[0].get("timing").is_none(), "instant timing");
    assert_eq!(at(&w, "/0/targets/0/selector/pred"), "IS_CREATURE");
    assert_eq!(
        at(&w, "/0/effect/0"),
        &json!({"op": "PUT_COUNTERS", "objects": {"ref": "TARGET", "slot": 0}, "kind": "+1/+1",
            "count": {"LITERAL": 2}})
    );
}

/// REQ-DSL-014; CR 702.81a: retrace lets you cast this card from your graveyard by discarding a
/// land card as an additional cost.
#[test]
fn req_dsl_014_retrace_expansion_shape() {
    let w = wire(&ex("RETRACE", Value::Null));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["GRAVEYARD"]));
    assert_eq!(at(&w, "/0/effects/0/kind"), "CAST_PERMISSION");
    assert_eq!(at(&w, "/0/effects/0/from"), &json!(["GRAVEYARD"]));
    assert_eq!(at(&w, "/0/effects/1/kind"), "ADDITIONAL_COST_REQUIRE");
    assert_eq!(at(&w, "/0/effects/1/optional"), false);
    assert_eq!(
        at(&w, "/0/effects/1/cost"),
        &json!([{"cost": "DISCARD", "selector": {"zones": ["HAND"], "pred": "IS_LAND"},
            "count": {"LITERAL": 1}}])
    );
}

/// REQ-DSL-014; CR 702.97a: scavenge exiles this card from the graveyard as a cost and puts
/// +1/+1 counters equal to its power on target creature, as a sorcery.
#[test]
fn req_dsl_014_scavenge_expansion_shape() {
    let w = wire(&ex("SCAVENGE", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["GRAVEYARD"]));
    assert_eq!(at(&w, "/0/timing"), "SORCERY");
    assert_eq!(at(&w, "/0/cost/1/cost"), "EXILE_FROM_ZONE");
    assert_eq!(at(&w, "/0/cost/1/zone"), "GRAVEYARD");
    assert_eq!(at(&w, "/0/cost/1/selector"), &json!({"ref": "SELF"}));
    assert_eq!(
        at(&w, "/0/effect/0/count"),
        &json!({"ATTR": {"ref": "SOURCE_LKI", "attr": "POWER"}})
    );
}

/// REQ-DSL-014; CR 702.95a, 702.95b, 702.95c, 702.95d, 603.4: soulbond is two optional
/// triggers with intervening ifs (both unpaired creatures you control) that pair.
#[test]
fn req_dsl_014_soulbond_expansion_shape() {
    let w = wire(&ex("SOULBOND", Value::Null));
    assert_eq!(at(&w, "/0/trigger/event/subject"), &json!({"ref": "SELF"}));
    assert_eq!(at(&w, "/0/optional"), true);
    assert_eq!(at(&w, "/1/optional"), true);
    assert_eq!(at(&w, "/0/effect/0/op"), "SET_DESIGNATION");
    assert_eq!(at(&w, "/0/effect/0/kind"), "PAIRED");
    assert_eq!(at(&w, "/0/effect/0/to/count"), &json!({"LITERAL": 1}));
    assert_eq!(
        at(&w, "/1/trigger/event/bind"),
        &json!({"object": "$soulbondOther"})
    );
    assert_eq!(
        at(&w, "/1/effect/0/to"),
        &json!({"ref": "BOUND", "var": "$soulbondOther"})
    );
    for k in ["/0/interveningIf/conditions", "/1/interveningIf/conditions"] {
        assert_eq!(at(&w, k).as_array().map(Vec::len), Some(2), "{k}");
        assert!(at(&w, k).to_string().contains("HAS_DESIGNATION"), "{k}");
    }
}

/// REQ-DSL-014; CR 702.71a: transfigure sacrifices this permanent as a cost and searches for a
/// creature card with the same mana value, then shuffles, as a sorcery.
#[test]
fn req_dsl_014_transfigure_expansion_shape() {
    let w = wire(&ex("TRANSFIGURE", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/timing"), "SORCERY");
    assert_eq!(
        at(&w, "/0/cost/1"),
        &json!({"cost": "SACRIFICE", "selector": {"ref": "SELF"}, "count": {"LITERAL": 1}})
    );
    assert_eq!(at(&w, "/0/effect/0/op"), "SEARCH_LIBRARY");
    assert_eq!(at(&w, "/0/effect/0/toZone"), "BATTLEFIELD");
    assert_eq!(
        at(&w, "/0/effect/0/selector/conditions/1/value"),
        &json!({"ATTR": {"ref": "SOURCE_LKI", "attr": "MANA_VALUE"}})
    );
    assert_eq!(at(&w, "/0/effect/1/op"), "SHUFFLE");
}

/// REQ-DSL-014; CR 702.89a: umbra armor replaces the enchanted permanent's destruction with
/// removing its damage and destroying this Aura.
#[test]
fn req_dsl_014_umbra_armor_expansion_shape() {
    let w = wire(&ex("UMBRA_ARMOR", Value::Null));
    assert_eq!(
        at(&w, "/0/match"),
        &json!({"event": "DESTROYED", "affected": {"ref": "ENCHANTED"}})
    );
    let instead = at(&w, "/0/replaceWith/0/instructions");
    assert_eq!(at(instead, "/0/op"), "NATIVE_EFFECT");
    assert_eq!(at(instead, "/0/id"), "native.damage.remove_all");
    assert_eq!(
        at(instead, "/0/params/objects"),
        &json!({"ref": "ENCHANTED"})
    );
    assert_eq!(
        at(instead, "/1"),
        &json!({"op": "DESTROY", "objects": {"ref": "SELF"}})
    );
}

/// REQ-DSL-014; CR 702.84a, 603.7, 613.1f: unearth returns this card from the graveyard with
/// haste, exiles it at the next end step, and exiles it instead if it would leave.
#[test]
fn req_dsl_014_unearth_expansion_shape() {
    let w = wire(&ex("UNEARTH", json!({"cost": cost()})));
    assert_eq!(at(&w, "/0/functionsIn"), &json!(["GRAVEYARD"]));
    assert_eq!(at(&w, "/0/timing"), "SORCERY");
    let fx = at(&w, "/0/effect");
    assert_eq!(at(fx, "/0/toZone"), "BATTLEFIELD");
    assert_eq!(
        at(fx, "/2/effects/0/modification"),
        &json!({"op": "ADD_KEYWORD", "keyword": "HASTE"})
    );
    assert_eq!(at(fx, "/3/op"), "CREATE_DELAYED_TRIGGER");
    assert_eq!(at(fx, "/3/trigger/step"), "END");
    assert_eq!(at(fx, "/3/effect/0/toZone"), "EXILE");
    assert_eq!(at(&w, "/1/kind"), "REPLACEMENT");
    assert_eq!(at(&w, "/1/match/filters"), &json!({"from": "BATTLEFIELD"}));
    assert_eq!(at(&w, "/1/replaceWith/0/set"), &json!({"to": "EXILE"}));
    assert_eq!(
        at(&w, "/1/condition/lhs"),
        &json!({"MEMORY": "unearth.returned"})
    );
}

/// REQ-DSL-014; CR 702.98a, 614.1c, 509.1b: unleash may have it enter with a +1/+1 counter, and
/// it can't block while it has one.
#[test]
fn req_dsl_014_unleash_expansion_shape() {
    let w = wire(&ex("UNLEASH", Value::Null));
    assert_eq!(at(&w, "/0/optional"), true);
    assert_eq!(
        at(&w, "/0/replaceWith"),
        &json!([{"op": "MODIFY_EVENT", "set": {"counterCount": 1, "counterKind": "+1/+1"}}])
    );
    assert_eq!(at(&w, "/1/effects/0/kind"), "BLOCK_RESTRICTION");
    assert_eq!(at(&w, "/1/effects/0/blockers"), &json!({"ref": "SELF"}));
    assert_eq!(
        at(&w, "/1/condition/lhs"),
        &json!({"ATTR": {"ref": "SELF", "attr": {"COUNTERS": "+1/+1"}}})
    );
}

/// REQ-DSL-014; CR 702.98a: an instance's own condition is kept alongside a macro's (both must
/// hold).
#[test]
fn req_dsl_014_unleash_keeps_instance_condition() {
    let mut k = kw(CARD, "UNLEASH", Value::Null);
    k.base.condition = Some(PredicateAST::IsCreature);
    let w = wire(&reg().expand(&k).expect("expand"));
    assert_eq!(at(&w, "/1/condition/op"), "AND");
    assert_eq!(
        at(&w, "/1/condition/conditions/0"),
        &json!({"pred": "IS_CREATURE"})
    );
}

/// REQ-DSL-014; R12; CR 702.64a, 702.68a, 702.70a, 702.75a: n at the bounds: 1 and 2^53 - 1
/// accepted, 0 and 2^53 refused.
#[test]
fn req_dsl_014_count_macros_n_bounds() {
    let max = (1_u64 << 53) - 1;
    for id in [
        "ABSORB",
        "FRENZY",
        "POISONOUS",
        "HIDEAWAY",
        "DEVOUR",
        "REINFORCE",
    ] {
        let mut p = valid(id);
        p["n"] = json!(1);
        ex(id, p.clone());
        p["n"] = json!(max);
        let e = ex(id, p.clone());
        round_trip(&e);
        assert!(wire(&e).to_string().contains(&max.to_string()), "{id}");
        p["n"] = json!(0);
        assert!(is_bad(&err(id, p.clone()), "n"), "{id}");
        p["n"] = json!(max + 1);
        assert!(is_bad(&err(id, p), "n"), "{id}");
    }
}

// ---------------------------------------------------------------------------------------------
// (f) Property tests
// ---------------------------------------------------------------------------------------------

/// A pseudo-random index below `n`.
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(rng.next_u64() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
}

/// Valid params for `id`, varied by `rng`.
fn varied(rng: &mut SplitMix64, id: &str) -> Value {
    let costs = [
        cost(),
        json!({"cost": "PAY_MANA", "mana": "{X}{R}"}),
        json!({"cost": "TAP_SOURCE"}),
        json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 2}}),
    ];
    let qualities = [
        quality(),
        json!({"pred": "IS_CREATURE"}),
        json!({"zones": ["BATTLEFIELD"], "pred": "IS_LAND"}),
        json!({"ref": "SELF"}),
    ];
    let mut m = serde_json::Map::new();
    for (param, _, required) in spec(id).params {
        if !required && rng.next_u64().is_multiple_of(2) {
            continue;
        }
        let v = match *param {
            "n" => json!(1 + rng.next_u64() % 9),
            "cost" => costs[idx(rng, costs.len())].clone(),
            "timesDevoured" => json!(true),
            _ => qualities[idx(rng, qualities.len())].clone(),
        };
        m.insert((*param).to_owned(), v);
    }
    if m.is_empty() {
        Value::Null
    } else {
        Value::Object(m)
    }
}

/// REQ-DSL-014; REQ-NFR-001; CR 113.2c, 702.88c: random sequences of valid instances expand
/// deterministically; every Independent instance adds its abilities and a Redundant instance
/// equal to an earlier one adds none; every ability round-trips.
#[test]
fn req_dsl_014_ext_b_property_expand_all_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_0702);
    for _ in 0..300 {
        let len = idx(&mut rng, 6);
        let mut ks: Vec<KeywordInstanceAST> = Vec::new();
        for i in 0..len {
            let id = EXT_B_IDS[idx(&mut rng, EXT_B_IDS.len())];
            let mut k = kw(CARD, id, varied(&mut rng, id));
            k.base.ability_id = format!("{CARD}.a{i}");
            ks.push(k);
        }
        let all = r.expand_all(&ks).expect("expand_all");
        assert_eq!(r.expand_all(&ks).expect("again"), all, "deterministic");
        let mut expected = 0;
        let mut seen: Vec<(&str, Option<&BTreeMap<String, Value>>)> = Vec::new();
        for k in &ks {
            let key = (k.keyword.as_str(), k.params.as_ref());
            if spec(&k.keyword).multiplicity == Multiplicity::Redundant {
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
            }
            expected += r.expand(k).expect("expand").abilities.len();
        }
        assert_eq!(all.abilities.len(), expected);
        round_trip(&all);
    }
}

/// A random hostile JSON value of bounded depth.
fn hostile(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 { idx(rng, 6) } else { idx(rng, 8) };
    match pick {
        0 => Value::Null,
        1 => json!(rng.next_u64().is_multiple_of(2)),
        2 => json!(rng.next_u64()),
        3 => json!(-i64::try_from(rng.next_u64() >> 2).unwrap_or(0)),
        4 => serde_json::from_str(&format!("{}.5", rng.next_u64() >> 40)).unwrap_or(Value::Null),
        5 => {
            let words = [
                "n",
                "cost",
                "quality",
                "PAY_MANA",
                "{2}",
                "SELF",
                "IS_CREATURE",
                "",
            ];
            json!(words[idx(rng, words.len())])
        }
        6 => Value::Array((0..idx(rng, 4)).map(|_| hostile(rng, depth - 1)).collect()),
        _ => {
            let keys = [
                "n",
                "cost",
                "quality",
                "mana",
                "pred",
                "ref",
                "zones",
                "op",
                "conditions",
                "count",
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

/// REQ-DSL-014; R12: seeded random hostile params (wrong types, huge numbers, nested values)
/// for every macro never panic, expand the same way twice, and every accepted expansion
/// round-trips; a 300-deep quality is a BadParam, not a stack overflow.
#[test]
fn req_dsl_014_ext_b_property_hostile_params_never_panic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x7600_0702);
    for i in 0..4000 {
        let id = EXT_B_IDS[i % EXT_B_IDS.len()];
        let k = kw(CARD, id, hostile(&mut rng, 4));
        let first = r.expand(&k);
        assert_eq!(r.expand(&k), first, "{id}: deterministic");
        if let Ok(e) = first {
            round_trip(&e);
        }
    }
    let mut deep = json!({"pred": "IS_CREATURE"});
    for _ in 0..300 {
        deep = json!({"op": "NOT", "condition": deep});
    }
    let champion = r.expand(&kw(CARD, "CHAMPION", json!({"quality": deep.clone()})));
    assert!(
        matches!(champion, Err(ref x) if is_bad(x, "quality")),
        "{champion:?}"
    );
    let devour = r.expand(&kw(CARD, "DEVOUR", json!({"n": 1, "quality": deep})));
    assert!(
        matches!(devour, Err(ref x) if is_bad(x, "quality")),
        "{devour:?}"
    );
}
