// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Payments that rules offer to players outside of spells and abilities: at any time with
//! priority, and after a roll of dice (REQ-DSL-013, REQ-DSL-010).
use super::replacement::text;
use super::shared_natives::{Params, invalid, only, read};
use super::specials::{Offer, Route};
use super::*;
use crate::effects::EffectHost;
use crate::interp::EvalContext;
use fineprint_dsl::ability::{AbilityAST, CostAST, RuleKind, RuleModification};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::Zone;

/// The special action of a payment that a rule offers.
pub(super) const PAY_COST: &str = "PAY_COST";
/// The action of a `ZONE_RULE` whose players may pay `costs` at any time with priority.
const MAY_PAY: &str = "MAY_PAY";
/// The actions of a `ZONE_RULE` whose players may pay `costs` once each turn after they rolled
/// dice: to roll some of them again, and to change one result by 1.
const REROLL_DICE: &str = "REROLL_DICE";
const CHANGE_ROLL: &str = "CHANGE_ROLL";
/// The action of a resolved `ZONE_RULE` by which the next roll of its players has one die more, and
/// its controller chooses the result to ignore.
const NEXT_ROLL_IGNORES: &str = "NEXT_ROLL_IGNORES_ONE";
/// The member of a `MAY_PAY` with what is done right after a payment, without the stack.
const THEN: &str = "then";
/// The member of a `MAY_PAY` that can be paid any number of times.
const AGAIN: &str = "again";
/// The member of a `CHANGE_ROLL` that is offered for each die that is rolled, not once each turn.
const EACH_ROLL: &str = "eachRoll";
/// The delayed trigger that a payment ends. Only the engine writes it.
const DELAYED: &str = "delayedTrigger";

/// REQ-ING-008. What keeps `rule` from changing the next roll of its players.
pub(super) fn next_roll_fault(rule: &RuleModification, resolved: bool) -> Option<String> {
    if rule
        .params
        .get("action")
        .is_none_or(|a| a != NEXT_ROLL_IGNORES)
    {
        return None;
    }
    let known = |k: &String| matches!(k.as_str(), "action" | "players") || k.contains(':');
    let sound = resolved
        && rule.kind == RuleKind::ZoneRule
        && rule.cost.is_none()
        && rule.params.contains_key("players")
        && rule.params.keys().all(known);
    (!sound)
        .then(|| format!("{NEXT_ROLL_IGNORES}: a resolved ZONE_RULE with players and nothing else"))
}

/// CR 706.3. The place of the die among `results` that `who` ignores for the effect of `source`.
pub(super) fn ignored_die(
    choices: &mut ChoiceContext<'_>,
    (who, source): (PlayerId, ObjectId),
    results: &[i64],
) -> Result<usize, Interrupt> {
    let labels: Vec<String> = (results.iter().enumerate())
        .map(|(i, n)| die(i, *n))
        .collect();
    let word = text(choices, who, source, "ANCHOR_WORD", labels.clone())?;
    labels.iter().position(|l| *l == word).ok_or_else(invalid)
}

/// Under which name a payment of `player` is kept for the turn.
fn paid_key(name: &str, player: PlayerId) -> String {
    format!("turn.paid.{name}.{}", player.get())
}

fn costs_of(rule: &RuleModification) -> Option<Vec<CostAST>> {
    let costs: Vec<CostAST> = serde_json::from_value(rule.params.get("costs")?.clone()).ok()?;
    (!costs.is_empty()).then_some(costs)
}

/// The instructions that a payment carries out at once.
fn steps_of(rule: &RuleModification) -> Option<Vec<Instruction>> {
    let steps: Vec<Instruction> = serde_json::from_value(rule.params.get(THEN)?.clone()).ok()?;
    (!steps.is_empty()).then_some(steps)
}

fn name_of(rule: &RuleModification) -> Option<&str> {
    let text = rule.params.get("name")?.as_str()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
    (!text.is_empty() && text.chars().all(plain)).then_some(text)
}

/// The action of a `ZONE_RULE` of a card in a graveyard that counts as one named `name` for the
/// effects from spells with that name.
const COUNTS_AS_NAMED: &str = "COUNTS_AS_NAMED";

/// REQ-ING-008. What keeps a `COUNTS_AS_NAMED` from doing anything.
fn name_fault(rule: &RuleModification) -> Option<String> {
    let named = |v: &serde_json::Value| v.as_str().is_some_and(|n| !n.is_empty());
    let sound = rule.kind == RuleKind::ZoneRule
        && rule.cost.is_none()
        && rule.params.len() == 2
        && rule.params.get("name").is_some_and(named);
    (!sound).then(|| "COUNTS_AS_NAMED: a ZONE_RULE with a name only".into())
}

/// The action of a `ZONE_RULE` by which its own source can't be beamed up (CR 702.196b).
pub(super) const NO_BEAM: &str = "CANT_BE_BEAMED_UP";

/// The action of a `ZONE_RULE` whose player exiles the spells that their effects would counter, and
/// may play those cards without paying their mana costs.
const EXILE_NOT_COUNTER: &str = "EXILE_INSTEAD_OF_COUNTERING";
/// The action of a `ZONE_RULE` with the permanents and spells that are colorless as sources of
/// damage, whatever their colors are.
const COLORLESS_SOURCES: &str = "COLORLESS_SOURCES";

/// REQ-ING-008. What keeps a `COLORLESS_SOURCES` from doing anything.
fn colorless_fault(rule: &RuleModification) -> Option<String> {
    use fineprint_dsl::expr::ObjectSelectorAST;
    let sound = rule.kind == RuleKind::ZoneRule
        && rule.cost.is_none()
        && rule.params.len() == 2
        && rule.params.get("objects").is_some_and(|raw| {
            matches!(serde_json::from_value(raw.clone()), Ok(ObjectSelectorAST::Filter(f))
                if f.count.is_none()
                    && f.ordering.is_none()
                    && f.zones.iter().flatten().all(|z| matches!(z, Zone::Battlefield | Zone::Stack)))
        });
    (!sound).then(|| {
        "COLORLESS_SOURCES: a ZONE_RULE with a filter of permanents and spells only".into()
    })
}

/// REQ-ING-008. What keeps an offered payment from being made.
pub(super) fn offer_fault(rule: &RuleModification) -> Option<String> {
    let action = rule.params.get("action")?.as_str()?;
    if action == COUNTS_AS_NAMED {
        return name_fault(rule);
    }
    if action == NO_BEAM {
        let sound = rule.kind == RuleKind::ZoneRule
            && rule.cost.is_none()
            && rule.params.len() == 2
            && rule.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}));
        return (!sound).then(|| "CANT_BE_BEAMED_UP: a ZONE_RULE with objects SELF only".into());
    }
    if action == EXILE_NOT_COUNTER {
        let sound = rule.kind == RuleKind::ZoneRule
            && rule.cost.is_none()
            && rule.params.len() == 2
            && rule.params.get("players") == Some(&serde_json::json!({"ref":"CONTROLLER"}));
        return (!sound).then(|| {
            "EXILE_INSTEAD_OF_COUNTERING: a ZONE_RULE with players CONTROLLER only".into()
        });
    }
    if action == COLORLESS_SOURCES {
        return colorless_fault(rule);
    }
    let named = action == MAY_PAY;
    if !named && !matches!(action, REROLL_DICE | CHANGE_ROLL) {
        return None;
    }
    let each = rule.params.get(EACH_ROLL);
    let known = |k: &String| {
        matches!(k.as_str(), "action" | "players" | "costs")
            || named && matches!(k.as_str(), "name" | THEN | AGAIN)
            || action == CHANGE_ROLL && k == EACH_ROLL
    };
    let sound = rule.kind == RuleKind::ZoneRule
        && rule.cost.is_none()
        && rule.params.contains_key("players")
        && costs_of(rule).is_some()
        && (!named || name_of(rule).is_some())
        && rule.params.get(AGAIN).is_none_or(|v| *v == true)
        && (!rule.params.contains_key(THEN) || steps_of(rule).is_some())
        && each.is_none_or(|v| *v == true)
        && rule.params.keys().all(known);
    (!sound).then(|| {
        format!(
            "{action}: a ZONE_RULE with players and costs, MAY_PAY with a one-word name and \
             perhaps then (instructions) and again (true), and CHANGE_ROLL perhaps with \
             `eachRoll`: true"
        )
    })
}

impl World {
    /// CR 614.1a, 614.6. The spells of `spells` that an effect of `player` still counters. The others
    /// are exiled, which counters nothing, and the player may play those cards.
    pub(super) fn exile_instead_of_countering(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        spells: Vec<ObjectId>,
    ) -> Result<Vec<ObjectId>, Interrupt> {
        let own = |e: &&crate::layers::RuleEntry| e.action() == Some(EXILE_NOT_COUNTER);
        let source = (self.play.rules)
            .applying(RuleKind::ZoneRule, player)
            .find(own)
            .and_then(|e| e.source);
        let Some(source) = source else {
            return Ok(spells);
        };
        let step: Instruction = serde_json::from_value(serde_json::json!({
            "op":"FOLLOW_MOVE","bind":"$exiled","body":[
                {"op":"MOVE","objects":{"ref":"BOUND","var":"$spell"},"toZone":"EXILE"},
                {"op":"PLAY_PERMISSION_GRANT","objects":{"ref":"BOUND","var":"$exiled"},
                    "duration":{"kind":"PERMANENT"},"who":{"ref":"CONTROLLER"},
                    "alsoAs":"PLAY_WITHOUT_PAYING"}]}))
        .map_err(|_| invalid())?;
        let mut ctx = super::environment::context(player, source);
        let named = spells.into_iter().map(crate::interp::Referent::Object);
        ctx.bindings.insert("$spell".into(), named.collect());
        if !ctx.bindings["$spell"].is_empty() {
            self.instruction(choices, &ctx, &step)?;
        }
        Ok(Vec::new())
    }

    /// CR 201.2. Whether the card `card` in a graveyard counts as one named `name` for the effects
    /// from the spell `source`.
    pub(super) fn counts_as_named_for(&self, source: ObjectId, card: ObjectId, name: &str) -> bool {
        let Some(ZoneId::Graveyard(owner)) = self.zones.object(card).map(|o| o.zone) else {
            return false;
        };
        let stated = |rule: &RuleModification| {
            rule.kind == RuleKind::ZoneRule
                && rule
                    .params
                    .get("action")
                    .is_some_and(|a| a == COUNTS_AS_NAMED)
                && rule.params.get("name").is_some_and(|n| n == name)
        };
        let abilities = self.face(card).map_or(&[][..], |f| &f.abilities);
        abilities.iter().any(|ability| {
            matches!(ability, AbilityAST::Static(_))
                && self
                    .functioning_rules(ability, card, owner, Zone::Graveyard)
                    .iter()
                    .any(stated)
        }) && (self.play.stack.iter())
            .any(|e| e.id == source && matches!(e.kind, crate::resolve::EntryKind::Spell(_)))
            && crate::interp::InterpEnv::object(self, source)
                .is_some_and(|view| view.characteristics.names.contains(name))
    }

    /// CR 609.7. Whether a rule makes `view` a colorless source of damage.
    pub(super) fn is_colorless_source(&self, view: &crate::interp::ObjectView) -> bool {
        (self.play.rules.entries(RuleKind::ZoneRule).iter())
            .any(|e| e.action() == Some(COLORLESS_SOURCES) && self.covers(e, view))
    }

    /// `view` with the colors that it has as a source of damage.
    pub(super) fn as_damage_source(
        &self,
        mut view: crate::interp::ObjectView,
    ) -> crate::interp::ObjectView {
        if self.is_colorless_source(&view) {
            view.characteristics.colors = fineprint_dsl::card::ColorBitmask::NONE;
        }
        view
    }

    /// CR 116.2. The payments that rules offer `p` now, each with the object that it is about.
    pub(super) fn offered_payments(&self, p: PlayerId) -> Vec<(ObjectId, Route)> {
        let mut out = Vec::new();
        let mut offer = |source: ObjectId, rule: &RuleModification, effect: Option<_>| {
            let (Some(name), Some(costs)) = (name_of(rule), costs_of(rule)) else {
                return;
            };
            let delayed = rule.params.get(DELAYED).and_then(|v| v.as_u64());
            let open = match delayed {
                Some(id) => self.play.hooks.flow.delayed.holds(id),
                None => {
                    rule.params.contains_key(AGAIN) || self.payments_this_turn(source, name, p) == 0
                }
            };
            if open {
                let name = name.to_owned();
                // CR 400.7. The spell that made the offer is gone: its card stands for it.
                let shown = match self.zones.object(source) {
                    Some(_) => Some(source),
                    None => (self.lki.get(source))
                        .and_then(|old| self.zones.object_of_card(old.card()))
                        .filter(|id| {
                            (self.zones.object(*id)).is_some_and(|o| {
                                !o.face_down
                                    && !matches!(o.zone, ZoneId::Hand(_) | ZoneId::Library(_))
                            })
                        }),
                };
                // CR 608.2h. What the effect knew as it was made: its targets, its controller.
                let then = steps_of(rule).map(|steps| {
                    let known = effect.and_then(|id| self.play.hooks.flow.context_of(id));
                    let ctx = known.cloned();
                    let ctx = ctx.unwrap_or_else(|| super::environment::context(p, source));
                    Box::new((steps, ctx))
                });
                let offer = Offer {
                    name,
                    delayed,
                    source,
                    then,
                };
                out.push((
                    shown.unwrap_or(source),
                    Route::offered(PAY_COST, costs, offer),
                ));
            }
        };
        for entry in self.play.rules.applying(RuleKind::ZoneRule, p) {
            if entry.action() == Some(MAY_PAY)
                && let Some(source) = entry.source
                && !matches!(
                    self.zones.object(source).map(|o| o.zone),
                    Some(ZoneId::Hand(_) | ZoneId::Library(_))
                )
            {
                offer(source, &entry.modification, Some(entry.id));
            }
        }
        // CR 113.6. A card in the player's hand can offer it too.
        for id in self.zones.contents(ZoneId::Hand(p)) {
            let abilities = self.face(id).map_or(&[][..], |f| &f.abilities);
            for ability in abilities {
                if !matches!(ability, AbilityAST::Static(_)) {
                    continue;
                }
                for rule in self.functioning_rules(ability, id, p, Zone::Hand) {
                    let action = rule.params.get("action");
                    if rule.kind == RuleKind::ZoneRule && action.is_some_and(|a| a == MAY_PAY) {
                        offer(id, &rule, None);
                    }
                }
            }
        }
        out
    }

    /// How often `player` made the payment `name` of `source` this turn.
    pub(super) fn payments_this_turn(&self, source: ObjectId, name: &str, player: PlayerId) -> u32 {
        let key = (source, paid_key(name, player));
        self.play.used_turn.get(&key).copied().unwrap_or_default()
    }

    /// The payment `offer` of `source` has been made.
    pub(super) fn payment_made(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        p: PlayerId,
        offer: &Offer,
    ) -> Result<(), Interrupt> {
        let source = offer.source;
        if let Some(id) = offer.delayed {
            self.play.hooks.flow.delayed.cancel_number(id);
            return self.drop_spent_offers();
        }
        let uses = self
            .play
            .used_turn
            .entry((source, paid_key(&offer.name, p)));
        let uses = uses.or_default();
        *uses = uses.saturating_add(1);
        self.refresh_rules()?;
        self.refresh_statics(&[source])?;
        // CR 116.3. The payment and what it does are one special action.
        if let Some(then) = &offer.then {
            let (steps, ctx) = then.as_ref();
            for step in steps {
                self.instruction(choices, ctx, step)?;
            }
        }
        Ok(())
    }

    /// Ends the offers about delayed triggers that are no longer waiting.
    fn drop_spent_offers(&mut self) -> Result<(), Interrupt> {
        let flow = &self.play.hooks.flow;
        let spent: Vec<_> = (flow.post.rule_effects())
            .filter(|(_, e)| {
                let id = e.modification.params.get(DELAYED).and_then(|v| v.as_u64());
                id.is_some_and(|id| !flow.delayed.holds(id))
            })
            .map(|(id, _)| id)
            .collect();
        if spent.is_empty() {
            return Ok(());
        }
        self.expire_flow_with(None, spent)?;
        self.refresh_rules()
    }

    // CR 116.2d, 603.7. A delayed trigger that a player can end with a payment, for as long as it
    // hasn't triggered.
    pub(super) fn delay_unless_paid(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &Params,
    ) -> Result<(), Interrupt> {
        only(params, &["player", "costs", "trigger"])?;
        let costs: Vec<CostAST> = read(params, "costs")?;
        let trigger: Instruction = read(params, "trigger")?;
        if costs.is_empty()
            || !matches!(
                trigger,
                Instruction::CreateDelayedTrigger { one_shot: true, .. }
            )
        {
            return Err(invalid());
        }
        self.drop_spent_offers()?;
        let before = self.play.hooks.flow.delayed.newest();
        self.instruction(choices, ctx, &trigger)?;
        let after = self.play.hooks.flow.delayed.newest();
        let Some(id) = after.filter(|_| after != before) else {
            return Ok(());
        };
        let offer = serde_json::json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "duration":{"kind":"PERMANENT"},
            "effects":[{"type":"RULE","kind":"ZONE_RULE","action":MAY_PAY,"name":"delayed",
                "players":params.get("player").ok_or_else(invalid)?,"costs":costs,DELAYED:id}]});
        let offer: Instruction = serde_json::from_value(offer).map_err(|_| invalid())?;
        self.instruction(choices, ctx, &offer)
    }

    /// CR 706.3. After `who` rolled `results` with dice of `faces` faces: the offers to roll some of
    /// them again.
    pub(super) fn offer_rerolls(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        who: PlayerId,
        faces: u32,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        for source in self.paid_roll_offers(choices, who, REROLL_DICE, results)? {
            const DONE: &str = "No more dice";
            let mut left: Vec<usize> = (0..results.len()).collect();
            let mut again = Vec::new();
            // At least one die is rolled again.
            while !left.is_empty() {
                let mut labels: Vec<String> = left.iter().map(|&i| die(i, results[i])).collect();
                if !again.is_empty() {
                    labels.insert(0, DONE.to_owned());
                }
                let word = match labels.as_slice() {
                    [one] => one.clone(),
                    _ => text(choices, who, source, "ANCHOR_WORD", labels)?,
                };
                let Some(at) = left.iter().position(|&i| die(i, results[i]) == word) else {
                    break;
                };
                again.push(left.remove(at));
            }
            again.sort_unstable();
            for i in again {
                let raw = i64::try_from(self.random_below(u64::from(faces)));
                results[i] = raw.map_err(|_| invalid())? + 1;
            }
        }
        Ok(())
    }

    /// CR 614.1a. Who chooses the results to ignore in the roll that `who` makes now. The effects
    /// that say so are used up.
    pub(super) fn next_roll_choosers(
        &mut self,
        who: PlayerId,
    ) -> Result<Vec<(PlayerId, ObjectId)>, Interrupt> {
        let (mut used, mut found) = (vec![], vec![]);
        let live = self.live_rules()?;
        // The live entries have numbers of their own: the effect is found by its other facts.
        for (id, effect) in self.play.hooks.flow.post.rule_effects() {
            let own = |rule: &crate::layers::RuleEntry| {
                rule.action() == Some(NEXT_ROLL_IGNORES)
                    && (rule.source, rule.timestamp) == (effect.source, effect.timestamp)
            };
            if let Some(source) = effect.source
                && (effect.modification.params.get("action"))
                    .is_some_and(|a| a == NEXT_ROLL_IGNORES)
                && live.applying(RuleKind::ZoneRule, who).any(own)
            {
                used.push(id);
                found.push((effect.controller, source));
            }
        }
        if !used.is_empty() {
            self.expire_flow_with(None, used)?;
        }
        Ok(found)
    }

    /// CR 706.3. The offers to change one of the `results` by 1.
    pub(super) fn offer_changed_rolls(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        who: PlayerId,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        for source in self.paid_roll_offers(choices, who, CHANGE_ROLL, results)? {
            let labels: Vec<String> = (results.iter().enumerate())
                .flat_map(|(i, n)| {
                    let to = |m: i64| format!("{} becomes {m}", die(i, *n));
                    [to(n.saturating_add(1)), to(n.saturating_sub(1))]
                })
                .collect();
            let word = text(choices, who, source, "ANCHOR_WORD", labels.clone())?;
            let at = labels.iter().position(|l| *l == word).ok_or_else(invalid)?;
            let by = if at % 2 == 0 { 1 } else { -1 };
            results[at / 2] = results[at / 2].saturating_add(by);
        }
        self.offer_each_roll(choices, who, results)
    }

    /// CR 706.3. The offers that come after every die: each source can change each result once, as
    /// long as its costs are paid.
    fn offer_each_roll(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        who: PlayerId,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        let rules = self.live_rules()?;
        let offers: Vec<_> = (rules.applying(RuleKind::ZoneRule, who))
            .filter(|e| e.action() == Some(CHANGE_ROLL) && each_roll(e))
            .filter_map(|e| Some((e.source?, costs_of(&e.modification)?)))
            .collect();
        for (source, costs) in offers {
            let mut left: Vec<usize> = (0..results.len()).collect();
            while !left.is_empty() {
                let mut ctx = super::environment::context(who, source);
                if !self.pay_resolution_cost(choices, who, &costs, false, &mut ctx)? {
                    break;
                }
                let offered: Vec<(String, usize, i64)> = (left.iter())
                    .flat_map(|&i| {
                        [1, -1].map(|by| {
                            let to = results[i].saturating_add(by);
                            (format!("{} becomes {to}", die(i, results[i])), i, to)
                        })
                    })
                    .collect();
                let labels = offered.iter().map(|(label, ..)| label.clone()).collect();
                let word = text(choices, who, source, "ANCHOR_WORD", labels)?;
                let (_, i, to) = (offered.into_iter())
                    .find(|(label, ..)| *label == word)
                    .ok_or_else(invalid)?;
                results[i] = to;
                left.retain(|&other| other != i);
            }
        }
        Ok(())
    }

    /// The sources of the offers `action` that `who` pays for now, each at most once each turn.
    fn paid_roll_offers(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        who: PlayerId,
        action: &str,
        results: &[i64],
    ) -> Result<Vec<ObjectId>, Interrupt> {
        if results.is_empty() {
            return Ok(vec![]);
        }
        let rules = self.live_rules()?;
        let offers: Vec<_> = (rules.applying(RuleKind::ZoneRule, who))
            .filter(|e| e.action() == Some(action) && !each_roll(e))
            .filter_map(|e| Some((e.source?, costs_of(&e.modification)?)))
            .collect();
        let mut paid = Vec::new();
        for (source, costs) in offers {
            let key = (source, paid_key(action, who));
            if self.play.used_turn.contains_key(&key) {
                continue;
            }
            let mut ctx = super::environment::context(who, source);
            if self.pay_resolution_cost(choices, who, &costs, false, &mut ctx)? {
                self.play.used_turn.insert(key, 1);
                paid.push(source);
            }
        }
        Ok(paid)
    }
}

/// Whether the offer comes after every roll.
fn each_roll(entry: &crate::layers::RuleEntry) -> bool {
    entry.modification.params.contains_key(EACH_ROLL)
}

/// The words for the die `i` with the result `n`.
fn die(i: usize, n: i64) -> String {
    format!("Die {} ({n})", i + 1)
}
