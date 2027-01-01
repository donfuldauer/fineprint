// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What some mana abilities make that only their costs, a choice or an earlier note settles, and
//! rules that change how mana is made, spent or lost (CR 106, 118, 605).

use super::*;
use crate::mana::ManaRestriction;
use fineprint_dsl::mana::ManaCostDSL;

/// The choice under which a permanent keeps the types of mana that were noted for it.
const NOTED: &str = "notedMana";
/// The parameter of a COST_INCREASE for mana abilities only.
const MANA_ABILITIES: &str = "manaAbilitiesOnly";
/// The parameter of a COST_INCREASE that is paid once for each mana symbol of that color.
const PER_SYMBOL: &str = "perOwnSymbol";
/// MANA_RULE: a player can tap permanents of others for mana to cast spells with.
const TAP_FOR_MANA: &str = "TAP_OTHERS_FOR_SPELLS";
/// MANA_RULE: mana symbols of one color can be paid with 2 life each.
const PAY_WITH_LIFE: &str = "PAY_LIFE_FOR_COLOR";
/// MANA_RULE: unspent mana that is lost costs that much life.
const LOST_COSTS_LIFE: &str = "LOST_COSTS_LIFE";

fn color_of(raw: &serde_json::Value) -> Option<Color> {
    let text = raw.as_str()?;
    Color::ALL
        .into_iter()
        .find(|c| ManaSymbol::Colored(*c).to_string() == text)
}

/// REQ-ING-008. Why play would never read a rule of this module.
pub(in crate::api::host) fn own_mana_fault(rule: &RuleModification) -> Option<String> {
    let param = |key: &str| rule.params.get(key);
    let activations = param("activationOnly").is_some_and(|v| *v == true);
    let increase = rule.kind == RuleKind::CostIncrease && rule.cost.is_some() && activations;
    if let Some(value) = param(MANA_ABILITIES)
        && (!increase || *value != true || param("nonmanaOnly").is_some())
    {
        return Some(format!(
            "{MANA_ABILITIES} is true, in a COST_INCREASE with activationOnly and a cost"
        ));
    }
    if let Some(value) = param(PER_SYMBOL)
        && (!increase || color_of(value).is_none())
    {
        return Some(format!(
            "{PER_SYMBOL} is a symbol like {{B}}, in a COST_INCREASE with activationOnly and a cost"
        ));
    }
    if rule.kind != RuleKind::ManaRule {
        return None;
    }
    let own = rule.params.keys().filter(|key| *key != "players").count();
    let sound = match param("action")?.as_str()? {
        TAP_FOR_MANA => {
            own == 2
                && param("objects").is_some_and(|raw| {
                    serde_json::from_value::<ObjectSelectorAST>(raw.clone()).is_ok()
                })
        }
        PAY_WITH_LIFE => own == 2 && param("mana").and_then(color_of).is_some(),
        LOST_COSTS_LIFE => own == 1,
        _ => return None,
    };
    (!sound || rule.cost.is_some()).then(|| {
        format!(
            "MANA_RULE {TAP_FOR_MANA} needs objects, {PAY_WITH_LIFE} needs mana with one color, \
             {LOST_COSTS_LIFE} needs nothing, and none has more but players"
        )
    })
}

/// CR 107.4. How many symbols of `costs` have the color, hybrid ones included.
fn symbols_with(costs: &[CostAST], color: Color) -> i64 {
    let of = |cost: &CostAST| match cost {
        CostAST::PayMana { mana } | CostAST::Waterbend { mana, .. } => mana
            .symbols()
            .iter()
            .filter(|s| match s {
                ManaSymbol::Colored(c)
                | ManaSymbol::GenericHybrid(_, c)
                | ManaSymbol::LifePaid(c)
                | ManaSymbol::ColorlessHybrid(c) => *c == color,
                ManaSymbol::Hybrid(a, b) | ManaSymbol::HybridLifePaid(a, b) => {
                    *a == color || *b == color
                }
                _ => false,
            })
            .count(),
        _ => 0,
    };
    i64::try_from(costs.iter().map(of).sum::<usize>()).unwrap_or(i64::MAX)
}

/// `cost` paid `n` times, if it can be written as one item.
fn times(cost: &CostAST, n: i64) -> Option<CostAST> {
    let mut out = cost.clone();
    let (CostAST::PayLife { amount: count }
    | CostAST::Sacrifice { count, .. }
    | CostAST::Discard { count, .. }
    | CostAST::TapObjects { count, .. }
    | CostAST::PayEnergy { amount: count }) = &mut out
    else {
        return None;
    };
    let ValueExpressionAST::Literal(one) = count else {
        return None;
    };
    *one = one.saturating_mul(n);
    Some(out)
}

/// Whether a symbol is mana of one of `colors`.
fn is_of(symbol: ManaSymbol, colors: &[Color]) -> bool {
    match symbol {
        ManaSymbol::Colored(c) => colors.contains(&c),
        ManaSymbol::Hybrid(a, b) => colors.contains(&a) || colors.contains(&b),
        _ => false,
    }
}

/// `a` with 2 life in its cost instead of one or more of the symbols of `colors`.
fn ways_with_life(
    a: &fineprint_dsl::ability::ActivatedAbilityAST,
    colors: &[Color],
) -> Vec<fineprint_dsl::ability::ActivatedAbilityAST> {
    let Some((at, mana)) = a.cost.iter().enumerate().find_map(|(at, item)| match item {
        CostAST::PayMana { mana } => Some((at, mana.symbols())),
        _ => None,
    }) else {
        return vec![];
    };
    let number = mana.iter().filter(|s| is_of(**s, colors)).count();
    (1..=number)
        .filter_map(|n| {
            let mut left = n;
            let mut rest = mana.to_vec();
            rest.retain(|s| {
                let taken = left > 0 && is_of(*s, colors);
                left -= usize::from(taken);
                !taken
            });
            let life = i64::try_from(n).ok()?.checked_mul(2)?;
            let mut way = a.clone();
            way.base.ability_id = format!("{}.life{n}", a.base.ability_id);
            if rest.is_empty() {
                way.cost.remove(at);
            } else {
                way.cost[at] = CostAST::PayMana {
                    mana: ManaCostDSL::new(rest).ok()?,
                };
            }
            way.cost.push(CostAST::PayLife {
                amount: fineprint_dsl::expr::ValueExpressionAST::Literal(life),
            });
            Some(way)
        })
        .collect()
}

/// Takes the symbols of `colors` out of the increases that are the same for every announcement.
fn take_for_life(stages: &mut CostStages, colors: &[Color]) -> Vec<CostAST> {
    let mut taken = vec![];
    for entry in &mut stages.increases {
        let params = &entry.modification.params;
        let varies = [
            "times",
            "perTarget",
            "perTargetBeyondFirst",
            "ifTargetMatches",
            "ifAdditional",
        ];
        if varies.iter().any(|key| params.contains_key(*key)) {
            continue;
        }
        for item in entry.modification.cost.iter_mut().flatten() {
            let CostAST::PayMana { mana } = item else {
                continue;
            };
            let (own, rest): (Vec<_>, Vec<_>) =
                mana.symbols().iter().partition(|s| is_of(**s, colors));
            if own.is_empty() {
                continue;
            }
            let rest = if rest.is_empty() {
                vec![ManaSymbol::Generic(0)]
            } else {
                rest
            };
            if let (Ok(own), Ok(rest)) = (ManaCostDSL::new(own), ManaCostDSL::new(rest)) {
                taken.push(CostAST::PayMana { mana: own });
                *mana = rest;
            }
        }
    }
    taken
}

impl World {
    /// Whether `a` announces the X of its cost and makes that much mana.
    pub(super) fn announces_paid_x(a: &ActivatedAbilityAST) -> bool {
        matches!(
            Self::own_output(a),
            Some(super::super::play::OwnOutput::Made(
                super::super::play::Made::PaidX { .. }
            ))
        )
    }

    /// CR 107.3a, 118.3. The greatest X that the mana ability can be paid with, if everything else
    /// in its cost can be.
    pub(super) fn paid_x_bound(
        &self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        costs: &[CostAST],
    ) -> u64 {
        let most = costs
            .iter()
            .map(|cost| match cost {
                CostAST::PayMana { .. } => self.mana_pool(p).len(),
                CostAST::Sacrifice {
                    selector,
                    count: ValueExpressionAST::X,
                } => cost_candidates(self, p, id, &CostAction::Sacrifice, selector).len(),
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        let most = u64::try_from(most).unwrap_or(0).min(255);
        let payable = |x: &u64| {
            super::super::play::with_paid_x(costs, *x).is_some_and(|costs| {
                costs.iter().all(|cost| match cost {
                    CostAST::PayMana { mana } => {
                        !self.mana_input_plans(p, id, name, Some(mana)).is_empty()
                    }
                    _ => true,
                }) && self.mana_cost_is_payable(p, id, name, &costs)
            })
        };
        (0..=most).rev().find(payable).unwrap_or(0)
    }

    /// CR 608.2d. The player that `p` chooses to get the mana; the default is `p`.
    pub(super) fn pick_mana_player(
        &self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
    ) -> Result<PlayerId, Interrupt> {
        let mut players = self.players();
        // The controller is the first, and so the default.
        players.sort_by_key(|q| (*q != p, *q));
        let labels = players
            .iter()
            .map(|q| format!("player.{}", q.get()))
            .collect();
        let picks = Self::payment_modes(ctx, p, id, "CR 608.2d", labels, 1)?;
        let pick = picks.first().map_or(0, |pick| *pick as usize);
        Ok(players.get(pick).copied().unwrap_or(p))
    }

    /// CR 105.4. `count` colors that `p` picks, repetitions included.
    pub(super) fn pick_colors(
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        count: u64,
    ) -> Result<Vec<crate::mana::ManaType>, Interrupt> {
        let labels = Color::ALL
            .into_iter()
            .map(|c| c.letter().to_string())
            .collect();
        let picks = Self::payment_modes(ctx, p, id, "CR 605.3b", labels, count)?;
        Ok(picks
            .into_iter()
            .filter_map(|pick| Color::ALL.get(pick as usize).copied())
            .map(crate::mana::ManaType::from_color)
            .collect())
    }

    /// The mana that was noted last for the permanent `id`.
    pub(super) fn noted_mana(&self, id: ObjectId) -> Vec<crate::mana::ManaType> {
        let noted = self.memories.get(id).and_then(|m| m.choice(NOTED));
        let Some(crate::memory::ChoiceValue::Anchor(text)) = noted else {
            return vec![];
        };
        text.split(' ')
            .filter_map(|word| {
                crate::mana::ManaType::ALL
                    .into_iter()
                    .find(|t| t.as_str() == word)
            })
            .collect()
    }

    /// CR 602.2b, 608.2h. Notes for `source` the type and amount of the mana that was spent to
    /// activate the resolving ability. Nothing is noted if no mana was spent.
    pub(in crate::api::host) fn note_spent_mana(&mut self, source: ObjectId) {
        let Some(entry) = self.play.hooks.resolving else {
            return;
        };
        let Some(history) = self.memories.get(entry).and_then(|m| m.spell_history()) else {
            return;
        };
        let mut words = vec![];
        for mana in crate::mana::ManaType::ALL {
            let spent = history
                .mana_spent
                .iter()
                .filter(|((kind, _), _)| kind == mana.as_str())
                .fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
            let spent = usize::try_from(spent.clamp(0, 4096)).unwrap_or(0);
            words.extend(std::iter::repeat_n(mana.as_str(), spent));
        }
        if words.is_empty() || self.permanents.get(source).is_none() {
            return;
        }
        let noted = crate::memory::ChoiceValue::Anchor(words.join(" "));
        self.memories
            .get_mut_or_default(source)
            .set_choice(NOTED, noted);
    }

    /// The tag of a spell that is the card `card`.
    fn card_tag(card: CardId) -> String {
        format!("spell:card:{}", card.get())
    }

    /// CR 106.6. Only for the last card that is linked to `id` under the name `link`.
    pub(super) fn only_last_linked(
        &self,
        p: PlayerId,
        id: ObjectId,
        link: &str,
    ) -> ManaRestriction {
        let ctx = self.linked_context(p, id);
        let last = ctx.linked.get(link).and_then(|list| list.last());
        let card = last.and_then(|r| match r {
            Referent::Object(object) => self.zones.object(*object).map(|o| o.card),
            Referent::Player(_) => None,
        });
        let tag = card.map(Self::card_tag);
        ManaRestriction::only_for(tag.as_deref())
    }

    /// The tag of the card of the spell `id`, if mana can ask for it.
    pub(super) fn own_card_tag(&self, id: ObjectId) -> Option<String> {
        let card = self.zones.object(id)?.card;
        self.uses_text(&["\"onlyLastLinked\""])
            .then(|| Self::card_tag(card))
    }

    /// CR 601.2f, 602.2b. What the mana ability `name` of `id` costs `p` more, except mana.
    pub(super) fn mana_ability_surcharge(
        &self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Vec<CostAST> {
        let priced = |r: &RuleModification| {
            r.params.get("activationOnly").is_some_and(|v| *v == true)
                && !r.params.contains_key("nonmanaOnly")
                && (r.cost.iter().flatten()).any(|c| !matches!(c, CostAST::PayMana { .. }))
        };
        let rules = self.play.rules.entries(RuleKind::CostIncrease);
        if !rules.iter().any(|e| priced(&e.modification)) {
            return vec![];
        }
        let req = CastRequest {
            caster: p,
            object: id,
            kind: CastKind::Ability {
                ability_id: name.to_owned(),
            },
        };
        self.applicable_stages(&req, id)
            .increases
            .into_iter()
            .filter(|e| priced(&e.modification) && !target_dependent(e))
            .flat_map(|e| e.modification.cost.into_iter().flatten())
            .filter(|c| !matches!(c, CostAST::PayMana { .. }))
            .collect()
    }

    /// CR 601.2f. Settles the parameters of this module in the increase `rule` for the activation
    /// `req`. False: it doesn't apply.
    pub(super) fn settle_activation_increase(
        &self,
        req: &CastRequest,
        rule: &mut RuleModification,
    ) -> bool {
        let CastKind::Ability { ability_id } = &req.kind else {
            return !rule.params.contains_key(MANA_ABILITIES)
                && !rule.params.contains_key(PER_SYMBOL);
        };
        let intrinsic = ability_id.starts_with("intrinsic:");
        if rule.params.contains_key(MANA_ABILITIES)
            && !intrinsic
            && self
                .activation(req.object, ability_id)
                .is_none_or(|a| a.base.is_mana_ability != Some(true))
        {
            return false;
        }
        let Some(color) = rule.params.get(PER_SYMBOL).and_then(color_of) else {
            return true;
        };
        let nodes = if intrinsic {
            vec![]
        } else {
            self.cost_nodes(req, None)
        };
        let n = symbols_with(&nodes, color);
        if n == 0 {
            return false;
        }
        let more: Option<Vec<_>> = rule.cost.iter().flatten().map(|c| times(c, n)).collect();
        rule.cost = more;
        rule.cost.is_some()
    }

    /// Whether the mana ability `a` can be activated by who doesn't control its source: it taps the
    /// source, and only the player pays the rest.
    pub(in crate::api::host) fn only_taps(a: &ActivatedAbilityAST) -> bool {
        a.cost.contains(&CostAST::TapSource)
            && a.cost.iter().all(|c| {
                matches!(
                    c,
                    CostAST::TapSource | CostAST::PayMana { .. } | CostAST::PayLife { .. }
                )
            })
    }

    /// CR 605.3a. Whether `p` may tap `id`, which another player controls, for mana.
    pub(in crate::api::host) fn may_tap_anothers(&self, p: PlayerId, id: ObjectId) -> bool {
        let mut rules = self
            .play
            .rules
            .applying(RuleKind::ManaRule, p)
            .filter(|e| e.action() == Some(TAP_FOR_MANA))
            .peekable();
        if rules.peek().is_none() || self.live_controller(id) == Some(p) {
            return false;
        }
        self.object(id)
            .is_some_and(|view| rules.any(|e| self.covers(e, &view)))
    }

    /// CR 106.6. What the mana of a permanent of another player can be spent on.
    pub(super) fn anothers_mana(&self, p: PlayerId, id: ObjectId) -> Option<ManaRestriction> {
        self.may_tap_anothers(p, id)
            .then(|| ManaRestriction::only_for(["spell"]))
    }

    /// CR 118.9, 119.4. The colors whose symbols `p` can pay with 2 life each.
    fn colors_for_life(&self, p: PlayerId) -> Vec<Color> {
        self.play
            .rules
            .applying(RuleKind::ManaRule, p)
            .filter(|e| e.action() == Some(PAY_WITH_LIFE))
            .filter_map(|e| color_of(e.modification.params.get("mana")?))
            .collect()
    }

    /// CR 119.4, 605.3a. Adds the ways to activate the mana abilities `listed` of `id` for which
    /// some of the mana is paid with life. Each is an ability of its own beside the plain one.
    pub(in crate::api::host) fn add_payments_with_life(
        &self,
        id: ObjectId,
        listed: &mut Vec<fineprint_dsl::ability::ActivatedAbilityAST>,
    ) {
        if !listed.iter().any(|a| a.base.is_mana_ability == Some(true)) {
            return;
        }
        let colors = self.live_controller(id).map(|p| self.colors_for_life(p));
        let Some(colors) = colors.filter(|colors| !colors.is_empty()) else {
            return;
        };
        let more: Vec<_> = listed
            .iter()
            .filter(|a| a.base.is_mana_ability == Some(true) && a.limits.is_none())
            .flat_map(|a| ways_with_life(a, &colors))
            .collect();
        listed.extend(more);
    }

    /// CR 601.2f. The mana that increases make `req` cost more and that its player can pay with life
    /// each: those increases that don't depend on targets, choices or a number.
    pub(in crate::api::host) fn increases_for_life(&self, req: &CastRequest) -> Vec<CostAST> {
        let colors = self.colors_for_life(req.caster);
        if colors.is_empty() {
            return vec![];
        }
        let mut stages = self.priced_stages(req, req.object);
        take_for_life(&mut stages, &colors)
    }

    /// Takes from `stages` what [`World::increases_for_life`] lists.
    pub(in crate::api::host) fn without_life_increases(
        &self,
        p: PlayerId,
        mut stages: CostStages,
    ) -> CostStages {
        let colors = self.colors_for_life(p);
        if !colors.is_empty() {
            take_for_life(&mut stages, &colors);
        }
        stages
    }

    /// `nodes` with every symbol that `p` can pay with life written as one that says so.
    pub(in crate::api::host) fn payable_with_life(
        &self,
        p: PlayerId,
        mut nodes: Vec<CostAST>,
    ) -> Vec<CostAST> {
        let colors = self.colors_for_life(p);
        if colors.is_empty() {
            return nodes;
        }
        fn change(nodes: &mut [CostAST], colors: &[Color]) {
            for node in nodes {
                match node {
                    CostAST::Composite { costs } => change(costs, colors),
                    CostAST::PayMana { mana } | CostAST::Waterbend { mana, .. } => {
                        let symbols = mana.symbols().iter().map(|s| match s {
                            ManaSymbol::Colored(c) if colors.contains(c) => {
                                ManaSymbol::LifePaid(*c)
                            }
                            ManaSymbol::Hybrid(a, b)
                                if colors.contains(a) || colors.contains(b) =>
                            {
                                ManaSymbol::HybridLifePaid(*a, *b)
                            }
                            other => *other,
                        });
                        if let Ok(new) = ManaCostDSL::new(symbols.collect()) {
                            *mana = new;
                        }
                    }
                    _ => {}
                }
            }
        }
        change(&mut nodes, &colors);
        nodes
    }

    /// CR 106.4, 119.3. How much life each of `lost` costs its player, if a rule says so.
    pub(in crate::api::host) fn lose_life_for_mana(
        &mut self,
        rules: &crate::layers::RuleSet,
        lost: BTreeMap<PlayerId, i64>,
    ) -> Result<(), Interrupt> {
        let costly = |p: PlayerId| {
            let mut rules = rules.applying(RuleKind::ManaRule, p);
            rules.any(|e| e.action() == Some(LOST_COSTS_LIFE))
        };
        let events: Vec<_> = lost
            .into_iter()
            .filter(|(p, n)| *n > 0 && costly(*p))
            .map(|(player, n)| GameEvent::LifeChange { player, delta: -n })
            .collect();
        for event in events {
            self.execute_one(event)?;
        }
        Ok(())
    }
}
