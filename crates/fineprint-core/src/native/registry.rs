// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The native-effect registry: registration under `id@version`, the conservative call check
//! and invocation (REQ-DSL-015, SRS §14.8).

use std::collections::BTreeMap;
use std::fmt;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_dsl::effect::NativeEffectAST;

use super::builtin::builtins;
use super::key::clip;
use super::{NativeCall, NativeDeclaration, NativeError, NativeFn, NativeHost, NativeKey};
use super::{NativeOutput, NativeRecord};
use crate::choice::{ChoiceContext, DefinitionError, Interrupt, definition_errors};

/// A registered native effect: its key, its declaration and its function (REQ-DSL-015).
#[derive(Clone)]
pub struct NativeSpec {
    /// The key.
    key: NativeKey,
    /// The layers and RuleSet kinds it may affect.
    declaration: NativeDeclaration,
    /// The function.
    func: NativeFn,
}

impl NativeSpec {
    /// A spec (the key is checked by [`NativeRegistry::register`]).
    #[must_use]
    pub fn new(key: NativeKey, declaration: NativeDeclaration, func: NativeFn) -> NativeSpec {
        NativeSpec {
            key,
            declaration,
            func,
        }
    }

    /// The key.
    #[must_use]
    pub fn key(&self) -> &NativeKey {
        &self.key
    }

    /// The declared layers and RuleSet kinds.
    #[must_use]
    pub fn declaration(&self) -> &NativeDeclaration {
        &self.declaration
    }

    /// The function.
    #[must_use]
    pub fn func(&self) -> NativeFn {
        self.func
    }
}

impl fmt::Debug for NativeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The function pointer's address is not deterministic; it is left out (R3).
        f.debug_struct("NativeSpec")
            .field("key", &self.key)
            .field("declaration", &self.declaration)
            .finish_non_exhaustive()
    }
}

/// What [`NativeRegistry::invoke`] did: the record to store in state and replay, and the
/// native's output (REQ-DSL-015, REQ-API-005).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeReport {
    /// The serializable record of the call (`id@version` and params).
    pub record: NativeRecord,
    /// The native's output.
    pub output: NativeOutput,
}

/// The registry of native effects, keyed by `id@version` (REQ-DSL-015). Ordered map inside:
/// every iteration is ascending by key (R3).
#[derive(Clone, Debug, Default)]
pub struct NativeRegistry {
    /// The specs by key.
    specs: BTreeMap<NativeKey, NativeSpec>,
}

impl NativeRegistry {
    /// Check the recorded dispatch vocabulary without making payment-only
    /// operations available as ordinary stack instructions.
    pub(crate) fn validate_records(records: &[NativeRecord]) -> Result<(), NativeError> {
        if records.is_empty() {
            return Ok(());
        }
        let registry = Self::builtin();
        for record in records {
            let key = &record.key;
            let payment = key.version() == 1
                && matches!(key.id(), "native.mana.add" | "native.mana.reveal_top");
            if !payment && !registry.contains(key) {
                return Err(NativeError::Unknown(key.clone()));
            }
        }
        Ok(())
    }

    /// An empty registry.
    #[must_use]
    pub fn new() -> NativeRegistry {
        NativeRegistry::default()
    }

    /// The engine's built-in natives (see the `builtin` list): `native.turn.restart_game@1` and
    /// `native.turn.control_player@1`.
    #[must_use]
    pub fn builtin() -> NativeRegistry {
        let mut registry = NativeRegistry::new();
        for spec in builtins() {
            let added = registry.register(spec);
            debug_assert!(added.is_ok(), "builtin natives are valid and distinct");
        }
        registry
    }

    /// Registers `spec`. Other versions of the same id are distinct entries and coexist.
    ///
    /// # Errors
    /// [`NativeError::BadKey`] if the key is not a valid `id@version`;
    /// [`NativeError::Duplicate`] if the key is already registered (the registry is unchanged).
    pub fn register(&mut self, spec: NativeSpec) -> Result<(), NativeError> {
        if !spec.key.is_valid() {
            return Err(NativeError::BadKey(clip(&spec.key.to_string())));
        }
        if self.specs.contains_key(&spec.key) {
            return Err(NativeError::Duplicate(spec.key));
        }
        self.specs.insert(spec.key.clone(), spec);
        Ok(())
    }

    /// The spec registered under `key`.
    #[must_use]
    pub fn get(&self, key: &NativeKey) -> Option<&NativeSpec> {
        self.specs.get(key)
    }

    /// Whether `key` is registered.
    #[must_use]
    pub fn contains(&self, key: &NativeKey) -> bool {
        self.specs.contains_key(key)
    }

    /// Every registered key, ascending.
    pub fn keys(&self) -> impl Iterator<Item = &NativeKey> {
        self.specs.keys()
    }

    /// The number of registered natives.
    #[must_use]
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    /// Whether nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// Checks a `NATIVE_EFFECT` node against the registry (REQ-DSL-015): the exact `id@version`
    /// must be registered, and the node's `layers` and `ruleKinds` may narrow the registered
    /// declaration but never widen it.
    ///
    /// # Errors
    /// [`NativeError::Unknown`] if `id@version` is not registered (a registered id at another
    /// version included); [`NativeError::UndeclaredAffect`] for the first claimed layer (then
    /// RuleSet kind) the registration does not declare.
    pub fn check_instruction(&self, ast: &NativeEffectAST) -> Result<&NativeSpec, NativeError> {
        let key = NativeKey::from_ast(ast);
        let Some(spec) = self.specs.get(&key) else {
            return Err(NativeError::Unknown(key));
        };
        let declared = spec.declaration();
        if let Some(layer) = ast
            .layers
            .iter()
            .flatten()
            .find(|l| !declared.touches_layer(**l))
        {
            return Err(NativeError::UndeclaredAffect {
                key,
                what: format!("layer {layer}"),
            });
        }
        if let Some(kind) = ast
            .rule_kinds
            .iter()
            .flatten()
            .find(|k| !declared.touches_rule_kind(**k))
        {
            return Err(NativeError::UndeclaredAffect {
                key,
                what: format!("RuleSet kind {kind}"),
            });
        }
        Ok(spec)
    }

    /// The declaration the dependency solver uses for a node (REQ-DSL-015, SRS §6.2): the
    /// REGISTERED declaration in full. A node's narrower claim is ignored (conservative: a card
    /// definition is untrusted, R12, and the registered Rust is authoritative). A consumer asks
    /// [`NativeDeclaration::may_interact`].
    ///
    /// # Errors
    /// As [`NativeRegistry::check_instruction`].
    pub fn effective_declaration(
        &self,
        ast: &NativeEffectAST,
    ) -> Result<NativeDeclaration, NativeError> {
        self.check_instruction(ast)
            .map(|spec| spec.declaration().clone())
    }

    /// Runs the native a `NATIVE_EFFECT` node calls (REQ-DSL-015, REQ-EVENT-001): checks the node
    /// ([`NativeRegistry::check_instruction`]), then calls the function with `controller` and
    /// `source`. Nothing is recorded in the host: the caller stores [`NativeReport::record`].
    ///
    /// # Errors
    /// A [`NativeError`] as [`Interrupt::Error`] with
    /// [`ChoiceError::Procedure`](crate::choice::ChoiceError::Procedure) carrying its text, or
    /// [`ChoiceError::Definition`](crate::choice::ChoiceError::Definition) for a live match (an unknown key reads `unknown native effect id@version`); the native's own
    /// interrupts, [`Interrupt::Pending`] included, unchanged.
    pub fn invoke(
        &self,
        host: &mut dyn NativeHost,
        call: &NativeEffectAST,
        controller: PlayerId,
        source: Option<ObjectId>,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<NativeReport, Interrupt> {
        let typed = host.reports_definition_errors();
        let checked = self
            .check_instruction(call)
            .map_err(|e| DefinitionError::new(e.to_string()).into());
        let spec = definition_errors(typed, None, checked)?;
        let native_call = NativeCall {
            key: spec.key(),
            params: &call.params,
            controller,
            source,
        };
        let output = (spec.func())(host, &native_call, choices);
        let output = definition_errors(typed, None, output)?;
        Ok(NativeReport {
            record: NativeRecord::from_ast(call),
            output,
        })
    }
}
