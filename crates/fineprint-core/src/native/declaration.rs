// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The layers and RuleSet kinds a native effect declares it may affect, and the conservative
//! dependency answer derived from them (REQ-DSL-015, SRS §14.8, SRS §6.2).

use std::collections::BTreeSet;

use fineprint_dsl::ability::{Layer, RuleKind};

/// The layers and RuleSet kinds a native effect may affect (SRS §14.8: "It SHALL declare which
/// layers and RuleSet kinds it may affect, so the dependency solver can treat it
/// conservatively"). Ordered sets only (R3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeDeclaration {
    /// The layers.
    layers: BTreeSet<Layer>,
    /// The RuleSet kinds.
    rule_kinds: BTreeSet<RuleKind>,
}

impl NativeDeclaration {
    /// A declaration of `layers` and `rule_kinds` (duplicates collapse).
    #[must_use]
    pub fn new(
        layers: impl IntoIterator<Item = Layer>,
        rule_kinds: impl IntoIterator<Item = RuleKind>,
    ) -> NativeDeclaration {
        NativeDeclaration {
            layers: layers.into_iter().collect(),
            rule_kinds: rule_kinds.into_iter().collect(),
        }
    }

    /// The declared layers, ascending.
    #[must_use]
    pub fn layers(&self) -> &BTreeSet<Layer> {
        &self.layers
    }

    /// The declared RuleSet kinds, ascending.
    #[must_use]
    pub fn rule_kinds(&self) -> &BTreeSet<RuleKind> {
        &self.rule_kinds
    }

    /// Whether layer `l` is declared.
    #[must_use]
    pub fn touches_layer(&self, l: Layer) -> bool {
        self.layers.contains(&l)
    }

    /// Whether RuleSet kind `k` is declared.
    #[must_use]
    pub fn touches_rule_kind(&self, k: RuleKind) -> bool {
        self.rule_kinds.contains(&k)
    }

    /// Whether nothing is declared (the native changes no layer and no RuleSet kind).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty() && self.rule_kinds.is_empty()
    }

    /// The conservative dependency answer (SRS §6.2, CR 613.8): a native cannot be
    /// trial-applied, so two declarations may interact iff they share a layer (exact layer
    /// equality: SRS §6.2 (a) "they apply in the same layer and sublayer") or a RuleSet kind.
    /// Symmetric; reflexive for a non-empty declaration; an empty declaration interacts with
    /// nothing.
    #[must_use]
    pub fn may_interact(&self, other: &NativeDeclaration) -> bool {
        // CR 613.8, SRS §6.2 (a): only effects in the same layer and sublayer can depend on each
        // other; a shared RuleSet kind is the pass-B analogue, treated conservatively.
        !self.layers.is_disjoint(&other.layers) || !self.rule_kinds.is_disjoint(&other.rule_kinds)
    }
}
