// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Bind complete keyword lines and modal options to the engine's macro wire format
//! (REQ-ING-005). This is a pass before the general grammar. Direct instruction
//! actions and unconsumed text remain explicit, so binding never implies AUTO_PARSED.
//! A grammar production that identifies an embedded keyword can call [`Binder::bind`]
//! on just its matched text.

#![deny(missing_docs)]

use crate::tokenize::{
    AbilityKind, SELF_REF_PLACEHOLDER, TokenizedFace, TokenizedText, render_tokens,
};
use fineprint_dsl::{
    ability::{AbilityBase, KeywordInstanceAST},
    text::TextToken,
    vocab::RulesVocabulary,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod params;
#[cfg(test)]
mod tests;

/// The result for one candidate, in input order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    /// Expand with the keyword ability registry.
    Ability(KeywordInstanceAST),
    /// Expand with the action registry. Target references belong to the enclosing instruction.
    Action(KeywordInstanceAST),
    /// A keyword action implemented directly as a DSL instruction. Its operands
    /// still require the general grammar.
    Direct(String),
    /// A vocabulary entry without a macro or direct instruction. Blocks auto-parsing.
    Unsupported(String),
    /// A known macro with parameters the keyword grammar did not fully consume.
    InvalidParameters(String),
    /// A different template must handle this text.
    Other,
}

impl Binding {
    /// The vocabulary id when this fragment starts with a keyword.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Ability(k) | Self::Action(k) => Some(&k.keyword),
            Self::Direct(id) | Self::Unsupported(id) | Self::InvalidParameters(id) => Some(id),
            Self::Other => None,
        }
    }
}

// REQ-DSL-012: link only the selector words that came from the line.
// Predicates synthesized for "monocolored" contain no literal color words
// from the text, so their embedded tests must remain constant.
fn link_words(binding: &mut Binding, words: &mut BTreeMap<String, VecDeque<&str>>) {
    let (Binding::Ability(k) | Binding::Action(k)) = binding else {
        return;
    };
    let Some(params) = &mut k.params else { return };
    for param in params.values_mut() {
        let selectors = match param {
            Value::Array(list) => list.as_mut_slice(),
            single => std::slice::from_mut(single),
        };
        for selector in selectors {
            if let Some(name) = selector.pointer("/value/name").and_then(Value::as_str)
                && let Some(id) = words
                    .get_mut(&name.to_ascii_lowercase())
                    .and_then(VecDeque::pop_front)
            {
                selector["value"] = serde_json::json!({"textToken":id});
            }
        }
    }
}

/// One line, list member or mode. The text is retained even for incomplete parses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fragment {
    /// Zero-based face number.
    pub face: usize,
    /// Zero-based index within that face's abilities.
    pub ability: usize,
    /// Zero-based mode index, or None for the body.
    pub mode: Option<usize>,
    /// Reminder-free text with self references rendered as `~`.
    pub text: String,
    /// Result of matching the whole fragment.
    pub binding: Binding,
}

/// A keyword cross-check warning. Source metadata is never a source of behavior.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Warning {
    /// A keyword id seen in the text but absent from the source list.
    TextOnly(String),
    /// A keyword id (or unrecognized source spelling) absent from the text.
    SourceOnly(String),
}

/// Bindings and diagnostics for one card, across all faces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// All candidate fragments in order.
    pub fragments: Vec<Fragment>,
    /// Disagreements between the text and the source keyword list.
    pub warnings: BTreeSet<Warning>,
    /// IDs without macro implementations, including unknown source keywords.
    /// A nonempty set makes the card UNSUPPORTED.
    pub unsupported: BTreeSet<String>,
}

#[derive(Clone, Copy)]
enum Kind {
    Ability,
    Action,
    Direct,
    Missing,
}

/// A reusable index over a version of the rules vocabulary.
pub struct Binder<'a> {
    vocab: &'a RulesVocabulary,
    names: BTreeMap<String, &'a str>,
    kinds: BTreeMap<&'a str, Kind>,
}

impl<'a> Binder<'a> {
    /// Build once for the whole corpus. Only implemented ids can produce instances.
    pub fn new(vocab: &'a RulesVocabulary) -> Self {
        // A client may supply a newer vocabulary than the one shipped with the
        // engine. Its extra names are recognizable, but cannot be expanded.
        let bundled = RulesVocabulary::bundled().ok();
        let mut names = BTreeMap::new();
        let mut kinds = BTreeMap::new();
        for k in &vocab.keyword_abilities {
            names.insert(k.name.to_ascii_lowercase(), k.id.as_str());
            kinds.insert(
                k.id.as_str(),
                if matches!(k.id.as_str(), "PARTNER" | "HIDDEN_AGENDA" | "VISIT")
                    || !bundled
                        .is_some_and(|b| b.keyword_abilities.iter().any(|entry| entry.id == k.id))
                {
                    Kind::Missing
                } else {
                    Kind::Ability
                },
            );
        }
        for k in &vocab.keyword_actions {
            names.insert(k.name.to_ascii_lowercase(), k.id.as_str());
            let kind = match k.id.as_str() {
                "AMASS"
                | "ATTACH"
                | "BLIGHT"
                | "CAST"
                | "CLOAK"
                | "CONNIVE"
                | "CONVERT"
                | "COUNTER"
                | "CREATE"
                | "DESTROY"
                | "DISCARD"
                | "DISCOVER"
                | "EMPOWER_ALLY"
                | "EXCHANGE"
                | "EXILE"
                | "EXPLORE"
                | "FIGHT"
                | "GOAD"
                | "INCUBATE"
                | "MANIFEST"
                | "MELD"
                | "MILL"
                | "PLAY"
                | "POPULATE"
                | "PROLIFERATE"
                | "REGENERATE"
                | "REVEAL"
                | "SACRIFICE"
                | "SEARCH"
                | "SHUFFLE"
                | "TAP_AND_UNTAP"
                | "THE_RING_TEMPTS_YOU"
                | "TRANSFORM"
                | "VENTURE_INTO_THE_DUNGEON"
                | "VOTE"
                | "WATERBEND" => Kind::Direct,
                _ if bundled
                    .is_some_and(|b| b.keyword_actions.iter().any(|entry| entry.id == k.id)) =>
                {
                    Kind::Action
                }
                _ => Kind::Missing,
            };
            kinds.insert(k.id.as_str(), kind);
        }
        for (alias, id) in [
            ("daybound", "DAYBOUND_AND_NIGHTBOUND"),
            ("nightbound", "DAYBOUND_AND_NIGHTBOUND"),
            ("∞", "INFINITY"),
            ("tap", "TAP_AND_UNTAP"),
            ("untap", "TAP_AND_UNTAP"),
            ("multikicker", "KICKER"),
            ("megamorph", "MORPH"),
        ] {
            if kinds.contains_key(id) {
                names.insert(alias.to_owned(), id);
            }
        }
        Self {
            vocab,
            names,
            kinds,
        }
    }

    // Longest whole name wins ("double strike" before "double"). Cap prefix
    // probing at the longest name, independent of the input line's length.
    fn split<'t>(&self, lower: &'t str) -> Option<(&'a str, &'t str)> {
        let mut found = None;
        for (i, c) in lower.char_indices().take(64) {
            if matches!(c, ' ' | '-' | '—' | '{')
                && let Some(id) = self.names.get(&lower[..i])
            {
                let rest = lower[i..].trim_start();
                found = Some((
                    *id,
                    rest.strip_prefix('—')
                        .or_else(|| {
                            rest.strip_prefix('-')
                                .filter(|r| !r.starts_with(|c: char| c.is_ascii_digit()))
                        })
                        .unwrap_or(rest)
                        .trim_start(),
                ));
            }
        }
        if let Some(id) = self.names.get(lower) {
            return Some((*id, ""));
        }
        if found.is_none() {
            for (suffix, id) in [("walk", "LANDWALK"), (" offering", "OFFERING")] {
                if let Some(q) = lower.strip_suffix(suffix)
                    && self.kinds.contains_key(id)
                {
                    return Some((id, q));
                }
            }
        }
        found
    }

    // The keyword that a source list entry such as "Swampwalk", "Basic landcycling" or
    // "Goblin offering" is a variant of (CR 702.14a, 702.29e, 702.48a). Every word of the
    // quality must be in the vocabulary, so that unknown names stay unknown.
    fn variant(&self, lower: &str) -> Option<&'static str> {
        let known = |word: &str| {
            let word = word.strip_prefix("non").unwrap_or(word);
            self.vocab
                .card_types
                .iter()
                .chain(&self.vocab.supertypes)
                .chain(self.vocab.subtype_groups.iter().flat_map(|g| &g.subtypes))
                .any(|v| v.eq_ignore_ascii_case(word))
        };
        [
            ("walk", "LANDWALK"),
            ("cycling", "CYCLING"),
            (" offering", "OFFERING"),
        ]
        .into_iter()
        .find_map(|(suffix, id)| {
            let quality = lower.strip_suffix(suffix)?;
            let named = id == "CYCLING" && quality == "type"
                || !quality.is_empty() && quality.split(' ').all(known);
            (named && self.kinds.contains_key(id)).then_some(id)
        })
    }

    /// Bind one normalized fragment. The caller supplies a definition-unique ability id.
    #[must_use]
    pub fn bind(&self, text: &str, ability_id: &str) -> Binding {
        let text = text.trim();
        let lower = text.strip_suffix('.').unwrap_or(text).to_ascii_lowercase();
        let Some((id, tail)) = self.split(&lower) else {
            return Binding::Other;
        };
        let kind = self.kinds[id];
        match kind {
            Kind::Direct => return Binding::Direct(id.to_owned()),
            Kind::Missing => return Binding::Unsupported(id.to_owned()),
            _ => {}
        }
        let Some(Value::Object(mut values)) = params::params(self.vocab, id, tail, ability_id)
        else {
            return Binding::InvalidParameters(id.to_owned());
        };
        for (alias, key) in [("multikicker", "multi"), ("megamorph", "megamorph")] {
            if lower.starts_with(alias) {
                values.insert(key.to_owned(), Value::Bool(true));
            }
        }
        let mut k = KeywordInstanceAST::new(AbilityBase::new(ability_id), id);
        if !values.is_empty() {
            k.params = Some(values.into_iter().collect());
        }
        if matches!(kind, Kind::Ability) {
            Binding::Ability(k)
        } else {
            Binding::Action(k)
        }
    }

    // Commas separate both keywords and cost components. Group adjacent
    // components in one pass, then bind each group once. A failed group
    // falls back to its individual fields, since e.g. a discard instruction
    // can also look like a cost. No repeated parsing of growing prefixes.
    fn bind_list(&self, line: &str, start: usize, mut emit: impl FnMut(&str, Binding)) {
        let mut index = start;
        let mut begin = 0;
        for end in line.match_indices(',').map(|(i, _)| i).chain([line.len()]) {
            if end < line.len() {
                let next = line[end + 1..].split(',').next().unwrap_or_default();
                if params::cost_continuation(next) {
                    continue;
                }
            }
            let group = line[begin..end].trim();
            begin = end + 1;
            let group = group.strip_prefix("and ").unwrap_or(group);
            let binding = self.bind(group, &format!("kw{index}"));
            if group.contains(',') && !matches!(binding, Binding::Ability(_) | Binding::Action(_)) {
                for field in group.split(',').map(str::trim) {
                    emit(field, self.bind(field, &format!("kw{index}")));
                    index += 1;
                }
            } else {
                emit(group, binding);
                index += 1;
            }
        }
    }

    /// Bind all tokenized faces before comparing the union against the record's
    /// single `keywords[]` set. Duplicate keyword instances survive in the result.
    #[must_use]
    pub fn card(&self, faces: &[TokenizedFace], keywords: &[String]) -> Report {
        let mut report = Report::default();
        let mut source = BTreeSet::new();
        // Source metadata also labels ability words and predefined tokens.
        // Only classify these as annotations when the text corroborates them.
        // The grammar still has to account for the entire instruction.
        let mut annotations = BTreeSet::new();
        for ability in faces.iter().flat_map(|face| &face.abilities) {
            if let Some(anchor) = &ability.anchor {
                annotations.insert(anchor.to_ascii_lowercase());
            }
            let line =
                render_tokens(&ability.body.tokens, SELF_REF_PLACEHOLDER).to_ascii_lowercase();
            let words = line
                .split(|c: char| !c.is_alphabetic())
                .filter(|word| !word.is_empty());
            let mut previous = "";
            for word in words {
                if matches!(word, "token" | "tokens")
                    && self
                        .vocab
                        .predefined_tokens
                        .iter()
                        .any(|token| token.name.eq_ignore_ascii_case(previous))
                {
                    annotations.insert(previous.to_owned());
                }
                previous = word;
            }
        }
        for name in keywords {
            let key = name.trim().to_ascii_lowercase();
            let id = self
                .names
                .get(&key)
                .copied()
                .or_else(|| self.variant(&key))
                .unwrap_or(name);
            if !self.kinds.contains_key(id) && annotations.contains(&key) {
                continue;
            }
            if matches!(self.kinds.get(id), None | Some(Kind::Missing)) {
                report.unsupported.insert(id.to_owned());
            }
            source.insert(id.to_owned());
        }
        for (face, f) in faces.iter().enumerate() {
            for (ability, a) in f.abilities.iter().enumerate() {
                let mut push = |piece: &TokenizedText, mode, anchor: Option<&str>| {
                    let mut rendered = render_tokens(&piece.tokens, SELF_REF_PLACEHOLDER);
                    if let Some(name) =
                        anchor.filter(|s| self.names.contains_key(&s.to_ascii_lowercase()))
                    {
                        rendered = format!("{name} — {rendered}");
                    }
                    let mut words = BTreeMap::<_, VecDeque<_>>::new();
                    for token in piece.tokens.tokens() {
                        if let TextToken::Word { id, value, .. } = token {
                            words
                                .entry(value.to_ascii_lowercase())
                                .or_default()
                                .push_back(id.as_str());
                        }
                    }
                    let mut whole = self.bind(&rendered, &format!("kw{}", report.fragments.len()));
                    if rendered.contains(',')
                        && matches!(
                            whole,
                            Binding::InvalidParameters(_)
                                | Binding::Other
                                | Binding::Unsupported(_)
                        )
                    {
                        self.bind_list(&rendered, report.fragments.len(), |part, mut binding| {
                            link_words(&mut binding, &mut words);
                            report.fragments.push(Fragment {
                                face,
                                ability,
                                mode,
                                text: part.to_owned(),
                                binding,
                            });
                        });
                    } else {
                        link_words(&mut whole, &mut words);
                        report.fragments.push(Fragment {
                            face,
                            ability,
                            mode,
                            text: rendered,
                            binding: whole,
                        });
                    }
                };
                push(&a.body, None, a.anchor.as_deref());
                if let AbilityKind::Modal { modes } = &a.kind {
                    for (i, m) in modes.iter().enumerate() {
                        push(m, Some(i), None);
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        for fragment in &report.fragments {
            if let Some(id) = fragment.binding.id() {
                seen.insert(id.to_owned());
            }
            if let Binding::Unsupported(id) = &fragment.binding {
                report.unsupported.insert(id.clone());
            }
        }
        report
            .warnings
            .extend(seen.difference(&source).cloned().map(Warning::TextOnly));
        report
            .warnings
            .extend(source.difference(&seen).cloned().map(Warning::SourceOnly));
        report
    }
}
