// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An ability with something that a live match can never carry out is UNSUPPORTED at registration
//! with a fault that names it, and is refused as an override; what works stays accepted, and play
//! is as before (REQ-ING-007, REQ-ING-008, REQ-DSL-015; issue #446). Black-box: public engine API
//! and DSL JSON only; synthetic cards.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::support::{CardOverride, Change, Selector};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::{FaceKind, LayoutBehavior, SupportStatus};
use fineprint_dsl::vocab::RulesVocabulary;
use support::*;

/// Ids that occur in a fault only when it names them.
const OWN: &str = "zq_own";
const INNER: &str = "zq_inner";
const BEAR: &str = "test.bear";
const RITE: &str = "test.rite";
/// The unknown native of the issue, as a fault names it.
const NOPE: &str = "native.nope@1";
const NATIVE: &str = "NATIVE_EFFECT";
const REVEAL: &str = "native.mana.reveal_top";

// ---------------------------------------------------------------------------------------------
// Instructions and abilities.

fn native(id: &str, version: u32, params: Value) -> Value {
    json!({"op": NATIVE, "id": id, "version": version, "params": params})
}
/// An instruction that no live match can carry out.
fn nope() -> Value {
    native("native.nope", 1, json!({}))
}
/// "{T}: Add", without the cost.
fn add(mana: &str) -> Value {
    native("native.mana.add", 1, json!({ "mana": mana }))
}
fn extra_turn() -> Value {
    native("native.turn.extra_turn", 1, json!({"player": 1}))
}
fn on_entering() -> Value {
    json!({"kind": "ENTERS", "subject": itself()})
}
fn trig(id: &str, effect: Value) -> Value {
    triggered(id, on_entering(), effect)
}
fn act(id: &str, effect: Value) -> Value {
    activated(id, json!([mana("{0}")]), effect)
}
fn spell(effect: Value) -> Value {
    json!({"kind": "SPELL", "abilityId": OWN, "effect": effect})
}
/// `ability` with "choose one" of these modes in place of its effect.
fn modal(mut ability: Value, modes: Value) -> Value {
    ability["effect"] = json!([]);
    ability["modes"] = json!({"min": 1, "max": 1, "modes": modes});
    ability
}
fn mode(id: &str, effect: Value) -> Value {
    json!({"id": id, "effect": effect})
}
fn instead(id: &str, instructions: Value) -> Value {
    replacing(
        id,
        "DRAWN",
        you(),
        json!([{"op": "INSTEAD", "instructions": instructions}]),
    )
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
/// "Until end of turn, creatures have `ability`."
fn grant(ability: &Value) -> Value {
    change(
        "6",
        creatures(),
        json!({"op": "ADD_ABILITY", "ability": ability}),
    )
}
/// "Creatures have `ability`."
fn static_grant(ability: &Value) -> Value {
    fixed(
        OWN,
        json!([{"type": "CHAR", "layer": "6", "affected": creatures(),
            "modification": {"op": "ADD_ABILITY", "ability": ability}}]),
    )
}
fn delayed(effect: &Value) -> Value {
    json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": effect,
        "trigger": {"mode": "EVENT", "event": {"kind": "ENTERS", "subject": of_type("Artifact")}}})
}

/// The card type that can have this ability.
fn kind_for(ability: &Value) -> &'static str {
    match ability["kind"].as_str() {
        Some("SPELL") => "Sorcery",
        Some("KEYWORD") => "Creature",
        _ => "Artifact",
    }
}
fn holder(ability: &Value) -> CardDefinitionDSL {
    card(THING, kind_for(ability), &[], "{0}", json!([ability]))
}
fn land(ability: &Value) -> CardDefinitionDSL {
    card(THING, "Land", &[], "{0}", json!([ability]))
}
/// An artifact whose back face has the ability.
fn back(ability: &Value) -> CardDefinitionDSL {
    let mut d = thing(json!([]));
    let mut back = d.faces[0].clone();
    back.face_kind = FaceKind::Back;
    back.name = "test.back".into();
    back.mana_cost = None;
    back.abilities = serde_json::from_value(json!([ability])).unwrap();
    d.faces.push(back);
    d.layout = LayoutBehavior::DfcNonmodal;
    d.seal().unwrap()
}

/// The three kinds of ability of the issue around an effect, with the kind's name.
fn kinds(effect: &Value) -> [(&'static str, Value); 3] {
    [
        ("TRIGGERED", trig(OWN, effect.clone())),
        ("ACTIVATED", act(OWN, effect.clone())),
        ("SPELL", spell(effect.clone())),
    ]
}

type Nest = (&'static str, fn(&Value) -> Value);

/// Every instruction with instructions of its own, around a list of instructions. The branches of
/// the conditions here are never taken.
const NESTS: [Nest; 14] = [
    (
        "then, not taken",
        |b| json!({"op": "IF", "cond": always(false), "then": b}),
    ),
    (
        "then, taken",
        |b| json!({"op": "IF", "cond": always(true), "then": b}),
    ),
    (
        "else, not taken",
        |b| json!({"op": "IF", "cond": always(true), "then": [gain(1)], "else": b}),
    ),
    (
        "for each",
        |b| json!({"op": "FOR_EACH", "iterator": {"players": "ALL_PLAYERS"}, "body": b}),
    ),
    ("repeat", |b| repeat(lit(1), b.clone())),
    ("repeat, zero times", |b| repeat(lit(0), b.clone())),
    (
        "repeat while",
        |b| json!({"op": "REPEAT_WHILE", "cond": always(false), "maxIter": 2, "body": b}),
    ),
    ("may", |b| may(b.clone())),
    (
        "unless",
        |b| json!({"op": "UNLESS", "payer": you(), "cost": [mana("{1}")], "body": b}),
    ),
    ("choose mode, first", |b| choose(b, true)),
    ("choose mode, last", |b| choose(b, false)),
    ("delayed trigger", delayed),
    (
        "reflexive trigger",
        |b| json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": [gain(1)], "effect": b}),
    ),
    (
        "reflexive action",
        |b| json!({"op": "REFLEXIVE_TRIGGER", "ifActionTaken": b, "effect": [gain(1)]}),
    ),
];
fn choose(body: &Value, first: bool) -> Value {
    let mut modes = vec![mode("zq_a", body.clone()), mode("zq_b", json!([gain(1)]))];
    if !first {
        modes.reverse();
    }
    json!({"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1, "modes": modes})
}

// ---------------------------------------------------------------------------------------------
// Registration.

fn judged(d: &CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let (engine, faults) = register(std::slice::from_ref(d));
    let status = engine.card_definition(&d.card_def_id).unwrap();
    (status.support_status, faults)
}
#[track_caller]
fn accepted(d: &CardDefinitionDSL) {
    assert_eq!(judged(d), (SupportStatus::AutoParsed, vec![]));
}
/// UNSUPPORTED, with one fault that contains every one of `parts`.
#[track_caller]
fn refused(d: &CardDefinitionDSL, parts: &[&str]) {
    let (status, faults) = judged(d);
    assert!(
        status == SupportStatus::Unsupported
            && faults.iter().any(|f| parts.iter().all(|p| f.contains(p))),
        "wanted UNSUPPORTED and {parts:?}, got {status:?} {faults:?}"
    );
}
/// Overrides `old` with `change` and gives whether that was accepted. A refusal has a reason and
/// changes nothing.
#[track_caller]
fn overridden(old: &CardDefinitionDSL, change: Change) -> bool {
    let (mut engine, faults) = register(std::slice::from_ref(old));
    assert_eq!(faults, Vec::<String>::new(), "the old definition");
    let before = engine.card_definition(&old.card_def_id).cloned().unwrap();
    let report = engine.register_card_overrides(vec![CardOverride {
        source_id: old.card_def_id.clone(),
        rules_text_hash: old.source.rules_text_hash.clone(),
        override_source: None,
        change,
        tests: vec![],
    }]);
    assert_eq!(
        report.accepted.len() + report.rejected.len(),
        1,
        "{report:?}"
    );
    let ok = report.rejected.is_empty();
    if !ok {
        assert!(!report.rejected[0].reason.is_empty());
        assert_eq!(engine.card_definition(&old.card_def_id), Some(&before));
    }
    ok
}
/// The whole definition of `new`, and only its ability [`OWN`].
fn changes(new: &CardDefinitionDSL, ability: &Value) -> [Change; 2] {
    [
        Change::Definition(Box::new(new.clone())),
        Change::Ability(
            Selector::Id(OWN.into()),
            Box::new(serde_json::from_value(ability.clone()).unwrap()),
        ),
    ]
}
/// The card with `good` is accepted; the one with `bad` has a fault with all `parts` and is
/// refused as an override of the first, whole or as one ability.
#[track_caller]
fn only_bad(good: &Value, bad: &Value, parts: &[&str]) {
    let old = holder(good);
    accepted(&old);
    for change in changes(&old, good) {
        assert!(overridden(&old, change), "the control override is refused");
    }
    let new = holder(bad);
    refused(&new, parts);
    for change in changes(&new, bad) {
        assert!(!overridden(&old, change), "the override is accepted");
    }
}

/// REQ-ING-008, REQ-ING-007 (the table of the issue, registration): an unknown native in a
/// triggered, an activated and a spell ability, wherever it stands in the effect.
#[test]
fn req_ing_008_unknown_native_is_a_fault_in_every_kind_of_ability() {
    let mut cases = vec![];
    for (at, effect) in [
        ("alone", json!([nope()])),
        ("last", json!([gain(1), nope()])),
        ("first", json!([nope(), gain(1)])),
        ("twice", json!([nope(), nope()])),
    ] {
        for (kind, ability) in kinds(&effect) {
            cases.push((format!("{kind}, {at}"), (kind, ability)));
        }
    }
    each_case(cases, |(kind, ability)| {
        refused(&holder(&ability), &[OWN, kind, NATIVE, NOPE]);
    });
}

/// REQ-ING-007, REQ-ING-008 (the table of the issue, override): the same abilities are refused as
/// overrides, as a definition and as a single ability; without the native both are accepted.
#[test]
fn req_ing_007_unknown_native_is_refused_as_an_override() {
    let good = kinds(&json!([gain(1)]));
    let bad = kinds(&json!([gain(1), nope()]));
    let cases = good.into_iter().zip(bad);
    let cases = cases.map(|((kind, good), (_, bad))| (kind.to_owned(), (good, bad)));
    each_case(cases, |(good, bad)| {
        let old = holder(&good);
        for change in changes(&old, &good) {
            assert!(overridden(&old, change), "the control is refused");
        }
        for change in changes(&holder(&bad), &bad) {
            assert!(!overridden(&old, change), "accepted");
        }
    });
}

/// REQ-ING-008: the other abilities of a card don't hide the faulty one, and the fault names
/// only that one.
#[test]
fn req_ing_008_the_fault_names_the_faulty_ability_of_several() {
    let other = |id: &str| act(id, json!([gain(1)]));
    let bad = trig(OWN, json!([nope()]));
    for abilities in [
        json!([bad, other("zq_other")]),
        json!([other("zq_other"), bad]),
    ] {
        let d = thing(abilities);
        refused(&d, &[OWN, "TRIGGERED", NATIVE, NOPE]);
        let (_, faults) = judged(&d);
        assert!(faults.iter().all(|f| !f.contains("zq_other")), "{faults:?}");
    }
}

/// REQ-ING-008: a mode of a triggered, an activated and a spell ability, first or last.
#[test]
fn req_ing_008_a_mode_is_checked() {
    let mut cases = vec![];
    for first in [true, false] {
        let modes = |effect: Value| {
            let mut all = vec![mode("a", effect), mode("b", json!([gain(7)]))];
            if !first {
                all.reverse();
            }
            json!(all)
        };
        let good = kinds(&json!([]));
        for (kind, ability) in good {
            let good = modal(ability.clone(), modes(json!([gain(1)])));
            let bad = modal(ability, modes(json!([gain(1), nope()])));
            cases.push((format!("{kind}, first: {first}"), (kind, good, bad)));
        }
    }
    each_case(cases, |(kind, good, bad)| {
        only_bad(&good, &bad, &[OWN, kind, NATIVE, NOPE]);
    });
}

/// REQ-ING-008: every instruction that holds instructions, in each kind of ability: branches
/// that are never taken, loops, choices, delayed and reflexive triggers.
#[test]
fn req_ing_008_nested_instructions_are_checked() {
    let mut cases = vec![];
    for (name, nest) in NESTS {
        let good = kinds(&json!([nest(&json!([gain(1)]))]));
        let bad = kinds(&json!([gain(1), nest(&json!([gain(1), nope()]))]));
        for ((kind, good), (_, bad)) in good.into_iter().zip(bad) {
            cases.push((format!("{name}, {kind}"), (good, bad)));
        }
    }
    each_case(cases, |(good, bad)| {
        only_bad(&good, &bad, &[OWN, NATIVE, NOPE]);
    });
}

/// REQ-ING-008: the instructions of INSTEAD in a replacement ability, also within a branch.
#[test]
fn req_ing_008_instead_is_checked() {
    let good = instead(OWN, json!([gain(1)]));
    let branch = json!({"op": "IF", "cond": always(false), "then": [nope()]});
    for effect in [
        json!([nope()]),
        json!([gain(1), nope()]),
        json!([gain(1), branch]),
    ] {
        let bad = instead(OWN, effect);
        only_bad(&good, &bad, &[OWN, "REPLACEMENT", NATIVE, NOPE]);
    }
}

/// REQ-ING-008: an ability that another one grants. The fault names both, and the kind of the
/// granted one.
#[test]
fn req_ing_008_granted_abilities_are_checked() {
    let inner = |effect: Value| {
        [
            ("TRIGGERED", trig(INNER, effect.clone())),
            ("ACTIVATED", act(INNER, effect.clone())),
            ("REPLACEMENT", instead(INNER, effect.clone())),
            (
                "TRIGGERED",
                modal(
                    trig(INNER, json!([])),
                    json!([mode("a", json!([gain(1)])), mode("b", effect)]),
                ),
            ),
        ]
    };
    type Around = fn(&Value) -> Value;
    let grants: [(&str, Around); 8] = [
        ("static", static_grant),
        ("spell", |a| spell(json!([grant(a)]))),
        ("activated", |a| act(OWN, json!([grant(a)]))),
        ("triggered", |a| trig(OWN, json!([grant(a)]))),
        ("one of several", |a| {
            let all =
                json!({"op": "ADD_ABILITIES", "abilities": [act("zq_plain", json!([gain(1)])), a]});
            spell(json!([change("6", creatures(), all)]))
        }),
        ("delayed", |a| {
            act(OWN, json!([delayed(&json!([grant(a)]))]))
        }),
        ("not taken", |a| {
            spell(json!([{"op": "IF", "cond": always(false), "then": [grant(a)]}]))
        }),
        ("keyword parameter", |a| {
            keyword(OWN, "BACKUP", json!({"n": 1, "ability": a}))
        }),
    ];
    let mut cases = vec![];
    for (how, around) in grants {
        let good = inner(json!([gain(1)]));
        let bad = inner(json!([gain(1), nope()]));
        for (i, ((kind, good), (_, bad))) in good.into_iter().zip(bad).enumerate() {
            cases.push((
                format!("{how}, {i} {kind}"),
                (kind, around(&good), around(&bad)),
            ));
        }
    }
    each_case(cases, |(kind, good, bad)| {
        only_bad(&good, &bad, &[OWN, INNER, kind, NATIVE, NOPE]);
    });
}

/// REQ-ING-008: a granted ability that grants the faulty one.
#[test]
fn req_ing_008_an_ability_granted_by_a_granted_ability_is_checked() {
    let twice = |effect: Value| {
        let middle = trig("zq_middle", json!([grant(&act(INNER, effect))]));
        static_grant(&middle)
    };
    only_bad(
        &twice(json!([gain(1)])),
        &twice(json!([nope()])),
        &[OWN, INNER, "ACTIVATED", NATIVE, NOPE],
    );
}

/// REQ-ING-008: an ability of a land and an ability of a back face.
#[test]
fn req_ing_008_lands_and_back_faces_are_checked() {
    type On = fn(&Value) -> CardDefinitionDSL;
    let faces: [(&str, On); 2] = [("land", land), ("back face", back)];
    let mut cases = vec![];
    for (name, on) in faces {
        let good = kinds(&json!([gain(1)])).into_iter();
        let bad = kinds(&json!([gain(1), nope()])).into_iter();
        // Neither is a card that is a spell with effects.
        for ((kind, good), (_, bad)) in good.zip(bad).take(2) {
            cases.push((format!("{name}, {kind}"), (kind, on(&good), on(&bad))));
        }
    }
    each_case(cases, |(kind, good, bad)| {
        accepted(&good);
        refused(&bad, &[OWN, kind, NATIVE, NOPE]);
        let whole = |d: &CardDefinitionDSL| Change::Definition(Box::new(d.clone()));
        assert!(overridden(&good, whole(&good)));
        assert!(!overridden(&good, whole(&bad)), "the override is accepted");
    });
}

/// REQ-DSL-015, REQ-ING-008: natives that exist at version 1 only, at another version.
#[test]
fn req_dsl_015_known_native_at_an_unknown_version_is_a_fault() {
    let mut cases = vec![];
    for (id, params) in [
        ("native.mana.add", json!({"mana": "{G}"})),
        ("native.turn.extra_turn", json!({"player": 1})),
    ] {
        for version in [2, 7, u32::MAX] {
            let good = kinds(&json!([native(id, 1, params.clone())]));
            let bad = kinds(&json!([native(id, version, params.clone())]));
            for ((kind, good), (_, bad)) in good.into_iter().zip(bad) {
                let key = format!("{id}@{version}");
                cases.push((format!("{key}, {kind}"), (kind, key, good, bad)));
            }
        }
    }
    each_case(cases, |(kind, key, good, bad)| {
        only_bad(&good, &bad, &[OWN, kind, NATIVE, &key]);
    });
}

/// REQ-DSL-015, REQ-ING-008: the ids that only a mana ability can use are unknown natives in any
/// other ability, a triggered mana ability included.
#[test]
fn req_dsl_015_ids_of_mana_abilities_are_a_fault_elsewhere() {
    for id in ["test.add_mana", "core.add_mana", "add_mana", REVEAL] {
        let call = native(id, 1, json!({"mana": "{G}", "life": 1}));
        let key = format!("{id}@1");
        for (kind, mut ability) in kinds(&json!([call])) {
            refused(&holder(&ability), &[OWN, kind, NATIVE, &key]);
            if kind == "TRIGGERED" {
                ability["isManaAbility"] = json!(true);
                refused(&holder(&ability), &[OWN, kind, NATIVE, &key]);
            }
        }
    }
}

/// REQ-ING-008: the abilities of an inline token are phrases, so an instruction can't stand in
/// one. An ability in the place of a phrase is never accepted.
#[test]
fn req_ing_008_inline_token_with_an_ability_object_is_not_accepted() {
    let token = |ability: Value| {
        json!([{"op": "CREATE_TOKEN", "count": lit(1),
            "inline": {"cardTypes": ["Artifact"], "abilities": [ability]}}])
    };
    each_case(
        kinds(&token(trig(INNER, json!([nope()])))).map(|(kind, a)| (kind.to_owned(), a)),
        |ability| {
            let (status, faults) = judged(&holder(&ability));
            assert_eq!(status, SupportStatus::Unsupported);
            assert!(faults.iter().any(|f| f.contains(OWN)), "{faults:?}");
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Mana abilities.

fn sacrifice(selector: Value, count: i64) -> Value {
    json!({"cost": "SACRIFICE", "selector": selector, "count": lit(count)})
}
fn pay_life() -> Value {
    json!({"cost": "PAY_LIFE", "amount": lit(1)})
}
fn mana_ability(id: &str, cost: Value, effect: Value) -> Value {
    let mut a = activated(id, cost, effect);
    a["isManaAbility"] = json!(true);
    a
}
/// "{T}: `effect`", as a mana ability.
fn makes(effect: Value) -> Value {
    mana_ability(OWN, json!([tap()]), effect)
}
fn green() -> Value {
    makes(json!([add("{G}")]))
}
/// The costs that a mana ability can have.
fn mana_costs() -> [(&'static str, Value); 6] {
    [
        ("{T}", json!([tap()])),
        ("{1}, {T}", json!([mana("{1}"), tap()])),
        ("{T}, pay life", json!([tap(), pay_life()])),
        ("{T}, sacrifice", json!([tap(), sacrifice(itself(), 1)])),
        ("sacrifice, {T}", json!([sacrifice(itself(), 1), tap()])),
        ("sacrifice", json!([sacrifice(itself(), 1)])),
    ]
}

/// REQ-ING-008: a mana ability with a cost that can't be paid for it, by itself and granted. The
/// fault names the cost. The costs that can be paid are played in `spec_api_cost_fixes_mana.rs`.
#[test]
fn req_ing_008_mana_ability_with_another_cost_is_a_fault() {
    let none = json!({"cost": "PAY_LIFE", "amount": lit(0)});
    let mill = json!({"cost": "MILL", "amount": lit(1)});
    let library = json!({"cost": "PUT_IN_LIBRARY", "zone": "BATTLEFIELD", "selector": itself(),
        "bottom": true});
    let costs = [
        (json!([pay_life(), none]), "PAY_LIFE"),
        (json!([mana("{X}")]), "PAY_MANA"),
        (json!([mana("{X}"), tap()]), "PAY_MANA"),
        (json!([tap(), mana("{0}")]), "PAY_MANA"),
        (
            json!([mana("{1}"), tap(), sacrifice(itself(), 2)]),
            "SACRIFICE",
        ),
        (json!([tap(), sacrifice(itself(), 2)]), "SACRIFICE"),
        // CR 605.1a: with these it is no mana ability.
        (json!([tap(), mill]), "MILL"),
        (json!([library]), "PUT_IN_LIBRARY"),
        (
            json!([{"cost": "COMPOSITE", "costs": [tap(), mana("{X}")]}]),
            "PAY_MANA",
        ),
        // Each part is fine, but not twice.
        (json!([tap(), tap()]), "cost"),
        (json!([sacrifice(itself(), 1), tap(), tap()]), "cost"),
    ];
    let cases = costs.map(|(cost, item)| (cost.to_string(), (cost, item)));
    each_case(cases, |(cost, item)| {
        let bad = |id: &str| mana_ability(id, cost.clone(), json!([add("{G}")]));
        let parts = [OWN, "mana ability", "cost", item];
        only_bad(&green(), &bad(OWN), &parts);
        let good = static_grant(&mana_ability(INNER, json!([tap()]), json!([add("{G}")])));
        let parts = [OWN, INNER, "mana ability", "cost", item];
        only_bad(&good, &static_grant(&bad(INNER)), &parts);
    });
}

/// REQ-ING-008: a mana ability with a target, of its own or of a mode, and one with modes.
#[test]
fn req_ing_008_mana_ability_with_a_target_or_a_mode_is_a_fault() {
    let targets = json!([target(0, creatures())]);
    let mut aimed = green();
    aimed["targets"] = targets.clone();
    only_bad(&green(), &aimed, &[OWN, "mana ability", "target"]);
    let modes = |first: Value| json!([first, mode("b", json!([add("{R}")]))]);
    let plain = modal(green(), modes(mode("a", json!([add("{G}")]))));
    only_bad(&green(), &plain, &[OWN, "mana ability", "mode"]);
    let mut first = mode("a", json!([add("{G}")]));
    first["targets"] = targets;
    let aimed = modal(green(), modes(first));
    refused(&holder(&aimed), &[OWN, "mana ability"]);
}

/// REQ-ING-008: a loyalty ability that says it is a mana ability, by its flag and by its cost.
#[test]
fn req_ing_008_mana_ability_that_is_a_loyalty_ability_is_a_fault() {
    let mut flagged = green();
    flagged["isLoyalty"] = json!(true);
    only_bad(&green(), &flagged, &[OWN, "mana ability", "loyalty"]);
    let cost = json!([{"cost": "LOYALTY", "delta": lit(1)}]);
    let mut paid = mana_ability(OWN, cost, json!([add("{G}")]));
    for flag in [false, true] {
        if flag {
            paid["isLoyalty"] = json!(true);
        }
        let (status, faults) = judged(&holder(&paid));
        assert_eq!(status, SupportStatus::Unsupported);
        // Either reason is right.
        assert!(
            faults.iter().any(|f| f.contains(OWN)
                && f.contains("mana ability")
                && (f.contains("loyalty") || f.contains("cost") && f.contains("LOYALTY"))),
            "{faults:?}"
        );
    }
}

/// REQ-ING-008, REQ-DSL-015: a mana ability that does something else than add fixed mana to its
/// controller's pool. The fault names the output.
#[test]
fn req_ing_008_mana_ability_with_another_output_is_a_fault() {
    let with = |params: Value| native("native.mana.add", 1, params);
    let reveal = |params: Value| native(REVEAL, 1, params);
    let good_reveal = reveal(json!({"mana": "{G}", "life": 1}));
    let effects = [
        ("no mana", json!([gain(1)])),
        (
            "mana and two cards",
            json!([add("{G}"), {"op": "DRAW", "player": you(), "count": lit(2)}]),
        ),
        ("life and mana", json!([gain(1), add("{G}")])),
        (
            "a branch",
            json!([{"op": "IF", "cond": always(true), "then": [add("{G}")]}]),
        ),
        ("another native", json!([extra_turn()])),
        ("mana and another native", json!([add("{G}"), extra_turn()])),
        ("an unknown native", json!([add("{G}"), nope()])),
        (
            "for an opponent",
            json!([with(json!({"mana": "{G}", "player": foes()}))]),
        ),
        (
            "the second for an opponent",
            json!([add("{G}"), with(json!({"mana": "{G}", "player": foes()}))]),
        ),
        ("a generic symbol", json!([add("{1}")])),
        ("a hybrid symbol", json!([add("{G/W}")])),
        ("no symbol", json!([with(json!({}))])),
        (
            "amount zero",
            json!([with(json!({"mana": "{G}", "amount": 0}))]),
        ),
        (
            "an amount that is no number",
            json!([with(json!({"mana": "{G}", "amount": "X"}))]),
        ),
        (
            "wrong version",
            json!([native("native.mana.add", 2, json!({"mana": "{G}"}))]),
        ),
        (
            "wrong version of an older id",
            json!([native("core.add_mana", 2, json!({"mana": "{G}"}))]),
        ),
        (
            "reveal and more mana",
            json!([good_reveal.clone(), add("{G}")]),
        ),
        (
            "more mana and reveal",
            json!([add("{G}"), good_reveal.clone()]),
        ),
        ("reveal twice", json!([good_reveal.clone(), good_reveal])),
        (
            "reveal without life",
            json!([reveal(json!({"mana": "{G}"}))]),
        ),
        (
            "reveal colorless",
            json!([reveal(json!({"mana": "{C}", "life": 1}))]),
        ),
        (
            "reveal two symbols",
            json!([reveal(json!({"mana": "{G}{G}", "life": 1}))]),
        ),
        (
            "reveal, amount two",
            json!([reveal(json!({"mana": "{G}", "life": 1, "amount": 2}))]),
        ),
        (
            "reveal, wrong version",
            json!([native(
                "native.mana.reveal_top",
                2,
                json!({"mana": "{G}", "life": 1})
            )]),
        ),
    ];
    each_case(effects.map(|(n, e)| (n.to_owned(), e)), |effect| {
        only_bad(&green(), &makes(effect), &[OWN, "mana ability", "output"]);
    });
}

/// REQ-ING-008, REQ-DSL-015: the mana abilities that work stay accepted: each id that adds mana,
/// with each cost and output, on an artifact, a land and a back face, printed and granted; and
/// each gives its mana in a match.
#[test]
fn req_ing_008_control_mana_abilities_that_work() {
    let of = |id: &str, params: Value| json!([native(id, 1, params)]);
    let plain = json!({"mana": "{G}"});
    // It adds its mana for each nonland card revealed, one of each player.
    let mut outputs = vec![(
        "reveal".to_owned(),
        of("native.mana.reveal_top", json!({"mana": "{G}", "life": 0})),
        2,
    )];
    for id in [
        "native.mana.add",
        "test.add_mana",
        "core.add_mana",
        "add_mana",
    ] {
        outputs.push((id.to_owned(), of(id, plain.clone()), 1));
    }
    for (name, params, n) in [
        ("two symbols", json!({"mana": "{W}{C}"}), 2),
        ("amount", json!({"mana": "{U}", "amount": 3}), 3),
        ("player", json!({"mana": "{B}", "player": you()}), 1),
    ] {
        outputs.push((name.to_owned(), of("native.mana.add", params), n));
    }
    outputs.push((
        "two instructions".into(),
        json!([add("{R}"), native("add_mana", 1, plain)]),
        2,
    ));
    let mut cases = vec![];
    for (name, effect, n) in outputs {
        for (how, cost) in mana_costs() {
            cases.push((format!("{name}, {how}"), (cost, effect.clone(), n)));
        }
    }
    each_case(cases, |(cost, effect, n)| {
        let printed = mana_ability(OWN, cost.clone(), effect.clone());
        let granted = static_grant(&mana_ability(INNER, cost.clone(), effect));
        for d in [
            holder(&printed),
            land(&printed),
            back(&printed),
            holder(&granted),
        ] {
            accepted(&d);
        }
        let mut l = open(&[holder(&printed)]);
        let it = field(&mut l.t, THING);
        if cost.to_string().contains("PAY_MANA") {
            pool(&mut l.t, units(1, &["ability"]));
        }
        assert!(ability_offered(&l.t, it, OWN));
        l.activate(it, OWN);
        assert_eq!(mana_left(&l.t), n);
        let left = l.t.objects("battlefield", THING);
        if cost.to_string().contains("SACRIFICE") {
            assert!(left.is_empty(), "{left:?}");
        } else {
            assert_eq!(left[0]["status"]["tapped"], true);
        }
        assert_eq!(l.counted(), (0, 0));
        l.goes_on();
    });
}

// ---------------------------------------------------------------------------------------------
// Other controls.

/// REQ-ING-008 (issue #446): every predefined token, made by a spell and by a trigger, and an
/// inline token with each of its phrases and with keywords. The abilities of a token are phrases,
/// so no unsupported instruction can stand in one: all are accepted.
#[test]
fn req_ing_008_control_predefined_and_inline_tokens() {
    let vocabulary = RulesVocabulary::bundled().unwrap();
    assert!(vocabulary.predefined_tokens.len() > 10);
    let inline = |face: &Value, abilities: Value| {
        let mut inline = json!({"cardTypes": face["cardTypes"], "subtypes": face["subtypes"],
            "abilities": abilities});
        for k in ["power", "toughness"] {
            if !face[k].is_null() {
                inline[k] = face[k].clone();
            }
        }
        json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": inline})
    };
    let mut cases = vec![];
    for t in &vocabulary.predefined_tokens {
        let make = json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": t.name, "count": lit(1)});
        cases.push((t.name.clone(), make));
        for face in json!(t)["faces"].as_array().unwrap() {
            for phrase in face["abilities"].as_array().unwrap() {
                cases.push((
                    format!("{}: {phrase}", t.name),
                    inline(face, json!([phrase])),
                ));
            }
        }
    }
    let body = json!({"cardTypes": ["Creature"], "subtypes": [], "power": 1, "toughness": 1});
    for phrase in ["flying", "haste", "trample", "vigilance"] {
        cases.push((phrase.to_owned(), inline(&body, json!([phrase]))));
    }
    each_case(cases, |make| {
        for (_, ability) in kinds(&json!([make])) {
            accepted(&holder(&ability));
        }
        let mut l = open(&[ritual(RITE, json!([make, gain(3)])), bear(BEAR, json!([]))]);
        field(&mut l.t, BEAR);
        l.play(RITE);
        assert_eq!((l.life(), l.counted()), ((23, 20), (0, 0)));
        l.goes_on();
    });
}

/// REQ-ING-008 (issue #446): the predefined tokens whose mana ability is used in a match.
#[test]
fn req_ing_008_control_predefined_mana_tokens_give_mana() {
    for kind in ["Treasure", "Gold", "Powerstone", "Heartwood"] {
        let make = json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": kind, "count": lit(1)});
        let mut l = open(&[ritual(RITE, json!([make]))]);
        l.play(RITE);
        assert_eq!(l.tokens(), 1, "{kind}");
        let use_it = actions(&l.t)
            .into_iter()
            .find(|a| matches!(a, R::Activate { .. }));
        l.send(use_it.unwrap_or_else(|| panic!("{kind} is not offered")));
        assert_eq!((mana_left(&l.t), l.counted()), (1, (0, 0)), "{kind}");
        l.goes_on();
    }
}

/// REQ-DSL-015, REQ-ING-008: natives that exist, in each kind of ability, and working in a
/// trigger.
#[test]
fn req_dsl_015_control_registered_natives() {
    let natives = [
        extra_turn(),
        add("{G}"),
        native("native.damage.remove_all", 1, json!({"objects": itself()})),
    ];
    for call in &natives {
        for (_, ability) in kinds(&json!([call, gain(1)])) {
            accepted(&holder(&ability));
        }
    }
    let mut l = open(&[thing(json!([trig(OWN, json!([gain(5), add("{G}")]))]))]);
    let it = in_hand(&mut l.t, THING);
    l.take(it);
    l.resolve();
    assert_eq!((l.life(), l.counted()), ((25, 20), (0, 0)));
    assert_eq!(mana_left(&l.t), 1);
    l.goes_on();
}

/// REQ-ING-008 (issue #446): keywords that work stay accepted, next to an ability and alone.
#[test]
fn req_ing_008_control_common_keywords() {
    let one = json!([mana("{1}")]);
    let of_creatures = [
        ("FLYING", Value::Null),
        ("HASTE", Value::Null),
        ("TRAMPLE", Value::Null),
        ("VIGILANCE", Value::Null),
        ("LIFELINK", Value::Null),
        ("DEATHTOUCH", Value::Null),
        ("FIRST_STRIKE", Value::Null),
        ("INDESTRUCTIBLE", Value::Null),
        ("FLASH", Value::Null),
        ("PROWESS", Value::Null),
        ("PERSIST", Value::Null),
        ("UNDYING", Value::Null),
        ("WARD", json!({"cost": one})),
        ("CYCLING", json!({"cost": mana("{1}")})),
        ("BESTOW", json!({"cost": one})),
        ("EVOKE", json!({"cost": one})),
        ("WARP", json!({"cost": one})),
        ("MADNESS", json!({"cost": one})),
    ];
    let mut cases = vec![];
    for (name, params) in of_creatures {
        let k = keyword(OWN, name, params);
        let more = trig("zq_more", json!([gain(1)]));
        cases.push((format!("{name}, alone"), bear(BEAR, json!([k]))));
        cases.push((name.to_owned(), bear(BEAR, json!([k, more]))));
    }
    let run = json!({"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]});
    let again = keyword(OWN, "FLASHBACK", json!({"cost": one}));
    let flashback = card(RITE, "Sorcery", &[], "{0}", json!([run, again]));
    cases.push(("FLASHBACK".into(), flashback));
    let equip = keyword(OWN, "EQUIP", json!({"cost": one}));
    let equipment = card(THING, "Artifact", &["Equipment"], "{0}", json!([equip]));
    cases.push(("EQUIP".into(), equipment));
    each_case(cases, |d| accepted(&d));
}

/// REQ-ING-008 (issue #446): an unknown keyword and one with a wrong parameter are judged as
/// before, without a word about instructions.
#[test]
fn req_ing_008_control_unknown_and_unbuildable_keywords() {
    let unknown = keyword(OWN, "ZQ_UNKNOWN", Value::Null);
    let unbuildable = keyword(OWN, "CYCLING", json!({"cost": [mana("{1}")]}));
    for (k, name) in [(unknown, "ZQ_UNKNOWN"), (unbuildable, "CYCLING")] {
        let d = bear(BEAR, json!([k]));
        refused(&d, &[name]);
        let (_, faults) = judged(&d);
        assert!(faults.iter().all(|f| !f.contains(NATIVE)), "{faults:?}");
    }
}

/// REQ-ING-008: an activated ability that adds mana but isn't declared a mana ability may have
/// any cost and other effects.
#[test]
fn req_ing_008_control_undeclared_mana_abilities() {
    for flag in [None, Some(false)] {
        let mut a = activated(OWN, json!([pay_life()]), json!([add("{G}"), gain(3)]));
        if let Some(flag) = flag {
            a["isManaAbility"] = json!(flag);
        }
        accepted(&holder(&a));
        let mut l = open(&[holder(&a)]);
        let it = field(&mut l.t, THING);
        l.activate(it, OWN);
        l.resolve();
        assert_eq!((l.life(), l.counted()), ((22, 20), (0, 0)));
        assert_eq!(mana_left(&l.t), 1);
    }
}

// ---------------------------------------------------------------------------------------------
// A destruction replacement that ran by id only.

/// An artifact with "{T}: destroy this" and, if given, a replacement of that destruction.
fn doomed(replacement: Option<&Value>) -> CardDefinitionDSL {
    let die = activated(
        "zq_die",
        json!([tap()]),
        json!([{"op": "DESTROY", "objects": itself()}]),
    );
    let mut abilities = vec![die];
    abilities.extend(replacement.cloned());
    thing(json!(abilities))
}
/// "If this would be destroyed, instead remove all damage from it", with the members of `extra`
/// on the instruction.
fn survives(extra: &Value) -> Value {
    let mut call = native("native.damage.remove_all", 1, json!({"objects": itself()}));
    for (key, value) in extra.as_object().unwrap() {
        call[key] = value.clone();
    }
    replacing(
        OWN,
        "DESTROYED",
        itself(),
        json!([{"op": "INSTEAD", "instructions": [call]}]),
    )
}

/// REQ-DSL-015, REQ-ING-008 (issue #446): another version of the native of a destruction
/// replacement, or a claim that its registration doesn't declare, is refused.
#[test]
fn req_dsl_015_destruction_replacement_with_unregistered_version_or_claim_is_refused() {
    let good = survives(&json!({}));
    let old = doomed(Some(&good));
    let cases = [
        (json!({"version": 2}), vec!["native.damage.remove_all@2"]),
        (
            json!({"layers": ["7c"]}),
            vec!["native.damage.remove_all@1", "layer 7c"],
        ),
        (
            json!({"ruleKinds": ["PROHIBITION"]}),
            vec!["native.damage.remove_all@1", "PROHIBITION"],
        ),
    ];
    each_case(
        cases.map(|(extra, parts)| (extra.to_string(), (extra, parts))),
        |(extra, mut parts)| {
            parts.extend([OWN, "REPLACEMENT", NATIVE]);
            let bad = survives(&extra);
            let new = doomed(Some(&bad));
            refused(&new, &parts);
            for change in changes(&new, &bad) {
                assert!(!overridden(&old, change), "the override is accepted");
            }
        },
    );
}

/// REQ-ING-008, REQ-DSL-015 (issue #446): with the registered version and no claims the
/// replacement is accepted, also as an override, and prevents the destruction in a match.
#[test]
fn req_ing_008_control_destruction_replacement_prevents_the_destruction() {
    let good = survives(&json!({}));
    let card = doomed(Some(&good));
    accepted(&card);
    for change in changes(&card, &good) {
        assert!(overridden(&card, change), "the control override is refused");
    }
    for (d, left) in [(card, 1), (doomed(None), 0)] {
        let mut l = open(&[d]);
        let it = field(&mut l.t, THING);
        l.activate(it, "zq_die");
        l.resolve();
        assert_eq!(l.t.count("battlefield", THING), left);
        assert_eq!(l.counted(), (0, 0));
        l.goes_on();
    }
}

// ---------------------------------------------------------------------------------------------
// Play under Warn: as before.

/// REQ-ING-008 (issue #446, play): a trigger with the native in its effect does not trigger.
/// Nothing of it happens and there is no fault, on an artifact and on a land.
#[test]
fn req_ing_008_play_such_a_trigger_does_nothing() {
    let effects = [
        ("last", json!([gain(1), nope()])),
        ("first", json!([nope(), gain(1)])),
        (
            "not taken",
            json!([gain(1), {"op": "IF", "cond": always(false), "then": [nope()]}]),
        ),
        (
            "wrong version",
            json!([
                gain(1),
                native("native.mana.add", 2, json!({"mana": "{G}"}))
            ]),
        ),
    ];
    let mut cases = vec![];
    for (name, effect) in effects {
        for on in [holder as fn(&Value) -> CardDefinitionDSL, land] {
            let d = on(&trig(OWN, effect.clone()));
            cases.push((format!("{name}, {:?}", d.faces[0].card_types), d));
        }
    }
    each_case(cases, |d| {
        let mut l = open(&[d]);
        let it = in_hand(&mut l.t, THING);
        l.take(it);
        for _ in 0..20 {
            assert_eq!(l.life(), (20, 20));
            let arrived = l.t.count("battlefield", THING) == 1;
            if has_priority(&l.t) && arrived {
                break;
            }
            l.advance();
        }
        l.permanent(THING);
        assert_eq!(stack(&l.t), 0, "it triggered");
        assert_eq!((l.life(), l.counted()), ((20, 20), (0, 0)));
        assert_eq!(mana_left(&l.t), 0);
        l.goes_on();
        assert_eq!(l.life(), (20, 20));
    });
}

/// REQ-ING-008 (issue #446, play): an activated ability and a spell with the native are not
/// offered; those beside them are.
#[test]
fn req_ing_008_play_such_an_activation_or_spell_is_not_offered() {
    let good = act("zq_good", json!([gain(1)]));
    let bad = act(OWN, json!([gain(1), nope()]));
    let rite = ritual(RITE, json!([gain(1), nope()]));
    let fine = ritual("test.fine", json!([gain(2)]));
    let mut l = open(&[thing(json!([bad, good])), rite, fine]);
    let it = field(&mut l.t, THING);
    let (rite, fine) = (in_hand(&mut l.t, RITE), in_hand(&mut l.t, "test.fine"));
    assert!(!ability_offered(&l.t, it, OWN));
    assert!(ability_offered(&l.t, it, "zq_good"));
    assert!(!offered(&l.t, rite));
    assert!(offered(&l.t, fine));
    l.activate(it, "zq_good");
    l.resolve();
    assert_eq!((l.life(), l.counted()), ((21, 20), (0, 0)));
    l.goes_on();
}

/// REQ-ING-008 (issue #446, play): with the native in a mode, the ability triggers. The native
/// is left out with one DEFINITION_ERROR, and the rest of the mode happens; the other mode has
/// no fault.
#[test]
fn req_ing_008_play_a_mode_leaves_only_the_native_out() {
    for (pick, life, faults) in [(0, 26, 1), (1, 27, 0)] {
        let modes = json!([
            mode("a", json!([gain(1), nope(), gain(5)])),
            mode("b", json!([gain(7)]))
        ]);
        let mut l = open(&[thing(json!([modal(trig(OWN, json!([])), modes)]))]);
        let it = in_hand(&mut l.t, THING);
        l.take(it);
        let mut asked = 0;
        for _ in 0..40 {
            if matches!(l.t.request().payload, ChoicePayload::ChooseModes { .. }) {
                asked += 1;
                l.send(R::SelectModes { modes: vec![pick] });
            } else if has_priority(&l.t) && stack(&l.t) == 0 {
                break;
            } else {
                l.advance();
            }
        }
        assert_eq!(asked, 1);
        assert_eq!((l.life(), l.counted()), ((life, 20), (faults, 0)));
        l.permanent(THING);
        l.goes_on();
    }
}

/// REQ-ING-008 (issue #446, play): a mana ability that is refused is not offered either, and
/// nothing is reported.
#[test]
fn req_ing_008_play_refused_mana_abilities_are_not_offered() {
    let bad = [
        mana_ability(OWN, json!([mana("{X}"), tap()]), json!([add("{G}")])),
        mana_ability(OWN, json!([mana("{0}"), tap()]), json!([add("{G}")])),
        mana_ability(
            OWN,
            json!([tap(), {"cost": "MILL", "amount": lit(1)}]),
            json!([add("{G}")]),
        ),
        makes(json!([gain(1), add("{G}")])),
        makes(json!([nope()])),
    ];
    each_case(bad.map(|a| (a.to_string(), a)), |ability| {
        let mut l = open(&[holder(&ability)]);
        let it = field(&mut l.t, THING);
        assert!(!ability_offered(&l.t, it, OWN));
        assert_eq!((l.life(), l.counted()), ((20, 20), (0, 0)));
        l.goes_on();
    });
}

// ---------------------------------------------------------------------------------------------
// Any shape.

/// A small generator with a fixed seed.
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).unwrap()).unwrap()
    }
}
/// One to three instructions of random shape, nested at most `depth` deep. If `bad`, exactly one
/// of all the instructions within is one that can't be carried out.
fn random_effect(dice: &mut Dice, depth: usize, bad: bool) -> Value {
    let n = 1 + dice.below(3);
    let at = dice.below(n);
    let all = (0..n).map(|i| {
        let bad = bad && i == at;
        if depth == 0 || dice.below(4) == 0 {
            return if bad { nope() } else { gain(1) };
        }
        let body = random_effect(dice, depth - 1, bad);
        match dice.below(NESTS.len() + 4) {
            0 => grant(&trig(INNER, body)),
            1 => grant(&act(INNER, body)),
            2 => grant(&instead(INNER, body)),
            3 => grant(&modal(
                act(INNER, json!([])),
                json!([mode("a", json!([gain(1)])), mode("b", body)]),
            )),
            k => NESTS[k - 4].1(&body),
        }
    });
    json!(all.collect::<Vec<_>>())
}
/// The card, if the DSL accepts the ability.
fn if_parsed(ability: &Value) -> Option<CardDefinitionDSL> {
    let parsed: AbilityAST = serde_json::from_value(ability.clone()).ok()?;
    let mut d = card(THING, kind_for(ability), &[], "{0}", json!([]));
    d.faces[0].abilities = vec![serde_json::from_value(json!(parsed)).ok()?];
    d.seal().ok()
}
/// UNSUPPORTED with a fault that names the native, or accepted, as `bad` says.
#[track_caller]
fn exactly(d: &CardDefinitionDSL, bad: bool) {
    if bad {
        refused(d, &[OWN, NATIVE, NOPE]);
    } else {
        accepted(d);
    }
}

/// REQ-ING-008 (R12): for abilities of random shape registration never panics, and a definition
/// is UNSUPPORTED exactly when the unsupported instruction is in it.
#[test]
fn req_ing_008_random_shapes_are_unsupported_exactly_with_the_instruction() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let mut cases = vec![];
    for i in 0..240 {
        let bad = i % 2 == 0;
        let depth = 1 + dice.below(4);
        let effect = random_effect(&mut dice, depth, bad);
        let ability = match dice.below(5) {
            0 => trig(OWN, effect),
            1 => act(OWN, effect),
            2 => spell(effect),
            3 => instead(OWN, effect),
            _ => static_grant(&trig(INNER, effect)),
        };
        assert_eq!(ability.to_string().contains("native.nope"), bad);
        if let Some(d) = if_parsed(&ability) {
            cases.push((format!("case {i}, bad: {bad}, {ability}"), (d, bad)));
        }
    }
    assert!(cases.len() > 150, "only {} are parsed", cases.len());
    each_case(cases, |(d, bad)| exactly(&d, bad));
}

/// REQ-ING-008 (R12): each nesting repeated as deep as the DSL accepts it, and once deeper.
#[test]
fn req_ing_008_deep_nesting_never_panics() {
    let mut nests: Vec<Nest> = NESTS.to_vec();
    nests.push(("granted", |b| grant(&trig(INNER, b.clone()))));
    let mut cases = vec![];
    for (name, nest) in nests {
        for bad in [false, true] {
            let mut body = json!([if bad { nope() } else { gain(1) }]);
            let (mut deepest, mut depth) = (None, 0);
            while let Some(d) = if_parsed(&trig(OWN, body.clone())) {
                deepest = Some(d);
                depth += 1;
                assert!(depth < 1000, "{name}: no limit");
                body = json!([nest(&body)]);
            }
            assert!(depth > 5, "{name}: only {depth}");
            let label = format!("{name}, {depth} deep, bad: {bad}");
            cases.push((label, (deepest.unwrap(), bad)));
        }
    }
    each_case(cases, |(d, bad)| exactly(&d, bad));
}
