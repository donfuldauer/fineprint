// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Pay priority actions without creating a spell, activation, or cast trigger.
use super::play::{has_type, keyword};
use super::*;
use crate::actions::{ActionHost, FaceDownOrigin};
use crate::casting::{self, CostBasis, CostHost, LockedCost, ManaPart, PayOutcome, PayState};
use crate::choice::*;
use crate::effects::StateHost;
use crate::mana::{ManaSource, SpendPurpose, preview_auto_tap_with};
use crate::state::DesignationValue;
use crate::txn::Transactions;
use fineprint_dsl::ability::{AbilityAST, CostAST, KeywordInstanceAST};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::mana::ManaCostDSL;

pub(super) struct Route {
    route_kind: String,
    costs: Vec<CostAST>,
    pub(super) mega: bool,
    pub(super) end_group: Option<fineprint_base::ids::Timestamp>,
    pub(super) counters: Option<i64>,
    minimum_x: Option<u64>,
    pub(super) offer: Option<Offer>,
}

/// A payment that a rule offers: its name, and the delayed trigger that it ends.
pub(super) struct Offer {
    pub(super) name: String,
    pub(super) delayed: Option<u64>,
    /// The source of the rule, also if it is gone.
    pub(super) source: ObjectId,
    /// What the payment does at once, and what the rule knew.
    pub(super) then: Option<Box<(Vec<Instruction>, crate::interp::EvalContext)>>,
}

impl Route {
    pub(super) fn offered(route_kind: &str, costs: Vec<CostAST>, offer: Offer) -> Self {
        Self {
            route_kind: format!("{route_kind}.{}", offer.name),
            costs: flat(costs),
            mega: false,
            end_group: None,
            counters: None,
            minimum_x: None,
            offer: Some(offer),
        }
    }
    fn mana(route_kind: &str, mana: ManaCostDSL) -> Self {
        Self {
            route_kind: route_kind.into(),
            costs: vec![CostAST::PayMana { mana }],
            mega: false,
            end_group: None,
            counters: None,
            minimum_x: None,
            offer: None,
        }
    }
    fn lock(&self, x: Option<u64>, answers: &[u32]) -> Option<LockedCost> {
        let bases = super::symbols::bases(self.costs.clone(), x, &mut answers.iter());
        casting::determine_total_cost(&CostBasis::free(vec![]), &bases, &Default::default(), &[])
            .ok()
    }
    pub(super) fn origin(&self) -> FaceDownOrigin {
        match self.route_kind.as_str() {
            "MORPH" => FaceDownOrigin::Morph { has_cost: true },
            "DISGUISE" => FaceDownOrigin::Disguise { has_cost: true },
            "CLOAK" => FaceDownOrigin::Cloak {
                creature_card: true,
                has_mana_cost: true,
                instant_or_sorcery: false,
            },
            _ => FaceDownOrigin::Manifest {
                creature_card: true,
                has_mana_cost: true,
                instant_or_sorcery: false,
            },
        }
    }
}

/// The member of a PROHIBITION with the costs for which a player ignores it until end of turn.
pub(super) const IGNORE_COST: &str = "ignoreCost";
/// The member of a live rule that names the ability which is ignored.
pub(super) const IGNORED_KEY: &str = "ignoredKey";

/// The costs of [`IGNORE_COST`], if they can be paid for a special action.
pub(super) fn ignore_cost(rule: &fineprint_dsl::ability::RuleModification) -> Option<Vec<CostAST>> {
    let raw = rule.params.get(IGNORE_COST)?.clone();
    let costs = flat(serde_json::from_value(raw).ok()?);
    (!costs.is_empty() && fault_in(&costs, false).is_none()).then_some(costs)
}

/// The key under which the turn remembers that `p` ignores the ability `key`.
pub(super) fn ignored_by(key: &str, p: PlayerId) -> String {
    format!("{key}.{}", p.get())
}

/// The keywords whose cost is that of a special action, or of the cast that one allows.
const SPECIAL: [&str; 5] = ["MORPH", "DISGUISE", "SUSPEND", "PLOT", "FORETELL"];

/// `costs` item by item: all parts of a COMPOSITE are paid.
fn flat(costs: Vec<CostAST>) -> Vec<CostAST> {
    fn add(cost: CostAST, out: &mut Vec<CostAST>) {
        match cost {
            CostAST::Composite { costs } => costs.into_iter().for_each(|c| add(c, out)),
            item => out.push(item),
        }
    }
    let mut out = vec![];
    costs.into_iter().for_each(|cost| add(cost, &mut out));
    out
}

/// `costs` with the mana parts where the total cost of a spell finds them (CR 601.2f), not inside a
/// COMPOSITE. Other costs stay as they are.
pub(super) fn with_listed_mana(costs: Vec<CostAST>) -> Vec<CostAST> {
    fn has_mana(cost: &CostAST) -> bool {
        match cost {
            CostAST::Composite { costs } => costs.iter().any(has_mana),
            cost => matches!(cost, CostAST::PayMana { .. }),
        }
    }
    let nested = |c: &CostAST| matches!(c, CostAST::Composite { .. }) && has_mana(c);
    if costs.iter().any(nested) {
        flat(costs)
    } else {
        costs
    }
}

/// The cost of a keyword with a special action, item by item.
fn keyword_costs(k: &KeywordInstanceAST) -> Option<Vec<CostAST>> {
    let k = crate::keywords::normalized(k);
    let value = k.params.as_ref()?.get("cost")?;
    let costs = match serde_json::from_value::<CostAST>(value.clone()) {
        Ok(one) => vec![one],
        Err(_) => serde_json::from_value::<Vec<CostAST>>(value.clone()).ok()?,
    };
    let out = flat(costs);
    (!out.is_empty()).then_some(out)
}

/// The first of `costs` that nobody can ever pay for a special action or for a spell. `permanent`:
/// the source is on the battlefield then, so its own symbols can be paid.
fn fault_in(costs: &[CostAST], permanent: bool) -> Option<&'static str> {
    costs.iter().find_map(|cost| match cost {
        CostAST::PayOneOf { .. } => Some("PAY_ONE_OF"),
        CostAST::Loyalty { .. } => Some("LOYALTY"),
        CostAST::TapSource if !permanent => Some("TAP_SOURCE"),
        CostAST::UntapSource if !permanent => Some("UNTAP_SOURCE"),
        CostAST::ExertSource if !permanent => Some("EXERT_SOURCE"),
        _ => None,
    })
}

/// REQ-ING-008. Why the special action of `k`, printed or granted, could never be taken, or what it
/// allows could never be cast: a cost that can't be paid there. The engine offers all the others.
pub(super) fn special_fault(k: &KeywordInstanceAST) -> Option<String> {
    if !SPECIAL.contains(&k.keyword.as_str()) {
        return None;
    }
    // Its macro refuses a cost that can't be read.
    let costs = keyword_costs(k)?;
    let permanent = matches!(k.keyword.as_str(), "MORPH" | "DISGUISE");
    let cost = fault_in(&costs, permanent)?;
    Some(format!("the cost {cost} of {} can't be paid", k.keyword))
}

/// The kind of the special action that pays to ignore a static ability (CR 116.2d).
pub(super) const IGNORE: &str = "IGNORE_STATIC_EFFECT";
/// The action of the ZONE_RULE that offers it, and the parameter with the name of what is ignored.
const PAY_TO_IGNORE: &str = "PAY_TO_IGNORE";
const NAMED: &str = "named";

/// REQ-ING-008. Why nobody could ever take the special action that a PAY_TO_IGNORE rule offers.
pub(super) fn ignore_rule_fault(
    rule: &fineprint_dsl::ability::RuleModification,
    resolved: bool,
) -> Option<String> {
    if rule.params.get("action")? != PAY_TO_IGNORE {
        return None;
    }
    let name = rule.params.get(NAMED).and_then(|v| v.as_str());
    let sound = !resolved
        && rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && name.is_some_and(|name| !name.is_empty() && name.len() <= 64)
        && rule.params.contains_key("players")
        && rule.params.len() == 3
        && rule.cost.as_deref().is_some_and(|cost| {
            !cost.is_empty() && fault_in(cost, false).is_none() && !super::symbols::has_x(cost)
        });
    (!sound).then(|| {
        "ZONE_RULE PAY_TO_IGNORE: a static ability with players, a cost without X and named".into()
    })
}

/// The parameter of a cost change that is about the first card foretold in each turn.
const FIRST_EACH_TURN: &str = "firstEachTurn";

/// Under which name the foretelling of a card by `p` is remembered for the turn.
fn foretold_key(p: PlayerId) -> String {
    format!("turn.foretold.{}", p.get())
}

/// Whether the `costKeyword` of a cost change names the cost of a special action (CR 116.2).
pub(super) fn is_special_cost(name: &serde_json::Value) -> bool {
    matches!(
        name.as_str(),
        Some("UNLOCK" | "PLOT" | "MORPH" | "FORETELL" | "TURN_FACE_UP")
    )
}

/// REQ-ING-008. Why play would never read a change of the cost of a special action.
pub(super) fn special_cost_fault(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<String> {
    use fineprint_dsl::ability::RuleKind;
    use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST};
    let price = matches!(rule.kind, RuleKind::CostIncrease | RuleKind::CostReduction);
    let foretell = rule.params.get("costKeyword") == Some(&"FORETELL".into());
    let sound = price
        && rule.cost.is_none()
        && rule.params.contains_key("genericAmount")
        && rule.params.iter().all(|(key, v)| match key.as_str() {
            "costKeyword" | "players" => true,
            "genericAmount" => serde_json::from_value::<ValueExpressionAST>(v.clone()).is_ok(),
            "objects" => serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok(),
            FIRST_EACH_TURN => foretell && *v == true,
            _ => false,
        });
    (!sound).then(|| {
        "costKeyword UNLOCK, PLOT, MORPH, FORETELL or TURN_FACE_UP: a cost change with \
         genericAmount, perhaps objects, and firstEachTurn for FORETELL"
            .into()
    })
}

const COST_UP: fineprint_dsl::ability::RuleKind = fineprint_dsl::ability::RuleKind::CostIncrease;
const COST_DOWN: fineprint_dsl::ability::RuleKind = fineprint_dsl::ability::RuleKind::CostReduction;

/// `mana` with `more` generic mana, and then `off` less (CR 601.2f).
fn shifted(mana: ManaCostDSL, more: u32, mut off: u32) -> ManaCostDSL {
    use fineprint_dsl::mana::ManaSymbol;
    if (more, off) == (0, 0) {
        return mana;
    }
    let mut symbols = mana.symbols().to_vec();
    if more > 0 {
        symbols.insert(0, ManaSymbol::Generic(more));
    }
    for symbol in &mut symbols {
        if let ManaSymbol::Generic(n) = symbol {
            let less = off.min(*n);
            off -= less;
            *n -= less;
        }
    }
    ManaCostDSL::new(symbols).unwrap_or(mana)
}

impl World {
    // CR 116.2c, 611.2a, 613.7b. The resolving controller, not
    // necessarily the current controller of the source, may end this
    // group. Multiple resolutions offer independent choices.
    pub(super) fn end_routes(&self, p: PlayerId) -> impl Iterator<Item = (ObjectId, Route)> + '_ {
        use crate::layers::{Affected, EffectOrigin, LayerModification};
        self.game
            .effects()
            .iter()
            .filter_map(move |(effect, entry)| {
                let LayerModification::RemoveAbility {
                    end_cost: Some(cost),
                    ..
                } = &entry.modification
                else {
                    return None;
                };
                let id = entry.source?;
                if entry.origin != EffectOrigin::Resolved
                    || entry.controller != p
                    || !matches!(&entry.affected, Affected::Objects(ids) if ids.contains(&id))
                    || self.permanents.get(id).is_none()
                {
                    return None;
                }
                let mut route = Route::mana(&format!("END_EFFECT.{}", effect.get()), cost.clone());
                route.end_group = Some(entry.timestamp);
                Some((id, route))
            })
    }

    /// CR 116.2d. The abilities that `p` can pay to ignore, one route for each.
    pub(super) fn ignore_routes(&self, p: PlayerId) -> Vec<(ObjectId, Route)> {
        let mut routes = self.named_routes(p);
        routes.extend(self.ban_routes(p));
        routes
    }

    /// CR 116.2d. The static abilities that `p` can pay to ignore for the rest of the turn, each
    /// with the object that has it.
    fn named_routes(&self, p: PlayerId) -> Vec<(ObjectId, Route)> {
        let rules = &self.play.rules;
        let offers = rules
            .applying(fineprint_dsl::ability::RuleKind::ZoneRule, p)
            .filter(|e| e.action() == Some(PAY_TO_IGNORE));
        offers
            .filter_map(|e| {
                let id = e.source.filter(|id| self.permanents.get(*id).is_some())?;
                let name = e.modification.params.get(NAMED)?.as_str()?;
                let paid = self.play.chronicle.ignored.get(&id);
                if paid.is_some_and(|all| all.contains(&(p, name.to_owned()))) {
                    return None;
                }
                let route = Route {
                    route_kind: name.to_owned(),
                    costs: e.modification.cost.clone()?,
                    mega: false,
                    end_group: None,
                    counters: None,
                    minimum_x: None,
                    offer: None,
                };
                Some((id, route))
            })
            .collect()
    }

    /// CR 116.2d. `p` ignores the static ability of `id` with the name of `route` this turn.
    pub(super) fn ignore_named(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        route: Route,
    ) -> Result<(), Interrupt> {
        let all = self.play.chronicle.ignored.entry(id).or_default();
        all.insert((p, route.route_kind));
        self.rebuild_statics()?;
        self.refresh_rules()
    }

    // CR 116.2d. The bans that `p` can pay to ignore, one route for each.
    fn ban_routes(&self, p: PlayerId) -> Vec<(ObjectId, Route)> {
        use fineprint_dsl::ability::RuleKind;
        let mut routes: Vec<(ObjectId, Route)> = Vec::new();
        for entry in self.play.rules.applying(RuleKind::Prohibition, p) {
            let rule = &entry.modification;
            let (Some(source), Some(costs), Some(key)) = (
                entry.source,
                ignore_cost(rule),
                rule.params.get(IGNORED_KEY).and_then(|k| k.as_str()),
            ) else {
                continue;
            };
            let route_kind = format!("{IGNORE}.{key}");
            // One ability can forbid several things.
            if routes
                .iter()
                .any(|(id, r)| *id == source && r.route_kind == route_kind)
            {
                continue;
            }
            let route = Route {
                route_kind,
                costs,
                mega: false,
                end_group: None,
                counters: None,
                minimum_x: None,
                offer: None,
            };
            routes.push((source, route));
        }
        routes
    }

    /// CR 116.2d. `p` paid by `route` to ignore an ability of `id`. `false` for another route.
    pub(super) fn ignore_paid(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        route: &Route,
    ) -> Result<bool, Interrupt> {
        let key = route.route_kind.strip_prefix(IGNORE);
        let Some(key) = key.and_then(|k| k.strip_prefix('.')) else {
            return Ok(false);
        };
        self.play.used_turn.insert((id, ignored_by(key, p)), 1);
        self.refresh_rules()?;
        Ok(true)
    }

    fn action_routes(&self, p: PlayerId, id: ObjectId, kind: &str) -> Vec<Route> {
        if kind == IGNORE {
            let routes = self.ignore_routes(p).into_iter();
            return routes
                .filter_map(|(object, route)| (id == object).then_some(route))
                .collect();
        }
        if kind == "END_EFFECT" {
            return self
                .end_routes(p)
                .filter_map(|(object, route)| (id == object).then_some(route))
                .collect();
        }
        if kind == super::offers::PAY_COST {
            return (self.offered_payments(p).into_iter())
                .filter_map(|(object, route)| (id == object).then_some(route))
                .collect();
        }
        if kind == "COMPANION" && self.can_take_companion(p, id) {
            return ManaCostDSL::parse("{3}")
                .ok()
                .map(|m| Route::mana(kind, m))
                .into_iter()
                .collect();
        }
        if kind == "ROLL_PLANAR_DIE" && self.play.variants.plane == Some(id) {
            return ManaCostDSL::parse(&format!("{{{}}}", self.play.variants.rolls))
                .ok()
                .map(|m| Route::mana(kind, m))
                .into_iter()
                .collect();
        }
        let Some(face) = self.face(id) else {
            return vec![];
        };
        // CR 113.1a, 116.2. Abilities that effects give count like the printed ones.
        let wanted: &[&str] = match kind {
            "TURN_FACE_UP" => &["MORPH", "DISGUISE"],
            "FORETELL" => &["FORETELL"],
            "PLOT" => &["PLOT"],
            "SUSPEND" => &["SUSPEND"],
            _ => &[],
        };
        let granted = self.granted_keywords(id, wanted);
        if let Some(half) = crate::layouts::actions::parse_unlock_kind(kind) {
            return self
                .may_unlock(id, p, half)
                .then(|| self.special_cost(id, kind))
                .flatten()
                .map(|m| Route::mana(kind, self.changed_special(p, id, &["UNLOCK"], m)))
                .into_iter()
                .collect();
        }
        let up = kind == "TURN_FACE_UP";
        let mut routes = vec![];
        if up {
            let Some(perm) = self.permanents.get(id) else {
                return routes;
            };
            if self.live_controller(id) != Some(p)
                || !perm.status().face_down
                || self.face_down_is_instant_or_sorcery(id)
            {
                return routes;
            }
            if let Some(DesignationValue::Text(profile)) = perm.designation("faceDownProfile")
                && matches!(profile.as_str(), "MANIFEST" | "CLOAK")
                && has_type(face, "Creature")
                && let Some(mana) = &face.mana_cost
            {
                let mana = self.changed_special(p, id, &["TURN_FACE_UP"], mana.clone());
                routes.push(Route::mana(profile, mana));
            }
        } else if !self
            .zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Hand(p))
            && (kind != "PLOT" || self.plottable_top(p) != Some(id))
        {
            return routes;
        }
        for a in face.abilities.iter().chain(&granted) {
            let AbilityAST::Keyword(k) = a else {
                continue;
            };
            if !wanted.contains(&k.keyword.as_str()) {
                continue;
            }
            let Some(params) = &k.params else {
                continue;
            };
            let Some(costs) = keyword_costs(k) else {
                continue;
            };
            if kind == "FORETELL" {
                // CR 702.143a. The action costs {2}; the foretell cost is paid for the cast.
                if fault_in(&costs, false).is_none()
                    && let Ok(m) = ManaCostDSL::parse("{2}")
                {
                    let m = self.changed_special(p, id, &["FORETELL"], m);
                    routes.push(Route::mana(kind, m));
                }
                continue;
            }
            // CR 702.170a. Effects can change what the special action costs.
            let names: &[&str] = match kind {
                "PLOT" => &["PLOT"],
                "TURN_FACE_UP" if k.keyword == "MORPH" => &["TURN_FACE_UP", "MORPH"],
                "TURN_FACE_UP" => &["TURN_FACE_UP"],
                _ => &[],
            };
            let mut costs = costs;
            if !names.is_empty() {
                let zero = || ManaCostDSL::parse("{0}").ok();
                let at = costs
                    .iter()
                    .position(|c| matches!(c, CostAST::PayMana { .. }));
                let old = match at.and_then(|i| costs.get(i)) {
                    Some(CostAST::PayMana { mana }) => Some(mana.clone()),
                    _ => zero(),
                };
                if let Some(old) = old {
                    let mut mana = self.changed_special(p, id, names, old.clone());
                    if up {
                        let own = |kind| self.own_face_up_change(kind, p, id, names);
                        let (more, off) = (own(COST_UP), own(COST_DOWN));
                        mana = shifted(mana, more, off);
                    }
                    match at {
                        Some(i) => costs[i] = CostAST::PayMana { mana },
                        None if mana != old => costs.push(CostAST::PayMana { mana }),
                        None => {}
                    }
                }
            }
            let counters = if kind == "SUSPEND" {
                let Some(n) = params.get("n").and_then(|v| v.as_i64()).filter(|n| *n > 0) else {
                    continue;
                };
                let hand = fineprint_dsl::expr::Zone::Hand;
                if !(0..=1).any(|i| self.may_cast_face(&self.play.rules, p, hand, id, i))
                    || has_type(face, "Land")
                    || !(has_type(face, "Instant")
                        || keyword(face, "Flash")
                        || self.timing(p).sorcery_timing()
                        || self.timing_permission(p, id))
                {
                    continue;
                }
                Some(n)
            } else {
                None
            };
            let minimum_x = if kind == "SUSPEND"
                && params.get("counterCountFromX").is_some_and(|v| v == true)
            {
                if !super::symbols::has_x(&costs) {
                    continue;
                }
                counters.and_then(|n| u64::try_from(n).ok())
            } else {
                None
            };
            routes.push(Route {
                offer: None,
                minimum_x,
                route_kind: k.keyword.clone(),
                costs,
                end_group: None,
                mega: k.keyword == "MORPH" && params.get("megamorph").is_some_and(|v| v == true),
                counters,
            });
        }
        routes
    }

    /// The cost of the first ability `keyword` that the card `id` has or was given.
    pub(super) fn own_keyword_cost(&self, id: ObjectId, keyword: &str) -> Option<Vec<CostAST>> {
        let granted = self.granted_keywords(id, &[keyword]);
        let face = self.face(id)?;
        let mut all = face.abilities.iter().chain(&granted);
        all.find_map(|a| match a {
            AbilityAST::Keyword(k) if k.keyword == keyword => keyword_costs(k),
            _ => None,
        })
    }

    /// CR 601.2f, 709.5f. The cost `mana` of the special action of `p` with the object `id`, after
    /// the changes of the costs `names`: first the increases, then the reductions.
    fn changed_special(
        &self,
        p: PlayerId,
        id: ObjectId,
        names: &[&str],
        mana: ManaCostDSL,
    ) -> ManaCostDSL {
        let more = self.special_change(COST_UP, p, id, names);
        let off = self.special_change(COST_DOWN, p, id, names);
        shifted(mana, more, off)
    }

    /// CR 116.2b, 708.7. What the face of the face-down permanent `id` says about the cost of
    /// turning it face up. Face down it has no abilities, so the rules in force lack these.
    fn own_face_up_change(
        &self,
        kind: fineprint_dsl::ability::RuleKind,
        p: PlayerId,
        id: ObjectId,
        names: &[&str],
    ) -> u32 {
        let battlefield = fineprint_dsl::expr::Zone::Battlefield;
        let ctx = self.linked_context(p, id);
        let abilities = self.face(id).map_or(&[][..], |f| &f.abilities);
        abilities
            .iter()
            .flat_map(|a| self.functioning_rules(a, id, p, battlefield))
            .filter(|rule| {
                let text = |key: &str| rule.params.get(key).and_then(|v| v.as_str());
                let who = rule.params.get("players");
                rule.kind == kind
                    && text("costKeyword").is_some_and(|k| names.contains(&k))
                    && rule.params.get("objects") == Some(&serde_json::json!({"ref":"SELF"}))
                    && who.is_none_or(|who| {
                        *who == serde_json::json!({"ref":"CONTROLLER"})
                            || *who == serde_json::json!({"players":"ALL_PLAYERS"})
                    })
            })
            .filter_map(|rule| {
                let raw = rule.params.get("genericAmount")?.clone();
                let amount = serde_json::from_value(raw).ok()?;
                let n = crate::interp::eval_value(self, &ctx, &amount).ok()?;
                u32::try_from(n).ok()
            })
            .fold(0, u32::saturating_add)
    }

    /// How much generic mana the rules of `kind` about the costs `names` come to.
    fn special_change(
        &self,
        kind: fineprint_dsl::ability::RuleKind,
        p: PlayerId,
        id: ObjectId,
        names: &[&str],
    ) -> u32 {
        use crate::interp::InterpEnv;
        let mut sum = 0u32;
        for entry in self.play.rules.applying(kind, p) {
            let params = &entry.modification.params;
            let named = params.get("costKeyword").and_then(|k| k.as_str());
            if !named.is_some_and(|k| names.contains(&k))
                || params.contains_key(FIRST_EACH_TURN) && self.has_foretold(p)
                || params.contains_key("objects")
                    && !self
                        .object(id)
                        .is_some_and(|view| self.covers(entry, &view))
            {
                continue;
            }
            let ctx = Self::rule_context(entry);
            let n = params
                .get("genericAmount")
                .and_then(|raw| serde_json::from_value(raw.clone()).ok())
                .and_then(|v: fineprint_dsl::expr::ValueExpressionAST| {
                    crate::interp::eval_value(self, &ctx, &v).ok()
                })
                .and_then(|n| u32::try_from(n).ok());
            sum = sum.saturating_add(n.unwrap_or(0));
        }
        sum
    }

    /// CR 116.2h. Remembers for the turn that `p` foretold `card`, if a card asks.
    pub(super) fn note_foretold(&mut self, p: PlayerId, card: ObjectId) {
        if self.uses_text(&[&format!("\"{FIRST_EACH_TURN}\"")]) {
            self.play.used_turn.insert((card, foretold_key(p)), 1);
        }
    }

    /// CR 116.2h. Whether `p` has foretold a card this turn.
    fn has_foretold(&self, p: PlayerId) -> bool {
        let key = foretold_key(p);
        self.play.used_turn.keys().any(|(_, name)| *name == key)
    }

    fn special_purpose(
        &self,
        p: PlayerId,
        id: ObjectId,
        kind: &str,
        route: &Route,
    ) -> SpendPurpose {
        use crate::interp::InterpEnv;
        let mut purpose = SpendPurpose::new(["special"]);
        if kind == "TURN_FACE_UP" {
            purpose.tags.insert("special:face-up".into());
            // CR 702.37b. A megamorph cost is a morph cost.
            match route.route_kind.as_str() {
                "MORPH" => {
                    purpose.tags.insert("cost:morph".into());
                }
                "MANIFEST" => {
                    purpose.tags.insert("special:manifest-up".into());
                }
                _ => {}
            }
            if self
                .object(id)
                .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
            {
                purpose.tags.insert("special:creature-up".into());
            }
        }
        if kind == "FORETELL" {
            purpose.tags.insert("special:foretell".into());
        }
        if crate::layouts::actions::parse_unlock_kind(kind).is_some() {
            purpose.tags.insert("special:unlock".into());
        }
        self.spending_permissions(p, &mut purpose, None, None);
        purpose
    }

    pub(super) fn payable_routes(&self, p: PlayerId, id: ObjectId, kind: &str) -> Vec<Route> {
        self.action_routes(p, id, kind)
            .into_iter()
            .filter(|route| {
                let slots = super::symbols::labels(&route.costs, false);
                super::symbols::any_assignment(&slots, slots.len(), |answers| {
                    let Some(cost) = route.lock(Some(route.minimum_x.unwrap_or(0)), answers) else {
                        return false;
                    };
                    let ManaPart::Payable(m) = cost.mana() else {
                        return false;
                    };
                    let purpose = self.special_purpose(p, id, kind, route);
                    self.can_pay_special(p, id, &cost, m, &purpose)
                })
            })
            .collect()
    }

    /// Whether `p` can pay `cost`, whose mana is `m`, for a special action with `id`.
    fn can_pay_special(
        &self,
        p: PlayerId,
        id: ObjectId,
        cost: &LockedCost,
        m: &casting::ManaComponent,
        purpose: &SpendPurpose,
    ) -> bool {
        // An unsettled source counts only where a way to pay is carried out in full.
        [false, true]
            .into_iter()
            .any(|prove| self.can_pay_special_from(p, id, (cost, m), purpose, prove))
    }

    /// [`World::can_pay_special`], without the unsettled sources or, with `prove`, with them.
    fn can_pay_special_from(
        &self,
        p: PlayerId,
        id: ObjectId,
        (cost, m): (&LockedCost, &casting::ManaComponent),
        purpose: &SpendPurpose,
        prove: bool,
    ) -> bool {
        let mut board = self.clone();
        board.play.hooks.special_object = Some(id);
        if cost.life_payment() > 0 && board.pay_life(p, cost.life_payment()).is_err() {
            return false;
        }
        let mut listed = board.offer_sources(p);
        if prove {
            if !listed
                .sources
                .iter()
                .any(|s| listed.is_unsettled(&board, s))
            {
                return false;
            }
            listed = listed.all();
        }
        let sources = listed.usable(&board);
        let moves = |s: &ManaSource| self.mana_ability_uses_up_source(p, s.source, &s.ability_id);
        let pool = board.mana_pool(p).clone();
        let plans = |mana: &casting::ManaComponent, limit| {
            preview_auto_tap_with(&pool, &sources, moves, mana, purpose, limit)
        };
        let items = casting::payment_order(self, p, cost.other());
        if items.is_empty() && !prove {
            return !plans(m, 1).is_empty();
        }
        board.play.items_ahead = Some(casting::ItemsAhead::nothing());
        // CR 116.2, 601.2g, 701.67a. As in the payment, the mana comes first, also that for
        // waterbend, and what made it can still be picked. If the pool has it, the only
        // plan is to make none.
        let waterbend = casting::waterbend_mana(cost.other());
        let mut whole = *m;
        whole.add(&waterbend);
        let making = || match sources.iter().any(moves) {
            true => casting::Mana::Moves,
            false => casting::Mana::Taps,
        };
        let mut budget = casting::Budget::answering(!prove);
        if casting::outlook(&board, p, id, id, &items, making, &mut budget)
            == casting::Outlook::Hopeless
        {
            return false;
        }
        let limit = crate::mana::MAX_SOLUTIONS;
        let only = crate::keywords::creatures_pay(cost.other());
        let tappers = u64::try_from(board.waterbend_tappers(p, only).len()).unwrap_or(u64::MAX);
        let mut cut = false;
        for taps in 0..=waterbend.generic.min(tappers) {
            let mut mana = whole;
            mana.generic = mana.generic.saturating_sub(taps);
            let found = plans(&mana, limit);
            cut |= found.len() >= limit;
            for plan in found {
                let mut board = board.clone();
                let mut steps = plan.activations.iter();
                let made = steps.all(|a| board.activate_planned(p, a, &listed.answers).is_some());
                let pool = board.mana_pool(p);
                let Some(payment) = crate::mana::plan_payment(pool, m, purpose).filter(|_| made)
                else {
                    continue;
                };
                crate::mana::spend(board.mana_pool_mut(p), &payment);
                if casting::payable(&board, p, id, id, &items, &mut budget) {
                    return true;
                }
            }
        }
        // There may be more ways to make the mana than are looked at: the payment decides.
        cut && !prove
    }

    /// Pays for the special action `kind` with `id`. `None` if the payment was undone.
    pub(super) fn pay_special(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        kind: &str,
        ctx: &mut ChoiceContext<'_>,
    ) -> Result<Option<Route>, Interrupt> {
        let outer = self.play.hooks.special_object.replace(id);
        let result = self.pay_special_steps(p, id, kind, ctx);
        self.play.hooks.special_object = outer;
        result
    }

    fn pay_special_steps(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        kind: &str,
        ctx: &mut ChoiceContext<'_>,
    ) -> Result<Option<Route>, Interrupt> {
        let mut routes = self.payable_routes(p, id, kind);
        let index = if routes.len() > 1 {
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::ChooseModes,
                reason: ChoiceReason {
                    cr: if kind == "END_EFFECT" {
                        "CR 116.2c"
                    } else if kind == IGNORE {
                        "CR 116.2d"
                    } else {
                        "CR 116.2b"
                    }
                    .into(),
                    source: Some(id),
                },
                min: 1,
                max: 1,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SelectModes { modes: vec![0] },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: 1,
                    max: 1,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::ChooseModes {
                    labels: routes.iter().map(|r| r.route_kind.clone()).collect(),
                    repeats_allowed: false,
                    mode_costs: routes
                        .iter()
                        .map(|r| super::symbols::mode_label(&r.costs))
                        .collect(),
                },
            };
            let answer = ctx.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SelectModes { modes } = answer else {
                return Err(failure("expected special cost".into()));
            };
            modes[0] as usize
        } else {
            0
        };
        if index >= routes.len() {
            return Err(failure("unavailable special cost".into()));
        }
        let mut route = routes.remove(index);
        let slots = super::symbols::labels(&route.costs, false);
        let x_range = super::symbols::has_x(&route.costs).then(|| {
            (
                route.minimum_x.unwrap_or(0),
                self.x_capacity(p, &route.costs),
            )
        });
        let (answers, x) = super::symbols::ask_mana(ctx, p, id, slots, x_range, "CR 107.3d")?;
        let cost = route
            .lock(x, &answers)
            .ok_or_else(|| failure("invalid special cost".into()))?;
        let mut txn = Transactions::new(self.clone());
        let cp = txn.checkpoint();
        let purpose = casting::PaymentUse::Special(self.special_purpose(p, id, kind, &route));
        let outcome = casting::pay_locked(&mut txn, cp, ctx, p, id, &cost, purpose)?;
        *self = txn
            .into_state()
            .map_err(|e| failure(format!("payment: {e:?}")))?;
        if !matches!(outcome, PayOutcome::Committed { .. }) {
            self.play.reversed = true;
            return Ok(None);
        }
        if let Some(x) = x {
            if route.minimum_x.is_some() {
                route.counters =
                    Some(i64::try_from(x).map_err(|_| failure("invalid suspend X".into()))?);
            }
            self.memories
                .get_mut_or_default(id)
                .set_choice("X", crate::memory::ChoiceValue::Number(x as i64));
        }
        Ok(Some(route))
    }
}
