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
use fineprint_dsl::expr::{ObjectSelectorAST, PredicateAST, Zone};
use fineprint_dsl::vocab::RulesVocabulary;
use std::collections::BTreeMap;
use std::sync::Arc;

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
    target_seats: (PlayerId, PlayerId),
    tapped_target: bool,
    combat: Option<CombatRole>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CombatRole {
    Attacker,
    Blocker,
}

impl Plan {
    /// Whether the generated play needs a combat step.
    #[must_use]
    pub fn in_combat(&self) -> bool {
        self.combat.is_some()
    }

    /// A blocking target needs another creature to attack.
    #[must_use]
    pub fn needs_attacker(&self) -> bool {
        self.combat == Some(CombatRole::Blocker)
    }

    /// Install the combat assignments in both the registration and exported trials.
    pub(crate) fn combat_setup(
        &self,
        permanents: &mut crate::permanent::Permanents,
        target: fineprint_base::ids::ObjectId,
        extra: Option<fineprint_base::ids::ObjectId>,
    ) -> Result<(), String> {
        use crate::permanent::{AttackState, AttackTarget};
        if !self.in_combat() {
            return Ok(());
        }
        let attacker = extra.unwrap_or(target);
        let defender = AttackTarget::Player(PlayerId::new(2));
        permanents
            .set_attack(attacker, AttackState::Attacking(Some(defender)))
            .map_err(|e| e.to_string())?;
        if self.needs_attacker() {
            permanents
                .set_blocking(target, &[attacker])
                .map_err(|e| e.to_string())?;
            permanents
                .set_blocked(attacker, true)
                .map_err(|e| e.to_string())?;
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
// Never install this helper in the card database.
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
    f.defense = None;
    f.loyalty = None;
    f.mana_cost = None;
    f.color_indicator = None;
    t.color_identity = fineprint_dsl::card::ColorBitmask::NONE;
    t.layout = LayoutBehavior::Normal;
    t.source.verified_by = None;
    t.support_status = fineprint_dsl::card::SupportStatus::Unsupported;
    t.seal().map_err(|e| e.to_string())
}

pub(super) fn run(d: &CardDefinitionDSL) -> Result<(), String> {
    check(d).map_err(|e| format!("smoke test: {e}"))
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
        && !plan.land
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
        check_face(d, 0, &mut plan, true)?;
    }
    Ok(plan)
}

/// CR 712.6b, 712.8a, 305.9. Whether `a` is an ability of the spell that casting the nonmodal
/// double-faced card `d` transformed makes. A land back face is never a spell.
fn back_spell_has(d: &CardDefinitionDSL, a: &AbilityAST) -> Result<bool, String> {
    if d.layout != LayoutBehavior::DfcNonmodal {
        return Ok(false);
    }
    let query = crate::api::modal_query(d, LayoutQuery::new(ZoneKind::Stack), true);
    let vocabulary = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let back = base_characteristics(d, &query, vocabulary).map_err(|e| e.to_string())?;
    Ok(!back.card_types.contains("Land") && back.abilities.contains(a))
}

fn plan_face(d: &CardDefinitionDSL, index: u32) -> Result<Plan, String> {
    let chars = |zone| {
        if d.layout == LayoutBehavior::DfcModal {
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
        .filter(|(i, _)| d.layout != LayoutBehavior::DfcModal || *i == index as usize)
        .flat_map(|(_, f)| &f.abilities)
    {
        if !seen.insert(&a.base().ability_id) {
            return Err("duplicate ability id".into());
        }
        if let AbilityAST::Keyword(k) = a {
            // The API host handles the two parameterless opening actions directly,
            // outside the expansion registry (api/host/play.rs: pregame_action).
            if matches!(
                k.keyword.as_str(),
                "BEGIN_ON_BATTLEFIELD" | "REVEAL_FROM_OPENING_HAND" | "ANTE_ONLY"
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
        k.params.as_ref()?.get("object")
    });
    let wanted = if c.subtypes.contains("Aura") && enchant.and_then(|s| s.get("player")).is_none() {
        let mut what = enchant
            .and_then(|s| serde_json::from_value::<ObjectSelectorAST>(s.clone()).ok())
            .and_then(|s| Wanted::of(&s))
            .unwrap_or_default();
        if what.types.is_empty() {
            what.types.push("Creature");
        }
        vec![what]
    } else {
        required_permanents(&c.abilities)
    };
    let caster = PlayerId::new(1);
    let opponent = PlayerId::new(2);
    let own = wanted.iter().any(|w| w.owned) || destination != ZoneKind::Graveyard;
    let combat = wanted.iter().find_map(|w| w.combat);
    let owner = if own { caster } else { opponent };
    let controller = if wanted.iter().any(|w| w.opposing) {
        opponent
    } else if own || combat == Some(CombatRole::Attacker) || wanted.iter().any(|w| w.controlled) {
        caster
    } else {
        opponent
    };
    let mut target = permanent_helper(d, &wanted)?;
    // CR 704.5f, 704.5m. A negative modifier can kill the 1/1 helper and
    // immediately put the Aura in the graveyard. Give the fixture enough
    // toughness to observe attachment after the first state-based actions.
    if c.subtypes.contains("Aura")
        && let Some(helper) = &mut target
        && helper.faces[0].toughness.is_some()
    {
        use fineprint_dsl::ability::{Affected, PtValue, StaticEffect};
        use fineprint_dsl::expr::ReferenceAST;
        let mut toughness = 1_i64;
        for ability in &c.abilities {
            let AbilityAST::Static(a) = ability else {
                continue;
            };
            for effect in &a.effects {
                if let StaticEffect::Char(change) = effect
                    && change.affected
                        == Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::Enchanted))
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
            *helper = helper.clone().seal().map_err(|e| e.to_string())?;
        }
    }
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
        target,
        target_seats: (owner, controller),
        combat,
        tapped_target: wanted.iter().any(|w| w.tapped),
    })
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
        let a = crate::layers::keyword_counter_ability(keyword);
        if let AbilityAST::Keyword(k) = &a {
            ALL_KEYWORDS.expand(k).map_err(|e| e.to_string())?;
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
    Ok(Some(helper.seal().map_err(|e| e.to_string())?))
}

/// A helper candidate, always subject to the ordinary target legality check.
#[derive(Default)]
pub(crate) struct Wanted {
    tapped: bool,
    permanent: bool,
    opposing: bool,
    subtypes: Vec<String>,
    keywords: Vec<String>,
    supertypes: Vec<String>,
    combat: Option<CombatRole>,
    /// The card types to put on the helper. Empty if the selector names none.
    pub(crate) types: Vec<&'static str>,
    /// Whether the player who chooses it has to control it.
    pub(crate) controlled: bool,
    /// Whether the player who chooses it has to own it.
    pub(crate) owned: bool,
}

impl Wanted {
    /// Choose a positive branch of a type disjunction and satisfy the other constraints.
    pub(crate) fn of(selector: &ObjectSelectorAST) -> Option<Self> {
        let ObjectSelectorAST::Filter(filter) = selector else {
            return None;
        };
        let mut out = Wanted::default();
        out.add(filter.predicate.as_deref()?);
        if out.permanent && out.types.is_empty() {
            out.types.push("Artifact");
        }
        Some(out)
    }

    fn add(&mut self, predicate: &PredicateAST) {
        use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, WordRef};
        let word = match predicate {
            PredicateAST::And(all) => {
                all.iter().for_each(|p| self.add(p));
                return;
            }
            PredicateAST::Or(options)
                if options.iter().all(|p| {
                    matches!(
                        p,
                        PredicateAST::IsCreature
                            | PredicateAST::IsLand
                            | PredicateAST::HasSubtype { .. }
                            | PredicateAST::HasCardType { .. }
                    )
                }) =>
            {
                if let Some(first) = options.first() {
                    self.add(first);
                }
                return;
            }
            PredicateAST::Attacking | PredicateAST::Blocking => {
                self.combat = Some(if *predicate == PredicateAST::Attacking {
                    CombatRole::Attacker
                } else {
                    CombatRole::Blocker
                });
                return;
            }
            PredicateAST::HasSupertype {
                value: WordRef::Name(name),
            } => {
                self.supertypes.push(name.clone());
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

// Supply the ordinary cast's required permanents even if an alternate cost
// would remove targeting. Stack targets are provided by SpellTrial itself.
fn required_permanents(abilities: &[AbilityAST]) -> Vec<Wanted> {
    fn helper(slot: &fineprint_dsl::ability::TargetSlotAST) -> Option<Wanted> {
        if slot.min == 0
            || !matches!(&slot.selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_ref().is_none_or(|z| z.contains(&Zone::Battlefield)))
        {
            return None;
        }
        Wanted::of(&slot.selector).filter(|w| {
            !w.types.is_empty() && !w.types.iter().any(|k| matches!(*k, "Instant" | "Sorcery"))
        })
    }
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
    required
}

fn check(d: &CardDefinitionDSL) -> Result<(), String> {
    crate::api::check_chosen_x(d)?;
    crate::api::check_event_subjects(d)?;
    let modal = d.layout == LayoutBehavior::DfcModal;
    let mut plan = plan_face(d, 0)?;
    // REQ-ING-010a. The trial resolves only the spell, so the tokens and the granted keywords of
    // every other ability are built here. A fault that planning either face finds is reported first.
    if let Err(why) = crate::api::check_inline_tokens(d) {
        if modal {
            plan_face(d, 1)?;
        }
        return Err(why);
    }
    check_face(d, 0, &mut plan, false)?;
    if modal {
        check_face(d, 1, &mut plan_face(d, 1)?, false)?;
    }
    Ok(())
}

fn check_face(
    d: &CardDefinitionDSL,
    face_index: u32,
    plan: &mut Plan,
    preview: bool,
) -> Result<(), String> {
    let (target_owner, target_controller) = plan.target_seats();
    let expected = plan.destination;
    let player = PlayerId::new(1);
    let mut game = GameState::new(1, 2, 20).map_err(|e| e.to_string())?;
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
        return Ok(());
    }
    let object = zones
        .create_object(&mut ids, card, player, MoveRequest::new(ZoneKind::Hand))
        .map_err(|e| e.to_string())?;
    if plan.land {
        defs.insert(card, d.clone());
        return SpellTrial {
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
        .enter_land(object, player, face_index);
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
    if let Some(target) = &plan.target {
        let other = game.issue_card_id().map_err(|e| e.to_string())?;
        let o = zones
            .create_object(
                &mut ids,
                other,
                target_owner,
                MoveRequest {
                    controller: Some(target_controller),
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
            )
            .map_err(|e| e.to_string())?;
        permanents
            .enter(o, target_controller, 0)
            .map_err(|e| e.to_string())?;
        if plan.tapped_target {
            permanents.set_tapped(o, true).map_err(|e| e.to_string())?;
        }
        defs.insert(other, target.clone());
        let attacker = if plan.needs_attacker() {
            let attacker = game.issue_card_id().map_err(|e| e.to_string())?;
            let object = zones
                .create_object(
                    &mut ids,
                    attacker,
                    player,
                    MoveRequest::new(ZoneKind::Battlefield),
                )
                .map_err(|e| e.to_string())?;
            permanents
                .enter(object, player, 0)
                .map_err(|e| e.to_string())?;
            defs.insert(attacker, target.clone());
            Some(object)
        } else {
            None
        };
        plan.combat_setup(&mut permanents, o, attacker)?;
    }
    defs.insert(card, d.clone());
    let trial = SpellTrial {
        game,
        zones,
        ids,
        defs: Arc::new(defs),
        permanents,
        memories: Default::default(),
        lki: Default::default(),
        events: Default::default(),
        replacements: Default::default(),
    }
    .resolve_face(false, face_index)?;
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
        let view = trial.entrant(card)?;
        plan.result = view.characteristics;
        plan.result.toughness = view.toughness.map(ValueExpressionAST::Literal);
    }

    Ok(())
}
