// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Named C symbols for the SRS 13.2 wire methods.

use super::{FpEngine, FpResult, fp_call};

/// getEngineInfo with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_engine_info(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"getEngineInfo".as_ptr(), data, len) }
}

/// registerCardDatabase with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_register_card_database(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe {
        fp_call(
            engine,
            encoding,
            c"registerCardDatabase".as_ptr(),
            data,
            len,
        )
    }
}

/// registerCardOverrides with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_register_card_overrides(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe {
        fp_call(
            engine,
            encoding,
            c"registerCardOverrides".as_ptr(),
            data,
            len,
        )
    }
}

/// getCardSupportReport with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_card_support_report(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe {
        fp_call(
            engine,
            encoding,
            c"getCardSupportReport".as_ptr(),
            data,
            len,
        )
    }
}

/// validateDeck with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_validate_deck(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"validateDeck".as_ptr(), data, len) }
}

/// createMatch with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_create_match(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"createMatch".as_ptr(), data, len) }
}

/// forkMatch with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_fork_match(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"forkMatch".as_ptr(), data, len) }
}

/// serializeState with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_serialize_state(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"serializeState".as_ptr(), data, len) }
}

/// deserializeState with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_deserialize_state(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"deserializeState".as_ptr(), data, len) }
}

/// exportReplayLog with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_export_replay_log(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"exportReplayLog".as_ptr(), data, len) }
}

/// loadReplayLog with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_load_replay_log(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"loadReplayLog".as_ptr(), data, len) }
}

/// getOmniscientState with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_omniscient_state(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"getOmniscientState".as_ptr(), data, len) }
}

/// getPlayerView with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_player_view(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"getPlayerView".as_ptr(), data, len) }
}

/// getDomainEvents with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_domain_events(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"getDomainEvents".as_ptr(), data, len) }
}

/// getPendingChoice with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_get_pending_choice(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"getPendingChoice".as_ptr(), data, len) }
}

/// inspectObject with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_inspect_object(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"inspectObject".as_ptr(), data, len) }
}

/// explainLegality with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_explain_legality(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"explainLegality".as_ptr(), data, len) }
}

/// previewAutoTap with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_preview_auto_tap(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"previewAutoTap".as_ptr(), data, len) }
}

/// submitAction with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_submit_action(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"submitAction".as_ptr(), data, len) }
}

/// concede with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_concede(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"concede".as_ptr(), data, len) }
}

/// submitTimeout with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_submit_timeout(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"submitTimeout".as_ptr(), data, len) }
}

/// setPlayerYields with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_set_player_yields(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"setPlayerYields".as_ptr(), data, len) }
}

/// proposeShortcut with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_propose_shortcut(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe { fp_call(engine, encoding, c"proposeShortcut".as_ptr(), data, len) }
}

/// executeSandboxCommand with the positional array and result contract of fp_call.
///
/// # Safety
/// Same engine and input requirements as fp_call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_execute_sandbox_command(
    engine: *mut FpEngine,
    encoding: u32,
    data: *const u8,
    len: usize,
) -> FpResult {
    // SAFETY: The static method name is terminated. The caller supplies the other inputs.
    unsafe {
        fp_call(
            engine,
            encoding,
            c"executeSandboxCommand".as_ptr(),
            data,
            len,
        )
    }
}
