// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Payment and activation interfaces over the same world as priority and resolution.
use super::environment::context;
use super::play::{has_type, keyword};
use super::*;
use crate::actions::ActionHost;
use crate::casting::{self, *};
use crate::events::CounterTarget;
use crate::interp::{
    EvalContext, InterpEnv, ObjectView, Referent, eval_predicate_object, eval_value,
    resolve_reference, select_objects,
};
use crate::keywords::{self, MethodUse, PaymentMethod as Method, Pays};
use crate::layers::{CostStages, RuleEntry};
use crate::mana::{ManaOutput, ManaPool, ManaSource, ManaUnit, SpendPurpose};
use crate::memory::SpellHistory;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{AbilityAST, RuleKind, RuleModification, StaticEffect};
use fineprint_dsl::ability::{ActivatedAbilityAST, ActivationLimit, CostAST, EventKind, Layer};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::expr::{
    ObjectSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, Zone,
};
use fineprint_dsl::mana::{Color, ManaSymbol};

/// The most costs that are tried to find the default answer for the costs of a spell
/// ([`World::default_cost`]). Definitions are untrusted, and every answer of a cast runs the search
/// again.
pub(super) const MAX_DEFAULT_PROBES: usize = 64;

// CR 702.56a-b. The request uses distinct indices. Every repeatable
// payment therefore has its own slot. Subsequent rounds are interleaved
// in printed order so the same indices remain valid after mana is spent.
fn repeatable_payment(r: &RuleModification) -> bool {
    r.params.get("repeatable").is_some_and(|v| v == true) && r.params.contains_key("costInstance")
}
// CR 601.2b. Only independently optional costs have an additional-cost
// checkbox. Modal costs follow the mode selection and are never paid twice.
fn optional_payment(r: &RuleModification) -> bool {
    r.params.get("optional").is_none_or(|v| v != false)
        && r.params.get("allModes").is_none_or(|v| v != true)
}

/// CR 113.6b. Whether a cost rule of a card changes the cost of that card itself: a selector
/// other than SELF describes the spells it applies to once its source is on the battlefield.
pub(super) fn own_cost(r: &RuleModification) -> bool {
    r.params
        .get("objects")
        .is_none_or(|v| *v == serde_json::json!({"ref":"SELF"}))
}

pub(super) fn automatic_payments(r: &RuleModification, modes: usize) -> usize {
    if r.params.get("perExtraMode").is_some_and(|v| v == true) {
        modes.saturating_sub(1)
    } else if r.params.get("allModes").is_some_and(|v| v == true) {
        usize::from(modes > 1)
    } else if r.params.get("modeCosts").is_some_and(|v| v == true) {
        modes
    } else {
        usize::from(!optional_payment(r))
    }
}

pub(super) fn additional_at(rules: &[RuleModification], index: usize) -> Option<&RuleModification> {
    let optional = rules.iter().filter(|r| optional_payment(r));
    if let Some(rule) = optional.clone().nth(index) {
        return Some(rule);
    }
    let offset = index - optional.clone().count();
    let mut repeat = optional.filter(|r| repeatable_payment(r));
    let n = repeat.clone().count();
    if n == 0 {
        return None;
    }
    repeat.nth(offset % n)
}

#[derive(Clone, Debug)]
pub(super) struct Sacrifice {
    object: ObjectId,
    selector: ObjectSelectorAST,
    reduction: Option<fineprint_dsl::mana::ManaCostDSL>,
}

/// The most ways to announce the sacrifices of a spell that an offer looks at.
const MAX_ANNOUNCEMENTS: u32 = 512;

/// How many costs a look at a spell may still try, and what it is for.
struct Probes {
    left: usize,
    /// Whether an offer is asked for: it is made unless the cost is shown to be unpayable. The
    /// default answer names a cost only if it is shown to be payable.
    offer: bool,
}

impl Probes {
    fn offer() -> Self {
        Probes {
            left: usize::MAX,
            offer: true,
        }
    }
    fn default_answer() -> Self {
        Probes {
            left: MAX_DEFAULT_PROBES,
            offer: false,
        }
    }
}

impl Sacrifice {
    pub(super) fn object(&self) -> ObjectId {
        self.object
    }
    /// Whether it was announced for a cost item with this selector.
    pub(super) fn selects_with(&self, selector: &ObjectSelectorAST) -> bool {
        self.selector == *selector
    }
}

impl World {
    fn sacrifices_for(
        &self,
        req: &CastRequest,
        costs: &CostChoice,
    ) -> Vec<(ObjectSelectorAST, bool)> {
        let CastKind::Spell { cast_mode, .. } = &req.kind else {
            return vec![];
        };
        let mut selected = Vec::new();
        if cast_mode == "EMERGE" {
            for node in self.cost_nodes(req, costs.alternative) {
                if let CostAST::Sacrifice { selector, .. } = node {
                    selected.push((selector, true));
                }
            }
        }
        if !costs.additional.is_empty() {
            let rules = self.additional_rules(req);
            for &index in &costs.additional {
                if let Some(rule) = additional_at(&rules, index as usize)
                    && rule.params.get("keyword").is_some_and(|v| v == "OFFERING")
                    && let Some([CostAST::Sacrifice { selector, .. }]) = rule.cost.as_deref()
                {
                    selected.push((selector.clone(), false));
                }
            }
        }

        selected
    }
    pub(super) fn has_offering(&self, req: &CastRequest) -> bool {
        self.additional_rules(req).iter().any(|r|
            r.params.get("keyword").is_some_and(|v|v=="OFFERING") &&
            matches!(r.cost.as_deref(),Some([CostAST::Sacrifice{selector,..}]) if !self.eligible(req.caster,req.object,&CostAction::Sacrifice,Some(selector)).is_empty()))
    }
    fn sacrifice_pick(
        &self,
        object: ObjectId,
        selector: ObjectSelectorAST,
        emerge: bool,
    ) -> Sacrifice {
        let reduction = self.object(object).and_then(|o| {
            if emerge {
                fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{}}}", o.mana_value.max(0)))
                    .ok()
            } else {
                // CR 107.3g. X is 0 in the mana cost of a permanent.
                let cost = o.characteristics.mana_cost?;
                let fixed = cost
                    .symbols()
                    .iter()
                    .copied()
                    .filter(|s| !matches!(s, ManaSymbol::Variable(_)))
                    .collect();
                fineprint_dsl::mana::ManaCostDSL::new(fixed).ok()
            }
        });
        Sacrifice {
            object,
            selector,
            reduction,
        }
    }
    pub(super) fn announce_sacrifices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        source: ObjectId,
        costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        use crate::choice::*;
        let mut picks: Vec<Sacrifice> = vec![];
        for (selector, emerge) in self.sacrifices_for(req, costs) {
            let mut candidates =
                self.eligible(req.caster, source, &CostAction::Sacrifice, Some(&selector));
            candidates.retain(|id| !picks.iter().any(|pick| pick.object == *id));
            let Some(&first) = candidates.first() else {
                // An empty announcement: what was announced can't be paid.
                self.play.announced_sacrifices.insert(source, vec![]);
                return Ok(());
            };
            let object = if candidates.len() == 1 {
                first
            } else {
                let request = PendingChoiceRequest {
                    request_id: ctx.next_request_id(),
                    chooser: req.caster,
                    choice_type: ChoiceType::SelectObjectsFromZone,
                    reason: ChoiceReason {
                        cr: "CR 601.2b".into(),
                        source: Some(source),
                    },
                    min: 1,
                    max: 1,
                    hidden: false,
                    reveal_to: vec![],
                    default_on_timeout: ChoiceResponse::SubmitObjectSelection {
                        objects: vec![first],
                    },
                    options: ChoiceOptions::Validator(ValidatorContract {
                        min: 1,
                        max: 1,
                        rule: ValidatorRule::Payload,
                    }),
                    payload: ChoicePayload::SelectObjectsFromZone { candidates },
                };
                let answer = ctx.ask(request.clone())?;
                request.validate(&answer).map_err(failure)?;
                let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                    return Err(failure("expected sacrifice selection".into()));
                };
                objects[0]
            };
            picks.push(self.sacrifice_pick(object, selector, emerge));
        }
        if !picks.is_empty() {
            self.play.announced_sacrifices.insert(source, picks);
        }
        Ok(())
    }
    /// CR 601.2b, 601.2f. The most mana that the creature tapped for harmonize and the permanents
    /// sacrificed for emerge or offering, which are chosen with or after X, can take off.
    pub(super) fn announced_discount(
        &self,
        req: &CastRequest,
        spec: &CostSpec,
        all: &CostChoice,
    ) -> u64 {
        let tapped = spec
            .harmonize_candidates
            .iter()
            .filter_map(|&id| u64::try_from(self.object(id)?.power?).ok())
            .max()
            .unwrap_or(0);
        let sacrificed = |alternative| {
            let costs = CostChoice {
                alternative,
                ..all.clone()
            };
            self.sacrifices_for(req, &costs)
                .into_iter()
                .map(|(selector, emerge)| {
                    self.eligible(
                        req.caster,
                        req.object,
                        &CostAction::Sacrifice,
                        Some(&selector),
                    )
                    .into_iter()
                    .filter_map(|id| self.sacrifice_pick(id, selector.clone(), emerge).reduction)
                    .map(|mana| {
                        mana.symbols()
                            .iter()
                            .map(|&s| super::symbols::amount(s))
                            .fold(0, u64::saturating_add)
                    })
                    .max()
                    .unwrap_or(0)
                })
                .fold(0, u64::saturating_add)
        };
        (0..spec.alternative_costs.len().max(1))
            .map(|i| sacrificed(Some(i as u32)))
            .max()
            .unwrap_or(0)
            .saturating_add(tapped)
    }
    fn apply_sacrifice_reduction(stages: &mut CostStages, player: PlayerId, pick: &Sacrifice) {
        if let Some(mana) = pick.reduction.clone() {
            let modification = RuleModification::new(RuleKind::CostReduction);
            Self::push_reduction(stages, player, pick.object, modification, mana);
        }
    }
    /// CR 702.180a. The power of the creature tapped for harmonize reduces the total cost, so it
    /// is a reduction like any other, after additional costs and increases (CR 601.2f).
    pub(super) fn apply_harmonize_reduction(
        &self,
        stages: &mut CostStages,
        player: PlayerId,
        costs: &CostChoice,
    ) {
        if let Some(id) = costs.harmonize
            && let Some(power) = self.object(id).and_then(|o| o.power).filter(|&n| n > 0)
            && let Ok(mana) = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{power}}}"))
        {
            let modification = RuleModification::new(RuleKind::CostReduction);
            Self::push_reduction(stages, player, id, modification, mana);
        }
    }
    fn push_reduction(
        stages: &mut CostStages,
        player: PlayerId,
        source: ObjectId,
        mut modification: RuleModification,
        mana: fineprint_dsl::mana::ManaCostDSL,
    ) {
        modification.cost = Some(vec![CostAST::PayMana { mana }]);
        stages.reductions.push(crate::layers::RuleEntry {
            id: fineprint_base::ids::EffectId::new(u64::MAX - stages.reductions.len() as u64),
            controller: player,
            players: [player].into(),
            source: Some(source),
            timestamp: fineprint_base::ids::Timestamp::new(source.get()),
            modification,
        });
    }
    // CR 601.2b, 118.8a, 118.9a. Read the same generic rules emitted by keyword expansion.
    pub(super) fn cost_rules(&self, id: ObjectId, index: u32) -> Vec<RuleModification> {
        if let Some(ZoneId::Graveyard(p)) = self.zones.object(id).map(|r| r.zone)
            && self.graveyard_abilities_lost(p)
        {
            return vec![];
        }
        let Some(face) = self.face_at(id, index) else {
            return vec![];
        };
        self.face_rules(id, face)
    }

    fn face_rules(&self, id: ObjectId, face: &CardFaceDSL) -> Vec<RuleModification> {
        let rules = self.stated_rules(id, face).into_iter();
        rules.map(|(_, r)| r).collect()
    }

    /// The cost rules of the spell that casting `id` with this face and mode makes: those of its
    /// face and, for a transformed cast, the alternative cost of the front face that allows it
    /// (CR 712.8c, 712.8d).
    pub(super) fn spell_rules(
        &self,
        id: ObjectId,
        index: u32,
        mode: &str,
    ) -> Vec<RuleModification> {
        if !self.casts_transformed(id, mode) {
            return self.cost_rules(id, index);
        }
        let mut out = self.cost_rules(id, 0);
        out.retain(|r| {
            r.kind == RuleKind::AltCostGrant && r.params.get("keyword").is_some_and(|k| k == mode)
        });
        let lost = matches!(self.zones.object(id).map(|r| r.zone),
            Some(ZoneId::Graveyard(p)) if self.graveyard_abilities_lost(p));
        if let Some(face) = self.spell_face(id, index, mode).filter(|_| !lost) {
            let own = self.face_rules(id, face);
            // CR 118.9a. The back face offers no other alternative cost for this cast.
            out.extend(own.into_iter().filter(|r| r.kind != RuleKind::AltCostGrant));
        }
        out
    }

    /// The cost rules that `face` of `id` states now, each with the id of its ability.
    pub(super) fn stated_rules(
        &self,
        id: ObjectId,
        face: &CardFaceDSL,
    ) -> Vec<(String, RuleModification)> {
        let mut out = vec![];
        // CR 601.2b. A condition on the ability gates the cost change itself.
        let holds = |pred: &PredicateAST| {
            self.object(id)
                .or_else(|| self.lki(id))
                .is_some_and(|subject| {
                    let ctx = context(subject.controller.unwrap_or(subject.owner), id);
                    eval_predicate_object(self, &ctx, pred, &subject).unwrap_or(false)
                })
        };
        for a in &face.abilities {
            match a {
                AbilityAST::Keyword(k)
                    if keywords::cost_kind(&k.keyword).is_some()
                        || matches!(k.keyword.as_str(), "AFFINITY" | "MORPH" | "UNDAUNTED") =>
                {
                    // Costs are checked before proposal and again from the proposed face.
                    let player = self
                        .zones
                        .object(id)
                        .map(|o| o.controller)
                        .or_else(|| self.lki(id).map(|o| o.controller.unwrap_or(o.owner)));
                    if (k.keyword == "MAYHEM" && !self.play.discarded.contains(&id))
                        || (k.keyword == "FREERUNNING"
                            && !player.is_some_and(|p| self.play.freerunning.contains(&p)))
                    {
                        continue;
                    }
                    if let Ok(mut e) = keywords::ALL_KEYWORDS.expand(k) {
                        // CR 601.2b. Conditions on the generated ability (such
                        // as surge or spectacle) gate the cost itself.
                        e.abilities.retain(|a| {
                            a.base().condition.as_ref().is_none_or(|pred| {
                                if k.keyword == "PROWL" {
                                    return player
                                        .and_then(|p| self.play.prowl.get(&p))
                                        .is_some_and(|types| {
                                            face.subtypes.iter().any(|s| types.contains(s))
                                        });
                                }
                                holds(pred)
                            })
                        });
                        let name = &k.base.ability_id;
                        out.extend(e.rules().into_iter().map(|r| (name.clone(), r.clone())));
                    }
                }
                // CR 113.6b. An ability stated to function only on the battlefield changes
                // nothing about its own card elsewhere.
                AbilityAST::Static(a)
                    if a.base
                        .functions_in
                        .as_ref()
                        .is_none_or(|zs| zs.iter().any(|z| *z != Zone::Battlefield))
                        && a.base.condition.as_ref().is_none_or(holds) =>
                {
                    for e in &a.effects {
                        if let StaticEffect::Rule(r) = e {
                            out.push((a.base.ability_id.clone(), r.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }
    pub(super) fn keyword_cost_spec(&self, req: &CastRequest) -> CostSpec {
        let mut spec = CostSpec::default();
        if super::resolve::face_down_cast(req).is_some() {
            return spec;
        }
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return spec;
        };
        let mut repeatable = Vec::new();
        for r in self.spell_rules(req.object, *face_index, cast_mode) {
            let Some(name) = r.params.get("keyword").and_then(|v| v.as_str()) else {
                continue;
            };
            match r.kind {
                RuleKind::AltCostGrant if name == cast_mode => {
                    spec.alternative_costs.push(name.into());
                    if r.params
                        .get("tapUpToOneCreature")
                        .is_some_and(|v| v == true)
                    {
                        spec.harmonize_candidates =
                            self.method_candidates(req.caster, Method::Convoke);
                    }
                }
                RuleKind::AdditionalCostRequire
                    if !r.params.contains_key("onlyWithPermission")
                        && optional_payment(&r)
                        && own_cost(&r) =>
                {
                    spec.additional_costs.push(name.into());
                    if repeatable_payment(&r) {
                        repeatable.push(name.to_owned());
                    }
                }
                _ => {}
            }
        }
        if !repeatable.is_empty() {
            let available = self.available_pool(req.caster, None).len();
            for _ in 1..available {
                spec.additional_costs.extend(repeatable.iter().cloned());
            }
        }
        spec
    }
    /// The additional costs of a spell: first its own, then the mandatory ones other permanents
    /// impose on it.
    pub(super) fn additional_rules(&self, req: &CastRequest) -> Vec<RuleModification> {
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return vec![];
        };
        let mut out = vec![];
        if super::resolve::face_down_cast(req).is_none() {
            out = self.spell_rules(req.object, *face_index, cast_mode);
            out.retain(|r| {
                r.kind == RuleKind::AdditionalCostRequire
                    && !r.params.contains_key("onlyWithPermission")
                    && r.params.get("keyword").and_then(|v| v.as_str()).is_some()
                    && own_cost(r)
            });
        }
        out.extend(self.imposed_costs(req));
        out
    }

    /// CR 118.9d, 601.2f. The mandatory additional costs that other objects impose on this
    /// spell; their selectors read the characteristics it has on the stack (CR 712.8c).
    fn imposed_costs(&self, req: &CastRequest) -> Vec<RuleModification> {
        let imposed = |e: &RuleEntry| {
            let r = &e.modification;
            r.kind == RuleKind::AdditionalCostRequire
                && !r.params.contains_key("onlyWithPermission")
                && automatic_payments(r, 0) > 0
                && e.source != Some(req.object)
        };
        // Most games have none; look before describing the proposed spell.
        let grants = self.play.rules.cost_stages(req.caster).grants;
        if !grants.iter().any(imposed) {
            return vec![];
        }
        let moved = self.lki.get(req.object).map(|r| r.card());
        let own = moved.and_then(|card| self.zones.object_of_card(card));
        self.applicable_stages(req, req.object)
            .grants
            .into_iter()
            .filter(|e| imposed(e) && (own.is_none() || e.source != own))
            .map(|e| e.modification)
            .collect()
    }

    pub(super) fn chosen_costs(
        &self,
        req: &CastRequest,
        prop: &Proposal,
    ) -> (Option<String>, Vec<keywords::AdditionalPayment>) {
        let spec = self.keyword_cost_spec(req);
        let alt = prop
            .costs
            .alternative
            .and_then(|i| spec.alternative_costs.get(i as usize).cloned());
        let rules = self.additional_rules(req);
        let mut additional: Vec<_> = prop
            .costs
            .additional
            .iter()
            .filter_map(|&i| {
                additional_at(&rules, i as usize)?
                    .params
                    .get("keyword")?
                    .as_str()
            })
            .map(|s| keywords::AdditionalPayment {
                keyword: s.into(),
                times: 1,
            })
            .collect();
        for rule in &rules {
            let times = automatic_payments(rule, prop.modes.len());
            if times > 0
                && let Some(keyword) = rule.params.get("keyword").and_then(|v| v.as_str())
                && keywords::cost_kind(keyword).is_some()
            {
                additional.push(keywords::AdditionalPayment {
                    keyword: keyword.to_owned(),
                    times: times as u64,
                });
            }
        }
        if matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="JUMP_START") {
            additional.push(keywords::AdditionalPayment {
                keyword: "JUMP_START".into(),
                times: 1,
            });
        }
        (alt, additional)
    }
    // CR 702.51a, 702.66a, 702.126a. Recompute at payment after mana activations.
    fn method_candidates(&self, p: PlayerId, method: Method) -> Vec<ObjectId> {
        if method == Method::Delve {
            return self.zones.contents(ZoneId::Graveyard(p));
        }
        let typ = if method == Method::Convoke {
            "Creature"
        } else {
            "Artifact"
        };
        self.permanents
            .ids()
            .into_iter()
            .filter(|&id| {
                self.permanents.get(id).is_some_and(|o| {
                    self.live_controller(id) == Some(p)
                        && !o.status().tapped
                        && !o.status().phased_out
                }) && self
                    .object(id)
                    .is_some_and(|o| o.characteristics.card_types.contains(typ))
            })
            .collect()
    }
    pub(super) fn method_capacity(&self, req: &CastRequest) -> u64 {
        if !matches!(req.kind, CastKind::Spell { .. }) {
            return 0;
        }
        self.methods_for(req.caster, req.object)
            .into_iter()
            .flat_map(|(_, m)| m.eligible)
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u64
    }
    fn methods_for(&self, p: PlayerId, id: ObjectId) -> Vec<(Method, PaymentMethodOffer)> {
        let Some(f) = self.face(id) else {
            return vec![];
        };
        let grants = self.granted_methods(p, id);
        // CR 406.3a. A card in exile is turned face up before it is announced.
        let face_down = self
            .zones
            .object(id)
            .is_some_and(|o| o.face_down && o.zone != ZoneId::Exile);
        [Method::Convoke, Method::Delve, Method::Improvise]
            .into_iter()
            .filter(|m| (!face_down && keyword(f, m.keyword_id())) || grants.contains(m))
            .filter_map(|m| {
                let eligible = self.method_candidates(p, m);
                (!eligible.is_empty()).then(|| (m, keywords::method_offer(m, &eligible)))
            })
            .collect()
    }
    fn method_use(&self, method: Method, object: ObjectId) -> Result<MethodUse, PayError> {
        let mut colors = vec![];
        if method == Method::Convoke {
            let bits = self
                .object(object)
                .ok_or(PayError::Unpayable)?
                .characteristics
                .colors
                .bits();
            for (i, c) in [
                Color::White,
                Color::Blue,
                Color::Black,
                Color::Red,
                Color::Green,
            ]
            .into_iter()
            .enumerate()
            {
                if bits & (1 << i) != 0 {
                    colors.push(c);
                }
            }
        }
        Ok(MethodUse {
            object,
            colors,
            pays: Pays::Generic,
        })
    }

    // CR 702.51a. Match colored slots before generic. A dual-color creature
    // already used for one color can move if another creature covers its slot.
    // Each augmenting path visits at most five colors, irrespective of cost.
    fn assign_convoke(uses: &mut [MethodUse], color: Color, seen: &mut Vec<Color>) -> bool {
        if seen.contains(&color) {
            return false;
        }
        seen.push(color);
        for i in 0..uses.len() {
            if !uses[i].colors.contains(&color) {
                continue;
            }
            if let Pays::Color(old) = uses[i].pays
                && !Self::assign_convoke(uses, old, seen)
            {
                continue;
            }
            uses[i].pays = Pays::Color(color);
            return true;
        }
        false
    }

    pub(super) fn reveal_mana(&self, id: ObjectId, name: &str) -> Option<i64> {
        let ability = self.activation(id, name)?;
        let [fineprint_dsl::effect::Instruction::NativeEffect(n)] = ability.effect.as_slice()
        else {
            return None;
        };
        if n.id != "native.mana.reveal_top" || n.version != 1 {
            return None;
        }
        n.params.get("life")?.as_i64().filter(|&n| n >= 0)
    }
    fn reduction_steps(stages: &CostStages) -> Vec<ReductionStep> {
        stages
            .reductions
            .iter()
            .map(|r| ReductionStep {
                id: r.id,
                hybrid_halves: vec![
                    SymbolChoice::First;
                    super::symbols::labels(
                        r.modification.cost.as_deref().unwrap_or_default(),
                        true
                    )
                    .len()
                ],
            })
            .collect()
    }
    #[cfg(test)]
    pub(super) fn affordable(&self, req: &CastRequest) -> bool {
        self.affordable_with(req, 0, None)
    }
    /// Preview the same adjusted cost used at payment, with this X and only these modes, or any.
    /// In particular, a second mana cost cannot reuse the first payment's mana, and reductions
    /// apply before deciding whether a spell should appear in the priority menu.
    pub(super) fn affordable_with(&self, req: &CastRequest, x: u64, only: Option<&[u32]>) -> bool {
        let spec = self.keyword_cost_spec(req);
        let stages = self.spell_stages(req, req.object);
        let mut proposal = Proposal::default();
        proposal.costs.x = Some(x);
        let modes = self.mode_spec(req);
        let min = modes.as_ref().map_or(0, |set| set.min as usize);
        let all: Vec<u32> = match only {
            Some(only) => only.to_vec(),
            None => (0u32..)
                .take(modes.as_ref().map_or(0, |set| set.labels.len()))
                .collect(),
        };
        let n = all.len();
        if min > n {
            return false;
        }
        let mut picks: Vec<usize> = (0..min).collect();
        // A mode carrying a cost cannot be represented by an empty selection.
        // Probe each minimum-sized subset, bounded as in the announcement solver.
        for _ in 0..4096 {
            proposal.modes = picks.iter().map(|&i| all[i]).collect();
            for i in 0..spec.alternative_costs.len().max(1) {
                proposal.costs.alternative =
                    (!spec.alternative_costs.is_empty()).then_some(i as u32);
                for harmonize in
                    std::iter::once(None).chain(spec.harmonize_candidates.iter().copied().map(Some))
                {
                    proposal.costs.harmonize = harmonize;
                    let mut probes = Probes::offer();
                    if self.payable(req, &stages, &mut proposal, &spec, &mut probes) {
                        return true;
                    }
                }
            }
            let Some(i) = (0..min).rev().find(|&i| picks[i] < n - min + i) else {
                break;
            };
            picks[i] += 1;
            for j in i + 1..min {
                picks[j] = picks[j - 1] + 1;
            }
        }
        false
    }
    /// The default answer for the costs of `req`, whose question lists `spec` (REQ-CAST-001). A
    /// cast mode that lists alternative costs can only be cast for one of them (CR 601.2b,
    /// 118.9b), so the default names the first that can be paid, with the first harmonize creature
    /// it needs, if any (CR 702.180a). If none is found, it names the first one.
    ///
    /// `self` is the state with the spell on the stack, in which its total cost is determined
    /// (CR 601.2a, 601.2f): the spell no longer counts in the zone that it left. The state doesn't
    /// change, and nothing is random.
    pub(super) fn default_cost(
        &self,
        req: &CastRequest,
        modes: &[u32],
        spec: &CostSpec,
    ) -> Option<(u32, Option<ObjectId>)> {
        let first = (!spec.alternative_costs.is_empty()).then_some((0, None));
        if spec.alternative_costs.len() < 2 && spec.harmonize_candidates.is_empty() {
            return first;
        }
        first?;
        let stages = self.spell_stages(req, req.object);
        let mut proposal = Proposal {
            modes: modes.to_vec(),
            ..Proposal::default()
        };
        proposal.costs.x = spec.x_range.map(|(low, _)| low);
        let creatures = spec.harmonize_candidates.iter().copied().map(Some);
        let mut probes = Probes::default_answer();
        let choices = (0u32..).take(spec.alternative_costs.len()).flat_map(|i| {
            std::iter::once(None)
                .chain(creatures.clone())
                .map(move |h| (i, h))
        });
        // Each choice takes at least one probe.
        for (i, harmonize) in choices.take(MAX_DEFAULT_PROBES) {
            proposal.costs.alternative = Some(i);
            proposal.costs.harmonize = harmonize;
            if self.payable(req, &stages, &mut proposal, spec, &mut probes) {
                return Some((i, harmonize));
            }
        }
        first
    }

    /// Whether the costs of `proposal` can be paid, with a sacrifice that reduces them if they
    /// need one. Takes one of `probes` for each cost that it looks at and none if none is left. What
    /// it answers if it can't tell depends on what `probes` are for.
    fn payable(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        spec: &CostSpec,
        probes: &mut Probes,
    ) -> bool {
        let Some(left) = probes.left.checked_sub(1) else {
            return probes.offer;
        };
        probes.left = left;
        // CR 702.119a. Emerge is never paid without a sacrifice that takes mana off.
        let announced = self.sacrifices_for(req, &proposal.costs);
        announced.is_empty() && self.affordable_proposal(req, stages, proposal, probes.offer)
            || self.affordable_sacrifice(req, stages, proposal, spec, probes)
    }

    /// The `{n}` of a cost change stated as `genericAmount`, or as `genericPerOpponent` for each
    /// opponent still in the game, if positive (CR 601.2f, 702.125a, 702.125b).
    fn generic_cost(&self, ctx: &EvalContext, rule: &RuleModification) -> Option<Vec<CostAST>> {
        let n = if let Some(raw) = rule.params.get("genericAmount") {
            eval_value(self, ctx, &serde_json::from_value(raw.clone()).ok()?).ok()?
        } else {
            let per = rule.params.get("genericPerOpponent")?.as_i64()?;
            let opponents = resolve_reference(self, ctx, &ReferenceAST::EachOpponent).ok()?;
            per.checked_mul(i64::try_from(opponents.items.len()).ok()?)?
        };
        if n <= 0 {
            return None;
        }
        let mana = fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{n}}}")).ok()?;
        Some(vec![CostAST::PayMana { mana }])
    }

    /// `object` as the spell `player` would cast from it with this face and mode: the live
    /// object once it is on the stack, otherwise what it will become there (CR 601.3b, 708.2a).
    pub(super) fn proposed_view(
        &self,
        player: PlayerId,
        object: ObjectId,
        face_index: u32,
        mode: &str,
    ) -> Option<ObjectView> {
        let id = match self.zones.object(object) {
            Some(_) => object,
            None => self
                .zones
                .object_of_card(self.lki.get(object).map(|r| r.card())?)?,
        };
        if self.zones.object(id)?.zone == ZoneId::Stack {
            return self.object(id);
        }
        let mut view = self.interp_env().object_with(id, |board| {
            let mut value = board.live_value(id)?;
            let c = &mut value.characteristics;
            if matches!(mode, "MORPH" | "DISGUISE") {
                *c = crate::layouts::FaceDownProfile::default_2_2()
                    .characteristics()
                    .clone();
            } else if face_index != 0 {
                let face = self.spell_face(id, face_index, mode)?;
                *c = crate::objects::Characteristics::from_face(face, self.vocabulary).ok()?;
                // CR 202.3b. The mana value comes from the front face, or is 0 for a copy.
                let card = self.zones.object(id)?.card;
                value.mana_value_provenance = super::mana_value_source(
                    self.defs.get(&card)?,
                    ZoneKind::Stack,
                    true,
                    None,
                    self.events.markers().is_copy(card),
                );
            }
            // The same changes as `cost_layer` makes to the spell.
            if matches!(mode, "BESTOW" | "IMPENDING") {
                c.card_types.remove("Creature");
            }
            if mode == "BESTOW" {
                c.card_types.insert("Enchantment".into());
                c.subtypes = ["Aura".into()].into();
            }
            Some(value)
        })?;
        view.zone = Zone::Stack;
        view.controller = Some(player);
        Some(view)
    }

    /// Whether the entry's optional `"objects"` selector admits `subject` as it is described
    /// (R12: a malformed selector admits nothing).
    pub(super) fn covers(&self, entry: &RuleEntry, subject: &ObjectView) -> bool {
        let Some(raw) = entry.modification.params.get("objects") else {
            return true;
        };
        // The targets and variables of a resolved effect exist only while it resolves.
        if let Some(named) = Self::names_bound(entry, "objects", subject.id) {
            return named;
        }
        let ctx = Self::rule_context(entry);
        match serde_json::from_value(raw.clone()) {
            Ok(ObjectSelectorAST::Ref(r)) => resolve_reference(self, &ctx, &r)
                .is_ok_and(|found| found.items.contains(&Referent::Object(subject.id))),
            Ok(ObjectSelectorAST::Filter(f)) => {
                f.count.is_none()
                    && f.zones
                        .as_deref()
                        .unwrap_or(&[Zone::Battlefield])
                        .contains(&subject.zone)
                    && f.predicate.as_deref().is_none_or(|p| {
                        eval_predicate_object(self, &ctx, p, subject).unwrap_or(false)
                    })
            }
            _ => false,
        }
    }

    /// CR 601.2f, 602.2b. The cost effects in force that apply to this spell or ability, with
    /// every `genericAmount` turned into the mana it stands for.
    fn applicable_stages(&self, req: &CastRequest, source: ObjectId) -> CostStages {
        let mut stages = self.play.rules.cost_stages(req.caster);
        let CostStages {
            grants,
            increases,
            reductions,
            total_effects,
        } = &mut stages;
        let mut lists = [grants, increases, reductions, total_effects];
        let mut subject = None;
        if lists.iter().any(|l| {
            l.iter()
                .any(|e| e.modification.params.contains_key("objects"))
        }) {
            subject = match &req.kind {
                CastKind::Spell {
                    face_index,
                    cast_mode,
                } => self.proposed_view(req.caster, source, *face_index, cast_mode),
                CastKind::Ability { .. } => self.object(source).or_else(|| self.lki(source)),
            };
        }
        for list in &mut lists {
            list.retain_mut(|entry| {
                // A bound card keeps the change once it is on the stack as a new object.
                if entry.modification.params.contains_key("objects")
                    && Self::names_bound(entry, "objects", req.object) != Some(true)
                    && !subject.as_ref().is_some_and(|s| self.covers(entry, s))
                {
                    return false;
                }
                if entry.modification.cost.is_none()
                    && entry.modification.params.contains_key("genericAmount")
                {
                    let mut ctx = EvalContext::new(entry.controller);
                    ctx.source = entry.source;
                    entry.modification.cost = self.generic_cost(&ctx, &entry.modification);
                    return entry.modification.cost.is_some();
                }
                true
            });
        }
        stages
    }

    // CR 702.41a-b, 601.2f. Compute after placement for the locked cost and
    // separately for the menu preview. Each instance is a distinct reduction.
    pub(super) fn spell_stages(&self, req: &CastRequest, source: ObjectId) -> CostStages {
        use fineprint_base::ids::{EffectId, Timestamp};
        let mut stages = self.applicable_stages(req, source);
        if super::resolve::face_down_cast(req).is_some() {
            return stages;
        }
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return stages;
        };
        for mut modification in self.spell_rules(req.object, *face_index, cast_mode) {
            let list = match modification.kind {
                RuleKind::CostReduction => &mut stages.reductions,
                RuleKind::CostIncrease => &mut stages.increases,
                _ => continue,
            };
            // CR 113.6b: a selector other than the spell itself describes what the ability does
            // once its source is on the battlefield, not a change to the source's own cost.
            if modification.cost.is_some() || !own_cost(&modification) {
                continue;
            }
            let Some(cost) = self.generic_cost(&context(req.caster, source), &modification) else {
                continue;
            };
            modification.cost = Some(cost);
            list.push(RuleEntry {
                id: EffectId::new(u64::MAX - list.len() as u64),
                controller: req.caster,
                players: [req.caster].into(),
                source: Some(source),
                timestamp: Timestamp::new(source.get()),
                modification,
            });
        }
        if let Some(picks) = self.play.announced_sacrifices.get(&source) {
            for pick in picks {
                Self::apply_sacrifice_reduction(&mut stages, req.caster, pick);
            }
        }
        stages
    }
    fn affordable_sacrifice(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &Proposal,
        spec: &CostSpec,
        probes: &mut Probes,
    ) -> bool {
        let emerge = matches!(&req.kind,CastKind::Spell{cast_mode,..} if cast_mode=="EMERGE");
        let offering = spec
            .additional_costs
            .iter()
            .enumerate()
            // The default answer names no additional cost.
            .filter(|_| probes.offer)
            .filter_map(|(i, key)| (key == "OFFERING").then_some(Some(i as u32)));
        // CR 118.11. An announced permanent that an effect keeps can pay another item too. That is
        // enough for an offer, but doesn't show that the cost can be paid.
        let may_stay = probes.offer && self.cost_effects_may_be_replaced();
        let mut looked_at = 0;
        for index in emerge.then_some(None).into_iter().chain(offering) {
            let mut probe = proposal.clone();
            probe.costs.additional.extend(index);
            let wanted = self.sacrifices_for(req, &probe.costs);
            if wanted.is_empty() {
                continue;
            }
            let candidates: Vec<Vec<ObjectId>> = wanted
                .iter()
                .map(|(selector, _)| {
                    let action = CostAction::Sacrifice;
                    self.eligible(req.caster, req.object, &action, Some(selector))
                })
                .collect();
            // CR 601.2b, 601.2f. Each announced permanent takes off its own mana, and it is the
            // one that its item sacrifices: another item, also another announced one, needs
            // another permanent.
            let mut open: Vec<Vec<ObjectId>> = vec![Vec::new()];
            while let Some(ids) = open.pop() {
                if !ids.is_empty() {
                    let rest = probes.left.checked_sub(1);
                    let Some(rest) = rest.filter(|_| looked_at < MAX_ANNOUNCEMENTS) else {
                        // Too many ways to look at: the announcement or the payment decides.
                        return probes.offer;
                    };
                    probes.left = rest;
                    looked_at += 1;
                }
                if let Some(next) = candidates.get(ids.len()) {
                    let free = next.iter().rev().filter(|id| !ids.contains(id));
                    open.extend(free.map(|&id| [&ids[..], &[id]].concat()));
                    continue;
                }
                let picks: Vec<Sacrifice> = wanted
                    .iter()
                    .zip(ids)
                    .map(|((selector, by_value), id)| {
                        self.sacrifice_pick(id, selector.clone(), *by_value)
                    })
                    .collect();
                let mut adjusted = stages.clone();
                for pick in &picks {
                    Self::apply_sacrifice_reduction(&mut adjusted, req.caster, pick);
                }
                let mut announced = self.clone();
                if !may_stay {
                    announced
                        .play
                        .announced_sacrifices
                        .insert(req.object, picks);
                }
                if announced.affordable_proposal(req, &adjusted, &mut probe, probes.offer) {
                    return true;
                }
            }
        }
        false
    }
    fn affordable_proposal(
        &self,
        req: &CastRequest,
        stages: &CostStages,
        proposal: &mut Proposal,
        offer: bool,
    ) -> bool {
        let mut stages = stages.clone();
        self.apply_harmonize_reduction(&mut stages, req.caster, &proposal.costs);
        let stages = &stages;
        let mut slots = self.symbol_slots(req, &proposal.modes, &proposal.costs);
        let n = slots.len();
        slots.extend(super::symbols::reduction_labels(stages));
        let mut order = Self::reduction_steps(stages);
        super::symbols::any_assignment(&slots, n, |answers| {
            proposal.costs.symbol_options = answers[..n].to_vec();
            super::symbols::set_halves(&mut order, &answers[n..]);
            let (base, extra) = self.announced_bases(req, proposal);
            determine_total_cost(&base, &extra, stages, &order)
                .is_ok_and(|total| self.can_pay_total(req, proposal, &total, offer))
        })
    }

    /// The own `{T}` and `{Q}` of the ability `req` activates (CR 107.5, 107.6).
    pub(super) fn request_symbols(&self, req: &CastRequest) -> Option<OwnSymbols> {
        let CastKind::Ability { ability_id } = &req.kind else {
            return None;
        };
        let cost = self.activation(req.object, ability_id)?.cost;
        Some(OwnSymbols::of(req.object, &cost))
    }

    /// A scratch board on which the costs of `req` are looked at.
    fn previewing(&self, req: &CastRequest) -> World {
        let mut scratch = self.clone();
        scratch.play.own_symbols = self.request_symbols(req);
        scratch.play.items_ahead = Some(ItemsAhead::nothing());
        scratch.play.previewed = Some(std::sync::Arc::new(req.clone()));
        if let CastKind::Ability { ability_id } = &req.kind {
            // CR 602.2b. The ability can leave its source while the cost is paid.
            scratch.play.activating = self.activation_with_key(req.object, ability_id);
        }
        scratch
    }

    /// The board on which the other items of `total` are paid: the mana of `plan` is made and
    /// `remaining` paid with it, after what `selected` paid (CR 601.2g, 601.2h). `None` if that
    /// can't be done. A tapped artifact can be sacrificed afterwards, but never tapped again.
    #[allow(
        clippy::too_many_arguments,
        reason = "one way to pay the mana, as the search for it has it"
    )]
    fn board_with_mana(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        purpose: &SpendPurpose,
        plan: &crate::mana::AutoTapSolution,
        selected: &[(Method, ObjectId)],
        remaining: &ManaComponent,
    ) -> Option<(World, CastRequest)> {
        let player = req.caster;
        let mut scratch = self.previewing(req);
        let mut request = req.clone();
        // CR 601.2a. The spell itself can't pay. For the default answer it is on the stack already, and
        // the object that it was is gone.
        if matches!(req.kind, CastKind::Spell { .. })
            && self.zones.object(req.object).is_some()
            && total.other().iter().any(|item| {
                matches!(
                    item,
                    CostAST::Discard { .. }
                        | CostAST::Reveal { .. }
                        | CostAST::ExileFromZone { .. }
                )
            })
        {
            request.object = scratch.put_on_stack(req);
        }
        if let CastKind::Spell { cast_mode, .. } = &req.kind
            && cast_mode == "SNEAK"
        {
            scratch.play.sneak.insert(request.object, None);
        }
        if let Some(picks) = scratch.play.announced_sacrifices.remove(&req.object) {
            scratch
                .play
                .announced_sacrifices
                .insert(request.object, picks);
        }
        if let Some(id) = proposal.costs.harmonize {
            scratch.permanents.set_tapped(id, true).ok()?;
        }
        for a in &plan.activations {
            scratch
                .activate_mana_ability(player, a.source, &a.ability_id)
                .ok()?;
        }
        for &(method, id) in selected {
            let action = if method == Method::Delve {
                CostAction::Exile {
                    zone: Zone::Graveyard,
                }
            } else {
                CostAction::Tap
            };
            scratch.apply(player, request.object, &action, &[id]).ok()?;
        }
        let payment = crate::mana::plan_payment(scratch.mana_pool(player), remaining, purpose)?;
        scratch.pay_life(player, total.life_payment()).ok()?;
        crate::mana::spend(scratch.mana_pool_mut(player), &payment);
        Some((scratch, request))
    }

    /// Whether `total` can be paid, with whatever mana abilities the player activates first. If the
    /// search reaches a limit, the answer is `offer`: what may be payable is offered, but only what
    /// is shown to be payable becomes a default answer.
    fn can_pay_total(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        offer: bool,
    ) -> bool {
        self.can_pay_as_it_is(req, proposal, total, offer)
            || self
                .with_source_tapped_for_mana(req, total)
                .is_some_and(|board| board.can_pay_as_it_is(req, proposal, total, offer))
    }

    /// CR 107.6, 601.2g: an untapped source that has to pay {Q} can be tapped for mana first, also
    /// for mana that nothing needs. `None` if that is no way: the cost has no mana to pay, so that
    /// no mana ability can be activated, or the source has no ability that taps and leaves it.
    fn with_source_tapped_for_mana(&self, req: &CastRequest, total: &LockedCost) -> Option<World> {
        let (player, id) = (req.caster, req.object);
        if !self.request_symbols(req)?.untaps() {
            return None;
        }
        let ManaPart::Payable(mana) = total.mana() else {
            return None;
        };
        if mana.is_zero() && waterbend_mana(total.other()).is_zero() {
            return None;
        }
        let sources = self.mana_sources(player);
        let ability = sources.iter().find(|s| {
            s.source == id
                && s.uses_tap
                && !self.mana_ability_uses_up_source(player, id, &s.ability_id)
        })?;
        let mut board = self.clone();
        board
            .activate_mana_ability(player, id, &ability.ability_id)
            .ok()?;
        Some(board)
    }

    /// [`World::can_pay_total`] with only the mana abilities that make mana the cost needs.
    fn can_pay_as_it_is(
        &self,
        req: &CastRequest,
        proposal: &Proposal,
        total: &LockedCost,
        offer: bool,
    ) -> bool {
        let ManaPart::Payable(cost) = total.mana() else {
            return false;
        };
        let purpose = match &req.kind {
            CastKind::Spell {
                face_index,
                cast_mode,
            } => Self::spell_purpose(
                self.spell_face(req.object, *face_index, cast_mode),
                super::resolve::face_down_cast(req).is_some(),
            ),
            CastKind::Ability { .. } => SpendPurpose::new(["ability"]),
        };
        let player = req.caster;
        let pool = self.mana_pool(player);
        let other = !total.other().is_empty() || total.life_payment() > 0;
        if !other && crate::mana::plan_payment(pool, cost, &purpose).is_some() {
            return true;
        }
        let mut sources = None;
        let items = payment_order(self, player, total.other());
        let mut budget = Budget::answering(offer);
        let waterbend = waterbend_mana(total.other());
        // A cost that no objects can pay, whatever makes the mana, needs no scratch board.
        let mut doubtful = false;
        if !items.is_empty() {
            let making = || {
                if cost.is_zero() && waterbend.is_zero() {
                    return casting::Mana::None;
                }
                let all = sources.get_or_insert_with(|| self.mana_sources(player));
                let moves = |s: &ManaSource| {
                    self.mana_ability_uses_up_source(player, s.source, &s.ability_id)
                };
                match all.iter().any(moves) {
                    true => casting::Mana::Moves,
                    false => casting::Mana::Taps,
                }
            };
            let id = req.object;
            let base = self.previewing(req);
            match casting::outlook(&base, player, id, id, &items, making, &mut budget) {
                Outlook::Open => {}
                Outlook::Doubtful => doubtful = true,
                Outlook::Hopeless => return false,
            }
        }
        let mut sources = sources.unwrap_or_else(|| self.mana_sources(player));
        sources.retain(|s| {
            Some(s.source) != proposal.costs.harmonize
                && self.activation(s.source, &s.ability_id).is_none_or(|a| {
                    a.timing != Some(fineprint_dsl::ability::ActivationTiming::Sorcery)
                })
        });
        let sacrificed: std::collections::BTreeSet<_> = sources
            .iter()
            .filter(|s| self.mana_ability_uses_up_source(player, s.source, &s.ability_id))
            .map(|s| (s.source, s.ability_id.clone()))
            .collect();
        let spell = matches!(req.kind, CastKind::Spell { .. });
        let mut substitutions = Vec::new();
        if spell && !cost.is_zero() {
            for (method, offer) in self.methods_for(player, req.object) {
                for id in offer.eligible {
                    if id != req.object && Some(id) != proposal.costs.harmonize {
                        substitutions.push((method, id));
                    }
                }
            }
        }
        // Try non-producers first, then backtrack when a particular convoke
        // or improvise assignment would consume the only colored source.
        substitutions.sort_by_key(|(_, id)| sources.iter().any(|s| s.source == *id));
        substitutions.truncate(crate::mana::MAX_SOURCES);
        // CR 701.67a, 701.67b. The sources must also make the waterbend mana, except the
        // generic part paid by tapping artifacts and creatures.
        let max_taps = if waterbend.is_zero() {
            0
        } else {
            // CR 107.6. A source that untaps for the cost can be tapped again.
            let untaps = self.request_symbols(req).is_some_and(|own| own.untaps());
            let tappers = self.waterbend_tappers(player).len() as u64;
            waterbend
                .generic
                .min(tappers.saturating_add(u64::from(untaps)))
        };
        // Whether there may be more ways to make the mana than are looked at.
        let cut = std::cell::Cell::new(false);
        let mut pending = vec![(0, *cost, Vec::<(Method, ObjectId)>::new())];
        for _ in 0..4096 {
            let Some((start, remaining, selected)) = pending.pop() else {
                break;
            };
            let available: Vec<_> = sources
                .iter()
                .filter(|s| !selected.iter().any(|&(_, id)| id == s.source))
                .cloned()
                .collect();
            let limit = if other { crate::mana::MAX_SOLUTIONS } else { 1 };
            let mut plans = (0..=max_taps)
                .flat_map(|taps| {
                    let mut portion = waterbend;
                    portion.generic -= taps;
                    portion.add(&remaining);
                    let found = crate::mana::preview_auto_tap_with(
                        pool,
                        &available,
                        |s| sacrificed.contains(&(s.source, s.ability_id.clone())),
                        &portion,
                        &purpose,
                        limit,
                    );
                    cut.set(cut.get() || found.len() >= limit);
                    found
                })
                .peekable();
            if !other && plans.peek().is_some() {
                return true;
            }
            for plan in plans {
                let board = self
                    .board_with_mana(req, proposal, total, &purpose, &plan, &selected, &remaining);
                let Some((scratch, request)) = board else {
                    continue;
                };
                // The first picks. A cost without a conflict needs no more.
                if !doubtful {
                    let mut scratch = scratch.clone();
                    if items
                        .iter()
                        .all(|item| scratch.preview_activation_cost(&request, item))
                    {
                        return true;
                    }
                }
                // Other picks, on the board as it is after making the mana.
                let id = request.object;
                if casting::payable(&scratch, player, id, id, &items, &mut budget) {
                    return true;
                }
            }
            for (i, &(m, id)) in substitutions.iter().enumerate().skip(start).rev() {
                if !selected.iter().any(|&(_, used)| used == id)
                    && let Ok(mut use_) = self.method_use(m, id)
                {
                    // Search every legal contribution, including using a dual
                    // creature for a color the remaining sources cannot make.
                    for pays in std::iter::once(Pays::Generic)
                        .chain(use_.colors.iter().rev().copied().map(Pays::Color))
                    {
                        use_.pays = pays;
                        if let Ok(next) =
                            keywords::apply_method(m, std::slice::from_ref(&use_), &remaining)
                        {
                            let mut next_selected = selected.clone();
                            next_selected.push((m, id));
                            pending.push((i + 1, next, next_selected));
                        }
                    }
                }
            }
        }
        // CR 601.2g. The others may leave what the items need: the payment decides.
        offer && cut.get()
    }
    pub(super) fn facts(
        &self,
        p: PlayerId,
        id: ObjectId,
        a: &ActivatedAbilityAST,
    ) -> ActivationFacts {
        let key = (id, self.uses_key(id, a));
        let perm = self.permanents.get(id);
        let limits = a.limits.as_ref().map(|v| ActivationLimit {
            per_turn: v.iter().filter_map(|l| l.per_turn).min(),
            per_game: v.iter().filter_map(|l| l.per_game).min(),
        });
        let ctx = self.linked_context(p, id);
        let only_if_met = a
            .activate_only_if
            .iter()
            .filter(|_| super::keywords_payments::threshold(a).is_none())
            .chain(a.base.condition.iter())
            .all(|pred| {
                self.object(id)
                    .is_some_and(|obj| eval_predicate_object(self, &ctx, pred, &obj) == Ok(true))
            })
            && a.base.functions_in.as_ref().is_none_or(|zs| {
                self.zones
                    .object(id)
                    .is_some_and(|o| zs.contains(&super::environment::zone(o.zone.kind())))
            })
            && self.keyword_step_allows(id, &a.base.ability_id);
        ActivationFacts {
            controller: self.live_controller(id).unwrap_or(p),
            timing: a.timing,
            limits,
            uses_this_turn: self.play.used_turn.get(&key).copied().unwrap_or_default(),
            uses_this_game: self.play.used_game.get(&key).copied().unwrap_or_default(),
            only_if_met,
            is_loyalty: a.is_loyalty == Some(true),
            loyalty_activated_this_turn: self.play.loyalty.contains(&id),
            requires_tap_symbol: OwnSymbols::of(id, &a.cost).is_due(),
            is_creature: self
                .combat_object(id)
                .is_some_and(|v| v.characteristics.card_types.contains("Creature")),
            has_haste: self.has_live_haste(id),
            controlled_since_turn: perm.map_or(0, |v| v.controlled_since_turn()),
            controller_turn: self.play.turns.get(&p).copied().unwrap_or_default(),
            timing_context: self.timing(p),
        }
    }
    fn mark_used(&mut self, id: ObjectId, name: &str) {
        let key = match self.activation_with_key(id, name) {
            Some((_, _, key)) => (id, key),
            None => (id, name.to_owned()),
        };
        for uses in [&mut self.play.used_game, &mut self.play.used_turn] {
            let n = uses.entry(key.clone()).or_default();
            *n = n.saturating_add(1);
        }
        if self
            .activation(id, name)
            .is_some_and(|a| a.is_loyalty == Some(true))
        {
            self.play.loyalty.insert(id);
        }
    }
    pub(super) fn cost_nodes(
        &self,
        request: &CastRequest,
        alternative: Option<u32>,
    ) -> Vec<CostAST> {
        if let Some((id, nodes)) = &self.play.nested_cost
            && *id == request.object
        {
            return nodes.clone();
        }
        match &request.kind {
            CastKind::Ability { ability_id } => self
                .activation(request.object, ability_id)
                .map(|a| a.cost.clone())
                .unwrap_or_default(),
            CastKind::Spell {
                cast_mode,
                face_index,
            } => {
                if cast_mode == "CASCADE" {
                    return vec![];
                }
                // CR 702.133a. This is a permission with a mandatory
                // additional cost, not an alternative to the mana cost.
                if cast_mode == "JUMP_START" {
                    let mut costs = self
                        .face_at(request.object, *face_index)
                        .and_then(|f| f.mana_cost.clone())
                        .map_or_else(Vec::new, |mana| vec![CostAST::PayMana { mana }]);
                    for rule in self.cost_rules(request.object, *face_index) {
                        if rule
                            .params
                            .get("onlyWithPermission")
                            .is_some_and(|p| p.as_str() == Some(cast_mode.as_str()))
                        {
                            costs.extend(rule.cost.unwrap_or_default());
                        }
                    }
                    return costs;
                }
                if cast_mode != "NORMAL"
                    && let Some(nodes) = self
                        .spell_rules(request.object, *face_index, cast_mode)
                        .into_iter()
                        .filter(|r| {
                            r.kind == RuleKind::AltCostGrant
                                && r.params.get("keyword").and_then(|v| v.as_str())
                                    == Some(cast_mode)
                        })
                        .nth(alternative.unwrap_or(0) as usize)
                        .and_then(|r| r.cost)
                {
                    return nodes;
                }
                self.alternative_cost(request.object, cast_mode, *face_index)
                    .map(|mana| vec![CostAST::PayMana { mana }])
                    .unwrap_or_default()
            }
        }
    }
}

impl ActivateState for World {
    fn activation_facts(&self, req: &CastRequest) -> ActivationFacts {
        let id = req.object;
        if let CastKind::Ability { ability_id } = &req.kind
            && let Some(a) = self.activation(id, ability_id)
        {
            return self.facts(req.caster, id, &a);
        }
        ActivationFacts {
            controller: req.caster,
            timing: None,
            limits: None,
            uses_this_turn: 0,
            uses_this_game: 0,
            only_if_met: false,
            is_loyalty: false,
            loyalty_activated_this_turn: false,
            requires_tap_symbol: false,
            is_creature: false,
            has_haste: false,
            controlled_since_turn: 0,
            controller_turn: 0,
            timing_context: self.timing(req.caster),
        }
    }
    fn cost_basis(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> CostBasis {
        self.announced_bases(req, prop).0
    }
    fn additional_cost_bases(
        &self,
        req: &CastRequest,
        _: ObjectId,
        prop: &Proposal,
    ) -> Vec<CostBasis> {
        self.announced_bases(req, prop).1
    }
    fn cost_stages(&self) -> &CostStages {
        &self.play.costs
    }
    fn reduction_order(&self, _: &CastRequest, _: ObjectId, _: &Proposal) -> Vec<ReductionStep> {
        Self::reduction_steps(&self.play.costs)
    }
    fn choose_reductions(
        &self,
        ctx: &mut ChoiceContext<'_>,
        req: &CastRequest,
        stack_object: ObjectId,
        proposal: &Proposal,
    ) -> Result<Vec<ReductionStep>, Interrupt> {
        let mut order = self.reduction_order(req, stack_object, proposal);
        let halves = super::symbols::ask_symbols(
            ctx,
            req.caster,
            stack_object,
            super::symbols::reduction_labels(self.cost_stages()),
            "CR 601.2f",
        )?;
        super::symbols::set_halves(&mut order, &halves);
        Self::choose_reduction_order(ctx, req.caster, stack_object, order)
    }
    fn base_history(&self, req: &CastRequest, _: ObjectId, prop: &Proposal) -> SpellHistory {
        let mut h = SpellHistory {
            x_value: prop.costs.x.and_then(|x| i64::try_from(x).ok()),
            cast_face: match &req.kind {
                CastKind::Spell { face_index, .. } => Some(face_index.to_string()),
                _ => None,
            },
            ..SpellHistory::default()
        };
        let (alt, additional) = self.chosen_costs(req, prop);
        keywords::record_spell_history(&mut h, alt.as_deref(), &additional);
        if let Some(i) = prop.costs.alternative
            && self.keyword_cost_spec(req).alternative_costs.len() > 1
        {
            h.costs_paid.push(format!("alternative.{i}"));
        }
        let extra = self.additional_rules(req);
        for &i in &prop.costs.additional {
            h.additional_costs.insert(format!("instance.{i}"), true);
            if let Some(key) = additional_at(&extra, i as usize)
                .and_then(|rule| rule.params.get("costInstance"))
                .and_then(|v| v.as_str())
            {
                h.costs_paid.push(key.to_owned());
            }
        }
        h
    }
    fn record_activation(&mut self, req: &CastRequest, _: ObjectId) {
        if let CastKind::Ability { ability_id } = &req.kind {
            self.mark_used(req.object, ability_id);
        }
    }
}

impl World {
    /// CR 107.4h, 205.4g. Whether `id` has the snow supertype now, whatever is printed on it.
    fn is_snow(&self, id: ObjectId) -> bool {
        self.object(id)
            .is_some_and(|o| o.characteristics.supertypes.contains("Snow"))
    }
    fn output_restriction(&self, id: ObjectId, name: &str) -> Option<crate::mana::ManaRestriction> {
        let a = self.activation(id, name)?;
        matches!(a.effect.as_slice(),[fineprint_dsl::effect::Instruction::NativeEffect(n)] if n.params.get("exceptNonartifactSpells").and_then(serde_json::Value::as_bool)==Some(true))
        .then(||crate::mana::ManaRestriction::only_for(["artifact","spell:artifact","ability","other"]))
    }
}

impl PayState for World {
    fn note_work_limit(&mut self, limit: &crate::choice::WorkLimit) {
        self.report_limit(limit);
    }
    fn note_definition_error(&mut self, e: &crate::choice::DefinitionError) {
        self.report_definition(e);
    }
    fn mana_pool(&self, p: PlayerId) -> &ManaPool {
        self.play.pools.get(&p).unwrap_or(&self.play.empty)
    }
    fn mana_pool_mut(&mut self, p: PlayerId) -> &mut ManaPool {
        self.play.pools.entry(p).or_default()
    }
    fn available_mana_abilities(&self, p: PlayerId) -> Vec<(ObjectId, String)> {
        self.mana_abilities(p)
            .into_iter()
            .filter(|(source, name)| !self.uses_up_reserved(*source, name))
            .filter(|(source, _)| {
                crate::actions::activation_prohibition(
                    &self.play.rules,
                    p,
                    Zone::Battlefield,
                    *source,
                    true,
                    |e| self.prohibition_covers(e, p, *source, None),
                )
                .is_none()
            })
            .collect()
    }
    fn mana_sources(&self, p: PlayerId) -> Vec<ManaSource> {
        let mut sources: Vec<_> = self
            .available_mana_abilities(p)
            .into_iter()
            .filter_map(|(id, name)| {
                let units = self.production(id, &name)?;
                let mut output = ManaOutput::new(&units);
                if let Some(r) = self.output_restriction(id, &name) {
                    output = output.restricted(r);
                }
                let mut entry = ManaSource::new(id, &name, vec![output]);
                // CR 118.3, 602.5. Intrinsic abilities tap. A cost without {T} can still be
                // paid once the source is tapped.
                entry.uses_tap = self
                    .activation(id, &name)
                    .is_none_or(|a| a.cost.contains(&CostAST::TapSource));
                entry.source_is_snow = self.is_snow(id);
                Some(entry)
            })
            .collect();
        // Entries are activated in this order: a source is tapped before it is sacrificed.
        sources.sort_by_key(|s| (s.source, !s.uses_tap));
        sources
    }
    fn mana_ability_uses_up_source(&self, _: PlayerId, id: ObjectId, name: &str) -> bool {
        // `production` accepts no other cost that removes the source.
        self.activation(id, name).is_some_and(|a| {
            a.cost
                .iter()
                .any(|c| matches!(c, CostAST::Sacrifice { .. }))
        })
    }
    fn activate_mana_ability(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Result<ManaActivation, PayError> {
        self.activate_mana_with_choices(&mut ChoiceContext::auto_default(), p, id, name, 0)
            .map_err(|_| PayError::Unpayable)?
    }

    fn activate_mana_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        name: &str,
        output: usize,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if output != 0 {
            return Ok(Err(PayError::Unpayable));
        }
        let mut scratch = self.clone();
        let outcome = scratch.resolve_mana(ctx, p, id, name)?;
        if outcome.is_ok() {
            *self = scratch;
        }
        Ok(outcome)
    }
    fn cost_is_late(&self, _: PlayerId, item: &CostAST) -> bool {
        cost_node_is_late(item)
    }
    fn begin_items(&mut self, p: PlayerId, id: ObjectId, items: &[&CostAST]) {
        let source = self.cost_source(id);
        self.play.items_ahead = Some(ItemsAhead::new(self, p, id, source, items));
    }
    fn items_ahead(&self) -> Option<&ItemsAhead> {
        self.play.items_ahead.as_ref()
    }
    fn set_items_ahead(&mut self, ahead: Option<ItemsAhead>) {
        self.play.items_ahead = ahead;
    }
    fn pool_pays_items(&self, p: PlayerId, id: ObjectId, items: &[&CostAST]) -> bool {
        let source = self.cost_source(id);
        casting::payable(self, p, id, source, items, &mut Budget::new())
    }
    fn pay_cost_item(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<ManaActivation, PayError> {
        let source = self.cost_source(id);
        // CR 701.67a. Waterbend pays mana, so it needs the spell or ability itself: what the mana
        // is spent on decides whether restricted mana may be used (CR 106.6).
        let payer = if matches!(item, CostAST::Waterbend { .. }) {
            id
        } else {
            source
        };
        pay_cost_node(self, p, payer, item)
    }
    fn pay_cost_item_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        use crate::choice::*;
        let source = self.cost_source(id);
        if let CostAST::TapObjects {
            selector,
            count: ValueExpressionAST::X,
        } = item
            && self.paid_power(id).is_some()
        {
            return self.pay_contributors(ctx, p, id, source, item, selector);
        }
        // CR 702.49b. The source was already revealed on announcement.
        let ninja = self.play.sneak.contains_key(&id) && source != id;
        if ninja
            && matches!(
                item,
                CostAST::Reveal {
                    selector: ObjectSelectorAST::Ref(fineprint_dsl::expr::ReferenceAST::SelfRef)
                }
            )
        {
            return Ok(Ok(ManaActivation::default()));
        }
        let one = ValueExpressionAST::Literal(1);
        let (action, selector, count) = match item {
            CostAST::TapObjects { selector, count } => (CostAction::Tap, selector, count),
            CostAST::Sacrifice { selector, count } => (CostAction::Sacrifice, selector, count),
            CostAST::Discard {
                selector,
                count,
                random,
            } if *random != Some(true) => (CostAction::Discard { random: false }, selector, count),
            CostAST::ExileFromZone {
                zone,
                selector,
                count: Some(count),
                min_total_mv: None,
            } => (CostAction::Exile { zone: *zone }, selector, count),
            CostAST::PutCounters { on, kind, amount }
            | CostAST::RemoveCounters {
                from: on,
                kind,
                amount,
            } => {
                let Some(amount) = self
                    .amount(p, source, amount)
                    .and_then(|n| u64::try_from(n).ok())
                else {
                    return Ok(Err(PayError::Unpayable));
                };
                if amount == 0 {
                    return Ok(Ok(ManaActivation::default()));
                }
                let action = if matches!(item, CostAST::PutCounters { .. }) {
                    CostAction::PutCounters {
                        kind: kind.clone(),
                        amount,
                    }
                } else {
                    CostAction::RemoveCounters {
                        kind: kind.clone(),
                        amount,
                    }
                };
                (action, on, &one)
            }
            CostAST::ReturnToHand { selector } => (CostAction::ReturnToHand, selector, &one),
            CostAST::Reveal { selector } => (CostAction::Reveal, selector, &one),
            CostAST::Composite { costs } => {
                return pay_composite_with_choices(self, ctx, p, id, source, costs);
            }
            _ => return self.pay_item_with_replacements(ctx, p, id, source, item),
        };
        let Some(n) = self
            .amount(p, source, count)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return Ok(Err(PayError::Unpayable));
        };
        if n == 0 {
            return Ok(Ok(ManaActivation::default()));
        }
        // In the order of the default answer.
        let mut candidates = cost_candidates(self, p, source, &action, selector);
        let mut announced = None;
        let sneak = matches!(action, CostAction::ReturnToHand) && self.play.sneak.contains_key(&id);
        if sneak && ninja {
            candidates = self.unblocked_returns(p)
        } else if sneak {
            candidates.retain(|&attacker| self.sneak_target(attacker).is_some());
        }
        if matches!(action, CostAction::Sacrifice)
            && let Some(picks) = self.play.announced_sacrifices.get(&id)
            && let Some(index) = picks.iter().position(|pick| &pick.selector == selector)
        {
            let object = picks[index].object;
            candidates.retain(|&id| id == object);
            announced = Some(index);
        }
        let Some(default) = candidates.get(..n).map(<[_]>::to_vec) else {
            return Ok(Err(PayError::Unpayable));
        };
        // CR 601.2h. Only what leaves the rest of the cost payable.
        let Some(casting::Usable {
            listed: candidates,
            first: default,
        }) = usable(self, p, item, candidates, default)
        else {
            return Ok(Err(PayError::Unpayable));
        };
        if let Some(index) = announced
            && let Some(picks) = self.play.announced_sacrifices.get_mut(&id)
        {
            picks.remove(index);
        }
        let objects = if n == candidates.len() {
            candidates
        } else {
            let request = PendingChoiceRequest {
                request_id: ctx.next_request_id(),
                chooser: p,
                choice_type: ChoiceType::SelectObjectsFromZone,
                reason: ChoiceReason {
                    cr: "CR 601.2h".into(),
                    source: Some(id),
                },
                min: n as u64,
                max: n as u64,
                hidden: true,
                reveal_to: vec![],
                default_on_timeout: ChoiceResponse::SubmitObjectSelection { objects: default },
                options: ChoiceOptions::Validator(ValidatorContract {
                    min: n as u64,
                    max: n as u64,
                    rule: ValidatorRule::Payload,
                }),
                payload: ChoicePayload::SelectObjectsFromZone { candidates },
            };
            let answer = ctx.ask(request.clone())?;
            request.validate(&answer).map_err(failure)?;
            let ChoiceResponse::SubmitObjectSelection { objects } = answer else {
                return Err(failure("expected cost objects".into()));
            };
            objects
        };
        if sneak {
            self.play.sneak.insert(id, self.sneak_target(objects[0]));
        }
        let tapped = match (&action, objects.as_slice()) {
            (CostAction::Tap, [object]) => Some(object.get()),
            _ => None,
        };
        // CR 601.2h. If the source is picked and moves, its own {T} and {Q} are paid first.
        let mut steps = match &mut self.play.own_symbols {
            Some(own) => own.pay_early(&action, &objects),
            None => vec![],
        };
        steps.push((action, objects));
        let paid = self.perform_steps(ctx, p, id, source, item, steps)?;
        if paid.is_ok()
            && let Some(object) = tapped
        {
            self.memories.get_mut_or_default(id).set_choice(
                "cost.tapped",
                crate::memory::ChoiceValue::Number(object as i64),
            );
        }
        Ok(paid)
    }
    fn pay_life(&mut self, p: PlayerId, amount: u64) -> Result<(), PayError> {
        let n = i64::try_from(amount).map_err(|_| PayError::Unpayable)?;
        if n == 0 {
            return Ok(());
        }
        if self.life_prohibited(p, -n) || !self.game.player(p).is_some_and(|s| s.life() >= n) {
            return Err(PayError::Unpayable);
        }
        self.execute_one(GameEvent::LifeChange {
            player: p,
            delta: -n,
        })
        .map_err(|_| PayError::Unpayable)
    }

    fn payment_methods(
        &self,
        p: PlayerId,
        id: ObjectId,
        _: &LockedCost,
    ) -> Vec<PaymentMethodOffer> {
        self.methods_for(p, id)
            .into_iter()
            .map(|(_, o)| o)
            .collect()
    }
    fn apply_payment_method(
        &mut self,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<ManaComponent, PayError> {
        let (action, after) = self.method_payment(p, id, offer, objects, remaining)?;
        self.apply(p, id, &action, objects)?;
        Ok(after)
    }
    fn apply_payment_method_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<Result<ManaComponent, PayError>, Interrupt> {
        let (action, after) = match self.method_payment(p, id, offer, objects, remaining) {
            Ok(value) => value,
            Err(error) => return Ok(Err(error)),
        };
        Ok(self
            .apply_with_replacements(p, id, &action, objects, Some(ctx))?
            .map(|_| after))
    }
    fn record_cast(&mut self, p: PlayerId, id: ObjectId, h: SpellHistory) {
        if let Some((old, card)) = self.play.command.on_stack.remove(&id) {
            self.play.command.announcing.remove(&old);
            let n = self.play.command.casts.entry(card).or_default();
            *n = n.saturating_add(1);
        }
        // Only fixed vocabulary crosses the boundary. History also contains
        // host-defined labels and payment method names.
        let cost_kinds = h
            .costs_paid
            .iter()
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "mana"
                        | "life"
                        | "tap"
                        | "untap"
                        | "discard"
                        | "sacrifice"
                        | "exile"
                        | "reveal"
                        | "remove_counters"
                        | "add_counters"
                )
            })
            .map(|s| s.to_ascii_uppercase())
            .collect();
        let source = self
            .play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id);
        self.publish(Domain::CostPaid {
            player: p,
            source,
            cost_kinds,
            objects: vec![],
        });
        self.memories.get_mut_or_default(id).set_spell_history(h);
        if self.zones.object(id).is_some() {
            self.events
                .history_mut()
                .record_spell_cast(self.game.turn().turn_number(), p);
            if let Some(o) = self.object(id) {
                self.play.cast.push((p, o));
            }
        }
    }
    fn queue_cast_triggers(&mut self, p: PlayerId, id: ObjectId) {
        let (kind, object) = if self.zones.object(id).is_some() {
            (EventKind::Cast, id)
        } else {
            (
                EventKind::Activated,
                self.play.stack.last().and_then(|e| e.source).unwrap_or(id),
            )
        };
        self.publish(if kind == EventKind::Cast {
            Domain::SpellCast { player: p, object }
        } else {
            Domain::AbilityActivated {
                player: p,
                source: object,
            }
        });
        let event = TriggerEvent::new(vec![kind])
            .with_object(Some(object), Some(object))
            .with_player(p);
        let event = if kind == EventKind::Activated {
            self.contributor_event(id, event)
        } else {
            event
        };
        if let Err(e) = self.detect_events(&[event]) {
            self.play.error = Some(e);
        }
    }
    fn purpose(&self, _: PlayerId, id: ObjectId) -> SpendPurpose {
        // CR 106.6, 118.12. What is paid during a resolution neither casts nor activates.
        if self.play.paying_on_resolution {
            return SpendPurpose::new(["other"]);
        }
        // CR 106.6, 602.2b. The source of the ability being activated stands for that ability
        // in every zone.
        if self
            .play
            .activating
            .as_ref()
            .is_some_and(|(source, ..)| *source == id)
        {
            return SpendPurpose::new(["ability"]);
        }
        // A spell being paid for is never on the battlefield: a permanent stands for its ability.
        if let Some(record) = self
            .zones
            .object(id)
            .filter(|r| r.zone != ZoneId::Battlefield)
        {
            Self::spell_purpose(
                self.face(id),
                record.face_down && record.zone != ZoneId::Exile,
            )
        } else {
            SpendPurpose::new(["ability"])
        }
    }
}

impl World {
    /// The object that pays the cost of `id`: the source of an ability on the stack, else the
    /// spell or permanent itself.
    fn cost_source(&self, id: ObjectId) -> ObjectId {
        self.play
            .stack
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.source)
            .unwrap_or(id)
    }
    /// The permanents with a static ability that gives others a fixed amount of power and
    /// toughness, if only their leaving changes characteristics that are decided up to layer `top`
    /// (CR 613). `None` if paying a cost could change some in another way: a static ability can
    /// have a condition, count objects, look at the status, or function in another zone.
    fn permanents_that_change_others(&self, p: PlayerId, top: Layer) -> Option<Vec<ObjectId>> {
        use crate::layers::EffectOrigin;
        use crate::state::ObjectWorld;
        use fineprint_dsl::ability::{AbilityAST, Affected, PtValue, StaticEffect};
        // A resolved effect can end when a permanent leaves.
        if self.play.hooks.flow.conditions().next().is_some() {
            return None;
        }
        let fixed = |value: &Option<PtValue>| {
            matches!(
                value,
                Some(PtValue::Int(_) | PtValue::Expr(ValueExpressionAST::Literal(_)))
            )
        };
        let simple = |effect: &fineprint_dsl::ability::CharacteristicEffect| {
            let m = &effect.modification;
            let affected = match &effect.affected {
                Affected::Selector(ObjectSelectorAST::Ref(r)) => matches!(
                    r,
                    ReferenceAST::SelfRef
                        | ReferenceAST::Enchanted
                        | ReferenceAST::Equipped
                        | ReferenceAST::AttachedTo
                ),
                Affected::Selector(selector) => {
                    casting::reads(selector).is_some() && !casting::reads_status(selector)
                }
                Affected::SameAsLayer(_) => false,
            };
            // Other changes than of power and toughness don't have both.
            affected && m.params.is_empty() && fixed(&m.power) && fixed(&m.toughness)
        };
        let board = Board::of(self);
        // A cost looks at the characteristics of objects in these zones.
        let graveyards = self.zones.players().into_iter().map(ZoneId::Graveyard);
        let ids = graveyards
            .chain([ZoneId::Battlefield, ZoneId::Hand(p)])
            .flat_map(|zone| self.zones.contents(zone));
        let mut movers = Vec::new();
        for id in ids {
            let on_battlefield = self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Battlefield);
            for ability in &self.face(id)?.abilities {
                match ability {
                    AbilityAST::Static(a) => {
                        let mut changes = a.effects.iter().filter_map(|effect| match effect {
                            StaticEffect::Char(c) if c.layer <= top => Some(c),
                            _ => None,
                        });
                        if changes.clone().next().is_none() {
                            continue;
                        }
                        let here = a.base.functions_in.as_ref().is_none_or(|zones| {
                            zones.iter().all(|zone| *zone == Zone::Battlefield)
                        });
                        if !here || a.base.condition.is_some() || !changes.all(simple) {
                            return None;
                        }
                        if on_battlefield {
                            movers.push(id);
                        }
                    }
                    AbilityAST::Keyword(k) if k.base.condition.is_some() => return None,
                    _ => {}
                }
            }
            if top >= Layer::L7a
                && let Some(base) = board.base(id)
            {
                let c = &base.characteristics;
                let literal = |v: &ValueExpressionAST| matches!(v, ValueExpressionAST::Literal(_));
                if !c.power.iter().chain(&c.toughness).all(literal) {
                    return None;
                }
            }
        }
        // Granted abilities, and any that are not printed on their source.
        let known = |effect: &crate::layers::ContinuousEffect| match effect.origin {
            EffectOrigin::Static { granted_at } => {
                granted_at.is_none() && effect.source.is_some_and(|id| movers.contains(&id))
            }
            EffectOrigin::Resolved => true,
        };
        self.game
            .effects()
            .iter()
            .all(|(_, effect)| effect.layer > top || known(effect))
            .then_some(movers)
    }
    /// Whether an effect may keep an object that a cost moves, taps or untaps where or as it is
    /// (CR 118.11, 614.6).
    fn cost_effects_may_be_replaced(&self) -> bool {
        use crate::replacement::BusEventKind;
        use fineprint_dsl::ability::{EventKind, ReplacementOp};
        let kinds = [
            EventKind::ZoneChange,
            EventKind::Tapped,
            EventKind::Untapped,
        ];
        let instead =
            |op: &ReplacementOp| matches!(op, ReplacementOp::Skip | ReplacementOp::Instead { .. });
        kinds.into_iter().any(|kind| self.replaces(kind, instead))
            || self.replacements.ids().into_iter().any(|id| {
                self.replacements.get(id).is_some_and(|e| {
                    matches!(
                        e.matcher.kind,
                        Some(BusEventKind::ZoneChange | BusEventKind::Tap | BusEventKind::Untap)
                    )
                })
            })
    }
    /// The X of the instruction whose cost is offered or paid now (CR 118.12).
    pub(super) fn payment_x(&self) -> Option<i64> {
        self.play.hooks.current.as_ref().and_then(|ctx| ctx.x)
    }
    /// The context for a part of a cost, or `None` for an X that has no value: only an {X} is
    /// announced for a spell or an ability (CR 107.3a), so its other costs can't use one.
    fn cost_context(
        &self,
        p: PlayerId,
        source: ObjectId,
        part: &impl serde::Serialize,
    ) -> Option<EvalContext> {
        let mut ctx = self.linked_context(p, source);
        if self.play.paying_on_resolution {
            ctx.x = self.payment_x();
        }
        (ctx.x.is_some() || !super::undefined_x::uses_x(part)).then_some(ctx)
    }
}

impl CostHost for World {
    fn own_symbols(&self) -> Option<&OwnSymbols> {
        self.play.own_symbols.as_ref()
    }
    fn set_own_symbols(&mut self, symbols: Option<OwnSymbols>) {
        self.play.own_symbols = symbols;
    }
    fn pick_rule(
        &self,
        p: PlayerId,
        payer: ObjectId,
        source: ObjectId,
        item: &CostAST,
        earlier: &dyn Fn() -> usize,
    ) -> PickRule {
        self.cost_rule(p, payer, source, item, earlier)
    }
    fn movers(&self, p: PlayerId, top: Layer) -> Option<Vec<ObjectId>> {
        self.permanents_that_change_others(p, top)
    }
    fn payments_are_replaced(&self) -> bool {
        self.cost_effects_may_be_replaced()
    }
    fn is_tapped(&self, id: ObjectId) -> bool {
        self.permanents.get(id).is_some_and(|p| p.status().tapped)
    }
    fn counters_on(&self, id: ObjectId, kind: &str) -> i64 {
        self.object(id)
            .and_then(|o| o.counters.get(kind).copied())
            .unwrap_or_default()
    }
    fn with_status_changed(&self, p: PlayerId) -> Option<Self> {
        let mut changed = self.clone();
        for id in self.permanents.ids() {
            if self.live_controller(id) == Some(p) {
                changed
                    .permanents
                    .set_tapped(id, !self.is_tapped(id))
                    .ok()?;
            }
        }
        Some(changed)
    }
    fn defers_actions(&self) -> bool {
        self.play.cost_actions.is_some()
    }
    fn act_at_once(&mut self) {
        self.play.cost_actions = None;
    }
    fn amount(&self, p: PlayerId, source: ObjectId, e: &ValueExpressionAST) -> Option<i64> {
        eval_value(self, &self.cost_context(p, source, e)?, e).ok()
    }
    fn eligible(
        &self,
        p: PlayerId,
        source: ObjectId,
        action: &CostAction,
        selector: Option<&ObjectSelectorAST>,
    ) -> Vec<ObjectId> {
        let ids = match selector {
            None => vec![source],
            Some(s) => self
                .cost_context(p, source, s)
                .and_then(|ctx| select_objects(self, &ctx, s).ok())
                .map(|r| r.items)
                .unwrap_or_default(),
        };
        ids.into_iter()
            .filter(|id| {
                let uses_up = matches!(
                    action,
                    CostAction::Tap
                        | CostAction::Untap
                        | CostAction::Sacrifice
                        | CostAction::ReturnToHand
                        | CostAction::Exile {
                            zone: Zone::Battlefield
                        }
                );
                if uses_up && self.play.hooks.reserved.contains(id) {
                    return false;
                }
                let Some(obj) = self.object(*id) else {
                    return false;
                };
                match action {
                    CostAction::Tap | CostAction::Untap => {
                        self.live_controller(*id) == Some(p)
                            && obj.zone == Zone::Battlefield
                            && obj.tapped == matches!(action, CostAction::Untap)
                    }
                    CostAction::Discard { .. } | CostAction::Reveal => {
                        obj.owner == p && obj.zone == Zone::Hand
                    }
                    CostAction::Exile { zone } => {
                        // CR 702.167a. A cost can choose among several zones.
                        let listed = match selector {
                            Some(ObjectSelectorAST::Filter(f)) => f.zones.as_deref(),
                            _ => None,
                        };
                        (obj.zone == *zone || listed.is_some_and(|zs| zs.contains(&obj.zone)))
                            && if obj.zone == Zone::Battlefield {
                                self.live_controller(*id) == Some(p)
                            } else {
                                obj.owner == p
                            }
                    }
                    CostAction::RemoveCounters { kind, amount } => obj
                        .counters
                        .get(kind)
                        .is_some_and(|n| u64::try_from(*n).is_ok_and(|n| n >= *amount)),
                    _ => obj.zone == Zone::Battlefield && self.live_controller(*id) == Some(p),
                }
            })
            .collect()
    }
    fn mana_value(&self, id: ObjectId) -> u64 {
        self.object(id)
            .and_then(|o| u64::try_from(o.mana_value).ok())
            .unwrap_or_default()
    }
    fn waterbend_tappers(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p)
                        && !o.tapped
                        && o.characteristics
                            .card_types
                            .iter()
                            .any(|s| matches!(s.as_str(), "Creature" | "Artifact"))
                })
            })
            .collect()
    }
    fn foods(&self, p: PlayerId) -> Vec<ObjectId> {
        self.permanents
            .ids()
            .into_iter()
            .filter(|id| {
                self.object(*id).is_some_and(|o| {
                    o.controller == Some(p)
                        && !self.play.hooks.reserved.contains(id)
                        && o.characteristics.subtypes.contains("Food")
                })
            })
            .collect()
    }
    fn choose_random(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        eligible: &[ObjectId],
        count: u64,
    ) -> Vec<ObjectId> {
        let mut v = eligible.to_vec();
        self.game.prng_mut().shuffle(&mut v);
        v.truncate(usize::try_from(count).unwrap_or(usize::MAX));
        v
    }
    fn resource(&self, p: PlayerId, source: ObjectId, res: CostResource) -> i64 {
        match res {
            CostResource::Life => self.game.player(p).map_or(0, |p| p.life()),
            CostResource::Energy => self.game.player(p).map_or(0, |p| p.counter("energy")),
            CostResource::Loyalty => self.events.markers().counter(source, "loyalty"),
        }
    }
    fn can_lose_life(&self, p: PlayerId) -> bool {
        !self.life_prohibited(p, -1)
    }
    fn apply(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<ManaActivation, PayError> {
        if let Some(actions) = &mut self.play.cost_actions {
            actions.push((action.clone(), objects.to_vec()));
            return Ok(ManaActivation::default());
        }
        self.apply_with_replacements(p, source, action, objects, None)
            .map_err(|_| PayError::Unpayable)?
    }
    fn adjust_resource(
        &mut self,
        p: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<(), PayError> {
        let (target, kind) = match res {
            CostResource::Life => {
                return self
                    .execute_one(GameEvent::LifeChange { player: p, delta })
                    .map_err(|_| PayError::Unpayable);
            }
            CostResource::Energy => (CounterTarget::Player(p), "energy".into()),
            CostResource::Loyalty => (CounterTarget::Object(source), "loyalty".into()),
        };
        self.execute_one(if delta < 0 {
            GameEvent::RemoveCounters {
                target,
                kind,
                amount: delta.saturating_neg(),
            }
        } else {
            GameEvent::AddCounters {
                target,
                kind,
                amount: delta,
            }
        })
        .map_err(|_| PayError::Unpayable)
    }
    fn adjust_resource_with_choices(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        source: ObjectId,
        res: CostResource,
        delta: i64,
    ) -> Result<Result<(), PayError>, Interrupt> {
        if res != CostResource::Loyalty || delta <= 0 {
            return Ok(self.adjust_resource(p, source, res, delta));
        }
        // CR 606.4, 118.11. Counters put as a cost go through replacements like any others.
        let put = GameEvent::AddCounters {
            target: CounterTarget::Object(source),
            kind: "loyalty".into(),
            amount: delta,
        };
        crate::effects::EffectHost::emit(self, ctx, EventBatch::from_events(vec![put]))?;
        Ok(Ok(()))
    }
}

impl World {
    /// Whether this mana ability taps or uses up its source while that is chosen to be tapped
    /// for the waterbend, harmonize or teamwork cost being paid (CR 601.2g, 701.67a, 701.26a).
    /// Intrinsic abilities tap.
    fn uses_up_reserved(&self, id: ObjectId, name: &str) -> bool {
        use fineprint_dsl::expr::ReferenceAST;
        let own = |s: &ObjectSelectorAST| *s == ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
        (self.play.hooks.reserved.contains(&id) || self.play.hooks.tapped_for_cost.contains(&id))
            && self.activation(id, name).is_none_or(|a| {
                a.cost.iter().any(|c| match c {
                    CostAST::TapSource | CostAST::UntapSource => true,
                    CostAST::TapObjects { selector, .. }
                    | CostAST::Sacrifice { selector, .. }
                    | CostAST::ReturnToHand { selector }
                    | CostAST::ExileFromZone {
                        zone: Zone::Battlefield,
                        selector,
                        ..
                    } => own(selector),
                    _ => false,
                })
            })
    }
    /// Pays a cost item that asks its payer nothing, with replacements applied to what it does to
    /// objects (CR 118.11). Such an item performs at most one action of its own, as its last step,
    /// so the action can wait until the item has checked and paid the rest. If the action moves
    /// the source, the source's unpaid {T} and {Q} come immediately before it.
    fn pay_item_with_replacements(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        source: ObjectId,
        item: &CostAST,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let outer = self.play.cost_actions.replace(vec![]);
        let paid = self.pay_cost_item(p, id, item);
        let actions = std::mem::replace(&mut self.play.cost_actions, outer);
        let mut done = match paid {
            Ok(done) => done,
            Err(error) => return Ok(Err(error)),
        };
        match self.perform_steps(ctx, p, id, source, item, actions.unwrap_or_default())? {
            Ok(paid) => done.library_touching |= paid.library_touching,
            Err(error) => return Ok(Err(error)),
        }
        // CR 701.67c. Paying a waterbend cost waterbends, however it is paid.
        if matches!(item, CostAST::Waterbend { .. }) {
            use crate::effects::{KeywordAction, StateHost};
            self.note_keyword_action(KeywordAction::Waterbended { player: p })?;
        }
        Ok(Ok(done))
    }
    /// Performs the actions of one cost item with replacements (CR 118.11). Several are the
    /// source's own {T} and {Q}, paid early, and then what moves it. A replacement of one can move
    /// or change what the next acts on; the cost can't be paid then (CR 118.3).
    fn perform_steps(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        source: ObjectId,
        item: &CostAST,
        steps: Vec<(CostAction, Vec<ObjectId>)>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let selector = match item {
            CostAST::Sacrifice { selector, .. }
            | CostAST::ReturnToHand { selector }
            | CostAST::ExileFromZone { selector, .. } => Some(selector),
            _ => None,
        };
        let mut done = ManaActivation::default();
        for (i, (action, objects)) in steps.into_iter().enumerate() {
            if i > 0 && !still_payable(self, p, source, &action, selector, &objects) {
                return Ok(Err(PayError::Unpayable));
            }
            let materials = self.craft_materials(id, &action, &objects);
            let paid =
                self.apply_with_replacements(p, source, &action, &objects, Some(&mut *ctx))?;
            self.note_craft_payment(id, materials);
            match paid {
                Ok(paid) => done.library_touching |= paid.library_touching,
                Err(error) => return Ok(Err(error)),
            }
        }
        Ok(Ok(done))
    }
    fn spell_purpose(face: Option<&CardFaceDSL>, face_down: bool) -> SpendPurpose {
        let mut purpose = SpendPurpose::new(["spell"]);
        if face_down {
            purpose.tags.insert("spell:creature".into());
        } else if let Some(face) = face {
            purpose.tags.extend(
                face.card_types
                    .iter()
                    .map(|t| format!("spell:{}", t.to_ascii_lowercase())),
            );
        }
        purpose
    }
    fn method_payment(
        &self,
        p: PlayerId,
        id: ObjectId,
        offer: &PaymentMethodOffer,
        objects: &[ObjectId],
        remaining: &ManaComponent,
    ) -> Result<(CostAction, ManaComponent), PayError> {
        let (method, live) = self
            .methods_for(p, id)
            .into_iter()
            .find(|(_, o)| o.label == offer.label)
            .ok_or(PayError::Unpayable)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut uses = Vec::new();
        for &object in objects {
            if !seen.insert(object) || !live.eligible.contains(&object) {
                return Err(PayError::Unpayable);
            }
            uses.push(self.method_use(method, object)?);
        }
        if method == Method::Convoke {
            let purpose = self.purpose(p, id);
            // Cover deficits first so a floating white mana and a white-blue
            // creature can pay white-blue. Fill other colored slots next.
            let mut covered = Vec::new();
            for color in [
                Color::White,
                Color::Blue,
                Color::Black,
                Color::Red,
                Color::Green,
            ] {
                let available = self
                    .mana_pool(p)
                    .units()
                    .iter()
                    .filter(|u| u.mana_type.color() == Some(color) && u.allowed_for(&purpose))
                    .count() as u64;
                let need = remaining.colored(color);
                for _ in 0..need.saturating_sub(available) {
                    if !Self::assign_convoke(&mut uses, color, &mut Vec::new()) {
                        break;
                    }
                }
                covered.push((color, need.min(available)));
            }
            for (color, n) in covered {
                for _ in 0..n {
                    if !Self::assign_convoke(&mut uses, color, &mut Vec::new()) {
                        break;
                    }
                }
            }
        }
        let after =
            keywords::apply_method(method, &uses, remaining).map_err(|_| PayError::Unpayable)?;
        let action = if method == Method::Delve {
            CostAction::Exile {
                zone: Zone::Graveyard,
            }
        } else {
            CostAction::Tap
        };
        Ok((action, after))
    }
    fn resolve_mana(
        &mut self,
        ctx: &mut ChoiceContext<'_>,
        p: PlayerId,
        id: ObjectId,
        name: &str,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        if !self
            .available_mana_abilities(p)
            .iter()
            .any(|(o, a)| *o == id && a == name)
        {
            return Ok(Err(PayError::Unpayable));
        }
        let Some(mut units) = self.production(id, name) else {
            return Ok(Err(PayError::Unpayable));
        };
        let restriction = self.output_restriction(id, name);
        let reveal = self.reveal_mana(id, name);
        let ability = self.activation(id, name);
        let costs = ability
            .as_ref()
            .map_or_else(|| vec![CostAST::TapSource], |a| a.cost.clone());
        let cost_kinds = costs
            .iter()
            .map(|c| {
                if matches!(c, CostAST::TapSource) {
                    "TAP".into()
                } else {
                    c.name().into()
                }
            })
            .collect();
        let snow = self.is_snow(id);
        // The caller drops this state on an error.
        let symbols = OwnSymbols::of(id, &costs);
        let paying = self.play.own_symbols.replace(symbols);
        let ahead = self.play.items_ahead.take();
        let activating = self.activation_with_key(id, name);
        let activating = std::mem::replace(&mut self.play.activating, activating);
        // CR 118.12. The mana ability's own cost is not the payment it is activated for.
        let on_resolution = std::mem::replace(&mut self.play.paying_on_resolution, false);
        for item in &costs {
            if let Err(error) = self.pay_cost_item_with_choices(ctx, p, id, item)? {
                return Ok(Err(error));
            }
        }
        self.play.own_symbols = paying;
        self.play.items_ahead = ahead;
        if let Some(life) = reveal {
            let players = self.players();
            let mut n = 0;
            for &player in &players {
                if let Some(&object) = self.library(player).first() {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, object)
                        .map_err(|e| failure(format!("mana reveal: {e:?}")))?;
                    self.publish(Domain::CardRevealed { object });
                    if self.face(object).is_some_and(|f| !has_type(f, "Land")) {
                        n += 1;
                    }
                }
            }
            units.resize(n, units[0]);
            if n > 0 && life > 0 {
                crate::effects::EffectHost::emit(
                    self,
                    ctx,
                    EventBatch::from_events(vec![GameEvent::LifeChange {
                        player: p,
                        delta: life.saturating_mul(n as i64),
                    }]),
                )?;
            }
            for player in players {
                if !self.library(player).is_empty() {
                    crate::effects::EffectHost::emit(
                        self,
                        ctx,
                        EventBatch::from_events(vec![GameEvent::Draw { player }]),
                    )?;
                }
            }
        }
        for t in units {
            let mut unit = ManaUnit::new(t, id);
            if let Some(r) = &restriction {
                unit = unit.restricted(r.clone());
            }
            self.mana_pool_mut(p)
                .add(if snow { unit.snow() } else { unit });
        }
        // CR-041. Record actual activations, never previews or intrinsic lands.
        if let Some(ability) = ability {
            for effect in &ability.effect {
                if let fineprint_dsl::effect::Instruction::NativeEffect(call) = effect {
                    let mut record = crate::native::NativeRecord::from_ast(call);
                    // Historical fixed-mana opcodes predate the native.* grammar.
                    if matches!(
                        call.id.as_str(),
                        "add_mana" | "test.add_mana" | "core.add_mana"
                    ) {
                        record.key = crate::native::NativeKey::new("native.mana.add", call.version);
                    }
                    self.game.record_native(record);
                }
            }
        }
        self.mark_used(id, name);
        self.play.activating = activating;
        self.play.paying_on_resolution = on_resolution;
        self.publish(Domain::CostPaid {
            player: p,
            source: id,
            cost_kinds,
            objects: vec![id],
        });
        self.publish(Domain::AbilityActivated {
            player: p,
            source: id,
        });
        self.detect_events(&[TriggerEvent::new(vec![EventKind::Activated])
            .with_object(Some(id), Some(id))
            .with_player(p)])?;
        Ok(Ok(ManaActivation {
            library_touching: reveal.is_some(),
        }))
    }
    // CR 118.11. Build the same proposal for cost previews and real payment.
    // The latter can suspend to ask the affected player for a replacement.
    pub(super) fn apply_with_replacements(
        &mut self,
        _: PlayerId,
        _: ObjectId,
        action: &CostAction,
        objects: &[ObjectId],
        choices: Option<&mut ChoiceContext<'_>>,
    ) -> Result<Result<ManaActivation, PayError>, Interrupt> {
        let batch = match self.cost_batch(action, objects) {
            Ok(batch) => batch,
            Err(e) => return Ok(Err(e)),
        };
        if !batch.is_empty() {
            if let Some(ctx) = choices {
                let cycled = self.begin_cycled_discard(action, objects);
                crate::effects::EffectHost::emit(self, ctx, EventBatch::from_events(batch))?;
                if let Some(card) = cycled {
                    self.end_cycled_discard(card)?;
                }
            } else if self.execute(batch).is_err() {
                return Ok(Err(PayError::Unpayable));
            }
        }
        Ok(Ok(ManaActivation {
            library_touching: matches!(
                action,
                CostAction::Exile {
                    zone: Zone::Library
                }
            ),
        }))
    }

    fn cost_batch(
        &mut self,
        action: &CostAction,
        objects: &[ObjectId],
    ) -> Result<Vec<GameEvent>, PayError> {
        let mut batch = Vec::new();
        for &object in objects {
            let movement = |to, cause| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause,
            };
            batch.push(match action {
                CostAction::Tap => GameEvent::Tap { object },
                CostAction::Untap => GameEvent::Untap { object },
                CostAction::Sacrifice => movement(ZoneKind::Graveyard, ZoneChangeCause::Sacrifice),
                CostAction::Discard { .. } => {
                    movement(ZoneKind::Graveyard, ZoneChangeCause::Discard)
                }
                CostAction::Exile { .. } => movement(ZoneKind::Exile, ZoneChangeCause::Exile),
                CostAction::ReturnToHand => movement(ZoneKind::Hand, ZoneChangeCause::Other),
                CostAction::PutCounters { kind, amount } => GameEvent::AddCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::RemoveCounters { kind, amount } => GameEvent::RemoveCounters {
                    target: CounterTarget::Object(object),
                    kind: kind.clone(),
                    amount: i64::try_from(*amount).map_err(|_| PayError::Unpayable)?,
                },
                CostAction::Reveal => {
                    self.play
                        .knowledge
                        .reveal_to_all(&self.zones, object)
                        .map_err(|_| PayError::Unpayable)?;
                    self.publish(Domain::CardRevealed { object });
                    continue;
                }
            });
        }
        Ok(batch)
    }
}

/// REQ-API-002. The live World adapter reports the same output and snow status that
/// activation supplies, without tapping the real permanent during preview.
#[cfg(test)]
#[test]
fn req_api_002_host_mana_preview_matches_activation() {
    use crate::mana::{ManaType, preview_auto_tap_on};
    let (mut world, id) = super::host_tests::world(1, 0);
    let p = PlayerId::new(1);
    let card = world.zones.object(id).unwrap().card;
    let face = &mut std::sync::Arc::make_mut(&mut world.defs)
        .get_mut(&card)
        .unwrap()
        .faces[0];
    face.card_types = vec!["Land".into()];
    face.subtypes = vec!["Forest".into()];
    face.supertypes = vec!["Snow".into()];
    let cost = ManaComponent {
        snow: 1,
        ..ManaComponent::default()
    };
    assert!(preview_auto_tap_on(&world, p, (id, &cost), 1).is_empty());
    world.permanents.set_tapped(id, false).unwrap();
    let choices = preview_auto_tap_on(&world, p, (id, &cost), 1);
    assert_eq!(choices.len(), 1);
    assert_eq!(
        choices[0].produced,
        vec![ManaUnit::new(ManaType::Green, id).snow()]
    );
    assert!(!world.permanents.get(id).unwrap().status().tapped);
    let name = &choices[0].activations[0].ability_id;
    assert!(
        world
            .activate_mana_ability_with_output(p, id, name, 1)
            .is_err()
    );
    world
        .activate_mana_ability_with_output(p, id, name, 0)
        .unwrap();
    assert_eq!(world.mana_pool(p).units(), choices[0].produced);
}

#[cfg(test)]
mod keyword_tests {
    use super::*;
    use crate::resolve::ResolveState;
    use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
    use fineprint_dsl::effect::Instruction;
    fn setup(keyword_id: &str) -> (World, ObjectId) {
        let (mut w, id) = super::super::host_tests::world(2, 0);
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let mut keyword = KeywordInstanceAST::new(AbilityBase::new("a0"), keyword_id);
        let mut params = BTreeMap::from([(
            "cost".into(),
            serde_json::json!([{"cost":"PAY_MANA","mana":"{1}"}]),
        )]);
        if keyword_id == "IMPENDING" {
            params.insert("n".into(), serde_json::json!(2));
        }
        if keyword_id == "GIFT" {
            params = BTreeMap::from([("kind".into(), serde_json::json!("CARD"))]);
            f.card_types = vec!["Instant".into()];
        }
        keyword.params = Some(params);
        f.abilities = vec![AbilityAST::Keyword(keyword)];
        (w, id)
    }
    fn req(id: ObjectId, mode: &str) -> CastRequest {
        CastRequest {
            caster: PlayerId::new(1),
            object: id,
            kind: CastKind::Spell {
                cast_mode: mode.into(),
                face_index: 0,
            },
        }
    }
    /// REQ-DSL-014. CR 702.33f.
    #[test]
    fn req_cast_001_req_core_007_per_instance_history() {
        let (mut w, id) = setup("KICKER");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(mut other) = f.abilities[0].clone() else {
            unreachable!()
        };
        other.base.ability_id = "a1".into();
        f.abilities.push(AbilityAST::Keyword(other));
        let request = req(id, "NORMAL");
        let mut prop = Proposal::default();
        prop.costs.additional = vec![0, 1];
        let h = w.base_history(&request, id, &prop);
        assert_eq!(keywords::paid_times(&h, "kicker"), 2);
        assert_eq!(w.additional_cost_bases(&request, id, &prop).len(), 2);
        w.memories.get_mut_or_default(id).set_spell_history(h);
        assert_eq!(
            eval_value(
                &w,
                &context(request.caster, id),
                &ValueExpressionAST::Memory("costPaid.kicker".into())
            ),
            Ok(2)
        );
    }
    /// CR 702.56b, 702.78b. Only a paid keyword instance may see
    /// its own count even if the card has the same keyword twice.
    /// REQ-DSL-014. CR 702.56b, 702.78b.
    #[test]
    fn req_dsl_014_instance_replicate_conspire() {
        let mana = Some(BTreeMap::from([(
            "cost".into(),
            serde_json::json!({"cost":"PAY_MANA","mana":"{1}"}),
        )]));
        for (name, params, slots) in [
            ("REPLICATE", mana, vec![1, 3, 5]),
            ("CONSPIRE", None, vec![1]),
        ] {
            let (mut w, id) = setup(name);
            let card = w.zones.object(id).unwrap().card;
            let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            f.abilities = ["a0", "a1"]
                .into_iter()
                .map(|label| {
                    let mut k = KeywordInstanceAST::new(AbilityBase::new(label), name);
                    k.params = params.clone();
                    AbilityAST::Keyword(k)
                })
                .collect();
            let req = req(id, "NORMAL");
            for _ in 0..3 {
                w.mana_pool_mut(req.caster)
                    .add(ManaUnit::new(crate::mana::ManaType::Colorless, id));
            }
            let mut proposal = Proposal::default();
            proposal.costs.additional = slots;
            let count = proposal.costs.additional.len();
            assert_eq!(w.keyword_cost_spec(&req).additional_costs.len(), 2 * count);
            assert_eq!(w.additional_cost_bases(&req, id, &proposal).len(), count);
            w.mana_pool_mut(req.caster).empty();
            let h = w.base_history(&req, id, &proposal);
            let key = name.to_ascii_lowercase();
            assert_eq!(keywords::paid_times(&h, &key), count as u64);
            assert_eq!(keywords::paid_times(&h, &format!("{key}@a0.k0")), 0);
            assert_eq!(
                keywords::paid_times(&h, &format!("{key}@a1.k0")),
                count as u64
            );
        }
    }
    /// REQ-DSL-014. The discard cannot be declined, paid twice or
    /// applied to the ordinary cast from hand.
    /// REQ-DSL-014. CR 702.133a.
    #[test]
    fn req_dsl_014_action_jump_start_cost() {
        let (mut w, id) = setup("JUMP_START");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(k) = &mut f.abilities[0] else {
            unreachable!()
        };
        k.params = None;
        for mode in ["NORMAL", "JUMP_START"] {
            let request = req(id, mode);
            assert!(w.keyword_cost_spec(&request).additional_costs.is_empty());
            let nodes = w.cost_nodes(&request, None);
            assert!(matches!(nodes.first(), Some(CostAST::PayMana { .. })));
            assert_eq!(
                nodes
                    .iter()
                    .filter(|c| matches!(c, CostAST::Discard { .. }))
                    .count(),
                usize::from(mode == "JUMP_START")
            );
            let h = w.base_history(&request, id, &Proposal::default());
            assert_eq!(
                keywords::was_cast_with(&h, "jump_start"),
                mode == "JUMP_START"
            );
        }
    }
    /// REQ-DSL-014. CR 702.109a.
    #[test]
    fn req_cast_001_alternative_cost_per_instance() {
        let (mut w, id) = setup("DASH");
        let card = w.zones.object(id).unwrap().card;
        let f = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        let AbilityAST::Keyword(mut other) = f.abilities[0].clone() else {
            unreachable!()
        };
        other.base.ability_id = "a1".into();
        other.params.as_mut().unwrap().insert(
            "cost".into(),
            serde_json::json!([{"cost":"PAY_MANA","mana":"{0}"}]),
        );
        f.abilities.push(AbilityAST::Keyword(other));
        let request = req(id, "DASH");
        assert!(w.affordable(&request));
        let mut proposal = Proposal::default();
        for (index, generic) in [(0, 1), (1, 0)] {
            proposal.costs.alternative = Some(index);
            let ManaPart::Payable(cost) = w.cost_basis(&request, id, &proposal).mana else {
                unreachable!()
            };
            assert_eq!(cost.generic, generic);
            let history = w.base_history(&request, id, &proposal);
            assert!(history.costs_paid.contains(&format!("alternative.{index}")));
        }
    }
    /// REQ-DSL-014. CR 702.109a, 702.152a, 702.185a.
    #[test]
    fn req_cast_002_req_dsl_014_delayed_at_entry() {
        for name in ["DASH", "BLITZ", "WARP"] {
            let (mut w, id) = setup(name);
            let mut h = SpellHistory::default();
            keywords::record_spell_history(&mut h, Some(name), &[]);
            let p = PlayerId::new(1);
            w.cost_entry(
                &mut ChoiceContext::auto_default(),
                id,
                p,
                &h,
                BTreeMap::new(),
            )
            .unwrap();
            assert!(w.play.delayed_costs.contains_key(&id));
            assert!(w.play.waiting.is_empty());
            w.phase_triggers(fineprint_dsl::ability::StepId::End);
            assert_eq!(w.play.waiting.len(), 1);
            assert!(w.play.delayed_costs.is_empty());
        }
    }
    /// REQ-DSL-014. CR 702.174a.
    #[test]
    fn req_cast_002_gift_bound_before_resolution() {
        let (mut w, id) = setup("GIFT");
        let request = req(id, "NORMAL");
        let stack = w.put_on_stack(&request);
        w.memories
            .get_mut_or_default(stack)
            .set_choice("gift", crate::memory::ChoiceValue::Player(PlayerId::new(2)));
        w.finish_entry(&request, stack, &Proposal::default())
            .unwrap();
        assert!(matches!(
            w.stack_entry(stack).unwrap().instructions.first(),
            Some(Instruction::Draw { .. })
        ));
    }
    /// REQ-DSL-014. CR 702.176a.
    #[test]
    fn req_cast_002_req_layer_001_impending() {
        let (mut w, id) = setup("IMPENDING");
        let mut h = SpellHistory::default();
        keywords::record_spell_history(&mut h, Some("IMPENDING"), &[]);
        let counters = w.cost_entry_counters(id, PlayerId::new(1), &h).unwrap();
        w.cost_entry(
            &mut ChoiceContext::auto_default(),
            id,
            PlayerId::new(1),
            &h,
            counters,
        )
        .unwrap();
        assert_eq!(w.events.markers().counter(id, "time"), 2);
        assert!(
            !w.object(id)
                .unwrap()
                .characteristics
                .card_types
                .contains("Creature")
        );
        w.execute_one(GameEvent::RemoveCounters {
            target: CounterTarget::Object(id),
            kind: "time".into(),
            amount: 2,
        })
        .unwrap();
        assert!(!w.play.cost_layers.contains_key(&id));
    }
}

#[cfg(test)]
mod own_symbol_tests {
    use super::*;
    use crate::choice::ChoiceResponse;
    use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect};
    use crate::txn::Transactional;
    use fineprint_base::ids::EffectId;
    use serde_json::{Value, json};

    /// REQ-CAST-001, REQ-DSL-007, CR 118.3, 118.11, 734.1: a replacement that removes the source
    /// when its {T} is paid early makes the cost unpayable. Nothing happens to an object that is
    /// gone, the activation is reversed without an error, and no symbol tracking is left. (No
    /// printed or injected replacement can do this, so the effect is registered directly.)
    #[test]
    fn req_cast_001_source_removed_by_its_early_tap() {
        let p = PlayerId::new(1);
        let me = json!({"ref":"SELF"});
        let one = json!({"LITERAL":1});
        let here =
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
        let sacrifice = json!({"cost":"SACRIFICE","selector":me,"count":one});
        let exile = json!({"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":here,
            "minTotalMV":one});
        let (tap, untap) = (json!({"cost":"TAP_SOURCE"}), json!({"cost":"UNTAP_SOURCE"}));
        let shapes: Vec<Value> = [sacrifice, exile]
            .iter()
            .flat_map(|moving| {
                [
                    json!([moving, tap]),
                    json!([moving, tap, untap]),
                    json!([{"cost":"COMPOSITE","costs":[moving, tap]}]),
                ]
            })
            .collect();
        for cost in shapes {
            for removed in [false, true] {
                let (mut w, id) = super::super::host_tests::world(2, 0);
                let card = w.zones.object(id).unwrap().card;
                let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
                face.card_types = vec!["Artifact".into()];
                face.abilities = serde_json::from_value(json!([{"kind":"ACTIVATED",
                    "abilityId":"go","cost":cost,"effect":[]}]))
                .unwrap();
                w.permanents.set_tapped(id, false).unwrap();
                if removed {
                    let matcher = EventMatcher::new(BusEventKind::Tap);
                    let instead = Action::Instead(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest::new(ZoneKind::Hand),
                        cause: ZoneChangeCause::Other,
                    }]);
                    let effect = ReplacementEffect::new(EffectId::new(900), matcher, instead);
                    w.replacements.add(effect).unwrap();
                }
                let before = w.state_hash();
                let go = ChoiceResponse::Activate {
                    object: id,
                    ability_id: "go".into(),
                };
                w.perform(p, &go, &mut ChoiceContext::auto_default())
                    .unwrap_or_else(|e| panic!("{cost}: {e:?}"));
                assert_eq!(w.play.reversed, removed, "{cost}");
                assert!(w.play.error.is_none() && w.play.own_symbols.is_none());
                assert_eq!(w.permanents.get(id).is_some(), removed, "{cost}");
                assert_eq!(w.state_hash() == before, removed, "{cost}");
            }
        }
    }

    /// A world with P1's untapped artifact, and that artifact.
    fn artifact() -> (World, ObjectId) {
        let (mut w, id) = super::super::host_tests::world(3, 0);
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
            vec!["Artifact".into()];
        w.permanents.set_tapped(id, false).unwrap();
        (w, id)
    }
    /// P1 pays one item with the default answers.
    fn pay_item(w: &mut World, id: ObjectId, item: Value) -> ManaActivation {
        let item: CostAST = serde_json::from_value(item).unwrap();
        w.pay_cost_item_with_choices(
            &mut ChoiceContext::auto_default(),
            PlayerId::new(1),
            id,
            &item,
        )
        .expect("no question")
        .expect("paid")
    }

    /// REQ-CAST-001, REQ-CORE-001, CR 613.1, 601.2h: which static abilities let the search for
    /// payable picks work on one look at the board: those that change others by a fixed amount for
    /// as long as their source stays. With any other the answer is that anything may change.
    #[test]
    fn req_cast_001_static_abilities_that_only_end_when_their_source_leaves() {
        let p = PlayerId::new(1);
        let creatures = json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"});
        let count = json!({"COUNT":creatures});
        let boost = |affected: &Value, power: &Value, toughness: &Value| {
            json!({"kind":"STATIC","abilityId":"b","effects":[{"type":"CHAR","layer":"7c",
                "affected":affected,
                "modification":{"op":"MODIFY_PT","power":power,"toughness":toughness}}]})
        };
        let (one, me) = (json!(1), json!({"ref":"SELF"}));
        let plain = boost(&creatures, &one, &one);
        let with = |key: &str, value: Value| {
            let mut ability = plain.clone();
            ability[key] = value;
            ability
        };
        let truth = json!({"pred":"COMPARE","cmp":"GE","lhs":{"LITERAL":1},"rhs":{"LITERAL":1}});
        let flying = json!({"kind":"KEYWORD","abilityId":"k","keyword":"FLYING"});
        let mut sometimes = flying.clone();
        sometimes["condition"] = truth.clone();
        let mut gives = plain.clone();
        gives["effects"][0]["layer"] = json!("6");
        gives["effects"][0]["modification"] = json!({"op":"ADD_KEYWORD","keyword":"FLYING"});
        let untapped = json!({"zones":["BATTLEFIELD"],"pred":"UNTAPPED"});
        let large = json!({"zones":["BATTLEFIELD"],"pred":"POWER","cmp":"GE","value":count});
        let mut extra = plain.clone();
        extra["effects"][0]["modification"]["amount"] = json!(1);
        let same = {
            let mut ability = plain.clone();
            let mut second = ability["effects"][0].clone();
            second["affected"] = json!({"sameAsLayer":"7b"});
            ability["effects"][0]["layer"] = json!("7b");
            ability["effects"][0]["modification"]["op"] = json!("SET_BASE_PT");
            ability["effects"] = json!([ability["effects"][0], second]);
            ability
        };
        let host = json!({"ref":"EQUIPPED"});
        let other = json!({"ref":"CONTROLLER"});
        // The ability, and whether its source is a mover up to the last layer; `None`: anything
        // may change.
        for (ability, want) in [
            (plain.clone(), Some(true)),
            (boost(&me, &one, &one), Some(true)),
            (boost(&host, &json!({"LITERAL":2}), &one), Some(true)),
            (with("functionsIn", json!(["BATTLEFIELD"])), Some(true)),
            (flying, Some(false)),
            (with("functionsIn", json!(["GRAVEYARD"])), None),
            (
                with("functionsIn", json!(["BATTLEFIELD", "GRAVEYARD"])),
                None,
            ),
            (with("condition", truth), None),
            (sometimes, None),
            (gives, None),
            (same, None),
            (extra, None),
            (boost(&other, &one, &one), None),
            (boost(&untapped, &one, &one), None),
            (boost(&large, &one, &one), None),
            (boost(&creatures, &count, &one), None),
            (boost(&creatures, &one, &count), None),
        ] {
            let (mut w, id) = artifact();
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities = vec![serde_json::from_value(ability.clone()).unwrap()];
            let got = w.permanents_that_change_others(p, Layer::L7d);
            let mover = got.as_ref().map(|ids| ids.contains(&id));
            assert_eq!(mover, want, "{ability}");
            // Which types an object has is decided before.
            if want == Some(true) {
                let early = w.permanents_that_change_others(p, Layer::L4);
                assert_eq!(early.map(|ids| ids.contains(&id)), Some(false), "{ability}");
            }
        }
    }

    /// REQ-CAST-001, REQ-LAYER-001, CR 613.7a, 601.2h: of the effects in force, one of a resolved
    /// spell stays whoever leaves. One of a static ability is known only if it is printed on a
    /// permanent that the search takes for a mover.
    #[test]
    fn req_cast_001_effects_in_force_during_a_payment() {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let p = PlayerId::new(1);
        let boost = json!({"kind":"STATIC","abilityId":"b","effects":[{"type":"CHAR",
            "layer":"7c","affected":{"ref":"SELF"},
            "modification":{"op":"MODIFY_PT","power":1,"toughness":1}}]});
        for (printed, granted, top, known) in [
            (true, None, Layer::L7c, true),
            (false, None, Layer::L7c, false),
            (true, Some(false), Layer::L7c, true),
            (true, Some(true), Layer::L7c, false),
            (true, Some(true), Layer::L7b, true),
        ] {
            let (mut w, id) = artifact();
            let card = w.zones.object(id).unwrap().card;
            let ability: AbilityAST = serde_json::from_value(boost.clone()).unwrap();
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.abilities = printed.then(|| ability.clone()).into_iter().collect();
            let timestamp = w.game.issue_timestamp().unwrap();
            let origin = match granted {
                None => EffectOrigin::Static { granted_at: None },
                Some(false) => EffectOrigin::Resolved,
                Some(true) => EffectOrigin::Static {
                    granted_at: Some(timestamp),
                },
            };
            let link = (origin != EffectOrigin::Resolved)
                .then(|| crate::state::GeneratingAbility::new(id, ability));
            let effect = ContinuousEffect {
                source: Some(id),
                controller: p,
                timestamp,
                layer: Layer::L7c,
                is_cda: false,
                origin,
                affected: Affected::Objects([id].into()),
                modification: LayerModification::ModifyPt {
                    power: 1,
                    toughness: 1,
                },
            };
            w.game.register_effect(effect, link).unwrap();
            let movers = w.permanents_that_change_others(p, top);
            assert_eq!(movers.is_some(), known, "{printed} {granted:?} {top:?}");
        }
    }

    /// REQ-CAST-001, CR 118.11, 614.6: an effect registered for a move, a tap or an untap may keep
    /// what a cost moves or changes; one for another event doesn't.
    #[test]
    fn req_cast_001_registered_replacements_of_a_payment() {
        for (kind, want) in [
            (BusEventKind::ZoneChange, true),
            (BusEventKind::Tap, true),
            (BusEventKind::Untap, true),
            (BusEventKind::Draw, false),
        ] {
            let (mut w, _) = artifact();
            assert!(!w.cost_effects_may_be_replaced());
            let instead = Action::Instead(vec![]);
            let matcher = EventMatcher::new(kind);
            let effect = ReplacementEffect::new(EffectId::new(900), matcher, instead);
            w.replacements.add(effect).unwrap();
            assert_eq!(w.cost_effects_may_be_replaced(), want, "{kind:?}");
        }
    }

    /// REQ-DSL-007, REQ-DSL-014, CR 702.184a: only a permanent tapped for the cost is remembered
    /// as "that creature", not one that is sacrificed for it.
    #[test]
    fn req_dsl_007_only_a_tap_is_remembered_as_tapped() {
        let here =
            json!({"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}});
        for (kind, remembered) in [("SACRIFICE", false), ("TAP_OBJECTS", true)] {
            let (mut w, id) = artifact();
            pay_item(
                &mut w,
                id,
                json!({"cost":kind,"selector":here,"count":{"LITERAL":1}}),
            );
            let memory = w.memories.get(id).and_then(|m| m.choice("cost.tapped"));
            assert_eq!(memory.is_some(), remembered, "{kind}");
        }
    }

    /// REQ-CAST-001, REQ-DSL-007, CR 734.1: cards exiled from a library for a cost are reported,
    /// so that this is not reversed: for a number of cards and for a total mana value.
    #[test]
    fn req_cast_001_a_payment_from_the_library_is_reported() {
        let library = |amount: &str| {
            json!({"cost":"EXILE_FROM_ZONE","zone":"LIBRARY","selector":{"zones":["LIBRARY"]},
                amount:{"LITERAL":1}})
        };
        for (item, touches) in [
            (library("count"), true),
            (library("minTotalMV"), true),
            (
                json!({"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}),
                false,
            ),
        ] {
            let (mut w, id) = artifact();
            let cards = w.library(PlayerId::new(1)).len();
            let paid = pay_item(&mut w, id, item.clone());
            assert_eq!(paid.library_touching, touches, "{item}");
            assert_eq!(w.library(PlayerId::new(1)).len() < cards, touches, "{item}");
        }
    }
}
