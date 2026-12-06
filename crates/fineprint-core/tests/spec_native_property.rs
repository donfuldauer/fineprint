// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Seeded property tests for `fineprint_core::native` (REQ-DSL-015, REQ-CORE-006, R12):
//! (1) `NativeKey::parse` survives bounded random bytes and random Unicode text, and every key
//! it accepts re-displays to the identical text and re-parses equal; (2) `NativeRecord`
//! deserialization survives random JSON and random bytes; (3) `may_interact` is symmetric over
//! random declarations and reflexive exactly for non-empty ones; (4) random registration orders
//! give identical `keys()` and identical behaviour; (5) `check_definition` does not depend on
//! the registration order. Deterministic seeds only (R3): no clock, no system randomness.
//! Black-box: written from the work-item brief only. Synthetic data only (R5).

mod spec_native_support;

use std::collections::BTreeMap;

use fineprint_core::native::{
    NativeDeclaration, NativeError, NativeKey, NativeRecord, NativeRegistry, NativeSpec,
};
use fineprint_dsl::ability::{Layer, RuleKind};
use serde_json::{Value, json};
use spec_native_support::*;

const CASES: u64 = 300;

/// A random string over an alphabet that mixes key-like and hostile characters.
fn random_text(rng: &mut Lcg, max_len: u64) -> String {
    const ALPHABET: [char; 28] = [
        'n',
        'a',
        't',
        'i',
        'v',
        'e',
        '.',
        '@',
        '_',
        '0',
        '1',
        '9',
        'A',
        'Z',
        ' ',
        '\t',
        '\n',
        '-',
        '+',
        '\u{e9}',
        '\u{ff21}',
        '\u{0661}',
        '\u{0}',
        '\u{10ffff}',
        '\u{1f600}',
        'x',
        'y',
        'z',
    ];
    let mut s = String::new();
    if rng.below(2) == 0 {
        s.push_str("native.");
    }
    for _ in 0..rng.below(max_len) {
        s.push(rng.pick(&ALPHABET));
    }
    if rng.below(2) == 0 {
        s.push('@');
        s.push_str(&rng.below(5_000_000_000).to_string());
    }
    s
}

/// Property 1a (REQ-DSL-015, R12): `parse` never panics on random bytes (lossily decoded) or
/// random Unicode; every accepted key round-trips through `Display` and `parse`.
#[test]
fn prop1_key_parse_never_panics_and_round_trips() {
    let mut accepted = 0u32;
    let mut rejected = 0u32;
    for seed in 0..CASES * 4 {
        let mut rng = Lcg::new(0x4B45_0000 + seed);
        let text = if rng.below(3) == 0 && rng.below(2) == 0 {
            // A valid key, with one random character inserted or removed half the time.
            let mut t: Vec<char> = rand_key(&mut rng).to_string().chars().collect();
            if rng.below(2) == 0 {
                let at = usize::try_from(rng.below(t.len() as u64)).expect("fits");
                if rng.below(2) == 0 {
                    t.remove(at);
                } else {
                    t.insert(at, rng.pick(&['.', '@', 'A', ' ', '0', '_', '\u{e9}']));
                }
            }
            t.into_iter().collect()
        } else if rng.below(3) == 0 {
            let bytes: Vec<u8> = (0..rng.below(40))
                .map(|_| u8::try_from(rng.below(256)).expect("byte"))
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            random_text(&mut rng, 24)
        };
        match NativeKey::parse(&text) {
            Ok(k) => {
                accepted += 1;
                assert_eq!(k.to_string(), text, "seed {seed}: display is the input");
                assert_eq!(
                    NativeKey::parse(&k.to_string()),
                    Ok(k.clone()),
                    "seed {seed}"
                );
                assert!(k.version() >= 1);
                assert!(k.id().len() <= 128);
                assert!(k.id().starts_with("native."));
            }
            Err(NativeError::BadKey(_)) => rejected += 1,
            Err(other) => panic!("seed {seed}: parse of {text:?} returned {other:?}"),
        }
    }
    assert!(
        accepted > 20,
        "the generator reaches valid keys ({accepted})"
    );
    assert!(rejected > 20, "and invalid ones ({rejected})");
}

/// Property 1b (REQ-DSL-015): random valid keys round-trip and order consistently with the
/// tuple (id, version).
#[test]
fn prop1_valid_keys_round_trip_and_order_like_tuples() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0x4B46_0000 + seed);
        let a = rand_key(&mut rng);
        let b = rand_key(&mut rng);
        assert_eq!(NativeKey::parse(&a.to_string()), Ok(a.clone()));
        let tuple_order = (a.id(), a.version()).cmp(&(b.id(), b.version()));
        assert_eq!(a.cmp(&b), tuple_order, "{a} vs {b}");
        assert_eq!(a == b, tuple_order == std::cmp::Ordering::Equal);
        let text = serde_json::to_string(&a).expect("serializes");
        assert_eq!(
            serde_json::from_str::<NativeKey>(&text).expect("deserializes"),
            a
        );
    }
}

fn random_json(rng: &mut Lcg, depth: u32) -> Value {
    match rng.below(if depth == 0 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(rng.range(-5, 5_000_000_000)),
        3 => Value::String(random_text(rng, 8)),
        4 => json!(rng.below(u64::MAX)),
        5 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_json(rng, depth - 1))
                .collect(),
        ),
        _ => {
            let mut m = serde_json::Map::new();
            for _ in 0..rng.below(4) {
                m.insert(
                    rng.pick(&["id", "version", "params", "x", "lookBack", "layers"])
                        .to_string(),
                    random_json(rng, depth - 1),
                );
            }
            Value::Object(m)
        }
    }
}

/// A record-shaped object whose members are each valid, wrong or absent at random.
fn record_like(rng: &mut Lcg) -> Value {
    let mut m = serde_json::Map::new();
    if rng.below(5) != 0 {
        let id = if rng.below(2) == 0 {
            json!("native.a.b")
        } else {
            random_json(rng, 1)
        };
        m.insert("id".to_string(), id);
    }
    if rng.below(5) != 0 {
        let v = if rng.below(2) == 0 {
            json!(rng.range(1, 9))
        } else {
            random_json(rng, 1)
        };
        m.insert("version".to_string(), v);
    }
    if rng.below(5) != 0 {
        let p = if rng.below(2) == 0 {
            json!({"k": rng.range(0, 9)})
        } else {
            random_json(rng, 2)
        };
        m.insert("params".to_string(), p);
    }
    if rng.below(6) == 0 {
        m.insert("extra".to_string(), json!(1));
    }
    Value::Object(m)
}

/// Property 2 (REQ-DSL-015, R12): record deserialization never panics on random JSON or random
/// bytes; a record it accepts re-serializes to text that decodes to the same record.
#[test]
fn prop2_record_deserialize_never_panics() {
    let mut accepted = 0u32;
    for seed in 0..CASES * 3 {
        let mut rng = Lcg::new(0x5245_0000 + seed);
        let candidate = match rng.below(3) {
            0 => random_json(&mut rng, 3),
            _ => record_like(&mut rng),
        };
        let text = serde_json::to_string(&candidate).expect("text");
        if let Ok(rec) = serde_json::from_str::<NativeRecord>(&text) {
            accepted += 1;
            let again = serde_json::to_string(&rec).expect("serializes");
            assert_eq!(
                serde_json::from_str::<NativeRecord>(&again).expect("decodes"),
                rec,
                "seed {seed}"
            );
            // Only the three members are ever written.
            let v: Value = serde_json::from_str(&again).expect("json");
            let keys: Vec<&str> = v
                .as_object()
                .expect("object")
                .keys()
                .map(String::as_str)
                .collect();
            let mut sorted = keys.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, vec!["id", "params", "version"]);
        }
        // Random bytes, including truncations of a valid text.
        let bytes: Vec<u8> = (0..rng.below(48))
            .map(|_| u8::try_from(rng.below(256)).expect("byte"))
            .collect();
        let _ = serde_json::from_slice::<NativeRecord>(&bytes);
        let valid = br#"{"id":"native.a","version":1,"params":{"k":[1,2]}}"#;
        let cut = usize::try_from(rng.below(valid.len() as u64 + 1)).expect("fits");
        let _ = serde_json::from_slice::<NativeRecord>(&valid[..cut]);
    }
    assert!(
        accepted > 10,
        "the generator reaches valid records ({accepted})"
    );
}

/// Property 3 (REQ-DSL-015; SRS §6.2): over random declarations `may_interact` is symmetric,
/// reflexive exactly when non-empty, equal to "shares a layer or a kind", and empty interacts
/// with nothing.
#[test]
fn prop3_may_interact_is_symmetric() {
    for seed in 0..CASES {
        let mut rng = Lcg::new(0x4D49_0000 + seed);
        let a = rand_decl(&mut rng);
        let b = rand_decl(&mut rng);
        assert_eq!(
            a.may_interact(&b),
            b.may_interact(&a),
            "seed {seed}: {a:?} vs {b:?}"
        );
        assert_eq!(a.may_interact(&a), !a.is_empty(), "seed {seed}");
        let shared = a.layers().intersection(b.layers()).next().is_some()
            || a.rule_kinds().intersection(b.rule_kinds()).next().is_some();
        assert_eq!(a.may_interact(&b), shared, "seed {seed}");
        assert!(!NativeDeclaration::default().may_interact(&b));
        // Duplicates in the input never matter.
        let doubled = NativeDeclaration::new(
            a.layers().iter().chain(a.layers().iter()).copied(),
            a.rule_kinds().iter().chain(a.rule_kinds().iter()).copied(),
        );
        assert_eq!(doubled, a);
    }
}

fn shuffle<T>(rng: &mut Lcg, items: &mut [T]) {
    for i in (1..items.len()).rev() {
        let j = usize::try_from(rng.below(i as u64 + 1)).expect("fits");
        items.swap(i, j);
    }
}

/// A pool of `(id, version, declaration)` entries with unique keys.
fn random_pool(rng: &mut Lcg) -> Vec<(String, u32, NativeDeclaration)> {
    let mut pool: Vec<(String, u32, NativeDeclaration)> = Vec::new();
    for i in 0..rng.range(2, 8) {
        let id = gen_id(u64::try_from(i).expect("small"));
        for v in 1..=u32::try_from(rng.range(1, 3)).expect("small") {
            pool.push((id.clone(), v, rand_decl(rng)));
        }
    }
    pool
}

fn build(pool: &[(String, u32, NativeDeclaration)]) -> NativeRegistry {
    let mut r = NativeRegistry::new();
    for (id, v, d) in pool {
        r.register(spec_of(id, *v, d.clone()))
            .expect("unique keys register");
    }
    r
}

/// Property 4 (REQ-DSL-015, REQ-CORE-006): any registration order of the same natives gives the
/// same ascending `keys()` and the same answers to `get`, `check_instruction` and
/// `effective_declaration`.
#[test]
fn prop4_registration_order_does_not_matter() {
    for seed in 0..CASES / 3 {
        let mut rng = Lcg::new(0x5245_4700 + seed);
        let pool = random_pool(&mut rng);
        let mut shuffled = pool.clone();
        shuffle(&mut rng, &mut shuffled);
        let (a, b) = (build(&pool), build(&shuffled));
        let ka: Vec<NativeKey> = a.keys().cloned().collect();
        let kb: Vec<NativeKey> = b.keys().cloned().collect();
        assert_eq!(ka, kb, "seed {seed}");
        let mut sorted = ka.clone();
        sorted.sort();
        assert_eq!(ka, sorted, "ascending");
        assert_eq!(a.len(), pool.len());
        // Probe every registered key, a version beyond, and an unknown id; with random claims.
        for (id, v, _) in &pool {
            for version in [*v, *v + 5] {
                let mut call = ast(id, version);
                if rng.below(2) == 0 {
                    call.layers =
                        Some(rand_subset(&mut rng, &Layer::ALL[..6])).filter(|l| !l.is_empty());
                }
                if rng.below(2) == 0 {
                    call.rule_kinds =
                        Some(rand_subset(&mut rng, &RuleKind::ALL[..6])).filter(|l| !l.is_empty());
                }
                let ra = a
                    .check_instruction(&call)
                    .map(|s| (s.key().clone(), s.declaration().clone()));
                let rb = b
                    .check_instruction(&call)
                    .map(|s| (s.key().clone(), s.declaration().clone()));
                assert_eq!(ra, rb, "seed {seed}: {id}@{version}");
                assert_eq!(
                    a.effective_declaration(&call),
                    b.effective_declaration(&call)
                );
                let known = pool.iter().any(|(i, vv, _)| i == id && *vv == version);
                if !known {
                    assert_eq!(ra.map(|_| ()), Err(NativeError::Unknown(key(id, version))));
                }
            }
        }
        assert!(a.check_instruction(&ast("native.t.absent", 1)).is_err());
        // A duplicate registration fails in both, whatever the order.
        let (id, v, d) = &pool[0];
        let mut a2 = a.clone();
        assert_eq!(
            a2.register(spec_of(id, *v, d.clone())),
            Err(NativeError::Duplicate(key(id, *v)))
        );
    }
}

/// Property 5 (REQ-DSL-015, REQ-CORE-006): the result of `check_definition` is a function of the
/// definition and the SET of registered natives: independent of the registration order, and
/// every counted native is registered.
#[test]
fn prop5_check_definition_ignores_registration_order() {
    for seed in 0..40u64 {
        let mut rng = Lcg::new(0x434B_0000 + seed);
        let pool = random_pool(&mut rng);
        let mut shuffled = pool.clone();
        shuffle(&mut rng, &mut shuffled);
        let (a, b) = (build(&pool), build(&shuffled));
        // A random definition: natives from the pool (some at a wrong version, some declaring
        // layers) plus a few unknown ones, spread over abilities and faces.
        let mut abilities: Vec<Vec<Value>> = Vec::new();
        for _ in 0..rng.range(1, 3) {
            let mut effects = Vec::new();
            for _ in 0..rng.range(0, 4) {
                let (id, v, _) =
                    &pool[usize::try_from(rng.below(pool.len() as u64)).expect("fits")];
                let version = if rng.below(4) == 0 { *v + 7 } else { *v };
                let id = if rng.below(6) == 0 {
                    "native.t.absent"
                } else {
                    id.as_str()
                };
                if rng.below(3) == 0 {
                    let layer = rng.pick(Layer::ALL).as_str();
                    effects.push(node_declaring(id, u64::from(version), &[layer], &[]));
                } else {
                    effects.push(node(id, u64::from(version)));
                }
                if rng.below(3) == 0 {
                    effects.push(draw_instruction());
                }
            }
            abilities.push(effects);
        }
        let def = def_faces(&[abilities]);
        let ra = a.check_definition(&def);
        let rb = b.check_definition(&def);
        assert_eq!(ra, rb, "seed {seed}");
        match &ra {
            Ok(usage) => {
                for (k, n) in pairs(usage) {
                    assert!(a.contains(&k), "seed {seed}: counted {k} is registered");
                    assert!(n >= 1);
                }
            }
            Err(errors) => {
                assert!(!errors.is_empty());
                let shown = texts(errors);
                let mut sorted = shown.clone();
                sorted.sort();
                sorted.dedup();
                assert_eq!(shown, sorted, "seed {seed}: sorted and de-duplicated");
            }
        }
    }
}

/// Property 4b (REQ-DSL-015): a duplicate-free registry built from the same pool twice is
/// behaviourally the same through `BTreeMap`-style lookups (every key found, none extra).
#[test]
fn prop4_lookup_matches_the_pool() {
    for seed in 0..CASES / 3 {
        let mut rng = Lcg::new(0x4C4B_0000 + seed);
        let pool = random_pool(&mut rng);
        let r = build(&pool);
        let want: BTreeMap<NativeKey, NativeDeclaration> = pool
            .iter()
            .map(|(id, v, d)| (key(id, *v), d.clone()))
            .collect();
        let got: BTreeMap<NativeKey, NativeDeclaration> = r
            .keys()
            .map(|k| (k.clone(), r.get(k).expect("listed").declaration().clone()))
            .collect();
        assert_eq!(got, want, "seed {seed}");
        let _: Option<NativeSpec> = None;
    }
}
