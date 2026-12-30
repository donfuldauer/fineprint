// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The wire schema of the redacted view and the omniscient state (REQ-NET-001, REQ-NET-002;
//! SRS 15.2), with its JSON and MessagePack encodings.
//!
//! Every struct is `camelCase` on the wire and refuses unknown members; every map is a
//! `BTreeMap`, so the same value always gives the same bytes (R3). There is no floating point
//! anywhere. Decoding takes untrusted bytes (R12): it is bounded in size and nesting depth and
//! never panics.

use std::collections::BTreeMap;
use std::io::Cursor;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::ViewError;

/// The largest encoded view or state [`RedactedGameStateView::from_json`] and the other
/// decoders accept, in bytes (R12).
pub const MAX_VIEW_BYTES: usize = 16 * 1024 * 1024;

/// The deepest MessagePack nesting the decoders accept (R12). The schema itself nests fewer
/// than 16 levels.
pub const MAX_VIEW_DEPTH: usize = 64;

/// The turn, phase, step and game-level designations (SRS 15.2 `turnInfo`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnInfoView {
    /// The turn number (0 before the first turn).
    pub turn_number: u64,
    /// The active player, `PLAYER_<n>`, or `null` before the first turn.
    pub active_player_id: Option<String>,
    /// The player with priority, or `null` when nobody has it.
    pub priority_player_id: Option<String>,
    /// The phase (`BEGINNING`, `PRECOMBAT_MAIN`, `COMBAT`, `POSTCOMBAT_MAIN`, `ENDING`), or
    /// `null` between phases or when unknown.
    pub phase: Option<String>,
    /// The step (`UNTAP`, `UPKEEP`, `DRAW`, `BEGINNING_OF_COMBAT`, `DECLARE_ATTACKERS`,
    /// `DECLARE_BLOCKERS`, `FIRST_STRIKE_DAMAGE`, `COMBAT_DAMAGE`, `END_OF_COMBAT`, `END`,
    /// `CLEANUP`), or `null` outside a step.
    pub step: Option<String>,
    /// `NEITHER`, `DAY` or `NIGHT`; `null` while the game state does not track it.
    pub day_night: Option<String>,
    /// The monarch, if a player holds the designation.
    pub monarch: Option<String>,
    /// The player who has the initiative, if any.
    pub initiative: Option<String>,
}

/// One entry of a mana pool (SRS 15.2 `manaPool`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManaPoolEntryView {
    /// The mana's color symbol (`W`, `U`, `B`, `R`, `G` or `C`).
    pub color: String,
    /// The amount.
    pub amount: i64,
    /// Each restriction must hold. An entry is a tag or, if it begins with `[`, a
    /// JSON array of alternative tags encoded as one string. An empty array allows nothing.
    pub restrictions: Vec<String>,
}

/// A player's designations (SRS 15.2 `designations`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlayerDesignationsView {
    /// Publicly revealed companion definition id, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion: Option<String>,
    /// Before reveal, only the choosing seat can identify eligible options.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub companion_options: BTreeMap<String, String>,
    /// The player's speed, or `null` if they have none.
    pub speed: Option<i64>,
    /// Whether the player has the city's blessing.
    pub citys_blessing: bool,
    /// How many times the Ring has tempted the player.
    pub ring_tempt_count: i64,
}

/// One physical sticker currently in use (CR 123.3a).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlacedStickerView {
    /// Zero-based position in the owner's chosen sheets.
    pub sheet_index: u32,
    /// Names 0–2, abilities 3–4, power/toughness 5–6, then art.
    pub marker_index: u32,
    /// The host's public object id, omitted for hidden characteristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    /// Name insertion offset on public hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u32>,
}

/// One player's public state (SRS 15.2 `players[]`). Everything here is public information.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlayerView {
    /// CR 103.2d. Public sheet ids revealed at game start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sticker_sheets: Vec<String>,
    /// The selected sheets still available, in their stable index order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chosen_sheets: Vec<String>,
    /// Occupied stickers in sheet and marker order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed_stickers: Vec<PlacedStickerView>,
    /// `PLAYER_<n>`.
    pub player_id: String,
    /// The life total.
    pub life: i64,
    /// Whether the player is still in the game (has not lost).
    pub in_game: bool,
    /// The mana pool.
    pub mana_pool: Vec<ManaPoolEntryView>,
    /// Player counters, by kind.
    pub counters: BTreeMap<String, i64>,
    /// Designations.
    pub designations: PlayerDesignationsView,
    /// Lands played this turn, or `null` while the game state does not track it.
    pub lands_played_this_turn: Option<u64>,
    /// Land plays allowed this turn.
    pub land_plays_allowed: i64,
    /// The maximum hand size. An unlimited hand uses `i64::MAX`.
    pub max_hand_size: i64,
    /// The number of cards in the hand (public, CR 402.3).
    pub hand_count: u64,
    /// The number of cards in the library (public, CR 401.3).
    pub library_count: u64,
    /// Combat damage taken from each leader, by `CARD_<n>`.
    pub leader_damage_taken: BTreeMap<String, i64>,
}

/// One ability descriptor (SRS 15.2 `evaluatedCharacteristics.abilities`). Never carries rules
/// text: only ids, the kind, a text span and a keyword id (R5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AbilityDescriptorView {
    /// The ability's id in its definition.
    pub ability_id: String,
    /// The DSL ability kind: `SPELL`, `ACTIVATED`, `TRIGGERED`, `STATIC`, `REPLACEMENT` or
    /// `KEYWORD`.
    pub kind: String,
    /// `[start, end]` of the definition's text the ability was compiled from, when the
    /// definition carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_span: Option<[u32; 2]>,
    /// The keyword id (`KEYWORD` only), for example `FLYING`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    /// `ACTIVATED` only, and only for the object's controller (or in the omniscient state).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_activatable_now: Option<bool>,
    /// `EFF_<n>` of the continuous effect that granted the ability, if one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_by: Option<String>,
}

/// An object's characteristics after every continuous effect (the layer system's result).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvaluatedCharacteristicsView {
    /// The name (names of a split card joined with ` // `), or `null` without a name.
    pub name: Option<String>,
    /// The mana cost, for example `{1}{G}`, or `null` without one.
    pub mana_cost: Option<String>,
    /// The mana value (off the stack: X is 0).
    pub mana_value: i64,
    /// Colors as `W`, `U`, `B`, `R`, `G`, in that order.
    pub colors: Vec<String>,
    /// Card types, upper case (for example `CREATURE`), ascending.
    pub card_types: Vec<String>,
    /// Subtypes as the definition spells them, ascending.
    pub subtypes: Vec<String>,
    /// Power, when the object has one as a number.
    pub power: Option<i64>,
    /// Toughness, when the object has one as a number.
    pub toughness: Option<i64>,
    /// Power before continuous effects.
    pub base_power: Option<i64>,
    /// Toughness before continuous effects.
    pub base_toughness: Option<i64>,
    /// Ability descriptors, in the object's ability order.
    pub abilities: Vec<AbilityDescriptorView>,
}

/// The four status categories (CR 110.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatusView {
    /// Tapped.
    pub tapped: bool,
    /// Flipped.
    pub flipped: bool,
    /// Face down.
    pub face_down: bool,
    /// Phased out.
    pub phased_out: bool,
}

/// An object's combat state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CombatStateView {
    /// What it attacks (`PLAYER_<n>` or `OBJ_<n>`; `REMOVED` when its target was removed from
    /// combat), or `null` when it is not attacking.
    pub attacking: Option<String>,
    /// The attackers it blocks, `OBJ_<n>`, ascending.
    pub blocking: Vec<String>,
    /// For an attacker, whether it is blocked; `null` otherwise.
    pub blocked: Option<bool>,
}

/// The value of a permanent designation: `true` for a flag, a number or a text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DesignationValueView {
    /// A designation without a value.
    Flag(bool),
    /// An integer value.
    Int(i64),
    /// A text value.
    Text(String),
}

/// One choice remembered for an object (chosen color, creature type, named card, ...).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryChoiceView {
    /// `COLOR`, `CREATURE_TYPE`, `CARD_NAME`, `PLAYER`, `NUMBER`, `MODE` or `ANCHOR`.
    pub kind: String,
    /// The value as text (`PLAYER_<n>` for a player, decimal for a number or mode).
    pub value: String,
}

/// One object the viewer can see as an object (SRS 15.2 zone entries). The identity fields
/// (`cardId`, `cardDefId`, `definitionHash`, `supportStatus`, `evaluatedCharacteristics`) are
/// present only when the viewer may identify the object; `memory` is then empty for others.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ObjectEntryView {
    /// `OBJ_<n>`.
    pub object_id: String,
    /// `CARD_<n>`, only when identifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// The definition's `cardDefId`, only when identifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_def_id: Option<String>,
    /// `sha256:<hex>` of the definition, only when identifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition_hash: Option<String>,
    /// The definition's support status as loaded, only when identifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_status: Option<String>,
    /// `PLAYER_<n>`.
    pub owner_id: String,
    /// `PLAYER_<n>`.
    pub controller_id: String,
    /// The layer system's result, only when identifiable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evaluated_characteristics: Option<EvaluatedCharacteristicsView>,
    /// Status.
    pub status: StatusView,
    /// Whether it is a creature that can't attack or use {T} abilities yet (CR 302.6).
    pub summoning_sick: bool,
    /// Permanent designations, by key.
    pub designations: BTreeMap<String, DesignationValueView>,
    /// Remembered choices, by key (empty unless identifiable).
    pub memory: BTreeMap<String, MemoryChoiceView>,
    /// Counters, by kind.
    pub counters: BTreeMap<String, i64>,
    /// Damage marked on it.
    pub marked_damage: i64,
    /// Combat state.
    pub combat_state: CombatStateView,
    /// What it is attached to (`OBJ_<n>` or `PLAYER_<n>`).
    pub attached_to: Option<String>,
    /// The objects attached to it, `OBJ_<n>`, ascending.
    pub attachments: Vec<String>,
    /// On the stack: the ability, the chosen modes and the targets as announced (CR 603.3c,
    /// 700.2b). Omitted elsewhere, when nothing was announced, and for a viewer who may not know
    /// the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announcement: Option<super::AnnouncementView>,
}

/// A card in another player's hand: an opaque per-view slot, never the engine's object id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HiddenCardView {
    /// `HAND_<owner>_<slot>`: slots number the entries of this list, identified cards first.
    pub slot_id: String,
    /// `false` when the viewer knows the card.
    pub hidden: bool,
    /// The card's `cardDefId`, only when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_def_id: Option<String>,
    /// Why the viewer knows it (`REVEALED`), only when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_because: Option<String>,
}

/// One entry of a hand in a redacted view: a full object (the viewer's own hand) or an opaque
/// slot (another player's hand).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HandEntryView {
    /// A card of the viewer's own hand.
    Visible(Box<ObjectEntryView>),
    /// A card of another player's hand.
    Hidden(HiddenCardView),
}

/// A library as the viewer may know it (SRS 2.4): the count, the known contents as a set, and
/// (own library only) the known positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryView {
    /// The number of cards.
    pub count: u64,
    /// The `cardDefId` of every card the viewer knows is in it, sorted; never positions.
    pub known_contents: Vec<String>,
    /// Index (0 is the top) to `cardDefId`, only in the viewer's own library entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_positions: Option<BTreeMap<u64, String>>,
}

/// One public card in the optional ante zone (REQ-ZONE-001).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnteCardView {
    /// The new object in the shared zone.
    pub object_id: String,
    /// Physical card identity.
    pub card_id: String,
    /// Public definition.
    pub card_def_id: String,
    /// Current owner, including the end-of-game award.
    pub owner_id: String,
}

/// The zones of a redacted view (SRS 15.2 `zones`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedactedZonesView {
    /// The battlefield, ascending object id.
    pub battlefield: Vec<ObjectEntryView>,
    /// The stack, top first.
    pub stack: Vec<ObjectEntryView>,
    /// Every hand, by `PLAYER_<n>`.
    pub hands: BTreeMap<String, Vec<HandEntryView>>,
    /// Every library, by `PLAYER_<n>`.
    pub libraries: BTreeMap<String, LibraryView>,
    /// Every graveyard, top first, by `PLAYER_<n>`.
    pub graveyards: BTreeMap<String, Vec<ObjectEntryView>>,
    /// Exile.
    pub exile: Vec<ObjectEntryView>,
    /// The command zone.
    pub command: Vec<ObjectEntryView>,
    /// Public ante, omitted in ordinary games.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ante: Vec<AnteCardView>,
    /// Face-down intrigue cards revealed at departure or game end, by owner.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agenda_reveals: BTreeMap<String, Vec<String>>,
}

/// The SRS 15.2 `RedactedGameStateView`: everything one viewer (a player or a spectator) is
/// entitled to see, and nothing else (REQ-NET-002, REQ-CORE-004). Safe to send to that viewer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RedactedGameStateView {
    /// The match id.
    pub match_id: String,
    /// The state version (REQ-NET-001).
    pub state_version: u64,
    /// `0x` and the lowercase hex of the game state hash (REQ-NET-001).
    pub state_hash: String,
    /// The rules baseline.
    pub rules_baseline: String,
    /// Whether the match runs in sandbox mode.
    pub sandboxed: bool,
    /// The viewer, `PLAYER_<n>`, or `null` for a spectator.
    pub viewer_id: Option<String>,
    /// Turn information.
    pub turn_info: TurnInfoView,
    /// Every player, in turn order.
    pub players: Vec<PlayerView>,
    /// The zones.
    pub zones: RedactedZonesView,
}

/// The zones of the omniscient state: every object in full, libraries top first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OmniscientZonesView {
    /// The battlefield, ascending object id.
    pub battlefield: Vec<ObjectEntryView>,
    /// The stack, top first.
    pub stack: Vec<ObjectEntryView>,
    /// Every hand, by `PLAYER_<n>`, ascending object id.
    pub hands: BTreeMap<String, Vec<ObjectEntryView>>,
    /// Every library, by `PLAYER_<n>`, top first.
    pub libraries: BTreeMap<String, Vec<ObjectEntryView>>,
    /// Every graveyard, top first, by `PLAYER_<n>`.
    pub graveyards: BTreeMap<String, Vec<ObjectEntryView>>,
    /// Exile.
    pub exile: Vec<ObjectEntryView>,
    /// The command zone.
    pub command: Vec<ObjectEntryView>,
    /// Public ante, omitted in ordinary games.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ante: Vec<AnteCardView>,
    /// Face-down intrigue cards revealed at departure or game end, by owner.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agenda_reveals: BTreeMap<String, Vec<String>>,
}

/// The unredacted counterpart of [`RedactedGameStateView`]: every object of every zone in
/// full. **For trusted hosts and tests only; never send it to a client** (R12, REQ-CORE-004).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OmniscientGameState {
    /// The match id.
    pub match_id: String,
    /// The state version (REQ-NET-001), equal to the views' at the same moment.
    pub state_version: u64,
    /// The state hash (REQ-NET-001), equal to the views' at the same moment.
    pub state_hash: String,
    /// The rules baseline.
    pub rules_baseline: String,
    /// Whether the match runs in sandbox mode.
    pub sandboxed: bool,
    /// Turn information.
    pub turn_info: TurnInfoView,
    /// Every player, in turn order.
    pub players: Vec<PlayerView>,
    /// The zones.
    pub zones: OmniscientZonesView,
}

/// JSON text of `value` (map keys in ascending order, no floats).
fn to_json<T: Serialize>(value: &T) -> Result<String, ViewError> {
    serde_json::to_string(value).map_err(|e| ViewError::Encode(e.to_string()))
}

/// MessagePack of `value`, structs as maps keyed by member name.
fn to_msgpack<T: Serialize>(value: &T) -> Result<Vec<u8>, ViewError> {
    rmp_serde::to_vec_named(value).map_err(|e| ViewError::Encode(e.to_string()))
}

/// Refuses input larger than [`MAX_VIEW_BYTES`].
fn check_len(len: usize) -> Result<(), ViewError> {
    if len > MAX_VIEW_BYTES {
        Err(ViewError::TooLarge {
            len,
            max: MAX_VIEW_BYTES,
        })
    } else {
        Ok(())
    }
}

/// Decodes one JSON value spanning all of `text` (untrusted, R12). `serde_json` limits nesting
/// to 128 levels.
fn from_json<T: DeserializeOwned>(text: &str) -> Result<T, ViewError> {
    check_len(text.len())?;
    serde_json::from_str(text).map_err(|e| ViewError::Decode(e.to_string()))
}

/// Decodes one MessagePack value spanning all of `bytes` (untrusted, R12), nesting at most
/// [`MAX_VIEW_DEPTH`] levels.
fn from_msgpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ViewError> {
    check_len(bytes.len())?;
    let mut de = rmp_serde::Deserializer::new(Cursor::new(bytes));
    de.set_max_depth(MAX_VIEW_DEPTH);
    let value = T::deserialize(&mut de).map_err(|e| ViewError::Decode(e.to_string()))?;
    if usize::try_from(de.position()).ok() != Some(bytes.len()) {
        return Err(ViewError::Decode(
            "trailing bytes after the value".to_owned(),
        ));
    }
    Ok(value)
}

/// The four codec functions of a top-level wire type.
macro_rules! codec {
    ($ty:ident) => {
        impl $ty {
            /// The JSON encoding (byte-stable: the same value always gives the same text).
            ///
            /// # Errors
            /// [`ViewError::Encode`] (not expected for a value built by this module).
            pub fn to_json(&self) -> Result<String, ViewError> {
                to_json(self)
            }

            /// The MessagePack encoding (`rmp_serde::to_vec_named`; transport only, never
            /// hashed).
            ///
            /// # Errors
            /// [`ViewError::Encode`] (not expected for a value built by this module).
            pub fn to_msgpack(&self) -> Result<Vec<u8>, ViewError> {
                to_msgpack(self)
            }

            /// Decodes untrusted JSON (R12): strict (unknown members refused), bounded in
            /// size, never panics.
            ///
            /// # Errors
            /// [`ViewError::TooLarge`], [`ViewError::Decode`].
            pub fn from_json(text: &str) -> Result<Self, ViewError> {
                from_json(text)
            }

            /// Decodes untrusted MessagePack (R12): strict, bounded in size and depth, no
            /// trailing bytes, never panics.
            ///
            /// # Errors
            /// [`ViewError::TooLarge`], [`ViewError::Decode`].
            pub fn from_msgpack(bytes: &[u8]) -> Result<Self, ViewError> {
                from_msgpack(bytes)
            }
        }
    };
}

codec!(RedactedGameStateView);
codec!(OmniscientGameState);
