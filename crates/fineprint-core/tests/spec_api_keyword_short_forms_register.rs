// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Registration of the short forms of keyword parameters: the status of the long form, the hash
//! and the content of the definition as it was written, and no panic for malformed ones
//! (REQ-ING-008, REQ-ING-010a, REQ-DSL-014; issue #450). Black-box: public engine API and DSL
//! JSON only; synthetic cards.

#[path = "spec_api_keyword_short_forms_support.rs"]
#[macro_use]
mod support;

use std::panic::{AssertUnwindSafe, catch_unwind};

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::support::smoke::plan;
use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::canonical::MAX_DEPTH;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};
use serde_json::{Value, json};
use support::leads::*;
use support::*;

fn costs(cost: Value) -> Value {
    json!({ "cost": cost })
}
fn suspended(cost: Value) -> Value {
    json!({"n": 2, "cost": cost})
}
/// Keyword, long form and short forms.
fn table() -> Vec<(&'static str, Value, Vec<Value>)> {
    let (text, single, listed) = (|| json!("{2}"), || one("{2}"), || list("{2}"));
    let special = |cost: Value| json!({"cost": cost, "luminary": true});
    vec![
        (
            "ENCHANT",
            json!({"object": {"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"}}),
            vec![json!({"what": "CREATURE"})],
        ),
        ("EQUIP", costs(listed()), vec![costs(text())]),
        ("EQUIP", special(listed()), vec![special(text())]),
        (
            "PLOT",
            costs(listed()),
            vec![costs(text()), costs(single())],
        ),
        (
            "DISGUISE",
            costs(listed()),
            vec![costs(text()), costs(single())],
        ),
        ("FORETELL", costs(listed()), vec![costs(text())]),
        (
            "MORPH",
            costs(single()),
            vec![costs(text()), costs(listed())],
        ),
        (
            "SUSPEND",
            suspended(single()),
            vec![suspended(text()), suspended(listed())],
        ),
    ]
}
fn kind(word: &str) -> (&'static str, &'static [&'static str]) {
    match word {
        "ENCHANT" => ("Enchantment", &["Aura"]),
        "EQUIP" => ("Artifact", &["Equipment"]),
        _ => ("Creature", &["Elf"]),
    }
}
fn holder(word: &str, abilities: Value) -> CardDefinitionDSL {
    let (card_type, subtypes) = kind(word);
    card(PROBE, card_type, subtypes, "{5}", abilities)
}
/// The ways a definition can have the keyword.
fn definitions(word: &str, params: &Value) -> Vec<(&'static str, CardDefinitionDSL)> {
    let own = || within("BATTLEFIELD", has_type(kind(word).0));
    let resolved = |m: Value| activated("run", json!([mana("{0}")]), for_good(own(), m));
    let fixed_by = |m: Value| {
        let effect = json!([{"type": "CHAR", "layer": "6", "affected": own(), "modification": m}]);
        fixed("grant", effect)
    };
    let artifact = |ability: Value| card(PROBE, "Artifact", &[], "{1}", json!([ability]));
    vec![
        (
            "printed",
            holder(word, json!([keyword("k", word, params.clone())])),
        ),
        (
            "static keyword",
            artifact(fixed_by(add_keyword(word, params))),
        ),
        (
            "static ability",
            artifact(fixed_by(add_ability(word, params))),
        ),
        (
            "resolved keyword",
            artifact(resolved(add_keyword(word, params))),
        ),
        (
            "resolved ability",
            artifact(resolved(add_ability(word, params))),
        ),
    ]
}
fn engine_with(d: &CardDefinitionDSL) -> RulesEngine {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![d.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    assert_eq!(report.accepted, [PROBE]);
    engine
}
fn support_of(engine: &RulesEngine) -> (SupportStatus, Vec<String>) {
    let status = engine.card_definition(PROBE).unwrap().support_status;
    let report = engine.get_card_support_report().into_iter();
    let faults = report.filter(|r| r.card_def_id == PROBE);
    (status, faults.flat_map(|r| r.faults).collect())
}
fn assert_none(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// Status.

/// REQ-ING-008, REQ-ING-010a, REQ-DSL-014, CR 702.5a, 702.6a, 702.37a, 702.62a, 702.143a,
/// 702.168a, 702.170a: a definition with a short form, printed or granted, is accepted and
/// AUTO_PARSED without faults, like the one with the long form.
#[test]
fn req_ing_008_010a_short_forms_are_auto_parsed() {
    let mut failures = vec![];
    for (word, long, shorts) in table() {
        for (how, d) in definitions(word, &long) {
            let got = support_of(&engine_with(&d));
            assert_eq!(
                got,
                (SupportStatus::AutoParsed, vec![]),
                "control {word} {how} {long}"
            );
        }
        for short in shorts {
            for (how, d) in definitions(word, &short) {
                let got = support_of(&engine_with(&d));
                if got != (SupportStatus::AutoParsed, vec![]) {
                    failures.push(format!("{word} {how} {short}: {got:?}"));
                }
            }
        }
    }
    assert_none(&failures);
}

/// REQ-ING-007, REQ-ING-008: a client override that writes a short form is accepted with the
/// origin of an override, like the long form, and is never VERIFIED.
#[test]
fn req_ing_008_short_forms_in_overrides() {
    let submit = |word: &str, params: &Value| {
        let old = holder(word, json!([]));
        let mut engine = engine_with(&old);
        let ability = json!([keyword("k", word, params.clone())]);
        let new = holder(word, ability);
        let report = engine.register_card_overrides(vec![CardOverride {
            source_id: PROBE.into(),
            rules_text_hash: old.source.rules_text_hash.clone(),
            override_source: None,
            change: Change::Definition(Box::new(new)),
            tests: vec![],
        }]);
        let refused: Vec<String> = report.rejected.into_iter().map(|r| r.reason).collect();
        let d = engine.card_definition(PROBE).unwrap();
        let kept = serde_json::to_value(&d.faces[0].abilities).unwrap();
        let hash = d.verify_hash().is_ok();
        (
            refused,
            d.support_status,
            format!("{:?}", d.source.origin),
            hash,
            kept,
        )
    };
    let mut failures = vec![];
    for (word, long, shorts) in table() {
        let control = submit(word, &long);
        assert!(control.0.is_empty(), "control {word} {long}: {control:?}");
        assert_ne!(control.1, SupportStatus::Verified);
        assert!(
            control.2.contains("ClientOverride"),
            "{word}: {}",
            control.2
        );
        assert!(control.3);
        assert_eq!(control.4[0]["params"], long);
        for short in shorts {
            let got = submit(word, &short);
            let same = (&got.0, got.1, &got.2, got.3) == (&control.0, control.1, &control.2, true);
            if !same || got.4[0]["params"] != short {
                failures.push(format!("{word} {short}: {got:?}"));
            }
        }
    }
    assert_none(&failures);
}

// ---------------------------------------------------------------------------------------------
// The stored definition.

/// REQ-ING-008, REQ-DSL-014: nothing rewrites a definition with a short form. Its hash is the one
/// of the form as it was written, differs from the one of the long form, and verifies: after
/// registration, in the match and in a restored match.
#[test]
fn req_ing_008_definition_is_stored_as_written() {
    let mut failures = vec![];
    for (word, long, shorts) in table() {
        for params in shorts.into_iter().chain([long.clone()]) {
            let of_long = definitions(word, &long);
            for ((how, d), (_, long_one)) in definitions(word, &params).into_iter().zip(of_long) {
                let what = format!("{word} {how} {params}");
                let differs = d.definition_hash != long_one.definition_hash;
                assert_eq!(differs, params != long, "{what}");
                let hash = d.definition_hash.clone();
                let written = serde_json::to_value(&d.faces).unwrap();
                let intact = |engine: &RulesEngine, when: &str| {
                    let kept = engine.card_definition(PROBE).unwrap();
                    assert_eq!(kept.definition_hash, hash, "{what}, {when}");
                    assert!(kept.verify_hash().is_ok(), "{what}, {when}");
                    let faces = serde_json::to_value(&kept.faces).unwrap();
                    assert_eq!(faces, written, "{what}, {when}");
                };
                let engine = engine_with(&d);
                let registered = &engine.card_definition(PROBE).unwrap().definition_hash;
                if *registered != hash {
                    failures.push(format!("{what}: {registered}, not {hash}"));
                    continue;
                }
                intact(&engine, "registered");
                let mut t = open_game(vec![d.clone()]);
                let it = in_hand(&mut t, PROBE);
                intact(&t.engine, "in a match");
                assert_eq!(
                    object(&t, it)["definitionHash"],
                    json!(format!("sha256:{hash}")),
                    "{what}"
                );
                t.session = t.restored();
                intact(&t.engine, "restored");
                assert_eq!(
                    object(&t, it)["definitionHash"],
                    json!(format!("sha256:{hash}")),
                    "{what}"
                );
            }
        }
    }
    assert_none(&failures);
}

// ---------------------------------------------------------------------------------------------
// Malformed forms.

/// Registers `d` alone: `None` if anything panicked, else status and faults. A definition with a
/// faulty keyword is accepted and UNSUPPORTED, not rejected.
fn register(d: &CardDefinitionDSL) -> Option<(SupportStatus, Vec<String>)> {
    catch_unwind(AssertUnwindSafe(|| support_of(&engine_with(d)))).ok()
}
/// The content of `d` is stored as it was written, under a hash that verifies. The status is part
/// of the definition, so the hash is the written one exactly when the status is.
fn assert_kept(engine: &RulesEngine, d: &CardDefinitionDSL, what: &str) {
    let kept = engine.card_definition(PROBE).unwrap();
    let faces = |d: &CardDefinitionDSL| serde_json::to_value(&d.faces).unwrap();
    assert_eq!(faces(kept), faces(d), "{what}");
    assert!(kept.verify_hash().is_ok(), "{what}");
    let same_status = kept.support_status == d.support_status;
    assert_eq!(
        kept.definition_hash == d.definition_hash,
        same_status,
        "{what}"
    );
}
fn deep(levels: usize) -> Value {
    (0..levels).fold(json!("{2}"), |v, _| json!([v]))
}
/// Costs that nothing can read.
fn bad_costs() -> Vec<Value> {
    vec![
        json!(""),
        json!(" "),
        json!("2"),
        json!(" {2} "),
        json!("{2} {2}"),
        json!(["{2}"]),
        json!("{4294967296}"),
        json!("?"),
        json!("two"),
        json!("{"),
        json!("{2"),
        json!("{}"),
        json!("{Q9}"),
        json!("{2}}"),
        json!("{-1}"),
        json!("{99999999999999999999999999}"),
        json!("v\u{f6}l\u{0}"),
        json!("{".repeat(2000)),
        json!("x".repeat(2000)),
        json!(2),
        json!(-1),
        json!(true),
        json!({}),
        json!([]),
        json!([[]]),
        json!([[mana("{2}")]]),
        json!([1, 2]),
        json!(["?"]),
        deep(40),
        json!(vec![json!("?"); 500]),
        json!({"cost": "PAY_MANA"}),
        json!({"cost": "PAY_MANA", "mana": "?"}),
        json!({"cost": "NO_SUCH_COST", "mana": "{2}"}),
        json!([mana("{2}"), 5]),
    ]
}
const COST_KEYWORDS: [&str; 6] = ["EQUIP", "PLOT", "DISGUISE", "FORETELL", "MORPH", "SUSPEND"];
fn with_cost(word: &str, cost: Value) -> Value {
    if word == "SUSPEND" {
        suspended(cost)
    } else {
        costs(cost)
    }
}
/// Every definition with these parameters is registered as UNSUPPORTED, with a fault that names
/// the keyword.
fn refusals(word: &str, params: &Value, failures: &mut Vec<String>) {
    for (how, d) in definitions(word, params) {
        let shown: String = params.to_string().chars().take(80).collect();
        match register(&d) {
            Some((SupportStatus::Unsupported, faults))
                if faults.iter().any(|f| f.contains(word)) => {}
            other => failures.push(format!("{word} {how} {shown}: {other:?}")),
        }
    }
}

/// REQ-ING-008, REQ-DSL-014: a cost that is no cost is refused in every keyword, printed and
/// granted, without a panic.
#[test]
fn req_ing_008_malformed_costs_are_refused() {
    let mut failures = vec![];
    for word in COST_KEYWORDS {
        for cost in bad_costs() {
            refusals(word, &with_cost(word, cost), &mut failures);
        }
        // Without a cost at all.
        let nothing = if word == "SUSPEND" {
            json!({"n": 2})
        } else {
            json!({})
        };
        refusals(word, &nothing, &mut failures);
    }
    assert_none(&failures);
}

/// REQ-ING-008, REQ-DSL-014, CR 702.5a: a `what` that is not the word "CREATURE", or that
/// comes with an `object` or an unknown parameter, is refused.
#[test]
fn req_ing_008_malformed_enchant_is_refused() {
    let mut failures = vec![];
    for what in [
        json!("LAND"),
        json!("creature"),
        json!("CREATURE "),
        json!(""),
        json!("C".repeat(2000)),
        json!(1),
        json!(true),
        json!(["CREATURE"]),
        json!({"what": "CREATURE"}),
        json!(vec![json!("CREATURE"); 500]),
        deep(40),
    ] {
        refusals("ENCHANT", &json!({"what": what}), &mut failures);
    }
    let creature = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    for params in [
        json!({}),
        // Both forms at once, though each would be right alone.
        json!({"what": "CREATURE", "object": creature}),
        json!({"what": "CREATURE", "object": {"player": true}}),
        json!({"what": "LAND", "object": creature}),
        json!({"what": "CREATURE", "object": 5}),
        json!({"what": "CREATURE", "extra": 1}),
    ] {
        refusals("ENCHANT", &params, &mut failures);
    }
    assert_none(&failures);
}

/// REQ-ING-008: null and fractions are no DSL values at all: the loader refuses the definition,
/// in every parameter, with an error and without a panic.
#[test]
fn req_ing_008_null_and_fractions_are_refused_by_the_loader() {
    for (word, long, _) in table() {
        let d = holder(word, json!([keyword("k", word, long)]));
        let written = serde_json::to_value(&d).unwrap();
        let load = |v: &Value| CardDefinitionDSL::from_json(v.to_string().as_bytes());
        assert!(load(&written).is_ok(), "control {word}");
        for key in ["cost", "what"] {
            for bad in [Value::Null, json!(1.5), json!([null]), json!({"mana": 0.5})] {
                let mut edited = written.clone();
                edited["faces"][0]["abilities"][0]["params"][key] = bad.clone();
                let error = load(&edited).expect_err("refused").to_string();
                assert!(!error.contains("hash"), "{word} {key}: {bad}: {error}");
            }
        }
    }
}

/// REQ-ING-008: forms whose meaning no requirement settles: no panic, the same decision every time, and the
/// definition is kept as written.
#[test]
fn req_ing_008_unsettled_forms_do_not_panic() {
    let mut cases = vec![
        ("WARD", costs(json!("{2}"))),
        ("EQUIP", json!({"cost": "{2}", "luminary": "yes"})),
        ("EQUIP", json!({"cost": "{2}", "extra": [1]})),
        ("MORPH", json!({"cost": "{2}", "megamorph": 3})),
        ("SUSPEND", json!({"n": "x", "cost": "{2}"})),
        ("SUSPEND", json!({"n": 0, "cost": "{2}"})),
        ("SUSPEND", json!({"cost": "{2}"})),
    ];
    for word in COST_KEYWORDS {
        for cost in [
            json!("{X}"),
            json!("{0}"),
            json!("{G}{G/U}{C}"),
            json!("{1}".repeat(1000)),
            one("{2}"),
            json!([mana("{1}"), mana("{1}")]),
            json!([mana("{1}"), {"cost": "PAY_LIFE", "amount": lit(1)}]),
            json!(vec![mana("{1}"); 300]),
        ] {
            cases.push((word, with_cost(word, cost)));
        }
    }
    for (word, params) in cases {
        for (how, d) in definitions(word, &params) {
            let shown: String = params.to_string().chars().take(120).collect();
            let first = register(&d);
            assert!(first.is_some(), "{word} {how} {shown}: panicked");
            assert_eq!(register(&d), first, "{word} {how} {shown}");
            let (status, faults) = first.unwrap();
            assert_ne!(status, SupportStatus::Verified);
            assert_eq!(
                status == SupportStatus::Unsupported,
                !faults.is_empty(),
                "{shown}"
            );
            assert_kept(&engine_with(&d), &d, &shown);
        }
    }
}

/// xorshift with a fixed seed (R3).
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
    fn text(&mut self) -> String {
        if self.below(3) == 0 {
            return ["{2}", "{X}", "{1}{G}"][self.below(3)].into();
        }
        const PIECES: [&str; 18] = [
            "{",
            "}",
            "2",
            "{2}",
            "{X}",
            "{G}",
            "W",
            "/",
            "{W/U}",
            "{2/W}",
            "{G/P}",
            " ",
            "-",
            "CREATURE",
            "\u{0}",
            "\u{1F600}",
            "{S}",
            "99999999999",
        ];
        (0..self.below(7))
            .map(|_| PIECES[self.below(PIECES.len())])
            .collect()
    }
    fn value(&mut self, depth: usize) -> Value {
        match self.below(if depth == 0 { 6 } else { 10 }) {
            0 => json!([]),
            1 => json!(self.below(5)),
            2 => json!(-(self.below(100) as i64)),
            3 => json!(self.below(2) == 0),
            4 | 5 => json!(self.text()),
            6 => mana(&self.text()),
            7 => json!([mana(&self.text())]),
            8 => (0..self.below(4)).map(|_| self.value(depth - 1)).collect(),
            _ => {
                let keys = ["cost", "mana", "zones", "pred", "player", "what"];
                let n = self.below(3);
                let mut out = json!({});
                for _ in 0..n {
                    out[keys[self.below(keys.len())]] = self.value(depth - 1);
                }
                out
            }
        }
    }
}

/// REQ-ING-008, REQ-DSL-014: 400 random parameter objects, seeded. Registration never panics,
/// decides the same twice, stores what was written and names a fault exactly when it refuses.
/// What it accepts can be put into a match, asked for its actions, saved and restored.
#[test]
fn req_ing_008_random_parameters_do_not_panic() {
    let mut rng = Rng(0x0450_5EED);
    let names = [
        "ENCHANT", "EQUIP", "PLOT", "DISGUISE", "FORETELL", "MORPH", "SUSPEND",
    ];
    let mut accepted = 0;
    for i in 0..400 {
        let word = names[i % names.len()];
        let mut params = json!({});
        for key in ["cost", "what", "object", "n", "luminary", "megamorph"] {
            let wanted = match (key, word) {
                ("cost", _) | ("n", "SUSPEND") | ("what", "ENCHANT") => true,
                _ => rng.below(8) == 0,
            };
            if wanted {
                params[key] = rng.value(3);
            }
        }
        if word == "SUSPEND" && rng.below(2) == 0 {
            params["n"] = json!(2);
        }
        let all = definitions(word, &params);
        let (how, d) = &all[rng.below(all.len())];
        let what = format!("{i} {word} {how} {params}");
        let first = register(d).unwrap_or_else(|| panic!("{what}: panicked"));
        assert_eq!(register(d).as_ref(), Some(&first), "{what}");
        let (status, faults) = first;
        assert_eq!(
            status == SupportStatus::Unsupported,
            !faults.is_empty(),
            "{what}"
        );
        assert_ne!(status, SupportStatus::Verified, "{what}");
        assert_kept(&engine_with(d), d, &what);
        if status == SupportStatus::AutoParsed {
            accepted += 1;
        }
        // An UNSUPPORTED card can be put into a match too, under the `Warn` policy.
        let played = catch_unwind(AssertUnwindSafe(|| {
            let mut t = open_game(vec![d.clone()]);
            in_hand(&mut t, PROBE);
            // An Aura that enchants nothing does not stay on the battlefield (CR 704.5m).
            if (word, *how) != ("ENCHANT", "printed") {
                field(&mut t, PROBE);
            }
            pool(&mut t, units(9, &[]));
            let seen = |t: &Table| (t.view()["stateHash"].clone(), actions(t));
            let before = seen(&t);
            t.session = t.restored();
            assert_eq!(seen(&t), before);
        }));
        assert!(played.is_ok(), "{what}: in a match");
    }
    assert!(
        accepted >= 10,
        "the sample has valid parameters too: {accepted}"
    );
}

/// REQ-ING-008, R12, issue #450: a cost nested far beyond what a definition may have is refused
/// on every route, and the deepest one that a definition may have is registered, all on a small
/// stack. The deep value is moved, never cloned or passed to `json!`, which would recurse in the
/// test itself.
#[test]
fn req_ing_008_deep_parameters_are_refused_on_a_small_stack() {
    fn nested(levels: usize) -> Value {
        (0..levels).fold(json!("{2}"), |v, _| Value::Array(vec![v]))
    }
    /// `good` with the cost of its keyword nested `levels` deep.
    fn deepened(good: &CardDefinitionDSL, levels: usize) -> CardDefinitionDSL {
        let mut d = good.clone();
        let AbilityAST::Keyword(k) = &mut d.faces[0].abilities[0] else {
            panic!("a keyword ability");
        };
        let params = k.params.as_mut().expect("parameters");
        params.insert("cost".to_owned(), nested(levels));
        d
    }
    fn assert_too_deep(reasons: Vec<String>, what: &str) {
        assert_eq!(reasons.len(), 1, "{what}: {reasons:?}");
        assert!(
            reasons[0].contains("nested deeper than"),
            "{what}: {reasons:?}"
        );
    }
    fn check(word: &str) {
        let long = table()
            .into_iter()
            .find(|(w, ..)| *w == word)
            .map_or_else(|| costs(list("{2}")), |(_, long, _)| long);
        let good = holder(word, json!([keyword("k", word, long.clone())]));
        let levels = 5_000;

        // As a value.
        let mut engine = RulesEngine::new();
        let report = engine.register_card_definitions(vec![deepened(&good, levels)]);
        assert!(report.accepted.is_empty(), "{word}: {report:?}");
        let reasons = report.rejected.into_iter().map(|r| r.reason).collect();
        assert_too_deep(reasons, word);
        assert!(engine.card_definition(PROBE).is_none(), "{word}");

        // As an override of the registered valid definition.
        let mut engine = engine_with(&good);
        let written = |engine: &RulesEngine| {
            let d = engine.card_definition(PROBE).unwrap();
            let faces = serde_json::to_value(&d.faces).unwrap();
            (d.definition_hash.clone(), faces)
        };
        let before = written(&engine);
        let ability = deepened(&good, levels).faces.remove(0).abilities.remove(0);
        for change in [
            Change::Definition(Box::new(deepened(&good, levels))),
            Change::Ability(Selector::Id("k".into()), Box::new(ability)),
        ] {
            let report = engine.register_card_overrides(vec![CardOverride {
                source_id: PROBE.into(),
                rules_text_hash: good.source.rules_text_hash.clone(),
                override_source: None,
                change,
                tests: vec![],
            }]);
            let reasons = report.rejected.into_iter().map(|r| r.reason).collect();
            assert_too_deep(reasons, word);
            assert_eq!(written(&engine), before, "{word}");
        }

        // As JSON text.
        let text = serde_json::to_string(&good).unwrap();
        let cost = serde_json::to_string(&long["cost"]).unwrap();
        let at = format!("\"cost\":{cost}");
        assert!(text.contains(&at), "{word}: {text}");
        let deep = format!(
            "\"cost\":{}\"{{2}}\"{}",
            "[".repeat(levels),
            "]".repeat(levels)
        );
        let error = CardDefinitionDSL::from_json(text.replace(&at, &deep).as_bytes())
            .expect_err(word)
            .to_string();
        assert!(error.contains("recursion limit"), "{word}: {error}");

        // The deepest cost that a definition may have.
        let deepest = (1..=MAX_DEPTH)
            .rev()
            .find_map(|n| deepened(&good, n).seal().ok().map(|d| (n, d)));
        let (n, d) = deepest.expect("some depth can be sealed");
        assert!(n > 100, "{word}: {n}");
        assert!(deepened(&good, n + 1).seal().is_err(), "{word}: {n}");
        let engine = engine_with(&d);
        assert_eq!(support_of(&engine).0, SupportStatus::Unsupported, "{word}");
    }
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            for word in [
                "MORPH", "SUSPEND", "PLOT", "DISGUISE", "FORETELL", "EQUIP", "WARD",
            ] {
                check(word);
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

/// REQ-ING-008, R12, issue #450: `support::smoke::plan` is public and takes a definition without
/// checking its hash, so a caller's own parameters of any depth reach the expansion. It returns,
/// on a small stack.
#[test]
fn req_ing_008_deep_parameters_do_not_overflow_the_smoke_plan() {
    fn plan_with(word: &str, params: Value, name: &str) {
        let mut d = holder(word, json!([keyword("k", word, params)]));
        let AbilityAST::Keyword(k) = &mut d.faces[0].abilities[0] else {
            panic!("a keyword ability");
        };
        let deep = (0..5_000).fold(json!("{2}"), |v, _| Value::Array(vec![v]));
        let params = k.params.as_mut().expect("parameters");
        params.insert(name.to_owned(), deep);
        let _ = plan(&d);
    }
    std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(|| {
            for word in [
                "MORPH", "SUSPEND", "PLOT", "DISGUISE", "FORETELL", "EQUIP", "WARD",
            ] {
                let params = || with_cost(word, json!("{2}"));
                plan_with(word, params(), "cost");
                plan_with(word, params(), "extra");
            }
            plan_with("ENCHANT", json!({"what": "CREATURE"}), "extra");
        })
        .unwrap()
        .join()
        .unwrap();
}
