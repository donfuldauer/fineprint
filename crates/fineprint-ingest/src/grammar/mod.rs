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
    AbilityKind, TokenizedAbility, TokenizedFace, TokenizedText, TokenizerConfig, render_tokens,
    tokenize_record,
};
use fineprint_dsl::ability::AbilityAST;
use fineprint_dsl::card::{Origin, ProvenanceDSL};
use fineprint_dsl::text::{NameRefKind, TextToken};
use fineprint_dsl::vocab::RulesVocabulary;
use serde_json::Value;

mod activated;
pub(crate) use activated::{equipment_terms, keyword_payments};
mod actors;
mod amounts;
mod antecedent;
mod chance;
mod chosen;
mod clauses;
mod compound;
mod copies;
mod counters;
mod damage_forms;
mod digital;
mod extras;
mod flow;
mod forms;
mod group_forms;
mod joined_forms;
mod library;
mod library_forms;
mod modal;
mod parts;
mod postponed;
mod quantity_forms;
mod readings;
pub use readings::Readings;
mod relative;
mod replacement;
mod reword;
#[path = "targets.rs"]
mod selection;
pub(crate) use selection::{filter as permanent_filter, subtype as subtype_term};
pub(crate) use selection::{live_filter as live_permanent_filter, typed_card as typed_host};
mod semantic;
mod stack;
#[path = "static.rs"]
mod statics;
pub(crate) use statics::defined_stats;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_engine_b;
#[cfg(test)]
mod tests_event_a;
#[cfg(test)]
mod tests_event_b;
#[cfg(test)]
mod tests_event_c;
#[cfg(test)]
mod tests_group_forms;
#[cfg(test)]
mod tests_joined_forms;
#[cfg(test)]
mod tests_library_forms;
#[cfg(test)]
mod tests_parts;
#[cfg(test)]
mod tests_quantity_forms;
#[cfg(test)]
mod tests_readings;
#[cfg(test)]
mod tests_regained;
#[cfg(test)]
mod tests_shared_forms;
#[cfg(test)]
mod tests_trigger_forms;
mod tokens;
#[path = "triggers.rs"]
mod trigger;
mod trigger_forms;
mod wider;
mod zones;

/// Bump when changing accepted syntax or semantic actions. Embedded in parserVersion.
pub const GRAMMAR_VERSION: &str = "13";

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
                    && face.abilities.iter().zip(lines).all(|(line, a)| {
                        a.residue.is_empty()
                            && (!a.ast.is_empty() || a.reads_reminder(line))
                            && a.supports_native()
                            && a.attached_mode_costs()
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
    /// Additional payments by mode ID, checked against the corresponding
    /// executable mode costs before this ability is eligible for support.
    pub mode_costs: std::collections::BTreeMap<String, fineprint_dsl::ability::CostAST>,
    /// Percentage, 100 for an exact parse and 0 for an unknown production.
    pub confidence: u8,
    /// Uncompiled source text. Empty only for complete matches.
    pub residue: String,
}

/// Gives the targets of the spell abilities of one face numbers of their own, because they are
/// announced together (CR 601.2c) and a number names one target.
fn distinct_targets(lines: &mut [ParsedAbility]) {
    fn numbers(v: &Value, found: &mut std::collections::BTreeSet<u64>) {
        match v {
            Value::Object(map) => {
                found.extend(map.get("slot").and_then(Value::as_u64));
                map.values().for_each(|v| numbers(v, found));
            }
            Value::Array(items) => items.iter().for_each(|v| numbers(v, found)),
            _ => {}
        }
    }
    fn shift(v: &mut Value, by: u64) {
        match v {
            Value::Object(map) => {
                // An ability that this one grants or creates announces its own targets.
                if map.contains_key("abilityId") {
                    return;
                }
                if let Some(slot) = map.get_mut("slot")
                    && let Some(n) = slot.as_u64()
                {
                    *slot = n.saturating_add(by).into();
                }
                map.values_mut().for_each(|v| shift(v, by));
            }
            Value::Array(items) => items.iter_mut().for_each(|v| shift(v, by)),
            _ => {}
        }
    }
    let mut used = std::collections::BTreeSet::new();
    for node in lines.iter_mut().flat_map(|line| &mut line.ast) {
        let AbilityAST::Spell(spell) = &*node else {
            continue;
        };
        if spell.targets.is_none() && spell.modes.is_none() {
            continue;
        }
        let Ok(mut body) = serde_json::to_value(&*node) else {
            continue;
        };
        let mut own = std::collections::BTreeSet::new();
        for key in ["targets", "modes"] {
            numbers(&body[key], &mut own);
        }
        if !own.is_disjoint(&used) {
            let by = used.last().map_or(0, |n: &u64| n.saturating_add(1));
            if let Some(map) = body.as_object_mut() {
                map.values_mut().for_each(|v| shift(v, by));
            }
            if let Ok(moved) = serde_json::from_value(body) {
                *node = moved;
                own = own.into_iter().map(|n| n.saturating_add(by)).collect();
            }
        }
        used.extend(own);
    }
}

impl ParsedAbility {
    /// Whether a person has read `line`, reminder text over several lines, as one without rules.
    pub(crate) fn reads_reminder(&self, line: &TokenizedAbility) -> bool {
        self.ast.is_empty()
            && self.residue.is_empty()
            && self.confidence == 100
            && readings::only_reminder(&line.original)
    }

    pub(crate) fn attached_mode_costs(&self) -> bool {
        self.mode_costs.iter().all(|(id, cost)| {
            self.ast.iter().any(|a| {
                let AbilityAST::Spell(spell) = a else {
                    return false;
                };
                spell.modes.as_ref().is_some_and(|set| {
                    set.modes.iter().any(|m| {
                        m.id == *id && m.cost.as_deref() == Some(std::slice::from_ref(cost))
                    })
                })
            })
        })
    }

    // Keep reporting native dependencies even when the built-in host supports them.
    pub(crate) fn supports_native(&self) -> bool {
        self.required_native.iter().all(|id| {
            matches!(
                id.as_str(),
                "native.action.learn"
                    | "native.copy.cast_copy_of_card"
                    | "native.action.open_a_venue"
                    | "native.action.phase"
                    | "native.action.foretell"
                    | "native.action.plot"
                    | "native.action.roll_to_visit_your_venues"
                    | "native.action.travel"
                    | "native.action.assemble"
                    | "native.action.behold"
                    | "native.action.claim_prize"
                    | "native.action.clash"
                    | "native.action.door"
                    | "native.action.time_travel"
                    | "native.action.heal"
                    | "native.turn.extra_phase"
                    | "native.turn.restart_game"
                    | "native.turn.extra_step"
                    | "native.turn.extra_turn"
                    | "native.turn.skip"
                    | "native.turn.end_turn"
                    | "native.game.result"
                    | "native.game.reverse_turn_order"
                    | "native.mana.lose"
                    | "native.action.sacrifice_unless_paid"
                    | "native.mana.add_cost_of"
                    | "native.mana.note_spent"
                    | "native.permanent.become_copy"
                    | "native.permanent.flip"
                    | "native.counters.ignore_to_adapt"
                    | "native.counters.move"
                    | "native.zone.reorder_graveyard"
                    | "native.link.give"
                    | "native.ability.gain"
                    | "native.ability.resolves_anyway"
                    | "native.ability.share"
                    | "native.ability.uncopyable"
                    | "native.action.sacrifice_each"
                    | "native.choice.cast_spell"
                    | "native.choice.word"
                    | "native.combat.destroy_blocked"
                    | "native.damage.last_source"
                    | "native.spell.exchange_control"
                    | "native.spell.gain_control"
                    | "native.spell.give_ability"
                    | "native.spell.random_targets"
                    | "native.zone.chosen_pile"
                    | "native.trigger.unless_paid"
                    | "native.action.discard_or_sacrifice"
                    | "native.card.change_owner"
                    | "native.choice.numbers"
                    | "native.attach.return_auras"
                    | "native.choice.bid"
                    | "native.choice.each"
                    | "native.choice.guess"
                    | "native.choice.offer"
                    | "native.combat.exchange_blocks"
                    | "native.control.play_card"
                    | "native.control.spell"
                    | "native.spell.cast_face_down"
                    | "native.spell.counter_if_destroys"
                    | "native.spell.delay"
                    | "native.spell.put_back"
                    | "native.zone.exile_noted"
                    | "native.zone.return_noted"
                    | "native.zone.split_piles"
                    | "native.note.creature_type"
                    | "native.control.pass"
                    | "native.life.redistribute"
                    | "native.permanent.reveal_face_down"
                    | "native.player.keep"
                    | "native.text.change"
                    | "native.zone.random_pile"
                    | "native.choice.note_type"
                    | "native.combat.block_piles"
                    | "native.copy.each_other_opponent"
                    | "native.counters.remove_all"
                    | "native.library.name_top"
                    | "native.library.search_split"
                    | "native.play.open_zone"
                    | "native.text.exchange"
                    | "native.subgame.start"
                    | "native.choice.divided"
                    | "native.copy.abilities"
                    | "native.stack.choose_new_targets"
                    | "native.zone.return_in_untap_step"
                    | "native.zone.sacrifice_and_return"
                    | "native.permanent.unattach"
                    | "native.spell.double_x"
                    | "native.spell.set_x"
                    | "native.spell.to_library_instead"
                    | "native.combat.become_attacking"
                    | "native.counters.each_kind"
                    | "native.turn.end_combat"
                    | "native.combat.reselect_attack"
                    | "native.turn.control_player"
                    | "native.outside.cast"
                    | "native.outside.permit"
                    | "native.outside.take"
                    | "native.action.meld"
                    | "native.digital"
            )
        }) || (self
            .required_native
            .iter()
            .all(|id| matches!(id.as_str(), "native.choice.store" | "native.choice.reveal" | "native.choice.each" | "native.choice.bid"))
            // CR 607.2d. Only an ability of a permanent has a place to keep its choice.
            && self.ast.iter().all(|node| {
                matches!(node, AbilityAST::Triggered(_) | AbilityAST::Activated(_))
            }))
            || (self
            .required_native
            .iter()
            .all(|id| matches!(id.as_str(), "native.mana.add" | "native.mana.unless_paid" | "native.digital" | "native.zone.return_in_untap_step"))
            && self.ast.iter().all(|node| match node {
                // CR 605.1a. A disqualifying cost, effect or target means
                // production resolves like the same instruction on a spell.
                AbilityAST::Activated(a) if activated::stack_production(a) => {
                    a.base.is_mana_ability == Some(false)
                }
                AbilityAST::Activated(a) => fineprint_core::api::supports_fixed_mana(a),
                // CR 605.1b. Ordinary event and phase triggers resolve on
                // the stack. Never route a mana trigger through that path.
                AbilityAST::Static(rule) if limits_own_x(rule, &self.ast) => true,
                AbilityAST::Triggered(a) => {
                    use fineprint_dsl::ability::{EventKind, Trigger};
                    if a.base.is_mana_ability == Some(true) {
                        return matches!(&a.trigger, Trigger::Event(e) if e.kind == EventKind::Activated
                            && e.filters.as_ref().is_some_and(|f| ["tappedForMana", "matchProducedType"].iter()
                                .any(|key| f.get(*key) == Some(&fineprint_dsl::ability::FilterValue::Bool(true)))));
                    }
                    match &a.trigger {
                            Trigger::Event(e) => {
                                !matches!(e.kind, EventKind::Tapped | EventKind::Activated)
                            }
                            Trigger::PhaseStep { .. } => true,
                            _ => false,
                        }
                }
                AbilityAST::Spell(_) => true,
                AbilityAST::Static(rule) => limits_own_x(rule, &self.ast),
                _ => false,
            }))
    }
}

/// CR 107.3a. Whether `a` only states the least X of an activated ability among `line`, as "X can't
/// be 0" does in the line of that ability.
fn limits_own_x(a: &fineprint_dsl::ability::StaticAbilityAST, line: &[AbilityAST]) -> bool {
    use fineprint_dsl::ability::{RuleKind, StaticEffect};
    !a.effects.is_empty()
        && a.effects.iter().all(|effect| {
            let StaticEffect::Rule(rule) = effect else {
                return false;
            };
            let about = rule.params.get("ability").and_then(Value::as_str);
            rule.kind == RuleKind::Prohibition
                && rule.params.get("action").is_some_and(|v| v == "ACTIVATE")
                && rule.params.contains_key("xMin")
                && line.iter().any(|other| {
                    matches!(other, AbilityAST::Activated(b)
                        if Some(b.base.ability_id.as_str()) == about)
                })
        })
}

// A granted or created ability has its own source. The tokenizer marks
// both "this creature" and the printed name as SELF on the original face.
// Only the former is safe to transfer to the new source. Guard each modal
// body independently, including literal attempts to inject a placeholder.
fn valid_references(piece: &TokenizedText) -> bool {
    let mut quoted = false;
    for (token, &(start, end)) in piece.tokens.tokens().iter().zip(&piece.spans) {
        match token {
            TextToken::NameRef {
                kind: NameRefKind::Other,
                ..
            } => return false,
            TextToken::NameRef {
                kind: NameRefKind::SelfRef,
                ..
            } if quoted => {
                if !piece
                    .text
                    .get(start..end)
                    .is_some_and(|term| term.to_ascii_lowercase().starts_with("this "))
                {
                    return false;
                }
            }
            TextToken::Literal { text, .. } => {
                if text.contains(['~', '^']) {
                    return false;
                }
                quoted ^= text.matches('"').count() % 2 == 1;
            }
            _ => {}
        }
    }
    !quoted
}

// CR 201.5a. The recipient of the ability is SELF. A literal name of the
// granting card inside that ability continues to identify the attachment.
// Only tokenized references can introduce a marker. Never trust a literal
// placeholder or accept a name in a different role, such as "named ...".
fn attachment_grant_text(piece: &TokenizedText) -> Option<String> {
    let mut out = String::new();
    let mut quoted = false;
    let mut found = false;
    for (token, &(start, end)) in piece.tokens.tokens().iter().zip(&piece.spans) {
        match token {
            TextToken::Literal { text, .. } => {
                if text.contains(['~', '^']) {
                    return None;
                }
                quoted ^= text.matches('"').count() % 2 == 1;
                out.push_str(text);
            }
            TextToken::Word { value, .. } => out.push_str(value),
            TextToken::NameRef {
                kind: NameRefKind::Other,
                ..
            } => return None,
            TextToken::NameRef {
                kind: NameRefKind::SelfRef,
                ..
            } => {
                let term = piece.text.get(start..end)?.to_ascii_lowercase();
                if quoted
                    && (!term.starts_with("this ")
                        || matches!(term.as_str(), "this equipment" | "this aura"))
                {
                    found = true;
                    out.push('^');
                } else {
                    out.push('~');
                }
            }
        }
    }
    out.make_ascii_lowercase();
    (found && !quoted && (out.starts_with("equipped ") || out.starts_with("enchanted ")))
        .then_some(out)
}

/// A reusable parser tied to a particular vocabulary and reminder configuration.
pub struct Grammar<'a> {
    vocab: &'a RulesVocabulary,
    config: &'a TokenizerConfig,
    binder: Binder<'a>,
    names: digital::Names,
    readings: Readings,
}

impl<'a> Grammar<'a> {
    /// Construct a parser once per bulk run.
    #[must_use]
    pub fn new(vocab: &'a RulesVocabulary, config: &'a TokenizerConfig) -> Self {
        Self {
            vocab,
            config,
            binder: Binder::new(vocab),
            names: digital::Names::default(),
            readings: Readings::default(),
        }
    }

    pub(crate) fn load_spellbooks(
        &mut self,
        atomic: &crate::import::mtgjson::Atomic,
        records: &[NormalizedCardRecord],
    ) -> usize {
        self.names = digital::Names::index(records);
        self.names.link_books(atomic)
    }

    /// This parser with the names of `records`, which conjured and specialized cards are found by.
    #[must_use]
    pub fn with_catalog(&self, records: &[NormalizedCardRecord]) -> Self {
        Self {
            names: digital::Names::index(records).with_pools(&self.names),
            readings: self.readings.clone(),
            ..Self::new(self.vocab, self.config)
        }
    }

    /// Run tokenization, keyword binding, and grammar parsing on every face.
    #[must_use]
    pub fn parse(&self, record: &NormalizedCardRecord) -> ParsedCard {
        let mut faces = tokenize_record(record, self.vocab, self.config);
        for (index, face) in faces.iter_mut().enumerate() {
            if record.faces.get(index).is_some_and(|f| {
                f.card_types
                    .iter()
                    .any(|t| matches!(t.as_str(), "Instant" | "Sorcery"))
            }) {
                amounts::group_alternatives(face);
            }
            modal::group_spree(face);
            self.join_covered(record, index, face);
        }
        let mut keywords = self.binder.card(&faces, &record.keywords);
        let mut fragments = keywords.fragments.as_slice();
        let mut abilities = Vec::with_capacity(faces.len());
        for (f, face) in faces.iter_mut().enumerate() {
            let printed = record
                .faces
                .get(f)
                .map(|f| (f.power.as_deref(), f.toughness.as_deref()))
                .unwrap_or_default();
            let mut lines = Vec::with_capacity(face.abilities.len());
            let mut covered = vec![];
            for (a, ability) in face.abilities.iter().enumerate() {
                let n = fragments
                    .iter()
                    .take_while(|p| p.face == f && p.ability == a)
                    .count();
                let (group, rest) = fragments.split_at(n);
                fragments = rest;
                let mut mode_costs = std::collections::BTreeMap::new();
                let valid_chapter = !matches!(ability.kind, AbilityKind::Chapter { .. })
                    || record
                        .faces
                        .get(f)
                        .is_some_and(|face| face.subtypes.iter().any(|s| s == "Saga"));
                let first = self
                    .overridden(record, (f, a), &face.abilities)
                    .then(|| self.written(record, (f, a), &face.abilities, &mut mode_costs))
                    .flatten();
                if first.is_some() {
                    covered.push(a);
                } else {
                    mode_costs.clear();
                }
                let ast = (first.is_none() && !face.truncated && valid_chapter)
                    .then(|| {
                        self.compile(
                            ability,
                            printed,
                            record.venue_lights.as_deref().filter(|_| {
                                matches!(record.faces.as_slice(), [face]
                                    if face.card_types.iter().any(|t| t == "Artifact")
                                        && face.subtypes.iter().any(|t| t == "Venue"))
                            }),
                            group,
                            &format!("f{f}a{a}"),
                            &mut mode_costs,
                        )
                    })
                    .flatten()
                    .and_then(|ast| trigger::bind_doors(ast, record, f))
                    .and_then(|ast| zones::bind_search_name(ast, ability, record.faces.get(f)?))
                    .and_then(|ast| {
                        if flow::scoped_words(&ast, &ability.original) {
                            Some(ast)
                        } else {
                            chosen::kept_words(ast, &ability.original)
                        }
                    })
                    .or(first)
                    .or_else(|| {
                        mode_costs.clear();
                        let ast = self.written(record, (f, a), &face.abilities, &mut mode_costs)?;
                        covered.push(a);
                        Some(ast)
                    })
                    .and_then(modal::bind_lasting_tests);
                // CR 712.6a-b. Only the front of a double-faced card
                // exists in hand, library, exile and command. A replacement
                // printed on the reverse can see the transformed spell or
                // permanent moving, never a discarded or milled front.
                let mut ast = ast;
                if f == 1
                    && matches!(record.layout.as_str(), "transform" | "modal_dfc")
                    && let Some(body) = &mut ast
                {
                    use fineprint_dsl::expr::Zone;
                    for item in body {
                        if let AbilityAST::Replacement(r) = item
                            && let Some(zones) = &mut r.base.functions_in
                        {
                            zones.retain(|z| matches!(z, Zone::Stack | Zone::Battlefield));
                        }
                    }
                }
                lines.push(match ast {
                    Some(ast) => ParsedAbility {
                        mode_costs,
                        required_native: activated::native_dependencies(&ast),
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
            for at in chosen::link(&mut lines) {
                let line = &mut lines[at];
                line.ast.clear();
                line.required_native.clear();
                line.mode_costs.clear();
                line.confidence = 0;
                line.residue.clone_from(&face.abilities[at].original);
            }
            if let Some(printed) = record.faces.get(f) {
                clauses::bind_face(&printed.name, face, &mut lines);
            }
            // A malformed payment in a structured section invalidates
            // that section before it is lowered into granted abilities.
            let read: Vec<_> = lines.iter().map(|line| !line.ast.is_empty()).collect();
            amounts::check_paid_references(face, &mut lines, &covered);
            // A person may have read a line whose own words name a payment that isn't there.
            if self.written_again(record, (f, face), &read, &mut lines, &mut covered) {
                amounts::check_paid_references(face, &mut lines, &covered);
            }
            if !face.sections.is_empty() {
                activated::lower_sections(record, face, printed, &mut lines);
            }
            digital::bind_intensity(record, face, &mut lines, &mut keywords.unsupported);
            if record.layout == "class"
                && record
                    .faces
                    .get(f)
                    .is_some_and(|s| s.subtypes.iter().any(|t| t == "Class"))
            {
                activated::class_lines(face, f, &mut lines);
            }
            for (a, (line, input)) in lines.iter_mut().zip(&face.abilities).enumerate() {
                let mut bound = self
                    .names
                    .bind(record, line, &input.original, &mut keywords.unsupported)
                    .is_some();
                if !bound && !covered.contains(&a) {
                    // A person may have read a line whose digital instruction can't be linked.
                    let mut mode_costs = std::collections::BTreeMap::new();
                    if let Some(ast) =
                        self.written(record, (f, a), &face.abilities, &mut mode_costs)
                    {
                        *line = ParsedAbility {
                            mode_costs,
                            required_native: activated::native_dependencies(&ast),
                            ast,
                            confidence: 100,
                            residue: String::new(),
                        };
                        bound = self
                            .names
                            .bind(record, line, &input.original, &mut keywords.unsupported)
                            .is_some();
                        if bound {
                            covered.push(a);
                        }
                    }
                }
                if !bound {
                    line.ast.clear();
                    line.required_native.clear();
                    line.mode_costs.clear();
                    line.confidence = 0;
                    line.residue = input.original.clone();
                }
            }
            // CR 702.174b. A permanent grants the gift on entry,
            // an instant or sorcery as its first spell instruction.
            let permanent = record.faces.get(f).is_some_and(|face| {
                face.card_types.iter().any(|ty| {
                    matches!(
                        ty.as_str(),
                        "Artifact" | "Enchantment" | "Creature" | "Battle" | "Luminary" | "Land"
                    )
                })
            });
            let mut gifts = 0;
            for node in lines.iter_mut().flat_map(|line| &mut line.ast) {
                if let AbilityAST::Keyword(k) = node
                    && k.keyword == "GIFT"
                {
                    gifts += 1;
                    if permanent && let Some(params) = &mut k.params {
                        params.insert("permanent".into(), true.into());
                    }
                }
            }
            if gifts != 1 {
                for (line, source) in lines.iter_mut().zip(&face.abilities) {
                    if source
                        .original
                        .to_ascii_lowercase()
                        .contains("the gift was")
                        || gifts > 1
                            && line
                                .ast
                                .iter()
                                .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="GIFT"))
                    {
                        line.ast.clear();
                        line.required_native.clear();
                        line.mode_costs.clear();
                        line.confidence = 0;
                        line.residue = source.original.clone();
                    }
                }
            }
            if printed.0.is_some_and(|v| v.contains('*'))
                && printed.1.is_some_and(|v| v.contains('*'))
                && defined_stats(lines.iter().flat_map(|line| &line.ast)) != (1, 1)
            {
                for (line, source) in lines.iter_mut().zip(&face.abilities) {
                    if defined_stats(&line.ast) != (0, 0) {
                        line.ast.clear();
                        line.confidence = 0;
                        line.residue = source.original.clone();
                    }
                }
            }
            // A printed reference to an earlier choice must have a
            // unique provider on this same face. Retain orphaned text.
            let color = activated::stores_color(&lines);
            let ty = statics::stores_choice(&lines, "chosenType");
            let name = statics::stores_choice(&lines, "chosenName");
            if !color || !ty || !name {
                for (line, source) in lines.iter_mut().zip(&face.abilities) {
                    if (!color && activated::needs_stored_color(line))
                        || statics::orphan(line, color, ty, name)
                    {
                        line.ast.clear();
                        line.required_native.clear();
                        line.mode_costs.clear();
                        line.confidence = 0;
                        line.residue = source.original.clone();
                    }
                }
            }
            statics::bind_soulbond(&mut lines);
            let read: Vec<_> = lines.iter().map(|line| !line.ast.is_empty()).collect();
            zones::bind_linked_returns(&mut lines, face);
            // The same for words that name cards which nothing in the grammar's reading exiles.
            if face.sections.is_empty() && record.layout != "class" {
                self.written_again(record, (f, face), &read, &mut lines, &mut covered);
            }
            trigger::bind_haunt(&mut lines, face);
            modal::bind_read_ahead(&mut lines, face);
            if face.abilities.iter().zip(&lines).any(|(input, line)| {
                input.anchor.as_deref() == Some("Visit") && !line.ast.is_empty()
            }) && lines.iter().all(|line| line.residue.is_empty())
            {
                keywords
                    .unsupported
                    .retain(|k| !k.eq_ignore_ascii_case("visit"));
            }
            for &a in &covered {
                if lines[a].residue.is_empty() {
                    readings::cover_keywords(
                        &face.abilities[a].original,
                        &mut keywords.unsupported,
                    );
                }
            }
            // CR 702.186a. The symbol is a keyword only together with its ability.
            if lines.iter().all(|line| line.residue.is_empty())
                && lines
                    .iter()
                    .flat_map(|line| &line.ast)
                    .any(compound::is_infinity)
            {
                keywords.unsupported.remove("INFINITY");
            }
            if record.faces.get(f).is_some_and(|face| {
                face.card_types
                    .iter()
                    .any(|t| matches!(t.as_str(), "Instant" | "Sorcery"))
            }) {
                self.continued_lines(face, f, printed, &mut lines);
            }
            distinct_targets(&mut lines);
            self.bind_others(record, (f, face), &mut lines, &covered);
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

    /// Binds "other" to what the spell named before it (see `antecedent`). A grammar-read line
    /// where that can't be told takes its written reading, or stays unread.
    fn bind_others(
        &self,
        record: &NormalizedCardRecord,
        (f, face): (usize, &TokenizedFace),
        lines: &mut [ParsedAbility],
        covered: &[usize],
    ) {
        let spell = record.faces.get(f).is_some_and(|face| {
            face.card_types
                .iter()
                .any(|t| matches!(t.as_str(), "Instant" | "Sorcery"))
        });
        let mut named = antecedent::Antecedents::default();
        let mut again = false;
        for (a, (line, source)) in lines.iter_mut().zip(&face.abilities).enumerate() {
            if line.ast.is_empty() || covered.contains(&a) {
                continue;
            }
            if let Some(ast) = named.bind(line, &source.original, spell) {
                line.ast = ast;
                continue;
            }
            again = true;
            let mut mode_costs = std::collections::BTreeMap::new();
            *line = match self.written(record, (f, a), &face.abilities, &mut mode_costs) {
                Some(ast) => ParsedAbility {
                    mode_costs,
                    required_native: activated::native_dependencies(&ast),
                    ast,
                    confidence: 100,
                    residue: String::new(),
                },
                None => ParsedAbility {
                    ast: vec![],
                    required_native: vec![],
                    mode_costs,
                    confidence: 0,
                    residue: source.original.clone(),
                },
            };
        }
        if again {
            distinct_targets(lines);
        }
    }

    /// Takes the written reading of each line that was `read` but whose nodes a later check has
    /// removed, and says whether there was one.
    fn written_again(
        &self,
        record: &NormalizedCardRecord,
        (f, face): (usize, &TokenizedFace),
        read: &[bool],
        lines: &mut [ParsedAbility],
        covered: &mut Vec<usize>,
    ) -> bool {
        let mut again = false;
        for a in 0..face.abilities.len() {
            if !read[a] || !lines[a].ast.is_empty() || covered.contains(&a) {
                continue;
            }
            let mut mode_costs = std::collections::BTreeMap::new();
            if let Some(ast) = self.written(record, (f, a), &face.abilities, &mut mode_costs) {
                lines[a] = ParsedAbility {
                    mode_costs,
                    required_native: activated::native_dependencies(&ast),
                    ast,
                    confidence: 100,
                    residue: String::new(),
                };
                covered.push(a);
                again = true;
            }
        }
        again
    }

    /// CR 608.2c. The lines of a spell are followed in order, so that "that creature" in a later one
    /// can be what an earlier one names. A line that nothing else reads is read again together with
    /// the one before it, and keeps what it adds: its targets are those of the first line, whose
    /// numbers the spell shares.
    fn continued_lines(
        &self,
        face: &TokenizedFace,
        f: usize,
        printed: (Option<&str>, Option<&str>),
        lines: &mut [ParsedAbility],
    ) {
        for at in 1..lines.len() {
            let (Some(before), Some(own)) = (face.abilities.get(at - 1), face.abilities.get(at))
            else {
                return;
            };
            let [AbilityAST::Spell(first)] = lines[at - 1].ast.as_slice() else {
                continue;
            };
            if !lines[at].ast.is_empty()
                || lines[at].residue.is_empty()
                || !matches!(before.kind, AbilityKind::Plain)
                || !matches!(own.kind, AbilityKind::Plain | AbilityKind::Anchored)
                || first.targets.is_none()
                || first.modes.is_some()
                || lines[..at - 1].iter().flat_map(|line| &line.ast).any(
                    |a| matches!(a, AbilityAST::Spell(s) if s.targets.is_some() || s.modes.is_some()),
                )
            {
                continue;
            }
            let text = format!(
                "{} {}",
                render_tokens(&before.body.tokens, "~"),
                render_tokens(&own.body.tokens, "~")
            )
            .to_ascii_lowercase();
            let id = format!("f{f}a{at}");
            let Some(AbilityAST::Spell(whole)) =
                semantic::compile(self.vocab, &id, (0, 0), None, &text, printed)
            else {
                continue;
            };
            let Some(rest) = whole.effect.strip_prefix(first.effect.as_slice()) else {
                continue;
            };
            if whole.targets != first.targets || whole.modes.is_some() || rest.is_empty() {
                continue;
            }
            let mut more = whole.clone();
            more.targets = None;
            more.effect = rest.to_vec();
            more.base.ability_word.clone_from(&own.anchor);
            more.base.text_span = text_span(own);
            let ast = vec![AbilityAST::Spell(more)];
            lines[at] = ParsedAbility {
                required_native: activated::native_dependencies(&ast),
                ast,
                mode_costs: std::collections::BTreeMap::new(),
                confidence: 100,
                residue: String::new(),
            };
        }
    }

    fn compile(
        &self,
        line: &TokenizedAbility,
        printed: (Option<&str>, Option<&str>),
        venue_lights: Option<&[u8]>,
        fragments: &[Fragment],
        id: &str,
        mode_costs: &mut std::collections::BTreeMap<String, fineprint_dsl::ability::CostAST>,
    ) -> Option<Vec<AbilityAST>> {
        let grant = (matches!(line.kind, AbilityKind::Plain) && line.body.text.contains('"'))
            .then(|| attachment_grant_text(&line.body))
            .flatten();
        if grant.is_none() && !valid_references(&line.body)
            || matches!(&line.kind,AbilityKind::Modal{modes} if !modes.iter().all(valid_references))
        {
            return None;
        }
        let span = text_span(line)?;
        if let Some(grant) = grant {
            let ability = semantic::compile(
                self.vocab,
                id,
                span,
                line.anchor.as_deref(),
                &grant,
                printed,
            )?;
            let AbilityAST::Static(_) = &ability else {
                return None;
            };
            let value = serde_json::to_value(&ability).ok()?;
            let effects = value["effects"].as_array()?;
            fn refs(value: &serde_json::Value) -> usize {
                match value {
                    serde_json::Value::Object(map)
                        if map.get("ref").is_some_and(|r| r == "GRANT_SOURCE") =>
                    {
                        1
                    }
                    serde_json::Value::Object(map) => map.values().map(refs).sum(),
                    serde_json::Value::Array(items) => items.iter().map(refs).sum(),
                    _ => 0,
                }
            }
            let bound = effects
                .iter()
                .filter_map(|effect| {
                    let op = &effect["modification"];
                    (op["op"] == "ADD_ABILITY"
                        && matches!(
                            effect["affected"]["ref"].as_str(),
                            Some("EQUIPPED" | "ENCHANTED")
                        )
                        && matches!(
                            op["ability"]["kind"].as_str(),
                            Some("ACTIVATED" | "TRIGGERED")
                        ))
                    .then(|| refs(&op["ability"]))
                })
                .sum::<usize>();
            return (bound == grant.matches('^').count()).then_some(vec![ability]);
        }
        if matches!(line.kind, AbilityKind::Plain | AbilityKind::Anchored)
            && line
                .body
                .text
                .to_ascii_lowercase()
                .starts_with("specialize ")
        {
            let source = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            return digital::specialize(&source, id, span).map(|ability| vec![ability]);
        }
        if line.anchor.as_deref() == Some("Visit") {
            return trigger::visit(self.vocab, line, id, span, venue_lights?);
        }
        if line.anchor.as_deref() == Some("Prize") && venue_lights.is_some() {
            return trigger::prize(self.vocab, line, id, span);
        }
        // CR 103.6a, 903.3a. Only complete printed permissions grant
        // pregame actions. Keep the span for coverage and edition changes.
        if line.anchor.is_none() && matches!(line.kind, AbilityKind::Plain) {
            let source = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            // CR 103.6b, 603.7b. No date or condition may disappear
            // when compiling the one-shot action. A first upkeep is
            // the next such step, not an arbitrary step of turn one.
            if let Some(tail) =
                source.strip_prefix("you may reveal ~ from your opening hand. if you do, ")
            {
                let first_spell =
                    tail.strip_prefix("when each opponent casts their first spell of the game, ");
                let text = if let Some(body) = first_spell {
                    format!("whenever an opponent casts a spell, {body}")
                } else if let Some(body) =
                    tail.strip_prefix("at the beginning of the first upkeep, ")
                {
                    format!("at the beginning of each upkeep, {body}")
                } else if let Some(body) =
                    tail.strip_prefix("at the beginning of your first upkeep, ")
                {
                    format!("at the beginning of your upkeep, {body}")
                } else if let Some(body) =
                    tail.strip_prefix("at the beginning of your first main phase of the game, ")
                {
                    format!("at the beginning of your first main phase, {body}")
                } else {
                    let body = tail
                        .strip_suffix('.')
                        .unwrap_or(tail)
                        .strip_suffix(" at the beginning of your first upkeep")?;
                    if body.contains('.') {
                        return None;
                    }
                    format!("at the beginning of your upkeep, {body}.")
                };
                let action = semantic::compile(
                    self.vocab,
                    &format!("{id}.opening"),
                    span,
                    None,
                    &text,
                    printed,
                )?;
                let AbilityAST::Triggered(t) = &action else {
                    return None;
                };
                if t.targets.is_some()
                    || t.modes.is_some()
                    || t.limit.is_some()
                    || t.intervening_if.is_some()
                    || t.base.condition.is_some()
                    || t.base.link_ids.is_some()
                    || t.effect.is_empty()
                {
                    return None;
                }
                let mut base = fineprint_dsl::ability::AbilityBase::new(id);
                base.text_span = Some(span);
                let mut marker = fineprint_dsl::ability::KeywordInstanceAST::new(
                    base,
                    "REVEAL_FROM_OPENING_HAND",
                );
                marker.params = Some(std::collections::BTreeMap::from([(
                    "delayed".into(),
                    serde_json::to_value(action).ok()?,
                )]));
                if first_spell.is_some() {
                    marker
                        .params
                        .get_or_insert_default()
                        .insert("perOpponent".into(), true.into());
                }
                return Some(vec![AbilityAST::Keyword(marker)]);
            }
            // CR 614.1d, 502.2. The first clause applies once, the
            // second still functions during later untap steps. Require
            // both to parse in full before emitting either ability.
            if let Some((entry, restriction)) = source.split_once(" and ")
                && matches!(entry, "~ enters tapped" | "~ enters the battlefield tapped")
                && restriction.starts_with("doesn't untap during ")
            {
                let entry = semantic::compile(self.vocab, id, span, None, entry, printed)?;
                let rule = semantic::compile(
                    self.vocab,
                    &format!("{id}.untap"),
                    span,
                    None,
                    &format!("~ {restriction}"),
                    printed,
                )?;
                return Some(vec![entry, rule]);
            }
            if let Some(n) = source.strip_prefix("starting intensity ") {
                let n = n.parse::<i32>().ok().filter(|n| *n > 0)?;
                let mut base = fineprint_dsl::ability::AbilityBase::new(id);
                base.text_span = Some(span);
                let mut marker =
                    fineprint_dsl::ability::KeywordInstanceAST::new(base, "STARTING_INTENSITY");
                marker.params = Some(std::collections::BTreeMap::from([(
                    "initial".into(),
                    serde_json::Value::from(n),
                )]));
                return Some(vec![AbilityAST::Keyword(marker)]);
            }
            let marker = match source.strip_suffix('.').unwrap_or(&source) {
                "~ can be your leader" => Some("LEADER_ELIGIBLE"),
                _ => None,
            };
            if let Some(params) = wider::opening_entry(source.strip_suffix('.').unwrap_or(&source))
            {
                let mut base = fineprint_dsl::ability::AbilityBase::new(id);
                base.text_span = Some(span);
                let mut marker =
                    fineprint_dsl::ability::KeywordInstanceAST::new(base, "BEGIN_ON_BATTLEFIELD");
                marker.params = (!params.is_empty()).then_some(params);
                return Some(vec![AbilityAST::Keyword(marker)]);
            }
            if let Some(keyword) = marker {
                let mut base = fineprint_dsl::ability::AbilityBase::new(id);
                base.text_span = Some(span);
                return Some(vec![AbilityAST::Keyword(
                    fineprint_dsl::ability::KeywordInstanceAST::new(base, keyword),
                )]);
            }
        }
        if matches!(line.kind, AbilityKind::Chapter { .. }) {
            return modal::chapters(self.vocab, line, id, span);
        }
        if let Some(text) = render_tokens(&line.body.tokens, "~").strip_prefix("∞ — ") {
            let text = text.to_ascii_lowercase();
            return compound::infinity(self.vocab, id, span, &text, printed).map(|a| vec![a]);
        }
        if matches!(line.kind, AbilityKind::Modal { .. }) {
            return modal::compile(self.vocab, line, id, span, mode_costs);
        }
        if line
            .anchor
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("power-up"))
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            let body = semantic::compile(self.vocab, id, span, None, &text, printed)?;
            return activated::power_up(body, id, span).map(|a| vec![a]);
        }
        if line
            .anchor
            .as_deref()
            .is_some_and(|a| a.eq_ignore_ascii_case("forecast"))
            && !matches!(fragments, [Fragment { binding: Binding::Ability(k), .. }] if k.keyword=="FORECAST")
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            return activated::forecast(self.vocab, id, span, &text).map(|a| vec![a]);
        }
        if let Some(word) = line.anchor.as_deref()
            && matches!(word.to_ascii_lowercase().as_str(), "to solve" | "solved")
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            return statics::case_anchor(self.vocab, id, span, word, &text, printed)
                .map(|a| vec![a]);
        }
        if let Some(word) = line.anchor.as_deref()
            && matches!(
                word.to_ascii_lowercase().as_str(),
                "max speed" | "boast" | "exhaust"
            )
            && !matches!(fragments, [Fragment { binding: Binding::Ability(k), .. }] if matches!(k.keyword.as_str(), "BOAST" | "EXHAUST"))
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            // CR 605.3b. A named usage limit is shared by every output.
            // Keep the mana choice inside the single activation.
            let body = if let Some(outputs) =
                activated::mana_branches(self.vocab, id, span, &text, true)
            {
                let [AbilityAST::Activated(mut a)] = <[AbilityAST; 1]>::try_from(outputs).ok()?
                else {
                    return None;
                };
                a.base.ability_word = Some(word.to_owned());
                AbilityAST::Activated(a)
            } else {
                semantic::compile(self.vocab, id, span, Some(word), &text, printed)?
            };
            return activated::anchored(body, word).map(|a| vec![a]);
        }
        // A keyword action in instruction position must execute as an effect.
        // It is not a keyword ability to grant to the resolving object.
        if matches!(fragments, [Fragment {binding: Binding::Action(k), ..}] if activated::executable(&k.keyword))
        {
            let text = render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            return semantic::compile(self.vocab, id, span, line.anchor.as_deref(), &text, printed)
                .map(|a| vec![a]);
        }
        if !fragments.is_empty()
            && fragments
                .iter()
                .all(|p| matches!(p.binding, Binding::Ability(_) | Binding::Action(_)))
        {
            if fragments.len() > 1
                && fragments
                    .iter()
                    .any(|p| matches!(p.binding, Binding::Action(_)))
                && render_tokens(&line.body.tokens, "~").contains(';')
            {
                return None;
            }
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
        // CR 207.2c. An ability word has no arguments: a keyword action that it introduces
        // ("double the power of ...") is read by the instruction grammar instead.
        let action = |id: &str| {
            let name = id.replace('_', " ");
            self.vocab
                .keyword_actions
                .iter()
                .any(|k| k.name.eq_ignore_ascii_case(&name))
        };
        if line.anchor.is_some()
            && fragments.iter().any(|p| match &p.binding {
                Binding::InvalidParameters(id) => !action(id),
                Binding::Unsupported(_) => true,
                _ => false,
            })
        {
            return None;
        }
        let text = trigger::source_pronouns(joined_forms::one_source(
            // The comma belongs to the sentence around the quoted ability.
            render_tokens(&line.body.tokens, "~")
                .to_ascii_lowercase()
                .replace(",\" where x is ", "\", where x is "),
        ));
        if line.anchor.is_none()
            && (text.starts_with("equipped creature gets ")
                || text.starts_with("enchanted creature gets "))
            && let Some(arms) = statics::attachment_bonuses(self.vocab, id, span, &text, printed)
        {
            return Some(arms);
        }
        if line.anchor.is_none()
            && text.contains(". otherwise, it ")
            && let Some(arms) = statics::otherwise(self.vocab, id, span, &text, printed)
        {
            return Some(arms);
        }
        if line.anchor.is_none() && text.starts_with("you may exert ~ as it attacks.") {
            return statics::exert_attack(self.vocab, id, span, &text, printed);
        }
        if line.anchor.is_none()
            && let Some(linked) = zones::linked_return(&text, id, span)
        {
            return Some(vec![linked]);
        }
        if line.anchor.is_none()
            && let Some((first, second)) = text.split_once(". as it enters, ")
            && matches!(first, "~ enters tapped" | "~ enters the battlefield tapped")
            && second.starts_with("choose a color")
            && replacement::choice(second.trim_end_matches('.')).is_some()
        {
            return [first, &format!("as ~ enters, {second}")]
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    semantic::compile(
                        self.vocab,
                        &format!("{id}.entry.{index}"),
                        span,
                        None,
                        text,
                        printed,
                    )
                })
                .collect();
        }
        if let Some(mut outputs) = activated::mana_choices(self.vocab, id, span, &text) {
            // CR 207.2c. Ability words name the whole printed ability,
            // including its activation gate and all of its color choices.
            if let Some(word) = &line.anchor {
                for output in &mut outputs {
                    let base = match output {
                        AbilityAST::Activated(a) => &mut a.base,
                        AbilityAST::Triggered(a) => &mut a.base,
                        AbilityAST::Spell(a) => &mut a.base,
                        _ => return None,
                    };
                    base.ability_word = Some(word.clone());
                }
            }
            return Some(outputs);
        }
        let compile = |id: &str, text: &str| {
            semantic::compile(self.vocab, id, span, line.anchor.as_deref(), text, printed)
        };
        // CR 615.1a. Only static clauses split here. A temporary
        // shield uses the same target decision in both directions.
        if text.starts_with("prevent all ")
            && !text.contains(" this turn")
            && let Some((head, recipient)) =
                text.split_once(" damage that would be dealt to and dealt by ")
        {
            let both = ["to", "by"]
                .into_iter()
                .enumerate()
                .map(|(index, side)| {
                    let raw = format!("{head} damage that would be dealt {side} {recipient}");
                    let a = compile(&format!("{id}.p{index}"), &raw)?;
                    matches!(a, AbilityAST::Replacement(_)).then_some(a)
                })
                .collect::<Option<Vec<_>>>()?;
            return Some(both);
        }
        if let Some((clause, body)) = text.split_once(", ")
            && !body.contains("this ability triggers")
            && !body.contains("this ability has resolved this turn")
            && let Some(heads) = trigger::disjoint_heads(clause)
        {
            return heads
                .iter()
                .enumerate()
                .map(|(i, head)| compile(&format!("{id}e{i}"), &format!("{head}, {body}")))
                .collect::<Option<_>>()
                .and_then(|halves| trigger::one_decision(id, halves));
        }
        compile(id, &text)
            .or_else(|| {
                if line.anchor.is_some() {
                    return None;
                }
                statics::shared_gate(self.vocab, id, span, &text, printed)
            })
            .map(|a| vec![a])
    }
}

/// Where the body of `line` stands in the text of its face.
fn text_span(line: &TokenizedAbility) -> Option<(u32, u32)> {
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
    Some((index(tokens.first()?)?, index(tokens.last()?)?))
}
