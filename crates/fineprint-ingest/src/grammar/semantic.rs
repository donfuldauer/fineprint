// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Semantic actions for core.pest. The DSL's strict decoder checks every constructed
//! envelope, including opaque-field and selector constraints, before it can escape.

use fineprint_dsl::{ability::AbilityAST, vocab::RulesVocabulary};
use pest::{Parser, iterators::Pair};
use serde_json::{Value, json};

#[derive(pest_derive::Parser)]
#[grammar = "grammar/core.pest"]
#[grammar = "grammar/forms.pest"]
#[grammar = "grammar/flow.pest"]
#[grammar = "grammar/digital.pest"]
#[grammar = "grammar/library.pest"]
#[grammar = "grammar/amounts.pest"]
#[grammar = "grammar/tokens.pest"]
#[grammar = "grammar/counters.pest"]
#[grammar = "grammar/zones.pest"]
#[grammar = "grammar/targets.pest"]
#[grammar = "grammar/triggers.pest"]
#[grammar = "grammar/activated.pest"]
#[grammar = "grammar/static.pest"]
#[grammar = "grammar/replacement.pest"]
#[grammar = "grammar/modal.pest"]
#[grammar = "grammar/clauses.pest"]
#[grammar = "grammar/compound.pest"]
#[grammar = "grammar/extras.pest"]
#[grammar = "grammar/wider.pest"]
#[grammar = "grammar/chance.pest"]
#[grammar = "grammar/copies.pest"]
#[grammar = "grammar/library_forms.pest"]
#[grammar = "grammar/quantity_forms.pest"]
#[grammar = "grammar/trigger_forms.pest"]
#[grammar = "grammar/group_forms.pest"]
#[grammar = "grammar/joined_forms.pest"]
pub(super) struct Core;

pub(super) fn quantity(s: &str) -> Option<u32> {
    let (whole, units) = match s.split_once('-') {
        Some((decade, unit)) => {
            let digit = match unit {
                "one" => 1,
                "two" => 2,
                "three" => 3,
                "four" => 4,
                "five" => 5,
                "six" => 6,
                "seven" => 7,
                "eight" => 8,
                "nine" => 9,
                _ => return None,
            };
            (decade, Some(digit))
        }
        None => (s, None),
    };
    let tens = match whole {
        "twenty" => 20,
        "thirty" => 30,
        "forty" => 40,
        "fifty" => 50,
        "sixty" => 60,
        "seventy" => 70,
        "eighty" => 80,
        "ninety" => 90,
        _ if units.is_some() => return None,
        "one hundred" => return Some(100),
        "a" | "an" | "one" => return Some(1),
        "two" => return Some(2),
        "three" => return Some(3),
        "four" => return Some(4),
        "five" => return Some(5),
        "six" => return Some(6),
        "seven" => return Some(7),
        "eight" => return Some(8),
        "nine" => return Some(9),
        "ten" => return Some(10),
        "eleven" => return Some(11),
        "twelve" => return Some(12),
        "thirteen" => return Some(13),
        "fourteen" => return Some(14),
        "fifteen" => return Some(15),
        "sixteen" => return Some(16),
        "seventeen" => return Some(17),
        "eighteen" => return Some(18),
        "nineteen" => return Some(19),
        _ => return s.parse().ok(),
    };
    Some(tens + units.unwrap_or(0))
}

pub(super) fn literal(p: Pair<'_, Rule>) -> Option<Value> {
    if p.as_str() == "x" {
        return Some(json!("X"));
    }
    Some(json!({"LITERAL":quantity(p.as_str())?}))
}

/// Accumulate target slots in instruction order. Reuse the same reference
/// constructor for player selectors, object selectors and event subjects.
#[derive(Default)]
pub(super) struct Targets {
    pub(super) slots: Vec<Value>,
    /// Announcement slots retain global numbering across modes. Only
    /// the current mode may supply a preceding target (CR 700.2).
    pub(super) first_slot: usize,
    pub(super) spell: bool,
    pub(super) event: bool,
    pub(super) event_self: bool,
    /// The trigger event is the casting of the source itself.
    pub(super) source_cast: bool,
    pub(super) trial_value: bool,
    pub(super) departure: bool,
    pub(super) event_dies: bool,
    pub(super) grave_source: bool,
    pub(super) declared_object: Option<Value>,
    pub(super) declared_player: Option<Value>,
    pub(super) declared_card_name: bool,
    pub(super) departed_as_cost: bool,
    pub(super) sacrificed: Option<Value>,
    pub(super) immediate_subject: bool,
    pub(super) recent_object: Option<usize>,
    pub(super) recent_permanent: Option<&'static str>,
    pub(super) recent_group: Option<usize>,
    // Printed set and its reference for the immediately following instruction.
    pub(super) prior_set: Option<(Value, Value)>,
    pub(super) recent_player: Option<usize>,
    pub(super) recent_moved: bool,
    pub(super) observed_card: Option<Value>,
    /// Facts that a later condition reads and that have to be taken before an instruction.
    pub(super) earlier: Vec<super::group_forms::Earlier>,
}

/// CR 608.2c. "[A], then [B]. If [condition], instead [A'], then [B']": the alternative that repeats
/// an earlier action of the sentence stands for the sentence from that action on, not for its last
/// action alone. The last step of `effect` is the branch, and the sentence begins at `from`. An
/// alternative that repeats only some of the actions replaces all of them if the word stands before
/// it ("instead draw three cards"). At its end the word could mean either, so it isn't read.
fn replace_sentence(effect: &mut Vec<Value>, from: usize, leading: bool) -> Option<()> {
    let ops = |steps: &[Value]| -> Vec<String> {
        steps.iter().map(|step| step["op"].to_string()).collect()
    };
    let last = effect.len().checked_sub(1)?;
    let branch = &effect[last];
    let (Some(then), Some(otherwise)) = (branch["then"].as_array(), branch["else"].as_array())
    else {
        return Some(());
    };
    let first = then.first()?["op"].to_string();
    let Some(at) = ops(effect.get(from..last)?)
        .iter()
        .position(|op| *op == first)
    else {
        return Some(());
    };
    let mut repeated = ops(then);
    let at = from + at;
    for op in ops(&effect[at..last]).into_iter().chain(ops(otherwise)) {
        match repeated.iter().position(|other| *other == op) {
            Some(found) => drop(repeated.remove(found)),
            None if leading => {}
            None => return None,
        }
    }
    let mut branch = effect.pop()?;
    let mut replaced = effect.split_off(at);
    replaced.append(branch["else"].as_array_mut()?);
    branch["else"] = json!(replaced);
    effect.push(branch);
    Some(())
}

/// The permanent that a "manifest" or "cloak" clause of a sequence makes.
#[derive(Default)]
struct Manifested {
    /// The step of the action.
    at: Option<usize>,
    /// Whether "it" is that permanent in the next clause, and whether a clause can say so.
    named: Option<bool>,
    /// Whether "it" is bound in the current clause, and whether it ever was.
    bound: bool,
    used: bool,
}

impl Manifested {
    /// Before a clause: binds "it", and gives what "it" was. `None` if "it" can't be bound.
    fn enter(&mut self, text: &str, targets: &mut Targets) -> Option<Option<Value>> {
        let pronoun = text
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .any(|w| matches!(w, "it" | "its"))
            || ["that creature", "that permanent", "that card"]
                .iter()
                .any(|p| text.contains(p));
        self.bound = false;
        let Some(known) = self.named else {
            return Some(None);
        };
        if !pronoun {
            self.named = None;
            return Some(None);
        }
        if !known {
            return None;
        }
        self.bound = true;
        self.used = true;
        targets.recent_permanent = None;
        let bound = json!({"ref":"BOUND","var":"$manifested"});
        Some(targets.declared_object.replace(bound))
    }

    /// After a clause: whether its last step made such a permanent.
    fn leave(&mut self, text: &str, effect: &[Value], before: usize) -> Option<()> {
        let made = effect.len() == before + 1
            && matches!(effect[before]["op"].as_str(), Some("MANIFEST" | "CLOAK"));
        if made {
            if self.used {
                return None;
            }
            self.at = Some(before);
            self.named = Some(true);
        } else if text == "manifest dread" {
            self.named = Some(false);
        }
        Some(())
    }
}

impl Targets {
    pub(super) fn battlefield_set(step: &Value) -> Option<&Value> {
        let objects = match step["op"].as_str()? {
            "CREATE_CONTINUOUS_EFFECT" => &step["effects"][0]["affected"],
            "TAP_OR_UNTAP" => &step["objects"],
            _ => return None,
        };
        (objects["zones"] == json!(["BATTLEFIELD"])).then_some(objects)
    }

    // CR 603.2c. A matched event group is available only when there
    // is no closer antecedent. trigger::finish checks the actual subject.
    pub(super) fn prior_group(&self, text: &str) -> Option<Value> {
        if let Some(slot) = self.recent_group {
            let selector = &self.slots.get(slot)?["selector"];
            if let Some(noun) = text
                .strip_prefix("those ")
                .and_then(|s| s.strip_suffix('s'))
                && noun != "permanent"
                && !super::selection::entails_type(selector, noun)
            {
                return None;
            }
            return Some(json!({"ref":"TARGET","slot":slot}));
        }
        if let Some((selector, reference)) = &self.prior_set {
            if let Some(noun) = text
                .strip_prefix("those ")
                .and_then(|s| s.strip_suffix('s'))
                && noun != "permanent"
                && !super::selection::entails_type(selector, noun)
            {
                return None;
            }
            return Some(reference.clone());
        }
        if !self.event || !self.slots.is_empty() || self.recent_permanent.is_some() {
            return None;
        }
        let var = match text {
            "those creatures" => "$batchCreatures",
            "those artifacts" => "$batchArtifacts",
            "those lands" => "$batchLands",
            "those permanents" => "$batchPermanents",
            _ => return None,
        };
        Some(json!({"ref":"BOUND","var":var}))
    }

    /// CR 508.1c-d, 509.1b-c, 611.2c. A resolving effect fixes the
    /// particular targets, while general rule filters remain live.
    fn combat_changes(&mut self, target: &Value, action: Pair<'_, Rule>) -> Option<Vec<Value>> {
        let text = action.as_str();
        let mut rule = match text {
            "assigns its combat damage this turn as though it weren't blocked"
            | "assign their combat damage this turn as though they weren't blocked" => {
                json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"AS_UNBLOCKED","objects":target})
            }
            "assigns no combat damage this turn" | "assign no combat damage this turn" => {
                json!({"type":"RULE","kind":"DAMAGE_ASSIGNMENT","assignment":"NONE","objects":target})
            }
            "can't attack or block this turn" => {
                return Some(vec![
                    json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":target}),
                    json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":target}),
                ]);
            }
            "can't attack this turn" => {
                json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":target})
            }
            "can't be blocked this turn" => {
                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":target})
            }
            " this turn do so" => {
                json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","attackers":target})
            }
            "must be blocked this turn if able"
            | "must be blocked each combat this turn if able" => {
                json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","attackers":target,"perAttacker":true})
            }
            "can block any number of creatures this turn" => {
                json!({"type":"RULE","kind":"BLOCK_CAPACITY","blockers":target,"max":"UNBOUNDED"})
            }
            _ if text.starts_with("can block ") => {
                let additional = quantity(text.split_whitespace().nth(2)?)?;
                return Some(vec![
                    json!({"type":"RULE","kind":"BLOCK_CAPACITY","blockers":target,"additional":additional}),
                ]);
            }
            _ if text.starts_with("can attack ") => {
                json!({"type":"RULE","kind":"ATTACK_AS_THOUGH","attackers":target,"ignore":"DEFENDER"})
            }
            _ if text.starts_with("can't block ") => {
                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":target})
            }
            _ if text.starts_with("block") => {
                json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":target})
            }
            _ if text.starts_with("attack") => {
                json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":target})
            }
            _ => return None,
        };
        if let Some(other) = action.into_inner().next() {
            let key = match other.as_rule() {
                Rule::combat_object => "attackers",
                Rule::combat_opponent => "attackTarget",
                _ => return None,
            };
            rule[key] = self.reference(other.as_str())?;
        }
        Some(vec![rule])
    }

    pub(super) fn instruction(
        &mut self,
        vocab: &RulesVocabulary,
        pair: Pair<'_, Rule>,
    ) -> Option<Value> {
        let rule = pair.as_rule();
        if super::clauses::is_effect(rule) {
            let body = self.extra_effect(vocab, pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        if rule == Rule::group_selection {
            return super::selection::gather(pair);
        }
        if rule == Rule::sticker_choice {
            let (kind, target) = pair.as_str().split_once(" on ")?;
            let objects = match target {
                "a nonland permanent you own" => {
                    super::selection::filter("nonland permanent", false)?
                }
                "a creature you own" => super::selection::filter("creature", false)?,
                "a creature card in your graveyard" => {
                    json!({"zones":["GRAVEYARD"],"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}})
                }
                _ => self.reference(target)?,
            };
            let mut op = json!({"op":"PUT_STICKER","objects":objects});
            op["kind"] = json!(match kind {
                "put a sticker" => return Some(op),
                "put a name sticker" => "NAME",
                "put an art sticker" => "ART",
                "put an ability sticker" => "ABILITY",
                "put a power and toughness sticker" => "POWER_TOUGHNESS",
                _ => return None,
            });
            return Some(op);
        }
        if matches!(
            rule,
            Rule::put
                | Rule::remove
                | Rule::move_counters
                | Rule::double_counters
                | Rule::copy_counters
        ) {
            return self.counters(pair);
        }
        if rule == Rule::resolution_options {
            return self.resolution_options(vocab, pair);
        }
        if rule == Rule::movement_sequence {
            return self.movement_sequence(vocab, pair);
        }
        if rule == Rule::choose_counters {
            return self.choose_counters(pair);
        }
        if rule == Rule::distribution {
            return self.distribution(pair);
        }
        if rule == Rule::temporary_form {
            return self.temporary_form(vocab, pair);
        }
        if rule == Rule::shared_x {
            return self.shared_x(vocab, pair);
        }
        if rule == Rule::computed {
            return self.computed(vocab, pair);
        }
        if rule == Rule::shuffle_object {
            let body = self.shuffle_object(pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        if matches!(
            rule,
            Rule::intensify
                | Rule::seek
                | Rule::heist
                | Rule::digital_draft
                | Rule::digital_link
                | Rule::conjure_all
                | Rule::digital_boon
                | Rule::perpetual_edit
                | Rule::conjure_duplicate
                | Rule::conjure_book
                | Rule::conjure_named
        ) {
            return self.digital(vocab, pair);
        }
        if rule == Rule::blink {
            let body = self.blink(vocab, pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        if rule == Rule::select_action {
            return self.select_action(pair);
        }
        if rule == Rule::player_option {
            return self.player_option(pair);
        }
        if rule == Rule::actor_steps {
            let steps = self.actor_steps(pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":steps}));
        }
        if rule == Rule::hand_action {
            let body = self.hand_action(vocab, pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        if rule == Rule::resolution_cast {
            return self.resolution_cast(pair);
        }
        if rule == Rule::library_until {
            return self.library_until(vocab, pair);
        }
        if rule == Rule::library_sequence {
            let body = self.library(vocab, pair)?;
            return Some(json!({"op":"REPEAT","times":{"LITERAL":1},"body":body}));
        }
        if rule == Rule::timed_combat_tax {
            let duration = if pair.as_str().starts_with("until your next turn, ") {
                "UNTIL_YOUR_NEXT_TURN"
            } else {
                "UNTIL_END_OF_TURN"
            };
            let cost = super::statics::declaration_price(pair.into_inner().next()?, true)?;
            return Some(
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":duration},"effects":[cost]}),
            );
        }
        if rule == Rule::counter_guard {
            return self.counter_guard(pair);
        }
        if rule == Rule::temporary_price {
            return self.temporary_price(pair);
        }
        if rule == Rule::prevent_turn {
            return super::replacement::shield(pair, self);
        }
        let change_offset = pair.as_span().start();
        let source = pair.as_str();
        let mut parts = pair.into_inner().peekable();
        Some(match rule {
            Rule::exchange_life => {
                let (first, second) =
                    if let Some(other) = source.strip_prefix("exchange life totals with ") {
                        (json!({"ref":"CONTROLLER"}), self.reference(other)?)
                    } else {
                        let target = if source.contains(" opponents ") {
                            "target opponent"
                        } else {
                            "target player"
                        };
                        let pair = self.reference(target)?;
                        let slot = self.slots.last_mut()?;
                        slot["min"] = json!(2);
                        slot["max"] = json!(2);
                        (pair.clone(), pair)
                    };
                json!({"op":"EXCHANGE_LIFE","first":first,"second":second})
            }
            Rule::life_total | Rule::shuffle_player => self.relative_action(rule, source, parts)?,
            Rule::draw | Rule::life | Rule::mill | Rule::discard_cards => {
                let mut change = self.change_total(rule, parts)?;
                if rule == Rule::discard_cards && source.ends_with(" at random") {
                    change["choice"] = json!({"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"random":true,"hidden":true});
                }
                change
            }
            Rule::flashback_grant => self.flashback_grant(parts.next()?)?,
            Rule::mana_instruction => match parts.next() {
                Some(scale) if scale.as_rule() == Rule::mana_scaled => {
                    self.scaled_mana(vocab, source, scale)?
                }
                _ => super::activated::mana_instruction(vocab, source)?,
            },
            Rule::keyword_action => super::activated::keyword_action(source, self, vocab)?,
            Rule::emblem => {
                let player = match parts.next_if(|p| p.as_rule() == Rule::player) {
                    Some(p) => self.reference(p.as_str())?,
                    None => json!({"ref":"CONTROLLER"}),
                };
                let mut abilities = Vec::new();
                for (i, quoted) in parts.enumerate() {
                    let id = format!("emblem.{i}");
                    let text = quoted.as_str().replace("this emblem", "~");
                    for mut a in super::forms::quoted(vocab, &id, (0, 0), &text)? {
                        let base = match &mut a {
                            AbilityAST::Triggered(t) => &mut t.base,
                            AbilityAST::Static(s)
                                if s.base.condition.is_none()
                                    && s.effects.iter().all(|e| {
                                        // CR 114.4, 402.2. The hand size rule reads statics of
                                        // every zone in which they function.
                                        matches!(e, fineprint_dsl::ability::StaticEffect::Char(_))
                                            || matches!(e, fineprint_dsl::ability::StaticEffect::Rule(r)
                                                if r.kind == fineprint_dsl::ability::RuleKind::MaxHandSize)
                                    }) =>
                            {
                                &mut s.base
                            }
                            _ => return None,
                        };
                        // Trigger parsing assigns the default battlefield zone.
                        // Rebind only that default; explicit graveyard, hand or
                        // exile triggers cannot be transferred to the command zone.
                        use fineprint_dsl::expr::Zone;
                        if !matches!(
                            base.functions_in.as_deref(),
                            None | Some([Zone::Battlefield])
                        ) {
                            return None;
                        }
                        base.functions_in = Some(vec![Zone::Command]);
                        abilities.push(a);
                    }
                }
                json!({"op":"CREATE_EMBLEM","player":player,"abilities":abilities})
            }
            Rule::become_prepared => {
                if source.starts_with("it ") && (!self.event || !self.event_self) {
                    return None;
                }
                json!({"op":"SET_DESIGNATION","kind":"prepared","value":!source.ends_with("unprepared"),"to":{"ref":"SELF"}})
            }
            Rule::game_result => {
                let who = parts.next().map_or("you", |p| p.as_str());
                let outcome = if source.ends_with("wins the game") || source == "you win the game" {
                    if who.starts_with("each ") {
                        return None;
                    }
                    "WIN"
                } else {
                    "LOSE"
                };
                json!({"op":"NATIVE_EFFECT","id":"native.game.result","version":1,
                    "params":{"outcome":outcome, "player":self.reference(who)?}})
            }
            Rule::turn_action if source.contains("additional combat phase") => {
                let after = if source.contains("after this main phase") {
                    "THIS_MAIN"
                } else if source.contains("after this combat phase") {
                    "THIS_COMBAT"
                } else {
                    "CURRENT"
                };
                let add = |phase: &str| {
                    json!({"op":"NATIVE_EFFECT","id":"native.turn.extra_phase","version":1,
                    "params":{"after":after,"phase":phase}})
                };
                let combat = add("Combat");
                // CR 500.8. Later insertions after the same anchor occur first.
                if source.ends_with(" followed by an additional main phase") {
                    json!({"op":"REPEAT","times":{"LITERAL":1},"body":[add("PostcombatMain"),combat]})
                } else {
                    combat
                }
            }
            Rule::turn_action => {
                let mut params = json!({});
                if let Some(actor) = parts.next() {
                    params["player"] = self.reference(actor.as_str())?;
                }
                let id = if source.ends_with(" after this one") {
                    "native.turn.extra_turn"
                } else if source.contains(" next ") {
                    if params.get("player").is_none() {
                        params["player"] = json!({"ref":"CONTROLLER"});
                    }
                    match source.rsplit_once(" next ")?.1 {
                        "turn" | "two turns" => (),
                        "draw step" => params["step"] = json!("Draw"),
                        "untap step" => params["step"] = json!("Untap"),
                        "upkeep step" => params["step"] = json!("Upkeep"),
                        "end step" => params["step"] = json!("End"),
                        "combat phase" => params["phase"] = json!("Combat"),
                        _ => return None,
                    }
                    "native.turn.skip"
                } else if source == "end the turn" {
                    "native.turn.end_turn"
                } else if source == "end the combat phase" {
                    "native.turn.end_combat"
                } else {
                    return None;
                };
                let action = json!({"op":"NATIVE_EFFECT","id":id,"version":1,"params":params});
                if source.contains(" two ") {
                    json!({"op":"REPEAT","times":{"LITERAL":2},"body":[action]})
                } else {
                    action
                }
            }
            Rule::skip_untap => {
                let subject = parts.next()?;
                let objects = if subject.as_rule() == Rule::prior_group {
                    self.prior_group(subject.as_str())?
                } else if subject.as_rule() == Rule::target_controlled_change {
                    self.target_controlled_change(subject.as_str())?
                } else {
                    self.reference(subject.as_str())?
                };
                let window = parts.next()?;
                let mut rule =
                    json!({"type":"RULE","kind":"UNTAP_RULE","objects":objects,"untaps":false});
                let duration = if let Some(d) = window.clone().into_inner().next() {
                    super::modal::duration(d)?
                } else {
                    rule["nextUntap"] = if window.as_str() == "your next untap step" {
                        json!("CONTROLLER")
                    } else if matches!(
                        window.as_str(),
                        "their next untap step"
                            | "that player's next untap step"
                            | "that opponent's next untap step"
                    ) {
                        if subject.as_rule() != Rule::target_controlled_change
                            || (window.as_str().starts_with("that opponent")
                                && !subject.as_str().contains(" opponent controls"))
                        {
                            return None;
                        }
                        let player = &rule["objects"]["conditions"][1]["player"];
                        if player["ref"] != "TARGET" {
                            return None;
                        }
                        player.clone()
                    } else {
                        json!("OBJECT_CONTROLLER")
                    };
                    json!({"kind":"PERMANENT"})
                };
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[rule]})
            }
            Rule::temporary_disable => {
                let mut fields = parts.peekable();
                let first = fields.next_if(|p| p.as_rule() == Rule::duration);
                let recipient = fields.next_if(|p| p.as_rule() == Rule::creature);
                let affected = self.reference(recipient.as_ref().map_or("it", |p| p.as_str()))?;
                let restriction = fields.next_if(|p| p.as_rule() == Rule::no_activate);
                if restriction
                    .as_ref()
                    .is_some_and(|p| p.as_str().starts_with("their "))
                {
                    return None;
                }
                let duration = if let Some(d) = first.or_else(|| fields.next()) {
                    super::modal::duration(d)?
                } else {
                    json!({"kind":"UNTIL_END_OF_TURN"})
                };
                let mut effects = vec![super::statics::disable(
                    restriction.as_ref().map_or(source, |p| p.as_str()),
                    &affected,
                )];
                if recipient.is_some() && restriction.is_some() {
                    effects.push(
                        json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":affected}),
                    );
                    effects.push(
                        json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":affected}),
                    );
                }
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":effects})
            }
            Rule::flash_turn => {
                let duration = match parts.next_if(|p| p.as_rule() == Rule::duration) {
                    Some(d) => super::modal::duration(d)?,
                    None => json!({"kind":"UNTIL_END_OF_TURN"}),
                };
                let rule = super::statics::flash_rule(parts.next()?, false)?;
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[rule]})
            }
            Rule::player_ban_turn => {
                let prefix = parts.next_if(|p| p.as_rule() == Rule::duration);
                let who = parts.next()?.as_str();
                let players = super::statics::player_scope(who).or_else(|| self.reference(who))?;
                let action = parts.next()?;
                let rule =
                    super::statics::ban(action.as_str(), players, action.into_inner().next())?;
                let duration = match prefix.or_else(|| parts.next()) {
                    Some(d) => super::modal::duration(d)?,
                    None => json!({"kind":"UNTIL_END_OF_TURN"}),
                };
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":[rule]})
            }
            Rule::forbid_regeneration_turn => {
                let subject = parts.next()?;
                let objects = if subject.as_rule() == Rule::filtered_group {
                    super::selection::live_filter(subject.as_str(), false)?
                } else {
                    self.reference(subject.as_str())?
                };
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"PROHIBITION","action":"REGENERATE","objects":objects}]})
            }
            Rule::no_prevention_turn => {
                let rule = super::statics::prevent_limit(parts.next()?)?;
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},"effects":[rule]})
            }
            Rule::extra_land_turn => {
                // CR 305.2, 611.2a. Permission to play an additional land
                // changes the turn limit, without playing one immediately.
                let count = match parts.next() {
                    None => 1,
                    Some(n) => quantity(n.as_str())?,
                };
                if count == 0 || (count == 1) != source.ends_with(" land this turn") {
                    return None;
                }
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"UNTIL_END_OF_TURN"},
                    "effects":[{"type":"RULE","kind":"ADDITIONAL_LAND_PLAY","players":{"ref":"CONTROLLER"},"count":count}]})
            }
            Rule::combat_limit => {
                let before = parts.next_if(|p| p.as_rule() == Rule::duration);
                let subject = parts.next()?;
                let target = if subject.as_rule() == Rule::target_controlled_change {
                    self.target_controlled_change(subject.as_str())?
                } else if subject.as_rule() == Rule::creature_group {
                    let group = subject.as_str();
                    let group = group.strip_prefix("all ").unwrap_or(group);
                    super::selection::filter(
                        group.strip_prefix("other ").unwrap_or(group),
                        group.starts_with("other "),
                    )?
                } else {
                    self.reference(subject.as_str())?
                };
                let action = parts.next()?;
                let duration = match before.or_else(|| parts.next()) {
                    Some(p) if p.as_rule() == Rule::duration => super::modal::duration(p)?,
                    Some(p) if p.as_str() == "this combat" => json!({"kind":"UNTIL_END_OF_COMBAT"}),
                    None if action.as_rule() == Rule::evasion_exception
                        && action.as_str().contains("this combat") =>
                    {
                        json!({"kind":"UNTIL_END_OF_COMBAT"})
                    }
                    _ => json!({"kind":"UNTIL_END_OF_TURN"}),
                };
                let effects = match action.as_rule() {
                    Rule::combat_action | Rule::lure_turn => {
                        self.combat_changes(&target, action)?
                    }
                    Rule::evasion_short => {
                        let attack =
                            json!({"type":"RULE","kind":"ATTACK_RESTRICTION","attackers":target});
                        let block =
                            json!({"type":"RULE","kind":"BLOCK_RESTRICTION","blockers":target});
                        match action.as_str() {
                            "can't attack or block" => vec![attack, block],
                            "can't attack" => vec![attack],
                            "can't block" => vec![block],
                            "can't be blocked" => vec![
                                json!({"type":"RULE","kind":"BLOCK_RESTRICTION","attackers":target}),
                            ],
                            _ => return None,
                        }
                    }
                    _ => {
                        // A resolved reference to relative power requires a
                        // stable comparison object beyond the target window.
                        if action.clone().into_inner().any(|p| {
                            matches!(p.as_rule(), Rule::compact_stat | Rule::relative_power)
                        }) {
                            return None;
                        }
                        vec![super::statics::block_pair(action, &target)?]
                    }
                };
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,"effects":effects})
            }
            Rule::player_counters => self.player_counters(parts)?,
            Rule::player_designation => match source {
                "you become the monarch" => {
                    json!({"op":"SET_DESIGNATION","kind":"monarch","value":true})
                }
                "you take the initiative" => {
                    json!({"op":"SET_DESIGNATION","kind":"initiative","value":true})
                }
                "increase your speed" => {
                    json!({"op":"INCREASE_SPEED","player":{"ref":"CONTROLLER"}})
                }
                _ => return None,
            },
            Rule::forced_damage => {
                let mut hit = self.damage(parts.next()?.into_inner().peekable())?;
                match hit["op"].as_str()? {
                    "DEAL_DAMAGE" => hit["unpreventable"] = json!(true),
                    "DEAL_DAMAGE_GROUP" => {
                        for part in hit["body"].as_array_mut()? {
                            if part["op"] != "DEAL_DAMAGE" {
                                return None;
                            }
                            part["unpreventable"] = json!(true);
                        }
                    }
                    _ => return None,
                }
                hit
            }
            Rule::damage => self.damage(parts)?,
            Rule::fight => self.fight(parts)?,
            Rule::destroy => {
                let subject = parts.next()?;
                let objects = if subject.as_rule() == Rule::joined_targets {
                    self.joined_targets(subject)?
                } else {
                    self.reference(subject.as_str())?
                };
                let mut op = json!({"op":"DESTROY","objects":objects});
                if let Some(qualifier) = parts.next() {
                    if qualifier.as_str().contains("creature")
                        && !source
                            .split_once('.')
                            .is_some_and(|(head, _)| head.contains("creature"))
                    {
                        return None;
                    }
                    op["noRegeneration"] = json!(true);
                }
                op
            }
            Rule::yard_move
            | Rule::library_choice
            | Rule::player_exiles
            | Rule::yard_exile
            | Rule::reentry
            | Rule::bounce
            | Rule::exile
            | Rule::move_library
            | Rule::transform_object
            | Rule::attach
            | Rule::phase_out
            | Rule::control_change
            | Rule::exchange_control => self.zone_effect(vocab, rule, source, parts)?,
            Rule::counter_spell | Rule::stack_action => {
                self.stack_action(vocab, rule, source, parts)?
            }
            Rule::tap_object => {
                let subject = parts.next()?;
                let objects = if subject.as_rule() == Rule::joined_targets {
                    self.joined_targets(subject)?
                } else if matches!(subject.as_rule(), Rule::prior_group | Rule::tap_group) {
                    self.prior_group(subject.as_str())?
                } else {
                    self.reference(subject.as_str())?
                };
                if source.starts_with("tap or untap ") || source.starts_with("untap or tap ") {
                    // This choice is made on resolution, after the single
                    // shared target is announced. It is not a modal spell.
                    if objects.get("ref").is_none()
                        || objects["slot"]
                            .as_u64()
                            .and_then(|slot| usize::try_from(slot).ok())
                            .is_some_and(|slot| self.slots.get(slot).is_none_or(|s| s["max"] != 1))
                    {
                        return None;
                    }
                    let modes = ["TAP", "UNTAP"].map(|action| {
                        json!({"id":action,
                        "effect":[{"op":"TAP_OR_UNTAP","objects":objects,"action":action}]})
                    });
                    json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
                        {"op":"CHOOSE_MODE","min":1,"max":1,"chooser":{"ref":"CONTROLLER"},"modes":modes}]})
                } else {
                    let action = if source.starts_with("untap ") {
                        "UNTAP"
                    } else {
                        "TAP"
                    };
                    json!({"op":"TAP_OR_UNTAP","objects":objects,"action":action})
                }
            }
            Rule::redirect_damage => {
                let mut parts = parts.peekable();
                let amount = parts.next_if(|p| p.as_rule() == Rule::number);
                let from = self.reference(parts.next()?.as_str())?;
                let to = self.reference(parts.next()?.as_str())?;
                if from.get("ref").is_none() || to.get("ref").is_none() {
                    return None;
                }
                let mut op = json!({"op":"REDIRECT_DAMAGE","from":from,"to":to,
                    "duration":{"kind":"UNTIL_END_OF_TURN"}});
                if let Some(n) = amount {
                    op["amount"] = literal(n)?;
                }
                op
            }
            Rule::become_blocked => {
                json!({"op":"BECOME_BLOCKED","objects":self.reference(parts.next()?.as_str())?})
            }
            Rule::withdraw => {
                json!({"op":"REMOVE_FROM_COMBAT","objects":self.reference(parts.next()?.as_str())?})
            }
            Rule::regenerate => {
                json!({"op":"REGENERATE","objects":self.reference(parts.next()?.as_str())?})
            }
            Rule::empty_yard => {
                let kind = if parts.peek()?.as_rule() == Rule::spell_kind {
                    parts.next()?.as_str()
                } else {
                    ""
                };
                let holder = parts.next()?.as_str();
                let owner = match holder {
                    "all graveyards" => None,
                    "your graveyard" => Some(self.reference("you")?),
                    "all opponents' graveyards" => Some(self.reference("each opponent")?),
                    _ => Some(self.reference(holder.strip_suffix("'s graveyard")?)?),
                };
                // A union of card classes in a whole-zone instruction.
                let mut objects = super::selection::typed_card(&kind.replace(" and ", " or "))?;
                if let Some(player) = owner {
                    objects = json!({"op":"AND","conditions":[objects,{"pred":"OWNED_BY","player":player}]});
                }
                objects["zones"] = json!(["GRAVEYARD"]);
                json!({"op":"MOVE","objects":objects,"toZone":"EXILE"})
            }
            Rule::sacrifice_effect => {
                let by_player = parts.peek().is_some_and(|p| p.as_rule() == Rule::player);
                // A different chooser requires an explicit choice spec.
                if by_player && source.ends_with(" of your choice")
                    || !by_player && source.ends_with(" of their choice")
                {
                    return None;
                }
                let player = if by_player {
                    self.reference(parts.next()?.as_str())?
                } else {
                    json!({"ref":"CONTROLLER"})
                };
                let mut count = json!({"LITERAL":1});
                let mut subset = false;
                let selector = match parts.next() {
                    Some(subject) if subject.as_rule() == Rule::event_object => {
                        self.reference(subject.as_str())?
                    }
                    Some(amount) => {
                        let selection = super::selection::live_filter(
                            parts.next()?.as_str(),
                            amount.as_str() == "another "
                                || amount.as_str().ends_with("other ")
                                || source.contains(" other than ~"),
                        )?;
                        count = match amount.as_rule() {
                            Rule::sacrifice_subset if !by_player => {
                                subset = true;
                                if let Some(n) = amount.into_inner().next() {
                                    literal(n)?
                                } else {
                                    json!({"COUNT":selection})
                                }
                            }
                            Rule::sacrifice_all => json!({"COUNT":selection}),
                            Rule::number => literal(amount)?,
                            Rule::article => count,
                            _ => return None,
                        };
                        selection
                    }
                    None => json!({"ref":"SELF"}),
                };
                let mut sacrifice =
                    json!({"op":"SACRIFICE","player":player,"selector":selector,"count":count});
                if subset {
                    sacrifice["choice"] =
                        json!({"kind":"OBJECTS","chooser":player,"upTo":true,"max":count});
                }
                sacrifice
            }
            Rule::double_stats => {
                let mut duration = None;
                let mut affected = None;
                let mut modification = None;
                let mut times = None;
                for field in parts {
                    match field.as_rule() {
                        Rule::duration => duration = Some(super::modal::duration(field)?),
                        Rule::subject => affected = Some(self.reference(field.as_str())?),
                        Rule::double_owner => {
                            let name = field.as_str();
                            affected = Some(self.reference(if name == "its" {
                                "it"
                            } else {
                                name.strip_suffix("'s")?
                            })?);
                        }
                        Rule::double_fields => {
                            modification = Some(match field.as_str() {
                                "power" => "DOUBLE_POWER",
                                "toughness" => "DOUBLE_TOUGHNESS",
                                "power and toughness" => "DOUBLE_PT",
                                _ => return None,
                            })
                        }
                        Rule::number => times = Some(literal(field)?),
                        _ => return None,
                    }
                }
                let effect = json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration?,
                    "effects":[{"type":"CHAR","layer":"7c","affected":affected?,
                        "modification":{"op":modification?}}]});
                if let Some(times) = times {
                    json!({"op":"REPEAT","times":times,"body":[effect]})
                } else {
                    effect
                }
            }
            Rule::switch_pt => {
                let subject = parts.next()?.as_str();
                let affected = self.reference(if subject == "its" {
                    "it"
                } else {
                    subject.strip_suffix("'s")?
                })?;
                let duration = super::modal::duration(parts.next()?)?;
                json!({"op":"CREATE_CONTINUOUS_EFFECT","duration":duration,
                    "effects":[{"type":"CHAR","layer":"7d","affected":affected,
                        "modification":{"op":"SWITCH_PT"}}]})
            }
            Rule::pump => {
                let mut choice = super::forms::ColorGrant::default();
                let subject = parts.next()?;
                // CR 115.1. "Also" cannot introduce another target here. A
                // reference to the source, an existing group or a filtered
                // set of creatures adds no new targeting decision.
                if source.strip_prefix(subject.as_str())?.starts_with(" also ")
                    && !matches!(
                        subject.as_rule(),
                        Rule::self_ref | Rule::prior_group | Rule::creature_group
                    )
                    && !matches!(subject.as_str(), "it" | "that creature" | "that permanent")
                {
                    return None;
                }
                let affected = if subject.as_rule() == Rule::prior_group {
                    self.prior_group(subject.as_str())?
                } else if subject.as_rule() == Rule::target_controlled_change {
                    self.target_controlled_change(subject.as_str())?
                } else if subject.as_rule() == Rule::creature_group {
                    let group = subject.as_str();
                    super::selection::filter(group.strip_prefix("all ").unwrap_or(group), false)?
                } else {
                    self.reference(subject.as_str())?
                };
                let mut changes = vec![];
                let mut duration = None;
                let suffix = parts.clone().find(|p| p.as_rule() == Rule::multiplier);
                if suffix.is_some() && parts.peek()?.as_rule() != Rule::stats {
                    return None;
                }
                for change in parts {
                    match change.as_rule() {
                        Rule::stats => {
                            let mut values = change.into_inner();
                            let (power, toughness) = super::amounts::boost_for(
                                self.one_object(&affected),
                                values.next()?,
                                values.next()?,
                                values.next(),
                                suffix.clone(),
                            )?;
                            changes.push(json!({"type":"CHAR","layer":"7c","affected":affected,
                                "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}}));
                        }
                        Rule::grants => {
                            for word in change.into_inner() {
                                super::forms::grant(
                                    vocab,
                                    word,
                                    &affected,
                                    change_offset,
                                    &mut changes,
                                    &mut choice,
                                )?;
                            }
                        }
                        Rule::duration => duration = super::modal::duration(change),
                        Rule::combat_action => {
                            // Both effects end together and name the same
                            // objects. A live group selector can change
                            // membership, so it needs a different lowering.
                            if duration.as_ref()?["kind"] != "UNTIL_END_OF_TURN"
                                || affected.get("ref").is_none()
                            {
                                return None;
                            }
                            changes.extend(self.combat_changes(&affected, change)?);
                        }
                        Rule::multiplier => (),
                        _ => return None,
                    }
                }
                choice.finish(duration?, changes)?
            }
            Rule::token => super::tokens::create(self, vocab, parts)?,
            _ => return None,
        })
    }
}

/// The condition under which `[action]` in "You may [action]. If you do, ..." can be chosen
/// (CR 118.3, 118.12, 608.2d): `Some(None)` when it always can. It is tested before the
/// question, because the "if you do" clause checks the choice and not the resulting events.
/// None leaves the line as residue: no condition states whether every member of a group can
/// be acted on.
pub(super) fn possible(action: &Value) -> Option<Option<Value>> {
    // Paying a discard or sacrifice for a payoff needs a feasibility check first.
    if matches!(
        action["op"].as_str()?,
        "DISCARD" | "SACRIFICE" | "TAP_OR_UNTAP"
    ) {
        return None;
    }
    let Some(objects) = action.get("objects") else {
        return Some(None);
    };
    objects.get("ref")?;
    if action["op"] != "REMOVE_COUNTERS" {
        return Some(None);
    }
    // A target's slot or event object's variable is part of its identity.
    let mut subject = objects.clone();
    subject["attr"] = json!({"COUNTERS":action["kind"]});
    Some(Some(json!({"pred":"COMPARE","cmp":"GE",
        "lhs":{"ATTR":subject},
        "rhs":action["count"]})))
}

/// Whether the subject of an event is what the source enchants, alone or with what is said about
/// it ("enchanted Gate").
fn names_host(subject: &Value) -> bool {
    subject["ref"] == "ENCHANTED"
        || subject["conditions"]
            .as_array()
            .is_some_and(|all| all.iter().any(names_host))
}

pub(super) fn compile(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    anchor: Option<&str>,
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<AbilityAST> {
    let read = |text: &str| {
        compile_once(vocab, id, span, anchor, text, printed)
            .and_then(|ability| super::quantity_forms::settle_later(text, ability))
            .filter(|ability| super::group_forms::tallies_settled(text, ability))
            .filter(|ability| super::quantity_forms::settles_x(text, ability))
    };
    // A reworded line that lost the definition of X must not stand in the way of the next one.
    let settled = |ability: &AbilityAST| super::quantity_forms::settles_x(text, ability);
    read(text)
        .or_else(|| super::reword::second_reading(text, read).filter(settled))
        .or_else(|| {
            super::damage_forms::mark(text)
                .and_then(|text| read(&text))
                .filter(settled)
        })
        .or_else(|| super::damage_forms::printed(vocab, id, span, anchor, text).filter(settled))
        .or_else(|| super::quantity_forms::other_reading(text, read))
        .or_else(|| super::quantity_forms::symbol_cast(text, read))
        .or_else(|| {
            super::parts::compile(
                text,
                &|text| read(text).or_else(|| super::reword::second_reading(text, read)),
                &|text| compile(vocab, id, span, None, text, (None, None)),
            )
        })
        // A fallback can reword the definition out of the line it reads.
        .filter(|ability| super::quantity_forms::settles_x(text, ability))
}

fn compile_once(
    vocab: &RulesVocabulary,
    id: &str,
    span: (u32, u32),
    anchor: Option<&str>,
    text: &str,
    printed: (Option<&str>, Option<&str>),
) -> Option<AbilityAST> {
    if !super::trigger_forms::permits(text) || !super::quantity_forms::permits(text) {
        return None;
    }
    if anchor.is_none() && matches!(text, "double team" | "double team.") {
        return super::digital::double_team(id, span);
    }
    // Resolve only an immediate pronoun with an unambiguous source subject.
    // Another actor, a condition, or any intervening action keeps the original text.
    let resolved;
    let text = if let Some((cost, tail)) = text.split_once(": it ")
        && !cost.contains(": ")
        && ["deals ", "gains ", "gets "]
            .iter()
            .any(|word| tail.starts_with(*word))
        && let Some(costs) = Core::parse(Rule::costs, cost)
            .ok()
            .and_then(|mut ps| ps.next())
        && costs.as_str() == cost
        && let Some(last) = costs.into_inner().next_back()
        && match last.as_rule() {
            Rule::exert_cost | Rule::sacrifice_after_counters => true,
            Rule::sacrifice | Rule::discard | Rule::exile_cost => {
                matches!(
                    last.as_str(),
                    "sacrifice ~"
                        | "discard ~"
                        | "exile ~"
                        | "exile ~ from your hand"
                        | "exile ~ from your graveyard"
                )
            }
            Rule::counters_cost | Rule::selected_counter_cost => last.as_str().ends_with(" ~"),
            _ => false,
        } {
        resolved = format!("{cost}: ~ {tail}");
        &resolved
    } else if let Some((subject, body)) = text.split_once(", it ")
        && let Some(event) = subject
            .strip_prefix("when ~ ")
            .or_else(|| subject.strip_prefix("whenever ~ "))
        && matches!(
            event,
            "enters"
                | "enters the battlefield"
                | "attacks"
                | "blocks"
                | "dies"
                | "leaves the battlefield"
        )
    {
        resolved = format!("{subject}, ~ {body}");
        &resolved
    } else {
        text
    };
    // Only an immediate source can supply the pronoun in an activated
    // damage clause. Triggered clauses instead capture their event object.
    let source_relation;
    let body = text.split_once(": ").map_or(text, |(_, body)| body);
    let text = if let Some(damage) = body.strip_prefix("~ deals ")
        && let Some((amount, to)) = damage.split_once(" damage to ")
        && !amount.contains(['.', ','])
        && (to.starts_with("target ") || to.starts_with("each "))
        && !to.contains(" and ")
        && (to.ends_with(" blocking it.") || to.ends_with(" blocked by it."))
    {
        source_relation = format!("{} ~.", text.strip_suffix(" it.")?);
        source_relation.as_str()
    } else {
        text
    };
    let line = Core::parse(Rule::ability, text).ok()?.next()?;
    let mut envelope = json!({"abilityId":id,"kind":"SPELL","textSpan":span});
    if let Some(word) = anchor {
        envelope["abilityWord"] = json!(word);
    }
    let mut targets = Targets::default();

    let mut fields = line.into_inner();
    let first = fields.next()?;
    let body = match first.as_rule() {
        Rule::choose_word => {
            // The general choice instruction has no wire opcode yet. Preserve
            // its typed choice and key, gated on an explicit native binding.
            let mut choice = super::replacement::choice(first.as_str())?;
            choice.as_object_mut()?.remove("op");
            envelope["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.choice.store",
                "version":1,"params":choice}]);
            return serde_json::from_value(envelope).ok();
        }
        Rule::add_mana => {
            let mana = first.as_str().strip_prefix("add ")?.to_ascii_uppercase();
            envelope["effect"] = json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
                "params":{"mana":mana,"player":{"ref":"CONTROLLER"},"amount":1}}]);
            return serde_json::from_value(envelope).ok();
        }
        Rule::replacement => {
            super::replacement::apply(first, &mut envelope, vocab)?;
            return serde_json::from_value(envelope).ok();
        }
        Rule::static_ability => {
            super::statics::apply(first, id, &mut envelope, printed, vocab)?;
            return serde_json::from_value(envelope).ok();
        }
        Rule::casting_cost => {
            super::activated::casting_cost(first, id, &mut envelope)?;
            return serde_json::from_value(envelope).ok();
        }
        Rule::activated => super::activated::activation(first, &mut envelope)?,
        Rule::trigger => {
            targets.grave_source = first
                .clone()
                .into_inner()
                .find(|p| p.as_rule() == Rule::intervening)
                .and_then(|p| p.into_inner().next())
                .is_some_and(|p| {
                    p.as_rule() == Rule::grave_intervening
                        && !p.as_str().ends_with(" or on the battlefield")
                });
            targets.immediate_subject = super::trigger::immediate_subject(&first);
            if super::trigger::source_antecedent(&first) {
                targets.recent_permanent = Some("SELF");
            }
            let prepared_check = first.as_str().contains("if ~ isn't prepared,");
            super::trigger::apply(first, &mut envelope)?;
            targets.event = true;
            targets.event_self = targets.immediate_subject
                && (prepared_check || envelope["trigger"]["event"]["subject"]["ref"] == "SELF");
            targets.source_cast = envelope["trigger"]["event"]["kind"] == "CAST"
                && envelope["trigger"]["event"]["subject"]["ref"] == "SELF";
            targets.event_dies = envelope["trigger"]["event"]["kind"] == "DIES"
                && envelope["trigger"]["event"]["batch"] != "ONE_OR_MORE";
            targets.departure = matches!(
                envelope["trigger"]["event"]["kind"].as_str(),
                Some("DIES" | "LEAVES_BATTLEFIELD" | "SACRIFICED" | "DESTROYED")
            ) && envelope["trigger"]["event"]["subject"]["ref"] == "SELF";
            let instructions = fields.next()?;
            if fields.any(|p| p.as_rule() == Rule::trigger_limit) {
                envelope["limit"] = json!({"perTurn":1});
            }
            instructions
        }
        _ => first,
    };
    if body.as_rule() == Rule::add_mana {
        return serde_json::from_value(envelope).ok();
    }
    // CR 113.6m. An Aura can move itself as the enchanted permanent leaves the battlefield.
    if targets.event
        && !targets.departure
        && super::activated::moves_self_from_graveyard(body.as_str())
        && !names_host(&envelope["trigger"]["event"]["subject"])
    {
        envelope["functionsIn"] = json!(["GRAVEYARD"]);
    }
    // CR 608.2h. The activated source's old incarnation supplies
    // characteristics only when its own cost removed it.
    targets.spell = envelope["kind"] == "SPELL";
    if envelope["kind"] == "ACTIVATED" && body.as_str().contains("that ") {
        targets.sacrificed = super::amounts::single_sacrifice(envelope["cost"].as_array()?);
    }
    targets.departed_as_cost = envelope["kind"] == "ACTIVATED"
        && envelope["cost"].as_array().is_some_and(|costs| {
            costs.iter().any(|item| {
                item["selector"]["ref"] == "SELF"
                    && (item["cost"] == "SACRIFICE"
                        || item["cost"] == "RETURN_TO_HAND"
                        || item["cost"] == "EXILE_FROM_ZONE" && item["zone"] == "BATTLEFIELD")
            })
        });
    let whole = body
        .as_str()
        .contains(", then meld them into ")
        .then(|| body.clone());
    let effect = if body.as_rule() == Rule::cast_entry {
        vec![super::trigger::cast_entry(body, &mut envelope)?]
    } else if body.as_rule() == Rule::reversible_form {
        if targets.departed_as_cost || envelope.get("functionsIn").is_some() {
            return None;
        }
        targets.reversible_form(vocab, body, id)?
    } else if body.as_rule() == Rule::exile_grant {
        if !envelope["cost"]
            .as_array()?
            .iter()
            .any(|item| item["selector"]["ref"] == "SELF" && item["cost"] == "EXILE_FROM_ZONE")
        {
            return None;
        }
        targets.exile_grant(vocab, body)?
    } else {
        targets.sequence(vocab, body)?
    };
    if !targets.slots.is_empty() {
        super::selection::relate_slots(&mut targets.slots);
        envelope["targets"] = Value::Array(targets.slots);
    }
    envelope["effect"] = Value::Array(effect);
    if let Some(whole) = whole {
        super::wider::lift_meld_test(&whole, &mut envelope)?;
    }
    // CR 605.1a. A loyalty ability or one with a target that adds mana uses the stack.
    if envelope["kind"] == "ACTIVATED"
        && envelope["isManaAbility"].is_null()
        && (envelope["isLoyalty"] == true || envelope.get("targets").is_some())
        && envelope["effect"]
            .to_string()
            .contains("\"native.mana.add\"")
    {
        envelope["isManaAbility"] = json!(false);
    }
    super::trigger::bind_resolution_ordinal(&mut envelope, text, id)?;
    super::trigger::finish(&mut envelope, text)?;
    let result = serde_json::from_value(envelope).ok()?;
    if let AbilityAST::Activated(a) = &result
        && a.base.is_mana_ability == Some(false)
        && !super::activated::stack_production(a)
    {
        return None;
    }
    Some(result)
}

impl Targets {
    /// Compile one complete instruction sequence, including optional and modal bodies.
    pub(super) fn sequence(
        &mut self,
        vocab: &RulesVocabulary,
        body: Pair<'_, Rule>,
    ) -> Option<Vec<Value>> {
        let mut effect = Vec::new();
        let written = (body.as_str(), body.as_span().start());
        // The first step of the current sentence, and where the last clause ended.
        let mut sentence = (0, written.1);
        // CR 701.40a, 701.58a. "It" right after such an action is the permanent that the action
        // put onto the battlefield, not the subject of the event.
        let mut manifest = Manifested::default();
        let mut clauses = body.into_inner().peekable();
        while let Some(pair) = clauses.next() {
            let start = self.slots.len();
            let own_object = manifest.enter(pair.as_str(), self)?;
            let before = effect.len();
            let offset = pair.as_span().start();
            let between = sentence.1.checked_sub(written.1)..offset.checked_sub(written.1);
            if let (Some(from), Some(to)) = (between.start, between.end)
                && written.0.get(from..to).is_some_and(|gap| gap.contains('.'))
            {
                sentence.0 = before;
            }
            sentence.1 = pair.as_span().end();
            // "You may A and B" offers both. The second step can't stand outside the offer.
            if pair.as_rule() == Rule::optional
                && let Some(next) = clauses.peek()
                && let (Some(from), Some(to)) = (
                    sentence.1.checked_sub(written.1),
                    next.as_span().start().checked_sub(written.1),
                )
                && written.0.get(from..to) == Some(" and ")
                && next.as_str().split_once(' ').is_some_and(|(verb, _)| {
                    matches!(
                        verb,
                        "create" | "discard" | "draw" | "exile" | "mill" | "put" | "sacrifice"
                    )
                })
            {
                return None;
            }
            let clause_kind = if pair.as_rule() == Rule::computed {
                pair.clone().into_inner().next()?.as_rule()
            } else {
                pair.as_rule()
            };
            let text = pair.as_str();
            if !self.event && text.contains("defending player") {
                return None;
            }
            match pair.as_rule() {
                Rule::quantity_reveal => effect.push(self.counted_reveal(vocab, pair)?),
                Rule::quantity_energy | Rule::quantity_repeat | Rule::quantity_price => {
                    effect.extend(self.scaled_action(vocab, pair)?);
                }
                Rule::quantity_effect => effect.extend(self.defined_quantity(vocab, pair)?),
                Rule::untaken => self.untaken(vocab, &pair, &mut effect)?,
                rule if super::clauses::is_effect(rule) => {
                    effect.extend(self.extra_effect(vocab, pair)?);
                }
                Rule::sacrifice_link => effect.push(self.sacrifice_link(vocab, pair)?),
                Rule::chain_copy => effect.extend(self.chain_copy(vocab, pair)?),
                Rule::tally => effect.extend(self.tally(vocab, pair)?),
                Rule::bid => effect.extend(self.bid(vocab, pair)?),
                Rule::bid_unless => effect.extend(self.bid_unless(vocab, pair)?),
                Rule::first_offer => effect.push(self.first_offer(vocab, pair)?),
                Rule::player_offer => effect.push(self.player_offer(vocab, pair)?),
                Rule::optional
                | Rule::optional_redraw
                | Rule::alternative_resolution
                | Rule::event_life_payment
                | Rule::optional_pair
                | Rule::optional_payment
                | Rule::mandatory_payment
                | Rule::mandatory_reflexive
                | Rule::unless_payment
                | Rule::guarded => {
                    let replaces = pair.as_rule() == Rule::guarded && text.contains("instead");
                    let leading = text.contains(", instead ");
                    let step = self.branch(vocab, pair)?;
                    if replaces && !self.earlier.is_empty() {
                        return None;
                    }
                    let end = effect.len();
                    effect.push(step);
                    self.settle_earlier(&mut effect, end)?;
                    if replaces {
                        replace_sentence(&mut effect, sentence.0, leading)?;
                    }
                }
                Rule::pump_deals => {
                    // CR 608.2c. Use the original subject even if the
                    // boost has changed its power, type or abilities.
                    let mut parts = pair.into_inner();
                    let pump = self.instruction(vocab, parts.next()?)?;
                    let source = pump.get("effects")?.get(0)?.get("affected")?.clone();
                    source.get("ref")?;
                    if let Some(slot) = source["slot"].as_u64()
                        && self.slots.get(usize::try_from(slot).ok()?)?["max"] != 1
                    {
                        return None;
                    }
                    effect.push(pump);
                    effect.push(self.damage_payload(source, parts.peekable())?);
                }
                Rule::tap_withdraw => {
                    let objects = self.reference(pair.into_inner().next()?.as_str())?;
                    if objects.get("ref").is_none()
                        || objects["slot"]
                            .as_u64()
                            .and_then(|slot| usize::try_from(slot).ok())
                            .is_some_and(|slot| self.slots.get(slot).is_none_or(|s| s["max"] != 1))
                    {
                        return None;
                    }
                    let action = if text.starts_with("untap ") {
                        "UNTAP"
                    } else {
                        "TAP"
                    };
                    effect.push(json!({"op":"TAP_OR_UNTAP","objects":objects,"action":action}));
                    effect.push(json!({"op":"REMOVE_FROM_COMBAT","objects":objects}));
                }
                Rule::library_sequence => effect.extend(self.library(vocab, pair)?),
                Rule::blink => effect.extend(self.blink(vocab, pair)?),
                Rule::blink_optional => {
                    let body = self.blink(vocab, pair)?;
                    effect.push(json!({"op":"MAY","player":{"ref":"CONTROLLER"},"body":body}));
                }
                Rule::death_schedule => effect.push(self.death_schedule(vocab, pair)?),
                Rule::turn_schedule => effect.push(self.turn_schedule(vocab, pair)?),
                Rule::hand_pair => effect.push(self.hand_pair(pair)?),
                Rule::hand_outcome => effect.push(self.hand_outcome(vocab, pair)?),
                Rule::declared_action => effect.extend(self.declared_action(vocab, pair)?),
                Rule::opponent_action => effect.extend(self.opponent_action(vocab, pair)?),
                Rule::trial_action => effect.push(self.trial(vocab, pair)?),
                Rule::damage_passage => effect.extend(self.damage_rule(vocab, pair.as_str())?),
                Rule::copied_archive => effect.extend(self.copied_archive(pair)?),
                Rule::typed_exile => effect.push(self.typed_exile(vocab, pair)?),
                Rule::chance_action => effect.extend(self.chance(vocab, pair.as_str())?),
                Rule::scheduled_action => effect.extend(self.scheduled(vocab, pair)?),
                Rule::postponed_action => effect.push(self.postponed(vocab, pair)?),
                Rule::actor_steps => effect.extend(self.actor_steps(pair)?),
                Rule::hand_action => effect.extend(self.hand_action(vocab, pair)?),
                Rule::vote_action => effect.extend(self.vote(vocab, pair)?),
                Rule::clash_action => effect.extend(self.clash(vocab, pair)?),
                Rule::control_series => effect.extend(self.control_series(vocab, pair)?),
                Rule::shuffle_object => effect.extend(self.shuffle_object(pair)?),
                Rule::search => effect.extend(self.search(pair)?),
                Rule::library_action => {
                    let (action, n) = pair.as_str().split_once(' ')?;
                    let instance =
                        serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"action",
                    "keyword":action.to_ascii_uppercase(),"params":{"n":quantity(n)?}}))
                        .ok()?;
                    for op in fineprint_core::keywords::expand_action(&instance).ok()? {
                        effect.push(serde_json::to_value(op).ok()?);
                    }
                }
                Rule::delayed_draw => {
                    effect.push(json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                        "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":{"players":"ALL_PLAYERS"}},
                        "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]}));
                }
                Rule::delayed => {
                    let trigger = super::trigger::delay(pair.as_str())?;
                    let mut nested = Targets::default();
                    let action = pair.into_inner().next()?;
                    let body = match action.as_rule() {
                        Rule::mandatory_payment | Rule::optional_payment | Rule::unless_payment => {
                            nested.branch(vocab, action)?
                        }
                        _ => nested.instruction(vocab, action)?,
                    };
                    let mut scheduled = json!({"op":"CREATE_DELAYED_TRIGGER","oneShot":true,
                        "trigger":trigger,"effect":[body]});
                    if !nested.slots.is_empty() {
                        scheduled["targets"] = Value::Array(nested.slots);
                    }
                    effect.push(scheduled);
                }
                _ => effect.push(self.instruction(vocab, pair)?),
            }
            // Changing counters or tapped status preserves the identity of
            // the single event participant for a following instruction.
            self.immediate_subject &=
                matches!(clause_kind, Rule::put | Rule::remove | Rule::tap_object)
                    && effect
                        .last()
                        .is_some_and(|op| op["objects"]["var"] == "$triggerSubject");
            self.track_subject(start, clause_kind, text);
            if manifest.bound {
                self.declared_object = own_object;
            }
            manifest.leave(text, &effect, before)?;
            self.observed_card = None;
            self.prior_set = None;
            // CR 608.2c, 611.2c. A modifier can change the membership
            // test itself. Remember the objects *before* applying it.
            if matches!(clause_kind, Rule::pump | Rule::tap_object)
                && effect.len() == before + 1
                && let Some(next) = clauses.peek()
                && matches!(
                    next.as_rule(),
                    Rule::guarded | Rule::pump | Rule::tap_object | Rule::skip_untap | Rule::put
                )
                && [
                    "those creatures",
                    "those permanents",
                    "those artifacts",
                    "those lands",
                    "they gain ",
                    "they get ",
                    "tap them",
                    "each of them",
                ]
                .iter()
                .any(|p| next.as_str().contains(p))
                && let Some(selector) = Self::battlefield_set(&effect[before]).cloned()
            {
                let key = format!("action.cohort.{offset}");
                effect.insert(
                    before,
                    json!({"op":"REMEMBER","into":"MEMORY","key":key,"objects":selector}),
                );
                self.prior_set = Some((selector, json!({"ref":"REMEMBERED","key":key})));
            }
        }
        if let Some(at) = manifest.used.then_some(manifest.at).flatten() {
            let body = effect.split_off(at);
            effect.push(json!({"op":"FOLLOW_MOVE","bind":"$manifested","body":body}));
        }
        Some(effect)
    }
}
