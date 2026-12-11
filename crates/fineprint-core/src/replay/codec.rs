// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The `.fpreplay` codec (REQ-API-005, R12): MessagePack body + SHA-256 trailer.
//!
//! The wire types mirror the public types with raw `u64` ids. The `ChoiceResponse` mirror
//! ([`ResponseWire`]) has the spelling of the session envelope's answer mirror in `api/wire.rs`
//! (a deliberate duplicate: that one is private to `api`).

use std::collections::BTreeMap;
use std::io::Cursor;

use fineprint_base::hash::sha256;
use fineprint_base::ids::{ObjectId, PlayerId};
use serde::{Deserialize, Deserializer, Serialize};

use super::types::{ReplayAction, ReplayError, ReplayHeader, ReplayLog};
use super::{FORMAT_VERSION, MAGIC, MAX_ACTIONS, MAX_REPLAY_BYTES};
use crate::choice::{ChoiceResponse, ChoiceTarget, ChoiceValue, RequestId};
use crate::format::{DeckSubmission, FormatConfig};

/// The length of the SHA-256 trailer.
pub(super) const DIGEST_LEN: usize = 32;

/// The deepest MessagePack nesting the decoder follows (the schema needs far fewer levels);
/// deeper input is refused before it can exhaust the stack (R12).
const MAX_DEPTH: usize = 32;

/// Reads a member that must be present even though its type is an `Option` (serde would
/// otherwise accept a missing `Option` member as `None`).
fn required<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d)
}

/// The body of a replay file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LogWire {
    magic: String,
    format_version: u32,
    header: HeaderWire,
    seed: u64,
    decks: Vec<DeckSubmission>,
    #[serde(deserialize_with = "required")]
    starting_player: Option<u64>,
    actions: Vec<ActionWire>,
    state_hashes: Vec<String>,
}

/// The header on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HeaderWire {
    engine_version: String,
    rules_baseline: String,
    dsl_schema_version: String,
    prng_algorithm_id: String,
    format: FormatConfig,
    format_hash: String,
    definition_hashes: BTreeMap<String, String>,
    sandboxed: bool,
}

/// One action on the wire (externally tagged).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum ActionWire {
    #[serde(rename_all = "camelCase")]
    Respond {
        player: u64,
        request_id: u64,
        response: ResponseWire,
    },
    Concede {
        player: u64,
    },
    Timeout {
        player: u64,
    },
}

/// The first members of a body, read before the full decode so a future version with another
/// schema is reported as a version problem.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Probe {
    magic: String,
    #[serde(default)]
    format_version: Option<u32>,
}

/// A choice target on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum TargetWire {
    Player(u64),
    Object(u64),
}

impl From<&ChoiceTarget> for TargetWire {
    fn from(t: &ChoiceTarget) -> TargetWire {
        match t {
            ChoiceTarget::Player(p) => TargetWire::Player(p.get()),
            ChoiceTarget::Object(o) => TargetWire::Object(o.get()),
        }
    }
}

impl From<TargetWire> for ChoiceTarget {
    fn from(t: TargetWire) -> ChoiceTarget {
        match t {
            TargetWire::Player(p) => ChoiceTarget::Player(PlayerId::new(p)),
            TargetWire::Object(o) => ChoiceTarget::Object(ObjectId::new(o)),
        }
    }
}

/// A chosen value on the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum ValueWire {
    Number(i64),
    Text(String),
}

/// A [`ChoiceResponse`] on the wire, ids as raw `u64` (the spelling of `api/wire.rs`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum ResponseWire {
    PassPriority,
    #[serde(rename_all = "camelCase")]
    PlayLand {
        object: u64,
        face_index: u32,
    },
    #[serde(rename_all = "camelCase")]
    InitiateCast {
        object: u64,
        face_index: u32,
        cast_mode: String,
    },
    #[serde(rename_all = "camelCase")]
    Activate {
        object: u64,
        ability_id: String,
    },
    SpecialAction {
        kind: String,
        object: u64,
    },
    SelectModes {
        modes: Vec<u32>,
    },
    #[serde(rename_all = "camelCase")]
    ConfigureCosts {
        #[serde(deserialize_with = "required")]
        alternative: Option<u32>,
        additional: Vec<u32>,
        #[serde(deserialize_with = "required")]
        x: Option<u64>,
        symbol_options: Vec<u32>,
        #[serde(deserialize_with = "required")]
        harmonize: Option<u64>,
    },
    SelectTargets {
        targets: Vec<Vec<TargetWire>>,
    },
    SubmitDivision {
        assignments: Vec<(TargetWire, u64)>,
    },
    #[serde(rename_all = "camelCase")]
    PayCosts {
        auto_pay: bool,
        methods: Vec<(u32, Vec<u64>)>,
        mana_abilities: Vec<(u64, String)>,
    },
    DeclineOptionalPayment,
    CancelAndRollback,
    SubmitAttackers {
        attacks: Vec<(u64, TargetWire)>,
    },
    SubmitBlockers {
        blocks: Vec<(u64, Vec<u64>)>,
    },
    OrderTriggers {
        order: Vec<u32>,
    },
    Yes,
    No,
    SelectReplacement {
        index: u32,
    },
    SubmitObjectSelection {
        objects: Vec<u64>,
    },
    SubmitOrdering {
        top: Vec<u64>,
        bottom: Vec<u64>,
        graveyard: Vec<u64>,
    },
    SubmitPlayer {
        player: u64,
    },
    SubmitChoiceValue {
        value: ValueWire,
    },
    SubmitCardName {
        name: String,
    },
    SubmitSet {
        objects: Vec<u64>,
    },
    Accept,
    #[serde(rename_all = "camelCase")]
    Shorten {
        at_index: u64,
    },
    KeepHand {
        bottom: Vec<u64>,
    },
    TakeMulligan,
    SubmitPregame {
        objects: Vec<u64>,
    },
}

fn raw(objects: &[ObjectId]) -> Vec<u64> {
    objects.iter().map(|o| o.get()).collect()
}

fn ids(raw: Vec<u64>) -> Vec<ObjectId> {
    raw.into_iter().map(ObjectId::new).collect()
}

impl From<&ChoiceResponse> for ResponseWire {
    #[allow(clippy::too_many_lines)]
    fn from(r: &ChoiceResponse) -> ResponseWire {
        match r {
            ChoiceResponse::PassPriority => ResponseWire::PassPriority,
            ChoiceResponse::PlayLand { object, face_index } => ResponseWire::PlayLand {
                object: object.get(),
                face_index: *face_index,
            },
            ChoiceResponse::InitiateCast {
                object,
                face_index,
                cast_mode,
            } => ResponseWire::InitiateCast {
                object: object.get(),
                face_index: *face_index,
                cast_mode: cast_mode.clone(),
            },
            ChoiceResponse::Activate { object, ability_id } => ResponseWire::Activate {
                object: object.get(),
                ability_id: ability_id.clone(),
            },
            ChoiceResponse::SpecialAction { kind, object } => ResponseWire::SpecialAction {
                kind: kind.clone(),
                object: object.get(),
            },
            ChoiceResponse::SelectModes { modes } => ResponseWire::SelectModes {
                modes: modes.clone(),
            },
            ChoiceResponse::ConfigureCosts {
                alternative,
                additional,
                x,
                symbol_options,
                harmonize,
            } => ResponseWire::ConfigureCosts {
                alternative: *alternative,
                additional: additional.clone(),
                x: *x,
                symbol_options: symbol_options.clone(),
                harmonize: harmonize.map(ObjectId::get),
            },
            ChoiceResponse::SelectTargets { targets } => ResponseWire::SelectTargets {
                targets: targets
                    .iter()
                    .map(|slot| slot.iter().map(TargetWire::from).collect())
                    .collect(),
            },
            ChoiceResponse::SubmitDivision { assignments } => ResponseWire::SubmitDivision {
                assignments: assignments
                    .iter()
                    .map(|(t, n)| (TargetWire::from(t), *n))
                    .collect(),
            },
            ChoiceResponse::PayCosts {
                auto_pay,
                methods,
                mana_abilities,
            } => ResponseWire::PayCosts {
                auto_pay: *auto_pay,
                methods: methods.iter().map(|(i, o)| (*i, raw(o))).collect(),
                mana_abilities: mana_abilities
                    .iter()
                    .map(|(o, a)| (o.get(), a.clone()))
                    .collect(),
            },
            ChoiceResponse::DeclineOptionalPayment => ResponseWire::DeclineOptionalPayment,
            ChoiceResponse::CancelAndRollback => ResponseWire::CancelAndRollback,
            ChoiceResponse::SubmitAttackers { attacks } => ResponseWire::SubmitAttackers {
                attacks: attacks
                    .iter()
                    .map(|(o, t)| (o.get(), TargetWire::from(t)))
                    .collect(),
            },
            ChoiceResponse::SubmitBlockers { blocks } => ResponseWire::SubmitBlockers {
                blocks: blocks.iter().map(|(o, a)| (o.get(), raw(a))).collect(),
            },
            ChoiceResponse::OrderTriggers { order } => ResponseWire::OrderTriggers {
                order: order.clone(),
            },
            ChoiceResponse::Yes => ResponseWire::Yes,
            ChoiceResponse::No => ResponseWire::No,
            ChoiceResponse::SelectReplacement { index } => {
                ResponseWire::SelectReplacement { index: *index }
            }
            ChoiceResponse::SubmitObjectSelection { objects } => {
                ResponseWire::SubmitObjectSelection {
                    objects: raw(objects),
                }
            }
            ChoiceResponse::SubmitOrdering {
                top,
                bottom,
                graveyard,
            } => ResponseWire::SubmitOrdering {
                top: raw(top),
                bottom: raw(bottom),
                graveyard: raw(graveyard),
            },
            ChoiceResponse::SubmitPlayer { player } => ResponseWire::SubmitPlayer {
                player: player.get(),
            },
            ChoiceResponse::SubmitChoiceValue { value } => ResponseWire::SubmitChoiceValue {
                value: match value {
                    ChoiceValue::Number(n) => ValueWire::Number(*n),
                    ChoiceValue::Text(t) => ValueWire::Text(t.clone()),
                },
            },
            ChoiceResponse::SubmitCardName { name } => {
                ResponseWire::SubmitCardName { name: name.clone() }
            }
            ChoiceResponse::SubmitSet { objects } => ResponseWire::SubmitSet {
                objects: raw(objects),
            },
            ChoiceResponse::Accept => ResponseWire::Accept,
            ChoiceResponse::Shorten { at_index } => ResponseWire::Shorten {
                at_index: *at_index,
            },
            ChoiceResponse::KeepHand { bottom } => ResponseWire::KeepHand {
                bottom: raw(bottom),
            },
            ChoiceResponse::TakeMulligan => ResponseWire::TakeMulligan,
            ChoiceResponse::SubmitPregame { objects } => ResponseWire::SubmitPregame {
                objects: raw(objects),
            },
        }
    }
}

impl From<ResponseWire> for ChoiceResponse {
    #[allow(clippy::too_many_lines)]
    fn from(w: ResponseWire) -> ChoiceResponse {
        match w {
            ResponseWire::PassPriority => ChoiceResponse::PassPriority,
            ResponseWire::PlayLand { object, face_index } => ChoiceResponse::PlayLand {
                object: ObjectId::new(object),
                face_index,
            },
            ResponseWire::InitiateCast {
                object,
                face_index,
                cast_mode,
            } => ChoiceResponse::InitiateCast {
                object: ObjectId::new(object),
                face_index,
                cast_mode,
            },
            ResponseWire::Activate { object, ability_id } => ChoiceResponse::Activate {
                object: ObjectId::new(object),
                ability_id,
            },
            ResponseWire::SpecialAction { kind, object } => ChoiceResponse::SpecialAction {
                kind,
                object: ObjectId::new(object),
            },
            ResponseWire::SelectModes { modes } => ChoiceResponse::SelectModes { modes },
            ResponseWire::ConfigureCosts {
                alternative,
                additional,
                x,
                symbol_options,
                harmonize,
            } => ChoiceResponse::ConfigureCosts {
                alternative,
                additional,
                x,
                symbol_options,
                harmonize: harmonize.map(ObjectId::new),
            },
            ResponseWire::SelectTargets { targets } => ChoiceResponse::SelectTargets {
                targets: targets
                    .into_iter()
                    .map(|slot| slot.into_iter().map(ChoiceTarget::from).collect())
                    .collect(),
            },
            ResponseWire::SubmitDivision { assignments } => ChoiceResponse::SubmitDivision {
                assignments: assignments
                    .into_iter()
                    .map(|(t, n)| (ChoiceTarget::from(t), n))
                    .collect(),
            },
            ResponseWire::PayCosts {
                auto_pay,
                methods,
                mana_abilities,
            } => ChoiceResponse::PayCosts {
                auto_pay,
                methods: methods.into_iter().map(|(i, o)| (i, ids(o))).collect(),
                mana_abilities: mana_abilities
                    .into_iter()
                    .map(|(o, a)| (ObjectId::new(o), a))
                    .collect(),
            },
            ResponseWire::DeclineOptionalPayment => ChoiceResponse::DeclineOptionalPayment,
            ResponseWire::CancelAndRollback => ChoiceResponse::CancelAndRollback,
            ResponseWire::SubmitAttackers { attacks } => ChoiceResponse::SubmitAttackers {
                attacks: attacks
                    .into_iter()
                    .map(|(o, t)| (ObjectId::new(o), ChoiceTarget::from(t)))
                    .collect(),
            },
            ResponseWire::SubmitBlockers { blocks } => ChoiceResponse::SubmitBlockers {
                blocks: blocks
                    .into_iter()
                    .map(|(o, a)| (ObjectId::new(o), ids(a)))
                    .collect(),
            },
            ResponseWire::OrderTriggers { order } => ChoiceResponse::OrderTriggers { order },
            ResponseWire::Yes => ChoiceResponse::Yes,
            ResponseWire::No => ChoiceResponse::No,
            ResponseWire::SelectReplacement { index } => {
                ChoiceResponse::SelectReplacement { index }
            }
            ResponseWire::SubmitObjectSelection { objects } => {
                ChoiceResponse::SubmitObjectSelection {
                    objects: ids(objects),
                }
            }
            ResponseWire::SubmitOrdering {
                top,
                bottom,
                graveyard,
            } => ChoiceResponse::SubmitOrdering {
                top: ids(top),
                bottom: ids(bottom),
                graveyard: ids(graveyard),
            },
            ResponseWire::SubmitPlayer { player } => ChoiceResponse::SubmitPlayer {
                player: PlayerId::new(player),
            },
            ResponseWire::SubmitChoiceValue { value } => ChoiceResponse::SubmitChoiceValue {
                value: match value {
                    ValueWire::Number(n) => ChoiceValue::Number(n),
                    ValueWire::Text(t) => ChoiceValue::Text(t),
                },
            },
            ResponseWire::SubmitCardName { name } => ChoiceResponse::SubmitCardName { name },
            ResponseWire::SubmitSet { objects } => ChoiceResponse::SubmitSet {
                objects: ids(objects),
            },
            ResponseWire::Accept => ChoiceResponse::Accept,
            ResponseWire::Shorten { at_index } => ChoiceResponse::Shorten { at_index },
            ResponseWire::KeepHand { bottom } => ChoiceResponse::KeepHand {
                bottom: ids(bottom),
            },
            ResponseWire::TakeMulligan => ChoiceResponse::TakeMulligan,
            ResponseWire::SubmitPregame { objects } => ChoiceResponse::SubmitPregame {
                objects: ids(objects),
            },
        }
    }
}

impl From<&ReplayAction> for ActionWire {
    fn from(a: &ReplayAction) -> ActionWire {
        match a {
            ReplayAction::Respond {
                player,
                request_id,
                response,
            } => ActionWire::Respond {
                player: player.get(),
                request_id: request_id.get(),
                response: ResponseWire::from(response),
            },
            ReplayAction::Concede { player } => ActionWire::Concede {
                player: player.get(),
            },
            ReplayAction::Timeout { player } => ActionWire::Timeout {
                player: player.get(),
            },
        }
    }
}

impl From<ActionWire> for ReplayAction {
    fn from(a: ActionWire) -> ReplayAction {
        match a {
            ActionWire::Respond {
                player,
                request_id,
                response,
            } => ReplayAction::Respond {
                player: PlayerId::new(player),
                request_id: RequestId::new(request_id),
                response: ChoiceResponse::from(response),
            },
            ActionWire::Concede { player } => ReplayAction::Concede {
                player: PlayerId::new(player),
            },
            ActionWire::Timeout { player } => ReplayAction::Timeout {
                player: PlayerId::new(player),
            },
        }
    }
}

impl From<&ReplayLog> for LogWire {
    fn from(log: &ReplayLog) -> LogWire {
        let h = &log.header;
        LogWire {
            magic: MAGIC.to_owned(),
            format_version: FORMAT_VERSION,
            header: HeaderWire {
                engine_version: h.engine_version.clone(),
                rules_baseline: h.rules_baseline.clone(),
                dsl_schema_version: h.dsl_schema_version.clone(),
                prng_algorithm_id: h.prng_algorithm_id.clone(),
                format: h.format.clone(),
                format_hash: h.format_hash.clone(),
                definition_hashes: h.definition_hashes.clone(),
                sandboxed: h.sandboxed,
            },
            seed: log.seed,
            decks: log.decks.clone(),
            starting_player: log.starting_player.map(PlayerId::get),
            actions: log.actions.iter().map(ActionWire::from).collect(),
            state_hashes: log.state_hashes.clone(),
        }
    }
}

impl From<LogWire> for ReplayLog {
    fn from(w: LogWire) -> ReplayLog {
        let h = w.header;
        ReplayLog {
            header: ReplayHeader {
                engine_version: h.engine_version,
                rules_baseline: h.rules_baseline,
                dsl_schema_version: h.dsl_schema_version,
                prng_algorithm_id: h.prng_algorithm_id,
                format: h.format,
                format_hash: h.format_hash,
                definition_hashes: h.definition_hashes,
                sandboxed: h.sandboxed,
            },
            seed: w.seed,
            decks: w.decks,
            starting_player: w.starting_player.map(PlayerId::new),
            actions: w.actions.into_iter().map(ReplayAction::from).collect(),
            state_hashes: w.state_hashes,
        }
    }
}

/// Whether `s` is `prefix` followed by exactly 64 lowercase hex digits.
fn is_hex64(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether `s` is a state hash: `0x` + 64 lowercase hex.
pub(super) fn is_state_hash(s: &str) -> bool {
    is_hex64(s, "0x")
}

/// The structural invariants of a log (REQ-API-005): at most [`MAX_ACTIONS`] actions,
/// `actions.len() + 1` well-formed state hashes, a well-formed format hash, and non-empty
/// definition ids and hashes. Whether `formatHash` matches `format` is drift, not checked here.
pub(super) fn validate(log: &ReplayLog) -> Result<(), ReplayError> {
    let malformed = |m: String| Err(ReplayError::Malformed(m));
    if log.actions.len() > MAX_ACTIONS {
        return malformed(format!(
            "{} actions exceed the limit of {MAX_ACTIONS}",
            log.actions.len()
        ));
    }
    if log.state_hashes.len() != log.actions.len().saturating_add(1) {
        return malformed(format!(
            "{} state hashes for {} actions (expected one more than the actions)",
            log.state_hashes.len(),
            log.actions.len()
        ));
    }
    if let Some(i) = log.state_hashes.iter().position(|h| !is_state_hash(h)) {
        return malformed(format!(
            "state hash {i} is not \"0x\" followed by 64 lowercase hex digits"
        ));
    }
    if !is_hex64(&log.header.format_hash, "sha256:") {
        return malformed(
            "the format hash is not \"sha256:\" followed by 64 lowercase hex digits".to_owned(),
        );
    }
    for (id, hash) in &log.header.definition_hashes {
        if id.is_empty() {
            return malformed("a definition hash has an empty cardDefId".to_owned());
        }
        if hash.is_empty() {
            return malformed(format!("the definition hash of {id:?} is empty"));
        }
    }
    Ok(())
}

/// The `.fpreplay` bytes of `log` (validated first).
pub(super) fn encode(log: &ReplayLog) -> Result<Vec<u8>, ReplayError> {
    validate(log)?;
    let mut out = rmp_serde::to_vec_named(&LogWire::from(log))
        .map_err(|e| ReplayError::Malformed(e.to_string()))?;
    let digest = *sha256(&out).as_bytes();
    out.extend_from_slice(&digest);
    Ok(out)
}

/// Whether `byte` opens a MessagePack map (fixmap, map 16, map 32).
fn is_map_marker(byte: u8) -> bool {
    matches!(byte, 0x80..=0x8f | 0xde | 0xdf)
}

/// Decodes one `T` spanning exactly `body`, with the nesting depth bounded.
fn decode_exact<'de, T: Deserialize<'de>>(body: &'de [u8]) -> Result<T, String> {
    let mut de = rmp_serde::Deserializer::new(Cursor::new(body));
    de.set_max_depth(MAX_DEPTH);
    let value = T::deserialize(&mut de).map_err(|e| e.to_string())?;
    if usize::try_from(de.position()).ok() != Some(body.len()) {
        return Err("trailing bytes after the replay body".to_owned());
    }
    Ok(value)
}

/// Decodes untrusted `.fpreplay` bytes (R12), in the order documented on
/// [`ReplayLog::decode`].
pub(super) fn decode(bytes: &[u8]) -> Result<ReplayLog, ReplayError> {
    let malformed = |m: &str| ReplayError::Malformed(m.to_owned());
    // (a) size bound.
    if bytes.len() > MAX_REPLAY_BYTES {
        return Err(ReplayError::TooLarge {
            len: bytes.len(),
            max: MAX_REPLAY_BYTES,
        });
    }
    // (b) framing: a non-empty body and a matching trailer, verified before any decoding.
    let body_len = match bytes.len().checked_sub(DIGEST_LEN) {
        Some(n) if n > 0 => n,
        _ => return Err(malformed("the replay is too short")),
    };
    let (body, trailer) = bytes.split_at(body_len);
    if sha256(body).as_bytes().as_slice() != trailer {
        return Err(malformed("the replay's integrity digest does not match"));
    }
    // (c) a map whose magic is MAGIC; (d) the format version, probed before the full schema.
    if !body.first().copied().is_some_and(is_map_marker) {
        return Err(malformed("the replay body is not a MessagePack map"));
    }
    let mut de = rmp_serde::Deserializer::new(Cursor::new(body));
    de.set_max_depth(MAX_DEPTH);
    let probe = Probe::deserialize(&mut de).map_err(|e| {
        ReplayError::Malformed(format!("the replay body has no readable magic: {e}"))
    })?;
    if probe.magic != MAGIC {
        return Err(malformed("the replay body's magic is not fineprint.replay"));
    }
    if let Some(v) = probe.format_version
        && v != FORMAT_VERSION
    {
        return Err(ReplayError::UnsupportedVersion(v));
    }
    // (e) the full strict decode.
    let wire: LogWire = decode_exact(body).map_err(ReplayError::Malformed)?;
    if wire.magic != MAGIC || wire.format_version != FORMAT_VERSION {
        return Err(malformed("the replay's magic or format version is invalid"));
    }
    // (f) the structural invariants.
    let log = ReplayLog::from(wire);
    validate(&log)?;
    Ok(log)
}
