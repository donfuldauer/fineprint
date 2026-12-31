// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// One behavioural test per evergreen keyword macro (REQ-DSL-014): the expansion's generic nodes
// and keyword facts for a synthetic keyword instance on a synthetic card (R5). Each test names
// the CR rules it covers.

use fineprint_dsl::ability::{
    AbilityAST, ActivationTiming, CostAST, EventKind, EventSubject, FilterValue, ReplacementOp,
    RuleKind, RuleModification, Trigger,
};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, ValueExpressionAST};
use serde_json::{Value, json};

use super::test_support::{expand, kw};
use super::{Expansion, KeywordFacts, KeywordRegistry};
use crate::combat::damage::Trample;

/// The JSON of a rule's params (with `kind`, without `type`).
fn rule_json(r: &RuleModification) -> Value {
    let mut v = serde_json::to_value(r).expect("rule serializes");
    if let Value::Object(m) = &mut v {
        m.remove("type");
    }
    v
}

/// The rules of `e` as JSON.
fn rules_json(e: &Expansion) -> Vec<Value> {
    e.rules().into_iter().map(rule_json).collect()
}

/// The ability ids of `e`, in order.
fn ids(e: &Expansion) -> Vec<String> {
    e.abilities
        .iter()
        .map(|a| a.base().ability_id.clone())
        .collect()
}

fn self_json() -> Value {
    json!({"ref": "SELF"})
}

/// Asserts an expansion with no ability and exactly `facts`.
fn assert_facts_only(card: &str, keyword: &str, facts: KeywordFacts) {
    let e = expand(&kw(card, keyword, Value::Null));
    assert!(e.abilities.is_empty(), "{keyword} has no node");
    assert_eq!(e.facts, facts, "{keyword} facts");
}

/// REQ-DSL-014; CR 702.2b, 702.2c: deathtouch is the deathtouch fact only.
#[test]
fn req_dsl_014_deathtouch_fact() {
    assert_facts_only(
        "test.biter_1_1",
        "DEATHTOUCH",
        KeywordFacts {
            deathtouch: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.4b: double strike is the double strike fact only.
#[test]
fn req_dsl_014_double_strike_fact() {
    assert_facts_only(
        "test.twin_2_2",
        "DOUBLE_STRIKE",
        KeywordFacts {
            double_strike: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.7b: first strike is the first strike fact only.
#[test]
fn req_dsl_014_first_strike_fact() {
    assert_facts_only(
        "test.quick_2_1",
        "FIRST_STRIKE",
        KeywordFacts {
            first_strike: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.8a: flash is the flash fact only.
#[test]
fn req_dsl_014_flash_fact() {
    assert_facts_only(
        "test.ambusher_2_2",
        "FLASH",
        KeywordFacts {
            flash: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.12b: indestructible is the indestructible fact only.
#[test]
fn req_dsl_014_indestructible_fact() {
    assert_facts_only(
        "test.wall_0_4",
        "INDESTRUCTIBLE",
        KeywordFacts {
            indestructible: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.15b: lifelink is the lifelink fact only.
#[test]
fn req_dsl_014_lifelink_fact() {
    assert_facts_only(
        "test.leech_2_2",
        "LIFELINK",
        KeywordFacts {
            lifelink: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.20b, 508.1f: vigilance is the vigilance fact only (no ATTACK rule kind
/// exists; the attack solver reads AttackCandidate::has_vigilance).
#[test]
fn req_dsl_014_vigilance_fact() {
    assert_facts_only(
        "test.sentry_2_3",
        "VIGILANCE",
        KeywordFacts {
            vigilance: true,
            ..KeywordFacts::default()
        },
    );
}

/// REQ-DSL-014; CR 702.17b: reach adds nothing of its own (the flying evasion reads it).
#[test]
fn req_dsl_014_reach_is_read_by_flying() {
    assert_facts_only("test.archer_1_3", "REACH", KeywordFacts::default());
    let flying = expand(&kw("test.flier_2_2", "FLYING", Value::Null));
    let only_by = &rule_json(flying.rules()[0])["blockedOnlyBy"];
    assert!(only_by.to_string().contains("\"REACH\""), "{only_by}");
}

/// REQ-DSL-014; CR 702.3b: defender is a can't-attack restriction on itself plus the fact.
#[test]
fn req_dsl_014_defender_restriction_and_fact() {
    let e = expand(&kw("test.wall_0_4", "DEFENDER", Value::Null));
    assert_eq!(ids(&e), vec!["test.wall_0_4.a0.k0"]);
    assert_eq!(
        rules_json(&e),
        vec![
            json!({"kind": "ATTACK_RESTRICTION", "attackers": self_json(), "keyword": "DEFENDER"})
        ]
    );
    assert_eq!(
        e.facts,
        KeywordFacts {
            defender: true,
            ..KeywordFacts::default()
        }
    );
}

/// REQ-DSL-014; CR 702.9b, 702.17b: flying is one EVASION rule: blocked only by creatures with
/// flying or reach.
#[test]
fn req_dsl_014_flying_evasion() {
    let e = expand(&kw("test.flier_2_2", "FLYING", Value::Null));
    assert_eq!(ids(&e), vec!["test.flier_2_2.a0.k0"]);
    assert_eq!(
        rules_json(&e),
        vec![json!({
            "kind": "EVASION",
            "attackers": self_json(),
            "blockedOnlyBy": {"op": "OR", "conditions": [
                {"pred": "HAS_KEYWORD", "keyword": "FLYING"},
                {"pred": "HAS_KEYWORD", "keyword": "REACH"}
            ]}
        })]
    );
    assert_eq!(e.facts, KeywordFacts::default());
}

/// REQ-DSL-014; CR 702.111b: menace is one EVASION rule with a minimum of two blockers.
#[test]
fn req_dsl_014_menace_evasion() {
    let e = expand(&kw("test.brute_3_2", "MENACE", Value::Null));
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind": "EVASION", "attackers": self_json(), "minBlockers": 2})]
    );
}

/// REQ-DSL-014; CR 702.10b, 702.10c, 302.6: haste is one HASTE_AS_THOUGH rule on itself,
/// covering attacking and tap/untap-symbol abilities.
#[test]
fn req_dsl_014_haste_as_though() {
    let e = expand(&kw("test.runner_2_1", "HASTE", Value::Null));
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind": "HASTE_AS_THOUGH", "objects": self_json()})]
    );
    assert_eq!(e.facts, KeywordFacts::default());
}

/// REQ-DSL-014; CR 702.19b, 702.19c: trample and trample over luminaries.
#[test]
fn req_dsl_014_trample_variants() {
    let e = expand(&kw("test.stomper_4_4", "TRAMPLE", Value::Null));
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind": "DAMAGE_ASSIGNMENT", "objects": self_json(), "assignment": "TRAMPLE"})]
    );
    assert_eq!(e.facts.trample, Trample::Trample);
    let e = expand(&kw(
        "test.stomper_4_4",
        "TRAMPLE",
        json!({"overLuminaries": true}),
    ));
    assert_eq!(
        rules_json(&e),
        vec![json!({
            "kind": "DAMAGE_ASSIGNMENT",
            "objects": self_json(),
            "assignment": "TRAMPLE_OVER_LUMINARIES"
        })]
    );
    assert_eq!(e.facts.trample, Trample::OverLuminaries);
    let e = expand(&kw(
        "test.stomper_4_4",
        "TRAMPLE",
        json!({"overLuminaries": false}),
    ));
    assert_eq!(e.facts.trample, Trample::Trample);
}

/// REQ-DSL-014; CR 702.11b, 702.11c: plain hexproof is a TARGETING_RULE with an opponent scope.
#[test]
fn req_dsl_014_hexproof_opponent_scope() {
    let e = expand(&kw("test.shy_1_1", "HEXPROOF", Value::Null));
    assert_eq!(ids(&e), vec!["test.shy_1_1.a0.k0"]);
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind": "TARGETING_RULE", "keyword": "HEXPROOF", "sources": "OPPONENTS"})]
    );
}

/// REQ-DSL-014. CR 702.11d. A restriction by ability kind leaves
/// the source characteristics unconstrained.
#[test]
fn req_dsl_014_hexproof_from_abilities_only() {
    let e = expand(&kw(
        "test.shy_1_1",
        "HEXPROOF",
        json!({"abilitiesOnly":true}),
    ));
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind":"TARGETING_RULE","keyword":"HEXPROOF",
            "sources":"OPPONENTS","sourceKind":"ABILITY"})]
    );
}

/// REQ-DSL-014; CR 702.11d, 702.11f, 702.11h: hexproof from two qualities is two separate
/// abilities, each restricted to its quality (canonical selector text); a repeated quality is
/// redundant.
#[test]
fn req_dsl_014_hexproof_from_qualities() {
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "test_red"}});
    let blue = json!({"pred": "HAS_COLOR", "value": {"name": "test_blue"}});
    let e = expand(&kw(
        "test.shy_1_1",
        "HEXPROOF",
        json!({"from": [red.clone(), blue.clone(), red.clone()]}),
    ));
    assert_eq!(ids(&e), vec!["test.shy_1_1.a0.k0", "test.shy_1_1.a0.k1"]);
    let canon = |v: &Value| {
        let sel: ObjectSelectorAST = serde_json::from_value(v.clone()).expect("selector");
        String::from_utf8(fineprint_dsl::canonical::to_canonical_vec(&sel).expect("canon"))
            .expect("utf8")
    };
    assert_eq!(
        rules_json(&e),
        vec![
            json!({"kind": "TARGETING_RULE", "keyword": "HEXPROOF", "sources": "OPPONENTS",
                   "quality": canon(&red)}),
            json!({"kind": "TARGETING_RULE", "keyword": "HEXPROOF", "sources": "OPPONENTS",
                   "quality": canon(&blue)}),
        ]
    );
}

/// REQ-DSL-014; CR 702.18a: shroud is a TARGETING_RULE with a universal scope (no sources).
#[test]
fn req_dsl_014_shroud_universal_scope() {
    let e = expand(&kw("test.veiled_1_1", "SHROUD", Value::Null));
    assert_eq!(
        rules_json(&e),
        vec![json!({"kind": "TARGETING_RULE", "keyword": "SHROUD"})]
    );
}

/// The bundle of one protection quality: (statics JSON, replacement JSON).
fn protection_parts(e: &Expansion, n: usize) -> (Vec<Value>, Value) {
    let statics = match &e.abilities[2 * n] {
        AbilityAST::Static(s) => serde_json::to_value(&s.effects).expect("effects"),
        other => panic!("expected STATIC, got {}", other.kind()),
    };
    let Value::Array(statics) = statics else {
        panic!("effects array")
    };
    let rep = match &e.abilities[2 * n + 1] {
        AbilityAST::Replacement(r) => {
            assert_eq!(
                r.replace_with,
                vec![ReplacementOp::Prevent { amount: None }]
            );
            assert_eq!(r.matcher.event, EventKind::DamageDealt);
            assert_eq!(
                r.matcher.filters.as_ref().and_then(|f| f.get("recipient")),
                Some(&FilterValue::Predicate(
                    fineprint_dsl::expr::PredicateAST::SameAs {
                        reference: ReferenceAST::SelfRef
                    }
                ))
            );
            match &r.matcher.affected {
                EventSubject::Object(s) => serde_json::to_value(s).expect("selector"),
                EventSubject::Players(_) => panic!("object subject expected"),
            }
        }
        other => panic!("expected REPLACEMENT, got {}", other.kind()),
    };
    (statics, rep)
}

/// REQ-DSL-014; CR 702.16b-f, 702.16g, 702.16m: protection from two qualities is two bundles of
/// TARGETING_RULE + BLOCK_RESTRICTION + attachment SBA_RULE (one STATIC) and a PREVENT
/// replacement; a repeated quality is redundant.
#[test]
fn req_dsl_014_protection_quality_bundle() {
    let red = json!({"pred": "HAS_COLOR", "value": {"name": "test_red"}});
    let green = json!({"pred": "HAS_COLOR", "value": {"name": "test_green"}});
    let e = expand(&kw(
        "test.knight_2_2",
        "PROTECTION",
        json!({"from": [red.clone(), green.clone(), red.clone()]}),
    ));
    assert_eq!(
        ids(&e),
        vec![
            "test.knight_2_2.a0.k0",
            "test.knight_2_2.a0.k1",
            "test.knight_2_2.a0.k2",
            "test.knight_2_2.a0.k3"
        ]
    );
    assert_eq!(e.rules().len(), 6);
    for (n, q) in [(0, &red), (1, &green)] {
        let (statics, rep) = protection_parts(&e, n);
        let quality = statics[0]["quality"].as_str().expect("quality text");
        assert_eq!(
            serde_json::from_str::<Value>(quality).expect("json"),
            q.clone()
        );
        assert_eq!(
            statics,
            vec![
                json!({"type": "RULE", "kind": "TARGETING_RULE", "keyword": "PROTECTION",
                       "quality": quality}),
                json!({"type": "RULE", "kind": "BLOCK_RESTRICTION", "attackers": self_json(),
                       "blockers": q}),
                json!({"type": "RULE", "kind": "SBA_RULE", "rule": "PROTECTION",
                       "host": self_json(), "attachments": q}),
            ]
        );
        assert_eq!(&rep, q);
    }
    assert!(e.triggered().is_empty(), "protection is not a trigger");
}

/// REQ-DSL-014; CR 702.16j: protection from everything: no quality, no blocker or attachment
/// selector (all), damage from any source prevented.
#[test]
fn req_dsl_014_protection_from_everything() {
    for from in [json!("EVERYTHING"), json!(["EVERYTHING"])] {
        let e = expand(&kw("test.saint_1_1", "PROTECTION", json!({"from": from})));
        assert_eq!(e.abilities.len(), 2);
        let (statics, rep) = protection_parts(&e, 0);
        assert_eq!(
            statics,
            vec![
                json!({"type": "RULE", "kind": "TARGETING_RULE", "keyword": "PROTECTION"}),
                json!({"type": "RULE", "kind": "BLOCK_RESTRICTION", "attackers": self_json()}),
                json!({"type": "RULE", "kind": "SBA_RULE", "rule": "PROTECTION",
                       "host": self_json()}),
            ]
        );
        assert_eq!(rep["zones"].as_array().map(Vec::len), Some(9), "{rep}");
    }
}

/// REQ-DSL-014; CR 702.16k: protection from a player: the targeting rule carries the player
/// selector under `source_player`; blockers, attachments and damage sources are the objects
/// that player controls or owns uncontrolled.
#[test]
fn req_dsl_014_protection_from_player() {
    let who = json!({"ref": "CHOSEN", "key": "test_player"});
    let e = expand(&kw(
        "test.envoy_1_1",
        "PROTECTION",
        json!({"from": {"player": who.clone()}}),
    ));
    let (statics, rep) = protection_parts(&e, 0);
    assert_eq!(statics[0]["source_player"], who);
    assert!(statics[0].get("quality").is_none());
    let sources = json!({"op": "OR", "conditions": [
        {"pred": "CONTROLLED_BY", "player": who.clone()},
        {"op": "AND", "conditions": [
            {"pred": "OWNED_BY", "player": who.clone()},
            {"op": "NOT", "condition": {"pred": "CONTROLLED_BY", "player": {"players": "ALL_PLAYERS"}}}
        ]}
    ]});
    assert_eq!(statics[1]["blockers"], sources);
    assert_eq!(statics[2]["attachments"], sources);
    assert_eq!(rep, sources);
}

/// REQ-DSL-014; CR 702.21a, 702.21b: ward is exactly one TRIGGERED ability on BECAME_TARGET by
/// an opponent's spell or ability, countering that object unless its controller pays the cost
/// (X kept unevaluated); never a TARGETING_RULE.
#[test]
fn req_dsl_014_ward_trigger() {
    let e = expand(&kw(
        "test.warded_2_2",
        "WARD",
        json!({"cost": [{"cost": "PAY_LIFE", "amount": "X"}]}),
    ));
    assert!(e.rules().is_empty(), "ward is never a rule");
    assert_eq!(e.abilities.len(), 1);
    let t = e.triggered()[0];
    assert_eq!(t.base.ability_id, "test.warded_2_2.a0.k0");
    let Trigger::Event(m) = &t.trigger else {
        panic!("event trigger")
    };
    assert_eq!(m.kind, EventKind::BecameTarget);
    assert_eq!(
        m.subject,
        Some(EventSubject::Object(ObjectSelectorAST::Ref(
            ReferenceAST::SelfRef
        )))
    );
    assert_eq!(
        serde_json::to_value(&m.filters).expect("filters"),
        json!({"by": {"pred": "CONTROLLED_BY", "player": {"ref": "EACH_OPPONENT"}}})
    );
    assert_eq!(
        serde_json::to_value(&m.bind).expect("bind"),
        json!({"by": "$wardTarget"})
    );
    assert_eq!(
        t.effect,
        vec![Instruction::CounterSpell {
            abilities: None,
            destination: None,
            generic_unless: None,
            objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                var: "$wardTarget".to_owned()
            }),
            unless: Some(vec![CostAST::PayLife {
                amount: ValueExpressionAST::X
            }]),
            remember_sources: None,
        }]
    );
    assert_eq!(e.facts, KeywordFacts::default());
}

/// REQ-DSL-014; CR 702.5a, 702.5d: enchant [object] and enchant player are SBA_RULE attachment
/// rules on the Aura.
#[test]
fn req_dsl_014_enchant_object_and_player() {
    let creature = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    let e = expand(&kw(
        "test.aura_buff",
        "ENCHANT",
        json!({"object": creature.clone()}),
    ));
    assert_eq!(
        rules_json(&e),
        vec![
            json!({"kind": "SBA_RULE", "rule": "ENCHANT", "attachment": self_json(),
                    "object": creature})
        ]
    );
    let e = expand(&kw(
        "test.aura_curse",
        "ENCHANT",
        json!({"object": {"player": true}}),
    ));
    assert_eq!(
        rules_json(&e),
        vec![
            json!({"kind": "SBA_RULE", "rule": "ENCHANT", "attachment": self_json(),
                    "player": true})
        ]
    );
    let e = expand(&kw(
        "test.aura_curse",
        "ENCHANT",
        json!({"object": {"player": {"ref": "EACH_OPPONENT"}}}),
    ));
    assert_eq!(rules_json(&e)[0]["player"], json!({"ref": "EACH_OPPONENT"}));
}

/// REQ-DSL-014; CR 702.6a, 602.5d: equip is one ACTIVATED ability: the cost, sorcery timing,
/// one target creature you control, attach this permanent to it.
#[test]
fn req_dsl_014_equip_activated() {
    let e = expand(&kw(
        "test.blade_equipment",
        "EQUIP",
        json!({"cost": [{"cost": "PAY_MANA", "mana": "{2}"}]}),
    ));
    assert!(e.rules().is_empty());
    let a = e.activated()[0];
    assert_eq!(a.base.ability_id, "test.blade_equipment.a0.k0");
    assert_eq!(a.timing, Some(ActivationTiming::Sorcery));
    assert_eq!(
        serde_json::to_value(&a.cost).expect("cost"),
        json!([{"cost": "PAY_MANA", "mana": "{2}"}])
    );
    assert_eq!(
        serde_json::to_value(&a.targets).expect("targets"),
        json!([{"slot": 0, "min": 1, "max": 1, "selector": {
        "zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
            {"pred": "IS_CREATURE"},
            {"pred": "CONTROLLED_BY", "player": {"ref": "CONTROLLER"}}
        ]}}])
    );
    assert_eq!(
        serde_json::to_value(&a.effect).expect("effect"),
        json!([{"op": "ATTACH", "objects": {"ref": "SELF"}, "to": {"ref": "TARGET", "slot": 0}}])
    );
}

/// REQ-DSL-014; CR 702.6c, 702.6e: "equip [quality]" adds the quality to the target; "equip
/// luminary" targets a luminary you control.
#[test]
fn req_dsl_014_equip_restriction_and_luminary() {
    let e = expand(&kw(
        "test.blade_equipment",
        "EQUIP",
        json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}],
               "restriction": {"pred": "HAS_SUBTYPE", "value": {"name": "test_knight"}}}),
    ));
    let sel = serde_json::to_value(&e.activated()[0].targets).expect("targets");
    assert_eq!(
        sel[0]["selector"]["conditions"][2],
        json!({"pred": "HAS_SUBTYPE", "value": {"name": "test_knight"}})
    );
    let e = expand(&kw(
        "test.blade_equipment",
        "EQUIP",
        json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}], "luminary": true}),
    ));
    let sel = serde_json::to_value(&e.activated()[0].targets).expect("targets");
    assert_eq!(
        sel[0]["selector"]["conditions"][0],
        json!({"pred": "HAS_CARD_TYPE", "value": {"name": "Luminary"}})
    );
}

/// REQ-DSL-014; CR 702.6c: a restriction that is a reference, has a count or names another zone
/// is a bad parameter.
#[test]
fn req_dsl_014_equip_bad_restrictions() {
    let reg = KeywordRegistry::evergreen();
    for bad in [
        json!({"ref": "SELF"}),
        json!({"zones": ["HAND"], "pred": "IS_CREATURE"}),
        json!({"zones": ["BATTLEFIELD"]}),
        json!({"pred": "IS_CREATURE", "count": {"LITERAL": 1}}),
    ] {
        let k = kw(
            "test.blade_equipment",
            "EQUIP",
            json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}], "restriction": bad}),
        );
        assert!(
            matches!(reg.expand(&k), Err(super::KeywordError::BadParam { ref param, .. }) if param == "restriction"),
            "{:?}",
            reg.expand(&k)
        );
    }
}

/// REQ-DSL-014: rule kinds per macro, as a table (a summary the Independent Tester can read).
#[test]
fn req_dsl_014_rule_kinds_table() {
    let cases: [(&str, Value, Vec<RuleKind>); 6] = [
        ("FLYING", Value::Null, vec![RuleKind::Evasion]),
        ("MENACE", Value::Null, vec![RuleKind::Evasion]),
        ("DEFENDER", Value::Null, vec![RuleKind::AttackRestriction]),
        ("HASTE", Value::Null, vec![RuleKind::HasteAsThough]),
        ("TRAMPLE", Value::Null, vec![RuleKind::DamageAssignment]),
        (
            "PROTECTION",
            json!({"from": "EVERYTHING"}),
            vec![
                RuleKind::TargetingRule,
                RuleKind::BlockRestriction,
                RuleKind::SbaRule,
            ],
        ),
    ];
    for (keyword, params, kinds) in cases {
        let e = expand(&kw("test.any_1_1", keyword, params));
        let got: Vec<RuleKind> = e.rules().iter().map(|r| r.kind).collect();
        assert_eq!(got, kinds, "{keyword}");
    }
}
