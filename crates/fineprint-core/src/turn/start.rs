// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Game start: the starting player, shuffles, starting life, opening hands, the London mulligan
//! and the pregame actions (REQ-FMT-001, REQ-NET-003; CR 103.1, CR 103.3-103.6).
//!
//! [`run_game_start`] performs everything from "the players have decks" to "the first turn can
//! begin", written against the [`GameStartHost`] seam (the game itself arrives in later units,
//! docs/DECISIONS.md "#48 FP-046 — GameStartHost seam"). The order of PRNG calls is part of the
//! contract: one `next_bounded` for the starting player (none when
//! [`StartOptions::starting_player`] is set), then one shuffle per player in stored turn order,
//! then one shuffle per mulligan taken, in declaration order within each round.

use std::collections::BTreeMap;

use fineprint_base::ids::{ObjectId, PlayerId};

use crate::choice::{
    ChoiceContext, ChoiceError, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceResponse,
    ChoiceType, Interrupt, PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::format::FormatConfig;
use crate::state::GameState;

/// Options of one game start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartOptions {
    /// `Some(p)`: `p` plays first and NO random draw is made (a match's later game, a house
    /// rule; CR 103.1).
    pub starting_player: Option<PlayerId>,
}

/// What a game start did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartReport {
    /// The player who plays first (CR 103.1).
    pub starting_player: PlayerId,
    /// Mulligans TAKEN per player (free ones included), in the host's stored turn order.
    pub mulligans: Vec<(PlayerId, u64)>,
    /// Each player's opening hand (ascending ids), in the host's stored turn order.
    pub opening_hands: Vec<(PlayerId, Vec<ObjectId>)>,
}

/// The game-side operations the game start needs (the seam of this module).
pub trait GameStartHost {
    /// Variant setup after choosing the starting player and before shuffling.
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn before_shuffle(&mut self, _choices: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
        Ok(())
    }

    /// Apply any host checkpoint for this decision before deriving the menu.
    fn before_decision(&mut self, _request: u64) {}

    /// The game state (the PRNG, the turn order and the players live here).
    fn game(&self) -> &GameState;
    /// The game state, mutably.
    fn game_mut(&mut self) -> &mut GameState;
    /// The format (starting life, hand size, mulligan rules).
    fn format(&self) -> &FormatConfig;
    /// CR 103.5: some effects modify a player's starting hand size. Default: the format's.
    fn starting_hand_size(&self, _player: PlayerId) -> u32 {
        self.format().starting_hand_size
    }
    /// The library, TOP FIRST (index 0 is the top).
    fn library(&self, player: PlayerId) -> Vec<ObjectId>;
    /// Replaces the library order; `order` is a permutation of the current library.
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn set_library(&mut self, player: PlayerId, order: Vec<ObjectId>) -> Result<(), Interrupt>;
    /// The hand, ascending ids.
    fn hand(&self, player: PlayerId) -> Vec<ObjectId>;
    /// Moves the top `count` library cards to the hand (a Draw event each), top card first.
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn draw_cards(
        &mut self,
        player: PlayerId,
        count: u32,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;
    /// Moves EVERY hand card to the library: new library = old library followed by the hand
    /// cards in ascending id order (the caller shuffles right after).
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn return_hand_to_library(&mut self, player: PlayerId) -> Result<(), Interrupt>;
    /// Moves hand cards to the library bottom: new library = old library followed by `cards` in
    /// the order given (the LAST listed card is the bottom-most).
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn put_on_library_bottom(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
    ) -> Result<(), Interrupt>;
    /// What `player` does before a mulligan decision with cards in hand that let them do
    /// something "any time they could mulligan" (CR 103.5). Default: nothing.
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn before_mulligan(
        &mut self,
        _player: PlayerId,
        _choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        Ok(())
    }
    /// Records who plays first (this is what `TurnHost::starting_player()` reports).
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn set_starting_player(&mut self, player: PlayerId) -> Result<(), Interrupt>;
    /// Sets a player's life total.
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn set_player_life(&mut self, player: PlayerId, life: i64) -> Result<(), Interrupt>;
    /// Opening-hand cards that allow a pregame action (CR 103.6); ascending ids; empty: none.
    fn pregame_eligible(&self, player: PlayerId) -> Vec<ObjectId>;
    /// Performs the pregame actions of exactly `cards`, in the order given (CR 103.6a,
    /// CR 103.6b).
    ///
    /// # Errors
    /// Any interrupt of the host.
    fn perform_pregame_actions(
        &mut self,
        player: PlayerId,
        cards: &[ObjectId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt>;
}

/// CR 103.5c: the number of mulligans that count toward the cards to put on the bottom (and
/// toward the mulligan limit) after `taken` mulligans. In a multiplayer game (more than two
/// players) with `free_first` set, the first mulligan does not count.
#[must_use]
pub fn mulligan_to_bottom(taken: u64, player_count: usize, free_first: bool) -> u64 {
    if free_first && player_count > 2 && taken >= 1 {
        taken.saturating_sub(1)
    } else {
        taken
    }
}

/// The error of a protocol misuse or an untrusted answer.
fn procedure_error(message: &str) -> Interrupt {
    Interrupt::Error(ChoiceError::Procedure(format!("game start: {message}")))
}

/// Whether `objects` are distinct and all in `pool`.
fn distinct_subset(objects: &[ObjectId], pool: &[ObjectId]) -> bool {
    let mut seen: Vec<ObjectId> = Vec::with_capacity(objects.len());
    for o in objects {
        if !pool.contains(o) || seen.contains(o) {
            return false;
        }
        seen.push(*o);
    }
    true
}

/// CR 103.3: shuffles `player`'s library with the state's PRNG.
fn shuffle_library<H: GameStartHost + ?Sized>(
    host: &mut H,
    player: PlayerId,
) -> Result<(), Interrupt> {
    let mut lib = host.library(player);
    host.game_mut().prng_mut().shuffle(&mut lib);
    host.set_library(player, lib)
}

/// CR 103.5: the one `MULLIGAN_DECISION` request of `player`; `Ok(Some(bottom))` keeps the hand,
/// `Ok(None)` takes a mulligan. `forced` is the last mulligan (the whole hand goes to the
/// bottom, so no further mulligan): the player orders the bottom and `TakeMulligan` is rejected.
fn ask_mulligan<H: GameStartHost + ?Sized>(
    host: &mut H,
    player: PlayerId,
    taken: u64,
    to_bottom: u64,
    forced: bool,
    choices: &mut ChoiceContext<'_>,
) -> Result<Option<Vec<ObjectId>>, Interrupt> {
    host.before_decision(choices.next_request_id().get());
    if host
        .game()
        .player(player)
        .is_some_and(|p| p.designation(crate::sba::LOST_THE_GAME).is_some())
    {
        return Ok(Some(Vec::new()));
    }
    let hand = host.hand(player);
    let default_bottom: Vec<ObjectId> = hand
        .iter()
        .take(usize::try_from(to_bottom).unwrap_or(usize::MAX))
        .copied()
        .collect();
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::MulliganDecision,
        reason: ChoiceReason {
            cr: "103.5".to_owned(),
            source: None,
        },
        min: to_bottom,
        max: to_bottom,
        hidden: true,
        reveal_to: vec![player],
        default_on_timeout: ChoiceResponse::KeepHand {
            bottom: default_bottom,
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: to_bottom,
            max: to_bottom,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::MulliganDecision {
            hand: hand.clone(),
            mulligans_taken: taken,
            to_bottom,
        },
    };
    match choices.ask(request)? {
        ChoiceResponse::KeepHand { bottom } => {
            // R12: the session validated the answer; never trust it blindly anyway.
            let count = u64::try_from(bottom.len()).unwrap_or(u64::MAX);
            if count != to_bottom || !distinct_subset(&bottom, &hand) {
                return Err(procedure_error(
                    "the KEEP_HAND answer is not a valid bottom",
                ));
            }
            Ok(Some(bottom))
        }
        // CR 103.5: no mulligan once the opening hand would be zero cards (R12: reject).
        ChoiceResponse::TakeMulligan if forced => Err(procedure_error(
            "no further mulligan is allowed: the whole hand goes on the bottom",
        )),
        ChoiceResponse::TakeMulligan => Ok(None),
        _ => Err(procedure_error(
            "the mulligan answer is neither KEEP_HAND nor TAKE_MULLIGAN",
        )),
    }
}

/// CR 103.6: the one `PREGAME_ACTION` request of `player`.
fn ask_pregame<H: GameStartHost + ?Sized>(
    host: &mut H,
    player: PlayerId,
    eligible: Vec<ObjectId>,
    choices: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    host.before_decision(choices.next_request_id().get());
    let max = u64::try_from(eligible.len()).unwrap_or(u64::MAX);
    let request = PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser: player,
        choice_type: ChoiceType::PregameAction,
        reason: ChoiceReason {
            cr: "103.6".to_owned(),
            source: None,
        },
        min: 0,
        max,
        hidden: false,
        reveal_to: Vec::new(),
        default_on_timeout: ChoiceResponse::SubmitPregame {
            objects: Vec::new(),
        },
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 0,
            max,
            rule: ValidatorRule::Subset {
                candidates: eligible.clone(),
            },
        }),
        payload: ChoicePayload::PregameAction {
            eligible: eligible.clone(),
        },
    };
    let ChoiceResponse::SubmitPregame { objects } = choices.ask(request)? else {
        return Err(procedure_error("the pregame answer is not SUBMIT_PREGAME"));
    };
    if !distinct_subset(&objects, &eligible) {
        return Err(procedure_error(
            "the pregame answer is not a set of eligible cards",
        ));
    }
    if objects.is_empty() {
        return Ok(());
    }
    host.perform_pregame_actions(player, &objects, choices)
}

/// Runs the game start (REQ-FMT-001, REQ-NET-003): CR 103.1 the starting player, CR 103.3 the
/// shuffles, CR 103.4 starting life, CR 103.5 the opening hands and the London mulligan, CR
/// 103.6 the pregame actions.
///
/// # Errors
/// [`ChoiceError::Procedure`] for a game without players, an unknown
/// [`StartOptions::starting_player`] or an invalid answer; `Interrupt::Pending` while a request
/// waits for its answer; any interrupt of the host.
pub fn run_game_start<H: GameStartHost + ?Sized>(
    host: &mut H,
    options: &StartOptions,
    choices: &mut ChoiceContext<'_>,
) -> Result<StartReport, Interrupt> {
    run_from_cursor(host, options, choices, &mut None)
}

/// The game-start program counter at a decision. No hands or answers are saved here.
#[derive(Debug, Clone, Default)]
pub(crate) struct StartCursor {
    starting: Option<PlayerId>,
    order: Vec<PlayerId>,
    taken: BTreeMap<PlayerId, u64>,
    deciding: Vec<PlayerId>,
    redrawing: Vec<PlayerId>,
    pregame: usize,
}

impl fineprint_base::encode::CanonicalEncode for StartCursor {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        self.starting.encode_canonical(out);
        self.order.encode_canonical(out);
        self.taken.encode_canonical(out);
        self.deciding.encode_canonical(out);
        self.redrawing.encode_canonical(out);
        u64::try_from(self.pregame)
            .unwrap_or(u64::MAX)
            .encode_canonical(out);
    }
}

pub(crate) fn run_from_cursor<H: GameStartHost + ?Sized>(
    host: &mut H,
    options: &StartOptions,
    choices: &mut ChoiceContext<'_>,
    resume: &mut Option<StartCursor>,
) -> Result<StartReport, Interrupt> {
    let stored = host.game().turn_order().to_vec();
    let player_count = stored.len();
    let cursor = if let Some(cursor) = resume.as_mut() {
        cursor
    } else {
        resume.insert(deal(host, options, choices)?)
    };
    let starting = cursor
        .starting
        .ok_or_else(|| procedure_error("missing starting player"))?;
    // CR 103.5: mulligan rounds.
    let free_first = host.format().mulligan.free_first_mulligan_multiplayer;
    let taken = &mut cursor.taken;
    let deciding = &mut cursor.deciding;
    while !deciding.is_empty() {
        while let Some(&p) = deciding.first() {
            let taken_p = taken.get(&p).copied().unwrap_or(0);
            let c = if host.format().format_id == "short-leader" {
                taken_p.saturating_sub(1)
            } else {
                mulligan_to_bottom(taken_p, player_count, free_first)
            };
            let size = u64::from(host.starting_hand_size(p));
            let mut hand = host.hand(p);
            if c < size && usize::try_from(c).is_ok_and(|c| c < hand.len()) {
                host.before_mulligan(p, choices)?;
                hand = host.hand(p);
            }
            let hand_len = u64::try_from(hand.len()).unwrap_or(u64::MAX);
            if c >= size || c >= hand_len {
                // CR 103.5: the opening hand would be zero cards: no further mulligan; the
                // player bottoms the whole hand "in any order" (ascending ids on timeout).
                if !hand.is_empty() {
                    let ordered = ask_mulligan(host, p, taken_p, hand_len, true, choices)?;
                    let bottom = ordered.unwrap_or_default();
                    host.put_on_library_bottom(p, &bottom)?;
                }
                deciding.remove(0);
                continue;
            }
            match ask_mulligan(host, p, taken_p, c, false, choices)? {
                Some(bottom) => host.put_on_library_bottom(p, &bottom)?,
                None => cursor.redrawing.push(p),
            }
            deciding.remove(0);
        }
        // CR 103.5: all who decided to take a mulligan do so at the same time.
        cursor.redrawing.retain(|&p| {
            host.game()
                .player(p)
                .is_some_and(|s| s.designation(crate::sba::LOST_THE_GAME).is_none())
        });
        for &p in &cursor.redrawing {
            if let Some(t) = taken.get_mut(&p) {
                *t += 1;
            }
            host.return_hand_to_library(p)?;
            shuffle_library(host, p)?;
            let size = host.starting_hand_size(p);
            host.draw_cards(p, size, choices)?;
        }
        *deciding = std::mem::take(&mut cursor.redrawing);
    }

    // CR 103.5: the opening hands are those kept after the last mulligan, read before the
    // CR 103.6 pregame actions move cards (REQ-NET-003).
    let opening_hands: Vec<(PlayerId, Vec<ObjectId>)> =
        stored.iter().map(|p| (*p, host.hand(*p))).collect();

    // CR 103.6: pregame actions, starting player first.
    while let Some(&p) = cursor.order.get(cursor.pregame) {
        let eligible = host.pregame_eligible(p);
        if !eligible.is_empty() {
            ask_pregame(host, p, eligible, choices)?;
        }
        cursor.pregame += 1;
    }

    Ok(StartReport {
        starting_player: starting,
        mulligans: stored
            .iter()
            .map(|p| (*p, taken.get(p).copied().unwrap_or(0)))
            .collect(),
        opening_hands,
    })
}

/// CR 103.1-103.5. Deal only once, before the first decision.
fn deal<H: GameStartHost + ?Sized>(
    host: &mut H,
    options: &StartOptions,
    choices: &mut ChoiceContext<'_>,
) -> Result<StartCursor, Interrupt> {
    let stored: Vec<PlayerId> = host.game().turn_order().to_vec();
    if stored.is_empty() {
        return Err(procedure_error("the game has no players"));
    }
    let player_count = stored.len();

    // CR 103.1: the starting player; a seeded draw (one call) unless the option names one.
    let starting = match options.starting_player {
        Some(p) => {
            if !stored.contains(&p) {
                return Err(procedure_error("the starting player is not a player"));
            }
            p
        }
        None => {
            let bound = u64::try_from(player_count).unwrap_or(u64::MAX);
            let drawn = host.game_mut().prng_mut().next_bounded(bound);
            let index = drawn.and_then(|i| usize::try_from(i).ok());
            match index.and_then(|i| stored.get(i)) {
                Some(p) => *p,
                None => return Err(procedure_error("the starting player draw failed")),
            }
        }
    };
    let starting = crate::format::paired::primary(host.game(), starting);
    host.set_starting_player(starting)?;
    host.before_shuffle(choices)?;

    // CR 103.3: each player shuffles their deck, in stored turn order.
    for &p in &stored {
        shuffle_library(host, p)?;
    }

    // CR 103.4: starting life.
    let life = host.format().starting_life;
    for &p in &stored {
        host.set_player_life(p, life)?;
    }

    // CR 103.5: declaration order: the starting player, then the others in turn order.
    let start_index = stored.iter().position(|p| *p == starting).unwrap_or(0);
    let mut order: Vec<PlayerId> = stored[start_index..].to_vec();
    order.extend_from_slice(&stored[..start_index]);
    // CR 800.4a. A restarted game deals nothing to the players who had left.
    order.retain(|&p| {
        let seat = host.game().player(p);
        seat.is_none_or(|s| s.designation(crate::sba::LOST_THE_GAME).is_none())
    });

    for &p in &order {
        let size = host.starting_hand_size(p);
        host.draw_cards(p, size, choices)?;
    }

    Ok(StartCursor {
        starting: Some(starting),
        taken: stored.iter().map(|p| (*p, 0)).collect(),
        deciding: order.clone(),
        order,
        ..StartCursor::default()
    })
}
