// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Normalizing Scryfall Oracle Cards and Rulings into [`NormalizedCardRecord`]s keyed by
//! `source_id` (REQ-ING-001, REQ-ING-002 per SRS §16.3).
//!
//! The input is untrusted (R12): every field is type-checked, a wrong type rejects only that
//! record with a fixed reason naming the field, and no reason, warning or diagnostic ever quotes
//! a value from the input (only indexes, valid `source_id`s and fixed strings). Records are kept
//! in a `BTreeMap` by `source_id`, so the output is sorted and byte-identical for identical input
//! (R3). This unit keeps the imported layout identifier (the `LayoutBehavior` mapping is
//! REQ-ING-003, a later unit), splits the type line without validating it against the CR 205
//! vocabulary (a later unit) and keeps P/T, loyalty and defense as the source strings.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::hash::sha256;
use fineprint_dsl::card::ColorBitmask;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Map, Value, json};

use super::is_uuid_shape;
use super::json_array::ArrayError;
use super::recompute::{
    cmc_matches, color_identity, face_colors, letters_mask, record_colors, record_mana_value,
};

/// The version of the normalized output file.
pub const FORMAT_VERSION: u64 = 2;

/// The most faces one source card object may have (R12). Checked before any per-face work, so
/// an object with a huge `card_faces` array is rejected with [`RejectReason::TooManyFaces`]
/// without building a face or copying the shared type line once per face. Generous: real
/// multi-face layouts have two faces.
pub const MAX_FACES: usize = 16;

/// The supertype words of a type line (the split is lexical only; no CR 205 validation here).
pub const SUPERTYPES: [&str; 7] = [
    "Basic",
    "Legendary",
    "Ongoing",
    "Snow",
    "World",
    "Elite",
    "Host",
];

/// A fixed-string flag on a record: a cross-check mismatch or a shape remark. Never quotes
/// input text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Diagnostic {
    /// The source `cmc` does not equal the recomputed mana value.
    ManaValueMismatch,
    /// The source `cmc` is missing, not a number or not finite.
    CmcMissing,
    /// A source `colors` (a face's or the record's) differs from the computed colors.
    ColorsMismatch,
    /// The source `color_identity` differs from the recomputed identity.
    ColorIdentityMismatch,
    /// A face's type line is missing or empty.
    TypeLineEmpty,
    /// A combined `A // B` type line does not have one part per face.
    TypeLineFaceMismatch,
    /// A non-land face of a `normal` card has no mana cost.
    EmptyManaCostUnexpected,
}

// CR 604.3a, 903.4. Only a complete unconditional self-definition
// sets printed colors. Clauses about other objects, granted abilities and
// conditional changes must not contribute to a card's identity.
fn printed_colors(name: &str, text: Option<&str>) -> Option<ColorBitmask> {
    for line in text?.lines() {
        let line = line.trim().trim_end_matches('.');
        if line.eq_ignore_ascii_case("devoid")
            || (line.starts_with("Devoid (") && line.ends_with(')'))
        {
            return Some(ColorBitmask::NONE);
        }
        let Some((subject, colors)) = line.rsplit_once(" is ") else {
            continue;
        };
        if !subject.eq_ignore_ascii_case(name)
            && !matches!(
                subject.to_ascii_lowercase().as_str(),
                "this creature"
                    | "this token"
                    | "this artifact"
                    | "this card"
                    | "this permanent"
                    | "this spell"
                    | "this enchantment"
                    | "this land"
            )
        {
            continue;
        }
        match colors {
            "all colors" => return ColorBitmask::new(31),
            "colorless" => return Some(ColorBitmask::NONE),
            _ => (),
        }
    }
    None
}

impl Diagnostic {
    /// The fixed wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Diagnostic::ManaValueMismatch => "manaValueMismatch",
            Diagnostic::CmcMissing => "cmcMissing",
            Diagnostic::ColorsMismatch => "colorsMismatch",
            Diagnostic::ColorIdentityMismatch => "colorIdentityMismatch",
            Diagnostic::TypeLineEmpty => "typeLineEmpty",
            Diagnostic::TypeLineFaceMismatch => "typeLineFaceMismatch",
            Diagnostic::EmptyManaCostUnexpected => "emptyManaCostUnexpected",
        }
    }
}

/// One face of a [`NormalizedCardRecord`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedFace {
    /// The face name.
    pub name: String,
    /// The parsed mana cost; `None` for no mana cost (an empty or absent `mana_cost`).
    pub mana_cost: Option<ManaCostDSL>,
    /// The raw `mana_cost` string, or `None` when absent.
    pub mana_cost_text: Option<String>,
    /// Supertype words of the type line, in source order.
    pub supertypes: Vec<String>,
    /// Card type words of the type line, in source order.
    pub card_types: Vec<String>,
    /// Subtype words (right of the em dash), in source order.
    pub subtypes: Vec<String>,
    /// The raw Rules text (tokenizer input for later units), or `None`.
    pub rules_text: Option<String>,
    /// The source power string (such as `"*"` or `"1+*"`), never converted to a number.
    pub power: Option<String>,
    /// The source toughness string.
    pub toughness: Option<String>,
    /// The source loyalty string.
    pub loyalty: Option<String>,
    /// The source defense string.
    pub defense: Option<String>,
    /// The source hand modifier string (such as `"+1"`; persona cards, CR 313.6).
    pub hand_modifier: Option<String>,
    /// The source life modifier string (such as `"-3"`; persona cards, CR 313.7).
    pub life_modifier: Option<String>,
    /// The source `colors`, converted to a mask (`None` when absent).
    pub colors: Option<ColorBitmask>,
    /// The source `color_indicator`, converted to a mask (`None` when absent).
    pub color_indicator: Option<ColorBitmask>,
    /// The recomputed colors: the union of the colours of the mana cost and of the color
    /// indicator (CR 105.2, 202.2e, 204.2; an inference where both are present).
    pub computed_colors: ColorBitmask,
}

/// One `all_parts` entry, kept raw for the later layout unit (`relatedTokens`, `meldPartner`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedPart {
    /// The related object's printing id.
    pub id: Option<String>,
    /// The Scryfall component string.
    pub component: Option<String>,
    /// The related object's name.
    pub name: Option<String>,
}

/// A normalized Oracle card (SRS §16.3 REQ-ING-002), keyed by `source_id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NormalizedCardRecord {
    /// The `source_id` (never the printing `id`).
    pub card_def_id: String,
    /// The top-level `name`.
    pub name: String,
    /// The imported layout identifier (mapped by a later unit, REQ-ING-003).
    pub layout: String,
    /// One entry per `card_faces` entry, or one face built from the top-level fields.
    pub faces: Vec<NormalizedFace>,
    /// The recomputed color identity (CR 903.4).
    pub color_identity: ColorBitmask,
    /// The source `color_identity`, converted (`None` when absent).
    pub source_color_identity: Option<ColorBitmask>,
    /// The recomputed integer mana value (CR 202.3).
    pub mana_value: u64,
    /// Sorted copy of the source `keywords` (a cross-check set, never behavior).
    pub keywords: Vec<String>,
    /// Sorted printed die faces for a Venue, absent if unspecified.
    pub venue_lights: Option<Vec<u8>>,
    /// Optional printed word counts per name sticker, in sheet order.
    pub sticker_name_lengths: Option<[u8; 3]>,
    /// The raw `all_parts` entries.
    pub all_parts: Vec<RelatedPart>,
    /// Format → legality string, copied raw.
    pub legalities: BTreeMap<String, String>,
    /// The source `game_changer` (default false).
    pub game_changer: bool,
    /// `digital` is true, or `games` is a non-empty list without `"paper"`.
    pub digital_only: bool,
    /// Current face or ordered multi-face fingerprint (REQ-ING-012).
    pub rules_text_hash: String,
    /// Mismatch and shape flags, sorted, without duplicates.
    pub diagnostics: Vec<Diagnostic>,
}

fn opt_str(s: Option<&String>) -> Value {
    s.map_or(Value::Null, |s| Value::String(s.clone()))
}

fn opt_mask(m: Option<ColorBitmask>) -> Value {
    m.map_or(Value::Null, |m| Value::from(m.bits()))
}

fn str_list(v: &[String]) -> Value {
    Value::Array(v.iter().cloned().map(Value::String).collect())
}

impl NormalizedFace {
    /// The face as JSON (camelCase members; `manaCost` printed with
    /// `ManaCostDSL::print_optional`, or null for no cost). `handModifier` and `lifeModifier`
    /// are written only when the source has them, so every other record keeps its bytes.
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        let mut value = json!({
            "name": self.name,
            "manaCost": self.mana_cost.as_ref().map_or(Value::Null, |c| {
                Value::String(ManaCostDSL::print_optional(Some(c)))
            }),
            "manaCostText": opt_str(self.mana_cost_text.as_ref()),
            "supertypes": str_list(&self.supertypes),
            "cardTypes": str_list(&self.card_types),
            "subtypes": str_list(&self.subtypes),
            "rulesText": opt_str(self.rules_text.as_ref()),
            "power": opt_str(self.power.as_ref()),
            "toughness": opt_str(self.toughness.as_ref()),
            "loyalty": opt_str(self.loyalty.as_ref()),
            "defense": opt_str(self.defense.as_ref()),
            "colors": opt_mask(self.colors),
            "colorIndicator": opt_mask(self.color_indicator),
            "computedColors": self.computed_colors.bits(),
        });
        for (member, modifier) in [
            ("handModifier", &self.hand_modifier),
            ("lifeModifier", &self.life_modifier),
        ] {
            if let Some(modifier) = modifier {
                value[member] = Value::String(modifier.clone());
            }
        }
        value
    }
}

impl NormalizedCardRecord {
    /// The record as JSON with camelCase members (`serde_json`'s map keeps them sorted, a fixed
    /// order).
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        let mut record = json!({
            "cardDefId": self.card_def_id,
            "name": self.name,
            "layout": self.layout,
            "faces": self.faces.iter().map(NormalizedFace::to_json_value).collect::<Vec<_>>(),
            "colorIdentity": self.color_identity.bits(),
            "sourceColorIdentity": opt_mask(self.source_color_identity),
            "manaValue": self.mana_value,
            "keywords": str_list(&self.keywords),
            "allParts": self.all_parts.iter().map(|p| json!({
                "id": opt_str(p.id.as_ref()),
                "component": opt_str(p.component.as_ref()),
                "name": opt_str(p.name.as_ref()),
            })).collect::<Vec<_>>(),
            "legalities": self.legalities.iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect::<Map<String, Value>>(),
            "gameChanger": self.game_changer,
            "digitalOnly": self.digital_only,
            "rulesTextHash": self.rules_text_hash,
            "diagnostics": self.diagnostics.iter().map(|d| d.as_str()).collect::<Vec<_>>(),
        });
        if let Some(lengths) = self.sticker_name_lengths {
            record["stickerNameLengths"] = json!(lengths);
        }
        if let Some(lights) = &self.venue_lights {
            record["venueLights"] = json!(lights);
        }
        record
    }
}

/// Why a source object was rejected: a fixed reason, never input text. The wire strings
/// ([`RejectReason::as_string`]) are `notObject`, `notGameplayObject`, `sourceIdShape`,
/// `duplicateSourceId`, `missingField:<field>`, `fieldType:<field>`, `unknownColor:<field>`,
/// `manaCostParse` and `tooManyFaces`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RejectReason {
    /// The element is not a JSON object (or did not parse).
    NotObject,
    /// The object has no `source_id` (not a gameplay object).
    NotGameplayObject,
    /// The `source_id` is not a lowercase UUID shape.
    SourceIdShape,
    /// The `source_id` was already seen (the first object is kept).
    DuplicateSourceId,
    /// A required field is missing.
    MissingField(&'static str),
    /// A field has the wrong JSON type.
    FieldType(&'static str),
    /// A color letter list holds something other than `W U B R G`.
    UnknownColor(&'static str),
    /// A mana cost does not parse.
    ManaCostParse,
    /// `card_faces` has more than [`MAX_FACES`] entries.
    TooManyFaces,
}

impl RejectReason {
    /// The fixed wire string (`fieldType:<field>` and similar name only a field).
    #[must_use]
    pub fn as_string(&self) -> String {
        match self {
            RejectReason::NotObject => "notObject".to_owned(),
            RejectReason::NotGameplayObject => "notGameplayObject".to_owned(),
            RejectReason::SourceIdShape => "sourceIdShape".to_owned(),
            RejectReason::DuplicateSourceId => "duplicateSourceId".to_owned(),
            RejectReason::MissingField(f) => format!("missingField:{f}"),
            RejectReason::FieldType(f) => format!("fieldType:{f}"),
            RejectReason::UnknownColor(f) => format!("unknownColor:{f}"),
            RejectReason::ManaCostParse => "manaCostParse".to_owned(),
            RejectReason::TooManyFaces => "tooManyFaces".to_owned(),
        }
    }
}

/// A rejected source object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    /// The index of the element in the source array.
    pub index: usize,
    /// The `source_id`, only when it has the UUID shape.
    pub source_id: Option<String>,
    /// The fixed reason.
    pub reason: RejectReason,
}

impl Rejection {
    /// The rejection as JSON (`index`, `sourceId`, `reason`).
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        json!({
            "index": self.index,
            "sourceId": opt_str(self.source_id.as_ref()),
            "reason": self.reason.as_string(),
        })
    }
}

type Obj = Map<String, Value>;

/// An optional string field: absent or null is `None`; any other non-string is a type error.
fn get_str(
    o: &Obj,
    key: &'static str,
    field: &'static str,
) -> Result<Option<String>, RejectReason> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(RejectReason::FieldType(field)),
    }
}

fn get_bool(o: &Obj, key: &'static str) -> Result<Option<bool>, RejectReason> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(RejectReason::FieldType(key)),
    }
}

fn get_str_list(
    o: &Obj,
    key: &'static str,
    field: &'static str,
) -> Result<Option<Vec<String>>, RejectReason> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.clone()),
                _ => Err(RejectReason::FieldType(field)),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(RejectReason::FieldType(field)),
    }
}

fn get_colors(
    o: &Obj,
    key: &'static str,
    field: &'static str,
) -> Result<Option<ColorBitmask>, RejectReason> {
    match get_str_list(o, key, field)? {
        None => Ok(None),
        Some(l) => letters_mask(l.iter().map(String::as_str))
            .map(Some)
            .ok_or(RejectReason::UnknownColor(field)),
    }
}

/// The raw fields of one face before recomputation.
struct RawFace {
    name: String,
    mana_cost_text: Option<String>,
    mana_cost: Option<ManaCostDSL>,
    type_line: Option<String>,
    rules_text: Option<String>,
    power: Option<String>,
    toughness: Option<String>,
    loyalty: Option<String>,
    defense: Option<String>,
    hand_modifier: Option<String>,
    life_modifier: Option<String>,
    colors: Option<ColorBitmask>,
    color_indicator: Option<ColorBitmask>,
}

/// Field names for top-level and per-face reasons.
struct Names {
    name: &'static str,
    mana_cost: &'static str,
    type_line: &'static str,
    rules_text: &'static str,
    power: &'static str,
    toughness: &'static str,
    loyalty: &'static str,
    defense: &'static str,
    hand_modifier: &'static str,
    life_modifier: &'static str,
    colors: &'static str,
    color_indicator: &'static str,
}

const TOP: Names = Names {
    name: "name",
    mana_cost: "mana_cost",
    type_line: "type_line",
    rules_text: "rules_text",
    power: "power",
    toughness: "toughness",
    loyalty: "loyalty",
    defense: "defense",
    hand_modifier: "hand_modifier",
    life_modifier: "life_modifier",
    colors: "colors",
    color_indicator: "color_indicator",
};

const FACE: Names = Names {
    name: "card_faces.name",
    mana_cost: "card_faces.mana_cost",
    type_line: "card_faces.type_line",
    rules_text: "card_faces.rules_text",
    power: "card_faces.power",
    toughness: "card_faces.toughness",
    loyalty: "card_faces.loyalty",
    defense: "card_faces.defense",
    hand_modifier: "card_faces.hand_modifier",
    life_modifier: "card_faces.life_modifier",
    colors: "card_faces.colors",
    color_indicator: "card_faces.color_indicator",
};

fn raw_face(o: &Obj, n: &Names) -> Result<RawFace, RejectReason> {
    let name = get_str(o, "name", n.name)?.ok_or(RejectReason::MissingField(n.name))?;
    let mana_cost_text = get_str(o, "mana_cost", n.mana_cost)?;
    let mana_cost = match &mana_cost_text {
        None => None,
        Some(t) => ManaCostDSL::parse_optional(t).map_err(|_| RejectReason::ManaCostParse)?,
    };
    let rules_text = get_str(o, "oracle_text", n.rules_text)?;
    Ok(RawFace {
        rules_text: rules_text.map(|text| super::terms::rules_text(&text, &name)),
        name,
        mana_cost_text,
        mana_cost,
        type_line: get_str(o, "type_line", n.type_line)?,
        power: get_str(o, "power", n.power)?,
        toughness: get_str(o, "toughness", n.toughness)?,
        loyalty: get_str(o, "loyalty", n.loyalty)?,
        defense: get_str(o, "defense", n.defense)?,
        hand_modifier: get_str(o, "hand_modifier", n.hand_modifier)?,
        life_modifier: get_str(o, "life_modifier", n.life_modifier)?,
        colors: get_colors(o, "colors", n.colors)?,
        color_indicator: get_colors(o, "color_indicator", n.color_indicator)?,
    })
}

/// A type line split on the first em dash (U+2014): supertypes and card types on the left,
/// subtypes on the right (lexical split only, no CR 205 vocabulary validation in this unit).
#[must_use]
pub fn split_type_line(line: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (left, right) = line.split_once('\u{2014}').unwrap_or((line, ""));
    let mut supertypes = Vec::new();
    let mut card_types = Vec::new();
    for w in left.split_whitespace() {
        if SUPERTYPES.contains(&w) {
            supertypes.push(w.to_owned());
        } else {
            card_types.push(super::terms::card_type(w).to_owned());
        }
    }
    let subtypes = super::terms::type_line_subtypes(&card_types, right);
    (supertypes, card_types, subtypes)
}

fn digital_only(digital: Option<bool>, games: Option<&[String]>) -> bool {
    digital == Some(true) || games.is_some_and(|g| !g.is_empty() && !g.iter().any(|x| x == "paper"))
}

/// REQ-ING-012. Hash the normalized face text, type line, mana cost, power,
/// toughness, loyalty and defense, in that order. Each field has an unsigned
/// big-endian 64-bit byte length prefix so adjacent changes cannot cancel out.
/// Missing fields are empty. Type lines are rebuilt from the importer's split.
#[must_use]
pub fn face_hash(face: &NormalizedFace) -> fineprint_base::hash::Digest {
    let mut types = face
        .supertypes
        .iter()
        .chain(&face.card_types)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    if !face.subtypes.is_empty() {
        types.push_str(" — ");
        types.push_str(&face.subtypes.join(" "));
    }
    let mut bytes = Vec::new();
    for field in [
        face.rules_text.as_deref(),
        Some(types.as_str()),
        face.mana_cost_text.as_deref(),
        face.power.as_deref(),
        face.toughness.as_deref(),
        face.loyalty.as_deref(),
        face.defense.as_deref(),
    ] {
        let normalized = crate::tokenize::normalize_text(field.unwrap_or(""));
        bytes.extend_from_slice(&(normalized.len() as u64).to_be_bytes());
        bytes.extend_from_slice(normalized.as_bytes());
    }
    sha256(&bytes)
}

/// The definition carries one source hash. A single face uses its own digest,
/// while a multi-face card hashes the ordered, fixed-width binary face digests.
#[must_use]
pub fn rules_text_hash(faces: &[NormalizedFace]) -> String {
    if let [face] = faces {
        return face_hash(face).to_hex();
    }
    let mut bytes = Vec::new();
    for f in faces {
        bytes.extend_from_slice(face_hash(f).as_bytes());
    }
    sha256(&bytes).to_hex()
}

fn all_parts(o: &Obj) -> Result<Vec<RelatedPart>, RejectReason> {
    match o.get("all_parts") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|p| {
                let Value::Object(p) = p else {
                    return Err(RejectReason::FieldType("all_parts"));
                };
                Ok(RelatedPart {
                    id: get_str(p, "id", "all_parts.id")?,
                    component: get_str(p, "component", "all_parts.component")?,
                    name: get_str(p, "name", "all_parts.name")?,
                })
            })
            .collect(),
        Some(_) => Err(RejectReason::FieldType("all_parts")),
    }
}

fn legalities(o: &Obj) -> Result<BTreeMap<String, String>, RejectReason> {
    match o.get("legalities") {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(m)) => {
            let mut result = BTreeMap::new();
            for (key, value) in m {
                let s = value
                    .as_str()
                    .ok_or(RejectReason::FieldType("legalities"))?;
                if result
                    .insert(super::terms::format(key).to_owned(), s.to_owned())
                    .is_some()
                {
                    return Err(RejectReason::FieldType("legalities"));
                }
            }
            Ok(result)
        }
        Some(_) => Err(RejectReason::FieldType("legalities")),
    }
}

/// The `source_id` of a source object: `Err(NotGameplayObject)` when absent, a type or shape
/// error otherwise.
///
/// # Errors
/// The [`RejectReason`].
pub fn source_id_of(v: &Value) -> Result<String, RejectReason> {
    let Value::Object(o) = v else {
        return Err(RejectReason::NotObject);
    };
    match o.get("oracle_id") {
        None | Some(Value::Null) => Err(RejectReason::NotGameplayObject),
        Some(Value::String(s)) if is_uuid_shape(s) => Ok(s.clone()),
        Some(Value::String(_)) => Err(RejectReason::SourceIdShape),
        Some(_) => Err(RejectReason::FieldType("source_id")),
    }
}

/// Normalizes one Scryfall card object (REQ-ING-002).
///
/// # Errors
/// The fixed [`RejectReason`] of the first problem found; nothing else is rejected.
#[allow(clippy::too_many_lines)]
pub fn normalize_card(v: &Value) -> Result<NormalizedCardRecord, RejectReason> {
    let card_def_id = source_id_of(v)?;
    let Value::Object(o) = v else {
        return Err(RejectReason::NotObject);
    };
    let name = get_str(o, "name", "name")?.ok_or(RejectReason::MissingField("name"))?;
    let layout = get_str(o, "layout", "layout")?.ok_or(RejectReason::MissingField("layout"))?;
    let layout = if layout == "vanguard" {
        "persona".to_owned()
    } else {
        layout
    };
    let top_type_line = get_str(o, "type_line", "type_line")?;
    let mut raw = match o.get("card_faces") {
        None | Some(Value::Null) => vec![raw_face(o, &TOP)?],
        // R12: bound the face count before any per-face allocation.
        Some(Value::Array(fs)) if fs.len() > MAX_FACES => return Err(RejectReason::TooManyFaces),
        Some(Value::Array(fs)) if !fs.is_empty() => fs
            .iter()
            .map(|f| match f {
                Value::Object(f) => raw_face(f, &FACE),
                _ => Err(RejectReason::FieldType("card_faces")),
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(RejectReason::FieldType("card_faces")),
    };
    let multi = o.get("card_faces").is_some_and(Value::is_array);
    let top_colors = get_colors(o, "colors", "colors")?;
    let source_color_identity = get_colors(o, "color_identity", "color_identity")?;
    let mut keywords = get_str_list(o, "keywords", "keywords")?.unwrap_or_default();
    for name in &mut keywords {
        let label = super::terms::keyword(name);
        // A name that no list has is a word of the card, so it reads as the card's text does.
        *name = if label == name.as_str() {
            super::terms::rules_text(name, "")
        } else {
            label.to_owned()
        };
    }
    keywords.sort();
    let games = get_str_list(o, "games", "games")?;
    let digital = get_bool(o, "digital")?;
    let game_changer = get_bool(o, "game_changer")?.unwrap_or(false);
    let all_parts = all_parts(o)?;
    let legalities = legalities(o)?;

    let mut diagnostics = BTreeSet::new();

    // Type lines: a face's own line wins; a face without one takes the matching part of the
    // top-level line split on " // " (one part per face), or the whole line when it has a
    // single part; any other part count is `TypeLineFaceMismatch` and such faces keep no type
    // line (never the whole combined line, whose words would land in the wrong face).
    if multi && raw.iter().any(|f| f.type_line.is_none()) {
        let line = top_type_line.as_deref().unwrap_or_default();
        // At most `raw.len() + 1` parts are inspected: enough to tell an exact count, a single
        // part and an excess apart, without a temporary vector as long as the line (R9).
        let parts: Vec<&str> = line.splitn(raw.len() + 1, " // ").collect();
        if parts.len() == raw.len() {
            for (f, p) in raw.iter_mut().zip(parts) {
                if f.type_line.is_none() {
                    f.type_line = Some(p.to_owned());
                }
            }
        } else if parts.len() == 1 && !line.is_empty() {
            for f in &mut raw {
                if f.type_line.is_none() {
                    f.type_line = Some(line.to_owned());
                }
            }
        } else if !line.is_empty() {
            diagnostics.insert(Diagnostic::TypeLineFaceMismatch);
        }
    }

    let mut faces = Vec::with_capacity(raw.len());
    for f in raw {
        let line = f.type_line.as_deref().unwrap_or("");
        if line.trim().is_empty() {
            diagnostics.insert(Diagnostic::TypeLineEmpty);
        }
        let (supertypes, card_types, subtypes) = split_type_line(line);
        if f.mana_cost.is_none() && layout == "normal" && !card_types.iter().any(|t| t == "Land") {
            diagnostics.insert(Diagnostic::EmptyManaCostUnexpected);
        }
        let base_colors = face_colors(f.mana_cost.as_ref(), f.color_indicator);
        let computed_colors =
            printed_colors(&f.name, f.rules_text.as_deref()).unwrap_or(base_colors);
        faces.push(NormalizedFace {
            name: f.name,
            mana_cost: f.mana_cost,
            mana_cost_text: f.mana_cost_text,
            supertypes,
            card_types,
            subtypes,
            rules_text: f.rules_text,
            power: f.power,
            toughness: f.toughness,
            loyalty: f.loyalty,
            defense: f.defense,
            hand_modifier: f.hand_modifier,
            life_modifier: f.life_modifier,
            colors: f.colors,
            color_indicator: f.color_indicator,
            computed_colors,
        });
    }

    // CR 202.3 (per layout, see recompute::record_mana_value).
    let costs: Vec<Option<&ManaCostDSL>> = faces.iter().map(|f| f.mana_cost.as_ref()).collect();
    let mana_value = record_mana_value(&layout, &costs);
    match o.get("cmc").and_then(Value::as_f64) {
        None => {
            diagnostics.insert(Diagnostic::CmcMissing);
        }
        Some(c) if !c.is_finite() => {
            diagnostics.insert(Diagnostic::CmcMissing);
        }
        Some(c) => {
            if !cmc_matches(c, mana_value) {
                diagnostics.insert(Diagnostic::ManaValueMismatch);
            }
        }
    }

    // CR 903.4, 903.4c, 903.4d: every face (an Adventure's and a DFC's back included; each
    // printed color definitions supplement rather than erase cost and indicator symbols.
    let identity_in: Vec<(ColorBitmask, Option<&str>)> = faces
        .iter()
        .map(|f| {
            (
                super::recompute::union(
                    f.computed_colors,
                    face_colors(f.mana_cost.as_ref(), f.color_indicator),
                ),
                f.rules_text.as_deref(),
            )
        })
        .collect();
    let color_identity = color_identity(&identity_in);
    if source_color_identity.is_some_and(|s| s != color_identity) {
        diagnostics.insert(Diagnostic::ColorIdentityMismatch);
    }

    // Colors cross-check; the source never alters the computed values.
    // A face's own `colors` is compared with that face's computed colors (CR 105.2, 204.2).
    if faces
        .iter()
        .any(|f| f.colors.is_some_and(|s| s != f.computed_colors))
    {
        diagnostics.insert(Diagnostic::ColorsMismatch);
    }
    // The top-level `colors` is the card's colors off the stack: split = both halves combined
    // (CR 709.4, 709.4b), adventure = main face (CR 716.4), flip = normal face (CR 710.2),
    // transform, modal and others = front face (CR 712.6a). Absent (transform and modal_dfc
    // sources carry none) raises nothing.
    let face_masks: Vec<ColorBitmask> = faces.iter().map(|f| f.computed_colors).collect();
    if top_colors.is_some_and(|s| s != record_colors(&layout, &face_masks)) {
        diagnostics.insert(Diagnostic::ColorsMismatch);
    }

    // CR 718. Printed lights belong to a single Venue, not to its
    // rules text. Reject duplicate or invalid faces rather than emitting
    // extra triggers or making an unlit number behave as lit.
    let mut venue_lights = None;
    if matches!(faces.as_slice(), [face] if face.card_types.iter().any(|t| t == "Artifact")
        && face.subtypes.iter().any(|t| t == "Venue"))
        && let Some(value) = o.get("attraction_lights").filter(|v| !v.is_null())
    {
        let invalid = || RejectReason::FieldType("attraction_lights");
        let values = value
            .as_array()
            .filter(|v| (1..=6).contains(&v.len()))
            .ok_or_else(invalid)?;
        let mut lights = Vec::with_capacity(values.len());
        for value in values {
            let face = value
                .as_u64()
                .filter(|n| (1..=6).contains(n))
                .ok_or_else(invalid)?;
            lights.push(u8::try_from(face).map_err(|_| invalid())?);
        }
        lights.sort_unstable();
        if lights.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(invalid());
        }
        venue_lights = Some(lights);
    }
    let sticker_name_lengths = if let Some(raw) = o.get("stickerNameLengths") {
        let invalid = || RejectReason::FieldType("stickerNameLengths");
        let lengths: [u8; 3] = serde_json::from_value(raw.clone()).map_err(|_| invalid())?;
        if !matches!(faces.as_slice(), [face] if face.card_types == ["Stickers"])
            || lengths.contains(&0)
            || lengths.into_iter().map(usize::from).sum::<usize>()
                != name.split_whitespace().count()
        {
            return Err(invalid());
        }
        Some(lengths)
    } else {
        None
    };
    let rules_text_hash = rules_text_hash(&faces);
    let digital_only = digital_only(digital, games.as_deref());

    Ok(NormalizedCardRecord {
        card_def_id,
        name,
        layout,
        faces,
        color_identity,
        source_color_identity,
        mana_value,
        keywords,
        venue_lights,
        sticker_name_lengths,
        all_parts,
        legalities,
        game_changer,
        digital_only,
        rules_text_hash,
        diagnostics: diagnostics.into_iter().collect(),
    })
}

/// The result of normalizing an Oracle Cards array.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OracleImport {
    /// Accepted records by `source_id`.
    pub records: BTreeMap<String, NormalizedCardRecord>,
    /// Rejected source objects, in source order.
    pub rejected: Vec<Rejection>,
}

/// Normalizes a Scryfall Oracle Cards bulk file (JSON array or gzip JSONL). Each element is parsed and
/// normalized on its own; a bad element rejects only itself.
///
/// # Errors
/// [`ArrayError`] for invalid array structure or malformed or oversized gzip JSONL.
pub fn import_oracle_cards(bytes: &[u8]) -> Result<OracleImport, ArrayError> {
    let mut out = OracleImport::default();
    // Streamed (R12): no index of the elements; a structural error found after some elements
    // discards everything built so far, so the result equals the all-or-nothing split.
    super::bulk::visit(bytes, |index, value| {
        let Some(v) = value else {
            out.rejected.push(Rejection {
                index,
                source_id: None,
                reason: RejectReason::NotObject,
            });
            return;
        };
        let id = source_id_of(&v).ok();
        match normalize_card(&v) {
            Ok(r) if out.records.contains_key(&r.card_def_id) => out.rejected.push(Rejection {
                index,
                source_id: Some(r.card_def_id),
                reason: RejectReason::DuplicateSourceId,
            }),
            Ok(r) => {
                out.records.insert(r.card_def_id.clone(), r);
            }
            Err(reason) => out.rejected.push(Rejection {
                index,
                source_id: id,
                reason,
            }),
        }
    })?;
    Ok(out)
}

/// One ruling, in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruling {
    /// The ruling's `source` (such as `wotc`).
    pub source: String,
    /// The `published_at` date string.
    pub published_at: String,
    /// The ruling text.
    pub comment: String,
}

/// The result of importing the Rulings bulk file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RulingsImport {
    /// Rulings by `source_id` (only ids that have a record), each list in source order.
    pub rulings: BTreeMap<String, Vec<Ruling>>,
    /// Rulings whose `source_id` has no record.
    pub unknown_source_id: usize,
    /// Elements that are not ruling objects (wrong shape or types).
    pub invalid: usize,
}

/// Imports the Rulings bulk file and attaches the rulings to `records` by `source_id`.
///
/// # Errors
/// [`ArrayError`] for invalid array structure or malformed or oversized gzip JSONL.
pub fn import_rulings(
    bytes: &[u8],
    records: &BTreeMap<String, NormalizedCardRecord>,
) -> Result<RulingsImport, ArrayError> {
    let mut out = RulingsImport::default();
    // Streamed like `import_oracle_cards` (R12).
    super::bulk::visit(bytes, |_, value| {
        let ruling = value.and_then(|v| {
            let o = v.as_object()?;
            let id = o.get("oracle_id")?.as_str().filter(|s| is_uuid_shape(s))?;
            let field = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
            Some((
                id.to_owned(),
                Ruling {
                    source: field("source")?,
                    published_at: field("published_at")?,
                    comment: field("comment")?,
                },
            ))
        });
        match ruling {
            None => out.invalid += 1,
            Some((id, _)) if !records.contains_key(&id) => out.unknown_source_id += 1,
            Some((id, r)) => out.rulings.entry(id).or_default().push(r),
        }
    })?;
    Ok(out)
}

/// The provenance of one imported source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    /// The bulk entry's `updated_at`, verbatim from the cache metadata (`None` if unknown).
    pub updated_at: Option<String>,
    /// Lowercase hex SHA-256 of the bytes actually read.
    pub sha256: String,
    /// The number of bytes read.
    pub byte_count: u64,
}

impl SourceInfo {
    /// The provenance as JSON (`updatedAt`, `sha256`, `byteCount`).
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        json!({
            "updatedAt": opt_str(self.updated_at.as_ref()),
            "sha256": self.sha256,
            "byteCount": self.byte_count,
        })
    }
}

/// A complete import: provenance, records, rulings, rejections and warnings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportResult {
    /// Provenance of the Oracle Cards file.
    pub oracle_cards: SourceInfo,
    /// Provenance of the Rulings file, when present.
    pub rulings_source: Option<SourceInfo>,
    /// The records and rejections.
    pub oracle: OracleImport,
    /// The rulings by `source_id`.
    pub rulings: BTreeMap<String, Vec<Ruling>>,
    /// Fixed-string warnings (`code` or `code:count`), never input text.
    pub warnings: Vec<String>,
}

impl ImportResult {
    /// The number of records with at least one diagnostic.
    #[must_use]
    pub fn records_with_diagnostics(&self) -> usize {
        self.oracle
            .records
            .values()
            .filter(|r| !r.diagnostics.is_empty())
            .count()
    }

    /// The output file bytes: members in the fixed order `formatVersion`, `sources`,
    /// `records`, `rulings`, `rejected`, `warnings`, one record per line, UTF-8 with a final
    /// newline. Identical results give identical bytes (R3).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let push = |out: &mut Vec<u8>, v: &Value| {
            out.extend_from_slice(serde_json::to_string(v).unwrap_or_default().as_bytes());
        };
        out.extend_from_slice(
            format!("{{\"formatVersion\":{FORMAT_VERSION},\n\"sources\":").as_bytes(),
        );
        push(
            &mut out,
            &json!({
                "oracleCards": self.oracle_cards.to_json_value(),
                "rulings": self.rulings_source.as_ref().map_or(Value::Null, SourceInfo::to_json_value),
            }),
        );
        out.extend_from_slice(b",\n\"records\":[");
        for (i, r) in self.oracle.records.values().enumerate() {
            out.extend_from_slice(if i == 0 { b"\n" } else { b",\n" });
            push(&mut out, &r.to_json_value());
        }
        out.extend_from_slice(b"\n],\n\"rulings\":{");
        for (i, (id, list)) in self.rulings.iter().enumerate() {
            out.extend_from_slice(if i == 0 { b"\n" } else { b",\n" });
            push(&mut out, &Value::String(id.clone()));
            out.push(b':');
            let list: Vec<Value> = list
                .iter()
                .map(|r| {
                    json!({
                        "source": r.source,
                        "publishedAt": r.published_at,
                        "comment": r.comment,
                    })
                })
                .collect();
            push(&mut out, &Value::Array(list));
        }
        out.extend_from_slice(b"\n},\n\"rejected\":");
        push(
            &mut out,
            &Value::Array(
                self.oracle
                    .rejected
                    .iter()
                    .map(Rejection::to_json_value)
                    .collect(),
            ),
        );
        out.extend_from_slice(b",\n\"warnings\":");
        push(
            &mut out,
            &Value::Array(self.warnings.iter().cloned().map(Value::String).collect()),
        );
        out.extend_from_slice(b"}\n");
        out
    }
}
