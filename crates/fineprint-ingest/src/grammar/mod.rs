// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Versioned grammar for stages 3–5 of the card toolchain.
//!
//! A line compiles atomically. Unknown clauses leave the whole ability as residue
//! rather than turning a conditional or modified effect into an unconditional one.
//! A keyword list can contribute several ASTs to the same source ability.
//! A complete parse is only a candidate for validation and smoke testing.

#![deny(missing_docs)]

use crate::import::normalize::NormalizedCardRecord;
use crate::keywords::{Binder, Binding, Fragment, Report};
use crate::tokenize::{
    AbilityKind, TokenizedAbility, TokenizedFace, TokenizerConfig, render_tokens, tokenize_record,
};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::{Origin, ProvenanceDSL};
use fineprint_dsl::text::{NameRefKind, TextToken};
use fineprint_dsl::vocab::RulesVocabulary;

mod activated;
mod modal;
mod replacement;
#[path = "targets.rs"]
mod selection;
mod semantic;
#[path = "static.rs"]
mod statics;
#[cfg(test)]
mod tests;
#[path = "triggers.rs"]
mod trigger;

/// Bump when changing accepted syntax or semantic actions. Embedded in parserVersion.
pub const GRAMMAR_VERSION: &str = "9";

/// Stage 5 output. Each entry in `abilities[face]` corresponds to one tokenized line
/// (including structured abilities with several physical lines).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCard {
    /// The parser provenance to copy into the definition.
    pub source: ProvenanceDSL,
    /// Token streams retained for text-changing effects and diagnostics.
    pub faces: Vec<TokenizedFace>,
    /// Stage 4 bindings and keyword list lint diagnostics.
    pub keywords: Report,
    /// Abilities in face and text order.
    pub abilities: Vec<Vec<ParsedAbility>>,
}

impl ParsedCard {
    /// Necessary syntax gate for AUTO_PARSED. Subsequent validation and generated
    /// smoke tests are mandatory and are deliberately outside the grammar.
    #[must_use]
    pub fn fully_parsed(&self) -> bool {
        !self.faces.is_empty()
            && self.faces.len() == self.abilities.len()
            && self.keywords.unsupported.is_empty()
            && self.faces.iter().zip(&self.abilities).all(|(face, lines)| {
                !face.truncated
                    && face.sections.is_empty()
                    && face.abilities.len() == lines.len()
                    && lines.iter().all(|a| {
                        a.residue.is_empty()
                            && !a.ast.is_empty()
                            && a.supports_native()
                            && a.mode_costs.is_empty()
                    })
            })
    }
}

/// Semantic output and diagnostics for one ability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAbility {
    /// Fully typed ability nodes. Empty when the ability has residue.
    pub ast: Vec<AbilityAST>,
    /// Native operations needing registration and smoke testing before support.
    pub required_native: Vec<String>,
    /// Additional mana payments by mode ID. Status remains gated until the
    /// casting host can consume them alongside the DSL mode set.
    pub mode_costs: std::collections::BTreeMap<String, fineprint_dsl::ability::CostAST>,
    /// Percentage, 100 for an exact parse and 0 for an unknown production.
    pub confidence: u8,
    /// Uncompiled source text. Empty only for complete matches.
    pub residue: String,
}

impl ParsedAbility {
    // Keep reporting native dependencies even when the built-in host supports them.
    pub(crate) fn supports_native(&self) -> bool {
        self.required_native.is_empty()
            || (self
                .required_native
                .iter()
                .all(|id| id == "native.mana.add")
                && self.ast.iter().all(|node| match node {
                    // CR 605.1a. Loyalty abilities use the stack. Their mana
                    // instruction resolves like the same instruction on a spell.
                    AbilityAST::Activated(a) if a.is_loyalty == Some(true) => {
                        a.base.is_mana_ability == Some(false)
                    }
                    AbilityAST::Activated(a) => fineprint_core::api::supports_fixed_mana(a),
                    AbilityAST::Spell(_) => true,
                    _ => false,
                }))
    }
}

/// A reusable parser tied to a particular vocabulary and reminder configuration.
pub struct Grammar<'a> {
    vocab: &'a RulesVocabulary,
    config: &'a TokenizerConfig,
    binder: Binder<'a>,
}

impl<'a> Grammar<'a> {
    /// Construct a parser once per bulk run.
    #[must_use]
    pub fn new(vocab: &'a RulesVocabulary, config: &'a TokenizerConfig) -> Self {
        Self {
            vocab,
            config,
            binder: Binder::new(vocab),
        }
    }

    /// Run tokenization, keyword binding, and grammar parsing on every face.
    #[must_use]
    pub fn parse(&self, record: &NormalizedCardRecord) -> ParsedCard {
        let mut faces = tokenize_record(record, self.vocab, self.config);
        for face in &mut faces {
            modal::group_spree(face);
        }
        let keywords = self.binder.card(&faces, &record.keywords);
        let mut fragments = keywords.fragments.as_slice();
        let mut abilities = Vec::with_capacity(faces.len());
        for (f, face) in faces.iter().enumerate() {
            let mut lines = Vec::with_capacity(face.abilities.len());
            for (a, ability) in face.abilities.iter().enumerate() {
                let n = fragments
                    .iter()
                    .take_while(|p| p.face == f && p.ability == a)
                    .count();
                let (group, rest) = fragments.split_at(n);
                fragments = rest;
                let mut mode_costs = std::collections::BTreeMap::new();
                let ast = (!face.truncated)
                    .then(|| self.compile(ability, group, &format!("f{f}a{a}"), &mut mode_costs))
                    .flatten();
                lines.push(match ast {
                    Some(ast) => ParsedAbility {
                        mode_costs,
                        required_native: ast
                            .iter()
                            .flat_map(|ability| match ability {
                                AbilityAST::Spell(node) => node.effect.as_slice(),
                                AbilityAST::Activated(node) => node.effect.as_slice(),
                                _ => &[],
                            })
                            .filter_map(|op| match op {
                                fineprint_dsl::effect::Instruction::NativeEffect(native) => {
                                    Some(native.id.clone())
                                }
                                _ => None,
                            })
                            .collect(),
                        ast,
                        confidence: 100,
                        residue: String::new(),
                    },
                    None => ParsedAbility {
                        ast: vec![],
                        required_native: vec![],
                        mode_costs,
                        confidence: 0,
                        residue: ability.original.clone(),
                    },
                });
            }
            abilities.push(lines);
        }
        ParsedCard {
            source: ProvenanceDSL {
                rules_text_hash: record.rules_text_hash.clone(),
                origin: Origin::Parser,
                parser_version: Some(format!(
                    "fineprint-ingest/{} grammar/{GRAMMAR_VERSION}",
                    env!("CARGO_PKG_VERSION")
                )),
                override_source: None,
                verified_by: None,
                rules_baseline: format!("CR-{}", self.vocab.cr_effective_date),
            },
            faces,
            keywords,
            abilities,
        }
    }

    fn compile(
        &self,
        line: &TokenizedAbility,
        fragments: &[Fragment],
        id: &str,
        mode_costs: &mut std::collections::BTreeMap<String, fineprint_dsl::ability::CostAST>,
    ) -> Option<Vec<AbilityAST>> {
        if line.section.is_some() || matches!(line.kind, AbilityKind::Chapter { .. }) {
            return None;
        }
        // Only the tokenizer may insert a self placeholder.
        if line.body.tokens.tokens().iter().any(|token| {
            matches!(
                token,
                TextToken::NameRef {
                    kind: NameRefKind::Other,
                    ..
                }
            ) || matches!(token, TextToken::Literal {text,..} if text.contains('~'))
        }) {
            return None;
        }
        // Stage 3 gives tokens contiguous face-wide IDs t1, t2, ... .
        // textSpan uses inclusive zero-based indices into the same stream.
        let index = |t: &TextToken| {
            t.id()
                .strip_prefix('t')?
                .parse::<u32>()
                .ok()?
                .checked_sub(1)
        };
        let tokens = line.body.tokens.tokens();
        let span = (index(tokens.first()?)?, index(tokens.last()?)?);
        if matches!(line.kind, AbilityKind::Modal { .. }) {
            return modal::compile(self.vocab, line, id, span, mode_costs);
        }
        // A keyword action in instruction position must execute as an effect.
        // It is not a keyword ability to grant to the resolving object.
        if matches!(fragments, [Fragment {binding: Binding::Action(k), ..}] if matches!(k.keyword.as_str(), "SCRY" | "SURVEIL"))
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            return semantic::compile(self.vocab, id, span, line.anchor.as_deref(), &text)
                .map(|a| vec![a]);
        }
        if !fragments.is_empty()
            && fragments
                .iter()
                .all(|p| matches!(p.binding, Binding::Ability(_) | Binding::Action(_)))
        {
            return fragments
                .iter()
                .map(|p| match &p.binding {
                    Binding::Ability(k) | Binding::Action(k) => {
                        let mut keyword = k.clone();
                        keyword.base.text_span = Some(span);
                        Some(AbilityAST::Keyword(keyword))
                    }
                    _ => None,
                })
                .collect();
        }
        // A recognized keyword anchor with invalid arguments must not be
        // discarded as a flavor word when its suffix happens to be a spell.
        if line.anchor.is_some()
            && fragments.iter().any(|p| {
                matches!(
                    p.binding,
                    Binding::InvalidParameters(_) | Binding::Unsupported(_)
                )
            })
        {
            return None;
        }
        let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
        if line.anchor.is_none()
            && let Some(outputs) = activated::tap_outputs(&text)
        {
            return outputs
                .into_iter()
                .map(|symbol| {
                    let action = format!("{id}.mana.{}", &symbol[1..2]);
                    let mut node = semantic::compile(
                        self.vocab,
                        &action,
                        span,
                        None,
                        &format!("{{t}}: add {symbol}."),
                    )?;
                    if text.contains("one mana of any color") {
                        let AbilityAST::Activated(ability) = &mut node else {
                            return None;
                        };
                        let [fineprint_dsl::effect::Instruction::NativeEffect(effect)] =
                            ability.effect.as_mut_slice()
                        else {
                            return None;
                        };
                        effect.params.remove("mana")?;
                        effect.params.remove("amount");
                        effect.params.insert(
                            "chosenColor".into(),
                            symbol[1..2].to_ascii_uppercase().into(),
                        );
                    }
                    Some(node)
                })
                .collect();
        }
        semantic::compile(self.vocab, id, span, line.anchor.as_deref(), &text).map(|a| vec![a])
    }
}
