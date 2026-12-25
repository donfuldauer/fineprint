// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Abilities with an instruction, and mana abilities, that the live host can never run
//! (REQ-ING-007, REQ-ING-008, REQ-DSL-015). Synthetic definitions only.
use super::inline_tokens::{Seen, check};
use super::inline_tokens_tests::*;
use super::instructions::supported;
use super::play::NoMana;
use super::*;
use crate::keywords::{KeywordError, KeywordRegistry};
use fineprint_base::prng::SplitMix64;
use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use fineprint_dsl::card::{AbilityAST, FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::effect::Instruction;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn native(id: &str, version: u32) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":version,"params":{"mana":"{G}"}})
}

/// No host has this one.
fn nope() -> Value {
    native("native.nope", 1)
}

fn gain(n: u64) -> Value {
    json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":n}})
}

/// A replacement of the controller's draws by `ops`.
fn replaces(id: &str, ops: Value) -> Value {
    json!({"kind":"REPLACEMENT","abilityId":id,
        "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},"replaceWith":ops})
}

fn instead(i: &Value) -> Value {
    json!({"op":"INSTEAD","instructions":[gain(1), i]})
}

/// An activated mana ability "held" with one cost item or none, and `effect`.
fn mana(cost: Value, effect: Value) -> Value {
    json!({"kind":"ACTIVATED","abilityId":"held","isManaAbility":true,"cost":cost,"effect":effect})
}

fn tap() -> Value {
    json!({"cost":"TAP_SOURCE"})
}

fn sacrifice(what: Value, n: u64) -> Value {
    json!({"cost":"SACRIFICE","selector":what,"count":{"LITERAL":n}})
}

fn itself() -> Value {
    json!({"ref":"SELF"})
}

fn cost_of_life() -> Value {
    json!({"cost":"PAY_LIFE","amount":{"LITERAL":1}})
}

/// Asserts that registration accepts a card with only `ability`.
fn usable(kind: &str, ability: &Value) {
    let d = card("test.maker", kind, json!([ability]));
    let (status, faults) = registered(&d);
    assert_eq!(status, SupportStatus::AutoParsed, "{ability} {faults:?}");
}

/// REQ-ING-007, REQ-ING-008, REQ-DSL-015: an unknown native, a known one at an unknown version and one that
/// claims more than it is registered for are faults in each kind of ability and in a mode, on a card
/// with any type. The fault names the ability, the instruction and `id@version`. An override is refused.
#[test]
fn req_ing_008_unsupported_instructions_are_faults_in_every_ability() {
    let mut claims = native("native.mana.add", 1);
    claims["layers"] = json!(["6"]);
    for (i, key) in [
        (nope(), "native.nope@1"),
        (native("native.mana.add", 2), "native.mana.add@2"),
        (claims, "native.mana.add@1"),
    ] {
        let mode = |good: bool| json!({"id":if good {"good"} else {"bad"},"effect":[if good {gain(1)} else {i.clone()}]});
        let modes = [mode(true), mode(false)];
        for (kind, name, ability) in [
            ("Sorcery", "SPELL", spell("held", i.clone())),
            ("Sorcery", "SPELL", modal(spell("held", i.clone()), &modes)),
            ("Land", "SPELL", spell("held", i.clone())),
            ("Artifact", "ACTIVATED", activated("held", i.clone())),
            ("Land", "ACTIVATED", activated("held", i.clone())),
            (
                "Artifact",
                "ACTIVATED",
                modal(activated("held", i.clone()), &modes),
            ),
            ("Artifact", "TRIGGERED", triggered("held", i.clone())),
            ("Land", "TRIGGERED", triggered("held", i.clone())),
            (
                "Artifact",
                "TRIGGERED",
                modal(triggered("held", i.clone()), &modes),
            ),
            (
                "Artifact",
                "REPLACEMENT",
                replaces("held", json!([instead(&i)])),
            ),
            (
                "Artifact",
                "REPLACEMENT",
                replaces("held", json!([{"op":"SKIP"}, instead(&i)])),
            ),
        ] {
            let what = format!("held: {name} ability held: NATIVE_EFFECT: ");
            unusable(kind, &ability, &[&what, key]);
        }
    }
}

/// REQ-ING-008: bodies of other instructions, taken or not, delayed and reflexive triggers and granted
/// abilities are judged, each by what play asks about it.
#[test]
fn req_ing_008_unsupported_instructions_are_found_at_any_depth() {
    let reflexive =
        |i: &Value| json!({"op":"REFLEXIVE_TRIGGER","ifActionTaken":[i],"effect":[gain(1)]});
    let all = |i: &Value| {
        let mut all = nestings(i);
        all.push(reflexive(i));
        all
    };
    let mut granted = 0;
    for (bad, good) in all(&nope()).into_iter().zip(all(&gain(1))) {
        let found = fault_of(&triggered("held", bad.clone())).expect("fault");
        assert!(found.contains("native.nope@1"), "{found}");
        assert_eq!(fault_of(&triggered("held", good.clone())), None, "{good}");
        let read = |v: &Value| serde_json::from_value::<Instruction>(v.clone()).expect("reads");
        assert!(supported(&read(&good)), "{good}");
        if bad["op"] == "CREATE_CONTINUOUS_EFFECT" {
            // Play carries the grant out. The ability that it gives never works.
            granted += 1;
            assert!(supported(&read(&bad)), "{bad}");
            assert!(found.contains(" ability inner: "), "{found}");
        } else {
            assert!(!supported(&read(&bad)), "{bad}");
            assert!(found.contains("TRIGGERED ability held: "), "{found}");
        }
    }
    assert_eq!(granted, 2);
}

/// REQ-ING-008: abilities that a static ability grants, those in a parameter of a keyword, those
/// after the first and those of the back face are judged.
#[test]
fn req_ing_008_granted_and_later_abilities_are_judged() {
    let inner = [
        (
            activated("inner", nope()),
            "ACTIVATED ability inner: NATIVE_EFFECT",
        ),
        (
            triggered("inner", nope()),
            "TRIGGERED ability inner: NATIVE_EFFECT",
        ),
        (
            replaces("inner", json!([instead(&nope())])),
            "REPLACEMENT ability inner: NATIVE_EFFECT",
        ),
        (
            json!({"kind":"ACTIVATED","abilityId":"inner","isManaAbility":true,
                "cost":[cost_of_life()],"effect":[native("native.mana.add", 1)]}),
            "ACTIVATED ability inner: a mana ability can't have the cost PAY_LIFE",
        ),
    ];
    for (ability, why) in inner {
        let backup = json!({"kind":"KEYWORD","abilityId":"held","keyword":"BACKUP",
            "params":{"n":1,"ability":ability}});
        for held in [
            grants("held", json!({"op":"ADD_ABILITY","ability":ability})),
            grants("held", json!({"op":"ADD_ABILITIES","abilities":[ability]})),
            backup,
        ] {
            unusable("Artifact", &held, &["held: ", why]);
        }
    }
    let first = activated("first", gain(1));
    let later = card(
        "test.maker",
        "Artifact",
        json!([first, triggered("held", nope())]),
    );
    assert!(fault(&later).is_some());
    let mut d = card("test.maker", "Artifact", json!([first]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.abilities = serde_json::from_value(json!([triggered("held", nope())])).expect("back");
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    assert!(fault(&d).is_some());
}

/// REQ-ING-008, REQ-ING-009: an activated mana ability is judged by the adapter that runs it. Each reason
/// has its own words.
#[test]
fn req_ing_008_mana_abilities_that_the_adapter_cannot_run_are_faults() {
    let add = || native("native.mana.add", 1);
    // The checks of the definition would refuse some of these before the walk.
    let refused = |ability: &Value, parts: &[&str]| {
        let why = fault_of(ability).unwrap_or_else(|| panic!("{ability}"));
        assert!(
            why.starts_with("held: ACTIVATED ability held: a mana ability "),
            "{why}"
        );
        for part in parts {
            assert!(why.contains(part), "{part}: {why}");
        }
    };
    let pay = json!({"cost":"PAY_MANA","mana":"{1}"});
    for (cost, name) in [
        (json!([cost_of_life()]), "cost PAY_LIFE"),
        (json!([tap(), cost_of_life()]), "cost PAY_LIFE"),
        (json!([pay, tap()]), "cost PAY_MANA"),
        (json!([tap(), sacrifice(itself(), 1), pay]), "cost PAY_MANA"),
        (json!([{"cost":"UNTAP_SOURCE"}]), "cost UNTAP_SOURCE"),
        (json!([tap(), sacrifice(itself(), 2)]), "cost SACRIFICE"),
        (
            json!([sacrifice(json!({"zones":["BATTLEFIELD"]}), 1)]),
            "cost SACRIFICE",
        ),
        (
            json!([sacrifice(itself(), 1), tap()]),
            "combination of costs",
        ),
        (json!([tap(), tap()]), "combination of costs"),
    ] {
        let ability = mana(cost, json!([add()]));
        refused(&ability, &[name]);
        unusable("Artifact", &ability, &[name]);
        unusable("Land", &ability, &[name]);
    }

    let mut loyalty = mana(json!([tap()]), json!([add()]));
    loyalty["isLoyalty"] = json!(true);
    refused(&loyalty, &["loyalty"]);
    let mut target = mana(json!([tap()]), json!([add()]));
    target["targets"] = json!([{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}]);
    refused(&target, &["target"]);
    let mode = json!({"id":"m","effect":[add()]});
    refused(&modal(mana(json!([tap()]), json!([])), &[mode]), &["mode"]);

    let with = |key: &str, v: Value| {
        let mut i = add();
        i["params"][key] = v;
        i
    };
    let mut reveal = with("life", json!(1));
    reveal["id"] = json!("native.mana.reveal_top");
    let everyone = json!({"players":"ALL_PLAYERS"});
    for (effect, parts) in [
        (json!([]), ["output", "is missing"]),
        (
            json!([gain(1)]),
            ["output GAIN_LIFE", "no fixed production"],
        ),
        (
            json!([add(), gain(1)]),
            ["output GAIN_LIFE", "no fixed production"],
        ),
        (
            json!([nope()]),
            ["output NATIVE_EFFECT native.nope@1", "no fixed production"],
        ),
        (
            json!([native("native.mana.add", 2)]),
            ["NATIVE_EFFECT native.mana.add@2", "output"],
        ),
        (
            json!([with("mana", json!("{S}"))]),
            ["native.mana.add@1", "no fixed production"],
        ),
        (
            json!([reveal, add()]),
            ["native.mana.reveal_top@1", "the only instruction"],
        ),
        (
            json!([with("player", everyone)]),
            ["native.mana.add@1", "for the controller"],
        ),
        (
            json!([with("amount", json!(4097))]),
            ["native.mana.add@1", "too much mana"],
        ),
        (
            json!([with("amount", json!(4096)), add()]),
            ["native.mana.add@1", "too much mana"],
        ),
        (
            json!([with("amount", json!(u32::MAX))]),
            ["native.mana.add@1", "too much mana"],
        ),
    ] {
        refused(&mana(json!([tap()]), effect), &parts);
    }

    let plain = serde_json::from_value(activated("held", add())).expect("ability");
    let AbilityAST::Activated(plain) = plain else {
        panic!("activated")
    };
    let why = World::fixed_production(&plain).expect_err("no mana ability");
    assert_eq!(why, NoMana::NotMana);
    assert!(why.describe().contains("not declared"));
}

/// REQ-ING-008, REQ-ING-009: what the mana adapter runs stays accepted, also where the registry of natives
/// knows nothing about it. An ability that isn't an activated mana ability is judged by the registry.
#[test]
fn req_ing_008_mana_abilities_that_work_stay_accepted() {
    let mut reveal = native("native.mana.reveal_top", 1);
    reveal["params"]["life"] = json!(1);
    let mut mine = native("native.mana.add", 1);
    mine["params"]["player"] = json!({"ref":"CONTROLLER"});
    let mut most = native("native.mana.add", 1);
    most["params"]["amount"] = json!(4096);
    let old = ["test.add_mana", "core.add_mana", "add_mana"].map(|id| native(id, 1));
    let one = native("native.mana.add", 1);
    for effect in [
        json!([reveal]),
        json!([mine]),
        json!([most]),
        json!([one, one]),
    ]
    .into_iter()
    .chain(old.iter().map(|i| json!([i])))
    {
        for cost in [
            json!([tap()]),
            json!([sacrifice(itself(), 1)]),
            json!([tap(), sacrifice(itself(), 1)]),
        ] {
            for kind in ["Artifact", "Land"] {
                usable(kind, &mana(cost.clone(), effect.clone()));
            }
        }
    }
    let mut declared = activated("held", one.clone());
    declared["cost"] = json!([cost_of_life()]);
    usable("Artifact", &declared);
    declared["isManaAbility"] = json!(false);
    usable("Artifact", &declared);
    let mut trigger = json!({"kind":"TRIGGERED","abilityId":"held","isManaAbility":true,
        "trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED","subject":{"ref":"SELF"}}},
        "effect":[one]});
    assert_eq!(fault_of(&trigger), None);
    for i in &old {
        let key = format!("{}@1", i["id"].as_str().expect("id"));
        unusable(
            "Artifact",
            &activated("held", i.clone()),
            &["ACTIVATED ability held", &key],
        );
        trigger["effect"] = json!([i]);
        let why = fault_of(&trigger).expect("fault");
        assert!(
            why.contains("TRIGGERED ability held: NATIVE_EFFECT") && why.contains(&key),
            "{why}"
        );
    }
}

/// REQ-ING-008: the new faults come after those of planning, of tokens and of what play leaves out,
/// whichever ability has them. Of two, the first ability is named.
#[test]
fn req_ing_008_unsupported_instructions_are_reported_last() {
    let bad = triggered("held", nope());
    for (other, why) in [
        (
            activated("held", token("double-strike")),
            "held: invalid token: ",
        ),
        (activated("held", moves("STACK")), "MOVE"),
    ] {
        let mut other = other;
        other["abilityId"] = json!("held");
        for abilities in [json!([bad, other]), json!([other, bad])] {
            let found = fault(&card("test.maker", "Artifact", abilities)).expect("fault");
            assert!(
                found.contains(why) && !found.contains("native.nope"),
                "{found}"
            );
        }
        let mut both = other.clone();
        both["effect"] = json!([nope(), other["effect"][0]]);
        let found = fault_of(&both).expect("fault");
        assert!(
            found.contains(why) && !found.contains("native.nope"),
            "{found}"
        );
    }
    let infinity = json!({"kind":"KEYWORD","abilityId":"k","keyword":"AURA_SWAP",
        "params":{"cost":{"cost":"PAY_MANA","mana":"{1}"}}});
    let (_, faults) = registered(&card("test.maker", "Artifact", json!([bad, infinity])));
    assert!(faults[0].contains("AURA_SWAP is unsupported"), "{faults:?}");
    let two = json!([
        triggered("held", nope()),
        activated("other", native("native.nope", 2))
    ]);
    let found = fault(&card("test.maker", "Artifact", two)).expect("fault");
    assert!(found.contains("native.nope@1"), "{found}");
}

/// REQ-ING-008, CR 111.3: the walk judges the abilities of an inline token. All that a phrase can name
/// works, so the keywords that the walk expanded show that it was there.
#[test]
fn req_ing_008_abilities_of_inline_tokens_are_judged() {
    for held in [
        spell("held", token("prowess")),
        activated("held", token("prowess")),
    ] {
        let d = card("test.maker", "Artifact", json!([held]));
        let mut seen = Seen::new();
        assert!(check(&d.faces[0], &d.faces[0].abilities[0], &mut seen).is_ok());
        let names: Vec<_> = seen.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["PROWESS"]);
    }
}

/// REQ-ING-008, REQ-SUB-001, CR 111.10: every predefined token, each of its abilities on a card and each
/// phrase of the engine's table on an inline token work.
#[test]
fn req_ing_008_predefined_tokens_stay_accepted() {
    fn abilities(v: &Value, out: &mut Vec<Value>) {
        match v {
            Value::Object(map) if map.contains_key("abilityId") => out.push(v.clone()),
            Value::Object(map) => map.values().for_each(|v| abilities(v, out)),
            Value::Array(items) => items.iter().for_each(|v| abilities(v, out)),
            _ => {}
        }
    }
    let table = include_str!("../../../../fineprint-dsl/data/token_abilities.json");
    let mut all = vec![];
    abilities(&serde_json::from_str(table).expect("table"), &mut all);
    assert!(all.len() > 20, "{}", all.len());
    for ability in all {
        let d = card("test.maker", "Artifact", json!([ability]));
        assert_eq!(super::check_inline_tokens(&d), Ok(()), "{ability}");
    }
    let vocabulary = RulesVocabulary::bundled().expect("vocabulary");
    for t in &vocabulary.predefined_tokens {
        let make = json!({"op":"CREATE_PREDEFINED_TOKEN","kind":t.name,"count":{"LITERAL":1}});
        usable("Sorcery", &spell("held", make));
        for phrase in t.faces.iter().flat_map(|f| &f.abilities) {
            usable("Artifact", &activated("held", token(phrase)));
        }
    }
}

/// Values that some keyword accepts for a parameter, simple ones first.
fn pool() -> Vec<Value> {
    let me = json!({"ref":"CONTROLLER"});
    let gain = json!({"op":"GAIN_LIFE","player":me,"amount":{"LITERAL":1}});
    let on_entry = json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}});
    vec![
        json!([{"cost":"PAY_MANA","mana":"{1}{G}"}]),
        json!({"cost":"PAY_MANA","mana":"{1}"}),
        json!("{1}"),
        json!([{"cost":"PAY_LIFE","amount":{"LITERAL":1}}]),
        json!([{"cost":"PAY_MANA","mana":"{X}{G}"}]),
        json!([{"cost":"TAP_SOURCE"}]),
        json!([{"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}]),
        json!(2),
        json!(1),
        json!(0),
        json!(-1),
        json!({"LITERAL":2}),
        json!({"X":true}),
        json!(true),
        json!(false),
        json!({"pred":"IS_CREATURE"}),
        json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
        json!({"zones":["BATTLEFIELD"],"pred":"IS_LAND"}),
        json!({"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}),
        json!([{"pred":"IS_CREATURE"}]),
        json!({"ref":"SELF"}),
        json!({"pred":"HAS_SUBTYPE","value":{"name":"Goblin"}}),
        json!({"pred":"HAS_COLOR","color":"red"}),
        json!({"player":{"players":"ALL_PLAYERS"}}),
        me.clone(),
        json!({"players":"ALL_PLAYERS"}),
        json!({"players":"OPPONENTS"}),
        json!({"pred":"IS_PLAYER"}),
        json!("CREATURE"),
        json!("PLAYER"),
        json!("FOOD"),
        json!("CARD"),
        json!("TAPPED_FISH"),
        json!("EXTRA_TURN"),
        json!("TREASURE"),
        json!("OCTOPUS"),
        json!("Creature"),
        json!("Artifact"),
        json!("Goblin"),
        json!("Human"),
        json!("Forest"),
        json!("test.partner"),
        json!("red"),
        json!("p1p1"),
        json!("+1/+1"),
        json!("time"),
        json!(["Goblin"]),
        json!(["Creature"]),
        json!(["red"]),
        json!(["Forest"]),
        json!([1, 2]),
        json!([2]),
        json!([]),
        json!([gain]),
        gain.clone(),
        json!({"kind":"ACTIVATED","abilityId":"in","cost":[{"cost":"PAY_MANA","mana":"{1}"}],"effect":[gain]}),
        json!({"kind":"ACTIVATED","abilityId":"in","isManaAbility":true,"cost":[{"cost":"TAP_SOURCE"}],"effect":[{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]}),
        json!({"kind":"TRIGGERED","abilityId":"in","trigger":on_entry,"effect":[gain]}),
        json!({"kind":"TRIGGERED","abilityId":"in","trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},"effect":[gain]}),
        json!({"kind":"STATIC","abilityId":"in","effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},"modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]}),
        json!({"kind":"SPELL","abilityId":"in","effect":[gain]}),
        json!({"kind":"KEYWORD","abilityId":"in","keyword":"FLYING"}),
        json!([{"kind":"KEYWORD","abilityId":"in","keyword":"FLYING"}]),
        json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}}),
        json!({"kind":"UNTIL_END_OF_TURN"}),
        json!({"pred":"COMPARE","cmp":"GE","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}}),
        json!([{"n":1,"abilities":[{"kind":"KEYWORD","abilityId":"in","keyword":"FLYING"}]}]),
        json!("DAMAGE"),
        json!("COMBAT"),
        json!("SELF"),
        json!("ANY"),
        json!("HAND"),
        json!("GRAVEYARD"),
        json!(["GRAVEYARD"]),
        json!(["HAND", "GRAVEYARD"]),
        json!("VENTURE"),
        json!("A"),
        json!("SEVENTH"),
        json!("FRIENDS_FOREVER"),
        json!("END"),
        json!("UPKEEP"),
    ]
}
fn expands(reg: &KeywordRegistry, id: &str, p: &Map<String, Value>) -> Result<(), KeywordError> {
    let mut k = KeywordInstanceAST::new(AbilityBase::new("s"), id);
    k.params = Some(p.clone().into_iter().collect());
    reg.expand(&k).map(|_| ())
}
/// Parameters with which each keyword expands: every value of the pool for each parameter.
fn samples() -> Vec<(String, Value)> {
    let reg = KeywordRegistry::with_all();
    let pool = pool();
    let mut out = vec![];
    for m in reg.iter() {
        // The required parameters, one by one; an error names the parameter that is wrong.
        let mut found: Vec<Map<String, Value>> = vec![];
        fn fill(
            reg: &KeywordRegistry,
            id: &str,
            at: &Map<String, Value>,
            names: &[&str],
            pool: &[Value],
            found: &mut Vec<Map<String, Value>>,
            budget: &mut u32,
        ) {
            let Some((name, rest)) = names.split_first() else {
                if expands(reg, id, at).is_ok() {
                    found.push(at.clone());
                }
                return;
            };
            for v in pool {
                if found.len() >= 40 || *budget == 0 {
                    return;
                }
                *budget -= 1;
                let mut p = at.clone();
                p.insert((*name).into(), v.clone());
                match expands(reg, id, &p) {
                    Err(KeywordError::BadParam { param, .. }) if param == *name => {}
                    _ => fill(reg, id, &p, rest, pool, found, budget),
                }
            }
        }
        let required: Vec<_> = m
            .params
            .iter()
            .filter(|p| p.required)
            .map(|p| p.name)
            .collect();
        let mut budget = 4000;
        fill(
            &reg,
            m.id,
            &Map::new(),
            &required,
            &pool,
            &mut found,
            &mut budget,
        );
        // Each optional one added to the first of them.
        let bases: Vec<_> = if found.is_empty() {
            vec![Map::new()]
        } else {
            found.iter().take(3).cloned().collect()
        };
        for base in bases {
            for q in m.params.iter().filter(|p| !p.required) {
                for v in &pool {
                    let mut p = base.clone();
                    p.insert(q.name.into(), v.clone());
                    if expands(&reg, m.id, &p).is_ok() {
                        found.push(p);
                    }
                }
            }
        }
        let distinct: BTreeMap<String, Map<String, Value>> = found
            .into_iter()
            .map(|p| (Value::Object(p.clone()).to_string(), p))
            .collect();
        out.extend(
            distinct
                .into_values()
                .map(|p| (m.id.to_owned(), Value::Object(p))),
        );
    }
    out
}

/// REQ-ING-008, REQ-DSL-014: no keyword stands for an instruction or a mana ability that the host can't
/// run, printed or granted, with any parameters of the pool. The host runs none of them by a procedure
/// of its own that the check would have to know.
#[test]
fn req_ing_008_every_keyword_stays_accepted() {
    let samples = samples();
    let names: BTreeSet<_> = samples.iter().map(|(name, _)| name.as_str()).collect();
    let missing: Vec<_> = KeywordRegistry::with_all()
        .ids()
        .into_iter()
        .filter(|id| !names.contains(id))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
    for (name, params) in &samples {
        let printed = json!({"kind":"KEYWORD","abilityId":"held","keyword":name,"params":params});
        let grant = json!({"op":"ADD_KEYWORD","keyword":name,"params":params});
        for held in [printed, grants("held", grant)] {
            assert_eq!(fault_of(&held), None, "{held}");
        }
    }
}

/// REQ-ING-008, R12: the instruction is found under any nesting, and never where there is none. The
/// work grows with the size of the definition, not with the power of its depth.
#[test]
fn req_ing_008_nested_abilities_are_bounded() {
    let mut rng = SplitMix64::new(446);
    let mut pick = |n: usize| (rng.next_u64() % n as u64) as usize;
    for round in 0..200 {
        let bad = round % 2 == 0;
        let mut i = if bad { nope() } else { gain(1) };
        // The parser reads 127 levels of JSON, and each step adds up to nine.
        for _ in 0..pick(10) {
            let mut around = nestings(&i);
            i = around.swap_remove(pick(around.len()));
        }
        let held = match pick(4) {
            0 => spell("held", i),
            1 => activated("held", i),
            2 => triggered("held", i),
            _ => replaces("held", json!([instead(&i)])),
        };
        let found = fault_of(&held);
        assert_eq!(found.is_some(), bad, "{held}");
        assert!(
            found.is_none_or(|why| why.contains("native.nope@1")),
            "{held}"
        );
    }
    // Every level holds the next one in its parameter and twice in its expansion.
    for bad in [true, false] {
        let mut ability = activated("inner", if bad { nope() } else { gain(1) });
        for _ in 0..24 {
            ability = json!({"kind":"KEYWORD","abilityId":"held","keyword":"BACKUP",
                "params":{"n":1,"ability":ability}});
        }
        assert_eq!(fault_of(&ability).is_some(), bad);
    }
}

/// REQ-ING-008, REQ-API-002: play is unchanged under the Warn policy. A trigger, an activated ability, a
/// spell or a replacement with such an instruction does nothing at all, and nothing is reported. In a
/// chosen mode of a trigger only the instruction is left out, with a report.
#[test]
fn req_api_002_play_leaves_out_what_registration_refuses() {
    let whole = |mut ability: Value| {
        ability["effect"] = json!([gain(7), nope()]);
        ability
    };
    let mut life = mana(
        json!([cost_of_life()]),
        json!([native("native.mana.add", 1)]),
    );
    life["abilityId"] = json!("life");
    let mut untap = triggered("held", gain(7));
    untap["effect"] = json!([{"op":"IF","cond":{"pred":"COMPARE","cmp":"EQ","lhs":{"LITERAL":1},
        "rhs":{"LITERAL":2}},"then":[nope()]}, gain(7)]);
    for (kind, ability) in [
        ("Artifact", whole(triggered("held", gain(1)))),
        ("Artifact", whole(activated("held", gain(1)))),
        ("Sorcery", whole(spell("held", gain(1)))),
        ("Artifact", replaces("held", json!([instead(&nope())]))),
        ("Artifact", untap),
        ("Artifact", life),
    ] {
        let (lives, _, why) = play_modes(kind, &ability);
        assert_eq!(lives, [20].into(), "{ability}");
        assert_eq!(why, Vec::<String>::new(), "{ability}");
    }
    let mode = json!({"id":"m","effect":[gain(3), nope(), gain(4)]});
    let (lives, offered, why) = play_modes("Artifact", &modal(triggered("held", gain(1)), &[mode]));
    assert!(lives.contains(&27), "{lives:?}");
    assert!(lives.iter().all(|n| (n - 20) % 7 == 0), "{lives:?}");
    assert!(!offered.is_empty());
    assert!(
        !why.is_empty() && why.iter().all(|w| w.contains("native.nope")),
        "{why:?}"
    );
}
