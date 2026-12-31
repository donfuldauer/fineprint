// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of keyword family ext_c, CR 702.101 to 702.136 (REQ-DSL-014; REQ-DOC-001 for the
// CR citations). Registration and metadata against an independent table, every cited rule
// present in cr-cache/rules.txt, the expansion shape of every macro, parameter errors,
// multiplicity through `expand_all`, and seeded property tests (determinism, hostile params).
// Synthetic data only (R5: no card data).

use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::test_support::kw;
use super::{
    EXT_C_IDS, Expansion, KeywordError, KeywordFacts, KeywordRegistry, Multiplicity, ParamKind,
    register_ext_c,
};

// =============================================================================================
// Helpers
// =============================================================================================

/// The synthetic card every instance is on.
const CARD: &str = "test.ext_c_3_3";

/// A registry with only the ext_c family.
fn reg() -> KeywordRegistry {
    let mut r = KeywordRegistry::new();
    register_ext_c(&mut r).expect("register ext_c");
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

/// Whether `e` is a BadParam on `param`.
fn is_bad(e: &KeywordError, param: &str) -> bool {
    matches!(e, KeywordError::BadParam { param: p, .. } if p == param)
}

/// The wire form of the `i`-th generated ability.
fn w(e: &Expansion, i: usize) -> Value {
    serde_json::to_value(&e.abilities[i]).expect("encode")
}

/// The `kind` of every generated ability.
fn kinds(e: &Expansion) -> Vec<&'static str> {
    e.abilities.iter().map(AbilityAST::kind).collect()
}

/// The ability id of a generated ability.
fn ability_id(a: &AbilityAST) -> String {
    match a {
        AbilityAST::Spell(x) => x.base.ability_id.clone(),
        AbilityAST::Activated(x) => x.base.ability_id.clone(),
        AbilityAST::Triggered(x) => x.base.ability_id.clone(),
        AbilityAST::Static(x) => x.base.ability_id.clone(),
        AbilityAST::Replacement(x) => x.base.ability_id.clone(),
        AbilityAST::Keyword(x) => x.base.ability_id.clone(),
    }
}

/// Every generated ability encodes, has a canonical form and decodes back equal.
fn round_trip(e: &Expansion) {
    for a in &e.abilities {
        let v = serde_json::to_value(a).expect("encode");
        to_canonical_vec(a).expect("canonical");
        let back: AbilityAST = serde_json::from_value(v).expect("decode");
        assert_eq!(&back, a);
    }
}

/// `{"cost":"PAY_MANA","mana": text}`.
fn mana(text: &str) -> Value {
    json!({"cost": "PAY_MANA", "mana": text})
}

/// `{"ref":"SELF"}`.
fn self_json() -> Value {
    json!({"ref": "SELF"})
}

/// `CONTROLLED_BY {"ref":"CONTROLLER"}`.
fn yours() -> Value {
    json!({"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}})
}

/// `{"LITERAL": n}`.
fn lit(n: i64) -> Value {
    json!({"LITERAL": n})
}

/// The `PUT_COUNTERS +1/+1` instruction.
fn plus(objects: Value, count: Value) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": objects, "kind": "+1/+1", "count": count})
}

/// Valid params for `id` (n = 2, cost {1}{W}).
fn valid(id: &str) -> Value {
    match id {
        "TRIBUTE" | "RENOWN" | "CREW" | "FABRICATE" | "AFTERLIFE" => json!({"n": 2}),
        "AWAKEN" => json!({"n": 2, "cost": mana("{1}{W}")}),
        "OUTLAST" | "SURGE" | "EMERGE" | "EMBALM" | "ETERNALIZE" => {
            json!({"cost": mana("{1}{W}")})
        }
        _ => Value::Null,
    }
}

/// The expected metadata of one macro: id, name, cr_ref, cr_rules, params (name, kind,
/// required), multiplicity, the ability kinds the expansion must contain.
struct Meta {
    id: &'static str,
    name: &'static str,
    cr_ref: &'static str,
    cr_rules: &'static [&'static str],
    params: &'static [(&'static str, ParamKind, bool)],
    kinds: &'static [&'static str],
}

/// `n` required.
const P_N: &[(&str, ParamKind, bool)] = &[("n", ParamKind::Count, true)];
/// `cost` required.
const P_COST: &[(&str, ParamKind, bool)] = &[("cost", ParamKind::Cost, true)];

/// The interface table of the brief (every macro is Independent).
const TABLE: &[Meta] = &[
    Meta {
        id: "AFTERLIFE",
        name: "Afterlife",
        cr_ref: "702.135",
        cr_rules: &["702.135a", "702.135b"],
        params: P_N,
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "AFTERMATH",
        name: "Aftermath",
        cr_ref: "702.127",
        cr_rules: &["702.127a"],
        params: &[],
        kinds: &["STATIC", "STATIC", "REPLACEMENT"],
    },
    Meta {
        id: "ASCEND",
        name: "Ascend",
        cr_ref: "702.131",
        cr_rules: &["702.131a", "702.131b", "702.131c"],
        params: &[],
        kinds: &["SPELL", "STATIC"],
    },
    Meta {
        id: "AWAKEN",
        name: "Awaken",
        cr_ref: "702.113",
        cr_rules: &["702.113a", "702.113b"],
        params: &[
            ("n", ParamKind::Count, true),
            ("cost", ParamKind::Cost, true),
        ],
        kinds: &["STATIC", "SPELL"],
    },
    Meta {
        id: "CREW",
        name: "Crew",
        cr_ref: "702.122",
        cr_rules: &["702.122a"],
        params: &[
            ("n", ParamKind::Count, true),
            ("perTurn", ParamKind::Count, false),
        ],
        kinds: &["ACTIVATED"],
    },
    Meta {
        id: "DETHRONE",
        name: "Dethrone",
        cr_ref: "702.105",
        cr_rules: &["702.105a", "702.105b"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "EMBALM",
        name: "Embalm",
        cr_ref: "702.128",
        cr_rules: &["702.128a"],
        params: P_COST,
        kinds: &["ACTIVATED"],
    },
    Meta {
        id: "EMERGE",
        name: "Emerge",
        cr_ref: "702.119",
        cr_rules: &["702.119a", "702.119b", "702.119c"],
        params: &[
            ("cost", ParamKind::Cost, true),
            ("quality", ParamKind::Quality, false),
        ],
        kinds: &["STATIC", "STATIC"],
    },
    Meta {
        id: "ETERNALIZE",
        name: "Eternalize",
        cr_ref: "702.129",
        cr_rules: &["702.129a"],
        params: P_COST,
        kinds: &["ACTIVATED"],
    },
    Meta {
        id: "EXPLOIT",
        name: "Exploit",
        cr_ref: "702.110",
        cr_rules: &["702.110a"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "EXTORT",
        name: "Extort",
        cr_ref: "702.101",
        cr_rules: &["702.101a", "702.101b"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "FABRICATE",
        name: "Fabricate",
        cr_ref: "702.123",
        cr_rules: &["702.123a", "702.123b"],
        params: P_N,
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "FUSE",
        name: "Fuse",
        cr_ref: "702.102",
        cr_rules: &["702.102a", "702.102b", "702.102c", "702.102d"],
        params: &[],
        kinds: &["STATIC"],
    },
    Meta {
        id: "INGEST",
        name: "Ingest",
        cr_ref: "702.115",
        cr_rules: &["702.115a", "702.115b"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "JUMP_START",
        name: "Jump-Start",
        cr_ref: "702.133",
        cr_rules: &["702.133a"],
        params: &[],
        kinds: &["STATIC", "STATIC", "REPLACEMENT"],
    },
    Meta {
        id: "MELEE",
        name: "Melee",
        cr_ref: "702.121",
        cr_rules: &["702.121a", "702.121b"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "MYRIAD",
        name: "Myriad",
        cr_ref: "702.116",
        cr_rules: &["702.116a", "702.116b"],
        params: &[],
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "OUTLAST",
        name: "Outlast",
        cr_ref: "702.107",
        cr_rules: &["702.107a"],
        params: P_COST,
        kinds: &["ACTIVATED"],
    },
    Meta {
        id: "RENOWN",
        name: "Renown",
        cr_ref: "702.112",
        cr_rules: &["702.112a", "702.112b", "702.112c"],
        params: P_N,
        kinds: &["TRIGGERED"],
    },
    Meta {
        id: "RIOT",
        name: "Riot",
        cr_ref: "702.136",
        cr_rules: &["702.136a", "702.136b"],
        params: &[],
        kinds: &["REPLACEMENT", "STATIC"],
    },
    Meta {
        id: "SURGE",
        name: "Surge",
        cr_ref: "702.117",
        cr_rules: &["702.117a"],
        params: P_COST,
        kinds: &["STATIC"],
    },
    Meta {
        id: "TRIBUTE",
        name: "Tribute",
        cr_ref: "702.104",
        cr_rules: &["702.104a", "702.104b"],
        params: P_N,
        kinds: &["REPLACEMENT"],
    },
    Meta {
        id: "UNDAUNTED",
        name: "Undaunted",
        cr_ref: "702.125",
        cr_rules: &["702.125a", "702.125b", "702.125c"],
        params: &[],
        kinds: &["STATIC"],
    },
];

// =============================================================================================
// (a) Registration and metadata; (e) ids
// =============================================================================================

/// REQ-DSL-014, REQ-DOC-001: every table row is registered with its id, CR heading name, heading
/// rule, sub-rules, params and multiplicity (CR 702.101 to 702.136; every macro Independent,
/// CR 113.2c, 702.101b, 702.105b, 702.112c, 702.115b, 702.116b, 702.121b, 702.123b, 702.125c,
/// 702.135b, 702.136b).
#[test]
fn req_dsl_014_ext_c_metadata_matches_table() {
    let r = reg();
    assert_eq!(r.ids().len(), TABLE.len());
    for t in TABLE {
        let m = r.get(t.id).unwrap_or_else(|| panic!("{} registered", t.id));
        assert_eq!(m.id, t.id);
        assert_eq!(m.name, t.name, "{}", t.id);
        assert_eq!(m.cr_ref, t.cr_ref, "{}", t.id);
        assert_eq!(m.cr_rules, t.cr_rules, "{}", t.id);
        let params: Vec<(&str, ParamKind, bool)> = m
            .params
            .iter()
            .map(|p| (p.name, p.kind, p.required))
            .collect();
        assert_eq!(params, t.params, "{}", t.id);
        assert_eq!(m.multiplicity, Multiplicity::Independent, "{}", t.id);
    }
}

/// REQ-DSL-014; SRS 14.7: every macro is a RulesVocabulary keyword ability with the same name and
/// heading rule, and its cr_rules are lettered sub-rules of that heading.
#[test]
fn req_dsl_014_ext_c_macros_match_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocab");
    for m in reg().iter() {
        let k = vocab
            .keyword_ability(m.id)
            .unwrap_or_else(|| panic!("{} is not a vocab keyword ability", m.id));
        assert_eq!(k.name, m.name, "{}", m.id);
        assert_eq!(k.rule_ref, m.cr_ref, "{}", m.id);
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

/// REQ-DOC-001, REQ-DSL-014: every cr_ref and cr_rules entry is a rule of the CR baseline in
/// cr-cache/rules.txt (a heading line `702.N. Name`, a sub-rule line `702.Nx text`). Skipped
/// with a message only when the git-ignored cache is absent.
#[test]
fn req_doc_001_ext_c_rules_exist_in_cr_cache() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cr-cache/rules.txt");
    let Ok(text) = std::fs::read_to_string(&path) else {
        // FINEPRINT_REQUIRE_CR_CACHE=1 (the `cr` workflow) makes a missing cache a failure.
        assert!(
            std::env::var("FINEPRINT_REQUIRE_CR_CACHE").as_deref() != Ok("1"),
            "cr-cache/rules.txt is missing: run `cargo xtask cr fetch` (FINEPRINT_REQUIRE_CR_CACHE=1)"
        );
        eprintln!(
            "SKIP: {} is absent (run `cargo xtask cr fetch`)",
            path.display()
        );
        return;
    };
    let has = |prefix: &str| text.lines().any(|l| l.starts_with(prefix));
    for m in reg().iter() {
        assert!(
            has(&format!("{}. {}", m.cr_ref, m.name)),
            "{}: heading {} {} not in the CR",
            m.id,
            m.cr_ref,
            m.name
        );
        for rule in m.cr_rules {
            assert!(has(&format!("{rule} ")), "{}: {rule} not in the CR", m.id);
        }
    }
}

/// REQ-DSL-014: EXT_C_IDS equals the registered ids, ascending, without duplicates; registering
/// twice is DuplicateMacro for the first id and leaves the registry unchanged.
#[test]
fn req_dsl_014_ext_c_ids_and_duplicate_registration() {
    let r = reg();
    assert_eq!(r.ids(), EXT_C_IDS.to_vec());
    assert!(
        EXT_C_IDS.windows(2).all(|w| w[0] < w[1]),
        "ascending, distinct"
    );
    let mut again = reg();
    assert_eq!(
        register_ext_c(&mut again),
        Err(KeywordError::DuplicateMacro("AFTERLIFE".to_owned()))
    );
    assert_eq!(again.ids(), r.ids());
    for id in ["HIDDEN_AGENDA", "PARTNER"] {
        assert!(r.get(id).is_none(), "{id} is deferred");
    }
}

/// REQ-DSL-014: every macro expands with valid params into at least the table's ability kinds,
/// in order, with ids `.a0.kN`, default facts, and a DSL round trip.
#[test]
fn req_dsl_014_ext_c_expansion_kinds() {
    for t in TABLE {
        let e = ex(t.id, valid(t.id));
        assert_eq!(kinds(&e), t.kinds, "{}", t.id);
        assert_eq!(e.facts, KeywordFacts::default(), "{}", t.id);
        let ids: Vec<String> = e.abilities.iter().map(ability_id).collect();
        let want: Vec<String> = (0..ids.len()).map(|i| format!("{CARD}.a0.k{i}")).collect();
        assert_eq!(ids, want, "{}", t.id);
        round_trip(&e);
    }
}

// =============================================================================================
// (b) Expansion shapes
// =============================================================================================

/// REQ-DSL-014; CR 702.101a: a CAST trigger on a spell you cast; the optional {W/B} payment is
/// an UNLESS that records a decline; then each opponent loses 1 life and you gain life.
#[test]
fn req_dsl_014_extort_expansion() {
    let t = w(&ex("EXTORT", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "CAST");
    assert_eq!(t["trigger"]["event"]["subject"], yours());
    let eff = &t["effect"];
    assert_eq!(eff[0]["op"], "REMEMBER");
    assert_eq!(eff[1]["op"], "UNLESS");
    assert_eq!(eff[1]["cost"], json!([mana("{W/B}")]));
    assert_eq!(eff[1]["payer"], json!({"ref": "CONTROLLER"}));
    assert_eq!(eff[2]["op"], "IF");
    assert_eq!(eff[2]["then"][0]["op"], "LOSE_LIFE");
    assert_eq!(eff[2]["then"][0]["player"], json!({"ref": "EACH_OPPONENT"}));
    assert_eq!(eff[2]["then"][0]["amount"], lit(1));
    assert_eq!(eff[2]["then"][1]["op"], "GAIN_LIFE");
    assert!(t.get("interveningIf").is_none());
}

/// REQ-DSL-014; CR 702.105a: attacks the player with the most life: one +1/+1 counter.
#[test]
fn req_dsl_014_dethrone_expansion() {
    let t = w(&ex("DETHRONE", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "ATTACKS");
    assert_eq!(t["trigger"]["event"]["subject"], self_json());
    assert_eq!(
        t["trigger"]["event"]["filters"]["defender"],
        json!({"pred": "IS_PLAYER"})
    );
    assert_eq!(
        t["trigger"]["event"]["filters"]["defenderHasMostLife"],
        true
    );
    assert_eq!(t["effect"], json!([plus(self_json(), lit(1))]));
}

/// REQ-DSL-014; CR 702.110a: when this enters, you may sacrifice a creature (any you control).
#[test]
fn req_dsl_014_exploit_expansion() {
    let t = w(&ex("EXPLOIT", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "ENTERS");
    assert_eq!(t["trigger"]["event"]["subject"], self_json());
    assert_eq!(t["effect"][0]["op"], "MAY");
    let sac = &t["effect"][0]["body"][0];
    assert_eq!(sac["op"], "SACRIFICE");
    assert_eq!(sac["count"], lit(1));
    assert_eq!(
        sac["selector"],
        json!({"zones": ["BATTLEFIELD"], "op": "AND",
               "conditions": [{"pred": "IS_CREATURE"}, yours()]})
    );
}

/// REQ-DSL-014; CR 702.112a, 702.112b, 603.4: combat damage to a player, intervening if not
/// renowned, N counters and the Renowned designation.
#[test]
fn req_dsl_014_renown_expansion() {
    let t = w(&ex("RENOWN", json!({"n": 3})), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "DAMAGE_DEALT");
    assert_eq!(t["trigger"]["event"]["filters"]["combat"], true);
    assert_eq!(
        t["trigger"]["event"]["filters"]["recipient"],
        json!({"pred": "IS_PLAYER"})
    );
    assert_eq!(t["interveningIf"]["pred"], "COMPARE");
    assert_eq!(t["interveningIf"]["rhs"], lit(0));
    assert_eq!(t["effect"][0], plus(self_json(), lit(3)));
    assert_eq!(t["effect"][1]["op"], "SET_DESIGNATION");
    assert_eq!(t["effect"][1]["kind"], "Renowned");
    assert_eq!(t["effect"][1]["value"], true);
}

/// REQ-DSL-014; CR 702.115a: that player exiles the top card of their library.
#[test]
fn req_dsl_014_ingest_expansion() {
    let t = w(&ex("INGEST", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "DAMAGE_DEALT");
    assert_eq!(
        t["trigger"]["event"]["bind"],
        json!({"recipient": "$ingestPlayer"})
    );
    let mv = &t["effect"][0];
    assert_eq!(mv["op"], "MOVE");
    assert_eq!(mv["toZone"], "EXILE");
    assert_eq!(mv["objects"]["zones"], json!(["LIBRARY"]));
    assert_eq!(mv["objects"]["count"], lit(1));
    assert_eq!(
        mv["objects"]["player"],
        json!({"ref": "BOUND", "var": "$ingestPlayer"})
    );
}

/// REQ-DSL-014; CR 702.116a, 603.7: per opponent, may create a tapped attacking token copy; the
/// tokens are exiled at end of combat by a one-shot delayed trigger.
#[test]
fn req_dsl_014_myriad_expansion() {
    let t = w(&ex("MYRIAD", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "ATTACKS");
    let each = &t["effect"][0];
    assert_eq!(each["op"], "FOR_EACH");
    assert_eq!(each["iterator"], json!({"ref": "EACH_OPPONENT"}));
    let copy = &each["body"][0]["body"][0];
    assert_eq!(copy["op"], "CREATE_COPY_TOKEN");
    assert_eq!(copy["of"], self_json());
    assert_eq!(copy["except"]["tapped"], true);
    let delayed = &t["effect"][1]["then"][0];
    assert_eq!(delayed["op"], "CREATE_DELAYED_TRIGGER");
    assert_eq!(delayed["oneShot"], true);
    assert_eq!(delayed["trigger"]["step"], "END_OF_COMBAT");
    assert_eq!(delayed["effect"][0]["toZone"], "EXILE");
}

/// REQ-DSL-014; CR 702.121a: a layer 7c pump until end of turn on SELF.
#[test]
fn req_dsl_014_melee_expansion() {
    let t = w(&ex("MELEE", Value::Null), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "ATTACKS");
    let c = &t["effect"][0];
    assert_eq!(c["op"], "CREATE_CONTINUOUS_EFFECT");
    assert_eq!(c["duration"]["kind"], "UNTIL_END_OF_TURN");
    assert_eq!(c["effects"][0]["layer"], "7c");
    assert_eq!(c["effects"][0]["affected"], self_json());
    assert_eq!(c["effects"][0]["modification"]["op"], "MODIFY_PT");
}

/// REQ-DSL-014; CR 702.123a: choose N +1/+1 counters or N 1/1 colorless Servo artifact
/// creature tokens.
#[test]
fn req_dsl_014_fabricate_expansion() {
    let t = w(&ex("FABRICATE", json!({"n": 2})), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "ENTERS");
    // A creature that is gone can't get counters.
    let c = &t["effect"][0]["then"][0];
    assert_eq!(t["effect"][0]["else"], c["modes"][1]["effect"]);
    assert_eq!(c["op"], "CHOOSE_MODE");
    assert_eq!((c["min"].clone(), c["max"].clone()), (json!(1), json!(1)));
    assert_eq!(c["modes"][0]["effect"][0], plus(self_json(), lit(2)));
    let token = &c["modes"][1]["effect"][0];
    assert_eq!(token["op"], "CREATE_TOKEN");
    assert_eq!(token["count"], lit(2));
    assert_eq!(
        token["inline"],
        json!({"cardTypes": ["Artifact", "Creature"], "subtypes": ["Servo"], "colors": [],
               "power": 1, "toughness": 1})
    );
}

/// REQ-DSL-014; CR 702.135a: dies trigger creating N 1/1 white and black flying Spirits.
#[test]
fn req_dsl_014_afterlife_expansion() {
    let t = w(&ex("AFTERLIFE", json!({"n": 3})), 0);
    assert_eq!(t["trigger"]["event"]["kind"], "DIES");
    assert_eq!(t["trigger"]["event"]["subject"], self_json());
    assert_eq!(t["effect"][0]["count"], lit(3));
    assert_eq!(
        t["effect"][0]["inline"],
        json!({"cardTypes": ["Creature"], "subtypes": ["Spirit"], "colors": ["white", "black"],
               "power": 1, "toughness": 1, "abilities": ["FLYING"]})
    );
}

/// REQ-DSL-014; CR 702.107a: [cost], {T}: one +1/+1 counter, sorcery speed.
#[test]
fn req_dsl_014_outlast_expansion() {
    let a = w(&ex("OUTLAST", json!({"cost": mana("{2}")})), 0);
    assert_eq!(
        a,
        json!({"kind": "ACTIVATED", "abilityId": format!("{CARD}.a0.k0"),
               "cost": [mana("{2}"), {"cost": "TAP_SOURCE"}], "timing": "SORCERY",
               "effect": [plus(self_json(), lit(1))]})
    );
    let listed = w(&ex("OUTLAST", json!({"cost": [mana("{2}")]})), 0);
    assert_eq!(listed, a, "a one-element cost array is the same cost");
}

/// REQ-DSL-014; CR 702.122a: tap any number of other untapped creatures you control with total
/// power N or greater (not {T}); becomes an artifact creature until end of turn; instant speed.
#[test]
fn req_dsl_014_crew_expansion() {
    let a = w(&ex("CREW", json!({"n": 3})), 0);
    assert!(a.get("timing").is_none(), "no sorcery restriction");
    assert_eq!(a["cost"][0]["cost"], "TAP_OBJECTS");
    assert_eq!(a["cost"][0]["count"], "X");
    let conds = a["cost"][0]["selector"]["conditions"]
        .as_array()
        .expect("AND");
    assert!(conds.contains(&json!({"pred": "UNTAPPED"})));
    assert!(conds.contains(&json!({"op": "NOT", "condition": {"pred": "SAME_AS", "ref": "SELF"}})));
    assert!(conds.contains(&yours()));
    assert_eq!(a["activateOnlyIf"]["rhs"], lit(3));
    let c = &a["effect"][0];
    assert_eq!(c["duration"]["kind"], "UNTIL_END_OF_TURN");
    assert_eq!(c["effects"][0]["layer"], "4");
    assert_eq!(
        c["effects"][0]["modification"]["cardTypes"],
        json!(["Artifact", "Creature"])
    );
}

/// REQ-DSL-014; CR 702.128a, 702.129a: graveyard abilities, cost plus exiling this card,
/// sorcery speed, a token copy with the stated exceptions.
#[test]
fn req_dsl_014_embalm_and_eternalize_expansion() {
    for (id, color, pt) in [("EMBALM", "white", None), ("ETERNALIZE", "black", Some(4))] {
        let a = w(&ex(id, json!({"cost": mana("{3}")})), 0);
        assert_eq!(a["functionsIn"], json!(["GRAVEYARD"]), "{id}");
        assert_eq!(a["timing"], "SORCERY", "{id}");
        assert_eq!(a["cost"][0], mana("{3}"), "{id}");
        assert_eq!(a["cost"][1]["cost"], "EXILE_FROM_ZONE", "{id}");
        assert_eq!(a["cost"][1]["zone"], "GRAVEYARD", "{id}");
        assert_eq!(a["cost"][1]["selector"], self_json(), "{id}");
        let token = &a["effect"][0];
        assert_eq!(token["op"], "CREATE_COPY_TOKEN", "{id}");
        assert_eq!(token["except"]["colors"], json!([color]), "{id}");
        assert_eq!(token["except"]["addSubtypes"], json!(["Zombie"]), "{id}");
        assert_eq!(token["except"]["noManaCost"], true, "{id}");
        assert_eq!(
            token["except"].get("power").cloned(),
            pt.map(Value::from),
            "{id}"
        );
    }
}

/// REQ-DSL-014; CR 702.113a, 702.113b: an alternative cost on the stack and a spell ability,
/// gated on the awaken cost, targeting a land you control.
#[test]
fn req_dsl_014_awaken_expansion() {
    let e = ex("AWAKEN", json!({"n": 3, "cost": mana("{4}{W}")}));
    let alt = w(&e, 0);
    assert_eq!(alt["functionsIn"], json!(["STACK"]));
    assert_eq!(alt["effects"][0]["kind"], "ALT_COST_GRANT");
    assert_eq!(alt["effects"][0]["cost"], json!([mana("{4}{W}")]));
    assert_eq!(alt["effects"][0]["keyword"], "AWAKEN");
    let spell = w(&e, 1);
    assert_eq!(
        spell["condition"]["lhs"],
        json!({"MEMORY": "costPaid.awaken"})
    );
    assert_eq!(spell["targets"][0]["slot"], 0);
    assert_eq!(
        spell["effect"][0],
        plus(json!({"ref": "TARGET", "slot": 0}), lit(3))
    );
    let c = &spell["effect"][1];
    assert_eq!(c["duration"]["kind"], "PERMANENT");
    let layers: Vec<&Value> = c["effects"]
        .as_array()
        .expect("effects")
        .iter()
        .map(|x| &x["layer"])
        .collect();
    assert_eq!(layers, [&json!("4"), &json!("6"), &json!("7b")]);
}

/// REQ-DSL-014; CR 702.117a: alternative cost on the stack only if you or a teammate cast
/// another spell this turn.
#[test]
fn req_dsl_014_surge_expansion() {
    let s = w(&ex("SURGE", json!({"cost": mana("{1}")})), 0);
    assert_eq!(s["functionsIn"], json!(["STACK"]));
    assert_eq!(s["effects"][0]["kind"], "ALT_COST_GRANT");
    assert_eq!(s["effects"][0]["cost"], json!([mana("{1}")]));
    assert_eq!(s["condition"]["op"], "OR");
    let text = s["condition"].to_string();
    assert!(
        text.contains("SPELLS_CAST_THIS_TURN") && text.contains("TEAMMATES"),
        "{text}"
    );
}

/// REQ-DSL-014; CR 702.119a, 702.119b, 702.119c: the alternative cost includes sacrificing a
/// creature (or a [quality] permanent); the reduction is the sacrificed mana value.
#[test]
fn req_dsl_014_emerge_expansion() {
    let e = ex("EMERGE", json!({"cost": mana("{5}{G}")}));
    let alt = w(&e, 0);
    assert_eq!(alt["functionsIn"], json!(["STACK"]));
    let cost = &alt["effects"][0]["cost"];
    assert_eq!(cost[0], mana("{5}{G}"));
    assert_eq!(cost[1]["cost"], "SACRIFICE");
    assert_eq!(
        cost[1]["selector"]["conditions"],
        json!([{"pred": "IS_CREATURE"}, yours()])
    );
    let red = w(&e, 1);
    assert_eq!(red["effects"][0]["kind"], "COST_REDUCTION");
    assert_eq!(red["effects"][0]["onlyWithAlternative"], "EMERGE");
    assert!(red["effects"][0]["genericAmount"].is_object());
    let artifact = json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}});
    let from = ex(
        "EMERGE",
        json!({"cost": mana("{5}{G}"), "quality": artifact.clone()}),
    );
    assert_eq!(
        w(&from, 0)["effects"][0]["cost"][1]["selector"]["conditions"],
        json!([{"pred": "IS_PERMANENT"}, artifact, yours()])
    );
    let by_ref = ex(
        "EMERGE",
        json!({"cost": mana("{1}"), "quality": {"ref": "TARGET", "slot": 0}}),
    );
    assert_eq!(
        w(&by_ref, 0)["effects"][0]["cost"][1]["selector"]["conditions"][1],
        json!({"pred": "SAME_AS", "ref": "TARGET", "slot": 0})
    );
}

/// REQ-DSL-014; CR 702.125a, 702.125c: {1} less per opponent, on the stack; two instances give
/// two reductions.
#[test]
fn req_dsl_014_undaunted_expansion() {
    let s = w(&ex("UNDAUNTED", Value::Null), 0);
    assert_eq!(s["functionsIn"], json!(["STACK"]));
    assert_eq!(s["effects"][0]["kind"], "COST_REDUCTION");
    assert_eq!(s["effects"][0]["genericPerOpponent"], 1);
    assert_eq!(s["effects"][0]["objects"], self_json());
}

/// REQ-DSL-014; CR 702.102a-d: a hand-zone cast permission for the fused split spell.
#[test]
fn req_dsl_014_fuse_expansion() {
    let s = w(&ex("FUSE", Value::Null), 0);
    assert_eq!(s["functionsIn"], json!(["HAND"]));
    let r = &s["effects"][0];
    assert_eq!(r["kind"], "CAST_PERMISSION");
    assert_eq!(r["from"], json!(["HAND"]));
    assert_eq!(r["castMode"], "FUSED");
    assert_eq!(r["combinedCost"], true);
    assert_eq!(r["resolveOrder"], json!(["LEFT", "RIGHT"]));
}

/// REQ-DSL-014; CR 702.127a: cast from a graveyard, only from a graveyard, exiled instead of
/// leaving the stack when cast from a graveyard.
#[test]
fn req_dsl_014_aftermath_expansion() {
    let e = ex("AFTERMATH", Value::Null);
    let p = w(&e, 0);
    assert_eq!(p["functionsIn"], json!(["GRAVEYARD"]));
    assert_eq!(p["effects"][0]["kind"], "CAST_PERMISSION");
    assert_eq!(p["effects"][0]["from"], json!(["GRAVEYARD"]));
    let q = w(&e, 1);
    assert_eq!(q["effects"][0]["kind"], "PROHIBITION");
    assert_eq!(q["effects"][0]["action"], "CAST");
    assert_eq!(q["effects"][0]["exceptFrom"], json!(["GRAVEYARD"]));
    let r = w(&e, 2);
    assert_eq!(r["match"]["event"], "ZONE_CHANGE");
    assert_eq!(
        r["match"]["filters"],
        json!({"from": "STACK", "castFrom": "GRAVEYARD"})
    );
    assert_eq!(r["replaceWith"][0]["set"], json!({"to": "EXILE"}));
}

/// REQ-DSL-014; CR 702.133a: cast from the graveyard (instant or sorcery) by discarding a card
/// as an additional cost; exiled instead of leaving the stack when jump-started.
#[test]
fn req_dsl_014_jump_start_expansion() {
    let e = ex("JUMP_START", Value::Null);
    let p = w(&e, 0);
    assert_eq!(p["functionsIn"], json!(["GRAVEYARD"]));
    assert_eq!(p["effects"][0]["spellTypes"], json!(["Instant", "Sorcery"]));
    let add = w(&e, 1);
    assert_eq!(add["effects"][0]["kind"], "ADDITIONAL_COST_REQUIRE");
    assert_eq!(add["effects"][0]["cost"][0]["cost"], "DISCARD");
    assert_eq!(
        add["effects"][0]["cost"][0]["selector"]["zones"],
        json!(["HAND"])
    );
    let r = w(&e, 2);
    assert_eq!(
        r["condition"]["lhs"],
        json!({"MEMORY": "costPaid.jump_start"})
    );
    assert_eq!(r["match"]["filters"], json!({"from": "STACK"}));
    assert_eq!(r["replaceWith"][0]["set"], json!({"to": "EXILE"}));
}

/// REQ-DSL-014; CR 702.104a, 702.104b: as it enters, a chosen opponent may add N +1/+1
/// counters; whether it was paid is remembered.
#[test]
fn req_dsl_014_tribute_expansion() {
    let r = w(&ex("TRIBUTE", json!({"n": 3})), 0);
    assert_eq!(
        r["match"],
        json!({"event": "ENTERS", "affected": self_json()})
    );
    assert_eq!(r["optional"], true);
    assert_eq!(
        r["replaceWith"],
        json!([{"op": "MODIFY_EVENT", "set": {"counterKind": "+1/+1", "counterCount": 3,
               "chooseOpponent": true, "decidedBy": "CHOSEN_OPPONENT",
               "remember": "tribute.paid"}}])
    );
}

/// REQ-DSL-014; CR 702.136a, 702.136b: may enter with a +1/+1 counter; otherwise haste, keyed
/// per instance.
#[test]
fn req_dsl_014_riot_expansion() {
    let e = ex("RIOT", Value::Null);
    let r = w(&e, 0);
    assert_eq!(r["optional"], true);
    let key = format!("riot.counter.{CARD}.a0.k0");
    assert_eq!(
        r["replaceWith"][0]["set"],
        json!({"counterKind": "+1/+1", "counterCount": 1, "remember": key})
    );
    let s = w(&e, 1);
    assert_eq!(s["condition"]["lhs"], json!({"MEMORY": key}));
    assert_eq!(s["effects"][0]["layer"], "6");
    assert_eq!(s["effects"][0]["modification"]["keyword"], "HASTE");
    let mut second = kw(CARD, "RIOT", Value::Null);
    second.base.ability_id = format!("{CARD}.a1");
    let other = reg().expand(&second).expect("expand");
    assert_ne!(
        w(&other, 1)["condition"],
        s["condition"],
        "each instance separately"
    );
}

/// REQ-DSL-014; CR 702.131a, 702.131b, 702.131c: a spell ability and a battlefield static
/// giving the city's blessing at ten permanents.
#[test]
fn req_dsl_014_ascend_expansion() {
    let e = ex("ASCEND", Value::Null);
    let sp = w(&e, 0);
    let iff = &sp["effect"][0];
    assert_eq!(iff["op"], "IF");
    assert_eq!(iff["cond"]["rhs"], lit(10));
    assert_eq!(iff["then"][0]["kind"], "citysBlessing");
    assert_eq!(iff["then"][0]["to"], json!({"ref": "CONTROLLER"}));
    let st = w(&e, 1);
    assert_eq!(st["functionsIn"], json!(["BATTLEFIELD"]));
    assert_eq!(st["effects"][0]["kind"], "SBA_RULE");
    assert_eq!(st["effects"][0]["threshold"], 10);
}

// =============================================================================================
// (c) Parameter errors
// =============================================================================================

/// REQ-DSL-014; R12: a missing required param is MissingParam; an undeclared one is
/// UnknownParam; for every macro.
#[test]
fn req_dsl_014_ext_c_missing_and_unknown_params() {
    for t in TABLE {
        for (name, _, required) in t.params.iter().filter(|p| p.2) {
            let mut params = valid(t.id);
            if let Value::Object(m) = &mut params {
                m.remove(*name);
            }
            assert!(*required);
            assert_eq!(
                err(t.id, params),
                KeywordError::MissingParam {
                    keyword: t.id.to_owned(),
                    param: (*name).to_owned()
                },
                "{}",
                t.id
            );
        }
        let mut extra = match valid(t.id) {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        extra.insert("zzz".to_owned(), json!(1));
        assert_eq!(
            err(t.id, Value::Object(extra)),
            KeywordError::UnknownParam {
                keyword: t.id.to_owned(),
                param: "zzz".to_owned()
            },
            "{}",
            t.id
        );
        if t.params.is_empty() {
            assert_eq!(ex(t.id, json!({})), ex(t.id, Value::Null), "{}", t.id);
        }
    }
}

/// REQ-DSL-014; R12: `n` must be an integer from 1 to 2^53 - 1, anything else BadParam "n".
#[test]
fn req_dsl_014_ext_c_bad_n() {
    for id in [
        "TRIBUTE",
        "RENOWN",
        "AWAKEN",
        "CREW",
        "FABRICATE",
        "AFTERLIFE",
    ] {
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
            let mut p = valid(id);
            p["n"] = bad.clone();
            let e = err(id, p);
            assert!(is_bad(&e, "n"), "{id} n={bad}: {e:?}");
        }
        let mut max = valid(id);
        max["n"] = json!(9_007_199_254_740_991_u64);
        assert!(reg().expand(&kw(CARD, id, max)).is_ok(), "{id}: 2^53 - 1");
    }
}

/// REQ-DSL-014; R12: `cost` must be one CostAST object or a non-empty array of them, anything
/// else BadParam "cost".
#[test]
fn req_dsl_014_ext_c_bad_cost() {
    for id in [
        "OUTLAST",
        "AWAKEN",
        "SURGE",
        "EMERGE",
        "EMBALM",
        "ETERNALIZE",
    ] {
        for bad in [
            json!(true),
            json!("{2}"),
            json!(1),
            json!(null),
            json!([]),
            json!({}),
            json!([1]),
            json!([null]),
            json!({"cost": "NOT_A_COST"}),
            json!([{"cost": "NOT_A_COST"}]),
            json!({"cost": "PAY_LIFE", "amount": {"LITERAL": 1.5}}),
            json!({"type": "PAY_LIFE", "amount": 3}),
        ] {
            let mut p = valid(id);
            p["cost"] = bad.clone();
            let e = err(id, p);
            assert!(is_bad(&e, "cost"), "{id} cost={bad}: {e:?}");
        }
    }
}

/// REQ-DSL-014; R12; CR 702.119b: emerge's `quality` must be an ObjectSelectorAST naming
/// permanents: no count, ordering or other zone, and a filter needs a predicate.
#[test]
fn req_dsl_014_emerge_bad_quality() {
    for bad in [
        json!(null),
        json!("Artifact"),
        json!(1),
        json!([]),
        json!({}),
        json!({"pred": "NO_SUCH_PREDICATE"}),
        json!({"zones": ["GRAVEYARD"], "pred": "IS_CREATURE"}),
        json!({"zones": ["BATTLEFIELD"]}),
        json!({"pred": "IS_CREATURE", "count": {"LITERAL": 1}}),
        json!({"pred": "IS_CREATURE", "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}}),
    ] {
        let e = err(
            "EMERGE",
            json!({"cost": mana("{1}"), "quality": bad.clone()}),
        );
        assert!(is_bad(&e, "quality"), "quality={bad}: {e:?}");
    }
    assert!(
        reg()
            .expand(&kw(
                CARD,
                "EMERGE",
                json!({"cost": mana("{1}"), "quality": {"zones": ["BATTLEFIELD"], "pred": "IS_LAND"}})
            ))
            .is_ok()
    );
}

// =============================================================================================
// (d) Multiplicity
// =============================================================================================

/// REQ-DSL-014; CR 113.2c, 702.101b, 702.105b, 702.112c, 702.115b, 702.116b, 702.121b, 702.123b,
/// 702.125c, 702.135b, 702.136b: two identical instances of every (Independent) macro give two
/// ability sets, in input order.
#[test]
fn req_dsl_014_ext_c_two_instances_both_apply() {
    let r = reg();
    for t in TABLE {
        let first = kw(CARD, t.id, valid(t.id));
        let mut second = kw(CARD, t.id, valid(t.id));
        second.base.ability_id = format!("{CARD}.a1");
        let one = r.expand(&first).expect("one");
        let two = r.expand_all(&[first, second]).expect("two");
        let n = one.abilities.len();
        assert_eq!(two.abilities.len(), 2 * n, "{}", t.id);
        let mut want: Vec<String> = (0..n).map(|i| format!("{CARD}.a0.k{i}")).collect();
        want.extend((0..n).map(|i| format!("{CARD}.a1.k{i}")));
        assert_eq!(
            two.abilities.iter().map(ability_id).collect::<Vec<_>>(),
            want,
            "{}",
            t.id
        );
    }
}

/// REQ-DSL-014: the instance's own base members (condition, functionsIn) are kept or narrowed
/// to the CR's zone, never dropped silently: a carried condition is ANDed in.
#[test]
fn req_dsl_014_surge_keeps_instance_condition() {
    let mut k = kw(CARD, "SURGE", json!({"cost": mana("{1}")}));
    k.base.condition = Some(fineprint_dsl::expr::PredicateAST::IsCreature);
    let e = reg().expand(&k).expect("expand");
    let c = &w(&e, 0)["condition"];
    assert_eq!(c["op"], "AND");
    assert_eq!(c["conditions"][0], json!({"pred": "IS_CREATURE"}));
}

// =============================================================================================
// (f) Property tests
// =============================================================================================

/// An index below `n` (n > 0).
fn idx(rng: &mut SplitMix64, n: usize) -> usize {
    usize::try_from(rng.next_u64() % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
}

/// A random JSON value of bounded depth.
fn hostile(rng: &mut SplitMix64, depth: u32) -> Value {
    let pick = if depth == 0 { idx(rng, 7) } else { idx(rng, 9) };
    match pick {
        0 => Value::Null,
        1 => json!(rng.next_u64().is_multiple_of(2)),
        2 => json!(rng.next_u64()),
        3 => json!(-i64::try_from(rng.next_u64() >> 2).unwrap_or(0)),
        4 => serde_json::from_str(&format!("{}.5", rng.next_u64() >> 40)).unwrap_or(Value::Null),
        5 => json!(
            [
                "n",
                "cost",
                "PAY_MANA",
                "{2}",
                "pred",
                "ref",
                "SELF",
                "IS_CREATURE",
                ""
            ][idx(rng, 9)]
        ),
        6 => json!(1 + rng.next_u64() % 5),
        7 => Value::Array((0..idx(rng, 4)).map(|_| hostile(rng, depth - 1)).collect()),
        _ => {
            let keys = ["n", "cost", "quality", "mana", "pred", "ref", "zones", "x"];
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

/// REQ-DSL-014; R3; R12: seeded random params (hostile shapes, huge numbers, nesting) for every
/// macro never panic; every expansion is deterministic (twice equal, errors included) and every
/// accepted one round-trips. Deep nesting is refused, not overflowed.
#[test]
fn property_ext_c_hostile_params_never_panic_and_are_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x0076_0c03);
    for i in 0..4000 {
        let id = EXT_C_IDS[i % EXT_C_IDS.len()];
        let params = if rng.next_u64().is_multiple_of(4) {
            let mut v = valid(id);
            if let Value::Object(m) = &mut v {
                let key = ["n", "cost", "quality"][idx(&mut rng, 3)].to_owned();
                m.insert(key, hostile(&mut rng, 3));
            }
            v
        } else {
            hostile(&mut rng, 4)
        };
        let k = kw(CARD, id, params);
        let first = r.expand(&k);
        assert_eq!(r.expand(&k), first, "{id}: deterministic");
        if let Ok(e) = &first {
            round_trip(e);
        }
    }
    let mut deep = json!({"pred": "IS_CREATURE"});
    for _ in 0..300 {
        deep = json!({"op": "NOT", "condition": deep});
    }
    let e = r.expand(&kw(
        CARD,
        "EMERGE",
        json!({"cost": mana("{1}"), "quality": deep}),
    ));
    assert!(matches!(e, Err(ref x) if is_bad(x, "quality")), "{e:?}");
    let mut deep_cost = mana("{1}");
    for _ in 0..300 {
        deep_cost = json!({"cost": "COMPOSITE", "costs": [deep_cost]});
    }
    let e = r.expand(&kw(CARD, "OUTLAST", json!({"cost": deep_cost})));
    assert!(
        e.is_ok() || matches!(e, Err(ref x) if is_bad(x, "cost")),
        "{e:?}"
    );
}

/// REQ-DSL-014; R3; CR 113.2c: random sequences of valid instances expand in input order with
/// sequential `.kN` ids per instance, deterministically.
#[test]
fn property_ext_c_sequences_in_order_and_deterministic() {
    let r = reg();
    let mut rng = SplitMix64::new(0x7600_0c3a);
    for _ in 0..300 {
        let len = idx(&mut rng, 6);
        let ks: Vec<_> = (0..len)
            .map(|i| {
                let id = EXT_C_IDS[idx(&mut rng, EXT_C_IDS.len())];
                let mut k = kw(CARD, id, valid(id));
                k.base.ability_id = format!("{CARD}.a{i}");
                k
            })
            .collect();
        let all = r.expand_all(&ks).expect("expand_all");
        assert_eq!(r.expand_all(&ks).expect("again"), all);
        let mut want = Vec::new();
        for k in &ks {
            let one = r.expand(k).expect("expand");
            want.extend((0..one.abilities.len()).map(|n| format!("{}.k{n}", k.base.ability_id)));
        }
        assert_eq!(
            all.abilities.iter().map(ability_id).collect::<Vec<_>>(),
            want
        );
        assert_eq!(all.facts, KeywordFacts::default());
    }
}
