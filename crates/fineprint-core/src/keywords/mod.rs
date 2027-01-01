// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The keyword macro registry (REQ-DSL-014, SRS 14.7): every keyword ability is defined once, as
//! a parameterized [`KeywordMacro`] that carries its CR reference, parses its parameters from a
//! [`KeywordInstanceAST`]'s `params` and expands into generic AST nodes (STATIC `RULE` effects,
//! TRIGGERED, ACTIVATED and REPLACEMENT abilities) plus the engine-facing [`KeywordFacts`] the
//! combat, damage, SBA and casting seams read.
//!
//! # Extension pattern
//!
//! A keyword family is a `register_<family>(&mut KeywordRegistry)` function that calls
//! [`KeywordRegistry::register`] once per macro ([`register_evergreen`] is the first). Later
//! families add their own function on the same API; a repeated id is
//! [`KeywordError::DuplicateMacro`].
//!
//! # Rules (R3, R4, R12)
//!
//! - The registry is a `BTreeMap`: iteration and [`KeywordRegistry::ids`] are in ascending id
//!   order. No floats, no hash containers, no I/O.
//! - The module branches on keyword ids only (rules vocabulary, SRS 14.6), never on a card id or
//!   name.
//! - `params` are untrusted JSON: every parse failure is a [`KeywordError`], nothing panics.
//!   Values are decoded by reference with the DSL's own depth-bounded decoders.
//! - Generated abilities take the instance's [`AbilityBase`] with the ability id
//!   `"<instance ability id>.k<N>"`, `N` counting from 0 in expansion order.
//!
//! The expansion shapes and parameter keys of the evergreen macros are listed in
//! `docs/DECISIONS.md`, "#70 FP-068 — Keyword macro registry".
//! The payment-method macros and helpers ([`register_payment`]) are in "#73 FP-071 —
//! Payment-method macros".
//! The triggered and static macros ([`register_triggers`]) are in "#74 FP-072 — Triggered and
//! static keyword macros".
//! The keyword actions ([`expand_action`], CR 701) are in "#75 FP-073 — Keyword actions".
//! The remaining keyword families (`ext_a` to `ext_e`, [`KeywordRegistry::with_all`]) and the
//! deferred list ([`DEFERRED_KEYWORDS`]) are in "#76 FP-074".

#![deny(missing_docs)]
// This module defines the expansion as written, which the rest of the crate must not use.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::fmt;

use fineprint_dsl::ability::{
    AbilityAST, AbilityBase, ActivatedAbilityAST, CostAST, KeywordInstanceAST,
    ReplacementAbilityAST, RuleModification, StaticEffect, TriggeredAbilityAST,
};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerSelectorAST};
use serde::Deserialize;
use serde_json::Value;

use crate::combat::damage::Trample;

mod actions;
mod combat;
mod costs;
mod counter_variant;
mod deferred;
mod digital;
mod evergreen;
mod ext_a;
mod ext_b;
mod ext_c;
mod ext_d;
mod ext_e;
mod instance;
mod mana_cost;
mod payment;
mod triggers;

/// CR 702.14a. A named basic landwalk is a particular instance of
/// LANDWALK, never a second keyword granted to the same creature.
pub(crate) fn basic_walk(keyword: &str) -> Option<&'static str> {
    match keyword {
        "PLAINSWALK" => Some("Plains"),
        "ISLANDWALK" => Some("Island"),
        "SWAMPWALK" => Some("Swamp"),
        "MOUNTAINWALK" => Some("Mountain"),
        "FORESTWALK" => Some("Forest"),
        _ => None,
    }
}

/// A compound walk requires all the listed words on a single land.
/// It therefore does not match a request for the unqualified walk.
pub(crate) fn single_walk(instance: &KeywordInstanceAST) -> Option<&str> {
    if instance.keyword != "LANDWALK" {
        return None;
    }
    let [word] = instance
        .params
        .as_ref()?
        .get("types")?
        .as_array()?
        .as_slice()
    else {
        return None;
    };
    if let Some(text) = word.as_str() {
        return Some(text);
    }
    if word["kind"] == "SUBTYPE" && word.get("not").is_none_or(|v| v == false) {
        return word["value"].as_str();
    }
    None
}

/// The names under which `clippy.toml` disallows the methods that read a keyword instance as it is
/// written. They exist only in the unit test build of this crate, which includes all of its code:
/// there the lint applies, and the public API stays free for everyone else.
#[cfg(test)]
mod as_written {
    #[allow(unused_imports)]
    pub(super) use super::{KeywordArgs, KeywordRegistry};
}

#[cfg(test)]
mod actions_tests;
#[cfg(test)]
mod combat_tests;
#[cfg(test)]
mod completeness_tests;
#[cfg(test)]
mod consumer_tests;
#[cfg(test)]
mod costs_tests;
#[cfg(test)]
mod deferred_tests;
#[cfg(test)]
mod evergreen_tests;
#[cfg(test)]
mod ext_a_tests;
#[cfg(test)]
mod ext_b_tests;
#[cfg(test)]
mod ext_c_tests;
#[cfg(test)]
mod ext_d_tests;
#[cfg(test)]
mod ext_e_tests;
#[cfg(test)]
mod instance_tests;
#[cfg(test)]
mod payment_tests;
#[cfg(test)]
mod registry_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod triggers_tests;

pub use actions::{
    ACTION_IDS, ACTION_MACRO_IDS, ActionImpl, ActionMacro, action_impl, action_macro, expand_action,
};
pub(crate) use actions::{AIRBEND_KEY, EARTHBEND_VAR};
pub(crate) use actions::{VILLAINOUS_A, is_adapt, is_forage};
pub(crate) use combat::{BANDS_WITH_OTHER, is_training};
pub use combat::{COMBAT_IDS, register_combat};
pub use costs::{
    AdditionalPayment, COST_IDS, CostChoiceError, CostKind, check_cost_choice, cost_kind,
    paid_times, record_spell_history, register_costs, was_cast_with,
};
pub(crate) use costs::{escape_counters, gift_effect};
pub use deferred::{DEFERRED_KEYWORDS, DeferredKeyword, deferred_keyword};
pub(crate) use digital::PRISMATIC;
pub use digital::{DIGITAL_IDS, register_digital};
pub use evergreen::{EVERGREEN_IDS, register_evergreen};
pub(crate) use ext_a::HAUNTED;
pub use ext_a::{EXT_A_IDS, register_ext_a};
pub use ext_b::{EXT_B_IDS, register_ext_b};
pub use ext_c::{EXT_C_IDS, register_ext_c};
pub(crate) use ext_d::AT_LEAST;
pub use ext_d::{EXT_D_IDS, register_ext_d};
pub(crate) use ext_e::CANT_BE_BEAMED_UP;
pub use ext_e::{EXT_E_IDS, register_ext_e};
pub(crate) use instance::{ALL_KEYWORDS, check_instance, normalized};
pub(crate) use mana_cost::{check_granted, mana_cost_param, with_card_cost};
pub use payment::{
    MethodUse, PAYMENT_IDS, PaymentMethod, PaymentMethodError, Pays, apply_assist, apply_method,
    creatures_pay, method_offer, methods_of, register_payment, waterbend_portion,
};
pub(crate) use triggers::is_evolve;
pub use triggers::{TRIGGER_IDS, register_triggers};

// ---------------------------------------------------------------------------------------------
// Macro definitions
// ---------------------------------------------------------------------------------------------

/// The JSON shape a keyword parameter takes (REQ-DSL-014). The macro's accessors on
/// [`KeywordArgs`] do the decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParamKind {
    /// One `CostAST` object.
    Cost,
    /// A non-empty JSON array of `CostAST` objects.
    CostList,
    /// One quality: an `ObjectSelectorAST` describing a source.
    Quality,
    /// A non-empty JSON array of qualities (some macros accept more forms; see the macro).
    QualityList,
    /// An `ObjectSelectorAST` (some macros accept more forms; see the macro).
    Selector,
    /// A JSON boolean.
    Flag,
    /// A non-negative JSON integer.
    Count,
    /// A `ValueExpressionAST`.
    Value,
    /// A typed generic activation price adjustment (REQ-DSL-007).
    ActivationPrice,
    /// A `PlayerSelectorAST` (keyword actions, REQ-DSL-014).
    Player,
    /// A non-empty JSON string naming a form or a kind (keyword actions, REQ-DSL-014).
    Name,
    /// A `DurationAST` (keyword actions, REQ-DSL-014).
    Duration,
    /// A non-empty JSON array of `Instruction` objects (keyword actions, REQ-DSL-014).
    Instructions,
}

/// One parameter of a keyword macro (REQ-DSL-014).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParamSpec {
    /// The member name in `params`.
    pub name: &'static str,
    /// Its JSON shape.
    pub kind: ParamKind,
    /// Whether the instance must carry it.
    pub required: bool,
}

/// How several instances of one keyword on the same object combine (REQ-DSL-014).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Multiplicity {
    /// The keyword's own rule says "Multiple instances ... are redundant": an instance equal to
    /// an earlier one (same keyword, same params) adds nothing.
    Redundant,
    /// No redundancy rule: each instance functions independently (CR 113.2c).
    Independent,
}

/// A keyword macro (REQ-DSL-014, SRS 14.7): defined once, with its CR reference, its parameters
/// and its expansion.
#[derive(Clone, Copy, Debug)]
pub struct KeywordMacro {
    /// The vocab keyword id, `[A-Z][A-Z0-9_]*`, e.g. `"FIRST_STRIKE"`.
    pub id: &'static str,
    /// The CR heading text, e.g. `"First Strike"`.
    pub name: &'static str,
    /// The CR heading rule, e.g. `"702.7"`, or `EXTENSION_REF` of the rules vocabulary.
    pub cr_ref: &'static str,
    /// Every sub-rule the macro implements, e.g. `["702.7a", "702.7b", "702.7c", "702.7d"]`.
    pub cr_rules: &'static [&'static str],
    /// The parameters.
    pub params: &'static [ParamSpec],
    /// How several instances combine.
    pub multiplicity: Multiplicity,
    /// The expansion. [`KeywordRegistry::expand`] has already refused unknown and missing
    /// parameters; the function decodes them and refuses bad values.
    pub expand: fn(&KeywordArgs<'_>) -> Result<Expansion, KeywordError>,
}

/// Why a keyword could not be registered or expanded (REQ-DSL-014). Never a panic (R12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeywordError {
    /// No macro is registered under this keyword id.
    UnknownKeyword(String),
    /// A macro with this id is already registered.
    DuplicateMacro(String),
    /// A required parameter is absent.
    MissingParam {
        /// The keyword id.
        keyword: String,
        /// The parameter.
        param: String,
    },
    /// The instance carries a parameter the macro does not declare.
    UnknownParam {
        /// The keyword id.
        keyword: String,
        /// The parameter.
        param: String,
    },
    /// A parameter value has the wrong shape.
    BadParam {
        /// The keyword id.
        keyword: String,
        /// The parameter.
        param: String,
        /// What is wrong.
        reason: String,
    },
}

impl fmt::Display for KeywordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeywordError::UnknownKeyword(k) => write!(f, "unknown keyword {k:?}"),
            KeywordError::DuplicateMacro(k) => {
                write!(f, "a keyword macro {k:?} is already registered")
            }
            KeywordError::MissingParam { keyword, param } => {
                write!(f, "keyword {keyword}: missing parameter {param:?}")
            }
            KeywordError::UnknownParam { keyword, param } => {
                write!(f, "keyword {keyword}: unknown parameter {param:?}")
            }
            KeywordError::BadParam {
                keyword,
                param,
                reason,
            } => write!(f, "keyword {keyword}: parameter {param:?}: {reason}"),
        }
    }
}

impl std::error::Error for KeywordError {}

// ---------------------------------------------------------------------------------------------
// Facts and expansions
// ---------------------------------------------------------------------------------------------

/// The keyword facts the engine seams read (REQ-DSL-014): combat damage
/// ([`crate::combat::CombatantFacts`]), the attack solver ([`crate::combat::AttackCandidate`]),
/// the SBA pass, lifelink, the damage results and casting timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeywordFacts {
    /// First strike (CombatantFacts::first_strike).
    pub first_strike: bool,
    /// Double strike (CombatantFacts::double_strike).
    pub double_strike: bool,
    /// Deathtouch (CombatantFacts::deathtouch; the SBA for deathtouch damage).
    pub deathtouch: bool,
    /// Lifelink (the damage results of the damage events).
    pub lifelink: bool,
    /// Indestructible (the lethal-damage and deathtouch SBAs, destroy).
    pub indestructible: bool,
    /// Flash (the casting timing check).
    pub flash: bool,
    /// Defender (AttackCandidate::has_defender).
    pub defender: bool,
    /// Vigilance (AttackCandidate::has_vigilance).
    pub vigilance: bool,
    /// The trample variant (CombatantFacts::trample).
    pub trample: Trample,
    /// Wither (CR 702.80, 120.3d: damage to a creature becomes -1/-1 counters).
    pub wither: bool,
    /// Infect (CR 702.90, 120.3b, 120.3d: damage to a player becomes poison counters, to a
    /// creature -1/-1 counters).
    pub infect: bool,
    /// The total toxic value (CR 702.164b: the sum of every toxic N; CR 120.3g).
    pub toxic: u64,
}

impl Default for KeywordFacts {
    fn default() -> Self {
        KeywordFacts {
            first_strike: false,
            double_strike: false,
            deathtouch: false,
            lifelink: false,
            indestructible: false,
            flash: false,
            defender: false,
            vigilance: false,
            trample: Trample::None,
            wither: false,
            infect: false,
            toxic: 0,
        }
    }
}

/// The rank of a trample variant for [`KeywordFacts::merge`].
const fn trample_rank(t: Trample) -> u8 {
    match t {
        Trample::None => 0,
        Trample::Trample => 1,
        Trample::OverLuminaries => 2,
    }
}

impl KeywordFacts {
    /// Merges `other` into `self` (REQ-DSL-014): the OR of every flag; for trample,
    /// `OverLuminaries` beats `Trample`, which beats `None`; `toxic` is the saturating sum
    /// (CR 702.164b: the total toxic value).
    pub fn merge(&mut self, other: &KeywordFacts) {
        self.first_strike |= other.first_strike;
        self.double_strike |= other.double_strike;
        self.deathtouch |= other.deathtouch;
        self.lifelink |= other.lifelink;
        self.indestructible |= other.indestructible;
        self.flash |= other.flash;
        self.defender |= other.defender;
        self.vigilance |= other.vigilance;
        self.wither |= other.wither;
        self.infect |= other.infect;
        self.toxic = self.toxic.saturating_add(other.toxic);
        if trample_rank(other.trample) > trample_rank(self.trample) {
            self.trample = other.trample;
        }
    }
}

/// The result of expanding keyword instances (REQ-DSL-014): generic abilities and facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expansion {
    /// The generated abilities, in expansion order.
    pub abilities: Vec<AbilityAST>,
    /// The keyword facts.
    pub facts: KeywordFacts,
}

impl Expansion {
    /// Every `RULE` effect of the generated STATIC abilities, in order (REQ-DSL-014).
    #[must_use]
    pub fn rules(&self) -> Vec<&RuleModification> {
        self.abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Static(s) => Some(s),
                _ => None,
            })
            .flat_map(|s| s.effects.iter())
            .filter_map(|e| match e {
                StaticEffect::Rule(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    /// The generated TRIGGERED abilities, in order (REQ-DSL-014).
    #[must_use]
    pub fn triggered(&self) -> Vec<&TriggeredAbilityAST> {
        self.abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Triggered(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// The generated ACTIVATED abilities, in order (REQ-DSL-014).
    #[must_use]
    pub fn activated(&self) -> Vec<&ActivatedAbilityAST> {
        self.abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Activated(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// The generated REPLACEMENT abilities, in order (REQ-DSL-014).
    #[must_use]
    pub fn replacements(&self) -> Vec<&ReplacementAbilityAST> {
        self.abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Replacement(t) => Some(t),
                _ => None,
            })
            .collect()
    }

    /// Appends `other` (its abilities after these; facts merged).
    fn absorb(&mut self, other: Expansion) {
        self.abilities.extend(other.abilities);
        self.facts.merge(&other.facts);
    }
}

// ---------------------------------------------------------------------------------------------
// Arguments
// ---------------------------------------------------------------------------------------------

/// The arguments of one expansion (REQ-DSL-014): the keyword instance and decoding accessors
/// for its `params`. Every accessor returns [`KeywordError::BadParam`] for a value of the wrong
/// shape and never panics (R12).
#[derive(Clone, Copy, Debug)]
pub struct KeywordArgs<'a> {
    /// The keyword instance being expanded.
    pub instance: &'a KeywordInstanceAST,
}

impl<'a> KeywordArgs<'a> {
    /// The arguments for `instance` (REQ-DSL-014).
    #[must_use]
    pub const fn new(instance: &'a KeywordInstanceAST) -> KeywordArgs<'a> {
        KeywordArgs { instance }
    }

    /// The keyword id of the instance.
    #[must_use]
    pub fn keyword(&self) -> &'a str {
        &self.instance.keyword
    }

    /// The raw value of parameter `name`, if present.
    #[must_use]
    pub fn raw(&self, name: &str) -> Option<&'a Value> {
        self.instance.params.as_ref().and_then(|p| p.get(name))
    }

    /// A [`KeywordError::BadParam`] for parameter `name`.
    #[must_use]
    pub fn bad(&self, name: &str, reason: impl Into<String>) -> KeywordError {
        KeywordError::BadParam {
            keyword: self.instance.keyword.clone(),
            param: name.to_owned(),
            reason: reason.into(),
        }
    }

    /// A [`KeywordError::MissingParam`] for parameter `name`.
    #[must_use]
    pub fn missing(&self, name: &str) -> KeywordError {
        KeywordError::MissingParam {
            keyword: self.instance.keyword.clone(),
            param: name.to_owned(),
        }
    }

    /// Decodes `v` as a DSL value (the DSL's strict, depth-bounded decoder; by reference, so a
    /// hostile value is never copied).
    fn decode<T: for<'de> Deserialize<'de>>(
        &self,
        name: &str,
        v: &Value,
    ) -> Result<T, KeywordError> {
        T::deserialize(v).map_err(|e| self.bad(name, e.to_string()))
    }

    /// Parameter `name` as a [`ParamKind::Flag`].
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a boolean.
    pub fn flag(&self, name: &str) -> Result<Option<bool>, KeywordError> {
        match self.raw(name) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(self.bad(name, "must be a boolean")),
        }
    }

    /// Parameter `name` as a [`ParamKind::Count`].
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a non-negative integer.
    pub fn count(&self, name: &str) -> Result<Option<u64>, KeywordError> {
        match self.raw(name) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .map(Some)
                .ok_or_else(|| self.bad(name, "must be a non-negative integer")),
        }
    }

    /// Parameter `name` as a [`ParamKind::Value`].
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a value expression.
    pub fn value(
        &self,
        name: &str,
    ) -> Result<Option<fineprint_dsl::expr::ValueExpressionAST>, KeywordError> {
        self.raw(name).map(|v| self.decode(name, v)).transpose()
    }

    /// Parameter `name` as a [`ParamKind::Cost`].
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a `CostAST` object.
    pub fn cost(&self, name: &str) -> Result<Option<CostAST>, KeywordError> {
        self.raw(name).map(|v| self.decode(name, v)).transpose()
    }

    /// Parameter `name` as a [`ParamKind::CostList`]: a non-empty array of `CostAST` objects.
    /// Costs with X stay unevaluated.
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a non-empty array of costs.
    pub fn cost_list(&self, name: &str) -> Result<Option<Vec<CostAST>>, KeywordError> {
        let Some(v) = self.raw(name) else {
            return Ok(None);
        };
        let Value::Array(items) = v else {
            return Err(self.bad(name, "must be a non-empty array of costs"));
        };
        if items.is_empty() {
            return Err(self.bad(name, "must not be empty"));
        }
        items
            .iter()
            .map(|i| self.decode(name, i))
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// Parameter `name` as a [`ParamKind::Selector`] or [`ParamKind::Quality`].
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not an `ObjectSelectorAST`.
    pub fn selector(&self, name: &str) -> Result<Option<ObjectSelectorAST>, KeywordError> {
        self.raw(name).map(|v| self.decode(name, v)).transpose()
    }

    /// Decodes `v` (a part of parameter `name`) as an `ObjectSelectorAST`.
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when it is not one.
    pub fn selector_of(&self, name: &str, v: &Value) -> Result<ObjectSelectorAST, KeywordError> {
        self.decode(name, v)
    }

    /// Decodes `v` (a part of parameter `name`) as a `PlayerSelectorAST`.
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when it is not one.
    pub fn player_selector_of(
        &self,
        name: &str,
        v: &Value,
    ) -> Result<PlayerSelectorAST, KeywordError> {
        self.decode(name, v)
    }

    /// Parameter `name` as a [`ParamKind::QualityList`]: a non-empty array of qualities
    /// (`ObjectSelectorAST`s).
    ///
    /// # Errors
    /// [`KeywordError::BadParam`] when present and not a non-empty array of selectors.
    pub fn quality_list(&self, name: &str) -> Result<Option<Vec<ObjectSelectorAST>>, KeywordError> {
        let Some(v) = self.raw(name) else {
            return Ok(None);
        };
        let Value::Array(items) = v else {
            return Err(self.bad(name, "must be a non-empty array of qualities"));
        };
        if items.is_empty() {
            return Err(self.bad(name, "must not be empty"));
        }
        items
            .iter()
            .map(|i| self.selector_of(name, i))
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// The ability id of the `n`-th generated ability: `"<instance ability id>.k<n>"`.
    #[must_use]
    pub fn ability_id(&self, n: usize) -> String {
        format!("{}.k{n}", self.instance.base.ability_id)
    }

    /// The base of the `n`-th generated ability: the instance's base with
    /// [`KeywordArgs::ability_id`].
    #[must_use]
    pub fn base(&self, n: usize) -> AbilityBase {
        let mut base = self.instance.base.clone();
        base.ability_id = self.ability_id(n);
        base
    }
}

/// Refuses unknown parameters (ascending name), then missing required ones (declaration order).
/// The declared flag `countersOnly` leaves out the ability that the required ones describe.
fn check_declared(m: &KeywordMacro, k: &KeywordInstanceAST) -> Result<(), KeywordError> {
    if let Some(params) = &k.params
        && let Some(extra) = params
            .keys()
            .find(|name| !m.params.iter().any(|p| p.name == name.as_str()))
    {
        return Err(KeywordError::UnknownParam {
            keyword: k.keyword.clone(),
            param: extra.clone(),
        });
    }
    if k.params
        .as_ref()
        .is_some_and(|given| given.contains_key(ext_a::COUNTERS_ONLY))
    {
        return Ok(());
    }
    for p in m.params.iter().filter(|p| p.required) {
        if !k.params.as_ref().is_some_and(|ps| ps.contains_key(p.name)) {
            return Err(KeywordError::MissingParam {
                keyword: k.keyword.clone(),
                param: p.name.to_owned(),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------------------------

/// The keyword macro registry (REQ-DSL-014): macros by id, in ascending id order.
#[derive(Clone, Debug, Default)]
pub struct KeywordRegistry {
    macros: BTreeMap<&'static str, KeywordMacro>,
}

impl KeywordRegistry {
    /// An empty registry (REQ-DSL-014).
    #[must_use]
    pub fn new() -> Self {
        KeywordRegistry::default()
    }

    /// A registry with the evergreen macros ([`register_evergreen`]).
    #[must_use]
    pub fn evergreen() -> Self {
        let mut r = KeywordRegistry::new();
        // The evergreen ids are distinct constants, so this cannot fail on an empty registry.
        if register_evergreen(&mut r).is_err() {
            return KeywordRegistry::new();
        }
        r
    }

    /// A registry with the evergreen and the combat macros ([`register_evergreen`] then
    /// [`register_combat`]; REQ-DSL-014).
    #[must_use]
    pub fn with_combat() -> Self {
        let mut r = KeywordRegistry::evergreen();
        // The two families share no id, so this cannot fail on the evergreen registry.
        if register_combat(&mut r).is_err() {
            return KeywordRegistry::evergreen();
        }
        r
    }

    /// A registry with the evergreen, the combat and the cost macros ([`register_evergreen`],
    /// [`register_combat`] then [`register_costs`]; REQ-DSL-014).
    #[must_use]
    pub fn with_costs() -> Self {
        let mut r = KeywordRegistry::with_combat();
        // The three families share no id, so this cannot fail on the combat registry.
        if register_costs(&mut r).is_err() {
            return KeywordRegistry::with_combat();
        }
        r
    }

    /// A registry with the evergreen, the combat, the cost and the payment-method macros
    /// ([`register_evergreen`], [`register_combat`], [`register_costs`] then
    /// [`register_payment`]; REQ-DSL-014).
    #[must_use]
    pub fn with_payment() -> Self {
        let mut r = KeywordRegistry::with_costs();
        // The four families share no id, so this cannot fail on the cost registry.
        if register_payment(&mut r).is_err() {
            return KeywordRegistry::with_costs();
        }
        r
    }

    /// A registry with the evergreen, the combat, the cost, the payment-method and the
    /// triggered and static macros ([`KeywordRegistry::with_payment`] then
    /// [`register_triggers`]; REQ-DSL-014).
    #[must_use]
    pub fn with_triggers() -> Self {
        let mut r = KeywordRegistry::with_payment();
        // The five families share no id, so this cannot fail on the payment registry.
        if register_triggers(&mut r).is_err() {
            return KeywordRegistry::with_payment();
        }
        r
    }

    /// A registry with every family: [`KeywordRegistry::with_triggers`] then [`register_ext_a`]
    /// to [`register_ext_e`] and [`register_digital`] (REQ-DSL-014). The keyword actions are not registry macros; see
    /// [`expand_action`].
    #[must_use]
    pub fn with_all() -> Self {
        let mut r = KeywordRegistry::with_triggers();
        // The families share no id, so this cannot fail on the triggers registry.
        let ok = register_ext_a(&mut r).is_ok()
            && register_ext_b(&mut r).is_ok()
            && register_ext_c(&mut r).is_ok()
            && register_ext_d(&mut r).is_ok()
            && register_ext_e(&mut r).is_ok()
            && register_digital(&mut r).is_ok();
        if !ok {
            return KeywordRegistry::with_triggers();
        }
        r
    }

    /// Registers `m` (REQ-DSL-014).
    ///
    /// # Errors
    /// [`KeywordError::DuplicateMacro`] when a macro with the same id is registered; the
    /// registry is then unchanged.
    pub fn register(&mut self, m: KeywordMacro) -> Result<(), KeywordError> {
        if self.macros.contains_key(m.id) {
            return Err(KeywordError::DuplicateMacro(m.id.to_owned()));
        }
        self.macros.insert(m.id, m);
        Ok(())
    }

    /// The macro registered under `id`, if any.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&KeywordMacro> {
        self.macros.get(id)
    }

    /// Every registered id, ascending.
    #[must_use]
    pub fn ids(&self) -> Vec<&'static str> {
        self.macros.keys().copied().collect()
    }

    /// Every registered macro, in ascending id order.
    pub fn iter(&self) -> impl Iterator<Item = &KeywordMacro> {
        self.macros.values()
    }

    /// Expands one keyword instance (REQ-DSL-014).
    ///
    /// # Errors
    /// [`KeywordError::UnknownKeyword`] for an unregistered keyword;
    /// [`KeywordError::UnknownParam`], [`KeywordError::MissingParam`] and
    /// [`KeywordError::BadParam`] for its parameters.
    pub fn expand(&self, k: &KeywordInstanceAST) -> Result<Expansion, KeywordError> {
        let m = self
            .get(&k.keyword)
            .ok_or_else(|| KeywordError::UnknownKeyword(k.keyword.clone()))?;
        check_declared(m, k)?;
        (m.expand)(&KeywordArgs::new(k))
    }

    /// Expands several keyword instances of one object (REQ-DSL-014): abilities concatenated in
    /// input order, facts merged. For a [`Multiplicity::Redundant`] macro an instance with the
    /// same keyword and the same params as an earlier one adds nothing (absent and empty params
    /// are the same); [`Multiplicity::Independent`] instances always add (CR 113.2c).
    ///
    /// # Errors
    /// The first error of [`KeywordRegistry::expand`], in input order.
    pub fn expand_all(&self, ks: &[KeywordInstanceAST]) -> Result<Expansion, KeywordError> {
        self.expand_each(ks.iter())
    }

    /// [`KeywordRegistry::expand_all`] of borrowed instances.
    fn expand_each<'k>(
        &self,
        ks: impl Iterator<Item = &'k KeywordInstanceAST>,
    ) -> Result<Expansion, KeywordError> {
        let empty = BTreeMap::new();
        let mut seen: Vec<(&str, &BTreeMap<String, Value>)> = Vec::new();
        let mut out = Expansion::default();
        for k in ks {
            let params = k.params.as_ref().unwrap_or(&empty);
            let redundant = self
                .get(&k.keyword)
                .is_some_and(|m| m.multiplicity == Multiplicity::Redundant);
            if redundant && seen.contains(&(k.keyword.as_str(), params)) {
                continue;
            }
            out.absorb(self.expand(k)?);
            if redundant {
                seen.push((k.keyword.as_str(), params));
            }
        }
        Ok(out)
    }
}

// CR 702.124j. The format checks the reciprocal pairing even before
// play. The other ability triggers independently, including in formats
// without leaders and when there is no matching card in the library.
pub(crate) fn named_partner(k: &KeywordInstanceAST) -> Option<TriggeredAbilityAST> {
    let params = k.params.as_ref()?;
    if k.keyword != "PARTNER_WITH" || params.len() != 1 {
        return None;
    }
    let name = params.get("with")?.as_str()?;
    if name.trim().is_empty() {
        return None;
    }
    let player = serde_json::json!({"ref":"TARGET","slot":0});
    let ability=serde_json::from_value(serde_json::json!({
        "kind":"TRIGGERED","abilityId":k.base.ability_id,
        "functionsIn":["BATTLEFIELD"],
        "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
        "targets":[{"slot":0,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
        "effect":[{"op":"MAY","player":player,"body":[
            {"op":"SEARCH_LIBRARY","player":player,"reveal":true,"count":{"LITERAL":1},
             "selector":{"zones":["LIBRARY"],"pred":"HAS_NAME","value":{"name":name}},"toZone":"HAND"},
            {"op":"SHUFFLE","player":player}
        ]}]
    })).ok()?;
    if let AbilityAST::Triggered(a) = ability {
        Some(a)
    } else {
        None
    }
}
