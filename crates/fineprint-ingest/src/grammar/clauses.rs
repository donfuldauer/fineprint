// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Clauses whose sentences share one antecedent, amount or choice (clauses.pest). Each action
//! covers the whole text of its rule and returns `None`, which leaves the line as residue, for
//! any part that it cannot express.

use super::{
    selection,
    semantic::{Core, Rule, Targets, quantity},
    statics, trigger,
};
use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

/// The link between a printed optional additional cost and the clause that reads its payment.
const PRINTED: &str = "printed";

pub(super) fn me() -> Value {
    json!({"ref":"CONTROLLER"})
}

pub(super) fn target(slot: usize) -> Value {
    json!({"ref":"TARGET","slot":slot})
}

pub(super) fn number(text: &str) -> Option<Value> {
    Some(if text == "x" {
        json!("X")
    } else {
        json!({"LITERAL":quantity(text)?})
    })
}

pub(super) fn math(op: &str, lhs: &Value, rhs: &Value) -> Value {
    json!({"MATH":{"op":op,"lhs":lhs,"rhs":rhs}})
}

pub(super) fn either(mut parts: Vec<Value>) -> Option<Value> {
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(json!({"op":"OR","conditions":parts})),
    }
}

pub(super) fn card_type(name: &str) -> Value {
    json!({"pred":"HAS_CARD_TYPE","value":{"name":name}})
}

pub(super) fn color(name: &str) -> Value {
    if name == "colorless" {
        json!({"pred":"IS_COLORLESS"})
    } else {
        json!({"pred":"HAS_COLOR","value":{"name":name}})
    }
}

pub(super) fn owned_in(zone: &str, player: &Value) -> Value {
    json!({"zones":[zone],"pred":"OWNED_BY","player":player})
}

/// Adds predicates to a selector without changing its zones.
pub(super) fn narrowed(mut selector: Value, more: Vec<Value>) -> Option<Value> {
    let zones = selector.as_object_mut()?.remove("zones")?;
    let mut conditions = vec![selector];
    conditions.extend(more);
    Some(json!({"zones":zones,"op":"AND","conditions":conditions}))
}

pub(super) fn remember(key: &str, value: &Value) -> Value {
    json!({"op":"REMEMBER","key":key,"into":"MEMORY","value":value})
}

fn until_end_of_turn(effects: &[Value]) -> Value {
    json!({"op":"CREATE_CONTINUOUS_EFFECT","effects":effects,
        "duration":{"kind":"UNTIL_END_OF_TURN"}})
}

/// Every descendant with this rule, in printed order.
pub(super) fn texts<'i>(pair: &Pair<'i, Rule>, rule: Rule) -> Vec<&'i str> {
    pair.clone()
        .into_inner()
        .filter(|p| p.as_rule() == rule)
        .map(|p| p.as_str())
        .collect()
}

pub(super) fn child<'i>(pair: &Pair<'i, Rule>, rule: Rule) -> Option<Pair<'i, Rule>> {
    pair.clone().into_inner().find(|p| p.as_rule() == rule)
}

/// The permanents of these types, in any zone.
fn any_of(kinds: &[&str]) -> Option<Value> {
    either(
        kinds
            .iter()
            .map(|kind| selection::permanent(kind))
            .collect::<Option<Vec<_>>>()?,
    )
}

/// Whether `rule` is one of the whole-clause instructions of clauses.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    super::compound::is_effect(rule)
        || super::extras::is_effect(rule)
        || super::wider::is_effect(rule)
        || super::library_forms::is_effect(rule)
        || super::trigger_forms::is_effect(rule)
        || super::joined_forms::is_effect(rule)
        || matches!(
            rule,
            Rule::counter_mixed
                | Rule::tiered_removal
                | Rule::rescaled_damage
                | Rule::exile_marked
                | Rule::energy_sweep
                | Rule::energy_burn
                | Rule::graded_look
                | Rule::three_ways
                | Rule::hand_exchange
                | Rule::hand_bottom
                | Rule::field_and_yard
                | Rule::name_purge
                | Rule::name_search
                | Rule::total_return
                | Rule::color_priced
                | Rule::strip_destroy
                | Rule::land_exchange
                | Rule::shield_spells
                | Rule::shared_ward
                | Rule::colored_target
                | Rule::small_target
                | Rule::return_either
                | Rule::gain_draw_discard
                | Rule::spare_airbend
                | Rule::hand_only_casting
                | Rule::attacker_exile
                | Rule::power_draw
                | Rule::target_yards
                | Rule::colored_sacrifice
                | Rule::burn_opposition
        )
}

/// A second paragraph that replaces the limit of the first (CR 608.2c).
pub(super) fn is_sequel(text: &str) -> bool {
    Core::parse(Rule::tiered_removal, text)
        .ok()
        .and_then(|mut pairs| pairs.next())
        .is_some_and(|pair| pair.as_str() == text)
}

/// A paragraph that goes on about the one creature the paragraph before it targeted
/// (CR 608.2c). Both are one spell ability with one target.
pub(super) fn is_continuation(first: &str, second: &str) -> bool {
    if first.starts_with("tap ")
        && first.ends_with(" target creatures.")
        && first.matches("target ").count() == 1
    {
        return Core::parse(Rule::same_group_sequel, second).is_ok();
    }
    first.matches("target ").count() == 1
        && first.contains("target creature ")
        && !first.contains(['"', '\n'])
        && Core::parse(Rule::same_creature_sequel, second).is_ok()
}

impl Targets {
    /// Compiles a complete instruction list written with the general rules.
    pub(super) fn piece(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<Vec<Value>> {
        let body = Core::parse(Rule::instructions, text).ok()?.next()?;
        if body.as_str() != text {
            return None;
        }
        self.sequence(vocab, body)
    }

    pub(super) fn single(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<Value> {
        let mut steps = self.piece(vocab, text)?;
        (steps.len() == 1).then(|| steps.remove(0))
    }

    pub(super) fn checked(&mut self, test: Pair<'_, Rule>) -> Option<Value> {
        let before = self.slots.len();
        let cond = trigger::resolution_condition(test, false, |name| self.reference(name))?;
        (self.slots.len() == before).then_some(cond)
    }

    fn add_slot(&mut self, selector: &Value, min: u64, max: u64) -> usize {
        let slot = self.slots.len();
        self.slots
            .push(json!({"slot":slot,"selector":selector,"min":min,"max":max}));
        slot
    }

    fn player_slot(&mut self, opponent: bool) -> usize {
        let any = json!({"pred":"IS_PLAYER"});
        let selector = if opponent {
            json!({"op":"AND","conditions":[any,{"pred":"SAME_AS","ref":"EACH_OPPONENT"}]})
        } else {
            any
        };
        self.add_slot(&selector, 1, 1)
    }

    /// The instructions of one whole-clause rule.
    pub(super) fn extra_effect(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        if super::compound::is_effect(pair.as_rule()) {
            return self.compound(vocab, &pair);
        }
        if super::library_forms::is_effect(pair.as_rule()) {
            return self.library_form(vocab, &pair);
        }
        if super::trigger_forms::is_effect(pair.as_rule()) {
            return self.joined(vocab, pair);
        }
        if super::joined_forms::is_effect(pair.as_rule()) {
            return self.joined_sentence(vocab, pair).map(|step| vec![step]);
        }
        if super::extras::is_effect(pair.as_rule()) {
            return self.further(vocab, &pair);
        }
        if super::wider::is_effect(pair.as_rule()) {
            return self.wider(vocab, &pair);
        }
        let text = pair.as_str();
        Some(match pair.as_rule() {
            Rule::counter_mixed => vec![self.counter_mixed(&pair)?],
            Rule::tiered_removal => vec![self.tiered_removal(&pair)?],
            Rule::rescaled_damage => vec![self.rescaled_damage(vocab, &pair)?],
            Rule::exile_marked => {
                // CR 611.2c. The permanents already dealt damage by this spell are known when
                // the spell resolves, and nothing else is dealt damage by it later.
                if !self.spell {
                    return None;
                }
                let noun = if text.starts_with("if a creature") {
                    "creature"
                } else {
                    "permanent"
                };
                let marked = selection::live_filter(
                    &format!("{noun} that was dealt damage by ~ this turn"),
                    false,
                )?;
                vec![until_end_of_turn(&[
                    json!({"type":"RULE","kind":"ZONE_RULE","action":"EXILE_IF_DIES","objects":marked}),
                ])]
            }
            Rule::energy_sweep => {
                let kinds = texts(&child(&pair, Rule::energy_kinds)?, Rule::permanent);
                let mut objects = json!({"op":"AND","conditions":[any_of(&kinds)?,
                    {"pred":"MANA_VALUE","cmp":"LE","value":{"MEMORY":"resolution.number.$quantity"}}]});
                objects["zones"] = json!(["BATTLEFIELD"]);
                self.energy_offer(vocab, &pair, json!({"op":"DESTROY","objects":objects}))?
            }
            Rule::energy_burn => {
                let mut kinds = texts(&pair, Rule::permanent);
                let noun = kinds.pop()?;
                let mut selector = any_of(&kinds)?;
                if noun != "permanent" && !selection::entails_type(&selector, noun) {
                    return None;
                }
                selector["zones"] = json!(["BATTLEFIELD"]);
                let slot = self.add_slot(&selector, 1, 1);
                self.energy_offer(
                    vocab,
                    &pair,
                    json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":target(slot),
                        "amount":{"MEMORY":"resolution.number.$quantity"}}),
                )?
            }
            Rule::graded_look => self.graded_look(vocab, pair)?,
            Rule::three_ways => self.three_ways(vocab)?,
            Rule::hand_exchange => {
                let key = "action.impulse.exiled.hand";
                // The draw counts the cards this same instruction exiled.
                vec![
                    json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":owned_in("HAND", &me())}),
                    json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
                        {"op":"MOVE","objects":{"ref":"REMEMBERED","key":key},"toZone":"EXILE"},
                        {"op":"DRAW","player":me(),"count":{"COUNT":{"zones":["EXILE"],
                            "pred":"SAME_AS","ref":"REMEMBERED","key":key}}}]}),
                    json!({"op":"PLAY_PERMISSION_GRANT","who":me(),
                        "objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key},
                        "duration":{"kind":"UNTIL_END_OF_YOUR_NEXT_TURN"}}),
                ]
            }
            Rule::hand_bottom => {
                let key = "clause.hand";
                let hand = json!({"COUNT":owned_in("HAND", &me())});
                let mut drawn = math("SUB", &json!({"MEMORY":key}), &hand);
                if let Some(more) = texts(&pair, Rule::number).first() {
                    drawn = math("ADD", &drawn, &number(more)?);
                }
                vec![
                    remember(key, &hand),
                    json!({"op":"MOVE","objects":owned_in("HAND", &me()),"toZone":"LIBRARY",
                        "position":"BOTTOM","choice":{"chooser":me(),"kind":"OBJECTS",
                            "min":{"LITERAL":0},"max":hand,"hidden":true}}),
                    json!({"op":"DRAW","player":me(),"count":drawn}),
                ]
            }
            Rule::field_and_yard => {
                let kind = selection::permanent(texts(&pair, Rule::permanent).first()?)?;
                let player = target(self.player_slot(true));
                vec![
                    json!({"op":"MOVE","toZone":"EXILE",
                        "objects":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                            {"pred":"CONTROLLED_BY","player":player},kind]},
                        "choice":{"chooser":player,"kind":"OBJECTS",
                            "min":{"LITERAL":1},"max":{"LITERAL":1}}}),
                    json!({"op":"MOVE","objects":owned_in("GRAVEYARD", &player),"toZone":"EXILE"}),
                ]
            }
            Rule::name_purge => vec![name_purge()],
            Rule::name_search => {
                // One target, chosen as the spell is put on the stack, and never moved itself.
                let mut steps = self.piece(
                    vocab,
                    "exile target creature card from a graveyard. search its owner's graveyard, \
                     hand, and library for any number of cards with the same name as that card \
                     and exile them. then that player shuffles",
                )?;
                if steps.len() != 3 || steps[0]["op"] != "MOVE" {
                    return None;
                }
                steps.remove(0);
                self.slots.last_mut()?["selector"] = json!({"zones":["GRAVEYARD"],"op":"NOT",
                    "condition":{"op":"AND","conditions":[card_type("Land"),
                        {"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}}]}});
                steps
            }
            Rule::total_return => {
                let kind = selection::typed_card(texts(&pair, Rule::spell_kind).first()?)?;
                let limit = number(texts(&pair, Rule::number).first()?)?;
                vec![total_return(&kind, &limit)?]
            }
            Rule::color_priced => {
                let verb = text.split_once(' ')?.0;
                let action = self.single(
                    vocab,
                    &format!("{verb} {}", child(&pair, Rule::object)?.as_str()),
                )?;
                let mut object = action["objects"].clone();
                let slot = usize::try_from(object["slot"].as_u64()?).ok()?;
                if object["ref"] != "TARGET" || self.slots.get(slot)?["max"] != 1 {
                    return None;
                }
                object["attr"] = json!("MANA_VALUE");
                vec![json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"LE",
                    "lhs":{"ATTR":object},"rhs":statics::spent_colors(&json!({"ref":"SELF"}))?},
                    "then":[action]})]
            }
            Rule::strip_destroy => {
                let group = child(&pair, Rule::filtered_group)?;
                let selector = selection::live_filter(group.as_str(), false)?;
                if !selection::entails_type(&selector, "creature") {
                    return None;
                }
                let key = "action.cohort.stripped";
                // "Those creatures" are the ones found before their abilities were lost.
                vec![
                    json!({"op":"REMEMBER","into":"MEMORY","key":key,"objects":selector}),
                    until_end_of_turn(&[json!({"type":"CHAR","layer":"6","affected":selector,
                        "modification":{"op":"REMOVE_ALL_ABILITIES"}})]),
                    json!({"op":"DESTROY","objects":{"ref":"REMEMBERED","key":key}}),
                ]
            }
            Rule::land_exchange => {
                let key = "clause.lands";
                let lands = json!({"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    card_type("Land"),{"pred":"CONTROLLED_BY","player":me()}]}});
                let mut steps = vec![remember(key, &lands)];
                steps.push(self.single(vocab, "sacrifice any number of lands")?);
                let mut search = self.piece(
                    vocab,
                    "search your library for up to two land cards, put them onto the battlefield \
                     tapped, then shuffle",
                )?;
                if search.len() != 2 || search[0]["op"] != "SEARCH_LIBRARY" {
                    return None;
                }
                search[0]["count"] = math("SUB", &json!({"MEMORY":key}), &lands);
                steps.append(&mut search);
                steps
            }
            // CR 701.6. The rule covers every spell its controller casts before the turn ends.
            Rule::shield_spells => vec![until_end_of_turn(&[
                json!({"type":"RULE","kind":"PROHIBITION","action":"COUNTER",
                "objects":{"zones":["STACK"],"pred":"CONTROLLED_BY","player":me()}}),
            ])],
            Rule::shared_ward => {
                let colors = texts(&pair, Rule::color);
                let list = colors.join(" and from ");
                let mut step = self.single(
                    vocab,
                    &format!("permanents you control gain hexproof from {list} until end of turn"),
                )?;
                let effects = step["effects"].as_array_mut()?;
                for name in colors {
                    let quality = serde_json::to_string(&color(name)).ok()?;
                    effects.push(json!({"type":"RULE","kind":"TARGETING_RULE",
                        "keyword":"HEXPROOF","sources":"OPPONENTS","target_player":me(),
                        "quality":quality}));
                }
                vec![step]
            }
            Rule::colored_target => {
                let (action, rest) = text.split_once(" that's ")?;
                let step = self.single(vocab, action)?;
                let colors = rest.split(" or ").map(color).collect();
                let slot = self.slots.last_mut()?;
                slot["selector"] = narrowed(slot["selector"].take(), vec![either(colors)?])?;
                vec![step]
            }
            Rule::small_target => {
                let (action, _) = text.split_once(" with ")?;
                let step = self.single(vocab, action)?;
                let limit = number(texts(&pair, Rule::number).first()?)?;
                let tests = ["POWER", "TOUGHNESS"]
                    .map(|stat| json!({"pred":stat,"cmp":"LE","value":limit}))
                    .into();
                let slot = self.slots.last_mut()?;
                slot["selector"] = narrowed(slot["selector"].take(), vec![either(tests)?])?;
                vec![step]
            }
            Rule::return_either => {
                let noun = child(&pair, Rule::qualified)?.as_str();
                let mut permanent = selection::live_filter(noun, false)?;
                permanent.as_object_mut()?.remove("zones");
                let spell = json!({"op":"NOT","condition":{"pred":"IS_PERMANENT"}});
                // CR 110.1, 112.1. The controller limits both arms, as for every other
                // "target spell or permanent".
                let mut tests = vec![either(vec![spell, permanent])?];
                if text.contains(" controls to ") || text.contains(" control to ") {
                    tests.push(json!({"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}));
                } else if !text.starts_with(&format!("return target spell or {noun} to ")) {
                    return None;
                }
                let mut selector = if tests.len() == 1 {
                    tests.remove(0)
                } else {
                    json!({"op":"AND","conditions":tests})
                };
                selector["zones"] = json!(["BATTLEFIELD", "STACK"]);
                let slot = self.add_slot(&selector, 1, 1);
                vec![json!({"op":"MOVE","objects":target(slot),"toZone":"HAND"})]
            }
            Rule::gain_draw_discard => {
                let list = text.replacen(" life, draw ", " life, then draw ", 1);
                self.piece(vocab, &list)?
            }
            Rule::spare_airbend => {
                let mut step = self.single(vocab, "airbend all other creatures")?;
                let mut spared = target(self.add_slot(
                    &json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
                    0,
                    1,
                ));
                spared["pred"] = json!("SAME_AS");
                let objects = step
                    .pointer_mut("/body/0/objects")
                    .filter(|objects| objects["conditions"][1]["op"] == "NOT")?;
                objects["conditions"][1]["condition"] = spared;
                vec![step]
            }
            Rule::hand_only_casting => {
                let mut step = self.single(
                    vocab,
                    "until your next turn, your opponents can't cast spells",
                )?;
                let rule = step.pointer_mut("/effects/0")?;
                if rule["kind"] != "PROHIBITION" {
                    return None;
                }
                rule["exceptFrom"] = json!(["HAND"]);
                vec![step]
            }
            Rule::attacker_exile => {
                let player = target(self.player_slot(false));
                let attackers = json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    {"pred":"IS_CREATURE"},{"pred":"ATTACKING"},
                    {"pred":"CONTROLLED_BY","player":player}]});
                let key = "clause.attackers";
                let count = json!({"COUNT":attackers});
                vec![
                    remember(key, &count),
                    json!({"op":"MOVE","objects":attackers,"toZone":"EXILE"}),
                    json!({"op":"MAY","player":player,"body":[
                        {"op":"SEARCH_LIBRARY","tapped":true,"player":player,
                            "selector":{"zones":["LIBRARY"],"op":"AND","conditions":[
                                card_type("Land"),
                                {"pred":"HAS_SUPERTYPE","value":{"name":"Basic"}}]},
                            "count":math("SUB", &json!({"MEMORY":key}), &count),
                            "toZone":"BATTLEFIELD"},
                        {"op":"SHUFFLE","player":player}]}),
                ]
            }
            Rule::power_draw => {
                let player = target(self.player_slot(text.starts_with("target opponent")));
                let key = "clause.power";
                let last = json!({"MEMORY":key});
                // CR 121.4. One card more than the library holds already loses the game, so a
                // larger count is never needed and the doubling cannot overflow.
                let enough = math(
                    "ADD",
                    &json!({"COUNT":owned_in("LIBRARY", &player)}),
                    &json!({"LITERAL":1}),
                );
                let doubled = math("MUL", &last, &json!({"LITERAL":2}));
                vec![
                    remember(key, &json!({"LITERAL":1})),
                    json!({"op":"REPEAT","times":"X","body":[
                        remember(key, &math("MIN", &doubled, &enough))]}),
                    json!({"op":"DRAW","player":player,"count":last}),
                ]
            }
            Rule::target_yards => {
                let slot = self.add_slot(&json!({"pred":"IS_PLAYER"}), 0, u64::from(u32::MAX));
                vec![
                    json!({"op":"MOVE","objects":owned_in("GRAVEYARD", &target(slot)),
                        "toZone":"EXILE"}),
                ]
            }
            Rule::colored_sacrifice => {
                let colored = json!({"zones":["BATTLEFIELD"],"op":"NOT",
                    "condition":{"pred":"IS_COLORLESS"}});
                vec![json!({"op":"SACRIFICE","player":{"players":"ALL_PLAYERS"},
                    "selector":colored,"count":{"COUNT":colored}})]
            }
            Rule::burn_opposition => {
                let kinds = any_of(&texts(&pair, Rule::permanent))?;
                let amount = number(texts(&pair, Rule::number).first()?)?;
                let theirs = json!({"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}});
                vec![
                    json!({"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"amount":amount,
                    "recipients":{"op":"OR","conditions":[
                        {"op":"AND","conditions":[{"pred":"IS_PLAYER"},
                            {"pred":"SAME_AS","ref":"EACH_OPPONENT"}]},
                        {"op":"AND","conditions":[kinds,theirs]}]}}),
                ]
            }
            _ => return None,
        })
    }

    // CR 113.9, 115.5, 405.4. An ability on the stack has none of the characteristics that the
    // spell arm asks about, so one selector with two arms names exactly the printed set.
    fn counter_mixed(&mut self, pair: &Pair<'_, Rule>) -> Option<Value> {
        let kinds = texts(pair, Rule::stack_sort)
            .into_iter()
            .map(|kind| {
                let mut spell = selection::spell_filter(kind)?;
                spell.as_object_mut()?.remove("zones");
                Some(spell)
            })
            .collect::<Option<Vec<_>>>()?;
        let ability = pair.as_str().contains("triggered ability");
        let mut parts = kinds;
        if ability {
            parts.push(json!({"pred":"HAS_DESIGNATION","kind":"TRIGGERED_ABILITY"}));
        }
        let mut selector = either(parts)?;
        selector["zones"] = json!(["STACK"]);
        let slot = self.add_slot(&selector, 1, 1);
        let mut step = json!({"op":"COUNTER_SPELL","objects":target(slot)});
        if ability {
            step["abilities"] = json!(true);
        }
        Some(step)
    }

    // CR 608.2c. "Instead" replaces the first instruction, not only its amount: with the larger
    // limit in force the smaller one is never tested.
    fn tiered_removal(&mut self, pair: &Pair<'_, Rule>) -> Option<Value> {
        let nouns = texts(pair, Rule::permanent);
        let limits = texts(pair, Rule::number);
        let ([first, second], [low, high]) = (nouns.as_slice(), limits.as_slice()) else {
            return None;
        };
        if first != second && *second != "permanent" {
            return None;
        }
        let mut selector = selection::permanent(first)?;
        selector["zones"] = json!(["BATTLEFIELD"]);
        let slot = self.add_slot(&selector, 1, 1);
        let cond = self.checked(child(pair, Rule::condition)?)?;
        let destroy = |limit: &str| {
            Some(json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"LE",
                "lhs":{"ATTR":{"ref":"TARGET","slot":slot,"attr":"MANA_VALUE"}},
                "rhs":number(limit)?},
                "then":[{"op":"DESTROY","objects":target(slot)}]}))
        };
        Some(json!({"op":"IF","cond":cond,"then":[destroy(high)?],"else":[destroy(low)?]}))
    }

    fn rescaled_damage(&mut self, vocab: &RulesVocabulary, pair: &Pair<'_, Rule>) -> Option<Value> {
        let first = child(pair, Rule::rescaled_first)?;
        let nouns = texts(&first, Rule::permanent);
        let again = *texts(pair, Rule::permanent).first()?;
        if again != "permanent" && nouns != [again] {
            return None;
        }
        let before = self.slots.len();
        let damage = self.single(vocab, first.as_str())?;
        if damage["op"] != "DEAL_DAMAGE"
            || damage["recipients"]["ref"] != "TARGET"
            || self.slots.len() != before + 1
        {
            return None;
        }
        let cond = self.checked(child(pair, Rule::condition)?)?;
        let mut other = damage.clone();
        other["amount"] = number(texts(pair, Rule::number).first()?)?;
        let mut then = vec![other];
        if let Some(rider) = child(pair, Rule::rescaled_rider) {
            let mut rider = self.piece(vocab, &spelled(rider.as_str()))?;
            then.append(&mut rider);
        }
        Some(json!({"op":"IF","cond":cond,"then":then,"else":[damage]}))
    }

    // CR 107.14, 608.2d. The player names an amount they can pay while the effect resolves.
    // Paying it removes that many energy counters before the action that measures it.
    fn energy_offer(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
        action: Value,
    ) -> Option<Vec<Value>> {
        let gain = child(pair, Rule::energy_gain)?;
        let get = self.single(vocab, &format!("you get {}", gain.as_str()))?;
        let pay = json!({"op":"REMOVE_COUNTERS","objects":me(),"kind":"energy",
            "count":{"MEMORY":"resolution.number.$quantity"}});
        Some(vec![
            get,
            json!({"op":"CHOOSE_FROM","bind":"$quantity","body":[pay,action],
                "choice":{"kind":"NUMBER","chooser":me(),"upTo":true,
                    "max":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"COUNTERS":"energy"}}}}}),
        ])
    }

    fn graded_look(&mut self, vocab: &RulesVocabulary, pair: Pair<'_, Rule>) -> Option<Vec<Value>> {
        let orders = texts(&pair, Rule::look_order);
        let counts = texts(&pair, Rule::number);
        let [usual, other] = counts.as_slice() else {
            return None;
        };
        if orders.windows(2).any(|w| w[0] != w[1]) {
            return None;
        }
        let look = child(&pair, Rule::look_count)?;
        let mut steps = self.piece(
            vocab,
            &format!(
                "look at the top {}. put {usual} of them into your hand and the rest {}",
                look.as_str(),
                orders.first()?
            ),
        )?;
        let kept = steps
            .iter()
            .position(|step| step["op"] == "MOVE" && step["toZone"] == "HAND")?;
        let cond = self.checked(child(&pair, Rule::condition)?)?;
        let first = steps[kept].take();
        let mut second = first.clone();
        for bound in ["min", "max"] {
            if first["choice"][bound] != number(usual)? {
                return None;
            }
            second["choice"][bound] = number(other)?;
        }
        steps[kept] = json!({"op":"IF","cond":cond,"then":[second],"else":[first]});
        Some(steps)
    }

    // The order of the three moves matters only when fewer than three cards were seen: the last
    // of two cards goes to the bottom, so a card is exiled only while two are left.
    fn three_ways(&mut self, vocab: &RulesVocabulary) -> Option<Vec<Value>> {
        let mut steps = self.piece(
            vocab,
            "look at the top three cards of your library. put one of them into your hand and the \
             rest on the bottom of your library in any order",
        )?;
        let bottom = steps.pop()?;
        let left = bottom["objects"].clone();
        if bottom["position"] != "BOTTOM" || left["zones"] != json!(["LIBRARY"]) {
            return None;
        }
        let key = "action.impulse.exiled.left";
        steps.push(
            json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":left},
                "rhs":{"LITERAL":2}},"then":[
            {"op":"REMEMBER","key":key,"into":"MEMORY","objects":left},
            {"op":"MOVE","objects":{"ref":"REMEMBERED","key":key},"toZone":"EXILE",
                "choice":{"chooser":me(),"kind":"OBJECTS","min":{"LITERAL":1},
                    "max":{"LITERAL":1},"hidden":true}},
            {"op":"PLAY_PERMISSION_GRANT","who":me(),
                "objects":{"zones":["EXILE"],"pred":"SAME_AS","ref":"REMEMBERED","key":key},
                "duration":{"kind":"UNTIL_END_OF_TURN"}}]}),
        );
        steps.push(bottom);
        Some(steps)
    }
}

/// "You" is implied in a rider that follows "and you".
fn spelled(rider: &str) -> String {
    if rider.starts_with("gain ") {
        format!("you {rider}")
    } else {
        rider.to_owned()
    }
}

// CR 400.7, 608.2h. The chosen card is not a target. Its name and owner stay known after it has
// been exiled, and the hand is measured around the search alone.
fn name_purge() -> Value {
    let bind = "$purged";
    let key = "clause.hand";
    let card = json!({"ref":"BOUND","var":bind});
    let owner = json!({"ref":"OWNER_OF","of":card});
    let hand = json!({"COUNT":owned_in("HAND", &owner)});
    let yards = owned_in("GRAVEYARD", &json!({"ref":"EACH_OPPONENT"}));
    let all = json!({"COUNT":{"zones":["GRAVEYARD","HAND","LIBRARY"],
        "pred":"OWNED_BY","player":owner}});
    json!({"op":"IF","cond":{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":yards},"rhs":{"LITERAL":1}},
    "then":[{"op":"CHOOSE_FROM","bind":bind,
        "choice":{"kind":"OBJECTS","chooser":me(),"candidates":{"SELECTOR":yards},
            "min":{"LITERAL":1},"max":{"LITERAL":1}},
        "body":[
            {"op":"MOVE","objects":card,"toZone":"EXILE"},
            remember(key, &hand),
            {"op":"SEARCH_LIBRARY","includeGraveyard":true,"includeHand":true,"player":owner,
                "selector":{"zones":["LIBRARY"],"pred":"SHARES","attr":"NAME","with":card},
                "count":all,"toZone":"EXILE",
                "choice":{"chooser":me(),"kind":"OBJECTS","max":all,"upTo":true,
                    "hidden":true,"revealTo":me()}},
            {"op":"SHUFFLE","player":owner},
            {"op":"DRAW","player":owner,"count":math("SUB", &json!({"MEMORY":key}), &hand)}
        ]}]})
}

// The cards are chosen while the ability resolves. The second one must fit in what the first
// leaves of the total, and both enter at the same time.
fn total_return(kind: &Value, limit: &Value) -> Option<Value> {
    let card = |more: Vec<Value>| {
        let mut conditions = vec![json!({"pred":"OWNED_BY","player":me()}), kind.clone()];
        conditions.extend(more);
        json!({"zones":["GRAVEYARD"],"op":"AND","conditions":conditions})
    };
    let bound = |var: &str| json!({"zones":["GRAVEYARD"],"pred":"SAME_AS","ref":"BOUND","var":var});
    let pick = |candidates: Value, var: &str, body: Value| {
        json!({"op":"CHOOSE_FROM","bind":var,"body":[body],
            "choice":{"kind":"OBJECTS","chooser":me(),"candidates":{"SELECTOR":candidates},
                "upTo":true,"max":{"LITERAL":1}}})
    };
    let spent = json!({"AGGREGATE":{"op":"SUM","attr":"MANA_VALUE","selector":bound("$first")}});
    let left = math("SUB", limit, &spent);
    let both = either(
        ["$first", "$second"]
            .map(|var| json!({"pred":"SAME_AS","ref":"BOUND","var":var}))
            .into(),
    )?;
    let mut chosen = both;
    chosen["zones"] = json!(["GRAVEYARD"]);
    let enter = json!({"op":"MOVE","objects":chosen,"toZone":"BATTLEFIELD","underControlOf":me()});
    let second = card(vec![
        json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"BOUND","var":"$first"}}),
        json!({"pred":"MANA_VALUE","cmp":"LE","value":left}),
    ]);
    let first = card(vec![json!({"pred":"MANA_VALUE","cmp":"LE","value":limit})]);
    Some(pick(first, "$first", pick(second, "$second", enter)))
}

/// Whether `rule` is one of the condition atoms of clauses.pest.
pub(super) fn is_condition(rule: Rule) -> bool {
    super::compound::is_condition(rule)
        || super::group_forms::is_condition(rule)
        || super::extras::is_condition(rule)
        || matches!(
            rule,
            Rule::printed_cost_test
                | Rule::yard_pair_test
                | Rule::opponent_color_test
                | Rule::other_origin_test
        )
}

/// A condition atom of clauses.pest.
pub(super) fn condition(test: &Pair<'_, Rule>) -> Option<Value> {
    match test.as_rule() {
        // Linked to its cost by `bind_face`.
        Rule::printed_cost_test => trigger::compare(
            json!({"MEMORY":format!("costPaid.{PRINTED}")}),
            "one or more",
        ),
        // One card can be both kinds.
        Rule::yard_pair_test => {
            let tests = texts(test, Rule::spell_kind)
                .into_iter()
                .map(|kind| {
                    let card = json!({"zones":["GRAVEYARD"],"op":"AND","conditions":[
                        {"pred":"OWNED_BY","player":me()},selection::typed_card(kind)?]});
                    trigger::compare(json!({"COUNT":card}), "one or more")
                })
                .collect::<Option<Vec<_>>>()?;
            Some(json!({"op":"AND","conditions":tests}))
        }
        Rule::opponent_color_test => {
            let colors = texts(test, Rule::color).into_iter().map(color).collect();
            trigger::compare(
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"EACH_OPPONENT"},
                    "where":either(colors)?}}}),
                "one or more",
            )
        }
        // A copy was not cast at all, so it was not cast from a hand either.
        Rule::other_origin_test => Some(json!({"op":"NOT","condition":
            trigger::compare(json!({"MEMORY":"source.castFromHand"}), "1")?})),
        rule if super::extras::is_condition(rule) => super::extras::condition(test),
        rule if super::group_forms::is_condition(rule) => super::group_forms::condition(test),
        _ => super::compound::condition(test),
    }
}

/// Whether `rule` is one of the static abilities of clauses.pest.
pub(super) fn is_static(rule: Rule) -> bool {
    super::library_forms::is_static(rule)
        || super::extras::is_static(rule)
        || super::wider::is_static(rule)
        || matches!(
            rule,
            Rule::land_of_choice
                | Rule::named_land_grant
                | Rule::ordinal_flyer
                | Rule::priced_history
                | Rule::priced_offturn
                | Rule::price_floor
                | Rule::sorcery_only
                | Rule::group_ward
                | Rule::yard_type_discount
        )
}

/// A whole static ability of clauses.pest.
pub(super) fn static_ability(
    pair: &Pair<'_, Rule>,
    id: &str,
    envelope: &mut Value,
    vocab: &RulesVocabulary,
) -> Option<()> {
    let everyone = json!({"players":"ALL_PLAYERS"});
    let spells = json!({"zones":["STACK"]});
    let amount = |n: &str| Some(json!({"LITERAL":quantity(n)?}));
    let integer = || amount(texts(pair, Rule::integer).first()?);
    let effects = match pair.as_rule() {
        // CR 305.7, 607.2d. Linked to the entry choice by `bind_face`.
        rule if super::library_forms::is_static(rule) => {
            super::library_forms::static_effects(pair, id, envelope, vocab)?
        }
        rule if super::extras::is_static(rule) => super::extras::static_effects(pair, envelope)?,
        rule if super::wider::is_static(rule) => super::wider::static_effects(pair, envelope)?,
        Rule::land_of_choice => vec![json!({"type":"CHAR","layer":"4","affected":{"ref":"SELF"},
            "modification":{"op":"SET_TYPES","chosenLandType":true}})],
        Rule::named_land_grant => {
            let span = serde_json::from_value(envelope["textSpan"].clone()).ok()?;
            let quote = child(pair, Rule::quoted_grant)?;
            super::forms::quoted(vocab, &format!("{id}.grant"), span, quote.as_str())?
                .iter()
                .map(|ability| {
                    let mut land = card_type("Land");
                    land["zones"] = json!(["BATTLEFIELD"]);
                    Some(json!({"type":"CHAR","layer":"6","affected":land,
                        "modification":{"op":"ADD_ABILITY","ofChoice":"chosenName",
                            "ability":serde_json::to_value(ability).ok()?}}))
                })
                .collect::<Option<Vec<_>>>()?
        }
        Rule::ordinal_flyer => {
            let kind = selection::spell_filter(texts(pair, Rule::spell_kind).first()?)?;
            let keyword = selection::value_constraint(texts(pair, Rule::static_keyword).first()?)?;
            let objects = narrowed(
                kind,
                vec![keyword, json!({"pred":"CONTROLLED_BY","player":me()})],
            )?;
            envelope["condition"] =
                trigger::compare(json!({"MEMORY":"turn.controllerActive"}), "1")?;
            vec![
                json!({"type":"RULE","kind":"COST_REDUCTION","castOrdinal":1,
                "genericAmount":integer()?,"objects":objects}),
            ]
        }
        // CR 601.2f. The price depends on the player casting the spell.
        Rule::priced_history => {
            let others =
                json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":{"ref":"CONTROLLER"}}}});
            vec![
                json!({"type":"RULE","kind":"COST_INCREASE","objects":spells,"players":everyone,
                "amountFor":"CASTER","genericAmount":math("MUL", &integer()?, &others)}),
            ]
        }
        Rule::priced_offturn => {
            let away = math(
                "SUB",
                &json!({"LITERAL":1}),
                &json!({"MEMORY":"turn.controllerActive"}),
            );
            vec![
                json!({"type":"RULE","kind":"COST_INCREASE","objects":spells,"players":everyone,
                "amountFor":"CASTER","genericAmount":math("MUL", &integer()?, &away)}),
            ]
        }
        Rule::price_floor => {
            let limits = texts(pair, Rule::number);
            let [below, floor] = limits.as_slice() else {
                return None;
            };
            let floor = quantity(floor).filter(|n| *n > 0 && quantity(below) == Some(*n))?;
            envelope["condition"] = json!({"pred":"UNTAPPED"});
            vec![json!({"type":"RULE","kind":"COST_MINIMUM","minimum":floor,
                "objects":spells,"players":everyone})]
        }
        Rule::sorcery_only => vec![json!({"type":"RULE","kind":"PROHIBITION","action":"CAST",
            "players":{"ref":"EACH_OPPONENT"},"exceptTiming":"SORCERY"})],
        // CR 702.11b.
        Rule::group_ward => {
            let kind = texts(pair, Rule::kind).first().copied()?;
            vocab.counter_kind(kind)?;
            let group = child(pair, Rule::qualified)?;
            envelope["condition"] = json!({"pred":"HAS_COUNTER","kind":kind});
            let others = selection::live_filter(&format!("{} you control", group.as_str()), true)?;
            vec![
                json!({"type":"RULE","kind":"TARGETING_RULE","keyword":"HEXPROOF",
                    "sources":"OPPONENTS","target_player":me()}),
                json!({"type":"CHAR","layer":"6","affected":others,
                    "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD",
                        "abilityId":format!("{id}.grant"),"keyword":"HEXPROOF"}}}),
            ]
        }
        Rule::yard_type_discount => {
            envelope["functionsIn"] = json!(["STACK"]);
            let kinds = json!({"DISTINCT":{"attr":"CARD_TYPE",
                "selector":owned_in("GRAVEYARD", &me())}});
            let each = integer()?;
            let total = if each == json!({"LITERAL":1}) {
                kinds
            } else {
                math("MUL", &each, &kinds)
            };
            vec![
                json!({"type":"RULE","kind":"COST_REDUCTION","genericAmount":total,
                "objects":{"ref":"SELF"}}),
            ]
        }
        _ => return None,
    };
    envelope["kind"] = json!("STATIC");
    envelope["effects"] = Value::Array(effects);
    Some(())
}

/// Whether `rule` is one of the replacement effects of clauses.pest.
pub(super) fn is_replacement(rule: Rule) -> bool {
    super::extras::is_replacement(rule)
        || matches!(
            rule,
            Rule::whole_draw
                | Rule::whole_roll
                | Rule::land_type_entry
                | Rule::early_entry
                | Rule::named_copy
                | Rule::cast_loyalty
                | Rule::color_exile
        )
}

/// A whole replacement effect of clauses.pest.
pub(super) fn replacement(
    pair: &Pair<'_, Rule>,
    envelope: &mut Value,
    vocab: &RulesVocabulary,
) -> Option<()> {
    let mut matcher = json!({"event":"ENTERS","affected":{"ref":"SELF"}});
    let ops = match pair.as_rule() {
        rule if super::extras::is_replacement(rule) => super::extras::entry_change(pair)?,
        // CR 121.2, 614.11. One replacement of the whole instruction, not of each draw.
        Rule::whole_draw => {
            matcher = json!({"event":"DRAWN","affected":me()});
            envelope["condition"] = trigger::compare(
                json!({"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"HAND_SIZE"}}),
                texts(pair, Rule::guard_amount).first()?,
            )?;
            let extra = quantity(texts(pair, Rule::number).first()?).filter(|n| *n > 0)?;
            vec![json!({"op":"MODIFY_EVENT","set":{"drawExtra":extra}})]
        }
        // CR 614.1a. As many rolls are ignored as were added.
        Rule::whole_roll => {
            matcher = json!({"event":"ROLLED_DIE","affected":me()});
            let numbers = texts(pair, Rule::number);
            let extra = quantity(numbers.first()?).filter(|n| *n > 0)?;
            if numbers.get(1).map_or(Some(1), |n| quantity(n)) != Some(extra) {
                return None;
            }
            vec![json!({"op":"MODIFY_EVENT","set":{"extraDice":extra}})]
        }
        // CR 305.6, 614.12.
        Rule::land_type_entry => {
            let mut ops = vec![json!({"op":"CHOOSE","store":"chosenLandType",
                "choice":{"chooser":me(),"kind":"CREATURE_TYPE",
                    "candidates":{"ENUM":["Plains","Island","Swamp","Mountain","Forest"]}}})];
            if let Some(price) = texts(pair, Rule::number).first() {
                let price = quantity(price).filter(|n| *n > 0)?;
                ops.push(json!({"op":"MODIFY_EVENT","set":{"tapUnlessPayLife":price}}));
            }
            ops
        }
        // CR 500.1. The turns are the controller's own.
        Rule::early_entry => {
            let own = trigger::compare(json!({"MEMORY":"turn.controllerActive"}), "1")?;
            let early = json!({"pred":"COMPARE","cmp":"LE",
                "lhs":{"MEMORY":"controller.turnsTaken"},"rhs":{"LITERAL":3}});
            envelope["condition"] = json!({"op":"NOT","condition":
                {"op":"AND","conditions":[own,early]}});
            vec![json!({"op":"MODIFY_EVENT","set":{"tapped":true}})]
        }
        // CR 603.12, 707.9b. `bind_face` writes the printed name into the exception.
        Rule::named_copy => {
            let mut selector = selection::typed_card(texts(pair, Rule::spell_kind).first()?)?;
            selector["zones"] = json!(["GRAVEYARD"]);
            let (p, t) = texts(pair, Rule::token_copy_stats)
                .first()?
                .split_once('/')?;
            let subtypes = texts(pair, Rule::copy_types)
                .first()?
                .split(' ')
                .map(selection::subtype)
                .collect::<Option<Vec<_>>>()?;
            if subtypes
                .iter()
                .any(|name| !vocab.is_subtype_of("Creature", name))
            {
                return None;
            }
            envelope["tierHint"] = json!("COPY_ETB");
            envelope["optional"] = json!(true);
            matcher["filters"] = json!({"exileCopied":true});
            vec![
                json!({"op":"COPY_ENTRY","selector":selector,"except":{"names":["~"],
                    "power":quantity(p)?,"toughness":quantity(t)?,"addSubtypes":subtypes}}),
            ]
        }
        Rule::cast_loyalty => {
            let kind = texts(pair, Rule::kind).first().copied()?;
            if !matches!(kind, "+1/+1" | "-1/-1") {
                vocab.counter_kind(kind)?;
            }
            let filter = either(
                texts(pair, Rule::stack_sort)
                    .into_iter()
                    .map(selection::typed_card)
                    .collect::<Option<Vec<_>>>()?,
            )?;
            vec![
                json!({"op":"MODIFY_EVENT","set":{"counterKind":kind,"counterCount":1,
                "counterMultiplier":"SPELLS_CAST_THIS_TURN","counterFilter":filter}}),
            ]
        }
        // The colors are those of the object before it moves.
        Rule::color_exile => {
            let colors = texts(pair, Rule::color).into_iter().map(color).collect();
            matcher = json!({"event":"ZONE_CHANGE","affected":either(colors)?,
                "filters":{"to":"GRAVEYARD"}});
            vec![json!({"op":"MODIFY_EVENT","set":{"to":"EXILE"}})]
        }
        _ => return None,
    };
    envelope["kind"] = json!("REPLACEMENT");
    envelope["match"] = matcher;
    envelope["replaceWith"] = Value::Array(ops);
    Some(())
}

/// Replaces each member of the tree that `edit` recognizes.
fn rewrite(node: &mut Value, edit: &mut impl FnMut(&mut serde_json::Map<String, Value>)) {
    match node {
        Value::Object(fields) => {
            edit(fields);
            for child in fields.values_mut() {
                rewrite(child, edit);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|item| rewrite(item, edit)),
        _ => {}
    }
}

pub(super) fn mentions(ast: &[AbilityAST], word: &str) -> bool {
    ast.iter().any(|ability| {
        serde_json::to_string(ability).is_ok_and(|text| text.contains(&format!("\"{word}\"")))
    })
}

/// Links the clauses of one face that refer to each other (CR 607.2): the payment of its one
/// optional additional cost, its chosen land type and its own name in a copy exception. A
/// reference without exactly one provider is retained as residue.
pub(super) fn bind_face(
    name: &str,
    face: &crate::tokenize::TokenizedFace,
    lines: &mut [super::ParsedAbility],
) {
    let paid = format!("costPaid.{PRINTED}");
    let sources = &face.abilities;
    let mut dropped = super::compound::bind_shared_exile(face, lines);
    if lines.iter().any(|line| mentions(&line.ast, &paid)) {
        let link = printed_link(lines);
        for (at, line) in lines.iter_mut().enumerate() {
            if !mentions(&line.ast, &paid) {
                continue;
            }
            let spell = line.ast.iter().all(|a| matches!(a, AbilityAST::Spell(_)));
            let Some(link) = link.as_ref().filter(|_| spell) else {
                dropped.push(at);
                continue;
            };
            let key = format!("costPaid.{link}");
            if edit_line(line, |fields| {
                if fields.get("MEMORY").is_some_and(|v| *v == paid.as_str()) {
                    fields.insert("MEMORY".into(), json!(key));
                }
            })
            .is_none()
            {
                dropped.push(at);
            }
        }
    }
    // The setting ability and the entry choice need each other.
    let choices: Vec<_> = (0..lines.len())
        .filter(|&at| super::chosen::names_land_choice(&lines[at].ast))
        .collect();
    let provides = |line: &super::ParsedAbility| {
        line.ast
            .iter()
            .any(|a| matches!(a, AbilityAST::Replacement(_)))
    };
    if !choices.is_empty()
        && (choices.len() != 2 || choices.iter().filter(|&&at| provides(&lines[at])).count() != 1)
    {
        dropped.extend(choices);
    }
    for (at, line) in lines.iter_mut().enumerate() {
        if mentions(&line.ast, "exileCopied")
            && edit_line(line, |fields| {
                if fields.get("names").is_some_and(|v| *v == json!(["~"])) {
                    fields.insert("names".into(), json!([name]));
                }
            })
            .is_none()
        {
            dropped.push(at);
        }
    }
    for at in dropped {
        let (Some(line), Some(source)) = (lines.get_mut(at), sources.get(at)) else {
            continue;
        };
        line.ast.clear();
        line.required_native.clear();
        line.mode_costs.clear();
        line.confidence = 0;
        line.residue = source.original.clone();
    }
}

pub(super) fn edit_line(
    line: &mut super::ParsedAbility,
    mut edit: impl FnMut(&mut serde_json::Map<String, Value>),
) -> Option<()> {
    let changed = line
        .ast
        .iter()
        .map(|ability| {
            let mut node = serde_json::to_value(ability).ok()?;
            rewrite(&mut node, &mut edit);
            serde_json::from_value(node).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    line.ast = changed;
    Some(())
}

/// Declares `link` on the abilities of a line that refer to it (CR 607.2).
pub(super) fn add_ability_link(line: &mut super::ParsedAbility, link: &str) -> Option<()> {
    let changed = line
        .ast
        .iter()
        .map(|ability| {
            let mut node = serde_json::to_value(ability).ok()?;
            if node.get("linkIds").is_some() {
                return None;
            }
            node["linkIds"] = json!([link]);
            serde_json::from_value(node).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    line.ast = changed;
    Some(())
}

/// The link of the one optional additional cost of these lines. A cost that already carries a
/// link of its own keeps it.
fn printed_link(lines: &mut [super::ParsedAbility]) -> Option<String> {
    let costs = |line: &super::ParsedAbility| {
        line.ast
            .iter()
            .filter_map(|a| serde_json::to_value(a).ok())
            .flat_map(|node| node["effects"].as_array().cloned().unwrap_or_default())
            .filter(|rule| rule["kind"] == "ADDITIONAL_COST_REQUIRE")
            .collect::<Vec<_>>()
    };
    let found: Vec<_> = (0..lines.len())
        .flat_map(|at| costs(&lines[at]).into_iter().map(move |rule| (at, rule)))
        .collect();
    let [(at, rule)] = found.as_slice() else {
        return None;
    };
    if rule["optional"] != true || rule.get("fallbackCost").is_some() {
        return None;
    }
    if let Some(link) = rule.get("costInstance") {
        return Some(link.as_str()?.to_owned());
    }
    edit_line(&mut lines[*at], |fields| {
        if fields
            .get("kind")
            .is_some_and(|kind| kind == "ADDITIONAL_COST_REQUIRE")
        {
            fields.insert("costInstance".into(), json!(PRINTED));
        }
    })?;
    Some(PRINTED.to_owned())
}
