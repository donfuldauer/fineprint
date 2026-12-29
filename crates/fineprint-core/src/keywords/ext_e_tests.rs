// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Tests for keyword family ext_e (REQ-DSL-014; REQ-DOC-001 for the CR citations): the macros of
//! CR 702.177 to 702.196. Registration and metadata against the CR text and the rules
//! vocabulary, the expansion shape of every macro, parameter errors, multiplicity through
//! `expand_all`, and seeded property tests (deterministic, no wall clock) over valid and hostile
//! params. Synthetic data only (R5: no card data).

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityAST, KeywordInstanceAST};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    EXT_E_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind,
    register_ext_e,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// The synthetic card every instance is on.
const CARD: &str = "test.ext_e_2_2";

/// A registry with only this family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_e(&mut r).expect("register_ext_e");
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

/// Whether `e` is BadParam on `param`.
fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: p, .. } if p == param)
}

/// The wire form of every generated ability.
fn wire(e: &Expansion) -> Vec<Value> {
    e.abilities
        .iter()
        .map(|a| serde_json::to_value(a).expect("encode"))
        .collect()
}

/// The `kind` of every generated ability.
fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// The ability ids of the generated abilities.
fn ids(e: &Expansion) -> Vec<String> {
    e.abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect()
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

/// A `PAY_MANA` cost object.
fn mana(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// A one-instruction effect: the controller draws one card.
fn draw_one() -> Value {
    json!([{"op": "DRAW", "player": {"ref": "CONTROLLER"}, "count": {"LITERAL": 1}}])
}

/// A synthetic granted ability: a keyword instance.
fn granted() -> Value {
    json!({"kind": "KEYWORD", "abilityId": "test.granted.a0", "keyword": "FLYING"})
}

/// A synthetic granted ability that states the zones it functions in.
fn granted_in_graveyard() -> Value {
    json!({
        "kind": "STATIC",
        "abilityId": "test.granted.a1",
        "functionsIn": ["GRAVEYARD"],
        "effects": [{"type": "RULE", "kind": "HASTE_AS_THOUGH"}],
    })
}

/// Valid params for `id`, varied by `k`.
fn valid(id: &str, k: u64) -> Value {
    match id {
        "EXHAUST" => json!({"cost": mana(&format!("{{{k}}}")), "effect": draw_one()}),
        "MAX_SPEED" | "INFINITY" => {
            if k.is_multiple_of(2) {
                json!({"ability": granted()})
            } else {
                json!({"ability": granted_in_graveyard()})
            }
        }
        "MOBILIZE" | "FIREBENDING" | "TEAMWORK" => json!({"n": 1 + k % 9}),
        "MAYHEM" => {
            if k.is_multiple_of(2) {
                Value::Null
            } else {
                json!({"cost": mana("{R}")})
            }
        }
        "WEB_SLINGING" | "SNEAK" | "POWER_UP" | "BEAM_ME_UP" => {
            json!({"cost": mana(&format!("{{{k}}}"))})
        }
        _ => Value::Null,
    }
}

/// The `abilityId` `.a0.k<n>` of this card.
fn kid(n: usize) -> String {
    format!("{CARD}.a0.k{n}")
}

// =============================================================================================
// Registration and metadata
// =============================================================================================

/// One expected macro row: id, CR heading name, heading rule, sub-rules, params (name, kind,
/// required).
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, ParamKind, bool)],
);

/// The interface table of the family (CR 702.177 to 702.196).
const TABLE: &[Row] = &[
    (
        "BEAM_ME_UP",
        "Beam me up",
        "702.196",
        &["702.196a", "702.196b"],
        &[("cost", ParamKind::Cost, true)],
    ),
    (
        "EXHAUST",
        "Exhaust",
        "702.177",
        &["702.177a"],
        &[
            ("cost", ParamKind::Cost, true),
            ("effect", ParamKind::Instructions, true),
        ],
    ),
    (
        "FIREBENDING",
        "Firebending",
        "702.189",
        &["702.189a", "702.189b"],
        &[("n", ParamKind::Count, true)],
    ),
    (
        "INFINITY",
        "∞ (Infinity)",
        "702.186",
        &["702.186a", "702.186b"],
        &[("ability", ParamKind::Instructions, true)],
    ),
    ("JOB_SELECT", "Job Select", "702.182", &["702.182a"], &[]),
    (
        "MAX_SPEED",
        "Max Speed",
        "702.178",
        &["702.178a", "702.178b"],
        &[("ability", ParamKind::Instructions, true)],
    ),
    (
        "MAYHEM",
        "Mayhem",
        "702.187",
        &["702.187a", "702.187b", "702.187c"],
        &[("cost", ParamKind::Cost, false)],
    ),
    (
        "MOBILIZE",
        "Mobilize",
        "702.181",
        &["702.181a"],
        &[("n", ParamKind::Count, true)],
    ),
    ("PARADIGM", "Paradigm", "702.192", &["702.192a"], &[]),
    (
        "POWER_UP",
        "Power-up",
        "702.193",
        &["702.193a", "702.193b"],
        &[
            ("cost", ParamKind::Cost, true),
            ("effect", ParamKind::Instructions, false),
            ("ability", ParamKind::Instructions, false),
        ],
    ),
    (
        "SNEAK",
        "Sneak",
        "702.190",
        &["702.190a", "702.190b"],
        &[("cost", ParamKind::Cost, true)],
    ),
    (
        "START_YOUR_ENGINES",
        "Start Your Engines!",
        "702.179",
        &["702.179a", "702.179b"],
        &[],
    ),
    (
        "STATION",
        "Station",
        "702.184",
        &["702.184a", "702.184c"],
        &[],
    ),
    (
        "STORIED",
        "Storied",
        "702.195",
        &["702.195a", "702.195b", "702.195c"],
        &[],
    ),
    (
        "TEAMWORK",
        "Teamwork",
        "702.194",
        &["702.194a", "702.194b"],
        &[("n", ParamKind::Count, true)],
    ),
    ("TIERED", "Tiered", "702.183", &["702.183a"], &[]),
    (
        "WEB_SLINGING",
        "Web-slinging",
        "702.188",
        &["702.188a"],
        &[("cost", ParamKind::Cost, true)],
    ),
];

/// REQ-DSL-014; CR 702.177 to 702.196 (each heading in TABLE): every macro is registered with
/// its id, CR heading name, heading rule, sub-rules, params and multiplicity (Independent: no
/// rule of the range makes instances redundant, CR 113.2c).
#[test]
fn req_dsl_014_ext_e_metadata() {
    let r = reg();
    assert_eq!(r.ids().len(), TABLE.len());
    for (id, name, cr_ref, cr_rules, params) in TABLE {
        let m = r
            .get(id)
            .unwrap_or_else(|| panic!("{id} is not registered"));
        assert_eq!(m.id, *id);
        assert_eq!(m.name, *name, "{id}");
        assert_eq!(m.cr_ref, *cr_ref, "{id}");
        assert_eq!(m.cr_rules, *cr_rules, "{id}");
        let got: Vec<(&str, ParamKind, bool)> = m
            .params
            .iter()
            .map(|p| (p.name, p.kind, p.required))
            .collect();
        assert_eq!(got, params.to_vec(), "{id} params");
        assert_eq!(m.multiplicity, Multiplicity::Independent, "{id}");
    }
}

/// REQ-DSL-014, REQ-DOC-001: every cr_ref is a heading ("702.N. Name") and every cr_rules entry
/// a rule ("702.Nx ...") of the CR text in cr-cache/rules.txt; the heading text is the macro's
/// name.
#[test]
fn req_dsl_014_ext_e_rules_exist_in_cr_text() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cr-cache/rules.txt");
    let Ok(text) = std::fs::read_to_string(&path) else {
        // FINEPRINT_REQUIRE_CR_CACHE=1 (the `cr` workflow) makes a missing cache a failure.
        assert!(
            std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
            "cr-cache/rules.txt is missing: run `cargo xtask cr fetch` (FINEPRINT_REQUIRE_CR_CACHE=1)"
        );
        eprintln!(
            "SKIPPED: {} is absent (run `cargo xtask cr fetch`)",
            path.display()
        );
        return;
    };
    let r = reg();
    for m in r.iter() {
        let heading = format!("{}. {}", m.cr_ref, m.name);
        assert!(
            text.lines().any(|l| l.trim_end() == heading),
            "{}: heading {heading:?} is not in the CR text",
            m.id
        );
        for rule in m.cr_rules {
            let prefix = format!("{rule} ");
            assert!(
                text.lines().any(|l| l.starts_with(&prefix)),
                "{}: {rule} is not in the CR text",
                m.id
            );
        }
    }
}

/// REQ-DSL-014; SRS 14.7: every macro of the family is a RulesVocabulary keyword ability with the
/// same name and heading rule, and its cr_rules are sub-rules of that heading.
#[test]
fn req_dsl_014_ext_e_matches_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    for m in reg().iter() {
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

/// REQ-DSL-014: EXT_E_IDS equals the registered ids, ascending without duplicates; registering
/// twice is DuplicateMacro and leaves the registry unchanged.
#[test]
fn req_dsl_014_ext_e_registration() {
    let mut r = reg();
    assert_eq!(r.ids(), EXT_E_IDS.to_vec());
    assert!(
        EXT_E_IDS.windows(2).all(|w| w[0] < w[1]),
        "ascending, unique"
    );
    assert_eq!(
        register_ext_e(&mut r),
        Err(KeywordError::DuplicateMacro("BEAM_ME_UP".to_owned()))
    );
    assert_eq!(r.ids(), EXT_E_IDS.to_vec());
    let full = KeywordRegistry::with_all();
    for id in EXT_E_IDS {
        assert!(full.get(id).is_some(), "{id} in with_all");
    }
}

// =============================================================================================
// Expansion shapes
// =============================================================================================

/// REQ-DSL-014; CR 702.177a: "[Cost]: [Effect]. Activate only once." is one ACTIVATED ability
/// with the cost, the effect and the limit perGame 1.
#[test]
fn req_dsl_014_exhaust_shape() {
    let e = ex("EXHAUST", valid("EXHAUST", 2));
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = &wire(&e)[0];
    assert_eq!(w["abilityId"], json!(kid(0)));
    assert_eq!(w["cost"], json!([mana("{2}")]));
    assert_eq!(w["effect"], draw_one());
    assert_eq!(w["limits"], json!([{"perGame": 1}]));
    assert!(w.get("timing").is_none(), "any time: instant timing");
    assert_eq!(e.facts, KeywordFacts::default());
}

/// REQ-DSL-014; CR 702.178a, 702.178b, 702.179e: a STATIC ability gated by the controller having
/// max speed grants the ability on SELF in layer 6; the granted ability's zones become the
/// ability's zones.
#[test]
fn req_dsl_014_max_speed_shape() {
    let e = ex("MAX_SPEED", json!({"ability": granted()}));
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    assert_eq!(
        w["condition"],
        json!({"pred": "PLAYER_HAS_MAX_SPEED", "player": {"ref": "CONTROLLER"}})
    );
    let effect = &w["effects"][0];
    assert_eq!(effect["type"], "CHAR");
    assert_eq!(effect["layer"], "6");
    assert_eq!(effect["affected"], json!({"ref": "SELF"}));
    assert_eq!(effect["modification"]["op"], "ADD_ABILITY");
    assert_eq!(effect["modification"]["ability"], granted());
    assert!(w.get("functionsIn").is_none());
    // CR 702.178b.
    let z = ex("MAX_SPEED", json!({"ability": granted_in_graveyard()}));
    let wz = &wire(&z)[0];
    assert_eq!(wz["functionsIn"], json!(["GRAVEYARD"]));
    assert_eq!(
        wz["effects"][0]["modification"]["ability"],
        granted_in_graveyard()
    );
}

/// REQ-DSL-014; CR 702.179a, 702.179b: a STATIC SBA_RULE setting the controller's speed to 1
/// when they have none.
#[test]
fn req_dsl_014_start_your_engines_shape() {
    let e = ex("START_YOUR_ENGINES", Value::Null);
    assert_eq!(kinds(&e), ["STATIC"]);
    let r = &wire(&e)[0]["effects"][0];
    assert_eq!(r["type"], "RULE");
    assert_eq!(r["kind"], "SBA_RULE");
    assert_eq!(r["keyword"], "START_YOUR_ENGINES");
    assert_eq!(r["player"], json!({"ref": "CONTROLLER"}));
    assert_eq!(r["ifNoSpeed"], json!(true));
    assert_eq!(r["setSpeed"], json!(1));
}

/// REQ-DSL-014; CR 702.181a: "Whenever this creature attacks, create N 1/1 red Warrior creature
/// tokens ... tapped and attacking. Sacrifice them at the beginning of the next end step."
#[test]
fn req_dsl_014_mobilize_shape() {
    let e = ex("MOBILIZE", json!({"n": 3}));
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = &wire(&e)[0];
    assert_eq!(
        w["trigger"],
        json!({"mode": "EVENT", "event": {"kind": "ATTACKS", "subject": {"ref": "SELF"}}})
    );
    let create = &w["effect"][0];
    assert_eq!(create["op"], "CREATE_TOKEN");
    assert_eq!(create["count"], json!({"LITERAL": 3}));
    assert_eq!(create["inline"]["colors"], json!(["red"]));
    assert_eq!(create["inline"]["subtypes"], json!(["Warrior"]));
    assert_eq!(create["inline"]["power"], json!(1));
    assert_eq!(create["inline"]["toughness"], json!(1));
    assert_eq!(create["modifiers"]["tapped"], json!(true));
    assert_eq!(create["modifiers"]["attacking"], json!(true));
    let delayed = &w["effect"][1];
    assert_eq!(delayed["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(delayed["oneShot"], json!(true));
    assert_eq!(delayed["trigger"]["step"], "END");
    assert_eq!(delayed["effect"][0]["op"], "SACRIFICE");
    let seven = ex("MOBILIZE", json!({"n": 7}));
    assert_eq!(wire(&seven)[0]["effect"][0]["count"], json!({"LITERAL": 7}));
}

/// REQ-DSL-014; CR 702.182a: "When this Equipment enters, create a 1/1 colorless Hero creature
/// token, then attach this Equipment to it."
#[test]
fn req_dsl_014_job_select_shape() {
    let e = ex("JOB_SELECT", Value::Null);
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = &wire(&e)[0];
    assert_eq!(w["trigger"]["event"]["kind"], "ENTERS");
    assert_eq!(w["trigger"]["event"]["subject"], json!({"ref": "SELF"}));
    assert_eq!(w["effect"][0]["op"], "CREATE_TOKEN");
    assert_eq!(w["effect"][0]["inline"]["colors"], json!([]));
    assert_eq!(w["effect"][0]["inline"]["subtypes"], json!(["Hero"]));
    assert_eq!(w["effect"][0]["count"], json!({"LITERAL": 1}));
    assert_eq!(w["effect"][1]["op"], "ATTACH");
    assert_eq!(w["effect"][1]["objects"], json!({"ref": "SELF"}));
}

/// REQ-DSL-014; CR 702.183a: a STATIC ability on the stack: choose one, the chosen mode's cost
/// is an additional cost.
#[test]
fn req_dsl_014_tiered_shape() {
    let e = ex("TIERED", Value::Null);
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    assert_eq!(w["functionsIn"], json!(["STACK"]));
    let r = &w["effects"][0];
    assert_eq!(r["kind"], "ADDITIONAL_COST_REQUIRE");
    assert_eq!(r["modeCosts"], json!(true));
    assert_eq!(r["chooseModes"], json!(1));
    assert_eq!(r["optional"], json!(false));
    assert!(r.get("cost").is_none());
}

/// REQ-DSL-014; CR 702.184a, 702.184c: tap another untapped creature you control: put charge
/// counters equal to its power (or its substitute) on this permanent; sorcery timing.
#[test]
fn req_dsl_014_station_shape() {
    let e = ex("STATION", Value::Null);
    assert_eq!(kinds(&e), ["ACTIVATED"]);
    let w = &wire(&e)[0];
    assert_eq!(w["timing"], "SORCERY");
    assert!(w.get("limits").is_none());
    let cost = &w["cost"][0];
    assert_eq!(cost["cost"], "TAP_OBJECTS");
    assert_eq!(cost["count"], json!({"LITERAL": 1}));
    let sel = cost["selector"].to_string();
    for part in ["IS_CREATURE", "UNTAPPED", "CONTROLLED_BY", "NOT", "SAME_AS"] {
        assert!(sel.contains(part), "selector has {part}: {sel}");
    }
    let put = &w["effect"][0];
    assert_eq!(put["op"], "PUT_COUNTERS");
    assert_eq!(put["kind"], "charge");
    assert_eq!(put["objects"], json!({"ref": "SELF"}));
    assert_eq!(put["count"], json!({"MEMORY": "station.counterAmount"}));
}

/// REQ-DSL-014; CR 702.186a, 702.186b, 701.64b: as long as this permanent is harnessed, it has
/// the ability.
#[test]
fn req_dsl_014_infinity_shape() {
    let e = ex("INFINITY", json!({"ability": granted()}));
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    let cond = w["condition"].to_string();
    assert!(
        cond.contains("HAS_DESIGNATION") && cond.contains("Harnessed"),
        "{cond}"
    );
    assert_eq!(w["effects"][0]["layer"], "6");
    assert_eq!(w["effects"][0]["modification"]["ability"], granted());
}

/// REQ-DSL-014; CR 702.187a, 702.187b, 702.187c: a graveyard STATIC ability; with a cost an
/// alternative cost from the graveyard, without one a play permission, both only if discarded
/// this turn.
#[test]
fn req_dsl_014_mayhem_shape() {
    let with = ex("MAYHEM", json!({"cost": mana("{R}")}));
    assert_eq!(kinds(&with), ["STATIC"]);
    let w = &wire(&with)[0];
    assert_eq!(w["functionsIn"], json!(["GRAVEYARD"]));
    let r = &w["effects"][0];
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["cost"], json!([mana("{R}")]));
    assert_eq!(r["from"], json!(["GRAVEYARD"]));
    assert_eq!(r["requires"], "DISCARDED_THIS_TURN");
    let without = ex("MAYHEM", Value::Null);
    assert_eq!(kinds(&without), ["STATIC"]);
    let r = &wire(&without)[0]["effects"][0];
    assert_eq!(r["kind"], "PLAY_PERMISSION");
    assert!(r.get("cost").is_none());
    assert_eq!(r["from"], json!(["GRAVEYARD"]));
    assert_eq!(r["requires"], "DISCARDED_THIS_TURN");
    assert_eq!(ex("MAYHEM", json!({})), without);
}

/// REQ-DSL-014; CR 702.188a: an alternative cost of [cost] plus returning a tapped creature you
/// control, functioning on the stack.
#[test]
fn req_dsl_014_web_slinging_shape() {
    let e = ex("WEB_SLINGING", json!({"cost": mana("{1}{U}")}));
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    assert_eq!(w["functionsIn"], json!(["STACK"]));
    let r = &w["effects"][0];
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["cost"][0], mana("{1}{U}"));
    assert_eq!(r["cost"][1]["cost"], "RETURN_TO_HAND");
    let sel = r["cost"][1]["selector"].to_string();
    assert!(
        sel.contains("\"TAPPED\"") && sel.contains("IS_CREATURE"),
        "{sel}"
    );
    assert!(r.get("from").is_none());
}

/// REQ-DSL-014; CR 702.189a, 702.189b: whenever this creature attacks, add N {R} kept until end
/// of combat; the resolution is a firebend.
#[test]
fn req_dsl_014_firebending_shape() {
    let e = ex("FIREBENDING", json!({"n": 2}));
    assert_eq!(kinds(&e), ["TRIGGERED"]);
    let w = &wire(&e)[0];
    assert_eq!(w["trigger"]["event"]["kind"], "ATTACKS");
    let native = &w["effect"][0];
    assert_eq!(native["op"], "NATIVE_EFFECT");
    assert_eq!(native["id"], "native.mana.add");
    assert_eq!(native["params"]["mana"], "{R}");
    assert_eq!(native["params"]["amount"], json!(2));
    assert_eq!(native["params"]["keepUntil"], "END_OF_COMBAT");
    assert_eq!(native["params"]["firebends"], json!(true));
}

/// REQ-DSL-014; CR 702.190a, 702.190b: an alternative cost in your declare blockers step with an
/// attacking (unblocked) creature returned; the permanent enters tapped and attacking.
#[test]
fn req_dsl_014_sneak_shape() {
    let e = ex("SNEAK", json!({"cost": mana("{B}")}));
    assert_eq!(kinds(&e), ["STATIC", "REPLACEMENT"]);
    assert_eq!(ids(&e), [kid(0), kid(1)]);
    let w = wire(&e);
    assert_eq!(w[0]["functionsIn"], json!(["STACK"]));
    let r = &w[0]["effects"][0];
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["cost"][0], mana("{B}"));
    assert_eq!(r["cost"][1]["cost"], "RETURN_TO_HAND");
    assert!(r["cost"][1]["selector"].to_string().contains("ATTACKING"));
    assert_eq!(r["step"], "DECLARE_BLOCKERS");
    assert_eq!(r["timing"], "INSTANT");
    assert_eq!(r["returnedUnblocked"], json!(true));
    assert_eq!(w[1]["match"]["event"], "ENTERS");
    assert_eq!(w[1]["replaceWith"][0]["set"]["tapped"], json!(true));
    assert_eq!(
        w[1]["replaceWith"][0]["set"]["attacking"],
        "SAME_AS_RETURNED"
    );
    assert!(w[1]["condition"].to_string().contains("costPaid.sneak"));
}

/// REQ-DSL-014; CR 702.192a, 707.10: two SPELL abilities: the first-time delayed trigger at
/// each of your precombat main phases (a copy in exile you may cast without paying), then
/// exile this spell.
#[test]
fn req_dsl_014_paradigm_shape() {
    let e = ex("PARADIGM", Value::Null);
    assert_eq!(kinds(&e), ["SPELL", "SPELL"]);
    let w = wire(&e);
    let iff = &w[0]["effect"][0];
    assert_eq!(iff["op"], "IF");
    let delayed = &iff["then"][0];
    assert_eq!(delayed["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(delayed["oneShot"], json!(false));
    assert_eq!(delayed["trigger"]["step"], "PRECOMBAT_MAIN");
    assert_eq!(delayed["trigger"]["whose"], json!({"ref": "CONTROLLER"}));
    assert_eq!(delayed["effect"][0]["op"], "CREATE_COPY_TOKEN");
    assert_eq!(delayed["effect"][0]["except"]["zone"], "EXILE");
    assert_eq!(delayed["effect"][1]["op"], "MAY");
    assert_eq!(delayed["effect"][1]["body"][0]["op"], "CAST_FROM");
    assert_eq!(
        delayed["effect"][1]["body"][0]["withoutPaying"],
        json!(true)
    );
    assert_eq!(w[1]["effect"][0]["op"], "MOVE");
    assert_eq!(w[1]["effect"][0]["toZone"], "EXILE");
    assert_eq!(w[1]["effect"][0]["objects"], json!({"ref": "SELF"}));
}

/// REQ-DSL-014; CR 702.193a, 702.193b: an ACTIVATED ability (activate only once) and its cost
/// reduction by this permanent's mana cost if it entered this turn.
#[test]
fn req_dsl_014_power_up_shape() {
    let e = ex("POWER_UP", json!({"cost": mana("{3}{G}")}));
    assert_eq!(kinds(&e), ["ACTIVATED", "STATIC"]);
    let w = wire(&e);
    assert_eq!(w[0]["cost"], json!([mana("{3}{G}")]));
    assert_eq!(w[0]["limits"], json!([{"perGame": 1}]));
    let r = &w[1]["effects"][0];
    assert_eq!(r["kind"], "COST_REDUCTION");
    assert_eq!(r["ability"], json!(kid(0)));
    assert_eq!(r["reduceByManaCostOf"], json!({"ref": "SELF"}));
    assert!(w[1]["condition"].to_string().contains("ENTERED_THIS_TURN"));
}

/// REQ-DSL-014. CR 702.193a. The body may not override either price or limit.
#[test]
fn req_dsl_014_power_up_with_activation() {
    let cost = mana("{7}{R}");
    let body = json!({"kind":"ACTIVATED","abilityId":"test.body","cost":[cost],
        "effect":draw_one(),"timing":"SORCERY"});
    let params = |body: &Value| json!({"cost":cost,"ability":body});
    let valid = wire(&ex("POWER_UP", params(&body)));
    assert_eq!(valid[0]["effect"], draw_one());
    assert_eq!(valid[0]["timing"], "SORCERY");
    assert_eq!(valid[0]["limits"][0]["perGame"], 1);
    assert_eq!(valid[0]["abilityId"], valid[1]["effects"][0]["ability"]);
    for (field, value) in [
        ("cost", json!([mana("{0}")])),
        ("effect", json!([])),
        ("limits", json!([{"perGame":5}])),
        ("functionsIn", json!(["HAND"])),
        ("isLoyalty", json!(true)),
        ("isManaAbility", json!(true)),
    ] {
        let mut bad = body.clone();
        bad[field] = value;
        let _ = err("POWER_UP", params(&bad));
    }
}

/// REQ-DSL-014, CR 702.193a (#387). The parameter `effect`, as EXHAUST has it. It is not empty,
/// has a mana cost, and excludes `ability`.
#[test]
fn req_dsl_014_power_up_with_effect() {
    let cost = mana("{7}{R}");
    let w = wire(&ex("POWER_UP", json!({"cost":cost,"effect":draw_one()})));
    assert_eq!(w[0]["cost"], json!([cost]));
    assert_eq!(w[0]["effect"], draw_one());
    assert_eq!(w[0]["limits"], json!([{"perGame": 1}]));
    assert_eq!(w[0]["abilityId"], w[1]["effects"][0]["ability"]);
    let body = json!({"kind":"ACTIVATED","abilityId":"test.body","cost":[cost],
        "effect":draw_one()});
    for bad in [
        json!({"cost":cost,"effect":[]}),
        json!({"cost":cost,"effect":draw_one(),"ability":body}),
        json!({"cost":{"cost":"TAP_SOURCE"},"effect":draw_one()}),
    ] {
        let _ = err("POWER_UP", bad);
    }
}

/// REQ-DSL-014; CR 702.194a, 702.194b: an optional additional cost on the stack: tap creatures
/// you control with total power N or more.
#[test]
fn req_dsl_014_teamwork_shape() {
    let e = ex("TEAMWORK", json!({"n": 4}));
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    assert_eq!(w["functionsIn"], json!(["STACK"]));
    let r = &w["effects"][0];
    assert_eq!(r["kind"], "ADDITIONAL_COST_REQUIRE");
    assert_eq!(r["optional"], json!(true));
    assert_eq!(r["minTotalPower"], json!(4));
    assert!(r["tapCreatures"].to_string().contains("UNTAPPED"));
}

/// REQ-DSL-014; CR 702.195a, 702.195b, 702.195c: with three or more artifacts, Sagas and/or
/// legendary permanents, the controller gets the enduring story designation for the game.
#[test]
fn req_dsl_014_storied_shape() {
    let e = ex("STORIED", Value::Null);
    assert_eq!(kinds(&e), ["STATIC"]);
    let w = &wire(&e)[0];
    let cond = w["condition"].to_string();
    for part in ["Artifact", "Saga", "Legendary", "\"GE\""] {
        assert!(cond.contains(part), "condition has {part}: {cond}");
    }
    assert!(cond.contains("{\"LITERAL\":3}"), "{cond}");
    let r = &w["effects"][0];
    assert_eq!(r["kind"], "SBA_RULE");
    assert_eq!(r["setsDesignation"], "EnduringStory");
    assert_eq!(r["unlessPlayerHas"], "EnduringStory");
    assert_eq!(r["forRestOfGame"], json!(true));
    assert_eq!(r["reapplyBeforeTriggers"], json!(true));
}

/// REQ-DSL-014; CR 702.196a, 702.196b: a graveyard alternative cost (instant or sorcery, return
/// a creature you control) and, if paid, exile instead of leaving the stack any other way.
#[test]
fn req_dsl_014_beam_me_up_shape() {
    let e = ex("BEAM_ME_UP", json!({"cost": mana("{2}{W}")}));
    assert_eq!(kinds(&e), ["STATIC", "REPLACEMENT"]);
    let w = wire(&e);
    assert_eq!(w[0]["functionsIn"], json!(["GRAVEYARD"]));
    let r = &w[0]["effects"][0];
    assert_eq!(r["kind"], "ALT_COST_GRANT");
    assert_eq!(r["cost"][0], mana("{2}{W}"));
    assert_eq!(r["cost"][1]["cost"], "RETURN_TO_HAND");
    assert_eq!(r["from"], json!(["GRAVEYARD"]));
    assert_eq!(r["spellTypes"], json!(["Instant", "Sorcery"]));
    assert_eq!(r["excludeCantBeBeamedUp"], json!(true));
    assert_eq!(w[1]["functionsIn"], json!(["STACK"]));
    assert_eq!(w[1]["match"]["event"], "ZONE_CHANGE");
    assert_eq!(w[1]["match"]["filters"]["from"], "STACK");
    assert_eq!(w[1]["replaceWith"][0]["set"]["to"], "EXILE");
    assert!(
        w[1]["condition"]
            .to_string()
            .contains("costPaid.beam_me_up")
    );
}

/// REQ-DSL-014: every macro's generated abilities take `.a0.kN` ids in order, round-trip through
/// the DSL, set no fact, and keep the instance's own condition (ANDed with the macro's).
#[test]
fn req_dsl_014_ext_e_ids_round_trip_and_condition() {
    for id in EXT_E_IDS {
        let e = ex(id, valid(id, 1));
        assert!(!e.abilities.is_empty(), "{id}");
        let want: Vec<String> = (0..e.abilities.len()).map(kid).collect();
        assert_eq!(ids(&e), want, "{id}");
        assert_eq!(e.facts, KeywordFacts::default(), "{id}");
        round_trip(&e);
    }
    let mut k = kw(CARD, "STORIED", Value::Null);
    k.base.condition = Some(fineprint_dsl::expr::PredicateAST::IsCreature);
    let e = reg().expand(&k).expect("expand");
    let cond = wire(&e)[0]["condition"].clone();
    assert_eq!(cond["op"], "AND", "{cond}");
}

// =============================================================================================
// Multiplicity
// =============================================================================================

/// REQ-DSL-014; CR 113.2c: two identical instances of any macro of the family give two ability
/// sets (`.a0.kN` then `.a1.kN`).
#[test]
fn req_dsl_014_ext_e_two_instances_independent() {
    let r = reg();
    for id in EXT_E_IDS {
        let params = valid(id, 3);
        let one = r.expand(&kw(CARD, id, params.clone())).expect("one");
        let first = kw(CARD, id, params.clone());
        let mut second = kw(CARD, id, params);
        second.base.ability_id = format!("{CARD}.a1");
        let two = r.expand_all(&[first, second]).expect("two");
        let n = one.abilities.len();
        assert_eq!(two.abilities.len(), 2 * n, "{id}");
        let mut want: Vec<String> = (0..n).map(kid).collect();
        want.extend((0..n).map(|i| format!("{CARD}.a1.k{i}")));
        assert_eq!(ids(&two), want, "{id}");
    }
}

// =============================================================================================
// Parameter errors
// =============================================================================================

/// REQ-DSL-014; R12: a required parameter that is absent is MissingParam (absent params and an
/// empty object alike).
#[test]
fn req_dsl_014_ext_e_missing_params() {
    for (id, _, _, _, params) in TABLE {
        for (name, _, required) in *params {
            if !required {
                continue;
            }
            let missing = KeywordError::MissingParam {
                keyword: (*id).to_owned(),
                param: (*name).to_owned(),
            };
            if params.len() == 1 {
                assert_eq!(err(id, Value::Null), missing, "{id}");
                assert_eq!(err(id, json!({})), missing, "{id}");
            } else {
                let mut p = valid(id, 1);
                if let Some(o) = p.as_object_mut() {
                    o.remove(*name);
                }
                assert_eq!(err(id, p), missing, "{id}");
            }
        }
    }
}

/// REQ-DSL-014; R12: an undeclared parameter is UnknownParam for every macro.
#[test]
fn req_dsl_014_ext_e_unknown_params() {
    for id in EXT_E_IDS {
        let mut p = valid(id, 1);
        if !p.is_object() {
            p = json!({});
        }
        if let Some(o) = p.as_object_mut() {
            o.insert("zzz_extra".to_owned(), json!(1));
        }
        assert_eq!(
            err(id, p),
            KeywordError::UnknownParam {
                keyword: (*id).to_owned(),
                param: "zzz_extra".to_owned()
            },
            "{id}"
        );
    }
}

/// REQ-DSL-014; R12: `n` (mobilize, firebending, teamwork) must be an integer from 1 to
/// 2^53 - 1; anything else is BadParam "n".
#[test]
fn req_dsl_014_ext_e_bad_n() {
    for id in ["MOBILIZE", "FIREBENDING", "TEAMWORK"] {
        for bad in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!("2"),
            json!(null),
            json!(true),
            json!([1]),
            json!({"n": 1}),
            json!(9_007_199_254_740_992_u64),
            json!(u64::MAX),
        ] {
            let e = err(id, json!({"n": bad.clone()}));
            assert!(is_bad(&e, "n"), "{id} n={bad}: {e:?}");
        }
        let max = ex(id, json!({"n": 9_007_199_254_740_991_u64}));
        round_trip(&max);
    }
}

/// REQ-DSL-014; R12: `cost` must be one CostAST object; anything else (an array included) is
/// BadParam "cost".
#[test]
fn req_dsl_014_ext_e_bad_cost() {
    for id in [
        "EXHAUST",
        "MAYHEM",
        "WEB_SLINGING",
        "SNEAK",
        "POWER_UP",
        "BEAM_ME_UP",
    ] {
        for bad in [
            json!(null),
            json!("{1}"),
            json!(1),
            json!([]),
            json!([mana("{1}")]),
            json!({}),
            json!({"cost": "NOT_A_COST"}),
            json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}),
            json!({"cost": "PAY_MANA", "mana": "{Q}"}),
        ] {
            let mut p = valid(id, 1);
            if !p.is_object() {
                p = json!({});
            }
            if let Some(o) = p.as_object_mut() {
                o.insert("cost".to_owned(), bad.clone());
            }
            let e = err(id, p);
            assert!(is_bad(&e, "cost"), "{id} cost={bad}: {e:?}");
        }
    }
}

/// REQ-DSL-014; R12: exhaust's `effect` must be a non-empty array of instructions; max speed's
/// and ∞'s `ability` one AbilityAST object; anything else is BadParam on that name.
#[test]
fn req_dsl_014_ext_e_bad_effect_and_ability() {
    for bad in [
        json!(null),
        json!([]),
        json!({"op": "DRAW"}),
        json!([{"op": "NO_SUCH_OP"}]),
        json!([1]),
        json!("DRAW"),
    ] {
        let e = err(
            "EXHAUST",
            json!({"cost": mana("{1}"), "effect": bad.clone()}),
        );
        assert!(is_bad(&e, "effect"), "effect={bad}: {e:?}");
    }
    for id in ["MAX_SPEED", "INFINITY"] {
        for bad in [
            json!(null),
            json!([]),
            json!([granted()]),
            json!({}),
            json!({"kind": "NO_SUCH_KIND", "abilityId": "x"}),
            json!({"kind": "KEYWORD", "keyword": "FLYING"}),
            json!("FLYING"),
        ] {
            let e = err(id, json!({"ability": bad.clone()}));
            assert!(is_bad(&e, "ability"), "{id} ability={bad}: {e:?}");
        }
    }
    // A granted ability that decodes on its own but is nested too deep once it sits inside the
    // generated ability (re-encoding would exceed the DSL depth bound) is BadParam "ability",
    // never a panic; one far too deep is refused by the decoder.
    let mut refused_after_embedding = 0;
    for depth in 100..130 {
        let mut cond = json!({"pred": "IS_CREATURE"});
        for _ in 0..depth {
            cond = json!({"op": "NOT", "condition": cond});
        }
        let ab =
            json!({"kind": "KEYWORD", "abilityId": "g", "keyword": "FLYING", "condition": cond});
        let alone = serde_json::from_value::<AbilityAST>(ab.clone()).is_ok();
        for id in ["MAX_SPEED", "INFINITY"] {
            match reg().expand(&kw(CARD, id, json!({"ability": ab.clone()}))) {
                Ok(e) => round_trip(&e),
                Err(e) => {
                    assert!(is_bad(&e, "ability"), "{id} depth {depth}: {e:?}");
                    if alone {
                        refused_after_embedding += 1;
                    }
                }
            }
        }
    }
    assert!(
        refused_after_embedding > 0,
        "the embedding check is exercised"
    );
}

// =============================================================================================
// Property tests
// =============================================================================================

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(rng.next_u64() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
}

/// REQ-DSL-014; R3; CR 113.2c: random sequences of valid instances (each on its own ability id)
/// expand deterministically in input order, every instance adding its own abilities.
#[test]
fn property_ext_e_sequences_in_order_and_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_0005);
    for _ in 0..300 {
        let len = idx(&mut rng, 6);
        let mut ks: Vec<KeywordInstanceAST> = Vec::new();
        for i in 0..len {
            let id = EXT_E_IDS[idx(&mut rng, EXT_E_IDS.len())];
            let mut k = kw(CARD, id, valid(id, rng.next_u64() % 5));
            k.base.ability_id = format!("{CARD}.a{i}");
            ks.push(k);
        }
        let all = r.expand_all(&ks).expect("expand_all");
        assert_eq!(r.expand_all(&ks).expect("again"), all, "deterministic");
        let mut want: Vec<String> = Vec::new();
        for k in &ks {
            let one = r.expand(k).expect("expand");
            want.extend((0..one.abilities.len()).map(|n| format!("{}.k{n}", k.base.ability_id)));
        }
        assert_eq!(ids(&all), want);
        round_trip(&all);
    }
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
        5 => json!(
            [
                "n", "cost", "PAY_MANA", "{R}", "KEYWORD", "STATIC", "SELF", ""
            ][idx(rng, 8)]
        ),
        6 => [mana("{1}"), granted(), draw_one(), granted_in_graveyard()][idx(rng, 4)].clone(),
        7 | 8 => Value::Array((0..idx(rng, 4)).map(|_| hostile(rng, depth - 1)).collect()),
        _ => {
            let keys = [
                "n",
                "cost",
                "effect",
                "ability",
                "kind",
                "abilityId",
                "keyword",
                "op",
                "mana",
                "functionsIn",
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

/// Hostile params for `id`: a JSON object over the macro's declared names (and sometimes an
/// undeclared one), each value hostile, or a bare hostile value.
fn hostile_params(rng: &mut SplitMix64, id: &str, r: &KeywordRegistry) -> Value {
    let names: Vec<&str> = r
        .get(id)
        .map(|m| m.params.iter().map(|p| p.name).collect())
        .unwrap_or_default();
    match idx(rng, 4) {
        0 => hostile(rng, 3),
        _ => {
            let mut o = serde_json::Map::new();
            for name in &names {
                if idx(rng, 4) != 0 {
                    o.insert((*name).to_owned(), hostile(rng, 4));
                }
            }
            if idx(rng, 8) == 0 {
                o.insert("extra".to_owned(), hostile(rng, 1));
            }
            Value::Object(o)
        }
    }
}

/// REQ-DSL-014; R12; R3: seeded random hostile params (wrong types, huge numbers, nested
/// values, real DSL fragments in the wrong place) never panic; every expansion is Ok (and then
/// round-trips) or a KeywordError, and the same input gives the same result twice.
#[test]
fn property_ext_e_hostile_params_never_panic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x7600_0500);
    let mut oks = 0_u32;
    for _ in 0..4000 {
        let id = EXT_E_IDS[idx(&mut rng, EXT_E_IDS.len())];
        let params = hostile_params(&mut rng, id, &r);
        let k = kw(CARD, id, params);
        let first = r.expand(&k);
        assert_eq!(r.expand(&k), first, "{id}: deterministic");
        if let Ok(e) = &first {
            oks += 1;
            round_trip(e);
        }
    }
    assert!(oks > 0, "some hostile params are accepted");
}

/// REQ-DSL-014; R12: bounded random bytes, parsed as JSON where they parse, used as every macro's
/// params never panic.
#[test]
fn property_ext_e_random_bytes_never_panic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_00e5);
    let alphabet = b"{}[]\":,0123456789-.eE truefalsnul\\ncostabilityeffect";
    for _ in 0..2000 {
        let len = idx(&mut rng, 48);
        let bytes: Vec<u8> = (0..len)
            .map(|_| alphabet[idx(&mut rng, alphabet.len())])
            .collect();
        let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        for id in EXT_E_IDS {
            for params in [
                v.clone(),
                json!({"n": v.clone()}),
                json!({"cost": v.clone()}),
            ] {
                let _ = r.expand(&kw(CARD, id, params));
            }
        }
    }
}
