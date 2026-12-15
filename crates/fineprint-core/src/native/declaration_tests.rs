// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeDeclaration` (REQ-DSL-015; SRS §6.2, CR 613.8: conservative dependency).

use fineprint_dsl::ability::{Layer, RuleKind};

use super::NativeDeclaration;

fn decl(layers: &[Layer], kinds: &[RuleKind]) -> NativeDeclaration {
    NativeDeclaration::new(layers.iter().copied(), kinds.iter().copied())
}

#[test]
fn req_dsl_015_declaration_collapses_duplicates() {
    // REQ-DSL-015: duplicates collapse; getters and `touches_*` read the sets.
    let d = decl(
        &[Layer::L6, Layer::L1a, Layer::L6],
        &[RuleKind::Skip, RuleKind::Skip],
    );
    assert_eq!(
        d.layers().iter().copied().collect::<Vec<_>>(),
        vec![Layer::L1a, Layer::L6]
    );
    assert_eq!(d.rule_kinds().len(), 1);
    assert!(d.touches_layer(Layer::L6));
    assert!(!d.touches_layer(Layer::L7a));
    assert!(d.touches_rule_kind(RuleKind::Skip));
    assert!(!d.touches_rule_kind(RuleKind::Evasion));
    assert!(!d.is_empty());
    assert!(NativeDeclaration::default().is_empty());
    assert!(decl(&[], &[RuleKind::Skip]).touches_rule_kind(RuleKind::Skip));
}

#[test]
fn req_dsl_015_may_interact_shared_layer_or_kind_only() {
    // REQ-DSL-015, CR 613.8 / SRS §6.2 (a): same layer and sublayer (exact), or a shared kind.
    let a = decl(&[Layer::L7a], &[]);
    let b = decl(&[Layer::L7a, Layer::L2], &[]);
    let c = decl(&[Layer::L7b], &[]);
    let k1 = decl(&[], &[RuleKind::CostIncrease]);
    let k2 = decl(&[Layer::L3], &[RuleKind::CostIncrease, RuleKind::Skip]);
    let k3 = decl(&[], &[RuleKind::CostReduction]);
    assert!(a.may_interact(&b), "shared layer");
    assert!(!a.may_interact(&c), "7a and 7b are different sublayers");
    assert!(k1.may_interact(&k2), "shared kind");
    assert!(!k1.may_interact(&k3), "disjoint kinds");
    assert!(!a.may_interact(&k1), "disjoint");
}

#[test]
fn req_dsl_015_may_interact_symmetric_reflexive_empty_inert() {
    // REQ-DSL-015: symmetric over every pair; reflexive when non-empty; empty interacts with
    // nothing (itself included).
    let all = [
        NativeDeclaration::default(),
        decl(&[Layer::L1a], &[]),
        decl(&[Layer::L1b], &[]),
        decl(Layer::ALL, &[]),
        decl(&[], RuleKind::ALL),
        decl(&[], &[RuleKind::Skip]),
        decl(&[Layer::L5], &[RuleKind::ManaRule]),
    ];
    for x in &all {
        assert_eq!(x.may_interact(x), !x.is_empty());
        for y in &all {
            assert_eq!(x.may_interact(y), y.may_interact(x));
            if x.is_empty() {
                assert!(!x.may_interact(y));
            }
        }
    }
}
