// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared fixtures of the API unit tests: synthetic cards only (R5), a tiny format, and a
//! scripted player.

use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};

use super::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine, StepResult};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceType};
use crate::format::{
    CardPolicy, DeckEntry, DeckRules, DeckSubmission, DigitalExtensions, FirstTurnDrawRule,
    FormatConfig, MulliganRule, MulliganRules, PlayerRules, RULES_BASELINE, TimeoutPolicy,
};

/// The synthetic card fixtures, as JSON bytes.
const FIXTURES: [&[u8]; 5] = [
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_red_3_1.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_white_1_1.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_black_2_1.json"),
];

/// The ids of [`FIXTURES`], in order.
pub(super) const GREEN: &str = "test.vanilla_green_2_2";
pub(super) const RED: &str = "test.vanilla_red_3_1";
pub(super) const BLUE: &str = "test.vanilla_blue_1_3";
pub(super) const WHITE: &str = "test.vanilla_white_1_1";
pub(super) const BLACK: &str = "test.vanilla_black_2_1";

/// Player 1 and player 2.
pub(super) const P1: PlayerId = PlayerId::new(1);
pub(super) const P2: PlayerId = PlayerId::new(2);

/// The synthetic definitions.
pub(super) fn defs() -> Vec<CardDefinitionDSL> {
    FIXTURES
        .iter()
        .map(|b| CardDefinitionDSL::from_json(b).expect("fixture loads"))
        .collect()
}

/// A synthetic definition derived from the first fixture with another id and status, sealed.
pub(super) fn variant(id: &str, status: SupportStatus) -> CardDefinitionDSL {
    let mut def = defs().remove(0);
    def.card_def_id = id.to_owned();
    def.support_status = status;
    def.seal().expect("seals")
}

/// A tiny two-player format: 5-card decks, 3-card hands.
pub(super) fn format(timeout: TimeoutPolicy) -> FormatConfig {
    FormatConfig {
        format_id: "test.tiny".to_owned(),
        rules_baseline: RULES_BASELINE.to_owned(),
        deck: DeckRules {
            min_main: 5,
            max_main: None,
            max_sideboard: 0,
            max_copies: 5,
            limited: false,
            basic_land_exempt: true,
            enforce_color_identity: false,
        },
        players: PlayerRules {
            min: 2,
            max: 2,
            teams: None,
            shared_team_turns: false,
            range_of_influence: None,
            seat_ranges: Vec::new(),
            attack_multiple_players: false,
        },
        starting_life: 20,
        starting_hand_size: 3,
        mulligan: MulliganRules {
            rule: MulliganRule::London,
            free_first_mulligan_multiplayer: false,
        },
        first_turn_draw_rule: FirstTurnDrawRule::CrDefault,
        leader: None,
        card_policy: CardPolicy::casual(),
        timeout_policy: timeout,
        deck_lists_open: false,
        free_graveyard_reorder: false,
        allow_engine_undo: false,
        ante: false,
        digital_extensions: DigitalExtensions {
            enabled: false,
            set: Vec::new(),
        },
        banlist_ref: None,
    }
}

/// A deck of `count` copies of `id`.
pub(super) fn deck_of(id: &str, count: u32) -> DeckSubmission {
    DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: vec![DeckEntry {
            card_def_id: id.to_owned(),
            count,
        }],
        sideboard: Vec::new(),
    }
}

/// A deck of one copy of each fixture.
pub(super) fn mixed_deck() -> DeckSubmission {
    DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: [GREEN, RED, BLUE, WHITE, BLACK]
            .iter()
            .map(|id| DeckEntry {
                card_def_id: (*id).to_owned(),
                count: 1,
            })
            .collect(),
        sideboard: Vec::new(),
    }
}

/// The standard config: 5 green against 5 red.
pub(super) fn config(timeout: TimeoutPolicy) -> MatchConfig {
    MatchConfig {
        format: format(timeout),
        decks: vec![deck_of(GREEN, 5), deck_of(RED, 5)],
        starting_player: None,
    }
}

/// An engine with the fixtures registered.
pub(super) fn engine() -> RulesEngine {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(defs());
    assert!(report.rejected.is_empty(), "{report:?}");
    e
}

/// An engine and a match of [`config`] with `seed`.
pub(super) fn started(timeout: TimeoutPolicy, seed: u64) -> (RulesEngine, MatchSessionId) {
    let mut e = engine();
    let id = e.create_match(config(timeout), seed).expect("match");
    (e, id)
}

/// The scripted player's answer: keep (bottoming the first cards), pass, or the default.
pub(super) fn scripted(e: &RulesEngine, id: MatchSessionId) -> Option<(PlayerId, PlayerAction)> {
    let pending = e.get_pending_choice(id).expect("session")?;
    let response = match (&pending.choice_type, &pending.payload) {
        (
            ChoiceType::MulliganDecision,
            ChoicePayload::MulliganDecision {
                hand, to_bottom, ..
            },
        ) => ChoiceResponse::KeepHand {
            bottom: hand
                .iter()
                .take(usize::try_from(*to_bottom).expect("small"))
                .copied()
                .collect(),
        },
        (ChoiceType::PriorityAction, _) => ChoiceResponse::PassPriority,
        _ => pending.default_on_timeout.clone(),
    };
    Some((
        pending.chooser,
        PlayerAction::Respond {
            request_id: pending.request_id,
            response,
        },
    ))
}

/// Plays `steps` scripted answers (or until the game ends); returns every result.
pub(super) fn play(e: &mut RulesEngine, id: MatchSessionId, steps: usize) -> Vec<StepResult> {
    let mut out = Vec::new();
    for _ in 0..steps {
        let Some((player, action)) = scripted(e, id) else {
            break;
        };
        out.push(
            e.submit_action(id, player, action)
                .expect("scripted answer"),
        );
    }
    out
}

/// Plays the game to its end; returns every result.
pub(super) fn play_out(e: &mut RulesEngine, id: MatchSessionId) -> Vec<StepResult> {
    let out = play(e, id, 10_000);
    assert!(
        e.get_pending_choice(id).expect("session").is_none(),
        "the game ends within the step budget"
    );
    out
}
