// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The remembered choices of one object, for the `memory` member of a view (REQ-NET-002,
//! REQ-CORE-007).
//!
//! [`Memory`] offers no iterator over its choice keys, so the choices are read from its
//! canonical encoding (REQ-NFR-006, a stable, documented format): the ordinary choices map,
//! then the persistent choices map, each a length and ascending `(key, ChoiceValue)` pairs.
//! Only these two maps are read: the spell history and the Linked Store (whose durable
//! references may name hidden objects) are never exposed. A malformed encoding (never expected)
//! gives no choices: withholding is the safe failure (R12).

use std::collections::BTreeMap;

use fineprint_base::encode::CanonicalEncode;

use super::ids::player_wire;
use super::schema::MemoryChoiceView;
use crate::memory::Memory;
use fineprint_base::ids::PlayerId;

/// The escape value of a 4-byte length prefix (an 8-byte length follows).
const LEN_ESCAPE: u32 = u32::MAX;

/// A bounded reader over canonical bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    }

    fn u64(&mut self) -> Option<u64> {
        let b: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(b))
    }

    fn len(&mut self) -> Option<usize> {
        let short = self.u32()?;
        if short == LEN_ESCAPE {
            usize::try_from(self.u64()?).ok()
        } else {
            usize::try_from(short).ok()
        }
    }

    fn string(&mut self) -> Option<String> {
        let n = self.len()?;
        let bytes = self.take(n)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    /// One `ChoiceValue` (tags as in its `CanonicalEncode`).
    fn choice(&mut self) -> Option<MemoryChoiceView> {
        let (kind, value) = match self.u8()? {
            0 => ("COLOR", self.string()?),
            1 => ("CREATURE_TYPE", self.string()?),
            2 => ("CARD_NAME", self.string()?),
            3 => ("PLAYER", player_wire(PlayerId::new(self.u64()?))),
            4 => (
                "NUMBER",
                i64::from_le_bytes(self.u64()?.to_le_bytes()).to_string(),
            ),
            5 => ("MODE", self.u32()?.to_string()),
            6 => ("ANCHOR", self.string()?),
            _ => return None,
        };
        Some(MemoryChoiceView {
            kind: kind.to_owned(),
            value,
        })
    }

    /// One `BTreeMap<String, ChoiceValue>`.
    fn choices(&mut self) -> Option<BTreeMap<String, MemoryChoiceView>> {
        let n = self.len()?;
        let mut out = BTreeMap::new();
        for _ in 0..n {
            let key = self.string()?;
            let value = self.choice()?;
            out.insert(key, value);
        }
        Some(out)
    }
}

/// Every choice of `memory` by key, a persistent choice winning over an ordinary one under the
/// same key (as `Memory::choice` reads them). Empty on a malformed encoding.
pub(super) fn choices_of(memory: &Memory) -> BTreeMap<String, MemoryChoiceView> {
    let mut bytes = Vec::new();
    memory.encode_canonical(&mut bytes);
    let mut r = Reader {
        bytes: &bytes,
        at: 0,
    };
    let Some(mut ordinary) = r.choices() else {
        return BTreeMap::new();
    };
    let Some(persistent) = r.choices() else {
        return BTreeMap::new();
    };
    ordinary.extend(persistent);
    ordinary
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REQ-NET-002: a truncated or unknown-tag encoding yields nothing (never a panic).
    #[test]
    fn req_net_002_reader_refuses_malformed_bytes() {
        let mut r = Reader {
            bytes: &[1, 0, 0, 0],
            at: 0,
        };
        assert!(r.choices().is_none());
        let mut bad_tag = Vec::new();
        bad_tag.extend_from_slice(&1u32.to_le_bytes());
        "k".encode_canonical(&mut bad_tag);
        bad_tag.push(9);
        let mut r = Reader {
            bytes: &bad_tag,
            at: 0,
        };
        assert!(r.choices().is_none());
        let mut escaped = Vec::new();
        escaped.extend_from_slice(&u32::MAX.to_le_bytes());
        escaped.extend_from_slice(&u64::MAX.to_le_bytes());
        let mut r = Reader {
            bytes: &escaped,
            at: 0,
        };
        assert!(r.string().is_none());
        let mut bad_utf8 = Vec::new();
        bad_utf8.extend_from_slice(&1u32.to_le_bytes());
        bad_utf8.push(0xff);
        let mut r = Reader {
            bytes: &bad_utf8,
            at: 0,
        };
        assert!(r.string().is_none());
    }
}
