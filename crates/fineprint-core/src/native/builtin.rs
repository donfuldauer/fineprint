// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The engine's built-in natives (REQ-DSL-015). Later units add entries by appending to
//! [`builtins`]; ids and versions, once listed, are frozen.

use super::turn::{CONTROL_PLAYER_ID, RESTART_GAME_ID, control_player_native, restart_game_native};
use super::{NativeDeclaration, NativeKey, NativeSpec};

/// Every built-in native, in registration order.
pub(super) fn builtins() -> Vec<NativeSpec> {
    let mut entries = vec![
        NativeSpec::new(
            NativeKey::new("native.copy.cast_copy_of_card", 1),
            NativeDeclaration::default(),
            |host, call, choices| host.cast_copy_of_card(call, choices),
        ),
        // CR 728.1, CR 728.1a, CR 728.4: restart the game. It changes no layer and no RuleSet
        // kind (docs/DECISIONS.md "#64 FP-062 — Empty declarations of the turn natives").
        NativeSpec::new(
            NativeKey::new(RESTART_GAME_ID, 1),
            NativeDeclaration::default(),
            restart_game_native,
        ),
        // CR 724.1, CR 724.1a: control another player's next turn. Same declaration reasoning.
        NativeSpec::new(
            NativeKey::new(CONTROL_PLAYER_ID, 1),
            NativeDeclaration::default(),
            control_player_native,
        ),
    ];
    entries.extend(super::turn::TURN_EFFECTS.map(|id| {
        NativeSpec::new(
            NativeKey::new(id, 1),
            NativeDeclaration::default(),
            super::turn::drive_native,
        )
    }));
    entries.extend(
        [
            "native.ability.gain",
            "native.ability.resolves_anyway",
            "native.ability.share",
            "native.ability.uncopyable",
            "native.action.abandon",
            "native.action.assemble",
            "native.action.assemble_a_device",
            "native.action.augment",
            "native.action.behold",
            "native.action.claim_prize",
            "native.action.clash",
            "native.action.discard_or_sacrifice",
            "native.action.door",
            "native.action.foretell",
            "native.action.heal",
            "native.action.learn",
            "native.action.meld",
            "native.action.open_a_venue",
            "native.action.phase",
            "native.action.plot",
            "native.action.roll_to_visit_your_venues",
            "native.action.sacrifice_each",
            "native.action.sacrifice_unless_paid",
            "native.action.set_in_motion",
            "native.action.time_travel",
            "native.action.travel",
            "native.attach.return_auras",
            "native.card.change_owner",
            "native.choice.bid",
            "native.choice.cast_spell",
            "native.choice.each",
            "native.choice.divided",
            "native.choice.guess",
            "native.choice.note_type",
            "native.choice.numbers",
            "native.choice.offer",
            "native.choice.reveal",
            "native.choice.store",
            "native.choice.word",
            "native.combat.become_attacking",
            "native.combat.block_piles",
            "native.combat.destroy_blocked",
            "native.combat.exchange_blocks",
            "native.combat.reselect_attack",
            "native.control.pass",
            "native.control.play_card",
            "native.control.spell",
            "native.copy.abilities",
            "native.copy.each_other_opponent",
            "native.counters.each_kind",
            "native.counters.ignore_to_adapt",
            "native.counters.move",
            "native.counters.remove_all",
            "native.damage.last_source",
            "native.damage.remove_all",
            "native.digital",
            "native.game.result",
            "native.game.reverse_turn_order",
            "native.library.name_top",
            "native.library.search_split",
            "native.life.redistribute",
            "native.link.give",
            "native.mana.add",
            "native.mana.add_cost_of",
            "native.mana.lose",
            "native.mana.note_spent",
            "native.mana.unless_paid",
            "native.note.creature_type",
            "native.outside.cast",
            "native.outside.permit",
            "native.outside.take",
            "native.permanent.become_copy",
            "native.permanent.flip",
            "native.permanent.reveal_face_down",
            "native.permanent.unattach",
            "native.play.open_zone",
            "native.player.keep",
            "native.spell.cast_face_down",
            "native.spell.counter_if_destroys",
            "native.spell.delay",
            "native.spell.double_x",
            "native.spell.put_back",
            "native.spell.exchange_control",
            "native.spell.gain_control",
            "native.spell.give_ability",
            "native.spell.random_targets",
            "native.spell.to_library_instead",
            "native.spell.set_x",
            "native.stack.choose_new_targets",
            "native.subgame.start",
            "native.text.change",
            "native.text.exchange",
            "native.trigger.unless_paid",
            "native.zone.chosen_pile",
            "native.zone.exile_noted",
            "native.zone.random_pile",
            "native.zone.reorder_graveyard",
            "native.zone.return_in_untap_step",
            "native.zone.return_noted",
            "native.zone.sacrifice_and_return",
            "native.zone.split_piles",
        ]
        .map(|id| {
            NativeSpec::new(
                NativeKey::new(id, 1),
                NativeDeclaration::default(),
                |host, call, choices| host.keyword_action(call, choices),
            )
        }),
    );
    entries
}
