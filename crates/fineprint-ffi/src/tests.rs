// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

use super::*;

type Entry = unsafe extern "C" fn(*mut FpEngine, u32, *const u8, usize) -> FpResult;
const ENTRIES: &[Entry] = &[
    fp_get_engine_info,
    fp_register_card_database,
    fp_register_card_overrides,
    fp_get_card_support_report,
    fp_validate_deck,
    fp_create_match,
    fp_fork_match,
    fp_serialize_state,
    fp_deserialize_state,
    fp_export_replay_log,
    fp_load_replay_log,
    fp_get_omniscient_state,
    fp_get_player_view,
    fp_get_domain_events,
    fp_get_pending_choice,
    fp_inspect_object,
    fp_explain_legality,
    fp_preview_auto_tap,
    fp_submit_action,
    fp_concede,
    fp_submit_timeout,
    fp_set_player_yields,
    fp_propose_shortcut,
    fp_execute_sandbox_command,
];

fn consume(result: FpResult) -> (i32, Vec<u8>) {
    // SAFETY: Only freshly returned, live FpResult values enter this function.
    unsafe {
        let bytes = std::slice::from_raw_parts(result.data, result.len).to_vec();
        fp_buffer_free(result.data, result.len);
        (result.code, bytes)
    }
}

#[test]
fn req_api_001_req_nfr_002_caller_owns_inputs_and_each_result() {
    let engine = fp_engine_new();
    assert!(!engine.is_null());
    let input = fp_buffer_alloc(2);
    assert!(!input.is_null());
    assert!(fp_buffer_alloc(0).is_null());
    assert!(fp_buffer_alloc(FP_MAX_INPUT + 1).is_null());
    // SAFETY: Both allocations remain live and exclusively held by this test.
    let result = unsafe {
        input.copy_from_nonoverlapping(b"[]".as_ptr(), 2);
        let result = fp_get_engine_info(engine, FP_JSON, input, 2);
        fp_buffer_free(input, 2);
        fp_engine_free(engine);
        fp_engine_free(ptr::null_mut());
        fp_buffer_free(ptr::null_mut(), 0);
        result
    };
    let (code, bytes) = consume(result);
    assert_eq!(code, FP_OK);
    assert_eq!(
        decode(FP_JSON, &bytes).ok().unwrap()["cardCoverage"]["cardsTotal"],
        0
    );
}

#[test]
fn req_nfr_002_every_named_export_handles_decode_errors_and_messagepack() {
    let engine = fp_engine_new();
    let packed = [0x90, 0x90];
    // SAFETY: Live engine and exact extents into local arrays.
    unsafe {
        for &method in ENTRIES {
            assert_eq!(
                consume(method(engine, FP_JSON, b"?".as_ptr(), 1)).0,
                FP_DECODE
            );
            assert_eq!(
                consume(method(engine, FP_MSGPACK, packed.as_ptr(), 2)).0,
                FP_DECODE
            );
            let (code, bytes) = consume(method(engine, FP_MSGPACK, packed.as_ptr(), 1));
            assert!(!bytes.is_empty());
            if code == FP_OK {
                assert!(decode(FP_MSGPACK, &bytes).is_ok());
            } else {
                assert_eq!(code, FP_ENGINE_ERROR);
                assert!(str::from_utf8(&bytes).is_ok());
            }
        }
        fp_engine_free(engine);
    }
}

#[test]
fn req_api_001_rejects_bad_pointers_lengths_and_encodings() {
    let engine = fp_engine_new();
    let empty = b"[]".as_ptr();
    // SAFETY: NULL and lengths above the limit are rejected before dereferencing.
    unsafe {
        let null = ptr::null();
        for r in [
            fp_call(engine, FP_JSON, null, empty, 2),
            fp_call(engine, FP_JSON, c"\xff".as_ptr(), empty, 2),
            fp_export(engine, null, 1),
            fp_export(engine, c"\xff".as_ptr(), 1),
            fp_get_engine_info(ptr::null_mut(), FP_JSON, empty, 2),
            fp_get_engine_info(engine, 0, empty, 2),
            fp_get_engine_info(engine, FP_JSON, ptr::null(), 2),
            fp_get_engine_info(engine, FP_JSON, empty, usize::MAX),
        ] {
            assert_eq!(consume(r).0, FP_INVALID);
        }
        let r = fp_export(engine, c"serializeState".as_ptr(), 777);
        assert_eq!(consume(r).0, FP_ENGINE_ERROR);
        let r = fp_import(engine, FP_JSON, c"deserializeState".as_ptr(), empty, 2);
        assert_eq!(consume(r).0, FP_ENGINE_ERROR);
        // A rejected call has no effect on future calls.
        assert_eq!(
            consume(fp_get_engine_info(engine, FP_JSON, empty, 2)).0,
            FP_OK
        );
        fp_engine_free(engine);
    }
}

#[test]
fn req_api_001_no_unwind_across_abi() {
    let engine = fp_engine_new();
    // SAFETY: This test owns the live engine until the explicit free.
    unsafe {
        let err = dispatch(engine, |_| panic!("test-only panic"));
        assert_eq!(consume(err).0, FP_INTERNAL);
        assert_eq!(
            consume(fp_get_engine_info(engine, FP_JSON, b"[]".as_ptr(), 2)).0,
            FP_INTERNAL
        );
        fp_engine_free(engine);
    }
}

#[test]
fn req_nfr_002_untrusted_frames_are_bounded_and_preserve_unsigned_ids() {
    let value = serde_json::json!([u64::MAX, {"id":9_007_199_254_740_993_u64}]);
    for encoding in [FP_JSON, FP_MSGPACK] {
        let bytes = encode(encoding, value.clone()).ok().unwrap();
        assert_eq!(decode(encoding, &bytes).ok().unwrap(), value);
        for prefix in 0..bytes.len() {
            assert_eq!(
                consume(decode(encoding, &bytes[..prefix]).unwrap_err()).0,
                FP_DECODE
            );
        }
        let mut random = 42_u64;
        for n in 0..512 {
            let bytes: Vec<_> = (0..n)
                .map(|_| {
                    random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (random >> 32) as u8
                })
                .collect();
            if let Err(error) = decode(encoding, &bytes) {
                assert_eq!(consume(error).0, FP_DECODE);
            }
        }
    }
    assert_eq!(consume(decode(9, b"[]").unwrap_err()).0, FP_INVALID);
    assert_eq!(consume(encode(9, value).unwrap_err()).0, FP_INVALID);
}
