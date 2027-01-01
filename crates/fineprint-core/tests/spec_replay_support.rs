// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared helpers for the `fineprint_core::replay` spec tests (REQ-API-005). Black-box: written
//! from the work-item brief (FP-081) only.
//!
//! Each `spec_replay_*.rs` file includes this file with `#[path]`. All card data is the
//! synthetic library (`test.*`, R5), compiled in with `include_bytes!`; all randomness comes from
//! a literal-seeded xorshift (R3); nothing reads a clock (R7).

#![allow(dead_code, unused_imports)]

use fineprint_base::hash::sha256;
use fineprint_base::ids::PlayerId;
use fineprint_core::api::{
    ApiError, CardDatabaseArtifact, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction,
    RulesEngine, StepResult,
};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest, RequestId};
use fineprint_core::format::{DeckEntry, DeckSubmission, FormatConfig, TimeoutPolicy, preset};
use fineprint_core::replay::{
    ReplayAction, ReplayError, ReplayLog, ReplayRecorder, load_replay_log,
};
use fineprint_dsl::card::CardDefinitionDSL;

// ---------------------------------------------------------------------------------------------
// Synthetic card library (read-only fixtures, compiled in).

pub const GREEN_2_2: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json");
pub const RED_3_1: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_red_3_1.json");
pub const BLUE_1_3: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_blue_1_3.json");
pub const WHITE_1_1: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_white_1_1.json");
pub const BLACK_2_1: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_black_2_1.json");
pub const COLORLESS_2_2: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_colorless_2_2.json");
pub const GREEN_4_4: &[u8] =
    include_bytes!("../../../tests/fixtures/cards/creatures/vanilla_green_4_4.json");

pub const ID_GREEN_2_2: &str = "test.vanilla_green_2_2";
pub const ID_RED_3_1: &str = "test.vanilla_red_3_1";
pub const ID_BLUE_1_3: &str = "test.vanilla_blue_1_3";
pub const ID_WHITE_1_1: &str = "test.vanilla_white_1_1";
pub const ID_BLACK_2_1: &str = "test.vanilla_black_2_1";
pub const ID_COLORLESS_2_2: &str = "test.vanilla_colorless_2_2";
pub const ID_GREEN_4_4: &str = "test.vanilla_green_4_4";

/// The raw JSON of every library card.
pub const LIBRARY_JSON: [&[u8]; 7] = [
    GREEN_2_2,
    RED_3_1,
    BLUE_1_3,
    WHITE_1_1,
    BLACK_2_1,
    COLORLESS_2_2,
    GREEN_4_4,
];

pub fn def(json: &[u8]) -> CardDefinitionDSL {
    CardDefinitionDSL::from_json(json).expect("fixture loads")
}

/// The synthetic definitions every helper engine registers.
pub fn library() -> Vec<CardDefinitionDSL> {
    LIBRARY_JSON.iter().map(|j| def(j)).collect()
}

/// A re-sealed copy of `d` whose first face is renamed: same `card_def_id`, different content,
/// therefore a different `definition_hash`.
pub fn renamed(d: &CardDefinitionDSL) -> CardDefinitionDSL {
    let mut c = d.clone();
    c.faces[0].name = "test.renamed_face".to_string();
    let sealed = c.seal().expect("re-seal");
    assert_ne!(sealed.definition_hash, d.definition_hash);
    assert_eq!(sealed.card_def_id, d.card_def_id);
    sealed
}

/// The definition with this id.
pub fn by_id<'a>(defs: &'a [CardDefinitionDSL], id: &str) -> &'a CardDefinitionDSL {
    defs.iter()
        .find(|d| d.card_def_id == id)
        .expect("id in library")
}

// ---------------------------------------------------------------------------------------------
// Formats, decks, configs.

pub const SEAT0_DECK: [(&str, u32); 3] = [(ID_GREEN_2_2, 2), (ID_RED_3_1, 2), (ID_BLUE_1_3, 2)];
pub const SEAT1_DECK: [(&str, u32); 3] =
    [(ID_WHITE_1_1, 2), (ID_BLACK_2_1, 2), (ID_COLORLESS_2_2, 2)];
pub const DECK_SIZE: u32 = 6;
pub const HAND_SIZE: u32 = 3;

pub const P1: PlayerId = PlayerId::new(1);
pub const P2: PlayerId = PlayerId::new(2);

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

/// The tiny two-seat format: the `core-duel` preset with a small hand and deck, no ban list.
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

pub fn config(policy: TimeoutPolicy) -> MatchConfig {
    config_with(
        tiny_format(policy),
        vec![deck(&SEAT0_DECK), deck(&SEAT1_DECK)],
    )
}

pub fn cfg() -> MatchConfig {
    config(TimeoutPolicy::AutoPassThenDefaultChoice)
}

/// The ids of every card in the standard decks, ascending.
pub fn deck_ids() -> Vec<String> {
    let mut v: Vec<String> = SEAT0_DECK
        .iter()
        .chain(SEAT1_DECK.iter())
        .map(|(i, _)| (*i).to_string())
        .collect();
    v.sort();
    v.dedup();
    v
}

// ---------------------------------------------------------------------------------------------
// Engines.

/// An engine with nothing registered.
pub fn empty_engine() -> RulesEngine {
    RulesEngine::new()
}

/// A bare engine with the library registered.
pub fn bare_engine() -> RulesEngine {
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(library());
    assert!(r.rejected.is_empty());
    e
}

/// A recorder with the library registered THROUGH it.
pub fn recorder() -> ReplayRecorder<RulesEngine> {
    let mut r = ReplayRecorder::new(RulesEngine::new());
    let rep = r.register_card_definitions(library());
    assert!(rep.rejected.is_empty());
    r
}

// ---------------------------------------------------------------------------------------------
// The scripted player.

/// Pass priority when asked; keep the hand on a mulligan decision; otherwise the request's own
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

/// The omniscient `state_hash` of the live session.
pub fn live_hash(e: &dyn IRulesEngine, s: MatchSessionId) -> String {
    e.get_omniscient_state(s).expect("omniscient").state_hash
}

/// One step of a scripted game.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    /// Answer the pending request with the scripted answer.
    Answer,
    /// `concede` for this player.
    Concede(PlayerId),
    /// `submit_timeout` for whoever has the pending choice.
    TimeoutChooser,
}

/// A recorded game and everything observed live while it was played.
pub struct Played {
    pub rec: ReplayRecorder<RulesEngine>,
    pub session: MatchSessionId,
    pub results: Vec<StepResult>,
    /// `hashes[i]`: omniscient hash after `i` accepted calls (0: right after `create_match`).
    pub hashes: Vec<String>,
    /// `pendings[i]`: pending choice after `i` accepted calls.
    pub pendings: Vec<Option<PendingChoiceRequest>>,
    pub log: ReplayLog,
}

/// Bound for one tiny game.
pub const STEP_BOUND: usize = 5_000;

/// Plays `steps` on a recorder, then (when `to_end`) keeps answering until the game is over.
pub fn play_with(config: MatchConfig, seed: u64, steps: &[Step], to_end: bool) -> Played {
    let mut rec = recorder();
    let s = rec.create_match(config, seed).expect("create_match");
    let mut results = Vec::new();
    let mut hashes = vec![live_hash(&rec, s)];
    let mut pendings = vec![pending(&rec, s)];
    let mut one = |rec: &mut ReplayRecorder<RulesEngine>, step: Step| -> bool {
        let Some(req) = pending(rec, s) else {
            return false;
        };
        let r = match step {
            Step::Answer => respond(rec, s, req.chooser, req.request_id, scripted_answer(&req)),
            Step::Concede(p) => rec.concede(s, p),
            Step::TimeoutChooser => rec.submit_timeout(s, req.chooser),
        }
        .expect("scripted call accepted");
        hashes.push(live_hash(rec, s));
        pendings.push(pending(rec, s));
        let done = r.game_over.is_some();
        results.push(r);
        !done
    };
    let mut alive = true;
    for st in steps {
        if !alive {
            break;
        }
        alive = one(&mut rec, *st);
    }
    if to_end {
        let mut n = 0;
        while alive {
            alive = one(&mut rec, Step::Answer);
            n += 1;
            assert!(n < STEP_BOUND, "scripted game did not finish");
        }
    }
    let log = rec.export_replay_log(s).expect("export");
    Played {
        rec,
        session: s,
        results,
        hashes,
        pendings,
        log,
    }
}

/// A complete scripted game (to game over) with the default config.
pub fn play_full(seed: u64) -> Played {
    play_with(cfg(), seed, &[], true)
}

/// A short scripted game of `n` answers with the default config.
pub fn play_short(seed: u64, n: usize) -> Played {
    play_with(cfg(), seed, &vec![Step::Answer; n], false)
}

// ---------------------------------------------------------------------------------------------
// Hashes and hand-crafted files.

/// The expected `format_hash`, computed independently of the engine (REQ-API-005).
pub fn expected_format_hash(format: &FormatConfig) -> String {
    let json = serde_json::to_vec(format).expect("serialize format");
    let canon = fineprint_dsl::canonical::canonicalize(&json).expect("canonicalize");
    format!("sha256:{}", sha256(&canon).to_hex())
}

pub fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn is_state_hash(s: &str) -> bool {
    s.strip_prefix("0x").is_some_and(is_hex64)
}

pub fn is_format_hash(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(is_hex64)
}

/// Appends the SHA-256 trailer to a body.
pub fn seal_body(mut body: Vec<u8>) -> Vec<u8> {
    let d = sha256(&body);
    body.extend_from_slice(d.as_bytes());
    body
}

/// The MessagePack body (trailer removed) of an encoded log, as a JSON tree.
pub fn body_value(encoded: &[u8]) -> serde_json::Value {
    let body = &encoded[..encoded.len() - 32];
    rmp_serde::from_slice(body).expect("body is MessagePack")
}

/// Serializes a JSON tree as a named-map MessagePack body and seals it.
pub fn seal_value(v: &serde_json::Value) -> Vec<u8> {
    seal_body(rmp_serde::to_vec_named(v).expect("to msgpack"))
}

/// Applies `edit` to the body tree of `encoded` and re-seals.
pub fn edited(encoded: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut v = body_value(encoded);
    edit(&mut v);
    seal_value(&v)
}

pub fn is_malformed(r: &Result<ReplayLog, ReplayError>) -> bool {
    matches!(r, Err(ReplayError::Malformed(_)))
}

// ---------------------------------------------------------------------------------------------
// Deterministic PRNG (R3: literal seeds only).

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
    pub fn idx(&mut self, n: usize) -> usize {
        usize::try_from(self.below(n as u64)).unwrap_or(0)
    }
    pub fn flip(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| (self.next_u64() >> 24) as u8).collect()
    }
}

/// Compile-time check that `E` is a standard error with `Display`.
pub fn assert_std_error<E: std::error::Error + std::fmt::Display>() {}

/// A session id no engine has issued.
pub fn unknown_session() -> MatchSessionId {
    MatchSessionId(u64::MAX - 7)
}

/// A copy of `base` whose declared hash no longer matches its content (one hex digit changed).
pub fn tampered_hash(base: &CardDefinitionDSL) -> CardDefinitionDSL {
    let mut d = base.clone();
    let mut h: Vec<char> = d.definition_hash.chars().collect();
    let last = h.len() - 1;
    h[last] = if h[last] == '0' { '1' } else { '0' };
    d.definition_hash = h.into_iter().collect();
    assert!(d.verify_hash().is_err());
    d
}
