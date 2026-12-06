// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The stable registry key `id@version` of a native effect and the error type of the native
//! module (REQ-DSL-015, SRS §14.8).

use std::fmt;

use fineprint_dsl::effect::NativeEffectAST;
use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};

/// The longest valid id, in bytes.
const MAX_ID_BYTES: usize = 128;

/// The most characters of offending text kept in [`NativeError::BadKey`].
const MAX_BAD_KEY_CHARS: usize = 80;

/// The required first segment of every native id.
const ID_PREFIX: &str = "native";

/// The stable registry key of a native effect: `id@version` (REQ-DSL-015). Ordered by
/// `(id, version)`, so every registry iteration is deterministic (R3).
///
/// A valid key has an id matching `^native(\.[a-z][a-z0-9_]*)+$` of at most 128 bytes and a
/// version in `1..=4294967295`; [`NativeKey::new`] does not check, [`NativeKey::parse`] and
/// [`NativeRegistry::register`](super::NativeRegistry::register) do.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NativeKey {
    /// The id (field order gives the `(id, version)` ordering).
    id: String,
    /// The version.
    version: u32,
}

impl NativeKey {
    /// A key, unchecked (see [`NativeKey::is_valid`]).
    #[must_use]
    pub fn new(id: impl Into<String>, version: u32) -> NativeKey {
        NativeKey {
            id: id.into(),
            version,
        }
    }

    /// The id, for example `native.turn.restart_game`.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The version.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The key a `NATIVE_EFFECT` node calls (unchecked).
    #[must_use]
    pub fn from_ast(ast: &NativeEffectAST) -> NativeKey {
        NativeKey::new(ast.id.clone(), ast.version)
    }

    /// Whether the id matches the grammar `^native(\.[a-z][a-z0-9_]*)+$` (at most 128 bytes)
    /// and the version is at least 1.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.version >= 1 && valid_id(&self.id)
    }

    /// Parses untrusted text `id@version` (R12: never panics). The text splits at the LAST `@`;
    /// the version is canonical decimal digits (no sign, no leading zero, no whitespace) in
    /// `1..=4294967295`.
    ///
    /// # Errors
    /// [`NativeError::BadKey`] with the offending text (clipped to 80 characters).
    pub fn parse(text: &str) -> Result<NativeKey, NativeError> {
        let bad = || NativeError::BadKey(clip(text));
        let (id, version) = text.rsplit_once('@').ok_or_else(bad)?;
        let version = parse_version(version).ok_or_else(bad)?;
        if !valid_id(id) {
            return Err(bad());
        }
        Ok(NativeKey::new(id, version))
    }
}

/// Canonical decimal digits in `1..=u32::MAX`, or `None`.
fn parse_version(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let first = *bytes.first()?;
    if first == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    // All ASCII digits with no sign: `parse` only fails on overflow.
    text.parse::<u32>().ok()
}

/// Whether `id` matches `^native(\.[a-z][a-z0-9_]*)+$` and is at most 128 bytes.
fn valid_id(id: &str) -> bool {
    if id.len() > MAX_ID_BYTES {
        return false;
    }
    let Some(rest) = id.strip_prefix(ID_PREFIX) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('.') else {
        return false;
    };
    rest.split('.').all(|segment| {
        let mut bytes = segment.bytes();
        bytes.next().is_some_and(|b| b.is_ascii_lowercase())
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// `text` clipped to at most 80 characters (never splits a character).
pub(super) fn clip(text: &str) -> String {
    text.chars().take(MAX_BAD_KEY_CHARS).collect()
}

impl fmt::Display for NativeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.id, self.version)
    }
}

impl Serialize for NativeKey {
    /// The string `"id@version"`.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for NativeKey {
    /// A string checked by [`NativeKey::parse`].
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<NativeKey, D::Error> {
        let text = String::deserialize(d)?;
        NativeKey::parse(&text).map_err(de::Error::custom)
    }
}

/// A failure of the native-effect registry (REQ-DSL-015).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeError {
    /// A key that is not a valid `id@version`: the offending text, at most 80 characters.
    BadKey(String),
    /// The key is already registered.
    Duplicate(NativeKey),
    /// No native effect is registered under the key.
    Unknown(NativeKey),
    /// A call claims a layer or RuleSet kind the registered declaration lacks.
    UndeclaredAffect {
        /// The called key.
        key: NativeKey,
        /// What was claimed, for example `layer 6`.
        what: String,
    },
    /// The parameters do not fit the native.
    BadParams {
        /// The called key.
        key: NativeKey,
        /// Why.
        message: String,
    },
    /// A `NATIVE_EFFECT` node or a definition that cannot be decoded.
    Malformed(String),
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NativeError::BadKey(text) => write!(f, "invalid native effect key {text:?}"),
            NativeError::Duplicate(k) => write!(f, "native effect {k} is already registered"),
            NativeError::Unknown(k) => write!(f, "unknown native effect {k}"),
            NativeError::UndeclaredAffect { key, what } => write!(
                f,
                "native effect {key} claims {what}, which its registration does not declare"
            ),
            NativeError::BadParams { key, message } => {
                write!(f, "bad params for native effect {key}: {message}")
            }
            NativeError::Malformed(message) => write!(f, "malformed native effect: {message}"),
        }
    }
}

impl std::error::Error for NativeError {}
