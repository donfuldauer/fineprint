// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The shapes of wider.pest (REQ-ING-005, REQ-DSL-013, REQ-DSL-015). `clauses.rs` hands its pairs
//! over, as it does for extras.pest.

use super::{
    clauses::{child, texts},
    selection,
    semantic::{Rule, Targets, quantity},
    trigger,
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// Whether `rule` is one of the whole-clause instructions of wider.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::outside_offer
            | Rule::outside_put
            | Rule::outside_split
            | Rule::outside_search
            | Rule::outside_play
            | Rule::outside_cast
            | Rule::special_turn
            | Rule::turn_takeover
            | Rule::lasting_grant
            | Rule::meld_pair
    )
}

fn native(id: &str, params: &Value) -> Value {
    json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params})
}

/// What a card must be, without its zones. `None` inside: any card.
fn described(card: &Pair<'_, Rule>) -> Option<Option<Value>> {
    let kind = texts(card, Rule::hand_filter).first().copied();
    let mut filter = match kind {
        Some(kind) => Some(super::zones::inspected_card(kind, "")?),
        None => None,
    };
    if child(card, Rule::outside_self).is_some() {
        // `bind_search_name` puts the printed name in.
        let name = json!({"pred":"HAS_NAME","value":{"name":"~"}});
        filter = Some(match filter {
            Some(kind) => json!({"op":"AND","conditions":[kind,name]}),
            None => name,
        });
    }
    if let Some(fields) = filter.as_mut().and_then(Value::as_object_mut) {
        fields.remove("zones");
    }
    Some(filter)
}

fn amount(text: &str) -> Option<u32> {
    quantity(text).filter(|n| *n > 0)
}

impl Targets {
    /// The instructions of one whole-clause rule of wider.pest.
    pub(super) fn wider(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let numbers = || {
            texts(pair, Rule::number)
                .into_iter()
                .map(amount)
                .collect::<Option<Vec<_>>>()
        };
        if pair.as_rule() == Rule::special_turn {
            return self.special_turn(vocab, pair);
        }
        if pair.as_rule() == Rule::meld_pair {
            return self.meld_pair(pair);
        }
        if pair.as_rule() == Rule::lasting_grant {
            let mut step = self.single(vocab, &format!("{} until end of turn", pair.as_str()))?;
            if step["op"] != "CREATE_CONTINUOUS_EFFECT"
                || step["duration"]["kind"] != "UNTIL_END_OF_TURN"
            {
                return None;
            }
            step["duration"] = json!({"kind":"PERMANENT"});
            return Some(vec![step]);
        }
        if let Some(victim) = child(pair, Rule::turn_victim) {
            let player = self.reference(victim.as_str())?;
            let mut steps = vec![native(
                "native.turn.control_player",
                &json!({"player":player}),
            )];
            if child(pair, Rule::takeover_turn).is_some() {
                steps.push(native(
                    "native.turn.extra_turn",
                    &json!({"player":player,"afterNextTurn":true}),
                ));
            }
            return Some(steps);
        }
        let mut params = json!({});
        if let Some(card) = child(pair, Rule::outside_card)
            && let Some(filter) = described(&card)?
        {
            params["filter"] = filter;
        }
        Some(vec![match pair.as_rule() {
            Rule::outside_offer => {
                params["reveal"] = json!(true);
                if let Some(exiled) = child(pair, Rule::outside_exiled) {
                    // One list for both places, so both must describe the same cards.
                    if described(&exiled)?.unwrap_or_default() != params["filter"] {
                        return None;
                    }
                    params["also"] = json!(["EXILE"]);
                }
                native("native.outside.take", &params)
            }
            Rule::outside_put => {
                if text.starts_with("shuffle ") {
                    let [most] = numbers()?[..] else { return None };
                    params = json!({"count":{"LITERAL":most},"to":"LIBRARY_SHUFFLED"});
                } else {
                    if text.ends_with(" library") {
                        params["to"] = json!("LIBRARY_TOP");
                    }
                    // CR 400.11a. A card of a stated kind may be missing, any card may not.
                    if !text.starts_with("you may ") {
                        params["mandatory"] = json!(true);
                    }
                }
                native("native.outside.take", &params)
            }
            Rule::outside_split | Rule::outside_search if !numbers()?.is_empty() => {
                let [all, some] = numbers()?[..] else {
                    return None;
                };
                if some >= all
                    || text.ends_with("that card into your hand") != (some == 1)
                        && pair.as_rule() == Rule::outside_split
                {
                    return None;
                }
                params = json!({"count":{"LITERAL":all},"exactly":true,"differentNames":true,
                    "opponentChooses":some});
                if pair.as_rule() == Rule::outside_search {
                    params["filter"] =
                        selection::typed_card(texts(pair, Rule::hand_filter).first()?)?;
                    params["also"] = json!(["LIBRARY"]);
                    params["restToLibrary"] = json!(true);
                }
                native("native.outside.take", &params)
            }
            Rule::outside_search => {
                params["also"] = json!(["LIBRARY", "GRAVEYARD"]);
                params["reveal"] = json!(true);
                native("native.outside.take", &params)
            }
            Rule::outside_play => native("native.outside.permit", &params),
            Rule::outside_cast => {
                if let Some(kind) = texts(pair, Rule::hand_filter).first() {
                    params["filter"] = selection::typed_card(kind)?;
                }
                native("native.outside.cast", &params)
            }
            _ => return None,
        }])
    }

    /// CR 500.7, 614.10. The riders are the first thing that happens in the extra turn, so
    /// "that turn" is the current one when they do.
    fn special_turn(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut params = json!({});
        let mut then = Vec::new();
        if let Some(rule) = child(pair, Rule::no_prevention) {
            then.push(self.single(vocab, &format!("{} this turn", rule.as_str()))?);
        }
        if child(pair, Rule::turn_loss).is_some() {
            then.push(
                json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"thisTurn":true,
                "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
                "effect":[self.single(vocab, "you lose the game")?]}),
            );
        }
        if let Some(rest) = child(pair, Rule::bare_turn) {
            let text = rest.as_str();
            let steps = [
                (" untap ", "Untap"),
                (" upkeep ", "Upkeep"),
                (" draw ", "Draw"),
            ];
            let (_, step) = steps.iter().find(|(word, _)| text.contains(word))?;
            params["without"] = json!([step]);
        }
        if !then.is_empty() {
            params["then"] = json!(then);
        }
        Some(vec![native("native.turn.extra_turn", &params)])
    }

    /// CR 701.42a. The partner is chosen when several permanents fit, both are exiled together,
    /// and the exiled cards meld.
    fn meld_pair(&mut self, pair: &Pair<'_, Rule>) -> Option<Vec<Value>> {
        let you = json!({"ref":"CONTROLLER"});
        let attacks = child(pair, Rule::meld_attack).is_some();
        if attacks != pair.as_str().contains(" are attacking, ") {
            return None;
        }
        let other = child(pair, Rule::meld_other)?;
        let kind = child(&other, Rule::meld_kind)?;
        let name = child(&other, Rule::meld_name)?;
        let both = |what: Vec<Value>| {
            let mut conditions = what;
            conditions.push(json!({"pred":"OWNED_BY","player":you}));
            conditions.push(json!({"pred":"CONTROLLED_BY","player":you}));
            if attacks {
                conditions.push(json!({"pred":"ATTACKING"}));
            }
            json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":conditions})
        };
        let this = json!({"pred":"SAME_AS","ref":"SELF"});
        let partner = both(vec![
            super::zones::inspected_card(kind.as_str(), "").map(|mut kind| {
                if let Some(fields) = kind.as_object_mut() {
                    fields.remove("zones");
                }
                kind
            })?,
            json!({"pred":"HAS_NAME","value":{"name":format!("~named {}", name.as_str())}}),
            json!({"op":"NOT","condition":this}),
        ]);
        let mut tests = Vec::new();
        if let Some(test) = child(pair, Rule::condition) {
            tests.push(self.checked(test)?);
        }
        tests.push(trigger::compare(
            json!({"COUNT":both(vec![this.clone()])}),
            "at least 1",
        )?);
        tests.push(trigger::compare(json!({"COUNT":partner}), "at least 1")?);
        let melding = json!({"ref":"BOUND","var":MELDING});
        let meld = if attacks {
            native("native.action.meld", &json!({"objects":melding}))
        } else {
            json!({"op":"MELD","objects":melding})
        };
        let mut step = json!({"op":"CHOOSE_FROM","bind":"$partner",
            "choice":{"kind":"OBJECTS","chooser":you,"candidates":{"SELECTOR":partner},
                "min":{"LITERAL":1},"max":{"LITERAL":1}},
            "body":[{"op":"FOLLOW_MOVE","bind":MELDING,"body":[
                {"op":"MOVE","toZone":"EXILE","objects":{"zones":["BATTLEFIELD"],"op":"OR",
                    "conditions":[this,{"pred":"SAME_AS","ref":"BOUND","var":"$partner"}]}},
                meld]}]});
        if let Some(price) = child(pair, Rule::meld_price) {
            let mana = price.into_inner().next()?.as_str().to_ascii_uppercase();
            step = json!({"op":"UNLESS","payer":you,"cost":[{"cost":"PAY_MANA","mana":mana}],
                "ifPaid":[step],"body":[]});
        }
        Some(vec![
            json!({"op":"IF","cond":{"op":"AND","conditions":tests},"then":[step]}),
        ])
    }
}

const MELDING: &str = "$melding";

/// CR 603.4. The condition right after the event of a triggered ability is checked when the event
/// happens and again when the ability resolves. `body` is the ability's whole instruction text.
pub(super) fn lift_meld_test(body: &Pair<'_, Rule>, envelope: &mut Value) -> Option<()> {
    let mut clauses = body.clone().into_inner();
    if envelope["kind"] != "TRIGGERED"
        || clauses
            .next()
            .is_none_or(|p| p.as_rule() != Rule::meld_pair)
        || clauses.next().is_some()
        || envelope.get("interveningIf").is_some()
    {
        return Some(());
    }
    let step = envelope["effect"].get_mut(0)?;
    let (cond, then) = (step["cond"].take(), step["then"].take());
    envelope["interveningIf"] = cond;
    envelope["effect"] = then;
    Some(())
}

/// CR 103.6a. The parameters of a complete text about beginning the game on the battlefield.
pub(super) fn opening_entry(text: &str) -> Option<std::collections::BTreeMap<String, Value>> {
    let mut params = std::collections::BTreeMap::new();
    let mut rest = text.strip_prefix("if ~ is in your opening hand")?;
    if let Some(tail) = rest.strip_prefix(" and you're not the starting player") {
        params.insert("notStarting".into(), json!(true));
        rest = tail;
    }
    rest = rest.strip_prefix(", you may begin the game with ")?;
    let (this, tail) = rest.split_once(" on the battlefield")?;
    if !matches!(this, "it" | "him" | "her" | "them" | "~") {
        return None;
    }
    rest = tail;
    if let Some(tail) = rest.strip_suffix(". if you do, exile a card from your hand") {
        params.insert("exileFromHand".into(), json!(true));
        rest = tail;
    }
    if let Some(tail) = rest
        .strip_prefix(" with a ")
        .or_else(|| rest.strip_prefix(" with an "))
    {
        let (kind, on) = tail.split_once(" counter on ")?;
        if !matches!(on, "it" | "him" | "her" | "them" | "~")
            || kind.is_empty()
            || !kind.chars().all(|c| c.is_ascii_lowercase())
        {
            return None;
        }
        params.insert("counter".into(), json!(kind));
        rest = "";
    }
    rest.is_empty().then_some(params)
}

/// Whether `rule` is one of the static abilities of wider.pest.
pub(super) fn is_static(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::turn_refusal
            | Rule::extra_turn_rest
            | Rule::search_ban
            | Rule::value_ban
            | Rule::loyalty_twice
    )
}

/// The effects of a whole static ability of wider.pest.
pub(super) fn static_effects(pair: &Pair<'_, Rule>, envelope: &mut Value) -> Option<Vec<Value>> {
    let text = pair.as_str();
    let everyone = text.starts_with("if a player ") || text.starts_with("players ");
    let players = if everyone {
        json!({"players":"ALL_PLAYERS"})
    } else if text.starts_with("you ") {
        json!({"ref":"CONTROLLER"})
    } else {
        json!({"ref":"EACH_OPPONENT"})
    };
    Some(vec![match pair.as_rule() {
        Rule::turn_refusal => {
            json!({"type":"RULE","kind":"SKIP","turn":"EXTRA","players":players})
        }
        Rule::extra_turn_rest => {
            envelope["condition"] = trigger::compare(json!({"MEMORY":"turn.extra"}), "1")?;
            json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":{"ref":"SELF"},
                "rule":"CANT_ATTACK"})
        }
        Rule::value_ban => {
            let limit = quantity(texts(pair, Rule::number).first()?)?;
            let cmp = if text.ends_with(" less") { "LE" } else { "GE" };
            let mut tests = vec![json!({"pred":"MANA_VALUE","cmp":cmp,"value":{"LITERAL":limit}})];
            if let Some(kind) = texts(pair, Rule::hand_filter).first() {
                let mut kind = super::zones::inspected_card(kind, "")?;
                kind.as_object_mut()?.remove("zones");
                tests.push(kind);
            }
            json!({"type":"RULE","kind":"PROHIBITION","action":"CAST","players":players,
                "objects":{"zones":["STACK"],"op":"AND","conditions":tests}})
        }
        Rule::loyalty_twice => {
            json!({"type":"RULE","kind":"TIMING_PERMISSION","action":"LOYALTY_TWICE",
                "objects":{"ref":"SELF"},"players":players})
        }
        Rule::search_ban => {
            json!({"type":"RULE","kind":"PROHIBITION","action":"SEARCH_LIBRARY","players":players})
        }
        _ => return None,
    }])
}
