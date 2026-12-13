// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Stream Scryfall records without materializing the decompressed file (REQ-ING-001).

use std::io::{BufRead, BufReader, Read};

use flate2::read::MultiGzDecoder;
use serde_json::Value;

use super::MAX_INPUT_BYTES;
use super::json_array::{ArrayElements, ArrayError};

/// Includes the terminator. Avoid allocating a file-sized line on a missing newline.
const MAX_LINE_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn is_gzip(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}

/// A legacy array element that fails JSON parsing is an individual rejection (None).
/// In gzip JSONL every line must be one complete object. A stream error, even at the
/// final checksum, invalidates the whole import, so callers discard partial results.
pub(crate) fn visit(
    bytes: &[u8],
    mut record: impl FnMut(usize, Option<Value>),
) -> Result<(), ArrayError> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(ArrayError::Malformed);
    }
    if is_gzip(bytes) {
        return json_lines(bytes, MAX_INPUT_BYTES, MAX_LINE_BYTES, |i, value| {
            record(i, Some(value))
        });
    }
    for (index, slice) in ArrayElements::new(bytes).enumerate() {
        record(index, serde_json::from_slice(slice?).ok());
    }
    Ok(())
}

pub(super) fn json_lines(
    bytes: &[u8],
    cap: u64,
    line_cap: u64,
    mut record: impl FnMut(usize, Value),
) -> Result<(), ArrayError> {
    // Read one byte past each limit to distinguish overflow from an exact fit.
    // MultiGzDecoder validates every member and rejects trailing garbage.
    let mut input = BufReader::new(MultiGzDecoder::new(bytes).take(cap.saturating_add(1)));
    let mut remaining = cap;
    let mut line = Vec::new();
    let mut index = 0;
    loop {
        line.clear();
        let n = (&mut input)
            .take(line_cap.saturating_add(1))
            .read_until(b'\n', &mut line)
            .map_err(|_| ArrayError::Malformed)?;
        if n == 0 {
            return if index == 0 {
                Err(ArrayError::Malformed)
            } else {
                Ok(())
            };
        }
        let n = n as u64;
        if n > line_cap || n > remaining {
            return Err(ArrayError::Malformed);
        }
        remaining -= n;
        let value: Value = serde_json::from_slice(&line).map_err(|_| ArrayError::Malformed)?;
        if !value.is_object() {
            return Err(ArrayError::Malformed);
        }
        record(index, value);
        index += 1;
    }
}
