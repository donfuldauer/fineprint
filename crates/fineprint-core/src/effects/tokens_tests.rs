// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the token family of effect instructions (REQ-DSL-010, REQ-DSL-011,
// REQ-SUB-001, REQ-SUB-002, REQ-EVENT-001, REQ-CORE-006): CREATE_TOKEN,
// CREATE_PREDEFINED_TOKEN, CREATE_COPY_TOKEN, POPULATE, AMASS and INCUBATE, over the `THost`
// test host of counters_tests.rs (real components, real bus). Synthetic cards only; the
// predefined tokens come from the bundled RulesVocabulary (CR 111.10 vocabulary, R5).

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, EffectId, ObjectId};
use fineprint_dsl::card::ColorBitmask;
use fineprint_dsl::effect::{Instruction, TokenSource};
use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, ValueExpressionAST};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::{Value, json};

use super::counters_tests::{
    THost, TRun, add_ev, assert_tresume, chars, ctx_refs, face_chars, obj_t, tdirect, token_exec,
    trun,
};
use super::zones_tests::{ctx_with, err_text, limit_text, lit, objs, p, select};
use super::*;
use crate::choice::{ChoiceError, ChoiceType, Interrupt};
use crate::events::{DamageTarget, GameEvent};
use crate::interp::{EvalContext, InterpEnv, Referent};
use crate::layers::CopyException;
use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
use crate::zones::ZoneKind;

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn vocab() -> &'static RulesVocabulary {
    RulesVocabulary::bundled().unwrap()
}

fn ctx1() -> EvalContext {
    ctx_with(1, &[], &[])
}

fn predefined(kind: &str, count: Option<i64>) -> Instruction {
    Instruction::CreatePredefinedToken {
        kind: kind.to_owned(),
        count: count.map(lit),
    }
}

fn map(v: Value) -> BTreeMap<String, Value> {
    match v {
        Value::Object(m) => m.into_iter().collect(),
        _ => panic!("not an object"),
    }
}

fn inline(v: Value, count: i64, modifiers: Option<Value>) -> Instruction {
    Instruction::CreateToken {
        token: TokenSource::Inline(map(v)),
        count: lit(count),
        modifiers: modifiers.map(map),
        controller: None,
    }
}

fn copy_of(except: Option<Value>) -> Instruction {
    Instruction::CreateCopyToken {
        count: None,
        of: objs(),
        except: except.map(map),
    }
}

/// The spec a token object was registered with.
fn spec_of(h: &THost, o: ObjectId) -> TokenSpec {
    let card = h.h.card_of(o);
    h.specs[&card].clone()
}

/// A token created directly (setup) with characteristics `c`, controlled by `controller`.
fn make_token(h: &mut THost, controller: u64, c: crate::objects::Characteristics) -> ObjectId {
    h.h.next_card += 1;
    let card = CardId::new(h.h.next_card);
    h.chars.insert(card, c);
    h.setup(GameEvent::CreateToken {
        owner: p(controller),
        card,
        controller: None,
    });
    h.h.now(card).unwrap()
}

fn stop_tokens(h: &mut THost) {
    h.h.add(ReplacementEffect::new(
        EffectId::new(1),
        EventMatcher::new(BusEventKind::CreateToken),
        Action::Instead(vec![]),
    ));
}

fn strs(xs: &[&str]) -> BTreeSet<String> {
    xs.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------------
// CREATE_PREDEFINED_TOKEN
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-001, REQ-DSL-010 (CR 111.10, CR 111.10i, CR 701.7a): every predefined token of the
/// vocabulary (letters a-x without l and o) can be created by letter and by name with exactly
/// the vocabulary characteristics; the Incubator has a front and a back face.
#[test]
fn every_predefined_token_by_letter_and_name() {
    let tokens = &vocab().predefined_tokens;
    assert_eq!(tokens.len(), 22);
    for t in tokens {
        for key in [t.letter.as_str(), t.name.as_str()] {
            let h = THost::new();
            let (h2, r) = tdirect(token_exec, &h, &ctx1(), &predefined(key, None));
            r.unwrap();
            let created = h2.tokens();
            assert_eq!(created.len(), 1, "{key}");
            let spec = spec_of(&h2, created[0]);
            assert_eq!(spec, token_spec_from_vocabulary(t), "{key}");
            let f = &t.faces[0];
            assert_eq!(spec.front.name, f.name);
            assert_eq!(spec.front.colors, f.colors);
            assert_eq!(spec.front.card_types, f.card_types);
            assert_eq!(spec.front.subtypes, f.subtypes);
            assert_eq!(spec.front.supertypes, f.supertypes);
            assert_eq!(
                (spec.front.power, spec.front.toughness),
                (f.power, f.toughness)
            );
            assert_eq!(spec.front.abilities, f.abilities);
            assert_eq!(spec.back.is_some(), t.faces.len() == 2, "{key}");
            let v = h2.object(created[0]).unwrap();
            assert!(v.is_token);
            assert_eq!(v.owner, p(1));
            assert_eq!(v.controller, Some(p(1)));
            assert_eq!(v.characteristics, face_chars(&spec.front));
        }
    }
    let incubator = vocab().token("Incubator").unwrap();
    let spec = token_spec_from_vocabulary(incubator);
    let back = spec.back.unwrap();
    assert_eq!(back.name, incubator.faces[1].name);
    assert_eq!(back.card_types, incubator.faces[1].card_types);
}

/// REQ-SUB-001 (CR 111.10): a vocabulary entry without faces gives a face named after the
/// token.
#[test]
fn token_spec_from_vocabulary_without_faces() {
    let mut t = vocab().token("a").unwrap().clone();
    t.faces.clear();
    let spec = token_spec_from_vocabulary(&t);
    assert_eq!(spec.front.name, t.name);
    assert!(spec.front.card_types.is_empty());
    assert!(spec.back.is_none());
}

/// REQ-DSL-010 (CR 701.7a, CR 608.2h): count 3 creates three tokens in one batch; 0 creates
/// none; a count above 4096 is refused.
#[test]
fn predefined_count() {
    let h = THost::new();
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &predefined("f", Some(3)));
    r.unwrap();
    assert_eq!(h2.tokens().len(), 3);
    assert_eq!(h2.submitted().len(), 1);
    assert_eq!(h2.submitted()[0].len(), 3);
    let (h3, r) = tdirect(token_exec, &h, &ctx1(), &predefined("f", Some(0)));
    r.unwrap();
    assert!(h3.submitted().is_empty());
    let (h4, r) = tdirect(token_exec, &h, &ctx1(), &predefined("f", Some(4097)));
    assert!(limit_text(r).contains("4096"));
    assert!(h4.submitted().is_empty());
}

/// REQ-SUB-001: an unknown predefined token is a procedure failure.
#[test]
fn predefined_unknown() {
    let h = THost::new();
    let (_, r) = tdirect(token_exec, &h, &ctx1(), &predefined("test.none", None));
    assert!(err_text(r).contains("unknown predefined token"));
}

// ---------------------------------------------------------------------------------------------
// CREATE_TOKEN
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 111.3, CR 111.4): an inline token with a name keeps it; without a name it
/// is named after its subtypes plus "Token", or "Token" without subtypes.
#[test]
fn inline_token_names() {
    let h = THost::new();
    let cases = [
        (
            json!({"name": "test.token", "cardTypes": ["Creature"], "subtypes": ["Testkin"],
                   "colors": ["green", "white"], "power": 1, "toughness": 2,
                   "supertypes": ["Legendary"], "abilities": ["test ability text"]}),
            "test.token",
        ),
        (
            json!({"cardTypes": ["Creature"], "subtypes": ["Testkin", "Testling"]}),
            "Testkin Testling Token",
        ),
        (json!({"cardTypes": ["Artifact"]}), "Token"),
    ];
    for (v, name) in cases {
        let (h2, r) = tdirect(token_exec, &h, &ctx1(), &inline(v, 1, None));
        r.unwrap();
        let t = h2.tokens();
        assert_eq!(t.len(), 1);
        assert_eq!(spec_of(&h2, t[0]).front.name, name);
        assert_eq!(
            h2.object(t[0]).unwrap().characteristics.names,
            strs(&[name])
        );
    }
    let (h2, _) = tdirect(
        token_exec,
        &h,
        &ctx1(),
        &inline(
            json!({"name": "test.token", "cardTypes": ["Creature"], "colors": ["green", "white"],
                   "power": 1, "toughness": 2, "abilities": ["test ability text"]}),
            1,
            None,
        ),
    );
    let t = h2.tokens()[0];
    let spec = spec_of(&h2, t);
    assert_eq!(
        spec.front.colors,
        vec!["green".to_owned(), "white".to_owned()]
    );
    assert_eq!((spec.front.power, spec.front.toughness), (Some(1), Some(2)));
    assert_eq!(spec.front.abilities, vec!["test ability text".to_owned()]);
    assert_eq!(
        h2.object(t).unwrap().characteristics.colors,
        ColorBitmask::new(1 | 16).unwrap()
    );
}

/// REQ-DSL-010, R12: malformed inline keys and values fail cleanly, naming the key.
#[test]
fn inline_token_errors() {
    let h = THost::new();
    let cases = [
        (
            json!({"cardTypes": ["Creature"], "test.key": 1}),
            "test.key",
        ),
        (json!({"cardTypes": ["Creature"], "power": "x"}), "power"),
        (
            json!({"cardTypes": ["Creature"], "toughness": 18_446_744_073_709_551_615_u64}),
            "toughness",
        ),
        (json!({"cardTypes": ["Creature"], "power": 1.5}), "power"),
        (
            json!({"cardTypes": ["Creature"], "power": 9_007_199_254_740_992_i64}),
            "power",
        ),
        (
            json!({"cardTypes": ["Creature"], "colors": ["purple"]}),
            "colors",
        ),
        (
            json!({"cardTypes": ["Creature"], "colors": "red"}),
            "colors",
        ),
        (json!({"cardTypes": ["Creature"], "name": 3}), "name"),
        (
            json!({"cardTypes": ["Creature"], "subtypes": [1]}),
            "subtypes",
        ),
        (
            json!({"cardTypes": ["Creature"], "abilities": [[]]}),
            "abilities",
        ),
        (
            json!({"cardTypes": ["Creature"], "supertypes": {}}),
            "supertypes",
        ),
        (json!({"cardTypes": []}), "cardTypes"),
        (json!({"name": "test.token"}), "cardTypes"),
        (json!({}), "cardTypes"),
    ];
    for (v, key) in cases {
        let (h2, r) = tdirect(token_exec, &h, &ctx1(), &inline(v.clone(), 1, None));
        let text = err_text(r);
        assert!(text.contains(key), "{v}: {text}");
        assert!(h2.submitted().is_empty());
    }
    let (_, r) = tdirect(
        token_exec,
        &h,
        &ctx1(),
        &inline(json!({"cardTypes": ["Creature"], "test.key": 1}), 1, None),
    );
    assert!(err_text(r).starts_with("unsupported by effects:"));
    // Modifiers.
    for (m, key) in [
        (json!({"test.mod": true}), "test.mod"),
        (json!({"tapped": 1}), "tapped"),
        (json!({"counters": {"+1/+1": -1}}), "counters"),
        (json!({"counters": {"+1/+1": i64::MAX}}), "counters"),
        (json!({"counters": [1]}), "counters"),
        (json!({"counters": {"": 1}}), "counters"),
    ] {
        let (_, r) = tdirect(
            token_exec,
            &h,
            &ctx1(),
            &inline(json!({"cardTypes": ["Creature"]}), 1, Some(m)),
        );
        assert!(err_text(r).contains(key));
    }
}

/// A deterministic pseudo-random generator for the bounded property test (R3: no clock).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A bounded random JSON value.
fn random_value(g: &mut Lcg, depth: u32) -> Value {
    let pick = if depth == 0 { g.below(6) } else { g.below(8) };
    match pick {
        0 => Value::Null,
        1 => Value::Bool(g.below(2) == 1),
        2 => json!(i64::try_from(g.next()).unwrap() - (1 << 30)),
        3 => [
            json!(u64::MAX),
            json!(i64::MIN),
            json!(-1),
            json!(0),
            json!(2.5),
        ][usize::try_from(g.below(5)).unwrap()]
        .clone(),
        4 => {
            let words = ["red", "purple", "Creature", "", "test.x", "+1/+1"];
            json!(words[usize::try_from(g.below(6)).unwrap()])
        }
        5 => json!([]),
        6 => Value::Array(
            (0..g.below(4))
                .map(|_| random_value(g, depth - 1))
                .collect(),
        ),
        _ => Value::Object(random_map(g, depth - 1).into_iter().collect()),
    }
}

/// A bounded random JSON object over the schema keys and some junk keys.
fn random_map(g: &mut Lcg, depth: u32) -> BTreeMap<String, Value> {
    let keys = [
        "name",
        "colors",
        "supertypes",
        "cardTypes",
        "subtypes",
        "power",
        "toughness",
        "abilities",
        "tapped",
        "counters",
        "names",
        "addSubtypes",
        "addCardTypes",
        "addSupertypes",
        "+1/+1",
        "test.junk",
    ];
    let mut out = BTreeMap::new();
    for _ in 0..g.below(5) {
        let k = keys[usize::try_from(g.below(16)).unwrap()];
        out.insert(k.to_owned(), random_value(g, depth));
    }
    out
}

/// REQ-DSL-010, R12: bounded random inline, modifier and exception maps never panic; every
/// outcome is success or a procedure failure.
#[test]
fn property_random_maps_never_panic() {
    let mut h = THost::new();
    let src = h.creature(1);
    let ctx = ctx_refs(1, vec![Referent::Object(src)]);
    let mut g = Lcg(0x5eed);
    for _ in 0..600 {
        let token = random_map(&mut g, 2);
        let mods = random_map(&mut g, 2);
        let except = random_map(&mut g, 2);
        let instructions = [
            Instruction::CreateToken {
                token: TokenSource::Inline(token),
                count: lit(1),
                modifiers: Some(mods),
                controller: None,
            },
            Instruction::CreateCopyToken {
                count: None,
                of: objs(),
                except: Some(except),
            },
        ];
        for ins in instructions {
            let (_, r) = tdirect(token_exec, &h, &ctx, &ins);
            match r {
                Ok(()) | Err(Interrupt::Error(ChoiceError::Procedure(_))) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

/// REQ-DSL-010 (CR 111.3): a token definition is looked up in the host; an unknown one fails.
#[test]
fn token_def_found_and_unknown() {
    let mut h = THost::new();
    let spec = token_spec_from_vocabulary(vocab().token("d").unwrap());
    h.defs.insert("test.def".to_owned(), spec.clone());
    let ins = |id: &str| Instruction::CreateToken {
        token: TokenSource::Def(id.to_owned()),
        count: lit(2),
        modifiers: None,
        controller: None,
    };
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &ins("test.def"));
    r.unwrap();
    let t = h2.tokens();
    assert_eq!(t.len(), 2);
    assert_eq!(spec_of(&h2, t[0]), spec);
    let (_, r) = tdirect(token_exec, &h, &ctx1(), &ins("test.missing"));
    assert!(err_text(r).contains("unknown token definition"));
}

/// REQ-DSL-010 (CR 111.2): the controller of the instruction owns the token; the `controller`
/// member gives it to another player.
#[test]
fn owner_and_controller() {
    let h = THost::new();
    let ins = |controller: Option<PlayerSelectorAST>| Instruction::CreateToken {
        token: TokenSource::Inline(map(json!({"cardTypes": ["Creature"]}))),
        count: lit(1),
        modifiers: None,
        controller,
    };
    let (h2, r) = tdirect(token_exec, &h, &ctx_with(2, &[], &[]), &ins(None));
    r.unwrap();
    let v = h2.object(h2.tokens()[0]).unwrap();
    assert_eq!((v.owner, v.controller), (p(2), Some(p(2))));
    let (h3, r) = tdirect(
        token_exec,
        &h,
        &ctx1(),
        &ins(Some(PlayerSelectorAST::Ref(ReferenceAST::EachOpponent))),
    );
    r.unwrap();
    let v = h3.object(h3.tokens()[0]).unwrap();
    assert_eq!((v.owner, v.controller), (p(1), Some(p(2))));
    assert_eq!(
        h3.submitted()[0],
        vec![GameEvent::CreateToken {
            owner: p(1),
            card: h3.h.card_of(v.id),
            controller: Some(p(2)),
        }]
    );
}

/// REQ-DSL-010, REQ-SUB-002 (CR 701.7a, CR 122.6, CR 122.1c): `tapped` and `counters`
/// modifiers: counters arrive in the next batch, then the tap; shield counters register their
/// effects.
#[test]
fn tapped_and_counters_modifiers() {
    let h = THost::new();
    let ins = inline(
        json!({"cardTypes": ["Creature"], "power": 1, "toughness": 1}),
        2,
        Some(json!({"tapped": true, "counters": {"+1/+1": 2, "shield": 1, "test.zero": 0}})),
    );
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &ins);
    r.unwrap();
    let t = h2.tokens();
    assert_eq!(t.len(), 2);
    let batches = h2.submitted();
    assert_eq!(batches.len(), 3);
    assert_eq!(
        batches[1],
        vec![
            add_ev(obj_t(t[0]), "+1/+1", 2),
            add_ev(obj_t(t[0]), "shield", 1),
            add_ev(obj_t(t[1]), "+1/+1", 2),
            add_ev(obj_t(t[1]), "shield", 1),
        ]
    );
    assert_eq!(
        batches[2],
        vec![
            GameEvent::Tap { object: t[0] },
            GameEvent::Tap { object: t[1] }
        ]
    );
    for o in &t {
        assert!(h2.object(*o).unwrap().tapped);
        assert_eq!(h2.ocount(*o, "+1/+1"), 2);
        assert_eq!(h2.ocount(*o, "test.zero"), 0);
    }
    assert_eq!(h2.effects().len(), 4);
}

/// REQ-EVENT-001 (CR 111.5, CR 614.1): a token a replacement stops is not created, and the
/// modifiers do nothing.
#[test]
fn replaced_token_is_not_created() {
    let mut h = THost::new();
    stop_tokens(&mut h);
    let ins = inline(
        json!({"cardTypes": ["Creature"]}),
        2,
        Some(json!({"tapped": true, "counters": {"+1/+1": 2}})),
    );
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &ins);
    r.unwrap();
    assert!(h2.tokens().is_empty());
    assert_eq!(h2.submitted().len(), 1);
}

// ---------------------------------------------------------------------------------------------
// CREATE_COPY_TOKEN
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010 (CR 707.2, CR 701.7a): a copy token has the copiable values of its source, not
/// its counters or damage.
#[test]
fn copy_token_copies_characteristics_only() {
    let mut h = THost::new();
    let src = h.obj(
        1,
        1,
        ZoneKind::Battlefield,
        chars("test.source", &["Creature"], &["Testkin"], Some((3, 3))),
    );
    h.give(obj_t(src), "+1/+1", 2);
    h.setup(GameEvent::Damage {
        source: None,
        source_controller: None,
        target: DamageTarget::Object(src),
        amount: 1,
        combat: false,
    });
    let ctx = ctx_refs(2, vec![Referent::Object(src), Referent::Object(src)]);
    let (h2, r) = tdirect(token_exec, &h, &ctx, &copy_of(None));
    r.unwrap();
    let t = h2.tokens();
    assert_eq!(t.len(), 1);
    let v = h2.object(t[0]).unwrap();
    assert_eq!(v.characteristics.names, strs(&["test.source"]));
    assert_eq!(v.characteristics.subtypes, strs(&["Testkin"]));
    assert_eq!((v.power, v.toughness), (Some(3), Some(3)));
    assert!(v.counters.is_empty());
    assert_eq!(h2.h.events.markers().damage(t[0]), 0);
    assert_eq!((v.owner, v.controller), (p(2), Some(p(2))));
    assert_eq!(h2.copy_calls, vec![(src, vec![])]);
}

/// REQ-DSL-010 (CR 707.9, CR 707.9e): the exception keys map to copy exceptions; `tapped` and
/// `counters` are additional effects.
#[test]
fn copy_token_exceptions_mapped() {
    let mut h = THost::new();
    let src = h.obj(
        1,
        1,
        ZoneKind::Battlefield,
        chars("test.source", &["Creature"], &["Testkin"], Some((3, 3))),
    );
    let ctx = ctx_refs(1, vec![Referent::Object(src)]);
    let except = json!({
        "names": ["test.copy"], "colors": ["red", "green"], "supertypes": ["Legendary"],
        "cardTypes": ["Artifact", "Creature"], "subtypes": ["Testling"],
        "addSupertypes": ["Snow"], "addCardTypes": ["Enchantment"], "addSubtypes": ["Army"],
        "power": 4, "toughness": 5, "tapped": true, "counters": {"+1/+1": 2}
    });
    let (h2, r) = tdirect(token_exec, &h, &ctx, &copy_of(Some(except)));
    r.unwrap();
    let expected = vec![
        CopyException::AddCardTypes(strs(&["Enchantment"])),
        CopyException::AddSubtypes(strs(&["Army"])),
        CopyException::AddSupertypes(strs(&["Snow"])),
        CopyException::SetCardTypes(strs(&["Artifact", "Creature"])),
        CopyException::SetColors(ColorBitmask::new(8 | 16).unwrap()),
        CopyException::SetNames(strs(&["test.copy"])),
        CopyException::SetPower(ValueExpressionAST::Literal(4)),
        CopyException::SetSubtypes(strs(&["Testling"])),
        CopyException::SetSupertypes(strs(&["Legendary"])),
        CopyException::SetToughness(ValueExpressionAST::Literal(5)),
    ];
    assert_eq!(h2.copy_calls, vec![(src, expected)]);
    let t = h2.tokens()[0];
    let v = h2.object(t).unwrap();
    assert!(v.tapped);
    assert_eq!(h2.ocount(t, "+1/+1"), 2);
    assert_eq!(v.characteristics.names, strs(&["test.copy"]));
    // Unknown and malformed exception keys.
    for (e, key) in [
        (json!({"test.key": 1}), "test.key"),
        (json!({"power": "x"}), "power"),
        (json!({"colors": ["purple"]}), "colors"),
        (json!({"names": "test.copy"}), "names"),
    ] {
        let (_, r) = tdirect(token_exec, &h, &ctx, &copy_of(Some(e)));
        assert!(err_text(r).contains(key));
    }
}

/// REQ-DSL-010 (CR 111.12, CR 111.5): a gone source without last known copiable values, an
/// uncopyable source and an instant or sorcery source give no token. A gone target isn't copied at
/// all (CR 608.2b).
#[test]
fn copy_token_impossible_sources() {
    let mut h = THost::new();
    let gone = h.creature(1);
    h.setup(GameEvent::ZoneChange {
        object: gone,
        request: crate::zones::MoveRequest::new(ZoneKind::Graveyard),
        cause: crate::events::ZoneChangeCause::Other,
    });
    let sorcery = h.h.card(1, ZoneKind::Hand);
    let instant = h.obj(
        1,
        1,
        ZoneKind::Hand,
        chars("test.instant", &["Instant"], &[], None),
    );
    let refused = h.creature(1);
    h.uncopyable.insert(refused);
    let mut ctx = ctx_refs(
        1,
        vec![
            Referent::Object(gone),
            Referent::Object(sorcery),
            Referent::Object(instant),
            Referent::Object(refused),
        ],
    );
    let (h2, r) = tdirect(token_exec, &h, &ctx, &copy_of(None));
    r.unwrap();
    assert!(h2.tokens().is_empty());
    assert!(h2.submitted().is_empty());
    // CR 608.2h. The host is asked for the gone source too: it could know its last values.
    assert_eq!(h2.copy_calls, vec![(gone, vec![]), (refused, vec![])]);
    ctx.targets = vec![Some(Referent::Object(gone))];
    let target = Instruction::CreateCopyToken {
        count: None,
        of: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 }),
        except: None,
    };
    let (h2, r) = tdirect(token_exec, &h, &ctx, &target);
    r.unwrap();
    assert!(h2.tokens().is_empty());
    assert!(h2.copy_calls.is_empty());
}

/// REQ-DSL-010 (CR 701.7a): several sources give one token each, in ascending object order,
/// in one batch.
#[test]
fn copy_token_several_sources_one_batch() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let ctx = ctx_refs(1, vec![Referent::Object(b), Referent::Object(a)]);
    let (h2, r) = tdirect(token_exec, &h, &ctx, &copy_of(None));
    r.unwrap();
    assert_eq!(h2.tokens().len(), 2);
    assert_eq!(h2.submitted().len(), 1);
    assert_eq!(
        h2.copy_calls.iter().map(|c| c.0).collect::<Vec<_>>(),
        vec![a, b]
    );
}

// ---------------------------------------------------------------------------------------------
// POPULATE
// ---------------------------------------------------------------------------------------------

fn creature_token(h: &mut THost, controller: u64, name: &str) -> ObjectId {
    make_token(
        h,
        controller,
        chars(name, &["Creature"], &["Testkin"], Some((1, 1))),
    )
}

/// REQ-DSL-010 (CR 701.36b): no creature token you control: nothing.
#[test]
fn populate_none() {
    let mut h = THost::new();
    h.creature(1);
    creature_token(&mut h, 2, "test.theirs");
    make_token(&mut h, 1, chars("test.relic", &["Artifact"], &[], None));
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &Instruction::Populate);
    r.unwrap();
    assert!(h2.submitted().is_empty());
    assert!(h2.copy_calls.is_empty());
}

/// REQ-DSL-010 (CR 701.36a): one creature token is copied without a question.
#[test]
fn populate_one_without_question() {
    let mut h = THost::new();
    let t = creature_token(&mut h, 1, "test.mine");
    let h2 = trun(token_exec, &h, &ctx1(), &Instruction::Populate, &[]).done();
    assert_eq!(h2.copy_calls, vec![(t, vec![])]);
    assert_eq!(h2.tokens().len(), 2);
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.36a, CR 608.2d): several creature tokens: one OBJECTS
/// choice (exactly one) by the controller; resumed and replayed runs agree.
#[test]
fn populate_several_asks() {
    let mut h = THost::new();
    let a = creature_token(&mut h, 1, "test.a");
    let b = creature_token(&mut h, 1, "test.b");
    let req = trun(token_exec, &h, &ctx1(), &Instruction::Populate, &[]).pending();
    assert_eq!(req.choice_type, ChoiceType::SelectObjectsFromZone);
    assert_eq!((req.min, req.max), (1, 1));
    assert_eq!(req.chooser, p(1));
    assert_eq!(req.reason.cr, "CR 701.36a");
    let h2 = trun(
        token_exec,
        &h,
        &ctx1(),
        &Instruction::Populate,
        &[select(&[b])],
    )
    .done();
    assert_eq!(h2.copy_calls, vec![(b, vec![])]);
    let new: Vec<ObjectId> = h2
        .tokens()
        .into_iter()
        .filter(|o| *o != a && *o != b)
        .collect();
    assert_eq!(
        h2.object(new[0]).unwrap().characteristics.names,
        strs(&["test.b"])
    );
    assert_tresume(
        token_exec,
        &h,
        &ctx1(),
        &Instruction::Populate,
        &[select(&[b])],
    );
}

// ---------------------------------------------------------------------------------------------
// AMASS
// ---------------------------------------------------------------------------------------------

fn amass(n: i64) -> Instruction {
    Instruction::Amass {
        player: None,
        remember_as: None,
        n: lit(n),
        subtype: None,
    }
}

/// REQ-DSL-010 (CR 701.47a, CR 701.47d): without an Army, a 0/0 black Zombie Army token is
/// created and then gets N +1/+1 counters in a separate batch; it is already a Zombie.
#[test]
fn amass_creates_army() {
    let h = THost::new();
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &amass(3));
    r.unwrap();
    let t = h2.tokens();
    assert_eq!(t.len(), 1);
    let spec = spec_of(&h2, t[0]);
    assert_eq!(
        spec.front,
        TokenFaceSpec {
            mana_cost: None,
            name: "Zombie Army Token".to_owned(),
            colors: vec!["black".to_owned()],
            supertypes: vec![],
            card_types: vec!["Creature".to_owned()],
            subtypes: vec!["Zombie".to_owned(), "Army".to_owned()],
            power: Some(0),
            toughness: Some(0),
            abilities: vec![],
        }
    );
    assert_eq!(h2.ocount(t[0], "+1/+1"), 3);
    assert_eq!(h2.submitted().len(), 2);
    assert_eq!(h2.submitted()[1], vec![add_ev(obj_t(t[0]), "+1/+1", 3)]);
    assert!(h2.grant_calls.is_empty());
}

/// REQ-DSL-010 (CR 701.47a): an existing Army gets the counters, no token is created, and a
/// non-Zombie Army becomes a Zombie.
#[test]
fn amass_existing_army() {
    let mut h = THost::new();
    let army = h.obj(
        1,
        1,
        ZoneKind::Battlefield,
        chars("test.army", &["Creature"], &["Army"], Some((0, 0))),
    );
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &amass(2));
    r.unwrap();
    assert!(h2.tokens().is_empty());
    assert_eq!(h2.ocount(army, "+1/+1"), 2);
    assert_eq!(h2.grant_calls, vec![(army, "Zombie".to_owned())]);
    assert!(
        h2.object(army)
            .unwrap()
            .characteristics
            .subtypes
            .contains("Zombie")
    );
    // n = 0: no counters, the subtype is still granted.
    let (h3, r) = tdirect(token_exec, &h, &ctx1(), &amass(0));
    r.unwrap();
    assert!(h3.submitted().is_empty());
    assert_eq!(h3.grant_calls, vec![(army, "Zombie".to_owned())]);
    // A negative n is treated as 0.
    let (h4, r) = tdirect(token_exec, &h, &ctx1(), &amass(-2));
    r.unwrap();
    assert!(h4.submitted().is_empty());
}

/// REQ-DSL-010, REQ-DSL-011 (CR 701.47a, CR 701.47c): two Armies: one OBJECTS choice by the
/// controller; an opponent's Army does not count.
#[test]
fn amass_two_armies_asks() {
    let mut h = THost::new();
    let army = |h: &mut THost, c: u64| {
        h.obj(
            c,
            c,
            ZoneKind::Battlefield,
            chars(
                "test.army",
                &["Creature"],
                &["Army", "Zombie"],
                Some((0, 0)),
            ),
        )
    };
    let a = army(&mut h, 1);
    let b = army(&mut h, 1);
    let theirs = army(&mut h, 2);
    let req = trun(token_exec, &h, &ctx1(), &amass(1), &[]).pending();
    assert_eq!((req.min, req.max), (1, 1));
    assert_eq!(req.reason.cr, "CR 701.47a");
    let h2 = trun(token_exec, &h, &ctx1(), &amass(1), &[select(&[b])]).done();
    assert_eq!(
        (
            h2.ocount(a, "+1/+1"),
            h2.ocount(b, "+1/+1"),
            h2.ocount(theirs, "+1/+1")
        ),
        (0, 1, 0)
    );
    assert!(h2.grant_calls.is_empty());
    assert_tresume(token_exec, &h, &ctx1(), &amass(1), &[select(&[b])]);
}

/// REQ-DSL-010 (CR 701.47b): when the Army token is not created, nothing further happens.
#[test]
fn amass_token_prevented() {
    let mut h = THost::new();
    stop_tokens(&mut h);
    let (h2, r) = tdirect(token_exec, &h, &ctx1(), &amass(2));
    r.unwrap();
    assert!(h2.tokens().is_empty());
    assert_eq!(h2.submitted().len(), 1);
    assert!(h2.grant_calls.is_empty());
}

// ---------------------------------------------------------------------------------------------
// INCUBATE
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010, REQ-SUB-001 (CR 701.53a, CR 111.10i): an Incubator token (front and back face
/// from the vocabulary) with N +1/+1 counters; n = 0 still creates the token.
#[test]
fn incubate_creates_incubator() {
    let h = THost::new();
    let (h2, r) = tdirect(
        token_exec,
        &h,
        &ctx1(),
        &Instruction::Incubate { n: lit(3) },
    );
    r.unwrap();
    let t = h2.tokens();
    assert_eq!(t.len(), 1);
    let spec = spec_of(&h2, t[0]);
    assert_eq!(
        spec,
        token_spec_from_vocabulary(vocab().token("Incubator").unwrap())
    );
    assert!(spec.back.is_some());
    assert_eq!(h2.ocount(t[0], "+1/+1"), 3);
    let (h3, r) = tdirect(
        token_exec,
        &h,
        &ctx1(),
        &Instruction::Incubate { n: lit(0) },
    );
    r.unwrap();
    let t = h3.tokens();
    assert_eq!(t.len(), 1);
    assert!(h3.object(t[0]).unwrap().counters.is_empty());
    assert_eq!(h3.submitted().len(), 1);
}

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-010: other instructions are refused with the pinned wrong-family text.
#[test]
fn wrong_family_error_text() {
    let h = THost::new();
    let ins = Instruction::PutCounters {
        maximum_total: None,
        up_to: false,
        divided: None,
        objects: objs(),
        kind: "test.kind".to_owned(),
        count: lit(1),
    };
    let (_, r) = tdirect(token_exec, &h, &ctx1(), &ins);
    assert_eq!(
        err_text(r),
        "wrong instruction family: PUT_COUNTERS is not a token instruction"
    );
}

/// REQ-DSL-011: a populate answer outside the candidates is a failure.
#[test]
fn populate_bad_answer_fails() {
    let mut h = THost::new();
    creature_token(&mut h, 1, "test.a");
    creature_token(&mut h, 1, "test.b");
    let stranger = h.creature(1);
    match trun(
        token_exec,
        &h,
        &ctx1(),
        &Instruction::Populate,
        &[select(&[stranger])],
    ) {
        TRun::Failed(e) => assert!(matches!(e, ChoiceError::Invalid { .. }), "{e:?}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// REQ-DSL-010, REQ-ING-006. CR 701.47a. A typed instruction creates the
/// indicated Army, or grants that type to an Army without replacing its other types.
#[test]
fn amass_printed_subtypes_are_additive() {
    let op = |name: &str| Instruction::Amass {
        player: None,
        remember_as: None,
        n: lit(2),
        subtype: Some(name.to_owned()),
    };
    let (created, result) = tdirect(token_exec, &THost::new(), &ctx1(), &op("Wizard"));
    result.unwrap();
    let id = created.tokens()[0];
    assert_eq!(spec_of(&created, id).front.subtypes, ["Wizard", "Army"]);
    assert!(created.grant_calls.is_empty());
    let (updated, result) = tdirect(token_exec, &created, &ctx1(), &op("Warrior"));
    result.unwrap();
    assert_eq!(updated.tokens(), [id]);
    assert_eq!(updated.grant_calls, [(id, "Warrior".to_owned())]);
    let view = updated.object(id).unwrap();
    assert!(view.characteristics.subtypes.contains("Wizard"));
    assert!(view.characteristics.subtypes.contains("Warrior"));
    assert_eq!(updated.ocount(id, "+1/+1"), 4);
}

/// REQ-DSL-010. CR 111.3, 608.2h. The token carries the resolved base
/// characteristics even when the same instruction is used with another X.
#[test]
fn inline_token_calculated_bases() {
    let h = THost::new();
    let make = inline(
        json!({"cardTypes":["Creature"],"power":"X",
        "toughness":{"MATH":{"op":"ADD","lhs":"X","rhs":{"LITERAL":1}}}}),
        2,
        None,
    );
    let mut ctx = ctx1();
    for n in [3, 7] {
        ctx.x = Some(n);
        let (after, result) = tdirect(token_exec, &h, &ctx, &make);
        result.unwrap();
        assert_eq!(after.tokens().len(), 2);
        for token in after.tokens() {
            let front = &spec_of(&after, token).front;
            assert_eq!((front.power, front.toughness), (Some(n), Some(n + 1)));
        }
    }
    for bad in [
        json!({"LITERAL":1,"extra":2}),
        json!({"MATH":{"op":"ADD","lhs":"X"}}),
        json!("x"),
    ] {
        let invalid = inline(
            json!({"cardTypes":["Creature"],"power":bad,"toughness":1}),
            2,
            None,
        );
        let (after, result) = tdirect(token_exec, &h, &ctx, &invalid);
        assert!(result.is_err());
        assert!(after.tokens().is_empty());
    }
}

#[test]
fn req_dsl_010_copy_token_count_batches_and_bounds() {
    let mut h = THost::new();
    let a = h.creature(1);
    let b = h.creature(2);
    let ctx = ctx_refs(
        1,
        vec![
            Referent::Object(b),
            Referent::Object(a),
            Referent::Object(b),
        ],
    );
    let mut copies = copy_of(None);
    for n in [2, 0, -1, 2049, 4097] {
        let Instruction::CreateCopyToken { count, .. } = &mut copies else {
            unreachable!()
        };
        *count = Some(lit(n));
        let (after, r) = tdirect(token_exec, &h, &ctx, &copies);
        if n == 2 {
            r.unwrap();
            assert_eq!(after.submitted().len(), 1);
            assert_eq!(after.tokens().len(), 4);
            assert_eq!(
                after.copy_calls.iter().map(|c| c.0).collect::<Vec<_>>(),
                vec![a, a, b, b]
            );
        } else {
            assert_eq!(r.is_err(), n > 0);
            assert!(after.tokens().is_empty());
            assert!(after.copy_calls.is_empty());
            assert!(after.submitted().is_empty());
        }
    }
}
