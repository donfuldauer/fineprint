// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of `NativeRegistry` registration and the conservative call check (REQ-DSL-015).

use fineprint_dsl::ability::{Layer, RuleKind};
use fineprint_dsl::effect::NativeEffectAST;

use super::{
    CONTROL_PLAYER_ID, NativeCall, NativeDeclaration, NativeError, NativeHost, NativeKey,
    NativeOutput, NativeRegistry, NativeSpec, RESTART_GAME_ID,
};
use crate::choice::{ChoiceContext, Interrupt};

/// A native that does nothing.
pub(super) fn noop(
    _host: &mut dyn NativeHost,
    _call: &NativeCall<'_>,
    _choices: &mut ChoiceContext<'_>,
) -> Result<NativeOutput, Interrupt> {
    Ok(NativeOutput::default())
}

pub(super) fn spec(id: &str, version: u32, declaration: NativeDeclaration) -> NativeSpec {
    NativeSpec::new(NativeKey::new(id, version), declaration, noop)
}

fn decl(layers: &[Layer], kinds: &[RuleKind]) -> NativeDeclaration {
    NativeDeclaration::new(layers.iter().copied(), kinds.iter().copied())
}

#[test]
fn req_dsl_015_register_duplicate_bad_key_and_versions() {
    // REQ-DSL-015: registration under id@version; versions coexist; keys ascend.
    let mut r = NativeRegistry::new();
    assert!(r.is_empty());
    r.register(spec("native.b", 1, NativeDeclaration::default()))
        .unwrap();
    r.register(spec("native.a", 2, NativeDeclaration::default()))
        .unwrap();
    r.register(spec("native.a", 1, decl(&[Layer::L6], &[])))
        .unwrap();
    assert_eq!(
        r.register(spec("native.a", 1, NativeDeclaration::default())),
        Err(NativeError::Duplicate(NativeKey::new("native.a", 1)))
    );
    assert_eq!(
        r.get(&NativeKey::new("native.a", 1)).unwrap().declaration(),
        &decl(&[Layer::L6], &[]),
        "a duplicate leaves the registry unchanged"
    );
    for (id, v) in [
        ("Native.x", 1),
        ("native.x", 0),
        ("x", 1),
        ("native.x@1", 1),
    ] {
        assert!(matches!(
            r.register(spec(id, v, NativeDeclaration::default())),
            Err(NativeError::BadKey(_))
        ));
    }
    assert_eq!(r.len(), 3);
    assert!(!r.is_empty());
    assert!(r.contains(&NativeKey::new("native.a", 2)));
    assert!(!r.contains(&NativeKey::new("native.a", 3)));
    assert!(r.get(&NativeKey::new("native.c", 1)).is_none());
    assert_eq!(
        r.keys().map(ToString::to_string).collect::<Vec<_>>(),
        vec!["native.a@1", "native.a@2", "native.b@1"]
    );
    let s = r.get(&NativeKey::new("native.b", 1)).unwrap();
    assert_eq!(s.key(), &NativeKey::new("native.b", 1));
    assert!(format!("{s:?}").contains("native.b"));
    assert!(format!("{r:?}").contains("native.a"));
}

#[test]
fn req_dsl_015_builtin_holds_exactly_the_frozen_natives() {
    // REQ-DSL-015, REQ-TURN-003: the frozen ids at version 1, empty declarations.
    let r = NativeRegistry::builtin();
    assert_eq!(RESTART_GAME_ID, "native.turn.restart_game");
    assert_eq!(CONTROL_PLAYER_ID, "native.turn.control_player");
    assert_eq!(
        r.keys().cloned().collect::<Vec<_>>(),
        vec![
            NativeKey::new("native.ability.gain", 1),
            NativeKey::new("native.ability.resolves_anyway", 1),
            NativeKey::new("native.ability.share", 1),
            NativeKey::new("native.ability.uncopyable", 1),
            NativeKey::new("native.action.abandon", 1),
            NativeKey::new("native.action.assemble", 1),
            NativeKey::new("native.action.assemble_a_device", 1),
            NativeKey::new("native.action.augment", 1),
            NativeKey::new("native.action.behold", 1),
            NativeKey::new("native.action.claim_prize", 1),
            NativeKey::new("native.action.clash", 1),
            NativeKey::new("native.action.discard_or_sacrifice", 1),
            NativeKey::new("native.action.door", 1),
            NativeKey::new("native.action.foretell", 1),
            NativeKey::new("native.action.heal", 1),
            NativeKey::new("native.action.learn", 1),
            NativeKey::new("native.action.meld", 1),
            NativeKey::new("native.action.open_a_venue", 1),
            NativeKey::new("native.action.phase", 1),
            NativeKey::new("native.action.plot", 1),
            NativeKey::new("native.action.roll_to_visit_your_venues", 1),
            NativeKey::new("native.action.sacrifice_each", 1),
            NativeKey::new("native.action.sacrifice_unless_paid", 1),
            NativeKey::new("native.action.set_in_motion", 1),
            NativeKey::new("native.action.time_travel", 1),
            NativeKey::new("native.action.travel", 1),
            NativeKey::new("native.attach.return_auras", 1),
            NativeKey::new("native.card.change_owner", 1),
            NativeKey::new("native.choice.bid", 1),
            NativeKey::new("native.choice.cast_spell", 1),
            NativeKey::new("native.choice.divided", 1),
            NativeKey::new("native.choice.each", 1),
            NativeKey::new("native.choice.guess", 1),
            NativeKey::new("native.choice.note_type", 1),
            NativeKey::new("native.choice.numbers", 1),
            NativeKey::new("native.choice.offer", 1),
            NativeKey::new("native.choice.reveal", 1),
            NativeKey::new("native.choice.store", 1),
            NativeKey::new("native.choice.word", 1),
            NativeKey::new("native.combat.become_attacking", 1),
            NativeKey::new("native.combat.block_piles", 1),
            NativeKey::new("native.combat.destroy_blocked", 1),
            NativeKey::new("native.combat.exchange_blocks", 1),
            NativeKey::new("native.combat.reselect_attack", 1),
            NativeKey::new("native.control.pass", 1),
            NativeKey::new("native.control.play_card", 1),
            NativeKey::new("native.control.spell", 1),
            NativeKey::new("native.copy.abilities", 1),
            NativeKey::new("native.copy.cast_copy_of_card", 1),
            NativeKey::new("native.copy.each_other_opponent", 1),
            NativeKey::new("native.counters.each_kind", 1),
            NativeKey::new("native.counters.ignore_to_adapt", 1),
            NativeKey::new("native.counters.move", 1),
            NativeKey::new("native.counters.remove_all", 1),
            NativeKey::new("native.damage.last_source", 1),
            NativeKey::new("native.damage.remove_all", 1),
            NativeKey::new("native.digital", 1),
            NativeKey::new("native.game.result", 1),
            NativeKey::new("native.game.reverse_turn_order", 1),
            NativeKey::new("native.library.name_top", 1),
            NativeKey::new("native.library.search_split", 1),
            NativeKey::new("native.life.redistribute", 1),
            NativeKey::new("native.link.give", 1),
            NativeKey::new("native.mana.add", 1),
            NativeKey::new("native.mana.add_cost_of", 1),
            NativeKey::new("native.mana.lose", 1),
            NativeKey::new("native.mana.note_spent", 1),
            NativeKey::new("native.mana.unless_paid", 1),
            NativeKey::new("native.note.creature_type", 1),
            NativeKey::new("native.outside.cast", 1),
            NativeKey::new("native.outside.permit", 1),
            NativeKey::new("native.outside.take", 1),
            NativeKey::new("native.permanent.become_copy", 1),
            NativeKey::new("native.permanent.flip", 1),
            NativeKey::new("native.permanent.reveal_face_down", 1),
            NativeKey::new("native.permanent.unattach", 1),
            NativeKey::new("native.play.open_zone", 1),
            NativeKey::new("native.player.keep", 1),
            NativeKey::new("native.spell.cast_face_down", 1),
            NativeKey::new("native.spell.counter_if_destroys", 1),
            NativeKey::new("native.spell.delay", 1),
            NativeKey::new("native.spell.double_x", 1),
            NativeKey::new("native.spell.exchange_control", 1),
            NativeKey::new("native.spell.gain_control", 1),
            NativeKey::new("native.spell.give_ability", 1),
            NativeKey::new("native.spell.put_back", 1),
            NativeKey::new("native.spell.random_targets", 1),
            NativeKey::new("native.spell.set_x", 1),
            NativeKey::new("native.spell.to_library_instead", 1),
            NativeKey::new("native.stack.choose_new_targets", 1),
            NativeKey::new("native.subgame.start", 1),
            NativeKey::new("native.text.change", 1),
            NativeKey::new("native.text.exchange", 1),
            NativeKey::new("native.trigger.unless_paid", 1),
            NativeKey::new(CONTROL_PLAYER_ID, 1),
            NativeKey::new("native.turn.end_combat", 1),
            NativeKey::new("native.turn.end_turn", 1),
            NativeKey::new("native.turn.extra_phase", 1),
            NativeKey::new("native.turn.extra_step", 1),
            NativeKey::new("native.turn.extra_turn", 1),
            NativeKey::new(RESTART_GAME_ID, 1),
            NativeKey::new("native.turn.skip", 1),
            NativeKey::new("native.zone.chosen_pile", 1),
            NativeKey::new("native.zone.exile_noted", 1),
            NativeKey::new("native.zone.random_pile", 1),
            NativeKey::new("native.zone.reorder_graveyard", 1),
            NativeKey::new("native.zone.return_in_untap_step", 1),
            NativeKey::new("native.zone.return_noted", 1),
            NativeKey::new("native.zone.sacrifice_and_return", 1),
            NativeKey::new("native.zone.split_piles", 1),
        ]
    );
    for k in r.keys() {
        assert!(k.is_valid());
        assert!(r.get(k).unwrap().declaration().is_empty());
    }
}

#[test]
fn req_dsl_015_check_instruction_unknown_and_undeclared() {
    // REQ-DSL-015: unknown key, unknown version, undeclared layer and kind, narrower claim.
    let mut r = NativeRegistry::new();
    r.register(spec(
        "native.x",
        1,
        decl(
            &[Layer::L6, Layer::L7c],
            &[RuleKind::Skip, RuleKind::Evasion],
        ),
    ))
    .unwrap();
    let unknown = NativeEffectAST::new("native.y", 1);
    assert_eq!(
        r.check_instruction(&unknown).unwrap_err(),
        NativeError::Unknown(NativeKey::new("native.y", 1))
    );
    let other_version = NativeEffectAST::new("native.x", 2);
    assert_eq!(
        r.check_instruction(&other_version).unwrap_err(),
        NativeError::Unknown(NativeKey::new("native.x", 2))
    );
    let mut wide_layer = NativeEffectAST::new("native.x", 1);
    wide_layer.layers = Some(vec![Layer::L6, Layer::L7a]);
    let e = r.check_instruction(&wide_layer).unwrap_err();
    assert!(
        matches!(&e, NativeError::UndeclaredAffect { key, what }
            if *key == NativeKey::new("native.x", 1) && what.contains("7a")),
        "{e}"
    );
    let mut wide_kind = NativeEffectAST::new("native.x", 1);
    wide_kind.rule_kinds = Some(vec![RuleKind::ManaRule]);
    let e = r.check_instruction(&wide_kind).unwrap_err();
    assert!(
        matches!(&e, NativeError::UndeclaredAffect { what, .. } if what.contains("MANA_RULE")),
        "{e}"
    );
    let mut narrow = NativeEffectAST::new("native.x", 1);
    narrow.layers = Some(vec![Layer::L7c]);
    narrow.rule_kinds = Some(vec![RuleKind::Skip]);
    assert_eq!(
        r.check_instruction(&narrow).unwrap().key(),
        &NativeKey::new("native.x", 1)
    );
    assert!(
        r.check_instruction(&NativeEffectAST::new("native.x", 1))
            .is_ok()
    );
}

#[test]
fn req_dsl_015_effective_declaration_is_the_registered_one() {
    // REQ-DSL-015 (conservative dependency, SRS §6.2): the node's narrower claim is ignored.
    let registered = decl(&[Layer::L6, Layer::L7c], &[RuleKind::Skip]);
    let mut r = NativeRegistry::new();
    r.register(spec("native.x", 1, registered.clone())).unwrap();
    let mut narrow = NativeEffectAST::new("native.x", 1);
    narrow.layers = Some(vec![Layer::L7c]);
    assert_eq!(r.effective_declaration(&narrow).unwrap(), registered);
    let other = decl(&[Layer::L6], &[]);
    assert!(
        r.effective_declaration(&narrow)
            .unwrap()
            .may_interact(&other),
        "layer 6 still counts although the node claims only 7c"
    );
    assert!(matches!(
        r.effective_declaration(&NativeEffectAST::new("native.z", 1)),
        Err(NativeError::Unknown(_))
    ));
    let mut wide = NativeEffectAST::new("native.x", 1);
    wide.layers = Some(vec![Layer::L1a]);
    assert!(matches!(
        r.effective_declaration(&wide),
        Err(NativeError::UndeclaredAffect { .. })
    ));
}
