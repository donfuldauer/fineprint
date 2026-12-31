// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Whole clauses of triggered and activated abilities (compound.pest). Most of them compile a
//! simpler text with the general rules and then change the one part that the printed text says
//! differently. An action returns `None`, which leaves the line as residue, for any part that it
//! cannot express.

use super::{
    clauses::{
        add_ability_link, card_type, child, color, edit_line, either, math, me, mentions, narrowed,
        number, owned_in, remember, target, texts,
    },
    selection,
    semantic::{Rule, Targets},
};
use fineprint_dsl::vocab::RulesVocabulary;
use pest::iterators::Pair;
use serde_json::{Value, json};

/// The link that readers of "exiled with" carry until [`bind_shared_exile`] knows their face.
pub(super) const SHARED: &str = "action.linked.exiled.shared";

/// Every zone in which a public card can be found again (CR 400.7j).
const PUBLIC: [&str; 4] = ["GRAVEYARD", "EXILE", "BATTLEFIELD", "STACK"];

fn one() -> Value {
    json!({"LITERAL":1})
}

fn bound(var: &str) -> Value {
    json!({"pred":"SAME_AS","ref":"BOUND","var":var})
}

pub(super) fn all(conditions: &[Value], zones: &[&str]) -> Value {
    json!({"zones":zones,"op":"AND","conditions":conditions})
}

pub(super) fn at_least(lhs: &Value, n: &Value) -> Value {
    json!({"pred":"COMPARE","cmp":"GE","lhs":lhs,"rhs":n})
}

fn when(cond: &Value, then: &[Value]) -> Value {
    json!({"op":"IF","cond":cond,"then":then})
}

fn follow(bind: &str, body: &[Value]) -> Value {
    json!({"op":"FOLLOW_MOVE","bind":bind,"body":body})
}

fn life_gained() -> Value {
    json!({"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":me()}}})
}

/// Remembers what is in `zone` before an instruction that puts more there.
fn census(key: &str, zone: &str) -> Value {
    json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":{"zones":[zone],"pred":"IS_CARD_OR_TOKEN"}})
}

/// The objects of `zone` that match `more` and that the census `key` did not find (CR 400.7: an
/// object that changed zones is a new one). Only the instructions between both ran since.
fn arrivals(key: &str, zone: &str, more: &[Value]) -> Value {
    let mut conditions =
        vec![json!({"op":"NOT","condition":{"pred":"SAME_AS","ref":"REMEMBERED","key":key}})];
    conditions.extend_from_slice(more);
    all(&conditions, &[zone])
}

/// The cards exiled with the source, wherever `bind_shared_exile` finds their producers.
pub(super) fn linked() -> Value {
    json!({"pred":"SAME_AS","ref":"LINKED","linkId":SHARED})
}

fn mana_value(object: &Value) -> Value {
    let mut object = object.clone();
    object["attr"] = json!("MANA_VALUE");
    json!({"ATTR":object})
}

/// A card with exactly this generic mana cost. A mana value alone would also accept
/// a colored or a variable cost.
fn printed_price(price: &str) -> Option<Value> {
    let value: u32 = price
        .strip_prefix('{')?
        .strip_suffix('}')?
        .parse()
        .ok()
        .filter(|n| *n <= 99)?;
    Some(json!({"op":"AND","conditions":[
        {"pred":"MANA_VALUE","cmp":"EQ","value":{"LITERAL":value}},
        {"pred":"HAS_MANA_SYMBOL","symbol":format!("{{{value}}}")},
        {"op":"NOT","condition":{"pred":"HAS_MANA_SYMBOL","symbol":"{X}"}}]}))
}

/// Whether `rule` is one of the whole-clause instructions of compound.pest.
pub(super) fn is_effect(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::lasting_quote
            | Rule::priced_search
            | Rule::linked_entry
            | Rule::linked_forms
            | Rule::linked_yard
            | Rule::linked_hand
            | Rule::hand_imprint
            | Rule::discard_burst
            | Rule::yard_pick
            | Rule::basic_type_search
            | Rule::source_copy
            | Rule::discard_unless
            | Rule::milestone_trigger
            | Rule::created_trigger
            | Rule::counter_strike
            | Rule::fetched_land
            | Rule::other_counter
            | Rule::exact_sweep
            | Rule::yard_cast_grant
            | Rule::yard_choice
            | Rule::gaze_exile
            | Rule::surveil_recall
            | Rule::gain_energy
            | Rule::paired_counters
            | Rule::stored_choice
            | Rule::offered_form
            | Rule::discard_tally
            | Rule::mirrored_form
            | Rule::color_gate
            | Rule::search_cast
            | Rule::spell_choice
            | Rule::typed_entry
            | Rule::owned_return
            | Rule::timed_discount
            | Rule::sorted_impulse
            | Rule::opponent_toll
            | Rule::type_spread
            | Rule::tribe_grant
            | Rule::history_return
            | Rule::colored_recall
            | Rule::half_library
            | Rule::joint_return
            | Rule::burn_them
            | Rule::bottom_exile
            | Rule::entry_form
            | Rule::counter_tokens
            | Rule::land_trade
            | Rule::bounce_bonus
            | Rule::random_impulse
            | Rule::postponed_theft
            | Rule::attack_wave
            | Rule::colored_yards
            | Rule::bounded_purge
            | Rule::repeated_entry
            | Rule::sized_lock
    )
}

/// Whether `rule` is one of the condition atoms of compound.pest.
pub(super) fn is_condition(rule: Rule) -> bool {
    matches!(
        rule,
        Rule::linked_test
            | Rule::another_spell_test
            | Rule::both_life_test
            | Rule::subtype_pair_test
            | Rule::low_life_test
    )
}

/// A condition atom of compound.pest.
pub(super) fn condition(test: &Pair<'_, Rule>) -> Option<Value> {
    Some(match test.as_rule() {
        Rule::linked_test => at_least(&json!({"COUNT":all(&[linked()], &["EXILE"])}), &one()),
        // The spell or permanent that asks may itself have been cast this turn.
        Rule::another_spell_test => at_least(
            &json!({"HISTORY":{"SPELLS_CAST_THIS_TURN":{"player":me(),
                "where":{"op":"NOT","condition":{"pred":"SAME_AS","ref":"SELF"}}}}}),
            &one(),
        ),
        Rule::both_life_test => {
            let lost = json!({"HISTORY":{"LIFE_LOST_THIS_TURN":{"player":me()}}});
            json!({"op":"AND","conditions":[at_least(&life_gained(), &one()),at_least(&lost, &one())]})
        }
        // One land can satisfy both halves.
        Rule::subtype_pair_test => {
            let names = texts(test, Rule::word)
                .into_iter()
                .map(|word| {
                    selection::subtype(word)
                        .or_else(|| selection::subtype(&word.replace('\'', "’")))
                })
                .collect::<Option<Vec<_>>>()?;
            let control = names
                .chunks(2)
                .map(|pair| {
                    let conditions: Vec<_> = pair
                        .iter()
                        .map(|name| json!({"pred":"HAS_SUBTYPE","value":{"name":name}}))
                        .collect();
                    json!({"pred":"CONTROLS","selector":all(&conditions, &["BATTLEFIELD"])})
                })
                .collect::<Vec<_>>();
            json!({"op":"AND","conditions":control})
        }
        Rule::low_life_test => json!({"pred":"COMPARE","cmp":"LE",
            "lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},
            "rhs":number(texts(test, Rule::number).first()?)?}),
        _ => return None,
    })
}

/// "The amount of mana spent to cast it was less than its mana value" (CR 601.2h, 202.3).
pub(super) fn thrifty() -> Value {
    json!({"pred":"COMPARE","cmp":"LT",
        "lhs":{"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF"}}},
        "rhs":mana_value(&json!({"ref":"SELF"}))})
}

impl Targets {
    /// The body of a trigger that chooses its own targets (CR 603.12a), written after a guard.
    fn nested(
        &mut self,
        vocab: &RulesVocabulary,
        text: &str,
        event: bool,
    ) -> Option<(Vec<Value>, Vec<Value>)> {
        let mut inner = Targets {
            event: event && self.event,
            event_self: event && self.event_self,
            ..Targets::default()
        };
        let steps = inner.piece(vocab, text.strip_suffix('.').unwrap_or(text))?;
        Some((steps, inner.slots))
    }

    /// The last slot of a clause that has exactly the slots it had before plus one.
    fn narrow_last(&mut self, before: usize, more: Vec<Value>) -> Option<()> {
        if self.slots.len() != before + 1 {
            return None;
        }
        let slot = self.slots.last_mut()?;
        slot["selector"] = narrowed(slot["selector"].take(), more)?;
        Some(())
    }

    /// The instructions of one whole-clause rule.
    pub(super) fn compound(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let text = pair.as_str();
        let before = self.slots.len();
        let first = |rule| texts(pair, rule).first().copied();
        Some(match pair.as_rule() {
            Rule::lasting_quote => {
                let mut step = self.single(vocab, &format!("{text} until end of turn"))?;
                step["duration"] = json!({"kind":"PERMANENT"});
                vec![step]
            }
            Rule::priced_search => {
                let (head, tail) = text.split_once(" with mana cost ")?;
                let (_, tail) = tail.split_once(", ")?;
                let mut steps = self.piece(vocab, &format!("{head}, {tail}"))?;
                let prices = texts(pair, Rule::literal_price)
                    .into_iter()
                    .map(printed_price)
                    .collect::<Option<Vec<_>>>()?;
                let search = steps.iter_mut().find(|s| s["op"] == "SEARCH_LIBRARY")?;
                search["selector"] = narrowed(search["selector"].take(), vec![either(prices)?])?;
                steps
            }
            Rule::linked_entry => {
                let mut steps = self.piece(
                    vocab,
                    &text.replacen(" card exiled with ~", " card from your graveyard", 1),
                )?;
                let kind = selection::typed_card(first(Rule::spell_kind)?)?;
                let choice = steps
                    .first_mut()
                    .filter(|step| step["op"] == "CHOOSE_FROM")?
                    .pointer_mut("/choice/candidates/SELECTOR")?;
                *choice = all(&[linked(), kind], &["EXILE"]);
                steps
            }
            Rule::linked_forms => self.linked_forms(vocab, pair)?,
            Rule::linked_yard => {
                let mut tokens = self.single(vocab, first(Rule::token)?)?;
                if tokens["op"] != "CREATE_TOKEN" || tokens["count"] != one() {
                    return None;
                }
                let key = "action.cohort.yard";
                tokens["count"] = json!({"COUNT":arrivals(key, "GRAVEYARD", &[])});
                vec![
                    census(key, "GRAVEYARD"),
                    json!({"op":"MOVE","objects":all(&[linked()], &["EXILE"]),"toZone":"GRAVEYARD"}),
                    tokens,
                ]
            }
            Rule::linked_hand => {
                vec![json!({"op":"MOVE","objects":all(&[linked()], &["EXILE"]),"toZone":"HAND"})]
            }
            Rule::hand_imprint => {
                let mut step = self.single(vocab, "you may exile a creature card from your hand")?;
                let limit = number(first(Rule::number)?)?;
                step["body"][0]["objects"] = all(
                    &[
                        json!({"pred":"OWNED_BY","player":me()}),
                        color(first(Rule::color)?),
                        json!({"pred":"MANA_VALUE","cmp":"GE","value":limit}),
                    ],
                    &["HAND"],
                );
                vec![step]
            }
            Rule::discard_burst => self.discard_burst(vocab, pair)?,
            Rule::milestone_trigger => {
                let kinds = texts(pair, Rule::kind);
                if kinds.len() != 2 || kinds[0] != kinds[1] {
                    return None;
                }
                let (put, _) = text.split_once(". when you do, ")?;
                let put = self.single(vocab, put)?;
                let have = json!({"ATTR":{"ref":"SELF","attr":{"COUNTERS":kinds[0]}}});
                let enough = at_least(&have, &number(first(Rule::number)?)?);
                let key = "clause.counters";
                let placed = json!({"pred":"COMPARE","cmp":"GT","lhs":have,"rhs":{"MEMORY":key}});
                let rest = self.nested(vocab, first(Rule::rest_of_line)?, false)?;
                vec![
                    remember(key, &have),
                    put,
                    when(&placed, &[reflexive(Some(&enough), rest)]),
                ]
            }
            Rule::created_trigger => {
                let mut create = self.single(vocab, child(pair, Rule::token)?.as_str())?;
                if create["op"] != "CREATE_TOKEN" || !create["modifiers"]["rememberAs"].is_null() {
                    return None;
                }
                let key = format!("action.created.{}", pair.as_span().start());
                create["modifiers"]["rememberAs"] = json!(key);
                let cond = self.checked(child(pair, Rule::condition)?)?;
                let rest = self.nested(vocab, first(Rule::rest_of_line)?, false)?;
                let made = json!({"COUNT":{"ref":"REMEMBERED","key":key}});
                vec![
                    create,
                    when(&at_least(&made, &one()), &[reflexive(Some(&cond), rest)]),
                ]
            }
            Rule::counter_strike => {
                if !self.event || text.contains(" from it. ") && !self.event_self {
                    return None;
                }
                let (effect, slots) = self.nested(vocab, first(Rule::rest_of_line)?, true)?;
                let mut trigger = json!({"op":"REFLEXIVE_TRIGGER","effect":effect,"ifActionTaken":[
                    {"op":"MAY","player":me(),"body":[{"op":"REMOVE_SELECTED_COUNTERS",
                        "objects":{"ref":"SELF"},"count":one()}]}]});
                if !slots.is_empty() {
                    trigger["targets"] = json!(slots);
                }
                vec![trigger]
            }
            Rule::yard_pick => {
                let mut step =
                    self.single(vocab, "you may return a creature card from your graveyard to your hand")?;
                let kinds = texts(pair, Rule::spell_kind)
                    .into_iter()
                    .map(selection::typed_card)
                    .collect::<Option<Vec<_>>>()?;
                step["body"][0]["objects"]["conditions"][1] = either(kinds)?;
                vec![step]
            }
            Rule::basic_type_search => {
                // The player is the opponent who controlled the target of the sentence before.
                let slot = self.slots.last()?;
                if slot["max"] != 1 || !slot["selector"].to_string().contains("\"EACH_OPPONENT\"") {
                    return None;
                }
                let tail = text.strip_prefix("that player ")?;
                self.piece(vocab, &format!("its controller {tail}"))?
            }
            // CR 707.10. The copy of a permanent spell becomes a token as it resolves.
            Rule::source_copy => {
                if !self.event_self && !self.source_cast {
                    return None;
                }
                // A condition of the trigger hides what "it" means. The name does not need it.
                let old = (self.event_self, self.immediate_subject);
                (self.event_self, self.immediate_subject) = (true, true);
                let steps = self.piece(vocab, &text.replacen("copy ~", "copy it", 1));
                (self.event_self, self.immediate_subject) = old;
                steps?
            }
            Rule::discard_unless => {
                let (head, _) = text.split_once(" unless ")?;
                let mut step =
                    self.single(vocab, &format!("{head} unless you discard a creature card"))?;
                let kinds = texts(pair, Rule::spell_kind);
                let second = json!({"op":"AND","conditions":[selection::typed_card(kinds.get(1)?)?,
                    selection::value_constraint(first(Rule::static_keyword)?)?]});
                let mut selector = either(vec![selection::typed_card(kinds.first()?)?, second])?;
                selector["zones"] = json!(["HAND"]);
                *step.pointer_mut("/cost/0/selector")? = selector;
                vec![step]
            }
            Rule::fetched_land => self.fetched_land(vocab, pair)?,
            Rule::other_counter => {
                let nouns = texts(pair, Rule::permanent);
                if !self.event || self.event_self || nouns.len() != 2 || nouns[0] != nouns[1] {
                    return None;
                }
                let (put, _) = text.split_once(" other than that ")?;
                let step = self.single(vocab, put)?;
                self.narrow_last(
                    before,
                    vec![json!({"op":"NOT","condition":bound("$triggerSubject")})],
                )?;
                vec![step]
            }
            Rule::exact_sweep => {
                let mut steps = self.piece(vocab, "~ explores")?;
                let sweep = self.single(vocab, "destroy all other creatures")?;
                let exact = json!({"pred":"COMPARE","cmp":"EQ",
                    "lhs":{"ATTR":{"ref":"SELF","attr":"POWER"}},
                    "rhs":number(first(Rule::number)?)?});
                steps.push(when(&exact, &[sweep]));
                steps
            }
            // CR 611.2c. The cards that get the ability are the ones there now.
            Rule::yard_cast_grant => {
                let kind = selection::typed_card(first(Rule::spell_kind)?)?;
                vec![json!({"op":"PLAY_PERMISSION_GRANT","who":me(),"alsoAs":"CAST_ONLY",
                    "duration":{"kind":"UNTIL_END_OF_TURN"},
                    "objects":all(&[json!({"pred":"OWNED_BY","player":me()}),kind], &["GRAVEYARD"])})]
            }
            Rule::yard_choice => {
                let kind = first(Rule::spell_kind)?;
                self.piece(
                    vocab,
                    &format!("you may cast target {kind} card from your graveyard this turn"),
                )?
            }
            Rule::gaze_exile => self.gaze_exile(vocab, pair)?,
            Rule::surveil_recall => {
                let mut steps = self.piece(vocab, &format!("surveil {}", first(Rule::integer)?))?;
                let key = "action.cohort.yard";
                steps.insert(0, census(key, "GRAVEYARD"));
                let fits = json!({"pred":"MANA_VALUE","cmp":"LE","value":life_gained()});
                let mine = json!({"pred":"OWNED_BY","player":me()});
                steps.push(json!({"op":"MOVE","toZone":"HAND",
                    "objects":arrivals(key, "GRAVEYARD", &[mine, fits])}));
                steps
            }
            Rule::gain_energy => {
                let (gain, energy) = text.split_once(" and get ")?;
                let mut steps = self.piece(vocab, gain)?;
                steps.extend(self.piece(vocab, &format!("you get {energy}"))?);
                steps
            }
            // CR 122.1. Both kinds are put on the one recipient.
            Rule::stored_choice => {
                if self.event && !self.event_self {
                    return None;
                }
                let mut params = super::replacement::choice(text)?;
                params.as_object_mut()?.remove("op");
                vec![
                    json!({"op":"NATIVE_EFFECT","id":"native.choice.store","version":1,"params":params}),
                ]
            }
            // CR 603.12a. Both sentences after the payment are one reflexive ability.
            Rule::offered_form => {
                let (offer, form) = text.split_once(". it becomes ")?;
                let mut step = self.single(vocab, offer)?;
                let slots = step["targets"].as_array()?;
                if step["op"] != "REFLEXIVE_TRIGGER" || slots.len() != 1 || slots[0]["max"] != 1 {
                    return None;
                }
                let (change, chosen) =
                    self.nested(vocab, &format!("target creature becomes {form}"), false)?;
                if chosen.len() != 1 {
                    return None;
                }
                step["effect"].as_array_mut()?.extend(change);
                vec![step]
            }
            Rule::paired_counters => {
                let to = child(pair, Rule::paired_recipient)?;
                let kinds = texts(pair, Rule::kind);
                let counts = texts(pair, Rule::quantity);
                if kinds.len() != 2 || counts.len() != 2 || kinds[0] == kinds[1] {
                    return None;
                }
                let mut put = self.single(
                    vocab,
                    &format!("put {} {} counters on {}", counts[0], kinds[0], to.as_str()),
                ).or_else(|| self.single(
                    vocab,
                    &format!("put {} {} counter on {}", counts[0], kinds[0], to.as_str()),
                ))?;
                if put["op"] != "PUT_COUNTERS" || self.slots.len() > before + 1 {
                    return None;
                }
                let other = put.clone();
                put["kind"] = json!(kinds[1]);
                put["count"] = number(counts[1])?;
                vec![other, put]
            }
            Rule::discard_tally => {
                let (discard, _) = text.split_once(". for each ")?;
                let mut body = self.piece(vocab, discard)?;
                if body.first()?["op"] != "DISCARD" {
                    return None;
                }
                let mut tokens = self.single(vocab, child(pair, Rule::token)?.as_str())?;
                if tokens["op"] != "CREATE_TOKEN" || tokens["count"] != one() {
                    return None;
                }
                let kind = selection::typed_card(first(Rule::spell_kind)?)?;
                tokens["count"] = json!({"COUNT":all(&[bound("$dropped"), kind], &PUBLIC)});
                body.push(tokens);
                vec![follow("$dropped", &body)]
            }
            Rule::mirrored_form => {
                let duration = first(Rule::duration)?;
                let subject = first(Rule::mirrored_subject)?;
                let mut step = self.single(
                    vocab,
                    &format!("{duration}, {subject} becomes a 4/4 artifact creature"),
                )?;
                if self.slots.len() != before + 1 {
                    return None;
                }
                let value = mana_value(&target(before));
                let stats = step["effects"]
                    .as_array_mut()?
                    .iter_mut()
                    .find(|e| e["modification"]["op"] == "SET_BASE_PT")?;
                stats["modification"]["power"] = value.clone();
                stats["modification"]["toughness"] = value;
                vec![step]
            }
            Rule::color_gate => {
                let (exile, _) = text.split_once(" that's ")?;
                let step = self.single(vocab, exile)?;
                self.narrow_last(
                    before,
                    vec![json!({"op":"NOT","condition":{"pred":"IS_COLORLESS"}})],
                )?;
                vec![step]
            }
            Rule::search_cast => {
                let kind = first(Rule::spell_kind)?;
                let mut body = self.piece(
                    vocab,
                    &format!("search your library for any number of {kind} cards, exile them, then shuffle"),
                )?;
                if let Some(shade) = first(Rule::color) {
                    let selector = body[0]["selector"].take();
                    body[0]["selector"] = narrowed(selector, vec![color(shade)])?;
                }
                let key = "action.cohort.sought";
                body.insert(0, census(key, "EXILE"));
                body.push(json!({"op":"PLAY_PERMISSION_GRANT","who":me(),"alsoAs":"CAST_WITHOUT_PAYING",
                    "objects":arrivals(key, "EXILE", &[json!({"pred":"OWNED_BY","player":me()})]),
                    "duration":{"kind":"UNTIL_END_OF_TURN"}}));
                body
            }
            Rule::spell_choice => {
                let sorts = texts(pair, Rule::stack_sort);
                let [a, b] = sorts.as_slice() else {
                    return None;
                };
                let steps = self.piece(
                    vocab,
                    &text.replacen(&format!("{a} spell or {b} spell"), "creature spell", 1),
                )?;
                let kinds = [a, b]
                    .into_iter()
                    .map(|sort| {
                        let mut spell = selection::spell_filter(sort)?;
                        spell.as_object_mut()?.remove("zones");
                        Some(spell)
                    })
                    .collect::<Option<Vec<_>>>()?;
                let mut selector = either(kinds)?;
                selector["zones"] = json!(["STACK"]);
                if self.slots.len() != before + 1 {
                    return None;
                }
                self.slots.last_mut()?["selector"] = selector;
                steps
            }
            Rule::typed_entry => {
                let (entry, _) = text.split_once(". if you put ")?;
                let mut step = self.single(
                    vocab,
                    &format!("{entry}. if you do, you gain {} life", first(Rule::number)?),
                )?;
                let subtype = selection::subtype(first(Rule::word)?)?;
                let body = step.pointer_mut("/body/0/then")?.as_array_mut()?;
                let [enter, gain] = body.as_mut_slice() else {
                    return None;
                };
                let entered = json!({"COUNT":all(
                    &[bound("$entered"), json!({"pred":"HAS_SUBTYPE","value":{"name":subtype}})],
                    &["BATTLEFIELD"])});
                let steps = [enter.take(), when(&at_least(&entered, &one()), &[gain.take()])];
                *body = vec![follow("$entered", &steps)];
                vec![step]
            }
            Rule::owned_return => {
                let (exile, _) = text.split_once(". if it entered under your control, ")?;
                let mut steps = self.piece(vocab, exile)?;
                let put = self.single(vocab, &format!("put {} on ~", counter_text(pair)?))?;
                let schedule = steps
                    .last_mut()
                    .filter(|s| s["op"] == "CREATE_DELAYED_TRIGGER")?
                    .get_mut("effect")?
                    .as_array_mut()?;
                let [entry] = schedule.as_mut_slice() else {
                    return None;
                };
                let key = "action.entered.owned";
                let returning = entry["objects"].take();
                entry["objects"] = json!({"ref":"REMEMBERED","key":key});
                let mine = json!({"COUNT":all(&[
                    json!({"pred":"SAME_AS","ref":"REMEMBERED","key":key}),
                    json!({"pred":"CONTROLLED_BY","player":me()})], &["BATTLEFIELD"])});
                *schedule = vec![
                    json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":returning}),
                    entry.take(),
                    when(&at_least(&mine, &one()), &[put]),
                ];
                steps
            }
            Rule::timed_discount => {
                let kind = first(Rule::spell_kind)?;
                let price = first(Rule::literal_price)?;
                let mut step = self.single(
                    vocab,
                    &format!("{kind} spells you cast this turn cost {price} less to cast"),
                )?;
                if step["duration"]["kind"] != "UNTIL_END_OF_TURN" {
                    return None;
                }
                step["duration"]["kind"] = json!("UNTIL_YOUR_NEXT_TURN");
                vec![step]
            }
            Rule::sorted_impulse => {
                let kind = first(Rule::spell_kind)?;
                let mut steps = self.piece(
                    vocab,
                    &text.replacen(&format!("cast {kind} spells"), "cast spells", 1),
                )?;
                let grant = steps
                    .last_mut()
                    .filter(|s| s["op"] == "PLAY_PERMISSION_GRANT")?;
                grant["objects"] =
                    narrowed(
                    grant["objects"].take(),
                    vec![selection::typed_card(&kind.replace(" and ", " or "))?],
                )?;
                steps
            }
            Rule::opponent_toll => {
                let (sacrifice, _) = text.split_once(", discards ")?;
                let mut steps = self.piece(vocab, sacrifice)?;
                if self.slots.len() != before + 1 {
                    return None;
                }
                let player = target(before);
                let (cards, life) = (number(first(Rule::quantity)?)?, number(first(Rule::number)?)?);
                steps.push(json!({"op":"DISCARD","player":player,"count":cards}));
                steps.push(json!({"op":"LOSE_LIFE","player":player,"amount":life}));
                steps
            }
            Rule::type_spread => self.type_spread(vocab, pair)?,
            Rule::tribe_grant => {
                let words = texts(pair, Rule::word);
                let [a, b] = words.as_slice() else {
                    return None;
                };
                let mut step = self.single(vocab, &text.replacen(&format!("{a} and {b}"), a, 1))?;
                let kinds = [a, b]
                    .into_iter()
                    .map(|name| {
                        Some(match *name {
                            "artifacts" => card_type("Artifact"),
                            "creatures" => card_type("Creature"),
                            "enchantments" => card_type("Enchantment"),
                            "lands" => card_type("Land"),
                            "luminaries" => card_type("Luminary"),
                            _ => json!({"pred":"HAS_SUBTYPE",
                                "value":{"name":selection::subtype(name)?}}),
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                *step.pointer_mut("/effects/0/affected/conditions/0")? = either(kinds)?;
                vec![step]
            }
            Rule::history_return => {
                let (back, _) = text.split_once(", where x is ")?;
                let steps = self.piece(vocab, &back.replacen("value x", "value 0", 1))?;
                let selector = self.slots.last_mut()?.get_mut("selector")?;
                if !set_limit(selector, &life_gained()) {
                    return None;
                }
                steps
            }
            // CR 608.2h. The color is that of the card before it leaves the graveyard.
            Rule::colored_recall => {
                let (back, _) = text.split_once(". if it's ")?;
                let back = self.piece(vocab, back)?;
                if self.slots.len() != before + 1 {
                    return None;
                }
                let mut card = target(before);
                card["pred"] = json!("SAME_AS");
                let key = "clause.color";
                let tested = json!({"COUNT":all(&[card, color(first(Rule::color)?)], &["GRAVEYARD"])});
                let mana = self.piece(vocab, "add one mana of any color")?;
                let mut steps = vec![remember(key, &tested)];
                steps.extend(back);
                steps.push(when(&at_least(&json!({"MEMORY":key}), &one()), &mana));
                steps
            }
            Rule::half_library => {
                let op = if text.ends_with(" up") { "DIV_CEIL" } else { "DIV_FLOOR" };
                let half = math(op, &json!({"COUNT":owned_in("LIBRARY", &me())}), &json!({"LITERAL":2}));
                vec![json!({"op":"DRAW","player":me(),"count":half})]
            }
            Rule::joint_return => {
                let mut step = self.single(vocab, &text.replacen("return ~ and ", "return ", 1))?;
                if self.slots.len() != before + 1 || step["op"] != "MOVE" {
                    return None;
                }
                let mut card = target(before);
                card["pred"] = json!("SAME_AS");
                step["objects"] = json!({"zones":["GRAVEYARD"],"op":"OR","conditions":[
                    {"pred":"SAME_AS","ref":"SELF"},card]});
                vec![step]
            }
            Rule::burn_them => {
                if !self.event || self.event_self {
                    return None;
                }
                let n = first(Rule::number)?;
                self.piece(vocab, &format!("~ deals {n} damage to that player"))?
            }
            Rule::bottom_exile => {
                let var = "$owner";
                let library = owned_in("LIBRARY", &json!({"ref":"BOUND","var":var}));
                let rest = math(
                    "MAX",
                    &math("SUB", &json!({"COUNT":library}), &number(first(Rule::number)?)?),
                    &json!({"LITERAL":0}),
                );
                let mut top = library;
                top["count"] = rest;
                top["ordering"] = json!({"by":"ZONE_POSITION","direction":"ASC"});
                vec![json!({"op":"FOR_EACH","iterator":{"players":"ALL_PLAYERS"},"bind":var,"body":[
                    {"op":"MOVE","objects":top,"toZone":"EXILE","faceDown":true}]})]
            }
            // CR 205.1a. The new card type replaces the old ones and their subtypes.
            Rule::entry_form => {
                let mut steps = self.piece(
                    vocab,
                    "return it to the battlefield under its owner's control",
                )?;
                let [entry] = steps.as_mut_slice() else {
                    return None;
                };
                let key = "action.entered.form";
                let returning = entry["objects"].take();
                entry["objects"] = json!({"ref":"REMEMBERED","key":key});
                let kind = if text.ends_with(" enchantment") { "Enchantment" } else { "Artifact" };
                vec![
                    json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":returning}),
                    entry.take(),
                    json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
                        {"type":"CHAR","layer":"4","affected":{"ref":"REMEMBERED","key":key},
                            "modification":{"op":"SET_TYPES","cardTypes":[kind]}}]}),
                ]
            }
            Rule::counter_tokens => {
                if !self.event || self.event_self {
                    return None;
                }
                let (create, _) = text.split_once(" for each ")?;
                let mut step = self.single(vocab, create)?;
                if step["op"] != "CREATE_PREDEFINED_TOKEN" || step["count"] != one() {
                    return None;
                }
                let kind = first(Rule::kind)?;
                if !matches!(kind, "+1/+1" | "-1/-1") {
                    vocab.counter_kind(kind)?;
                }
                step["count"] = json!({"ATTR":{"ref":"BOUND","var":"$triggerSubject",
                    "attr":{"COUNTERS":kind}}});
                vec![step]
            }
            Rule::land_trade => self.piece(
                vocab,
                "sacrifice any number of lands. search your library for up to that many land cards, \
                 put them onto the battlefield tapped, then shuffle",
            )?,
            Rule::bounce_bonus => {
                let (back, _) = text.split_once(". if a permanent was returned this way, ")?;
                let mut steps = self.piece(vocab, back)?;
                let put = self.single(vocab, &format!("put {} on ~", counter_text(pair)?))?;
                if self.slots.len() != before + 1 || steps.last()?["toZone"] != "HAND" {
                    return None;
                }
                let mut object = target(before);
                object["pred"] = json!("SAME_AS");
                let there = json!({"COUNT":all(&[object], &["BATTLEFIELD"])});
                let key = "clause.returned";
                steps.insert(0, remember(key, &there));
                let gone = json!({"pred":"COMPARE","cmp":"LT","lhs":there,"rhs":{"MEMORY":key}});
                steps.push(when(&gone, &[put]));
                steps
            }
            // CR 608.2d. Chance picks the card, so nothing is targeted.
            Rule::random_impulse => {
                vec![follow(
                    "$movedCards",
                    &[
                        json!({"op":"MOVE","objects":owned_in("GRAVEYARD", &me()),"toZone":"EXILE",
                            "choice":{"chooser":me(),"kind":"OBJECTS","min":one(),"max":one(),
                                "random":true}}),
                        json!({"op":"PLAY_PERMISSION_GRANT","who":me(),
                            "objects":{"ref":"BOUND","var":"$movedCards"},
                            "duration":{"kind":"UNTIL_END_OF_TURN"}}),
                    ],
                )]
            }
            Rule::postponed_theft => self.postponed_theft(vocab, pair)?,
            // CR 603.7b. The trigger lasts for the turn and can trigger more than once.
            Rule::attack_wave => {
                let mut schedule =
                    self.single(vocab, "until end of turn, whenever you attack, draw a card")?;
                let (_, wave) = text.split_once(", ")?;
                let (effect, slots) = self.nested(vocab, wave, false)?;
                if !slots.is_empty() || schedule["op"] != "CREATE_DELAYED_TRIGGER" {
                    return None;
                }
                schedule["effect"] = json!(effect);
                vec![schedule]
            }
            Rule::colored_yards => {
                let mut step = self.single(vocab, "exile all cards from all graveyards")?;
                let colors = texts(pair, Rule::color).into_iter().map(color).collect();
                step["objects"] = narrowed(step["objects"].take(), vec![either(colors)?])?;
                vec![step]
            }
            Rule::bounded_purge => self.bounded_purge(vocab, pair)?,
            Rule::repeated_entry => self.repeated_entry(vocab, text)?,
            Rule::sized_lock => {
                let (group, rest) = text.split_once(" with mana value ")?;
                let (_, until) = rest.split_once(" or less ")?;
                let mut step = self.single(vocab, &format!("{group} {until}"))?;
                let limit = number(first(Rule::number)?)?;
                step["objects"] = narrowed(
                    step["objects"].take(),
                    vec![json!({"pred":"MANA_VALUE","cmp":"LE","value":limit})],
                )?;
                vec![step]
            }
            _ => return None,
        })
    }

    fn linked_forms(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let kind = *texts(pair, Rule::kind).first()?;
        vocab.counter_kind(kind)?;
        let sort = selection::typed_card(texts(pair, Rule::spell_kind).first()?)?;
        let subtype = selection::subtype(texts(pair, Rule::word).first()?)?;
        if !vocab.is_subtype_of("Creature", subtype) || !selection::entails_type(&sort, "creature")
        {
            return None;
        }
        let (p, t) = texts(pair, Rule::token_copy_stats)
            .first()?
            .split_once('/')?;
        let (p, t): (u32, u32) = (p.parse().ok()?, t.parse().ok()?);
        let key = "action.entered.linked";
        let those = json!({"ref":"REMEMBERED","key":key});
        let mut counters = json!({});
        counters[kind] = one();
        Some(vec![
            json!({"op":"REMEMBER","key":key,"into":"MEMORY","objects":all(&[linked(), sort], &["EXILE"])}),
            json!({"op":"MOVE","objects":those,"toZone":"BATTLEFIELD","underControlOf":me(),
                "entryCounters":counters}),
            json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},"effects":[
                {"type":"CHAR","layer":"7b","affected":those,
                    "modification":{"op":"SET_BASE_PT","power":p,"toughness":t}},
                {"type":"CHAR","layer":"4","affected":those,
                    "modification":{"op":"ADD_TYPES","subtypes":[subtype]}}]}),
        ])
    }

    // CR 603.12. The number of targets is fixed by the cards that were really discarded.
    fn discard_burst(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let discard = self.single(vocab, pair.as_str().split_once(". when ")?.0)?;
        if discard["op"] != "DISCARD" {
            return None;
        }
        let kind = selection::typed_card(texts(pair, Rule::spell_kind).first()?)?;
        let noun = *texts(pair, Rule::permanent).first()?;
        let counter = *texts(pair, Rule::kind).first()?;
        let (effect, mut slots) = self.nested(
            vocab,
            &format!("tap x target {noun}s. put a {counter} counter on each of them"),
            false,
        )?;
        let [slot] = slots.as_mut_slice() else {
            return None;
        };
        slot["xBound"] = json!("UP_TO");
        let dropped = json!({"COUNT":all(&[bound("$dropped"), kind], &PUBLIC)});
        let trigger = reflexive(None, (effect, slots));
        let scaled = json!({"op":"REPEAT","times":one(),"withX":dropped,"body":[trigger]});
        Some(vec![follow(
            "$dropped",
            &[discard, when(&at_least(&dropped, &one()), &[scaled])],
        )])
    }

    fn fetched_land(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut body = self.piece(vocab, child(pair, Rule::fetched_search)?.as_str())?;
        let key = "action.cohort.sought";
        body.insert(0, census(key, "BATTLEFIELD"));
        let untap = json!({"op":"TAP_OR_UNTAP","action":"UNTAP",
            "objects":arrivals(key, "BATTLEFIELD", &[card_type("Land")])});
        if let Some(offer) = child(pair, Rule::fetched_behold) {
            let (reveal, _) = offer.as_str().split_once(". if you do, ")?;
            let mut step = self.single(vocab, &format!("{reveal}. if you do, draw a card"))?;
            if step["op"] != "UNLESS" {
                return None;
            }
            step["ifPaid"] = json!([untap]);
            body.push(step);
        } else {
            let cond = self.checked(child(pair, Rule::condition)?)?;
            body.push(when(&cond, &[untap]));
        }
        Some(body)
    }

    // CR 701.20e. Only the controller sees the hand. The chosen card is exiled by its owner.
    fn gaze_exile(&mut self, vocab: &RulesVocabulary, pair: &Pair<'_, Rule>) -> Option<Vec<Value>> {
        let kind = *texts(pair, Rule::spell_kind).first()?;
        let mut steps = self.piece(
            vocab,
            &format!(
                "target opponent reveals their hand. you may choose a {kind} card from it. if you \
                 do, that player discards that card, then draws a card"
            ),
        )?;
        let [show, pick] = steps.as_mut_slice() else {
            return None;
        };
        let look = json!({"op":"LOOK_AT","objects":show["objects"].take(),"player":me()});
        *show = look;
        pick["choice"]["hidden"] = json!(true);
        let then = pick.pointer_mut("/body/0/then")?.as_array_mut()?;
        let [remove, draw] = then.as_mut_slice() else {
            return None;
        };
        if remove["op"] != "DISCARD" || draw["op"] != "DRAW" {
            return None;
        }
        *remove = json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$handPick"},"toZone":"EXILE"});
        match texts(pair, Rule::quantity).first() {
            Some(n) => draw["count"] = number(n)?,
            None => {
                then.pop();
            }
        }
        Some(steps)
    }

    // CR 205.2a. A card of several types can be the card of only one of them.
    fn type_spread(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let n = *texts(pair, Rule::number).first()?;
        let mut steps = self.piece(
            vocab,
            &format!(
                "reveal the top {n} cards of your library. you may put a creature card from among \
                 them into your hand. put the rest on the bottom of your library in a random order"
            ),
        )?;
        let at = steps.iter().position(|s| s["toZone"] == "HAND")?;
        let pick = steps.remove(at);
        for (i, kind) in [
            "Artifact",
            "Battle",
            "Creature",
            "Enchantment",
            "Instant",
            "Kindred",
            "Land",
            "Luminary",
            "Sorcery",
        ]
        .into_iter()
        .enumerate()
        {
            let mut step = pick.clone();
            *step.pointer_mut("/objects/conditions/1")? = card_type(kind);
            steps.insert(at + i, step);
        }
        Some(steps)
    }

    // CR 603.7. The creature is remembered; the effect of the turn's next combat finds it.
    fn postponed_theft(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let before = self.slots.len();
        let (damage, _) = pair.as_str().split_once(". at the beginning of ")?;
        let damage = self.single(vocab, damage)?;
        if self.slots.len() != before + 1 {
            return None;
        }
        let mut inner = Targets::default();
        let effect = inner.piece(
            vocab,
            "gain control of target creature until end of turn. untap it. it gains haste until end \
             of turn",
        )?;
        let mut effect = Value::Array(effect);
        retarget(&mut effect, &json!({"ref":"BOUND","var":"$taken"}));
        Some(vec![
            damage,
            json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,"thisTurn":true,
                "trigger":{"mode":"PHASE_STEP","step":"BEGINNING_OF_COMBAT",
                    "whose":{"players":"ALL_PLAYERS"}},
                "captures":{"$taken":target(before)},"effect":effect}),
        ])
    }

    fn bounded_purge(
        &mut self,
        vocab: &RulesVocabulary,
        pair: &Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let before = self.slots.len();
        let limit = number(texts(pair, Rule::number).first()?)?;
        let mut steps = self.piece(
            vocab,
            "choose a card name. search target opponent's graveyard, hand, and library for any \
             number of cards with that name and exile them. that player shuffles",
        )?;
        if self.slots.len() != before + 1 {
            return None;
        }
        let body = steps.first_mut()?.get_mut("body")?.as_array_mut()?;
        let [search, _] = body.as_mut_slice() else {
            return None;
        };
        search["count"] = limit.clone();
        search["choice"]["max"] = limit;
        let player = target(before);
        let hand = json!({"COUNT":owned_in("HAND", &player)});
        let key = "clause.hand";
        body.insert(0, remember(key, &hand));
        body.push(json!({"op":"DRAW","player":player,
            "count":math("SUB", &json!({"MEMORY":key}), &hand)}));
        Some(steps)
    }

    // Every pass needs a card from the hand, and a pass that moves none is the last one.
    fn repeated_entry(&mut self, vocab: &RulesVocabulary, text: &str) -> Option<Vec<Value>> {
        let once = text.strip_suffix(" and repeat this process")?;
        let mut pass = self.single(vocab, once)?;
        let key = "clause.again";
        pass.pointer_mut("/body/0/then")?
            .as_array_mut()?
            .push(remember(key, &one()));
        Some(vec![
            remember(key, &one()),
            json!({"op":"REPEAT_WHILE","maxIter":4096,
                "cond":at_least(&json!({"MEMORY":key}), &one()),
                "body":[remember(key, &json!({"LITERAL":0})),pass]}),
        ])
    }
}

/// CR 603.12. A trigger for something that the instructions before it have already found to have
/// happened. The guard is an "if" that follows "when you do", so it is asked again on resolution
/// (CR 603.4).
fn reflexive(guard: Option<&Value>, (effect, slots): (Vec<Value>, Vec<Value>)) -> Value {
    let effect = guard.map_or_else(|| effect.clone(), |cond| vec![when(cond, &effect)]);
    let mut trigger = json!({"op":"REFLEXIVE_TRIGGER","effect":effect,
        "ifActionTaken":[remember("clause.happened", &one())]});
    if !slots.is_empty() {
        trigger["targets"] = json!(slots);
    }
    guard.map_or(trigger.clone(), |cond| when(cond, &[trigger]))
}

/// The counter of a rider: "a +1/+1 counter".
fn counter_text(pair: &Pair<'_, Rule>) -> Option<String> {
    let n = texts(pair, Rule::quantity).last().copied()?;
    let kind = texts(pair, Rule::kind).last().copied()?;
    let s = if matches!(n, "a" | "an" | "one") {
        ""
    } else {
        "s"
    };
    Some(format!("{n} {kind} counter{s}"))
}

/// Replaces the limit of the one mana value test of `selector`.
fn set_limit(selector: &mut Value, limit: &Value) -> bool {
    match selector {
        Value::Object(fields) if fields.get("pred").is_some_and(|p| p == "MANA_VALUE") => {
            fields.insert("value".into(), limit.clone());
            true
        }
        Value::Object(fields) => fields.values_mut().any(|v| set_limit(v, limit)),
        Value::Array(items) => items.iter_mut().any(|v| set_limit(v, limit)),
        _ => false,
    }
}

/// Points every reference to the first target at `object`.
fn retarget(node: &mut Value, object: &Value) {
    match node {
        Value::Object(fields) if fields.get("ref").is_some_and(|r| r == "TARGET") => {
            *node = object.clone();
        }
        Value::Object(fields) => fields.values_mut().for_each(|v| retarget(v, object)),
        Value::Array(items) => items.iter_mut().for_each(|v| retarget(v, object)),
        _ => {}
    }
}

/// Whether `node` has a rule that exiles a spell as it resolves and files it under [`SHARED`]. The
/// rule names the link itself, so it is renamed like the link of a reader.
fn files_resolving(node: &Value) -> bool {
    match node {
        Value::Object(fields) => {
            fields
                .get("action")
                .is_some_and(|v| v == "EXILE_AS_RESOLVES")
                && fields.get("linkId").is_some_and(|v| v == SHARED)
                || fields.values().any(files_resolving)
        }
        Value::Array(items) => items.iter().any(files_resolving),
        _ => false,
    }
}

/// Whether a mana ability in `node` exiles the spell that its mana is spent on as it resolves. The
/// engine files that card under [`SHARED`] itself, whatever the lines of the card name.
fn mana_files(node: &Value) -> bool {
    match node {
        Value::Object(fields) => {
            let benefit = fields.get("spellBenefit").and_then(Value::as_str);
            benefit.is_some_and(|b| b.starts_with("trigger:exile-as-resolves:"))
                || fields.values().any(mana_files)
        }
        Value::Array(items) => items.iter().any(mana_files),
        _ => false,
    }
}

/// Whether the text of a line, in lower case, tells someone to exile something. "From exile" and
/// "in exile" only name the zone.
fn tells_to_exile(text: &str) -> bool {
    text.starts_with("exile ")
        || text.contains(" exiles ")
        || text.match_indices(" exile ").any(|(at, _)| {
            let before = text[..at].rsplit([' ', '\n']).next();
            !matches!(before, Some("from" | "in"))
        })
}

/// CR 607.2a, 607.4. Links every reader of "exiled with" to the abilities of the face that exile.
/// If one of them can't have the link, or none exiles, the readers are retained as residue.
pub(super) fn bind_shared_exile(
    face: &crate::tokenize::TokenizedFace,
    lines: &mut [super::ParsedAbility],
) -> Vec<usize> {
    let readers: Vec<_> = (0..lines.len())
        .filter(|&at| mentions(&lines[at].ast, SHARED))
        .collect();
    let Some(id) = readers
        .first()
        .and_then(|&at| lines[at].ast.first())
        .map(|a| a.base().ability_id.clone())
    else {
        return vec![];
    };
    let from_mana: Vec<_> = (0..lines.len())
        .filter(|&at| {
            let mut nodes = lines[at].ast.iter();
            nodes.any(|a| serde_json::to_value(a).is_ok_and(|node| mana_files(&node)))
        })
        .collect();
    let link = match from_mana.is_empty() {
        true => format!("{SHARED}.{id}"),
        false => SHARED.to_owned(),
    };
    if let Some(&own) = readers
        .iter()
        .find(|&&at| super::copies::exiles(&lines[at]))
    {
        // CR 607.2a. This line exiles too, so it has to be the only one that does or reads.
        let alone = face.abilities.iter().enumerate().all(|(at, line)| {
            let text = crate::tokenize::render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            at == own || !text.contains("exile")
        });
        let bound = alone && super::copies::bind_own_exile(&mut lines[own], &link).is_some();
        return if bound { vec![] } else { readers };
    }
    let producers: Vec<_> = face
        .abilities
        .iter()
        .enumerate()
        .filter(|(at, line)| {
            let text = crate::tokenize::render_tokens(&line.body.tokens, "~").to_ascii_lowercase();
            !readers.contains(at) && !from_mana.contains(at) && tells_to_exile(&text)
        })
        .map(|(at, _)| at)
        .collect();
    let filed = readers.iter().any(|&at| {
        lines[at]
            .ast
            .iter()
            .any(|a| serde_json::to_value(a).is_ok_and(|node| files_resolving(&node)))
    });
    if producers.is_empty() && !filed && from_mana.is_empty() {
        return readers;
    }
    let mut linked = Vec::new();
    for &at in &readers {
        let mut line = lines[at].clone();
        if edit_line(&mut line, |fields| {
            for key in ["linkId", "ofLinkedName", "exiledWith"] {
                if fields.get(key).is_some_and(|v| v == SHARED) {
                    fields.insert(key.into(), json!(link));
                }
            }
            // A written reading can declare the link itself.
            if fields.get("linkIds").is_some_and(|v| *v == json!([SHARED])) {
                fields.remove("linkIds");
            }
        })
        .and_then(|()| add_ability_link(&mut line, &link))
        .is_none()
        {
            return readers;
        }
        linked.push((at, line));
    }
    // Every line that exiles has to have a link, or a reader would miss some of the cards.
    let mut linking = Vec::new();
    for at in producers {
        let mut line = lines[at].clone();
        if super::zones::link_producer(&mut line, &link, true).is_none() {
            return readers;
        }
        linking.push((at, line));
    }
    linked.append(&mut linking);
    for (at, line) in linked {
        lines[at] = line;
    }
    vec![]
}

/// The condition of a cast trigger about the spell's own payment.
pub(super) fn is_thrifty(rule: Rule) -> bool {
    rule == Rule::thrifty_test
}

/// Whether the trigger can ask about the payment of "it" (CR 603.4).
pub(super) fn bind_thrifty(envelope: &mut Value) -> Option<()> {
    let event = &mut envelope["trigger"]["event"];
    if event["kind"] != "CAST" || event["batch"] == "ONE_OR_MORE" {
        return None;
    }
    if event["subject"]["ref"] != "SELF" {
        event["bind"]["objectAfter"] = json!("$eventConditionSubject");
    }
    envelope["interveningIf"] = thrifty();
    Some(())
}

/// "∞ — [ability]" (CR 702.186a, 702.186b): the ability is there while the permanent is harnessed.
/// The host plays the grant itself, as it does for "max speed", and not the keyword macro.
pub(super) fn infinity(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<fineprint_dsl::ability::AbilityAST> {
    use fineprint_dsl::ability::AbilityAST;
    let grant = format!("{id}.infinity");
    let body = super::semantic::compile(vocab, &grant, span, None, text, printed)?;
    let elsewhere = body
        .base()
        .functions_in
        .as_deref()
        .is_some_and(|zones| zones != [fineprint_dsl::expr::Zone::Battlefield]);
    if elsewhere || matches!(body, AbilityAST::Spell(_)) {
        return None;
    }
    serde_json::from_value(json!({"kind":"STATIC","abilityId":id,"textSpan":span,
        "condition":{"pred":"HAS_DESIGNATION","kind":"Harnessed"},
        "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
            "modification":{"op":"ADD_ABILITY","ability":body}}]}))
    .ok()
}

/// Whether `node` is what [`infinity`] makes.
pub(super) fn is_infinity(node: &fineprint_dsl::ability::AbilityAST) -> bool {
    use fineprint_dsl::{ability::AbilityAST, expr::PredicateAST};
    matches!(node, AbilityAST::Static(s)
        if matches!(&s.base.condition, Some(PredicateAST::HasDesignation { kind }) if kind == "Harnessed"))
}
