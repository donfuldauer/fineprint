// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The golden-replay harness (REQ-API-005; acceptance: a recorded game replays to the
//! identical final state hash).
//!
//! [`record_scripted_game`] plays a deterministic pass-only game on a fresh engine and returns
//! its `.fpreplay` bytes; [`check_golden`] replays such bytes on fresh engines and checks that
//! every run reaches the recorded final state hash. `cargo xtask golden` wraps both; the
//! functions read no file (the host does the I/O).
//!
//! # The scripted game
//!
//! The cards are sorted by `cardDefId`; each seat's deck holds [`SCRIPTED_DECK_SIZE`] cards
//! taken round-robin from eligible layouts in that order (the same deck for both seats). The format is the
//! `core-duel` preset with `deck.minMain` = [`SCRIPTED_DECK_SIZE`], `deck.maxCopies` = the
//! copies the round-robin needs (at least 1), `startingHandSize` 3, no ban list and the
//! `AUTO_PASS_THEN_DEFAULT_CHOICE` timeout policy; the starting player is drawn by the match
//! PRNG. Every decision is answered by `submit_timeout` of its chooser (a pass at priority, the
//! request's default otherwise) until the game is over: the engine host passes only, so a game
//! ends when a library runs out.

use fineprint_dsl::card::CardDefinitionDSL;

use super::MAX_ACTIONS;
use super::load::load_replay_log;
use super::recorder::ReplayRecorder;
use super::types::{ReplayError, ReplayLog};
use crate::api::{ApiError, IRulesEngine, MatchConfig, RulesEngine};
use crate::format::{DeckEntry, DeckSubmission, FormatConfig, TimeoutPolicy, preset};

/// The number of cards in each scripted deck.
pub const SCRIPTED_DECK_SIZE: u32 = 20;

/// The starting hand size of the scripted format.
const SCRIPTED_HAND_SIZE: u32 = 3;

/// What a successful golden check established.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoldenReport {
    /// The number of actions replayed per run.
    pub actions: usize,
    /// The final state hash every run reached.
    pub final_state_hash: String,
    /// The number of runs.
    pub runs: usize,
}

/// Loads every card JSON with the strict loader, sorted by `cardDefId`.
fn load_cards(card_json: &[&[u8]]) -> Result<Vec<CardDefinitionDSL>, ReplayError> {
    if card_json.is_empty() {
        return Err(ReplayError::CardDefinition(
            "no card definitions were given".to_owned(),
        ));
    }
    let mut defs = Vec::with_capacity(card_json.len());
    for bytes in card_json {
        let def = CardDefinitionDSL::from_json(bytes)
            .map_err(|e| ReplayError::CardDefinition(e.to_string()))?;
        defs.push(def);
    }
    defs.sort_by(|a, b| a.card_def_id.cmp(&b.card_def_id));
    Ok(defs)
}

/// The scripted deck: [`SCRIPTED_DECK_SIZE`] cards round-robin over `defs`, and the most
/// copies of one card in it. Only main-deck cards can be drawn from a library.
fn scripted_deck(defs: &[CardDefinitionDSL]) -> Result<(DeckSubmission, u32), ReplayError> {
    use fineprint_dsl::card::LayoutBehavior as L;

    let eligible = defs.iter().filter(|d| {
        !matches!(
            d.layout,
            L::Token
                | L::DfcToken
                | L::Venue
                | L::Planar
                | L::Scheme
                | L::Persona
                | L::Intrigue
                | L::Dungeon
        )
    });
    let mut counts: Vec<(String, u32)> = Vec::new();
    for (_, def) in (0..SCRIPTED_DECK_SIZE).zip(eligible.cycle()) {
        match counts.iter_mut().find(|(id, _)| *id == def.card_def_id) {
            Some((_, n)) => *n += 1,
            None => counts.push((def.card_def_id.clone(), 1)),
        }
    }
    let max_copies = counts.iter().map(|(_, n)| *n).max().ok_or_else(|| {
        ReplayError::CardDefinition("no main-deck eligible card definitions".to_owned())
    })?;
    let deck = DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: counts
            .into_iter()
            .map(|(card_def_id, count)| DeckEntry { card_def_id, count })
            .collect(),
        sideboard: Vec::new(),
    };
    Ok((deck, max_copies))
}

/// The scripted format (see the module documentation).
fn scripted_format(max_copies: u32) -> Result<FormatConfig, ReplayError> {
    let mut format = preset("core-duel").ok_or_else(|| {
        ReplayError::Api(ApiError::Internal(
            "the core-duel preset is missing".to_owned(),
        ))
    })?;
    format.deck.min_main = SCRIPTED_DECK_SIZE;
    format.deck.max_copies = max_copies.max(1);
    format.starting_hand_size = SCRIPTED_HAND_SIZE;
    format.banlist_ref = None;
    format.timeout_policy = TimeoutPolicy::AutoPassThenDefaultChoice;
    Ok(format)
}

/// Records the scripted pass-only game of `card_json` with `seed` and returns its
/// `.fpreplay` bytes (REQ-API-005). The same inputs give identical bytes.
///
/// # Errors
/// [`ReplayError::CardDefinition`] for no eligible cards or a card JSON the strict loader refuses;
/// [`ReplayError::DatabaseRejected`] if the engine refuses a definition; [`ReplayError::Api`]
/// if the match cannot be created or played (`ApiError::Internal` when the game has not ended
/// after [`MAX_ACTIONS`] actions); errors of the export and the encoder.
pub fn record_scripted_game(card_json: &[&[u8]], seed: u64) -> Result<Vec<u8>, ReplayError> {
    let defs = load_cards(card_json)?;
    let (deck, max_copies) = scripted_deck(&defs)?;
    let format = scripted_format(max_copies)?;
    let mut engine = ReplayRecorder::new(RulesEngine::new());
    let report = engine.register_card_definitions(defs);
    if !report.rejected.is_empty() {
        return Err(ReplayError::DatabaseRejected(report.rejected));
    }
    let config = MatchConfig {
        format,
        decks: vec![deck.clone(), deck],
        starting_player: None,
    };
    let session = engine
        .create_match(config, seed)
        .map_err(ReplayError::Api)?;
    let mut over = false;
    for _ in 0..MAX_ACTIONS {
        let pending = engine
            .get_pending_choice(session)
            .map_err(ReplayError::Api)?;
        let Some(pending) = pending else {
            over = true;
            break;
        };
        let step = engine
            .submit_timeout(session, pending.chooser)
            .map_err(ReplayError::Api)?;
        if step.game_over.is_some() {
            over = true;
            break;
        }
    }
    if !over {
        return Err(ReplayError::Api(ApiError::Internal(format!(
            "the scripted game did not end within {MAX_ACTIONS} actions"
        ))));
    }
    engine.export_replay_log(session)?.encode()
}

/// Replays the `.fpreplay` bytes `replay` with the cards of `card_json` on `runs` fresh
/// engines and checks that every run reaches the recorded final state hash (REQ-API-005).
///
/// # Errors
/// [`ReplayError::Malformed`] for `runs == 0` or bytes that do not decode (or the other
/// decode errors); [`ReplayError::CardDefinition`] for a card JSON the strict loader refuses;
/// [`ReplayError::Drift`] when the log drifted from the engine or the cards; the errors of
/// [`load_replay_log`]; [`ReplayError::Diverged`] when a run ends on another hash.
pub fn check_golden(
    replay: &[u8],
    card_json: &[&[u8]],
    runs: usize,
) -> Result<GoldenReport, ReplayError> {
    if runs == 0 {
        return Err(ReplayError::Malformed(
            "a golden check needs at least one run".to_owned(),
        ));
    }
    let log = ReplayLog::decode(replay)?;
    let defs = load_cards(card_json)?;
    let expected = log.final_state_hash().to_owned();
    for _ in 0..runs {
        let mut engine = RulesEngine::new();
        let result = load_replay_log(&mut engine, &log, &defs, None)?;
        if !result.drift.is_empty() {
            return Err(ReplayError::Drift(result.drift));
        }
        let actual = result.state_hash.unwrap_or_default();
        if actual != expected {
            return Err(ReplayError::Diverged {
                applied: result.applied_actions,
                expected,
                actual,
            });
        }
    }
    Ok(GoldenReport {
        actions: log.actions.len(),
        final_state_hash: expected,
        runs,
    })
}

#[cfg(test)]
mod deck_tests {
    use super::super::test_support::{FIXTURES, GREEN, RED};
    use super::{ReplayError, SCRIPTED_DECK_SIZE, load_cards, scripted_deck};

    #[test]
    fn req_api_005_scripted_deck_skips_tokens_in_sorted_library() {
        let token: &[u8] = include_bytes!("../../../../tests/fixtures/cards/demo/drone_token.json");
        let defs = load_cards(&[FIXTURES[1], token, FIXTURES[0]]).unwrap();
        let (deck, copies) = scripted_deck(&defs).unwrap();
        assert_eq!(deck.main.len(), 2);
        assert_eq!(deck.main[0].card_def_id, GREEN);
        assert_eq!(deck.main[1].card_def_id, RED);
        assert_eq!(copies, SCRIPTED_DECK_SIZE / 2);
        assert!(deck.main.iter().all(|e| e.count == copies));
        assert!(matches!(
            scripted_deck(&load_cards(&[token]).unwrap()),
            Err(ReplayError::CardDefinition(_))
        ));
    }
}
