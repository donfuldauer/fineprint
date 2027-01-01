// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Minimal two-seat smoke host. Generated casts start with paid costs.
use crate::api::SpellTrial;
use crate::keywords::ALL_KEYWORDS;
use crate::layouts::{
    CastChoice, FaceUp, Layout, LayoutQuery, MeldLayout, MutateLayout, PreparationLayout,
    RoomDoors, RoomLayout, RoomQuery, StationLayout, base_characteristics,
};
use crate::objects::{Characteristics, SplitHalf};
use crate::state::GameState;
use crate::zones::{MoveRequest, ZoneKind, Zones, ZonesConfig};
use fineprint_base::ids::{IdGenerator, PlayerId};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::card::{FaceKind, LayoutBehavior, ValueExpressionAST};
use fineprint_dsl::expr::{
    DamageRole, ObjectAttr, ObjectSelectorAST, PredicateAST, ReferenceAST, Zone,
};
use fineprint_dsl::vocab::RulesVocabulary;
use std::collections::BTreeMap;
use std::sync::Arc;

#[path = "ability_trials.rs"]
mod ability_trials;
pub(crate) use ability_trials::Setup;

/// An isolated two-player, single-subject scenario with costs already paid.
pub const FORMAT: &str = "fineprint-smoke-v1";

/// Facts shared by registration and the exportable scenario.
pub struct Plan {
    /// A non-castable object starts in its designated zone.
    pub placement: bool,
    /// Whether the card should be played as a land.
    pub land: bool,
    /// Expected destination after resolution.
    pub destination: ZoneKind,
    /// Characteristics expected in that zone, including any changes on entry.
    pub result: Characteristics,
    /// A synthetic permanent for a required battlefield target.
    pub target: Option<CardDefinitionDSL>,
    helpers: Vec<TrialPermanent>,
    target_seats: (PlayerId, PlayerId),
    tapped_target: bool,
    combat: Option<CombatRole>,
}

/// A materialized permanent shared by registration and the standalone trial.
#[non_exhaustive]
pub struct TrialPermanent {
    /// Stable scenario name.
    pub label: String,
    /// Sealed definition, local to this trial.
    pub definition: CardDefinitionDSL,
    /// Printed owner.
    pub owner: PlayerId,
    /// Initial controller.
    pub controller: PlayerId,
    /// Initial tapped status.
    pub tapped: bool,
    /// Whether this object is a token in the starting state.
    pub token: bool,
    /// Entry on the first turn instead of during initial setup.
    pub entered_this_turn: bool,
    /// Positive counters required by the target's selector.
    pub counters: BTreeMap<String, i64>,
    /// Initial face-down status.
    pub face_down: bool,
    /// Initial attachment to a named helper.
    pub attached_to: Option<String>,
    role: Option<CombatRole>,
    damage: Option<(DamageRole, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CombatRole {
    Attacker,
    Unblocked,
    Blocked,
    Blocker,
}

impl TrialPermanent {
    // REQ-ING-010. A damage mark alone says nothing about who dealt
    // damage. Execute one prior hit so target validation reads actual events.
    pub(crate) fn prior_hit(
        &self,
        object: fineprint_base::ids::ObjectId,
    ) -> Option<crate::events::GameEvent> {
        use crate::events::{DamageTarget, GameEvent};
        let (role, combat) = self.damage?;
        let player = match role {
            DamageRole::Received => None,
            DamageRole::DealtToController => Some(PlayerId::new(1)),
            DamageRole::DealtToOpponent => Some(PlayerId::new(2)),
            DamageRole::Dealt | DamageRole::DealtToPlayer => {
                Some(PlayerId::new(if self.controller == PlayerId::new(1) {
                    2
                } else {
                    1
                }))
            }
            // A different object cannot stand in for this spell.
            DamageRole::DealtToSource
            | DamageRole::DealtToCreature
            | DamageRole::ReceivedFromSource => return None,
        };
        Some(GameEvent::Damage {
            source: player.map(|_| object),
            source_controller: player.map(|_| self.controller),
            target: player.map_or(DamageTarget::Object(object), DamageTarget::Player),
            amount: 1,
            combat,
        })
    }
}

// End-combat effects need an actual combat phase for resolution.
// Outside combat the native instruction correctly does nothing.
pub(crate) fn ends_combat(abilities: &[AbilityAST]) -> bool {
    abilities.iter().any(|a|matches!(a,AbilityAST::Spell(spell) if spell.effect.iter()
        .any(|i|matches!(i,fineprint_dsl::effect::Instruction::NativeEffect(native) if native.id=="native.turn.end_combat"))))
}

impl Plan {
    /// Whether the generated play needs a combat step.
    #[must_use]
    pub fn in_combat(&self) -> bool {
        self.combat.is_some() || ends_combat(&self.result.abilities)
    }

    /// A blocking target needs another creature to attack.
    #[must_use]
    pub fn needs_attacker(&self) -> bool {
        self.combat == Some(CombatRole::Blocker)
    }

    /// All the permanent helpers, including those needed for attachments and combat.
    #[must_use]
    pub fn helpers(&self) -> &[TrialPermanent] {
        &self.helpers
    }

    /// Install combat assignments identically in registration and exported trials.
    pub(crate) fn combat_setup(
        &self,
        permanents: &mut crate::permanent::Permanents,
        objects: &[fineprint_base::ids::ObjectId],
    ) -> Result<(), String> {
        use crate::permanent::{AttackState, AttackTarget};
        if self.helpers.len() != objects.len() {
            return Err("invalid trial battlefield".into());
        }
        for (helper, &id) in self.helpers.iter().zip(objects) {
            if matches!(
                helper.role,
                Some(CombatRole::Attacker | CombatRole::Blocked | CombatRole::Unblocked)
            ) {
                // CR 508.1b. An opposing helper attacks the caster. A helper
                // controlled by the caster attacks the other seat.
                let player = if helper.controller == PlayerId::new(2) {
                    1
                } else {
                    2
                };
                let defender = AttackTarget::Player(PlayerId::new(player));
                permanents
                    .set_attack(id, AttackState::Attacking(Some(defender)))
                    .map_err(|e| e.to_string())?;
                if helper.role == Some(CombatRole::Unblocked) {
                    permanents
                        .set_blocked(id, false)
                        .map_err(|e| e.to_string())?;
                } else if helper.role == Some(CombatRole::Blocked) {
                    // A blocked attacker can remain after its last blocker leaves.
                    permanents
                        .set_blocked(id, true)
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        for (helper, &id) in self.helpers.iter().zip(objects) {
            if helper.role == Some(CombatRole::Blocker) {
                let attacker = *objects.last().ok_or("missing trial attacker")?;
                permanents
                    .set_blocking(id, &[attacker])
                    .map_err(|e| e.to_string())?;
                permanents
                    .set_blocked(attacker, true)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Whether the helper must start tapped to be a legal target.
    #[must_use]
    pub fn target_tapped(&self) -> bool {
        self.tapped_target
    }

    /// The owner and the controller of [`Plan::target`], for a spell that player 1 casts. The
    /// helper of an instant or sorcery is the opponent's as far as the target allows, which keeps
    /// the caster's graveyard independent of what the spell does to it.
    #[must_use]
    pub fn target_seats(&self) -> (PlayerId, PlayerId) {
        self.target_seats
    }
}

fn placement(d: &CardDefinitionDSL) -> Option<ZoneKind> {
    use LayoutBehavior as L;
    match d.layout {
        L::Token
            if d.faces
                .first()
                .is_some_and(|f| f.card_types.iter().any(|t| t == "Emblem")) =>
        {
            Some(ZoneKind::Command)
        }
        L::Token | L::DfcToken | L::Venue => Some(ZoneKind::Battlefield),
        L::Planar | L::Scheme | L::Persona | L::Intrigue | L::Dungeon => Some(ZoneKind::Command),
        _ => None,
    }
}

pub(crate) fn characteristics(
    d: &CardDefinitionDSL,
    zone: ZoneKind,
) -> Result<Characteristics, String> {
    let vocab = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    if let Some(initial) = placement(d) {
        let valid = match &d.faces[..] {
            [main, back] if d.layout == LayoutBehavior::DfcToken => {
                main.face_kind == FaceKind::Main && back.face_kind == FaceKind::Back
            }
            [face] if d.layout != LayoutBehavior::DfcToken => face.face_kind == FaceKind::Main,
            _ => false,
        };
        if zone != initial || !valid {
            return Err("invalid placement or face set".into());
        }
        // CR 114.3. The Emblem label identifies the command-zone
        // layout. It and the printed creator are not types or subtypes.
        if d.layout == LayoutBehavior::Token
            && initial == ZoneKind::Command
            && d.faces[0].card_types == ["Emblem"]
        {
            let mut face = d.faces[0].clone();
            face.card_types.clear();
            face.subtypes.clear();
            return Characteristics::from_face(&face, vocab).map_err(|e| e.to_string());
        }
        return Characteristics::from_face(&d.faces[0], vocab).map_err(|e| e.to_string());
    }
    let mut q = LayoutQuery::new(zone);
    if zone == ZoneKind::Stack {
        q.cast = match d.layout {
            LayoutBehavior::Split => CastChoice::SplitHalf(SplitHalf::Left),
            LayoutBehavior::DfcModal => CastChoice::ModalFace(FaceUp::Front),
            _ => CastChoice::None,
        };
    }
    match d.layout {
        LayoutBehavior::Room => {
            let q = match zone {
                ZoneKind::Stack => RoomQuery::new(zone).with_cast(SplitHalf::Left),
                ZoneKind::Battlefield => {
                    RoomQuery::new(zone).with_doors(RoomDoors::on_enter(Some(SplitHalf::Left)))
                }
                _ => RoomQuery::new(zone),
            };
            RoomLayout.base_characteristics(d, &q, vocab)
        }
        LayoutBehavior::Meld => MeldLayout.base_characteristics(d, &q, vocab),
        LayoutBehavior::Station => StationLayout.base_characteristics(d, &q, vocab),
        LayoutBehavior::Mutate => MutateLayout.base_characteristics(d, &q, vocab),
        LayoutBehavior::Preparation => PreparationLayout.base_characteristics(d, &q, vocab),
        _ => base_characteristics(d, &q, vocab),
    }
    .map_err(|e| e.to_string())
}

// A test-only target derived from the subject so the scenario is self-contained.
// Never install this helper in the card database. Its hash is still that of the subject.
pub(crate) fn target(d: &CardDefinitionDSL, kind: &str) -> Result<CardDefinitionDSL, String> {
    target_of(d, &[kind])
}

/// As [`target`], for one object with every one of these card types.
pub(crate) fn target_of(
    d: &CardDefinitionDSL,
    kinds: &[&str],
) -> Result<CardDefinitionDSL, String> {
    let mut t = d.clone();
    t.card_def_id = format!("smoke-target-{}", d.definition_hash);
    t.faces.truncate(1);
    let f = t.faces.first_mut().ok_or("missing subject face")?;
    f.name = "Synthetic target".into();
    f.face_kind = FaceKind::Main;
    f.card_types = kinds.iter().map(|&k| k.into()).collect();
    f.supertypes.clear();
    f.subtypes.clear();
    f.abilities.clear();
    f.text = fineprint_dsl::text::TextTokenStream::new(vec![]).map_err(|e| e.to_string())?;
    f.power = kinds
        .contains(&"Creature")
        .then_some(ValueExpressionAST::Literal(1));
    f.toughness = f.power.clone();
    f.defense = kinds.contains(&"Battle").then_some(3);
    f.loyalty = kinds.contains(&"Luminary").then_some(3);
    f.mana_cost = None;
    f.color_indicator = None;
    t.color_identity = fineprint_dsl::card::ColorBitmask::NONE;
    t.layout = LayoutBehavior::Normal;
    t.source.verified_by = None;
    t.support_status = fineprint_dsl::card::SupportStatus::Unsupported;
    Ok(t)
}

/// The parameter of `native.copy.cast_copy_of_card` with the definition ids of the cards of which
/// one is chosen by name (CR 201.4).
pub(crate) const NAMED_CARDS: &str = "namedCards";

/// The cards that the abilities of `d` copy by name. Only an instruction that stands directly in
/// an ability counts; any other one finds no card in its trial and is refused.
pub(crate) fn named_cards(d: &CardDefinitionDSL) -> impl Iterator<Item = String> + '_ {
    use fineprint_dsl::effect::Instruction;
    let steps = d.faces.iter().flat_map(|f| &f.abilities).flat_map(|a| {
        match a {
            AbilityAST::Activated(a) => a.effect.as_slice(),
            AbilityAST::Triggered(a) => &a.effect,
            AbilityAST::Spell(a) => &a.effect,
            _ => &[],
        }
        .iter()
    });
    steps
        .filter_map(|step| match step {
            Instruction::NativeEffect(call) => call.params.get(NAMED_CARDS)?.as_array(),
            _ => None,
        })
        .flatten()
        .filter_map(|id| id.as_str())
        .filter(|id| *id != d.card_def_id)
        .map(str::to_owned)
}

/// Collect the named input definitions required by a digital effect,
/// including instructions inside modes and conditional branches. References
/// to the subject itself need no additional fixture.
///
/// # Errors
/// A dependency is absent from an action or is not a definition id.
pub fn digital_dependencies(
    d: &CardDefinitionDSL,
) -> Result<std::collections::BTreeSet<String>, String> {
    use serde_json::Value;
    let mut ids = std::collections::BTreeSet::new();
    if !d.digital_only {
        ids.extend(named_cards(d));
        return Ok(ids);
    }
    let mut add = |v: &Value| -> Result<(), String> {
        let id = v
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("invalid digital dependency")?;
        if id != d.card_def_id {
            ids.insert(id.to_owned());
        }
        Ok(())
    };
    for a in d.faces.iter().flat_map(|f| &f.abilities) {
        let v = serde_json::to_value(a).map_err(|e| e.to_string())?;
        let mut stack = vec![&v];
        while let Some(item) = stack.pop() {
            match item {
                Value::Array(v) => stack.extend(v),
                Value::Object(fields) if fields.get("op").is_some_and(|v| v == "NATIVE_EFFECT") => {
                    if item["id"] != "native.digital" || item["version"] != 1 {
                        continue;
                    }
                    let params = &item["params"];
                    match params["kind"].as_str() {
                        Some("CONJURE") => add(&params["definition"])?,
                        Some("DRAFT" | "CONJURE_FROM_BOOK") => {
                            for id in params["pool"].as_array().ok_or("missing draft pool")? {
                                add(id)?;
                            }
                        }
                        Some("SPECIALIZE") => {
                            for id in params["variants"]
                                .as_object()
                                .ok_or("missing variants")?
                                .values()
                            {
                                add(id)?;
                            }
                        }
                        _ => (),
                    }
                }
                Value::Object(fields) => stack.extend(fields.values()),
                _ => (),
            }
        }
    }
    Ok(ids)
}

// Registration is still atomic per definition. An independent input may
// supply a named digital card later in the same batch. Test dependencies
// first, preserve the public input order, and never trust a raw candidate
// as a dependency. Duplicate ids retain the normal sequential semantics.
pub(crate) fn prepare_batch(defs: &mut [CardDefinitionDSL]) -> BTreeMap<String, usize> {
    let mut links = Vec::new();
    let needs = |d: &CardDefinitionDSL| d.digital_only || named_cards(d).next().is_some();
    for (i, d) in defs.iter().enumerate().filter(|(_, d)| needs(d)) {
        if d.verify_for_registration().is_ok()
            && let Ok(ids) = digital_dependencies(d)
            && !ids.is_empty()
        {
            links.push((i, ids));
        }
    }
    if links.is_empty() {
        return BTreeMap::new();
    }
    let indexes: BTreeMap<_, _> = defs
        .iter()
        .enumerate()
        .map(|(i, d)| (d.card_def_id.clone(), i))
        .collect();
    if indexes.len() != defs.len() {
        return BTreeMap::new();
    }
    let mut dependents = BTreeMap::<usize, Vec<usize>>::new();
    let mut counts = vec![0usize; defs.len()];
    for (i, ids) in links {
        for id in ids {
            if let Some(&other) = indexes.get(&id) {
                dependents.entry(other).or_default().push(i);
                counts[i] += 1;
            }
        }
    }
    let mut ready = counts
        .iter()
        .enumerate()
        .filter_map(|(i, &n)| (n == 0).then_some(i))
        .collect::<std::collections::VecDeque<_>>();
    let mut rank = vec![usize::MAX; defs.len()];
    let mut next = 0;
    while let Some(i) = ready.pop_front() {
        rank[i] = next;
        next += 1;
        for &other in dependents.get(&i).into_iter().flatten() {
            counts[other] -= 1;
            if counts[other] == 0 {
                ready.push_back(other);
            }
        }
    }
    // A cycle has no trusted starting definition in this batch. Keep its
    // order stable and let the ordinary missing-dependency check report it.
    defs.sort_by_cached_key(|d| rank[indexes[&d.card_def_id]]);
    indexes
}

pub(super) fn run_with_registry(
    d: &CardDefinitionDSL,
    registry: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    if !d.digital_only && named_cards(d).next().is_none() {
        return run(d);
    }
    use fineprint_dsl::card::SupportStatus;
    let mut dependencies = BTreeMap::new();
    for id in digital_dependencies(d)? {
        let Some(card) = registry.get(&id).filter(|card| {
            matches!(
                card.support_status,
                SupportStatus::AutoParsed | SupportStatus::Verified
            )
        }) else {
            return Err(format!(
                "smoke test: missing or unplayable dependency {:?}",
                id.chars().take(128).collect::<String>()
            ));
        };
        dependencies.insert(id, card.clone());
    }
    check(d, &dependencies).map_err(|e| format!("smoke test: {e}"))
}

pub(crate) fn run(d: &CardDefinitionDSL) -> Result<(), String> {
    check(d, &BTreeMap::new()).map_err(|e| format!("smoke test: {e}"))
}

/// Select the ordinary main face or left half and validate keyword expansion
/// and each declared ability zone before attempting the play.
///
/// # Errors
/// Unsupported layouts, zones, keyword parameters and impossible plays.
pub fn plan(d: &CardDefinitionDSL) -> Result<Plan, String> {
    let mut plan = plan_face(d, 0)?;
    // Use the registration trial for dynamic entry values. Its isolated resolver does not
    // run the scenario heartbeat, so a zero-toughness entrant is still observable here.
    if plan.destination == ZoneKind::Battlefield
        && !plan.placement
        && (plan
            .result
            .toughness
            .as_ref()
            .and_then(crate::layers::literal_of)
            .is_some_and(|n| n <= 0)
            || plan.result.abilities.iter().any(|a| {
                matches!(a, AbilityAST::Static(_))
                    || matches!(a, AbilityAST::Keyword(k) if k.keyword == "RIOT")
            }))
    {
        check_face(d, 0, &mut plan, true, &BTreeMap::new())?;
    }
    // A scenario names its definitions by hash. The trials don't, and hashing each helper took
    // nearly half of their time.
    let seal = |d: &mut CardDefinitionDSL| {
        *d = d.clone().seal().map_err(|e| e.to_string())?;
        Ok::<_, String>(())
    };
    plan.target.as_mut().map_or(Ok(()), seal)?;
    for helper in &mut plan.helpers {
        seal(&mut helper.definition)?;
    }
    Ok(plan)
}

/// CR 712.6b, 712.8a, 305.9. Whether `a` is an ability of the spell that casting the nonmodal
/// double-faced card `d` transformed makes. A land back face is never a spell.
fn back_spell_has(d: &CardDefinitionDSL, a: &AbilityAST) -> Result<bool, String> {
    if d.layout == LayoutBehavior::Room {
        // CR 709.3b. On the stack only the half being cast exists.
        let right = RoomQuery::new(ZoneKind::Stack).with_cast(SplitHalf::Right);
        let vocabulary = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
        let half = RoomLayout.base_characteristics(d, &right, vocabulary);
        return Ok(half.map_err(|e| e.to_string())?.abilities.contains(a));
    }
    if !matches!(
        d.layout,
        LayoutBehavior::DfcNonmodal | LayoutBehavior::Adventurer | LayoutBehavior::Omen
    ) {
        return Ok(false);
    }
    let query = crate::api::modal_query(d, LayoutQuery::new(ZoneKind::Stack), true);
    let vocabulary = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let back = base_characteristics(d, &query, vocabulary).map_err(|e| e.to_string())?;
    Ok(!back.card_types.contains("Land") && back.abilities.contains(a))
}

// A printed ability of the other face is checked in its own battlefield state.
fn alternate_permanent_has(d: &CardDefinitionDSL, a: &AbilityAST) -> Result<bool, String> {
    let vocab = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let mut q = LayoutQuery::new(ZoneKind::Battlefield);
    let result = match d.layout {
        LayoutBehavior::DfcNonmodal => {
            q.status.face_up = FaceUp::Back;
            base_characteristics(d, &q, vocab)
        }
        LayoutBehavior::Flip => {
            q.status.flipped = true;
            base_characteristics(d, &q, vocab)
        }
        LayoutBehavior::Room => {
            let room = RoomQuery::new(ZoneKind::Battlefield)
                .with_doors(RoomDoors::on_enter(Some(SplitHalf::Right)));
            RoomLayout.base_characteristics(d, &room, vocab)
        }
        // A double-faced token turned over (CR 707.8a), and the combined back face that a melded
        // permanent has (CR 713.5c).
        LayoutBehavior::DfcToken | LayoutBehavior::Meld => {
            let kind = if d.layout == LayoutBehavior::Meld {
                FaceKind::MeldResult
            } else {
                FaceKind::Back
            };
            let Some(face) = d.faces.iter().find(|f| f.face_kind == kind) else {
                return Ok(false);
            };
            Characteristics::from_face(face, vocab).map_err(Into::into)
        }
        _ => return Ok(false),
    }
    .map_err(|e| e.to_string())?;
    Ok(!result.card_types.contains("Instant")
        && !result.card_types.contains("Sorcery")
        && result.abilities.contains(a))
}

/// CR 723.3b, 723.3c. Whether `a` is an ability of the prepare spell of `d`, whose copy is created in
/// exile and cast from there. The card itself never has it.
fn prepare_spell_has(d: &CardDefinitionDSL, a: &AbilityAST) -> Result<bool, String> {
    if d.layout != LayoutBehavior::Preparation {
        return Ok(false);
    }
    let vocab = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let copy = crate::layouts::prepare_spell_characteristics(d, vocab);
    Ok(copy.map_err(|e| e.to_string())?.abilities.contains(a))
}

fn plan_face(d: &CardDefinitionDSL, index: u32) -> Result<Plan, String> {
    let chars = |zone| {
        if matches!(
            d.layout,
            LayoutBehavior::DfcModal | LayoutBehavior::Split | LayoutBehavior::Prototype
        ) {
            let q = crate::api::modal_query(d, LayoutQuery::new(zone), index == 1);
            return base_characteristics(
                d,
                &q,
                RulesVocabulary::bundled().map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string());
        }
        characteristics(d, zone)
    };
    let initial = placement(d);
    let mut seen = std::collections::BTreeSet::new();
    for a in d
        .faces
        .iter()
        .enumerate()
        .filter(|(i, _)| match d.layout {
            LayoutBehavior::DfcModal | LayoutBehavior::Split => *i == index as usize,
            // The alternate characteristics change only cost, color, power and toughness.
            LayoutBehavior::Prototype => *i == 0,
            _ => true,
        })
        .flat_map(|(_, f)| &f.abilities)
    {
        if !seen.insert(&a.base().ability_id) {
            return Err("duplicate ability id".into());
        }
        if let AbilityAST::Keyword(k) = a {
            // The format and pregame hosts consume these markers directly,
            // outside the expansion registry (api/host/play.rs: pregame_action).
            if k.keyword == "STARTING_INTENSITY" {
                if !d.digital_only
                    || !d.faces.iter().any(|face| {
                        face.abilities.contains(a)
                            && crate::format::digital_1::starting_intensity(&face.abilities)
                                .is_some()
                    })
                {
                    return Err("invalid digital starting intensity".into());
                }
            } else if k.keyword == "LEADER_ELIGIBLE" {
                if k.params.as_ref().is_some_and(|p| !p.is_empty())
                    || !d.leader_eligibility.as_ref().is_some_and(|l| l.eligible)
                {
                    return Err("missing or inconsistent printed leader permission".into());
                }
            } else if k.keyword == "PARTNER_WITH" {
                crate::keywords::named_partner(k).ok_or("invalid named partner search")?;
            } else if k.keyword == "PARTNER" {
                // Leader pairing compares the same variant on both cards. Named
                // partners also need a search trigger and are not this marker.
                if let Some(params) = &k.params
                    && !params.is_empty()
                    && (params.len() != 1
                        || !matches!(
                            params.get("variant").and_then(|v| v.as_str()),
                            Some(
                                "friends forever"
                                    | "character select"
                                    | "survivors"
                                    | "king and queen"
                                    | "father & son"
                            )
                        ))
                {
                    return Err("unsupported partner parameters".into());
                }
            } else if k.keyword == "REVEAL_FROM_OPENING_HAND" {
                crate::support::opening_reveal(k)?;
            } else if k.keyword == "BEGIN_ON_BATTLEFIELD" {
                crate::support::opening_entry(k)?;
            } else if matches!(
                k.keyword.as_str(),
                "ANTE_ONLY" | "CHOOSE_A_BACKGROUND" | "DOCTORS_COMPANION"
            ) || (d.layout == LayoutBehavior::Intrigue
                && matches!(k.keyword.as_str(), "HIDDEN_AGENDA" | "DOUBLE_AGENDA"))
            {
                if k.params.as_ref().is_some_and(|p| !p.is_empty()) {
                    return Err("opening action takes no parameters".into());
                }
            } else {
                ALL_KEYWORDS.expand(k).map_err(|e| e.to_string())?;
            }
        }
        for zone in a.base().functions_in.iter().flatten() {
            let zone = match zone {
                Zone::Library => ZoneKind::Library,
                Zone::Hand => ZoneKind::Hand,
                Zone::Battlefield => ZoneKind::Battlefield,
                Zone::Graveyard => ZoneKind::Graveyard,
                Zone::Stack => ZoneKind::Stack,
                Zone::Exile => ZoneKind::Exile,
                Zone::Command => ZoneKind::Command,
                Zone::Ante | Zone::OutsideGame => return Err("unsupported functionsIn zone".into()),
            };
            if !chars(zone)?.abilities.contains(a)
                && !(zone == ZoneKind::Stack && back_spell_has(d, a)?)
                && !(matches!(zone, ZoneKind::Stack | ZoneKind::Exile) && prepare_spell_has(d, a)?)
                && !(zone == ZoneKind::Battlefield && alternate_permanent_has(d, a)?)
            {
                return Err(format!("{} unavailable in {zone:?}", a.base().ability_id));
            }
        }
    }
    if let Some(why) = crate::api::unplayable_keyword(d) {
        return Err(why);
    }
    if let Some(destination) = initial {
        let mut result = chars(destination)?;
        crate::layers::intrinsic_mana(&mut result);
        if destination == ZoneKind::Battlefield {
            crate::layers::intrinsic_siege(&mut result);
        }
        return Ok(Plan {
            placement: true,
            land: false,
            destination,
            result,
            target: None,
            helpers: Vec::new(),
            target_seats: (PlayerId::new(1), PlayerId::new(1)),
            tapped_target: false,
            combat: None,
        });
    }
    let land = if d.layout == LayoutBehavior::DfcModal {
        chars(ZoneKind::Battlefield)?.card_types.contains("Land")
    } else {
        chars(ZoneKind::Hand)?.card_types.contains("Land")
    };
    let c = chars(if land {
        ZoneKind::Battlefield
    } else {
        ZoneKind::Stack
    })?;
    let destination = if c.card_types.contains("Instant") || c.card_types.contains("Sorcery") {
        ZoneKind::Graveyard
    } else if land
        || ["Artifact", "Battle", "Creature", "Enchantment", "Luminary"]
            .iter()
            .any(|t| c.card_types.contains(*t))
    {
        ZoneKind::Battlefield
    } else {
        return Err("no supported cast or play".into());
    };
    // CR 303.4a. A player is already available. Give object Auras
    // a permanent of the requested type rather than assuming a creature.
    let enchant = c.abilities.iter().find_map(|a| {
        let AbilityAST::Keyword(k) = a else {
            return None;
        };
        if !k.keyword.eq_ignore_ascii_case("ENCHANT") {
            return None;
        }
        k.params.as_ref()
    });
    let as_chosen = enchant.and_then(|params| params.get("onlyAsChosen"));
    let enchant = enchant.and_then(|params| params.get("object"));
    // Graveyard targets are materialized by the announcement trial.
    // Do not put a spell card on the battlefield to serve as a host.
    let off_board = enchant
        .and_then(|s| s.get("zones"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|zones| zones.iter().any(|z| z == "GRAVEYARD"));
    let wanted = if c.subtypes.contains("Aura")
        && !off_board
        && enchant.and_then(|s| s.get("player")).is_none()
    {
        let mut what = enchant
            .and_then(|s| serde_json::from_value::<ObjectSelectorAST>(s.clone()).ok())
            .and_then(|s| Wanted::of(&s, &c.rules_text))
            .unwrap_or_default();
        if what.types.is_empty() {
            what.types.push("Creature");
        }
        if let Some(chosen) = as_chosen.and_then(|p| serde_json::from_value(p.clone()).ok()) {
            what.add(&chosen);
        }
        vec![what]
    } else {
        required_permanents(&c.abilities, &c.rules_text)?
    };
    // Each required slot is allowed different owners, controllers, types,
    // numbers and status. The live matcher still decides what is legal.
    let (owner, controller) = seats(wanted.first(), destination);
    let combat = if wanted.iter().any(|w| w.combat == Some(CombatRole::Blocker)) {
        Some(CombatRole::Blocker)
    } else {
        // CR 506.2. A player defends only while something attacks.
        let attack = wanted.iter().any(|w| w.defended);
        let role = wanted.iter().find_map(|w| w.combat);
        role.or(attack.then_some(CombatRole::Attacker))
    };
    let mut target = permanent_helper(d, &wanted[..wanted.len().min(1)])?;
    // CR 704.5f, 704.5m. A negative modifier can kill the 1/1 helper and
    // immediately put the Aura in the graveyard. Give the fixture enough
    // toughness to observe attachment after the first state-based actions.
    if c.subtypes.contains("Aura")
        && let Some(helper) = &mut target
        && helper.faces[0].toughness.is_some()
    {
        use fineprint_dsl::ability::{Affected, PtValue, StaticEffect};
        use fineprint_dsl::expr::ReferenceAST;
        let mut toughness = helper.faces[0]
            .toughness
            .as_ref()
            .and_then(crate::layers::literal_of)
            .unwrap_or(1);
        for ability in &c.abilities {
            let AbilityAST::Static(a) = ability else {
                continue;
            };
            for effect in &a.effects {
                if let StaticEffect::Char(change) = effect
                    && {
                        let enchanted =
                            Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::Enchanted));
                        change.affected == enchanted
                            || matches!(change.affected,Affected::SameAsLayer(layer)
                            if a.effects.iter().any(|s| matches!(s,StaticEffect::Char(first)
                                if first.layer==layer && first.affected==enchanted)))
                    }
                    && change.modification.op == "MODIFY_PT"
                    && let Some(PtValue::Int(delta)) = change.modification.toughness
                    && delta < 0
                {
                    toughness = toughness
                        .checked_sub(delta)
                        .ok_or("invalid trial toughness")?;
                }
            }
        }
        if toughness > 1 {
            helper.faces[0].toughness = Some(ValueExpressionAST::Literal(toughness));
        }
    }
    // CR 202.3a, 704.5f. The helper has no mana cost. An Aura that makes the mana value of its
    // host its toughness would kill it, and follow it.
    if c.subtypes.contains("Aura")
        && let Some(helper) = &mut target
        && helper.faces[0].mana_cost.is_none()
        && c.abilities.iter().any(sizes_by_mana_value)
    {
        let cost = fineprint_dsl::mana::ManaCostDSL::parse("{2}");
        helper.faces[0].mana_cost = Some(cost.map_err(|e| e.to_string())?);
    }
    let helpers = trial_helpers(d, &wanted, target.as_ref(), destination, combat)?;
    let mut result = chars(destination)?;
    crate::layers::intrinsic_mana(&mut result);
    if destination == ZoneKind::Battlefield {
        crate::layers::intrinsic_siege(&mut result);
    }
    Ok(Plan {
        placement: false,
        land,
        destination,
        result,
        target: helpers.first().map(|h| h.definition.clone()),
        helpers,
        target_seats: (owner, controller),
        combat,
        tapped_target: wanted.first().is_some_and(|w| w.tapped),
    })
}

/// Whether a static ability sets a toughness to a mana value.
fn sizes_by_mana_value(ability: &AbilityAST) -> bool {
    use fineprint_dsl::ability::{PtValue, StaticEffect};
    let AbilityAST::Static(a) = ability else {
        return false;
    };
    a.effects.iter().any(|effect| {
        matches!(effect, StaticEffect::Char(change)
            if change.modification.op == "SET_BASE_PT"
                && matches!(change.modification.toughness, Some(PtValue::Expr(
                    ValueExpressionAST::Attr { attr: ObjectAttr::ManaValue, .. }))))
    })
}

fn seats(wanted: Option<&Wanted>, destination: ZoneKind) -> (PlayerId, PlayerId) {
    let caster = PlayerId::new(1);
    let opponent = PlayerId::new(2);
    let own = wanted.is_some_and(|w| w.owned) || destination != ZoneKind::Graveyard;
    let owner = if own { caster } else { opponent };
    let controller = if wanted.is_some_and(|w| w.opposing) {
        opponent
    } else if own
        || wanted.is_some_and(|w| {
            w.controlled
                || matches!(
                    w.combat,
                    Some(CombatRole::Attacker | CombatRole::Blocked | CombatRole::Unblocked)
                )
        })
    {
        caster
    } else {
        opponent
    };
    (owner, controller)
}

fn trial_helpers(
    d: &CardDefinitionDSL,
    wanted: &[Wanted],
    first: Option<&CardDefinitionDSL>,
    destination: ZoneKind,
    combat: Option<CombatRole>,
) -> Result<Vec<TrialPermanent>, String> {
    let mut helpers = vec![];
    let mut anchor = false;
    for (i, w) in wanted.iter().enumerate() {
        let (owner, controller) = seats(Some(w), destination);
        let mut definition = if i == 0 {
            first.ok_or("missing primary trial permanent")?.clone()
        } else {
            let mut helper =
                permanent_helper(d, std::slice::from_ref(w))?.ok_or("missing trial permanent")?;
            helper.card_def_id.push_str(&format!("-{i}"));
            helper
        };
        let attached_to = if definition.faces[0].subtypes.iter().any(|t| t == "Aura") {
            anchor = true;
            definition.faces[0].abilities.push(
                serde_json::from_value(serde_json::json!({
                    "kind":"KEYWORD","abilityId":"enchant","keyword":"ENCHANT",
                    "params":{"object":{"pred":"IS_CREATURE","zones":["BATTLEFIELD"]}}
                }))
                .map_err(|e| e.to_string())?,
            );
            Some("anchor".to_owned())
        } else {
            None
        };
        // The initial battlefield bypasses entry replacements. Install
        // intrinsic counters here, before the first state-based action
        // check. Explicit restrictions on counters still take precedence.
        let mut counters = w.counters.clone();
        if !w.face_down {
            let face = &definition.faces[0];
            for (kind, amount) in [("loyalty", face.loyalty), ("defense", face.defense)] {
                if let Some(n) = amount {
                    counters.entry(kind.to_owned()).or_insert(n);
                }
            }
        }
        helpers.push(TrialPermanent {
            label: if i == 0 {
                "target".to_owned()
            } else {
                format!("target{i}")
            },
            definition,
            owner,
            controller,
            tapped: w.tapped,
            token: w.token,
            entered_this_turn: w.entered_this_turn,
            damage: w.damage,
            counters,
            face_down: w.face_down,
            attached_to,
            role: w.combat,
        });
    }
    for (i, w) in wanted.iter().enumerate() {
        for (aura, needed) in [(true, w.enchanted), (false, w.equipped)] {
            if !needed {
                continue;
            }
            let host = &helpers[i];
            let label = format!("{}-{i}", if aura { "aura" } else { "equipment" });
            let mut item = target(d, if aura { "Enchantment" } else { "Artifact" })?;
            item.card_def_id.push_str(&format!("-{label}"));
            let face = &mut item.faces[0];
            face.subtypes
                .push(if aura { "Aura" } else { "Equipment" }.into());
            if aura {
                face.abilities.push(
                    serde_json::from_value(serde_json::json!({
                        "kind":"KEYWORD","abilityId":"attach","keyword":"ENCHANT",
                        "params":{"object":{"pred":"IS_PERMANENT","zones":["BATTLEFIELD"]}}
                    }))
                    .map_err(|e| e.to_string())?,
                );
            }
            helpers.push(TrialPermanent {
                label,
                definition: item,
                owner: host.owner,
                controller: host.controller,
                tapped: false,
                token: false,
                entered_this_turn: false,
                damage: None,
                counters: BTreeMap::new(),
                face_down: false,
                attached_to: Some(host.label.clone()),
                role: None,
            });
        }
    }
    let caster = PlayerId::new(1);
    for (label, needed) in [
        ("anchor", anchor),
        (
            "attacker",
            combat == Some(CombatRole::Blocker) || wanted.iter().any(|w| w.defended),
        ),
    ] {
        if needed {
            let mut helper = target(d, "Creature")?;
            helper.card_def_id.push_str(&format!("-{label}"));
            let attacker = label == "attacker";
            helpers.push(TrialPermanent {
                label: label.to_owned(),
                definition: helper,
                owner: caster,
                controller: caster,
                tapped: attacker,
                token: false,
                entered_this_turn: false,
                damage: None,
                counters: BTreeMap::new(),
                face_down: false,
                attached_to: None,
                role: attacker.then_some(CombatRole::Attacker),
            });
        }
    }
    Ok(helpers)
}

fn permanent_helper(
    d: &CardDefinitionDSL,
    wanted: &[Wanted],
) -> Result<Option<CardDefinitionDSL>, String> {
    use std::collections::BTreeSet;
    let types: BTreeSet<_> = wanted
        .iter()
        .flat_map(|w| w.types.iter().copied())
        .collect();
    if types.is_empty() {
        return Ok(None);
    }
    let mut helper = target_of(d, &types.into_iter().collect::<Vec<_>>())?;
    let keywords: BTreeSet<_> = wanted.iter().flat_map(|w| &w.keywords).collect();
    for keyword in keywords {
        let mut a = crate::layers::keyword_counter_ability(keyword);
        if let AbilityAST::Keyword(k) = &mut a
            && let Err(bare) = ALL_KEYWORDS.expand(k)
        {
            // A keyword with a cost has one of its own on the helper.
            let mut priced = serde_json::to_value(&*k).map_err(|e| e.to_string())?;
            priced["params"] = serde_json::json!({"cost": [{"cost": "PAY_MANA", "mana": "{1}"}]});
            *k = serde_json::from_value(priced).map_err(|e| e.to_string())?;
            ALL_KEYWORDS.expand(k).map_err(|_| bare.to_string())?;
        }
        helper.faces[0].abilities.push(a);
    }
    helper.faces[0].supertypes = wanted
        .iter()
        .flat_map(|w| &w.supertypes)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    helper.faces[0].subtypes = wanted
        .iter()
        .flat_map(|w| &w.subtypes)
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let face = &mut helper.faces[0];
    let colors = wanted.iter().fold(0, |bits, w| bits | w.colors);
    if colors != 0 {
        face.color_indicator = fineprint_dsl::card::ColorBitmask::new(colors);
        helper.color_identity = face.color_indicator.ok_or("invalid trial color")?;
    }
    if face.power.is_some() {
        if let Some(power) = wanted.iter().find_map(|w| w.power) {
            face.power = Some(ValueExpressionAST::Literal(power));
        }
        if let Some(toughness) = wanted.iter().find_map(|w| w.toughness) {
            face.toughness = Some(ValueExpressionAST::Literal(toughness));
        } else if wanted
            .iter()
            .any(|w| matches!(w.damage, Some((DamageRole::Received, _))))
        {
            // One point must be nonlethal before the trial spell is cast.
            face.toughness = Some(ValueExpressionAST::Literal(2));
        }
    }
    if wanted.iter().any(|w| w.adventure) {
        let mut side = face.clone();
        side.name = format!("{} side", face.name);
        side.face_kind = fineprint_dsl::card::FaceKind::Adventure;
        side.card_types = vec!["Sorcery".into()];
        side.subtypes = vec!["Adventure".into()];
        side.supertypes.clear();
        side.abilities.clear();
        (side.power, side.toughness) = (None, None);
        helper.layout = fineprint_dsl::card::LayoutBehavior::Adventurer;
        helper.faces.truncate(1);
        helper.faces.push(side);
    }
    if wanted.iter().any(|w| w.double_faced) && helper.faces.len() == 1 {
        let mut back = helper.faces[0].clone();
        back.name = format!("{} back", back.name);
        back.face_kind = fineprint_dsl::card::FaceKind::Back;
        back.mana_cost = None;
        helper.layout = fineprint_dsl::card::LayoutBehavior::DfcNonmodal;
        helper.faces.push(back);
    }
    let face = &mut helper.faces[0];
    if let Some(mana) = wanted.iter().find_map(|w| w.mana) {
        face.mana_cost = Some(
            fineprint_dsl::mana::ManaCostDSL::parse(&format!("{{{mana}}}"))
                .map_err(|e| e.to_string())?,
        );
    }
    Ok(Some(helper))
}

/// Whether `value` is the attribute `attr` of the tested object itself.
fn own_number(value: &ValueExpressionAST, attr: &ObjectAttr) -> bool {
    matches!(value, ValueExpressionAST::Attr { reference: ReferenceAST::Affected, attr: a } if a == attr)
}

// Choose a witness for one numeric restriction. The normal legality check
// still rejects contradictory restrictions and missing values.
fn witness(cmp: fineprint_dsl::expr::Cmp, value: &ValueExpressionAST, default: i64) -> Option<i64> {
    use fineprint_dsl::expr::Cmp;
    let n = crate::layers::literal_of(value)?;
    Some(match cmp {
        Cmp::Eq => n,
        Cmp::Ne if default == n => n.checked_add(1)?,
        Cmp::Ne => default,
        Cmp::Lt => default.min(n.checked_sub(1)?),
        Cmp::Le => default.min(n),
        Cmp::Ge => default.max(n),
        Cmp::Gt => default.max(n.checked_add(1)?),
    })
}

/// A helper candidate, always subject to the ordinary target legality check.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Wanted {
    power: Option<i64>,
    toughness: Option<i64>,
    mana: Option<i64>,
    colors: u8,
    counters: BTreeMap<String, i64>,
    tapped: bool,
    face_down: bool,
    permanent: bool,
    token: bool,
    entered_this_turn: bool,
    damage: Option<(DamageRole, bool)>,
    opposing: bool,
    /// Whether a defending player has to control it.
    defended: bool,
    equipped: bool,
    enchanted: bool,
    subtypes: Vec<String>,
    keywords: Vec<String>,
    supertypes: Vec<String>,
    combat: Option<CombatRole>,
    /// Whether the helper has an Adventure.
    adventure: bool,
    double_faced: bool,
    /// The card types to put on the helper. Empty if the selector names none.
    pub(crate) types: Vec<&'static str>,
    /// Whether the player who chooses it has to control it.
    pub(crate) controlled: bool,
    /// Whether the player who chooses it has to own it.
    pub(crate) owned: bool,
}

impl Wanted {
    // CR 601.2c. The usual trial creature has no subtypes and no color.
    // Give independent helpers a real characteristic they can share.
    pub(crate) fn satisfy_group(&mut self, group: Option<fineprint_dsl::ability::TargetGroup>) {
        use fineprint_dsl::ability::TargetGroup as G;
        match group {
            Some(G::SharedCreatureType) if self.subtypes.is_empty() => {
                self.subtypes.push("Bird".into())
            }
            Some(G::SharedColor) if self.colors == 0 => self.colors = 1,
            _ => (),
        }
    }

    /// Choose a positive branch of a type disjunction and satisfy the other constraints.
    pub(crate) fn of(
        selector: &ObjectSelectorAST,
        text: &fineprint_dsl::text::TextTokenStream,
    ) -> Option<Self> {
        let selector = crate::layers::resolve_selector_words(selector, text).ok()?;
        let ObjectSelectorAST::Filter(filter) = selector else {
            return None;
        };
        let mut out = Wanted::default();
        out.add(filter.predicate.as_deref()?);
        if (out.power.is_some() || out.toughness.is_some() || out.combat.is_some() || out.face_down)
            && !out.types.contains(&"Creature")
        {
            out.types.push("Creature");
        }
        if out.permanent && out.types.is_empty() {
            out.types.push("Artifact");
        }
        Some(out)
    }

    /// Materialize a stack or graveyard helper with all the constraints of this slot.
    pub(crate) fn off_board(
        mut self,
        subject: &CardDefinitionDSL,
        graveyard: bool,
    ) -> Result<CardDefinitionDSL, String> {
        if self.types.is_empty() || (!graveyard && self.types.contains(&"Land")) {
            self.types = vec!["Instant"];
        }
        permanent_helper(subject, &[self])?.ok_or_else(|| "missing trial object".to_owned())
    }

    fn add(&mut self, predicate: &PredicateAST) {
        use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, WordRef};
        let word = match predicate {
            PredicateAST::And(all) => {
                all.iter().for_each(|p| self.add(p));
                return;
            }
            PredicateAST::Or(options) => {
                if let Some(first) = options.first() {
                    self.add(first);
                }
                return;
            }
            PredicateAST::Not(inner) => {
                match inner.as_ref() {
                    PredicateAST::ControlledBy {
                        player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
                    } => self.opposing = true,
                    PredicateAST::IsColorless => self.colors |= 1,
                    _ => {}
                }
                return;
            }
            PredicateAST::DamageThisTurn { role, combat } => {
                self.permanent = true;
                self.damage = Some((*role, combat.unwrap_or(false)));
                return;
            }
            PredicateAST::HasAdventure => {
                self.adventure = true;
                return;
            }
            PredicateAST::IsDoubleFaced => {
                self.double_faced = true;
                return;
            }
            PredicateAST::EnteredThisTurn | PredicateAST::EnteredSinceYourLastTurn => {
                self.permanent = true;
                self.entered_this_turn = true;
                return;
            }
            PredicateAST::IsToken => {
                self.permanent = true;
                self.token = true;
                return;
            }
            PredicateAST::HasDesignation { kind } => {
                match kind.as_str() {
                    "MODIFIED" => {
                        self.counters.entry("charge".to_owned()).or_insert(1);
                    }
                    "EQUIPPED" => self.equipped = true,
                    "ENCHANTED" | "OTHER_AURA" => self.enchanted = true,
                    _ => (),
                }
                return;
            }
            PredicateAST::HasCounter { kind, compare } => {
                let n = match compare {
                    None => Some(1),
                    Some((cmp, expression)) => witness(*cmp, expression, 1),
                };
                if let Some(n) = n.filter(|&n| n > 0) {
                    self.counters.insert(kind.clone(), n);
                    // A trivial helper must survive until targets are chosen.
                    if kind == "-1/-1" && self.toughness.is_none() {
                        self.toughness = n.checked_add(1);
                    }
                }
                return;
            }
            // Compared with its own other number: the toughness stays, so that it survives.
            PredicateAST::Power { cmp, value } if own_number(value, &ObjectAttr::Toughness) => {
                let n = ValueExpressionAST::Literal(self.toughness.unwrap_or(1));
                self.power = witness(*cmp, &n, self.power.unwrap_or(1));
                return;
            }
            PredicateAST::Toughness { cmp, value } if own_number(value, &ObjectAttr::Power) => {
                use fineprint_dsl::expr::Cmp;
                let n = ValueExpressionAST::Literal(self.toughness.unwrap_or(1));
                let flipped = match cmp {
                    Cmp::Lt => Cmp::Gt,
                    Cmp::Le => Cmp::Ge,
                    Cmp::Gt => Cmp::Lt,
                    Cmp::Ge => Cmp::Le,
                    other => *other,
                };
                self.power = witness(flipped, &n, self.power.unwrap_or(1));
                return;
            }
            PredicateAST::Power { cmp, value } => {
                let base = self.power.unwrap_or(1);
                self.power = witness(*cmp, value, base).or_else(|| {
                    // A live count is nonnegative even when the source zone
                    // starts empty. A creature can have negative power and
                    // still survive to be chosen. Check the actual selector
                    // at announcement and resolution as for any other helper.
                    use fineprint_dsl::expr::Cmp;
                    match (cmp, value.as_ref()) {
                        (Cmp::Lt, ValueExpressionAST::Count(_)) => Some(base.min(-1)),
                        (Cmp::Le, ValueExpressionAST::Count(_)) => Some(base.min(0)),
                        // More than the life that a trial player has.
                        (
                            Cmp::Ge | Cmp::Gt,
                            ValueExpressionAST::PlayerAttr {
                                attr: fineprint_dsl::expr::PlayerAttr::Life,
                                ..
                            },
                        ) => Some(base.max(1000)),
                        _ => self.power,
                    }
                });
                return;
            }
            PredicateAST::Toughness { cmp, value } => {
                self.toughness = witness(*cmp, value, self.toughness.unwrap_or(1));
                return;
            }
            PredicateAST::ManaValue { cmp, value } => {
                self.mana = witness(*cmp, value, self.mana.unwrap_or(0));
                return;
            }
            PredicateAST::IsMulticolored => {
                self.colors |= 3;
                return;
            }
            PredicateAST::HasColor {
                value: WordRef::Name(name),
            } => {
                self.colors |= match name.to_ascii_lowercase().as_str() {
                    "white" | "w" => 1,
                    "blue" | "u" => 2,
                    "black" | "b" => 4,
                    "red" | "r" => 8,
                    "green" | "g" => 16,
                    _ => 0,
                };
                return;
            }
            PredicateAST::Unblocked => {
                self.combat = Some(CombatRole::Unblocked);
                return;
            }
            PredicateAST::AttackingPlayer { player } => {
                self.opposing |= *player == PlayerSelectorAST::Ref(ReferenceAST::Controller);
                self.controlled |= *player == PlayerSelectorAST::Ref(ReferenceAST::EachOpponent);
                self.combat.get_or_insert(CombatRole::Attacker);
                return;
            }
            PredicateAST::Attacking => {
                self.combat.get_or_insert(CombatRole::Attacker);
                return;
            }
            PredicateAST::Blocking | PredicateAST::Blocks { .. } => {
                self.combat = Some(CombatRole::Blocker);
                return;
            }
            PredicateAST::Blocked | PredicateAST::BlockedBy { .. } => {
                self.combat = Some(CombatRole::Blocked);
                return;
            }
            PredicateAST::HasSupertype {
                value: WordRef::Name(name),
            } => {
                self.supertypes.push(name.clone());
                return;
            }
            PredicateAST::FaceDown => {
                self.face_down = true;
                return;
            }
            PredicateAST::Tapped => {
                self.tapped = true;
                return;
            }
            PredicateAST::IsPermanent => {
                self.permanent = true;
                return;
            }
            PredicateAST::HasKeyword { keyword } => {
                self.keywords.push(keyword.clone());
                return;
            }
            PredicateAST::ControlledBy { player } => {
                let defending = fineprint_dsl::expr::PlayerGroup::DefendingPlayers;
                self.defended |= *player == PlayerSelectorAST::Players(defending);
                self.opposing |= self.defended;
                // The caster is the active player of a trial.
                self.controlled |= *player == PlayerSelectorAST::Ref(ReferenceAST::ActivePlayer);
                self.opposing |= *player == PlayerSelectorAST::Ref(ReferenceAST::EachOpponent);
                self.controlled |= *player == PlayerSelectorAST::Ref(ReferenceAST::Controller);
                return;
            }
            PredicateAST::OwnedBy { player } => {
                self.owned |= *player == PlayerSelectorAST::Ref(ReferenceAST::Controller);
                return;
            }
            PredicateAST::IsCreature => "Creature",
            PredicateAST::IsLand => "Land",
            PredicateAST::HasSubtype {
                value: WordRef::Name(name),
            } => {
                let Some(kind) = RulesVocabulary::bundled().ok().and_then(|v| {
                    v.subtype_groups
                        .iter()
                        .find(|g| g.subtypes.contains(name))?
                        .card_types
                        .iter()
                        .find(|k| HELPER_TYPES.contains(&k.as_str()))
                }) else {
                    return;
                };
                self.subtypes.push(name.clone());
                kind
            }
            PredicateAST::HasCardType {
                value: WordRef::Name(name),
            } => name,
            _ => return,
        };
        if let Some(kind) = HELPER_TYPES.into_iter().find(|k| *k == word)
            && !self.types.contains(&kind)
        {
            self.types.push(kind);
        }
    }
}

/// Types of synthetic targets in any zone.
const HELPER_TYPES: [&str; 8] = [
    "Artifact",
    "Battle",
    "Creature",
    "Enchantment",
    "Land",
    "Luminary",
    "Instant",
    "Sorcery",
];

/// CR 601.2c. The least number of targets of an ordinary cast, for which nothing optional is paid.
fn settled_minimum(slot: &fineprint_dsl::ability::TargetSlotAST) -> u32 {
    fn plain(value: &ValueExpressionAST) -> Option<i64> {
        use fineprint_dsl::expr::MathOp;
        match value {
            ValueExpressionAST::Literal(n) => Some(*n),
            ValueExpressionAST::Memory(key) if key.starts_with("costPaid.") => Some(0),
            ValueExpressionAST::Math { op, lhs, rhs } => {
                let (l, r) = (plain(lhs)?, plain(rhs)?);
                match op {
                    MathOp::Add => l.checked_add(r),
                    MathOp::Sub => l.checked_sub(r),
                    MathOp::Mul => l.checked_mul(r),
                    MathOp::Min => Some(l.min(r)),
                    MathOp::Max => Some(l.max(r)),
                    MathOp::DivFloor | MathOp::DivCeil => None,
                }
            }
            _ => None,
        }
    }
    match &slot.x_bound {
        Some(fineprint_dsl::ability::XBound::ExactValue(value)) => plain(value)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(slot.min),
        _ => slot.min,
    }
}

// Supply the ordinary cast's required permanents even if an alternate cost
// would remove targeting. Stack targets are provided by SpellTrial itself.
fn required_permanents(
    abilities: &[AbilityAST],
    text: &fineprint_dsl::text::TextTokenStream,
) -> Result<Vec<Wanted>, String> {
    let helper = |slot: &fineprint_dsl::ability::TargetSlotAST| -> Option<(Wanted, u32, bool)> {
        // CR 115.9b-c. Supply a permanent for the *inner* spell's
        // target, without confusing its type with the spell being tested.
        use fineprint_dsl::ability::StackTargets;
        if slot.min > 0
            && let Some(
                StackTargets::Matches(pred) | StackTargets::Only(pred) | StackTargets::Source(pred),
            ) = &slot.stack_targets
        {
            let inner = ObjectSelectorAST::Filter(fineprint_dsl::expr::SelectorFilter {
                zones: Some(vec![Zone::Battlefield]),
                predicate: Some(pred.clone()),
                count: None,
                ordering: None,
            });
            return Wanted::of(&inner, text)
                .map(|mut wanted| {
                    if matches!(slot.stack_targets, Some(StackTargets::Source(_)))
                        && wanted.types.is_empty()
                    {
                        wanted.types.push("Artifact");
                    }
                    wanted
                })
                .filter(|w| !w.types.is_empty())
                .map(|w| (w, 1, false));
        }
        let min = settled_minimum(slot);
        if min == 0
            || !matches!(&slot.selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_ref().is_none_or(|z| z.contains(&Zone::Battlefield)))
        {
            return None;
        }
        Wanted::of(&slot.selector, text)
            .filter(|w| {
                !w.types.is_empty() && !w.types.iter().any(|k| matches!(*k, "Instant" | "Sorcery"))
            })
            .map(|mut wanted| {
                wanted.satisfy_group(slot.group);
                // CR 601.2c. Each target needs another controller.
                let apart =
                    slot.group == Some(fineprint_dsl::ability::TargetGroup::DifferentControllers);
                // They need one and the same controller.
                wanted.opposing |=
                    slot.group == Some(fineprint_dsl::ability::TargetGroup::SameController);
                (wanted, min, apart)
            })
    };
    let mut required = vec![];
    for a in abilities {
        let AbilityAST::Spell(spell) = a else {
            continue;
        };
        required.extend(spell.targets.iter().flatten().filter_map(helper));
        if let Some(set) = &spell.modes {
            // Prefer modes with no battlefield dependency, then satisfy the minimum
            // with the earliest remaining modes. Normal announcement still decides.
            let mut groups: Vec<Vec<_>> = set
                .modes
                .iter()
                .map(|m| m.targets.iter().flatten().filter_map(helper).collect())
                .collect();
            groups.sort_by_key(|group| !group.is_empty());
            required.extend(groups.into_iter().take(set.min as usize).flatten());
        }
    }
    // Bound untrusted input before allocating a single requested copy.
    if required.iter().map(|(_, n, _)| u64::from(*n)).sum::<u64>() > 64 {
        return Err("trial battlefield budget exhausted".into());
    }
    Ok(required
        .into_iter()
        .flat_map(|(w, n, apart)| {
            (0..n).map(move |i| {
                let mut copy = w.clone();
                copy.opposing |= apart && i % 2 == 1;
                copy.controlled |= apart && i % 2 == 0;
                copy
            })
        })
        .collect())
}

fn check(
    d: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    if let Some(sheet) = &d.sticker_sheet {
        // CR 123.2, 123.7. The sheet cannot be cast. Exercise the
        // complete payload of each grant separately on a synthetic host.
        if !d.valid_sticker_sheet() {
            return Err("invalid sticker sheet".into());
        }
        let (first, second) = d.faces[0]
            .abilities
            .split_at(usize::from(sheet.ability_split));
        for abilities in [first, second] {
            let mut host = d.clone();
            host.sticker_sheet = None;
            let face = &mut host.faces[0];
            face.card_types = vec!["Creature".into()];
            face.abilities = abilities.to_vec();
            face.power = Some(ValueExpressionAST::Literal(2));
            face.toughness = Some(ValueExpressionAST::Literal(2));
            face.mana_cost =
                Some(fineprint_dsl::mana::ManaCostDSL::parse("{0}").map_err(|e| e.to_string())?);
            check(&host.seal().map_err(|e| e.to_string())?, catalog)?;
        }
        return Ok(());
    }
    crate::api::check_mode_counts(d)?;
    crate::api::check_cost_sizes(d)?;
    crate::api::check_chosen_x(d)?;
    crate::api::check_event_subjects(d)?;
    let modal = matches!(
        d.layout,
        LayoutBehavior::DfcModal | LayoutBehavior::Split | LayoutBehavior::Prototype
    );
    let mut plan = plan_face(d, 0)?;
    // REQ-ING-010a. The trial resolves only the spell, so the tokens and the granted keywords of
    // every other ability are built here. A fault that planning either face finds is reported first.
    if let Err(why) = crate::api::check_inline_tokens(d) {
        if modal {
            plan_face(d, 1)?;
        }
        return Err(why);
    }
    check_face(d, 0, &mut plan, false, catalog)?;
    if modal {
        check_face(d, 1, &mut plan_face(d, 1)?, false, catalog)?;
    }
    ability_trials::check(d, catalog)
}

/// The definition without the comparisons of a target with an earlier one, which the few objects of
/// a trial can seldom meet (CR 601.2c). Decoding has checked them.
fn unrelated(d: &CardDefinitionDSL) -> CardDefinitionDSL {
    use fineprint_dsl::ability::PreviousTarget;
    let mut d = d.clone();
    let abilities = d.faces.iter_mut().flat_map(|f| &mut f.abilities);
    for ability in abilities {
        let AbilityAST::Spell(spell) = ability else {
            continue;
        };
        let modes = spell.modes.iter_mut().flat_map(|set| &mut set.modes);
        let slots = modes.filter_map(|mode| mode.targets.as_mut());
        for slot in slots.chain(spell.targets.as_mut()).flatten() {
            if let Some(PreviousTarget::Related { different, .. }) = slot.previous {
                slot.previous =
                    (different && slot.x_bound.is_none()).then_some(PreviousTarget::Different);
            }
        }
    }
    d
}

fn check_face(
    d: &CardDefinitionDSL,
    face_index: u32,
    plan: &mut Plan,
    preview: bool,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    check_face_with(d, face_index, plan, preview, catalog, None).map(drop)
}

/// [`check_face`], or with an `ability` the trial of that ability, whose script the spell `d` has.
/// The result is then its fault, if there is one, and an error is no fault of the ability.
fn check_face_with(
    d: &CardDefinitionDSL,
    face_index: u32,
    plan: &mut Plan,
    preview: bool,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
    ability: Option<&ability_trials::Source>,
) -> Result<Option<String>, String> {
    let expected = plan.destination;
    let player = PlayerId::new(1);
    let mut game = GameState::new(1, 2, 20).map_err(|e| e.to_string())?;
    // Match the exported first turn. Pre-existing helpers enter on turn zero.
    game.set_turn_number(1);
    game.set_active_player(Some(player))
        .map_err(|e| e.to_string())?;
    let mut zones = Zones::new(game.turn_order(), ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut defs = BTreeMap::new();
    let card = game.issue_card_id().map_err(|e| e.to_string())?;
    if plan.placement {
        zones
            .create_object(&mut ids, card, player, MoveRequest::new(expected))
            .map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let object = zones
        .create_object(&mut ids, card, player, MoveRequest::new(ZoneKind::Hand))
        .map_err(|e| e.to_string())?;
    if plan.land {
        defs.insert(card, d.clone());
        let trial = SpellTrial {
            game,
            zones,
            ids,
            defs: Arc::new(defs),
            permanents: Default::default(),
            memories: Default::default(),
            lki: Default::default(),
            events: Default::default(),
            replacements: Default::default(),
        }
        .enter_land(object, player, face_index, catalog)?;
        if preview {
            // A land can grant itself a basic land type and its intrinsic
            // mana ability as soon as it enters.
            apply_entry(plan, trial, card)?;
        }
        return Ok(None);
    }
    let id = zones
        .move_object(&mut ids, object, MoveRequest::new(ZoneKind::Stack))
        .map_err(|e| e.to_string())?
        .new;
    game.stamp_object(id, crate::layers::StampReason::EntersZone)
        .map_err(|e| e.to_string())?;

    if expected == ZoneKind::Graveyard {
        // Materialize hands and libraries so draw, reveal and look effects have real inputs.
        for owner in [player, PlayerId::new(2)] {
            for zone in [ZoneKind::Hand, ZoneKind::Library, ZoneKind::Library] {
                let other = game.issue_card_id().map_err(|e| e.to_string())?;
                zones
                    .create_object(&mut ids, other, owner, MoveRequest::new(zone))
                    .map_err(|e| e.to_string())?;
                defs.insert(other, d.clone());
            }
        }
    }
    let mut permanents = crate::permanent::Permanents::default();
    let mut objects = Vec::new();
    let mut events = crate::events::EventState::default();
    for helper in plan.helpers() {
        let other = game.issue_card_id().map_err(|e| e.to_string())?;
        if helper.token {
            events.markers_mut().mark_token(other);
        }
        let id = zones
            .create_object(
                &mut ids,
                other,
                helper.owner,
                MoveRequest {
                    controller: Some(helper.controller),
                    face_down: helper.face_down,
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
            )
            .map_err(|e| e.to_string())?;
        // CR 613.7d. An effect can give a helper a static ability, which needs its timestamp.
        game.stamp_object(id, crate::layers::StampReason::EntersZone)
            .map_err(|e| e.to_string())?;
        permanents
            .enter(id, helper.controller, u64::from(helper.entered_this_turn))
            .map_err(|e| e.to_string())?;
        permanents
            .set_tapped(id, helper.tapped)
            .map_err(|e| e.to_string())?;
        permanents
            .set_face_down(id, helper.face_down)
            .map_err(|e| e.to_string())?;
        defs.insert(other, helper.definition.clone());
        objects.push(id);
    }
    for (helper, &id) in plan.helpers().iter().zip(&objects) {
        if let Some(name) = &helper.attached_to {
            let index = plan
                .helpers()
                .iter()
                .position(|other| &other.label == name)
                .ok_or("missing trial attachment")?;
            permanents
                .attach(
                    id,
                    crate::permanent::AttachTarget::Permanent(objects[index]),
                )
                .map_err(|e| e.to_string())?;
        }
    }
    plan.combat_setup(&mut permanents, &objects)?;
    defs.insert(card, unrelated(d));
    let source = ability
        .map(|a| {
            let other = game.issue_card_id().map_err(|e| e.to_string())?;
            defs.insert(other, a.definition.clone());
            // The trial moves an object that belongs on the stack there after its announcement.
            let zone = match a.zone {
                ZoneKind::Stack => ZoneKind::Hand,
                zone => zone,
            };
            let id = zones
                .create_object(&mut ids, other, player, MoveRequest::new(zone))
                .map_err(|e| e.to_string())?;
            game.stamp_object(id, crate::layers::StampReason::EntersZone)
                .map_err(|e| e.to_string())?;
            if a.zone == ZoneKind::Battlefield {
                permanents.enter(id, player, 0).map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(id)
        })
        .transpose()?;
    let trial = SpellTrial {
        game,
        zones,
        ids,
        defs: Arc::new(defs),
        permanents,
        memories: Default::default(),
        lki: Default::default(),
        events,
        replacements: Default::default(),
    };
    if let Some((source, ability)) = source.zip(ability) {
        let helpers = objects.into_iter().zip(plan.helpers());
        let subject = (source, ability.zone, &ability.setup);
        return Ok(trial.resolve_ability(subject, catalog, helpers));
    }
    let trial = trial.resolve_face(
        false,
        face_index,
        catalog,
        objects.into_iter().zip(plan.helpers()),
        crate::api::TrialRun::Registration,
    )?;
    let zone = trial
        .zones
        .object_of_card(card)
        .and_then(|o| trial.zones.object(o))
        .map(|o| o.zone.kind());
    // CR 608.2m, 725.1b. An instant or sorcery can move itself, or be exiled by its own
    // effect, before the last step of its resolution would put it into the graveyard.
    let arrived = if expected == ZoneKind::Graveyard {
        zone.is_some_and(|z| z != ZoneKind::Stack)
    } else {
        zone == Some(expected)
    };
    if !arrived {
        return Err("unexpected spell destination".into());
    }
    if preview {
        apply_entry(plan, trial, card)?;
    }
    Ok(None)
}

fn apply_entry(
    plan: &mut Plan,
    trial: SpellTrial,
    card: fineprint_base::ids::CardId,
) -> Result<(), String> {
    let view = trial.entrant(card)?;
    plan.result = view.characteristics;
    plan.result.toughness = view.toughness.map(ValueExpressionAST::Literal);
    Ok(())
}
