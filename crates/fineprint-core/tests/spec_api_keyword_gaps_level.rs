// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Printed level bands written as static abilities (REQ-DSL-014, REQ-ACT-001, REQ-ING-016;
//! CR 711, 613.4b). A regression test of the supported form.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_dsl::card::{CardDefinitionDSL, LayoutBehavior, SupportStatus};
use hand::*;
use serde_json::{Value, json};

const SUBJECT: &str = "test.leveler";

/// The permanent itself while it has at least `min` level counters and at most `max`.
fn counters(min: i64, max: Option<i64>) -> Vec<Value> {
    let at = |cmp: &str, n: i64| json!({"pred": "HAS_COUNTER", "kind": "level", "cmp": cmp, "value": {"LITERAL": n}});
    let mut all = vec![at("GE", min)];
    all.extend(max.map(|n| at("LE", n)));
    all
}
/// One band. With `conditional`, the counters are tested by the ability's `condition`.
fn band(id: &str, min: i64, max: Option<i64>, keyword: &str, pt: i64, conditional: bool) -> Value {
    let mut conditions = vec![json!({"pred": "SAME_AS", "ref": "SELF"})];
    if !conditional {
        conditions.extend(counters(min, max));
    }
    let affected = json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": conditions});
    let mut ability = json!({"kind": "STATIC", "abilityId": id, "effects": [
        {"type": "CHAR", "layer": "6", "affected": affected,
            "modification": {"op": "ADD_KEYWORD", "keyword": keyword}},
        {"type": "CHAR", "layer": "7b", "affected": {"sameAsLayer": "6"},
            "modification": {"op": "SET_BASE_PT", "power": pt, "toughness": pt}}]});
    if conditional {
        let tests = counters(min, max);
        ability["condition"] = if tests.len() == 1 {
            tests[0].clone()
        } else {
            json!({"op": "AND", "conditions": tests})
        };
    }
    ability
}
fn leveler(conditional: bool) -> CardDefinitionDSL {
    let level_up = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": "LEVEL_UP",
        "params": {"cost": {"cost": "PAY_MANA", "mana": "{0}"}}});
    let mut d = card(
        SUBJECT,
        "Creature",
        &[],
        "{0}",
        json!([
            level_up,
            band("one", 1, Some(1), "FLYING", 4, conditional),
            band("two", 2, None, "TRAMPLE", 6, conditional),
        ]),
    );
    d.layout = LayoutBehavior::Leveler;
    d.seal().unwrap()
}
/// Power, toughness, has flying, has trample.
fn shown(o: &Value) -> (i64, i64, bool, bool) {
    let c = &o["evaluatedCharacteristics"];
    let n = |k: &str| c[k].as_i64().unwrap_or_else(|| panic!("{k}: {o}"));
    let text = c.to_string().to_ascii_uppercase();
    (
        n("power"),
        n("toughness"),
        text.contains("FLYING"),
        text.contains("TRAMPLE"),
    )
}

/// REQ-DSL-014, REQ-ACT-001; CR 702.87a, 711.2a, 711.2b, 711.4, 711.5, 613.4b: the bands set
/// base power and toughness and grant abilities by the number of level counters.
#[test]
fn req_dsl_014_level_bands_follow_the_counters() {
    let mut t = Table::new(&[(leveler(false), 1)], 2, 0);
    t.act(SUBJECT, None);
    let expected = [
        (2, 2, false, false),
        (4, 4, true, false),
        (6, 6, false, true),
        (6, 6, false, true),
    ];
    for (level, want) in expected.into_iter().enumerate() {
        if level > 0 {
            t.act(SUBJECT, Some("k.k0"));
        }
        let o = t.objects("battlefield", SUBJECT)[0].clone();
        assert_eq!(
            o["counters"]["level"].as_u64().unwrap_or(0),
            level as u64,
            "{o}"
        );
        assert_eq!(shown(&o), want, "level {level}: {o}");
    }
}

/// REQ-DSL-014; CR 711.6: outside the battlefield the card has its uppermost power and
/// toughness and no band ability.
#[test]
fn req_dsl_014_level_bands_do_not_apply_in_other_zones() {
    let destroy = json!([{"op": "DESTROY", "objects": of_type("Creature")}]);
    let wipe = sorcery("test.wipe", Value::Null, destroy, &[]);
    let mut t = Table::new(&[(leveler(false), 1), (wipe, 1)], 2, 0);
    assert_eq!(shown(&t.objects("hands", SUBJECT)[0]), (2, 2, false, false));
    t.act(SUBJECT, None);
    t.act(SUBJECT, Some("k.k0"));
    t.act("test.wipe", None);
    let o = &t.objects("graveyards", SUBJECT)[0];
    assert_eq!(shown(o), (2, 2, false, false), "{o}");
}

fn registered(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![d]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let faults = engine
        .get_card_support_report()
        .into_iter()
        .flat_map(|e| e.faults)
        .collect();
    (
        engine.card_definition(SUBJECT).unwrap().support_status,
        faults,
    )
}

/// REQ-ING-016, REQ-LAYER-005; CR 611.3a, 711.2a: both forms register without faults, and the
/// bands with a `condition` follow the counters too (#386). A condition that reads what the band
/// itself changes isn't settled before its layer, so that ability is UNSUPPORTED.
#[test]
fn req_ing_016_only_an_unsettled_level_condition_is_unsupported() {
    for conditional in [false, true] {
        let (status, faults) = registered(leveler(conditional));
        assert!(
            status != SupportStatus::Unsupported && faults.is_empty(),
            "{conditional}: {status:?} {faults:?}"
        );
    }
    let mut t = Table::new(&[(leveler(true), 1)], 2, 0);
    t.act(SUBJECT, None);
    for (level, want) in [
        (2, 2, false, false),
        (4, 4, true, false),
        (6, 6, false, true),
    ]
    .into_iter()
    .enumerate()
    {
        if level > 0 {
            t.act(SUBJECT, Some("k.k0"));
        }
        let o = t.objects("battlefield", SUBJECT)[0].clone();
        assert_eq!(shown(&o), want, "level {level}: {o}");
    }
    let mut own = band("one", 1, Some(1), "FLYING", 4, true);
    own["condition"] = json!({"pred": "HAS_KEYWORD", "keyword": "FLYING"});
    let d = card(SUBJECT, "Creature", &[], "{0}", json!([own]));
    let (status, faults) = registered(d);
    assert_eq!(status, SupportStatus::Unsupported, "{faults:?}");
    assert!(faults[0].contains("condition"), "{faults:?}");
}
