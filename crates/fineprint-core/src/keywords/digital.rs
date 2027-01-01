// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Keyword family digital (REQ-DSL-014, REQ-FMT-004): the keyword abilities of `docs/EXT-DIGITAL.md`.
//! The Comprehensive Rules don't know them, so no macro here names a rule.

use fineprint_dsl::ability::{
    AbilityAST, RuleKind, RuleModification, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST, Zone};
use fineprint_dsl::vocab::EXTENSION_REF;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry, Multiplicity,
};

/// The keyword ids of this family (REQ-DSL-014), in ascending order.
pub const DIGITAL_IDS: &[&str] = &[PRISMATIC];

/// Mana can be spent as though it were mana of any color to cast the object as a spell.
pub(crate) const PRISMATIC: &str = "PRISMATIC";

/// Registers the keyword macros of this family on `r` (REQ-DSL-014, REQ-FMT-004).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered.
pub fn register_digital(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    r.register(KeywordMacro {
        id: PRISMATIC,
        name: "Prismatic",
        cr_ref: EXTENSION_REF,
        cr_rules: &[],
        params: &[],
        multiplicity: Multiplicity::Redundant,
        expand: expand_prismatic,
    })
}

/// STATIC k0 on the stack with one RULE `MANA_RULE` `{"action":"SPEND_AS","as":"ANY_COLOR"}` about
/// the object itself. The payment of a spell reads the keyword wherever the card is cast from.
fn expand_prismatic(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let itself = serde_json::to_value(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        .map_err(|e| a.bad("objects", e.to_string()))?;
    let mut rule = RuleModification::new(RuleKind::ManaRule);
    for (key, value) in [
        ("keyword", Value::from(a.keyword())),
        ("action", "SPEND_AS".into()),
        ("as", "ANY_COLOR".into()),
        ("objects", itself),
    ] {
        rule.params.insert(key.into(), value);
    }
    let mut base = a.base(0);
    base.functions_in = Some(vec![Zone::Stack]);
    Ok(Expansion {
        abilities: vec![AbilityAST::Static(StaticAbilityAST {
            base,
            effects: vec![StaticEffect::Rule(rule)],
        })],
        facts: KeywordFacts::default(),
    })
}
