// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of library_forms.pest (REQ-ING-005, REQ-DSL-013). `clauses.rs` hands its pairs
//! over; a word that a shape can't express keeps the whole line as residue.

use super::{
    clauses::{child, me, texts},
    semantic::{Rule, Targets, quantity},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// Whether `rule` is one of the whole-clause instructions of library_forms.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::shuffle_redraw | Rule::buried_put | Rule::top_or_bottom
    )
}

/// Whether `rule` is one of the static abilities of library_forms.pest.
pub(super) fn is_static(rule: Rule) -> bool {
    matches!(rule, Rule::permission_run)
}

/// The effects of a whole static ability of library_forms.pest: those of each sentence, which
/// must stand on its own without a condition or a zone of its own.
pub(super) fn static_effects(
    pair: &Pair<'_, Rule>,
    id: &str,
    envelope: &Value,
    vocab: &RulesVocabulary,
) -> Option<Vec<Value>> {
    let span = serde_json::from_value::<(u32, u32)>(envelope["textSpan"].clone()).ok()?;
    let mut effects = Vec::new();
    for part in pair.clone().into_inner() {
        let ability = super::semantic::compile(vocab, id, span, None, part.as_str(), (None, None))?;
        let ability = serde_json::to_value(ability).ok()?;
        if ability["kind"] != "STATIC"
            || ability.get("condition").is_some()
            || ability.get("functionsIn").is_some()
        {
            return None;
        }
        effects.extend(ability["effects"].as_array()?.iter().cloned());
    }
    Some(effects)
}

/// The cards in these zones that `player` owns.
fn held(zones: &[&str], player: &Value) -> Value {
    json!({"zones":zones,"pred":"OWNED_BY","player":player})
}

impl Targets {
    /// The instructions of one rule of library_forms.pest.
    pub(super) fn library_form(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        match pair.as_rule() {
            Rule::shuffle_redraw => self.shuffle_redraw(pair),
            Rule::buried_put | Rule::top_or_bottom => self.buried_put(vocab, pair),
            _ => None,
        }
    }

    // CR 608.2c. The hand holds as many cards as before the look exactly when the look put none
    // there. Only a look that takes its cards once, with no draw, can be judged so.
    pub(super) fn untaken(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
        effect: &mut Vec<Value>,
    ) -> Option<()> {
        let opening = effect.first()?;
        let looked =
            opening["op"] == "REMEMBER" && opening["key"].as_str()?.starts_with("library.");
        let takes = effect
            .iter()
            .filter(|step| step["op"] == "MOVE" && step["toZone"] == "HAND")
            .count();
        if !looked || takes != 1 || effect.iter().any(|step| step["op"] == "DRAW") {
            return None;
        }
        let body = self.piece(vocab, texts(pair, Rule::untaken_body).first()?)?;
        let hand = json!({"COUNT":held(&["HAND"], &me())});
        effect.insert(
            0,
            json!({"op":"REMEMBER","key":"untaken.hand","into":"MEMORY","value":hand}),
        );
        effect.push(
            json!({"op":"IF","then":body,"cond":{"pred":"COMPARE","cmp":"EQ",
            "lhs":hand,"rhs":{"MEMORY":"untaken.hand"}}}),
        );
        Some(())
    }

    // CR 701.24. Put the cards back, shuffle, then draw.
    fn shuffle_redraw(&mut self, pair: &Pair<'_, Rule>) -> Option<Vec<Value>> {
        let (player, pile) = if let Some(actor) = child(pair, Rule::shuffle_actor) {
            let player = self.reference(actor.as_str().trim_end())?;
            (player, texts(pair, Rule::their_pile).first().copied()?)
        } else {
            (me(), texts(pair, Rule::your_pile).first().copied()?)
        };
        let zones: &[&str] = if pile.ends_with(" and graveyard") {
            &["HAND", "GRAVEYARD"]
        } else {
            &["HAND"]
        };
        let redraw = child(pair, Rule::redraw)?;
        let words = redraw.as_str();
        let counted = words.starts_with("that many");
        // "That many" counts the cards that left the hand, and no others.
        if counted && zones.len() != 1 {
            return None;
        }
        let each = player.get("players").is_some();
        let who = if counted && each {
            json!({"ref":"BOUND","var":"$shuffler"})
        } else {
            player.clone()
        };
        let count = if counted {
            let held = json!({"MEMORY":"shuffle.hand"});
            if words.ends_with("plus one") {
                super::clauses::math("ADD", &held, &json!({"LITERAL":1}))
            } else {
                held
            }
        } else {
            let n = texts(&redraw, Rule::number)
                .first()
                .and_then(|word| quantity(word))?;
            json!({"LITERAL":n})
        };
        let mut steps = Vec::new();
        if counted {
            steps.push(json!({"op":"REMEMBER","key":"shuffle.hand","into":"MEMORY",
                "value":{"COUNT":held(zones, &who)}}));
        }
        steps.extend([
            json!({"op":"MOVE","objects":held(zones, &who),"toZone":"LIBRARY","position":"TOP"}),
            json!({"op":"SHUFFLE","player":who}),
            json!({"op":"DRAW","player":who,"count":count}),
        ]);
        // Each player counts their own hand.
        if counted && each {
            return Some(vec![
                json!({"op":"FOR_EACH","iterator":player,"bind":"$shuffler",
                "body":steps}),
            ]);
        }
        Some(steps)
    }

    // CR 401.4, 401.7. The object goes to the top of its owner's library, and the cards that were
    // there before it are put back above it.
    fn buried_put(&mut self, vocab: &RulesVocabulary, pair: &Pair<'_, Rule>) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let noun = texts(pair, Rule::buried_object).first().copied()?;
        let before = self.slots.len();
        let step = self.single(vocab, &format!("exile {noun}"))?;
        if step["op"] != "MOVE" || step["toZone"] != "EXILE" || step.get("choice").is_some() {
            return None;
        }
        let objects = step["objects"].clone();
        objects.get("ref")?;
        if self.slots.len() > before + 1 || self.slots.iter().skip(before).any(|s| s["max"] != 1) {
            return None;
        }
        let owner = json!({"ref":"OWNER_OF","of":objects});
        let choose = json!({"op":"PUT_ON_TOP_OR_BOTTOM","objects":objects,"player":owner});
        if pair.as_rule() == Rule::top_or_bottom {
            return Some(vec![choose]);
        }
        let depth = match texts(pair, Rule::buried_rank).first().copied()? {
            "second" => 1,
            "third" => 2,
            _ => return None,
        };
        let top = |count: usize| {
            json!({"zones":["LIBRARY"],"pred":"OWNED_BY","player":owner,
                "ordering":{"by":"ZONE_POSITION","direction":"ASC"},"count":{"LITERAL":count}})
        };
        let above = |key: &str| json!({"ref":"REMEMBERED","key":key});
        let mut steps = vec![json!({"op":"REMEMBER","key":"buried.first","into":"MEMORY",
            "objects":top(1)})];
        if depth == 2 {
            steps.push(json!({"op":"REMEMBER","key":"buried.pair","into":"MEMORY",
                "objects":top(2)}));
        }
        steps.push(if text.ends_with(" or on the bottom") {
            choose
        } else {
            json!({"op":"MOVE","objects":objects,"toZone":"LIBRARY","position":"TOP"})
        });
        // The second card goes back first, so that the first ends above it.
        if depth == 2 {
            steps.push(json!({"op":"MOVE","toZone":"LIBRARY","position":"TOP",
                "objects":{"zones":["LIBRARY"],"op":"AND","conditions":[
                    {"pred":"SAME_AS","ref":"REMEMBERED","key":"buried.pair"},
                    {"op":"NOT","condition":{"pred":"SAME_AS","ref":"REMEMBERED","key":"buried.first"}}]}}));
        }
        steps.push(
            json!({"op":"MOVE","objects":above("buried.first"),"toZone":"LIBRARY",
            "position":"TOP"}),
        );
        Some(steps)
    }
}
