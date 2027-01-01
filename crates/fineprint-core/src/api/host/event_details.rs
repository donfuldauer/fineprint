// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Details of events that the event itself doesn't carry (REQ-EVENT-002): what a spell looked like as
//! it was cast, whose effect moved a card, which keyword or chapter ability resolved.
use super::*;
use crate::choice::ChoiceTarget;
use crate::events::Outcome;
use crate::interp::{InterpEnv, ObjectView};
use crate::resolve::{EntryKind, StackEntry};
use crate::triggers::{EventField, PendingTrigger, TriggerEvent};
use fineprint_dsl::ability::{AbilityAST, EventKind, FilterValue, RuleKind, TriggeredAbilityAST};
use fineprint_dsl::expr::Zone;

/// Creature spells of a player that a spell or ability of an opponent countered this turn.
const COUNTERED: &str = "controller.creatureSpellsCounteredByOpponentsThisTurn";
/// Noncreature permanents of a player that a spell or ability of an opponent destroyed this turn.
const DESTROYED: &str = "controller.noncreaturePermanentsDestroyedByOpponentsThisTurn";

/// The predefined token that investigating creates (CR 701.16a).
const CLUE: &str = "Clue";

/// How many of waterbending, earthbending, firebending and airbending a player did this turn.
pub(super) const BENDS: &str = "controller.bendsThisTurn";

/// The memory keys about this turn that static abilities can read as well.
pub(crate) const TURN_DEEDS: [&str; 6] = [
    "controller.cardsPlayedOutsideHandThisTurn",
    "controller.cardsPlayedFromExileThisTurn",
    "controller.exhaustActivationsThisTurn",
    COUNTERED,
    DESTROYED,
    BENDS,
];

fn truth(b: bool) -> EventField {
    EventField::Value(FilterValue::Bool(b))
}

fn number(n: usize) -> EventField {
    EventField::Value(FilterValue::Int(i64::try_from(n).unwrap_or(i64::MAX)))
}

fn is(event: &TriggerEvent, key: &str) -> bool {
    event.fields.get(key) == Some(&truth(true))
}

/// Whether `event` counts for the memory key `key`.
pub(super) fn counts_for(event: &TriggerEvent, key: &str) -> bool {
    match key {
        "controller.loyaltyActivationsThisTurn" => is(event, "loyalty"),
        "controller.exhaustActivationsThisTurn" => is(event, "exhaust"),
        "controller.cardsPlayedOutsideHandThisTurn" => !is(event, "fromCasterHand"),
        "controller.cardsPlayedFromExileThisTurn" => matches!(event.fields.get("from"),
            Some(EventField::Value(FilterValue::Zone(zone))) if *zone == Zone::Exile),
        _ => true,
    }
}

/// The field with how much mana of the type `mana` was spent: `mana.{B}` for black.
pub(super) fn upkeep_mana(mana: crate::mana::ManaType) -> String {
    let symbol = mana.color().map_or('C', |color| color.letter());
    format!("{}{{{symbol}}}", crate::triggers::SPENT_MANA)
}

impl World {
    /// CR 601.2i. What triggers can ask about the spell `id` as it was cast.
    pub(super) fn cast_details(&self, event: &mut TriggerEvent, id: ObjectId) {
        let mut set = |key: &str, value: EventField| {
            event.fields.insert(key.to_owned(), value);
        };
        let proposal = self.play.proposals.get(&id);
        let entry = self.play.stack.iter().find(|e| e.id == id);
        let targets: std::collections::BTreeSet<ChoiceTarget> = match proposal {
            Some(p) if !p.targets.is_empty() => p.targets.iter().flatten().copied().collect(),
            _ => (entry.into_iter().flat_map(|e| &e.targets))
                .map(|t| t.target)
                .collect(),
        };
        set("targetCount", number(targets.len()));
        set("hasTargets", truth(!targets.is_empty()));
        // CR 700.2. The modes chosen for it, each as often as it was chosen.
        let modes = proposal.map_or(0, |p| p.modes.len());
        set("modeCount", number(modes));
        set("modal", truth(modes > 0));
        // CR 702.33c. Multikicker can be paid several times.
        let kicks = (self.memories.get(id).and_then(|m| m.spell_history()))
            .map_or(0, |h| crate::keywords::paid_times(h, "kicker"));
        set(
            "kickCount",
            number(usize::try_from(kicks).unwrap_or(usize::MAX)),
        );
        // CR 608.2i. The instant and sorcery spells cast before it this turn, by anybody and by its
        // caster.
        let cast = &self.play.cast;
        let end = (cast.iter().position(|(_, spell)| spell.id == id)).unwrap_or(cast.len());
        let caster = cast.get(end).map(|(p, _)| *p);
        let earlier = || {
            cast[..end].iter().filter(|(_, spell)| {
                let types = &spell.characteristics.card_types;
                types.contains("Instant") || types.contains("Sorcery")
            })
        };
        set("earlierInstantsAndSorceries", number(earlier().count()));
        let own = earlier().filter(|(p, _)| Some(*p) == caster).count();
        set("ownEarlierInstantsAndSorceries", number(own));
        // CR 400.7. The card was put into the hand that it was cast from this turn.
        let turn = self.game.turn().turn_number();
        let arrived = self.recorded_cast_move(id).is_some_and(|(from, old)| {
            from.kind() == ZoneKind::Hand
                && (self.events.log().batches().iter().rev())
                    .take_while(|batch| batch.turn == turn)
                    .flat_map(|batch| &batch.events)
                    .any(|e| matches!(e.outcome, Outcome::ZoneChange(m) if m.new == old && m.from != m.to))
        });
        set("putIntoHandThisTurn", truth(arrived));
        // CR 702.132a. Whether another player spent mana to cast it, and who.
        let helper = self.helper_of(id);
        set("assisted", truth(helper.is_some()));
        if let Some(helper) = helper {
            set("helper", EventField::Player(helper));
        }
    }

    /// CR 116.2a, 601.2a. The card in the zone from which it was played, as an object of its own.
    pub(super) fn note_card_before(&self, event: &mut TriggerEvent) {
        if !event.kinds.contains(&EventKind::CardPlayed) {
            return;
        }
        let old = if event.kinds.contains(&EventKind::Cast) {
            (event.subject_post)
                .and_then(|id| self.recorded_cast_move(id))
                .map(|(_, old)| old)
        } else {
            event.subject_pre
        };
        if let Some(old) = old {
            (event.fields).insert("playedCard".into(), EventField::Object(old));
        }
    }

    /// Adds to `e`, an event observed against the state `before` it, who or what caused it.
    pub(super) fn note_causes(&self, before: &World, e: &mut TriggerEvent) {
        let has = |kind: EventKind| e.kinds.contains(&kind);
        let mut found: Vec<(&str, EventField)> = Vec::new();
        // CR 305.4. A land that an effect puts onto the battlefield isn't played.
        if has(EventKind::Enters) {
            let played = e.subject_pre.is_some() && e.subject_pre == self.play.hooks.playing_land;
            found.push(("landPlayed", truth(played)));
            // CR 601.2a, 603.6a. The zone that it entered from, or that it was cast from.
            if self.asks_for(&["enteredOrCastFrom"]) {
                let cast = (e.subject_pre).and_then(|id| self.recorded_cast_origin(id));
                let from = match cast {
                    Some(zone) => {
                        let zone = super::environment::zone(zone.kind());
                        Some(EventField::Value(FilterValue::Zone(zone)))
                    }
                    None => e.fields.get("from").cloned(),
                };
                found.extend(from.map(|from| ("enteredOrCastFrom", from)));
            }
            // CR 303.4. What the entering Aura or Equipment is attached to at that time.
            if let Some(crate::permanent::AttachTarget::Permanent(host)) =
                (e.subject_post).and_then(|id| self.permanents.attached_to(id))
            {
                found.push(("host", EventField::Object(host)));
            }
            // CR 608.2. The ability whose resolution puts it onto the battlefield.
            if let Some((source, name)) = self.resolving_ability() {
                found.push(("putBy", EventField::Object(source)));
                let name = EventField::Value(FilterValue::Name(name));
                found.push(("putByAbility", name));
            }
        }
        // CR 603.10a, 608.2h. What was attached to the creature as it died.
        if has(EventKind::Dies)
            && self.asks_for(&["attachments"])
            && let Some(id) = e.subject_pre
        {
            let held = InterpEnv::last_attachments(self, id);
            found.push(("attachments", EventField::Objects(held)));
        }
        if has(EventKind::ZoneChange) || has(EventKind::Exiled) {
            // CR 608.2. The controller of the spell or ability that is resolving.
            if !has(EventKind::Discarded)
                && let Some(ctx) = &self.play.hooks.current
            {
                found.push(("causedBy", EventField::Player(ctx.controller)));
            }
            if let Some(o) = e.subject_pre.and_then(|id| before.zones.object(id)) {
                found.push(("owner", EventField::Player(o.owner)));
            }
        }
        // CR 603.10a, 608.2h. Its size as it last existed, for a total over several.
        if has(EventKind::ZoneChange)
            && self.asks_for(&[
                "totalPower",
                "totalToughness",
                crate::triggers::GREATEST_VALUE,
            ])
            && let Some(view) = e.subject_pre.and_then(|id| InterpEnv::object(before, id))
        {
            let value = FilterValue::Int(view.mana_value);
            found.push(("lastManaValue", EventField::Value(value)));
            for (key, n) in [("lastPower", view.power), ("lastToughness", view.toughness)] {
                let n = n.map(|n| (key, EventField::Value(FilterValue::Int(n))));
                found.extend(n);
            }
        }
        // CR 506.5. It was the only attacking or the only blocking creature.
        if has(EventKind::Dies)
            && self.uses_turn_fact("foughtAlone")
            && let Some(id) = e.subject_pre
        {
            use crate::combat::DamageHost;
            let attacking = DamageHost::attackers(before);
            let blocking = DamageHost::blockers(before);
            let alone = attacking == [id] || blocking == [id];
            found.push(("foughtAlone", truth(alone)));
        }
        if has(EventKind::DamageDealt)
            && let Some(EventField::Object(hurt)) = e.fields.get("recipient")
        {
            let hurt = *hurt;
            let toughness = InterpEnv::object(before, hurt).and_then(|o| o.toughness);
            let equal = matches!(e.fields.get("amount"), Some(EventField::Value(FilterValue::Int(n)))
                if toughness == Some(*n));
            found.push(("equalsToughness", truth(equal)));
            // CR 115.9b. The source is a spell with this creature as its only target.
            let alone = self.play.stack.iter().any(|entry| {
                Some(entry.id) == e.subject_pre
                    && matches!(entry.kind, EntryKind::Spell(_))
                    && !entry.targets.is_empty()
                    && (entry.targets.iter()).all(|t| t.target == ChoiceTarget::Object(hurt))
            });
            found.push(("onlyTargetOfSource", truth(alone)));
        }
        for (key, value) in found {
            e.fields.insert(key.to_owned(), value);
        }
    }

    /// CR 115.1. The source of the ability `by` that has just been given targets, and its keyword.
    pub(super) fn targeting_ability(&self, by: ObjectId) -> Vec<(String, EventField)> {
        let Some(entry) = self.play.stack.iter().find(|e| e.id == by) else {
            return vec![];
        };
        if matches!(entry.kind, EntryKind::Spell(_)) {
            return vec![];
        }
        let Some(source) = entry.source else {
            return vec![];
        };
        let mut out = vec![("bySource".to_owned(), EventField::Object(source))];
        if let EntryKind::Triggered(t) = &entry.kind
            && let Some(word) = self.trigger_keyword(source, &t.ability_id)
        {
            let word = EventField::Value(FilterValue::Name(word));
            out.push(("byKeyword".to_owned(), word));
        }
        out
    }

    /// The keyword that the triggered ability `name` of `source` stands for (CR 702.1).
    fn trigger_keyword(&self, source: ObjectId, name: &str) -> Option<String> {
        // A repeated ability has a number behind its name.
        let name = name.split(".instance.").next().unwrap_or(name);
        let view = InterpEnv::object(self, source).or_else(|| self.lki(source))?;
        view.characteristics.abilities.iter().find_map(|a| {
            let AbilityAST::Keyword(k) = a else {
                return None;
            };
            let made = crate::keywords::ALL_KEYWORDS.expand(k).ok()?;
            let own = (made.triggered().into_iter()).any(|t| t.base.ability_id == name);
            own.then(|| k.keyword.to_ascii_uppercase())
        })
    }

    /// The source and the id of the ability that is resolving.
    fn resolving_ability(&self) -> Option<(ObjectId, String)> {
        let id = self.play.hooks.resolving?;
        let entry = self.play.stack.iter().find(|e| e.id == id)?;
        let EntryKind::Triggered(t) = &entry.kind else {
            return None;
        };
        Some((entry.source?, t.ability_id.clone()))
    }

    /// CR 702.1. The keyword of the triggered ability that is resolving.
    pub(super) fn resolving_keyword(&self) -> Option<String> {
        let id = self.play.hooks.resolving?;
        let entry = self.play.stack.iter().find(|e| e.id == id)?;
        let EntryKind::Triggered(t) = &entry.kind else {
            return None;
        };
        self.trigger_keyword(entry.source?, &t.ability_id)
    }

    /// CR 715.2d. Whether `a` is the final chapter ability of the Saga `source`.
    pub(super) fn is_final_chapter(&self, source: ObjectId, a: &TriggeredAbilityAST) -> bool {
        let Some(n) = super::sagas::chapter(a) else {
            return false;
        };
        let Some(view) = InterpEnv::object(self, source).or_else(|| self.lki(source)) else {
            return false;
        };
        let chapters = view
            .characteristics
            .abilities
            .iter()
            .filter_map(|a| match a {
                AbilityAST::Triggered(t) => super::sagas::chapter(t),
                _ => None,
            });
        view.characteristics.subtypes.contains("Saga") && chapters.max() == Some(n)
    }

    /// CR 603.2. The final chapter ability of the Saga `source` triggers.
    pub(super) fn final_chapter_triggers(&mut self, source: ObjectId) -> Result<(), Interrupt> {
        let Some(controller) = self.live_controller(source) else {
            return Ok(());
        };
        if !self.uses_turn_fact("TRIGGERED") || !self.uses_turn_fact("finalChapter") {
            return Ok(());
        }
        let event = TriggerEvent::new(vec![EventKind::Triggered])
            .with_object(Some(source), Some(source))
            .with_field("controller", EventField::Player(controller))
            .with_field("finalChapter", truth(true));
        self.detect_events(&[event])
    }

    /// CR 603.2. `player` did what a keyword action or keyword stands for.
    fn player_did(&mut self, kind: EventKind, player: PlayerId) -> Result<(), Interrupt> {
        if !self.asks_for(&[kind.as_str(), BENDS]) {
            return Ok(());
        }
        self.detect_events(&[TriggerEvent::new(vec![kind]).with_player(player)])
    }

    /// CR 603.2. The instruction `step` was the last one of an earthbend or airbend action.
    pub(super) fn bent(
        &mut self,
        step: &fineprint_dsl::effect::Instruction,
        player: PlayerId,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::ability::{StaticEffect, Trigger};
        use fineprint_dsl::effect::Instruction as I;
        let kind = match step {
            I::CreateDelayedTrigger {
                trigger: Trigger::Event(event),
                captures: Some(captured),
                ..
            } if event.kind == EventKind::Exiled
                && captured.contains_key(crate::keywords::EARTHBEND_VAR) =>
            {
                EventKind::Earthbend
            }
            I::CreateContinuousEffect { effects, .. }
                if effects.iter().any(|effect| {
                    matches!(effect, StaticEffect::Rule(rule)
                    if rule.kind == RuleKind::AltCostGrant
                        && rule.params.get("objects").is_some_and(|objects| {
                            objects.to_string().contains(crate::keywords::AIRBEND_KEY)
                        }))
                }) =>
            {
                EventKind::Airbend
            }
            // CR 701.16a. Only the keyword action leaves the number of tokens out.
            I::CreatePredefinedToken { kind, count: None } if kind == CLUE => {
                return self.investigated(player);
            }
            _ => return Ok(()),
        };
        self.player_did(kind, player)
    }

    /// CR 701.16a. `player` investigated, for the first time this turn or again.
    fn investigated(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        let kind = EventKind::Investigated;
        if !self.asks_for(&[kind.as_str()]) {
            return Ok(());
        }
        let done = (self.play.chronicle.deeds)
            .entry((player, kind.as_str().into()))
            .or_default();
        *done = done.saturating_add(1);
        let first = EventField::Value(FilterValue::Bool(*done == 1));
        self.detect_events(&[TriggerEvent::new(vec![kind])
            .with_player(player)
            .with_field(super::past_events::FIRST_THIS_TURN, first)])
    }

    /// CR 702.24a. `player` paid a cost while the ability that is resolving made it.
    pub(super) fn upkeep_paid(&mut self, player: PlayerId) -> Result<(), Interrupt> {
        if !self.asks_for(&[EventKind::CumulativeUpkeepPaid.as_str()])
            || !self.resolves_cumulative_upkeep()
        {
            return Ok(());
        }
        let source = self.play.hooks.current.as_ref().and_then(|ctx| ctx.source);
        let mut event = TriggerEvent::new(vec![EventKind::CumulativeUpkeepPaid])
            .with_player(player)
            .with_object(source, source);
        // CR 702.24a. How much mana of each type the whole payment took.
        let paid = self.play.hooks.paid_attributes.as_ref();
        for mana in crate::mana::ManaType::ALL {
            let key = upkeep_mana(mana);
            let n = paid.and_then(|(_, attrs)| attrs.get(&key).copied());
            let n = EventField::Value(FilterValue::Int(n.unwrap_or(0)));
            event = event.with_field(&key, n);
        }
        self.detect_events(&[event])
    }

    /// CR 615.6, 615.13. Damage that one batch would have dealt was prevented, by recipient.
    pub(super) fn damage_was_prevented(
        &mut self,
        prevented: &std::collections::BTreeMap<crate::events::DamageTarget, i64>,
    ) -> Result<(), Interrupt> {
        if prevented.is_empty() || !self.asks_for(&[EventKind::DamagePrevented.as_str()]) {
            return Ok(());
        }
        let events: Vec<_> = (prevented.iter())
            .filter(|(_, n)| **n > 0)
            .map(|(target, n)| {
                let event = TriggerEvent::new(vec![EventKind::DamagePrevented])
                    .with_field("amount", EventField::Value(FilterValue::Int(*n)));
                match *target {
                    crate::events::DamageTarget::Player(p) => event.with_player(p),
                    crate::events::DamageTarget::Object(id) => {
                        event.with_object(Some(id), Some(id))
                    }
                }
            })
            .collect();
        self.detect_events(&events)
    }

    /// CR 608.2n. The last instruction of the spell or triggered ability `e` has been carried out.
    pub(super) fn trigger_resolved(&mut self, e: &StackEntry) -> Result<(), Interrupt> {
        // CR 702.174j. The gift of an instant or sorcery is an instruction of the spell.
        if matches!(e.kind, EntryKind::Spell(_))
            && let Some(crate::memory::ChoiceValue::Player(_)) =
                self.memories.get(e.id).and_then(|m| m.choice("gift"))
        {
            return self.player_did(EventKind::GiftGiven, e.controller);
        }
        let EntryKind::Triggered(t) = &e.kind else {
            return Ok(());
        };
        if let Some(source) = e.source {
            let kind = match self.trigger_keyword(source, &t.ability_id).as_deref() {
                Some("GIFT") => Some(EventKind::GiftGiven),
                Some("FIREBENDING") => Some(EventKind::Firebend),
                _ => None,
            };
            if let Some(kind) = kind {
                self.player_did(kind, e.controller)?;
            }
        }
        let Some(source) = e.source.filter(|_| self.uses_turn_fact("RESOLVED")) else {
            return Ok(());
        };
        let t: &PendingTrigger = t;
        let ability =
            (t.snapshot.as_deref().cloned()).or_else(|| self.triggered(source, &t.ability_id));
        let last = ability.is_some_and(|a| self.is_final_chapter(source, &a));
        let word = self.trigger_keyword(source, &t.ability_id);
        if !last && word.is_none() {
            return Ok(());
        }
        let mut event = TriggerEvent::new(vec![EventKind::Resolved])
            .with_object(Some(source), Some(source))
            .with_player(e.controller)
            .with_field("finalChapter", truth(last));
        if let Some(word) = word {
            let word = EventField::Value(FilterValue::Name(word));
            event.fields.insert("keyword".into(), word);
        }
        if let Some(ChoiceTarget::Object(id)) = e.targets.first().map(|t| t.target) {
            event.fields.insert("target".into(), EventField::Object(id));
        }
        self.detect_events(&[event])
    }

    /// CR 608.2i. Counts what opponents did this turn to the spells and permanents of each player.
    /// Whether a number has changed that static abilities can read.
    pub(super) fn count_turn_deeds(&mut self, events: &[TriggerEvent]) -> bool {
        let mut changed = false;
        for event in events {
            let bend = [
                EventKind::Waterbend,
                EventKind::Earthbend,
                EventKind::Firebend,
                EventKind::Airbend,
            ]
            .into_iter()
            .find(|kind| event.kinds.contains(kind));
            if let Some(kind) = bend
                && let Some(player) = event.subject_player
                && self.uses_turn_fact(BENDS)
            {
                let deeds = &mut self.play.chronicle.deeds;
                let first =
                    (deeds.insert((player, format!("bend.{}", kind.as_str())), 1)).is_none();
                if first {
                    let n = deeds.entry((player, BENDS.to_owned())).or_default();
                    *n = n.saturating_add(1);
                    changed = true;
                }
                continue;
            }
            // CR 122.1. Counters removed from a permanent, as an effect or a cost.
            if event.kinds.contains(&EventKind::CountersRemoved)
                && self.uses_fact_prefix(crate::interp::COUNTERS_REMOVED)
                && let Some(player) = event.subject_post.and_then(|id| self.live_controller(id))
                && let (
                    Some(EventField::Value(FilterValue::Name(kind))),
                    Some(EventField::Value(FilterValue::Int(amount))),
                ) = (event.fields.get("kind"), event.fields.get("amount"))
            {
                let key = format!("{}{kind}", crate::interp::COUNTERS_REMOVED);
                let n = (self.play.chronicle.deeds)
                    .entry((player, key))
                    .or_default();
                *n = n.saturating_add(*amount);
            }
            let own = event.kinds.contains(&EventKind::CardPlayed)
                || event.kinds.contains(&EventKind::Activated) && is(event, "exhaust");
            changed |= own;
            let (key, by) = if event.kinds.contains(&EventKind::Countered) {
                (COUNTERED, "byPlayer")
            } else if event.kinds.contains(&EventKind::Destroyed) {
                (DESTROYED, "causedBy")
            } else {
                continue;
            };
            let Some(EventField::Player(by)) = event.fields.get(by) else {
                continue;
            };
            if !self.uses_turn_fact(key) {
                continue;
            }
            let Some(view) = event.subject_pre.and_then(|id| self.lki(id)) else {
                continue;
            };
            let creature = view.characteristics.card_types.contains("Creature");
            let player = view.controller.unwrap_or(view.owner);
            if creature == (key == COUNTERED) && self.opponents(player, *by) {
                let deeds = &mut self.play.chronicle.deeds;
                let n = deeds.entry((player, key.to_owned())).or_default();
                *n = n.saturating_add(1);
                changed = true;
            }
        }
        changed && TURN_DEEDS.iter().any(|key| self.uses_turn_fact(key))
    }

    /// CR 702.21a. Whether a live rule keeps the ward abilities of `id` from triggering.
    pub(super) fn ward_silenced(&self, id: ObjectId) -> bool {
        self.live_rules().is_ok_and(|rules| {
            rules.entries(RuleKind::TriggerRule).iter().any(|rule| {
                rule.action() == Some("SUPPRESS")
                    && (rule.modification.params.get("keyword")).is_some_and(|k| k == "WARD")
                    && self.combat_selects(rule, "objects", id)
            })
        })
    }

    /// CR 309.4c, 603.2d. How often more the room abilities of `player`'s dungeons trigger.
    pub(super) fn extra_rooms(&self, player: PlayerId) -> usize {
        self.live_rules().map_or(0, |rules| {
            (rules.applying(RuleKind::TriggerRule, player))
                .filter(|rule| {
                    rule.action() == Some("ADDITIONAL")
                        && rule.modification.params.contains_key("rooms")
                })
                .count()
        })
    }

    /// CR 607.2a. The objects that the link `name` of `source` holds, also those that have gone.
    pub(super) fn linked_to(&self, source: ObjectId, name: &str) -> Vec<ObjectId> {
        let mut ctx = super::environment::context(PlayerId::new(1), source);
        self.install_links_of(&mut ctx, source);
        (ctx.linked.get(name).into_iter().flatten())
            .filter_map(|item| match item {
                crate::interp::Referent::Object(id) => Some(*id),
                crate::interp::Referent::Player(_) => None,
            })
            .collect()
    }

    /// The card that is now the object `new`, with the id that it had where it was played from.
    pub(super) fn card_as_played(&self, old: ObjectId, new: ObjectId) -> Option<ObjectView> {
        let mut view = InterpEnv::object(self, new).or_else(|| self.lki(new))?;
        view.id = old;
        Some(view)
    }

    /// CR 611.2c, 614.1c. "The next time one or more permanents enter": a rule of this kind is used
    /// up once a permanent that it covers has entered.
    pub(super) fn use_up_entry_rules(&mut self, events: &[TriggerEvent]) -> Result<(), Interrupt> {
        let entered: Vec<ObjectId> = (events.iter())
            .filter(|e| e.kinds.contains(&EventKind::Enters))
            .filter_map(|e| e.subject_post)
            .collect();
        if entered.is_empty() {
            return Ok(());
        }
        let used: Vec<_> = (self.play.hooks.flow.post.rule_effects())
            .filter(|(_, effect)| super::replacement::is_single_entry_rule(&effect.modification))
            .filter(|(id, effect)| {
                let entry = crate::layers::RuleEntry {
                    id: *id,
                    players: std::collections::BTreeSet::new(),
                    controller: effect.controller,
                    source: effect.source,
                    timestamp: effect.timestamp,
                    modification: effect.modification.clone(),
                };
                (entered.iter()).any(|&id| self.combat_selects(&entry, "objects", id))
            })
            .map(|(id, _)| id)
            .collect();
        if used.is_empty() {
            return Ok(());
        }
        self.expire_flow_with(None, used)
    }
}

/// REQ-ING-008. Why a filter of this module could never hold in a trigger on `kind`.
pub(super) fn detail_fault(kind: EventKind, key: &str, value: &FilterValue) -> bool {
    use EventKind as K;
    let flag = matches!(value, FilterValue::Bool(_));
    let test = matches!(value, FilterValue::Predicate(_));
    match key {
        "hasTargets" | "modal" | "putIntoHandThisTurn" | "assisted" => !flag || kind != K::Cast,
        "soleTarget" => value != &FilterValue::Bool(true) || kind != K::BecameTarget,
        "foughtAlone" => !flag || kind != K::Dies,
        "lastOfRoll" => value != &FilterValue::Bool(true) || kind != K::RolledDie,
        "landPlayed" | "putByThisAbility" => !flag || kind != K::Enters,
        "enteredOrCastFrom" => !matches!(value, FilterValue::Zone(_)) || kind != K::Enters,
        "causeController" => !test || kind != K::LifeLost,
        "lost" => value != &FilterValue::Bool(true) || kind != K::ControlChanged,
        "equalsToughness" | "onlyTargetOfSource" => !flag || kind != K::DamageDealt,
        "finalChapter" => {
            value != &FilterValue::Bool(true) || !matches!(kind, K::Resolved | K::Triggered)
        }
        // What the source did to make an ability trigger, or whose spell or ability moved the card.
        super::triggers::CAUSED_BY => match kind {
            K::Triggered => !matches!(value, FilterValue::Name(cause)
                if matches!(cause.as_str(), "ATTACKS" | "ENTERS")),
            K::ZoneChange | K::LeavesBattlefield | K::Dies | K::Exiled | K::Discarded => !test,
            _ => true,
        },
        super::triggers::CAUSED_BY_ENTRY => {
            value != &FilterValue::Bool(true) || kind != K::Triggered
        }
        "bySource" => !test || kind != K::BecameTarget,
        crate::triggers::CHANGED_BY => !test || kind != K::TargetsChosen,
        "byKeyword" => !matches!(value, FilterValue::Name(_)) || kind != K::BecameTarget,
        "formerObject" => !test || kind != K::Enters,
        "playedCard" => !test || !matches!(kind, K::CardPlayed | K::Cast),
        "exiledWith" => {
            !matches!(value, FilterValue::Name(_)) || !matches!(kind, K::CardPlayed | K::Cast)
        }
        "yours" => {
            !matches!(value, FilterValue::Name(from)
                if matches!(from.as_str(), "HAND_OR_EFFECT" | "BATTLEFIELD_OR_GRAVEYARD"))
                || kind != K::Exiled
        }
        _ => false,
    }
}
