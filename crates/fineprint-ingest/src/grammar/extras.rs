// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of extras.pest (REQ-ING-005, REQ-DSL-013, REQ-DSL-014). `clauses.rs` hands its pairs
//! over; a word that a shape can't express keeps the whole line as residue.

use super::{
    clauses::{child, me, owned_in, texts},
    compound::{all, linked},
    selection,
    semantic::{Rule, Targets, quantity},
    trigger,
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// Where a spell that returns as a permanent keeps itself.
const RETURNED: &str = "action.reentry.exiled.spell";

/// Whether `rule` is one of the whole-clause instructions of extras.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::player_ward
            | Rule::joint_action
            | Rule::loyalty_window
            | Rule::form_change
            | Rule::spell_return
    )
}

/// CR 119.7, 119.8, 702.11c, 702.16b, 702.16e, 702.18a. The rules of one thing a player has.
fn ward(text: &str) -> Vec<Value> {
    let targeting = |keyword: &str, sources: &str| {
        json!({"type":"RULE","kind":"TARGETING_RULE","keyword":keyword,"sources":sources,
            "target_player":me()})
    };
    if text.ends_with("change") {
        return ["CANT_GAIN_LIFE", "CANT_LOSE_LIFE"]
            .map(|action| json!({"type":"RULE","kind":"LIFE_RULE","action":action,"players":me()}))
            .into();
    }
    if text.ends_with("hexproof") {
        return vec![targeting("HEXPROOF", "OPPONENTS")];
    }
    if text.ends_with("shroud") {
        return vec![targeting("SHROUD", "ANY")];
    }
    vec![
        targeting("PROTECTION", "ANY"),
        json!({"type":"RULE","kind":"SBA_RULE","rule":"PROTECTION","player":me()}),
        json!({"type":"RULE","kind":"DAMAGE_RULE","ability":{"kind":"REPLACEMENT",
            "abilityId":"ward.damage",
            "match":{"affected":me(),"event":"DAMAGE_DEALT"},
            "replaceWith":[{"op":"PREVENT"}]}}),
    ]
}

impl Targets {
    /// The instructions of one whole-clause rule.
    pub(super) fn further(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let text = pair.as_str();
        Some(match pair.as_rule() {
            Rule::player_ward => {
                let [term] = texts(pair, Rule::ward_term)[..] else {
                    return None;
                };
                let kind = if term == "end of turn" {
                    "UNTIL_END_OF_TURN"
                } else {
                    "UNTIL_YOUR_NEXT_TURN"
                };
                let effects: Vec<_> = texts(pair, Rule::ward_part)
                    .into_iter()
                    .flat_map(ward)
                    .collect();
                let mut steps = vec![json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":effects,
                    "duration":{"kind":kind}})];
                if let Some(rest) = texts(pair, Rule::ward_rest).first() {
                    steps.push(self.single(vocab, &format!("until {term}, {rest}"))?);
                }
                steps
            }
            Rule::joint_action => {
                let player = texts(pair, Rule::joint_player).first().copied()?;
                let verb = texts(pair, Rule::joint_verb).first().copied()?;
                let rest = texts(pair, Rule::joint_rest).first().copied()?;
                // A choice of the other player stays theirs: "of your choice" is not in the text.
                vec![
                    self.single(vocab, &format!("{verb} {rest}"))?,
                    self.single(vocab, &format!("{player} {verb}s {rest}"))?,
                ]
            }
            // CR 606.3. The permission is the player's; the permanents are found as they are when
            // an ability is activated.
            Rule::loyalty_window => {
                let group =
                    selection::live_filter(texts(pair, Rule::loyalty_group).first()?, false)?;
                vec![json!({"op":"CREATE_CONTINUOUS_EFFECT",
                    "duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"TIMING_PERMISSION","action":"LOYALTY",
                        "timing":"INSTANT","players":me(),"objects":group}]})]
            }
            // CR 707.2. The target is read exactly as for any other instruction about it.
            Rule::form_change => {
                let source = texts(pair, Rule::form_source).first().copied()?;
                let step = self.single(vocab, &format!("exile target {source}"))?;
                if step["op"] != "MOVE"
                    || step["toZone"] != "EXILE"
                    || step["objects"]["ref"] != "TARGET"
                {
                    return None;
                }
                let kind = if text.contains(" until end of turn") {
                    "UNTIL_END_OF_TURN"
                } else {
                    "PERMANENT"
                };
                vec![
                    json!({"op":"NATIVE_EFFECT","id":"native.permanent.become_copy","version":1,
                    "params":{"objects":{"ref":"SELF"},"of":step["objects"],
                        "duration":{"kind":kind}}}),
                ]
            }
            // CR 400.7. The card is followed into exile as a new object.
            Rule::spell_return => {
                if !self.spell {
                    return None;
                }
                let cond = trigger::compare(json!({"MEMORY":"source.castFromGraveyard"}), "1")?;
                let mut back = json!({"op":"MOVE","objects":{"ref":"REMEMBERED","key":RETURNED},
                    "toZone":"BATTLEFIELD","transformed":true});
                if let Some(kind) = texts(pair, Rule::kind).first() {
                    vocab.counter_kind(kind)?;
                    back["entryCounters"] = json!({*kind:{"LITERAL":1}});
                }
                vec![json!({"op":"IF","cond":cond,"then":[
                    {"op":"REMEMBER","key":RETURNED,"into":"MEMORY","objects":{"ref":"SELF"}},
                    {"op":"MOVE","objects":{"ref":"REMEMBERED","key":RETURNED},"toZone":"EXILE"},
                    back]})]
            }
            _ => return None,
        })
    }
}

/// Whether `rule` is one of the condition atoms of extras.pest.
pub(super) fn is_condition(rule: Rule) -> bool {
    matches!(rule, Rule::linked_types_test) || super::joined_forms::is_condition(rule)
}

/// A condition atom of extras.pest.
pub(super) fn condition(test: &Pair<'_, Rule>) -> Option<Value> {
    match test.as_rule() {
        Rule::linked_types_test => {
            let mut cards = linked();
            cards["zones"] = json!(["EXILE"]);
            trigger::compare(
                json!({"DISTINCT":{"attr":"CARD_TYPE","selector":cards}}),
                texts(test, Rule::guard_amount).first()?,
            )
        }
        rule if super::joined_forms::is_condition(rule) => super::joined_forms::condition(test),
        _ => None,
    }
}

/// Whether `rule` is one of the static abilities of extras.pest.
pub(super) fn is_static(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::legend_law
            | Rule::ward_law
            | Rule::output_law
            | Rule::split_discount
            | Rule::producer_discount
            | Rule::entry_ban
            | Rule::deck_copies
    )
}

/// The effects of a whole static ability of extras.pest.
pub(super) fn static_effects(pair: &Pair<'_, Rule>, envelope: &mut Value) -> Option<Vec<Value>> {
    // CR 113.6, 601.2f. A discount of the spell itself works on the stack.
    let mut discount = |amount: &Value| {
        envelope["functionsIn"] = json!(["STACK"]);
        json!({"type":"RULE","kind":"COST_REDUCTION","genericAmount":amount,
            "objects":{"ref":"SELF"}})
    };
    Some(vec![match pair.as_rule() {
        Rule::legend_law => {
            let group = selection::live_filter(texts(pair, Rule::legend_group).first()?, false)?;
            json!({"type":"RULE","kind":"SBA_RULE","rule":"NO_LEGEND_RULE","objects":group})
        }
        Rule::ward_law => return Some(ward(pair.as_str())),
        Rule::output_law => {
            let mut group = selection::permanent(texts(pair, Rule::permanent).first()?)?;
            group["zones"] = json!(["BATTLEFIELD"]);
            let least = quantity(texts(pair, Rule::number).first()?).filter(|n| *n > 0)?;
            let mana = child(pair, Rule::law_mana)?.as_str().to_ascii_uppercase();
            json!({"type":"RULE","kind":"MANA_RULE","action":"PRODUCE_INSTEAD","objects":group,
                "atLeast":least,"mana":mana})
        }
        // One card that is two of these things counts once.
        Rule::split_discount => {
            let kinds = json!({"op":"OR","conditions":[selection::typed_card("instant")?,
                selection::typed_card("sorcery")?,{"pred":"HAS_DESIGNATION","kind":"ADVENTURE"}]});
            let own = owned_in("GRAVEYARD", &me());
            let own = json!({"pred":own["pred"],"player":own["player"]});
            discount(&json!({"COUNT":all(&[own, kinds], &["GRAVEYARD"])}))
        }
        Rule::producer_discount => {
            let each = quantity(texts(pair, Rule::integer).first()?).filter(|n| *n > 0)?;
            let lands = json!({"MEMORY":"opponent.colorlessLands"});
            discount(&if each == 1 {
                lands
            } else {
                super::clauses::math("MUL", &json!({"LITERAL":each}), &lands)
            })
        }
        Rule::entry_ban => {
            let mut group = selection::typed_card(texts(pair, Rule::spell_kind).first()?)?;
            let zones: Vec<_> = texts(pair, Rule::ban_zone)
                .into_iter()
                .map(|zone| {
                    if zone == "graveyards" {
                        "GRAVEYARD"
                    } else {
                        "LIBRARY"
                    }
                })
                .collect();
            if zones.len() == 2 && zones[0] == zones[1] {
                return None;
            }
            group["zones"] = json!(zones);
            json!({"type":"RULE","kind":"PROHIBITION","action":"ENTER_BATTLEFIELD",
                "objects":group})
        }
        // It says nothing about a game: only the check of a deck reads it.
        Rule::deck_copies => {
            let mut rule = json!({"type":"RULE","kind":"ZONE_RULE","action":"DECK_COPIES"});
            if let Some(most) = texts(pair, Rule::number).first() {
                rule["limit"] = json!(quantity(most).filter(|n| *n > 0)?);
            }
            rule
        }
        _ => return None,
    }])
}

/// Whether `rule` is one of the replacement effects of extras.pest.
pub(super) fn is_replacement(rule: Rule) -> bool {
    matches!(rule, Rule::behold_entry)
}

/// CR 614.1c. What a replacement of extras.pest does to the entry of its own permanent.
pub(super) fn entry_change(pair: &Pair<'_, Rule>) -> Option<Vec<Value>> {
    let quality = selection::subtype(texts(pair, Rule::word).first()?)?;
    Some(vec![json!({"op":"MODIFY_EVENT","set":{"tapUnlessBehold":
        {"pred":"HAS_SUBTYPE","value":{"name":quality}}}})])
}
