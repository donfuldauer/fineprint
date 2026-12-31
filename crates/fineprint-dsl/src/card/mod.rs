// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Card definition top-level types (REQ-DSL-001, REQ-DSL-002, SRS §14.2).
//!
//! Field names are snake_case in Rust and camelCase in JSON, exactly as the SRS schema. Every
//! struct rejects unknown members (`deny_unknown_fields`), the string enums accept only their
//! declared strings, and optional members must be omitted rather than given as `null` (a
//! `null` `power` or `toughness` is refused by the value-expression decoder itself).
//!
//! The AST positions hold the real typed ASTs (REQ-DSL-003, REQ-DSL-010, REQ-DSL-012;
//! docs/DECISIONS.md, "#232 FP-164 — Typed card AST positions"): `power` and `toughness` are
//! [`ValueExpressionAST`] (a re-export of [`crate::expr::ValueExpressionAST`]), `text` is
//! [`TextTokenStream`] (a re-export of [`crate::text::TextTokenStream`]), `abilities` are
//! [`AbilityAST`] (a re-export of [`crate::ability::AbilityAST`]) and
//! `leaderEligibility.partnerAbilities` are [`PartnerAbilityDSL`], a `KEYWORD` ability. Plain
//! serde therefore decodes every AST position with the strict decoder of its real type: invalid
//! AST content is a decode error, so a value produced by successful decoding holds valid ASTs.
//! That guarantee covers decoded values only. A value constructed or modified in memory through
//! the public fields may hold content the decoder would refuse (for example
//! `ValueExpressionAST::Literal(i64::MAX)` as `power`, which the expression serializer rejects,
//! or a keyword parameter holding a float such as `1.0`), so callers must check values they
//! build or edit in memory by serializing them (an error means invalid content) or by
//! [`CardDefinitionDSL::seal`].
//!
//! Plain serde `Deserialize` performs no version or hash check and is not lossless on its own
//! (for example it accepts a positional array for a struct); it is the unchecked building block
//! for value → JSON → value round trips. [`CardDefinitionDSL::from_json`] is the strict loader
//! for untrusted input: it also requires that decoding lost nothing (which rejects a
//! non-canonical spelling of a valid AST) and verifies the hash over the checked input. Only
//! sealed values ([`CardDefinitionDSL::seal`]) carry the guarantee
//! `from_json(&v.to_canonical_json()?) == v`.

use std::collections::BTreeMap;
use std::fmt;

use fineprint_base::hash::sha256;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

use crate::canonical::{self, CanonicalError};
use crate::mana::ManaCostDSL;

mod version;

pub use version::{DSL_MAJOR, DSL_VERSION, DslVersion, DslVersionError, check_dsl_version};

#[cfg(test)]
mod tests;

/// Declares a fieldless enum whose JSON form is a fixed string per variant, with `ALL` and
/// `as_str`.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        $name:ident; $n:literal; $( $(#[$vmeta:meta])* $variant:ident => $text:literal ),+ $(,)?
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
        pub enum $name {
            $( $(#[$vmeta])* #[serde(rename = $text)] $variant, )+
        }

        // Only a JSON string naming a declared variant is accepted; serde's derived decoder would
        // also accept a singleton object such as `{"VARIANT":null}`.
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                deserializer.deserialize_str(EnumVisitor {
                    expecting: stringify!($name),
                    variants: &[ $( $text ),+ ],
                    from_str: |text| $name::ALL.into_iter().find(|v| v.as_str() == text),
                })
            }
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; $n] = [ $( $name::$variant ),+ ];

            /// The JSON string of this variant.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( $name::$variant => $text, )+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

/// Visitor shared by the [`string_enum!`] types: accepts a string and maps it to a variant.
struct EnumVisitor<T> {
    /// Type name for error messages.
    expecting: &'static str,
    /// The declared variant strings, for the unknown-variant error.
    variants: &'static [&'static str],
    /// Variant for an exact declared string.
    from_str: fn(&str) -> Option<T>,
}

impl<T> de::Visitor<'_> for EnumVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a {} string", self.expecting)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        (self.from_str)(text).ok_or_else(|| E::unknown_variant(text, self.variants))
    }
}

string_enum! {
    /// Layout behavior of a card definition (SRS §4.2).
    LayoutBehavior; 25;
    /// `NORMAL`.
    Normal => "NORMAL",
    /// `SPLIT`.
    Split => "SPLIT",
    /// `ROOM`.
    Room => "ROOM",
    /// `FLIP`.
    Flip => "FLIP",
    /// `LEVELER`.
    Leveler => "LEVELER",
    /// `DFC_NONMODAL`.
    DfcNonmodal => "DFC_NONMODAL",
    /// `DFC_MODAL`.
    DfcModal => "DFC_MODAL",
    /// `MELD`.
    Meld => "MELD",
    /// `SAGA`.
    Saga => "SAGA",
    /// `ADVENTURER`.
    Adventurer => "ADVENTURER",
    /// `CLASS`.
    Class => "CLASS",
    /// `VENUE`.
    Venue => "VENUE",
    /// `PROTOTYPE`.
    Prototype => "PROTOTYPE",
    /// `CASE`.
    Case => "CASE",
    /// `OMEN`.
    Omen => "OMEN",
    /// `STATION`.
    Station => "STATION",
    /// `PREPARATION`.
    Preparation => "PREPARATION",
    /// `MUTATE`.
    Mutate => "MUTATE",
    /// `TOKEN`.
    Token => "TOKEN",
    /// `DFC_TOKEN`.
    DfcToken => "DFC_TOKEN",
    /// `PLANAR`.
    Planar => "PLANAR",
    /// `SCHEME`.
    Scheme => "SCHEME",
    /// `PERSONA`.
    Persona => "PERSONA",
    /// `INTRIGUE`.
    Intrigue => "INTRIGUE",
    /// `DUNGEON`.
    Dungeon => "DUNGEON",
}

string_enum! {
    /// Role of a face within its card (SRS §14.2 `faceKind`).
    FaceKind; 10;
    /// `MAIN`.
    Main => "MAIN",
    /// `BACK`.
    Back => "BACK",
    /// `LEFT_HALF`.
    LeftHalf => "LEFT_HALF",
    /// `RIGHT_HALF`.
    RightHalf => "RIGHT_HALF",
    /// `ADVENTURE`.
    Adventure => "ADVENTURE",
    /// `OMEN`.
    Omen => "OMEN",
    /// `PREPARE_SPELL`.
    PrepareSpell => "PREPARE_SPELL",
    /// `PROTOTYPE`.
    Prototype => "PROTOTYPE",
    /// `FLIPPED`.
    Flipped => "FLIPPED",
    /// `MELD_RESULT`.
    MeldResult => "MELD_RESULT",
}

string_enum! {
    /// Support status of a definition. This type only carries the status; no code path in this
    /// module assigns `VERIFIED` (R11).
    SupportStatus; 4;
    /// `VERIFIED`: earned only through passing behavioral tests.
    Verified => "VERIFIED",
    /// `AUTO_PARSED`.
    AutoParsed => "AUTO_PARSED",
    /// `PARTIAL`.
    Partial => "PARTIAL",
    /// `UNSUPPORTED`.
    Unsupported => "UNSUPPORTED",
}

string_enum! {
    /// Who produced a definition (provenance `origin`).
    Origin; 3;
    /// `PARSER`.
    Parser => "PARSER",
    /// `CLIENT_OVERRIDE`.
    ClientOverride => "CLIENT_OVERRIDE",
    /// `MIXED`.
    Mixed => "MIXED",
}

string_enum! {
    /// Legality of a card in one format.
    Legality; 4;
    /// `LEGAL`.
    Legal => "LEGAL",
    /// `BANNED`.
    Banned => "BANNED",
    /// `RESTRICTED`.
    Restricted => "RESTRICTED",
    /// `NOT_LEGAL`.
    NotLegal => "NOT_LEGAL",
}

/// A set of colors as a bitmask: W = 1, U = 2, B = 4, R = 8, G = 16. JSON form: an integer
/// `0..=31`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColorBitmask(u8);

impl ColorBitmask {
    /// The empty set (colorless).
    pub const NONE: ColorBitmask = ColorBitmask(0);
    /// White bit.
    pub const WHITE: ColorBitmask = ColorBitmask(1);
    /// Blue bit.
    pub const BLUE: ColorBitmask = ColorBitmask(2);
    /// Black bit.
    pub const BLACK: ColorBitmask = ColorBitmask(4);
    /// Red bit.
    pub const RED: ColorBitmask = ColorBitmask(8);
    /// Green bit.
    pub const GREEN: ColorBitmask = ColorBitmask(16);

    /// The mask for `bits`, or `None` if any bit above the five colors is set (`bits > 31`).
    #[must_use]
    pub const fn new(bits: u8) -> Option<ColorBitmask> {
        if bits <= 31 {
            Some(ColorBitmask(bits))
        } else {
            None
        }
    }

    /// The raw bits.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl Serialize for ColorBitmask {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}

impl<'de> Deserialize<'de> for ColorBitmask {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bits = u8::deserialize(deserializer)?;
        ColorBitmask::new(bits).ok_or_else(|| {
            serde::de::Error::custom(format_args!("color bitmask {bits} is outside 0..=31"))
        })
    }
}

pub use crate::ability::AbilityAST;
pub use crate::expr::ValueExpressionAST;
pub use crate::text::TextTokenStream;

/// The `kind` every partner ability must have (docs/DECISIONS.md, "#159 FP-140 —
/// PartnerAbilityDSL is a KEYWORD ability").
const PARTNER_KIND: &str = "KEYWORD";

/// A partner ability (leader eligibility, REQ-DSL-010): a real [`AbilityAST`] whose `kind`
/// is `KEYWORD` (docs/DECISIONS.md, "#232 FP-164 — PartnerAbilityDSL newtype"). The field is
/// private, so every value holds a `KEYWORD` ability: [`PartnerAbilityDSL::new`] and the
/// decoder both refuse any other kind. Its JSON form is the ability's JSON form, unchanged; it
/// participates in canonical JSON and the hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct PartnerAbilityDSL(AbilityAST);

impl PartnerAbilityDSL {
    /// Wraps `ability` as a partner ability (REQ-DSL-010).
    ///
    /// # Errors
    /// `a partner ability must be a KEYWORD ability, found kind <kind>` if `ability` is not a
    /// `KEYWORD` ability.
    pub fn new(ability: AbilityAST) -> Result<PartnerAbilityDSL, String> {
        if ability.kind() == PARTNER_KIND {
            Ok(PartnerAbilityDSL(ability))
        } else {
            Err(format!(
                "a partner ability must be a {PARTNER_KIND} ability, found kind {}",
                ability.kind()
            ))
        }
    }

    /// The wrapped `KEYWORD` ability.
    #[must_use]
    pub const fn as_ability(&self) -> &AbilityAST {
        &self.0
    }

    /// The wrapped `KEYWORD` ability, by value.
    #[must_use]
    pub fn into_ability(self) -> AbilityAST {
        self.0
    }
}

impl<'de> Deserialize<'de> for PartnerAbilityDSL {
    /// Decodes a real [`AbilityAST`] with its strict decoder, then requires kind `KEYWORD`.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let ability = AbilityAST::deserialize(deserializer)?;
        PartnerAbilityDSL::new(ability).map_err(de::Error::custom)
    }
}

/// Deserialises a present member as `Some(T)`; an absent member is `None` through
/// `#[serde(default)]`. A present JSON `null` is decoded by `T` itself, and every `T` used here
/// (the real [`ValueExpressionAST`] for `power` and `toughness`, and `manaCost`, `loyalty`,
/// `knownGaps`, ...) refuses `null`, so `null` is an error rather than a silent `None`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Provenance of a definition (JSON member `source`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProvenanceDSL {
    /// Hash of the normalized rules text and characteristics the definition was written against.
    pub rules_text_hash: String,
    /// Who produced the definition.
    pub origin: Origin,
    /// Parser version, if parsed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub parser_version: Option<String>,
    /// Client-supplied identifier of the override's author.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub override_source: Option<String>,
    /// Definition hashes of the tests that earned `VERIFIED`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub verified_by: Option<Vec<String>>,
    /// Rules baseline the definition was checked against.
    pub rules_baseline: String,
}

/// Leader eligibility (JSON member `leaderEligibility`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LeaderEligibilityDSL {
    /// Whether the card can be a leader.
    pub eligible: bool,
    /// Partner-style abilities.
    pub partner_abilities: Vec<PartnerAbilityDSL>,
}

/// One face of a card (SRS §14.2 `CardFaceDSL`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardFaceDSL {
    /// Role of this face.
    pub face_kind: FaceKind,
    /// Face name.
    pub name: String,
    /// Mana cost. `None` = "no mana cost" (member omitted); `Some` cost `{0}` is different.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub mana_cost: Option<ManaCostDSL>,
    /// Color indicator, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color_indicator: Option<ColorBitmask>,
    /// Supertypes.
    pub supertypes: Vec<String>,
    /// Card types.
    pub card_types: Vec<String>,
    /// Subtypes.
    pub subtypes: Vec<String>,
    /// Printed power, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub power: Option<ValueExpressionAST>,
    /// Printed toughness, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub toughness: Option<ValueExpressionAST>,
    /// Printed loyalty, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub loyalty: Option<i64>,
    /// Printed defense, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub defense: Option<i64>,
    /// Hand modifier, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub hand_modifier: Option<i64>,
    /// Life modifier, if any.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub life_modifier: Option<i64>,
    /// Rules text token stream.
    pub text: TextTokenStream,
    /// Abilities.
    pub abilities: Vec<AbilityAST>,
}

/// A power/toughness sticker and its printed ticket cost (CR 123.8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatStickerDSL {
    /// Tickets paid on initial placement.
    pub tickets: u8,
    /// Printed power.
    pub power: u8,
    /// Printed toughness.
    pub toughness: u8,
}

/// A supplementary sheet (CR 123.2). Its ability payloads live on the
/// sole face, so they undergo the same checks as every registered ability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StickerSheetDSL {
    /// Three printed name stickers. One sticker can contain several words.
    pub names: [String; 3],
    /// Number of discrete art markers (CR 123.9).
    pub art_count: u8,
    /// Index of the first ability on the second ability sticker.
    pub ability_split: u8,
    /// Printed ticket costs in order.
    pub ability_costs: [u8; 2],
    /// Two power/toughness stickers in order.
    pub stats: [StatStickerDSL; 2],
}

/// A card definition (SRS §14.2 `CardDefinitionDSL`, REQ-DSL-002).
///
/// Plain serde `Deserialize` does not check `dslVersion` or `definitionHash`; use
/// [`CardDefinitionDSL::from_json`] for untrusted input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CardDefinitionDSL {
    /// Stable card identifier.
    pub card_def_id: String,
    /// DSL schema version, for example `"1.0"`.
    pub dsl_version: String,
    /// SHA-256 (64 lowercase hex) of the canonical JSON of this definition without this member.
    pub definition_hash: String,
    /// Provenance.
    pub source: ProvenanceDSL,
    /// Support status.
    pub support_status: SupportStatus,
    /// Unimplemented clauses (for `PARTIAL`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub known_gaps: Option<Vec<String>>,
    /// Layout behavior.
    pub layout: LayoutBehavior,
    /// Faces, ordered per layout.
    pub faces: Vec<CardFaceDSL>,
    /// Meld partner reference.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub meld_partner: Option<String>,
    /// Precomputed color identity.
    pub color_identity: ColorBitmask,
    /// Leader eligibility.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub leader_eligibility: Option<LeaderEligibilityDSL>,
    /// Format → legality (ordered map, REQ-CORE-006).
    pub legalities: BTreeMap<String, Legality>,
    /// Digital-only flag.
    pub digital_only: bool,
    /// Supplementary sticker sheet. Sheets cannot be used as regular cards.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub sticker_sheet: Option<StickerSheetDSL>,
    /// Token definitions this card can create.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub related_tokens: Option<Vec<String>>,
}

/// JSON member name of the hash, excluded from the hashed bytes.
const DEFINITION_HASH_MEMBER: &str = "definitionHash";

/// JSON member name of the version, checked before the rest is decoded.
const DSL_VERSION_MEMBER: &str = "dslVersion";

impl CardDefinitionDSL {
    /// Validates the partition and printed entries of a supplementary sheet.
    /// The optional field is absent on ordinary cards.
    #[must_use]
    pub fn valid_sticker_sheet(&self) -> bool {
        let Some(sheet) = &self.sticker_sheet else {
            return true;
        };
        let [face] = self.faces.as_slice() else {
            return false;
        };
        let split = usize::from(sheet.ability_split);
        self.layout == LayoutBehavior::Normal
            && face.card_types == ["Stickers"]
            && face.name == sheet.names.join(" ")
            && sheet.names.iter().all(|s| {
                !s.is_empty()
                    && s.len() <= 128
                    && !s.chars().any(char::is_control)
                    && s.split_whitespace().collect::<Vec<_>>().join(" ") == *s
            })
            && (1..=32).contains(&sheet.art_count)
            && (1..face.abilities.len()).contains(&split)
            && face.abilities.len() <= 32
            && !face
                .abilities
                .iter()
                .any(|a| matches!(a, AbilityAST::Spell(_)))
            && sheet.ability_costs.iter().all(|n| (1..=32).contains(n))
            && sheet.stats.iter().all(|s| (1..=32).contains(&s.tickets))
    }

    /// RFC 8785 canonical JSON of the whole definition, including the current
    /// `definitionHash` value (REQ-NFR-006). Works on any value.
    ///
    /// # Errors
    /// [`CanonicalError`] if the value cannot be canonicalised (for example an integer outside
    /// the safe range inside an opaque keyword parameter, or nesting beyond the depth budget).
    pub fn to_canonical_json(&self) -> Result<Vec<u8>, CanonicalError> {
        canonical::to_canonical_vec(self)
    }

    /// SHA-256 (64 lowercase hex characters) of the RFC 8785 bytes of this definition with the
    /// `definitionHash` member omitted, so the result does not depend on the current
    /// `definition_hash` value (REQ-DSL-002, REQ-NFR-006). Works on any value.
    ///
    /// # Errors
    /// [`CanonicalError`] if the value cannot be canonicalised.
    pub fn compute_hash(&self) -> Result<String, CanonicalError> {
        // The borrowed definition is serialised with the top-level member skipped before its
        // value is read, so a stale value is never validated here and no unbounded `Clone`
        // recursion precedes the depth check.
        hash_without_member(canonical::to_checked_value_without_member(
            self,
            DEFINITION_HASH_MEMBER,
        )?)
    }

    /// Returns `self` normalised, with `definition_hash` set to
    /// [`CardDefinitionDSL::compute_hash`].
    ///
    /// Normalising means replacing the value by what its canonical JSON decodes to, through the
    /// typed decoders of every AST position (REQ-DSL-003, REQ-DSL-010, REQ-DSL-012). The
    /// canonical bytes and the hash are unchanged by this; a typed AST that its own serializer
    /// refuses (for example a hand-built keyword parameter holding any float, `1.0` as well as
    /// `2.5`: in memory nothing is normalised) cannot be sealed. Because the version, the
    /// lossless schema and the typed ASTs are all checked, the result `v` satisfies
    /// `CardDefinitionDSL::from_json(&v.to_canonical_json()?) == Ok(v)`. The previous
    /// `definition_hash` is ignored, whatever it contains.
    ///
    /// # Errors
    /// [`CanonicalError::Serialize`] carrying the [`DslVersionError`] message if `dsl_version`
    /// is one [`CardDefinitionDSL::from_json`] would reject (malformed, or a different major
    /// version); [`CanonicalError`] if the value cannot be canonicalised (a hand-built AST that
    /// breaks an invariant of its type fails here, in its serializer);
    /// [`CanonicalError::Serialize`] carrying the decoder's message if the canonical JSON does
    /// not decode again.
    pub fn seal(mut self) -> Result<CardDefinitionDSL, CanonicalError> {
        check_dsl_version(&self.dsl_version)
            .map_err(|e| CanonicalError::Serialize(e.to_string()))?;
        self.definition_hash.clear();
        let bytes = self.to_canonical_json()?;
        let value = canonical::parse_checked(&bytes)?;
        validate_grant_sources(&value).map_err(CanonicalError::Serialize)?;
        let mut sealed: CardDefinitionDSL =
            serde_json::from_value(value).map_err(|e| CanonicalError::Serialize(e.to_string()))?;
        sealed.definition_hash = sealed.compute_hash()?;
        Ok(sealed)
    }

    /// Checks that `definition_hash` equals [`CardDefinitionDSL::compute_hash`] exactly
    /// (uppercase hex is a mismatch). It does not validate ASTs.
    ///
    /// # Errors
    /// [`CardDefinitionError::HashMismatch`], or [`CardDefinitionError::Canonical`] if the hash
    /// cannot be computed.
    pub fn verify_hash(&self) -> Result<(), CardDefinitionError> {
        let computed = self.compute_hash()?;
        if computed == self.definition_hash {
            Ok(())
        } else {
            Err(CardDefinitionError::HashMismatch {
                declared: self.definition_hash.clone(),
                computed,
            })
        }
    }

    /// Checks object provenance before importing a definition already decoded by a client.
    ///
    /// # Errors
    /// As for [`Self::verify_hash`], and a schema error for a reference to a runtime
    /// grant object or a grant reference outside a supported printed template.
    pub fn verify_for_registration(&self) -> Result<(), CardDefinitionError> {
        let value = canonical::to_checked_value_without_member(self, DEFINITION_HASH_MEMBER)?;
        validate_grant_sources(&value).map_err(CardDefinitionError::Schema)?;
        validate_affected(&value).map_err(CardDefinitionError::Schema)?;
        let computed = hash_without_member(value)?;
        if computed != self.definition_hash {
            return Err(CardDefinitionError::HashMismatch {
                declared: self.definition_hash.clone(),
                computed,
            });
        }
        Ok(())
    }

    /// Strict loader for untrusted JSON, in this order:
    ///
    /// (a) valid JSON with no duplicate member names, no unsafe integers, no noncharacters and
    /// no nesting deeper than [`canonical::MAX_DEPTH`]; the document is then taken in its
    /// canonical form (numbers normalised, so `1.0` and `1` load the same);
    /// (b) a top-level object whose `dslVersion` is a string with the engine's major version,
    /// checked before anything else is decoded;
    /// (c) the typed schema, with unknown and missing members rejected; every AST position is
    /// decoded by its real type (value expressions for `power` and `toughness`, a token stream
    /// for `text`, abilities for `abilities`, `KEYWORD` abilities for
    /// `leaderEligibility.partnerAbilities`), so invalid AST content, for example a `null`
    /// `power`, is a [`CardDefinitionError::Schema`] carrying the decoder's message;
    /// decoding must also be lossless: the decoded definition re-serialised must equal the
    /// document exactly, which rejects `null` for an optional member, a positional array where
    /// an object is required, a non-string enum, a non-canonical spelling of a valid AST (for
    /// example an explicit member the type omits) and any other content the typed value would
    /// not reproduce;
    /// (d) the `definitionHash`, compared exactly with the SHA-256 of the RFC 8785 bytes of the
    /// checked document with only the `definitionHash` member removed.
    ///
    /// # Errors
    /// [`CardDefinitionError::Canonical`], [`CardDefinitionError::Schema`],
    /// [`CardDefinitionError::Version`] or [`CardDefinitionError::HashMismatch`].
    pub fn from_json(bytes: &[u8]) -> Result<CardDefinitionDSL, CardDefinitionError> {
        Self::from_checked(canonical::parse_normalized(bytes)?)
    }

    /// As [`CardDefinitionDSL::from_json`], for bytes that must be exactly the ones that
    /// [`CardDefinitionDSL::to_canonical_json`] gives.
    ///
    /// # Errors
    /// As [`CardDefinitionDSL::from_json`], and [`CardDefinitionError::Schema`] for another
    /// spelling of the same content.
    pub fn from_canonical_json(bytes: &[u8]) -> Result<CardDefinitionDSL, CardDefinitionError> {
        let (value, canonical) = canonical::parse_with_form(bytes)?;
        if !canonical {
            return Err(CardDefinitionError::Schema(
                "a card definition must be in canonical form".to_owned(),
            ));
        }
        // Decoding is lossless, so the definition gives these bytes again.
        Self::from_checked(value)
    }

    fn from_checked(value: Value) -> Result<CardDefinitionDSL, CardDefinitionError> {
        let version = match &value {
            Value::Object(map) => match map.get(DSL_VERSION_MEMBER) {
                Some(Value::String(text)) => text,
                Some(_) => {
                    return Err(CardDefinitionError::Schema(
                        "member \"dslVersion\" must be a string".to_owned(),
                    ));
                }
                None => {
                    return Err(CardDefinitionError::Schema(
                        "missing required member \"dslVersion\"".to_owned(),
                    ));
                }
            },
            _ => {
                return Err(CardDefinitionError::Schema(
                    "a card definition must be a JSON object".to_owned(),
                ));
            }
        };
        check_dsl_version(version)?;
        let definition: CardDefinitionDSL = serde_json::from_value(value.clone())
            .map_err(|e| CardDefinitionError::Schema(e.to_string()))?;
        if canonical::to_checked_value(&definition)? != value {
            return Err(CardDefinitionError::Schema(
                "decoding changed the content (for example a null member, a positional array \
                 or a non-object where an object is required, a non-string enum value, or an \
                 AST that is not in its canonical spelling)"
                    .to_owned(),
            ));
        }
        validate_grant_sources(&value).map_err(CardDefinitionError::Schema)?;
        validate_affected(&value).map_err(CardDefinitionError::Schema)?;
        let computed = hash_without_member(value)?;
        if computed != definition.definition_hash {
            return Err(CardDefinitionError::HashMismatch {
                declared: definition.definition_hash,
                computed,
            });
        }
        if !definition.valid_sticker_sheet() {
            return Err(CardDefinitionError::Schema("invalid sticker sheet".into()));
        }
        Ok(definition)
    }
}

// CR 201.5. Grant objects are incarnations, never identities from a card file.
// Inspect the canonical, depth-checked tree including open modification parameters.
// Only an ability that an effect adds in layer 6 can introduce this binding.
fn validate_grant_sources(value: &Value) -> Result<(), String> {
    fn count(v: &Value) -> Result<usize, String> {
        match v {
            Value::Object(m) => {
                let grant = m.get("ref").is_some_and(|r| r == "GRANT_SOURCE");
                if grant && m.contains_key("grantObject") {
                    return Err("a card definition cannot bind grantObject".into());
                }
                m.values()
                    .try_fold(usize::from(grant), |sum, x| Ok(sum + count(x)?))
            }
            Value::Array(a) => a.iter().map(count).sum(),
            _ => Ok(0),
        }
    }
    let total = count(value)?;
    if total == 0 {
        return Ok(());
    }
    // The grants of abilities anywhere in `v`: in a static ability, and in an instruction that
    // starts a continuous effect.
    fn granted(v: &Value, fixed: bool) -> Result<usize, String> {
        match v {
            Value::Object(part) => {
                let fixed = fixed || part.get("kind").is_some_and(|k| k == "STATIC");
                let modification = part.get("modification").unwrap_or(&Value::Null);
                let grant = &modification["ability"];
                if part.get("type").is_some_and(|t| t == "CHAR")
                    && part.get("layer").is_some_and(|l| l == "6")
                    // Its own abilities name the object with SELF.
                    && part.get("affected").is_some_and(|a| a["ref"] != "SELF")
                    && modification["op"] == "ADD_ABILITY"
                    && matches!(grant["kind"].as_str(), Some("ACTIVATED" | "TRIGGERED"))
                {
                    return count(grant);
                }
                // The protection that a static ability gives names its giver.
                if fixed
                    && part.get("type").is_some_and(|t| t == "CHAR")
                    && part.get("affected").is_some_and(|a| a["ref"] != "SELF")
                    && modification["op"] == "ADD_KEYWORD"
                    && modification["keyword"] == "PROTECTION"
                {
                    return count(&modification["params"]);
                }
                part.values()
                    .try_fold(0, |sum, x| Ok(sum + granted(x, fixed)?))
            }
            Value::Array(items) => items.iter().map(|x| granted(x, fixed)).sum(),
            _ => Ok(0),
        }
    }
    let allowed = granted(&value["faces"], false)?;
    if total == allowed {
        Ok(())
    } else {
        Err("GRANT_SOURCE requires a granted ability".into())
    }
}

// CR 613.4b-c. AFFECTED names one object at a time, so only a number that is worked out for each
// changed object can read it, and only from facts that are settled before layer 7. In a test of
// power or toughness it is the tested object, whose own power and toughness can be read too. In a
// comparison about a player it is that player.
fn validate_affected(value: &Value) -> Result<(), String> {
    const HISTORY_OF_PLAYER: [&str; 5] = [
        "LANDS_TAPPED_FOR_MANA_THIS_TURN",
        "LIFE_LOST_THIS_TURN",
        "LIFE_GAINED_THIS_TURN",
        "CARDS_DRAWN_THIS_TURN",
        "SPELLS_CAST_THIS_TURN",
    ];
    fn count(v: &Value) -> usize {
        match v {
            Value::Object(m) => {
                usize::from(m.get("ref").is_some_and(|r| r == "AFFECTED"))
                    + m.values().map(count).sum::<usize>()
            }
            Value::Array(a) => a.iter().map(count).sum(),
            _ => 0,
        }
    }
    // The changed object in the filter of objects that are counted for it.
    fn compared(v: &Value) -> usize {
        let of = match v["pred"].as_str() {
            Some("SAME_AS") => &v["ref"],
            Some("SHARES") => &v["with"]["ref"],
            _ => {
                let inner = v["conditions"].as_array().into_iter().flatten();
                return inner.map(compared).sum::<usize>() + v.get("condition").map_or(0, compared);
            }
        };
        usize::from(of == "AFFECTED")
    }
    fn number(v: &Value, tested: bool) -> usize {
        if let Some(math) = v.get("MATH") {
            return number(&math["lhs"], tested) + number(&math["rhs"], tested);
        }
        let counted = [
            &v["COUNT"],
            &v["DISTINCT"]["selector"],
            &v["AGGREGATE"]["selector"],
        ];
        let compared: usize = counted.into_iter().map(compared).sum();
        if compared > 0 {
            return if tested { 0 } else { compared };
        }
        let read = &v["ATTR"];
        let named = |key: &str| read["attr"].get(key).is_some();
        let settled = named("COUNTERS")
            || !tested && (named("ATTACHED") || named("KEYWORD_SUM"))
            || match read["attr"].as_str() {
                Some("MANA_VALUE") => true,
                Some("COLOR_COUNT" | "ATTACKS_THIS_TURN") => !tested,
                Some("POWER" | "TOUGHNESS" | "BASE_POWER" | "BASE_TOUGHNESS") => tested,
                _ => false,
            };
        usize::from(read["ref"] == "AFFECTED" && settled)
    }
    // The tested player in one side of a comparison. A comparison within it counts its own.
    fn player(v: &Value) -> usize {
        match v {
            Value::Object(m) => {
                let of_object = v["pred"] == "CONTROLLED_BY" || v["pred"] == "OWNED_BY";
                usize::from(of_object && v["player"]["ref"] == "AFFECTED")
                    + usize::from(v["PLAYER_ATTR"]["ref"] == "AFFECTED")
                    + HISTORY_OF_PLAYER
                        .iter()
                        .filter(|query| v["HISTORY"][**query]["player"]["ref"] == "AFFECTED")
                        .count()
                    + usize::from({
                        let dealt = &v["HISTORY"]["DAMAGE_THIS_TURN"]["recipient"];
                        dealt["pred"] == "SAME_AS" && dealt["ref"] == "AFFECTED"
                    })
                    + m.values()
                        .filter(|v| v["pred"] != "COMPARE" && v["pred"] != "HAS_MOST")
                        .map(player)
                        .sum::<usize>()
            }
            Value::Array(a) => a
                .iter()
                .filter(|v| v["pred"] != "COMPARE" && v["pred"] != "HAS_MOST")
                .map(player)
                .sum(),
            _ => 0,
        }
    }
    // CR 601.3. The player who would cast it, in the number that a mana value is compared with.
    fn caster(v: &Value) -> usize {
        match v {
            Value::Object(_) if v["pred"] == "MANA_VALUE" => player(&v["value"]),
            Value::Object(m) => m.values().map(caster).sum(),
            Value::Array(a) => a.iter().map(caster).sum(),
            _ => 0,
        }
    }
    // The controller of the tested object, in the number that its mana value is compared with.
    fn controller(v: &Value) -> usize {
        match v {
            Value::Object(m) => {
                let of_object = v["pred"] == "CONTROLLED_BY" || v["pred"] == "OWNED_BY";
                let its =
                    v["player"]["ref"] == "CONTROLLER_OF" && v["player"]["of"]["ref"] == "AFFECTED";
                usize::from(of_object && its) + m.values().map(controller).sum::<usize>()
            }
            Value::Array(a) => a.iter().map(controller).sum(),
            _ => 0,
        }
    }
    fn allowed(v: &Value) -> usize {
        match v {
            Value::Object(m) => {
                let here =
                    if v["type"] == "RULE" && v["kind"] == "PROHIBITION" && v["action"] == "CAST" {
                        caster(&v["objects"])
                    } else if v["type"] == "RULE" && v["kind"] == "ATTACK_COST" {
                        // CR 508.1h. Each attacker in the amount that is asked for it.
                        count(&v["genericAmount"]).saturating_sub(player(&v["genericAmount"]))
                    } else if m
                        .get("op")
                        .is_some_and(|op| op == "MODIFY_PT" || op == "SET_BASE_PT")
                    {
                        ["power", "toughness"]
                            .iter()
                            .filter_map(|key| m.get(*key))
                            .map(|v| number(v, false))
                            .sum()
                    } else if m
                        .get("pred")
                        .is_some_and(|p| p == "POWER" || p == "TOUGHNESS")
                    {
                        m.get("value").map_or(0, |v| number(v, true))
                    } else if v["pred"] == "MANA_VALUE" && v["value"].get("COUNT").is_some() {
                        controller(&v["value"]["COUNT"])
                    } else if v["pred"] == "COMPARE" {
                        player(&v["lhs"]) + player(&v["rhs"])
                    } else if v["pred"] == "HAS_MOST" {
                        player(&v["value"])
                    } else {
                        0
                    };
                here + m.values().map(allowed).sum::<usize>()
            }
            Value::Array(a) => a.iter().map(allowed).sum(),
            _ => 0,
        }
    }
    if count(value) == allowed(value) {
        Ok(())
    } else {
        Err(
            "AFFECTED is only the object of a COUNTERS, MANA_VALUE, COLOR_COUNT, \
             ATTACKS_THIS_TURN, ATTACHED or KEYWORD_SUM attribute in \
             the power or toughness of MODIFY_PT or SET_BASE_PT, or of a SAME_AS or SHARES test \
             of the objects counted there, or of a POWER, TOUGHNESS, \
             MANA_VALUE or COUNTERS attribute in the value of a POWER or TOUGHNESS test, or the \
             object in the genericAmount of an ATTACK_COST, or the \
             player of a CONTROLLED_BY or OWNED_BY test, of a PLAYER_ATTR or of a HISTORY of \
             life, draws, spells or damage dealt to that player in a COMPARE, or the CONTROLLER_OF it in a COUNT that a \
             MANA_VALUE test compares with, or in \
             the value of a MANA_VALUE test of a PROHIBITION of CAST"
                .into(),
        )
    }
}

/// SHA-256 (lowercase hex) of the RFC 8785 bytes of `value` with its top-level
/// `definitionHash` member removed.
fn hash_without_member(mut value: Value) -> Result<String, CanonicalError> {
    if let Value::Object(map) = &mut value {
        map.remove(DEFINITION_HASH_MEMBER);
    }
    let bytes = canonical::to_canonical_vec(&value)?;
    Ok(sha256(&bytes).to_hex())
}

/// Why [`CardDefinitionDSL::from_json`] rejected a definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardDefinitionError {
    /// Invalid JSON, a duplicate member name or an unsafe integer.
    Canonical(CanonicalError),
    /// A malformed `dslVersion` or a different major version.
    Version(DslVersionError),
    /// The JSON does not match the definition schema.
    Schema(String),
    /// The declared `definitionHash` differs from the computed one.
    HashMismatch {
        /// The `definitionHash` in the input.
        declared: String,
        /// The hash computed from the definition.
        computed: String,
    },
}

impl fmt::Display for CardDefinitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CardDefinitionError::Canonical(e) => write!(f, "card definition JSON rejected: {e}"),
            CardDefinitionError::Version(e) => write!(f, "card definition rejected: {e}"),
            CardDefinitionError::Schema(msg) => {
                write!(f, "card definition does not match the schema: {msg}")
            }
            CardDefinitionError::HashMismatch { declared, computed } => write!(
                f,
                "definitionHash mismatch: declared {declared:?}, computed {computed:?}"
            ),
        }
    }
}

impl std::error::Error for CardDefinitionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CardDefinitionError::Canonical(e) => Some(e),
            CardDefinitionError::Version(e) => Some(e),
            CardDefinitionError::Schema(_) | CardDefinitionError::HashMismatch { .. } => None,
        }
    }
}

impl From<CanonicalError> for CardDefinitionError {
    fn from(e: CanonicalError) -> Self {
        CardDefinitionError::Canonical(e)
    }
}

impl From<DslVersionError> for CardDefinitionError {
    fn from(e: DslVersionError) -> Self {
        CardDefinitionError::Version(e)
    }
}
