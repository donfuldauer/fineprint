// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Black-box spec tests for the token instructions of `fineprint_core::effects`
//! (CREATE_TOKEN, CREATE_PREDEFINED_TOKEN, CREATE_COPY_TOKEN, POPULATE, AMASS, INCUBATE;
//! REQ-DSL-010, REQ-SUB-001, supporting REQ-DSL-011, REQ-EVENT-001, REQ-CORE-006), written from
//! the work-item brief only (scenarios T1-T11). Token characteristics come only from the bundled
//! `RulesVocabulary` (CR 111.10) or from test-invented `test.*` specs (R5). No `.pzl` scenarios:
//! the reference scenario host cannot resolve stack objects, so every test drives the entry
//! point directly through the real replacement bus in a synthetic host.

mod spec_effects_tokens_support;

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::layers::CopyException;
use fineprint_dsl::card::ColorBitmask;
use fineprint_dsl::vocab::TokenFace;
use spec_effects_tokens_support::*;

const TOKEN: Family = Family::Token;

fn predefined(kind: &str, count: Option<i64>) -> Instruction {
    Instruction::CreatePredefinedToken {
        kind: kind.to_string(),
        count: count.map(lit),
    }
}

fn inline(map: Value) -> Instruction {
    Instruction::CreateToken {
        token: TokenSource::Inline(obj(map)),
        count: lit(1),
        modifiers: None,
        controller: None,
    }
}

fn create(
    token: TokenSource,
    count: i64,
    modifiers: Option<Value>,
    controller: Option<PlayerSelectorAST>,
) -> Instruction {
    Instruction::CreateToken {
        token,
        count: lit(count),
        modifiers: modifiers.map(obj),
        controller,
    }
}

fn copy_of(except: Option<Value>) -> Instruction {
    Instruction::CreateCopyToken {
        count: None,
        of: sel("s"),
        except: except.map(obj),
    }
}

fn amass(n: i64) -> Instruction {
    Instruction::Amass {
        player: None,
        remember_as: None,
        n: lit(n),
        subtype: None,
    }
}

fn incubate(n: i64) -> Instruction {
    Instruction::Incubate { n: lit(n) }
}

fn creature_token(name: &str) -> TokenSpec {
    test_spec(name, &["Creature"], &["test_a"], Some((1, 1)))
}

fn create_events(r: &Run) -> Vec<Vec<(PlayerId, Option<PlayerId>)>> {
    r.emitted_events()
        .iter()
        .map(|b| creates(b))
        .filter(|c| !c.is_empty())
        .collect()
}

fn assert_face_matches(face: &TokenFaceSpec, v: &TokenFace) {
    assert_eq!(face.name, v.name);
    assert_eq!(face.colors, v.colors);
    assert_eq!(face.supertypes, v.supertypes);
    assert_eq!(face.card_types, v.card_types);
    assert_eq!(face.subtypes, v.subtypes);
    assert_eq!(face.power, v.power);
    assert_eq!(face.toughness, v.toughness);
    assert_eq!(face.abilities, v.abilities);
}

fn vocab_token(name: &str) -> &'static PredefinedToken {
    vocab()
        .predefined_tokens
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("the vocabulary defines {name}"))
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

// =============================================================================================
// T1 predefined tokens (REQ-SUB-001)
// =============================================================================================

/// REQ-SUB-001 (CR 111.10): the bundled vocabulary has the 22 predefined tokens, letters a-x
/// skipping l and o; `token_spec_from_vocabulary` maps faces one to one.
#[test]
fn req_sub_001_cr_111_10_vocabulary_has_22_predefined_tokens() {
    let v = vocab();
    let letters: Vec<String> = v
        .predefined_tokens
        .iter()
        .map(|t| t.letter.clone())
        .collect();
    let want: Vec<String> = ('a'..='x')
        .filter(|c| *c != 'l' && *c != 'o')
        .map(|c| c.to_string())
        .collect();
    assert_eq!(letters, want);
    for t in &v.predefined_tokens {
        let s = token_spec_from_vocabulary(t);
        assert_face_matches(&s.front, &t.faces[0]);
        match (t.faces.len(), &s.back) {
            (1, None) => {}
            (2, Some(b)) => assert_face_matches(b, &t.faces[1]),
            other => panic!("{}: faces {other:?}", t.name),
        }
    }
    let two: Vec<&str> = v
        .predefined_tokens
        .iter()
        .filter(|t| t.faces.len() == 2)
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(
        two,
        vec!["Incubator"],
        "only the Incubator is double-faced (CR 111.10i)"
    );
}

/// REQ-SUB-001, REQ-DSL-010 (CR 111.10, CR 111.2, CR 701.7a): every predefined token can be
/// created by rule letter and by name: one token on the battlefield, owned and controlled by the
/// instruction's controller, whose registered spec is the vocabulary's.
#[test]
fn req_sub_001_cr_111_10_every_predefined_token_by_letter_and_name() {
    for t in &vocab().predefined_tokens {
        for key in [t.letter.as_str(), t.name.as_str()] {
            for who in [P1, P2] {
                let h = Host::new();
                let r = run(h, TOKEN, &ctx(who), &predefined(key, None));
                assert!(r.out.is_ok(), "{key}: {:?}", r.out);
                let new = r.new_tokens();
                assert_eq!(new.len(), 1, "{key}: one token");
                let tok = new[0];
                assert_eq!(r.after.zone_kind_of(tok), Some(ZoneKind::Battlefield));
                assert_eq!(r.after.owner_controller(tok), (who, Some(who)), "{key}");
                let s = r.after.token_spec(tok);
                assert_eq!(s, token_spec_from_vocabulary(t), "{key}");
                assert_face_matches(&s.front, &t.faces[0]);
                assert_eq!(s.back.is_some(), t.faces.len() == 2, "{key}");
                assert_eq!(r.registered().len(), 1);
            }
        }
    }
}

/// REQ-SUB-001 (CR 111.10a, CR 111.10d, CR 111.10i): structural checks without retyping rules
/// text: a Treasure is an artifact, a Walker is a 2/2 creature, an Incubator has two faces and
/// its back face is a creature.
#[test]
fn req_sub_001_cr_111_10_structural_checks() {
    let make = |name: &str| -> TokenSpec {
        let r = run(Host::new(), TOKEN, &ctx(P1), &predefined(name, None)).ok();
        r.after.token_spec(r.new_tokens()[0])
    };
    let treasure = make("Treasure");
    assert!(treasure.front.card_types.iter().any(|c| c == "Artifact"));
    let walker = make("Walker");
    assert!(walker.front.card_types.iter().any(|c| c == "Creature"));
    assert_eq!(
        (walker.front.power, walker.front.toughness),
        (Some(2), Some(2))
    );
    let inc = make("Incubator");
    let back = inc.back.expect("two faces");
    assert!(back.card_types.iter().any(|c| c == "Creature"));
}

/// REQ-SUB-001, REQ-DSL-010 (CR 701.7a): `count: 3` creates three tokens in one batch of three
/// CreateToken events; absent count creates one; 0 or negative none.
#[test]
fn req_sub_001_cr_701_7a_predefined_count() {
    let r = run(Host::new(), TOKEN, &ctx(P1), &predefined("a", Some(3))).ok();
    assert_eq!(r.new_tokens().len(), 3);
    assert_eq!(r.registered().len(), 3);
    let batches = create_events(&r);
    assert_eq!(batches.len(), 1, "one batch: {batches:?}");
    assert_eq!(batches[0].len(), 3);
    let cards: BTreeSet<_> = r.new_tokens().iter().map(|o| r.after.card_of(*o)).collect();
    assert_eq!(cards.len(), 3, "three distinct cards");

    let r = run(Host::new(), TOKEN, &ctx(P1), &predefined("a", None)).ok();
    assert_eq!(r.new_tokens().len(), 1);

    for n in [0, -1, i64::MIN] {
        let r = run(Host::new(), TOKEN, &ctx(P1), &predefined("a", Some(n))).ok();
        assert!(r.new_tokens().is_empty(), "count {n}");
        r.assert_world_unchanged();
    }
}

/// REQ-SUB-001, REQ-DSL-010 (R12): a count above 4096 is a typed work limit and nothing
/// is created (never truncated).
#[test]
fn req_sub_001_cr_701_7a_huge_count_refused() {
    for n in [4097, 1_000_000, i64::MAX] {
        let r = run(Host::new(), TOKEN, &ctx(P1), &predefined("a", Some(n)));
        assert_eq!(
            r.work_limit_error(),
            format!("token count {n} is above the limit of 4096")
        );
        assert!(r.new_tokens().is_empty(), "count {n}");
        r.assert_nothing_changed();
    }
}

/// REQ-SUB-001 (CR 111.10): an unknown predefined kind is a Procedure error and creates nothing.
#[test]
fn req_sub_001_cr_111_10_unknown_predefined_kind() {
    for key in ["test.no_such_token", "z", "", "TREASURE"] {
        let r = run(Host::new(), TOKEN, &ctx(P1), &predefined(key, None));
        let msg = r.procedure_error();
        assert!(msg.contains("unknown predefined token"), "{key}: {msg}");
        r.assert_nothing_changed();
    }
}

// =============================================================================================
// T2 CREATE_TOKEN inline
// =============================================================================================

/// REQ-DSL-010 (CR 111.3): an inline map defines exactly the token's characteristics.
#[test]
fn req_dsl_010_cr_111_3_inline_token_exact_characteristics() {
    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &inline(json!({
            "name": "test.token_a",
            "colors": ["white", "green"],
            "supertypes": ["Legendary"],
            "cardTypes": ["Artifact", "Creature"],
            "subtypes": ["test_a"],
            "power": 2,
            "toughness": 3,
            "abilities": ["test.ability_a", "test.ability_b"],
        })),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(r.after.owner_controller(new[0]), (P1, Some(P1)));
    let want = TokenSpec {
        front: TokenFaceSpec {
            mana_cost: None,
            name: "test.token_a".to_string(),
            colors: vec!["white".to_string(), "green".to_string()],
            supertypes: vec!["Legendary".to_string()],
            card_types: vec!["Artifact".to_string(), "Creature".to_string()],
            subtypes: vec!["test_a".to_string()],
            power: Some(2),
            toughness: Some(3),
            abilities: vec!["test.ability_a".to_string(), "test.ability_b".to_string()],
        },
        back: None,
    };
    assert_eq!(r.after.token_spec(new[0]), want);
}

/// REQ-DSL-010 (CR 111.4): with no name the name is the subtypes plus " Token"; with neither,
/// "Token".
#[test]
fn req_dsl_010_cr_111_4_inline_token_default_name() {
    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &inline(json!({"cardTypes": ["Creature"], "subtypes": ["test_a", "test_b"]})),
    )
    .ok();
    let s = r.after.token_spec(r.new_tokens()[0]);
    assert_eq!(s.front.name, "test_a test_b Token");
    assert_eq!(s.front.power, None);
    assert!(s.front.colors.is_empty());

    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &inline(json!({"cardTypes": ["Artifact"]})),
    )
    .ok();
    let s = r.after.token_spec(r.new_tokens()[0]);
    assert_eq!(s.front.name, "Token");
    assert_eq!(s.front.card_types, vec!["Artifact".to_string()]);
}

/// REQ-DSL-010 (R12): malformed and hostile inline maps return a Procedure error, never a panic
/// and never a token, and leave the host unchanged.
#[test]
fn req_dsl_010_cr_111_3_inline_token_bad_input() {
    let bad = vec![
        json!({}),
        json!({"cardTypes": []}),
        json!({"cardTypes": "Creature"}),
        json!({"cardTypes": [["Creature"]]}),
        json!({"cardTypes": [1]}),
        json!({"cardTypes": null}),
        json!({"cardTypes": ["Creature"], "colors": ["test.colour"]}),
        json!({"cardTypes": ["Creature"], "colors": "red"}),
        json!({"cardTypes": ["Creature"], "colors": [{"red": true}]}),
        json!({"cardTypes": ["Creature"], "power": "2"}),
        json!({"cardTypes": ["Creature"], "power": 1.5}),
        json!({"cardTypes": ["Creature"], "power": [2]}),
        json!({"cardTypes": ["Creature"], "toughness": 9_007_199_254_740_993_i64}),
        json!({"cardTypes": ["Creature"], "power": u64::MAX}),
        json!({"cardTypes": ["Creature"], "name": {"x": 1}}),
        json!({"cardTypes": ["Creature"], "name": 7}),
        json!({"cardTypes": ["Creature"], "subtypes": [null]}),
        json!({"cardTypes": ["Creature"], "subtypes": "test_a"}),
        json!({"cardTypes": ["Creature"], "supertypes": [true]}),
        json!({"cardTypes": ["Creature"], "abilities": [1]}),
        json!({"cardTypes": ["Creature"], "abilities": {"a": "b"}}),
    ];
    let mut accepted = Vec::new();
    for map in bad {
        let r = run(Host::new(), TOKEN, &ctx(P1), &inline(map.clone()));
        let Err(ChoiceError::Procedure(msg)) = &r.out else {
            accepted.push(format!("{map}: {:?}", r.out));
            continue;
        };
        assert!(!msg.is_empty(), "{map}");
        assert!(r.new_tokens().is_empty(), "{map}");
        r.assert_nothing_changed();
    }
    assert!(accepted.is_empty(), "accepted bad input: {accepted:#?}");
}

/// REQ-DSL-010 (R12): an inline key outside the supported list is "unsupported by effects:".
#[test]
fn req_dsl_010_cr_111_3_inline_token_unknown_key() {
    for map in [
        json!({"cardTypes": ["Creature"], "test.key": 1}),
        json!({"cardTypes": ["Creature"], "loyalty": 3}),
    ] {
        let r = run(Host::new(), TOKEN, &ctx(P1), &inline(map.clone()));
        let msg = r.procedure_error();
        assert!(msg.starts_with("unsupported by effects:"), "{map}: {msg}");
        r.assert_nothing_changed();
    }
}

fn random_value(rng: &mut Lcg, depth: u32) -> Value {
    let words = [
        "white", "blue", "black", "red", "green", "Creature", "Artifact", "test_a", "", "Token",
    ];
    match rng.below(if depth > 1 { 7 } else { 9 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.coin()),
        2 => json!(rng.range(-3, 6)),
        3 => json!(rng.pick(&[i64::MAX, i64::MIN, 9_007_199_254_740_993, -1, 0])),
        4 => json!(rng.pick(&words)),
        5 => Value::Array((0..rng.below(4)).map(|_| json!(rng.pick(&words))).collect()),
        6 => json!(1.5),
        7 => Value::Array(
            (0..rng.below(3))
                .map(|_| random_value(rng, depth + 1))
                .collect(),
        ),
        _ => {
            let mut m = serde_json::Map::new();
            m.insert("x".to_string(), random_value(rng, depth + 1));
            Value::Object(m)
        }
    }
}

/// REQ-DSL-010 (R12), property: bounded random inline maps (seeded generator) never panic the
/// instruction; an error leaves the host exactly as it was, a success creates one token with a
/// non-empty card type list.
#[test]
fn req_dsl_010_cr_111_3_property_random_inline_maps() {
    let keys = [
        "name",
        "colors",
        "supertypes",
        "cardTypes",
        "subtypes",
        "power",
        "toughness",
        "abilities",
        "test.key",
    ];
    let mut rng = Lcg::new(0x0058_0002);
    for _ in 0..300 {
        let mut m = serde_json::Map::new();
        if rng.below(3) != 0 {
            let ct = if rng.coin() {
                json!(["Creature"])
            } else {
                random_value(&mut rng, 0)
            };
            m.insert("cardTypes".to_string(), ct);
        }
        for _ in 0..rng.below(4) {
            let k = rng.pick(&keys);
            let v = random_value(&mut rng, 0);
            m.insert(k.to_string(), v);
        }
        let map = Value::Object(m);
        let r = run(Host::new(), TOKEN, &ctx(P1), &inline(map.clone()));
        match &r.out {
            Ok(()) => {
                let new = r.new_tokens();
                assert_eq!(new.len(), 1, "{map}");
                assert!(
                    !r.after.token_spec(new[0]).front.card_types.is_empty(),
                    "{map}"
                );
            }
            Err(ChoiceError::Procedure(_)) => r.assert_nothing_changed(),
            Err(e) => panic!("{map}: unexpected error kind {e:?}"),
        }
    }
}

// =============================================================================================
// T3 TokenSource::Def
// =============================================================================================

/// REQ-DSL-010 (CR 111.3): a token definition id found by the host creates a token with that
/// spec; an unknown id is a Procedure error.
#[test]
fn req_dsl_010_cr_111_3_token_definition() {
    let mut h = Host::new();
    let def = TokenSpec {
        front: test_face("test.token_def_a", &["Creature"], &["test_b"], Some((3, 1))),
        back: Some(test_face("test.token_def_b", &["Artifact"], &[], None)),
    };
    h.token_defs.insert("test.def_a".to_string(), def.clone());
    let r = run(
        h.clone(),
        TOKEN,
        &ctx(P1),
        &create(TokenSource::Def("test.def_a".to_string()), 1, None, None),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(r.after.token_spec(new[0]), def);

    let r = run(
        h,
        TOKEN,
        &ctx(P1),
        &create(
            TokenSource::Def("test.def_missing".to_string()),
            1,
            None,
            None,
        ),
    );
    let msg = r.procedure_error();
    assert!(msg.contains("unknown token definition"), "{msg}");
    r.assert_nothing_changed();
}

// =============================================================================================
// T4 ownership and modifiers
// =============================================================================================

fn inline_a() -> TokenSource {
    TokenSource::Inline(obj(
        json!({"cardTypes": ["Creature"], "subtypes": ["test_a"], "power": 1, "toughness": 1}),
    ))
}

/// REQ-DSL-010 (CR 111.2): the creator owns the token; with `controller` naming another player
/// it enters under that player's control.
#[test]
fn req_dsl_010_cr_111_2_token_owner_and_controller() {
    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &create(inline_a(), 2, None, None),
    )
    .ok();
    for t in r.new_tokens() {
        assert_eq!(r.after.owner_controller(t), (P1, Some(P1)));
    }
    let c = bind(ctx(P1), "c", rp(&[P2]));
    let r = run(
        Host::new(),
        TOKEN,
        &c,
        &create(inline_a(), 2, None, Some(psel("c"))),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 2);
    for t in new {
        assert_eq!(r.after.owner_controller(t), (P1, Some(P2)));
    }
}

/// REQ-DSL-010, REQ-SUB-002 (CR 111.10, CR 122.6, CR 122.1c): modifiers: `tapped` makes the
/// tokens enter tapped; `counters` leaves them holding those counters (shield counters register
/// their effects once per token).
#[test]
fn req_dsl_010_cr_122_6_token_modifiers() {
    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &create(inline_a(), 2, Some(json!({"tapped": true})), None),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 2);
    for t in &new {
        assert!(r.after.tapped(*t));
    }

    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &create(
            inline_a(),
            2,
            Some(json!({"counters": {"test.kind": 2}})),
            None,
        ),
    )
    .ok();
    for t in r.new_tokens() {
        assert_eq!(r.after.counter(t, "test.kind"), 2);
        assert!(!r.after.tapped(t));
    }

    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &create(
            inline_a(),
            2,
            Some(json!({"counters": {"shield": 1}})),
            None,
        ),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 2);
    for t in &new {
        assert_eq!(r.after.counter(*t, "shield"), 1);
        assert_eq!(r.after.effects_for("shield counter: destruction", *t), 1);
        assert_eq!(r.after.effects_for("shield counter: damage", *t), 1);
    }
    assert_eq!(r.after.registry.len(), 4);
}

/// REQ-DSL-010 (R12): an unknown modifier key is "unsupported by effects:".
#[test]
fn req_dsl_010_cr_111_3_token_unknown_modifier() {
    let r = run(
        Host::new(),
        TOKEN,
        &ctx(P1),
        &create(inline_a(), 1, Some(json!({"test.modifier": true})), None),
    );
    let msg = r.procedure_error();
    assert!(msg.starts_with("unsupported by effects:"), "{msg}");
    r.assert_nothing_changed();
}

// =============================================================================================
// T5 replacement of token creation
// =============================================================================================

/// REQ-EVENT-001, REQ-DSL-010 (CR 111.5, CR 614.16): a replacement that skips CreateToken means
/// no token is created, no counters are placed and no error.
#[test]
fn req_event_001_cr_111_5_create_token_skipped() {
    let mut h = Host::new();
    h.register(fx(1, m(BusEventKind::CreateToken), Action::Skip));
    let instrs = vec![
        predefined("a", Some(2)),
        create(
            inline_a(),
            2,
            Some(json!({"counters": {"test.kind": 2}})),
            None,
        ),
        incubate(3),
    ];
    for i in instrs {
        let r = run(h.clone(), TOKEN, &ctx(P1), &i);
        assert!(r.out.is_ok(), "{i:?}: {:?}", r.out);
        assert!(r.new_tokens().is_empty(), "{i:?}");
        assert!(r.after.battlefield().is_empty(), "{i:?}");
        assert!(adds(&r.executed_events()).is_empty(), "{i:?}");
    }
}

// =============================================================================================
// T6 CREATE_COPY_TOKEN
// =============================================================================================

/// A battlefield creature of P2 with damage and counters, and the context naming it `s`.
fn copy_source() -> (Host, ObjectId) {
    let mut h = Host::new();
    let s = h.add_controlled(ZoneKind::Battlefield, P2, Some(P2), Card::Creature(3, 4));
    h.setup(dmg(s, 2));
    h.give(s, "+1/+1", 2);
    h.give(s, "test.kind", 1);
    (h, s)
}

/// REQ-DSL-010 (CR 707.2, CR 111.2): a copy token has the source's copiable values but not its
/// counters or damage; the instruction's controller owns it.
#[test]
fn req_dsl_010_cr_707_2_copy_token_copiable_values_only() {
    let (h, s) = copy_source();
    let src_spec = h.spec_of(h.card_of(s));
    let r = run(h, TOKEN, &bind(ctx(P1), "s", ro(&[s])), &copy_of(None)).ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    let t = new[0];
    assert_ne!(t, s);
    assert_eq!(r.after.token_spec(t), src_spec);
    assert_eq!(r.after.counters(t), BTreeMap::new());
    assert_eq!(r.after.damage(t), 0);
    assert_eq!(r.after.owner_controller(t), (P1, Some(P1)));
    let copies = r.copies();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].source, s);
    assert!(copies[0].exceptions.is_empty());
    // The source is unchanged.
    assert_eq!(r.after.damage(s), 2);
    assert_eq!(r.after.counter(s, "+1/+1"), 2);
}

/// REQ-DSL-010 (CR 707.9a, CR 707.9e): each `except` key reaches `copy_token_card` as the
/// matching `CopyException`.
#[test]
fn req_dsl_010_cr_707_9a_copy_token_exceptions() {
    let cases: Vec<(Value, CopyException)> = vec![
        (
            json!({"names": ["test.name_b"]}),
            CopyException::SetNames(set(&["test.name_b"])),
        ),
        (
            json!({"colors": ["red"]}),
            CopyException::SetColors(ColorBitmask::RED),
        ),
        (
            json!({"supertypes": ["Legendary"]}),
            CopyException::SetSupertypes(set(&["Legendary"])),
        ),
        (
            json!({"cardTypes": ["Artifact", "Creature"]}),
            CopyException::SetCardTypes(set(&["Artifact", "Creature"])),
        ),
        (
            json!({"subtypes": ["test_a"]}),
            CopyException::SetSubtypes(set(&["test_a"])),
        ),
        (
            json!({"addSupertypes": ["Legendary"]}),
            CopyException::AddSupertypes(set(&["Legendary"])),
        ),
        (
            json!({"addCardTypes": ["Artifact"]}),
            CopyException::AddCardTypes(set(&["Artifact"])),
        ),
        (
            json!({"addSubtypes": ["test_b"]}),
            CopyException::AddSubtypes(set(&["test_b"])),
        ),
        (json!({"power": 4}), CopyException::SetPower(lit(4))),
        (json!({"toughness": 5}), CopyException::SetToughness(lit(5))),
    ];
    for (except, want) in cases {
        let (h, s) = copy_source();
        let r = run(
            h,
            TOKEN,
            &bind(ctx(P1), "s", ro(&[s])),
            &copy_of(Some(except.clone())),
        );
        assert!(r.out.is_ok(), "{except}: {:?}", r.out);
        let copies = r.copies();
        assert_eq!(copies.len(), 1, "{except}");
        assert_eq!(copies[0].exceptions, vec![want], "{except}");
        assert_eq!(r.new_tokens().len(), 1, "{except}");
    }
}

/// REQ-DSL-010 (CR 707.9e, CR 122.6): `except` counters are an additional effect: the token
/// holds them, and they are not passed as a copy exception.
#[test]
fn req_dsl_010_cr_707_9e_copy_token_extra_counters() {
    let (h, s) = copy_source();
    let r = run(
        h,
        TOKEN,
        &bind(ctx(P1), "s", ro(&[s])),
        &copy_of(Some(json!({"counters": {"test.kind": 1}}))),
    )
    .ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(
        r.after.counters(new[0]),
        [("test.kind".to_string(), 1)].into_iter().collect()
    );
    assert!(r.copies()[0].exceptions.is_empty());
}

/// REQ-DSL-010 (CR 707.9a, R12): an unknown `except` key is "unsupported by effects:".
#[test]
fn req_dsl_010_cr_707_9a_copy_token_unknown_except_key() {
    let (h, s) = copy_source();
    let r = run(
        h,
        TOKEN,
        &bind(ctx(P1), "s", ro(&[s])),
        &copy_of(Some(json!({"test.except": 1}))),
    );
    let msg = r.procedure_error();
    assert!(msg.starts_with("unsupported by effects:"), "{msg}");
    r.assert_nothing_changed();
}

/// REQ-DSL-010 (CR 111.5): a copy of an instant or sorcery card creates no token and the host is
/// not asked to copy it.
#[test]
fn req_dsl_010_cr_111_5_copy_of_instant_or_sorcery_creates_nothing() {
    for (zone, card) in [
        (ZoneKind::Graveyard, Card::Instant),
        (ZoneKind::Hand, Card::Sorcery),
        (ZoneKind::Exile, Card::Instant),
    ] {
        let mut h = Host::new();
        let s = h.add(zone, P1, card);
        let r = run(h, TOKEN, &bind(ctx(P1), "s", ro(&[s])), &copy_of(None));
        assert!(r.out.is_ok(), "{card:?}: {:?}", r.out);
        assert!(r.new_tokens().is_empty(), "{card:?}");
        assert!(r.copies().is_empty(), "{card:?}: copy_token_card not asked");
        assert!(r.registered().is_empty());
    }
}

/// REQ-DSL-010 (CR 111.12): a copy of a source that no longer exists creates no token.
#[test]
fn req_dsl_010_cr_111_12_copy_of_gone_source_creates_nothing() {
    let (mut h, s) = copy_source();
    let _ = h.setup_move(s, ZoneKind::Exile);
    let r = run(h, TOKEN, &bind(ctx(P1), "s", ro(&[s])), &copy_of(None));
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert!(r.new_tokens().is_empty());
}

/// REQ-DSL-010 (CR 707.2): several objects named: one token per object, in ascending order.
#[test]
fn req_dsl_010_cr_707_2_copy_token_several_sources_ascending() {
    let mut h = Host::new();
    let a = h.creature(P1);
    let b = h.add(ZoneKind::Battlefield, P2, Card::Creature(5, 5));
    assert!(a < b);
    let r = run(h, TOKEN, &bind(ctx(P1), "s", ro(&[b, a])), &copy_of(None)).ok();
    assert_eq!(r.new_tokens().len(), 2);
    let sources: Vec<ObjectId> = r.copies().iter().map(|c| c.source).collect();
    assert_eq!(sources, vec![a, b]);
}

// =============================================================================================
// T7 POPULATE
// =============================================================================================

/// A board with every non-candidate for P1: an artifact token of P1, a nontoken creature of P1
/// and a creature token of P2.
fn populate_board() -> Host {
    let mut h = Host::new();
    h.add_token(
        P1,
        None,
        test_spec("test.token_art", &["Artifact"], &[], None),
    );
    let _ = h.creature(P1);
    h.add_token(P2, None, creature_token("test.token_opp"));
    h
}

/// REQ-DSL-010 (CR 701.36b): no creature token you control: no token and no question.
#[test]
fn req_dsl_010_cr_701_36b_populate_none() {
    let r = run(populate_board(), TOKEN, &ctx(P1), &Instruction::Populate).ok();
    assert!(r.new_tokens().is_empty());
    assert!(r.copies().is_empty());
}

/// REQ-DSL-010 (CR 701.36a): exactly one creature token you control: a copy, no question.
#[test]
fn req_dsl_010_cr_701_36a_populate_one() {
    let mut h = populate_board();
    let t = h.add_token(P1, None, creature_token("test.token_a"));
    let r = run(h, TOKEN, &ctx(P1), &Instruction::Populate).ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(r.copies().len(), 1);
    assert_eq!(r.copies()[0].source, t);
    assert_eq!(r.after.token_spec(new[0]), creature_token("test.token_a"));
    assert_eq!(r.after.owner_controller(new[0]), (P1, Some(P1)));
}

/// REQ-DSL-010, REQ-DSL-011, REQ-CORE-006 (CR 701.36a): several candidates: one OBJECTS choice
/// (min 1, max 1, the controller); the copy is of the chosen token; replay equals scratch.
#[test]
fn req_dsl_010_cr_701_36a_populate_choice() {
    let mut h = populate_board();
    let t1 = h.add_token(P1, None, creature_token("test.token_a"));
    let t2 = h.add_token(P1, Some(P1), creature_token("test.token_b"));
    let r = replay_check(h, TOKEN, &ctx(P1), &Instruction::Populate, &[pick(&[t2])]);
    assert!(r.out.is_ok(), "{:?}", r.out);
    let q = &r.requests[0];
    assert_eq!(candidates(q), vec![t1, t2]);
    assert_eq!((q.min, q.max), (1, 1));
    assert_eq!(q.chooser, P1);
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(r.after.token_spec(new[0]), creature_token("test.token_b"));
}

// =============================================================================================
// T8 AMASS
// =============================================================================================

/// REQ-DSL-010 (CR 701.47a, CR 701.47d): no Army: a 0/0 black Zombie Army creature token is
/// created and gets N +1/+1 counters; with N <= 0 the token is still created, without counters.
#[test]
fn req_dsl_010_cr_701_47a_amass_creates_army() {
    for n in [3, 1, 0, -2] {
        let mut h = Host::new();
        let _plain = h.creature(P1);
        let r = run(h, TOKEN, &ctx(P1), &amass(n)).ok();
        let new = r.new_tokens();
        assert_eq!(new.len(), 1, "n = {n}");
        let t = new[0];
        let s = r.after.token_spec(t);
        assert_eq!(s.front.name, "Zombie Army Token");
        assert_eq!(s.front.colors, vec!["black".to_string()]);
        assert_eq!(s.front.card_types, vec!["Creature".to_string()]);
        let subs: BTreeSet<String> = s.front.subtypes.iter().cloned().collect();
        assert_eq!(subs, set(&["Zombie", "Army"]));
        assert_eq!((s.front.power, s.front.toughness), (Some(0), Some(0)));
        assert!(s.back.is_none());
        assert_eq!(r.after.owner_controller(t), (P1, Some(P1)));
        let want: BTreeMap<String, i64> = if n > 0 {
            [(PLUS.to_string(), n)].into_iter().collect()
        } else {
            BTreeMap::new()
        };
        assert_eq!(r.after.counters(t), want, "n = {n}");
        assert!(r.granted().is_empty(), "already a Zombie");
    }
}

/// REQ-DSL-010 (CR 701.47a, CR 701.47c): one Army you control: no token, no question, N
/// counters on it.
#[test]
fn req_dsl_010_cr_701_47a_amass_existing_army() {
    let mut h = Host::new();
    let army = h.add(ZoneKind::Battlefield, P1, Card::Army(true));
    let r = run(h, TOKEN, &ctx(P1), &amass(2)).ok();
    assert!(r.new_tokens().is_empty());
    assert_eq!(r.after.counter(army, PLUS), 2);
    assert!(r.granted().is_empty());
}

/// REQ-DSL-010, REQ-DSL-011, REQ-CORE-006 (CR 701.47a): two Armies: one OBJECTS choice (min 1,
/// max 1); counters only on the chosen one; replay equals scratch.
#[test]
fn req_dsl_010_cr_701_47a_amass_choose_army() {
    let mut h = Host::new();
    let a1 = h.add(ZoneKind::Battlefield, P1, Card::Army(true));
    let a2 = h.add(ZoneKind::Battlefield, P1, Card::Army(true));
    let r = replay_check(h, TOKEN, &ctx(P1), &amass(3), &[pick(&[a2])]);
    assert!(r.out.is_ok(), "{:?}", r.out);
    let q = &r.requests[0];
    assert_eq!(candidates(q), vec![a1, a2]);
    assert_eq!((q.min, q.max), (1, 1));
    assert_eq!(q.chooser, P1);
    assert_eq!(r.after.counter(a2, PLUS), 3);
    assert_eq!(r.after.counter(a1, PLUS), 0);
    assert!(r.new_tokens().is_empty());
}

/// REQ-DSL-010 (CR 701.47a): an Army that isn't a Zombie becomes one in addition to its types
/// (`grant_subtype` once); one that is already a Zombie is not granted it.
#[test]
fn req_dsl_010_cr_701_47a_amass_grants_subtype() {
    let mut h = Host::new();
    let army = h.add(ZoneKind::Battlefield, P1, Card::Army(false));
    let r = run(h, TOKEN, &ctx(P1), &amass(2)).ok();
    assert_eq!(r.granted(), vec![(army, "Zombie".to_string())]);
    assert_eq!(r.after.counter(army, PLUS), 2);

    let mut h = Host::new();
    let _army = h.add(ZoneKind::Battlefield, P1, Card::Army(true));
    let r = run(h, TOKEN, &ctx(P1), &amass(2)).ok();
    assert!(r.granted().is_empty());
}

/// REQ-DSL-010 (CR 701.47a): an opponent's Army does not count.
#[test]
fn req_dsl_010_cr_701_47a_amass_ignores_opponents_army() {
    let mut h = Host::new();
    let theirs = h.add(ZoneKind::Battlefield, P2, Card::Army(true));
    let r = run(h, TOKEN, &ctx(P1), &amass(2)).ok();
    let new = r.new_tokens();
    assert_eq!(new.len(), 1);
    assert_eq!(r.after.owner_controller(new[0]), (P1, Some(P1)));
    assert_eq!(r.after.counter(new[0], PLUS), 2);
    assert_eq!(r.after.counter(theirs, PLUS), 0);
}

/// REQ-DSL-010, REQ-EVENT-001 (CR 701.47b, CR 111.5): the Army token's creation prevented: no
/// counters anywhere and no error.
#[test]
fn req_dsl_010_cr_701_47b_amass_creation_prevented() {
    let mut h = Host::new();
    let plain = h.creature(P1);
    h.register(fx(1, m(BusEventKind::CreateToken), Action::Skip));
    let r = run(h, TOKEN, &ctx(P1), &amass(2));
    assert!(r.out.is_ok(), "{:?}", r.out);
    assert!(r.new_tokens().is_empty());
    assert!(adds(&r.executed_events()).is_empty());
    assert_eq!(r.after.counters(plain), BTreeMap::new());
}

// =============================================================================================
// T9 INCUBATE
// =============================================================================================

/// REQ-DSL-010, REQ-SUB-001 (CR 701.53a, CR 701.53b, CR 111.10i): one Incubator token (the
/// vocabulary's two faces, front an artifact and not a creature, back a creature) with N +1/+1
/// counters; N <= 0 still creates it, without counters; owned and controlled by the
/// instruction's controller.
#[test]
fn req_dsl_010_cr_701_53a_incubate() {
    let inc = vocab_token("Incubator");
    for (who, n) in [(P1, 3), (P2, 1), (P1, 0), (P2, -2)] {
        let r = run(Host::new(), TOKEN, &ctx(who), &incubate(n)).ok();
        let new = r.new_tokens();
        assert_eq!(new.len(), 1, "n = {n}");
        let t = new[0];
        let s = r.after.token_spec(t);
        assert_eq!(s, token_spec_from_vocabulary(inc));
        assert!(s.front.card_types.iter().any(|c| c == "Artifact"));
        assert!(!s.front.card_types.iter().any(|c| c == "Creature"));
        let back = s.back.expect("double-faced");
        assert!(back.card_types.iter().any(|c| c == "Creature"));
        assert_eq!(r.after.owner_controller(t), (who, Some(who)));
        let want: BTreeMap<String, i64> = if n > 0 {
            [(PLUS.to_string(), n)].into_iter().collect()
        } else {
            BTreeMap::new()
        };
        assert_eq!(r.after.counters(t), want, "n = {n}");
    }
}

// =============================================================================================
// T10 determinism
// =============================================================================================

/// REQ-CORE-006 (CR 111.2, CR 701.7a): every token instruction run twice from the same cloned
/// base state ends with the same state hash.
#[test]
fn req_core_006_cr_701_7a_token_instructions_deterministic() {
    let mut h = Host::new();
    let s = h.creature(P2);
    let _t = h.add_token(P1, None, creature_token("test.token_a"));
    let _army = h.add(ZoneKind::Battlefield, P1, Card::Army(false));
    let c = bind(ctx(P1), "s", ro(&[s]));
    let instrs = vec![
        predefined("a", Some(2)),
        predefined("Incubator", None),
        create(
            inline_a(),
            2,
            Some(json!({"counters": {"shield": 1}})),
            None,
        ),
        copy_of(Some(json!({"power": 4}))),
        Instruction::Populate,
        amass(2),
        incubate(2),
    ];
    for i in instrs {
        let r1 = run(h.clone(), TOKEN, &c, &i).ok();
        let r2 = run(h.clone(), TOKEN, &c, &i).ok();
        assert_eq!(r1.hash, r2.hash, "{i:?}");
        assert_eq!(r1.after.world_bytes(), r2.after.world_bytes(), "{i:?}");
    }
}

// =============================================================================================
// T11 wrong family
// =============================================================================================

/// REQ-DSL-010: a counter instruction or a DRAW given to the token entry returns the pinned
/// Procedure message and changes nothing.
#[test]
fn req_dsl_010_token_entry_rejects_other_families() {
    let cases = vec![
        (
            Instruction::PutCounters {
                maximum_total: None,
                up_to: false,
                divided: None,
                objects: sel("x"),
                kind: "test.kind".to_string(),
                count: lit(1),
            },
            "PUT_COUNTERS",
        ),
        (Instruction::Proliferate { choice: None }, "PROLIFERATE"),
        (
            Instruction::Draw {
                player: you(),
                count: lit(1),
            },
            "DRAW",
        ),
    ];
    for (i, op) in cases {
        let r = run(Host::new(), TOKEN, &ctx(P1), &i);
        assert_eq!(
            r.procedure_error(),
            format!("wrong instruction family: {op} is not a token instruction")
        );
        r.assert_nothing_changed();
    }
}
