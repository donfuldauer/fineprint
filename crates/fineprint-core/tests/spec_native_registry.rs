// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spec tests for `NativeDeclaration`, `NativeRegistry`, `NativeSpec` and the per-instruction
//! checks (REQ-DSL-015, SRS §14.8: natives are registered under a stable `id@version` and
//! declare the layers and RuleSet kinds they may affect, so the dependency solver treats them
//! conservatively; SRS §6.2 / CR 613.8 dependency). Black-box: written from the work-item brief
//! only. Synthetic ids only (R5).

mod spec_api_support;
mod spec_native_support;

use std::collections::BTreeSet;

use fineprint_core::native::{
    CONTROL_PLAYER_ID, NativeDeclaration, NativeError, NativeKey, NativeRegistry, NativeSpec,
    RESTART_GAME_ID,
};
use fineprint_dsl::ability::{Layer, RuleKind};
use spec_native_support::*;

// ---------------------------------------------------------------------------------------------
// NativeDeclaration
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-015: duplicates collapse; the accessors read the sets; equality ignores order.
#[test]
fn req_dsl_015_declaration_duplicates_collapse() {
    let d = decl(
        &[Layer::L4, Layer::L4, Layer::L5],
        &[RuleKind::CostSet, RuleKind::CostSet],
    );
    assert_eq!(d.layers().len(), 2);
    assert_eq!(d.rule_kinds().len(), 1);
    assert!(d.touches_layer(Layer::L4));
    assert!(d.touches_layer(Layer::L5));
    assert!(!d.touches_layer(Layer::L6));
    assert!(d.touches_rule_kind(RuleKind::CostSet));
    assert!(!d.touches_rule_kind(RuleKind::CostIncrease));
    assert!(!d.is_empty());
    assert_eq!(
        decl(&[Layer::L5, Layer::L4], &[]),
        decl(&[Layer::L4, Layer::L5, Layer::L4], &[])
    );
    assert_ne!(decl(&[Layer::L4], &[]), decl(&[Layer::L5], &[]));
    assert_ne!(decl(&[Layer::L4], &[]), decl(&[], &[RuleKind::CostSet]));
}

/// REQ-DSL-015: the default and the all-empty declaration are empty and equal.
#[test]
fn req_dsl_015_declaration_empty() {
    let d = NativeDeclaration::default();
    assert!(d.is_empty());
    assert!(d.layers().is_empty());
    assert!(d.rule_kinds().is_empty());
    assert_eq!(d, decl(&[], &[]));
    assert!(!d.touches_layer(Layer::L4));
    assert!(!d.touches_rule_kind(RuleKind::Skip));
    assert!(!decl(&[Layer::L1a], &[]).is_empty());
    assert!(!decl(&[], &[RuleKind::Skip]).is_empty());
}

/// REQ-DSL-015, SRS §6.2 (CR 613.8): a shared layer alone, a shared kind alone, and disjoint.
#[test]
fn req_dsl_015_declaration_may_interact_cases() {
    let layer_only = decl(&[Layer::L4], &[]);
    let kind_only = decl(&[], &[RuleKind::CostIncrease]);
    // A shared layer only.
    assert!(layer_only.may_interact(&decl(&[Layer::L4, Layer::L6], &[RuleKind::Skip])));
    // A shared kind only.
    assert!(kind_only.may_interact(&decl(&[Layer::L4], &[RuleKind::CostIncrease])));
    // Both shared.
    assert!(
        decl(&[Layer::L4], &[RuleKind::CostIncrease])
            .may_interact(&decl(&[Layer::L4], &[RuleKind::CostIncrease]))
    );
    // Disjoint: a layer against a kind, and different layers, and different kinds.
    assert!(!layer_only.may_interact(&kind_only));
    assert!(!kind_only.may_interact(&layer_only));
    assert!(!decl(&[Layer::L4], &[]).may_interact(&decl(&[Layer::L5], &[])));
    assert!(!decl(&[], &[RuleKind::Skip]).may_interact(&decl(&[], &[RuleKind::Evasion])));
    assert!(
        !decl(&[Layer::L4], &[RuleKind::Skip])
            .may_interact(&decl(&[Layer::L5], &[RuleKind::Evasion]))
    );
}

/// REQ-DSL-015, SRS §6.2: layers are compared exactly: the same family with a different
/// sublayer does not interact (failing twin: the same sublayer does).
#[test]
fn req_dsl_015_declaration_sublayers_do_not_interact() {
    assert!(!decl(&[Layer::L7a], &[]).may_interact(&decl(&[Layer::L7b], &[])));
    assert!(!decl(&[Layer::L7b], &[]).may_interact(&decl(&[Layer::L7a], &[])));
    assert!(!decl(&[Layer::L1a], &[]).may_interact(&decl(&[Layer::L1b], &[])));
    assert!(!decl(&[Layer::L7c], &[]).may_interact(&decl(&[Layer::L7d], &[])));
    assert!(decl(&[Layer::L7a], &[]).may_interact(&decl(&[Layer::L7a], &[])));
    assert!(decl(&[Layer::L7a, Layer::L7b], &[]).may_interact(&decl(&[Layer::L7b], &[])));
}

/// REQ-DSL-015: a native with an empty declaration interacts with nothing (itself, another
/// empty one, or a full one): the declaration is a promise of what it MAY affect.
#[test]
fn req_dsl_015_declaration_empty_interacts_with_nothing() {
    let e = empty_decl();
    let full = NativeDeclaration::new(Layer::ALL.iter().copied(), RuleKind::ALL.iter().copied());
    assert!(!e.may_interact(&e));
    assert!(!e.may_interact(&empty_decl()));
    assert!(!e.may_interact(&full));
    assert!(!full.may_interact(&e));
}

/// REQ-DSL-015: `may_interact` is symmetric and reflexive for non-empty declarations, over every
/// pair of single-layer and single-kind declarations and a set of mixed ones.
#[test]
fn req_dsl_015_declaration_symmetric_and_reflexive() {
    let mut all: Vec<NativeDeclaration> = vec![empty_decl()];
    for &l in Layer::ALL {
        all.push(decl(&[l], &[]));
    }
    for &k in RuleKind::ALL {
        all.push(decl(&[], &[k]));
    }
    for (i, &l) in Layer::ALL.iter().enumerate() {
        let k = RuleKind::ALL[i % RuleKind::ALL.len()];
        all.push(decl(&[l], &[k]));
        all.push(decl(&[l, Layer::ALL[(i + 3) % Layer::ALL.len()]], &[k]));
    }
    let mut interacting = 0usize;
    for a in &all {
        if !a.is_empty() {
            assert!(a.may_interact(a), "{a:?} must interact with itself");
        }
        for b in &all {
            assert_eq!(a.may_interact(b), b.may_interact(a), "{a:?} vs {b:?}");
            // The definition: a shared layer or a shared kind.
            let shared = a.layers().intersection(b.layers()).next().is_some()
                || a.rule_kinds().intersection(b.rule_kinds()).next().is_some();
            assert_eq!(a.may_interact(b), shared, "{a:?} vs {b:?}");
            if a.may_interact(b) {
                interacting += 1;
            }
        }
    }
    assert!(interacting > 0 && interacting < all.len() * all.len());
}

// ---------------------------------------------------------------------------------------------
// NativeRegistry
// ---------------------------------------------------------------------------------------------

/// REQ-DSL-015: a new registry is empty; so is the default.
#[test]
fn req_dsl_015_registry_new_is_empty() {
    for r in [NativeRegistry::new(), NativeRegistry::default()] {
        assert!(r.is_empty());
        assert_eq!(r.len(), 0);
        assert_eq!(r.keys().count(), 0);
        assert!(!r.contains(&key("native.a", 1)));
        assert!(r.get(&key("native.a", 1)).is_none());
    }
}

/// REQ-DSL-015: `register` accepts a new key; `get` and `contains` find it; the spec carries
/// its key and declaration.
#[test]
fn req_dsl_015_registry_register_get_contains() {
    let mut r = NativeRegistry::new();
    let d = decl(&[Layer::L4], &[RuleKind::CostIncrease]);
    r.register(spec_of("native.a", 1, d.clone()))
        .expect("registers");
    assert_eq!(r.len(), 1);
    assert!(!r.is_empty());
    assert!(r.contains(&key("native.a", 1)));
    assert!(!r.contains(&key("native.a", 2)));
    assert!(!r.contains(&key("native.b", 1)));
    let spec = r.get(&key("native.a", 1)).expect("found");
    assert_eq!(spec.key(), &key("native.a", 1));
    assert_eq!(spec.declaration(), &d);
    assert!(r.get(&key("native.a", 2)).is_none());
}

/// REQ-DSL-015: a repeated key is `Duplicate` and the first registration stays.
#[test]
fn req_dsl_015_registry_duplicate_is_rejected_and_first_wins() {
    let mut r = NativeRegistry::new();
    let first = decl(&[Layer::L4], &[]);
    r.register(spec_of("native.a", 1, first.clone()))
        .expect("registers");
    let again = r.register(spec_of("native.a", 1, decl(&[Layer::L5], &[])));
    assert_eq!(again, Err(NativeError::Duplicate(key("native.a", 1))));
    assert_eq!(r.len(), 1);
    assert_eq!(
        r.get(&key("native.a", 1)).expect("kept").declaration(),
        &first
    );
}

/// REQ-DSL-015: an invalid key is `BadKey` and nothing is registered.
#[test]
fn req_dsl_015_registry_bad_key_is_rejected() {
    let mut r = NativeRegistry::new();
    for bad in [
        NativeKey::new("Native.a", 1),
        NativeKey::new("native", 1),
        NativeKey::new("native.a", 0),
        NativeKey::new("native.a b", 1),
        NativeKey::new("native.a@b", 1),
        NativeKey::new("", 1),
    ] {
        match r.register(NativeSpec::new(bad.clone(), empty_decl(), n_noop)) {
            Err(NativeError::BadKey(_)) => {}
            other => panic!("expected BadKey for {bad:?}, got {other:?}"),
        }
    }
    assert!(r.is_empty());
}

/// REQ-DSL-015: other versions of one id coexist; each has its own declaration.
#[test]
fn req_dsl_015_registry_versions_coexist() {
    let mut r = NativeRegistry::new();
    r.register(spec_of("native.a", 1, decl(&[Layer::L4], &[])))
        .expect("v1");
    r.register(spec_of("native.a", 2, decl(&[Layer::L5], &[])))
        .expect("v2");
    assert_eq!(r.len(), 2);
    assert_eq!(
        r.get(&key("native.a", 1)).expect("v1").declaration(),
        &decl(&[Layer::L4], &[])
    );
    assert_eq!(
        r.get(&key("native.a", 2)).expect("v2").declaration(),
        &decl(&[Layer::L5], &[])
    );
    assert_eq!(
        r.keys().cloned().collect::<Vec<_>>(),
        vec![key("native.a", 1), key("native.a", 2)]
    );
}

fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, head.clone());
            out.push(tail);
        }
    }
    out
}

/// REQ-DSL-015, REQ-CORE-006: `keys()` is ascending whatever the registration order (all 24
/// orders of four keys), and the registries are behaviourally equal.
#[test]
fn req_dsl_015_registry_keys_ascending_for_every_order() {
    let items = [
        key("native.b", 1),
        key("native.a", 10),
        key("native.a", 2),
        key("native.c.d", 1),
    ];
    let mut want = items.to_vec();
    want.sort();
    for order in permutations(&items) {
        let mut r = NativeRegistry::new();
        for k in &order {
            r.register(NativeSpec::new(k.clone(), empty_decl(), n_noop))
                .expect("registers");
        }
        let got: Vec<NativeKey> = r.keys().cloned().collect();
        assert_eq!(got, want, "order {order:?}");
        assert_eq!(r.len(), 4);
    }
}

/// REQ-DSL-015: the builtin registry holds the frozen v1 keys.
#[test]
fn req_dsl_015_registry_builtin_holds_frozen_ids() {
    let r = NativeRegistry::builtin();
    assert_eq!(
        r.keys().cloned().collect::<Vec<_>>(),
        vec![
            key("native.ability.gain", 1),
            key("native.ability.resolves_anyway", 1),
            key("native.ability.share", 1),
            key("native.ability.uncopyable", 1),
            key("native.action.abandon", 1),
            key("native.action.assemble", 1),
            key("native.action.assemble_a_device", 1),
            key("native.action.augment", 1),
            key("native.action.behold", 1),
            key("native.action.claim_prize", 1),
            key("native.action.clash", 1),
            key("native.action.discard_or_sacrifice", 1),
            key("native.action.door", 1),
            key("native.action.foretell", 1),
            key("native.action.heal", 1),
            key("native.action.learn", 1),
            key("native.action.meld", 1),
            key("native.action.open_a_venue", 1),
            key("native.action.phase", 1),
            key("native.action.plot", 1),
            key("native.action.roll_to_visit_your_venues", 1),
            key("native.action.sacrifice_each", 1),
            key("native.action.sacrifice_unless_paid", 1),
            key("native.action.set_in_motion", 1),
            key("native.action.time_travel", 1),
            key("native.action.travel", 1),
            key("native.attach.return_auras", 1),
            key("native.card.change_owner", 1),
            key("native.choice.bid", 1),
            key("native.choice.cast_spell", 1),
            key("native.choice.divided", 1),
            key("native.choice.each", 1),
            key("native.choice.guess", 1),
            key("native.choice.note_type", 1),
            key("native.choice.numbers", 1),
            key("native.choice.offer", 1),
            key("native.choice.reveal", 1),
            key("native.choice.store", 1),
            key("native.choice.word", 1),
            key("native.combat.become_attacking", 1),
            key("native.combat.block_piles", 1),
            key("native.combat.destroy_blocked", 1),
            key("native.combat.exchange_blocks", 1),
            key("native.combat.reselect_attack", 1),
            key("native.control.pass", 1),
            key("native.control.play_card", 1),
            key("native.control.spell", 1),
            key("native.copy.abilities", 1),
            key("native.copy.cast_copy_of_card", 1),
            key("native.copy.each_other_opponent", 1),
            key("native.counters.each_kind", 1),
            key("native.counters.ignore_to_adapt", 1),
            key("native.counters.move", 1),
            key("native.counters.remove_all", 1),
            key("native.damage.last_source", 1),
            key("native.damage.remove_all", 1),
            key("native.digital", 1),
            key("native.game.result", 1),
            key("native.game.reverse_turn_order", 1),
            key("native.library.name_top", 1),
            key("native.library.search_split", 1),
            key("native.life.redistribute", 1),
            key("native.link.give", 1),
            key("native.mana.add", 1),
            key("native.mana.add_cost_of", 1),
            key("native.mana.lose", 1),
            key("native.mana.note_spent", 1),
            key("native.mana.unless_paid", 1),
            key("native.note.creature_type", 1),
            key("native.outside.cast", 1),
            key("native.outside.permit", 1),
            key("native.outside.take", 1),
            key("native.permanent.become_copy", 1),
            key("native.permanent.flip", 1),
            key("native.permanent.reveal_face_down", 1),
            key("native.permanent.unattach", 1),
            key("native.play.open_zone", 1),
            key("native.player.keep", 1),
            key("native.spell.cast_face_down", 1),
            key("native.spell.counter_if_destroys", 1),
            key("native.spell.delay", 1),
            key("native.spell.double_x", 1),
            key("native.spell.exchange_control", 1),
            key("native.spell.gain_control", 1),
            key("native.spell.give_ability", 1),
            key("native.spell.put_back", 1),
            key("native.spell.random_targets", 1),
            key("native.spell.set_x", 1),
            key("native.spell.to_library_instead", 1),
            key("native.stack.choose_new_targets", 1),
            key("native.subgame.start", 1),
            key("native.text.change", 1),
            key("native.text.exchange", 1),
            key("native.trigger.unless_paid", 1),
            key("native.turn.control_player", 1),
            key("native.turn.end_combat", 1),
            key("native.turn.end_turn", 1),
            key("native.turn.extra_phase", 1),
            key("native.turn.extra_step", 1),
            key("native.turn.extra_turn", 1),
            key("native.turn.restart_game", 1),
            key("native.turn.skip", 1),
            key("native.zone.chosen_pile", 1),
            key("native.zone.exile_noted", 1),
            key("native.zone.random_pile", 1),
            key("native.zone.reorder_graveyard", 1),
            key("native.zone.return_in_untap_step", 1),
            key("native.zone.return_noted", 1),
            key("native.zone.sacrifice_and_return", 1),
            key("native.zone.split_piles", 1),
        ]
    );
    for id in [RESTART_GAME_ID, CONTROL_PLAYER_ID] {
        let k = key(id, 1);
        assert!(r.contains(&k));
        let spec = r.get(&k).expect("registered");
        assert_eq!(spec.key(), &k);
        assert!(spec.declaration().is_empty(), "{id} declares nothing");
        // No other version is registered.
        assert!(!r.contains(&key(id, 2)));
    }
    // The builtin keys are valid keys.
    for k in r.keys() {
        assert_eq!(NativeKey::parse(&k.to_string()).expect("valid"), *k);
    }
    // Builtin registries are equal and independent copies.
    let mut copy = NativeRegistry::builtin();
    copy.register(spec_of("native.extra", 1, empty_decl()))
        .expect("registers");
    assert_eq!(NativeRegistry::builtin().len(), r.len());
    assert_eq!(copy.len(), r.len() + 1);
}

// ---------------------------------------------------------------------------------------------
// check_instruction and effective_declaration
// ---------------------------------------------------------------------------------------------

fn checked() -> NativeRegistry {
    registry_of(&[
        ("native.t.alpha", 1, empty_decl()),
        ("native.t.beta", 1, empty_decl()),
        (
            "native.t.gamma",
            1,
            decl(
                &[Layer::L4, Layer::L5],
                &[RuleKind::CostIncrease, RuleKind::CostSet],
            ),
        ),
    ])
}

/// REQ-DSL-015, acceptance "Unknown `id@version` is rejected at definition load": an unknown id
/// is `Unknown` with that exact key.
#[test]
fn req_dsl_015_check_instruction_unknown_id() {
    let r = checked();
    match r.check_instruction(&ast("native.t.unknown", 1)) {
        Err(NativeError::Unknown(k)) => assert_eq!(k, key("native.t.unknown", 1)),
        other => panic!("expected Unknown, got {other:?}"),
    }
    assert_eq!(
        r.effective_declaration(&ast("native.t.unknown", 1)),
        Err(NativeError::Unknown(key("native.t.unknown", 1)))
    );
}

/// REQ-DSL-015: a registered id at another version is `Unknown` with that version's key.
#[test]
fn req_dsl_015_check_instruction_known_id_unknown_version() {
    let r = checked();
    for v in [2u32, 3, 4_294_967_295] {
        match r.check_instruction(&ast("native.t.alpha", v)) {
            Err(NativeError::Unknown(k)) => assert_eq!(k, key("native.t.alpha", v)),
            other => panic!("version {v}: expected Unknown, got {other:?}"),
        }
    }
    // The registered version is accepted (failing twin).
    let spec = r
        .check_instruction(&ast("native.t.alpha", 1))
        .expect("registered");
    assert_eq!(spec.key(), &key("native.t.alpha", 1));
}

/// REQ-DSL-015, SRS §14.8 (declared layers): an AST layer the registration lacks is
/// `UndeclaredAffect`, whether alone or next to declared ones.
#[test]
fn req_dsl_015_check_instruction_undeclared_layer() {
    let r = checked();
    let mut a = ast("native.t.gamma", 1);
    a.layers = Some(vec![Layer::L6]);
    match r.check_instruction(&a) {
        Err(NativeError::UndeclaredAffect { key: k, .. }) => {
            assert_eq!(k, key("native.t.gamma", 1))
        }
        other => panic!("expected UndeclaredAffect, got {other:?}"),
    }
    a.layers = Some(vec![Layer::L4, Layer::L6]);
    assert!(matches!(
        r.check_instruction(&a),
        Err(NativeError::UndeclaredAffect { .. })
    ));
    // A native with an empty declaration lacks every layer.
    let mut e = ast("native.t.alpha", 1);
    e.layers = Some(vec![Layer::L1a]);
    assert!(matches!(
        r.check_instruction(&e),
        Err(NativeError::UndeclaredAffect { .. })
    ));
}

/// REQ-DSL-015, SRS §14.8 (declared RuleSet kinds): an AST kind the registration lacks is
/// `UndeclaredAffect`.
#[test]
fn req_dsl_015_check_instruction_undeclared_rule_kind() {
    let r = checked();
    let mut a = ast("native.t.gamma", 1);
    a.rule_kinds = Some(vec![RuleKind::Prohibition]);
    match r.check_instruction(&a) {
        Err(NativeError::UndeclaredAffect { key: k, .. }) => {
            assert_eq!(k, key("native.t.gamma", 1))
        }
        other => panic!("expected UndeclaredAffect, got {other:?}"),
    }
    a.rule_kinds = Some(vec![RuleKind::CostSet, RuleKind::Prohibition]);
    assert!(matches!(
        r.check_instruction(&a),
        Err(NativeError::UndeclaredAffect { .. })
    ));
    let mut e = ast("native.t.beta", 1);
    e.rule_kinds = Some(vec![RuleKind::Skip]);
    assert!(matches!(
        r.check_instruction(&e),
        Err(NativeError::UndeclaredAffect { .. })
    ));
    // A layer problem and a kind problem together is still an UndeclaredAffect.
    let mut both = ast("native.t.gamma", 1);
    both.layers = Some(vec![Layer::L6]);
    both.rule_kinds = Some(vec![RuleKind::Prohibition]);
    assert!(matches!(
        r.check_instruction(&both),
        Err(NativeError::UndeclaredAffect { .. })
    ));
}

/// REQ-DSL-015: a narrower AST claim, the same claim, and no claim at all are accepted.
#[test]
fn req_dsl_015_check_instruction_narrower_claims_are_accepted() {
    let r = checked();
    let mut narrower = ast("native.t.gamma", 1);
    narrower.layers = Some(vec![Layer::L4]);
    narrower.rule_kinds = Some(vec![RuleKind::CostSet]);
    assert!(r.check_instruction(&narrower).is_ok());
    let mut layers_only = ast("native.t.gamma", 1);
    layers_only.layers = Some(vec![Layer::L5]);
    assert!(r.check_instruction(&layers_only).is_ok());
    let mut full = ast("native.t.gamma", 1);
    full.layers = Some(vec![Layer::L4, Layer::L5]);
    full.rule_kinds = Some(vec![RuleKind::CostIncrease, RuleKind::CostSet]);
    assert!(r.check_instruction(&full).is_ok());
    // No layers and no kinds at all.
    assert!(r.check_instruction(&ast("native.t.gamma", 1)).is_ok());
    assert!(r.check_instruction(&ast("native.t.alpha", 1)).is_ok());
    // Params never matter to the check.
    let mut with_params = ast("native.t.alpha", 1);
    with_params
        .params
        .insert("anything".to_string(), serde_json::json!({"x": [1, 2]}));
    assert!(r.check_instruction(&with_params).is_ok());
}

/// REQ-DSL-015, SRS §14.8 (conservative solver input): `effective_declaration` is the REGISTERED
/// declaration in full, whatever the AST narrows to.
#[test]
fn req_dsl_015_effective_declaration_is_the_registered_one() {
    let r = checked();
    let registered = decl(
        &[Layer::L4, Layer::L5],
        &[RuleKind::CostIncrease, RuleKind::CostSet],
    );
    let mut narrower = ast("native.t.gamma", 1);
    narrower.layers = Some(vec![Layer::L4]);
    assert_eq!(r.effective_declaration(&narrower), Ok(registered.clone()));
    assert_eq!(
        r.effective_declaration(&ast("native.t.gamma", 1)),
        Ok(registered)
    );
    assert_eq!(
        r.effective_declaration(&ast("native.t.alpha", 1)),
        Ok(empty_decl())
    );
    // An AST that over-claims has no effective declaration.
    let mut over = ast("native.t.gamma", 1);
    over.layers = Some(vec![Layer::L6]);
    assert!(matches!(
        r.effective_declaration(&over),
        Err(NativeError::UndeclaredAffect { .. })
    ));
    // A native with an empty declaration interacts with nothing; a declaring one with its peers.
    let g = r
        .effective_declaration(&ast("native.t.gamma", 1))
        .expect("declared");
    let a = r
        .effective_declaration(&ast("native.t.alpha", 1))
        .expect("declared");
    assert!(g.may_interact(&g));
    assert!(!a.may_interact(&g));
}

/// REQ-DSL-015: the checks do not depend on registration order or on other registrations.
#[test]
fn req_dsl_015_check_instruction_ignores_unrelated_registrations() {
    let one = registry_of(&[("native.t.gamma", 1, decl(&[Layer::L4], &[]))]);
    let many = registry_of(&[
        ("native.t.zeta", 1, empty_decl()),
        ("native.t.gamma", 1, decl(&[Layer::L4], &[])),
        ("native.t.alpha", 3, decl(&[Layer::L5], &[])),
    ]);
    let mut a = ast("native.t.gamma", 1);
    a.layers = Some(vec![Layer::L5]);
    for r in [&one, &many] {
        assert!(matches!(
            r.check_instruction(&a),
            Err(NativeError::UndeclaredAffect { .. })
        ));
        assert_eq!(
            r.effective_declaration(&ast("native.t.gamma", 1)),
            Ok(decl(&[Layer::L4], &[]))
        );
    }
    let set: BTreeSet<NativeKey> = many.keys().cloned().collect();
    assert_eq!(set.len(), 3);
}

fn variant_action(name: &str) -> Vec<fineprint_dsl::effect::Instruction> {
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    fineprint_core::keywords::expand_action(&KeywordInstanceAST::new(
        AbilityBase::new("test.variant.a0"),
        name,
    ))
    .expect("parameterless variant action")
}

/// REQ-DSL-014, REQ-DSL-015. CR 701.31a, 701.32a, 701.33a, 701.45a.
/// A known action on a host without variant procedures must never silently succeed.
#[test]
fn req_dsl_014_015_variant_macros_require_action_host() {
    use fineprint_core::choice::ChoiceError;
    use fineprint_dsl::effect::Instruction;

    let registry = NativeRegistry::builtin();
    for name in ["ABANDON", "ASSEMBLE", "TRAVEL", "SET_IN_MOTION"] {
        let expanded = variant_action(name);
        let [Instruction::NativeEffect(call)] = expanded.as_slice() else {
            panic!("expected one native instruction for {name}");
        };
        let id = format!("native.action.{}", name.to_ascii_lowercase());
        let spec = registry
            .check_instruction(call)
            .expect("registered expansion");
        assert_eq!(spec.key(), &key(&id, 1));
        assert!(matches!(registry.check_instruction(&ast(&id, 2)),
            Err(NativeError::Unknown(k)) if k == key(&id, 2)));
        for seat in [P1, P2] {
            let (host, result) = invoke(&registry, Host::new(), call, seat, None);
            assert!(
                matches!(result, Err(ChoiceError::Procedure(message))
                if message.contains(&spec.key().to_string())),
                "{name}"
            );
            assert!(host.emitted.is_empty());
        }
    }
}

/// REQ-DSL-014, REQ-DSL-015, REQ-API-002. CR 701.31a, 701.31b.
/// Cast a spell containing the real expansion and restore it while on the stack.
#[test]
fn req_dsl_014_015_travel_changes_plane_after_restore() {
    use fineprint_core::api::{IRulesEngine, RulesEngine};
    use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
    use fineprint_core::view::Viewer;
    use fineprint_dsl::mana::ManaCostDSL;
    use serde_json::json;
    use spec_api_support::{
        GREEN_2_2, bytes, config_with, deck, def, pending, respond, run_until, start, step,
    };

    let mut spell = def(GREEN_2_2);
    spell.card_def_id = "test.planar_action".into();
    let face = &mut spell.faces[0];
    face.card_types = vec!["Instant".into()];
    face.power = None;
    face.toughness = None;
    face.mana_cost = Some(ManaCostDSL::parse("{0}").unwrap());
    face.abilities = vec![
        serde_json::from_value(json!({
            "kind":"SPELL","abilityId":"test.variant.a0","effect":variant_action("TRAVEL")
        }))
        .unwrap(),
    ];

    let mut format = fineprint_core::format::preset("world-tour").unwrap();
    format.banlist_ref = None;
    format.deck.max_copies = 60;
    let mut decks = vec![deck(&[(&spell.card_def_id, 60)]); 2];
    let mut definitions = vec![spell.seal().unwrap()];
    for (i, seat) in decks.iter_mut().enumerate() {
        for j in 0..10 {
            let mut plane = def(include_str!(
                "../../../tests/fixtures/cards/layouts/plane_empty.json"
            ));
            plane.card_def_id = format!("test.plane_{i}_{j}");
            plane.faces[0].name = plane.card_def_id.clone();
            seat.command_zone.push(plane.card_def_id.clone());
            definitions.push(plane.seal().unwrap());
        }
    }
    for active in [P1, P2] {
        let mut engine = RulesEngine::new();
        let registration = engine.register_card_definitions(definitions.clone());
        assert!(registration.rejected.is_empty(), "{registration:?}");
        let mut config = config_with(format.clone(), decks.clone());
        config.starting_player = Some(active);
        let id = start(&mut engine, config, 478);
        let priority = |req: &fineprint_core::choice::PendingChoiceRequest| {
            matches!(req.payload, ChoicePayload::PriorityAction { .. })
        };
        let req = run_until(&mut engine, id, priority);
        assert_eq!(req.chooser, active);
        let ChoicePayload::PriorityAction { actions, .. } = req.payload else {
            unreachable!()
        };
        let cast = actions
            .into_iter()
            .find(|a| matches!(a, ChoiceResponse::InitiateCast { .. }))
            .unwrap();
        respond(&mut engine, id, active, req.request_id, cast).unwrap();
        run_until(&mut engine, id, priority);
        let view = |engine: &RulesEngine, id, player| {
            json!(engine.get_player_view(id, Viewer::Player(player)).unwrap())
        };
        let before = view(&engine, id, active);
        assert_eq!(before["zones"]["stack"].as_array().unwrap().len(), 1);
        let plane = |v: &serde_json::Value| {
            v["zones"]["command"][0]["cardDefId"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let mut restored = RulesEngine::new();
        let loaded = restored.deserialize_state(&bytes(&engine, id)).unwrap();
        for _ in 0..12 {
            for seat in [P1, P2] {
                assert_eq!(view(&engine, id, seat), view(&restored, loaded, seat));
            }
            assert_eq!(pending(&engine, id), pending(&restored, loaded));
            let current = view(&engine, id, active);
            if current["zones"]["stack"] == json!([]) {
                break;
            }
            step(&mut engine, id);
            step(&mut restored, loaded);
        }
        let after = view(&engine, id, active);
        assert_eq!(after["zones"]["stack"], json!([]));
        assert_ne!(plane(&after), plane(&before));
        for seat in [P1, P2] {
            assert_eq!(plane(&view(&restored, loaded, seat)), plane(&after));
        }
    }
}
