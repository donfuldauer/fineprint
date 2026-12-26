// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trigger detection over the two views of each event, followed by APNAP placement.
use super::environment::context;
use super::resolve::Script;
use super::*;
use crate::choice::{ChoiceTarget, DefinitionError};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::*;
use fineprint_dsl::ability::{AbilityAST, StepId, Trigger, TriggeredAbilityAST};
use fineprint_dsl::expr::{PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST};

/// The binding of the player `THAT_PLAYER` names in a beginning-of-step ability.
const STEP_PLAYER: &str = "$stepPlayer";

/// Whether the body or intervening "if" of a beginning-of-step ability refers to "that player".
fn names_that_player(ability: &TriggeredAbilityAST) -> bool {
    fn refers(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get("ref").is_some_and(|r| r == "THAT_PLAYER") || m.values().any(refers)
            }
            serde_json::Value::Array(a) => a.iter().any(refers),
            _ => false,
        }
    }
    serde_json::to_value(ability).is_ok_and(|v| refers(&v))
}

/// CR 608.2h, 113.7a. Keeps the object `host` that the source of a triggered `ability` is attached
/// to, if the ability reads it.
pub(super) fn bind_host(
    bindings: &mut BTreeMap<String, EventField>,
    ability: &TriggeredAbilityAST,
    host: Option<Referent>,
) {
    if let Some(Referent::Object(host)) = host
        && super::activated_keywords::reads_host(ability)
    {
        bindings.insert(interp::FORMER_HOST.into(), EventField::Object(host));
    }
}

pub(super) fn bind_fields(ctx: &mut EvalContext, fields: &BTreeMap<String, EventField>) {
    for (k, v) in fields {
        let item = match v {
            EventField::Object(o) => Referent::Object(*o),
            EventField::Objects(ids) => {
                ctx.bindings.insert(
                    k.clone(),
                    ids.iter().copied().map(Referent::Object).collect(),
                );
                continue;
            }
            EventField::Player(p) => {
                if k == STEP_PLAYER || k == BATCH_PLAYER {
                    ctx.that_player = Some(*p);
                }
                Referent::Player(*p)
            }
            // CR 702.121a. Melee's own X, read after any X of its source.
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))
                if k == "$entryX" || k == "$meleeOpponents" =>
            {
                ctx.x = Some(*n);
                continue;
            }
            EventField::Value(_) => continue,
        };
        ctx.bindings.insert(k.clone(), vec![item]);
    }
    // CR 603.7c. A delayed trigger that captured several objects or players stores the later ones
    // under `name#1`, `name#2` and so on. The variable names all of them.
    for name in fields.keys() {
        let mut later = (1u64..).map_while(|k| match fields.get(&format!("{name}#{k}")) {
            Some(EventField::Object(o)) => Some(Referent::Object(*o)),
            Some(EventField::Player(p)) => Some(Referent::Player(*p)),
            _ => None,
        });
        if let Some(first) = later.next()
            && let Some(all) = ctx.bindings.get_mut(name)
        {
            all.push(first);
            all.extend(later);
        }
    }
}

// CR 603.2: discover printed and keyword-generated abilities together.
#[derive(Clone, Copy)]
enum CastKeyword {
    Storm,
    Gravestorm,
    Cascade,
}

#[derive(Default)]
pub(super) struct TriggerScan {
    cast_keywords: BTreeMap<String, CastKeyword>,
    rules: Option<Result<crate::layers::RuleSet, Interrupt>>,
    suppressed: BTreeMap<PlayerId, bool>,
}

impl TriggerScan {
    // The same immutable event view serves every graveyard. A failed rule
    // scan leaves abilities active for every owner, as in the one-off query.
    fn graveyard_suppressed(
        &mut self,
        player: PlayerId,
        load: impl FnOnce() -> Result<crate::layers::RuleSet, Interrupt>,
    ) -> bool {
        *self.suppressed.entry(player).or_insert_with(|| {
            self.rules
                .get_or_insert_with(load)
                .as_ref()
                .is_ok_and(|rules| rules.graveyard_abilities_lost(player))
        })
    }

    pub(super) fn combat_triggers(
        &mut self,
        world: &World,
        id: ObjectId,
        evaluated: Option<&crate::layers::Evaluated>,
    ) -> Vec<TriggeredAbilityAST> {
        self.cast_keywords.clear();
        let mut generated = Vec::new();
        let mut out = Vec::new();
        // CR 603.6b. Layer evaluation already includes printed, copied and
        // granted abilities, with removals and multiplicity applied.
        let live = evaluated
            .filter(|_| world.permanents.get(id).is_some() && !world.game.effects().is_empty());
        let printed = if live.is_none() {
            world.active_faces_with(id, |player| {
                self.graveyard_suppressed(player, || world.live_rules())
            })
        } else {
            Vec::new()
        };
        // CR 310.12b. Without continuous effects the printed type line is the evaluated one.
        let siege = world.permanents.get(id).is_some()
            && printed.first().is_some_and(|face| {
                super::play::has_type(face, "Battle") && face.subtypes.iter().any(|s| s == "Siege")
            });
        for ability in printed.into_iter().flat_map(|face| &face.abilities).chain(
            live.into_iter()
                .flat_map(|view| &view.characteristics.abilities),
        ) {
            match ability {
                AbilityAST::Triggered(t) => out.push(t.clone()),
                AbilityAST::Keyword(k) if k.keyword != "WARD" => {
                    if let Ok(exp) = super::combat::ALL_KEYWORDS.expand(k) {
                        // The payment adapter installs these one-shot effects as
                        // the permanent resolves. Registering the generated
                        // enters wrapper too schedules a second copy.
                        let first = out.len();
                        out.extend(exp.triggered().into_iter().filter(|t| {
                        !(matches!(k.keyword.as_str(),"DASH"|"BLITZ"|"WARP")
                            && matches!(t.effect.as_slice(),[fineprint_dsl::effect::Instruction::CreateDelayedTrigger{..}]))
                    }).cloned());
                        // Keep origin separately from the body: a printed script
                        // can have exactly the same instructions as a macro.
                        let op = match k.keyword.as_str() {
                            "STORM" => CastKeyword::Storm,
                            "GRAVESTORM" => CastKeyword::Gravestorm,
                            "CASCADE" => CastKeyword::Cascade,
                            _ => continue,
                        };
                        generated.extend((first..out.len()).map(|i| (i, op)));
                    }
                }
                _ => {}
            }
        }
        if siege {
            out.push(crate::layers::SIEGE_DEFEAT.clone());
        }
        // A local identifier may occur on several merged components or
        // repeated grants. Keep it for the first occurrence and allocate
        // collision-free identifiers in characteristic order for the rest.
        if out.len() > 1 {
            let mut ids: std::collections::BTreeSet<_> =
                out.iter().map(|a| a.base.ability_id.clone()).collect();
            let mut seen = std::collections::BTreeSet::new();
            for (i, a) in out.iter_mut().enumerate() {
                if !seen.insert(a.base.ability_id.clone()) {
                    let mut candidate = format!("{}.instance.{i}", a.base.ability_id);
                    while !ids.insert(candidate.clone()) {
                        candidate.push('_');
                    }
                    a.base.ability_id = candidate;
                }
            }
        }
        for (i, op) in generated {
            self.cast_keywords
                .insert(out[i].base.ability_id.clone(), op);
        }
        out
    }
}

fn echo(pred: &PredicateAST) -> bool {
    matches!(pred, PredicateAST::Compare {lhs,..} if matches!(lhs.as_ref(),fineprint_dsl::expr::ValueExpressionAST::Memory(key) if key=="history.cameUnderControlSinceLastUpkeep"))
}
// CR 603.7c. The matcher of a delayed trigger can name the objects it captured.
fn matcher_context(w: &World, r: &TriggerRegistration) -> EvalContext {
    let mut ctx = context(r.controller, r.source);
    let delayed = &w.play.hooks.flow.delayed;
    if let Some(captured) = delayed.captured(r.source, &r.ability.base.ability_id) {
        bind_fields(&mut ctx, captured);
    }
    // CR 702.55c. The event can be about what a link of the source names.
    w.install_links(&mut ctx);
    ctx
}
struct Views<'a> {
    before: &'a World,
    after: &'a World,
}
impl Views<'_> {
    fn at(&self, v: StateView) -> &World {
        match v {
            StateView::PreEvent => self.before,
            StateView::PostEvent => self.after,
        }
    }
}

impl TriggerEnv for Views<'_> {
    fn limit_key(&self, v: StateView, r: &TriggerRegistration) -> String {
        self.at(v).limit_key(r.source, &r.ability.base.ability_id)
    }
    fn registrations(&self, v: StateView) -> Vec<TriggerRegistration> {
        let w = self.at(v);
        let mut regs = w.play.injected.clone();
        regs.extend(w.play.hooks.flow.delayed.registrations());
        // These snapshots belong to precisely one immutable event view.
        let mut scan = TriggerScan::default();
        let sources = w.permanents.ids();
        let layered = !w.game.effects().is_empty();
        let mut board = if layered {
            w.evaluated_permanents(&sources)
        } else {
            BTreeMap::new()
        };
        for source in sources {
            let Some(perm) = w.permanents.get(source) else {
                continue;
            };
            if perm.status().phased_out {
                continue;
            }
            let need_view = layered
                || !w
                    .permanents
                    .attachments_of(crate::permanent::AttachTarget::Permanent(source))
                    .is_empty();
            let evaluated = need_view
                .then(|| board.remove(&source).or_else(|| w.combat_object(source)))
                .flatten();
            let triggers = scan.combat_triggers(w, source, evaluated.as_ref());
            if triggers.is_empty() {
                continue;
            }
            let controller = if need_view {
                evaluated.and_then(|e| e.controller)
            } else {
                w.combat_object(source).and_then(|e| e.controller)
            }
            .unwrap_or_else(|| perm.controller());
            for a in triggers {
                if a.base
                    .functions_in
                    .as_ref()
                    .is_none_or(|zones| zones.contains(&fineprint_dsl::expr::Zone::Battlefield))
                    && a.effect.iter().all(super::instructions::supported)
                {
                    regs.push(TriggerRegistration {
                        source,
                        controller,
                        ability: a,
                    });
                }
            }
        }
        // CR 113.6, 702.62a. Honor generated functionsIn restrictions,
        // including both suspend triggers in exile. Cast triggers that
        // default to the stack retain their implicit zone.
        let zones = [ZoneId::Stack, ZoneId::Exile, ZoneId::Command]
            .into_iter()
            .chain(w.zones.players().into_iter().map(ZoneId::Graveyard))
            // CR 103.5. Opening hands are drawn before the game begins.
            .chain(
                w.zones
                    .players()
                    .into_iter()
                    .filter(|_| w.turn_number() > 0)
                    .map(ZoneId::Hand),
            );
        for zone in zones {
            for source in w.zones.contents(zone) {
                let Some(o) = w.zones.object(source) else {
                    continue;
                };
                if o.face_down {
                    continue;
                }
                for ability in scan.combat_triggers(w, source, None) {
                    let active = ability.base.functions_in.as_ref().map_or_else(
                        || {
                            w.play.variants.is_active(source)
                                || zone == ZoneId::Command
                                    && w.face(source).is_some_and(|f| {
                                        f.card_types
                                            .iter()
                                            .any(|t| matches!(t.as_str(), "Persona" | "Intrigue"))
                                    })
                                || zone == ZoneId::Stack
                                    && scan.cast_keywords.contains_key(&ability.base.ability_id)
                        },
                        |zones| {
                            zones
                                .iter()
                                .any(|z| crate::effects::zone_kind(*z) == Some(zone.kind()))
                        },
                    );
                    if active && ability.effect.iter().all(super::instructions::supported) {
                        regs.push(TriggerRegistration {
                            source,
                            controller: if w.play.variants.plane == Some(source) {
                                w.play.variants.controller.unwrap_or(o.owner)
                            } else if zone == ZoneId::Stack {
                                o.controller
                            } else {
                                o.owner
                            },
                            ability,
                        });
                    }
                }
            }
        }
        // CR 702.29c. "When you cycle this card" triggers from whatever zone the card is in now.
        if let Some(source) = w.just_cycled()
            && let Some(o) = w.zones.object(source)
        {
            let evaluated = w.combat_object(source);
            let controller = evaluated.as_ref().and_then(|e| e.controller);
            for ability in scan.combat_triggers(w, source, evaluated.as_ref()) {
                let listed = |r: &TriggerRegistration| {
                    r.source == source && r.ability.base.ability_id == ability.base.ability_id
                };
                if super::cycling::on_cycling_self(&ability)
                    && !regs.iter().any(listed)
                    && ability.effect.iter().all(super::instructions::supported)
                {
                    regs.push(TriggerRegistration {
                        source,
                        controller: controller.unwrap_or(o.owner),
                        ability,
                    });
                }
            }
        }
        regs
    }
    fn object_matches(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        id: ObjectId,
        sel: &ObjectSelectorAST,
    ) -> bool {
        // CR 603.2. Match an event subject in its own zone. An unqualified
        // predicate on a cast spell must not default to the battlefield.
        let w = self.at(v);
        let mut sel = sel.clone();
        if let ObjectSelectorAST::Filter(filter) = &mut sel
            && filter.zones.is_none()
            && let Some(o) = w.object(id)
        {
            filter.zones = Some(vec![o.zone]);
        }
        interp::select_objects(w, &matcher_context(w, r), &sel).is_ok_and(|s| s.items.contains(&id))
    }
    fn player_matches(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        p: PlayerId,
        g: &PlayerGroup,
    ) -> bool {
        interp::resolve_players(
            self.at(v),
            &matcher_context(self.at(v), r),
            &PlayerSelectorAST::Players(*g),
        )
        .is_ok_and(|s| s.items.contains(&p))
    }
    // CR 603.2, 109.5.
    fn player_reference_matches(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        p: PlayerId,
        reference: &ReferenceAST,
    ) -> bool {
        let w = self.at(v);
        let selector = PlayerSelectorAST::Ref(reference.clone());
        interp::resolve_players(w, &matcher_context(w, r), &selector)
            .is_ok_and(|s| s.items.contains(&p))
    }
    fn predicate_holds(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        let w = self.at(v);
        let ctx = matcher_context(w, r);
        let id = match field {
            Some(EventField::Player(p)) => {
                return interp::eval_predicate_player(w, &ctx, pred, *p) == Ok(true);
            }
            Some(EventField::Object(o)) => *o,
            _ => r.source,
        };
        w.object(id)
            .is_some_and(|o| interp::eval_predicate_object(w, &ctx, pred, &o) == Ok(true))
    }
    fn condition_holds(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        pred: &PredicateAST,
        fields: &BTreeMap<String, EventField>,
    ) -> bool {
        let w = self.at(v);
        if echo(pred) {
            return fields.get("$echoController") == Some(&EventField::Player(r.controller))
                || w.play.upkeep_control.get(&r.source) != Some(&r.controller);
        }
        // CR 702.100c: missing creature characteristics cannot win a comparison.
        if let Some(EventField::Object(entrant)) = fields.get("$evolveCreature")
            && [*entrant, r.source].iter().any(|&id| {
                !w.object(id)
                    .or_else(|| w.lki(id))
                    .is_some_and(|o| o.characteristics.card_types.contains("Creature"))
            })
        {
            return false;
        }
        let mut ctx = context(r.controller, r.source);
        ctx.x = match fields.get("$entryX") {
            Some(EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))) => Some(*n),
            _ => w.trigger_x(r.source, &r.ability),
        };
        bind_fields(&mut ctx, fields);
        w.install_links(&mut ctx);
        w.object(r.source)
            .or_else(|| w.lki(r.source))
            .is_some_and(|o| interp::eval_predicate_object(w, &ctx, pred, &o) == Ok(true))
    }
    fn is_visible_to_all(&self, id: ObjectId) -> bool {
        self.before.is_public_object(id)
    }
}

impl PlacementEnv for World {
    fn legal_targets(
        &self,
        t: &PendingTrigger,
        mode: Option<usize>,
        slot: usize,
        _: &[StackedTrigger],
    ) -> Vec<ChoiceTarget> {
        let s = match mode {
            Some(i) => t
                .modes
                .as_ref()
                .and_then(|m| m.modes.get(i))
                .and_then(|m| m.targets.as_ref())
                .and_then(|v| v.get(slot)),
            None => t.targets.get(slot),
        };
        let mut ctx = EvalContext::new(t.controller);
        ctx.source = t.source;
        bind_fields(&mut ctx, &t.bindings);
        self.install_links(&mut ctx);
        s.filter(|s| s.min <= s.max)
            .map_or_else(Vec::new, |s| self.candidates(&ctx, s))
    }
    fn announce_x(
        &self,
        choices: &mut ChoiceContext<'_>,
        t: &PendingTrigger,
        modes: &[u32],
    ) -> Result<XAnnouncement, Interrupt> {
        self.announce_trigger_x(choices, t, modes)
    }
    fn x_opens_mode(&self, t: &PendingTrigger, mode: u32) -> bool {
        self.trigger_mode_opens(t, mode)
    }
    fn is_public_object(&self, id: ObjectId) -> bool {
        self.zones.object(id).is_some_and(|o| {
            !o.face_down && !matches!(o.zone.kind(), ZoneKind::Library | ZoneKind::Hand)
        })
    }
    fn hides_source(&self, source: ObjectId) -> bool {
        self.in_library(source)
    }
}

impl World {
    // CR 701.37c. Snapshot X when the ability triggers, before the
    // permanent can leave or change in response.
    pub(super) fn monstrous_x(&self, source: ObjectId) -> Option<i64> {
        match self
            .permanents
            .get(source)
            .and_then(|p| p.designation("Monstrous"))
        {
            Some(crate::state::DesignationValue::Int(x)) => Some(*x),
            _ => None,
        }
    }

    /// The triggered abilities that can trigger now.
    pub(super) fn trigger_registrations(&self) -> Vec<TriggerRegistration> {
        Views {
            before: self,
            after: self,
        }
        .registrations(StateView::PostEvent)
    }

    pub(super) fn trigger_condition(&self, e: &StackEntry) -> bool {
        let EntryKind::Triggered(t) = &e.kind else {
            return true;
        };
        let Some(source) = t.source else { return false };
        let Some(ability) = t
            .snapshot
            .as_deref()
            .cloned()
            .or_else(|| self.triggered(source, &t.ability_id))
        else {
            return false;
        };
        let reg = TriggerRegistration {
            controller: t.controller,
            source,
            ability,
        };
        reg.ability.intervening_if.as_ref().is_none_or(|pred| {
            Views {
                before: self,
                after: self,
            }
            .condition_holds(StateView::PostEvent, &reg, pred, &t.bindings)
        })
    }
    pub(super) fn triggered(&self, id: ObjectId, name: &str) -> Option<TriggeredAbilityAST> {
        self.trigger_with_origin(id, name).map(|(a, _)| a)
    }
    fn trigger_with_origin(
        &self,
        id: ObjectId,
        name: &str,
    ) -> Option<(TriggeredAbilityAST, Option<CastKeyword>)> {
        if let Some(r) = self
            .play
            .injected
            .iter()
            .find(|r| r.source == id && r.ability.base.ability_id == name)
        {
            return Some((r.ability.clone(), None));
        }
        let mut scan = TriggerScan::default();
        let ability = scan
            .combat_triggers(self, id, self.combat_object(id).as_ref())
            .into_iter()
            .find(|a| a.base.ability_id == name)
            .or_else(|| {
                self.active_faces(id)
                    .into_iter()
                    .flat_map(|f| &f.abilities)
                    .find_map(|a| match a {
                        AbilityAST::Triggered(t) if t.base.ability_id == name => Some(t.clone()),
                        _ => None,
                    })
            })?;
        Some((ability, scan.cast_keywords.get(name).copied()))
    }
    fn fire_delayed(&mut self, before: &World, waiting: &[WaitingTrigger]) {
        if self.play.hooks.flow.delayed.is_empty() {
            return;
        }
        let mut delayed = std::mem::take(&mut self.play.hooks.flow.delayed);
        let pending = delayed.take_triggered(
            &Views {
                before,
                after: self,
            },
            self.turn_number(),
            waiting,
        );
        self.play.hooks.flow.delayed = delayed;
        self.queue_snapshots(pending);
    }
    fn enqueue(&mut self, waiting: Vec<WaitingTrigger>, origin: TriggerOrigin) {
        for mut t in waiting {
            if let Some(a) = self.triggered(t.source, &t.ability_id) {
                self.default_trigger_x(t.source, &a, &mut t.bindings);
                bind_host(&mut t.bindings, &a, self.attached_to(t.source));
                self.play
                    .waiting
                    .push((PendingTrigger::from_waiting(t, &a, origin), a));
            }
        }
    }

    // CR 702.21a. Preserve the binding through waiting, placement and resolution.
    pub(super) fn targeted(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        let mut event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::BecameTarget])
            .with_object(Some(target), Some(target));
        event.fields.insert("by".into(), EventField::Object(by));
        self.detect_events(&[event])?;
        let Some(controller) = self.live_controller(target) else {
            return Ok(());
        };
        if !crate::casting::CastState::are_opponents(self, caster, controller) {
            return Ok(());
        }
        let Some(f) = self.combat_object(target) else {
            return Ok(());
        };
        let mut pending = vec![];
        for a in &f.characteristics.abilities {
            if let AbilityAST::Keyword(k) = a
                && k.keyword.eq_ignore_ascii_case("WARD")
                && let Ok(expanded) = crate::keywords::ALL_KEYWORDS.expand(k)
            {
                for trigger in expanded.triggered() {
                    let waiting = WaitingTrigger {
                        source: target,
                        controller,
                        ability_id: trigger.base.ability_id.clone(),
                        look_back: None,
                        event_indices: vec![],
                        bindings: BTreeMap::from([("$wardTarget".into(), EventField::Object(by))]),
                    };
                    pending.push((
                        PendingTrigger::from_waiting(waiting, trigger, TriggerOrigin::Event),
                        trigger.clone(),
                    ));
                }
            }
        }
        self.play.waiting.extend(pending);
        Ok(())
    }
    pub(super) fn detect_events(&mut self, events: &[TriggerEvent]) -> Result<(), Interrupt> {
        let snap = self.clone();
        self.observe(&snap, events)
    }
    pub(super) fn observe(
        &mut self,
        before: &World,
        events: &[TriggerEvent],
    ) -> Result<(), Interrupt> {
        self.work_scope(|w| {
            let waiting = w.waiting_triggers();
            w.observe_counted(before, &mut before.memories.clone(), events)?;
            w.judge_triggers(waiting);
            Ok(())
        })
    }
    // CR 603.2c, 400.7. `counted` holds the uses of limited triggers, also of
    // sources that have left, over every batch observed against one `before`.
    fn observe_counted(
        &mut self,
        before: &World,
        counted: &mut crate::memory::MemoryTable,
        events: &[TriggerEvent],
    ) -> Result<(), Interrupt> {
        for event in events {
            if event
                .kinds
                .contains(&fineprint_dsl::ability::EventKind::ControlChanged)
                && let (Some(id), Some(player)) = (event.subject_post, event.subject_player)
            {
                self.control_history(id, player);
            }
        }
        let mut memory = self.memories.clone();
        crate::triggers::carry_limits(counted, &memory);
        self.designation_events(before, events);
        let waiting = detect_in_scope(
            &Views {
                before,
                after: self,
            },
            counted,
            &mut memory,
            self.turn_number(),
            events,
            |view, controller, event| {
                // CR 801.7a. Check the appropriate side of a zone change.
                let (world, id) = match view {
                    StateView::PreEvent => (before, event.subject_pre),
                    StateView::PostEvent => (&*self, event.subject_post),
                };
                let inside = |p| world.influence(controller, p);
                let visible = |object| {
                    world
                        .object(object)
                        .is_none_or(|o| inside(o.controller.unwrap_or(o.owner)))
                };
                !self.has_lost(controller)
                    && (world.limited_influence(controller).is_none()
                        || event.subject_player.is_none_or(inside)
                            && id.is_none_or(visible)
                            && event.fields.values().all(|value| match value {
                                EventField::Object(o) => visible(*o),
                                EventField::Objects(objects) => {
                                    objects.iter().copied().all(visible)
                                }
                                EventField::Player(p) => inside(*p),
                                EventField::Value(_) => true,
                            }))
            },
        );
        self.memories = memory;
        self.fire_delayed(before, &waiting);
        // CR 603.10a. Snapshot a departing source's ability before the
        // simultaneous zone changes remove its registration.
        for mut t in waiting {
            let registered = if t.look_back.is_some() {
                before
            } else {
                &*self
            };
            if let Some((a, op)) = registered.trigger_with_origin(t.source, &t.ability_id) {
                let host = registered.attached_to(t.source);
                let host = host.or_else(|| before.attached_to(t.source));
                bind_host(&mut t.bindings, &a, host);
                if let Some(x) = self
                    .trigger_x(t.source, &a)
                    .or_else(|| before.trigger_x(t.source, &a))
                {
                    t.bindings.insert(
                        "$entryX".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(x)),
                    );
                }
                registered.default_trigger_x(t.source, &a, &mut t.bindings);
                // CR 702.40a. Store the count before priority can change it.
                if matches!(op, Some(CastKeyword::Gravestorm)) {
                    t.bindings.insert(
                        "$storm".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                            self.play.grave_count,
                        )),
                    );
                } else if matches!(op, Some(CastKeyword::Storm)) {
                    t.bindings.insert(
                        "$storm".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                            self.play.cast.len().saturating_sub(1) as i64,
                        )),
                    );
                } else if matches!(op, Some(CastKeyword::Cascade)) {
                    t.bindings
                        .insert("$cascade".into(), EventField::Object(t.source));
                }
                self.play
                    .waiting
                    .push((PendingTrigger::from_waiting(t, &a, TriggerOrigin::Event), a));
            }
        }
        Ok(())
    }
    // CR 603.6a, 603.10. Nested counter/copy batches must not advance the
    // cursor until every simultaneous entrant has its initial state.
    pub(super) fn assemble_entry<T>(
        &mut self,
        before: &World,
        apply: impl FnOnce(&mut Self) -> Result<T, Interrupt>,
    ) -> Result<T, Interrupt> {
        let outer = std::mem::replace(&mut self.play.hooks.assembling_entry, true);
        let result = apply(self);
        self.play.hooks.assembling_entry = outer;
        let value = result?;
        self.observe_batches(before)?;
        Ok(value)
    }

    /// CR 611.3a, 613.5. Bring the P/T counts of static abilities up to date after a change
    /// that moved no object, such as the start or end of a control or type effect.
    pub(super) fn refresh_counts(&mut self) -> Result<(), Interrupt> {
        let (game, skipped) =
            crate::layers::statics::recount(&Board::of(self).static_inputs()).map_err(failure)?;
        if let Some(game) = game {
            self.game = game;
        }
        self.report_skipped(skipped);
        Ok(())
    }

    /// CR 611.3a, 611.3b, 702.26b. Install or remove the static effects of permanents that
    /// changed face, door, phased status, components or controller without a zone change.
    /// Call it before trigger detection, which reads the resulting objects.
    pub(super) fn refresh_statics(&mut self, changed: &[ObjectId]) -> Result<(), Interrupt> {
        // CR 611.3c. An entrant without a timestamp belongs to an entry batch that is not
        // observed yet; `observe_batches` stamps it and compiles its static abilities.
        let stamps = self.game.timestamps();
        let unstamped = |id| stamps.object_timestamp(id).is_none();
        if self.permanents.ids().into_iter().any(unstamped) {
            return Ok(());
        }
        let (game, skipped) =
            crate::layers::statics::refresh(&Board::of(self).static_inputs(), changed)
                .map_err(failure)?;
        if let Some(game) = game {
            self.game = game;
        }
        self.report_skipped(skipped);
        self.check_ascend()
    }

    /// CR 611.3a. Installs the static abilities of the current objects. One that can't be carried
    /// out is left out alone and reported.
    pub(super) fn rebuild_statics(&mut self) -> Result<(), Interrupt> {
        let (game, skipped) =
            crate::layers::statics::rebuild(&Board::of(self).static_inputs(), false)
                .map_err(failure)?;
        self.game = game;
        self.report_skipped(skipped);
        Ok(())
    }

    /// Reports each of `skipped` once while its object exists (REQ-NET-004). What the fault of
    /// the open scope already covers is reported by a later one.
    fn report_skipped(&mut self, skipped: crate::layers::statics::Skipped) {
        self.forget_skipped();
        for ((object, ability), why) in skipped {
            let key = (object, ability);
            if self.play.hooks.skipped_statics.contains(&key) {
                continue;
            }
            let e = crate::choice::DefinitionError::new(format!("{UNSUPPORTED}{why}"))
                .of_ability(&key.1)
                .of_object(Some(object));
            if self.report_definition(&e) {
                self.play.hooks.skipped_statics.insert(key);
            }
        }
    }

    /// Forgets the skipped static abilities of objects that no longer exist.
    pub(super) fn forget_skipped(&mut self) {
        let zones = &self.zones;
        self.play
            .hooks
            .skipped_statics
            .retain(|(object, _)| zones.object(*object).is_some());
    }

    pub(super) fn observe_batches(&mut self, before: &World) -> Result<(), Interrupt> {
        if self.play.hooks.assembling_entry {
            return Ok(());
        }
        self.work_scope(|w| w.observe_logged(before))
    }

    fn observe_logged(&mut self, before: &World) -> Result<(), Interrupt> {
        // Recompile when a source or one of the supported graveyard counts can change.
        // Match timestamps come from entry order, never the order of inspection.
        self.expire_flow(None)?;
        self.expire_face_down()?;
        self.expire_cost_layers();
        self.sync_reconfigured()?;
        let mut transfers = Vec::new();
        let mut refresh = false;
        let mut attached = Vec::new();
        let mut digital_entries = Vec::new();
        for batch in self.events.log().batches_since(self.play.cursor as u64) {
            for event in &batch.events {
                // Snapshot evaluated subtypes before lethal damage removes the source.
                if let GameEvent::Damage {
                    source: Some(id),
                    source_controller: Some(p),
                    target: crate::events::DamageTarget::Player(_),
                    combat: true,
                    amount,
                } = *event.instance.event()
                    && amount > 0
                    && let Some(c) = before.combat_object(id)
                {
                    if c.characteristics.card_types.contains("Creature")
                        && (c.characteristics.subtypes.contains("Assassin") || before.is_leader(id))
                    {
                        self.play.freerunning.insert(p);
                    }
                    for kind in c.characteristics.subtypes {
                        if self.vocabulary.is_subtype_of("Creature", &kind) {
                            self.play.prowl.entry(p).or_default().insert(kind);
                        }
                    }
                }
                // CR 712.6e. Only the chosen play and its resolving
                // permanent inherit the back face. Every later move resets it.
                if let crate::events::Outcome::ZoneChange(m) = event.outcome {
                    if m.from == ZoneId::Stack
                        && let Some(snapshot) = before.departing_storm(m.old)
                    {
                        self.play.hooks.storm.insert(m.old, snapshot);
                    }
                    if matches!(
                        event.instance.event(),
                        GameEvent::ZoneChange {
                            cause: ZoneChangeCause::Discard,
                            ..
                        }
                    ) && m.to.kind() == ZoneKind::Graveyard
                    {
                        self.play.discarded.insert(m.new);
                    }
                    if m.from == ZoneId::Battlefield && m.to.kind() == ZoneKind::Graveyard {
                        self.play.grave_count = self.play.grave_count.saturating_add(1);
                    }
                    if m.old != m.new {
                        if self.format.digital_extensions.enabled {
                            digital_entries.push(m.new);
                        }
                        self.play.upkeep_control.remove(&m.old);
                        self.play.entry_x.remove(&m.old);
                        self.play.read_ahead.remove(&m.old);
                        if m.to == ZoneId::Battlefield
                            && m.from == ZoneId::Stack
                            && let Some(x) = before
                                .memories
                                .get(m.old)
                                .and_then(|m| m.spell_history())
                                .and_then(|h| h.x_value)
                        {
                            self.play.entry_x.insert(m.new, x);
                        }
                        if let Some((controller, effect)) = self.play.suspend_haste.remove(&m.old) {
                            self.game.remove_effect(effect);
                            if m.from == ZoneId::Stack
                                && m.to == ZoneId::Battlefield
                                && self
                                    .permanents
                                    .get(m.new)
                                    .is_some_and(|o| o.controller() == controller)
                            {
                                transfers.push((m.new, controller));
                            }
                        }
                    }
                    // Component residencies were allocated by the event layer.
                    if m.from == ZoneId::Battlefield
                        && m.from != m.to
                        && let Some(perm) = before.permanents.get(m.old)
                    {
                        for &card in &perm.components {
                            if let Some(id) = self.zones.object_of_card(card)
                                && id != m.new
                            {
                                self.game
                                    .stamp_object(id, crate::layers::StampReason::EntersZone)
                                    .map_err(|e| failure(e.to_string()))?;
                            }
                        }
                    }
                    let chosen = self.play.play_back == Some(m.old);
                    if chosen {
                        self.play.play_back = None;
                    }
                    if (chosen && matches!(m.to, ZoneId::Stack | ZoneId::Battlefield))
                        || (m.from == ZoneId::Stack
                            && m.to == ZoneId::Battlefield
                            && self.play.back_faces.contains(&m.old)
                            // CR 712.10. The permanent itself says which face is up.
                            && self.nonmodal_back(m.new).is_none())
                    {
                        self.play.back_faces.insert(m.new);
                    }
                }
                let entered = match event.outcome {
                    crate::events::Outcome::ZoneChange(m) => {
                        // REQ-FMT-004. Recompile after clearing perpetual edits
                        // even when neither side of the move is a battlefield or graveyard.
                        refresh |= m.to == ZoneId::Command
                            && self
                                .format
                                .leader
                                .as_ref()
                                .is_some_and(|f| f.remove_perpetual_on_command_zone);
                        refresh |= [m.from.kind(), m.to.kind()]
                            .iter()
                            .any(|z| matches!(z, ZoneKind::Battlefield | ZoneKind::Graveyard));
                        (m.to == ZoneId::Battlefield).then_some(m.new)
                    }
                    crate::events::Outcome::TokenCreated { object } => {
                        refresh = true;
                        Some(object)
                    }
                    // CR 613.7a, 613.7e. Its static abilities take the new timestamp.
                    crate::events::Outcome::Attached { .. } => {
                        if let GameEvent::Attach { attachment, .. } = *event.instance.event() {
                            attached.push(attachment);
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(id) = entered
                    && self.permanents.get(id).is_some()
                    && self.game.timestamps().object_timestamp(id).is_none()
                {
                    self.game
                        .stamp_object(id, crate::layers::StampReason::EntersZone)
                        .map_err(|e| failure(e.to_string()))?;
                }
            }
        }
        for id in digital_entries {
            self.digital_residency(id);
        }
        for (id, p) in transfers {
            self.grant_suspend_haste(id, p)?;
        }
        if refresh {
            self.rebuild_statics()?;
        } else if !attached.is_empty() {
            self.refresh_statics(&attached)?;
        } else {
            self.refresh_counts()?;
        }
        self.check_ascend()?;
        let mut counters = BTreeMap::new();
        let mut entries = Vec::new();
        let mut counted = before.memories.clone();
        for i in self.play.cursor..self.events.log().len() {
            let batch = &self.events.log().batches()[i];
            let mut left = vec![];
            let mut crossings = Vec::new();
            for e in &batch.events {
                let entered = match e.outcome {
                    crate::events::Outcome::TokenCreated { object } => Some(object),
                    crate::events::Outcome::ZoneChange(m)
                        if m.to == ZoneId::Battlefield && m.from != m.to =>
                    {
                        Some(m.new)
                    }
                    _ => None,
                };
                if let Some(id) = entered
                    && self
                        .face(id)
                        .is_some_and(|f| super::play::keyword(f, "READ_AHEAD"))
                {
                    self.play.read_ahead.insert(id);
                }
                if let Some(event) = entered.and_then(|id| self.entry_lore(id)) {
                    entries.push(event);
                }
                if let crate::events::Outcome::ZoneChange(m) = e.outcome
                    && let Some(old) = before.zones.object(m.old)
                    && self.zones.object(m.new).is_some()
                {
                    if m.from == ZoneId::Battlefield && m.from != m.to {
                        left.push(m.old);
                    }
                    // Drawing discloses the position to everyone. Only a viewer
                    // who knew the top card also knows exactly which card moved.
                    // Hidden selections from a library grant neither entitlement.
                    let mut observers = vec![];
                    let mut indexed = vec![];
                    let mut shifted = vec![];
                    if self.play.hooks.revealed_draws.remove(&m.old) {
                        observers = self.zones.players();
                        indexed.clone_from(&observers);
                        if let ZoneId::Library(owner) = m.to
                            && let Some(index) =
                                self.library(owner).iter().position(|id| *id == m.new)
                        {
                            for &viewer in &observers {
                                shifted.push((viewer, owner, index, m.new));
                            }
                        }
                    } else if let GameEvent::Draw { player } = e.instance.event() {
                        // Re-establish positions only for a disclosed removal of
                        // the top card. Never infer an index after a hidden move.
                        let previous = before.library(*player);
                        let top_removed = previous.first() == Some(&m.old)
                            && previous[1..] == self.library(*player);
                        indexed = self.zones.players();
                        for &viewer in &indexed {
                            let positions = before.play.knowledge.position_known(
                                &before.zones,
                                viewer,
                                *player,
                            );
                            if positions.get(&0) == Some(&m.old) {
                                observers.push(viewer);
                            }
                            if top_removed {
                                for (index, object) in positions {
                                    if let Some(index) = index.checked_sub(1) {
                                        shifted.push((viewer, *player, index, object));
                                    }
                                }
                            }
                        }
                    }
                    self.play
                        .knowledge
                        .on_move_indexed(&self.zones, old, &m, &observers, &indexed)
                        .map_err(|e| failure(format!("knowledge: {e:?}")))?;
                    for (viewer, owner, index, object) in shifted {
                        self.play
                            .knowledge
                            .set_position_known(&self.zones, viewer, owner, index, object)
                            .map_err(|e| failure(format!("draw position: {e:?}")))?;
                    }
                }
            }
            let mut events = events_from_batch_with_lki(batch, &self.lki);
            let mut placed = Vec::new();
            // CR 607.2h, 702.154a. The linked ability triggers on the payment of its own cost.
            if let Some((link, attacker)) = &self.play.combat.paying
                && let Ok(link) = fineprint_dsl::ability::FilterValue::name(link.as_str())
            {
                for event in &mut events {
                    if event
                        .kinds
                        .contains(&fineprint_dsl::ability::EventKind::Tapped)
                    {
                        event
                            .fields
                            .insert("paidCost".into(), EventField::Value(link.clone()));
                        event
                            .fields
                            .insert("paidFor".into(), EventField::Object(*attacker));
                    }
                }
            }
            for e in &mut events {
                use fineprint_dsl::ability::{EventKind, FilterValue};
                self.mark_cycled(e);
                // CR 603.6a, 616.1b. A replacement can have changed who controls the token as it
                // entered, after the logged event was carried out.
                if e.kinds.contains(&EventKind::TokenCreated)
                    && let Some(token) = e.subject_post.and_then(|id| self.permanents.get(id))
                {
                    e.fields
                        .insert("controller".into(), EventField::Player(token.controller()));
                }
                // CR 702.55a. Only the last step of its resolution, not being countered.
                if e.kinds.contains(&EventKind::ZoneChange)
                    && e.subject_pre.is_some()
                    && e.subject_pre == self.play.hooks.resolved_spell
                {
                    e.fields.insert(
                        "resolving".into(),
                        EventField::Value(FilterValue::Bool(true)),
                    );
                }
                // CR 702.94a. "When you reveal this card this way."
                if e.kinds.contains(&EventKind::Drawn)
                    && let Some(id) = e.subject_post
                    && self.play.hooks.revealed_on_draw.remove(&id)
                {
                    self.show_action_object(id)?;
                    self.begin_miracle_reveal(id)?;
                    e.fields
                        .insert("miracle".into(), EventField::Value(FilterValue::Bool(true)));
                }
                // CR 702.63a. Record the count immediately after this change,
                // even when other events in the same execution touch it again.
                let put = e.kinds.contains(&EventKind::CountersPut);
                if (put || e.kinds.contains(&EventKind::CountersRemoved))
                    && let Some(id) = e.subject_post
                    && let Some(EventField::Value(FilterValue::Name(kind))) = e.fields.get("kind")
                    && let Some(EventField::Value(FilterValue::Int(amount))) =
                        e.fields.get("amount")
                    && *amount > 0
                {
                    let count = counters
                        .entry((id, kind.clone()))
                        .or_insert_with(|| before.events.markers().counter(id, kind));
                    if put {
                        placed.push((id, kind.clone()));
                        let after = count.saturating_add(*amount);
                        if kind == "lore" {
                            crossings.push((id, *count, after));
                        }
                        *count = after;
                    } else {
                        *count = count.saturating_sub(*amount).max(0);
                        e.fields.insert(
                            "remaining".into(),
                            EventField::Value(FilterValue::Int(*count)),
                        );
                    }
                }
                if e.kinds.contains(&fineprint_dsl::ability::EventKind::Dies)
                    && let Some(id) = e.subject_pre
                    && let Some(o) = self.lki(id)
                {
                    self.play.died.push(o);
                }
            }
            // CR 122.1c, 122.1d, 122.1h. These counters work however they were put on.
            for (id, kind) in placed {
                crate::effects::ensure_counter_rules(self, id, &kind)?;
            }
            if !self.play.suppress_triggers {
                let waiting = self.waiting_triggers();
                self.observe_counted(before, &mut counted, &events)?;
                for (id, old, new) in crossings {
                    self.crossed(id, old, new);
                }
                self.judge_triggers(waiting);
            }
            self.play.cursor = i + 1;
            for id in left {
                self.fire_hooks(crate::effects::TurnEvent::LeftBattlefield(id))?;
            }
        }
        self.play.hooks.entry_lore.append(&mut entries);
        // CR 704.5k. Permanents that come in one after the other do not tie.
        self.refresh_worlds();
        Ok(())
    }

    /// Reports that one ability of `keyword` on `object` is left out alone.
    fn report_keyword(
        &mut self,
        object: ObjectId,
        keyword: &fineprint_dsl::ability::KeywordInstanceAST,
        why: &str,
    ) {
        self.report_definition(
            &DefinitionError::new(format!("keyword {}: {why}", keyword.keyword))
                .of_ability(&keyword.base.ability_id)
                .of_object(Some(object)),
        );
    }

    // CR 614.12. Project keyword entry replacements against the spell before
    // the zone change. The chosen counters belong to the new object.
    pub(super) fn cost_entry_counters(
        &mut self,
        id: ObjectId,
        controller: PlayerId,
        history: &crate::memory::SpellHistory,
    ) -> Result<BTreeMap<String, i64>, Interrupt> {
        use crate::replacement::{
            EtbAction, EtbContext, EtbEffect, EtbEffects, EtbEntry, EtbScope, resolve_entering,
        };
        let mut effects = EtbEffects::new();
        let Some(face) = self.face(id) else {
            return Ok(BTreeMap::new());
        };
        for a in face.abilities.clone() {
            let AbilityAST::Keyword(ref k) = a else {
                continue;
            };
            if !crate::keywords::was_cast_with(history, &k.keyword.to_ascii_lowercase()) {
                continue;
            }
            // Neither keyword has a short form.
            #[allow(clippy::disallowed_methods)]
            let args = crate::keywords::KeywordArgs::new(k);
            if matches!(k.keyword.as_str(), "IMPENDING" | "ESCAPE") {
                let counters = if k.keyword == "IMPENDING" {
                    args.count("n")
                        .ok()
                        .flatten()
                        .map(|n| ("time".into(), n as i64))
                } else {
                    match crate::keywords::escape_counters(&args) {
                        Ok(counters) => counters,
                        Err(e) => {
                            self.report_keyword(id, k, &e.to_string());
                            continue;
                        }
                    }
                };
                if let Some((kind, amount)) = counters {
                    let effect = self
                        .game
                        .issue_effect_id()
                        .map_err(|e| failure(e.to_string()))?;
                    let entry =
                        EtbEffect::new(effect, EtbAction::EntersWithCounters { kind, amount })
                            .with_source(id)
                            .with_scope(EtbScope::ThisPermanent);
                    if let Err(e) = effects.add(entry) {
                        self.report_keyword(id, k, &e.to_string());
                    }
                }
            }
        }
        if effects.is_empty() {
            return Ok(BTreeMap::new());
        }
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        let ctx = EtbContext {
            env: &env,
            continuous: self.game.effects(),
            effects: &effects,
        };
        let entry = EtbEntry {
            object: id,
            controller,
            own_statics: vec![],
        };
        // Only additive counter replacements occur here. Their order has
        // no effect on the resulting totals.
        let mut resolved = resolve_entering(
            &ctx,
            &[entry],
            &BTreeMap::new(),
            &mut ChoiceContext::auto_default(),
        )?;
        Ok(resolved
            .pop()
            .ok_or_else(|| failure("missing entry projection".into()))?
            .projected
            .counters)
    }

    // CR 608.3g. Create the delayed ability during permanent resolution.
    pub(super) fn cost_entry(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        controller: PlayerId,
        history: &crate::memory::SpellHistory,
        counters: BTreeMap<String, i64>,
    ) -> Result<(), Interrupt> {
        // CR 122.6, 614.16. Counters given on entry are open to counter replacements.
        for (kind, amount) in counters {
            crate::effects::EffectHost::emit(
                self,
                choices,
                EventBatch::from_events(vec![GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(id),
                    kind,
                    amount,
                }]),
            )?;
        }
        let Some(f) = self.face(id) else {
            return Ok(());
        };
        let abilities = f.abilities.clone();
        for a in &abilities {
            let AbilityAST::Keyword(k) = a else { continue };
            if !crate::keywords::was_cast_with(history, &k.keyword.to_ascii_lowercase()) {
                continue;
            }
            if k.keyword == "IMPENDING" && self.events.markers().counter(id, "time") > 0 {
                // CR 400.7d, 702.176a. The end step ability asks how this spell was cast.
                self.memories
                    .get_mut_or_default(id)
                    .set_spell_history(history.clone());
                self.cost_layer(id, controller, "IMPENDING")?;
            }
            if !matches!(k.keyword.as_str(), "DASH" | "BLITZ" | "WARP") {
                continue;
            }
            let expansion = match crate::keywords::ALL_KEYWORDS.expand(k) {
                Ok(expansion) => expansion,
                Err(e) => {
                    self.report_keyword(id, k, &e.to_string());
                    continue;
                }
            };
            for t in expansion.triggered() {
                if let [
                    fineprint_dsl::effect::Instruction::CreateDelayedTrigger {
                        trigger,
                        effect,
                        ..
                    },
                ] = t.effect.as_slice()
                {
                    let mut delayed = t.clone();
                    delayed.trigger = trigger.clone();
                    delayed.base.condition = None;
                    delayed.intervening_if = None;
                    delayed.effect = effect.clone();
                    self.play.delayed_costs.insert(id, (controller, delayed));
                }
            }
        }
        Ok(())
    }

    // CR 702.35a-b. Only the actual discard replacement creates this trigger.
    pub(super) fn madness_trigger(
        &mut self,
        source: ObjectId,
        controller: PlayerId,
    ) -> Result<(), Interrupt> {
        let Some(keyword) = self.face(source).and_then(|f| {
            f.abilities.iter().find_map(|a| match a {
                AbilityAST::Keyword(k) if k.keyword == "MADNESS" => Some(k),
                _ => None,
            })
        }) else {
            return Ok(());
        };
        let expansion = match crate::keywords::ALL_KEYWORDS.expand(keyword) {
            Ok(expansion) => expansion,
            Err(e) => {
                let keyword = keyword.clone();
                self.report_keyword(source, &keyword, &e.to_string());
                return Ok(());
            }
        };
        for a in expansion.triggered() {
            let w = WaitingTrigger {
                source,
                controller,
                ability_id: a.base.ability_id.clone(),
                look_back: None,
                event_indices: vec![],
                bindings: BTreeMap::from([(
                    "$discardedToExile".into(),
                    EventField::Object(source),
                )]),
            };
            self.play.waiting.push((
                PendingTrigger::from_waiting(w, a, TriggerOrigin::Event),
                a.clone(),
            ));
        }
        Ok(())
    }
    fn end_cost_triggers(&mut self) {
        for (source, (controller, a)) in std::mem::take(&mut self.play.delayed_costs) {
            let waiting = WaitingTrigger {
                controller,
                source,
                ability_id: a.base.ability_id.clone(),
                look_back: None,
                event_indices: vec![],
                bindings: ["$warpPermanent", "$dashPermanent", "$blitzPermanent"]
                    .map(|k| (k.into(), EventField::Object(source)))
                    .into(),
            };
            self.play.waiting.push((
                PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Delayed),
                a,
            ));
        }
    }
    // CR 122.1i, 729.1, 805.4d. Once for each active player with rad counters. The
    // ability exists only while there are counters, so it stays unregistered.
    fn rad_triggers(&mut self, active: PlayerId) {
        use crate::triggers::{SourcelessAbility, SourcelessKind};
        for p in crate::format::paired::members(&self.game, active) {
            if self.game.player(p).is_none_or(|s| s.counter("rad") <= 0) {
                continue;
            }
            self.play
                .sourceless
                .register(p, SourcelessKind::RadCounters);
            let trigger = self
                .play
                .sourceless
                .fire(p, p, SourcelessAbility::RadCounters);
            self.play
                .sourceless
                .unregister(p, SourcelessKind::RadCounters);
            self.play.inherent.extend(trigger);
        }
    }
    pub(super) fn phase_triggers(&mut self, at: StepId) {
        // CR 805.4. The step belongs to every member of the active team.
        let team: Vec<PlayerId> = self
            .active_player()
            .into_iter()
            .flat_map(|p| crate::format::paired::members(&self.game, p))
            .collect();
        for &p in &team {
            let trigger = match at {
                StepId::End => crate::designations::monarch_end_step_trigger(self, p),
                StepId::Upkeep => crate::designations::initiative_upkeep_trigger(self, p),
                _ => None,
            };
            self.play.inherent.extend(trigger);
        }
        if at == StepId::PrecombatMain
            && let Some(&p) = team.first()
        {
            self.rad_triggers(p);
        }
        if at == StepId::End {
            self.end_cost_triggers();
        }
        if team.is_empty() {
            return;
        }
        let view = Views {
            before: self,
            after: self,
        };
        let mut waiting = vec![];
        for r in view.registrations(StateView::PostEvent) {
            if let Trigger::PhaseStep { step, whose } = &r.ability.trigger
                && *step == at
                && let Ok(whose) =
                    interp::resolve_players(self, &context(r.controller, r.source), whose)
            {
                let mut players = team.iter().filter(|&p| whose.items.contains(p)).peekable();
                if players.peek().is_none() {
                    continue;
                }
                // CR 805.4d. Once for each such player if the ability refers to "that
                // player", otherwise once for the step.
                let bindings: Vec<_> = if names_that_player(&r.ability) {
                    players
                        .map(|&p| BTreeMap::from([(STEP_PLAYER.into(), EventField::Player(p))]))
                        .collect()
                } else {
                    vec![BTreeMap::new()]
                };
                for bindings in bindings {
                    if r.ability.intervening_if.as_ref().is_none_or(|pred| {
                        view.condition_holds(StateView::PostEvent, &r, pred, &bindings)
                    }) {
                        waiting.push(WaitingTrigger {
                            source: r.source,
                            controller: r.controller,
                            ability_id: r.ability.base.ability_id.clone(),
                            look_back: None,
                            event_indices: vec![],
                            bindings,
                        });
                    }
                }
            }
        }
        if !self.play.hooks.flow.delayed.is_empty() {
            self.fire_delayed(&self.clone(), &waiting);
        }
        if at == StepId::Upkeep {
            // The intervening-if is relative to the preceding real upkeep, even
            // when that boundary advances before the trigger resolves.
            for t in &mut waiting {
                if self
                    .triggered(t.source, &t.ability_id)
                    .is_some_and(|a| a.intervening_if.as_ref().is_some_and(echo))
                {
                    t.bindings
                        .insert("$echoController".into(), EventField::Player(t.controller));
                }
            }
            for id in self.permanents.ids() {
                if let Some(p) = self.permanents.get(id).map(|o| o.controller())
                    && team.contains(&p)
                {
                    self.play.upkeep_control.insert(id, p);
                }
            }
        }
        self.enqueue(waiting, TriggerOrigin::Event);
    }
    // CR 603.3d, 601.2d. Cap the request before the chooser sees it.
    // A cap below the minimum makes the slot unfillable in legal_targets.
    pub(super) fn cap_trigger_divisions(
        &self,
        trigger: &mut PendingTrigger,
        ability: &TriggeredAbilityAST,
    ) {
        let mut ctx = EvalContext::new(trigger.controller);
        ctx.source = trigger.source;
        bind_fields(&mut ctx, &trigger.bindings);
        self.install_links(&mut ctx);
        let cap = |slots: &mut [fineprint_dsl::ability::TargetSlotAST],
                   effect: &[fineprint_dsl::effect::Instruction]| {
            if slots.is_empty() {
                return;
            }
            let script = Script::new(slots.to_vec(), None, effect.to_vec());
            for (index, total) in script.divisions(self, &ctx) {
                slots[index].max = slots[index]
                    .max
                    .min(u32::try_from(total).unwrap_or(u32::MAX));
            }
        };
        cap(&mut trigger.targets, &ability.effect);
        if let Some(set) = &mut trigger.modes {
            for mode in &mut set.modes {
                if let Some(slots) = &mut mode.targets {
                    cap(slots, &mode.effect);
                }
            }
        }
    }

    /// Reports the modes of `t` that have a cost, which no step of putting it on the stack could
    /// pay, so they weren't offered (REQ-NET-004, CR 603.3c, 603.3d). Whether there are any.
    fn report_costed_modes(&mut self, t: &PendingTrigger) -> bool {
        let modes = t.modes.iter().flat_map(|set| &set.modes);
        let costed: Vec<_> = modes
            .filter(|m| m.cost.is_some())
            .map(|m| m.id.as_str())
            .collect();
        if costed.is_empty() {
            return false;
        }
        let why = format!(
            "a mode of a triggered ability can't have a cost, so it can't be chosen: {}",
            costed.join(", ")
        );
        self.report_definition(
            &DefinitionError::new(why)
                .of_ability(&t.ability_id)
                .of_object(t.source),
        );
        true
    }

    pub(super) fn stack_waiting(
        &mut self,
        apnap: &[PlayerId],
        choices: &mut ChoiceContext<'_>,
    ) -> Result<TriggerPlacement, Interrupt> {
        if self.game_over.is_some() {
            return Ok(TriggerPlacement::default());
        }
        if self.play.cursor != self.events.log().len() {
            self.observe_batches(&self.clone())?;
            self.place_entry_lore(choices)?;
        }
        let mut states = std::mem::take(&mut self.play.state_triggers);
        let mut memory = self.memories.clone();
        let waiting = states.check_with_memory(
            &Views {
                before: self,
                after: self,
            },
            &mut memory,
            self.turn_number(),
        );
        self.memories = memory;
        self.play.state_triggers = states;
        self.enqueue(waiting, TriggerOrigin::State);
        if self.play.waiting.is_empty() && self.play.inherent.is_empty() {
            return Ok(TriggerPlacement::default());
        }
        let mut pending = std::mem::take(&mut self.play.waiting);
        for (trigger, ability) in &mut pending {
            // CR 107.3f. An X that is chosen on placement gives the total then. A mode with a cost
            // can't be chosen, so its X never is.
            if self.trigger_needs_x(trigger, &[])
                || trigger.modes.as_ref().is_some_and(|set| {
                    (0u32..)
                        .zip(&set.modes)
                        .any(|(i, m)| m.cost.is_none() && self.trigger_needs_x(trigger, &[i]))
                })
            {
                continue;
            }
            self.cap_trigger_divisions(trigger, ability);
        }
        let inherent = std::mem::take(&mut self.play.inherent);
        let from = choices.next_request_id().get();
        let placed = place_triggers(
            self,
            choices,
            apnap,
            pending
                .iter()
                .map(|(p, _)| p.clone())
                .chain(inherent.iter().cloned())
                .collect(),
        );
        let placement = match placed {
            Ok(placement) => placement,
            Err(e) => {
                if matches!(e, Interrupt::Pending(_)) {
                    // REQ-NFR-006. None of them is on the stack yet.
                    self.play.waiting = pending;
                    self.play.inherent = inherent;
                }
                return Err(e);
            }
        };
        // REQ-API-004. In a determinized fork the choices can still be those of the match.
        let tell = self.play.viewers.as_ref().is_none_or(|viewers| {
            let mut decided = choices.decided_since(from).iter().flatten();
            decided.all(|d| viewers.iter().all(|&v| v == d.decider))
        });
        // CR 603.8, 113.2c. The board is still the one on which the state triggers triggered.
        let state_key = |w: &World, t: &PendingTrigger| {
            let source = t.source.filter(|_| t.origin == TriggerOrigin::State)?;
            Some(w.limit_key(source, &t.ability_id))
        };
        for (n, s) in placement.stacked.iter().enumerate() {
            let t = &s.trigger;
            self.report_costed_modes(t);
            let a = t
                .snapshot
                .as_deref()
                .or_else(|| pending.iter().find(|(p, _)| p == t).map(|(_, a)| a));
            if a.is_none() && !matches!(t.origin, TriggerOrigin::Sourceless(_)) {
                return Err(failure("missing waiting trigger".into()));
            };
            let id = self.ids.issue().map_err(|e| failure(e.to_string()))?;
            let script = Script::new(
                t.targets.clone(),
                t.modes.clone(),
                a.map(|a| a.effect.clone()).unwrap_or_default(),
            )
            .select(&s.modes);
            if let Some(key) = state_key(self, t) {
                self.play.state_keys.insert(id, key);
            }
            if let Some(source) = t.source {
                self.play.flip_snapshot.insert(
                    id,
                    self.play.flips.get(&source).copied().unwrap_or_default(),
                );
            }
            // CR 603.3d, 601.2d. The controller announces the division
            // before anyone receives priority to respond to this trigger.
            let mut ctx = EvalContext::new(t.controller);
            ctx.source = t.source;
            if let Some(EventField::Value(fineprint_dsl::ability::FilterValue::Int(x))) =
                t.bindings.get("$entryX")
            {
                ctx.x = Some(*x);
            }
            bind_fields(&mut ctx, &t.bindings);
            self.install_links(&mut ctx);
            let mut division = Vec::new();
            let mut fault = None;
            for (index, total) in script.divisions(self, &ctx) {
                let Some(targets) = s.targets.get(index).filter(|ts| !ts.is_empty()) else {
                    continue;
                };
                if total < targets.len() as u64 {
                    fault = Some(DefinitionError::new("division needs one per recipient"));
                    break;
                }
                let chosen = crate::effects::choose_division(
                    self,
                    choices,
                    &ctx,
                    None,
                    t.controller,
                    total,
                    targets,
                );
                if matches!(chosen, Err(Interrupt::Pending(_))) {
                    // REQ-NFR-006. This one and the later ones aren't on the stack yet.
                    for s in &placement.stacked[n..] {
                        let t = s.trigger.clone();
                        let sourced = pending.iter().find(|(p, _)| *p == t);
                        match t.snapshot.as_deref().or(sourced.map(|(_, a)| a)) {
                            Some(a) => self.play.waiting.push((t.clone(), a.clone())),
                            None => self.play.inherent.push(t),
                        }
                    }
                }
                division.extend(chosen?);
            }
            if let Some(e) = fault {
                // Only this trigger is left out. A state trigger stays used, or it would trigger
                // again at once.
                self.report_definition(&e.of_ability(&t.ability_id).of_object(t.source));
                self.play.state_keys.remove(&id);
                self.play.flip_snapshot.remove(&id);
                continue;
            }
            if !division.is_empty() {
                self.play.proposals.insert(
                    id,
                    crate::casting::Proposal {
                        modes: s.modes.clone(),
                        targets: s.targets.clone(),
                        division: Some(division),
                        ..Default::default()
                    },
                );
            }
            self.play.stack.push(StackEntry {
                id,
                controller: t.controller,
                owner: t.controller,
                source: t.source,
                kind: EntryKind::Triggered(t.clone()),
                has_intervening_if: a.is_some_and(|a| a.intervening_if.is_some()),
                instructions: vec![],
                targets: vec![],
            });
            if tell && !s.modes.is_empty() {
                let decider = self.play.control.controller_of(t.controller);
                self.play
                    .trigger_modes
                    .insert(id, (decider, s.modes.clone()));
            }
            self.bind(id, script, &s.targets)?;
            if let (Some(source), Some(ability)) = (t.source, a) {
                self.begin_trigger_reveal(source, ability, id)?;
            }
            if let Some(source) = t.source {
                self.publish(Domain::TriggerPutOnStack {
                    controller: t.controller,
                    source,
                    stack_object: id,
                    ability_id: t.ability_id.clone(),
                });
            }
        }
        for removed in &placement.removed {
            let reported = self.report_costed_modes(&removed.trigger);
            if removed.reason == crate::triggers::RemovedReason::DefinitionError {
                if !reported {
                    self.report_definition(
                        &DefinitionError::new(
                            "its choices as it is put on the stack are malformed",
                        )
                        .of_ability(&removed.trigger.ability_id)
                        .of_object(removed.trigger.source),
                    );
                }
                continue;
            }
            if let Some(id) = removed.trigger.source {
                self.publish(Domain::TriggerRemoved {
                    controller: removed.trigger.controller,
                    source: id,
                    ability_id: removed.trigger.ability_id.clone(),
                    reason: crate::view::TriggerRemovedReason::NoLegalTargets,
                });
                if let Some(key) = state_key(self, &removed.trigger) {
                    self.play.state_triggers.instance_left_stack(id, &key);
                }
            }
        }
        Ok(placement)
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    use crate::api::host::host_tests::world;
    use crate::api::test_support::{P1, P2};
    use crate::layers::{
        Affected, ContinuousEffect, EffectOrigin, LayerModification, keyword_counter_ability,
    };
    use fineprint_dsl::ability::Layer;
    use fineprint_dsl::expr::Zone;
    use serde_json::json;

    fn soulbond() -> TriggeredAbilityAST {
        let AbilityAST::Keyword(k) = keyword_counter_ability("SOULBOND") else {
            unreachable!()
        };
        crate::keywords::ALL_KEYWORDS
            .expand(&k)
            .unwrap()
            .triggered()[0]
            .clone()
    }

    fn set_ability(w: &mut World, id: ObjectId, ability: AbilityAST) {
        let card = w.zones.object(id).unwrap().card;
        Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].abilities = vec![ability];
    }

    #[test]
    fn req_layer_005_graveyard_registration_scope() {
        let (mut before, land) = world(2, 0);
        let mut trigger = soulbond();
        trigger.base.functions_in = Some(vec![Zone::Graveyard]);
        for player in [P1, P2] {
            for id in before.library(player) {
                let grave = before
                    .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                    .unwrap();
                set_ability(&mut before, grave, AbilityAST::Triggered(trigger.clone()));
            }
        }
        let after = before.clone();
        set_ability(
            &mut before,
            land,
            serde_json::from_value(json!({
                "abilityId":"rule", "kind":"STATIC", "effects":[{
                    "type":"RULE","players":{"ref":"CONTROLLER"},"kind":"ZONE_RULE",
                    "zone":"GRAVEYARD","action":"LOSE_ABILITIES"
                }]
            }))
            .unwrap(),
        );
        let mut scan = TriggerScan::default();
        assert!(scan.combat_triggers(&before, land, None).is_empty());
        assert!(scan.rules.is_none());
        let mut expected = Vec::new();
        for player in [P1, P2] {
            for source in before.zones.contents(ZoneId::Graveyard(player)) {
                let active = scan.combat_triggers(&before, source, None);
                assert_eq!(active.len(), usize::from(player == P2));
                expected.push(TriggerRegistration {
                    source,
                    controller: player,
                    ability: trigger.clone(),
                });
            }
        }
        assert!(matches!(scan.rules, Some(Ok(_))));
        assert_eq!(scan.suppressed, BTreeMap::from([(P1, true), (P2, false)]));
        let views = Views {
            before: &before,
            after: &after,
        };
        assert_eq!(views.registrations(StateView::PreEvent), expected[2..]);
        assert_eq!(views.registrations(StateView::PostEvent), expected);
        assert_eq!(views.registrations(StateView::PreEvent), expected[2..]);
    }

    #[test]
    fn req_layer_005_graveyard_scan_builds_once_even_on_error() {
        let (world, _) = world(0, 0);
        for fail in [false, true] {
            let mut loads = 0;
            let mut scan = TriggerScan::default();
            for p in [P1, P2, P2, P1] {
                assert!(!scan.graveyard_suppressed(p, || {
                    loads += 1;
                    if fail {
                        Err(failure("test".into()))
                    } else {
                        world.live_rules()
                    }
                }));
            }
            assert_eq!(loads, 1);
            assert_eq!(scan.suppressed.len(), 2);
            assert_eq!(scan.rules.unwrap().is_err(), fail);
        }
    }

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "compares with the macros themselves"
    )]
    fn req_dsl_014_shared_builtins_preserve_independent_expansions() {
        use crate::api::host::combat::ALL_KEYWORDS;
        use crate::keywords::KeywordRegistry;
        let fresh = KeywordRegistry::with_all();
        assert_eq!(ALL_KEYWORDS.ids(), fresh.ids());
        let empty = KeywordRegistry::new();
        for keyword in ["SOULBOND", "LIFELINK", "FLYING"] {
            let AbilityAST::Keyword(k) = keyword_counter_ability(keyword) else {
                unreachable!()
            };
            let expansion = fresh.expand(&k).unwrap();
            assert_eq!(ALL_KEYWORDS.expand(&k).unwrap(), expansion);
            assert!(empty.expand(&k).is_err());
            assert_eq!(ALL_KEYWORDS.expand(&k).unwrap(), expansion);
        }
    }

    #[test]
    // CR 613.1f, 603.2.
    fn req_layer_005_registration_grants_and_controller() {
        let (mut w, id) = world(1, 0);
        let attach = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.permanents
            .attach(attach, crate::permanent::AttachTarget::Permanent(id))
            .unwrap();
        let grant = |w: &mut World, layer, modification| {
            let timestamp = w.game.stamp_resolved_effect().unwrap();
            w.game
                .register_effect(
                    ContinuousEffect {
                        controller: P2,
                        source: None,
                        timestamp,
                        layer,
                        is_cda: false,
                        origin: EffectOrigin::Resolved,
                        affected: Affected::Objects([id].into()),
                        modification,
                    },
                    None,
                )
                .unwrap()
        };
        let registrations = |w: &World| {
            Views {
                before: w,
                after: w,
            }
            .registrations(StateView::PostEvent)
        };
        grant(
            &mut w,
            Layer::L6,
            LayerModification::AddAbility(keyword_counter_ability("SOULBOND")),
        );
        let first = registrations(&w);
        assert_eq!(first.len(), 2);
        assert!(first.iter().all(|r| r.controller == P1 && r.source == id));
        grant(&mut w, Layer::L2, LayerModification::SetController(P2));
        let mut expected = first;
        for r in &mut expected {
            r.controller = P2;
        }
        let granted = AbilityAST::Triggered(soulbond());
        grant(
            &mut w,
            Layer::L6,
            LayerModification::AddAbility(granted.clone()),
        );
        let actual = registrations(&w);
        assert_eq!(actual[..2], expected);
        assert_eq!(actual.len(), 3);
        assert_eq!(actual[2].controller, P2);
        assert_ne!(
            actual[2].ability.base.ability_id,
            actual[0].ability.base.ability_id
        );
        assert_eq!(actual[2].ability.effect, actual[0].ability.effect);
        w.permanents.set_phased_out(id, true).unwrap();
        assert!(registrations(&w).is_empty());
        w.permanents.set_phased_out(id, false).unwrap();
        grant(&mut w, Layer::L6, LayerModification::RemoveAllAbilities);
        assert!(registrations(&w).is_empty());

        let (mut w, id) = world(1, 0);
        let part = w.library(P2)[0];
        set_ability(&mut w, part, granted);
        let cards = vec![
            w.zones.object(id).unwrap().card,
            w.zones.object(part).unwrap().card,
        ];
        w.permanents.get_mut(id).unwrap().components = cards;
        assert_eq!(registrations(&w).len(), 1);
        w.permanents.set_face_down(id, true).unwrap();
        assert!(registrations(&w).is_empty());
    }

    #[test]
    fn req_event_002_impending_phased_out_skips_end() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        set_ability(&mut w,id,serde_json::from_value(json!({"kind":"KEYWORD","abilityId":"delayed","keyword":"IMPENDING","params":{"n":2,"cost":[{"cost":"PAY_MANA","mana":"{1}"}]}})).unwrap());
        let mut history = crate::memory::SpellHistory::default();
        crate::keywords::record_spell_history(&mut history, Some("IMPENDING"), &[]);
        let counters = w.cost_entry_counters(id, P1, &history).unwrap();
        w.cost_entry(
            &mut ChoiceContext::auto_default(),
            id,
            P1,
            &history,
            counters,
        )
        .unwrap();
        w.permanents.set_phased_out(id, true).unwrap();
        w.phase_triggers(StepId::End);
        assert!(w.play.waiting.is_empty());
        assert!(w.play.cost_layers.contains_key(&id));
        w.permanents.set_phased_out(id, false).unwrap();
        w.phase_triggers(StepId::End);
        assert_eq!(w.play.waiting.len(), 1);
    }

    #[test]
    fn req_event_002_merged_components_retain_distinct_bodies() {
        let (mut w, id) = world(1, 0);
        let other = w.library(P2)[0];
        for (object, kind, n) in [(id, "DIES", 1), (other, "ENTERS", 2)] {
            set_ability(
                &mut w,
                object,
                serde_json::from_value(json!({
                    "kind":"TRIGGERED","abilityId":"shared",
                    "trigger":{"mode":"EVENT","event":{"kind":kind,"subject":{"ref":"SELF"}}},
                    "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":n}}]
                }))
                .unwrap(),
            );
        }
        let active = w.face(other).unwrap().abilities[0].clone();
        let AbilityAST::Triggered(expected) = active else {
            unreachable!()
        };
        w.permanents.get_mut(id).unwrap().components = vec![
            w.zones.object(id).unwrap().card,
            w.zones.object(other).unwrap().card,
        ];
        w.detect_events(&[
            TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Enters])
                .with_object(None, Some(id)),
        ])
        .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.play.waiting[0].0.snapshot.as_ref().unwrap().effect,
            expected.effect
        );
    }

    #[test]
    fn req_event_002_division_bounds_precede_placement() {
        use crate::choice::{ChoicePayload, ChoiceSession};
        for min in [1, 2] {
            let (mut w, id) = world(1, 0);
            w.move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
            set_ability(&mut w,id,serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"divide",
                "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
                "targets":[{"slot":0,"min":min,"max":2,"selector":{"zones":["BATTLEFIELD"]}}],
                "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},"recipients":{"ref":"TARGET","slot":0},"amount":{"LITERAL":1},"divided":true}]
            })).unwrap());
            w.detect_events(&[
                TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Enters])
                    .with_object(None, Some(id)),
            ])
            .unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            let session = ChoiceSession::start(w, |w, c| {
                w.stack_waiting(&[P1, P2], c)?;
                Ok::<_, Interrupt>(w.play.stack.len())
            })
            .unwrap();
            if min == 1 {
                let ChoicePayload::ChooseTargets { slots, .. } =
                    &session.pending().unwrap().payload
                else {
                    panic!("target prompt")
                };
                assert_eq!((slots[0].min, slots[0].max), (1, 1));
                assert_eq!(slots[0].legal.len(), 2);
            } else {
                assert!(matches!(
                    session.status(),
                    crate::choice::Status::Done { output: 0, .. }
                ));
            }
        }
    }

    /// A triggered ability `held` of the permanent itself with these modes: one is chosen.
    fn modal(trigger: serde_json::Value, modes: serde_json::Value) -> AbilityAST {
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"held","trigger":trigger,"effect":[],
            "modes":{"min":1,"max":1,"modes":modes}
        }))
        .expect("ability")
    }

    fn enters() -> serde_json::Value {
        json!({"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}})
    }

    fn always() -> serde_json::Value {
        json!({"mode":"STATE","state":{"pred":"COMPARE","cmp":"EQ",
            "lhs":{"LITERAL":0},"rhs":{"LITERAL":0}}})
    }

    fn gains(id: &str, costed: bool) -> serde_json::Value {
        let mut mode = json!({"id":id,"effect":[
            {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":5}}]});
        if costed {
            mode["cost"] = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]);
        }
        mode
    }

    /// A world whose permanent has `ability` and entered `times` times.
    fn entered(ability: AbilityAST, times: usize) -> World {
        let (mut w, id) = world(1, 0);
        set_ability(&mut w, id, ability);
        let event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Enters])
            .with_object(None, Some(id));
        for _ in 0..times {
            w.detect_events(std::slice::from_ref(&event)).unwrap();
        }
        w
    }

    /// The abilities put on the stack, the abilities reported as removed and the faults of `w` after
    /// each question of its placement got the default answer.
    fn placed(w: World) -> (usize, usize, Vec<String>) {
        use crate::choice::{ChoiceSession, Status};
        let mut session = ChoiceSession::start(w, |w, c| {
            w.stack_waiting(&[P1, P2], c)?;
            Ok::<_, Interrupt>(())
        })
        .unwrap();
        while let Some(r) = session.pending().cloned() {
            session.submit(r.request_id, r.default_on_timeout).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("placed")
        };
        let removed = |(_, e): &&(_, Domain)| matches!(e, Domain::TriggerRemoved { .. });
        let faults = crate::api::host::host_tests::faults(state);
        assert!(
            faults
                .iter()
                .all(|(kind, _)| kind == crate::loops::DEFINITION_ERROR)
        );
        (
            state.play.stack.len(),
            state.play.domain.iter().filter(removed).count(),
            faults.into_iter().map(|(_, details)| details).collect(),
        )
    }

    /// REQ-NET-004, REQ-EVENT-002, CR 603.3c, 603.3d: each time an ability with a costed mode is put
    /// on the stack, one fault names the ability and its costed modes, whether another mode is
    /// chosen, none is left or a target of the ability is missing. Without a cost there is none.
    #[test]
    fn req_net_004_costed_modes_are_reported_once_per_placement() {
        let modes = json!([gains("one", true), gains("two", false), gains("six", true)]);
        // Two abilities are ordered first, so the placement runs again after two answers.
        for times in [1, 2] {
            let (stacked, removed, faults) = placed(entered(modal(enters(), modes.clone()), times));
            assert_eq!(
                (stacked, removed, faults.len()),
                (times, 0, times),
                "{faults:?}"
            );
            for why in &faults {
                assert!(why.contains(": one, six; ability=held object="), "{why}");
            }
        }
        let none = modal(enters(), json!([gains("one", true)]));
        let (stacked, removed, faults) = placed(entered(none, 1));
        assert_eq!((stacked, removed, faults.len()), (0, 0, 1), "{faults:?}");
        assert!(faults[0].contains(": one; ability=held"), "{faults:?}");

        let AbilityAST::Triggered(mut a) = modal(enters(), modes) else {
            unreachable!()
        };
        a.targets = serde_json::from_value(
            json!([{"slot":0,"min":9,"max":9,"selector":{"zones":["BATTLEFIELD"]}}]),
        )
        .unwrap();
        let (stacked, removed, faults) = placed(entered(AbilityAST::Triggered(a), 1));
        assert_eq!((stacked, removed, faults.len()), (0, 1, 1), "{faults:?}");

        let free = modal(enters(), json!([gains("one", false), gains("two", false)]));
        assert_eq!(placed(entered(free, 1)), (1, 0, vec![]));
    }

    /// REQ-EVENT-002, CR 603.3c, 603.3d: a trigger that the sandbox injected or another effect grants
    /// is placed like a printed one, so its costed mode isn't chosen either.
    #[test]
    fn req_event_002_injected_and_granted_costed_modes_are_not_chosen() {
        let ability = modal(enters(), json!([gains("one", true)]));
        for injected in [true, false] {
            let (mut w, id) = world(1, 0);
            if injected {
                let AbilityAST::Triggered(ability) = ability.clone() else {
                    unreachable!()
                };
                w.play.injected.push(TriggerRegistration {
                    source: id,
                    controller: P1,
                    ability,
                });
            } else {
                let timestamp = w.game.stamp_resolved_effect().unwrap();
                let effect = ContinuousEffect {
                    controller: P1,
                    source: None,
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    origin: EffectOrigin::Resolved,
                    affected: Affected::Objects([id].into()),
                    modification: LayerModification::AddAbility(ability.clone()),
                };
                w.game.register_effect(effect, None).unwrap();
            }
            let event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Enters])
                .with_object(None, Some(id));
            w.detect_events(&[event]).unwrap();
            assert_eq!(w.play.waiting.len(), 1, "{injected}");
            let (stacked, removed, faults) = placed(w);
            assert_eq!((stacked, removed, faults.len()), (0, 0, 1), "{faults:?}");
        }
    }

    /// REQ-NET-004, REQ-EVENT-002: another malformed choice still has its own report.
    #[test]
    fn req_net_004_other_malformed_choices_keep_their_report() {
        let AbilityAST::Triggered(mut a) = modal(enters(), json!([gains("one", false)])) else {
            unreachable!()
        };
        a.modes.as_mut().unwrap().max = 0;
        // The DSL reads no such set of modes, so the trigger waits without a definition.
        let (mut w, id) = world(1, 0);
        let waiting = WaitingTrigger {
            source: id,
            controller: P1,
            ability_id: "held".into(),
            look_back: None,
            event_indices: vec![],
            bindings: BTreeMap::new(),
        };
        let t = PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Event);
        w.play.waiting.push((t, a));
        let (stacked, removed, faults) = placed(w);
        assert_eq!((stacked, removed, faults.len()), (0, 0, 1), "{faults:?}");
        assert!(faults[0].contains("malformed"), "{faults:?}");
    }

    /// REQ-EVENT-002, CR 603.8: a state trigger with only costed modes isn't put on the stack again
    /// at once, so the match goes on and reports it once.
    #[test]
    fn req_event_002_state_trigger_with_only_costed_modes_stays_used() {
        let (mut w, id) = world(1, 0);
        set_ability(&mut w, id, modal(always(), json!([gains("one", true)])));
        let mut c = ChoiceContext::auto_default();
        let first = w.stack_waiting(&[P1, P2], &mut c).unwrap();
        assert_eq!(first.removed.len(), 1);
        for _ in 0..3 {
            let next = w.stack_waiting(&[P1, P2], &mut c).unwrap();
            assert_eq!(next, TriggerPlacement::default());
        }
        assert_eq!(crate::api::host::host_tests::faults(&w).len(), 1);
    }

    /// REQ-CAST-001, CR 601.2d, 603.3d: the X of a mode that can't be chosen doesn't keep the
    /// targets of a division in another mode from being limited to its total.
    #[test]
    fn req_cast_001_costed_mode_with_x_keeps_the_division_cap() {
        use crate::choice::{ChoicePayload, ChoiceSession};
        let divides = |id: &str, amount: serde_json::Value| {
            json!({"id":id,
                "targets":[{"slot":0,"min":1,"max":2,"selector":{"zones":["BATTLEFIELD"]}}],
                "effect":[{"op":"DEAL_DAMAGE","source":{"ref":"SELF"},
                    "recipients":{"ref":"TARGET","slot":0},"amount":amount,"divided":true}]})
        };
        let mut costed = divides("one", json!("X"));
        costed["cost"] = json!([{"cost":"PAY_LIFE","amount":{"LITERAL":3}}]);
        let modes = json!([costed, divides("two", json!({"LITERAL":1}))]);
        let mut w = entered(modal(enters(), modes), 1);
        let other = w.library(P2)[0];
        w.move_card(
            other,
            ZoneKind::Battlefield,
            Some(P2),
            ZoneChangeCause::Other,
        )
        .unwrap();
        assert!(w.trigger_needs_x(&w.play.waiting[0].0, &[0]));
        let mut session = ChoiceSession::start(w, |w, c| {
            w.stack_waiting(&[P1, P2], c)?;
            Ok::<_, Interrupt>(())
        })
        .unwrap();
        let r = session.pending().cloned().expect("modes");
        session.submit(r.request_id, r.default_on_timeout).unwrap();
        let ChoicePayload::ChooseTargets { slots, .. } =
            &session.pending().expect("targets").payload
        else {
            panic!("target prompt")
        };
        assert_eq!((slots[0].legal.len(), slots[0].max), (2, 1));
    }
}
