// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 106.6. Mana effects are fixed at production and apply per unit spent.
use super::*;
use crate::effects::ExpiryHook;
use crate::mana::ManaRider;
use fineprint_base::ids::EffectId;
use fineprint_dsl::card::ColorBitmask;
use fineprint_dsl::effect::{Instruction, NativeEffectAST};
use std::collections::BTreeSet;

use crate::triggers::{PendingTrigger, TriggerOrigin, WaitingTrigger};
use fineprint_dsl::ability::{
    AbilityBase, EventMatcher, KeywordInstanceAST, Trigger, TriggeredAbilityAST,
};

/// CR 106.6, 603.7a. Only complete, parameter-checked delayed
/// instructions may be attached to a unit. Preserve the existing
/// vocabulary of spell restrictions as the triggering condition.
struct SpendingTrigger<'a> {
    verb: &'a str,
    n: u32,
    subject: &'a str,
    threshold: Option<i64>,
    /// `n` is how often the leader was cast from the command zone (CR 903.8).
    by_casts: bool,
}

/// The subject of a trigger about any spell or activated ability; only `copy` takes it.
const SPELL_OR_ABILITY: &str = "spell-or-ability";
/// The start of a quality of spells: a mana value of at most the number that follows.
const AT_MOST: &str = "spell:mv-le:";
/// The verb that lets the player exile the spell as it resolves, as one exiled with the source.
const EXILE_RESOLVING: &str = "exile-as-resolves";
/// The link of the cards exiled so.
const EXILED_WITH: &str = "action.linked.exiled.shared";

/// The number of an [`AT_MOST`] quality.
fn at_most(part: &str) -> Option<i64> {
    let number = part.strip_prefix(AT_MOST)?;
    let n = number.parse::<u32>().ok()?;
    (n.to_string() == number).then_some(i64::from(n))
}
/// The number and the subject of a trigger for the mana spent to cast a leader of the player.
const BY_LEADER_CASTS: &str = "casts:leader";

/// The variable that names the spell the mana was spent on.
const SPENT_ON: &str = "$triggerSubject";

/// The spending tags of which a spell with the quality `subject` has one.
fn spell_quality(subject: &str) -> Option<BTreeSet<String>> {
    if let Some(color) = subject.strip_prefix("spell:color:") {
        return matches!(color, "white" | "blue" | "black" | "red" | "green")
            .then(|| BTreeSet::from([subject.to_owned()]));
    }
    if subject != "spell" && !subject.starts_with("spell:") {
        return None;
    }
    let mut call = NativeEffectAST::new("native.mana.add", 1);
    call.params.insert("spendOnly".into(), subject.into());
    let restriction = World::mana_restriction(&call, true).ok()??;
    let tags: BTreeSet<String> = restriction.tags().iter().map(|t| t.to_string()).collect();
    (tags.contains(subject) || subject == "spell:instant-or-sorcery").then_some(tags)
}

impl<'a> SpendingTrigger<'a> {
    fn decode(text: &'a str) -> Option<Self> {
        let (verb, rest) = text.strip_prefix("trigger:")?.split_once(':')?;
        if !matches!(
            verb,
            "draw" | "gain" | "scry" | "surveil" | "copy" | EXILE_RESOLVING
        ) && spent_token(verb).is_none()
        {
            return None;
        }
        if rest == BY_LEADER_CASTS {
            return (verb != "copy").then_some(Self {
                verb,
                n: 1,
                subject: "leader",
                threshold: None,
                by_casts: true,
            });
        }
        let (raw, subject) = rest.split_once(':')?;
        let n = raw.parse::<u32>().ok()?;
        if n == 0 || n.to_string() != raw || (matches!(verb, "copy" | EXILE_RESOLVING) && n != 1) {
            return None;
        }
        let threshold = if let Some(number) = subject.strip_prefix("spell:mv-ge:") {
            let m = number.parse::<u32>().ok()?;
            if m.to_string() != number {
                return None;
            }
            Some(i64::from(m))
        } else if subject == SPELL_OR_ABILITY {
            if verb != "copy" {
                return None;
            }
            None
        } else {
            // "A red instant or sorcery spell" joins two qualities with `+`.
            let parts: BTreeSet<&str> = subject.split('+').collect();
            if parts.len() != subject.split('+').count()
                || !parts
                    .iter()
                    .all(|part| spell_quality(part).is_some() || at_most(part).is_some())
            {
                return None;
            }
            None
        };
        Some(Self {
            verb,
            n,
            subject,
            threshold,
            by_casts: false,
        })
    }

    /// Whether a spell with these spending tags and this mana value has every quality of the
    /// subject.
    fn describes(&self, tags: &BTreeSet<String>, value: i64) -> bool {
        self.subject.split('+').all(|part| {
            if part == SPELL_OR_ABILITY {
                return true;
            }
            if let Some(most) = at_most(part) {
                return value <= most;
            }
            spell_quality(part).is_some_and(|any| any.iter().any(|tag| tags.contains(tag)))
        })
    }

    fn effect(&self) -> Option<Vec<Instruction>> {
        let player = fineprint_dsl::expr::PlayerSelectorAST::Ref(ReferenceAST::Controller);
        let n = ValueExpressionAST::Literal(i64::from(self.n));
        match self.verb {
            "draw" => Some(vec![Instruction::Draw { player, count: n }]),
            "gain" => Some(vec![Instruction::GainLife { player, amount: n }]),
            "scry" | "surveil" => {
                let mut keyword = KeywordInstanceAST::new(
                    AbilityBase::new("mana.spend"),
                    self.verb.to_ascii_uppercase(),
                );
                keyword.params = Some(BTreeMap::from([("n".into(), self.n.into())]));
                crate::keywords::expand_action(&keyword).ok()
            }
            "copy" => Some(vec![Instruction::CopySpellOrAbility {
                grants: None,
                for_each_target: None,
                objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                    var: SPENT_ON.into(),
                }),
                new_targets: Some(true),
                copier: None,
                except: None,
            }]),
            // CR 608.2n, 607.2a. "You may exile that spell instead ... as it resolves."
            EXILE_RESOLVING => serde_json::from_value(serde_json::json!([{
                "op":"MAY","player":{"ref":"CONTROLLER"},"body":[{
                    "op":"CREATE_CONTINUOUS_EFFECT","duration":{"kind":"PERMANENT"},
                    "effects":[{"type":"RULE","kind":"ZONE_RULE","action":"EXILE_AS_RESOLVES",
                        "objects":{"ref":"BOUND","var":SPENT_ON},"linkId":EXILED_WITH}]}]
            }]))
            .ok(),
            verb => {
                let mut token = spent_token(verb)?;
                token["count"] = serde_json::json!({"LITERAL": self.n});
                serde_json::from_value(token).ok().map(|step| vec![step])
            }
        }
    }
}

/// "It enters with an additional +1/+1 counter on it and gains hexproof until your next turn."
const COUNTER_AND_HEXPROOF: &str = "creature_counter_hexproof";
/// A leader of the player who spends the mana enters with an additional +1/+1 counter for each time
/// it was cast from the command zone.
const LEADER_COUNTERS: &str = "leader_counters";
/// The CREATE_TOKEN of the verb `token=<power>/<toughness>/<color>/<creature type>`, without its
/// count (CR 111.4).
fn spent_token(verb: &str) -> Option<serde_json::Value> {
    let parts: Vec<&str> = verb.strip_prefix("token=")?.split('/').collect();
    let [power, toughness, color, subtype] = parts[..] else {
        return None;
    };
    let size = |raw: &str| {
        raw.parse::<u32>()
            .ok()
            .filter(|n| *n < 100 && n.to_string() == raw)
    };
    let color = match color {
        "white" => "W",
        "blue" => "U",
        "black" => "B",
        "red" => "R",
        "green" => "G",
        _ => return None,
    };
    let known = fineprint_dsl::vocab::RulesVocabulary::bundled()
        .ok()?
        .subtypes_of("Creature")
        .any(|name| name == subtype);
    if !known {
        return None;
    }
    Some(
        serde_json::json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Creature"],
        "subtypes":[subtype],"colors":[color],
        "power":size(power)?,"toughness":size(toughness)?}}),
    )
}

/// The quality of a spell with two or more colors.
const MULTICOLORED: &str = "multicolored";

/// CR 105.2, 205.3. Whether the spell `view` is multicolored, has a creature type or, after
/// `non-`, doesn't have it.
fn has_quality(view: &ObjectView, quality: &str) -> bool {
    let c = &view.characteristics;
    if quality == MULTICOLORED {
        return c.colors.bits().count_ones() >= 2;
    }
    let has = |ty: &str| c.subtypes.iter().any(|s| s.eq_ignore_ascii_case(ty));
    quality
        .strip_prefix("non-")
        .map_or_else(|| has(quality), |ty| !has(ty))
}

impl World {
    // CR 603.7d-e. Mana can move between players. The player who
    // created the delayed ability must be the one spending it.
    pub(in crate::api::host) fn bind_benefit(
        mut rider: ManaRider,
        producer: PlayerId,
    ) -> ManaRider {
        if rider.id.starts_with("trigger:") {
            rider.id = format!("by:{}:{}", producer.get(), rider.id);
        }
        rider
    }

    fn spending_trigger(
        &mut self,
        payer: PlayerId,
        unit: &ManaUnit,
        text: &str,
        (id, spell): (ObjectId, Option<&ObjectView>),
    ) -> Result<(), Interrupt> {
        let Some((who, body)) = text.strip_prefix("by:").and_then(|raw| raw.split_once(':')) else {
            return Ok(());
        };
        if who != payer.get().to_string() {
            return Ok(());
        }
        let mut trigger = SpendingTrigger::decode(body)
            .ok_or_else(|| failure("invalid mana trigger".to_owned()))?;
        let Some(spell) = spell else {
            // CR 602.2b. An activated ability on the stack.
            return match trigger.subject {
                SPELL_OR_ABILITY => self.queue_spending(payer, unit, &trigger, id),
                _ => Ok(()),
            };
        };
        let matches = if trigger.by_casts {
            // The cast that the mana pays for counts too.
            let casts = self.own_leader_casts(payer, spell.id);
            trigger.n = u32::try_from(casts).unwrap_or(u32::MAX);
            casts > 0
        } else if let Some(threshold) = trigger.threshold {
            spell.mana_value >= threshold
        } else {
            let mut tags: BTreeSet<String> = PayState::purpose(self, payer, spell.id)
                .tags
                .iter()
                .map(|t| t.to_string())
                .collect();
            for (color, name) in [
                (ColorBitmask::WHITE, "white"),
                (ColorBitmask::BLUE, "blue"),
                (ColorBitmask::BLACK, "black"),
                (ColorBitmask::RED, "red"),
                (ColorBitmask::GREEN, "green"),
            ] {
                if spell.characteristics.colors.bits() & color.bits() != 0 {
                    tags.insert(format!("spell:color:{name}"));
                }
            }
            trigger.describes(&tags, spell.mana_value)
        };
        if !matches {
            return Ok(());
        }
        self.queue_spending(payer, unit, &trigger, id)
    }

    /// CR 603.7. The delayed trigger of the mana `unit`, which `payer` spent on `id`, waits.
    fn queue_spending(
        &mut self,
        payer: PlayerId,
        unit: &ManaUnit,
        trigger: &SpendingTrigger<'_>,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let effect = trigger
            .effect()
            .ok_or_else(|| failure("invalid mana effect".to_owned()))?;
        let ability_id = format!(
            "mana.spend.{}",
            trigger.verb.split('=').next().unwrap_or_default()
        );
        let a = TriggeredAbilityAST {
            base: AbilityBase::new(ability_id.clone()),
            trigger: Trigger::Event(EventMatcher::new(EventKind::Cast)),
            intervening_if: None,
            optional: None,
            limit: None,
            targets: None,
            modes: None,
            effect,
        };
        // CR 603.7c. Only these refer to the spell.
        let mut bindings = BTreeMap::new();
        if matches!(trigger.verb, "copy" | EXILE_RESOLVING) {
            bindings.insert(SPENT_ON.to_owned(), crate::triggers::EventField::Object(id));
        }
        let waiting = WaitingTrigger {
            controller: payer,
            source: unit.source,
            ability_id,
            look_back: None,
            event_indices: vec![],
            bindings,
        };
        self.play.waiting.push((
            PendingTrigger::from_waiting(waiting, &a, TriggerOrigin::Delayed),
            a,
        ));
        Ok(())
    }

    pub(in crate::api::host) fn mana_benefit(call: &NativeEffectAST) -> Option<ManaRider> {
        if call.id != "native.mana.add" || call.version != 1 {
            return None;
        }
        if let Some(strict) = call.params.get(crate::mana::NOT_GENERIC) {
            let alone = *strict == true && !call.params.contains_key("spellBenefit");
            return alone.then(|| ManaRider::new(crate::mana::NOT_GENERIC));
        }
        let text = call.params.get("spellBenefit")?.as_str()?;
        match text {
            "uncounterable"
            | "instant_or_sorcery_uncounterable"
            | "creature_haste"
            | "creature_haste_turn"
            | "creature_riot"
            | "creature_counter"
            | COUNTER_AND_HEXPROOF
            | LEADER_COUNTERS => {}
            _ if text.starts_with("trigger:") => {
                SpendingTrigger::decode(text)?.effect()?;
            }
            _ => {
                let (kind, quality) = text.split_once(':')?;
                let subtype = quality.strip_prefix("non-").unwrap_or(quality);
                if !matches!(
                    kind,
                    "creature_haste"
                        | "creature_haste_turn"
                        | "creature_riot"
                        | "creature_counter"
                        | COUNTER_AND_HEXPROOF
                ) || quality != MULTICOLORED
                    && !fineprint_dsl::vocab::RulesVocabulary::bundled()
                        .ok()?
                        .subtypes_of("Creature")
                        .any(|name| name.to_ascii_lowercase() == subtype)
                {
                    return None;
                }
            }
        }
        Some(ManaRider::new(text))
    }

    // The validator requires every alternative and every output to match.
    pub(in crate::api::host) fn output_benefit(a: &ActivatedAbilityAST) -> Option<ManaRider> {
        let mut first = a.effect.first()?;
        for _ in 0..2 {
            first = match first {
                Instruction::ChooseMode { modes, .. } => modes.first()?.effect.first()?,
                Instruction::Repeat { body, .. } => body.first()?,
                _ => break,
            };
        }
        let Instruction::NativeEffect(n) = first else {
            return None;
        };
        Self::mana_benefit(n)
    }

    /// CR 614.12, 614.1c. The counters that the spell `id` of `player` enters with for what was paid
    /// for them ([`super::tribute`]).
    pub(super) fn give_paid_counters(&mut self, player: PlayerId, id: ObjectId) {
        let history = self.memories.get(id).and_then(|m| m.spell_history());
        let mut paid: BTreeMap<(ObjectId, String), i64> = BTreeMap::new();
        for key in history.iter().flat_map(|h| &h.costs_paid) {
            let Some((source, kind)) = key
                .strip_prefix(super::TRIBUTE)
                .and_then(|rest| rest.split_once('.'))
            else {
                continue;
            };
            let Ok(source) = source.parse() else { continue };
            let n = paid
                .entry((ObjectId::new(source), kind.to_owned()))
                .or_default();
            *n = n.saturating_add(1);
        }
        for ((source, kind), n) in paid {
            let grant = serde_json::from_value(serde_json::json!({
                "kind":"REPLACEMENT","abilityId":format!("paid.counters.{}", source.get()),
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT",
                    "set":{"counterKind":kind,"counterCount":n}}]}));
            let given = grant
                .map_err(|e| failure(e.to_string()))
                .and_then(|grant| self.give_spell_ability(player, source, id, grant));
            if let Err(e) = given {
                self.play.error = Some(e);
            }
        }
    }

    /// How often the spell `id` was cast from the command zone, this time included, if it is a
    /// leader of `player` (CR 903.3, 903.8); else 0.
    fn own_leader_casts(&self, player: PlayerId, id: ObjectId) -> u64 {
        let command = &self.play.command;
        let own = |o: &&crate::zones::ObjectRecord| command.leaders.get(&o.card) == Some(&player);
        let Some(o) = self.zones.object(id).filter(own) else {
            return 0;
        };
        // The history counts the cast only when it is complete.
        let now = u64::from(command.on_stack.contains_key(&id));
        let before = command.casts.get(&o.card).copied().unwrap_or_default();
        before.saturating_add(now)
    }

    /// CR 611.2c, 400.7a. The spell `spell` has `ability` from now on, also as the permanent that
    /// it becomes.
    pub(in crate::api::host) fn give_spell_ability(
        &mut self,
        controller: PlayerId,
        source: ObjectId,
        spell: ObjectId,
        ability: AbilityAST,
    ) -> Result<EffectId, Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = ContinuousEffect {
            source: Some(source),
            controller,
            timestamp,
            origin: EffectOrigin::Resolved,
            layer: fineprint_dsl::ability::Layer::L6,
            is_cda: false,
            affected: Affected::Objects([spell].into()),
            modification: LayerModification::AddAbility(ability),
        };
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))
    }

    pub(super) fn apply_spell_benefits(
        &mut self,
        payer: PlayerId,
        spell: ObjectId,
        units: &[ManaUnit],
    ) -> Result<(), Interrupt> {
        if self
            .play
            .stack
            .iter()
            .any(|e| e.id == spell && matches!(e.kind, crate::resolve::EntryKind::Activated))
        {
            for unit in units {
                for rider in unit.riders.iter().filter(|r| r.id.starts_with("by:")) {
                    self.spending_trigger(payer, unit, &rider.id, (spell, None))?;
                }
            }
            return Ok(());
        }
        if units.iter().all(|u| u.riders.is_empty())
            || self
                .zones
                .object(spell)
                .is_none_or(|x| x.zone != ZoneId::Stack)
        {
            return Ok(());
        }
        let Some(view) = self.object(spell) else {
            return Ok(());
        };
        let c = &view.characteristics;
        for (index, unit) in units.iter().enumerate() {
            for rider in &unit.riders {
                let text = rider.id.as_str();
                if text.starts_with("by:") {
                    self.spending_trigger(payer, unit, text, (spell, Some(&view)))?;
                    continue;
                }
                if text == "uncounterable"
                    || (text == "instant_or_sorcery_uncounterable"
                        && (c.card_types.contains("Instant") || c.card_types.contains("Sorcery")))
                {
                    self.play.protected_spells.insert(spell);
                    continue;
                }
                let (kind, quality) = text
                    .split_once(':')
                    .map_or((text, None), |(k, s)| (k, Some(s)));
                // CR 903.8. The cast that the mana pays for counts too.
                let casts = if text == LEADER_COUNTERS {
                    self.own_leader_casts(payer, spell)
                } else {
                    1
                };
                if casts == 0 {
                    continue;
                }
                if text != LEADER_COUNTERS
                    && (!matches!(
                        kind,
                        "creature_haste"
                            | "creature_haste_turn"
                            | "creature_riot"
                            | "creature_counter"
                            | COUNTER_AND_HEXPROOF
                    ) || !c.card_types.contains("Creature")
                        || quality.is_some_and(|quality| !has_quality(&view, quality)))
                {
                    continue;
                }
                // CR 614.12. "That creature enters with an additional +1/+1 counter on it."
                let counted = matches!(
                    kind,
                    "creature_counter" | COUNTER_AND_HEXPROOF | LEADER_COUNTERS
                );
                let grant = if counted {
                    serde_json::from_value(serde_json::json!({
                        "kind":"REPLACEMENT","abilityId":"mana.spend.counter",
                        "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                        "replaceWith":[{"op":"MODIFY_EVENT",
                            "set":{"counterKind":"+1/+1","counterCount":casts}}]}))
                    .map_err(|e| failure(e.to_string()))?
                } else if kind == "creature_riot" {
                    // CR 702.136a, 702.136b. It applies as the creature enters, each one by itself.
                    let mut riot = crate::layers::keyword_counter_ability("riot");
                    if let AbilityAST::Keyword(k) = &mut riot {
                        k.base.ability_id = format!("mana.riot.{index}");
                    }
                    riot
                } else {
                    crate::layers::keyword_counter_ability("haste")
                };
                let effect = self.give_spell_ability(payer, unit.source, spell, grant)?;
                if kind == "creature_haste_turn" {
                    self.expire_mana_benefit(effect, payer, ExpiryHook::EndOfTurnCleanup);
                }
                if kind == COUNTER_AND_HEXPROOF {
                    let grant = crate::layers::keyword_counter_ability("hexproof");
                    let effect = self.give_spell_ability(payer, unit.source, spell, grant)?;
                    let until = ExpiryHook::BeginningOfNextTurnOf {
                        player: payer,
                        after_turn: self.game.turn().turn_number(),
                    };
                    self.expire_mana_benefit(effect, payer, until);
                }
            }
        }
        Ok(())
    }
}
