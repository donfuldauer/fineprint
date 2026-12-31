// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Duplicate members at the C boundary (REQ-NFR-002, REQ-DSL-001).
use fineprint_ffi::*;

const CARD: &str = include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");

fn register(encoding: u32, args: &[u8]) -> (i32, String) {
    let method = c"registerCardDefinitions".as_ptr();
    // SAFETY: a live engine, a terminated name, readable bytes; each result is freed once.
    unsafe {
        let e = fp_engine_new();
        let r = fp_call(e, encoding, method, args.as_ptr(), args.len());
        let data = std::slice::from_raw_parts(r.data, r.len).to_vec();
        let code = r.code;
        fp_buffer_free(r.data, r.len);
        fp_engine_free(e);
        (code, String::from_utf8_lossy(&data).into_owned())
    }
}

#[test]
fn a_duplicate_member_is_refused() {
    let (code, text) = register(FP_JSON, format!("[[{CARD}]]").as_bytes());
    assert_eq!(code, FP_OK, "{text}");
    let twice = CARD.replacen('{', "{\"digitalOnly\": true,", 1);
    assert_eq!(twice.matches("\"digitalOnly\"").count(), 2);
    let (code, text) = register(FP_JSON, format!("[[{twice}]]").as_bytes());
    assert_eq!(code, FP_DECODE, "{text}");
    assert!(text.contains("digitalOnly"), "{text}");
}

#[test]
fn a_duplicate_member_in_messagepack_is_refused() {
    // [[{"a": 1, "a": 2}]], then the same with "b" for the second name.
    let twice = b"\x91\x91\x82\xa1a\x01\xa1a\x02";
    assert_eq!(register(FP_MSGPACK, twice).0, FP_DECODE);
    let once = b"\x91\x91\x82\xa1a\x01\xa1b\x02";
    assert_eq!(register(FP_MSGPACK, once).0, FP_ENGINE_ERROR);
}
