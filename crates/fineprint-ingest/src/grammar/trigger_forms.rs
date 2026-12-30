// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of trigger_forms.pest (REQ-ING-005, REQ-DSL-013). A word that a shape can't express
//! keeps the whole line as residue.

use super::{
    selection,
    semantic::{Core, Rule, Targets},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// CR 603.2. The event of one head of trigger_forms.pest.
pub(super) fn event(pair: Pair<'_, Rule>) -> Option<Value> {
    match pair.as_rule() {
        // CR 508.1, 508.3. One attacking player's declaration is one occurrence.
        Rule::form_attacked => Some(json!({"mode":"EVENT","event":{"kind":"ATTACKS",
            "filters":{"defender":{"pred":"SAME_AS","ref":"ENCHANTED"}},
            "batch":"ONE_OR_MORE","batchBy":"ATTACKING_PLAYER"}})),
        // CR 601.2i, 109.2. A spell with any one of the listed qualities.
        Rule::form_cast_list => {
            let mut parts = pair.into_inner().filter(|p| p.as_rule() != Rule::when_word);
            let caster = match parts.next()?.as_str() {
                "you" => Some("CONTROLLER"),
                "an opponent" => Some("EACH_OPPONENT"),
                _ => None,
            };
            let kinds = parts
                .map(|kind| {
                    let word = kind.as_str();
                    if matches!(word, "white" | "blue" | "black" | "red" | "green") {
                        return Some(json!({"pred":"HAS_COLOR","value":{"name":word}}));
                    }
                    let mut filter = selection::spell_filter(word)?;
                    filter.as_object_mut()?.remove("zones");
                    Some(filter)
                })
                .collect::<Option<Vec<_>>>()?;
            let mut subject = json!({"op":"OR","conditions":kinds});
            if let Some(by) = caster {
                subject = json!({"op":"AND","conditions":[subject,selection::controlled(by)]});
            }
            Some(json!({"mode":"EVENT","event":{"kind":"CAST","subject":subject}}))
        }
        _ => None,
    }
}

/// Whether `rule` is one of the whole-clause instructions of trigger_forms.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(rule, Rule::form_joined_put | Rule::form_joined_tokens)
}

impl Targets {
    /// CR 122.1, 111.1. Each part is read exactly as the same instruction on its own.
    pub(super) fn joined(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let tokens = pair.as_rule() == Rule::form_joined_tokens;
        let verb = if tokens { "create" } else { "put" };
        pair.into_inner()
            .filter(|p| matches!(p.as_rule(), Rule::form_put_part | Rule::form_token_item))
            .map(|part| {
                let step = self.single(vocab, &format!("{verb} {}", part.as_str()))?;
                let op = step["op"].as_str()?;
                let expected = if tokens {
                    matches!(op, "CREATE_TOKEN" | "CREATE_PREDEFINED_TOKEN")
                } else {
                    op == "PUT_COUNTERS"
                };
                expected.then_some(step)
            })
            .collect()
    }
}

/// CR 608.2h. A counted group of trigger_forms.pest, counted when the value is read.
pub(super) fn counted(text: &str) -> Option<Value> {
    let group = Core::parse(Rule::form_counted, text).ok()?.next()?;
    if group.as_str() != text {
        return None;
    }
    let selector = match group.as_rule() {
        // CR 508.1k. Creatures that are attacking now, other than the source.
        Rule::form_other_attackers => selection::live_filter(text.strip_prefix("other ")?, true)?,
        // CR 122.1. Permanents that have at least one counter of the kind.
        Rule::form_marked => {
            let (noun, mark) = text
                .strip_suffix(" counter on it")?
                .split_once(" with a ")?;
            RulesVocabulary::bundled().ok()?.counter_kind(mark)?;
            let mut base = selection::live_filter(noun, false)?;
            let zones = base.as_object_mut()?.remove("zones")?;
            json!({"zones":zones,"op":"AND","conditions":[base,{"pred":"HAS_COUNTER","kind":mark}]})
        }
        _ => return super::joined_forms::counted(&group),
    };
    Some(json!({"COUNT":selector}))
}

/// CR 109.5. "Other attacking" leaves out the source of the ability, so it is read only where the
/// sentence gives the bonus to that source.
pub(super) fn permits(text: &str) -> bool {
    !text.contains("for each other attacking ")
        || (text.starts_with("whenever ~ ")
            && (text.contains(", it gets ") || text.contains(", ~ gets ")))
}
