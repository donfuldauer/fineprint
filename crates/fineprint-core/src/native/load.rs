// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Definition-load check: every `NATIVE_EFFECT` node of a card definition must call a
//! registered `id@version` within its declaration (REQ-DSL-015: "Unknown `id@version` is
//! rejected at definition load").

use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::effect::NativeEffectAST;
use serde::Deserialize as _;
use serde_json::Value;

use super::{NativeError, NativeKey, NativeRegistry, NativeUsage};

/// The `op` of a native-effect node.
const NATIVE_OP: &str = "NATIVE_EFFECT";

/// The opaque member of a native-effect node (REQ-DSL-015).
const PARAMS: &str = "params";

impl NativeRegistry {
    /// Checks every `NATIVE_EFFECT` node of `def` (REQ-DSL-015) and counts the valid ones.
    ///
    /// The definition is serialized to JSON and walked with an explicit stack (no recursion:
    /// the input is untrusted, R12). Every object whose `"op"` is `"NATIVE_EFFECT"` is decoded as
    /// a [`NativeEffectAST`] and checked by [`NativeRegistry::check_instruction`]; the `params`
    /// of such a node are opaque (REQ-DSL-015) and are not walked, so a look-alike inside them
    /// is data. Every other member of every object, including the params of other nodes, is
    /// walked. The walk never stops at the first error.
    ///
    /// # Errors
    /// Every error found, non-empty, sorted by `Display` text (then `Debug` text) and
    /// de-duplicated: [`NativeError::Unknown`], [`NativeError::UndeclaredAffect`], or
    /// [`NativeError::Malformed`] for a node that does not decode or a definition that does not
    /// serialize.
    pub fn check_definition(
        &self,
        def: &CardDefinitionDSL,
    ) -> Result<NativeUsage, Vec<NativeError>> {
        let value = serde_json::to_value(def)
            .map_err(|e| vec![NativeError::Malformed(format!("definition: {e}"))])?;
        self.check_value(&value)
    }

    /// [`NativeRegistry::check_definition`] over an already serialized JSON tree.
    pub(super) fn check_value(&self, root: &Value) -> Result<NativeUsage, Vec<NativeError>> {
        let mut usage = NativeUsage::new();
        let mut errors: Vec<NativeError> = Vec::new();
        let mut stack: Vec<&Value> = vec![root];
        while let Some(v) = stack.pop() {
            match v {
                Value::Array(items) => stack.extend(items.iter().rev()),
                Value::Object(map) => {
                    let native = map.get("op").and_then(Value::as_str) == Some(NATIVE_OP);
                    if native {
                        match self.check_node(v) {
                            Ok(key) => usage.add(key),
                            Err(e) => errors.push(e),
                        }
                    }
                    stack.extend(
                        map.iter()
                            .rev()
                            .filter(|(k, _)| !(native && k.as_str() == PARAMS))
                            .map(|(_, child)| child),
                    );
                }
                Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
            }
        }
        if errors.is_empty() {
            return Ok(usage);
        }
        errors.sort_by_cached_key(|e| (e.to_string(), format!("{e:?}")));
        errors.dedup();
        Err(errors)
    }

    /// Decodes and checks one native node.
    fn check_node(&self, node: &Value) -> Result<NativeKey, NativeError> {
        let ast = NativeEffectAST::deserialize(node)
            .map_err(|e| NativeError::Malformed(e.to_string()))?;
        self.check_instruction(&ast).map(|spec| spec.key().clone())
    }
}
