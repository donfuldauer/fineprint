// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve active replacement definitions at live event boundaries (REQ-EVENT-001).
use super::work_limits::Fault;
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, DefinitionError,
    PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::effects::EffectHost;
use crate::events::CounterTarget;
use crate::replacement::{Tier, choose_replacement, tier_from_ability};
use fineprint_dsl::ability::{
    AbilityAST, EventKind, EventSubject, FilterValue as Field, ReplacementAbilityAST, ReplacementOp,
};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerGroup, ReferenceAST};
use std::collections::BTreeSet;

mod sba;
pub(super) use sba::LiveRedirects;

#[derive(Clone)]
struct Rule {
    source: ObjectId,
    controller: PlayerId,
    ability: ReplacementAbilityAST,
}

impl Rule {
    fn tier(&self) -> Tier {
        // CR 616.1d.
        if self.transforms() {
            return Tier::BackFaceEtb;
        }
        tier_from_ability(self.ability.is_self_replacement, self.ability.tier_hint)
    }
    fn field(&self, key: &str) -> Option<&Field> {
        self.ability.replace_with.iter().find_map(|op| match op {
            ReplacementOp::ModifyEvent { set } => set.get(key),
            _ => None,
        })
    }
    /// Whether the permanent enters transformed (CR 701.27j, 702.145b).
    fn transforms(&self) -> bool {
        matches!(self.field("transformed"), Some(Field::Bool(true)))
    }
    /// Why this ability can't be carried out.
    fn fault(&self, message: &str) -> DefinitionError {
        DefinitionError::new(message)
            .of_ability(&self.ability.base.ability_id)
            .of_object(Some(self.source))
    }
    fn filter(&self, key: &str) -> Option<&Field> {
        self.ability.matcher.filters.as_ref()?.get(key)
    }
    fn self_only(&self) -> bool {
        matches!(
            self.ability.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
    }
    fn matches(&self, w: &World, id: ObjectId) -> bool {
        if w.zones.object(id).is_some_and(|o| {
            !w.influence(
                self.controller,
                w.live_controller(id).unwrap_or(o.controller),
            )
        }) {
            return false;
        }
        if self.self_only() {
            return self.source == id;
        }
        let EventSubject::Object(sel) = &self.ability.matcher.affected else {
            return false;
        };
        let ctx = w.linked_context(self.controller, self.source);
        // CR 614.12. A replacement's affected subject is bound by the
        // event, including an entrant currently on the stack. Only an
        // explicit zone filter restricts the proposed object's residency.
        let mut sel = sel.clone();
        if let ObjectSelectorAST::Filter(filter) = &mut sel
            && filter.zones.is_none()
            && let Some(o) = crate::interp::InterpEnv::object(w, id)
        {
            filter.zones = Some(vec![o.zone]);
        }
        crate::interp::select_objects(w, &ctx, &sel).is_ok_and(|set| set.items.contains(&id))
    }
    /// Whether an event affecting player `p` is in this rule's scope.
    fn matches_player(&self, w: &World, p: PlayerId) -> bool {
        let affected = match self.ability.matcher.affected {
            EventSubject::Players(PlayerGroup::AllPlayers) => true,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller)) => {
                self.controller == p
            }
            _ => false,
        };
        let player = match self.filter("player") {
            Some(Field::Name(v)) if v == "CONTROLLER" => self.controller == p,
            None | Some(Field::Any) => true,
            _ => false,
        };
        affected && player && w.influence(self.controller, p)
    }
}

pub(super) fn ask(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    payload: ChoicePayload,
    default: ChoiceResponse,
) -> Result<ChoiceResponse, Interrupt> {
    ask_with_reason(c, p, source, payload, default, "CR 616.1")
}

fn ask_with_reason(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    payload: ChoicePayload,
    default: ChoiceResponse,
    cr: &str,
) -> Result<ChoiceResponse, Interrupt> {
    c.ask(PendingChoiceRequest {
        request_id: c.next_request_id(),
        chooser: p,
        choice_type: default.choice_type(),
        reason: ChoiceReason {
            cr: cr.into(),
            source: Some(source),
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: default,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload,
    })
}

pub(super) fn text(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    kind: &str,
    values: Vec<String>,
) -> Result<String, Interrupt> {
    let first = values
        .first()
        .ok_or_else(|| broken("empty choice domain"))?
        .clone();
    let response = ask(
        c,
        p,
        source,
        ChoicePayload::ChooseOptionOrValue {
            option_type: kind.into(),
            allowed: AllowedValues::Texts(values),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(first),
        },
    )?;
    match response {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(t),
        } => Ok(t),
        _ => Err(failure("expected replacement value".into())),
    }
}

// CR 616.1a–e. Filter to the first available tier, then ask the affected
// player. A decline is scoped to the proposed event, not a future event.
fn select<'a>(
    world: &World,
    choices: &mut ChoiceContext<'_>,
    player: PlayerId,
    event: &GameEvent,
    mut options: Vec<&'a Rule>,
) -> Result<Option<(&'a Rule, bool)>, Interrupt> {
    let Some(tier) = options.iter().map(|r| r.tier()).min() else {
        return Ok(None);
    };
    options.retain(|r| r.tier() == tier);
    let i = choose_replacement(
        choices,
        event,
        player,
        options
            .iter()
            .map(|r| format!("{}:{}", r.source.get(), r.ability.base.ability_id))
            .collect(),
    )?;
    let r = options[i];
    // CR 702.104a. The affected player orders replacements and chooses
    // the opponent. That opponent decides whether to pay tribute.
    let chooser = if matches!(r.field("chooseOpponent"), Some(Field::Bool(true)))
        && matches!(r.field("decidedBy"),Some(Field::Name(key)) if key == "CHOSEN_OPPONENT")
    {
        let players: Vec<_> = crate::interp::InterpEnv::players(world)
            .into_iter()
            .filter(|&p| crate::casting::CastState::are_opponents(world, player, p))
            .collect();
        match players.as_slice() {
            [] => return Ok(Some((r, false))),
            [only] => *only,
            [first, ..] => {
                let default = ChoiceResponse::SubmitPlayer { player: *first };
                let ChoiceResponse::SubmitPlayer { player } = ask(
                    choices,
                    player,
                    r.source,
                    ChoicePayload::ChoosePlayer { players },
                    default,
                )?
                else {
                    return Err(failure("expected opponent".into()));
                };
                player
            }
        }
    } else {
        player
    };
    let accepted = r.ability.optional != Some(true)
        || ask(
            choices,
            chooser,
            r.source,
            ChoicePayload::ChooseOptionalTrigger {
                description: r.ability.base.ability_id.clone(),
            },
            ChoiceResponse::No,
        )? == ChoiceResponse::Yes;
    Ok(Some((r, accepted)))
}

/// The abilities that the keywords among `abilities` with an entry replacement stand for
/// (CR 614.1c, 702.43a).
fn entry_keyword_abilities(abilities: &[AbilityAST]) -> Vec<AbilityAST> {
    let mut expanded = vec![];
    for a in abilities {
        if let AbilityAST::Keyword(k) = a
            && matches!(
                k.keyword.as_str(),
                "MODULAR"
                    | "FADING"
                    | "VANISHING"
                    | "GRAFT"
                    | "BLOODTHIRST"
                    | "SUNBURST"
                    | "UNLEASH"
                    | "AMPLIFY"
                    | "DEVOUR"
                    | "TRIBUTE"
                    | "RIOT"
                    | "RAVENOUS"
                    | "READ_AHEAD"
                    | "REMADE"
                    | "DAYBOUND_AND_NIGHTBOUND"
            )
            && let Ok(e) = combat::ALL_KEYWORDS.expand(k)
        {
            expanded.extend(e.abilities);
        }
    }
    expanded
}

/// Whether the printed ability `a` has a limited number of uses. Nothing counts them and the rules
/// know no such limit for a static ability (CR 604.2, 701.19b), so play leaves the ability out, the
/// loop detector doesn't look at it and registration refuses it (REQ-ING-008; docs/DECISIONS.md
/// "#451"). An injected effect with such a limit is on the event bus and never comes here.
pub(super) fn has_limited_uses(a: &ReplacementAbilityAST) -> bool {
    a.shield.is_some()
}

/// The replacements among `abilities` of `source` that modify how that permanent itself enters
/// (CR 614.1c, 614.12), those its keywords stand for included.
fn own_entry_rules(source: ObjectId, controller: PlayerId, abilities: &[AbilityAST]) -> Vec<Rule> {
    abilities
        .iter()
        .chain(&entry_keyword_abilities(abilities))
        .filter_map(|a| match a {
            AbilityAST::Replacement(a)
                if a.matcher.event == EventKind::Enters && !has_limited_uses(a) =>
            {
                Some(Rule {
                    source,
                    controller,
                    ability: a.clone(),
                })
            }
            _ => None,
        })
        .filter(Rule::self_only)
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(super) struct Entry {
    pub(super) controller: Option<PlayerId>,
    pub(super) loyalty_reduction: i64,
    copy: Option<(ObjectId, crate::layers::CopiableValues)>,
    /// It enters with its back face up.
    transformed: bool,
    values: Vec<(String, crate::memory::ChoiceValue)>,
    counters: Vec<(String, i64)>,
    counts: BTreeMap<String, i64>,
    /// It enters tapped (CR 110.5b, 614.1d).
    tapped: bool,
    /// It is a created token: only a card type among its copiable values gives it intrinsic
    /// counters. For a card, the evaluated types decide alone.
    token: bool,
}

impl Entry {
    /// Whether no replacement changed how the object enters.
    fn is_unchanged(&self) -> bool {
        self.controller.is_none()
            && self.loyalty_reduction == 0
            && self.copy.is_none()
            && !self.transformed
            && !self.tapped
            && self.values.is_empty()
            && self.counters.is_empty()
            && self.counts.is_empty()
    }
}

/// An entry whose plan is being made (CR 616.1).
struct Planning {
    object: ObjectId,
    /// Who it would enter under, by the replacements applied so far.
    controller: PlayerId,
    rules: Vec<Rule>,
    /// The rules that had their one opportunity (CR 614.5).
    used: BTreeSet<(ObjectId, String)>,
    plan: Entry,
}

impl Planning {
    fn new(object: ObjectId, controller: PlayerId, rules: Vec<Rule>, token: bool) -> Planning {
        Planning {
            object,
            controller,
            rules,
            used: BTreeSet::new(),
            plan: Entry {
                token,
                ..Entry::default()
            },
        }
    }
}

/// How far [`World::advance_entry`] goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Advance {
    /// To the end of the plan.
    Finish,
    /// While an effect that changes who controls the entrant can apply (CR 616.1b).
    SettleControl,
    /// To the end of the plan, or until the entrant would enter under another player.
    WhileController,
}

impl World {
    fn rules_for(&self, event: EventKind) -> Vec<Rule> {
        self.rules_for_entrant(event, None, false)
    }
    /// The keyword abilities that replace `event` from the one zone they function in, read from
    /// the live characteristics of the objects there (CR 113.6b, 702.52a, 702.88a, 702.89a).
    fn keyword_rules(&self, event: EventKind) -> Vec<Rule> {
        let (keyword, kind) = match event {
            EventKind::Drawn => ("DREDGE", ZoneKind::Graveyard),
            EventKind::ZoneChange => ("REBOUND", ZoneKind::Stack),
            EventKind::Destroyed => ("UMBRA_ARMOR", ZoneKind::Battlefield),
            _ => return vec![],
        };
        let ids: Vec<_> = match kind {
            ZoneKind::Graveyard => self
                .zones
                .players()
                .into_iter()
                .filter(|&p| !self.graveyard_abilities_lost(p))
                .flat_map(|p| self.zones.contents(ZoneId::Graveyard(p)))
                .collect(),
            ZoneKind::Stack => self.zones.contents(ZoneId::Stack),
            _ => self.zones.contents(ZoneId::Battlefield),
        };
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|&id| {
                !self.zones.object(id).is_some_and(|o| o.face_down)
                    && !self
                        .permanents
                        .get(id)
                        .is_some_and(|p| p.status().phased_out || p.status().face_down)
            })
            .collect();
        if ids.is_empty() {
            return vec![];
        }
        let board = Board::of(self);
        let mut values = crate::layers::evaluate_live(&board.static_inputs(), &ids, None);
        let mut rules = vec![];
        for source in ids {
            let Some(value) = values
                .remove(&source)
                .map(|(v, _)| v)
                .or_else(|| board.live_value(source))
            else {
                continue;
            };
            let keywords: Vec<_> = value
                .characteristics
                .abilities
                .iter()
                .filter_map(|a| match a {
                    AbilityAST::Keyword(k) if k.keyword == keyword => Some(k.clone()),
                    _ => None,
                })
                .collect();
            let Ok(expansion) = combat::ALL_KEYWORDS.expand_all(&keywords) else {
                continue;
            };
            let Some(record) = self.zones.object(source) else {
                continue;
            };
            rules.extend(
                expansion
                    .replacements()
                    .into_iter()
                    .filter(|a| a.matcher.event == event)
                    .map(|a| Rule {
                        source,
                        controller: value.controller.unwrap_or(record.owner),
                        ability: a.clone(),
                    }),
            );
        }
        rules
    }

    /// Whether the condition of `rule` holds for its source now.
    fn rule_condition_holds(&self, rule: &Rule) -> bool {
        rule.ability.base.condition.as_ref().is_none_or(|pred| {
            let ctx = self.linked_context(rule.controller, rule.source);
            crate::interp::InterpEnv::object(self, rule.source).is_some_and(|o| {
                crate::interp::eval_predicate_object(self, &ctx, pred, &o).unwrap_or(false)
            })
        })
    }

    /// CR 614.6. Carries out what happens instead of the replaced event. CR 614.5: the rule can't
    /// apply again to an event inside its own body. CR 400.7j: a later instruction that names the
    /// source finds the object it became in the public zone the body moved it to.
    fn run_instead(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        rule: &Rule,
        instructions: &[fineprint_dsl::effect::Instruction],
    ) -> Result<(), Interrupt> {
        self.play
            .hooks
            .replacing
            .push((rule.source, rule.ability.base.ability_id.clone()));
        let mut ctx = environment::context(rule.controller, rule.source);
        let log = self.events.log().len();
        let outer = self.play.hooks.flow.effect_start.replace(log);
        let outcome = instructions.iter().try_for_each(|i| {
            if self.work_spent() {
                return Ok(());
            }
            self.instruction(choices, &ctx, i)?;
            if let Some(old) = ctx.source
                && self.zones.object(old).is_none()
                && let Some(new) = self.public_successor(old)
            {
                super::activated_keywords::follow_to(&mut ctx, new);
            }
            Ok(())
        });
        self.play.hooks.flow.effect_start = outer;
        self.play.hooks.replacing.pop();
        outcome
    }

    /// Whether spell `id` was cast from `zone` of its controller. The event log keeps the move
    /// that put it onto the stack (CR 601.2a); a copy of a spell was not moved there.
    fn spell_cast_from(&self, id: ObjectId, zone: ZoneKind) -> bool {
        self.zones.object(id).is_some_and(|o| {
            o.zone == ZoneId::Stack
                && (zone != ZoneKind::Hand || o.controller == o.owner)
                && self
                    .events
                    .log()
                    .batches()
                    .iter()
                    .rev()
                    .flat_map(|b| &b.events)
                    .find_map(|e| match e.outcome {
                        crate::events::Outcome::ZoneChange(m) if m.new == id && m.old != id => {
                            Some(m.from.kind())
                        }
                        _ => None,
                    })
                    == Some(zone)
        })
    }

    /// CR 614.8, 701.8b. Registers, for one proposed batch or one state-based-action pass, the
    /// live abilities that replace a destruction. Returns each effect with the permanents that
    /// lose their marked damage when it is applied; the caller removes the effects again.
    pub(super) fn destruction_effects(
        &self,
        registry: &mut crate::replacement::ReplacementRegistry,
    ) -> Result<Vec<(fineprint_base::ids::EffectId, Vec<ObjectId>)>, Interrupt> {
        use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect, Shield};
        use fineprint_base::ids::EffectId;
        use fineprint_dsl::effect::Instruction;
        let select = |ctx: &crate::interp::EvalContext, sel: &ObjectSelectorAST| {
            crate::interp::select_objects(self, ctx, sel).map(|set| {
                set.items
                    .into_iter()
                    .filter(|&id| {
                        self.permanents
                            .get(id)
                            .is_some_and(|p| !p.status().phased_out)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let mut added = vec![];
        let mut next = u64::MAX;
        for rule in self.rules_for(EventKind::Destroyed) {
            let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice()
            else {
                continue;
            };
            let EventSubject::Object(affected) = &rule.ability.matcher.affected else {
                continue;
            };
            if rule.ability.optional == Some(true)
                || rule
                    .ability
                    .matcher
                    .filters
                    .as_ref()
                    .is_some_and(|f| !f.is_empty())
                || !self.rule_condition_holds(&rule)
            {
                continue;
            }
            let ctx = self.linked_context(rule.controller, rule.source);
            let mut healed = vec![];
            let mut events = vec![];
            let mut known = true;
            for i in instructions {
                match i {
                    // CR 101.2, 614.6. A part of the new event that can't happen is ignored.
                    Instruction::Destroy {
                        objects,
                        no_regeneration: None | Some(false),
                    } => events.extend(
                        select(&ctx, objects)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|&id| {
                                !self.prohibited(&crate::effects::Prohibited::Destroy(id))
                            })
                            .map(|object| GameEvent::ZoneChange {
                                object,
                                request: MoveRequest::new(ZoneKind::Graveyard),
                                cause: ZoneChangeCause::Destroy,
                            }),
                    ),
                    Instruction::NativeEffect(n) if n.id == "native.damage.remove_all" => {
                        let objects = n
                            .params
                            .get("objects")
                            .and_then(|v| serde_json::from_value(v.clone()).ok());
                        match objects {
                            Some(sel) => healed.extend(select(&ctx, &sel).unwrap_or_default()),
                            None => known = false,
                        }
                    }
                    _ => known = false,
                }
            }
            if !known {
                continue;
            }
            for object in select(&ctx, affected).unwrap_or_default() {
                if !rule.matches(self, object) {
                    continue;
                }
                // CR 701.8b. Both an effect and lethal damage or deathtouch destroy.
                for cause in [ZoneChangeCause::Destroy, ZoneChangeCause::StateBasedDestroy] {
                    while registry.get(EffectId::new(next)).is_some() {
                        next = next.saturating_sub(1);
                    }
                    let key = EffectId::new(next);
                    let matcher = EventMatcher {
                        affected_object: Some(object),
                        from: Some(ZoneKind::Battlefield),
                        cause: Some(cause),
                        ..EventMatcher::new(BusEventKind::ZoneChange)
                    };
                    let effect =
                        ReplacementEffect::new(key, matcher, Action::Instead(events.clone()))
                            .with_source(rule.source)
                            .with_tier(rule.tier())
                            .with_description(rule.ability.base.ability_id.clone())
                            .with_shield(Shield::Uses(1));
                    registry.add(effect).map_err(|e| failure(e.to_string()))?;
                    added.push((key, healed.clone()));
                }
            }
        }
        Ok(added)
    }

    /// Whether `id` is a card being played as a land with its back face up (CR 712.9).
    fn plays_back(&self, id: ObjectId) -> bool {
        self.play.play_back == Some(id)
    }

    /// The face that the entrant `id` will have up on the battlefield (CR 614.12, 712.9). Until
    /// it moves, [`World::face`] gives the front face of a played card (CR 712.6a).
    fn entering_face(&self, id: ObjectId) -> Option<&fineprint_dsl::card::CardFaceDSL> {
        if self.plays_back(id) {
            self.face_at(id, 1)
        } else {
            self.face(id)
        }
    }

    /// `transformed`: `entrant` enters with its back face up, which supplies its abilities.
    fn rules_for_entrant(
        &self,
        event: EventKind,
        entrant: Option<ObjectId>,
        transformed: bool,
    ) -> Vec<Rule> {
        let mut rules: Vec<_> = self
            .play
            .injected_replacements
            .iter()
            .filter(|(_, _, a)| a.matcher.event == event)
            .map(|(source, controller, ability)| Rule {
                source: *source,
                controller: *controller,
                ability: ability.clone(),
            })
            .collect();
        let mut sources = self.zones.contents(ZoneId::Battlefield);
        sources.extend(self.zones.contents(ZoneId::Stack));
        for player in self.zones.players() {
            let graveyard = self.zones.contents(ZoneId::Graveyard(player));
            if !graveyard.is_empty()
                && (event == EventKind::Enters || !self.graveyard_abilities_lost(player))
            {
                sources.extend(graveyard);
            }
        }
        sources.extend(entrant);
        sources.sort_unstable();
        sources.dedup();
        for source in sources {
            let Some(o) = self.zones.object(source) else {
                continue;
            };
            if (o.zone == ZoneId::Stack && o.face_down)
                || self
                    .permanents
                    .get(source)
                    .is_some_and(|p| p.status().phased_out || p.status().face_down)
            {
                continue;
            }
            let face = if transformed && Some(source) == entrant {
                self.defs.get(&o.card).and_then(|d| d.faces.get(1))
            } else if Some(source) == entrant {
                self.entering_face(source)
            } else {
                self.face(source)
            };
            let Some(face) = face else {
                continue;
            };
            // CR 702.43a: the generated enters-with modification participates in the same
            // ordered replacement pass as an explicitly authored one.
            let mut extra = vec![];
            if event == EventKind::Enters && Some(source) == entrant {
                extra = entry_keyword_abilities(&face.abilities);
            }
            if event == EventKind::ZoneChange {
                extra.extend(self.unearthed_replacement(source));
            }
            for a in face.abilities.iter().chain(&extra) {
                let AbilityAST::Replacement(a) = a else {
                    continue;
                };
                if a.matcher.event != event || has_limited_uses(a) {
                    continue;
                }
                let active = (event == EventKind::Enters
                    && matches!(
                        a.matcher.affected,
                        fineprint_dsl::ability::EventSubject::Object(
                            fineprint_dsl::expr::ObjectSelectorAST::Ref(
                                fineprint_dsl::expr::ReferenceAST::SelfRef
                            )
                        )
                    ))
                    || a.base
                        .functions_in
                        .as_ref()
                        .map_or(o.zone == ZoneId::Battlefield, |zs| {
                            zs.iter()
                                .any(|z| crate::effects::zone_kind(*z) == Some(o.zone.kind()))
                        });
                if active {
                    rules.push(Rule {
                        source,
                        controller: self
                            .permanents
                            .get(source)
                            .map_or(o.controller, |p| p.controller()),
                        ability: a.clone(),
                    });
                }
            }
        }
        rules.extend(self.keyword_rules(event));
        // CR 614.5. Children of a replacement cannot choose it again.
        rules.retain(|r| {
            !self
                .play
                .hooks
                .replacing
                .iter()
                .any(|(s, id)| *s == r.source && *id == r.ability.base.ability_id)
        });
        rules
    }

    fn marked_leader(&self, id: ObjectId) -> bool {
        self.permanents
            .get(id)
            .is_some_and(|p| p.designation("leader").is_some())
    }

    /// Whether the zone-change ability `r` functions for a move out of a zone of kind `from`,
    /// whatever its destination. `spell` is the moving object where it can be a spell.
    fn zone_rule_runs(&self, r: &Rule, spell: Option<ObjectId>, from: ZoneKind) -> bool {
        if let Some(Field::Zone(zone)) = r.filter("from")
            && crate::effects::zone_kind(*zone) != Some(from)
        {
            return false;
        }
        let runs = match r.ability.replace_with.as_slice() {
            [ReplacementOp::Skip] => self
                .play
                .injected_replacements
                .iter()
                .any(|(s, _, a)| *s == r.source && a == &r.ability),
            [ReplacementOp::Instead { instructions }] => {
                instructions.iter().all(super::instructions::supported)
                    && self.rule_condition_holds(r)
            }
            _ => matches!(r.field("to"), Some(Field::Zone(_))),
        };
        if !runs {
            return false;
        }
        // CR 608.2n. Only the last step of a spell that resolved.
        if let Some(Field::Bool(resolving)) = r.filter("resolving")
            && *resolving != (spell.is_some() && self.play.hooks.resolved_spell == spell)
        {
            return false;
        }
        if let Some(Field::Zone(zone)) = r.filter("castFrom") {
            let cast =
                |id| crate::effects::zone_kind(*zone).is_some_and(|z| self.spell_cast_from(id, z));
            return spell.is_some_and(cast);
        }
        true
    }

    // CR 614.5, CR 614.6, CR 903.9b. Only the destination reset by a
    // competing replacement may be offered again after a decline.
    fn redirect(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        mut request: MoveRequest,
        cause: ZoneChangeCause,
        refused: &mut BTreeMap<ObjectId, ZoneKind>,
    ) -> Result<Option<MoveRequest>, Interrupt> {
        let Some(object) = self.zones.object(id).copied() else {
            return Ok(Some(request));
        };
        let signature = self.play.command.signatures.contains_key(&object.card);
        let leader = self.is_leader(id) && self.parts(id).len() == 1;
        let rules = self.rules_for(EventKind::ZoneChange);
        let mut used = BTreeSet::new();
        let mut declined = BTreeSet::new();
        let player = self
            .permanents
            .get(id)
            .map_or(object.owner, |p| p.controller());
        loop {
            if signature && request.to != ZoneKind::Stack {
                return Ok(Some(MoveRequest::new(ZoneKind::Command)));
            }
            let event = GameEvent::ZoneChange {
                object: id,
                request,
                cause,
            };
            let mut pool: Vec<_> = rules
                .iter()
                .filter(|r| {
                    let key = (r.source, &r.ability.base.ability_id);
                    if used.contains(&key)
                        || declined.contains(&key)
                        || !r.matches(self, id)
                        || !self.zone_rule_runs(r, Some(id), object.zone.kind())
                    {
                        return false;
                    }
                    match r.filter("to") {
                        Some(Field::Zone(to)) => crate::effects::zone_kind(*to) == Some(request.to),
                        Some(Field::Name(n)) if n == "HAND_OR_LIBRARY" => {
                            matches!(request.to, ZoneKind::Hand | ZoneKind::Library)
                                && self.marked_leader(id)
                        }
                        None | Some(Field::Any) => true,
                        _ => false,
                    }
                })
                .collect();
            // Give the affected player the same ordering decision against
            // live DSL replacements as against registered bus replacements.
            if leader
                && refused.get(&id) != Some(&request.to)
                && (matches!(request.to, ZoneKind::Hand | ZoneKind::Library)
                    || crate::format::community::active(&self.format)
                        && matches!(request.to, ZoneKind::Exile | ZoneKind::Graveyard))
                && !pool.is_empty()
                && pool.iter().all(|r| r.tier() == Tier::Other)
            {
                let mut effects = pool
                    .iter()
                    .map(|r| format!("{}:{}", r.source.get(), r.ability.base.ability_id))
                    .collect::<Vec<_>>();
                effects.push("Command zone return".into());
                let index = choose_replacement(choices, &event, player, effects)?;
                if index == pool.len() {
                    let next = self.command_redirect(choices, id, request)?;
                    if next.to == request.to {
                        refused.insert(id, request.to);
                    } else {
                        request = next;
                        declined.clear();
                    }
                    continue;
                }
                pool = vec![pool[index]];
            }
            let Some((r, accepted)) = select(self, choices, player, &event, pool)? else {
                break;
            };
            let key = (r.source, &r.ability.base.ability_id);
            if !accepted && r.ability.overrides_614_5 == Some(true) {
                declined.insert(key);
                continue;
            }
            used.insert(key);
            if accepted {
                match r.ability.replace_with.as_slice() {
                    [ReplacementOp::Skip] => return Ok(None),
                    [ReplacementOp::Instead { instructions }] => {
                        self.run_instead(choices, r, instructions)?;
                        return Ok(None);
                    }
                    _ => {}
                }
            }
            if accepted && let Some(Field::Zone(to)) = r.field("to") {
                // Only this effect is left out; the event goes on.
                let to = match crate::effects::destination("MODIFY_EVENT", *to) {
                    Ok(to) => to,
                    Err(why) => {
                        self.report_definition(
                            &r.fault(&format!("unsupported destination: {why}")),
                        );
                        continue;
                    }
                };
                if request.to != to {
                    refused.remove(&id);
                    declined.clear();
                }
                request = MoveRequest::new(to);
            }
        }
        Ok(Some(request))
    }

    /// CR 121.6. Whether something could replace a draw of `p` during an instruction that draws
    /// many cards, whatever its condition is now: "your library is empty" can become true on the
    /// way.
    pub(super) fn draw_could_be_replaced(&self, p: PlayerId) -> bool {
        self.replacements.replaces_draws_of(p)
            || self
                .rules_for(EventKind::Drawn)
                .iter()
                .any(|r| r.matches_player(self, p))
    }

    // CR 121.6. A replacement completes before the next draw, without
    // generating an artificial draw for the card put into the player's hand.
    fn replace_draw(
        &mut self,
        p: PlayerId,
        c: &mut ChoiceContext<'_>,
    ) -> Result<Option<Vec<GameEvent>>, Interrupt> {
        let rules = self.rules_for(EventKind::Drawn);
        let library = self.library(p);
        let mut pool: Vec<_> = rules
            .iter()
            .filter(|r| {
                if !r.matches_player(self, p) {
                    return false;
                }
                if let Some(Field::Int(n)) = r.field("dredge") {
                    return *n > 0 && usize::try_from(*n).is_ok_and(|n| library.len() >= n);
                }
                if let [ReplacementOp::Instead { instructions }] = r.ability.replace_with.as_slice()
                {
                    return instructions.iter().all(super::instructions::supported)
                        && self.rule_condition_holds(r);
                }
                matches!(r.field("drawSelection"), Some(Field::Name(v)) if v == "LAND_OR_NONLAND")
            })
            .collect();
        while let Some((rule, accepted)) =
            select(self, c, p, &GameEvent::Draw { player: p }, pool.clone())?
        {
            if !accepted {
                pool.retain(|r| !std::ptr::eq(*r, rule));
                continue;
            }
            // CR 121.6b, 614.11a. The whole replacement is completed before the next draw.
            if let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice()
            {
                self.run_instead(c, rule, instructions)?;
                return Ok(Some(vec![]));
            }
            let change = |object, to, cause| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause,
            };
            if let Some(Field::Int(n)) = rule.field("dredge") {
                let count = usize::try_from(*n).map_err(|e| failure(e.to_string()))?;
                let mill = library
                    .iter()
                    .take(count)
                    .map(|&id| change(id, ZoneKind::Graveyard, ZoneChangeCause::Mill))
                    .collect();
                self.emit(c, EventBatch::from_events(mill))?;
                return Ok(Some(vec![change(
                    rule.source,
                    ZoneKind::Hand,
                    ZoneChangeCause::Other,
                )]));
            }
            let land = text(
                c,
                p,
                rule.source,
                "CARD_TYPE",
                vec!["LAND".into(), "NONLAND".into()],
            )? == "LAND";
            let mut result = vec![];
            for id in library {
                self.show_action_object(id)?;
                self.play.hooks.revealed_draws.insert(id);
                if self
                    .face(id)
                    .is_some_and(|f| play::has_type(f, "Land") == land)
                {
                    result.push(change(id, ZoneKind::Hand, ZoneChangeCause::Other));
                    break;
                }
                result.push(GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest {
                        position: Position::Bottom,
                        ..MoveRequest::new(ZoneKind::Library)
                    },
                    cause: ZoneChangeCause::Other,
                });
            }
            return Ok(Some(result));
        }
        Ok(None)
    }

    // CR 616.1. An optional multiplier can be declined. A zero multiplier
    // leaves no counters to replace. Consume each offer only for this event.
    fn replace_counters(
        &mut self,
        c: &mut ChoiceContext<'_>,
        target: CounterTarget,
        kind: &str,
        amount: &mut i64,
    ) -> Result<(), Interrupt> {
        let rules = self.rules_for(EventKind::CountersPut);
        let mut pool: Vec<_> = rules
            .iter()
            .filter(|r| {
                matches!(r.field("multiply"),Some(Field::Int(n)) if *n>=0)
                    && match target {
                        CounterTarget::Object(id) => r.matches(self, id),
                        CounterTarget::Player(p) => r.matches_player(self, p),
                    }
                    && r.filter("kind").is_none_or(|f| {
                        matches!(f, Field::Any) || matches!(f,Field::Name(name) if name==kind)
                    })
            })
            .collect();
        if pool.is_empty() {
            return Ok(());
        }
        let player = match target {
            CounterTarget::Player(p) => p,
            CounterTarget::Object(id) => {
                let Some(record) = self.zones.object(id) else {
                    return Ok(());
                };
                self.combat_object(id)
                    .and_then(|o| o.controller)
                    .unwrap_or(record.owner)
            }
        };
        while *amount > 0 {
            let event = GameEvent::AddCounters {
                target,
                kind: kind.into(),
                amount: *amount,
            };
            let Some((rule, accepted)) = select(self, c, player, &event, pool.clone())? else {
                break;
            };
            pool.retain(|r| !std::ptr::eq(*r, rule));
            if accepted && let Some(Field::Int(n)) = rule.field("multiply") {
                *amount = amount.checked_mul(*n).unwrap_or_else(|| {
                    self.report_number();
                    i64::MAX
                });
            }
        }
        Ok(())
    }

    /// Whether something replaces the destruction `event`, proposed for `instance`, so that the
    /// live zone-change abilities must not be applied to the move it contains.
    fn destruction_replaced(
        &self,
        event: &GameEvent,
        instance: &EventInstance,
    ) -> Result<bool, Interrupt> {
        if !matches!(
            event,
            GameEvent::ZoneChange {
                cause: ZoneChangeCause::Destroy,
                ..
            }
        ) || self.rules_for(EventKind::ZoneChange).is_empty()
        {
            return Ok(false);
        }
        let mut registry = self.replacements.clone();
        self.destruction_effects(&mut registry)?;
        if registry.is_empty() {
            return Ok(false);
        }
        // "Can't be regenerated" marks the shields as applied (CR 614.5, 701.19c).
        let proposed =
            EventInstance::new(event.clone()).with_applied(instance.applied_effects().clone());
        Ok(self.clone().with_context(|ctx| {
            crate::replacement::destruction_is_replaced(ctx, &mut registry, &proposed)
        }))
    }

    // CR 614.6 and CR 616.1. Rewrite proposed events before the common
    // prevention and replacement bus snapshots simultaneous departures.
    pub(super) fn apply_live_replacements(
        &mut self,
        c: &mut ChoiceContext<'_>,
        batch: EventBatch,
        entries: &mut Vec<(CardId, Entry)>,
        refused: &mut BTreeMap<ObjectId, ZoneKind>,
    ) -> Result<EventBatch, Interrupt> {
        // CR 101.3, 400.7. What happens instead of one event can move the object of another
        // event of this batch, whose own move then can't be carried out.
        let live: BTreeMap<ObjectId, CardId> = batch
            .events()
            .iter()
            .filter_map(|e| match e.event() {
                GameEvent::ZoneChange { object, .. } => Some(*object),
                _ => None,
            })
            .filter_map(|id| self.zones.object(id).map(|o| (id, o.card)))
            .collect();
        let gone = |w: &World, e: &GameEvent| {
            matches!(e, GameEvent::ZoneChange { object, .. }
                if live.contains_key(object) && w.zones.object(*object).is_none())
        };
        let mut events = Vec::new();
        for instance in batch.events() {
            if gone(self, instance.event()) {
                continue;
            }
            let proposed = match instance.event() {
                GameEvent::Draw { player } if self.draw_prohibited(*player) => continue,
                GameEvent::LifeChange { player, delta }
                    if self.life_prohibited(*player, *delta) =>
                {
                    continue;
                }
                GameEvent::Draw { player } => self
                    .replace_draw(*player, c)?
                    .unwrap_or_else(|| vec![instance.event().clone()]),
                other => vec![other.clone()],
            };
            for mut e in proposed {
                let saved = self.destruction_replaced(&e, instance)?;
                match &mut e {
                    // CR 616.1g, 701.8a. The move is contained in the destruction, which the bus
                    // replaces, so nothing applies to the move.
                    GameEvent::ZoneChange { .. } if saved => {}
                    GameEvent::ZoneChange {
                        object,
                        request,
                        cause,
                    } => {
                        let Some(updated) = self.redirect(c, *object, *request, *cause, refused)?
                        else {
                            continue;
                        };
                        *request = updated;
                        self.component_returns(c, *object, request.to)?;
                        if request.to == ZoneKind::Battlefield
                            && !request.face_down
                            && let Some(record) = self.zones.object(*object).copied()
                            && record.zone != ZoneId::Battlefield
                        {
                            let plan = self.plan_entry(
                                c,
                                *object,
                                request.controller.unwrap_or(record.owner),
                            )?;
                            request.controller = plan.controller.or(request.controller);
                            entries.push((record.card, plan));
                        }
                    }
                    GameEvent::AddCounters {
                        target,
                        amount,
                        kind,
                    } => {
                        self.replace_counters(c, *target, kind, amount)?;
                    }
                    _ => {}
                }
                if self.game.player_count() == 2 || self.effect_in_scope(&e) {
                    events.push(
                        EventInstance::new(e).with_applied(instance.applied_effects().clone()),
                    );
                }
            }
        }
        events.retain(|e: &EventInstance| !gone(self, e.event()));
        // The entry planned for such an object must not complete another entry of its card.
        for (&id, card) in &live {
            if self.zones.object(id).is_none() {
                entries.retain(|(planned, _)| planned != card);
            }
        }
        Ok(EventBatch::new(events))
    }

    // CR 702.38a, CR 702.82a. Resolve the choice against this entrant's
    // proposed controller. Only actual sacrifices count toward devour.
    // CR 614.13a. For a created token, `view` is the projection it is planned in and its id
    // there: nothing that enters or leaves together with the token can be chosen. For a played
    // back face, only the entrant is read in `view` (CR 614.12); the candidates are live.
    fn entry_choice(
        &mut self,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        controller: PlayerId,
        choice: &fineprint_dsl::choice::ChoiceSpec,
        sacrifice: bool,
        view: Option<(&World, ObjectId)>,
    ) -> Result<i64, Interrupt> {
        use crate::interp::InterpEnv;
        let Some(fineprint_dsl::choice::ChoiceCandidates::Selector(selector)) = &choice.candidates
        else {
            return Err(unsupported("missing entry choice selector"));
        };
        let ctx = self.linked_context(controller, object);
        let shown = view;
        let view = view.filter(|_| !self.plays_back(object));
        let (world, entrant) = view.unwrap_or((&*self, object));
        let seen = world.linked_context(controller, entrant);
        let mut candidates = crate::interp::select_objects(world, &seen, selector)
            .map_err(|e| broken(format!("entry candidates: {e:?}")))?
            .items;
        if view.is_some() {
            let card = |w: &World, id| w.zones.object(id).map(|o| o.card);
            candidates.retain(|&id| id != entrant && card(self, id) == card(world, id));
        }
        if !sacrifice {
            let (after, entrant) = shown.unwrap_or((world, entrant));
            let entrant = after
                .object(entrant)
                .ok_or_else(|| failure("missing entrant".into()))?;
            candidates.retain(|id| {
                world.object(*id).is_some_and(|candidate| {
                    self.vocabulary.subtypes_of("Creature").any(|ty| {
                        entrant.characteristics.subtypes.contains(ty)
                            && candidate.characteristics.subtypes.contains(ty)
                    })
                })
            });
        }
        let selected = crate::effects::choose_objects(
            self,
            c,
            &ctx,
            crate::effects::ObjectChoice {
                spec: Some(choice),
                default_chooser: controller,
                candidates,
                min: 0,
                max: usize::MAX,
                cr: if sacrifice {
                    "CR 702.82a"
                } else {
                    "CR 702.38a"
                },
            },
        )?;
        if sacrifice && !selected.is_empty() {
            self.emit(
                c,
                EventBatch::from_events(
                    selected
                        .iter()
                        .map(|&object| GameEvent::ZoneChange {
                            object,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause: ZoneChangeCause::Sacrifice,
                        })
                        .collect(),
                ),
            )?;
            return Ok(selected
                .iter()
                .filter(|id| self.zones.object(**id).is_none())
                .count() as i64);
        }
        for &id in &selected {
            self.show_action_object(id)?;
        }
        Ok(selected.len() as i64)
    }

    fn choose_chapter(
        &self,
        c: &mut ChoiceContext<'_>,
        source: ObjectId,
        p: PlayerId,
    ) -> Result<i64, Interrupt> {
        let last = self
            .entering_face(source)
            .into_iter()
            .flat_map(|f| &f.abilities)
            .filter_map(|a| match a {
                AbilityAST::Triggered(t) => super::sagas::chapter(t),
                _ => None,
            })
            .max()
            .ok_or_else(|| broken("missing chapter"))?;
        if last == 1 {
            return Ok(1);
        }
        let default = ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(1),
        };
        let request = PendingChoiceRequest {
            request_id: c.next_request_id(),
            chooser: p,
            choice_type: default.choice_type(),
            reason: ChoiceReason {
                cr: "CR 702.155b".into(),
                source: Some(source),
            },
            min: 1,
            max: last as u64,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: default,
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: last as u64,
                rule: ValidatorRule::IntegerRange,
            }),
            payload: ChoicePayload::ChooseOptionOrValue {
                option_type: "NUMBER".into(),
                allowed: AllowedValues::Range,
            },
        };
        let response = c.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        match response {
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Number(n),
            } => Ok(n),
            _ => Err(failure("expected chapter number".into())),
        }
    }

    /// How the card or spell `object` enters under `controller`, planned before it moves.
    pub(super) fn plan_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        controller: PlayerId,
    ) -> Result<Entry, Interrupt> {
        let rules = self.rules_for_entrant(EventKind::Enters, Some(object), false);
        let entry = Planning::new(object, controller, rules, false);
        Ok(self.advance_entry(c, entry, None, Advance::Finish)?.0.plan)
    }

    /// CR 614.12. The world as it would be with `object` on the battlefield under `controller`
    /// and `plan` applied so far, and the id of `object` there. The original residency remains
    /// intact for explicit "from" checks. A created token is projected into `base`.
    fn project_entry(
        &self,
        object: ObjectId,
        event: &GameEvent,
        controller: PlayerId,
        plan: &Entry,
        base: Option<&World>,
    ) -> Result<(World, ObjectId), Interrupt> {
        let record = self
            .zones
            .object(object)
            .ok_or_else(|| failure("missing entrant".into()))?;
        let card = record.card;
        let mut projected = base.unwrap_or(self).clone();
        let event = match base {
            Some(_) => GameEvent::CreateToken {
                owner: record.owner,
                card,
                controller: Some(controller),
            },
            None => event.clone(),
        };
        projected
            .with_context(|ctx| ctx.execute(EventInstance::new(event)))
            .map_err(|e| failure(e.to_string()))?;
        let entrant = projected
            .zones
            .object_of_card(card)
            .ok_or_else(|| failure("missing entry projection".into()))?;
        if base.is_some() {
            projected.finish_token_copies()?;
        } else if self.play.back_faces.contains(&object) || self.play.play_back == Some(object) {
            projected.play.back_faces.insert(entrant);
            projected.show_back(entrant)?;
        }
        if plan.transformed {
            projected
                .permanents
                .get_mut(entrant)
                .map_err(|e| failure(e.to_string()))?
                .transformed = true;
        }
        if plan.tapped {
            projected
                .permanents
                .set_tapped(entrant, true)
                .map_err(|e| failure(e.to_string()))?;
        }
        if let Some((_, values)) = &plan.copy {
            projected.install_entry_copy(entrant, values)?;
        }
        // CR 613.7d. The static abilities of the entrant need its timestamp, as they will when it
        // has entered.
        for id in projected.permanents.ids() {
            if projected.game.timestamps().object_timestamp(id).is_none() {
                projected
                    .game
                    .stamp_object(id, crate::layers::StampReason::EntersZone)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        // What is left out is reported when the object enters, not for this projection.
        projected.game =
            crate::layers::statics::rebuild(&Board::of(&projected).static_inputs(), false)
                .map_err(failure)?
                .0;
        Ok((projected, entrant))
    }

    // CR 614.12 and CR 616.1b–g. Recompute eligibility after each
    // replacement using the projected controller and copiable values.
    //
    // A created token is already on the battlefield. `base` is then the world it is planned
    // against: the one before its batch, without the token or anything that enters with it.
    //
    // The result says whether the plan is complete.
    fn advance_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        entry: Planning,
        mut base: Option<&mut World>,
        until: Advance,
    ) -> Result<(Planning, bool), Interrupt> {
        let Planning {
            object,
            mut controller,
            mut rules,
            mut used,
            mut plan,
        } = entry;
        let first = controller;
        let stops = |pool: &[&Rule]| {
            until == Advance::SettleControl && pool.iter().all(|r| r.tier() != Tier::ControlEtb)
        };
        // CR 702.145b, 712.11a. Only a double-faced card enters transformed: no token does,
        // nor a copy of a spell, which becomes one (CR 111.6, 608.3f).
        let turns = self.zones.object(object).is_some_and(|o| {
            let markers = self.events.markers();
            !markers.is_token(o.card)
                && !markers.is_spell_copy(o.card)
                && self
                    .defs
                    .get(&o.card)
                    .is_some_and(|d| d.layout == fineprint_dsl::card::LayoutBehavior::DfcNonmodal)
        });
        let done = loop {
            if until == Advance::WhileController && controller != first {
                break false;
            }
            let template = plan.copy.as_ref().map_or(object, |(source, _)| *source);
            let event = GameEvent::ZoneChange {
                object,
                request: MoveRequest {
                    controller: Some(controller),
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            };
            // What needs no projection comes first, so that an entry nothing can modify
            // costs no snapshot.
            let sources = base.as_deref().unwrap_or(&*self);
            let mut pool: Vec<_> = rules
                .iter()
                .filter(|r| {
                    if used.contains(&(r.source, r.ability.base.ability_id.clone())) {
                        return false;
                    }
                    if r.transforms() && (plan.transformed || !turns) {
                        return false;
                    }
                    if r.self_only() {
                        if template != r.source {
                            return false;
                        }
                    } else if sources.permanents.get(r.source).is_none() {
                        return false;
                    }
                    match r.filter("from") {
                        None | Some(Field::Any) => {}
                        // CR 111.1, 701.7a. A created token comes from no zone.
                        Some(_) if plan.token => return false,
                        Some(Field::Zone(z)) => {
                            if self.zones.object(object).map(|o| o.zone.kind())
                                != crate::effects::zone_kind(*z)
                            {
                                return false;
                            }
                        }
                        Some(_) => {}
                    }
                    match r.filter("controller") {
                        Some(Field::Name(n)) if n == "OPPONENT" => controller != r.controller,
                        Some(Field::Name(n)) if n == "CONTROLLER" => controller == r.controller,
                        Some(Field::Any) | None => true,
                        _ => false,
                    }
                })
                .collect();
            if pool.is_empty() {
                break true;
            }
            if stops(&pool) {
                break false;
            }
            let (projected, entrant) =
                self.project_entry(object, &event, controller, &plan, base.as_deref())?;
            pool.retain(|r| {
                if !r.self_only() && !r.matches(&projected, entrant) {
                    return false;
                }
                if let Some(pred) = &r.ability.base.condition {
                    let (player, source) = if r.self_only() {
                        (controller, entrant)
                    } else {
                        (r.controller, r.source)
                    };
                    let ctx = projected.linked_context(player, source);
                    if !crate::interp::InterpEnv::object(&projected, source).is_some_and(|o| {
                        crate::interp::eval_predicate_object(&projected, &ctx, pred, &o)
                            .unwrap_or(false)
                    }) {
                        return false;
                    }
                }
                if let Some(Field::Bool(creature)) = r.filter("asCreature")
                    && crate::interp::InterpEnv::object(&projected, entrant).is_none_or(|o| {
                        o.characteristics.card_types.contains("Creature") != *creature
                    })
                {
                    return false;
                }
                true
            });
            if stops(&pool) {
                break false;
            }
            let Some((rule, accepted)) = select(self, c, controller, &event, pool)? else {
                break true;
            };
            let rule = rule.clone();
            used.insert((rule.source, rule.ability.base.ability_id.clone()));
            if accepted && rule.transforms() {
                // CR 614.12, 616.1f. The back face's own abilities apply from here on.
                plan.transformed = true;
                used.retain(|(source, _)| *source != object);
                rules = self.rules_for_entrant(EventKind::Enters, Some(object), true);
                continue;
            }
            if let Some(Field::Name(key)) = rule.field("remember") {
                plan.counts.insert(key.clone(), i64::from(accepted));
            }
            if !accepted {
                continue;
            }
            // CR 614.1c. A rule that can't be carried out is left out alone; the object enters.
            let undo = (controller, rules.clone(), plan.clone());
            let chooses = |op: &ReplacementOp| matches!(op, ReplacementOp::Choose { .. });
            let guard = rule
                .ability
                .replace_with
                .iter()
                .any(chooses)
                .then(|| (self.guard(c), base.as_deref().cloned()));
            let mut apply = || -> Result<(), Interrupt> {
                let mut chosen = BTreeMap::new();
                for op in &rule.ability.replace_with {
                    match op {
                        ReplacementOp::Choose { choice, store }
                            if matches!(store.as_str(), "amplify.revealed" | "devour.devoured") =>
                        {
                            let sacrifice = matches!(rule.field("sacrifice"),Some(Field::Name(key)) if key == store);
                            let held = self.permanents.ids();
                            let view = (plan.token || self.plays_back(object))
                                .then_some((&projected, entrant));
                            let n =
                                self.entry_choice(c, object, controller, choice, sacrifice, view)?;
                            if let Some(base) = base.as_deref_mut() {
                                base.mirror_departures(self, &held)?;
                            }
                            chosen.insert(store, n);
                            *plan.counts.entry(store.clone()).or_default() += n;
                        }
                        ReplacementOp::ModifyEvent { set } => {
                            if matches!(set.get("controller"),Some(Field::Name(n)) if n=="CONTROLLER")
                            {
                                controller = rule.controller;
                                plan.controller = Some(controller);
                            }
                            if matches!(set.get("tapped"), Some(Field::Bool(true))) {
                                plan.tapped = true;
                            }
                            if matches!(set.get("copyFrom"),Some(Field::Name(n)) if n=="SOURCE") {
                                let (world, source) = match base.as_deref() {
                                    Some(base) if rule.source != object => (base, rule.source),
                                    // CR 614.12, 712.9. In its old zone it has its front face.
                                    _ if self.plays_back(rule.source) => (&projected, entrant),
                                    _ => (&*self, rule.source),
                                };
                                let board = Board::of(world);
                                let env = GameEnvironment::new(&world.game, &board);
                                let values = crate::layers::copiable_values(
                                    world.game.effects(),
                                    &env,
                                    source,
                                )
                                .map_err(|e| failure(e.to_string()))?;
                                // CR 616.1f, 707.5. The copied entry abilities apply from here on,
                                // as the copiable values have them.
                                rules.retain(|r| !r.self_only() || r.source != rule.source);
                                rules.extend(
                                    own_entry_rules(
                                        rule.source,
                                        controller,
                                        &values.characteristics.abilities,
                                    )
                                    .into_iter()
                                    // CR 702.145b reads the card of the entrant itself.
                                    .filter(|r| !r.transforms()),
                                );
                                plan.copy = Some((rule.source, values));
                            }
                            if let (Some(Field::Name(kind)), Some(Field::Name(from))) =
                                (set.get("counterKind"), set.get("counterCountFrom"))
                            {
                                let n = match from.as_str() {
                                    "X" => self
                                        .memories
                                        .get(object)
                                        .and_then(|m| m.spell_history())
                                        .and_then(|h| h.x_value)
                                        .unwrap_or_default(),
                                    "CHOSEN_CHAPTER" => {
                                        self.choose_chapter(c, template, controller)?
                                    }
                                    _ => return Err(unsupported("unknown counter source")),
                                };
                                if n > 0 {
                                    plan.counters.push((kind.clone(), n));
                                }
                            }
                            if let (Some(Field::Int(n)), Some(Field::Name(key))) = (
                                set.get("counterReductionPerSymbol"),
                                set.get("perSymbolMemory"),
                            ) && let Some(crate::memory::ChoiceValue::Number(count)) =
                                self.memories.get(object).and_then(|m| m.choice(key))
                            {
                                plan.loyalty_reduction = plan
                                    .loyalty_reduction
                                    .saturating_add(n.saturating_mul(*count));
                            }
                            if let (Some(Field::Name(kind)), Some(Field::Int(amount))) = (
                                set.get("counterKind"),
                                set.get("amount").or_else(|| set.get("counterCount")),
                            ) && *amount > 0
                            {
                                let multiplier = match set.get("counterMultiplier") {
                                    // CR 702.44b. Count colors, not mana units or sources.
                                    Some(Field::Name(key)) if key == "COLORS_SPENT_TO_CAST" => {
                                        ["white", "blue", "black", "red", "green"]
                                            .into_iter()
                                            .filter(|color| {
                                                crate::interp::InterpEnv::mana_spent_to_cast(
                                                    self,
                                                    object,
                                                    Some(color),
                                                ) > 0
                                            })
                                            .count() as i64
                                    }
                                    Some(Field::Name(key)) if chosen.contains_key(key) => {
                                        chosen[key]
                                    }
                                    None => 1,
                                    _ => {
                                        return Err(unsupported(
                                            "unknown entry counter multiplier",
                                        ));
                                    }
                                };
                                if multiplier > 0 {
                                    plan.counters
                                        .push((kind.clone(), amount.saturating_mul(multiplier)));
                                }
                            }
                        }
                        ReplacementOp::Choose { choice, store }
                            if choice.kind == fineprint_dsl::choice::ChoiceKind::CreatureType =>
                        {
                            let value = text(
                                c,
                                controller,
                                rule.source,
                                "CREATURE_TYPE",
                                self.vocabulary
                                    .subtypes_of("Creature")
                                    .map(str::to_owned)
                                    .collect(),
                            )?;
                            plan.values.push((
                                store.clone(),
                                crate::memory::ChoiceValue::CreatureType(value),
                            ));
                        }
                        ReplacementOp::Choose { choice, store }
                            if **choice
                                == fineprint_dsl::choice::ChoiceSpec::new(
                                    fineprint_dsl::expr::PlayerSelectorAST::Ref(
                                        ReferenceAST::Controller,
                                    ),
                                    fineprint_dsl::choice::ChoiceKind::Color,
                                ) =>
                        {
                            let colors = fineprint_dsl::mana::Color::ALL
                                .into_iter()
                                .map(|color| color.letter().to_string())
                                .collect();
                            let value = text(c, controller, rule.source, "COLOR", colors)?;
                            plan.values
                                .push((store.clone(), crate::memory::ChoiceValue::Color(value)));
                        }
                        ReplacementOp::Choose { choice, store }
                            if **choice
                                == fineprint_dsl::choice::ChoiceSpec::new(
                                    fineprint_dsl::expr::PlayerSelectorAST::Ref(
                                        ReferenceAST::Controller,
                                    ),
                                    fineprint_dsl::choice::ChoiceKind::CardName,
                                ) =>
                        {
                            let names = self.agenda_names();
                            let name = names
                                .first()
                                .cloned()
                                .ok_or_else(|| unsupported("no registered names"))?;
                            let response = ask(
                                c,
                                controller,
                                rule.source,
                                ChoicePayload::ChooseCardName,
                                ChoiceResponse::SubmitCardName { name },
                            )?;
                            let ChoiceResponse::SubmitCardName { name } = response else {
                                return Err(failure("expected a card name".into()));
                            };
                            if !names.contains(&name) {
                                return Err(super::refused(c, "expected a registered card name"));
                            }
                            plan.values
                                .push((store.clone(), crate::memory::ChoiceValue::CardName(name)));
                        }
                        _ => return Err(unsupported("unsupported entry replacement")),
                    }
                }
                Ok(())
            };
            match apply() {
                Err(Interrupt::Error(ChoiceError::Definition(e))) => {
                    (controller, rules, plan) = undo;
                    let (guard, view) = guard.unzip();
                    if let (Some(base), Some(Some(view))) = (base.as_deref_mut(), view) {
                        *base = view;
                    }
                    let e = e
                        .of_ability(&rule.ability.base.ability_id)
                        .of_object(Some(rule.source));
                    self.leave_out(c, guard, Fault::Definition(e), None, None);
                }
                other => other?,
            }
        };
        let entry = Planning {
            object,
            controller,
            rules,
            used,
            plan,
        };
        Ok((entry, done))
    }

    /// CR 707.2, 707.5. Gives the entrant `id` the copiable `values` of what it copies, as a
    /// copy: that of a back face or a melded permanent has mana value 0 (CR 202.3b, 202.3c).
    pub(super) fn install_entry_copy(
        &mut self,
        id: ObjectId,
        values: &crate::layers::CopiableValues,
    ) -> Result<(), Interrupt> {
        use crate::layers::{EffectOrigin, copiable_effect};
        let controller = self
            .permanents
            .get(id)
            .ok_or_else(|| failure("missing entrant".into()))?
            .controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let values = values.copy_with(&values.characteristics, &[]);
        let effect = copiable_effect(
            &values,
            None,
            controller,
            EffectOrigin::Resolved,
            timestamp,
            BTreeSet::from([id]),
        );
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }

    /// Repeats in this planning world the departures of the permanents `held` that have left the
    /// live world, so that no later token of the batch sees or uses them (CR 614.13a).
    fn mirror_departures(&mut self, live: &World, held: &[ObjectId]) -> Result<(), Interrupt> {
        for &object in held {
            if live.permanents.get(object).is_some() || self.permanents.get(object).is_none() {
                continue;
            }
            let Some(record) = self.zones.object(object) else {
                continue;
            };
            let to = live
                .zones
                .object_of_card(record.card)
                .and_then(|id| live.zones.object(id))
                .map_or(ZoneKind::Graveyard, |o| o.zone.kind());
            let event = GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause: ZoneChangeCause::Sacrifice,
            };
            self.with_context(|ctx| ctx.execute(EventInstance::new(event)))
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    /// CR 614.12, 614.12a, 616.1g, 701.7b, 707.5, 707.6. How each token created by `report`
    /// enters, now that the replacements of its creation have applied. First the effects that change
    /// control settle under whom each token enters (CR 616.1b). The other choices are made in
    /// APNAP order of those players, in creation order within a player (CR 101.4). Each token is
    /// planned against `before`, the world without anything of the batch. Tokens a replacement put under
    /// another player's control are under it when this returns.
    ///
    /// The result is in creation order and has only the tokens that [`World::complete_entry`]
    /// has something to do for.
    pub(super) fn token_entries(
        &mut self,
        c: &mut ChoiceContext<'_>,
        before: &World,
        created: Vec<ObjectId>,
    ) -> Result<Vec<(ObjectId, Entry)>, Interrupt> {
        if created.is_empty() {
            return Ok(vec![]);
        }
        let mut shared = before.rules_for(EventKind::Enters);
        shared.retain(|r| !r.self_only());
        let mut order = self.game.turn_order().to_vec();
        if let Some(i) = order
            .iter()
            .position(|p| Some(*p) == self.game.turn().active_player())
        {
            order.rotate_left(i);
        }
        let rank = |p: PlayerId| order.iter().position(|&q| q == p).unwrap_or(order.len());
        // In creation order, with the position in it.
        let mut waiting = Vec::new();
        for (i, &id) in created.iter().enumerate() {
            let Some(controller) = self.permanents.get(id).map(|p| p.controller()) else {
                continue;
            };
            let mut rules = self
                .face(id)
                .map_or_else(Vec::new, |f| own_entry_rules(id, controller, &f.abilities));
            rules.extend(shared.iter().cloned());
            if !rules.is_empty() {
                waiting.push((i, Planning::new(id, controller, rules, true)));
            }
        }
        let mut plans = BTreeMap::new();
        if !waiting.is_empty() {
            let mut base = before.clone();
            waiting.sort_by_key(|(i, e)| (rank(e.controller), *i));
            let mut settled = Vec::new();
            for (i, entry) in waiting {
                let (entry, _) =
                    self.advance_entry(c, entry, Some(&mut base), Advance::SettleControl)?;
                settled.push((i, entry));
            }
            // CR 616.1f. A later replacement can still make a control effect applicable. The
            // rest of that plan then takes its place among those of the new controller.
            while let Some(next) =
                (0..settled.len()).min_by_key(|&n| (rank(settled[n].1.controller), settled[n].0))
            {
                let (i, entry) = settled.remove(next);
                let (entry, done) =
                    self.advance_entry(c, entry, Some(&mut base), Advance::WhileController)?;
                if !done {
                    settled.push((i, entry));
                } else if !entry.plan.is_unchanged() {
                    plans.insert(entry.object, entry.plan);
                }
            }
        }
        // CR 111.2, 616.1b. It enters under that player's control; its owner stays the same.
        let turn = self.game.turn().turn_number();
        for (&id, plan) in &plans {
            if let Some(player) = plan.controller
                && self.permanents.get(id).is_some()
            {
                self.zones
                    .set_controller(id, player)
                    .map_err(|e| failure(e.to_string()))?;
                self.permanents
                    .set_controller(id, player, turn)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        // CR 111.3, 306.5b, 310.4b, 310.9a, 707.2. A token that nothing modified still enters
        // with its intrinsic counters or needs a battle protector.
        let values = self.evaluated_permanents(&created);
        let mut entries = Vec::new();
        for id in created {
            if let Some(plan) = plans.remove(&id) {
                entries.push((id, plan));
                continue;
            }
            let Some(live) = values.get(&id) else {
                continue;
            };
            let types = &live.characteristics.card_types;
            let battle = types.contains("Battle");
            if !battle && !types.contains("Luminary") {
                continue;
            }
            // CR 707.2. A type that another continuous effect adds is not copiable.
            let own = self.copiable_characteristics(id)?;
            if battle || own.card_types.contains("Luminary") && own.loyalty.is_some_and(|n| n > 0) {
                let plan = Entry {
                    token: true,
                    ..Entry::default()
                };
                entries.push((id, plan));
            }
        }
        Ok(entries)
    }

    /// The characteristics of `id` after layer 1 (CR 707.2).
    fn copiable_characteristics(
        &self,
        id: ObjectId,
    ) -> Result<crate::objects::Characteristics, Interrupt> {
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        Ok(
            crate::layers::copiable_values(self.game.effects(), &env, id)
                .map_err(|e| failure(e.to_string()))?
                .characteristics,
        )
    }

    pub(super) fn complete_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        plan: Entry,
    ) -> Result<(), Interrupt> {
        if plan.transformed {
            // CR 701.27h. It enters with its back face up; it does not transform.
            self.permanents
                .get_mut(id)
                .map_err(|e| failure(e.to_string()))?
                .transformed = true;
        }
        if plan.tapped {
            // CR 110.5b, 603.2e. It enters tapped; it does not become tapped, so no Tap event.
            self.permanents
                .set_tapped(id, true)
                .map_err(|e| failure(e.to_string()))?;
        }
        if let Some((copied, values)) = plan.copy {
            self.install_entry_copy(id, &values)?;
            // CR 707.2. The original can have left in the same batch; its values stay.
            if self.zones.object(copied).is_some() {
                self.execute_one(GameEvent::BecomeCopy { object: id, copied })?;
            }
        }
        for (key, value) in plan.values {
            self.memories.get_mut_or_default(id).set_choice(&key, value);
        }
        for (key, n) in plan.counts {
            // CR 702.136a. Each instance that declined a counter grants haste.
            if n == 0 && key.starts_with("riot.counter.") {
                use crate::layers::{Affected, ContinuousEffect, LayerModification};
                let controller = self
                    .permanents
                    .get(id)
                    .ok_or_else(|| failure("missing entrant".into()))?
                    .controller();
                let timestamp = self
                    .game
                    .stamp_resolved_effect()
                    .map_err(|e| failure(e.to_string()))?;
                self.game
                    .register_effect(
                        ContinuousEffect {
                            source: Some(id),
                            controller,
                            timestamp,
                            layer: fineprint_dsl::ability::Layer::L6,
                            is_cda: false,
                            origin: crate::layers::EffectOrigin::Resolved,
                            affected: Affected::Objects([id].into()),
                            modification: LayerModification::AddAbility(
                                crate::layers::keyword_counter_ability("haste"),
                            ),
                        },
                        None,
                    )
                    .map_err(|e| failure(e.to_string()))?;
            }
            self.memories
                .get_mut_or_default(id)
                .set_choice(&key, crate::memory::ChoiceValue::Number(n));
        }
        // CR 306.5b, CR 310.4b, CR 614.12. The resulting face (including
        // any as-enters copy) supplies printed values, not current counters.
        let mut counters = plan.counters;
        if let Some(view) = crate::interp::InterpEnv::object(self, id) {
            let face = view.characteristics;
            let numbered = ["Luminary", "Battle"]
                .iter()
                .any(|t| face.card_types.contains(*t));
            let copiable = if plan.token && numbered {
                Some(self.copiable_characteristics(id)?.card_types)
            } else {
                None
            };
            let own = |t: &str| copiable.as_ref().is_none_or(|s| s.contains(t));
            if face.card_types.contains("Luminary")
                && own("Luminary")
                && let Some(n) = face.loyalty
                && n > plan.loyalty_reduction
            {
                counters.push(("loyalty".into(), n.saturating_sub(plan.loyalty_reduction)));
            }
            if face.card_types.contains("Battle") {
                let controller = view.controller.unwrap_or(view.owner);
                self.choose_entry_protector(c, id, controller, face.subtypes.contains("Siege"))?;
                if let Some(n) = face.defense.filter(|&n| n > 0 && own("Battle")) {
                    counters.push(("defense".into(), n));
                }
            }
        }
        for (kind, amount) in counters {
            self.emit(
                c,
                EventBatch::from_events(vec![GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind,
                    amount,
                }]),
            )?;
        }
        Ok(())
    }
    // CR 310.9a, CR 310.12a. Bind the protector to the new identity
    // before entry observers run. CR 310.11 handles no legal protector.
    fn choose_entry_protector(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        controller: PlayerId,
        siege: bool,
    ) -> Result<(), Interrupt> {
        let players: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| {
                self.influence(controller, p)
                    && self.sba_env.can_be_protector(id, p)
                    && if siege {
                        crate::casting::CastState::are_opponents(self, controller, p)
                    } else {
                        p == controller
                    }
            })
            .collect();
        let player = match players.as_slice() {
            [] => return Ok(()),
            [only] => *only,
            [first, ..] => {
                let default = ChoiceResponse::SubmitPlayer { player: *first };
                let ChoiceResponse::SubmitPlayer { player } = ask_with_reason(
                    c,
                    controller,
                    id,
                    ChoicePayload::ChoosePlayer { players },
                    default,
                    "CR 310.12a",
                )?
                else {
                    return Err(failure("expected battle protector".into()));
                };
                player
            }
        };
        self.sba_env.set_battle_protector(id, player);
        Ok(())
    }
}

#[cfg(test)]
mod entry_tests {
    use super::super::host_tests::{with_choices, world};
    use super::*;
    use crate::api::test_support::{P1, P2};
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::card::CardFaceDSL;
    use serde_json::json;
    fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
        let card = w.zones.object(id).unwrap().card;
        &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
    }
    fn announce(w: &mut World, id: ObjectId) -> ObjectId {
        let req = CastRequest {
            object: id,
            caster: P1,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let spell = w.put_on_stack(&req);
        w.finish_entry(&req, spell, &Proposal::default()).unwrap();
        spell
    }
    fn watcher(kind: &str) -> AbilityAST {
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"counted",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "interveningIf":{"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":{"LITERAL":3}},
            "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
        }))
        .unwrap()
    }
    // REQ-EVENT-001, REQ-EVENT-002, REQ-SBA-001, REQ-ING-010.
    // CR 310.4b, CR 310.9a, CR 310.12a, CR 614.1c.
    #[test]
    fn req_event_002_battle_before_entry_trigger() {
        for (siege, protector, multiplier) in [(false, P1, 1), (true, P2, 1), (true, P2, 2)] {
            let (mut w, _) = world(2, 1);
            let id = GameStartHost::hand(&w, P1)[0];
            let f = face(&mut w, id);
            f.card_types = vec!["Battle".into()];
            f.subtypes = if siege { vec!["Siege".into()] } else { vec![] };
            f.defense = Some(3);
            f.abilities = vec![watcher("defense")];
            if multiplier > 1 {
                f.abilities.push(
                    serde_json::from_value(json!({
                        "abilityId":"double","kind":"REPLACEMENT",
                        "match":{"event":"COUNTERS_PUT","affected":{"ref":"SELF"}},
                        "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":multiplier}}]
                    }))
                    .unwrap(),
                );
            }
            let spell = announce(&mut w, id);
            let card = w.zones.object(spell).unwrap().card;
            with_choices(w, |w, c| {
                w.resolve_top(c).unwrap();
                let new = w.zones.object_of_card(card).unwrap();
                assert_eq!(w.sba_env.battle_protector(new), Some(protector));
                assert_eq!(w.events.markers().counter(new, "defense"), 3 * multiplier);
                assert_eq!(w.play.waiting.len(), 1);
                assert_eq!(w.play.waiting[0].0.source, Some(new));
            });
        }
    }
    // REQ-SBA-001, REQ-EVENT-001. CR 310.12a, CR 310.11.
    #[test]
    fn req_event_001_siege_protector_excludes_allies_and_prohibited_players() {
        let (mut w, battle) = world(0, 0);
        w.game.add_player(30).unwrap();
        w.game.add_player(30).unwrap();
        w.format = Arc::new(crate::format::paired::preset());
        crate::format::paired::install(&mut w.game);
        let third = PlayerId::new(3);
        let fourth = PlayerId::new(4);
        let mut session = ChoiceSession::start(w.clone(), move |w, c| {
            w.choose_entry_protector(c, battle, P1, true)
        })
        .unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, P1);
        assert_eq!(
            request.payload,
            ChoicePayload::ChoosePlayer {
                players: vec![third, fourth]
            }
        );
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitPlayer { player: fourth },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        assert_eq!(state.sba_env.battle_protector(battle), Some(fourth));
        w.sba_env
            .illegal_protectors
            .extend([(battle, third), (battle, fourth)]);
        with_choices(w, |w, c| {
            w.choose_entry_protector(c, battle, P1, true).unwrap();
            assert_eq!(w.sba_env.battle_protector(battle), None);
        });
    }
    #[test]
    fn req_event_002_starting_loyalty_before_entry_trigger() {
        let (mut w, _) = world(2, 1);
        let id = GameStartHost::hand(&w, P1)[0];
        let f = face(&mut w, id);
        f.card_types = vec!["Luminary".into()];
        f.loyalty = Some(3);
        f.abilities = vec![watcher("loyalty")];
        let spell = announce(&mut w, id);
        let card = w.zones.object(spell).unwrap().card;
        with_choices(w, |w, c| {
            w.resolve_top(c).unwrap();
            let new = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(new, "loyalty"), 3);
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.source, Some(new));
        });
    }
    #[test]
    fn req_event_001_project_controller_and_observe_complete_entrant() {
        for controller in [P1, P2] {
            let (mut w, source) = world(2, 0);
            let id = w.library(P2)[0];
            let card = w.zones.object(id).unwrap().card;
            face(&mut w, id).abilities = vec![watcher("charge")];
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"count",
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},"filters":{"from":"LIBRARY"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","amount":3}}]
            }])).unwrap();
            with_choices(w, |w, c| {
                w.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest {
                            controller: Some(controller),
                            ..MoveRequest::new(ZoneKind::Battlefield)
                        },
                        cause: ZoneChangeCause::Other,
                    }]),
                )
                .unwrap();
                let new = w.zones.object_of_card(card).unwrap();
                assert_eq!(
                    w.events.markers().counter(new, "charge"),
                    if controller == P1 { 3 } else { 0 }
                );
                assert_eq!(w.play.waiting.len(), usize::from(controller == P1));
            });
        }
    }
    #[test]
    fn req_event_002_copy_supplies_the_entering_trigger() {
        let (mut w, source) = world(2, 0);
        let id = w.library(P2)[0];
        let card = w.zones.object(id).unwrap().card;
        face(&mut w, id).abilities.clear();
        let f = face(&mut w, source);
        f.card_types = vec!["Luminary".into()];
        f.loyalty = Some(3);
        f.abilities = vec![
            watcher("loyalty"),
            serde_json::from_value(json!({
                "kind":"REPLACEMENT","abilityId":"copy","tierHint":"COPY_ETB",
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"]}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"copyFrom":"SOURCE"}}]
            }))
            .unwrap(),
        ];
        with_choices(w, |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest {
                        controller: Some(P2),
                        ..MoveRequest::new(ZoneKind::Battlefield)
                    },
                    cause: ZoneChangeCause::Other,
                }]),
            )
            .unwrap();
            let new = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(new, "loyalty"), 3);
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.source, Some(new));
            assert_eq!(w.play.waiting[0].0.controller, P2);
        });
    }
    #[test]
    fn req_core_004_draw_selection_tracks_revealed_bottom_only() {
        let (mut w, source) = world(3, 0);
        let ids = w.library(P1);
        face(&mut w, ids[0]).card_types = vec!["Artifact".into()];
        face(&mut w, ids[1]).card_types = vec!["Land".into()];
        face(&mut w, source).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"selection",
            "match":{"event":"DRAWN","affected":{"players":"ALL_PLAYERS"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"drawSelection":"LAND_OR_NONLAND"}}]
        }]))
        .unwrap();
        let mut session = ChoiceSession::start(w, |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::Draw { player: P1 }]),
            )?;
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        session
            .submit_default(session.pending().unwrap().request_id)
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        let bottom = state.library(P1)[1];
        assert_eq!(
            state
                .play
                .knowledge
                .position_known(&state.zones, P2, P1)
                .get(&1),
            Some(&bottom)
        );
        assert_eq!(
            state.play.knowledge.can_identify(&state.zones, P2, ids[2]),
            Ok(false)
        );
        assert_eq!(
            state
                .play
                .knowledge
                .can_identify(&state.zones, P2, GameStartHost::hand(state, P1)[0]),
            Ok(true)
        );
        let mut shuffled = state.clone();
        shuffled.shuffle_library(P1).unwrap();
        assert!(
            shuffled
                .play
                .knowledge
                .position_known(&shuffled.zones, P2, P1)
                .is_empty()
        );
    }

    #[test]
    fn req_event_001_bound_counter_respects_zone_replacements() {
        use crate::resolve::{EntryKind, ResolveState, SourceView, StackEntry, TargetCheck};
        use crate::triggers::{EventField, PendingTrigger, TriggerOrigin, WaitingTrigger};
        for (optional, yes) in [(false, true), (true, true), (true, false)] {
            let (mut w, source) = world(2, 1);
            let object = GameStartHost::hand(&w, P1)[0];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "abilityId":"redirect","kind":"REPLACEMENT","optional":optional,
                "match":{"event":"ZONE_CHANGE","affected":{"zones":["STACK"]},"filters":{"from":"STACK","to":"GRAVEYARD"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
            }])).unwrap();
            let spell = announce(&mut w, object);
            let AbilityAST::Triggered(a) = watcher("test") else {
                unreachable!()
            };
            let pending = PendingTrigger::from_waiting(
                WaitingTrigger {
                    source,
                    controller: P2,
                    ability_id: "counter".into(),
                    look_back: None,
                    event_indices: vec![],
                    bindings: BTreeMap::from([("spell".into(), EventField::Object(spell))]),
                },
                &a,
                TriggerOrigin::Event,
            );
            let entry = StackEntry {
                id: w.ids.issue().unwrap(),
                source: Some(source),
                controller: P2,
                owner: P2,
                kind: EntryKind::Triggered(pending),
                targets: vec![],
                has_intervening_if: false,
                instructions: vec![fineprint_dsl::effect::Instruction::CounterSpell {
                    objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                        var: "spell".into(),
                    }),
                    unless: None,
                }],
            };
            let mut session = ChoiceSession::start(w, move |w, c| {
                w.execute_instruction(c, &entry, 0, &TargetCheck::default(), SourceView::Current)
            })
            .unwrap();
            if optional {
                let r = session.pending().unwrap();
                assert_eq!(r.chooser, P1);
                session
                    .submit(
                        r.request_id,
                        if yes {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("extra prompt")
            };
            let new = state.zones.object_of_card(card).unwrap();
            assert_eq!(
                state.zones.object(new).unwrap().zone,
                if yes {
                    ZoneId::Exile
                } else {
                    ZoneId::Graveyard(P1)
                }
            );
            assert!(state.stack_entry(spell).is_none());
        }
    }
}
