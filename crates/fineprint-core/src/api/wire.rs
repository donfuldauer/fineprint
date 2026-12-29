// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The serialized match session (REQ-API-002 `serializeState` / `deserializeState`, R12).
//!
//! # Envelope (format version 2)
//!
//! One MessagePack value (structs as maps keyed by member name, `rmp_serde::to_vec_named`),
//! with no trailing bytes:
//!
//! - `magic`: the text `fineprint.match-session`; `formatVersion`: 2;
//! - `rulesBaseline`, `dslVersion`, `prngAlgorithm`: the engine's values, checked on read;
//! - `seed`, `format`, `decks`, `startingPlayer`: the match configuration;
//! - `cards`: the RFC 8785 canonical JSON of every card definition the decks name, ascending
//!   `cardDefId` (re-loaded with the strict loader, so every `definitionHash` is re-verified),
//!   together with the tokens they create and every definition listed in `lateCards`;
//! - `edits`: the accepted sandbox commands in order, each with the number of external answers
//!   accepted before it; omitted when empty;
//! - `lateCards`: the definitions that sandbox spawns added after the match opened, as
//!   `[editIndex, [cardDefId, ...]]` entries. `editIndex` is the 0-based position in `edits`;
//!   both lists are strictly ascending. The match opens without these definitions, and each entry
//!   is added just before its edit is replayed. Omitted when empty (CR-088);
//! - `answers`: every external answer the match accepted, in order (passes included: a replay never
//!   depends on yield settings);
//! - `shortcuts`: optional proposals indexed by external answer count. Replaying
//!   the final response runs the agreed steps again.
//! - `terminal`: a concession or a timeout loss that ended the game outside the choice
//!   protocol, if any;
//! - `state`: `GameState::serialize` of the live state, checked against the state the replay
//!   reaches.
//!
//! A session is restored by re-creating the match from its configuration and replaying the
//! answers (the engine is deterministic, R3): the zones, permanents and event state have no
//! wire form of their own. No floats; no hash-ordered containers.
//!
//! Yield settings (`setPlayerYields`) are host-side client settings: they are deliberately not
//! serialized (a replay never depends on them), and a deserialized session starts with none.
//!
//! # Framing and integrity
//!
//! The serialized bytes are `body` (the MessagePack value above) followed by a 32-byte SHA-256
//! of `body` as a trailer. Reading refuses input shorter than 33 bytes, compares the digest in
//! full, and only then decodes the body, so any single-byte change, truncation or appended byte
//! is refused (R12).

use std::io::Cursor;

use fineprint_base::hash::sha256;
use fineprint_base::ids::{ObjectId, PlayerId};
use serde::{Deserialize, Serialize};

use crate::choice::{ChoiceResponse, ChoiceTarget, ChoiceValue};
use crate::format::{DeckSubmission, FormatConfig};

/// The envelope's magic text.
pub(super) const MAGIC: &str = "fineprint.match-session";

/// The envelope's format version.
pub(super) const FORMAT_VERSION: u32 = 2;

/// Proposals at a manual answer boundary, including a pending proposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ShortcutWire {
    pub(super) at: usize,
    /// CR-074. Absent for legacy proposals replayed after same-boundary departures.
    #[serde(
        default,
        rename = "cancelledByDeparture",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) cancelled_by_departure: Option<usize>,
    pub(super) player: u64,
    pub(super) sequence: Vec<(u64, AnswerWire)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) until: Option<crate::choice::ShortcutUntil>,
}

/// The serialized session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SessionWire {
    /// Local immutable search root. Only post-fork answers and edits follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fork_root: Option<String>,
    pub(super) magic: String,
    pub(super) format_version: u32,
    pub(super) rules_baseline: String,
    pub(super) dsl_version: String,
    pub(super) prng_algorithm: String,
    pub(super) seed: u64,
    pub(super) format: FormatConfig,
    pub(super) decks: Vec<DeckSubmission>,
    pub(super) starting_player: Option<u64>,
    pub(super) cards: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) sandboxed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) edits: Vec<(usize, String)>,
    /// CR-088. Per edit index, the ids of the definitions that edit added to the match.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) late_cards: Vec<(usize, Vec<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) departures: Vec<(usize, usize, TerminalWire)>,
    pub(super) answers: Vec<AnswerWire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) shortcuts: Vec<ShortcutWire>,
    pub(super) terminal: Option<TerminalWire>,
    pub(super) state: Vec<u8>,
}

impl SessionWire {
    /// The body's MessagePack bytes followed by the 32-byte SHA-256 of the body.
    pub(super) fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut out = rmp_serde::to_vec_named(self).map_err(|e| e.to_string())?;
        let digest = *sha256(&out).as_bytes();
        out.extend_from_slice(&digest);
        Ok(out)
    }

    /// Verifies the digest trailer, then decodes exactly one value spanning the whole body
    /// (untrusted input, R12).
    pub(super) fn from_bytes(bytes: &[u8]) -> Result<SessionWire, String> {
        let body_len = match bytes.len().checked_sub(DIGEST_LEN) {
            Some(n) if n > 0 => n,
            _ => return Err("the payload is too short".to_owned()),
        };
        let (body, trailer) = bytes.split_at(body_len);
        if sha256(body).as_bytes().as_slice() != trailer {
            return Err("the payload's integrity digest does not match".to_owned());
        }
        let mut de = rmp_serde::Deserializer::new(Cursor::new(body));
        let wire = SessionWire::deserialize(&mut de).map_err(|e| e.to_string())?;
        if usize::try_from(de.position()).ok() != Some(body.len()) {
            return Err("trailing bytes after the session".to_owned());
        }
        Ok(wire)
    }
}

/// The length of the SHA-256 trailer.
const DIGEST_LEN: usize = 32;

/// How a game ended outside the choice protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum TerminalWire {
    /// The player conceded.
    Concede(u64),
    /// The player timed out under the game-loss policy.
    TimeoutLoss(u64),
}

/// A choice target on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum TargetWire {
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
pub(crate) enum ValueWire {
    Number(i64),
    Text(String),
}

fn raw(objects: &[ObjectId]) -> Vec<u64> {
    objects.iter().map(|o| o.get()).collect()
}

fn ids(raw: Vec<u64>) -> Vec<ObjectId> {
    raw.into_iter().map(ObjectId::new).collect()
}

// Session v2 and replay v2 share the answer schema and conversions. The replay
// format requires nullable members even when null, and camel-cases struct fields.
fn required<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    T::deserialize(d)
}
macro_rules! answer_schema {
    ($name:ident, $fields:literal $(, $required:meta)?) => {
        /// One accepted answer on the wire: a mirror of [`ChoiceResponse`], ids as raw `u64`.
        #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", rename_all_fields = $fields, deny_unknown_fields)]
        pub(crate) enum $name {
            PassPriority,
            PlayLand {
                object: u64,
                face_index: u32,
            },
            InitiateCast {
                object: u64,
                face_index: u32,
                cast_mode: String,
            },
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
            ConfigureCosts {
                $(#[$required])?
                alternative: Option<u32>,
                additional: Vec<u32>,
                $(#[$required])?
                x: Option<u64>,
                symbol_options: Vec<u32>,
                $(#[$required])?
                harmonize: Option<u64>,
            },
            SelectTargets {
                targets: Vec<Vec<TargetWire>>,
            },
            SubmitDivision {
                assignments: Vec<(TargetWire, u64)>,
            },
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

        impl From<&ChoiceResponse> for $name {
            fn from(r: &ChoiceResponse) -> $name {
                match r {
                    ChoiceResponse::PassPriority => $name::PassPriority,
                    ChoiceResponse::PlayLand { object, face_index } => $name::PlayLand {
                        object: object.get(),
                        face_index: *face_index,
                    },
                    ChoiceResponse::InitiateCast {
                        object,
                        face_index,
                        cast_mode,
                    } => $name::InitiateCast {
                        object: object.get(),
                        face_index: *face_index,
                        cast_mode: cast_mode.clone(),
                    },
                    ChoiceResponse::Activate { object, ability_id } => $name::Activate {
                        object: object.get(),
                        ability_id: ability_id.clone(),
                    },
                    ChoiceResponse::SpecialAction { kind, object } => $name::SpecialAction {
                        kind: kind.clone(),
                        object: object.get(),
                    },
                    ChoiceResponse::SelectModes { modes } => $name::SelectModes {
                        modes: modes.clone(),
                    },
                    ChoiceResponse::ConfigureCosts {
                        alternative,
                        additional,
                        x,
                        symbol_options,
                        harmonize,
                    } => $name::ConfigureCosts {
                        alternative: *alternative,
                        additional: additional.clone(),
                        x: *x,
                        symbol_options: symbol_options.clone(),
                        harmonize: harmonize.map(ObjectId::get),
                    },
                    ChoiceResponse::SelectTargets { targets } => $name::SelectTargets {
                        targets: targets
                            .iter()
                            .map(|slot| slot.iter().map(TargetWire::from).collect())
                            .collect(),
                    },
                    ChoiceResponse::SubmitDivision { assignments } => $name::SubmitDivision {
                        assignments: assignments
                            .iter()
                            .map(|(t, n)| (TargetWire::from(t), *n))
                            .collect(),
                    },
                    ChoiceResponse::PayCosts {
                        auto_pay,
                        methods,
                        mana_abilities,
                    } => $name::PayCosts {
                        auto_pay: *auto_pay,
                        methods: methods.iter().map(|(i, o)| (*i, raw(o))).collect(),
                        mana_abilities: mana_abilities
                            .iter()
                            .map(|(o, a)| (o.get(), a.clone()))
                            .collect(),
                    },
                    ChoiceResponse::DeclineOptionalPayment => $name::DeclineOptionalPayment,
                    ChoiceResponse::CancelAndRollback => $name::CancelAndRollback,
                    ChoiceResponse::SubmitAttackers { attacks } => $name::SubmitAttackers {
                        attacks: attacks
                            .iter()
                            .map(|(o, t)| (o.get(), TargetWire::from(t)))
                            .collect(),
                    },
                    ChoiceResponse::SubmitBlockers { blocks } => $name::SubmitBlockers {
                        blocks: blocks.iter().map(|(o, a)| (o.get(), raw(a))).collect(),
                    },
                    ChoiceResponse::OrderTriggers { order } => $name::OrderTriggers {
                        order: order.clone(),
                    },
                    ChoiceResponse::Yes => $name::Yes,
                    ChoiceResponse::No => $name::No,
                    ChoiceResponse::SelectReplacement { index } => {
                        $name::SelectReplacement { index: *index }
                    }
                    ChoiceResponse::SubmitObjectSelection { objects } => {
                        $name::SubmitObjectSelection {
                            objects: raw(objects),
                        }
                    }
                    ChoiceResponse::SubmitOrdering {
                        top,
                        bottom,
                        graveyard,
                    } => $name::SubmitOrdering {
                        top: raw(top),
                        bottom: raw(bottom),
                        graveyard: raw(graveyard),
                    },
                    ChoiceResponse::SubmitPlayer { player } => $name::SubmitPlayer {
                        player: player.get(),
                    },
                    ChoiceResponse::SubmitChoiceValue { value } => $name::SubmitChoiceValue {
                        value: match value {
                            ChoiceValue::Number(n) => ValueWire::Number(*n),
                            ChoiceValue::Text(t) => ValueWire::Text(t.clone()),
                        },
                    },
                    ChoiceResponse::SubmitCardName { name } => {
                        $name::SubmitCardName { name: name.clone() }
                    }
                    ChoiceResponse::SubmitSet { objects } => $name::SubmitSet {
                        objects: raw(objects),
                    },
                    ChoiceResponse::Accept => $name::Accept,
                    ChoiceResponse::Shorten { at_index } => $name::Shorten {
                        at_index: *at_index,
                    },
                    ChoiceResponse::KeepHand { bottom } => $name::KeepHand {
                        bottom: raw(bottom),
                    },
                    ChoiceResponse::TakeMulligan => $name::TakeMulligan,
                    ChoiceResponse::SubmitPregame { objects } => $name::SubmitPregame {
                        objects: raw(objects),
                    },
                }
            }
        }

        impl From<$name> for ChoiceResponse {
            fn from(w: $name) -> ChoiceResponse {
                match w {
                    $name::PassPriority => ChoiceResponse::PassPriority,
                    $name::PlayLand { object, face_index } => ChoiceResponse::PlayLand {
                        object: ObjectId::new(object),
                        face_index,
                    },
                    $name::InitiateCast {
                        object,
                        face_index,
                        cast_mode,
                    } => ChoiceResponse::InitiateCast {
                        object: ObjectId::new(object),
                        face_index,
                        cast_mode,
                    },
                    $name::Activate { object, ability_id } => ChoiceResponse::Activate {
                        object: ObjectId::new(object),
                        ability_id,
                    },
                    $name::SpecialAction { kind, object } => ChoiceResponse::SpecialAction {
                        kind,
                        object: ObjectId::new(object),
                    },
                    $name::SelectModes { modes } => ChoiceResponse::SelectModes { modes },
                    $name::ConfigureCosts {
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
                    $name::SelectTargets { targets } => ChoiceResponse::SelectTargets {
                        targets: targets
                            .into_iter()
                            .map(|slot| slot.into_iter().map(ChoiceTarget::from).collect())
                            .collect(),
                    },
                    $name::SubmitDivision { assignments } => ChoiceResponse::SubmitDivision {
                        assignments: assignments
                            .into_iter()
                            .map(|(t, n)| (ChoiceTarget::from(t), n))
                            .collect(),
                    },
                    $name::PayCosts {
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
                    $name::DeclineOptionalPayment => ChoiceResponse::DeclineOptionalPayment,
                    $name::CancelAndRollback => ChoiceResponse::CancelAndRollback,
                    $name::SubmitAttackers { attacks } => ChoiceResponse::SubmitAttackers {
                        attacks: attacks
                            .into_iter()
                            .map(|(o, t)| (ObjectId::new(o), ChoiceTarget::from(t)))
                            .collect(),
                    },
                    $name::SubmitBlockers { blocks } => ChoiceResponse::SubmitBlockers {
                        blocks: blocks
                            .into_iter()
                            .map(|(o, a)| (ObjectId::new(o), ids(a)))
                            .collect(),
                    },
                    $name::OrderTriggers { order } => ChoiceResponse::OrderTriggers { order },
                    $name::Yes => ChoiceResponse::Yes,
                    $name::No => ChoiceResponse::No,
                    $name::SelectReplacement { index } => ChoiceResponse::SelectReplacement { index },
                    $name::SubmitObjectSelection { objects } => {
                        ChoiceResponse::SubmitObjectSelection {
                            objects: ids(objects),
                        }
                    }
                    $name::SubmitOrdering {
                        top,
                        bottom,
                        graveyard,
                    } => ChoiceResponse::SubmitOrdering {
                        top: ids(top),
                        bottom: ids(bottom),
                        graveyard: ids(graveyard),
                    },
                    $name::SubmitPlayer { player } => ChoiceResponse::SubmitPlayer {
                        player: PlayerId::new(player),
                    },
                    $name::SubmitChoiceValue { value } => ChoiceResponse::SubmitChoiceValue {
                        value: match value {
                            ValueWire::Number(n) => ChoiceValue::Number(n),
                            ValueWire::Text(t) => ChoiceValue::Text(t),
                        },
                    },
                    $name::SubmitCardName { name } => ChoiceResponse::SubmitCardName { name },
                    $name::SubmitSet { objects } => ChoiceResponse::SubmitSet {
                        objects: ids(objects),
                    },
                    $name::Accept => ChoiceResponse::Accept,
                    $name::Shorten { at_index } => ChoiceResponse::Shorten { at_index },
                    $name::KeepHand { bottom } => ChoiceResponse::KeepHand {
                        bottom: ids(bottom),
                    },
                    $name::TakeMulligan => ChoiceResponse::TakeMulligan,
                    $name::SubmitPregame { objects } => ChoiceResponse::SubmitPregame {
                        objects: ids(objects),
                    },
                }
            }
        }

    };
}

answer_schema!(AnswerWire, "snake_case");
answer_schema!(
    ResponseWire,
    "camelCase",
    serde(deserialize_with = "required")
);
// Keep the binding answer codec identical to the session wire (REQ-NFR-002).
impl Serialize for ChoiceResponse {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AnswerWire::from(self).serialize(s)
    }
}

impl<'de> Deserialize<'de> for ChoiceResponse {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        AnswerWire::deserialize(d).map(Into::into)
    }
}
