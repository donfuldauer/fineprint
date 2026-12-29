// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Pay priority actions without creating a spell, activation, or cast trigger.
use super::play::{has_type, keyword};
use super::*;
use crate::actions::{ActionHost, FaceDownOrigin};
use crate::casting::{self, CostBasis, LockedCost, ManaPart, PayOutcome, PayState};
use crate::choice::*;
use crate::effects::StateHost;
use crate::mana::{SpendPurpose, preview_auto_tap_with};
use crate::state::DesignationValue;
use crate::txn::Transactions;
use fineprint_dsl::ability::{AbilityAST, CostAST};
use fineprint_dsl::mana::ManaCostDSL;

pub(super) struct Route {
    route_kind: String,
    costs: Vec<CostAST>,
    pub(super) mega: bool,
    pub(super) end_group: Option<fineprint_base::ids::Timestamp>,
    pub(super) counters: Option<i64>,
    minimum_x: Option<u64>,
}

impl Route {
    fn mana(route_kind: &str, mana: ManaCostDSL) -> Self {
        Self {
            route_kind: route_kind.into(),
            costs: vec![CostAST::PayMana { mana }],
            mega: false,
            end_group: None,
            counters: None,
            minimum_x: None,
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

    fn action_routes(&self, p: PlayerId, id: ObjectId, kind: &str) -> Vec<Route> {
        if kind == "END_EFFECT" {
            return self
                .end_routes(p)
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
        if let Some(half) = crate::layouts::actions::parse_unlock_kind(kind) {
            return self
                .may_unlock(id, p, half)
                .then(|| self.special_cost(id, kind))
                .flatten()
                .map(|m| Route::mana(kind, m))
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
                routes.push(Route::mana(profile, mana.clone()));
            }
        } else if !self
            .zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Hand(p))
        {
            return routes;
        }
        for a in &face.abilities {
            let AbilityAST::Keyword(k) = a else {
                continue;
            };
            if if up {
                !matches!(k.keyword.as_str(), "MORPH" | "DISGUISE")
            } else {
                k.keyword != kind
            } {
                continue;
            }
            let Some(params) = &k.params else {
                continue;
            };
            if kind == "FORETELL" {
                if self.special_cost(id, kind).is_some()
                    && let Ok(m) = ManaCostDSL::parse("{2}")
                {
                    routes.push(Route::mana(kind, m));
                }
                continue;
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
            let Some(value) = params.get("cost") else {
                continue;
            };
            let costs = if let Some(text) = value.as_str() {
                let Ok(mana) = ManaCostDSL::parse(text) else {
                    continue;
                };
                vec![CostAST::PayMana { mana }]
            } else if let Ok(nodes) = serde_json::from_value::<Vec<CostAST>>(value.clone()) {
                nodes
            } else if let Ok(node) = serde_json::from_value::<CostAST>(value.clone()) {
                vec![node]
            } else {
                continue;
            };
            if costs.is_empty() {
                continue;
            }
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

    fn special_purpose(&self, p: PlayerId, id: ObjectId, kind: &str) -> SpendPurpose {
        use crate::interp::InterpEnv;
        let mut purpose = SpendPurpose::new(["special"]);
        if kind == "TURN_FACE_UP" {
            purpose.tags.insert("special:face-up".into());
            if self
                .object(id)
                .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
            {
                purpose.tags.insert("special:creature-up".into());
            }
        }
        self.spending_permissions(p, &mut purpose);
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
                    let mut scratch = self.clone();
                    if (cost.life_payment() > 0
                        && scratch.pay_life(p, cost.life_payment()).is_err())
                        || cost
                            .other()
                            .iter()
                            .any(|node| scratch.pay_cost_item(p, id, node).is_err())
                    {
                        return false;
                    }
                    !preview_auto_tap_with(
                        scratch.mana_pool(p),
                        &scratch.mana_sources(p),
                        |s| scratch.mana_ability_uses_up_source(p, s.source, &s.ability_id),
                        m,
                        &scratch.special_purpose(p, id, kind),
                        1,
                    )
                    .is_empty()
                })
            })
            .collect()
    }

    pub(super) fn pay_special(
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
        let purpose = casting::PaymentUse::Special(self.special_purpose(p, id, kind));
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
