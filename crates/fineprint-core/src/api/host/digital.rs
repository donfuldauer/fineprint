// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Opt-in physical card actions, EXT-DIGITAL 1.0 (REQ-FMT-004).
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, PendingChoiceRequest,
    ValidatorContract, ValidatorRule,
};
use crate::effects::{EffectHost, PlayPermission};
use crate::format::{
    digital_1::Edit,
    digital_2::{
        Action, AfterSeek, Amount, CardChange, Destination, Entry, EntryCounters, PhysicalChoice,
    },
};
use crate::interp::{self, EvalContext, InterpEnv};
use crate::native::NativeOutput;
use crate::triggers::TriggerEvent;
use fineprint_dsl::ability::{AbilityAST, EventKind};
use fineprint_dsl::effect::DurationAST;
use fineprint_dsl::expr::PlayerSelectorAST;
use serde_json::{Map, Value};

#[derive(Default, Clone, Debug)]
pub(super) struct Digital {
    base: BTreeMap<CardId, CardDefinitionDSL>,
    edits: BTreeMap<CardId, Edit>,
    changed: BTreeMap<CardId, String>,
    specialized: std::collections::BTreeSet<CardId>,
    /// The definitions that the specialized cards had before, for a card that unspecializes.
    before: BTreeMap<CardId, CardDefinitionDSL>,
    /// REQ-API-005. The pins of the definitions that this game had before a specialization or a
    /// restart replaced some of them, for the header of a replay. It is a note next to the state:
    /// never encoded or hashed.
    replaced: Arc<BTreeMap<String, String>>,
    /// The cards that came into the game after it began: conjured ones and those from outside.
    /// A card never joins or leaves them later, so its id says the same.
    added: std::collections::BTreeSet<CardId>,
    /// Spells each player cast this game that aren't from the starting deck.
    foreign_casts: BTreeMap<PlayerId, i64>,
    /// The cards that the last action found or made, as they were and as they are, for the
    /// FOLLOW_MOVE around it. Empty between two decisions, so it is never encoded or hashed.
    results: Vec<(ObjectId, ObjectId)>,
}

impl crate::rename::Rename for Edit {
    fn rename(&mut self, _: &mut dyn crate::rename::Names) {}
}

crate::rename::rename_ids!(Digital { base, edits, changed, specialized, before, added, results } keep { replaced, foreign_casts });

impl Digital {
    /// What a restarted game keeps: only the note of the replaced definitions.
    pub(super) fn restarted(&self) -> Digital {
        Digital {
            replaced: Arc::clone(&self.replaced),
            added: self.added.clone(),
            ..Digital::default()
        }
    }
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        if !self.foreign_casts.is_empty() {
            out.extend_from_slice(b"ext.digital.casts");
            self.foreign_casts.encode_canonical(out);
        }
        if self.changed.is_empty() {
            return;
        }
        out.extend_from_slice(b"ext.digital@1");
        self.changed.encode_canonical(out);
        self.specialized.encode_canonical(out);
        for (card, edit) in &self.edits {
            card.encode_canonical(out);
            edit.intensity.map(i64::from).encode_canonical(out);
        }
        if !self.before.is_empty() {
            out.extend_from_slice(b"ext.digital.before");
            for (card, def) in &self.before {
                card.encode_canonical(out);
                def.definition_hash.encode_canonical(out);
            }
        }
    }
}
fn invalid() -> Interrupt {
    broken("invalid digital instruction")
}

fn pick(
    choices: &mut ChoiceContext<'_>,
    ctx: &EvalContext,
    chooser: PlayerId,
    label: &str,
    values: Vec<String>,
) -> Result<usize, Interrupt> {
    let default = ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(values.first().ok_or_else(invalid)?.clone()),
    };
    let answer = choices.ask(PendingChoiceRequest {
        request_id: choices.next_request_id(),
        chooser,
        choice_type: default.choice_type(),
        reason: ChoiceReason {
            cr: "EXT-DIGITAL 1.0".into(),
            source: ctx.source,
        },
        min: 1,
        max: 1,
        hidden: true,
        reveal_to: vec![chooser],
        default_on_timeout: default,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload: ChoicePayload::ChooseOptionOrValue {
            option_type: label.into(),
            allowed: AllowedValues::Texts(values.clone()),
        },
    })?;
    let ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(s),
    } = answer
    else {
        return Err(failure("expected a digital choice".into()));
    };
    values.iter().position(|v| v == &s).ok_or_else(invalid)
}

/// Where new cards go, the counters with which they enter, and what they enter attached to.
type NewCards = (Destination, Vec<(String, i64)>, Option<ObjectId>);

fn on_battlefield(zone: &Destination) -> bool {
    matches!(
        zone,
        Destination::Battlefield
            | Destination::BattlefieldTapped
            | Destination::BattlefieldAttacking
    )
}

/// REQ-ING-008. Why play can't read the digital action of the `NATIVE_EFFECT` with the members
/// `call`.
pub(super) fn digital_fault(call: &Map<String, Value>) -> Option<String> {
    if call.get("id")? != "native.digital" {
        return None;
    }
    let given = call.get("params").and_then(Value::as_object);
    let params = given.into_iter().flatten();
    let params = params.map(|(k, v)| (k.clone(), v.clone())).collect();
    let read = crate::format::digital_2::parse(&params).is_some();
    (!read).then(|| "native.digital: a parameter is missing, unknown or out of range".into())
}

impl World {
    /// Notes the definitions of the game before some of them are replaced (REQ-API-005).
    pub(super) fn note_definitions(&mut self) {
        let mut pins = BTreeMap::new();
        self.add_pins(&mut pins);
        self.play.digital.replaced = Arc::new(pins);
    }
    /// The pins of the definitions that [`Self::note_definitions`] saw.
    pub(in crate::api) fn replaced_definitions(&self) -> &BTreeMap<String, String> {
        &self.play.digital.replaced
    }
    pub(super) fn digital_residency(&mut self, id: ObjectId) {
        if let Some(card) = self.zones.object(id).map(|o| o.card)
            && let Some(value) = self.play.digital.edits.get(&card).and_then(|e| e.intensity)
        {
            self.memories.get_mut_or_default(id).set_choice(
                "intensity",
                crate::memory::ChoiceValue::Number(i64::from(value)),
            );
        }
    }
    /// A sampled slot starts from its new definition, never the old
    /// specialization, intensity, or perpetual edits of that physical card.
    pub(in crate::api) fn prune_digital(&mut self, sampled: &std::collections::BTreeSet<CardId>) {
        let digital = &mut self.play.digital;
        let keep = |card: &CardId| self.defs.contains_key(card) && !sampled.contains(card);
        for card in digital.edits.keys().filter(|c| !keep(c)) {
            if let Some(id) = self.zones.object_of_card(*card) {
                self.memories.clear_transient_choice(id, "intensity");
            }
        }
        digital.base.retain(|card, _| keep(card));
        digital.edits.retain(|card, _| keep(card));
        digital.changed.retain(|card, _| keep(card));
        digital.specialized.retain(keep);
        digital.before.retain(|card, _| keep(card));
    }

    pub(in crate::api) fn printed_card(&self, card: CardId) -> Option<&CardDefinitionDSL> {
        self.play
            .digital
            .base
            .get(&card)
            .or_else(|| self.defs.get(&card))
    }

    /// Notes a card that wasn't in the game as it began.
    pub(super) fn add_later(&mut self, card: CardId) {
        self.play.digital.added.insert(card);
    }
    /// Whether `card` was in the deck of its owner as the game began.
    pub(super) fn in_starting_deck(&self, card: CardId) -> bool {
        let marks = self.events.markers();
        !marks.is_token(card) && !marks.is_copy(card) && !self.play.digital.added.contains(&card)
    }
    /// The number of cards in the starting deck of `player`: leaders aren't part of it.
    pub(super) fn starting_deck_size(&self, player: PlayerId) -> i64 {
        let cards = self.defs.keys().filter(|&&card| {
            self.in_starting_deck(card)
                && !self.play.command.leaders.contains_key(&card)
                && self
                    .zones
                    .object_of_card(card)
                    .and_then(|id| self.zones.object(id))
                    .is_some_and(|o| o.owner == player)
        });
        i64::try_from(cards.count()).unwrap_or(i64::MAX)
    }
    /// Counts a cast spell that isn't from the starting deck of its caster.
    pub(super) fn note_foreign_cast(&mut self, caster: PlayerId, spell: ObjectId) {
        if self.format.digital_extensions.enabled
            && self
                .zones
                .object(spell)
                .is_some_and(|o| o.owner != caster || !self.in_starting_deck(o.card))
        {
            let n = self.play.digital.foreign_casts.entry(caster).or_default();
            *n = n.saturating_add(1);
        }
    }
    pub(super) fn foreign_casts(&self, player: PlayerId) -> i64 {
        let casts = &self.play.digital.foreign_casts;
        casts.get(&player).copied().unwrap_or_default()
    }
    /// What the last digital action found or made, for the FOLLOW_MOVE around it.
    pub(super) fn digital_results(&self) -> Vec<(ObjectId, Option<ObjectId>)> {
        let results = self.play.digital.results.iter();
        results.map(|&(old, new)| (old, Some(new))).collect()
    }
    /// The physical card of `ctx.source`, also after the object has left. An edit belongs to
    /// the card, not to the object.
    fn source_card(&self, ctx: &EvalContext) -> Option<CardId> {
        let id = ctx.source?;
        self.zones
            .object(id)
            .map(|o| o.card)
            .or_else(|| self.lki.get(id).map(crate::memory::LkiRecord::card))
    }
    /// The ability that is resolving, as the card of its source has it, and that card.
    fn this_ability(&self) -> Option<(CardId, AbilityAST)> {
        use crate::resolve::EntryKind;
        let stack = &self.play.stack;
        let entry = match self.play.hooks.resolving {
            Some(id) => stack.iter().find(|e| e.id == id)?,
            None => stack.last()?,
        };
        let source = entry.source?;
        let card = self
            .zones
            .object(source)
            .map(|o| o.card)
            .or_else(|| self.lki.get(source).map(crate::memory::LkiRecord::card))?;
        let found = |a: &&AbilityAST| match (&entry.kind, a) {
            (EntryKind::Triggered(t), AbilityAST::Triggered(a)) => {
                a.base.ability_id == t.ability_id
            }
            (EntryKind::Activated, AbilityAST::Activated(a)) => a.effect == entry.instructions,
            _ => false,
        };
        let def = self.defs.get(&card)?;
        let own = def.faces.iter().flat_map(|f| &f.abilities).find(found);
        own.cloned().map(|a| (card, a))
    }
    /// The registered cards among `keys` whose printed characteristics match `filter`.
    fn registered_matching<'a>(
        &self,
        ctx: &EvalContext,
        filter: &Map<String, Value>,
        keys: impl Iterator<Item = &'a String>,
    ) -> Result<Vec<String>, Interrupt> {
        use crate::layouts::LayoutQuery;
        use crate::objects::ManaValueContext;
        let whole = serde_json::from_value(Value::Object(filter.clone())).map_err(|_| invalid())?;
        let ObjectSelectorAST::Filter(selector) = whole else {
            return Err(invalid());
        };
        if selector.zones.is_some() {
            return Err(invalid());
        }
        let mut out = Vec::new();
        for key in keys {
            let Some(def) = self.catalog.get(key) else {
                continue;
            };
            let query = LayoutQuery::new(ZoneKind::Library);
            let Ok(printed) = crate::layouts::base_characteristics(def, &query, self.vocabulary)
            else {
                continue;
            };
            let size = |v: &Option<fineprint_dsl::expr::ValueExpressionAST>| match v {
                Some(fineprint_dsl::expr::ValueExpressionAST::Literal(n)) => Some(*n),
                Some(_) => Some(0),
                None => None,
            };
            let mut view = interp::ObjectView::new(
                ObjectId::new(u64::MAX),
                fineprint_dsl::expr::Zone::Library,
                ctx.controller,
                printed,
            );
            let c = &view.characteristics;
            view.mana_value = c.mana_value(ManaValueContext::OffStack);
            (view.power, view.toughness) = (size(&c.power), size(&c.toughness));
            view.keywords = c
                .abilities
                .iter()
                .filter_map(|a| match a {
                    AbilityAST::Keyword(k) => Some(k.keyword.clone()),
                    _ => None,
                })
                .collect();
            let fits = match &selector.predicate {
                None => true,
                Some(p) => {
                    interp::eval_predicate_object(self, ctx, p, &view).map_err(|_| invalid())?
                }
            };
            if fits {
                out.push(key.clone());
            }
        }
        Ok(out)
    }
    /// The definitions that a random card can come from: complete cards that a deck can hold.
    fn random_cards(&self) -> impl Iterator<Item = &String> {
        use fineprint_dsl::card::{LayoutBehavior, SupportStatus};
        let whole = |d: &CardDefinitionDSL| {
            matches!(
                d.support_status,
                SupportStatus::AutoParsed | SupportStatus::Verified
            ) && !matches!(d.layout, LayoutBehavior::Token | LayoutBehavior::DfcToken)
                && !crate::format::persona_intrigue::supplementary(d)
                && !crate::format::ext_carnival::supplementary(d)
                && !d.faces.first().is_none_or(|f| {
                    f.card_types.is_empty()
                        || f.card_types
                            .iter()
                            .any(|t| matches!(t.as_str(), "Dungeon" | "Emblem" | "Stickers"))
                })
        };
        let cards = self.catalog.iter();
        cards.filter(move |(_, d)| whole(d)).map(|(key, _)| key)
    }

    fn digital_base(&self, card: CardId) -> Result<CardDefinitionDSL, Interrupt> {
        self.printed_card(card).cloned().ok_or_else(invalid)
    }
    fn digital_edit(
        &mut self,
        card: CardId,
        update: impl FnOnce(&mut Edit),
    ) -> Result<(), Interrupt> {
        let original = self.digital_base(card)?;
        let digital = &mut self.play.digital;
        let edit = digital.edits.entry(card).or_default();
        update(edit);
        let changed = edit.apply(original.clone()).ok_or_else(invalid)?;
        digital.base.insert(card, original);
        digital
            .changed
            .insert(card, changed.definition_hash.clone());
        if let Some(value) = edit.intensity
            && let Some(object) = self.zones.object_of_card(card)
        {
            self.memories.get_mut_or_default(object).set_choice(
                "intensity",
                crate::memory::ChoiceValue::Number(i64::from(value)),
            );
        }
        Arc::make_mut(&mut self.defs).insert(card, changed);
        self.rebuild_statics()
    }
    pub(super) fn digital_clear(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        if !self
            .format
            .leader
            .as_ref()
            .is_some_and(|f| f.remove_perpetual_on_command_zone)
        {
            return Ok(());
        }
        let o = self.zones.object(id).ok_or_else(invalid)?;
        let card = o.card;
        if self.play.digital.edits.contains_key(&card)
            && replacement::ask(
                c,
                o.owner,
                id,
                ChoicePayload::ChooseOptionalTrigger {
                    description: "Remove perpetual changes?".into(),
                },
                ChoiceResponse::No,
            )? == ChoiceResponse::Yes
        {
            let original = self.digital_base(card)?;
            self.play.digital.edits.remove(&card);
            self.play
                .digital
                .changed
                .insert(card, original.definition_hash.clone());
            Arc::make_mut(&mut self.defs).insert(card, original);
        }
        Ok(())
    }
    #[cfg(test)]
    fn digital_move(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        to: ZoneKind,
    ) -> Result<ObjectId, Interrupt> {
        self.digital_request(out, c, object, MoveRequest::new(to))
    }
    fn digital_request(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        request: MoveRequest,
    ) -> Result<ObjectId, Interrupt> {
        let card = self.zones.object(object).ok_or_else(invalid)?.card;
        out.bus.push(self.emit(
            c,
            EventBatch::from_events(vec![GameEvent::ZoneChange {
                object,
                request,
                cause: ZoneChangeCause::Other,
            }]),
        )?);
        self.zones.object_of_card(card).ok_or_else(invalid)
    }
    fn conjure(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        def: CardDefinitionDSL,
        destination: Destination,
    ) -> Result<CardId, Interrupt> {
        let created =
            self.conjure_group(out, c, p, std::iter::once(def), (destination, vec![], None))?;
        created.into_iter().next().ok_or_else(invalid)
    }

    // The caller reserves the entire group before producing any cards.
    // Cards entering together get one entry batch and one observation.
    fn conjure_group(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        p: PlayerId,
        defs: impl ExactSizeIterator<Item = CardDefinitionDSL>,
        (destination, counters, host): NewCards,
    ) -> Result<Vec<CardId>, Interrupt> {
        let count = defs.len();
        if count == 0 {
            return Ok(Vec::new());
        }
        let to = match destination {
            Destination::Hand
            | Destination::Battlefield
            | Destination::BattlefieldTapped
            | Destination::BattlefieldAttacking => ZoneKind::Hand,
            Destination::Library | Destination::RandomTop(_) => ZoneKind::Library,
            Destination::Graveyard => ZoneKind::Graveyard,
            Destination::Exile | Destination::ExileFaceDown => ZoneKind::Exile,
        };
        let prefix = if let Destination::RandomTop(n) = destination {
            let width = (n.get() as usize).min(self.library(p).len().saturating_add(count));
            Some(width.checked_sub(count).ok_or_else(invalid)?)
        } else {
            None
        };
        let mut created = Vec::with_capacity(count);
        let mut entries = Vec::new();
        for (index, def) in defs.enumerate() {
            let card = self.game.issue_card_id().map_err(|_| invalid())?;
            self.add_later(card);
            self.play
                .digital
                .changed
                .insert(card, def.definition_hash.clone());
            Arc::make_mut(&mut self.defs).insert(card, def);
            let mut request = MoveRequest::new(to);
            request.face_down = matches!(destination, Destination::ExileFaceDown);
            if let Some(older) = prefix {
                // Insert among the old prefix and earlier insertions.
                // Each possible final ordered sample has equal weight.
                let slots = older + index + 1;
                let at = if slots == 1 {
                    0
                } else {
                    self.random_below(slots as u64) as usize
                };
                request.position = crate::zones::Position::Index(at);
            }
            let id = self
                .zones
                .create_object(&mut self.ids, card, p, request)
                .map_err(|_| invalid())?;
            if on_battlefield(&destination) {
                entries.push(GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                });
            }
            created.push(card);
        }
        if to == ZoneKind::Library {
            self.play
                .knowledge
                .on_library_changed(&self.zones, p)
                .map_err(|_| invalid())?;
        }
        if !entries.is_empty() {
            let before = self.clone();
            self.assemble_entry(&before, |w| {
                let batch = EventBatch::from_events(entries);
                let attacking = matches!(destination, Destination::BattlefieldAttacking);
                let tapped = attacking || matches!(destination, Destination::BattlefieldTapped);
                let report = if tapped || !counters.is_empty() || host.is_some() {
                    let seed = super::instructions::MoveEntry {
                        attached_to: host
                            .map(|id| vec![crate::permanent::AttachTarget::Permanent(id)]),
                        origins: created
                            .iter()
                            .filter_map(|&card| w.zones.object_of_card(card))
                            .collect(),
                        counters,
                        tapped,
                        becomes: Vec::new(),
                        flipped: false,
                        creature_counters: Vec::new(),
                    };
                    let previous = w.play.hooks.entering.replace(seed);
                    let report = w.emit(c, batch);
                    w.play.hooks.entering = previous;
                    report?
                } else {
                    w.emit(c, batch)?
                };
                out.bus.push(report);
                if attacking {
                    let entered: Vec<_> = created
                        .iter()
                        .filter_map(|&card| w.zones.object_of_card(card))
                        .filter(|id| w.permanents.get(*id).is_some())
                        .collect();
                    w.put_attacking(c, &entered, None)?;
                }
                Ok(())
            })?;
        }
        Ok(created)
    }
    // Validate the complete change before making a random or hidden choice.
    // Both deltas are captured once for the entire batch.
    fn card_change(
        &self,
        ctx: &EvalContext,
        change: CardChange,
    ) -> Result<impl Fn(&mut Edit) + use<>, Interrupt> {
        let CardChange {
            power,
            toughness,
            power_change,
            toughness_change,
            keywords,
            abilities,
            remove_abilities,
            base_power,
            base_toughness,
            set_card_types,
            set_subtypes,
            add_card_types,
            add_subtypes,
            add_supertypes,
            colors,
            mana_cost,
            protection_of,
            gain_this_ability,
            lose_this_ability,
        } = change;
        // Evaluate both deltas before editing any of the selected
        // cards. Only a single source of each delta is permitted.
        let delta =
            |fixed: i32, change: Option<fineprint_dsl::expr::ValueExpressionAST>| match change {
                None => Ok(fixed),
                Some(expr) if fixed == 0 => {
                    let amount = interp::eval_value(self, ctx, &expr).map_err(|_| invalid())?;
                    i32::try_from(amount).map_err(|_| invalid())
                }
                Some(_) => Err(invalid()),
            };
        let power = delta(power, power_change)?;
        let toughness = delta(toughness, toughness_change)?;
        let base = |amount: Option<Amount>| match amount {
            None => Ok(None),
            Some(Amount::Fixed(n)) => Ok(Some(n)),
            Some(Amount::Expr(expr)) => {
                let n = interp::eval_value(self, ctx, &expr).map_err(|_| invalid())?;
                i32::try_from(n).map(Some).map_err(|_| invalid())
            }
        };
        let base_power = base(base_power)?;
        let base_toughness = base(base_toughness)?;
        let mut abilities = abilities;
        // CR 702.16a. The same qualities, however many of the objects have them.
        if let Some(selector) = protection_of {
            let found = interp::select_objects(self, ctx, &selector).map_err(|_| invalid())?;
            let mut known = Vec::new();
            for view in found
                .items
                .into_iter()
                .filter_map(|id| InterpEnv::object(self, id))
            {
                for ability in &view.characteristics.abilities {
                    if let AbilityAST::Keyword(k) = ability
                        && k.keyword == "PROTECTION"
                        && !known.contains(&k.params)
                    {
                        known.push(k.params.clone());
                        abilities.push(ability.clone());
                    }
                }
            }
        }
        let mut lost = None;
        if gain_this_ability || lose_this_ability {
            let (card, own) = self.this_ability().ok_or_else(invalid)?;
            if gain_this_ability {
                abilities.push(own.clone());
            }
            if lose_this_ability {
                lost = Some((self.digital_base(card)?, own.base().ability_id.clone()));
            }
        }
        if abilities.iter().any(|a| {
            // A keyword that no rule carries out is refused, with its parameters.
            matches!(a, AbilityAST::Spell(_))
                || matches!(a, AbilityAST::Keyword(k) if {
                    let mut probe = k.clone();
                    if crate::format::digital_1::priced_from_card(k)
                        && let Some(params) = &mut probe.params
                    {
                        params.remove("costFromMana");
                        let cost = crate::keywords::mana_cost_param(&k.keyword, &serde_json::json!("{1}"));
                        params.insert("cost".into(), cost);
                    }
                    crate::keywords::ALL_KEYWORDS.expand(&probe).is_err()
                })
                || a.base().link_ids.is_some()
                || serde_json::to_string(a).is_ok_and(|s| s.contains("ability.resolutionThisTurn."))
        }) {
            return Err(invalid());
        }
        // No opaque grants: every spelling here has a parameterless
        // runtime keyword implementation. Do this before any choice.
        if keywords.iter().any(|keyword| {
            !matches!(
                keyword.as_str(),
                "FLYING"
                    | "HASTE"
                    | "LIFELINK"
                    | "DEATHTOUCH"
                    | "FLASH"
                    | "FIRST_STRIKE"
                    | "DOUBLE_STRIKE"
                    | "TRAMPLE"
                    | "MENACE"
                    | "REACH"
                    | "VIGILANCE"
                    | "INDESTRUCTIBLE"
                    | "HEXPROOF"
                    | "DEFENDER"
                    | "BATTLE_CRY"
                    | "SKULK"
                    | "SHADOW"
                    | "FEAR"
                    | "INTIMIDATE"
                    | "STORM"
                    | crate::keywords::PRISMATIC
            )
        }) {
            return Err(invalid());
        }
        let known = [
            "Artifact",
            "Battle",
            "Creature",
            "Enchantment",
            "Instant",
            "Land",
            "Luminary",
            "Sorcery",
            "Kindred",
        ];
        let types = set_card_types.iter().flatten().chain(&add_card_types);
        if types.into_iter().any(|t| !known.contains(&t.as_str()))
            || set_card_types.as_ref().is_some_and(Vec::is_empty)
            || colors
                .iter()
                .flatten()
                .any(|c| !matches!(c.as_str(), "W" | "U" | "B" | "R" | "G"))
        {
            return Err(invalid());
        }
        let types = crate::format::digital_1::TypeChange {
            set_card_types,
            set_subtypes,
            card_types: add_card_types,
            subtypes: add_subtypes,
            supertypes: add_supertypes,
        };
        let types = (types != Default::default()).then_some(types);
        Ok(move |e: &mut Edit| {
            if let Some(value) = base_power {
                e.base_power = Some(value);
                e.power = 0;
            }
            if let Some(value) = base_toughness {
                e.base_toughness = Some(value);
                e.toughness = 0;
            }
            e.types.extend(types.clone());
            if colors.is_some() {
                e.colors.clone_from(&colors);
            }
            if mana_cost.is_some() {
                e.mana_cost.clone_from(&mana_cost);
                e.mana.clear();
            }
            if let Some((printed, id)) = &lost {
                e.lose(printed, id);
            }
            if remove_abilities {
                e.remove_abilities = true;
                e.keywords.clear();
                e.grants.clear();
                e.dropped.clear();
            }
            e.grants.extend(abilities.iter().cloned());
            e.keywords.extend(keywords.iter().cloned());
            e.power = e.power.saturating_add(power);
            e.toughness = e.toughness.saturating_add(toughness);
        })
    }

    pub(super) fn digital_action(
        &mut self,
        out: &mut NativeOutput,
        c: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &BTreeMap<String, Value>,
    ) -> Result<(), Interrupt> {
        if !self.format.digital_extensions.enabled {
            return Err(invalid());
        }
        let action = crate::format::digital_2::parse(params).ok_or_else(invalid)?;
        self.play.digital.results.clear();
        let p = ctx.controller;
        let selected = |w: &World, s: &ObjectSelectorAST| -> Result<Vec<CardId>, Interrupt> {
            Ok(interp::select_objects(w, ctx, s)
                .map_err(|_| invalid())?
                .items
                .into_iter()
                .filter_map(|id| w.zones.object(id).map(|o| o.card))
                .collect())
        };
        let quantity = |w: &World,
                        expr: Option<fineprint_dsl::expr::ValueExpressionAST>|
         -> Result<usize, Interrupt> {
            let Some(expr) = expr else { return Ok(1) };
            let n = interp::eval_value(w, ctx, &expr).map_err(|_| invalid())?;
            usize::try_from(n.max(0)).map_err(|_| invalid())
        };
        // Who makes the cards: the controller, unless the action names players.
        let makers =
            |w: &World, player: Option<PlayerSelectorAST>| -> Result<Vec<PlayerId>, Interrupt> {
                let Some(selector) = player else {
                    return Ok(vec![p]);
                };
                Ok(interp::resolve_players(w, ctx, &selector)
                    .map_err(|_| invalid())?
                    .items)
            };
        // The counters matter only on the battlefield.
        let with = |w: &World,
                    zone: Option<Destination>,
                    counters: Option<EntryCounters>|
         -> Result<NewCards, Interrupt> {
            let zone = zone.unwrap_or_default();
            let entering = on_battlefield(&zone);
            if counters.is_some() && !entering {
                return Err(invalid());
            }
            Ok((zone, w.entry_amounts(ctx, counters)?, None))
        };
        let draft = matches!(&action, Action::Draft { .. });
        // The new cards, each with the player who made it.
        let mut created: Vec<(PlayerId, CardId)> = Vec::new();
        let mut then_edit = None;
        let mut deploy = None;
        match action {
            Action::Conjure {
                definition,
                zone,
                count,
                player,
                entry_counters,
                attached_to,
                then_edit: change,
            } => {
                then_edit = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                let count = quantity(self, count)?;
                let mut to = with(self, zone, entry_counters)?;
                if let Some(host) = attached_to {
                    let found = interp::select_objects(self, ctx, &host)
                        .map_err(|_| invalid())?
                        .items;
                    let [host] = found.as_slice() else {
                        // CR 303.4i. Nothing is there to be attached to.
                        return if found.is_empty() {
                            Ok(())
                        } else {
                            Err(invalid())
                        };
                    };
                    if !on_battlefield(&to.0) || self.permanents.get(*host).is_none() {
                        return Err(invalid());
                    }
                    to.2 = Some(*host);
                }
                let def = self.catalog.get(&definition).cloned().ok_or_else(invalid)?;
                for who in makers(self, player)? {
                    self.reserve_objects(count)?;
                    let defs = std::iter::repeat_n(def.clone(), count);
                    let cards = self.conjure_group(out, c, who, defs, to.clone())?;
                    created.extend(cards.into_iter().map(|card| (who, card)));
                }
            }
            Action::DuplicateOutside {
                filter,
                count,
                zone,
            } => {
                let count = quantity(self, count)?;
                let to = with(self, zone, None)?;
                // Chosen even if the count is 0, as the text says.
                let Some(definition) = self.choose_outside(c, ctx, &filter)? else {
                    return Ok(());
                };
                let def = self.catalog.get(&definition).cloned().ok_or_else(invalid)?;
                self.reserve_objects(count)?;
                let defs = std::iter::repeat_n(def, count);
                let cards = self.conjure_group(out, c, p, defs, to)?;
                created.extend(cards.into_iter().map(|card| (p, card)));
            }
            Action::ConjureRandom {
                objects,
                token: true,
                count,
                player: None,
                zone: None,
                entry_counters: None,
                then_edit: None,
            } => {
                let count = quantity(self, count)?;
                let pool = self.registered_matching(ctx, &objects, self.random_cards())?;
                if pool.is_empty() || count == 0 {
                    return Ok(());
                }
                self.reserve_objects(count)?;
                let mut events = Vec::with_capacity(count);
                for _ in 0..count {
                    let at = self.random_below(pool.len() as u64) as usize;
                    let def = self.catalog[&pool[at]].clone();
                    let card = self.game.issue_card_id().map_err(|_| invalid())?;
                    Arc::make_mut(&mut self.defs).insert(card, def);
                    events.push(GameEvent::CreateToken {
                        owner: p,
                        card,
                        controller: None,
                    });
                }
                let before = self.clone();
                let batch = EventBatch::from_events(events);
                let report =
                    self.assemble_entry(&before, |w| w.work_scope(|w| w.emit(c, batch)))?;
                out.bus.push(report);
                return Ok(());
            }
            // Tokens have no zone, player, counters or edit to name.
            Action::ConjureRandom { token: true, .. } => return Err(invalid()),
            Action::ConjureRandom {
                objects,
                token: false,
                zone,
                count,
                player,
                entry_counters,
                then_edit: change,
            } => {
                then_edit = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                let count = quantity(self, count)?;
                let to = with(self, zone, entry_counters)?;
                let pool = self.registered_matching(ctx, &objects, self.random_cards())?;
                if pool.is_empty() || count == 0 {
                    return Ok(());
                }
                for who in makers(self, player)? {
                    self.reserve_objects(count)?;
                    // Each one is picked anew, so two can be the same.
                    let defs = (0..count)
                        .map(|_| {
                            let at = self.random_below(pool.len() as u64) as usize;
                            self.catalog[&pool[at]].clone()
                        })
                        .collect::<Vec<_>>();
                    let cards = self.conjure_group(out, c, who, defs.into_iter(), to.clone())?;
                    created.extend(cards.into_iter().map(|card| (who, card)));
                }
            }
            Action::Duplicate {
                objects,
                zone,
                player,
                entry_counters,
                link_id,
                random_per_player,
                then_edit: change,
            } => {
                then_edit = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                let to = with(self, zone, entry_counters)?;
                let makers = makers(self, player)?;
                let groups = if let Some(amount) = random_per_player {
                    let amount = quantity(self, Some(amount))?;
                    let mut groups = Vec::new();
                    for &who in &makers {
                        let mut theirs = ctx.clone();
                        theirs.controller = who;
                        let found = interp::select_objects(self, &theirs, &objects);
                        let mut left = found.map_err(|_| invalid())?.items;
                        left.sort_unstable();
                        let mut cards = Vec::new();
                        while cards.len() < amount && !left.is_empty() {
                            let at = self.random_below(left.len() as u64) as usize;
                            let id = left.remove(at);
                            cards.extend(self.zones.object(id).map(|o| o.card));
                        }
                        groups.push(cards);
                    }
                    groups
                } else {
                    vec![selected(self, &objects)?; makers.len()]
                };
                for (who, cards) in makers.into_iter().zip(groups) {
                    let defs = cards
                        .into_iter()
                        .map(|card| self.digital_base(card))
                        .collect::<Result<Vec<_>, _>>()?;
                    self.reserve_objects(defs.len())?;
                    let cards = self.conjure_group(out, c, who, defs.into_iter(), to.clone())?;
                    created.extend(cards.into_iter().map(|card| (who, card)));
                }
                if let Some(link) = link_id {
                    if link.trim().is_empty() || !matches!(to.0, Destination::Exile) {
                        return Err(invalid());
                    }
                    let ids = created
                        .iter()
                        .filter_map(|(_, card)| self.zones.object_of_card(*card))
                        .collect();
                    crate::effects::FlowHost::remember(
                        self,
                        ctx.source,
                        &link,
                        fineprint_dsl::effect::MemoryStore::Linked,
                        crate::effects::Remembered::Objects(ids),
                    )
                    .map_err(Interrupt::Error)?;
                }
            }
            Action::Seek {
                top,
                objects,
                player,
                count,
                put_onto_battlefield,
                then_move_to,
                then_edit: change,
            } => {
                let change = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                if [
                    put_onto_battlefield.is_some(),
                    then_move_to.is_some(),
                    change.is_some(),
                ]
                .into_iter()
                .filter(|yes| *yes)
                .count()
                    > 1
                {
                    return Err(invalid());
                }
                let count = quantity(self, count)?;
                let players = if let Some(selector) = player {
                    interp::resolve_players(self, ctx, &selector)
                        .map_err(|_| invalid())?
                        .items
                } else {
                    vec![p]
                };
                let matched = objects
                    .map(|filter| {
                        interp::select_objects(self, ctx, &filter)
                            .map(|s| {
                                s.items
                                    .into_iter()
                                    .collect::<std::collections::BTreeSet<_>>()
                            })
                            .map_err(|_| invalid())
                    })
                    .transpose()?;
                let mut candidates = Vec::new();
                let mut total = 0usize;
                for who in players {
                    let available = self
                        .library(who)
                        .into_iter()
                        .take(top.map_or(usize::MAX, |n| n.get() as usize))
                        .enumerate()
                        .filter(|(_, o)| matched.as_ref().is_none_or(|set| set.contains(o)))
                        .collect::<Vec<_>>();
                    total = total
                        .checked_add(count.min(available.len()))
                        .ok_or_else(invalid)?;
                    candidates.push((who, available));
                }
                if total == 0 {
                    return Ok(());
                }
                self.reserve_objects(total)?;
                // Select without replacement, from the original libraries. A
                // replacement must never make a card eligible a second time.
                let mut chosen = Vec::with_capacity(total);
                for (who, mut available) in candidates {
                    for _ in 0..count.min(available.len()) {
                        let i = self.random_below(available.len() as u64) as usize;
                        let (index, old) = available.swap_remove(i);
                        let card = self.zones.object(old).ok_or_else(invalid)?.card;
                        chosen.push((who, index, old, card));
                    }
                }
                let before = self.play.knowledge.clone();
                let zones = self.zones.clone();
                let moves = chosen
                    .iter()
                    .map(|&(_, _, old, _)| GameEvent::ZoneChange {
                        object: old,
                        request: MoveRequest::new(ZoneKind::Hand),
                        cause: ZoneChangeCause::Other,
                    })
                    .collect();
                out.bus.push(self.emit(c, EventBatch::from_events(moves))?);
                let mut changed = BTreeMap::<PlayerId, usize>::new();
                let mut found = Vec::new();
                for (who, index, old, card) in chosen {
                    let Some(new) = self.zones.object_of_card(card) else {
                        continue;
                    };
                    if old == new {
                        continue;
                    }
                    changed
                        .entry(who)
                        .and_modify(|n| *n = (*n).min(index))
                        .or_insert(index);
                    if self.zones.contents(ZoneId::Hand(who)).contains(&new) {
                        found.push((who, old, new, card));
                    }
                }
                for (who, index) in changed {
                    let library = self.library(who);
                    for viewer in self.zones.players() {
                        for (i, id) in before.position_known(&zones, viewer, who) {
                            if i < index && library.get(i) == Some(&id) {
                                self.play
                                    .knowledge
                                    .set_position_known(&self.zones, viewer, who, i, id)
                                    .map_err(|_| invalid())?;
                            }
                        }
                    }
                }
                if found.is_empty() {
                    return Ok(());
                }
                let events = found
                    .iter()
                    .map(|&(who, old, new, _)| {
                        TriggerEvent::new(vec![EventKind::Sought])
                            .with_player(who)
                            .with_object(Some(old), Some(new))
                    })
                    .collect::<Vec<_>>();
                self.detect_events(&events)?;
                self.play.digital.results =
                    found.iter().map(|&(_, old, new, _)| (old, new)).collect();
                if let Some(change) = change {
                    for (_, _, _, card) in found {
                        self.digital_edit(card, &change)?;
                    }
                    return Ok(());
                }
                let (to, cause) = match (put_onto_battlefield, then_move_to) {
                    (Some(_), None) => (ZoneKind::Battlefield, ZoneChangeCause::Other),
                    (None, Some(AfterSeek::Exile)) => (ZoneKind::Exile, ZoneChangeCause::Exile),
                    (None, Some(AfterSeek::Graveyard)) => {
                        (ZoneKind::Graveyard, ZoneChangeCause::Other)
                    }
                    _ => return Ok(()),
                };
                let moves = found
                    .iter()
                    .map(|&(_, _, new, _)| GameEvent::ZoneChange {
                        object: new,
                        request: MoveRequest::new(to),
                        cause,
                    })
                    .collect();
                let before = self.clone();
                self.assemble_entry(&before, |w| {
                    let batch = EventBatch::from_events(moves);
                    let report = if matches!(put_onto_battlefield, Some(Entry::Tapped)) {
                        let origins = found.iter().map(|&(_, _, id, _)| id).collect();
                        w.with_tapped_entries(origins, |w| w.emit(c, batch))?
                    } else {
                        w.emit(c, batch)?
                    };
                    out.bus.push(report);
                    Ok(())
                })?;
                self.play.digital.results = found
                    .iter()
                    .filter_map(|&(_, old, _, card)| Some((old, self.zones.object_of_card(card)?)))
                    .collect();
            }
            Action::ConjureFromBook {
                spellbook,
                mut pool,
                random,
                all,
                zone,
                player,
                count,
                filter,
                entry_counters,
                then_edit: change,
            } => {
                then_edit = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                // A full-book choice has no three-card shortlist. Reject missing
                // or duplicate members before randomness or private disclosure.
                pool.sort_unstable();
                if spellbook.is_empty()
                    || pool.is_empty()
                    || pool.windows(2).any(|pair| pair[0] == pair[1])
                    || pool
                        .iter()
                        .any(|k| k.is_empty() || !self.catalog.contains_key(k))
                {
                    return Err(invalid());
                }
                if all && (random || count.is_some()) {
                    return Err(invalid());
                }
                let to = with(self, zone, entry_counters)?;
                let count = quantity(self, count)?;
                if let Some(filter) = filter {
                    pool = self.registered_matching(ctx, &filter, pool.iter())?;
                }
                for who in makers(self, player)? {
                    let mut left = pool.clone();
                    let mut keys = Vec::new();
                    if all {
                        keys = std::mem::take(&mut left);
                    }
                    // The cards of one instruction differ. A short book gives what it has.
                    while !all && keys.len() < count && !left.is_empty() {
                        let at = if random {
                            self.random_below(left.len() as u64) as usize
                        } else {
                            pick(c, ctx, p, &spellbook, left.clone())?
                        };
                        keys.push(left.remove(at));
                    }
                    self.reserve_objects(keys.len())?;
                    let defs = keys
                        .iter()
                        .map(|key| self.catalog[key].clone())
                        .collect::<Vec<_>>();
                    let cards = self.conjure_group(out, c, who, defs.into_iter(), to.clone())?;
                    created.extend(cards.into_iter().map(|card| (who, card)));
                }
            }
            Action::Draft {
                spellbook,
                mut pool,
                twice,
                put_onto_battlefield,
                choose_one,
                player,
                then_edit: change,
            } => {
                if (choose_one && (!twice || put_onto_battlefield.is_none()))
                    || (change.is_some() && put_onto_battlefield.is_some())
                    || spellbook.is_empty()
                    || pool.is_empty()
                    || pool.iter().any(|k| !self.catalog.contains_key(k))
                {
                    return Err(invalid());
                }
                then_edit = change
                    .map(|edit| self.card_change(ctx, *edit))
                    .transpose()?;
                let count: usize = if twice { 2 } else { 1 };
                pool.sort();
                pool.dedup();
                let drafters = makers(self, player)?;
                self.reserve_objects(count.checked_mul(drafters.len()).ok_or_else(invalid)?)?;
                for who in drafters
                    .into_iter()
                    .flat_map(|who| std::iter::repeat_n(who, count))
                {
                    // Each offer samples the same full book independently.
                    let mut offer = pool.clone();
                    self.game.prng_mut().shuffle(&mut offer);
                    offer.truncate(3);
                    let chosen = pick(c, ctx, who, &spellbook, offer.clone())?;
                    let card = self.conjure(
                        out,
                        c,
                        who,
                        self.catalog[&offer[chosen]].clone(),
                        Destination::Hand,
                    )?;
                    // Drafting twice is two occurrences, even if their
                    // follow-up deploys both results simultaneously.
                    self.detect_events(&[TriggerEvent::new(vec![EventKind::Conjured])
                        .with_player(who)
                        .with_object(None, self.zones.object_of_card(card))])?;
                    created.push((who, card));
                }
                deploy = put_onto_battlefield.map(|entry| (entry, choose_one));
            }
            Action::Specialize {
                objects,
                variants,
                payment_order,
            } => {
                let paid = if let Some(order) = payment_order {
                    let Some(interp::ChosenValue::Number(branch)) =
                        ctx.chosen.get("activation.alternative")
                    else {
                        return Err(invalid());
                    };
                    if order.len() != variants.len()
                        || !(2..=32).contains(&order.len())
                        || order
                            .iter()
                            .collect::<std::collections::BTreeSet<_>>()
                            .len()
                            != order.len()
                        || order.iter().any(|key| !variants.contains_key(key))
                    {
                        return Err(invalid());
                    }
                    Some(
                        order
                            .get(usize::try_from(*branch).map_err(|_| invalid())?)
                            .ok_or_else(invalid)?
                            .clone(),
                    )
                } else {
                    None
                };
                if variants.is_empty()
                    || variants.values().any(|key| !self.catalog.contains_key(key))
                {
                    return Err(invalid());
                }
                self.note_definitions();
                let mut events = Vec::new();
                for card in selected(self, &objects)? {
                    if self.play.digital.specialized.contains(&card) {
                        continue;
                    }
                    let key = if let Some(choice) = &paid {
                        variants.get(choice)
                    } else {
                        let i = pick(c, ctx, p, "Specialize", variants.keys().cloned().collect())?;
                        variants.values().nth(i)
                    }
                    .ok_or_else(invalid)?;
                    let def = self.catalog.get(key).ok_or_else(invalid)?.clone();
                    let before = self.digital_base(card)?;
                    self.play.digital.before.insert(card, before);
                    self.play.digital.base.insert(card, def);
                    self.play.digital.specialized.insert(card);
                    self.digital_edit(card, |_| {})?;
                    if let Some(id) = self.zones.object_of_card(card) {
                        events.push(
                            TriggerEvent::new(vec![EventKind::Specialized])
                                .with_player(p)
                                .with_object(Some(id), Some(id)),
                        );
                    }
                }
                if !events.is_empty() {
                    self.detect_events(&events)?;
                }
            }
            Action::Unspecialize { objects } => {
                self.note_definitions();
                let mut changed = Vec::new();
                for card in selected(self, &objects)? {
                    if !self.play.digital.specialized.remove(&card) {
                        continue;
                    }
                    let before = self.play.digital.before.remove(&card);
                    let def = before.ok_or_else(invalid)?;
                    self.play.digital.base.insert(card, def);
                    // Perpetual changes stay with the physical card.
                    self.digital_edit(card, |_| {})?;
                    changed.extend(self.zones.object_of_card(card).map(|id| (id, id)));
                }
                self.play.digital.results = changed;
            }
            Action::DoubleTeam => {
                let Some(card) = ctx
                    .source
                    .and_then(|id| self.zones.object(id))
                    .map(|o| o.card)
                else {
                    return Ok(());
                };
                if !self.events.markers().is_token(card)
                    && !self
                        .play
                        .digital
                        .edits
                        .get(&card)
                        .is_some_and(|e| e.team_spent && !e.has_team())
                {
                    self.reserve_objects(1)?;
                    let other =
                        self.conjure(out, c, p, self.digital_base(card)?, Destination::Hand)?;
                    created.push((p, other));
                    for id in [card, other] {
                        self.digital_edit(id, Edit::spend_team)?;
                    }
                }
            }
            Action::Perpetual {
                objects,
                choose,
                change,
            } => {
                use crate::effects::{ObjectChoice, choose_objects};
                use fineprint_dsl::{
                    choice::{ChoiceKind, ChoiceSpec},
                    expr::ReferenceAST,
                };
                let change = self.card_change(ctx, *change)?;
                let cards = if let Some(choice) = choose {
                    let mut spec = ChoiceSpec::new(
                        PlayerSelectorAST::Ref(ReferenceAST::Controller),
                        ChoiceKind::Objects,
                    );
                    spec.hidden = Some(true);
                    spec.reveal_to = Some(spec.chooser.clone());
                    spec.random = Some(matches!(choice, PhysicalChoice::Random));
                    let candidates = interp::select_objects(self, ctx, &objects)
                        .map_err(|_| invalid())?
                        .items;
                    let chosen = choose_objects(
                        self,
                        c,
                        ctx,
                        ObjectChoice {
                            spec: Some(&spec),
                            default_chooser: p,
                            candidates,
                            min: 1,
                            max: 1,
                            cr: "EXT-DIGITAL 1.0",
                        },
                    )?;
                    chosen
                        .into_iter()
                        .filter_map(|id| self.zones.object(id).map(|o| o.card))
                        .collect()
                } else {
                    selected(self, &objects)?
                };
                for card in cards {
                    self.digital_edit(card, &change)?;
                }
            }
            Action::Incorporate {
                objects,
                mana,
                power,
                toughness,
            } => {
                for card in selected(self, &objects)? {
                    self.digital_edit(card, |e| {
                        e.power = e.power.saturating_add(power);
                        e.toughness = e.toughness.saturating_add(toughness);
                        e.mana.push(mana.clone());
                    })?;
                }
            }
            Action::Intensify { group, amount } => {
                use crate::format::digital_2::IntensityGroup;
                let amount = quantity(self, amount)?;
                let amount = i32::try_from(amount).map_err(|_| invalid())?;
                // The value belongs to the card, wherever that is by now. A token has none.
                let Some(source) = self.source_card(ctx) else {
                    return Ok(());
                };
                let Some(original) = self.defs.get(&source).and_then(|d| d.faces.first()) else {
                    return Ok(());
                };
                let mut selected = Vec::new();
                // Record recipients before applying the first edit. Each
                // Chorus card has a separate printed starting intensity.
                for id in self.zones.all_object_ids() {
                    let Some(card) = self.zones.object(id) else {
                        continue;
                    };
                    if self.events.markers().is_token(card.card)
                        || self.events.markers().is_copy(card.card)
                    {
                        continue;
                    }
                    let Some(face) = self.defs.get(&card.card).and_then(|d| d.faces.first()) else {
                        continue;
                    };
                    let affected = match group {
                        IntensityGroup::SelfCard => card.card == source,
                        IntensityGroup::SameName => card.owner == p && face.name == original.name,
                        IntensityGroup::Chorus => {
                            card.owner == p && face.subtypes.iter().any(|t| t == "Chorus")
                        }
                    };
                    if affected {
                        let initial = crate::format::digital_1::initial_intensity(&face.abilities);
                        selected.push((card.card, initial));
                    }
                }
                for (card, initial) in selected {
                    self.digital_edit(card, |edit| {
                        edit.intensity =
                            Some(edit.intensity.unwrap_or(initial).saturating_add(amount));
                    })?;
                }
            }
            Action::Intensity {
                objects,
                initial,
                delta,
            } => {
                for card in selected(self, &objects)? {
                    self.digital_edit(card, |e| {
                        e.intensity = Some(e.intensity.unwrap_or(initial).saturating_add(delta))
                    })?;
                }
            }
            Action::Heist { player } => {
                for victim in interp::resolve_players(self, ctx, &player)
                    .map_err(|_| invalid())?
                    .items
                {
                    if !self.opponents(p, victim) {
                        continue;
                    }
                    let mut cards = self.library(victim);
                    cards.retain(|id| {
                        self.object(*id)
                            .is_some_and(|o| !o.characteristics.card_types.contains("Land"))
                    });
                    if cards.is_empty() {
                        continue;
                    }
                    self.game.prng_mut().shuffle(&mut cards);
                    cards.truncate(3);
                    let labels = cards
                        .iter()
                        .enumerate()
                        .map(|(i, id)| {
                            let card = self.zones.object(*id).ok_or_else(invalid)?.card;
                            Ok(format!(
                                "{} {}",
                                i + 1,
                                self.defs.get(&card).ok_or_else(invalid)?.card_def_id
                            ))
                        })
                        .collect::<Result<_, Interrupt>>()?;
                    let i = pick(c, ctx, p, "Heist", labels)?;
                    // The choice is private, so the card stays face down. CR 406.3: its
                    // chooser may keep looking at it.
                    let request = MoveRequest {
                        face_down: true,
                        ..MoveRequest::new(ZoneKind::Exile)
                    };
                    let object = self.digital_request(out, c, cards[i], request)?;
                    if let Some(exiled) = self
                        .zones
                        .object(object)
                        .copied()
                        .filter(|o| o.zone == ZoneId::Exile)
                    {
                        if exiled.face_down {
                            self.play
                                .knowledge
                                .grant_look(&self.zones, object, p)
                                .map_err(|_| invalid())?;
                        }
                        self.grant_play_permission(
                            PlayPermission {
                                limit: None,
                                object,
                                who: p,
                                also_as: None,
                                exile_on_graveyard: false,
                                until_next_grant: false,
                                enters_tapped: false,
                                only_if: None,
                                source: ctx.source,
                                granted_by: p,
                            },
                            &DurationAST::Permanent,
                        )?;
                    }
                }
            }
        }
        if !created.is_empty() && !draft {
            let events = created
                .iter()
                .map(|&(who, card)| {
                    TriggerEvent::new(vec![EventKind::Conjured])
                        .with_player(who)
                        .with_object(None, self.zones.object_of_card(card))
                })
                .collect::<Vec<_>>();
            self.detect_events(&events)?;
        }
        if let Some(change) = then_edit {
            for &(_, card) in &created {
                self.digital_edit(card, &change)?;
            }
        }
        let made: Vec<CardId> = created.iter().map(|&(_, card)| card).collect();
        if let Some((entry, choose_one)) = deploy {
            let mut results = created
                .into_iter()
                .filter_map(|(who, card)| Some((who, self.zones.object_of_card(card)?)))
                .filter(|(who, id)| self.zones.contents(ZoneId::Hand(*who)).contains(id))
                .map(|(_, id)| id)
                .collect::<Vec<_>>();
            if choose_one && results.len() > 1 {
                use crate::effects::{ObjectChoice, choose_objects};
                use fineprint_dsl::{
                    choice::{ChoiceKind, ChoiceSpec},
                    expr::ReferenceAST,
                };
                let mut spec = ChoiceSpec::new(
                    PlayerSelectorAST::Ref(ReferenceAST::Controller),
                    ChoiceKind::Objects,
                );
                spec.hidden = Some(true);
                spec.reveal_to = Some(spec.chooser.clone());
                results = choose_objects(
                    self,
                    c,
                    ctx,
                    ObjectChoice {
                        spec: Some(&spec),
                        default_chooser: p,
                        candidates: results,
                        min: 1,
                        max: 1,
                        cr: "EXT-DIGITAL 1.0",
                    },
                )?;
            }
            if !results.is_empty() {
                let moves = results
                    .iter()
                    .copied()
                    .map(|object| GameEvent::ZoneChange {
                        object,
                        request: MoveRequest::new(ZoneKind::Battlefield),
                        cause: ZoneChangeCause::Other,
                    })
                    .collect();
                let before = self.clone();
                self.assemble_entry(&before, |w| {
                    let batch = EventBatch::from_events(moves);
                    let report = if matches!(entry, Entry::Tapped) {
                        w.with_tapped_entries(results.into_iter().collect(), |w| w.emit(c, batch))?
                    } else {
                        w.emit(c, batch)?
                    };
                    out.bus.push(report);
                    Ok(())
                })?;
            }
        }
        if !made.is_empty() {
            self.play.digital.results = made
                .into_iter()
                .filter_map(|card| self.zones.object_of_card(card))
                .map(|id| (id, id))
                .collect();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::host_tests::{left_out, with_choices, world};
    use super::*;
    use crate::api::test_support::{P1, P2};
    use fineprint_dsl::expr::ValueExpressionAST;
    use serde_json::json;

    fn act(
        w: &mut World,
        c: &mut ChoiceContext<'_>,
        source: ObjectId,
        p: PlayerId,
        params: Value,
    ) -> Result<(), Interrupt> {
        let ctx = super::super::environment::context(p, source);
        let instruction = serde_json::from_value(
            json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params}),
        )
        .unwrap();
        w.instruction(c, &ctx, &instruction)
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    /// REQ-FMT-004. Starting values and edits are per physical card.
    /// An opponent's hidden cards must never receive our group edits.
    #[test]
    fn req_fmt_004_intensity_distinct_initials_across_zones() {
        let (mut w, _) = world(1, 2);
        let source = GameStartHost::hand(&w, P1)[1];
        w.format = Arc::new(crate::format::digital_1::preset());
        let hand = GameStartHost::hand(&w, P1)[0];
        let reserve = w.library(P1)[0];
        let other = w.library(P2)[0];
        for (id, n, name, chorus) in [
            (source, 1, "First", true),
            (reserve, 3, "Second", true),
            (other, 5, "First", true),
            (hand, 2, "First", false),
        ] {
            let card = w.zones.object(id).unwrap().card;
            let def = Arc::make_mut(&mut w.defs).get_mut(&card).unwrap();
            def.digital_only = true;
            let f = &mut def.faces[0];
            f.name = name.into();
            f.subtypes = if chorus {
                vec!["Chorus".into()]
            } else {
                vec![]
            };
            f.card_types = vec!["Sorcery".into()];
            f.abilities=vec![serde_json::from_value(json!({"abilityId":"test.initial","kind":"KEYWORD","keyword":"STARTING_INTENSITY","params":{"initial":n}})).unwrap()];
        }
        let read = |world: &World, id| {
            let ctx = super::super::environment::context(P1, id);
            interp::eval_value(world, &ctx, &ValueExpressionAST::Memory("intensity".into()))
                .unwrap()
        };
        with_choices(w, |w, c| {
            assert_eq!(read(w, source), 1);
            for (group, expected) in [
                ("CHORUS", [2, 4, 5, 2]),
                ("SAME_NAME", [3, 4, 5, 3]),
                ("SELF", [4, 4, 5, 3]),
            ] {
                act(w, c, source, P1, json!({"kind":"INTENSIFY","group":group})).unwrap();
                assert_eq!(
                    [source, reserve, other, hand].map(|id| read(w, id)),
                    expected
                );
            }
            let card = w.zones.object(hand).unwrap().card;
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: hand,
                    request: MoveRequest::new(ZoneKind::Graveyard),
                    cause: ZoneChangeCause::Other,
                }]),
            )
            .unwrap();
            let next = w.zones.object_of_card(card).unwrap();
            assert_ne!(next, hand);
            assert_eq!(read(w, next), 3);
            assert!(
                !w.play
                    .digital
                    .edits
                    .contains_key(&w.zones.object(other).unwrap().card)
            );
        });
    }

    #[test]
    fn req_api_004_digital_assignments() {
        let (mut w, known_id) = world(1, 0);
        let id = w.library(P2)[0];
        let hidden = w.zones.object(id).unwrap().card;
        let known = w.zones.object(known_id).unwrap().card;
        for card in [hidden, known] {
            w.digital_edit(card, |edit| edit.intensity = Some(3))
                .unwrap();
            w.play.digital.specialized.insert(card);
        }
        let mut replacement = w.defs[&hidden].clone();
        replacement.card_def_id = "test.replacement".into();
        Arc::make_mut(&mut w.defs).insert(hidden, replacement.clone());
        w.prune_digital(&std::collections::BTreeSet::from([hidden]));
        assert_eq!(w.digital_base(hidden).unwrap(), replacement);
        assert!(w.memories.get(id).is_none());
        assert!(
            w.memories
                .get(known_id)
                .unwrap()
                .choice("intensity")
                .is_some()
        );
        let digital = &w.play.digital;
        for card in [hidden, known] {
            assert_eq!(digital.changed.contains_key(&card), card == known);
            assert_eq!(digital.edits.contains_key(&card), card == known);
            assert_eq!(digital.specialized.contains(&card), card == known);
        }
    }

    #[test]
    fn req_fmt_004_seek_keeps_order_and_gate() {
        let (mut w, source) = world(6, 0);
        with_choices(w.clone(), move |w, c| {
            assert!(left_out(w, |w| act(
                w,
                c,
                source,
                P1,
                json!({"kind":"SEEK"})
            )))
        });
        w.format = Arc::new(crate::format::digital_1::preset());
        with_choices(w, move |w, c| {
            let mut original = w.library(P1);
            for (i, &o) in original.iter().enumerate() {
                w.play
                    .knowledge
                    .set_position_known(&w.zones, P2, P1, i, o)
                    .unwrap();
            }
            act(w, c, source, P1, json!({"kind":"SEEK"})).unwrap();
            let hand = w.zones.contents(ZoneId::Hand(P1));
            assert_eq!(hand.len(), 1);
            let card = w.zones.object(hand[0]).unwrap().card;
            let index = original
                .iter()
                .position(|o| w.zones.object(*o).is_none())
                .unwrap();
            original.remove(index);
            assert_eq!(w.library(P1), original);
            assert_eq!(
                w.play.knowledge.position_known(&w.zones, P2, P1).len(),
                index
            );
            assert!(!w.events.markers().is_token(card));
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_physical_changes_and_new_cards() {
        let (mut w, id) = world(3, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let original = w.zones.object(id).unwrap().card;
        let mut d = w.defs[&original].clone();
        d.faces[0].power = Some(ValueExpressionAST::Literal(2));
        d.faces[0].toughness = Some(ValueExpressionAST::Literal(3));
        Arc::make_mut(&mut w.defs).insert(original, d.clone());
        Arc::make_mut(&mut w.catalog).insert("candidate".into(), d);
        with_choices(w, move |w, c| {
            let s = json!({"ref":"SELF"});
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"PERPETUAL","objects":s,"power":2,"toughness":1}),
            )
            .unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"INCORPORATE","objects":s,"mana":"{U}"}),
            )
            .unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"INTENSITY","objects":s,"initial":2,"delta":1}),
            )
            .unwrap();
            assert_eq!(w.play.digital.edits[&original].intensity, Some(3));
            act(w, c, id, P1, json!({"kind":"DUPLICATE","objects":s})).unwrap();
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"CONJURE","definition":"candidate"}),
            )
            .unwrap();
            for obj in w.zones.contents(ZoneId::Hand(P1)) {
                let card = w.zones.object(obj).unwrap().card;
                assert_ne!(card, original);
                assert!(!w.events.markers().is_token(card));
                assert_eq!(
                    w.defs[&card].faces[0].power,
                    Some(ValueExpressionAST::Literal(2))
                );
            }
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 2);
            let new = w
                .digital_move(&mut NativeOutput::default(), c, id, ZoneKind::Graveyard)
                .unwrap();
            assert_eq!(w.zones.object(new).unwrap().card, original);
            assert_eq!(
                w.defs[&original].faces[0].power,
                Some(ValueExpressionAST::Literal(4))
            );
            assert!(w.memories.get(new).unwrap().choice("intensity").is_some());
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_private_spellbook_and_irreversible_variant() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(2, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        for key in ["one", "two", "three", "four"] {
            let mut def = w.defs[&source].clone();
            def.card_def_id = key.into();
            Arc::make_mut(&mut w.catalog).insert(key.into(), def.seal().unwrap());
        }
        let mut session=ChoiceSession::start(w,move |w,c|{
act(w,c,id,P2,json!({"kind":"DRAFT","spellbook":"survey","pool":["one","two","three","four"]}))?;
let switch=json!({"kind":"SPECIALIZE","objects":{"ref":"SELF"},"variants":{"U":"one","W":"two"}});
act(w,c,id,P1,switch.clone())?;
act(w,c,id,P1,switch)?;
Ok::<(),Interrupt>(())
}).unwrap();
        let req = session.pending().unwrap().clone();
        assert_eq!(req.chooser, P2);
        assert!(req.hidden);
        assert_eq!(req.reveal_to, [P2]);
        assert!(
            matches!(req.payload,ChoicePayload::ChooseOptionOrValue {allowed:AllowedValues::Texts(ref v),..} if v.len()==3)
        );
        assert!(
            session
                .submit(
                    req.request_id,
                    ChoiceResponse::SubmitChoiceValue {
                        value: ChoiceValue::Text("unavailable".into())
                    }
                )
                .is_err()
        );
        assert_eq!(session.pending().unwrap(), &req);
        session.submit_default(req.request_id).unwrap();
        let next = session.pending().unwrap();
        assert_eq!(next.chooser, P1);
        session
            .submit(
                next.request_id,
                ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Text("W".into()),
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("specialization prompted twice")
        };
        assert_eq!(state.defs[&source].card_def_id, "two");
        assert_eq!(state.zones.contents(ZoneId::Hand(P2)).len(), 1);
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_double_team_once_and_malformed_actions() {
        let (mut w, id) = world(2, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        with_choices(w, move |w, c| {
            for args in [
                json!({"kind":"UNKNOWN"}),
                json!({"kind":"DRAFT","spellbook":"empty","pool":[]}),
                json!({"kind":"SEEK","unexpected":true}),
                json!({"kind":"CONJURE","definition":"missing"}),
            ] {
                assert!(left_out(w, |w| act(w, c, id, P1, args)));
            }
            for _ in 0..2 {
                act(w, c, id, P1, json!({"kind":"DOUBLE_TEAM"})).unwrap();
            }
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
            assert_eq!(w.play.digital.edits.len(), 2);
            assert!(w.play.digital.edits.values().all(|e| e.team_spent));
        });
    }

    /// REQ-FMT-004, digital extension (docs/EXT-DIGITAL.md).
    #[test]
    fn req_fmt_004_heist_private_nonland_offer() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(4, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let library = w.library(P2);
        let top = w.zones.object(library[0]).unwrap().card;
        for obj in library {
            let card = w.zones.object(obj).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = if card == top {
                vec!["Land".into()]
            } else {
                vec!["Instant".into()]
            };
        }
        let mut session = ChoiceSession::start(w, move |w, c| {
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"HEIST","player":{"ref":"EACH_OPPONENT"}}),
            )
        })
        .unwrap();
        let req = session.pending().unwrap();
        assert!(req.hidden);
        assert_eq!(req.chooser, P1);
        assert!(
            matches!(req.payload,ChoicePayload::ChooseOptionOrValue{allowed:AllowedValues::Texts(ref values),..} if values.len()==3)
        );
        session.submit_default(req.request_id).unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished")
        };
        let exile = state.zones.contents(ZoneId::Exile);
        assert_eq!(exile.len(), 1);
        let stolen = state.zones.object(exile[0]).unwrap();
        assert_eq!(stolen.owner, P2);
        assert_ne!(stolen.card, top);
        assert_eq!(state.play.hooks.grants[0].0.object, exile[0]);
        assert_eq!(state.play.hooks.grants[0].0.who, P1);
    }

    // REQ-FMT-004. EXT-DIGITAL 1.0. A stale static must expire on return from the stack.
    #[test]
    fn req_fmt_004_clear_stack_leader_statics() {
        use crate::choice::{ChoiceSession, Status};
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        use fineprint_dsl::ability::Layer;
        let (mut w, id) = world(0, 0);
        let mut format = crate::format::leader();
        format
            .leader
            .as_mut()
            .unwrap()
            .remove_perpetual_on_command_zone = true;
        w.format = Arc::new(format);
        let card = w.zones.object(id).unwrap().card;
        w.play.command.leaders.insert(card, P1);
        let spell = w
            .move_card(id, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
            .unwrap();
        w.digital_edit(card, |edit| edit.power = 1).unwrap();
        let timestamp = w.game.stamp_resolved_effect().unwrap();
        let stale = w
            .game
            .register_effect(
                ContinuousEffect {
                    source: None,
                    controller: P1,
                    origin: EffectOrigin::Static { granted_at: None },
                    timestamp,
                    layer: Layer::L6,
                    is_cda: false,
                    affected: Affected::Objects([spell].into_iter().collect()),
                    modification: LayerModification::RemoveAllAbilities,
                },
                None,
            )
            .unwrap();
        let session = ChoiceSession::replay(
            w,
            |w: &mut World, c: &mut ChoiceContext<'_>| {
                w.digital_clear(c, spell)?;
                w.move_card(spell, ZoneKind::Command, None, ZoneChangeCause::Other)?;
                Ok::<_, Interrupt>(())
            },
            &[ChoiceResponse::Yes],
        )
        .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected choice")
        };
        assert!(!state.play.digital.edits.contains_key(&card));
        assert!(state.game.effects().get(stale).is_none());
    }
    /// REQ-FMT-004. Seek performs a hidden move first. Only the new
    /// incarnation enters, without including any pre-existing hand card.
    #[test]
    fn req_fmt_004_linked_digital_changes_only_apply_to_new_results() {
        use crate::choice::ChoiceSession;
        let (mut w, id) = world(1, 1);
        w.format = Arc::new(crate::format::digital_1::preset());
        let original = w.zones.object(w.library(P1)[0]).unwrap().card;
        let mut def = w.defs[&original].clone();
        def.card_def_id = "digital.entry".into();
        Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.seal().unwrap());
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            for change in [
                json!({"power":1,"toughness":1,"objects":{"ref":"SELF"}}),
                json!({"power":1,"toughness":1,"keywords":["UNTYPED"]}),
            ] {
                assert!(left_out(w, |w| act(
                    w,
                    c,
                    id,
                    P1,
                    json!({"kind":"SEEK","thenEdit":change})
                )));
            }
            let edit = json!({"power":2,"toughness":1,"keywords":["FLYING"]});
            let seek = json!({"kind":"SEEK","thenEdit":edit});
            act(w, c, id, P1, seek.clone())?;
            assert!(w.library(P1).is_empty());
            act(w, c, id, P1, seek)?;
            assert_eq!(w.play.digital.edits.len(), 1);
            let change = &w.play.digital.edits[&original];
            assert_eq!((change.power, change.toughness), (2, 1));
            act(
                w,
                c,
                id,
                P1,
                json!({"kind":"CONJURE","definition":"digital.entry","count":{"LITERAL":2},"thenEdit":edit}),
            )?;
            assert_eq!(w.play.digital.edits.len(), 3);
            for change in w.play.digital.edits.values() {
                assert_eq!((change.power, change.toughness), (2, 1));
                assert_eq!(change.keywords, ["FLYING"]);
            }
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 4);
            assert_eq!(w.library(P2).len(), 1);
            Ok::<_, Interrupt>(())
        };
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }

    #[test]
    fn req_fmt_004_linked_digital_drafts_keep_offers_private_and_deploy_only_results() {
        use crate::choice::{ChoiceSession, Status};
        for one in [false, true] {
            let (mut w, id) = world(1, 1);
            w.format = Arc::new(crate::format::digital_1::preset());
            let original = w.zones.contents(ZoneId::Hand(P1))[0];
            for key in ["option.one", "option.two", "option.three", "option.four"] {
                let mut def = w.defs[&w.zones.object(id).unwrap().card].clone();
                def.card_def_id = key.into();
                Arc::make_mut(&mut w.catalog).insert(key.into(), def.seal().unwrap());
            }
            let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
                act(
                    w,
                    c,
                    id,
                    P1,
                    json!({"kind":"DRAFT","spellbook":"survey","pool":["option.one","option.two","option.three","option.four"],"twice":true,"chooseOne":one,"putOntoBattlefield":"TAPPED"}),
                )
            };
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            for stage in 0..if one { 3 } else { 2 } {
                let req = session.pending().expect("private draft step").clone();
                assert_eq!(req.chooser, P1);
                assert!(req.hidden);
                assert_eq!(req.reveal_to, [P1]);
                if stage < 2 {
                    assert!(
                        matches!(req.payload,ChoicePayload::ChooseOptionOrValue {allowed:AllowedValues::Texts(ref v),..} if v.len()==3)
                    );
                }
                session.submit_default(req.request_id).unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected extra draft choice")
            };
            let remaining = state.zones.contents(ZoneId::Hand(P1));
            assert!(remaining.contains(&original));
            assert_eq!(remaining.len(), if one { 2 } else { 1 });
            let entered = state
                .zones
                .contents(ZoneId::Battlefield)
                .into_iter()
                .filter(|o| *o != id)
                .collect::<Vec<_>>();
            assert_eq!(entered.len(), if one { 1 } else { 2 });
            assert!(
                entered
                    .iter()
                    .all(|o| state.permanents.get(*o).unwrap().status().tapped)
            );
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    #[test]
    fn req_fmt_004_seek_and_deploy() {
        let (mut w, source) = world(1, 1);
        w.format = Arc::new(crate::format::digital_1::preset());
        let found = w.zones.object(w.library(P1)[0]).unwrap().card;
        let original = w.zones.contents(ZoneId::Hand(P1));
        with_choices(w, move |w, c| {
            let params = json!({"kind":"SEEK","objects":{"zones":["LIBRARY"]},"putOntoBattlefield":"TAPPED"});
            act(w, c, source, P1, params.clone()).unwrap();
            let entered = w.zones.object_of_card(found).unwrap();
            assert!(w.permanents.get(entered).unwrap().status().tapped);
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)), original);
            assert_eq!(w.library(P2).len(), 1);
            act(w, c, source, P1, params).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)), original);
            assert_eq!(w.zones.object_of_card(found), Some(entered));
        });
    }

    /// REQ-FMT-004, REQ-DSL-011. Both deltas use the same pre-edit context.
    #[test]
    fn req_fmt_004_perpetual_deltas_evaluate_once_before_edit() {
        use crate::choice::ChoiceSession;
        let (mut w, source) = world(1, 2);
        w.format = Arc::new(crate::format::digital_1::preset());
        let args = json!({"kind":"PERPETUAL","objects":{"ref":"SELF"},
            "power":0,"toughness":0,
            "powerChange":{"COUNT":{"zones":["HAND"]}},
            "toughnessChange":{"MATH":{"op":"MUL","lhs":{"LITERAL":-1},"rhs":{"COUNT":{"zones":["HAND"]}}}}});
        let run = |world: &mut World, c: &mut ChoiceContext<'_>| {
            act(world, c, source, P1, args.clone())?;
            let edited = world.zones.object(source).unwrap().card;
            let change = &world.play.digital.edits[&edited];
            assert_eq!((change.power, change.toughness), (2, -2));
            Ok::<_, Interrupt>(())
        };
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }

    /// REQ-FMT-004, REQ-DSL-010. CR 400.7j. Follow only the object returned by this action.
    #[test]
    fn req_fmt_004_return_uses_the_new_permanent_and_retains_the_card_edit() {
        use crate::choice::ChoiceSession;
        let (mut w, other) = world(1, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let id = w.library(P1)[0];
        let card = w.zones.object(id).unwrap().card;
        let source = w
            .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
            .unwrap();
        let instruction = serde_json::from_value(json!({"op":"FOLLOW_MOVE","bind":"$returned","body":[
            {"op":"MOVE","objects":{"ref":"SELF"},"toZone":"BATTLEFIELD"},
            {"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{"kind":"PERPETUAL",
                "objects":{"ref":"BOUND","var":"$returned"},"power":3,"toughness":2}}
        ]}))
        .unwrap();
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::super::environment::context(P1, source);
            w.instruction(c, &ctx, &instruction)?;
            let entered = w
                .zones
                .contents(ZoneId::Battlefield)
                .into_iter()
                .find(|id| *id != other)
                .unwrap();
            assert_ne!(source, entered);
            assert_eq!(w.zones.object(entered).unwrap().card, card);
            assert_eq!(w.play.digital.edits.len(), 1);
            let next = w
                .move_card(entered, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                .unwrap();
            let edit = &w.play.digital.edits[&w.zones.object(next).unwrap().card];
            assert_eq!((edit.power, edit.toughness), (3, 2));
            Ok::<_, Interrupt>(())
        };
        let session = ChoiceSession::start(w.clone(), run).unwrap();
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }

    /// REQ-FMT-004, REQ-DSL-011. Granting the same printed action twice
    /// produces independent, usable abilities on only the selected card.
    #[test]
    fn req_fmt_004_bound_grants_have_independent_local_identities() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(1, 2);
        w.format = Arc::new(crate::format::digital_1::preset());
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let original = w.zones.object(hand[0]).unwrap().card;
        let duplicate = w.zones.object(hand[1]).unwrap().card;
        let printed = w.defs[&duplicate].clone();
        let grant = json!({"kind":"ACTIVATED","abilityId":"temporary","cost":[{"cost":"PAY_MANA","mana":"{1}"}],
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]});
        let edit = json!({"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":{
            "kind":"PERPETUAL","objects":{"ref":"BOUND","var":"$edited"},"power":0,"toughness":0,"abilities":[grant]}});
        let action=serde_json::from_value(json!({
            "op":"CHOOSE_FROM","choice":{"kind":"OBJECTS","chooser":{"ref":"CONTROLLER"},"hidden":true,
                "min":{"LITERAL":1},"max":{"LITERAL":1},"candidates":{"SELECTOR":{"zones":["HAND"]}}},
            "bind":"$edited","body":[edit,edit]
        })).unwrap();
        let ctx = super::super::environment::context(P1, id);
        let run = |w: &mut World, c: &mut ChoiceContext<'_>| w.instruction(c, &ctx, &action);
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        let request = session.pending().unwrap().clone();
        assert!(request.hidden);
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![hand[0]],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected action")
        };
        assert_eq!(state.defs[&duplicate], printed);
        let face = &state.defs[&original].faces[0];
        let start = printed.faces[0].abilities.len();
        assert_eq!(face.abilities.len(), start + 2);
        let first = face.abilities[start].base();
        let second = face.abilities[start + 1].base();
        assert_ne!(first.ability_id, second.ability_id);
        assert_eq!(first.text_span, None);
        assert_eq!(first.ability_id, "grant0.0");
        assert_eq!(second.ability_id, "grant0.1");
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert_eq!(session.state_hash(), replay.state_hash());
    }

    /// REQ-FMT-004, REQ-DSL-011. Hidden selections are bound to a card,
    /// survive a zone change and do not affect its printed duplicates.
    #[test]
    fn req_fmt_004_private_grant_lifetime() {
        use crate::choice::{ChoiceSession, Status};
        use fineprint_dsl::ability::AbilityAST;
        let (mut w, id) = world(1, 2);
        w.format = Arc::new(crate::format::digital_1::preset());
        let hand = w.zones.contents(ZoneId::Hand(P1));
        let chosen = hand[1];
        let original = w.zones.object(chosen).unwrap().card;
        let other = w.zones.object(hand[0]).unwrap().card;
        let printed = w.defs[&original].clone();
        let mut session=ChoiceSession::start(w,move|w,c|{
            act(w,c,id,P1,json!({"kind":"PERPETUAL","objects":{"zones":["HAND"]},"power":0,"toughness":0,"keywords":["HASTE","FLYING"],"choose":"ONE"}))?;
            w.digital_move(&mut NativeOutput::default(),c,chosen,ZoneKind::Graveyard)?;
            Ok::<(),Interrupt>(())
        }).unwrap();
        let req = session.pending().unwrap().clone();
        assert!(req.hidden);
        assert_eq!(req.reveal_to, [P1]);
        session
            .submit(
                req.request_id,
                ChoiceResponse::SubmitObjectSelection {
                    objects: vec![chosen],
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected decision")
        };
        assert_eq!(state.digital_base(original).unwrap(), printed);
        assert_eq!(state.defs[&other], printed);
        let abilities = &state.defs[&original].faces[0].abilities;
        for name in ["FLYING", "HASTE"] {
            assert!(
                abilities
                    .iter()
                    .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword==name))
            );
        }
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
    }

    /// REQ-FMT-004. The order of edits matters for both keyword sets and
    /// printed base power. An unknown keyword is rejected before editing.
    #[test]
    fn req_fmt_004_physical_edit_order() {
        let (mut w, id) = world(1, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let original = w.zones.object(id).unwrap().card;
        let mut d = w.defs[&original].clone();
        d.faces[0].power = Some(ValueExpressionAST::Literal(2));
        Arc::make_mut(&mut w.defs).insert(original, d);
        with_choices(w, move |w, c| {
            let args = json!({"kind":"PERPETUAL","objects":{"ref":"SELF"},"power":3,"toughness":0,"keywords":["HASTE"]});
            act(w, c, id, P1, args.clone()).unwrap();
            assert_eq!(
                w.defs[&original].faces[0].power,
                Some(ValueExpressionAST::Literal(5))
            );
            act(w,c,id,P1,json!({"kind":"PERPETUAL","objects":{"ref":"SELF"},"power":0,"toughness":0,"basePower":0,"removeAbilities":true})).unwrap();
            assert!(w.defs[&original].faces[0].abilities.is_empty());
            assert_eq!(
                w.defs[&original].faces[0].power,
                Some(ValueExpressionAST::Literal(0))
            );
            act(w, c, id, P1, args).unwrap();
            assert_eq!(w.defs[&original].faces[0].abilities.len(), 1);
            assert_eq!(
                w.defs[&original].faces[0].power,
                Some(ValueExpressionAST::Literal(3))
            );
            let snapshot = w.defs[&original].clone();
            assert!(left_out(w, |w| act(
                w,
                c,
                id,
                P1,
                json!({"kind":"PERPETUAL","objects":{"ref":"SELF"},"keywords":["INVALID_KEYWORD"],"power":0,"toughness":1})
            )));
            assert_eq!(w.defs[&original], snapshot);
        });
    }

    /// REQ-FMT-004. Full-book choices and random draws have different prompts.
    #[test]
    fn req_fmt_004_conjure_from_complete_book() {
        use crate::choice::{ChoiceSession, Status};
        let (mut w, id) = world(2, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        for name in ["a", "b", "c", "d"] {
            let mut def = w.defs[&source].clone();
            def.card_def_id = name.into();
            Arc::make_mut(&mut w.catalog).insert(name.into(), def.seal().unwrap());
        }
        with_choices(w.clone(), move |w, c| {
            for bad in [json!([]), json!(["a", "a"]), json!(["a", "missing"])] {
                assert!(left_out(w, |w| act(
                    w,
                    c,
                    id,
                    P1,
                    json!({
                        "kind":"CONJURE_FROM_BOOK","spellbook":"book","pool":bad,"random":true
                    })
                )));
            }
        });
        let mut session = ChoiceSession::start(w, move |w, c| {
            act(
                w,
                c,
                id,
                P2,
                json!({"kind":"CONJURE_FROM_BOOK","spellbook":"book",
                  "pool":["b","c","d","a"],"random":false}),
            )?;
            act(
                w,
                c,
                id,
                P2,
                json!({"kind":"CONJURE_FROM_BOOK","spellbook":"book",
                  "pool":["a","b","c","d"],"random":true,"zone":"GRAVEYARD"}),
            )?;
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        let req = session.pending().unwrap().clone();
        assert_eq!(req.chooser, P2);
        assert_eq!(req.reveal_to, [P2]);
        assert!(req.hidden);
        assert!(matches!(&req.payload,ChoicePayload::ChooseOptionOrValue{
            allowed:AllowedValues::Texts(v),..} if v==&["a","b","c","d"]));
        session
            .submit(
                req.request_id,
                ChoiceResponse::SubmitChoiceValue {
                    value: ChoiceValue::Text("d".into()),
                },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unexpected prompt for a random selection")
        };
        let hand = state.zones.contents(ZoneId::Hand(P2));
        assert_eq!(hand.len(), 1);
        assert_eq!(
            state.defs[&state.zones.object(hand[0]).unwrap().card].card_def_id,
            "d"
        );
        assert_eq!(state.zones.contents(ZoneId::Graveyard(P2)).len(), 1);
    }

    /// REQ-FMT-004, REQ-EVENT-002. The same seek has one batch even
    /// when each player receives several cards. Empty libraries do not fire.
    #[test]
    fn req_fmt_004_multiple_seek_preserves_hands_and_groups() {
        let (mut w, id) = world(3, 1);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        let listener=serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"listen",
            "trigger":{"mode":"EVENT","event":{"kind":"SOUGHT","batch":"ONE_OR_MORE","batchBy":"PLAYER"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap();
        Arc::make_mut(&mut w.defs).get_mut(&source).unwrap().faces[0].abilities = vec![listener];
        use crate::choice::{ChoiceSession, ChoiceType, Status};
        let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
            let original = [P1, P2].map(|p| w.zones.contents(ZoneId::Hand(p)));
            let params = json!({"kind":"SEEK","player":{"players":"ALL_PLAYERS"},"count":{"LITERAL":5},"thenMoveTo":"GRAVEYARD"});
            let conflicting =
                json!({"kind":"SEEK","putOntoBattlefield":"TAPPED","thenMoveTo":"EXILE"});
            assert!(left_out(w, |w| act(w, c, id, P1, conflicting)));
            act(w, c, id, P1, params.clone())?;
            for (p, prior) in [P1, P2].into_iter().zip(original) {
                assert_eq!(w.zones.contents(ZoneId::Hand(p)), prior);
                assert!(w.library(p).is_empty());
                assert_eq!(w.zones.contents(ZoneId::Graveyard(p)).len(), 3);
            }
            assert_eq!(w.play.waiting.len(), 2);
            let players = w
                .play
                .waiting
                .iter()
                .map(|(t, _)| t.bindings[crate::triggers::BATCH_PLAYER].clone())
                .collect::<Vec<_>>();
            assert_eq!(players, [P1, P2].map(crate::triggers::EventField::Player));
            act(w, c, id, P1, params)?;
            assert_eq!(w.play.waiting.len(), 2);
            Ok::<(), Interrupt>(())
        };
        let mut session = ChoiceSession::start(w.clone(), run).unwrap();
        // CR 404.3. Both owners order the simultaneous graveyard moves.
        for owner in [P1, P2] {
            let order = session.pending().expect("owner orders the cards");
            assert_eq!(
                (order.chooser, order.choice_type, order.min, order.max),
                (owner, ChoiceType::OrderCards, 3, 3)
            );
            session.submit_default(order.request_id).unwrap();
        }
        let Status::Done { state, .. } = session.status() else {
            panic!("extra seek prompt")
        };
        let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
        assert!(
            matches!(replay.status(),Status::Done{state:r,..} if r.state_hash()==state.state_hash())
        );
    }
    /// REQ-FMT-004. Multiple cards from one definition are distinct
    /// physical cards. A ONE_OR_MORE listener fires once per instruction.
    #[test]
    fn req_fmt_004_conjure_count_is_one_occurrence_group() {
        let (mut w, id) = world(0, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let source = w.zones.object(id).unwrap().card;
        let mut def = w.defs[&source].clone();
        def.card_def_id = "event.sample".into();
        Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.seal().unwrap());
        let listener=serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"listen",
            "trigger":{"mode":"EVENT","event":{"kind":"CONJURED","subject":{"ref":"CONTROLLER"},"batch":"ONE_OR_MORE"}},
            "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]
        })).unwrap();
        Arc::make_mut(&mut w.defs).get_mut(&source).unwrap().faces[0].abilities = vec![listener];
        with_choices(w, move |w, c| {
            let conjure =
                |n| json!({"kind":"CONJURE","definition":"event.sample","count":{"LITERAL":n}});
            act(w, c, id, P1, conjure(0)).unwrap();
            act(w, c, id, P2, conjure(1)).unwrap();
            assert!(w.play.waiting.is_empty());
            act(w, c, id, P1, conjure(3)).unwrap();
            let cards = w
                .zones
                .contents(ZoneId::Hand(P1))
                .into_iter()
                .map(|id| w.zones.object(id).unwrap().card)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(cards.len(), 3);
            assert_eq!(w.play.waiting.len(), 1);
        });
    }

    /// REQ-FMT-004. A restricted seek samples within a physical window.
    /// Even if it misses, the subsequent shuffle clears positional knowledge.
    #[test]
    fn req_fmt_004_seek_prefix_limits_before_filter_and_shuffles_on_miss() {
        let (mut w, source) = world(6, 0);
        w.format = Arc::new(crate::format::digital_1::preset());
        let original = w.library(P1);
        for (i, &id) in original.iter().enumerate() {
            let card = w.zones.object(id).unwrap().card;
            let face = &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0];
            face.card_types = vec![if i == 3 { "Creature" } else { "Land" }.into()];
            w.play
                .knowledge
                .set_position_known(&w.zones, P2, P1, i, id)
                .unwrap();
        }
        with_choices(w, move |w, c| {
            let params =
                json!({"kind":"SEEK","objects":{"zones":["LIBRARY"],"pred":"IS_CREATURE"},"top":3});
            let mut control = w.clone();
            let mut wider = params.clone();
            wider["top"] = json!(4);
            act(&mut control, c, source, P1, wider).unwrap();
            assert_eq!(control.zones.contents(ZoneId::Hand(P1)).len(), 1);
            assert!(control.zones.object(original[3]).is_none());
            let instruction =
                serde_json::from_value(json!({"op":"REPEAT","times":{"LITERAL":1},"body":[
                   {"op":"NATIVE_EFFECT","id":"native.digital","version":1,"params":params},
                   {"op":"SHUFFLE","player":{"ref":"CONTROLLER"}}
                ]}))
                .unwrap();
            let ctx = super::super::environment::context(P1, source);
            w.instruction(c, &ctx, &instruction).unwrap();
            assert!(w.zones.contents(ZoneId::Hand(P1)).is_empty());
            let mut after = w.library(P1);
            let mut before = original.clone();
            after.sort_unstable();
            before.sort_unstable();
            assert_eq!(after, before);
            assert!(w.play.knowledge.position_known(&w.zones, P2, P1).is_empty());
        });
    }

    /// REQ-FMT-004, REQ-API-005. Inserting a group changes no old
    /// ordering, even when the width exceeds the remaining library.
    #[test]
    fn req_fmt_004_conjure_random_prefix_and_seek_replay() {
        use crate::choice::{ChoiceSession, Status};
        for (length, width) in [(0, 3), (1, 6), (7, 3), (12, 7)] {
            let (mut w, id) = world(length, 0);
            w.format = Arc::new(crate::format::digital_1::preset());
            let mut def = w.defs[&w.zones.object(id).unwrap().card].clone();
            def.card_def_id = "window.sample".into();
            Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.seal().unwrap());
            let prior = w.library(P1);
            let run = move |w: &mut World, c: &mut ChoiceContext<'_>| {
                act(
                    w,
                    c,
                    id,
                    P1,
                    json!({"kind":"CONJURE","definition":"window.sample",
                    "zone":{"RANDOM_TOP":width},"count":{"LITERAL":3}}),
                )?;
                let inserted = w.library(P1);
                assert_eq!(inserted.len(), length as usize + 3);
                assert_eq!(
                    inserted
                        .iter()
                        .copied()
                        .filter(|o| prior.contains(o))
                        .collect::<Vec<_>>(),
                    prior
                );
                assert!(inserted.iter().skip(width).all(|o| prior.contains(o)));
                let from_top = inserted[0];
                act(
                    w,
                    c,
                    id,
                    P1,
                    json!({"kind":"SEEK","top":1,"count":{"LITERAL":2}}),
                )?;
                assert_eq!(w.library(P1), inserted[1..]);
                assert!(w.zones.object(from_top).is_none());
                assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 1);
                Ok(())
            };
            let session = ChoiceSession::start(w.clone(), run.clone()).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected prompt")
            };
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert!(
                matches!(replay.status(),Status::Done{state:r,..} if r.library(P1)==state.library(P1) && r.state_hash()==state.state_hash())
            );
        }
    }

    /// REQ-FMT-004. A two-card conjuration puts both on the battlefield
    /// together. No unrelated permanent is tapped by the instruction.
    #[test]
    fn req_fmt_004_conjure_tapped_group_entry() {
        let (mut w, id) = world(2, 0);
        w.permanents.set_tapped(id, false).unwrap();
        w.format = Arc::new(crate::format::digital_1::preset());
        let mut def = w.defs[&w.zones.object(id).unwrap().card].clone();
        def.card_def_id = "entry.sample".into();
        Arc::make_mut(&mut w.catalog).insert(def.card_def_id.clone(), def.seal().unwrap());
        with_choices(w, move |w, c| {
            for zone in [json!({"RANDOM_TOP":0}), json!({"RANDOM_TOP":1})] {
                assert!(left_out(w, |w| act(
                    w,
                    c,
                    id,
                    P1,
                    json!({"kind":"CONJURE","definition":"entry.sample","zone":zone,"count":{"LITERAL":2}})
                )));
            }
            let before = w.zones.contents(ZoneId::Battlefield);
            act(w,c,id,P1,json!({"kind":"CONJURE","definition":"entry.sample","zone":"BATTLEFIELD_TAPPED","count":{"LITERAL":2}})).unwrap();
            let entered = w
                .zones
                .contents(ZoneId::Battlefield)
                .into_iter()
                .filter(|v| !before.contains(v))
                .collect::<Vec<_>>();
            assert_eq!(entered.len(), 2);
            assert!(
                entered
                    .iter()
                    .all(|v| w.permanents.get(*v).unwrap().status().tapped)
            );
            assert!(!w.permanents.get(id).unwrap().status().tapped);
        });
    }
}
