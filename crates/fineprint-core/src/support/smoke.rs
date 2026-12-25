// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Minimal two-seat smoke host. Generated casts start with paid costs.
use crate::api::SpellTrial;
use crate::keywords::KeywordRegistry;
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
    /// Printed characteristics expected in that zone.
    pub result: Characteristics,
    /// A synthetic permanent for a required battlefield target.
    pub target: Option<CardDefinitionDSL>,
    /// Whether the player who casts the spell has to control that permanent.
    controls_target: bool,
    /// Whether the player who casts the spell has to own that permanent.
    owns_target: bool,
}

impl Plan {
    /// The owner and the controller of [`Plan::target`], for a spell that player 1 casts. The
    /// helper of an instant or sorcery is the opponent's as far as the target allows, which keeps
    /// the caster's graveyard independent of what the spell does to it.
    #[must_use]
    pub fn target_seats(&self) -> (PlayerId, PlayerId) {
        let caster = PlayerId::new(1);
        let seat = |own: bool| {
            if own || self.destination != ZoneKind::Graveyard {
                caster
            } else {
                PlayerId::new(2)
            }
        };
        (
            seat(self.owns_target),
            seat(self.controls_target || self.owns_target),
        )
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
    plan_face(d, 0)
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
    let mut registry = None;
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
                // The host accepts either a cost list or compact printed mana for these
                // special actions. Validate the latter through the same cost-list macro.
                let mut normalized = k.clone();
                if normalized.keyword == "ENCHANT"
                    && let Some(params) = normalized.params.as_mut()
                    && params.get("what").and_then(|v| v.as_str()) == Some("CREATURE")
                    && !params.contains_key("object")
                {
                    params.remove("what");
                    params.insert(
                        "object".into(),
                        serde_json::json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}),
                    );
                }
                if matches!(normalized.keyword.as_str(), "PLOT" | "FORETELL" | "EQUIP")
                    && let Some(cost) = normalized.params.as_mut().and_then(|p| p.get_mut("cost"))
                    && let Some(mana) = cost.as_str()
                {
                    *cost = serde_json::json!([{"cost":"PAY_MANA","mana":mana}]);
                }
                registry
                    .get_or_insert_with(KeywordRegistry::with_all)
                    .expand(&normalized)
                    .map_err(|e| e.to_string())?;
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
            controls_target: false,
            owns_target: false,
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
    let (mut controls_target, mut owns_target) = (false, false);
    let target = if c.subtypes.contains("Aura") && enchant.and_then(|s| s.get("player")).is_none() {
        let what = enchant
            .and_then(|s| serde_json::from_value::<ObjectSelectorAST>(s.clone()).ok())
            .and_then(|s| Wanted::of(&s))
            .filter(|w| !w.types.is_empty());
        let types = what.as_ref().map_or(vec!["Creature"], |w| w.types.clone());
        Some(target_of(d, &types)?)
    } else {
        let wanted = required_permanents(&c.abilities);
        controls_target = wanted.iter().any(|w| w.controlled);
        owns_target = wanted.iter().any(|w| w.owned);
        let types: std::collections::BTreeSet<_> = wanted
            .iter()
            .flat_map(|w| w.types.iter().copied())
            .collect();
        if types.is_empty() {
            None
        } else {
            Some(target_of(d, &types.into_iter().collect::<Vec<_>>())?)
        }
    };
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
        controls_target,
        owns_target,
    })
}

/// What a target slot asks of an object: its card types and whose it is.
pub(crate) struct Wanted {
    /// The card types it needs all of. Empty if the selector names none.
    pub(crate) types: Vec<&'static str>,
    /// Whether the player who chooses it has to control it.
    pub(crate) controlled: bool,
    /// Whether the player who chooses it has to own it.
    pub(crate) owned: bool,
}

impl Wanted {
    /// The requirements that every object the filter `selector` admits meets.
    pub(crate) fn of(selector: &ObjectSelectorAST) -> Option<Self> {
        let ObjectSelectorAST::Filter(filter) = selector else {
            return None;
        };
        let mut out = Wanted {
            types: vec![],
            controlled: false,
            owned: false,
        };
        out.add(filter.predicate.as_deref()?);
        Some(out)
    }

    fn add(&mut self, predicate: &PredicateAST) {
        use fineprint_dsl::expr::{PlayerSelectorAST, ReferenceAST, WordRef};
        let word = match predicate {
            PredicateAST::And(all) => {
                all.iter().for_each(|p| self.add(p));
                return;
            }
            PredicateAST::ControlledBy { player } => {
                self.controlled |= *player == PlayerSelectorAST::Ref(ReferenceAST::Controller);
                return;
            }
            PredicateAST::OwnedBy { player } => {
                self.owned |= *player == PlayerSelectorAST::Ref(ReferenceAST::Controller);
                return;
            }
            PredicateAST::IsCreature => "Creature",
            PredicateAST::IsLand => "Land",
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

/// The permanent types a synthetic helper can have.
const HELPER_TYPES: [&str; 6] = [
    "Artifact",
    "Battle",
    "Creature",
    "Enchantment",
    "Land",
    "Luminary",
];

// Supply the ordinary cast's required permanents even if an alternate cost
// would remove targeting. Stack targets are provided by SpellTrial itself.
fn required_permanents(abilities: &[AbilityAST]) -> Vec<Wanted> {
    abilities
        .iter()
        .filter_map(|a| match a {
            AbilityAST::Spell(spell) => spell.targets.as_ref(),
            _ => None,
        })
        .flatten()
        .filter(|slot| {
            slot.min > 0
                && matches!(&slot.selector, ObjectSelectorAST::Filter(f)
                    if f.zones.as_ref().is_none_or(|z| z.contains(&Zone::Battlefield)))
        })
        .filter_map(|slot| Wanted::of(&slot.selector))
        .filter(|w| !w.types.is_empty())
        .collect()
}

fn check(d: &CardDefinitionDSL) -> Result<(), String> {
    crate::api::check_chosen_x(d)?;
    crate::api::check_event_subjects(d)?;
    let modal = d.layout == LayoutBehavior::DfcModal;
    let plan = plan_face(d, 0)?;
    // REQ-ING-010a. The trial resolves only the spell, so the tokens and the granted keywords of
    // every other ability are built here. A fault that planning either face finds is reported first.
    if let Err(why) = crate::api::check_inline_tokens(d) {
        if modal {
            plan_face(d, 1)?;
        }
        return Err(why);
    }
    check_face(d, 0, plan)?;
    if modal {
        check_face(d, 1, plan_face(d, 1)?)?;
    }
    Ok(())
}

fn check_face(d: &CardDefinitionDSL, face_index: u32, plan: Plan) -> Result<(), String> {
    let (target_owner, target_controller) = plan.target_seats();
    let Plan {
        placement,
        land,
        destination: expected,
        target,
        ..
    } = plan;
    let player = PlayerId::new(1);
    let mut game = GameState::new(1, 2, 20).map_err(|e| e.to_string())?;
    game.set_active_player(Some(player))
        .map_err(|e| e.to_string())?;
    let mut zones = Zones::new(game.turn_order(), ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut defs = BTreeMap::new();
    let card = game.issue_card_id().map_err(|e| e.to_string())?;
    if placement {
        zones
            .create_object(&mut ids, card, player, MoveRequest::new(expected))
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let object = zones
        .create_object(&mut ids, card, player, MoveRequest::new(ZoneKind::Hand))
        .map_err(|e| e.to_string())?;
    if land {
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
    if let Some(target) = target {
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
        defs.insert(other, target);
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

    Ok(())
}
