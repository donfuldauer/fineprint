// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Property tests of the untrusted-input parsers of the native module (REQ-DSL-015, R12):
// bounded seeded random bytes never panic `NativeKey::parse`, `NativeRecord` deserialization or
// the definition walk, and accepted keys round-trip.

use fineprint_base::prng::Pcg64Dxsm;
use serde_json::Value;

use super::{NativeKey, NativeRecord, NativeRegistry};

/// Random bytes biased towards the key and JSON alphabets.
fn bytes(rng: &mut Pcg64Dxsm, max_len: u64) -> Vec<u8> {
    const ALPHABET: &[u8] = b"native.turn_control@0123456789{}[]\":,-+ aAz\xc3\xa9\x00";
    let len = rng.next_bounded(max_len + 1).unwrap();
    (0..len)
        .map(|_| {
            if rng.next_bounded(4).unwrap() == 0 {
                u8::try_from(rng.next_bounded(256).unwrap()).unwrap()
            } else {
                let i = usize::try_from(rng.next_bounded(ALPHABET.len() as u64).unwrap()).unwrap();
                ALPHABET[i]
            }
        })
        .collect()
}

#[test]
fn req_dsl_015_property_key_parse_never_panics_and_round_trips() {
    // REQ-DSL-015, R12: random text into `parse`; whatever it accepts is valid and round-trips.
    let mut rng = Pcg64Dxsm::from_u64_seed(0x64_0002);
    for _ in 0..20_000 {
        let raw = bytes(&mut rng, 40);
        let text = String::from_utf8_lossy(&raw);
        if let Ok(k) = NativeKey::parse(&text) {
            assert!(k.is_valid());
            assert_eq!(k.to_string(), text);
            assert_eq!(NativeKey::parse(&k.to_string()).unwrap(), k);
        }
    }
    for text in ["native.a@1", "native.zz_9.b@4294967295"] {
        assert!(NativeKey::parse(text).is_ok());
    }
}

#[test]
fn req_dsl_015_property_record_deserialize_never_panics() {
    // REQ-DSL-015, R12: random bytes (and mutations of a valid record) into the deserializer.
    let mut rng = Pcg64Dxsm::from_u64_seed(0x64_0003);
    let valid = br#"{"id":"native.turn.control_player","version":1,"params":{"player":2}}"#;
    let mut accepted = 0u32;
    for i in 0..20_000 {
        let input = if i % 2 == 0 {
            bytes(&mut rng, 80)
        } else {
            let mut v = valid.to_vec();
            for _ in 0..=rng.next_bounded(3).unwrap() {
                let at = usize::try_from(rng.next_bounded(v.len() as u64).unwrap()).unwrap();
                v[at] = bytes(&mut rng, 1).first().copied().unwrap_or(b'x');
            }
            v
        };
        if let Ok(r) = serde_json::from_slice::<NativeRecord>(&input) {
            accepted += 1;
            assert!(r.key.is_valid());
            let text = serde_json::to_string(&r).unwrap();
            assert_eq!(serde_json::from_str::<NativeRecord>(&text).unwrap(), r);
        }
        // The definition walk never panics on any JSON tree either.
        if let Ok(tree) = serde_json::from_slice::<Value>(&input) {
            let _ = NativeRegistry::builtin().check_value(&tree);
        }
    }
    assert!(serde_json::from_slice::<NativeRecord>(valid).is_ok());
    let _ = accepted;
}
