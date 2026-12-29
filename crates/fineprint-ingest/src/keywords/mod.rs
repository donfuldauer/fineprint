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
        // CR 702.124. These variants share a vocabulary entry but
        // carry distinct pairing rules and, for a named partner, a trigger.
        if kinds.contains_key("PARTNER") {
            for (name, id) in [
                ("partner with", "PARTNER_WITH"),
                ("choose a background", "CHOOSE_A_BACKGROUND"),
                ("doctor's companion", "DOCTORS_COMPANION"),
            ] {
                names.insert(name.into(), id);
                kinds.insert(id, Kind::Missing);
            }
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
        // CR 702.29e. Keep the printed quality alongside its cost. Validate
        // the entire type prefix, even if its first word is also a keyword.
        if let Some((prefix, rest)) = lower.split_once("cycling")
            && !prefix.is_empty()
            && rest.starts_with([' ', '—', '{'])
            && self.variant(&lower[..prefix.len() + "cycling".len()]) == Some("CYCLING")
        {
            return Some(("CYCLING", lower));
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
        // CR 702.22a, 702.22c. This form is parameterized banding.
        // "Other" separates the noun from the keyword. The holder
        // must itself match that noun when the band is declared.
        if let Some(noun) = lower.strip_prefix("bands with other ")
            && matches!(self.kinds.get("BANDING"), Some(Kind::Ability))
        {
            let Some(quality) = noun
                .ends_with(" creatures")
                .then(|| crate::grammar::permanent_filter(noun, false))
                .flatten()
            else {
                return Binding::Unsupported("BANDING".into());
            };
            let mut k = KeywordInstanceAST::new(AbilityBase::new(ability_id), "BANDING");
            k.params = Some(BTreeMap::from([("bandsWithOther".into(), quality)]));
            return Binding::Ability(k);
        }
        let Some((id, tail)) = self.split(&lower) else {
            return Binding::Other;
        };
        let kind = self.kinds[id];
        match kind {
            Kind::Direct => return Binding::Direct(id.to_owned()),
            // The leader and pregame hosts implement these without an
            // expansion macro. Require the whole printed marker.
            Kind::Missing if id == "PARTNER_WITH" => {
                // Do not lowercase or split the proper name at a comma.
                let name = text.get("partner with ".len()..).unwrap_or_default().trim();
                if name.is_empty()
                    || name.contains(['~', '{', '}', ';', '\n'])
                    || !name
                        .strip_suffix('.')
                        .unwrap_or(name)
                        .eq_ignore_ascii_case(tail)
                {
                    return Binding::Unsupported(id.into());
                }
                let mut k = KeywordInstanceAST::new(AbilityBase::new(ability_id), id);
                k.params = Some(BTreeMap::from([(
                    "with".into(),
                    Value::String(name.into()),
                )]));
                return Binding::Ability(k);
            }
            Kind::Missing
                if matches!(
                    id,
                    "PARTNER" | "HIDDEN_AGENDA" | "CHOOSE_A_BACKGROUND" | "DOCTORS_COMPANION"
                ) && tail.is_empty() =>
            {
                return Binding::Ability(KeywordInstanceAST::new(AbilityBase::new(ability_id), id));
            }
            Kind::Missing
                if id == "PARTNER"
                    && matches!(
                        tail,
                        "friends forever"
                            | "character select"
                            | "survivors"
                            | "king and queen"
                            | "father & son"
                    ) =>
            {
                let mut k = KeywordInstanceAST::new(AbilityBase::new(ability_id), id);
                k.params = Some(BTreeMap::from([(
                    "variant".into(),
                    Value::String(tail.into()),
                )]));
                return Binding::Ability(k);
            }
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
        for end in line
            .match_indices([',', ';'])
            .map(|(i, _)| i)
            .chain([line.len()])
        {
            if line.as_bytes().get(end) == Some(&b',') {
                let next = line[end + 1..].split([',', ';']).next().unwrap_or_default();
                // CR 702.16g. A list of "from" clauses describes
                // one printed keyword. The macro expands its qualities.
                let group = line[begin..end].trim().to_ascii_lowercase();
                let following = next.trim().to_ascii_lowercase();
                if ["protection from ", "hexproof from "]
                    .iter()
                    .any(|start| group.starts_with(start))
                    && (following.starts_with("from ") || following.starts_with("and from "))
                {
                    continue;
                }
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
            if matches!(ability.anchor.as_deref(), Some("Descend 4" | "Descend 8")) {
                annotations.insert("descend".into());
            }
            // Token and designation metadata can refer to a mode just as to
            // the common text. An unparsed mode still leaves its own gap.
            let modes = match &ability.kind {
                AbilityKind::Modal { modes } => modes.as_slice(),
                _ => &[],
            };
            // CR 207.2d, 700.2h. Metadata can list flavor words from
            // individual bullet points. The action in each mode still
            // passes through the same grammar and validation.
            annotations.extend(
                modes
                    .iter()
                    .filter_map(TokenizedText::mode_caption)
                    .map(str::to_ascii_lowercase),
            );
            for part in std::iter::once(&ability.body).chain(modes) {
                let line = render_tokens(&part.tokens, SELF_REF_PLACEHOLDER).to_ascii_lowercase();
                let words: Vec<_> = line
                    .split(|c: char| !c.is_alphabetic())
                    .filter(|w| !w.is_empty())
                    .collect();
                if words
                    .iter()
                    .any(|w| matches!(*w, "prepared" | "unprepared"))
                {
                    annotations.insert("prepared".into());
                }
                // A predefined subtype can be the object of Gift,
                // or one of several characteristics of the same token.
                if let ["gift", "a", kind @ ("food" | "treasure")] = words.as_slice() {
                    annotations.insert((*kind).to_owned());
                }
                for (n, &word) in words.iter().enumerate() {
                    if matches!(word, "food" | "treasure")
                        && words[n + 1..]
                            .iter()
                            .take_while(|w| {
                                matches!(
                                    **w,
                                    "artifact"
                                        | "creature"
                                        | "or"
                                        | "and"
                                        | "a"
                                        | "food"
                                        | "treasure"
                                        | "clue"
                                        | "token"
                                        | "tokens"
                                )
                            })
                            .any(|w| matches!(*w, "token" | "tokens"))
                    {
                        annotations.insert(word.to_owned());
                    }
                }
                for (n, &token) in words.iter().enumerate() {
                    if !matches!(token, "token" | "tokens") || n == 0 {
                        continue;
                    }
                    let previous = words[n - 1];
                    if previous == "role" {
                        annotations.insert("role token".into());
                    }
                    if self
                        .vocab
                        .predefined_tokens
                        .iter()
                        .any(|t| t.name.eq_ignore_ascii_case(previous))
                    {
                        annotations.insert(previous.to_owned());
                    }
                }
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
                    // CR 702.33b. Two printed kicker costs are distinct
                    // options in the same casting decision. Require two
                    // complete costs, never a partial split of a cost selector.
                    if matches!(&whole,Binding::InvalidParameters(id) if id=="KICKER")
                        && rendered.to_ascii_lowercase().starts_with("kicker ")
                        && let Some((left, right)) = rendered.split_once(" and/or ")
                        && !right.contains(" and/or ")
                        && let (Binding::Ability(a), Binding::Ability(b)) = (
                            self.bind(left, &format!("kw{}", report.fragments.len())),
                            self.bind(
                                &format!("Kicker {right}"),
                                &format!("kw{}", report.fragments.len() + 1),
                            ),
                        )
                        && a.keyword == "KICKER"
                        && b.keyword == "KICKER"
                    {
                        for (text, k) in [(left, a), (right, b)] {
                            let mut binding = Binding::Ability(k);
                            link_words(&mut binding, &mut words);
                            report.fragments.push(Fragment {
                                face,
                                ability,
                                mode,
                                text: text.to_owned(),
                                binding,
                            });
                        }
                    } else if rendered.contains([',', ';'])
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
        // Metadata alone cannot supply the marker. Reject any unsupported
        // variant on a different line in the following pass.
        for fragment in &report.fragments {
            if let Binding::Ability(k) = &fragment.binding
                && matches!(
                    k.keyword.as_str(),
                    "PARTNER"
                        | "HIDDEN_AGENDA"
                        | "CHOOSE_A_BACKGROUND"
                        | "DOCTORS_COMPANION"
                        | "PARTNER_WITH"
                )
            {
                // Some source lists carry both the family and its precise
                // variant. Only a complete printed binding discharges both.
                if k.keyword == "PARTNER_WITH" {
                    report.unsupported.remove("PARTNER");
                    source.remove("PARTNER");
                }
                report.unsupported.remove(&k.keyword);
            }
        }
        let mut seen = BTreeSet::new();
        for fragment in &report.fragments {
            if let Binding::Ability(k) = &fragment.binding {
                let alias = match k.keyword.as_str() {
                    "JUMP_START" => Some("jump"),
                    "HEXPROOF"
                        if k.params.as_ref().is_some_and(|p| {
                            p.contains_key("from") || p.contains_key("abilitiesOnly")
                        }) =>
                    {
                        Some("hexproof from")
                    }
                    _ => None,
                };
                if let Some(alias) = alias {
                    report
                        .unsupported
                        .retain(|name| !name.eq_ignore_ascii_case(alias));
                    source.retain(|name| !name.eq_ignore_ascii_case(alias));
                    source.insert(k.keyword.clone());
                }
            }
        }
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
