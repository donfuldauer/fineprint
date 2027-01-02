// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Trigger detection over the two views of each event, followed by APNAP placement.
use super::environment::context;
use super::resolve::Script;
use super::*;
use crate::choice::{ChoiceTarget, DefinitionError};
use crate::events::{HistoryQuery, HistoryScope, HistoryStat};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::*;
use fineprint_dsl::ability::{AbilityAST, StepId, Trigger, TriggeredAbilityAST};
use fineprint_dsl::expr::{PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST};

/// The binding of the player `THAT_PLAYER` names in a beginning-of-step ability.
const STEP_PLAYER: &str = "$stepPlayer";

/// CR 603.3, 805.4d. A reference to the creature from the step
/// description follows that object even if the Aura later moves.
fn step_subjects(ability: &TriggeredAbilityAST) -> (bool, bool) {
    fn refers(v: &serde_json::Value, key: &str, tag: &str) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                m.get(key).is_some_and(|r| r == tag)
                    || m.values().any(|value| refers(value, key, tag))
            }
            serde_json::Value::Array(a) => a.iter().any(|value| refers(value, key, tag)),
            _ => false,
        }
    }
    serde_json::to_value(ability).map_or((false, false), |v| {
        (
            refers(&v, "ref", "THAT_PLAYER"),
            refers(&v, "var", "$stepEnchanted"),
        )
    })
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
            EventField::Players(players) => {
                ctx.bindings.insert(
                    k.clone(),
                    players.iter().copied().map(Referent::Player).collect(),
                );
                continue;
            }
            EventField::Player(p) => {
                if k == STEP_PLAYER || k == BATCH_PLAYER {
                    ctx.that_player = Some(*p);
                }
                Referent::Player(*p)
            }
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(n)) if k == EVENT_AMOUNT => {
                ctx.chosen
                    .insert(k.clone(), interp::ChosenValue::Number(*n));
                continue;
            }
            // CR 603.12. A number of the resolution that created a reflexive trigger.
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))
                if k.starts_with(RESOLUTION_NUMBER) =>
            {
                ctx.chosen
                    .insert(k.clone(), interp::ChosenValue::Number(*n));
                continue;
            }
            // CR 702.121a. Melee's own X, read after any X of its source.
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))
                if k == "$entryX" || k == "$meleeOpponents" =>
            {
                ctx.x = Some(*n);
                continue;
            }
            // CR 122.1. The kind of the counters of the event, for `"kind":{"chosen":"$k"}`.
            EventField::Value(fineprint_dsl::ability::FilterValue::Name(word)) => {
                ctx.chosen
                    .insert(k.clone(), interp::ChosenValue::Word(word.clone()));
                continue;
            }
            // CR 122.6. How many counters of a kind the event put.
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))
                if k.contains(crate::triggers::EVENT_KIND) =>
            {
                ctx.chosen
                    .insert(k.clone(), interp::ChosenValue::Number(*n));
                continue;
            }
            // CR 122.6. A kind of counter that the event put.
            EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true))
                if k.contains(crate::triggers::EVENT_KIND) =>
            {
                ctx.chosen.insert(k.clone(), interp::ChosenValue::Number(1));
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
enum TriggerKeyword {
    Exploit,
    Champion,
    CumulativeUpkeep,
    Storm,
    Gravestorm,
    Cascade,
}

#[derive(Default)]
pub(super) struct TriggerScan {
    trigger_keywords: BTreeMap<String, TriggerKeyword>,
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
        self.trigger_keywords.clear();
        let mut generated = Vec::new();
        let mut out = Vec::new();
        // CR 603.6b. Layer evaluation already includes printed, copied and
        // granted abilities, with removals and multiplicity applied.
        let live = evaluated.filter(|_| {
            (world.permanents.get(id).is_some() || world.has_graveyard_grant(id))
                && !world.game.effects().is_empty()
        });
        let printed = if live.is_none() {
            world.active_faces_with(id, |player| {
                world.may_lose_graveyard_abilities()
                    && self.graveyard_suppressed(player, || world.live_rules())
            })
        } else {
            Vec::new()
        };
        let mut granted = Vec::new();
        let none = crate::layers::RuleSet::default();
        if let Some(spell) = world
            .zones
            .object(id)
            .filter(|object| object.zone == ZoneId::Stack)
            && let Ok(rules) = match world.may_grant_cast_triggers() {
                true => self
                    .rules
                    .get_or_insert_with(|| world.live_rules())
                    .as_ref(),
                // Only the spell's own abilities are left.
                false => Ok(&none),
            }
        {
            granted = world.granted_cast_triggers(rules, id, spell.controller);
        }
        // CR 702.62b. A suspend ability that an effect gives a card in exile works there.
        if world
            .zones
            .object(id)
            .is_some_and(|object| object.zone == ZoneId::Exile)
        {
            granted = world.granted_keywords(id, &["SUSPEND"]);
        }
        // CR 702.94a. So does miracle on a card in a hand.
        if world
            .zones
            .object(id)
            .is_some_and(|object| matches!(object.zone, ZoneId::Hand(_)))
        {
            granted = world.granted_miracles(id);
        }
        // CR 310.12b. Without continuous effects the printed type line is the evaluated one.
        let siege = world.permanents.get(id).is_some()
            && printed.first().is_some_and(|face| {
                super::play::has_type(face, "Battle") && face.subtypes.iter().any(|s| s == "Siege")
            });
        for ability in printed
            .into_iter()
            .flat_map(|face| &face.abilities)
            .chain(
                live.into_iter()
                    .flat_map(|view| &view.characteristics.abilities),
            )
            .chain(&granted)
        {
            match ability {
                AbilityAST::Triggered(t) => out.push(t.clone()),
                AbilityAST::Keyword(k) if k.keyword == "PARTNER_WITH" => {
                    if let Some(search) = crate::keywords::named_partner(k) {
                        out.push(search);
                    }
                }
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
                            "EXPLOIT" => TriggerKeyword::Exploit,
                            "CHAMPION" => TriggerKeyword::Champion,
                            "CUMULATIVE_UPKEEP" => TriggerKeyword::CumulativeUpkeep,
                            "STORM" => TriggerKeyword::Storm,
                            "GRAVESTORM" => TriggerKeyword::Gravestorm,
                            "CASCADE" => TriggerKeyword::Cascade,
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
            self.trigger_keywords
                .insert(out[i].base.ability_id.clone(), op);
        }
        out
    }
}

fn echo(pred: &PredicateAST) -> bool {
    matches!(pred, PredicateAST::Compare {lhs,..} if matches!(lhs.as_ref(),fineprint_dsl::expr::ValueExpressionAST::Memory(key) if key=="history.cameUnderControlSinceLastUpkeep"))
}
// CR 603.2h. The acting player, source incarnation and ability
// together identify the completed choice. Turn start clears this ledger.
pub(super) fn accepted_key(key: &str, player: PlayerId) -> String {
    format!("{key}.{}", player.get())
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
/// The filter of TRIGGERED: what the source itself did to make the ability trigger.
pub(super) const CAUSED_BY: &str = "causedBy";
/// The same among the bindings of a waiting trigger.
const OWN_CAUSE: &str = "$causedBySource";
/// The filter of TRIGGERED: a permanent that entered made the ability trigger.
pub(super) const CAUSED_BY_ENTRY: &str = "causedByEntry";
/// The same among the bindings of a waiting trigger.
const ENTRY_CAUSE: &str = "$causedByEntry";

/// CR 603.2. Whether the ability of `t` triggered because a permanent entered.
fn entry_cause(t: &crate::triggers::WaitingTrigger, events: &[TriggerEvent]) -> bool {
    let mut made = t.event_indices.iter().filter_map(|&at| events.get(at));
    made.any(|event| (event.kinds).contains(&fineprint_dsl::ability::EventKind::Enters))
}

/// CR 603.2. Whether the ability of `t` triggered because its source attacked or entered.
fn own_cause(t: &crate::triggers::WaitingTrigger, events: &[TriggerEvent]) -> Option<EventField> {
    use fineprint_dsl::ability::{EventKind, FilterValue};
    let mut own = t
        .event_indices
        .iter()
        .filter_map(|&at| events.get(at))
        .filter(|event| event.subject_post == Some(t.source));
    let kind = own.find_map(|event| {
        [EventKind::Attacks, EventKind::Enters]
            .into_iter()
            .find(|kind| event.kinds.contains(kind))
    })?;
    Some(EventField::Value(FilterValue::Name(kind.as_str().into())))
}

// CR 603.2d, 603.10. Consult the same event view as the ability.
// The effects are built lazily once per view of each simultaneous batch.
pub(super) fn trigger_modifiers(
    world: &World,
    rules: &crate::layers::RuleSet,
    registration: &TriggerRegistration,
    event: &TriggerEvent,
    cause: Option<ObjectId>,
) -> Option<std::collections::BTreeSet<fineprint_base::ids::EffectId>> {
    let mut additional = std::collections::BTreeSet::new();
    for rule in rules.entries(fineprint_dsl::ability::RuleKind::TriggerRule) {
        let params = &rule.modification.params;
        // Rules about ward and about rooms have readers of their own.
        if params.contains_key("keyword") || params.contains_key("rooms") {
            continue;
        }
        // CR 114.4, 603.2d. The abilities of the emblems that `players` have, and nothing else.
        let emblems = params.contains_key("emblems");
        if emblems
            && !(world.zones.object(registration.source)).is_some_and(|o| {
                // CR 114.3. An emblem is the only thing there without a name and types.
                let nameless = (world.defs.get(&o.card)).is_some_and(|def| {
                    (def.faces.iter()).all(|f| f.name.is_empty() && f.card_types.is_empty())
                });
                o.zone == ZoneId::Command && nameless && rule.players.contains(&o.owner)
            })
        {
            continue;
        }
        if params.get("kinds").is_some_and(|raw| {
            !raw.as_array().is_some_and(|kinds| {
                event
                    .kinds
                    .iter()
                    .any(|kind| kinds.iter().any(|k| k == kind.as_str()))
            })
        }) || params.contains_key("causes")
            && !cause.is_some_and(|id| world.combat_selects(rule, "causes", id))
            || params.contains_key("objects")
                && !world.combat_selects(rule, "objects", registration.source)
            // CR 120.1. Which damage: combat damage or not, and to a player.
            || params.get("combat").is_some_and(|wanted| {
                let combat = event.fields.get("combat");
                !matches!(combat, Some(EventField::Value(fineprint_dsl::ability::FilterValue::Bool(b)))
                    if wanted == b)
            })
            // CR 603.2d. Whose event it is.
            || params.get("eventPlayers").is_some_and(|raw| {
                let ctx = context(rule.controller, rule.source.unwrap_or(registration.source));
                let named = serde_json::from_value(raw.clone())
                    .ok()
                    .and_then(|s| interp::resolve_players(world, &ctx, &s).ok());
                !named.is_some_and(|named| {
                    event.subject_player.is_some_and(|p| named.items.contains(&p))
                })
            })
            || params.contains_key("toPlayer")
                && !matches!(event.fields.get("recipient"), Some(EventField::Player(_)))
            // CR 120.1. Damage to one of these permanents.
            || params.contains_key("recipients")
                && !matches!(event.fields.get("recipient"), Some(EventField::Object(id))
                    if world.combat_selects(rule, "recipients", *id))
        {
            continue;
        }
        match rule.action() {
            Some("SUPPRESS") => return None,
            Some("ADDITIONAL")
                if (emblems
                    || world.permanents.get(registration.source).is_some()
                    // CR 603.2d. A spell on the stack that the rule names has triggered abilities too.
                    || params.contains_key("objects")
                        && (world.zones.object(registration.source))
                            .is_some_and(|o| o.zone == ZoneId::Stack))
                    && world
                        .play
                        .hooks
                        .flow
                        .delayed
                        .captured(registration.source, &registration.ability.base.ability_id)
                        .is_none() =>
            {
                additional.insert(rule.id);
            }
            _ => (),
        }
    }
    Some(additional)
}

/// CR 607.1, 607.2d. Resolve a linked choice once for the event view.
/// A different incarnation's choice cannot supply the missing value.
fn trigger_choice(w: &World, registration: &mut TriggerRegistration) -> bool {
    use crate::memory::ChoiceValue;
    use fineprint_dsl::ability::{EventSubject, FilterValue};
    use fineprint_dsl::expr::WordRef;
    let Trigger::Event(matcher) = &mut registration.ability.trigger else {
        return true;
    };
    // CR 603.2, 603.10. Use the same detection view and source
    // incarnation as the event. A later change cannot cancel this check.
    if let Some(gate) = matcher
        .filters
        .as_mut()
        .and_then(|f| f.remove("sourceCheck"))
    {
        let FilterValue::Predicate(predicate) = gate else {
            return false;
        };
        let ctx = context(registration.controller, registration.source);
        if !InterpEnv::object(w, registration.source)
            .is_some_and(|o| interp::eval_predicate_object(w, &ctx, &predicate, &o) == Ok(true))
        {
            return false;
        }
    }
    if let Some(active) = matcher
        .filters
        .as_mut()
        .and_then(|f| f.remove("duringControllerTurn"))
    {
        let Some(player) = w.active_player() else {
            return false;
        };
        if active != FilterValue::Bool(player == registration.controller) {
            return false;
        }
    }
    if let Some(phase) = matcher
        .filters
        .as_mut()
        .and_then(|f| f.remove("duringPhase"))
    {
        let expected = match w.events.phase() {
            Some(Phase::Combat) => "COMBAT",
            Some(Phase::PrecombatMain | Phase::PostcombatMain) => "MAIN",
            _ => return false,
        };
        if phase != FilterValue::Name(expected.into()) {
            return false;
        }
    }
    if let Some(step) = matcher
        .filters
        .as_mut()
        .and_then(|f| f.remove("duringStep"))
    {
        let FilterValue::Name(name) = step else {
            return false;
        };
        if super::past_events::step_named(&name).is_none_or(|step| {
            let now = match w.events.step() {
                Some(crate::events::Step::FirstStrikeDamage) => {
                    Some(crate::events::Step::CombatDamage)
                }
                now => now,
            };
            now != Some(step)
        }) {
            return false;
        }
    }
    if let Some(value) = matcher
        .filters
        .as_mut()
        .and_then(|f| f.remove("duringUntapStep"))
        && value != FilterValue::Bool(w.events.step() == Some(crate::events::Step::Untap))
    {
        return false;
    }
    if let Some(gained) = matcher.filters.as_mut().and_then(|f| f.remove("gained"))
        && gained != FilterValue::Bool(true)
    {
        return false;
    }
    let Some(value) = matcher.filters.as_mut().and_then(|f| f.remove("ofChoice")) else {
        return true;
    };
    let FilterValue::Name(key) = value else {
        return false;
    };
    let Some(EventSubject::Object(ObjectSelectorAST::Filter(selector))) = &mut matcher.subject
    else {
        return false;
    };
    let chosen = w
        .memories
        .get(registration.source)
        .and_then(|m| m.choice(&key));
    let predicate = match (key.as_str(), chosen) {
        ("chosenColor", Some(ChoiceValue::Color(name))) => PredicateAST::HasColor {
            value: WordRef::Name(name.clone()),
        },
        ("chosenType", Some(choice)) => {
            let Some(of_type) = choice.of_chosen_type() else {
                return false;
            };
            of_type
        }
        _ => return false,
    };
    selector.predicate = Some(Box::new(if let Some(old) = selector.predicate.take() {
        PredicateAST::And(vec![*old, predicate])
    } else {
        predicate
    }));
    true
}

/// Whether `a` triggers when its controller loses control of its source.
fn loses_control(a: &TriggeredAbilityAST) -> bool {
    use fineprint_dsl::ability::{EventKind, EventSubject};
    matches!(&a.trigger, Trigger::Event(m) if m.kind == EventKind::ControlChanged
        && matches!(&m.subject, Some(EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))))
        && m.filters.as_ref().is_none_or(|f| !f.contains_key("gained")))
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
    fn all_registrations(&self, v: StateView) -> Vec<TriggerRegistration> {
        self.at(v).remembering(|| self.read_registrations(v))
    }

    fn read_registrations(&self, v: StateView) -> Vec<TriggerRegistration> {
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
                    // CR 603.10d. Who loses control of the source controls that ability.
                    let former = w
                        .play
                        .hooks
                        .former_controllers
                        .get(&source)
                        .filter(|_| v == StateView::PreEvent && loses_control(&a));
                    regs.push(TriggerRegistration {
                        source,
                        controller: former.copied().unwrap_or(controller),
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
                // CR 406.3. A card exiled face down has only the abilities that effects gave it.
                if o.face_down && zone != ZoneId::Exile {
                    continue;
                }
                let granted = w.graveyard_view(source);
                if o.face_down && granted.is_none() {
                    continue;
                }
                let mut triggers = scan.combat_triggers(w, source, granted.as_ref());
                if o.face_down {
                    let printed = TriggerScan::default().combat_triggers(w, source, None);
                    triggers.retain(|a| !printed.contains(a));
                }
                for ability in triggers {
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
                                    && (scan
                                        .trigger_keywords
                                        .contains_key(&ability.base.ability_id)
                                        || on_own_cast(&ability))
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
        regs.retain_mut(|r| trigger_choice(w, r));
        regs
    }
}

/// CR 601.2i. "When you cast this spell": without other zones, such an ability functions on the
/// stack, like the triggered abilities of casualty and demonstrate.
fn on_own_cast(a: &TriggeredAbilityAST) -> bool {
    use fineprint_dsl::ability::{EventKind, EventSubject};
    matches!(&a.trigger, Trigger::Event(m) if m.kind == EventKind::Cast
    && matches!(
        m.subject,
        Some(EventSubject::Object(ObjectSelectorAST::Ref(
            fineprint_dsl::expr::ReferenceAST::SelfRef
        )))
    ))
}

/// The key under which the triggerings of `r` are counted: its own, or the one of its group.
fn limit_key_of(w: &World, r: &TriggerRegistration) -> String {
    match r.ability.limit.and_then(|limit| limit.group) {
        Some(group) => format!("limit.group.{group}"),
        None => w.limit_key(r.source, &r.ability.base.ability_id),
    }
}

impl TriggerEnv for Views<'_> {
    fn limit_key(&self, v: StateView, r: &TriggerRegistration) -> String {
        limit_key_of(self.at(v), r)
    }
    fn registrations(&self, v: StateView) -> Vec<TriggerRegistration> {
        // CR 605.4a. The payment path resolves triggered mana immediately.
        // It must never also go into the ordinary pending-trigger queue.
        let mut registrations = self.all_registrations(v);
        registrations.retain(|r| r.ability.base.is_mana_ability != Some(true));
        registrations
    }
    fn objects_in_state(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        each: &ObjectSelectorAST,
    ) -> Vec<ObjectId> {
        let w = self.at(v);
        interp::select_objects(w, &matcher_context(w, r), each).map_or_else(|_| vec![], |s| s.items)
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
        // CR 602.2b, 603.2. A source sacrificed or discarded as
        // the activation price is no longer in its former zone.
        if let Trigger::Event(matcher) = &r.ability.trigger
            && matcher.kind == fineprint_dsl::ability::EventKind::Activated
            && let ObjectSelectorAST::Filter(f) = &sel
            && f.zones.is_none()
            && f.count.is_none()
            && f.ordering.is_none()
            && let Some(predicate) = f.predicate.as_deref()
            && w.object(id).is_none()
            && let Some(last) = w.lki(id)
        {
            return interp::eval_predicate_object(w, &matcher_context(w, r), predicate, &last)
                .unwrap_or(false);
        }
        if let ObjectSelectorAST::Filter(filter) = &mut sel
            && filter.zones.is_none()
            && let Some(o) = w.object(id)
        {
            filter.zones = Some(vec![o.zone]);
        }
        let mut ctx = matcher_context(w, r);
        // CR 601.2i. Incoming casts are registered before detection.
        // A typed ordinal is local to the caster, not all opponents.
        if let Trigger::Event(matcher) = &r.ability.trigger
            && matcher.kind == fineprint_dsl::ability::EventKind::Cast
            && ctx.that_player.is_none()
        {
            ctx.that_player = w
                .play
                .cast
                .iter()
                .rev()
                .find(|(_, spell)| spell.id == id)
                .map(|(caster, _)| *caster);
        }
        if let Trigger::Event(matcher) = &r.ability.trigger
            && matcher.kind == fineprint_dsl::ability::EventKind::DamageDealt
        {
            ctx.bindings.insert(interp::AS_SOURCE.into(), vec![]);
        }
        interp::select_objects(w, &ctx, &sel).is_ok_and(|s| s.items.contains(&id))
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
    fn former_host(&self, source: ObjectId) -> Option<ObjectId> {
        match self.at(StateView::PreEvent).attached_to(source) {
            Some(Referent::Object(host)) => Some(host),
            _ => None,
        }
    }
    fn damaged_by_this_turn(&self, view: StateView, source: ObjectId, object: ObjectId) -> bool {
        self.at(view).source_damaged_this_turn(source, object)
    }
    fn was_attacked_by(
        &self,
        view: StateView,
        reg: &TriggerRegistration,
        player: PlayerId,
        pred: &PredicateAST,
    ) -> bool {
        let w = self.at(view);
        let ctx = matcher_context(w, reg);
        w.play.assailants.iter().any(|(attacked, creature)| {
            *attacked == player
                && interp::eval_predicate_object(w, &ctx, pred, creature) == Ok(true)
        })
    }
    fn predicate_holds(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
    ) -> bool {
        self.predicate_about(v, r, pred, field, None)
    }
    fn predicate_about(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        pred: &PredicateAST,
        field: Option<&EventField>,
        subject: Option<ObjectId>,
    ) -> bool {
        let w = self.at(v);
        let mut ctx = matcher_context(w, r);
        if let Some(id) = subject {
            ctx.bindings
                .insert("$eventSubject".into(), vec![Referent::Object(id)]);
        }
        let id = match field {
            Some(EventField::Player(p)) => {
                return interp::eval_predicate_player(w, &ctx, pred, *p) == Ok(true);
            }
            Some(EventField::Object(o)) => *o,
            Some(EventField::Objects(ids)) => {
                return ids.iter().any(|id| {
                    w.object(*id).is_some_and(|o| {
                        interp::eval_predicate_object(w, &ctx, pred, &o) == Ok(true)
                    })
                });
            }
            Some(EventField::Players(players)) => {
                return players
                    .iter()
                    .any(|p| interp::eval_predicate_player(w, &ctx, pred, *p) == Ok(true));
            }
            // Missing fields cannot witness a match against the source.
            None | Some(EventField::Value(_)) => return false,
        };
        w.object(id)
            .is_some_and(|o| interp::eval_predicate_object(w, &ctx, pred, &o) == Ok(true))
    }
    fn played_card(
        &self,
        v: StateView,
        r: &TriggerRegistration,
        test: Result<&PredicateAST, &str>,
        (old, new): (ObjectId, ObjectId),
    ) -> bool {
        let w = self.at(v);
        match test {
            Ok(pred) => w.card_as_played(old, new).is_some_and(|o| {
                interp::eval_predicate_object(w, &matcher_context(w, r), pred, &o) == Ok(true)
            }),
            Err(link) => w.linked_to(r.source, link).contains(&old),
        }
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
        // Rechecking a paid cost after the source left uses its own spell
        // history, never the memory of the card's new incarnation.
        use fineprint_dsl::expr::ValueExpressionAST as Expr;
        // The guard is checked both when the event occurs and when a
        // previously stacked copy would resolve. A separate intervening
        // condition still receives its own bindings and last-known values.
        let accepted = |test: &PredicateAST| {
            let PredicateAST::Compare { lhs, cmp, rhs } = test else {
                return None;
            };
            let (Expr::Memory(key), Expr::Literal(value)) = (lhs.as_ref(), rhs.as_ref()) else {
                return None;
            };
            key.strip_prefix("turn.accepted.")?;
            let lookup = (r.source, accepted_key(key, r.controller));
            let count = w.play.used_turn.get(&lookup).copied().unwrap_or_default();
            Some(interp::compare(*cmp, i64::from(count), *value))
        };
        if let Some(ok) = accepted(pred) {
            return ok;
        }
        if let PredicateAST::And(parts) = pred
            && let [gate, original] = parts.as_slice()
            && let Some(ok) = accepted(gate)
        {
            return ok && self.condition_holds(v, r, original, fields);
        }
        // CR 603.4, 603.10a. This binding scopes only the intervening
        // condition, leaving the ability's source and effect unchanged.
        let subject = match fields.get("$eventConditionSubject") {
            Some(EventField::Object(id)) => *id,
            Some(_) => return false,
            None => r.source,
        };
        if let PredicateAST::Compare { lhs, cmp, rhs } = pred
            && let (Expr::Memory(key), Expr::Literal(n)) = (lhs.as_ref(), rhs.as_ref())
            && let Some(cost) = key.strip_prefix("costPaid.")
            && w.zones.object(subject).is_none()
            && let Some(record) = w.lki.get(subject)
        {
            let paid = record
                .memory()
                .spell_history()
                .map_or(0, |history| crate::keywords::paid_times(history, cost));
            return interp::compare(*cmp, i64::try_from(paid).unwrap_or(i64::MAX), *n);
        }
        // CR 702.104b. Tribute is a decision made on the way in. It
        // survives counter removal and the source leaving the battlefield.
        if let PredicateAST::Compare { lhs, cmp, rhs } = pred
            && let (Expr::Memory(key), Expr::Literal(n)) = (lhs.as_ref(), rhs.as_ref())
            && key == "tribute.paid"
            && let Some(record) = w.lki.get(r.source)
        {
            let paid = match record.memory().choice(key) {
                Some(crate::memory::ChoiceValue::Number(paid)) => *paid,
                _ => 0,
            };
            return interp::compare(*cmp, paid, *n);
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
        let mut ctx = context(r.controller, subject);
        ctx.x = match fields.get("$entryX") {
            Some(EventField::Value(fineprint_dsl::ability::FilterValue::Int(n))) => Some(*n),
            _ => w.trigger_x(r.source, &r.ability),
        };
        bind_fields(&mut ctx, fields);
        w.install_links(&mut ctx);
        w.object(subject)
            .or_else(|| w.lki(subject))
            .is_some_and(|o| interp::eval_predicate_object(w, &ctx, pred, &o) == Ok(true))
    }
    fn is_visible_to_all(&self, id: ObjectId) -> bool {
        self.before.is_public_object(id)
    }
}

impl PlacementEnv for World {
    fn target_constraint(
        &self,
        t: &PendingTrigger,
        slot: &fineprint_dsl::ability::TargetSlotAST,
        legal: &[ChoiceTarget],
    ) -> Option<crate::choice::TargetConstraint> {
        let mut ctx = EvalContext::new(t.controller);
        ctx.source = t.source;
        bind_fields(&mut ctx, &t.bindings);
        self.slot_constraint(slot, legal.iter().copied(), ctx.x)
    }

    fn target_groups(
        &self,
        slot: &fineprint_dsl::ability::TargetSlotAST,
        legal: &[ChoiceTarget],
    ) -> Vec<Vec<ChoiceTarget>> {
        self.target_partitions(slot, legal)
    }
    fn slot_choosers(
        &self,
        t: &PendingTrigger,
        slots: &[fineprint_dsl::ability::TargetSlotAST],
        slot: usize,
        chosen: &[Vec<ChoiceTarget>],
    ) -> Vec<PlayerId> {
        let mut ctx = EvalContext::new(t.controller);
        ctx.source = t.source;
        bind_fields(&mut ctx, &t.bindings);
        self.install_links(&mut ctx);
        let ctx = self.with_chosen_targets(ctx, slots, chosen);
        self.slot_players(&ctx, &slots[slot])
    }
    fn mode_already_chosen(&self, t: &PendingTrigger, mode: u32) -> bool {
        t.source.is_some_and(|id| {
            self.play.chosen_modes.contains_key(&(
                id,
                self.mode_key(id, &t.ability_id, t.modes.as_ref()),
                mode,
            ))
        })
    }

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
        s.filter(|s| s.min <= s.max).map_or_else(Vec::new, |s| {
            // CR 603.3d. With `perOpponent` only the opponents who have a target count.
            self.candidates(&ctx, s)
        })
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
        .all_registrations(StateView::PostEvent)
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
    ) -> Option<(TriggeredAbilityAST, Option<TriggerKeyword>)> {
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
            .combat_triggers(
                self,
                id,
                self.combat_object(id)
                    .or_else(|| self.graveyard_view(id))
                    .as_ref(),
            )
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
        Some((ability, scan.trigger_keywords.get(name).copied()))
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

    #[cfg(test)]
    pub(super) fn targeted(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        self.targeted_set(caster, by, std::collections::BTreeSet::from([target]))
    }

    // CR 116.2a, 305.4. A successful land play is distinct from any
    // effect merely putting a permanent onto the battlefield.
    pub(super) fn land_played(
        &mut self,
        p: PlayerId,
        old: ObjectId,
        new: ObjectId,
        from: ZoneId,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        let mut event = TriggerEvent::new(vec![EventKind::SpecialActionTaken])
            .with_player(p)
            .with_object(Some(old), Some(new))
            .with_field("player", EventField::Player(p))
            .with_field(
                "kind",
                EventField::Value(FilterValue::Name("PLAY_LAND".into())),
            )
            .with_field(
                "from",
                EventField::Value(FilterValue::Zone(dsl_zone(from.kind()))),
            )
            .with_field(
                "fromCasterHand",
                EventField::Value(FilterValue::Bool(from == ZoneId::Hand(p))),
            )
            .with_field(
                "fromCasterGraveyard",
                EventField::Value(FilterValue::Bool(from == ZoneId::Graveyard(p))),
            );
        self.note_played_card(&mut event, new);
        self.note_card_before(&mut event);
        self.detect_events(&[event])
    }

    // CR 305.2, 601.2i, 707.10. A card play is the same occurrence
    // as the cast or land play. Neither a copied card nor a copied
    // spell is a card for this purpose.
    fn note_played_card(&self, event: &mut TriggerEvent, id: ObjectId) {
        use fineprint_dsl::ability::EventKind;
        if let Some(record) = self.zones.object(id)
            && !self.events.markers().is_card_copy(record.card)
            && !self.events.markers().is_spell_copy(record.card)
            && !event.kinds.contains(&EventKind::CardPlayed)
        {
            event.kinds.push(EventKind::CardPlayed);
        }
    }

    // CR 602.2b, 605.3. Both immediate and stack activations have an
    // activating player. A sacrificed source uses its departing traits.
    // CR 115.9, 601.2c. Count distinct targets over all target slots,
    // including those outside the battlefield. A creature card or
    // creature spell is not a targeted creature permanent.
    pub(super) fn announcement_fields(&self, event: &mut TriggerEvent, stack: ObjectId) {
        let targets: Vec<_> = if let Some(proposal) = self.play.proposals.get(&stack)
            && !proposal.targets.is_empty()
        {
            proposal.targets.iter().flatten().copied().collect()
        } else {
            self.play
                .stack
                .iter()
                .find(|e| e.id == stack)
                .into_iter()
                .flat_map(|entry| entry.targets.iter().map(|t| t.target))
                .collect()
        };
        if event
            .kinds
            .contains(&fineprint_dsl::ability::EventKind::Cast)
        {
            let objects = targets
                .iter()
                .filter_map(|t| match t {
                    ChoiceTarget::Object(id) => Some(*id),
                    _ => None,
                })
                .collect();
            event
                .fields
                .insert("targets".into(), EventField::Objects(objects));
        }
        let only = targets
            .first()
            .is_some_and(|first| targets.iter().all(|t| t == first));
        for (index, target) in targets.into_iter().enumerate() {
            let field = match target {
                ChoiceTarget::Player(p) => EventField::Player(p),
                ChoiceTarget::Object(id) if self.permanents.get(id).is_some() => {
                    EventField::Object(id)
                }
                _ => continue,
            };
            if only {
                event.fields.insert("onlyTarget".into(), field.clone());
            }
            event.fields.insert(format!("announced.{index}"), field);
        }
    }

    pub(super) fn activation_fields(
        &self,
        event: TriggerEvent,
        p: PlayerId,
        id: ObjectId,
        mana: bool,
    ) -> TriggerEvent {
        use fineprint_dsl::ability::FilterValue;
        let loyalty = self
            .play
            .activating
            .as_ref()
            .is_some_and(|(source, a, _)| *source == id && a.is_loyalty == Some(true));
        let mut event = event
            .with_field("player", EventField::Player(p))
            .with_field("manaAbility", EventField::Value(FilterValue::Bool(mana)))
            .with_field("loyalty", EventField::Value(FilterValue::Bool(loyalty)));
        // CR 602.1a. A mana ability without a definition is that of a basic land type.
        let taps = match &self.play.activating {
            Some((source, a, _)) if *source == id => a.cost.iter().any(|c| match c {
                fineprint_dsl::ability::CostAST::Composite { costs } => {
                    costs.contains(&fineprint_dsl::ability::CostAST::TapSource)
                }
                c => *c == fineprint_dsl::ability::CostAST::TapSource,
            }),
            _ => mana,
        };
        event = event.with_field("tapInCost", EventField::Value(FilterValue::Bool(taps)));
        // CR 107.3. The basic land types' own abilities have no {X}.
        let has_x = matches!(&self.play.activating, Some((source, a, _))
            if *source == id && super::symbols::has_x(&a.cost));
        event = event.with_field("costHasX", EventField::Value(FilterValue::Bool(has_x)));
        if !mana && let Some((life, sacrificed, removed)) = self.play.hooks.activation_paid {
            event = event
                .with_field(
                    "loyaltyRemoved",
                    EventField::Value(FilterValue::Int(removed)),
                )
                .with_field("lifePaid", EventField::Value(FilterValue::Bool(life > 0)))
                .with_field(
                    "sacrificed",
                    EventField::Value(FilterValue::Bool(sacrificed)),
                )
                .with_field("amount", EventField::Value(FilterValue::Int(life)));
        }
        if let Some((source, a, _)) = &self.play.activating
            && *source == id
            && let Some(keyword) = self.activated_keyword(id, &a.base.ability_id)
        {
            event.fields.insert(
                "keyword".into(),
                EventField::Value(FilterValue::Name(keyword.into())),
            );
        }
        if let Some((source, a, _)) = &self.play.activating
            && *source == id
            && let Some(word) = &a.base.ability_word
            && let Some(tag) = ["boast", "exhaust"]
                .into_iter()
                .find(|tag| word.eq_ignore_ascii_case(tag))
        {
            event
                .fields
                .insert(tag.into(), EventField::Value(FilterValue::Bool(true)));
        }
        if let Some(o) = self.object(id).or_else(|| self.lki(id)) {
            let permanent = o.zone == fineprint_dsl::expr::Zone::Battlefield;
            // CR 602.2b, 608.2h. Where the source was, also after a cost moved it.
            event = event
                .with_field("sourceZone", EventField::Value(FilterValue::Zone(o.zone)))
                .with_field(
                    "sourcePermanent",
                    EventField::Value(FilterValue::Bool(permanent)),
                )
                .with_field(
                    "activatorControlsSource",
                    EventField::Value(FilterValue::Bool(permanent && o.controller == Some(p))),
                );
            for (key, ty) in [
                ("sourceCreature", "Creature"),
                ("sourceArtifact", "Artifact"),
            ] {
                event = event.with_field(
                    key,
                    EventField::Value(FilterValue::Bool(o.characteristics.card_types.contains(ty))),
                );
            }
        }
        event
    }

    /// The keyword that the activated ability `name` of `id` comes from. Its cost can have moved
    /// the source to another zone (CR 602.2b).
    fn activated_keyword(&self, id: ObjectId, name: &str) -> Option<&'static str> {
        self.activation_keyword(id, name).or_else(|| {
            let batches = self.events.log().batches().iter().rev();
            let moved = batches
                .flat_map(|b| &b.events)
                .find_map(|e| match e.outcome {
                    crate::events::Outcome::ZoneChange(m) if m.old == id => Some(m.new),
                    _ => None,
                })?;
            self.activation_keyword(moved, name)
        })
    }

    #[cfg(test)]
    pub(super) fn targeted_set(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        targets: std::collections::BTreeSet<ObjectId>,
    ) -> Result<(), Interrupt> {
        self.targeted_all(
            caster,
            by,
            targets,
            std::collections::BTreeSet::new(),
            false,
        )
    }

    // CR 603.2c. One announcement can have several targets but a single
    // simultaneous batch. Record history even if its reader is not active yet.
    // The players who became targets of it are in the same batch (CR 115.1).
    pub(super) fn targeted_all(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        targets: std::collections::BTreeSet<ObjectId>,
        players: std::collections::BTreeSet<PlayerId>,
        placed: bool,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        if targets.is_empty() && players.is_empty() {
            return Ok(());
        }
        self.record_aims(caster, by, &targets);
        let track = self.uses_turn_fact("firstByController");
        let ability = self.targeting_ability(by);
        // CR 115.1. The object or player that is every target of the spell or ability.
        let all: Vec<ChoiceTarget> = match self.play.proposals.get(&by) {
            Some(proposal) if !proposal.targets.is_empty() => {
                proposal.targets.iter().flatten().copied().collect()
            }
            _ => {
                let entry = self.play.stack.iter().find(|e| e.id == by);
                let targets = entry.into_iter().flat_map(|e| &e.targets);
                targets.map(|t| t.target).collect()
            }
        };
        let only = all.first().filter(|first| all.iter().all(|t| t == *first));
        // It has just been put onto the stack, with a single target.
        let sole = (placed && all.len() == 1).then(|| {
            let value = EventField::Value(FilterValue::Bool(true));
            ("soleTarget".to_owned(), value)
        });
        let spell = self
            .play
            .stack
            .iter()
            .find(|e| e.id == by)
            .map(|e| matches!(e.kind, EntryKind::Spell(_)));
        let mut events = Vec::with_capacity(targets.len());
        for &target in &targets {
            let mut event = TriggerEvent::new(vec![EventKind::BecameTarget])
                .with_object(Some(target), Some(target))
                .with_field("by", EventField::Object(by))
                .with_field("byController", EventField::Player(caster));
            if let Some(spell) = spell {
                event.fields.insert(
                    "bySpell".into(),
                    EventField::Value(FilterValue::Bool(spell)),
                );
            }
            if only == Some(&ChoiceTarget::Object(target)) {
                event
                    .fields
                    .insert("onlyTarget".into(), EventField::Object(target));
            }
            event.fields.extend(ability.iter().cloned());
            event.fields.extend(sole.clone());
            self.first_target(target, &mut event);
            if track {
                let first = self
                    .play
                    .targeted_by
                    .entry(caster)
                    .or_default()
                    .insert(target);
                event.fields.insert(
                    "firstByController".into(),
                    EventField::Value(FilterValue::Bool(first)),
                );
            }
            events.push(event);
        }
        for player in players {
            let mut event = TriggerEvent::new(vec![EventKind::BecameTarget])
                .with_player(player)
                .with_field("by", EventField::Object(by))
                .with_field("byController", EventField::Player(caster));
            if let Some(spell) = spell {
                event.fields.insert(
                    "bySpell".into(),
                    EventField::Value(FilterValue::Bool(spell)),
                );
            }
            event.fields.extend(sole.clone());
            events.push(event);
        }
        self.detect_events(&events)?;
        for target in targets {
            self.queue_target_ward(caster, by, target)?;
        }
        Ok(())
    }

    // CR 702.21a. Preserve the binding through waiting, placement and resolution.
    fn queue_target_ward(
        &mut self,
        caster: PlayerId,
        by: ObjectId,
        target: ObjectId,
    ) -> Result<(), Interrupt> {
        let Some(controller) = self.live_controller(target) else {
            return Ok(());
        };
        if !crate::casting::CastState::are_opponents(self, caster, controller) {
            return Ok(());
        }
        if self.ward_silenced(target) {
            return Ok(());
        }
        let Some(f) = self.combat_object(target) else {
            return Ok(());
        };
        let event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::BecameTarget]);
        let mut pending = vec![];
        for a in &f.characteristics.abilities {
            if let AbilityAST::Keyword(k) = a
                && k.keyword.eq_ignore_ascii_case("WARD")
                && let Ok(expanded) = crate::keywords::ALL_KEYWORDS.expand(k)
            {
                for trigger in expanded.triggered() {
                    let copies = self.trigger_copies(
                        &TriggerRegistration {
                            source: target,
                            controller,
                            ability: trigger.clone(),
                        },
                        &event,
                        Some(target),
                    )?;
                    let waiting = WaitingTrigger {
                        source: target,
                        controller,
                        ability_id: trigger.base.ability_id.clone(),
                        look_back: None,
                        event_indices: vec![],
                        bindings: BTreeMap::from([("$wardTarget".into(), EventField::Object(by))]),
                    };
                    let queued = (
                        PendingTrigger::from_waiting(waiting, trigger, TriggerOrigin::Event),
                        trigger.clone(),
                    );
                    pending.extend(std::iter::repeat_n(queued, copies));
                }
            }
        }
        self.play.waiting.extend(pending);
        Ok(())
    }

    /// CR 603.2d. How many times an ability triggers that no event detection found: none if a rule
    /// says that it doesn't, and once more for each rule that says so.
    fn trigger_copies(
        &self,
        registration: &TriggerRegistration,
        event: &TriggerEvent,
        cause: Option<ObjectId>,
    ) -> Result<usize, Interrupt> {
        let rules = self.live_rules()?;
        let extra = trigger_modifiers(self, &rules, registration, event, cause);
        Ok(extra.map_or(0, |ids| ids.len().saturating_add(1)))
    }

    // CR 603.3d, 702.21a. Putting a trigger on the stack can itself
    // cause other abilities to trigger. Count a selected object only once
    // even if the same object occurs in multiple target groups.
    pub(super) fn announced_targets(
        &mut self,
        player: PlayerId,
        id: ObjectId,
        groups: &[Vec<ChoiceTarget>],
    ) -> Result<(), Interrupt> {
        let objects = groups
            .iter()
            .flatten()
            .filter_map(|t| match t {
                ChoiceTarget::Object(target) => Some(*target),
                ChoiceTarget::Player(_) => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        let players = groups
            .iter()
            .flatten()
            .filter_map(|t| match t {
                ChoiceTarget::Player(target) => Some(*target),
                ChoiceTarget::Object(_) => None,
            })
            .collect();
        self.targeted_all(player, id, objects, players, true)?;
        if groups.iter().any(|group| !group.is_empty()) {
            self.targets_chosen(player, id, false)?;
        }
        self.check_crime(player, groups)
    }

    /// CR 115.1, 115.7a. `player` chose targets for the spell or ability `by`. If an effect `changed`
    /// them, the subject is the controller of that effect and `changedBy` its source.
    pub(super) fn targets_chosen(
        &mut self,
        player: PlayerId,
        by: ObjectId,
        changed: bool,
    ) -> Result<(), Interrupt> {
        let kind = fineprint_dsl::ability::EventKind::TargetsChosen;
        if !self.asks_for(&[kind.as_str()]) {
            return Ok(());
        }
        let cause = self.play.hooks.current.as_ref().filter(|_| changed);
        let player = cause.map_or(player, |ctx| ctx.controller);
        let mut event = TriggerEvent::new(vec![kind])
            .with_player(player)
            .with_field("by", EventField::Object(by));
        if let Some(source) = cause.and_then(|ctx| ctx.source) {
            let source = EventField::Object(source);
            event = event.with_field(crate::triggers::CHANGED_BY, source);
        }
        self.detect_events(&[event])
    }

    // CR 700.13. Announcing a spell or ability is a single crime even
    // with several qualifying targets. Retargeting is not an announcement.
    fn check_crime(
        &mut self,
        player: PlayerId,
        groups: &[Vec<ChoiceTarget>],
    ) -> Result<(), Interrupt> {
        let crime = groups.iter().flatten().any(|target| {
            let who = match *target {
                ChoiceTarget::Player(p) => Some(p),
                ChoiceTarget::Object(id) => match self.zones.object(id).map(|o| o.zone) {
                    Some(ZoneId::Graveyard(owner)) => Some(owner),
                    Some(ZoneId::Battlefield) => self.live_controller(id),
                    Some(ZoneId::Stack) | None => self
                        .play
                        .stack
                        .iter()
                        .find(|e| e.id == id)
                        .map(|e| e.controller),
                    _ => None,
                },
            };
            who.is_some_and(|p| self.opponents(player, p))
        });
        if crime {
            if !self.play.crimes.contains(&player)
                && self.uses_turn_fact("controller.crimeThisTurn")
            {
                self.play.crimes.insert(player);
                self.refresh_counts()?;
            }
            self.detect_events(&[TriggerEvent::new(vec![
                fineprint_dsl::ability::EventKind::CrimeCommitted,
            ])
            .with_player(player)])?;
        }
        Ok(())
    }

    // CR 700.17. One event per modal announcement, including when
    // several modes were chosen. Preserve checkpoints without readers.
    pub(super) fn face_dilemma(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        if self.uses_turn_fact("controller.dilemmas") {
            let count = self.play.dilemmas.entry(player).or_default();
            *count = count.saturating_add(1);
        }
        self.detect_events(&[TriggerEvent::new(vec![
            fineprint_dsl::ability::EventKind::FacedDilemma,
        ])
        .with_player(player)])
    }

    // CR 700.14. Only mana actually paid to cast spells contributes.
    // The turn ledger retains the stack identity of each paid spell. Its
    // spell history remains available after resolution and countering.
    pub(super) fn expenditure(&mut self, player: PlayerId, id: ObjectId) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        let paid = self.mana_spent_to_cast(id, None);
        if paid <= 0 {
            return Ok(());
        }
        let before = self
            .play
            .cast
            .iter()
            .filter(|(p, view)| *p == player && view.id != id)
            .fold(0i64, |total, (_, view)| {
                total.saturating_add(self.mana_spent_to_cast(view.id, None))
            });
        let number = |n| EventField::Value(FilterValue::Int(n));
        self.detect_events(&[TriggerEvent::new(vec![EventKind::ManaExpended])
            .with_player(player)
            .with_field("before", number(before))
            .with_field("after", number(before.saturating_add(paid)))])
    }

    // CR 701.24. Even an empty library can be shuffled. A randomized
    // order for some cards on top or bottom is a separate action.
    pub(super) fn library_shuffled(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        self.note_library_touched();
        let own = self.play.hooks.current.as_ref();
        let own = own.is_some_and(|ctx| ctx.controller == player);
        let own = fineprint_dsl::ability::FilterValue::Bool(own);
        self.detect_events(&[
            TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Shuffled])
                .with_player(player)
                .with_field("ownEffect", EventField::Value(own)),
        ])
    }

    pub(super) fn detect_events(&mut self, events: &[TriggerEvent]) -> Result<(), Interrupt> {
        self.refresh_dice(events)?;
        let snap = self.clone();
        // CR 601.2i. The cast has been recorded and its target slots announced.
        // Keep one event for the spell even when several slots name the same object.
        if let [event] = events
            && event
                .kinds
                .contains(&fineprint_dsl::ability::EventKind::Cast)
            && let Some(player) = event.subject_player
        {
            let mut cast = event.clone();
            if let Some(active) = self.active_player() {
                cast.fields
                    .insert("active".into(), EventField::Player(active));
            }
            if let Some(stack) = event.subject_post {
                self.note_played_card(&mut cast, stack);
                // CR 107.3e, 601.2b. The proposal is not installed yet.
                // The cast's history already contains its paid X.
                let cast_x = self
                    .memory(stack)
                    .and_then(|m| m.spell_history())
                    .and_then(|history| history.x_value)
                    .unwrap_or(0);
                cast.fields.insert(
                    "castX".into(),
                    EventField::Value(fineprint_dsl::ability::FilterValue::Int(cast_x)),
                );
                // CR 715.3b. Test the normal spell of an adventurer card,
                // not the spell being cast as its Adventure.
                if !self.play.back_faces.contains(&stack)
                    && self.face_at(stack, 1).is_some_and(|face| {
                        face.face_kind == fineprint_dsl::card::FaceKind::Adventure
                    })
                {
                    cast.fields.insert(
                        "hasAdventure".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true)),
                    );
                }
                self.bind_cast_origin(&mut cast, stack, player);
                // CR 118.9a, 601.2b. Only the paid alternative counts.
                // A later ordinary cast via a permission has no such cost.
                if let Some(name) =
                    self.memory(stack)
                        .and_then(|m| m.spell_history())
                        .and_then(|h| {
                            h.costs_paid.iter().find(|name| {
                                crate::keywords::cost_kind(&name.to_ascii_uppercase())
                                    == Some(crate::keywords::CostKind::Alternative)
                            })
                        })
                {
                    cast.fields.insert(
                        "alternativeCost".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Name(name.clone())),
                    );
                }
                if let Some(history) = self.memory(stack).and_then(|m| m.spell_history()) {
                    for (cost, filter) in [("kicker", "kicked"), ("teamwork", "teamwork")] {
                        if crate::keywords::was_cast_with(history, cost) {
                            cast.fields.insert(
                                filter.into(),
                                EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true)),
                            );
                        }
                    }
                }
            }
            let ordinal = self.turn_stat(player, HistoryStat::SpellsCast);
            cast.fields.insert(
                "exceptFirstCast".into(),
                EventField::Value(fineprint_dsl::ability::FilterValue::Bool(ordinal > 1)),
            );
            cast.fields.insert(
                "turnOrdinal".into(),
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(ordinal)),
            );
            if let Some(id) = event.subject_post {
                self.announcement_fields(&mut cast, id);
                self.cast_details(&mut cast, id);
            }
            self.note_card_before(&mut cast);
            return self.observe(&snap, &[cast]);
        }
        // CR 508.5. Block events refer to the attacker in each individual
        // pair. Preserve its defending player for abilities on other sources.
        use fineprint_dsl::ability::EventKind;
        let at_blocks = |e: &TriggerEvent| {
            e.kinds.contains(&EventKind::BecomesBlocked)
                || e.kinds.contains(&EventKind::AttackerUnblocked)
        };
        if events.iter().any(at_blocks) {
            let mut batch = events.to_vec();
            for event in &mut batch {
                if at_blocks(event)
                    && let Some(attacker) = event.subject_post
                    && let Some(player) = self.permanents.defending_player(attacker)
                {
                    event
                        .fields
                        .insert("defendingPlayer".into(), EventField::Player(player));
                }
            }
            return self.observe(&snap, &batch);
        }
        self.observe(&snap, events)
    }
    /// Control changes that just happened, with who controlled each object before.
    pub(super) fn detect_control(
        &mut self,
        events: &[TriggerEvent],
        former: BTreeMap<ObjectId, PlayerId>,
    ) -> Result<(), Interrupt> {
        if events.is_empty() {
            return Ok(());
        }
        let mut events = events.to_vec();
        for event in &mut events {
            if let Some(p) = event.subject_post.and_then(|id| former.get(&id)) {
                let field = EventField::Player(*p);
                event.fields.insert("formerController".into(), field);
            }
        }
        let mut before = self.clone();
        before.play.hooks.former_controllers = former;
        self.observe(&before, &events)
    }
    /// CR 116.2h. The player foretold the card, which is now the object `new` in exile.
    pub(super) fn special_action_taken(
        &mut self,
        p: PlayerId,
        old: ObjectId,
        new: ObjectId,
        kind: &str,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        self.detect_events(&[TriggerEvent::new(vec![EventKind::SpecialActionTaken])
            .with_player(p)
            .with_object(Some(old), Some(new))
            .with_field("player", EventField::Player(p))
            .with_field("kind", EventField::Value(FilterValue::Name(kind.into())))])
    }
    /// CR 601.2a. Only use an actual move onto the stack. Neither a
    /// copied spell nor a missing event is evidence of a non-hand cast.
    pub(super) fn recorded_cast_origin(&self, stack: ObjectId) -> Option<ZoneId> {
        self.recorded_cast_move(stack).map(|(from, _)| from)
    }

    pub(super) fn recorded_cast_move(&self, stack: ObjectId) -> Option<(ZoneId, ObjectId)> {
        self.events
            .log()
            .batches()
            .iter()
            .rev()
            .flat_map(|b| &b.events)
            .find_map(|item| match item.outcome {
                crate::events::Outcome::ZoneChange(m)
                    if m.new == stack && m.old != stack && m.to == ZoneId::Stack =>
                {
                    Some((m.from, m.old))
                }
                _ => None,
            })
    }
    fn bind_cast_origin(&self, event: &mut TriggerEvent, stack: ObjectId, caster: PlayerId) {
        use fineprint_dsl::ability::FilterValue;
        let Some(origin) = self.recorded_cast_origin(stack) else {
            return;
        };
        if event
            .kinds
            .contains(&fineprint_dsl::ability::EventKind::Cast)
        {
            event.fields.insert(
                "from".into(),
                EventField::Value(FilterValue::Zone(crate::triggers::dsl_zone(origin.kind()))),
            );
        }
        for (field, zone) in [
            ("fromCasterHand", ZoneId::Hand(caster)),
            ("fromCasterGraveyard", ZoneId::Graveyard(caster)),
            ("fromCasterExile", ZoneId::Exile),
        ] {
            event.fields.insert(
                field.into(),
                EventField::Value(FilterValue::Bool(origin == zone)),
            );
        }
    }
    fn turn_stat(&self, p: PlayerId, stat: HistoryStat) -> i64 {
        self.events.history().query(&HistoryQuery {
            stat,
            player: Some(p),
            scope: HistoryScope::Turn(self.game.turn().turn_number()),
        })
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
    // CR 611.2a. The effects that last until an event like one of these.
    fn end_at_events(&mut self, before: &World, events: &[TriggerEvent]) -> Result<(), Interrupt> {
        let mut over = Vec::new();
        {
            let views = Views {
                before,
                after: self,
            };
            for (id, event, ctx) in self.play.hooks.flow.until_events() {
                // CR 609.7. The effect doesn't need its source any more.
                let source = ctx.source.unwrap_or(ObjectId::new(0));
                if events
                    .iter()
                    .any(|e| crate::triggers::is_event(&views, source, ctx.controller, event, e))
                {
                    over.push(id);
                }
            }
        }
        if over.is_empty() {
            return Ok(());
        }
        self.expire_flow_with(None, over)?;
        self.refresh_statics(&[])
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
        self.end_at_events(before, events)?;
        self.keep_outlasting(before, events)?;
        self.count_deeds(events);
        if self.count_turn_deeds(events) {
            self.refresh_counts()?;
        }
        self.use_up_entry_rules(events)?;
        let mut memory = self.memories.clone();
        crate::triggers::carry_limits(counted, &memory);
        self.designation_events(before, events);
        let mut modifier_rules = [None, None];
        let mut interruption = None;
        let (mut waiting, states) = detect_in_scope(
            &Views {
                before,
                after: self,
            },
            counted,
            &mut memory,
            self.turn_number(),
            events,
            |view, registration, event| {
                let controller = registration.controller;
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
                let in_range = !self.has_lost(controller)
                    && (world.limited_influence(controller).is_none()
                        || event.subject_player.is_none_or(inside)
                            && id.is_none_or(visible)
                            && event.fields.values().all(|value| match value {
                                EventField::Object(o) => visible(*o),
                                EventField::Objects(objects) => {
                                    objects.iter().copied().all(visible)
                                }
                                EventField::Player(p) => inside(*p),
                                EventField::Players(players) => players.iter().copied().all(inside),
                                EventField::Value(_) => true,
                            }));
                if !in_range || interruption.is_some() {
                    return None;
                }
                let slot = &mut modifier_rules[usize::from(view == StateView::PostEvent)];
                if slot.is_none() {
                    match world.live_rules() {
                        Ok(rules) => *slot = Some(rules),
                        Err(error) => interruption = Some(error),
                    }
                }
                trigger_modifiers(world, slot.as_ref()?, registration, event, id)
            },
        );
        if let Some(error) = interruption {
            return Err(error);
        }
        self.memories = memory;
        if self.asks_for(&[CAUSED_BY_ENTRY]) {
            for t in waiting.iter_mut().filter(|t| entry_cause(t, events)) {
                let yes = fineprint_dsl::ability::FilterValue::Bool(true);
                (t.bindings).insert(ENTRY_CAUSE.into(), EventField::Value(yes));
            }
        }
        self.fire_delayed(before, &waiting);
        let causes = self.asks_for(&[CAUSED_BY]);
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
                if !t.bindings.contains_key("$entryX")
                    && let Some(x) = self
                        .trigger_x(t.source, &a)
                        .or_else(|| before.trigger_x(t.source, &a))
                {
                    t.bindings.insert(
                        "$entryX".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(x)),
                    );
                }
                registered.default_trigger_x(t.source, &a, &mut t.bindings);
                if causes && let Some(cause) = own_cause(&t, events) {
                    t.bindings.insert(OWN_CAUSE.into(), cause);
                }
                // CR 702.40a. Store the count before priority can change it.
                if matches!(op, Some(TriggerKeyword::Gravestorm)) {
                    t.bindings.insert(
                        "$storm".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                            self.play.grave_count,
                        )),
                    );
                } else if matches!(op, Some(TriggerKeyword::Storm)) {
                    t.bindings.insert(
                        "$storm".into(),
                        EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                            self.play.cast.len().saturating_sub(1) as i64,
                        )),
                    );
                } else if matches!(op, Some(TriggerKeyword::Exploit)) {
                    t.bindings
                        .insert("$exploit".into(), EventField::Object(t.source));
                } else if matches!(op, Some(TriggerKeyword::Champion)) {
                    if self.asks_for(&["championedWith"]) {
                        t.bindings
                            .insert("$champion".into(), EventField::Object(t.source));
                    }
                } else if matches!(op, Some(TriggerKeyword::CumulativeUpkeep)) {
                    if self.asks_for(&["unpaidUpkeep"]) {
                        t.bindings
                            .insert("$cumulative".into(), EventField::Object(t.source));
                    }
                } else if matches!(op, Some(TriggerKeyword::Cascade)) {
                    t.bindings
                        .insert("$cascade".into(), EventField::Object(t.source));
                }
                self.play
                    .waiting
                    .push((PendingTrigger::from_waiting(t, &a, TriggerOrigin::Event), a));
            }
        }
        // CR 603.8. As soon as the state is there, also in the middle of a resolution.
        if states && self.turn_number() > 0 && !self.play.suppress_triggers {
            self.check_state_triggers()?;
        }
        Ok(())
    }
    /// CR 702.24a, 702.72c. Marks the permanent that is championed, and the sacrifice of a permanent
    /// whose cumulative upkeep isn't paid, while the keyword's own ability resolves.
    fn mark_keyword_event(&self, event: &mut TriggerEvent) {
        use fineprint_dsl::ability::EventKind;
        let Some(ctx) = &self.play.hooks.current else {
            return;
        };
        let bound = |name: &str| match ctx.bindings.get(name).map(Vec::as_slice) {
            Some([Referent::Object(source)]) if ctx.source == Some(*source) => Some(*source),
            _ => None,
        };
        if event.kinds.contains(&EventKind::Exiled)
            && let Some(source) = bound("$champion")
        {
            let with = EventField::Object(source);
            event.fields.insert("championedWith".into(), with);
        }
        if event.kinds.contains(&EventKind::Sacrificed)
            && let Some(source) = bound("$cumulative")
            && event.subject_pre == Some(source)
        {
            let unpaid = EventField::Value(fineprint_dsl::ability::FilterValue::Bool(true));
            event.fields.insert("unpaidUpkeep".into(), unpaid);
        }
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

    /// The player's unspent mana, of the type with that letter or of all (CR 106.4).
    pub(super) fn unspent_mana(&self, player: PlayerId, kind: Option<&str>) -> i64 {
        self.play.pools.get(&player).map_or(0, |pool| {
            pool.units()
                .iter()
                .filter(|unit| {
                    kind.is_none_or(|k| {
                        let letter = unit.mana_type.color().map_or('C', |c| c.letter());
                        k.chars().eq([letter])
                    })
                })
                .count() as i64
        })
    }

    /// Brings the P/T counts up to date after a mana pool changed, when a card counts mana.
    pub(super) fn refresh_unspent(&mut self) -> Result<(), Interrupt> {
        if self.uses_text(&["UNSPENT_MANA"]) {
            self.refresh_counts()?;
        }
        Ok(())
    }

    /// CR 611.3a. Brings the static abilities up to date that hold only in a step or phase, as one
    /// begins.
    pub(in crate::api) fn refresh_turn_windows(&mut self) -> Result<(), Interrupt> {
        use crate::layers::statics::TURN_WINDOWS;
        let windowed = |a: &fineprint_dsl::ability::AbilityBase| {
            a.condition.as_ref().is_some_and(|c| {
                serde_json::to_string(c)
                    .is_ok_and(|text| TURN_WINDOWS.iter().any(|key| text.contains(key)))
            })
        };
        let read = self.defs.values().any(|d| {
            let mut abilities = d.faces.iter().flat_map(|f| &f.abilities);
            abilities.any(|a| matches!(a, AbilityAST::Static(s) if windowed(&s.base)))
        });
        if read {
            self.refresh_counts()?;
        }
        Ok(())
    }

    /// CR 611.3a, 613.5. Bring the P/T counts of static abilities up to date after a change
    /// that moved no object, such as the start or end of a control or type effect.
    pub(super) fn refresh_counts(&mut self) -> Result<(), Interrupt> {
        self.sync_sticker_timestamps()?;
        self.sync_color_words()?;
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
        self.sync_sticker_timestamps()?;
        // CR 611.3c. An entrant without a timestamp belongs to an entry batch that is not
        // observed yet; `observe_batches` stamps it and compiles its static abilities.
        let stamps = self.game.timestamps();
        let unstamped = |id| stamps.object_timestamp(id).is_none();
        if self.permanents.ids().into_iter().any(unstamped) {
            return Ok(());
        }
        self.sync_color_words()?;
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
    pub(in crate::api) fn rebuild_statics(&mut self) -> Result<(), Interrupt> {
        self.sync_sticker_timestamps()?;
        self.sync_color_words()?;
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

    /// Whether an effect of its own gives the card `id` in a graveyard an ability there
    /// (CR 113.6b, 702.178b), or an effect gives the exiled card `id` a triggered ability.
    fn has_graveyard_grant(&self, id: ObjectId) -> bool {
        use crate::layers::{Affected, LayerModification};
        let zone = self.zones.object(id).map(|o| o.zone);
        if zone == Some(ZoneId::Exile) {
            return self.game.effects().iter().any(|(_, e)| {
                matches!(&e.affected, Affected::Objects(ids) if ids.contains(&id))
                    && matches!(
                        e.modification,
                        LayerModification::AddAbility(AbilityAST::Triggered(_))
                    )
            });
        }
        matches!(zone, Some(ZoneId::Graveyard(_)))
            && self.game.effects().iter().any(|(_, e)| {
                e.source == Some(id)
                    && matches!(&e.affected, Affected::Objects(ids) if ids.contains(&id))
                    && matches!(e.modification, LayerModification::AddAbility(_))
            })
    }

    /// The card `id` in a graveyard or in exile after the layers, if [`World::has_graveyard_grant`].
    fn graveyard_view(&self, id: ObjectId) -> Option<crate::layers::Evaluated> {
        self.has_graveyard_grant(id)
            .then(|| Board::of(self).live_value(id))
            .flatten()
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
        self.work_scope(|w| w.observe_logged(before))?;
        self.phase_in_untapped()
    }

    fn observe_logged(&mut self, before: &World) -> Result<(), Interrupt> {
        self.follow_chosen_sources(before);
        self.follow_stickers(before)?;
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
        let mut exiled = Vec::new();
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
                    if m.to == ZoneId::Exile && m.from != ZoneId::Exile {
                        exiled.push(m.new);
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
                        if m.from == ZoneId::Stack {
                            self.play.protected_spells.remove(&m.old);
                            if m.to == ZoneId::Battlefield && !self.game.effects().is_empty() {
                                self.game.effects_mut().spell_became_permanent(m.old, m.new);
                            }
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
                    // CR 611.3b, 708.8. The static abilities of the face now up start to apply.
                    crate::events::Outcome::Applied => {
                        if let GameEvent::TurnFaceUp { object } = *event.instance.event() {
                            attached.push(object);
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
        self.record_dealt_damage(self.play.cursor);
        self.note_exiled(&exiled)?;
        if refresh {
            self.rebuild_statics()?;
        } else if !attached.is_empty() {
            self.refresh_statics(&attached)?;
        } else {
            self.refresh_counts()?;
        }
        let mut controlled = self.sync_controllers(None)?;
        if !controlled.is_empty() {
            let changed: Vec<_> = controlled.iter().filter_map(|e| e.subject_post).collect();
            self.refresh_statics(&changed)?;
        }
        // One that entered under the control effect did not change its controller.
        controlled.retain(|e| {
            e.subject_post
                .is_some_and(|id| before.permanents.get(id).is_some())
        });
        self.check_ascend()?;
        let mut counters_recorded = false;
        let mut draw_totals = BTreeMap::new();
        let mut first_creation = BTreeMap::new();
        let mut gained = std::collections::BTreeSet::new();
        let mut lost = std::collections::BTreeSet::new();
        let mut counters = BTreeMap::new();
        let mut entries = Vec::new();
        let mut counted = before.memories.clone();
        // CR 400.7d. Before any trigger is checked.
        let resolved: Vec<(ObjectId, ObjectId)> = self
            .events
            .log()
            .batches()
            .iter()
            .skip(self.play.cursor)
            .flat_map(|batch| &batch.events)
            .filter_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m)
                    if m.from == ZoneId::Stack && m.to == ZoneId::Battlefield =>
                {
                    Some((m.old, m.new))
                }
                _ => None,
            })
            .collect();
        for (old, new) in resolved {
            self.carry_convokers(old, new);
        }
        self.carry_entry_exiles()?;
        let mut drawn = vec![];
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
                    && (self
                        .face(id)
                        .is_some_and(|f| super::play::keyword(f, "READ_AHEAD"))
                        || self.given_read_ahead(id))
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
                    // CR 701.20a. Everyone sees which card leaves a revealed hand.
                    let revealed_hand = m.from != m.to
                        && matches!(m.from, ZoneId::Hand(p)
                            if super::reveal_windows::shows_hand(&before.play.rules, p));
                    if self.play.hooks.revealed_shuffles.remove(&m.old) || revealed_hand {
                        observers = self.zones.players();
                    } else if self.play.hooks.revealed_draws.remove(&m.old) {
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
                    if let GameEvent::Draw { player } = e.instance.event() {
                        drawn.push((*player, m.new));
                    }
                }
            }
            let mut events = events_from_batch_with_lki(batch, &self.lki);
            events.extend(self.other_arrivals(batch));
            // CR 701.20a. The move of a hidden card is known now, so a reveal is kept.
            let shown = std::mem::take(&mut drawn);
            for (n, &(player, id)) in shown.iter().enumerate() {
                let earlier = shown[..n].iter().filter(|(p, _)| *p == player).count() as i64;
                let first = self.draws_from(i, player) - earlier == self.drawn_this_turn(player);
                self.show_draw(player, id, first)?;
            }
            // CR 603.6a, 603.10. Freeze the complete batch before checking
            // intervening conditions, even when a listener just entered.
            if events
                .iter()
                .any(|e| e.kinds.contains(&fineprint_dsl::ability::EventKind::Enters))
                && self.uses_turn_fact("PERMANENTS_ENTERED_THIS_TURN")
            {
                for event in &events {
                    if event
                        .kinds
                        .contains(&fineprint_dsl::ability::EventKind::Enters)
                        && let Some(id) = event.subject_post
                        && let Some(entrant) = InterpEnv::object(self, id).or_else(|| self.lki(id))
                    {
                        self.play.entered.push(entrant);
                    }
                }
                self.refresh_counts()?;
            }
            // CR 603.10a, 701.21a. Read each completed sacrifice from
            // the actual transition. A replacement may change the
            // destination, and the payer need not own the permanent.
            if events.iter().any(|e| {
                e.kinds
                    .contains(&fineprint_dsl::ability::EventKind::Sacrificed)
            }) && self.uses_turn_fact("PERMANENTS_SACRIFICED_THIS_TURN")
            {
                for event in &events {
                    if event
                        .kinds
                        .contains(&fineprint_dsl::ability::EventKind::Sacrificed)
                        && let Some(id) = event.subject_pre
                        && let Some(view) = self.lki(id)
                    {
                        self.play.sacrificed.push(view);
                    }
                }
                self.refresh_counts()?;
            }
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
                self.note_causes(before, e);
                self.note_who_tapped(e);
                self.first_tap(e);
                // CR 701.6a, 701.8a. Whose spell or ability countered the spell, or destroyed the
                // permanent. Lethal damage is the work of no spell or ability.
                if (e.kinds.contains(&EventKind::Countered) || self.destroyed_by_effect(e))
                    && let Some(ctx) = &self.play.hooks.current
                {
                    e.fields
                        .insert("byPlayer".into(), EventField::Player(ctx.controller));
                }
                // CR 608.2. The player whose spell or ability exiles the card as it resolves.
                if e.kinds.contains(&EventKind::Exiled)
                    && let Some(ctx) = &self.play.hooks.current
                {
                    e.fields
                        .insert("byPlayer".into(), EventField::Player(ctx.controller));
                }
                if e.kinds.contains(&EventKind::Discarded)
                    && let Some(actor) = before.play.hooks.discard_actor
                {
                    e.fields
                        .insert("causedBy".into(), EventField::Player(actor));
                }
                // CR 603.6a, 603.10a. Freeze the controller in the
                // occurrence's own view. A later control or zone change
                // cannot redirect "that player" to the owner.
                let controller = if e.kinds.contains(&EventKind::Enters) {
                    e.subject_post.and_then(|id| {
                        self.live_controller(id)
                            .or_else(|| self.lki.get(id).and_then(|record| record.controller()))
                    })
                } else if e.kinds.contains(&EventKind::LeavesBattlefield) {
                    e.subject_pre.and_then(|id| {
                        self.lki
                            .get(id)
                            .and_then(|record| record.controller())
                            .or_else(|| before.live_controller(id))
                    })
                } else {
                    None
                };
                if let Some(player) = controller {
                    e.fields
                        .insert("eventController".into(), EventField::Player(player));
                }
                // CR 702.167a. Exiled to pay the cost of a craft ability.
                if e.kinds.contains(&EventKind::Exiled) && self.pays_for_craft() {
                    let paid = FilterValue::Bool(true);
                    let key = super::keyword_links::CRAFT_COST.into();
                    e.fields.insert(key, EventField::Value(paid));
                }
                // CR 731.3a. An effect that follows the permanent finds each of its cards.
                if e.kinds.contains(&EventKind::LeavesBattlefield)
                    && let Some(id) = e.subject_post
                {
                    let zone = self.zones.object(id).map(|o| o.zone);
                    let mut others = self.events.other_cards(id).to_vec();
                    others.retain(|&id| self.zones.object(id).map(|o| o.zone) == zone);
                    if !others.is_empty() {
                        e.fields.insert(
                            crate::triggers::OTHER_CARDS.into(),
                            EventField::Objects(others),
                        );
                    }
                }
                // CR 702.119a. Sacrificed to pay the emerge cost of a spell.
                if e.kinds.contains(&EventKind::Sacrificed)
                    && e.subject_pre.is_some()
                    && e.subject_pre == self.play.hooks.emerging
                {
                    let paid = FilterValue::Bool(true);
                    let key = super::keyword_links::EMERGE_COST.into();
                    e.fields.insert(key, EventField::Value(paid));
                }
                // CR 702.110b. Only a completed sacrifice during resolution
                // of this exploit instance counts, including self-sacrifice.
                if e.kinds.contains(&EventKind::Sacrificed)
                    && let Some(ctx) = &self.play.hooks.current
                    && let Some([Referent::Object(source)]) =
                        ctx.bindings.get("$exploit").map(Vec::as_slice)
                    && ctx.source == Some(*source)
                {
                    e.fields
                        .insert("exploitSource".into(), EventField::Object(*source));
                    let source = *source;
                    if let Some(victim) = e.subject_pre {
                        self.record_exploit(source, victim);
                    }
                }
                self.mark_keyword_event(e);
                // CR 601.2a. The announced caster and the owner of the hand are
                // facts of that spell, independent of control of the permanent.
                // A copied spell lacks a cast record for its stack identity.
                if e.kinds.contains(&EventKind::Enters)
                    && let Some(stack) = e.subject_pre
                    && let Some((caster, _)) = self
                        .play
                        .cast
                        .iter()
                        .rev()
                        .find(|(_, spell)| spell.id == stack)
                {
                    e.fields
                        .insert("caster".into(), EventField::Player(*caster));
                    self.bind_cast_origin(e, stack, *caster);
                }
                // CR 119.9, 603.2. Earlier life gain counts even when this
                // particular ability was not on the battlefield at the time.
                if e.kinds.contains(&EventKind::LifeLost)
                    && let Some(player) = e.subject_player
                    && lost.insert(player)
                    && before.turn_stat(player, HistoryStat::LifeLost) == 0
                {
                    e.fields.insert(
                        "firstLossThisTurn".into(),
                        EventField::Value(FilterValue::Bool(true)),
                    );
                }
                if e.kinds.contains(&EventKind::LifeLost) && self.play.hooks.paying_life {
                    let paid = FilterValue::Bool(true);
                    e.fields.insert("paid".into(), EventField::Value(paid));
                }
                if e.kinds.contains(&EventKind::LifeGained)
                    && let Some(player) = e.subject_player
                    && gained.insert(player)
                    && before.turn_stat(player, HistoryStat::LifeGained) == 0
                {
                    e.fields.insert(
                        "firstGainThisTurn".into(),
                        EventField::Value(FilterValue::Bool(true)),
                    );
                }
                // CR 119.3, 120.3a. The player whose spell or ability, as it resolves, makes this
                // player lose the life, also through damage. A cost is no such loss.
                if e.kinds.contains(&EventKind::LifeLost)
                    && !self.play.hooks.paying_life
                    && self.play.hooks.resolving.is_some()
                    && let Some(current) = &self.play.hooks.current
                {
                    let player = EventField::Player(current.controller);
                    e.fields.insert("causeController".into(), player);
                }
                // CR 608.2. The spell or ability whose resolution made the player gain the life.
                if e.kinds.contains(&EventKind::LifeGained)
                    && let Some(cause) = self.play.hooks.resolving
                {
                    e.fields.insert("cause".into(), EventField::Object(cause));
                }
                // CR 121.1, 121.2b. Each completed draw has its own ordinal,
                // even when the history already includes the following draws.
                if e.kinds.contains(&EventKind::Drawn)
                    && let Some(player) = e.subject_player
                {
                    let first =
                        !draw_totals.contains_key(&player) && before.first_in_own_draw_step(player);
                    e.fields.insert(
                        "exceptFirstDraw".into(),
                        EventField::Value(FilterValue::Bool(!first)),
                    );
                    let total = draw_totals
                        .entry(player)
                        .or_insert_with(|| before.turn_stat(player, HistoryStat::CardsDrawn));
                    *total = total.saturating_add(1);
                    // CR 701.20a, 603.2. "Whenever you reveal a card this way."
                    let chosen = (e.subject_post)
                        .is_some_and(|id| self.play.hooks.shown_on_draw.remove(&id));
                    if chosen || *total == 1 && self.shows_first_draw(player, false) {
                        let shown = EventField::Value(FilterValue::Bool(true));
                        e.fields.insert("revealed".into(), shown);
                    }
                    e.fields.insert(
                        "turnOrdinal".into(),
                        EventField::Value(FilterValue::Int(*total)),
                    );
                }
                // CR 603.6a, 616.1b. A replacement can have changed who controls the token as it
                // entered, after the logged event was carried out.
                if e.kinds.contains(&EventKind::TokenCreated)
                    && let Some(creator) = e.subject_player
                {
                    e.fields
                        .insert("player".into(), EventField::Player(creator));
                    // CR 603.2c. A single instruction can put several
                    // tokens into play at once. Qualify the whole first
                    // batch, even for a listener that entered with them.
                    if *first_creation.entry(creator).or_insert(i) == i
                        && before.turn_stat(creator, HistoryStat::TokensCreated) == 0
                    {
                        e.fields.insert(
                            "firstCreationThisTurn".into(),
                            EventField::Value(FilterValue::Bool(true)),
                        );
                    }
                }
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
                {
                    // CR 122.6a. As a permanent enters, its controller puts
                    // the counters unless another player was specified.
                    // A resolving effect or a cost uses its actual actor.
                    let entry = put
                        && before.zones.object(id).is_none()
                        && self
                            .zones
                            .object(id)
                            .is_some_and(|o| o.zone == ZoneId::Battlefield);
                    let chapter = put
                        && matches!(e.fields.get("kind"),Some(EventField::Value(FilterValue::Name(n))) if n=="lore");
                    let actor = if entry || chapter && self.play.hooks.counter_actor.is_none() {
                        self.live_controller(id)
                    } else {
                        self.play.hooks.counter_actor
                    };
                    if let Some(actor) = actor {
                        e.fields
                            .insert("byPlayer".into(), EventField::Player(actor));
                    }
                }
                counters_recorded |= self.record_counters(e);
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
                        // CR 122.6, 603.2c. Compare each actual placement
                        // with the running total for this object and kind,
                        // even across multiple changes in one batch.
                        for (key, value) in [("before", *count), ("after", after)] {
                            e.fields
                                .insert(key.into(), EventField::Value(FilterValue::Int(value)));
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
            if std::mem::take(&mut counters_recorded) {
                self.refresh_counts()?;
            }
            // CR 122.1c, 122.1d, 122.1h. These counters work however they were put on.
            for (id, kind) in placed {
                crate::effects::ensure_counter_rules(self, id, &kind)?;
            }
            if !self.play.suppress_triggers {
                let waiting = self.waiting_triggers();
                self.observe_counted(before, &mut counted, &events)?;
                for (id, old, new) in crossings {
                    if self.crossed(id, old, new) {
                        self.final_chapter_triggers(id)?;
                    }
                }
                self.judge_triggers(waiting);
            }
            self.play.cursor = i + 1;
            for id in left {
                self.fire_hooks(crate::effects::TurnEvent::LeftBattlefield(id))?;
            }
        }
        if !controlled.is_empty() && !self.play.suppress_triggers {
            self.detect_events(&controlled)?;
        }
        self.play.hooks.entry_lore.append(&mut entries);
        // CR 704.5k. Permanents that come in one after the other do not tie.
        self.refresh_worlds();
        Ok(())
    }

    /// CR 731.3a, 603.6c. One permanent leaves, but each of its cards is put into the new zone. The
    /// other cards of the melded or merged permanents in `batch` arrive without any departure: no
    /// ability that looks back finds these events.
    fn other_arrivals(&self, batch: &crate::events::ExecutedBatch) -> Vec<TriggerEvent> {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        let mut out = Vec::new();
        for event in &batch.events {
            let crate::events::Outcome::ZoneChange(m) = event.outcome else {
                continue;
            };
            for &id in self.events.other_cards(m.new) {
                let Some(zone) = self.zones.object(id).map(|o| o.zone.kind()) else {
                    continue;
                };
                let kind = match zone {
                    ZoneKind::Graveyard => EventKind::PutIntoGraveyard,
                    ZoneKind::Exile => EventKind::Exiled,
                    _ => continue,
                };
                let to = EventField::Value(FilterValue::Zone(crate::triggers::dsl_zone(zone)));
                out.push(
                    TriggerEvent::new(vec![kind])
                        .with_object(None, Some(id))
                        .with_field("to", to),
                );
            }
        }
        out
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
        let grant = self.kept_granted_cost(id, history);
        for a in face.abilities.clone().into_iter().chain(grant) {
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
    #[cfg(test)]
    pub(super) fn cost_entry(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        controller: PlayerId,
        history: &crate::memory::SpellHistory,
        counters: BTreeMap<String, i64>,
    ) -> Result<(), Interrupt> {
        self.spell_cost_entry(choices, id, controller, history, counters, None)
    }

    pub(super) fn spell_cost_entry(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        controller: PlayerId,
        history: &crate::memory::SpellHistory,
        counters: BTreeMap<String, i64>,
        grant: Option<AbilityAST>,
    ) -> Result<(), Interrupt> {
        // CR 122.6, 614.16. Counters given on entry are open to counter replacements.
        for (kind, amount) in counters {
            self.place_counters_as(choices, controller, id, kind, amount)?;
        }
        let Some(f) = self.face(id) else {
            return Ok(());
        };
        let abilities = f.abilities.clone();
        for a in abilities.iter().chain(grant.iter()) {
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
            // CR 702.74a. The permanent has no printed ability that sacrifices it.
            let lent = k.keyword == "EVOKE" && grant.as_ref() == Some(a);
            if !lent && !matches!(k.keyword.as_str(), "DASH" | "BLITZ" | "WARP") {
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
                if lent {
                    let mut kept = t.clone();
                    kept.intervening_if = None;
                    kept.base.condition = None;
                    let waiting = WaitingTrigger {
                        source: id,
                        controller,
                        ability_id: t.base.ability_id.clone(),
                        look_back: None,
                        event_indices: vec![],
                        bindings: BTreeMap::new(),
                    };
                    let pending =
                        PendingTrigger::from_waiting(waiting, &kept, TriggerOrigin::Event);
                    self.play.waiting.push((pending, kept));
                    continue;
                }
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
        let given = self.granted_keywords(source, &["MADNESS"]);
        let printed = self.face(source).into_iter().flat_map(|f| &f.abilities);
        let found = printed.chain(&given).find_map(|a| match a {
            AbilityAST::Keyword(k) if k.keyword == "MADNESS" => Some(k.clone()),
            _ => None,
        });
        let Some(keyword) = found else {
            return Ok(());
        };
        let expansion = match crate::keywords::ALL_KEYWORDS.expand(&keyword) {
            Ok(expansion) => expansion,
            Err(e) => {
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
        // CR 800.4j. With the active player gone, only "each" step of the kind still counts.
        let absent = team.is_empty();
        if absent && self.game.turn().active_player().is_none() {
            return;
        }
        let view = Views {
            before: self,
            after: self,
        };
        let mut waiting = vec![];
        let mut counted = None;
        let mut broken = None;
        for r in view.registrations(StateView::PostEvent) {
            // CR 800.4d.
            if self.has_lost(r.controller) {
                continue;
            }
            let all = PlayerSelectorAST::Players(PlayerGroup::AllPlayers);
            let every = absent
                && matches!(&r.ability.trigger, Trigger::PhaseStep { whose, .. } if *whose == all);
            if let Trigger::PhaseStep { step, whose } = &r.ability.trigger
                && (*step == at
                    || *step == StepId::Main
                        && matches!(at, StepId::PrecombatMain | StepId::PostcombatMain))
                && let Ok(whose) =
                    interp::resolve_players(self, &context(r.controller, r.source), whose)
            {
                let mut players = team.iter().filter(|&p| whose.items.contains(p)).peekable();
                if players.peek().is_none() && !every {
                    continue;
                }
                // CR 805.4d. Once for each such player if the ability refers to "that
                // player", otherwise once for the step.
                let (per_player, attached) = step_subjects(&r.ability);
                let bindings: Vec<_> = if per_player {
                    players
                        .map(|&p| BTreeMap::from([(STEP_PLAYER.into(), EventField::Player(p))]))
                        .collect()
                } else {
                    vec![BTreeMap::new()]
                };
                for mut bindings in bindings {
                    if attached {
                        let Some(Referent::Object(id)) = self.attached_to(r.source) else {
                            continue;
                        };
                        bindings.insert("$stepEnchanted".into(), EventField::Object(id));
                    }
                    let conditions = [&r.ability.base.condition, &r.ability.intervening_if];
                    if conditions
                        .into_iter()
                        .flatten()
                        .all(|pred| view.condition_holds(StateView::PostEvent, &r, pred, &bindings))
                    {
                        // A delayed trigger is no ability of its source (CR 603.7).
                        let delayed = &self.play.hooks.flow.delayed;
                        let copies = if delayed
                            .captured(r.source, &r.ability.base.ability_id)
                            .is_some()
                        {
                            1
                        } else {
                            match self.trigger_copies(&r, &TriggerEvent::new(Vec::new()), None) {
                                Ok(copies) => copies,
                                Err(e) => {
                                    broken = Some(e);
                                    0
                                }
                            }
                        };
                        for _ in 0..copies {
                            if r.ability.limit.is_some()
                                && !r.count_if_allowed(
                                    counted.get_or_insert_with(|| self.memories.clone()),
                                    &view.limit_key(StateView::PostEvent, &r),
                                    self.turn_number(),
                                )
                            {
                                break;
                            }
                            waiting.push(WaitingTrigger {
                                source: r.source,
                                controller: r.controller,
                                ability_id: r.ability.base.ability_id.clone(),
                                look_back: None,
                                event_indices: vec![],
                                bindings: bindings.clone(),
                            });
                        }
                    }
                }
            }
        }
        if let Some(memory) = counted {
            self.memories = memory;
        }
        if broken.is_some() {
            self.play.error = broken;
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
    /// CR 601.2d. How many counters are divided, when it is "up to" `most` among `least` targets.
    fn divided_total(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        most: u64,
        least: u64,
    ) -> Result<u64, Interrupt> {
        use crate::choice::{ChoiceValue, Generated, ResolvedCandidates, ResolvedChoice};
        if least >= most {
            return Ok(most);
        }
        let who = fineprint_dsl::expr::PlayerSelectorAST::Ref(
            fineprint_dsl::expr::ReferenceAST::Controller,
        );
        let kind = fineprint_dsl::choice::ChoiceKind::Number;
        let spec = fineprint_dsl::choice::ChoiceSpec::new(who, kind);
        let resolved = ResolvedChoice {
            chooser: ctx.controller,
            candidates: ResolvedCandidates::None,
            min: least,
            max: most,
            reveal_to: vec![],
            division: None,
            default: None,
            reason: crate::choice::ChoiceReason {
                cr: "CR 601.2d".into(),
                source: ctx.source,
            },
        };
        let id = choices.next_request_id();
        let Generated::Ask(request) = crate::choice::generate_request(id, &spec, resolved)? else {
            return Err(failure("expected a public number".into()));
        };
        match choices.ask(request)? {
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Number(n),
            } => (u64::try_from(n).ok())
                .filter(|n| (least..=most).contains(n))
                .ok_or_else(|| failure("a number outside its bounds".into())),
            _ => Err(failure("expected a number of counters".into())),
        }
    }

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
            // CR 603.3d. Until X is announced the range must stay open.
            // A pending trigger has its own slots, separate from the
            // definition, so a later trigger may choose another X.
            for slot in &mut *slots {
                self.settle_slot(&ctx, slot);
            }
            if ctx.x.is_some() {
                for slot in &mut *slots {
                    if slot.x_bound.is_some() {
                        (slot.min, slot.max) = slot.bounds(ctx.x);
                        slot.x_bound = None;
                    }
                }
            }
            let script = Script::new(slots.to_vec(), None, effect.to_vec());
            for (index, total) in script.divisions(self, &ctx) {
                let total = u32::try_from(total).unwrap_or(u32::MAX);
                let slot = &mut slots[index];
                slot.max = slot.max.min(total);
                // CR 601.2d, 603.3d. With nothing to divide, no target can get its share: a
                // slot that needs one has no legal choice, so the ability is removed.
                if total == 0 && slot.min > 0 {
                    (slot.min, slot.max) = (u32::MAX, u32::MAX);
                }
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

    /// CR 603.3c, 700.2b. How many modes can be chosen is settled as the ability is put onto the
    /// stack. A copy keeps the chosen modes, so the condition isn't read again.
    fn settle_mode_bounds(&mut self, trigger: &mut PendingTrigger) {
        use fineprint_dsl::ability::XBound;
        // CR 603.3d. Drawn now, so that the targets are the same if the placement starts again.
        if trigger.targets.iter().any(|s| s.random == Some(true))
            && !trigger.bindings.contains_key(crate::triggers::TARGET_ROLL)
        {
            let n = crate::triggers::TARGET_ROLLS.unsigned_abs();
            let roll = crate::effects::EffectHost::random_below(self, n);
            trigger.bindings.insert(
                crate::triggers::TARGET_ROLL.into(),
                EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                    i64::try_from(roll).unwrap_or(0),
                )),
            );
        }
        let most = (trigger.modes.as_mut()).and_then(|set| set.max_value.take());
        if let Some(value) = most {
            // CR 603.3c, 700.2b. "Choose up to X", worked out now.
            let mut ctx = trigger.source.map_or_else(
                || EvalContext::new(trigger.controller),
                |source| self.linked_context(trigger.controller, source),
            );
            bind_fields(&mut ctx, &trigger.bindings);
            let n = interp::eval_value(self, &ctx, &value).unwrap_or(0);
            if let Some(set) = &mut trigger.modes {
                set.max = set.max.min(u32::try_from(n.max(0)).unwrap_or(u32::MAX));
            }
        }
        if let Some(set) = &mut trigger.modes {
            // The number of modes is X (CR 107.3m, 603.3c).
            if let Some(bound) = set.x_bound.take() {
                let x = match trigger.bindings.get("$entryX") {
                    Some(EventField::Value(fineprint_dsl::ability::FilterValue::Int(x))) => {
                        u32::try_from(*x).unwrap_or(0)
                    }
                    _ => 0,
                };
                if bound == XBound::Exact {
                    (set.min, set.max) = (x, x);
                } else {
                    set.max = set.max.min(x);
                }
            }
            // CR 603.3c. Drawn now, so that the choice is the same if the placement starts again.
            if set.random == Some(true)
                && !trigger.bindings.contains_key(crate::triggers::MODE_ROLL)
                && let Some(n) = crate::triggers::mode_rolls(set.modes.len())
            {
                let roll = crate::effects::EffectHost::random_below(self, n.unsigned_abs());
                trigger.bindings.insert(
                    crate::triggers::MODE_ROLL.into(),
                    EventField::Value(fineprint_dsl::ability::FilterValue::Int(
                        i64::try_from(roll).unwrap_or(0),
                    )),
                );
            }
        }
        let Some(bounds) = trigger
            .modes
            .as_mut()
            .and_then(|set| set.conditional.take())
        else {
            return;
        };
        let ctx = trigger.source.map_or_else(
            || EvalContext::new(trigger.controller),
            |source| self.linked_context(trigger.controller, source),
        );
        if crate::interp::eval_predicate_player(self, &ctx, &bounds.when, trigger.controller)
            == Ok(true)
            && let Some(set) = &mut trigger.modes
        {
            set.min = bounds.min;
            set.max = bounds.max;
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

    // CR 603.8. With additive trigger modifiers, several stack
    // entries can belong to the same outstanding state check.
    pub(super) fn release_state_trigger(&mut self, source: ObjectId, key: &str) {
        let active = self.play.stack.iter().any(|e| {
            self.play.state_keys.get(&e.id).is_some_and(|k| k == key)
                && matches!(&e.kind,EntryKind::Triggered(t) if t.source == Some(source))
        });
        if !active {
            self.play.state_triggers.instance_left_stack(source, key);
        }
    }

    // CR 603.8. The state triggers whose state is there now, but not those that already wait or
    // are on the stack.
    fn check_state_triggers(&mut self) -> Result<(), Interrupt> {
        let mut states = std::mem::take(&mut self.play.state_triggers);
        let mut memory = self.memories.clone();
        let mut rules = None;
        let suppressible = |rules: &crate::layers::RuleSet| {
            !rules
                .entries(fineprint_dsl::ability::RuleKind::TriggerRule)
                .is_empty()
        };
        let waiting = states.check_allowed(
            &Views {
                before: self,
                after: self,
            },
            &mut memory,
            self.turn_number(),
            |reg| match rules.get_or_insert_with(|| self.live_rules()) {
                Ok(rules) if suppressible(rules) => {
                    trigger_modifiers(self, rules, reg, &TriggerEvent::new(Vec::new()), None)
                        .is_some()
                }
                _ => true,
            },
        );
        self.play.state_triggers = states;
        let mut expanded = Vec::new();
        if let Some(rules) = rules.transpose()? {
            for trigger in waiting {
                if suppressible(&rules)
                    && let Some(ability) = self.triggered(trigger.source, &trigger.ability_id)
                {
                    let reg = TriggerRegistration {
                        source: trigger.source,
                        controller: trigger.controller,
                        ability,
                    };
                    let extra =
                        trigger_modifiers(self, &rules, &reg, &TriggerEvent::new(Vec::new()), None);
                    let key = limit_key_of(self, &reg);
                    for _ in 0..extra.map_or(0, |ids| ids.len()) {
                        if !reg.count_if_allowed(&mut memory, &key, self.turn_number()) {
                            break;
                        }
                        expanded.push(trigger.clone());
                    }
                }
                expanded.push(trigger);
            }
        }
        self.memories = memory;
        self.enqueue(expanded, TriggerOrigin::State);
        Ok(())
    }

    /// CR 603.2, 603.3b. The ability that is on the stack as `id` triggered because its source
    /// attacked or entered, or because a permanent entered.
    fn own_trigger(&mut self, t: &PendingTrigger, id: ObjectId) -> Result<(), Interrupt> {
        let (own, entry) = (t.bindings.get(OWN_CAUSE), t.bindings.get(ENTRY_CAUSE));
        let Some(source) = t.source.filter(|_| own.is_some() || entry.is_some()) else {
            return Ok(());
        };
        let mut event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Triggered])
            .with_object(Some(source), Some(source))
            .with_field("controller", EventField::Player(t.controller))
            .with_field("stackAbility", EventField::Object(id));
        for (key, cause) in [(CAUSED_BY, own), (CAUSED_BY_ENTRY, entry)] {
            if let Some(cause) = cause {
                event = event.with_field(key, cause.clone());
            }
        }
        self.detect_events(&[event])
    }

    /// CR 603.3c, 603.3d. Chance chose modes or targets of a trigger that was put on the stack.
    fn chosen_by_chance(&mut self, s: &crate::triggers::StackedTrigger) -> Result<(), Interrupt> {
        let t = &s.trigger;
        let modes = t.modes.as_ref().is_some_and(|set| set.random == Some(true));
        let slots = t.targets.iter().zip(&s.targets);
        let targets = slots
            .filter(|(slot, _)| slot.random == Some(true))
            .any(|(_, chosen)| !chosen.is_empty());
        let kind = fineprint_dsl::ability::EventKind::ChanceDecided;
        for _ in 0..usize::from(modes && !s.modes.is_empty()) + usize::from(targets) {
            crate::effects::EffectHost::note_deeds(self, kind, &[(t.controller, None)])?;
        }
        Ok(())
    }

    /// The state-based actions after a fight have been performed: a creature that is still on the
    /// battlefield has won against one that died. What waits once for a fight to be won waits no
    /// longer, because only the fight that it was made for can be meant.
    fn settle_fights(&mut self) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::EventKind;
        let fights = std::mem::take(&mut self.play.fights);
        let mut won = Vec::new();
        for (a, b) in fights {
            for (winner, loser) in [(a, b), (b, a)] {
                if self.play.died.iter().any(|o| o.id == loser)
                    && self.permanents.get(winner).is_some()
                    && let Some(player) =
                        crate::interp::InterpEnv::object(self, winner).and_then(|o| o.controller)
                {
                    won.push((player, Some(winner)));
                }
            }
        }
        if !won.is_empty() {
            crate::effects::EffectHost::note_deeds(self, EventKind::WonFight, &won)?;
        }
        (self.play.hooks.flow.delayed).cancel_waiting_for(EventKind::WonFight);
        Ok(())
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
        self.settle_fights()?;
        self.check_state_triggers()?;
        if self.play.waiting.is_empty() && self.play.inherent.is_empty() {
            return Ok(TriggerPlacement::default());
        }
        let mut pending = std::mem::take(&mut self.play.waiting);
        for (trigger, ability) in &mut pending {
            self.settle_mode_bounds(trigger);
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
            let limit = w.limit_key(source, &t.ability_id);
            Some(crate::triggers::state_key(&limit, &t.bindings))
        };
        // The abilities whose older mode choices are forgotten. Those placed together keep theirs.
        let mut renewed = std::collections::BTreeSet::new();
        for (n, s) in placement.stacked.iter().enumerate() {
            let t = &s.trigger;
            self.report_costed_modes(t);
            if let Some(period) = t.modes.as_ref().and_then(|set| set.once_per)
                && let Some(source) = t.source
            {
                let key = self.mode_key(source, &t.ability_id, t.modes.as_ref());
                if period == fineprint_dsl::ability::ModePeriod::LastCombat
                    && !s.modes.is_empty()
                    && renewed.insert((source, key.clone()))
                {
                    self.play
                        .chosen_modes
                        .retain(|(id, ability, _), _| *id != source || *ability != key);
                    self.note_combat_choice(source, key.clone());
                }
                for &mode in &s.modes {
                    self.play.chosen_modes.insert(
                        (source, key.clone(), mode),
                        period == fineprint_dsl::ability::ModePeriod::Turn,
                    );
                }
            }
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
                let total = if script.divides_up_to(index) {
                    self.divided_total(choices, &ctx, total, targets.len() as u64)
                } else {
                    Ok(total)
                };
                let chosen = total.and_then(|total| {
                    crate::effects::choose_division(
                        self,
                        choices,
                        &ctx,
                        None,
                        t.controller,
                        total,
                        targets,
                    )
                });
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
            self.announced_targets(t.controller, id, &s.targets)?;
            if !s.modes.is_empty() {
                self.face_dilemma(t.controller)?;
            }
            if let (Some(source), Some(ability)) = (t.source, a) {
                self.begin_trigger_reveal(source, ability, id)?;
            }
            // REQ-NET-004. No view and no event tells what a sandbox command injected.
            let injected = |r: &TriggerRegistration| {
                t.source == Some(r.source) && r.ability.base.ability_id == t.ability_id
            };
            if !self.play.injected.iter().any(injected) {
                let modes = super::announced::mode_ids(t.modes.as_ref(), &s.modes);
                self.keep_announcement(id, Some(&t.ability_id), modes, Vec::new());
            }
            let announcement = self.disclose(id);
            if let Some(source) = t.source {
                self.publish(Domain::TriggerPutOnStack {
                    controller: t.controller,
                    source,
                    stack_object: id,
                    ability_id: t.ability_id.clone(),
                    announcement,
                });
            }
            self.own_trigger(t, id)?;
            self.chosen_by_chance(s)?;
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
            // CR 603.3d. It triggered all the same. The new id names nothing on the stack.
            if (removed.trigger.bindings.keys()).any(|k| k == OWN_CAUSE || k == ENTRY_CAUSE) {
                let id = self.ids.issue().map_err(|e| failure(e.to_string()))?;
                self.own_trigger(&removed.trigger, id)?;
            }
            if let Some(id) = removed.trigger.source {
                self.publish(Domain::TriggerRemoved {
                    controller: removed.trigger.controller,
                    source: id,
                    ability_id: removed.trigger.ability_id.clone(),
                    reason: crate::view::TriggerRemovedReason::NoLegalTargets,
                });
                if let Some(key) = state_key(self, &removed.trigger) {
                    self.release_state_trigger(id, &key);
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

    fn history_guard(key: &str, cmp: &str, n: i64) -> AbilityAST {
        serde_json::from_value(json!({"kind":"TRIGGERED","abilityId":"history","effect":[],
            "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"players":"ALL_PLAYERS"}},
            "interveningIf":{"pred":"COMPARE","lhs":{"MEMORY":key},"cmp":cmp,"rhs":{"LITERAL":n}}
        }))
        .unwrap()
    }

    fn checkpoint(w: &World) -> Vec<u8> {
        let mut out = vec![];
        w.play.encode(&w.permanents, &mut out);
        out
    }

    #[test]
    fn req_event_002_warp_cost_and_blessing() {
        use crate::casting::PayState;
        use crate::designations::DesignationHost;
        let (mut w, _) = world(2, 0);
        w.begin_turn(P1).unwrap();
        w.set_citys_blessing(P2);
        assert_eq!(w.condition_fact(P1, "game.hasMonarch"), Some(0));
        w.set_monarch(Some(P2));
        assert_eq!(w.condition_fact(P1, "game.hasMonarch"), Some(1));
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Player(P2),
            kind: "poison".into(),
            amount: 3,
        })
        .unwrap();
        assert_eq!(w.condition_fact(P1, "opponent.maxPoison"), Some(3));
        assert_eq!(w.condition_fact(P2, "opponent.maxPoison"), Some(0));
        assert_eq!(w.condition_fact(P1, "controller.citysBlessing"), Some(0));
        assert_eq!(w.condition_fact(P2, "controller.citysBlessing"), Some(1));
        for warped in [false, true] {
            let spell = w
                .move_card(
                    w.library(P1)[0],
                    ZoneKind::Stack,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let mut h = crate::memory::SpellHistory::default();
            if warped {
                h.costs_paid.push("warp".into());
            }
            w.record_cast(P1, spell, h);
            assert_eq!(
                w.condition_fact(P2, "turn.spellWarped"),
                Some(i64::from(warped))
            );
            w.move_card(
                spell,
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::CounterSpell,
            )
            .unwrap();
            assert_eq!(
                w.condition_fact(P2, "turn.spellWarped"),
                Some(i64::from(warped))
            );
        }
        w.begin_turn(P2).unwrap();
        assert_eq!(w.condition_fact(P2, "turn.spellWarped"), Some(0));
    }

    #[test]
    fn req_event_002_event_controller_survives_departure() {
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let object = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.permanents
            .set_controller(object, P2, w.turn_number())
            .unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"LEAVES_BATTLEFIELD","bind":{"eventController":"$eventPlayer"}}),
                None,
            ),
        );
        w.move_card(object, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let pending = w.play.waiting.pop().unwrap().0;
        assert_eq!(pending.bindings["$eventPlayer"], EventField::Player(P2));
    }

    #[test]
    fn req_event_002_departure_tracks_control_and_owner_separately() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        w.game.set_turn_number(1);
        w.permanents
            .set_controller(id, P2, w.turn_number())
            .unwrap();
        assert_eq!(w.condition_fact(P1, "controller.descended"), Some(0));
        let grave = w
            .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let mut replay = w.clone();
        for world in [&mut w, &mut replay] {
            for moved in [false, true] {
                if moved {
                    world
                        .move_card(grave, ZoneKind::Exile, None, ZoneChangeCause::Other)
                        .unwrap();
                }
                assert_eq!(
                    world.condition_fact(P1, "controller.cardLeftGraveyard"),
                    Some(i64::from(moved))
                );
                assert_eq!(
                    world.condition_fact(P2, "controller.cardLeftGraveyard"),
                    Some(0)
                );
                assert_eq!(world.condition_fact(P1, "turn.nonlandLeft"), Some(1));
                assert_eq!(world.condition_fact(P1, "controller.creatureDied"), Some(0));
                assert_eq!(world.condition_fact(P2, "controller.creatureDied"), Some(1));
                assert_eq!(world.condition_fact(P1, "controller.descended"), Some(1));
                assert_eq!(world.condition_fact(P2, "controller.descended"), Some(0));
                assert_eq!(
                    world.condition_fact(P1, "controller.permanentLeft"),
                    Some(0)
                );
                assert_eq!(
                    world.condition_fact(P2, "controller.permanentLeft"),
                    Some(1)
                );
            }
            world.game.set_turn_number(2);
            assert_eq!(world.condition_fact(P1, "controller.descended"), Some(0));
            assert_eq!(
                world.condition_fact(P2, "controller.permanentLeft"),
                Some(0)
            );
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_live_designations_and_control() {
        use crate::designations::DesignationHost;
        let (mut w, id) = world(1, 0);
        w.set_monarch(Some(P1));
        w.set_initiative(Some(P2));
        assert_eq!(w.condition_fact(P1, "controller.monarch"), Some(1));
        assert_eq!(w.condition_fact(P1, "controller.initiative"), Some(0));
        w.set_monarch(Some(P2));
        w.set_initiative(Some(P1));
        assert_eq!(w.condition_fact(P1, "controller.monarch"), Some(0));
        assert_eq!(w.condition_fact(P1, "controller.initiative"), Some(1));
        w.play
            .command
            .leaders
            .insert(w.zones.object(id).unwrap().card, P1);
        assert_eq!(
            w.condition_fact(P1, "controller.controlsOwnLeader"),
            Some(1)
        );
        assert_eq!(w.condition_fact(P1, "opponent.maxCreatures"), Some(0));
        w.permanents
            .set_controller(id, P2, w.turn_number())
            .unwrap();
        assert_eq!(
            w.condition_fact(P1, "controller.controlsOwnLeader"),
            Some(0)
        );
        assert_eq!(w.condition_fact(P2, "controller.controlsLeader"), Some(1));
        assert_eq!(
            w.condition_fact(P2, "controller.controlsOwnLeader"),
            Some(0)
        );
        assert_eq!(w.condition_fact(P1, "opponent.maxCreatures"), Some(1));
        assert_eq!(w.condition_fact(P1, "opponent.maxLands"), Some(0));
        assert_eq!(w.condition_fact(P1, "opponent.unknown"), None);
    }

    #[test]
    fn req_event_002_graveyard_trigger_rechecks_source() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        set_ability(&mut w,id,serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"in-graveyard","effect":[],"functionsIn":["GRAVEYARD"],
            "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":{"players":"ALL_PLAYERS"}},
            "interveningIf":{"pred":"COMPARE","lhs":{"COUNT":{"zones":["GRAVEYARD"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},{"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}}]}},
                "cmp":"EQ","rhs":{"LITERAL":1}}
        })).unwrap());
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
        let grave = w
            .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.phase_triggers(StepId::Upkeep);
        let entry = StackEntry {
            id: ObjectId::new(913),
            controller: P1,
            owner: P1,
            source: Some(grave),
            kind: EntryKind::Triggered(w.play.waiting.pop().unwrap().0),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        assert!(w.trigger_condition(&entry));
        w.move_card(grave, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(!w.trigger_condition(&entry));
    }

    #[test]
    fn req_event_002_designations_do_not_alias() {
        use crate::designations::{DayNight, DesignationChange, DesignationHost};
        let (mut w, id) = world(1, 0);
        set_ability(
            &mut w,
            id,
            watch(
                json!({"kind":"DESIGNATION_GAINED","filters":{"kind":"DayNight","transition":true}}),
                None,
            ),
        );
        for (from, to, n) in [
            (DayNight::Neither, DayNight::Day, 0),
            (DayNight::Day, DayNight::Night, 1),
            (DayNight::Night, DayNight::Day, 2),
        ] {
            DesignationHost::record(&mut w, DesignationChange::DayNight { from, to });
            assert_eq!(w.play.waiting.len(), n);
        }
        w.play.waiting.clear();
        set_ability(
            &mut w,
            id,
            watch(
                json!({"kind":"DESIGNATION_GAINED","subject":{"ref":"CONTROLLER"},"filters":{"kind":"RingTempted"}}),
                None,
            ),
        );
        DesignationHost::record(&mut w, DesignationChange::Monarch { from: None, to: P1 });
        for (player, n) in [(P2, 0), (P1, 1)] {
            DesignationHost::record(&mut w, DesignationChange::RingTempted { player, count: 1 });
            assert_eq!(w.play.waiting.len(), n);
        }
    }

    /// REQ-EVENT-002, REQ-CAST-001. CR 701.21a, 603.10a. Owner,
    /// controller, destination, and death are independent facts.
    #[test]
    fn req_event_002_sacrifice_history_follows_the_payer() {
        let (mut w, listener) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let query = json!({"HISTORY":{"PERMANENTS_SACRIFICED_THIS_TURN":{
            "where":{"op":"AND","conditions":[{"pred":"IS_CREATURE"},
            {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}]}
        }}});
        let condition = json!({"pred":"COMPARE","lhs":query,"cmp":"GE","rhs":{"LITERAL":1}});
        set_ability(
            &mut w,
            listener,
            watch(
                json!({"kind":"ENTERS","subject":{"pred":"IS_CARD_OR_TOKEN"}}),
                Some(condition),
            ),
        );
        let count: fineprint_dsl::expr::ValueExpressionAST = serde_json::from_value(query).unwrap();
        let mut replay = w.clone();
        for world in [&mut w, &mut replay] {
            let ctx = super::context(P1, listener);
            for (cause, destination, n) in [
                (ZoneChangeCause::Other, ZoneKind::Graveyard, 0),
                (ZoneChangeCause::Sacrifice, ZoneKind::Exile, 1),
                (ZoneChangeCause::Sacrifice, ZoneKind::Graveyard, 2),
            ] {
                let entrant = world
                    .move_card(
                        world.library(P2)[0],
                        ZoneKind::Battlefield,
                        Some(P1),
                        ZoneChangeCause::Other,
                    )
                    .unwrap();
                world.move_card(entrant, destination, None, cause).unwrap();
                assert_eq!(interp::eval_value(world, &ctx, &count).unwrap(), n);
                assert_eq!(
                    interp::eval_value(world, &super::context(P2, listener), &count).unwrap(),
                    0
                );
            }
            let mut untracked = world.clone();
            untracked.play.sacrificed.clear();
            assert_ne!(checkpoint(world), checkpoint(&untracked));
            world.play.waiting.clear();
            world.begin_turn(P2).unwrap();
            assert_eq!(interp::eval_value(world, &ctx, &count).unwrap(), 0);
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_entrant_history_preserves_control_through_reentry() {
        let (mut w, listener) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let query = json!({"HISTORY":{"PERMANENTS_ENTERED_THIS_TURN":{
            "where":{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}
        }}});
        let condition = json!({"pred":"COMPARE","lhs":query,"cmp":"GE","rhs":{"LITERAL":2}});
        set_ability(
            &mut w,
            listener,
            watch(
                json!({"kind":"ENTERS","subject":{"pred":"IS_CARD_OR_TOKEN"}}),
                Some(condition),
            ),
        );
        let count: fineprint_dsl::expr::ValueExpressionAST = serde_json::from_value(query).unwrap();
        let mut replay = w.clone();
        for world in [&mut w, &mut replay] {
            let entrant = world
                .move_card(
                    world.library(P2)[0],
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            assert!(world.play.waiting.is_empty());
            let mut untracked = world.clone();
            untracked.play.entered.clear();
            assert_ne!(checkpoint(world), checkpoint(&untracked));
            world
                .permanents
                .set_controller(entrant, P2, world.turn_number())
                .unwrap();
            let away = world
                .move_card(entrant, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            let ctx = super::context(P1, listener);
            assert_eq!(interp::eval_value(world, &ctx, &count).unwrap(), 1);
            world
                .move_card(
                    away,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            assert_eq!(interp::eval_value(world, &ctx, &count).unwrap(), 2);
            assert_eq!(world.play.waiting.len(), 1);
            assert_eq!(
                interp::eval_value(world, &super::context(P2, listener), &count).unwrap(),
                0
            );
            world.play.waiting.clear();
            world.begin_turn(P2).unwrap();
            assert_eq!(interp::eval_value(world, &ctx, &count).unwrap(), 0);
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_first_target_tracks_actor_and_incarnation() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let by = ObjectId::new(900);
        let before = checkpoint(&w);
        w.targeted(P1, by, source).unwrap();
        assert_eq!(before, checkpoint(&w));
        let second = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"BECAME_TARGET","batch":"ONE_OR_MORE","subject":{"pred":"IS_CREATURE"},
          "filters":{"byController":{"pred":"SAME_AS","ref":"CONTROLLER"},"firstByController":true}}),
                None,
            ),
        );
        let mut replay = w.clone();
        for world in [&mut w, &mut replay] {
            let before = checkpoint(world);
            world.targeted(P2, by, second).unwrap();
            assert_ne!(before, checkpoint(world));
            assert!(world.play.waiting.is_empty());
            world
                .announced_targets(
                    P1,
                    by,
                    &[
                        vec![ChoiceTarget::Object(source), ChoiceTarget::Object(second)],
                        vec![ChoiceTarget::Object(source)],
                    ],
                )
                .unwrap();
            assert_eq!(world.play.waiting.len(), 1);
            world.play.waiting.clear();
            world.targeted(P1, by, second).unwrap();
            assert!(world.play.waiting.is_empty());
            let away = world
                .move_card(second, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            let again = world
                .move_card(
                    away,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            world.targeted(P1, by, again).unwrap();
            assert_eq!(world.play.waiting.len(), 1);
            world.play.waiting.clear();
            world.begin_turn(P2).unwrap();
            assert!(world.play.targeted_by.is_empty());
            world.targeted(P1, by, source).unwrap();
            assert_eq!(world.play.waiting.len(), 1);
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_attack_player_history() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        let declaration = BTreeMap::from([(id, crate::permanent::AttackTarget::Player(P2))]);
        let before = checkpoint(&w);
        w.record_attacked(&declaration);
        assert_eq!(checkpoint(&w), before);
        set_ability(
            &mut w,
            id,
            history_guard("turn.controllerAttacked", "EQ", 1),
        );
        w.phase_triggers(StepId::End);
        assert!(w.play.waiting.is_empty());
        let mut replay = w.clone();
        let before = checkpoint(&w);
        for world in [&mut w, &mut replay] {
            world.record_attacked(&declaration);
            assert_ne!(checkpoint(world), before);
            world.phase_triggers(StepId::End);
            let pending = world.play.waiting.pop().unwrap().0;
            world
                .permanents
                .set_controller(id, P2, world.turn_number())
                .unwrap();
            let entry = StackEntry {
                id: ObjectId::new(912),
                controller: P1,
                owner: P1,
                source: Some(id),
                kind: EntryKind::Triggered(pending),
                targets: vec![],
                has_intervening_if: true,
                instructions: vec![],
            };
            assert!(world.trigger_condition(&entry));
            assert!(!world.attacked_this_turn(P2));
            world.phase_triggers(StepId::End);
            assert!(world.play.waiting.is_empty());
            world.begin_turn(P2).unwrap();
            assert!(!world.trigger_condition(&entry));
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_last_turn_max_casts() {
        let (mut w, id) = world(1, 0);
        let spell = w.object(id).unwrap();
        set_ability(&mut w, id, history_guard("turn.lastMaxSpells", "GE", 2));
        for (casters, expected) in [(vec![P1, P2], 1), (vec![P2, P2], 2), (vec![], 0)] {
            for caster in casters {
                w.play.cast.push((caster, spell.clone()));
            }
            w.begin_turn(P1).unwrap();
            assert_eq!(w.last_turn_max_spells(), expected);
            assert!(w.play.cast.is_empty());
            let mut untracked = w.clone();
            untracked.play.track_previous_casts = false;
            assert_eq!(checkpoint(&w) != checkpoint(&untracked), expected != 0);
            w.phase_triggers(StepId::End);
            assert_eq!(w.play.waiting.len(), usize::from(expected >= 2));
            w.play.waiting.clear();
        }
        set_ability(&mut w, id, history_guard("turn.lastMaxSpells", "EQ", 0));
        w.phase_triggers(StepId::End);
        assert_eq!(w.play.waiting.len(), 1);
    }

    #[test]
    fn req_event_002_phase_limit_and_condition() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            id,
            serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":"watchStep","effect":[],
                "trigger":{"mode":"PHASE_STEP","step":"END","whose":{"ref":"CONTROLLER"}},
                "interveningIf":{"pred":"TAPPED"},"limit":{"perTurn":1}
            }))
            .unwrap(),
        );
        w.execute_one(GameEvent::Untap { object: id }).unwrap();
        w.phase_triggers(StepId::End);
        assert!(w.play.waiting.is_empty());
        w.execute_one(GameEvent::Tap { object: id }).unwrap();
        w.phase_triggers(StepId::End);
        w.phase_triggers(StepId::End);
        assert_eq!(w.play.waiting.len(), 1);
        w.game.set_turn_number(w.turn_number() + 1);
        w.phase_triggers(StepId::End);
        assert_eq!(w.play.waiting.len(), 2);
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

    fn watch(event: serde_json::Value, condition: Option<serde_json::Value>) -> AbilityAST {
        let mut a = json!({"kind":"TRIGGERED","abilityId":"record","trigger":{"mode":"EVENT","event":event},
            "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]});
        if let Some(test) = condition {
            a["interveningIf"] = test;
        }
        serde_json::from_value(a).unwrap()
    }

    #[test]
    fn req_event_002_self_discard_requires_its_own_post_event_source() {
        for dest in [ZoneKind::Graveyard, ZoneKind::Exile] {
            let (mut w, _) = world(0, 2);
            let hand = GameStartHost::hand(&w, P1);
            let AbilityAST::Triggered(mut trigger) =
                watch(json!({"kind":"DISCARDED","subject":{"ref":"SELF"}}), None)
            else {
                unreachable!();
            };
            trigger.base.functions_in = Some(vec![Zone::Graveyard, Zone::Exile]);
            set_ability(&mut w, hand[0], AbilityAST::Triggered(trigger));
            let new = w
                .move_card(hand[0], dest, None, ZoneChangeCause::Discard)
                .unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting.pop().unwrap().0.source, Some(new));
            w.move_card(hand[1], dest, None, ZoneChangeCause::Discard)
                .unwrap();
            assert!(w.play.waiting.is_empty());
        }
    }

    #[test]
    fn req_event_002_discard_cause_is_not_the_owner_or_cost_payer() {
        for actor in [None, Some(P1), Some(P2)] {
            let (mut w, source) = world(1, 1);
            set_ability(
                &mut w,
                source,
                watch(
                    json!({"kind":"DISCARDED","subject":{"ref":"CONTROLLER"},
                "filters":{"causedBy":{"pred":"SAME_AS","ref":"EACH_OPPONENT"}},"bind":{"causedBy":"$by"}}),
                    None,
                ),
            );
            if let Some(player) = actor {
                let reference = if player == P1 {
                    "CONTROLLER"
                } else {
                    "EACH_OPPONENT"
                };
                let discard = serde_json::from_value(
                    json!({"op":"DISCARD","player":{"ref":reference},"count":{"LITERAL":1}}),
                )
                .unwrap();
                w.instruction(
                    &mut ChoiceContext::auto_default(),
                    &context(player, source),
                    &discard,
                )
                .unwrap();
            } else {
                let card = GameStartHost::hand(&w, P1)[0];
                w.move_card(card, ZoneKind::Graveyard, None, ZoneChangeCause::Discard)
                    .unwrap();
            }
            assert!(GameStartHost::hand(&w, P1).is_empty());
            assert_eq!(w.play.waiting.len(), usize::from(actor == Some(P2)));
            if let Some((pending, _)) = w.play.waiting.first() {
                assert_eq!(pending.bindings["$by"], EventField::Player(P2));
            }
            assert!(w.play.hooks.discard_actor.is_none());
        }
    }

    #[test]
    fn req_event_002_controller_turn_guards_use_detection_view() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"ENTERS","subject":{"pred":"IS_CREATURE"},"filters":{"duringControllerTurn":true}}),
                None,
            ),
        );
        let registered = |w: &World| {
            Views {
                before: w,
                after: w,
            }
            .registrations(StateView::PostEvent)
            .iter()
            .any(|r| r.source == source)
        };
        assert!(registered(&w));
        w.permanents
            .set_controller(source, P2, w.turn_number())
            .unwrap();
        assert!(!registered(&w));
        w.begin_turn(P2).unwrap();
        assert!(registered(&w));
    }

    #[test]
    fn req_event_002_phase_guards_check_both_main_phases() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","filters":{"duringPhase":"MAIN","duringControllerTurn":true}}),
                None,
            ),
        );
        for phase in [Phase::PrecombatMain, Phase::Combat, Phase::PostcombatMain] {
            w.begin_phase(phase).unwrap();
            let active = Views {
                before: &w,
                after: &w,
            }
            .registrations(StateView::PostEvent)
            .into_iter()
            .any(|r| r.source == source);
            assert_eq!(active, phase != Phase::Combat);
        }
    }

    #[test]
    fn req_event_002_linked_choice_uses_source_incarnation() {
        use crate::memory::ChoiceValue;
        let (mut w, source) = world(2, 0);
        let object = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let card = w.zones.object(object).unwrap().card;
        let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
        face.card_types = vec!["Creature".into()];
        face.subtypes = vec!["Elf".into()];
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"ENTERS","subject":{"pred":"IS_CREATURE"},"filters":{"ofChoice":"chosenType"}}),
                None,
            ),
        );
        let matched = |w: &World| {
            let view = Views {
                before: w,
                after: w,
            };
            let v = StateView::PostEvent;
            view.registrations(v).into_iter().any(|r| {
                if r.source != source {
                    return false;
                }
                let Trigger::Event(matcher) = &r.ability.trigger else {
                    return false;
                };
                let Some(fineprint_dsl::ability::EventSubject::Object(test)) = &matcher.subject
                else {
                    return false;
                };
                view.object_matches(v, &r, object, test)
            })
        };
        for (id, chosen, expected) in [
            (object, "Elf", false),
            (source, "Bird", false),
            (source, "Elf", true),
        ] {
            w.memories
                .get_mut_or_default(id)
                .set_persistent_choice("chosenType", ChoiceValue::CreatureType(chosen.into()));
            assert_eq!(matched(&w), expected);
        }
    }

    #[test]
    fn req_event_002_enchanted_controller_uses_current_control() {
        use crate::permanent::AttachTarget;
        let (mut w, aura) = world(1, 0);
        w.begin_turn(P1).unwrap();
        let host = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        set_ability(&mut w,aura,serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"upkeep","effect":[{"op":"DRAW","player":{"ref":"THAT_PLAYER"},"count":{"LITERAL":1}},
                {"op":"TAP_OR_UNTAP","objects":{"ref":"BOUND","var":"$stepEnchanted"},"action":"UNTAP"}],
            "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":{"ref":"CONTROLLER_OF","of":{"ref":"ENCHANTED"}}}
        })).unwrap());
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
        w.permanents
            .attach(aura, AttachTarget::Permanent(host))
            .unwrap();
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
        w.permanents
            .set_controller(host, P1, w.turn_number())
            .unwrap();
        w.phase_triggers(StepId::Upkeep);
        let entry = w.play.waiting.pop().unwrap().0;
        w.permanents
            .set_controller(host, P2, w.turn_number())
            .unwrap();
        assert_eq!(entry.bindings[STEP_PLAYER], EventField::Player(P1));
        assert_eq!(entry.bindings["$stepEnchanted"], EventField::Object(host));
        w.phase_triggers(StepId::Upkeep);
        assert!(w.play.waiting.is_empty());
    }

    #[test]
    fn req_event_002_door_identity_and_full_unlock() {
        use crate::objects::SplitHalf;
        use fineprint_dsl::card::{FaceKind, LayoutBehavior};
        let (mut w, id) = world(0, 0);
        let card = w.zones.object(id).unwrap().card;
        let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
        def.layout = LayoutBehavior::Room;
        def.faces.push(def.faces[0].clone());
        for (face, half, label) in [
            (0, FaceKind::LeftHalf, "UNLOCK_LEFT"),
            (1, FaceKind::RightHalf, "UNLOCK_RIGHT"),
        ] {
            let f = &mut def.faces[face];
            f.face_kind = half;
            f.name = format!("door{face}");
            f.card_types = vec!["Enchantment".into()];
            f.subtypes = vec!["Room".into()];
            f.abilities = vec![serde_json::from_value(json!({
                "kind":"TRIGGERED","abilityId":label,"effect":[],
                "trigger":{"mode":"EVENT","event":{"kind":"DESIGNATION_GAINED","subject":{"ref":"SELF"},"filters":{"kind":label}}}
            })).unwrap()];
        }
        def.faces[0].abilities.push(watch(json!({"kind":"DESIGNATION_GAINED",
            "subject":{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},"filters":{"kind":"FULLY_UNLOCKED"}}),None));
        for (a, b, first, second) in [
            (
                SplitHalf::Left,
                SplitHalf::Right,
                "UNLOCK_LEFT",
                "UNLOCK_RIGHT",
            ),
            (
                SplitHalf::Right,
                SplitHalf::Left,
                "UNLOCK_RIGHT",
                "UNLOCK_LEFT",
            ),
        ] {
            let mut play = w.clone();
            play.unlock_door(id, a).unwrap();
            assert_eq!(play.play.waiting.len(), 1);
            assert_eq!(play.play.waiting.pop().unwrap().0.ability_id, first);
            play.unlock_door(id, b).unwrap();
            assert_eq!(play.play.waiting.len(), 2);
            let keys = play
                .play
                .waiting
                .iter()
                .map(|(t, _)| t.ability_id.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(keys, std::collections::BTreeSet::from([second, "record"]));
        }
    }

    /// REQ-EVENT-002. CR 701.23, 701.24. A search and shuffle remain
    /// distinct even without search results and without any cards.
    #[test]
    fn req_event_002_library_events_only_expose_actor_and_owner() {
        use crate::effects::EffectHost;
        for (kind, filters) in [
            ("SEARCHED_LIBRARY", json!({"ownLibrary":true})),
            ("SHUFFLED", json!({})),
        ] {
            let (mut w, source) = world(0, 0);
            w.begin_turn(P1).unwrap();
            set_ability(
                &mut w,
                source,
                watch(
                    json!({"kind":kind,"subject":{"ref":"CONTROLLER"},
                "filters":filters,"bind":{"player":"$who"}}),
                    None,
                ),
            );
            w.searched_library(P1, P2).unwrap();
            w.shuffle_library(P2).unwrap();
            assert!(w.play.waiting.is_empty());
            let search =
                serde_json::from_value(json!({"op":"SEARCH_LIBRARY","player":{"ref":"CONTROLLER"},
                "selector":{"zones":["LIBRARY"],"pred":"IS_CREATURE"},
                "count":{"LITERAL":1},"toZone":"LIBRARY","position":"TOP","shuffleFirst":true}))
                .unwrap();
            w.instruction(
                &mut ChoiceContext::auto_default(),
                &context(P1, source),
                &search,
            )
            .unwrap();
            assert_eq!(w.play.waiting.len(), 1, "{kind}");
            let pending = &w.play.waiting[0].0;
            assert_eq!(pending.bindings["$who"], EventField::Player(P1));
            assert!(
                !pending
                    .bindings
                    .values()
                    .any(|value| matches!(value, EventField::Object(_)))
            );
        }
    }

    /// REQ-EVENT-002. CR 111.2, 603.2c.
    #[test]
    fn req_event_002_first_token_batch_belongs_to_its_creator() {
        let (mut w, source) = world(1, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"TOKEN_CREATED",
            "batch":"ONE_OR_MORE","batchBy":"PLAYER",
            "subject":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},
            "filters":{"player":{"pred":"SAME_AS","ref":"CONTROLLER"},"firstCreationThisTurn":true}}),
                None,
            ),
        );
        let make = serde_json::from_value(
            json!({"op":"CREATE_TOKEN","count":{"LITERAL":2},"inline":{"cardTypes":["Artifact"]}}),
        )
        .unwrap();
        let mut choices = ChoiceContext::auto_default();
        for (player, expected) in [(P2, 0), (P1, 1), (P1, 1)] {
            w.instruction(&mut choices, &context(player, source), &make)
                .unwrap();
            assert_eq!(w.play.waiting.len(), expected);
        }
        w.begin_turn(P2).unwrap();
        w.instruction(&mut choices, &context(P1, source), &make)
            .unwrap();
        assert_eq!(w.play.waiting.len(), 2);
    }

    /// REQ-EVENT-002. CR 309, 701.34. Repeated completed actions
    /// are separate events even when no state attribute changes.
    #[test]
    fn req_event_002_completed_actions_do_not_require_a_state_delta() {
        use crate::designations::{DesignationChange, DesignationHost};
        let (mut w, source) = world(0, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DUNGEON_COMPLETED","subject":{"ref":"CONTROLLER"}}),
                None,
            ),
        );
        for player in [P1, P2, P1] {
            w.record(DesignationChange::DungeonCompleted {
                player,
                dungeon: "trial".into(),
            });
        }
        assert_eq!(w.play.waiting.len(), 2);
        let (mut w, source) = world(0, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"PROLIFERATED","subject":{"ref":"CONTROLLER"}}),
                None,
            ),
        );
        let action = fineprint_dsl::effect::Instruction::Proliferate { choice: None };
        for player in [P1, P2, P1] {
            w.instruction(
                &mut ChoiceContext::auto_default(),
                &context(player, source),
                &action,
            )
            .unwrap();
        }
        assert_eq!(w.play.waiting.len(), 2);
    }

    /// REQ-CAST-002, REQ-EVENT-002. CR 305.2.
    #[test]
    fn req_event_002_playing_land_is_a_special_action() {
        for (kind, filters) in [
            (
                "SPECIAL_ACTION_TAKEN",
                json!({"kind":"PLAY_LAND","fromCasterHand":true,"from":"HAND"}),
            ),
            ("CARD_PLAYED", json!({"fromCasterHand":true,"from":"HAND"})),
        ] {
            played_land_checks(kind, filters);
        }
    }
    fn played_land_checks(kind: &str, filters: serde_json::Value) {
        let (mut w, source) = world(2, 1);
        let land = w.zones.contents(ZoneId::Hand(P1))[0];
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":kind,"subject":{"ref":"CONTROLLER"},"filters":filters,"bind":{"object":"$played"}}),
                None,
            ),
        );
        let mut direct = w.clone();
        assert!(
            World::put_onto_battlefield(&mut direct, &mut ChoiceContext::auto_default(), P1, land)
                .unwrap()
        );
        assert!(direct.play.waiting.is_empty());
        let card = w.zones.object(land).unwrap().card;
        w.perform(
            P1,
            &crate::choice::ChoiceResponse::PlayLand {
                object: land,
                face_index: 0,
            },
            &mut ChoiceContext::auto_default(),
        )
        .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        let new = w.zones.object_of_card(card).unwrap();
        assert_ne!(new, land);
        assert_eq!(
            w.play.waiting[0].0.bindings.get("$played"),
            Some(&EventField::Object(new))
        );
    }

    #[test]
    fn req_event_002_only_target_counts_unique_recipients_across_slots() {
        use crate::casting::Proposal;
        use fineprint_dsl::ability::EventKind;
        let (mut w, field) = world(0, 1);
        let spell = w.zones.contents(ZoneId::Hand(P1))[0];
        let mut fields = |targets| {
            w.play.proposals.insert(
                spell,
                Proposal {
                    targets,
                    ..Proposal::default()
                },
            );
            let mut event = TriggerEvent::new(vec![EventKind::Cast]);
            w.announcement_fields(&mut event, spell);
            event.fields
        };
        let player = ChoiceTarget::Player(P2);
        let object = ChoiceTarget::Object(field);
        assert_eq!(
            fields(vec![vec![player], vec![player]])["onlyTarget"],
            EventField::Player(P2)
        );
        assert_eq!(
            fields(vec![vec![object]])["onlyTarget"],
            EventField::Object(field)
        );
        assert!(!fields(vec![vec![object], vec![player]]).contains_key("onlyTarget"));
        let hand = ChoiceTarget::Object(spell);
        let hidden = fields(vec![vec![hand], vec![player]]);
        assert!(!hidden.contains_key("onlyTarget"));
        assert!(!hidden.contains_key("announced.0"));
        assert_eq!(hidden["announced.1"], EventField::Player(P2));
    }

    #[test]
    fn req_event_002_activation_charges_match_only_the_ability_being_paid() {
        use super::super::undefined_x_tests::{Match, card, gain, tap};
        use crate::choice::ChoiceResponse as R;
        let sensor = card(
            "test.sensor",
            "Artifact",
            "{0}",
            json!([
                {"kind":"TRIGGERED","abilityId":"life","trigger":{"mode":"EVENT",
                 "event":{"kind":"ACTIVATED","subject":{"ref":"CONTROLLER"},
                 "filters":{"lifePaid":true,"manaAbility":false},"bind":{"amount":"$eventAmount"}}},
                 "effect":[gain(json!({"MEMORY":"event.amount"}))]},
                {"kind":"TRIGGERED","abilityId":"sacrificed","trigger":{"mode":"EVENT",
                 "event":{"kind":"ACTIVATED","subject":{"ref":"CONTROLLER"},
                 "filters":{"sacrificed":true,"manaAbility":false}}},
                 "effect":[gain(json!({"LITERAL":5}))]}
            ]),
        );
        let mut paid = tap("paid", None, json!([gain(json!({"LITERAL":1}))]));
        paid["cost"] = json!([
            {"cost":"PAY_LIFE","amount":{"LITERAL":3}},
            {"cost":"SACRIFICE","selector":{"ref":"SELF"},"count":{"LITERAL":1}}
        ]);
        let a = card("test.charged", "Artifact", "{0}", json!([paid]));
        let b = card(
            "test.ordinary",
            "Artifact",
            "{0}",
            json!([tap("other", None, json!([gain(json!({"LITERAL":1}))]))]),
        );
        let run = || {
            let mut m = Match::with_policy(&[sensor.clone(), a.clone(), b.clone()], false);
            for name in ["test.sensor", "test.charged", "test.ordinary"] {
                m.cast(name);
                assert!(m.until_x().is_none());
            }
            m.activate("test.charged");
            m.finish(&R::Yes);
            assert_eq!(m.life(P1), 26);
            m.activate("test.ordinary");
            m.finish(&R::Yes);
            assert_eq!(m.life(P1), 27);
            m.hash()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn req_event_002_activation_event_kinds_through_api() {
        use super::super::undefined_x_tests::{Match, card, gain, tap};
        use crate::choice::ChoiceResponse as R;
        let mut mana = tap(
            "produce",
            None,
            json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]),
        );
        mana["isManaAbility"] = json!(true);
        let trigger = |name: &str, is_mana: bool, n: i64| {
            json!({
            "kind":"TRIGGERED","abilityId":name,"trigger":{"mode":"EVENT","event":{"kind":"ACTIVATED",
            "subject":{"ref":"CONTROLLER"},"filters":{"sourceArtifact":true,"sourcePermanent":true,"activatorControlsSource":true,"manaAbility":is_mana,"loyalty":false}}},
            "effect":[gain(json!({"LITERAL":n}))]})
        };
        let watcher = card(
            "test.sensor",
            "Artifact",
            "{0}",
            json!([
                mana,
                trigger("immediate", true, 2),
                trigger("stack", false, 4),
                {"kind":"TRIGGERED","abilityId":"watch","trigger":{"mode":"EVENT",
                    "event":{"kind":"ACTIVATED","subject":{"ref":"CONTROLLER"},"filters":{"exhaust":true}}},
                    "effect":[gain(json!({"LITERAL":8}))]},
                {"kind":"TRIGGERED","abilityId":"duplicate","trigger":{"mode":"EVENT",
                    "event":{"kind":"ACTIVATED","subject":{"ref":"CONTROLLER"},"filters":{"manaAbility":false},
                    "bind":{"stackAbility":"$triggerSubject"}}},
                    "effect":[{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"BOUND","var":"$triggerSubject"}}]}
            ]),
        );
        let mut action = tap("use", None, json!([gain(json!({"LITERAL":1}))]));
        action["abilityWord"] = json!("Exhaust");
        let device = card("test.device", "Artifact", "{0}", json!([action]));
        let run = || {
            let mut m = Match::with_policy(&[watcher.clone(), device.clone()], false);
            for name in ["test.sensor", "test.device"] {
                m.cast(name);
                assert!(m.until_x().is_none());
            }
            m.activate("test.sensor");
            m.finish(&R::Yes);
            assert_eq!(m.life(P1), 22);
            m.activate("test.device");
            m.finish(&R::Yes);
            // The copy is not an activation and resolves independently.
            assert_eq!(m.life(P1), 36);
            m.hash()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn req_event_002_tapping_for_mana_is_not_spell_production() {
        use super::super::undefined_x_tests::{Match, card, gain, spell, tap};
        use crate::choice::ChoiceResponse as R;
        let mana = json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,"params":{"mana":"{G}"}}]);
        let mut activation = tap("yield", None, mana.clone());
        activation["isManaAbility"] = json!(true);
        let watcher = card(
            "test.monitor",
            "Artifact",
            "{0}",
            json!([
                activation,
                {"kind":"TRIGGERED","abilityId":"notice","trigger":{"mode":"EVENT",
                    "event":{"kind":"ACTIVATED","filters":{"tappedForMana":true},
                        "subject":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}},
                    "effect":[gain(json!({"LITERAL":4}))]}
            ]),
        );
        let device = card(
            "test.tap",
            "Artifact",
            "{0}",
            json!([tap("ordinary", None, json!([gain(json!({"LITERAL":1}))]))]),
        );
        let run = || {
            let mut m = Match::with_policy(
                &[watcher.clone(), device.clone(), spell(mana.clone())],
                false,
            );
            for name in ["test.monitor", "test.tap", "test.spell"] {
                m.cast(name);
                assert!(m.until_x().is_none());
            }
            assert_eq!(m.life(P1), 20);
            m.activate("test.tap");
            m.finish(&R::Yes);
            assert_eq!(m.life(P1), 21);
            m.activate("test.monitor");
            m.finish(&R::Yes);
            assert_eq!(m.life(P1), 25);
            m.hash()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn req_event_002_paid_targeted_cast_through_api() {
        use super::super::undefined_x_tests::{Match, card, gain, tap};
        use crate::choice::{ChoicePayload, ChoiceResponse as R};
        let make_trigger = |id: &str, event: serde_json::Value, n: i64| {
            json!({
                "kind":"TRIGGERED","abilityId":id,"trigger":{"mode":"EVENT","event":event},
                "effect":[gain(json!({"LITERAL":n}))]
            })
        };
        let mut mana = tap(
            "make",
            None,
            json!([{"op":"NATIVE_EFFECT","id":"native.mana.add","version":1,
            "params":{"mana":"{G}{G}{G}{G}"}}]),
        );
        mana["isManaAbility"] = json!(true);
        let watcher = card(
            "test.watcher",
            "Artifact",
            "{0}",
            json!([
                mana,
                make_trigger(
                    "aim",
                    json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
                "filters":{"targets":{"pred":"SAME_AS","ref":"SELF"}}}),
                    1
                ),
                make_trigger(
                    "crime",
                    json!({"kind":"CRIME_COMMITTED","subject":{"ref":"CONTROLLER"}}),
                    2
                ),
                make_trigger(
                    "either",
                    json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
                    "filters":{"announcedTarget":{"op":"OR","conditions":[
                        {"pred":"SAME_AS","ref":"EACH_OPPONENT"},{"pred":"SAME_AS","ref":"SELF"}]}}}),
                    8
                ),
                make_trigger(
                    "sole",
                    json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
                    "filters":{"onlyTarget":{"pred":"IS_PLAYER"}}}),
                    16
                ),
                make_trigger(
                    "paid",
                    json!({"kind":"MANA_EXPENDED","subject":{"ref":"CONTROLLER"},
                "filters":{"threshold":3}}),
                    4
                )
            ]),
        );
        let aimed = card(
            "test.aimed",
            "Sorcery",
            "{4}",
            json!([{"kind":"SPELL","abilityId":"aimed",
                "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}},
                    {"slot":1,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}],
                "effect":[{"op":"TAP_OR_UNTAP","action":"UNTAP","objects":{"ref":"TARGET","slot":0}},
                    {"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":1},"amount":{"LITERAL":1}}]
            }]),
        );
        let run = || {
            let mut m = Match::with_policy(&[watcher.clone(), aimed.clone()], false);
            m.cast("test.watcher");
            assert!(m.until_x().is_none());
            m.activate("test.watcher");
            m.cast("test.aimed");
            for _ in 0..20 {
                if let ChoicePayload::ChooseTargets { slots, .. } = m.question().payload {
                    assert_eq!(slots.len(), 2);
                    m.answer(R::SelectTargets {
                        targets: vec![vec![slots[0].legal[0]], vec![ChoiceTarget::Player(P2)]],
                    });
                    break;
                }
                m.default();
            }
            m.finish(&R::Yes);
            // Both targets match "either", generating a single trigger.
            assert_eq!((m.life(P1), m.life(P2)), (35, 21));
            m.hash()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn req_event_002_targeted_trigger_through_api() {
        use super::super::undefined_x_tests::{Match, card, enters, gain};
        use crate::choice::{ChoicePayload, ChoiceResponse as R};
        let target = enters(
            Some(json!([
                {"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}},
                {"slot":1,"min":1,"max":1,"selector":{"pred":"IS_PLAYER"}}
            ])),
            json!([{"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}},
            {"op":"GAIN_LIFE","player":{"ref":"TARGET","slot":1},"amount":{"LITERAL":1}}]),
        );
        let card = card(
            "test.watch",
            "Creature",
            "{0}",
            json!([target,
                {"kind":"TRIGGERED","abilityId":"targeted","trigger":{"mode":"EVENT","event":{"kind":"BECAME_TARGET","subject":{"ref":"SELF"}}},"effect":[gain(json!({"LITERAL":2}))]},
                {"kind":"TRIGGERED","abilityId":"crime","trigger":{"mode":"EVENT","event":{"kind":"CRIME_COMMITTED","subject":{"ref":"CONTROLLER"}}},"effect":[gain(json!({"LITERAL":4}))]}
            ]),
        );
        let mut m = Match::with_policy(&[card], false);
        m.cast("test.watch");
        for _ in 0..20 {
            if let ChoicePayload::ChooseTargets { slots, .. } = m.question().payload {
                m.answer(R::SelectTargets {
                    targets: vec![vec![slots[0].legal[0]], vec![ChoiceTarget::Player(P2)]],
                });
                break;
            }
            m.default();
        }
        m.finish(&R::Yes);
        assert_eq!((m.life(P1), m.life(P2)), (26, 21));
    }

    /// REQ-EVENT-002, REQ-LAYER-005. CR 700.13. The crime is
    /// committed on announcement and recorded only by interested matches.
    #[test]
    fn req_event_002_crime_guard_remembers_once_and_expires() {
        use crate::turn::TurnHost;
        let (mut w, id) = world(1, 0);
        w.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .unwrap();
        w.begin_turn(P1).unwrap();
        let crime = [vec![ChoiceTarget::Player(P2)]];
        w.check_crime(P1, &crime).unwrap();
        assert!(w.play.crimes.is_empty());
        set_ability(&mut w,id,serde_json::from_value(json!({
            "kind":"STATIC","abilityId":"test.crime",
            "condition":{"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"controller.crimeThisTurn"},"rhs":{"LITERAL":1}},
            "effects":[{"type":"CHAR","layer":"7c","affected":{"ref":"SELF"},
                "modification":{"op":"MODIFY_PT","power":2,"toughness":2}}]
        })).unwrap());
        w.rebuild_statics().unwrap();
        w.check_crime(P1, &[vec![ChoiceTarget::Player(P1)]])
            .unwrap();
        assert!(w.play.crimes.is_empty());
        for _ in 0..2 {
            w.check_crime(P1, &crime).unwrap();
            assert_eq!(w.play.crimes.iter().copied().collect::<Vec<_>>(), vec![P1]);
        }
        w.begin_turn(P2).unwrap();
        assert!(w.play.crimes.is_empty());
    }

    #[test]
    fn req_event_002_crime_once_and_expenditure_crossing() {
        use crate::casting::PayState;
        let (mut w, id) = world(4, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            id,
            watch(
                json!({"kind":"CRIME_COMMITTED","subject":{"ref":"CONTROLLER"}}),
                None,
            ),
        );
        let grave = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.check_crime(
            P1,
            &[vec![ChoiceTarget::Player(P1), ChoiceTarget::Object(id)]],
        )
        .unwrap();
        assert!(w.play.waiting.is_empty());
        w.check_crime(
            P1,
            &[
                vec![ChoiceTarget::Player(P2)],
                vec![ChoiceTarget::Object(grave)],
            ],
        )
        .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        w.play.waiting.clear();
        set_ability(
            &mut w,
            id,
            watch(
                json!({"kind":"MANA_EXPENDED","subject":{"ref":"CONTROLLER"},"filters":{"threshold":4}}),
                None,
            ),
        );
        for (p, paid, expected) in [(P1, 2, 0), (P2, 4, 0), (P1, 3, 1), (P1, 1, 0)] {
            let spell = w
                .move_card(
                    w.library(p)[0],
                    ZoneKind::Stack,
                    Some(p),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let mut history = crate::memory::SpellHistory::default();
            history.mana_spent.insert(("G".into(), "land".into()), paid);
            w.record_cast(p, spell, history);
            w.queue_cast_triggers(p, spell);
            assert_eq!(w.play.waiting.len(), expected);
            w.play.waiting.clear();
            w.move_card(
                spell,
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::CounterSpell,
            )
            .unwrap();
        }
    }

    // REQ-DSL-003. CR 506.4c, 508.5, 508.7a. The same attacker
    // can have a new destination while the trigger is on the stack.
    #[test]
    fn req_dsl_003_blocked_status_outlives_assignments() {
        use crate::permanent::{AttackState, AttackTarget};
        let (mut w, attacker) = world(2, 0);
        let blocker = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let candidates = |world: &World, source, filter: serde_json::Value| {
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(source);
            let ask = serde_json::from_value(filter).unwrap();
            crate::effects::subject_parts(world, &ctx, &ask).unwrap().1
        };
        let blocks = json!({"pred":"BLOCKS","ref":"SELF","zones":["BATTLEFIELD"]});
        let blocked_by = json!({"pred":"BLOCKED_BY","ref":"SELF","zones":["BATTLEFIELD"]});
        let blocked = json!({"pred":"BLOCKED","zones":["BATTLEFIELD"]});
        w.permanents
            .set_attack(
                attacker,
                AttackState::Attacking(Some(AttackTarget::Player(P2))),
            )
            .unwrap();
        assert!(candidates(&w, attacker, blocked.clone()).is_empty());
        let unblocked = json!({"pred":"UNBLOCKED","zones":["BATTLEFIELD"]});
        assert!(candidates(&w, attacker, unblocked.clone()).is_empty());
        let canonical = |p: &crate::permanent::Permanents| {
            use fineprint_base::encode::CanonicalEncode;
            let mut bytes = vec![];
            p.encode_canonical(&mut bytes);
            bytes
        };
        let before = canonical(&w.permanents);
        w.permanents.set_blocked(attacker, false).unwrap();
        assert_ne!(canonical(&w.permanents), before);
        assert_eq!(candidates(&w, attacker, unblocked.clone()), vec![attacker]);
        w.permanents.set_blocking(blocker, &[attacker]).unwrap();
        w.permanents.set_blocked(attacker, true).unwrap();
        assert_eq!(candidates(&w, attacker, blocks.clone()), vec![blocker]);
        assert_eq!(candidates(&w, blocker, blocked_by.clone()), vec![attacker]);
        assert!(candidates(&w, attacker, blocked_by.clone()).is_empty());
        w.move_card(blocker, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(candidates(&w, attacker, blocks).is_empty());
        assert!(candidates(&w, blocker, blocked_by).is_empty());
        assert_eq!(candidates(&w, attacker, blocked), vec![attacker]);
        assert!(candidates(&w, attacker, unblocked.clone()).is_empty());
        w.permanents.set_blocked(attacker, false).unwrap();
        w.permanents.remove_from_combat(attacker).unwrap();
        assert!(candidates(&w, attacker, unblocked).is_empty());
    }

    #[test]
    fn req_dsl_003_attack_target_of_tracks_reselection() {
        use crate::permanent::{AttackState, AttackTarget};
        let (mut w, attacker) = world(2, 0);
        let mut enter = |name: &str| {
            let obj = w.library(P2)[0];
            let card = w.zones.object(obj).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
                vec![name.into()];
            w.move_card(obj, ZoneKind::Battlefield, Some(P2), ZoneChangeCause::Other)
                .unwrap()
        };
        let luminary = enter("Luminary");
        let battle = enter("Battle");
        let mut ctx = EvalContext::new(P1);
        ctx.bindings
            .insert("$who".into(), vec![Referent::Object(attacker)]);
        let ask=serde_json::from_value(json!({"op":"AND","conditions":[
            {"pred":"SAME_AS","ref":"ATTACK_TARGET_OF","of":{"ref":"BOUND","var":"$who"}},
            {"op":"OR","conditions":[{"pred":"IS_PLAYER"},{"pred":"HAS_CARD_TYPE","value":{"name":"Luminary"}}]}
        ]})).unwrap();
        let recipients = |world: &World| crate::effects::subject_parts(world, &ctx, &ask).unwrap();
        w.permanents
            .set_attack(
                attacker,
                AttackState::Attacking(Some(AttackTarget::Player(P2))),
            )
            .unwrap();
        assert_eq!(recipients(&w), (vec![P2], vec![]));
        w.permanents
            .attack_permanent(attacker, luminary, P2)
            .unwrap();
        assert_eq!(recipients(&w), (vec![], vec![luminary]));
        w.permanents.attack_permanent(attacker, battle, P2).unwrap();
        assert_eq!(recipients(&w), (vec![], vec![]));
        for state in [AttackState::Attacking(None), AttackState::NotAttacking] {
            w.permanents.set_attack(attacker, state).unwrap();
            assert_eq!(recipients(&w), (vec![], vec![]));
            assert_eq!(w.permanents.defending_player(attacker), Some(P2));
        }
    }

    #[test]
    fn req_dsl_010_become_blocked_raises_one_event_without_a_blocker() {
        use crate::permanent::{AttackState, AttackTarget};
        let (mut w, attacker) = world(2, 0);
        set_ability(
            &mut w,
            attacker,
            watch(
                json!({
                    "kind":"BECOMES_BLOCKED","subject":{"pred":"SAME_AS","ref":"SELF"},
                    "filters":{"firstBlock":true},"bind":{"defendingPlayer":"$defender"}
                }),
                None,
            ),
        );
        w.permanents
            .set_attack(
                attacker,
                AttackState::Attacking(Some(AttackTarget::Player(P2))),
            )
            .unwrap();
        crate::api::host::host_tests::with_choices(w, move |w, choices| {
            let i = serde_json::from_value(json!({"op":"BECOME_BLOCKED","objects":{"ref":"SELF"}}))
                .unwrap();
            let mut ctx = EvalContext::new(P1);
            ctx.source = Some(attacker);
            w.instruction(choices, &ctx, &i).unwrap();
            assert!(w.play.waiting.is_empty());
            assert!(!w.permanents.blocked(attacker));
            w.permanents.set_blocked(attacker, false).unwrap();
            w.instruction(choices, &ctx, &i).unwrap();
            w.instruction(choices, &ctx, &i).unwrap();
            assert!(w.permanents.blocked(attacker));
            assert!(!w.permanents.unblocked(attacker));
            assert_eq!(w.permanents.blocker_count(attacker), 0);
            assert_eq!(w.play.waiting.len(), 1);
            let event = &w.play.waiting[0].0.bindings;
            assert_eq!(event["$defender"], EventField::Player(P2));
        });
    }

    #[test]
    fn req_event_002_defender_bound_to_event_attacker() {
        use fineprint_dsl::ability::EventKind;
        let (mut w, source) = world(2, 0);
        let attacker = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        use crate::permanent::{AttackState, AttackTarget};
        w.permanents
            .set_attack(
                attacker,
                AttackState::Attacking(Some(AttackTarget::Player(P2))),
            )
            .unwrap();
        for (kind, name) in [
            (EventKind::BecomesBlocked, "BECOMES_BLOCKED"),
            (EventKind::AttackerUnblocked, "ATTACKER_UNBLOCKED"),
        ] {
            set_ability(
                &mut w,
                source,
                watch(
                    json!({"kind":name,"subject":{"pred":"IS_CREATURE"},
                "bind":{"defendingPlayer":"$eventDefender"}}),
                    None,
                ),
            );
            let e = TriggerEvent::new(vec![kind]).with_object(Some(attacker), Some(attacker));
            w.detect_events(&[e]).unwrap();
            assert_eq!(
                w.play.waiting.pop().unwrap().0.bindings["$eventDefender"],
                EventField::Player(P2)
            );
        }
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"ATTACKS","subject":{"pred":"IS_CREATURE"},
            "bind":{"defendingPlayer":"$eventDefender"}}),
                Some(json!({
                    "pred":"COMPARE","cmp":"EQ","lhs":{"PLAYER_ATTR":{"ref":"BOUND","var":"$eventDefender","attr":"HAND_SIZE"}},
                    "rhs":{"LITERAL":0}
                })),
            ),
        );
        let event = TriggerEvent::new(vec![EventKind::Attacks])
            .with_object(Some(attacker), Some(attacker))
            .with_field("defendingPlayer", EventField::Player(P2));
        w.detect_events(&[event]).unwrap();
        let pending = w.play.waiting.pop().unwrap().0;
        assert_eq!(pending.bindings["$eventDefender"], EventField::Player(P2));
        let entry = StackEntry {
            id: ObjectId::new(923),
            controller: P1,
            owner: P1,
            source: Some(source),
            kind: EntryKind::Triggered(pending),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        w.move_card(attacker, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
        assert!(w.trigger_condition(&entry));
        w.execute_one(GameEvent::Draw { player: P2 }).unwrap();
        assert!(!w.trigger_condition(&entry));
    }

    #[test]
    fn req_event_002_target_controller_is_bound_before_placement() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let other = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        set_ability(&mut w,source,serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"event-owner",
            "trigger":{"mode":"EVENT","event":{"kind":"DAMAGE_DEALT","filters":{"recipient":{"pred":"IS_PLAYER"}},"bind":{"recipient":"$eventPlayer"}}},
            "targets":[{"slot":0,"min":1,"max":1,"selector":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"BOUND","var":"$eventPlayer"}}}],
            "effect":[{"op":"TAP_OR_UNTAP","action":"TAP","objects":{"ref":"TARGET","slot":0}}]
        })).unwrap());
        for (player, expected) in [(P2, other), (P1, source)] {
            w.execute_one(GameEvent::Damage {
                source: Some(source),
                source_controller: Some(P1),
                amount: 1,
                combat: true,
                target: crate::events::DamageTarget::Player(player),
            })
            .unwrap();
            let (trigger, _) = w.play.waiting.pop().unwrap();
            assert_eq!(
                PlacementEnv::legal_targets(&w, &trigger, None, 0, &[]),
                vec![ChoiceTarget::Object(expected)]
            );
        }
    }

    #[test]
    fn req_event_002_source_damage_uses_departed_dealer() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let other = w
            .move_card(
                w.library(P1)[0],
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
        w.move_card(other, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DAMAGE_DEALT","filters":{
            "hasSource":true,"otherSource":true,"minimumDamage":2,
            "damageController":{"pred":"SAME_AS","ref":"CONTROLLER"},
            "recipient":{"pred":"SAME_AS","ref":"EACH_OPPONENT"}}}),
                None,
            ),
        );
        for (dealer, controller, n, recipient, count) in [
            (source, P1, 2, P2, 0),
            (other, P1, 1, P2, 0),
            (other, P2, 2, P2, 0),
            (other, P1, 2, P1, 0),
            (other, P1, 2, P2, 1),
        ] {
            w.execute_one(GameEvent::Damage {
                source: Some(dealer),
                source_controller: Some(controller),
                amount: n,
                combat: false,
                target: crate::events::DamageTarget::Player(recipient),
            })
            .unwrap();
            assert_eq!(w.play.waiting.len(), count);
        }
    }

    #[test]
    fn req_event_002_damage_roles_track_incarnation_and_turn() {
        use crate::events::DamageTarget;
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        w.game.set_turn_number(1);
        let target = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        for (recipient, combat) in [
            (DamageTarget::Object(target), false),
            (DamageTarget::Player(P2), true),
        ] {
            w.execute_one(GameEvent::Damage {
                source: Some(source),
                source_controller: Some(P1),
                amount: 1,
                combat,
                target: recipient,
            })
            .unwrap();
        }
        let check = |w: &World, id, by, role: &str, combat: Option<bool>| {
            let mut v = json!({"pred":"DAMAGE_THIS_TURN","role":role});
            if let Some(value) = combat {
                v["combat"] = json!(value);
            }
            let p = serde_json::from_value(v).unwrap();
            interp::eval_predicate_object(w, &context(P2, by), &p, &w.object(id).unwrap()).unwrap()
        };
        assert!(check(&w, source, target, "DEALT_TO_CONTROLLER", Some(true)));
        assert!(!check(&w, source, target, "DEALT_TO_OPPONENT", None));
        assert!(check(&w, source, target, "DEALT_TO_SOURCE", Some(false)));
        assert!(!check(&w, source, target, "DEALT_TO_SOURCE", Some(true)));
        assert!(check(&w, target, source, "RECEIVED_FROM_SOURCE", None));
        assert!(!check(&w, target, target, "RECEIVED_FROM_SOURCE", None));
        assert!(!check(&w, source, target, "RECEIVED", None));
        let gone = w
            .move_card(target, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let returned = w
            .move_card(
                gone,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert!(!check(&w, returned, source, "RECEIVED", None));
        assert!(check(&w, source, returned, "DEALT", None));
        w.game.set_turn_number(2);
        assert!(!check(&w, source, returned, "DEALT", None));
    }

    #[test]
    fn req_event_002_damage_history_matches_incarnations() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        w.game.set_turn_number(1);
        let target = w
            .move_card(
                w.library(P2)[0],
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DIES","subject":{"pred":"IS_CREATURE"},
            "filters":{"damagedBySourceThisTurn":true}}),
                None,
            ),
        );
        let dies = |world: &mut World, id| {
            world
                .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap()
        };
        let damage = |world: &mut World, id| {
            world
                .execute_one(GameEvent::Damage {
                    source: Some(id),
                    source_controller: Some(P1),
                    amount: 1,
                    combat: false,
                    target: crate::events::DamageTarget::Object(target),
                })
                .unwrap()
        };
        let mut wrong = w.clone();
        damage(&mut wrong, target);
        dies(&mut wrong, target);
        assert!(wrong.play.waiting.is_empty());
        damage(&mut w, source);
        let mut later = w.clone();
        later.game.set_turn_number(2);
        dies(&mut later, target);
        assert!(later.play.waiting.is_empty());
        let mut replay = w.clone();
        for world in [&mut w, &mut replay] {
            let grave = dies(world, target);
            assert_eq!(world.play.waiting.len(), 1);
            world.play.waiting.clear();
            let returned = world
                .move_card(
                    grave,
                    ZoneKind::Battlefield,
                    Some(P2),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            dies(world, returned);
            assert!(world.play.waiting.is_empty());
        }
        assert_eq!(checkpoint(&w), checkpoint(&replay));
    }

    #[test]
    fn req_event_002_departing_subject_is_not_source() {
        let (mut w, source) = world(2, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DIES","subject":{"pred":"IS_CREATURE"},
            "bind":{"object":"$eventConditionSubject","objectAfter":"$triggerSubject"}}),
                Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"source.counters"},"rhs":{"LITERAL":1}}),
                ),
            ),
        );
        for (i, card) in w.library(P2).into_iter().enumerate() {
            let target = w
                .move_card(
                    card,
                    ZoneKind::Battlefield,
                    Some(P2),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            if i > 0 {
                w.execute_one(GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(target),
                    kind: "time".into(),
                    amount: 1,
                })
                .unwrap();
            }
            let grave = w
                .move_card(target, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            if i == 0 {
                assert!(w.play.waiting.is_empty());
                continue;
            }
            let pending = w.play.waiting.pop().unwrap().0;
            assert_eq!(pending.source, Some(source));
            assert_eq!(
                pending.bindings["$triggerSubject"],
                EventField::Object(grave)
            );
            assert_eq!(
                pending.bindings["$eventConditionSubject"],
                EventField::Object(target)
            );
            let entry = StackEntry {
                id: ObjectId::new(917),
                controller: P1,
                owner: P1,
                source: Some(source),
                kind: EntryKind::Triggered(pending),
                targets: vec![],
                has_intervening_if: true,
                instructions: vec![],
            };
            assert!(w.trigger_condition(&entry));
        }
    }

    // CR 107.3d, 702.37f.
    #[test]
    fn req_event_002_face_up_trigger_has_the_x_paid_to_turn_it() {
        let (mut w, source) = world(1, 0);
        let ability = watch(
            json!({"kind":"TURNED_FACE_UP","subject":{"ref":"SELF"}}),
            None,
        );
        let AbilityAST::Triggered(t) = &ability else {
            unreachable!()
        };
        assert_eq!(w.trigger_x(source, t), None);
        w.memories
            .get_mut_or_default(source)
            .set_choice("X", crate::memory::ChoiceValue::Number(3));
        assert_eq!(w.trigger_x(source, t), Some(3));
    }

    #[test]
    fn req_event_002_counter_total_source_gate_is_detection_only() {
        let (mut w, source) = world(3, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DIES","subject":{"ref":"SELF"},
            "filters":{"sourceCheck":{"pred":"HAS_COUNTER","kind":"time"}}}),
                None,
            ),
        );
        let mut empty = w.clone();
        empty
            .move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(empty.play.waiting.is_empty());
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Object(source),
            kind: "time".into(),
            amount: 1,
        })
        .unwrap();
        w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let fired = w.play.waiting.pop().unwrap().0;
        assert!(fired.snapshot.unwrap().intervening_if.is_none());
    }

    #[test]
    fn req_event_002_counter_total_uses_departing_object() {
        let (mut w, source) = world(1, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DIES","subject":{"ref":"SELF"}}),
                Some(
                    json!({"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"source.counters"},"rhs":{"LITERAL":1}}),
                ),
            ),
        );
        let mut empty = w.clone();
        empty
            .move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert!(empty.play.waiting.is_empty());
        w.execute_one(GameEvent::AddCounters {
            target: crate::events::CounterTarget::Object(source),
            kind: "time".into(),
            amount: 1,
        })
        .unwrap();
        w.move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let entry = StackEntry {
            id: ObjectId::new(916),
            controller: P1,
            owner: P1,
            source: Some(source),
            kind: EntryKind::Triggered(w.play.waiting.pop().unwrap().0),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        assert!(w.trigger_condition(&entry));
    }

    #[test]
    fn req_event_002_first_gain_uses_player_history() {
        let (mut w, source) = world(1, 0);
        let gain = |player| GameEvent::LifeChange { player, delta: 3 };
        w.execute_one(gain(P1)).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"LIFE_GAINED","subject":{"ref":"CONTROLLER"},
            "filters":{"firstGainThisTurn":true}}),
                None,
            ),
        );
        w.execute_one(gain(P1)).unwrap();
        assert!(w.play.waiting.is_empty());
        w.game.set_turn_number(2);
        for player in [P2, P1, P1] {
            w.execute_one(gain(player)).unwrap();
        }
        assert_eq!(w.play.waiting.len(), 1);
    }

    #[test]
    fn req_event_002_actor_turn_rechecked_for_original_player() {
        let (mut w, source) = world(4, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DRAWN","bind":{"player":"$eventPlayer"}}),
                Some(
                    json!({"pred":"COMPARE","cmp":"EQ","lhs":{"MEMORY":"turn.eventPlayerActive"},"rhs":{"LITERAL":0}}),
                ),
            ),
        );
        for player in [P1, P2] {
            w.execute_one(GameEvent::Draw { player }).unwrap();
        }
        assert_eq!(w.play.waiting.len(), 1);
        let pending = w.play.waiting.pop().unwrap().0;
        assert_eq!(pending.bindings["$eventPlayer"], EventField::Player(P2));
        let entry = StackEntry {
            id: ObjectId::new(907),
            controller: P1,
            owner: P1,
            source: Some(source),
            kind: EntryKind::Triggered(pending),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        assert!(w.trigger_condition(&entry));
        w.begin_turn(P2).unwrap();
        assert!(!w.trigger_condition(&entry));
    }

    #[test]
    fn req_event_002_individual_counters_distinguish_grouped_and_energy() {
        use fineprint_dsl::ability::{EventKind, FilterValue};
        let (mut w, source) = world(2, 0);
        let mut run = |event: serde_json::Value, op: &str, n: i64| {
            w.play.waiting.clear();
            set_ability(&mut w, source, watch(event, None));
            let effect = serde_json::from_value(
                json!({"op":op,"kind":"charge","objects":{"ref":"SELF"},"count":{"LITERAL":n}}),
            )
            .unwrap();
            w.instruction(
                &mut ChoiceContext::auto_default(),
                &context(P1, source),
                &effect,
            )
            .unwrap();
            w.play
                .waiting
                .iter()
                .map(|(t, _)| t.bindings["$n"].clone())
                .collect::<Vec<_>>()
        };
        let each = json!({"kind":"COUNTERS_PUT","subject":{"ref":"SELF"},"filters":{"perCounter":true},"bind":{"amount":"$n"}});
        let grouped = json!({"kind":"COUNTERS_PUT","subject":{"ref":"SELF"},"batch":"ONE_OR_MORE","bind":{"amount":"$n"}});
        let removed = json!({"kind":"COUNTERS_REMOVED","subject":{"ref":"SELF"},"filters":{"perCounter":true},"bind":{"amount":"$n"}});
        let one = EventField::Value(FilterValue::Int(1));
        assert_eq!(run(each, "PUT_COUNTERS", 3), vec![one.clone(); 3]);
        assert_eq!(
            run(grouped, "PUT_COUNTERS", 2),
            vec![EventField::Value(FilterValue::Int(2))]
        );
        assert_eq!(run(removed.clone(), "REMOVE_COUNTERS", 7), vec![one; 5]);
        let crossing = json!({"kind":"COUNTERS_PUT","subject":{"ref":"SELF"},
             "filters":{"kind":"charge","threshold":3},"bind":{"amount":"$n"}});
        let amount = |n| vec![EventField::Value(FilterValue::Int(n))];
        assert!(run(crossing.clone(), "PUT_COUNTERS", 1).is_empty());
        assert_eq!(run(crossing.clone(), "PUT_COUNTERS", 4), amount(4));
        assert!(run(crossing.clone(), "PUT_COUNTERS", 3).is_empty());
        assert_eq!(run(removed, "REMOVE_COUNTERS", 6).len(), 6);
        assert_eq!(run(crossing, "PUT_COUNTERS", 1), amount(1));
        w.play.waiting.clear();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"COUNTERS_PUT","subject":{"ref":"CONTROLLER"},"batch":"ONE_OR_MORE","batchBy":"PLAYER","filters":{"kind":"energy"}}),
                None,
            ),
        );
        let energy = |p| {
            TriggerEvent::new(vec![EventKind::CountersPut])
                .with_player(p)
                .with_field(
                    "kind",
                    EventField::Value(FilterValue::Name("energy".into())),
                )
                .with_field("amount", EventField::Value(FilterValue::Int(2)))
        };
        w.detect_events(&[energy(P2)]).unwrap();
        assert!(w.play.waiting.is_empty());
        w.detect_events(&[energy(P1), energy(P1)]).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
    }

    #[test]
    fn req_event_002_counter_actor_distinguishes_cost_and_controller() {
        let (mut w, source) = world(2, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({
                    "kind":"COUNTERS_PUT","subject":{"ref":"SELF"},"batch":"ONE_OR_MORE",
                    "filters":{"byPlayer":{"pred":"SAME_AS","ref":"EACH_OPPONENT"},"perRecipient":true},
                    "bind":{"byPlayer":"$actor","amount":"$n"}
                }),
                None,
            ),
        );
        let put = serde_json::from_value(json!({"op":"PUT_COUNTERS","kind":"charge","objects":{"ref":"SELF"},"count":{"LITERAL":3}})).unwrap();
        let mut choices = ChoiceContext::auto_default();
        w.instruction(&mut choices, &context(P1, source), &put)
            .unwrap();
        assert!(w.play.waiting.is_empty());
        w.instruction(&mut choices, &context(P2, source), &put)
            .unwrap();
        let trigger = w.play.waiting.pop().unwrap().0;
        assert_eq!(trigger.bindings["$actor"], EventField::Player(P2));
        assert_eq!(
            trigger.bindings["$n"],
            EventField::Value(fineprint_dsl::ability::FilterValue::Int(3))
        );
        assert!(w.play.hooks.counter_actor.is_none());
        w.apply_with_replacements(
            P2,
            source,
            &crate::casting::CostAction::PutCounters {
                kind: "charge".into(),
                amount: 1,
            },
            &[source],
            Some(&mut choices),
        )
        .unwrap()
        .unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        assert!(w.play.hooks.counter_actor.is_none());
    }

    #[test]
    fn req_event_002_previous_turn_and_discards() {
        let (mut w, source) = world(4, 0);
        w.begin_turn(P1).unwrap();
        let ctx = context(P1, source);
        let read = |w: &World, key: &str| {
            let expr = serde_json::from_value(json!({"MEMORY":key})).unwrap();
            interp::eval_value(w, &ctx, &expr).unwrap()
        };
        for (cause, to) in [
            (ZoneChangeCause::Discard, ZoneKind::Graveyard),
            (ZoneChangeCause::Other, ZoneKind::Graveyard),
            (ZoneChangeCause::Discard, ZoneKind::Exile),
        ] {
            let card = w.library(P1)[0];
            let hand = w
                .move_card(card, ZoneKind::Hand, None, ZoneChangeCause::Other)
                .unwrap();
            w.move_card(hand, to, None, cause).unwrap();
        }
        w.execute_one(GameEvent::LifeChange {
            player: P1,
            delta: -3,
        })
        .unwrap();
        w.execute_one(GameEvent::LifeChange {
            player: P2,
            delta: -5,
        })
        .unwrap();
        w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
        assert_eq!(read(&w, "controller.discardsThisTurn"), 2);
        assert_eq!(read(&w, "controller.lifeLostLastTurn"), 0);
        let mut next = w.clone();
        next.game.set_turn_number(2);
        assert_eq!(read(&next, "controller.discardsThisTurn"), 0);
        assert_eq!(read(&next, "controller.lifeLostLastTurn"), 3);
        assert_eq!(read(&next, "opponent.maxLifeLostLastTurn"), 5);
        assert_eq!(read(&next, "controller.cardsDrawnLastTurn"), 1);
        next.game.set_turn_number(3);
        assert_eq!(read(&next, "controller.lifeLostLastTurn"), 0);
        assert_eq!(read(&w, "controller.discardsThisTurn"), 2);
    }

    #[test]
    fn req_event_002_personal_history_is_not_summed() {
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        for (player, delta) in [(P1, -3), (P2, -2), (P1, 1), (P2, 4)] {
            w.execute_one(GameEvent::LifeChange { player, delta })
                .unwrap();
        }
        w.execute_one(GameEvent::Draw { player: P2 }).unwrap();
        let ctx = context(P1, source);
        for (key, n) in [
            ("game.maxLifeLostThisTurn", 3),
            ("opponent.maxLifeLostThisTurn", 2),
            ("game.maxLifeGainedThisTurn", 4),
            ("opponent.maxDrawnThisTurn", 1),
        ] {
            let amount = serde_json::from_value(json!({"MEMORY":key})).unwrap();
            assert_eq!(interp::eval_value(&w, &ctx, &amount).unwrap(), n, "{key}");
            let mut next = w.clone();
            next.game.set_turn_number(2);
            assert_eq!(interp::eval_value(&next, &ctx, &amount).unwrap(), 0);
        }
    }

    #[test]
    fn req_event_002_first_loss_uses_player_history() {
        let (mut w, source) = world(1, 0);
        w.begin_turn(P1).unwrap();
        let loss = |player| GameEvent::LifeChange { player, delta: -1 };
        w.execute_one(loss(P1)).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"LIFE_LOST","subject":{"ref":"CONTROLLER"},"filters":{"firstLossThisTurn":true}}),
                None,
            ),
        );
        w.execute_one(loss(P1)).unwrap();
        assert!(w.play.waiting.is_empty());
        w.game.set_turn_number(2);
        for p in [P2, P1, P1] {
            w.execute_one(loss(p)).unwrap();
        }
        assert_eq!(w.play.waiting.len(), 1);
    }

    /// REQ-EVENT-002. Ordinals are per acting player, reset across turns,
    /// and the condition is rechecked when the stack entry resolves.
    #[test]
    fn req_event_002_draw_step_exception_restarts_each_step() {
        use crate::events::Step;
        let (mut w, source) = world(8, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DRAWN",
            "filters":{"exceptFirstDraw":true}}),
                None,
            ),
        );
        for (step, player, expected) in [
            (Some(Step::Upkeep), P1, 1),
            (Some(Step::Draw), P1, 1),
            (None, P1, 2),
            (Some(Step::Draw), P2, 3),
            (None, P1, 3),
            (None, P1, 4),
        ] {
            if let Some(step) = step {
                w.begin_step(step).unwrap();
            }
            w.execute_one(GameEvent::Draw { player }).unwrap();
            assert_eq!(w.play.waiting.len(), expected);
        }
    }

    #[test]
    fn req_event_002_draw_ordinal_and_recheck() {
        let (mut w, source) = world(6, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"DRAWN","subject":{"ref":"CONTROLLER"},
            "filters":{"turnOrdinal":2},"bind":{"player":"$who"}}),
                Some(json!({"pred":"TAPPED"})),
            ),
        );
        for player in [P1, P2, P2] {
            w.execute_one(GameEvent::Draw { player }).unwrap();
        }
        assert!(w.play.waiting.is_empty());
        w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        let pending = w.play.waiting.pop().unwrap().0;
        assert_eq!(pending.bindings["$who"], EventField::Player(P1));
        let entry = StackEntry {
            id: ObjectId::new(901),
            controller: P1,
            owner: P1,
            source: Some(source),
            kind: EntryKind::Triggered(pending),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        assert!(w.trigger_condition(&entry));
        w.execute_one(GameEvent::Untap { object: source }).unwrap();
        assert!(!w.trigger_condition(&entry));
        w.game.set_turn_number(2);
        for _ in 0..2 {
            w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
        }
        assert!(w.play.waiting.is_empty());
        w.execute_one(GameEvent::Tap { object: source }).unwrap();
        w.game.set_turn_number(3);
        for _ in 0..2 {
            w.execute_one(GameEvent::Draw { player: P1 }).unwrap();
        }
        assert_eq!(w.play.waiting.len(), 1);
    }

    /// Separate occurrences retain their amounts when the source leaves.
    #[test]
    fn req_event_002_event_amount_is_not_source_x() {
        let (mut w, id) = world(1, 0);
        w.begin_turn(P1).unwrap();
        set_ability(&mut w,id,serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"heal",
            "trigger":{"mode":"EVENT","event":{"kind":"LIFE_LOST","subject":{"ref":"CONTROLLER"},"bind":{"amount":"$eventAmount"}}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"MEMORY":"event.amount"}}]
        })).unwrap());
        let mut ctx = context(P1, id);
        ctx.x = Some(19);
        let amount = serde_json::from_value(json!({"MEMORY":"event.amount"})).unwrap();
        assert!(interp::eval_value(&w, &ctx, &amount).is_err());
        let mut choices = ChoiceContext::auto_default();
        for delta in [-2, -5] {
            w.execute_one(GameEvent::LifeChange { player: P1, delta })
                .unwrap();
            assert_eq!(w.play.waiting.len(), 1);
            bind_fields(&mut ctx, &w.play.waiting[0].0.bindings);
            assert_eq!(ctx.x, Some(19));
            assert_eq!(interp::eval_value(&w, &ctx, &amount).unwrap(), -delta);
            w.stack_waiting(&[P1, P2], &mut choices).unwrap();
        }
        w.move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        for expected in [18, 20] {
            w.resolve_top(&mut choices).unwrap();
            assert_eq!(w.player_stat(P1, &interp::PlayerStat::Life), Some(expected));
        }
    }

    #[test]
    fn req_event_002_spent_on_cast_not_listener() {
        check_paid_spell(
            json!({"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF","color":{"name":"red"}}}}),
        );
        check_paid_spell(json!({"MEMORY":"costPaid.manaFrom.treasure"}));
    }

    fn check_paid_spell(lhs: serde_json::Value) {
        use crate::casting::PayState;
        let (mut w, source) = world(2, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
            "bind":{"objectAfter":"$eventConditionSubject"}}),
                Some(json!({
            "pred":"COMPARE","cmp":"GE","lhs":lhs,
            "rhs":{"LITERAL":2}})),
            ),
        );
        for amount in [1, 2] {
            let spell = w
                .move_card(
                    w.library(P1)[0],
                    ZoneKind::Stack,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let mut history = crate::memory::SpellHistory::default();
            history
                .mana_spent
                .insert(("red".into(), "nonsnow".into()), amount);
            history.costs_paid = vec!["manaFrom.treasure".into(); amount as usize];
            w.record_cast(P1, spell, history);
            w.queue_cast_triggers(P1, spell);
            w.move_card(
                spell,
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::CounterSpell,
            )
            .unwrap();
            if amount == 1 {
                assert!(w.play.waiting.is_empty());
                continue;
            }
            let entry = StackEntry {
                id: ObjectId::new(904),
                controller: P1,
                owner: P1,
                source: Some(source),
                kind: EntryKind::Triggered(w.play.waiting.pop().unwrap().0),
                targets: vec![],
                has_intervening_if: true,
                instructions: vec![],
            };
            assert!(w.trigger_condition(&entry));
        }
    }

    #[test]
    fn req_event_002_paid_condition_survives_source_departure() {
        let (mut w, source) = world(1, 0);
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"UNTAPPED","subject":{"ref":"SELF"}}),
                Some(json!({
                    "pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.kicker"},"rhs":{"LITERAL":1}
                })),
            ),
        );
        w.memories
            .get_mut_or_default(source)
            .set_spell_history(crate::memory::SpellHistory {
                costs_paid: vec!["kicker".to_owned()],
                ..Default::default()
            });
        w.execute_one(GameEvent::Untap { object: source }).unwrap();
        let pending = w.play.waiting.pop().unwrap().0;
        let entry = StackEntry {
            id: ObjectId::new(902),
            controller: P1,
            owner: P1,
            source: Some(source),
            kind: EntryKind::Triggered(pending),
            targets: vec![],
            has_intervening_if: true,
            instructions: vec![],
        };
        assert!(w.trigger_condition(&entry));
        let after = w
            .move_card(source, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        assert_ne!(after, source);
        assert!(w.trigger_condition(&entry));
    }

    #[test]
    fn req_cast_002_adventure_requires_the_normal_spell() {
        use fineprint_dsl::ability::EventKind;
        use fineprint_dsl::card::{FaceKind, LayoutBehavior};
        let (mut w, listener) = world(2, 0);
        set_ability(
            &mut w,
            listener,
            watch(json!({"kind":"CAST","filters":{"hasAdventure":true}}), None),
        );
        for adventure in [true, false] {
            let spell = w.library(P1)[0];
            let card = w.zones.object(spell).unwrap().card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
            def.layout = LayoutBehavior::Adventurer;
            let mut extra = def.faces[0].clone();
            extra.face_kind = FaceKind::Adventure;
            def.faces.truncate(1);
            def.faces.push(extra);
            let stack = w
                .move_card(spell, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            if adventure {
                w.play.back_faces.insert(stack);
            }
            w.detect_events(&[TriggerEvent::new(vec![EventKind::Cast])
                .with_object(Some(stack), Some(stack))
                .with_player(P1)])
                .unwrap();
            assert_eq!(w.play.waiting.len(), usize::from(!adventure));
        }
    }

    /// REQ-CAST-002, REQ-DSL-014. CR 118.9a, 601.2b.
    #[test]
    fn req_cast_002_cast_filter_checks_the_paid_alternative() {
        use fineprint_dsl::ability::EventKind;
        let (mut w, listener) = world(3, 0);
        set_ability(
            &mut w,
            listener,
            watch(
                json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
            "filters":{"alternativeCost":"warp"},"bind":{"object":"$matched"}}),
                None,
            ),
        );
        for mode in [None, Some("DASH"), Some("WARP")] {
            let spell = w.library(P1)[0];
            let stack = w
                .move_card(spell, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            let mut history = crate::memory::SpellHistory::default();
            crate::keywords::record_spell_history(&mut history, mode, &[]);
            w.memories
                .get_mut_or_default(stack)
                .set_spell_history(history);
            w.detect_events(&[TriggerEvent::new(vec![EventKind::Cast])
                .with_object(Some(stack), Some(stack))
                .with_player(P1)])
                .unwrap();
            if mode == Some("WARP") {
                assert_eq!(w.play.waiting.len(), 1);
                assert_eq!(
                    w.play.waiting[0].0.bindings["$matched"],
                    EventField::Object(stack)
                );
            } else {
                assert!(w.play.waiting.is_empty());
            }
        }
    }

    #[test]
    fn req_cast_002_nonhand_cast_origin_requires_a_move() {
        for kind in ["CAST", "CARD_PLAYED"] {
            nonhand_cast_checks(kind);
        }
    }

    fn nonhand_cast_checks(kind: &str) {
        use fineprint_dsl::ability::EventKind;
        let (mut w, listener) = world(2, 0);
        set_ability(
            &mut w,
            listener,
            watch(
                json!({"kind":kind,"subject":{"ref":"CONTROLLER"},
            "filters":{"fromCasterHand":false},"bind":{"object":"$matched"}}),
                None,
            ),
        );
        let mut expected = None;
        for from in [None, Some(ZoneKind::Hand), Some(ZoneKind::Exile)] {
            let stack = if let Some(zone) = from {
                let card = w.library(P1)[0];
                let origin = w
                    .move_card(card, zone, None, ZoneChangeCause::Other)
                    .unwrap();
                w.move_card(origin, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                    .unwrap()
            } else {
                ObjectId::new(901)
            };
            w.detect_events(&[TriggerEvent::new(vec![EventKind::Cast])
                .with_object(Some(stack), Some(stack))
                .with_player(P1)])
                .unwrap();
            if from == Some(ZoneKind::Exile) {
                expected = Some(stack);
            }
        }
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.play.waiting[0].0.bindings["$matched"],
            EventField::Object(expected.unwrap())
        );
    }

    #[test]
    fn req_cast_002_origin_follows_only_the_spell() {
        let (mut w, _) = world(2, 0);
        w.begin_turn(P1).unwrap();
        let card = w.library(P1)[0];
        let grave = w
            .move_card(card, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let stack = w
            .move_card(grave, ZoneKind::Stack, Some(P2), ZoneChangeCause::Other)
            .unwrap();
        assert_eq!(w.spell_origin(stack), None);
        w.memories
            .get_mut_or_default(stack)
            .set_spell_history(crate::memory::SpellHistory::default());
        let view = w.object(stack).unwrap();
        w.play.cast.push((P2, view));
        assert_eq!(w.spell_origin(stack), Some(ZoneId::Graveyard(P1)));
        let entered = w
            .move_card(
                stack,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        let ctx = super::context(P2, entered);
        for key in [
            "source.castFromGraveyard",
            "source.castOutsideHand",
            "source.castFromOwnGraveyard",
            "source.castFromExile",
        ] {
            let expected = i64::from(matches!(
                key,
                "source.castFromGraveyard" | "source.castOutsideHand"
            ));
            assert_eq!(
                interp::eval_value(
                    &w,
                    &ctx,
                    &fineprint_dsl::expr::ValueExpressionAST::Memory(key.into())
                )
                .unwrap(),
                expected
            );
        }
        w.begin_turn(P2).unwrap();
        let away = w
            .move_card(entered, ZoneKind::Exile, None, ZoneChangeCause::Other)
            .unwrap();
        let again = w
            .move_card(
                away,
                ZoneKind::Battlefield,
                Some(P2),
                ZoneChangeCause::Other,
            )
            .unwrap();
        assert_eq!(w.spell_origin(entered), Some(ZoneId::Graveyard(P1)));
        assert_eq!(w.spell_origin(again), None);
    }

    #[test]
    fn req_cast_002_entering_spell_origin() {
        for negative in [false, true] {
            entering_spell_origin(negative);
        }
    }

    fn entering_spell_origin(negative: bool) {
        for (from, caster, cast, expected) in [
            (ZoneKind::Hand, P1, true, 1),
            (ZoneKind::Hand, P1, false, 0),
            (ZoneKind::Hand, P2, true, 0),
            (ZoneKind::Exile, P1, true, 0),
        ] {
            let (mut w, _) = world(1, 0);
            let card = w.library(P1)[0];
            let origin = w
                .move_card(card, from, None, ZoneChangeCause::Other)
                .unwrap();
            let spell = w
                .move_card(
                    origin,
                    ZoneKind::Stack,
                    Some(caster),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            set_ability(
                &mut w,
                spell,
                if negative {
                    watch(
                        json!({"kind":"ENTERS","subject":{"ref":"SELF"},
                    "filters":{"castByYouFromHand":false}}),
                        None,
                    )
                } else {
                    watch(
                        json!({"kind":"ENTERS","subject":{"ref":"SELF"},
                        "filters":{"caster":{"pred":"SAME_AS","ref":"CONTROLLER"},"fromCasterHand":true}}),
                        Some(json!({"pred":"WAS_CAST"})),
                    )
                },
            );
            w.memories
                .get_mut_or_default(spell)
                .set_spell_history(crate::memory::SpellHistory::default());
            if cast {
                let view = w.object(spell).unwrap();
                w.play.cast.push((caster, view));
            }
            w.move_card(
                spell,
                ZoneKind::Battlefield,
                Some(P1),
                ZoneChangeCause::Other,
            )
            .unwrap();
            assert_eq!(
                w.play.waiting.len(),
                if negative { 1 - expected } else { expected },
                "{from:?} {caster:?} {cast}"
            );
            assert_eq!(
                w.condition_fact(P1, "controller.castFromHand"),
                Some(i64::from(expected == 1))
            );
        }
    }

    /// REQ-CAST-002. One spell with multiple slots is one occurrence. A missing
    /// target field and a mismatched actor do not stand for the listener.
    #[test]
    fn req_cast_002_literal_symbol_and_announced_x() {
        use crate::casting::PayState;
        let (mut w, source) = world(3, 0);
        w.begin_turn(P1).unwrap();
        let symbol = json!({"pred":"HAS_MANA_SYMBOL","symbol":"{X}"});
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","subject":{"op":"AND","conditions":[symbol,
                    {"pred":"COMPARE","cmp":"EQ","lhs":{"HISTORY":{"SPELLS_CAST_THIS_TURN":{
                        "player":{"ref":"CONTROLLER"},"where":symbol}}},"rhs":{"LITERAL":1}}
                ]},"bind":{"castX":"$entryX"}}),
                None,
            ),
        );
        for (cost, x, expected) in [
            ("{U}", None, false),
            ("{X}{G}", Some(5), true),
            ("{X}", Some(2), false),
        ] {
            let object = w.library(P1)[0];
            let card = w.zones.object(object).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].mana_cost =
                Some(fineprint_dsl::mana::ManaCostDSL::parse(cost).unwrap());
            let spell = w
                .move_card(object, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            let history = crate::memory::SpellHistory {
                x_value: x,
                ..Default::default()
            };
            w.record_cast(P1, spell, history);
            w.queue_cast_triggers(P1, spell);
            w.move_card(
                spell,
                ZoneKind::Graveyard,
                None,
                ZoneChangeCause::CounterSpell,
            )
            .unwrap();
            assert_eq!(w.play.waiting.len(), usize::from(expected), "{cost}");
            if expected {
                let (pending, _) = w.play.waiting.pop().unwrap();
                assert_eq!(
                    pending.bindings["$entryX"],
                    EventField::Value(fineprint_dsl::ability::FilterValue::Int(5))
                );
            }
        }
    }

    #[test]
    fn req_cast_002_typed_ordinal_cast_is_local_to_the_caster() {
        use fineprint_dsl::ability::EventKind;
        let (mut w, source) = world(4, 0);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","subject":{"op":"AND","conditions":[
            {"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},
            {"pred":"IS_CREATURE"},
            {"pred":"COMPARE","cmp":"EQ","lhs":{"HISTORY":{"SPELLS_CAST_THIS_TURN":{
                "player":{"ref":"CONTROLLER"},"where":{"pred":"IS_CREATURE"}}}},"rhs":{"LITERAL":1}}]}}),
                None,
            ),
        );
        for (caster, ty, n) in [
            (P1, "Artifact", 0),
            (P2, "Creature", 0),
            (P1, "Creature", 1),
            (P1, "Creature", 0),
        ] {
            let object = w.library(caster)[0];
            let card = w.zones.object(object).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
                vec![ty.into()];
            let spell = w
                .move_card(
                    object,
                    ZoneKind::Stack,
                    Some(caster),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let view = w.object(spell).unwrap();
            w.play.cast.push((caster, view));
            let event = TriggerEvent::new(vec![EventKind::Cast])
                .with_object(Some(spell), Some(spell))
                .with_player(caster);
            w.detect_events(&[event]).unwrap();
            assert_eq!(w.play.waiting.len(), n);
            w.play.waiting.clear();
        }
    }

    #[test]
    fn req_cast_002_opponent_ordinals_belong_to_each_caster() {
        use fineprint_dsl::ability::EventKind;
        let (mut w, source) = super::super::host_tests::world_with_seats(4, 0, 3);
        let third = PlayerId::new(3);
        w.begin_turn(P1).unwrap();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","subject":{"op":"AND","conditions":[
                {"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}},
                {"pred":"IS_CREATURE"},
                {"pred":"COMPARE","cmp":"EQ","lhs":{"HISTORY":{"SPELLS_CAST_THIS_TURN":{
                    "player":{"ref":"THAT_PLAYER"},"where":{"pred":"IS_CREATURE"}}}},"rhs":{"LITERAL":1}}]}}),
                None,
            ),
        );
        for (caster, ty, n) in [
            (P1, "Creature", 0),
            (P2, "Artifact", 0),
            (P2, "Creature", 1),
            (third, "Creature", 1),
            (P2, "Creature", 0),
            (third, "Creature", 0),
        ] {
            let object = w.library(caster)[0];
            let card = w.zones.object(object).unwrap().card;
            Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0].card_types =
                vec![ty.into()];
            let spell = w
                .move_card(
                    object,
                    ZoneKind::Stack,
                    Some(caster),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            let view = w.object(spell).unwrap();
            w.play.cast.push((caster, view));
            let event = TriggerEvent::new(vec![EventKind::Cast])
                .with_object(Some(spell), Some(spell))
                .with_player(caster);
            w.detect_events(&[event]).unwrap();
            assert_eq!(w.play.waiting.len(), n);
            w.play.waiting.clear();
        }
    }

    #[test]
    fn req_cast_002_triggering_spell_identity() {
        use crate::resolve::{SpellFacts, TargetRecord};
        use fineprint_dsl::ability::EventKind;
        let (mut w, source) = world(1, 0);
        let spell = ObjectId::new(999);
        let turn = w.turn_number();
        let entry = StackEntry {
            id: spell,
            controller: P1,
            owner: P1,
            source: None,
            kind: EntryKind::Spell(SpellFacts::instant_or_sorcery()),
            targets: (0..2)
                .map(|slot| TargetRecord {
                    slot,
                    target: ChoiceTarget::Object(source),
                })
                .collect(),
            has_intervening_if: false,
            instructions: vec![],
        };
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"CAST","subject":{"ref":"CONTROLLER"},
            "filters":{"turnOrdinal":2,"exceptFirstCast":true,"targets":{"pred":"SAME_AS","ref":"SELF"}},
            "bind":{"object":"$spell"}}),
                None,
            ),
        );
        let event = TriggerEvent::new(vec![EventKind::Cast])
            .with_object(Some(spell), Some(spell))
            .with_player(P1);
        w.events.history_mut().record_spell_cast(turn, P1);
        w.detect_events(std::slice::from_ref(&event)).unwrap();
        w.events.history_mut().record_spell_cast(turn, P1);
        w.detect_events(std::slice::from_ref(&event)).unwrap();
        assert!(w.play.waiting.is_empty());
        w.play.stack.push(entry);
        w.detect_events(&[event.clone().with_player(P2)]).unwrap();
        assert!(w.play.waiting.is_empty());
        w.detect_events(&[event]).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
        assert_eq!(
            w.play.waiting[0].0.bindings["$spell"],
            EventField::Object(spell)
        );
        w.play.waiting.clear();
        set_ability(
            &mut w,
            source,
            watch(
                json!({"kind":"BECAME_TARGET","subject":{"ref":"SELF"},
            "filters":{"bySpell":true,"byController":{"pred":"SAME_AS","ref":"EACH_OPPONENT"}}}),
                None,
            ),
        );
        w.targeted(P1, spell, source).unwrap();
        assert!(w.play.waiting.is_empty());
        w.targeted(P2, spell, source).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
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

    /// CR 603.2h. Several triggers can be pending before an action
    /// is accepted. Refusing the first leaves the next one available.
    #[test]
    fn req_event_002_optional_action_counts_only_acceptance() {
        use crate::choice::{ChoiceResponse, ChoiceSession, Status};
        let ability=serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"offer","trigger":enters(),
            "interveningIf":{"pred":"COMPARE","lhs":{"MEMORY":"turn.accepted.offer"},"cmp":"EQ","rhs":{"LITERAL":0}},
            "effect":[{"op":"MAY","player":{"ref":"CONTROLLER"},"body":[
                {"op":"REMEMBER","key":"turn.accepted.offer","into":"MEMORY","value":{"LITERAL":1}},
                {"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":3}}
            ]}]
        })).unwrap();
        let w = entered(ability, 3);
        assert_eq!(w.play.waiting.len(), 3);
        let source = w.play.waiting[0].0.source.unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            w.stack_waiting(&[P1, P2], c)?;
            for _ in 0..3 {
                w.resolve_top(c)?;
            }
            Ok::<_, Interrupt>(())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let mut offers = 0;
        while let Some(request) = session.pending() {
            let id = request.request_id;
            if matches!(
                request.default_on_timeout,
                ChoiceResponse::No | ChoiceResponse::Yes
            ) {
                offers += 1;
                session
                    .submit(
                        id,
                        if offers == 1 {
                            ChoiceResponse::No
                        } else {
                            ChoiceResponse::Yes
                        },
                    )
                    .unwrap();
            } else {
                session.submit_default(id).unwrap();
            }
        }
        assert_eq!(offers, 2);
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
        let Status::Done { state, .. } = session.status() else {
            panic!("resolution failed")
        };
        assert_eq!(state.player_stat(P1, &interp::PlayerStat::Life), Some(23));
        let mut w = state.clone();
        let event = TriggerEvent::new(vec![fineprint_dsl::ability::EventKind::Enters])
            .with_object(None, Some(source));
        for (actor, expected) in [(P1, 0), (P2, 1), (P1, 0)] {
            w.permanents.set_controller(source, actor, 1).unwrap();
            w.detect_events(std::slice::from_ref(&event)).unwrap();
            assert_eq!(w.play.waiting.len(), expected);
            w.play.waiting.clear();
        }
        w.begin_turn(P2).unwrap();
        w.detect_events(&[event]).unwrap();
        assert_eq!(w.play.waiting.len(), 1);
    }

    #[test]
    fn req_event_002_dilemma_counts_placed_triggers() {
        use crate::choice::{ChoiceSession, Status};
        let mut gain = gains("a", false);
        gain["effect"][0]["amount"] = json!({"MEMORY":"controller.dilemmas"});
        let w = entered(modal(enters(), json!([gain, gains("b", false)])), 2);
        assert!(w.play.dilemmas.is_empty());
        let mut session = ChoiceSession::start(w, |w, c| w.stack_waiting(&[P1, P2], c)).unwrap();
        while let Some(next) = session.pending() {
            session.submit_default(next.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("placement failed")
        };
        assert_eq!(state.play.dilemmas.get(&P1), Some(&2));
        assert!(!state.play.dilemmas.contains_key(&P2));
    }

    #[test]
    fn req_event_002_mode_history_is_committed_on_placement() {
        use crate::choice::{ChoiceSession, Status};
        use fineprint_dsl::ability::ModePeriod;
        for period in [ModePeriod::Object, ModePeriod::Turn, ModePeriod::LastCombat] {
            let mut ability = modal(enters(), json!([gains("a", false), gains("b", false)]));
            let AbilityAST::Triggered(a) = &mut ability else {
                unreachable!()
            };
            a.modes.as_mut().unwrap().once_per = Some(period);
            let w = entered(ability, 3);
            let t = w.play.waiting[0].0.clone();
            let source = t.source.unwrap();
            let mut session = ChoiceSession::start(w, |w, c| {
                w.stack_waiting(&[P1, P2], c)?;
                Ok::<_, Interrupt>(())
            })
            .unwrap();
            while let Some(r) = session.pending().cloned() {
                session.submit(r.request_id, r.default_on_timeout).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("placement failed")
            };
            let mut w = state.clone();
            assert_eq!(w.play.stack.len(), 2);
            assert_eq!(w.play.chosen_modes.len(), 2);
            let before = checkpoint(&w);
            let mut cleared = w.clone();
            cleared.play.chosen_modes.clear();
            assert_ne!(before, checkpoint(&cleared));
            w.permanents
                .set_controller(source, P2, w.turn_number())
                .unwrap();
            assert!(w.mode_already_chosen(&t, 0));
            assert!(w.mode_already_chosen(&t, 1));
            let mut other = t.clone();
            other.ability_id.push_str(".another");
            assert!(!w.mode_already_chosen(&other, 0));
            w.begin_turn(P2).unwrap();
            assert_eq!(w.mode_already_chosen(&t, 1), period != ModePeriod::Turn);
            let away = w
                .move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            let next = w
                .move_card(
                    away,
                    ZoneKind::Battlefield,
                    Some(P1),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            other.ability_id = t.ability_id.clone();
            other.source = Some(next);
            assert!(!w.mode_already_chosen(&other, 0));
        }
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
