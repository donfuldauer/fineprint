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
/// The member of a `CHANGE_ROLL` that is offered for each die that is rolled, not once each turn.
const EACH_ROLL: &str = "eachRoll";
/// The delayed trigger that a payment ends. Only the engine writes it.
const DELAYED: &str = "delayedTrigger";

/// Under which name a payment of `player` is kept for the turn.
fn paid_key(name: &str, player: PlayerId) -> String {
    format!("turn.paid.{name}.{}", player.get())
}

fn costs_of(rule: &RuleModification) -> Option<Vec<CostAST>> {
    let costs: Vec<CostAST> = serde_json::from_value(rule.params.get("costs")?.clone()).ok()?;
    (!costs.is_empty()).then_some(costs)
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

/// REQ-ING-008. What keeps an offered payment from being made.
pub(super) fn offer_fault(rule: &RuleModification) -> Option<String> {
    let action = rule.params.get("action")?.as_str()?;
    if action == COUNTS_AS_NAMED {
        return name_fault(rule);
    }
    let named = action == MAY_PAY;
    if !named && !matches!(action, REROLL_DICE | CHANGE_ROLL) {
        return None;
    }
    let each = rule.params.get(EACH_ROLL);
    let known = |k: &String| {
        matches!(k.as_str(), "action" | "players" | "costs")
            || named && k == "name"
            || action == CHANGE_ROLL && k == EACH_ROLL
    };
    let sound = rule.kind == RuleKind::ZoneRule
        && rule.cost.is_none()
        && rule.params.contains_key("players")
        && costs_of(rule).is_some()
        && (!named || name_of(rule).is_some())
        && each.is_none_or(|v| *v == true)
        && rule.params.keys().all(known);
    (!sound).then(|| {
        format!(
            "{action}: a ZONE_RULE with players and costs, MAY_PAY with a one-word name, and \
             CHANGE_ROLL perhaps with `eachRoll`: true"
        )
    })
}

impl World {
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

    /// CR 116.2. The payments that rules offer `p` now, each with the object that it is about.
    pub(super) fn offered_payments(&self, p: PlayerId) -> Vec<(ObjectId, Route)> {
        let mut out = Vec::new();
        let mut offer = |source: ObjectId, rule: &RuleModification| {
            let (Some(name), Some(costs)) = (name_of(rule), costs_of(rule)) else {
                return;
            };
            let delayed = rule.params.get(DELAYED).and_then(|v| v.as_u64());
            let open = match delayed {
                Some(id) => self.play.hooks.flow.delayed.holds(id),
                None => self.payments_this_turn(source, name, p) == 0,
            };
            if open {
                let name = name.to_owned();
                out.push((
                    source,
                    Route::offered(PAY_COST, costs, Offer { name, delayed }),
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
                offer(source, &entry.modification);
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
                        offer(id, &rule);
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
        p: PlayerId,
        source: ObjectId,
        offer: &Offer,
    ) -> Result<(), Interrupt> {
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
        self.refresh_statics(&[source])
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
