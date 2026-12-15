// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The serializable record of a native call, carried by state and replay (REQ-DSL-015,
//! REQ-API-005).

use std::collections::BTreeMap;

use fineprint_dsl::effect::NativeEffectAST;
use serde::de::{self, Deserializer};
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::NativeKey;

/// A native call as state and replay store it (REQ-DSL-015: "Its id@version is serialized into
/// the state and the replay"). Wire form: `{"id": STR, "version": int, "params": {…}}`; the
/// params are a `BTreeMap`, so the JSON text is deterministic (R3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeRecord {
    /// The called key.
    pub key: NativeKey,
    /// The call's params (opaque data).
    pub params: BTreeMap<String, Value>,
}

impl NativeRecord {
    /// A record.
    #[must_use]
    pub fn new(key: NativeKey, params: BTreeMap<String, Value>) -> NativeRecord {
        NativeRecord { key, params }
    }

    /// The record of the call a `NATIVE_EFFECT` node makes.
    #[must_use]
    pub fn from_ast(ast: &NativeEffectAST) -> NativeRecord {
        NativeRecord::new(NativeKey::from_ast(ast), ast.params.clone())
    }
}

impl Serialize for NativeRecord {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("NativeRecord", 3)?;
        st.serialize_field("id", self.key.id())?;
        st.serialize_field("version", &self.key.version())?;
        st.serialize_field("params", &self.params)?;
        st.end()
    }
}

/// The wire form, checked strictly.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    /// The id.
    id: String,
    /// The version.
    version: u32,
    /// The params.
    params: BTreeMap<String, Value>,
}

impl<'de> Deserialize<'de> for NativeRecord {
    /// Rejects an unknown or missing member and an invalid key (R12).
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<NativeRecord, D::Error> {
        let wire = Wire::deserialize(d)?;
        let key = NativeKey::new(wire.id, wire.version);
        if !key.is_valid() {
            return Err(de::Error::custom(super::NativeError::BadKey(
                super::key::clip(&key.to_string()),
            )));
        }
        Ok(NativeRecord::new(key, wire.params))
    }
}
