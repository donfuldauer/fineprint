// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared fixtures of the replay unit tests: synthetic cards only (R5), a tiny format, a
//! scripted player and a recorded game.

use fineprint_base::ids::PlayerId;
use fineprint_dsl::card::CardDefinitionDSL;

use super::{ReplayLog, ReplayRecorder};
use crate::api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine};
use crate::choice::{ChoicePayload, ChoiceResponse, ChoiceType};
use crate::format::{DeckEntry, DeckSubmission, FormatConfig, TimeoutPolicy, preset};

/// The synthetic card fixtures, as JSON bytes.
pub(super) const FIXTURES: [&[u8]; 3] = [
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_red_3_1.json"),
    include_bytes!("../../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json"),
];

/// The ids of [`FIXTURES`], in order.
pub(super) const GREEN: &str = "test.vanilla_green_2_2";
pub(super) const RED: &str = "test.vanilla_red_3_1";
pub(super) const BLUE: &str = "test.vanilla_blue_1_3";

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

/// The definition of `id` with another (sealed) content, so another `definitionHash`.
pub(super) fn changed(id: &str) -> CardDefinitionDSL {
    let mut def = defs()
        .into_iter()
        .find(|d| d.card_def_id == id)
        .expect("fixture id");
    def.faces[0].name = format!("{} changed", def.faces[0].name);
    def.seal().expect("seals")
}

/// A tiny two-player format: 5-card decks, 3-card hands.
pub(super) fn format(timeout: TimeoutPolicy) -> FormatConfig {
    let mut f = preset("core-duel").expect("preset");
    f.deck.min_main = 5;
    f.deck.max_copies = 5;
    f.deck.max_sideboard = 5;
    f.starting_hand_size = 3;
    f.banlist_ref = None;
    f.timeout_policy = timeout;
    f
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

/// 5 green against 5 red (blue in the second sideboard, never instantiated).
pub(super) fn config(timeout: TimeoutPolicy) -> MatchConfig {
    let mut red = deck_of(RED, 5);
    red.sideboard.push(DeckEntry {
        card_def_id: BLUE.to_owned(),
        count: 1,
    });
    MatchConfig {
        format: format(timeout),
        decks: vec![deck_of(GREEN, 5), red],
        starting_player: Some(P1),
    }
}

/// A bare engine with the fixtures registered.
pub(super) fn engine() -> RulesEngine {
    let mut e = RulesEngine::new();
    let report = e.register_card_definitions(defs());
    assert!(report.rejected.is_empty(), "{report:?}");
    e
}

/// A recorder over a fresh engine with the fixtures registered through it.
pub(super) fn recorder() -> ReplayRecorder<RulesEngine> {
    let mut r = ReplayRecorder::new(RulesEngine::new());
    let report = r.register_card_definitions(defs());
    assert!(report.rejected.is_empty(), "{report:?}");
    r
}

/// The scripted player's answer: keep (bottoming the first cards), pass, or the default.
pub(super) fn scripted<E: IRulesEngine>(
    e: &E,
    id: MatchSessionId,
) -> Option<(PlayerId, PlayerAction)> {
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

/// Plays up to `steps` scripted answers; returns how many were played.
pub(super) fn play<E: IRulesEngine>(e: &mut E, id: MatchSessionId, steps: usize) -> usize {
    let mut n = 0;
    for _ in 0..steps {
        let Some((player, action)) = scripted(e, id) else {
            break;
        };
        e.submit_action(id, player, action)
            .expect("scripted answer");
        n += 1;
    }
    n
}

/// A recorded game of `steps` scripted answers (or to its end) with `seed`, and the recorder.
pub(super) fn recorded(
    steps: usize,
    seed: u64,
) -> (ReplayRecorder<RulesEngine>, MatchSessionId, ReplayLog) {
    let mut r = recorder();
    let id = r
        .create_match(config(TimeoutPolicy::AutoPassThenDefaultChoice), seed)
        .expect("match");
    play(&mut r, id, steps);
    let log = r.export_replay_log(id).expect("export");
    (r, id, log)
}
