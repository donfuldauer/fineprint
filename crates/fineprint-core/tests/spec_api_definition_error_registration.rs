// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Broken definitions that registration can find on its own: each is refused with a fault, and the
//! good variants next to them are not (REQ-ING-008, REQ-ING-010). A refused definition that a
//! format lets in with `on_unsupported: WARN` does not stall the match either (REQ-CAST-002).
//! Public API only; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

/// The four places of an effect: a spell, a triggered and an activated ability, and inside another
/// instruction.
fn places(effect: &Value) -> [(&'static str, CardDefinitionDSL); 4] {
    [
        ("spell", ritual(THING, json!([effect]))),
        ("triggered", thing(json!([enters(json!([effect]))]))),
        (
            "activated",
            thing(json!([activated("run", json!([tap()]), json!([effect]))])),
        ),
        (
            "nested",
            thing(json!([enters(json!([may(json!([gain(1), effect]))]))])),
        ),
    ]
}
fn faults_of(card: &CardDefinitionDSL) -> Vec<String> {
    register(std::slice::from_ref(card)).1
}
fn refused_everywhere(cases: Vec<(&'static str, Value)>) {
    let all = cases.into_iter().flat_map(|(name, effect)| {
        places(&effect).map(|(place, card)| (format!("{name}, {place}"), (place, card)))
    });
    each_case(all, |(place, card)| {
        assert!(!faults_of(&card).is_empty(), "registered without a fault");
        // Let in all the same, it does what it can.
        let mut l = open(&[card]);
        carry_out(&mut l, place);
        // Only the nested instruction has a good one next to it.
        let life = if place == "nested" { 21 } else { 20 };
        assert_eq!((l.life(), l.counted().1), ((life, 20), 0));
        l.goes_on();
    });
}
/// Plays the card of [`places`] and has its effect carried out: the spell goes to the graveyard;
/// a permanent stays, and its activated ability, if that is the place, is paid for and resolves.
#[track_caller]
fn carry_out(l: &mut Live, place: &str) {
    l.play(THING);
    let there = usize::from(place != "spell");
    assert_eq!(l.t.count("battlefield", THING), there);
    assert_eq!(l.t.count("graveyards", THING), 1 - there);
    if place == "activated" {
        let it = found(&l.t, "battlefield", THING);
        l.activate(it, "run");
        assert_eq!(stack(&l.t), 1);
        assert_eq!(l.permanent(THING)["status"]["tapped"], true);
        l.resolve();
    }
}
fn accepted_everywhere(cases: Vec<(&'static str, Value)>) {
    let all = cases.into_iter().flat_map(|(name, effect)| {
        places(&effect).map(|(place, card)| (format!("{name}, {place}"), card))
    });
    each_case(all, |card| {
        assert_eq!(faults_of(&card), Vec::<String>::new())
    });
}
fn token(more: Value) -> Value {
    let mut t = things(lit(1));
    for (k, v) in more.as_object().unwrap() {
        t[k] = v.clone();
    }
    t
}
fn copy(except: Value) -> Value {
    json!({"op": "CREATE_COPY_TOKEN", "of": of_type("Creature"), "except": except})
}
fn predefined(kind: &str) -> Value {
    json!({"op": "CREATE_PREDEFINED_TOKEN", "kind": kind, "count": lit(1)})
}

/// REQ-ING-008, REQ-ING-010: a member of `CREATE_TOKEN.modifiers` that the engine doesn't know.
#[test]
fn req_ing_008_token_modifiers() {
    refused_everywhere(vec![
        ("unknown", token(json!({"modifiers": {"nonsense": 1}}))),
        (
            "known and unknown",
            token(json!({"modifiers": {"tapped": true, "nonsense": 1}})),
        ),
    ]);
    accepted_everywhere(vec![
        ("none", token(json!({}))),
        ("tapped", token(json!({"modifiers": {"tapped": true}}))),
        (
            "counters",
            token(json!({"modifiers": {"counters": {"charge": 2}}})),
        ),
    ]);
}

/// REQ-ING-008, REQ-ING-010: a predefined token that doesn't exist.
#[test]
fn req_ing_008_predefined_tokens() {
    refused_everywhere(vec![("unknown", predefined("Nonsense"))]);
    accepted_everywhere(vec![("known", predefined("Treasure"))]);
}

/// REQ-ING-008, REQ-ING-010: an exception of a copy that the engine doesn't know, or with a value
/// of the wrong type.
#[test]
fn req_ing_008_copy_exceptions() {
    refused_everywhere(vec![
        ("unknown", copy(json!({"nonsense": 1}))),
        (
            "known and unknown",
            copy(json!({"power": 1, "nonsense": 1})),
        ),
        (
            "an object for a text",
            copy(json!({"addSubtypes": [{"nonsense": 1}]})),
        ),
        ("a text for a number", copy(json!({"power": "nonsense"}))),
        (
            "a color that is none",
            copy(json!({"colors": ["nonsense"]})),
        ),
    ]);
    accepted_everywhere(vec![
        ("size", copy(json!({"power": 1, "toughness": 1}))),
        (
            "types",
            copy(json!({"addSubtypes": ["Wall"], "addCardTypes": ["Artifact"]})),
        ),
        ("color", copy(json!({"colors": ["red"]}))),
        ("tapped", copy(json!({"tapped": true}))),
    ]);
}

/// REQ-ING-008, REQ-ING-010, REQ-CAST-002: an unknown `tokenDef` depends on what else is
/// registered. Whether registration reports it (its smoke test carries out a spell) or not, the
/// instruction is left out in the match, with one public fault, in every place.
#[test]
fn req_ing_008_an_unknown_token_definition() {
    let effect = json!({"op": "CREATE_TOKEN", "count": lit(1), "tokenDef": "test.no_such_token"});
    each_case(
        places(&effect).map(|(place, card)| (place.to_owned(), (place, card))),
        |(place, card)| {
            let mut l = open(&[card]);
            carry_out(&mut l, place);
            assert_eq!((l.counted(), l.tokens()), ((1, 0), 0));
            l.goes_on();
        },
    );
}

/// REQ-ING-008, REQ-ING-010 (D17, regression): the `abilities` of an inline token are texts. An
/// ability object there is refused, whichever ability creates the token.
#[test]
fn req_ing_008_an_ability_object_in_an_inline_token() {
    let with = |ability: Value| {
        json!({"op": "CREATE_TOKEN", "count": lit(1), "inline": {"name": "Thing",
            "cardTypes": ["Artifact"], "abilities": [ability]}})
    };
    refused_everywhere(vec![
        (
            "activated",
            with(activated("a", json!([tap()]), json!([gain(1)]))),
        ),
        ("triggered", with(enters(json!([gain(1)])))),
        ("static", with(anthem("s", lit(1)))),
    ]);
}

/// REQ-ING-008, REQ-ING-010 (D16): the smoke test installs the static abilities of a land too, as
/// it does those of any other permanent.
#[test]
fn req_ing_010_the_static_ability_of_a_land() {
    let types = ["Land", "Artifact", "Creature", "Enchantment"];
    for main_type in types {
        for (what, bad) in bad_values() {
            let d = card(THING, main_type, &[], "{0}", json!([anthem("s", bad)]));
            assert!(!faults_of(&d).is_empty(), "{main_type}, {what}");
        }
        let d = card(THING, main_type, &[], "{0}", json!([anthem("s", lit(1))]));
        assert_eq!(faults_of(&d), Vec::<String>::new(), "{main_type}");
    }
}

/// REQ-ING-008: a definition is judged alone: a broken one does not spoil the others of the call.
#[test]
fn req_ing_008_only_the_broken_definition_is_reported() {
    let good = ritual(
        "test.good",
        json!([token(json!({"modifiers": {"tapped": true}}))]),
    );
    let bad = ritual(
        "test.bad",
        json!([token(json!({"modifiers": {"nonsense": 1}}))]),
    );
    for cards in [[good.clone(), bad.clone()], [bad, good]] {
        let (engine, _) = register(&cards);
        let report = engine.get_card_support_report();
        let of = |id: &str| {
            report
                .iter()
                .find(|r| json!(r).to_string().contains(id))
                .unwrap()
                .faults
                .len()
        };
        assert_eq!(of("test.good"), 0);
        assert!(of("test.bad") > 0);
    }
}
