// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::api` spec tests (REQ-API-001, REQ-API-002,
//! REQ-ARCH-000). Black-box: written from the work-item brief (FP-077) only.
//!
//! Each `spec_api_*.rs` file includes this file with `#[path]`. All card data is the synthetic
//! library (`test.*`, R5), compiled in with `include_str!` (no runtime file I/O); all randomness
//! comes from a literal-seeded xorshift (R3); nothing reads a clock (R7).
//!
//! Everything here drives the engine through `&mut dyn IRulesEngine` only.

#![allow(dead_code)]

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{
    ApiError, GameOver, GameOverReason, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction,
    RulesEngine, StepResult,
};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest, RequestId};
use fineprint_core::events::{GameEvent, Outcome};
use fineprint_core::format::{
    CardCatalog, CardFacts, DeckEntry, DeckSubmission, FormatConfig, TimeoutPolicy, preset,
};
use fineprint_dsl::card::{CardDefinitionDSL, SupportStatus};

// ---------------------------------------------------------------------------------------------
// Synthetic card library (read-only fixtures, compiled in).

pub const GREEN_2_2: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");
pub const RED_3_1: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_red_3_1.json");
pub const BLUE_1_3: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json");
pub const WHITE_1_1: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_white_1_1.json");
pub const BLACK_2_1: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_black_2_1.json");
pub const COLORLESS_2_2: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_colorless_2_2.json");
pub const GREEN_4_4: &str =
    include_str!("../../../tests/fixtures/cards/creatures/vanilla_green_4_4.json");
pub const LAND_GREEN: &str =
    include_str!("../../../tests/fixtures/cards/lands/mana_land_green.json");
pub const LAND_RED: &str = include_str!("../../../tests/fixtures/cards/lands/mana_land_red.json");

pub const ID_GREEN_2_2: &str = "test.vanilla_green_2_2";
pub const ID_RED_3_1: &str = "test.vanilla_red_3_1";
pub const ID_BLUE_1_3: &str = "test.vanilla_blue_1_3";
pub const ID_WHITE_1_1: &str = "test.vanilla_white_1_1";
pub const ID_BLACK_2_1: &str = "test.vanilla_black_2_1";
pub const ID_COLORLESS_2_2: &str = "test.vanilla_colorless_2_2";
pub const ID_GREEN_4_4: &str = "test.vanilla_green_4_4";
pub const ID_LAND_GREEN: &str = "test.mana_land_green";
pub const ID_LAND_RED: &str = "test.mana_land_red";

/// An id no test ever registers.
pub const ID_UNREGISTERED: &str = "test.api_never_registered";

/// Strictly loads one fixture definition.
pub fn def(json: &str) -> CardDefinitionDSL {
    CardDefinitionDSL::from_json(json.as_bytes()).expect("fixture loads")
}

/// The synthetic definitions every engine built by [`new_engine`] registers.
pub fn library() -> Vec<CardDefinitionDSL> {
    [
        GREEN_2_2,
        RED_3_1,
        BLUE_1_3,
        WHITE_1_1,
        BLACK_2_1,
        COLORLESS_2_2,
        GREEN_4_4,
        LAND_GREEN,
        LAND_RED,
    ]
    .iter()
    .map(|j| def(j))
    .collect()
}

/// A re-sealed copy of `base` under a new id with the given support status. PARTIAL copies get
/// a `known_gaps` entry.
pub fn restatus(base: &CardDefinitionDSL, id: &str, status: SupportStatus) -> CardDefinitionDSL {
    let mut d = base.clone();
    d.card_def_id = id.to_string();
    for f in &mut d.faces {
        f.name = id.to_string();
    }
    d.support_status = status;
    d.known_gaps = if status == SupportStatus::Partial {
        Some(vec!["test gap".to_string()])
    } else {
        None
    };
    let sealed = d.seal().expect("re-seal");
    sealed.verify_hash().expect("sealed copy verifies");
    sealed
}

/// A copy of `base` whose declared hash no longer matches (one hex digit changed).
pub fn tampered_hash(base: &CardDefinitionDSL) -> CardDefinitionDSL {
    let mut d = base.clone();
    let mut h: Vec<char> = d.definition_hash.chars().collect();
    let last = h.len() - 1;
    h[last] = if h[last] == '0' { '1' } else { '0' };
    d.definition_hash = h.into_iter().collect();
    assert!(d.verify_hash().is_err());
    d
}

/// A copy of `base` with a content field changed after hashing (stale hash).
pub fn tampered_content(base: &CardDefinitionDSL) -> CardDefinitionDSL {
    let mut d = base.clone();
    d.digital_only = !d.digital_only;
    assert!(d.verify_hash().is_err());
    d
}

/// A [`CardCatalog`] built from definitions, as the engine is expected to see them: support
/// status and digital-only flag from the definition; basic land = a `Basic` supertype on a
/// `Land` face.
pub struct DefCatalog(pub Vec<CardDefinitionDSL>);

impl CardCatalog for DefCatalog {
    fn card_facts(&self, card_def_id: &str) -> Option<CardFacts> {
        self.0
            .iter()
            .find(|d| d.card_def_id == card_def_id)
            .map(|d| {
                let v = serde_json::to_value(d).expect("serialize");
                let basic = v["faces"].as_array().is_some_and(|faces| {
                    faces.iter().any(|f| {
                        let has = |key: &str, word: &str| {
                            f[key]
                                .as_array()
                                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(word)))
                        };
                        has("supertypes", "Basic") && has("cardTypes", "Land")
                    })
                });
                CardFacts {
                    support_status: d.support_status,
                    digital_only: d.digital_only,
                    is_basic_land: basic,
                }
            })
    }
}

// ---------------------------------------------------------------------------------------------
// Formats, decks, match configs.

/// Main deck of seat 0: six synthetic vanilla creatures.
pub const SEAT0_DECK: [(&str, u32); 3] = [(ID_GREEN_2_2, 2), (ID_RED_3_1, 2), (ID_BLUE_1_3, 2)];
/// Main deck of seat 1: six other synthetic vanilla creatures.
pub const SEAT1_DECK: [(&str, u32); 3] =
    [(ID_WHITE_1_1, 2), (ID_BLACK_2_1, 2), (ID_COLORLESS_2_2, 2)];
/// A deck with lands (for the unsupported-operation tests): three lands and three creatures.
pub const LAND_DECK: [(&str, u32); 4] = [
    (ID_LAND_GREEN, 2),
    (ID_LAND_RED, 1),
    (ID_GREEN_2_2, 2),
    (ID_RED_3_1, 1),
];

/// Cards per tiny deck.
pub const DECK_SIZE: u32 = 6;
/// Opening hand size of the tiny format.
pub const HAND_SIZE: u32 = 3;

pub fn deck(list: &[(&str, u32)]) -> DeckSubmission {
    DeckSubmission {
        leader_colors: Default::default(),
        card_colors: Default::default(),
        sticker_sheets: Vec::new(),
        command_zone: Vec::new(),
        main: list
            .iter()
            .map(|(id, n)| DeckEntry {
                card_def_id: (*id).to_string(),
                count: *n,
            })
            .collect(),
        sideboard: Vec::new(),
    }
}

/// The tiny two-player format: a clone of the `core-duel` preset with starting hand 3, minimum
/// deck 6, no ban list, and the given timeout policy.
pub fn tiny_format(policy: TimeoutPolicy) -> FormatConfig {
    let mut f = preset("core-duel").expect("core-duel preset");
    f.format_id = "test.tiny".to_string();
    f.starting_hand_size = HAND_SIZE;
    f.deck.min_main = DECK_SIZE;
    f.deck.max_main = Some(8);
    f.deck.max_sideboard = 0;
    f.banlist_ref = None;
    f.timeout_policy = policy;
    f.check().expect("tiny format is valid");
    f
}

pub fn config_with(format: FormatConfig, decks: Vec<DeckSubmission>) -> MatchConfig {
    MatchConfig {
        format,
        decks,
        starting_player: None,
    }
}

/// The standard tiny two-player match config.
pub fn config(policy: TimeoutPolicy) -> MatchConfig {
    config_with(
        tiny_format(policy),
        vec![deck(&SEAT0_DECK), deck(&SEAT1_DECK)],
    )
}

/// The default match config (timeout policy `AutoPassThenDefaultChoice`).
pub fn cfg() -> MatchConfig {
    config(TimeoutPolicy::AutoPassThenDefaultChoice)
}

/// A fresh engine with the synthetic library registered, as a trait object.
pub fn new_engine() -> Box<dyn IRulesEngine> {
    let mut e: Box<dyn IRulesEngine> = Box::new(RulesEngine::new());
    let report = e.register_card_definitions(library());
    assert!(
        report.rejected.is_empty(),
        "the synthetic library must register cleanly"
    );
    e
}

/// `create_match` that must succeed.
pub fn start(e: &mut dyn IRulesEngine, config: MatchConfig, seed: u64) -> MatchSessionId {
    e.create_match(config, seed).expect("create_match")
}

// ---------------------------------------------------------------------------------------------
// The scripted player.

/// The scripted answer: pass priority when asked for priority; keep the hand (putting the
/// required number of cards on the bottom) on a mulligan decision; otherwise the request's own
/// default answer. Derived from the request alone.
pub fn scripted_answer(req: &PendingChoiceRequest) -> ChoiceResponse {
    match &req.payload {
        ChoicePayload::PriorityAction { can_pass: true, .. } => ChoiceResponse::PassPriority,
        ChoicePayload::MulliganDecision {
            hand, to_bottom, ..
        } => {
            let n = usize::try_from(*to_bottom).unwrap_or(usize::MAX);
            let keep = ChoiceResponse::KeepHand {
                bottom: hand.iter().take(n).copied().collect(),
            };
            if req.validate(&keep).is_ok() {
                keep
            } else {
                req.default_on_timeout.clone()
            }
        }
        _ => req.default_on_timeout.clone(),
    }
}

pub fn respond(
    e: &mut dyn IRulesEngine,
    s: MatchSessionId,
    player: PlayerId,
    request_id: RequestId,
    response: ChoiceResponse,
) -> Result<StepResult, ApiError> {
    e.submit_action(
        s,
        player,
        PlayerAction::Respond {
            request_id,
            response,
        },
    )
}

pub fn pending(e: &dyn IRulesEngine, s: MatchSessionId) -> Option<PendingChoiceRequest> {
    e.get_pending_choice(s).expect("get_pending_choice")
}

pub fn bytes(e: &dyn IRulesEngine, s: MatchSessionId) -> Vec<u8> {
    e.serialize_state(s).expect("serialize_state")
}

/// Answers the current request with the scripted answer; checks the result's `pending` equals
/// what `get_pending_choice` reports afterwards.
pub fn step(e: &mut dyn IRulesEngine, s: MatchSessionId) -> StepResult {
    let req = pending(e, s).expect("a pending choice");
    let answer = scripted_answer(&req);
    let r = respond(e, s, req.chooser, req.request_id, answer).expect("scripted answer accepted");
    assert_eq!(
        r.pending,
        pending(e, s),
        "StepResult.pending == get_pending_choice"
    );
    r
}

/// Generous step bound for one tiny game.
pub const STEP_BOUND: usize = 5_000;

/// Drives the session with the scripted players until the game ends (panics past the bound).
pub fn run_to_end(e: &mut dyn IRulesEngine, s: MatchSessionId) -> Vec<StepResult> {
    let mut out = Vec::new();
    for _ in 0..STEP_BOUND {
        let r = step(e, s);
        let done = r.game_over.is_some();
        out.push(r);
        if done {
            return out;
        }
    }
    panic!("the scripted game did not finish within {STEP_BOUND} steps");
}

/// Drives `n` scripted steps (fewer if the game ends).
pub fn run_steps(e: &mut dyn IRulesEngine, s: MatchSessionId, n: usize) -> Vec<StepResult> {
    let mut out = Vec::new();
    for _ in 0..n {
        let r = step(e, s);
        let done = r.game_over.is_some();
        out.push(r);
        if done {
            break;
        }
    }
    out
}

/// Drives scripted steps until the predicate holds for the pending request (panics past the
/// bound or at game over).
pub fn run_until(
    e: &mut dyn IRulesEngine,
    s: MatchSessionId,
    pred: impl Fn(&PendingChoiceRequest) -> bool,
) -> PendingChoiceRequest {
    for _ in 0..STEP_BOUND {
        let req = pending(e, s).expect("game still running");
        if pred(&req) {
            return req;
        }
        let r = step(e, s);
        assert!(
            r.game_over.is_none(),
            "game ended before the predicate held"
        );
    }
    panic!("predicate never held");
}

/// A comparable fingerprint of one step result (events, pending, game over).
pub fn fp(r: &StepResult) -> String {
    format!("{:?}|{:?}|{:?}", r.events, r.pending, r.game_over)
}

pub fn fps(rs: &[StepResult]) -> Vec<String> {
    rs.iter().map(fp).collect()
}

/// The two players of a match with this config and seed, ascending, found by driving an
/// identical twin session (determinism makes it the same match) until both have chosen.
pub fn players(
    e: &mut dyn IRulesEngine,
    make: impl Fn() -> MatchConfig,
    seed: u64,
) -> [PlayerId; 2] {
    let s = start(e, make(), seed);
    let mut seen: Vec<PlayerId> = Vec::new();
    for _ in 0..STEP_BOUND {
        let Some(req) = pending(e, s) else { break };
        if !seen.contains(&req.chooser) {
            seen.push(req.chooser);
        }
        if seen.len() == 2 {
            break;
        }
        let r = step(e, s);
        if let Some(g) = &r.game_over {
            for p in g.winners.iter().chain(g.losers.iter()) {
                if !seen.contains(p) {
                    seen.push(*p);
                }
            }
            break;
        }
    }
    assert_eq!(seen.len(), 2, "two distinct players must appear");
    seen.sort();
    [seen[0], seen[1]]
}

pub fn other(ps: [PlayerId; 2], p: PlayerId) -> PlayerId {
    if ps[0] == p { ps[1] } else { ps[0] }
}

/// A player id that is not in the match.
pub fn stranger(ps: [PlayerId; 2]) -> PlayerId {
    let mut raw = 9_999u64;
    while ps.iter().any(|p| p.get() == raw) {
        raw += 1;
    }
    PlayerId::new(raw)
}

/// A session id that does not exist in `e`.
pub fn unknown_session() -> MatchSessionId {
    MatchSessionId(u64::MAX - 7)
}

pub fn over(r: &StepResult) -> &GameOver {
    r.game_over.as_ref().expect("game over")
}

pub fn is_reason(g: &GameOver, want: &str) -> bool {
    matches!(
        (&g.reason, want),
        (GameOverReason::Concede, "Concede")
            | (GameOverReason::Timeout, "Timeout")
            | (GameOverReason::StateBasedAction, "StateBasedAction")
    )
}

/// Asserts a two-player game over: exactly `winner` wins and exactly `loser` loses, for the
/// named reason, and nothing is pending.
pub fn assert_over(r: &StepResult, winner: PlayerId, loser: PlayerId, reason: &str) {
    let g = over(r);
    assert_eq!(g.winners, vec![winner], "winners");
    assert_eq!(g.losers, vec![loser], "losers");
    assert!(
        is_reason(g, reason),
        "reason {:?}, wanted {reason}",
        g.reason
    );
    assert!(r.pending.is_none(), "nothing pending after game over");
}

/// Asserts every game-affecting call is now refused with `ApiError::GameOver`, and that
/// `get_pending_choice` is `Ok(None)`.
pub fn assert_finished(e: &mut dyn IRulesEngine, s: MatchSessionId, ps: [PlayerId; 2]) {
    assert!(matches!(e.get_pending_choice(s), Ok(None)));
    let before = bytes(e, s);
    for p in ps {
        assert!(matches!(e.concede(s, p), Err(ApiError::GameOver)));
        assert!(matches!(e.submit_timeout(s, p), Err(ApiError::GameOver)));
        for id in [0u64, 1, 2, 1_000] {
            assert!(matches!(
                respond(e, s, p, RequestId::new(id), ChoiceResponse::PassPriority),
                Err(ApiError::GameOver)
            ));
        }
    }
    assert_eq!(bytes(e, s), before, "refused calls change nothing");
}

// ---------------------------------------------------------------------------------------------
// Event helpers.

/// Successful draws (a `Draw` event that moved a card) per player in `rs`, and the player of
/// the last successful draw.
pub fn draws(rs: &[StepResult], ps: [PlayerId; 2]) -> ([u64; 2], Option<PlayerId>) {
    let mut n = [0u64; 2];
    let mut last = None;
    for r in rs {
        for ev in &r.events {
            if let GameEvent::Draw { player } = ev.instance.event()
                && matches!(ev.outcome, Outcome::ZoneChange(_))
            {
                let i = usize::from(*player == ps[1]);
                n[i] += 1;
                last = Some(*player);
            }
        }
    }
    (n, last)
}

/// The active player of the last turn that began in `rs`, if any `TurnBegins` was emitted.
pub fn last_turn_player(rs: &[StepResult]) -> Option<PlayerId> {
    let mut last = None;
    for r in rs {
        for ev in &r.events {
            if let GameEvent::TurnBegins { player } = ev.instance.event() {
                last = Some(*player);
            }
        }
    }
    last
}

/// Number of `TurnBegins` events in `rs`.
pub fn turns(rs: &[StepResult]) -> usize {
    rs.iter()
        .flat_map(|r| r.events.iter())
        .filter(|ev| matches!(ev.instance.event(), GameEvent::TurnBegins { .. }))
        .count()
}

/// Asserts the properties of a finished scripted keep-and-pass game (REQ-API-001,
/// REQ-API-002): one winner, one loser, reason SBA, nothing pending, the loser is the player
/// who had to draw from an empty library.
pub fn assert_scripted_finish(rs: &[StepResult], ps: [PlayerId; 2]) {
    let last = rs.last().expect("at least one step");
    let g = over(last);
    assert_eq!(g.winners.len(), 1, "exactly one winner");
    assert_eq!(g.losers.len(), 1, "exactly one loser");
    let (w, l) = (g.winners[0], g.losers[0]);
    assert!(ps.contains(&w) && ps.contains(&l) && w != l);
    assert!(
        is_reason(g, "StateBasedAction"),
        "drawing from an empty library ends the game through an SBA, got {:?}",
        g.reason
    );
    assert!(last.pending.is_none());
    // Only the last step ends the game.
    for r in &rs[..rs.len() - 1] {
        assert!(r.game_over.is_none());
    }
    // The step that ended the game moved it forward (a new turn, the draw step): non-empty.
    assert!(!last.events.is_empty(), "the final step emits events");
    let t = turns(rs);
    assert!(t >= 2, "a game to decking spans several turns, saw {t}");
    let changing = rs.iter().filter(|r| !r.events.is_empty()).count();
    assert!(
        changing >= t,
        "every turn change is reported in some step's events"
    );
    // The loser decked: the game ended in the loser's own turn ...
    assert_eq!(
        last_turn_player(rs),
        Some(l),
        "the game ends in the loser's turn"
    );
    // ... both players drew their whole library the same number of times (no mulligans) ...
    let (n, last_draw) = draws(rs, ps);
    assert_eq!(n[0], n[1], "both libraries were emptied by draws: {n:?}");
    assert!(n[0] >= 1);
    // ... and the last card drawn from a library was the winner's: the loser drew next, from an
    // empty library.
    assert_eq!(
        last_draw,
        Some(w),
        "the last successful draw is the winner's"
    );
}

// ---------------------------------------------------------------------------------------------
// Deterministic PRNG for property loops (R3: literal seeds only).

pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }
    pub fn flip(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next_u64() >> 24) as u8).collect()
    }
    pub fn object(&mut self, known: &[ObjectId]) -> ObjectId {
        if !known.is_empty() && self.flip() {
            known[usize::try_from(self.below(known.len() as u64)).unwrap_or(0)]
        } else {
            ObjectId::new(self.below(200))
        }
    }
}

/// Every object id a request mentions (hand cards, candidates, actions), for fuzzing with
/// plausible ids.
pub fn request_objects(req: &PendingChoiceRequest) -> Vec<ObjectId> {
    let mut out = Vec::new();
    match &req.payload {
        ChoicePayload::MulliganDecision { hand, .. } => out.extend(hand.iter().copied()),
        ChoicePayload::PriorityAction { actions, .. } => {
            for a in actions {
                match a {
                    ChoiceResponse::PlayLand { object, .. }
                    | ChoiceResponse::InitiateCast { object, .. }
                    | ChoiceResponse::Activate { object, .. }
                    | ChoiceResponse::SpecialAction { object, .. } => out.push(*object),
                    _ => {}
                }
            }
        }
        ChoicePayload::SelectObjectsFromZone { candidates } => {
            out.extend(candidates.iter().copied());
        }
        ChoicePayload::PregameAction { eligible } => out.extend(eligible.iter().copied()),
        _ => {}
    }
    out
}

/// An arbitrary (mostly ill-formed) response built from the PRNG.
pub fn arbitrary_response(rng: &mut Rng, known: &[ObjectId]) -> ChoiceResponse {
    use fineprint_core::choice::ChoiceValue;
    match rng.below(22) {
        0 => ChoiceResponse::PassPriority,
        1 => ChoiceResponse::PlayLand {
            object: rng.object(known),
            face_index: rng.below(3) as u32,
        },
        2 => ChoiceResponse::InitiateCast {
            object: rng.object(known),
            face_index: rng.below(3) as u32,
            cast_mode: ["NORMAL", "", "test.mode"][rng.below(3) as usize].to_string(),
        },
        3 => ChoiceResponse::Activate {
            object: rng.object(known),
            ability_id: ["a0", "a1", ""][rng.below(3) as usize].to_string(),
        },
        4 => ChoiceResponse::SpecialAction {
            kind: ["TURN_FACE_UP", "", "test.kind"][rng.below(3) as usize].to_string(),
            object: rng.object(known),
        },
        5 => ChoiceResponse::SelectModes {
            modes: (0..rng.below(4)).map(|_| rng.below(5) as u32).collect(),
        },
        6 => ChoiceResponse::DeclineOptionalPayment,
        7 => ChoiceResponse::CancelAndRollback,
        8 => ChoiceResponse::OrderTriggers {
            order: (0..rng.below(4)).map(|_| rng.below(5) as u32).collect(),
        },
        9 => ChoiceResponse::Yes,
        10 => ChoiceResponse::No,
        11 => ChoiceResponse::SelectReplacement {
            index: rng.below(4) as u32,
        },
        12 => ChoiceResponse::SubmitObjectSelection {
            objects: (0..rng.below(5)).map(|_| rng.object(known)).collect(),
        },
        13 => ChoiceResponse::SubmitPlayer {
            player: PlayerId::new(rng.below(5)),
        },
        14 => ChoiceResponse::SubmitChoiceValue {
            value: if rng.flip() {
                ChoiceValue::Number(rng.next_u64() as i64)
            } else {
                ChoiceValue::Text("test.value".to_string())
            },
        },
        15 => ChoiceResponse::SubmitCardName {
            name: "test.name".to_string(),
        },
        16 => ChoiceResponse::SubmitSet {
            objects: (0..rng.below(4)).map(|_| rng.object(known)).collect(),
        },
        17 => ChoiceResponse::Accept,
        18 => ChoiceResponse::Shorten {
            at_index: rng.below(5),
        },
        19 => ChoiceResponse::KeepHand {
            bottom: (0..rng.below(4)).map(|_| rng.object(known)).collect(),
        },
        20 => ChoiceResponse::TakeMulligan,
        _ => ChoiceResponse::SubmitPregame {
            objects: (0..rng.below(3)).map(|_| rng.object(known)).collect(),
        },
    }
}

/// Compile-time check that `ApiError` is a standard error with `Display`.
pub fn assert_std_error<E: std::error::Error + std::fmt::Display>() {}
