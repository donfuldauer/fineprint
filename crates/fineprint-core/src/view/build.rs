// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Building the redacted views and the omniscient state from a [`ViewSource`] (REQ-NET-001,
//! REQ-NET-002, REQ-CORE-004).
//!
//! A redacted view is built ON TOP of the projection `V(S, P)` ([`Knowledge::project`]): which
//! objects are visible as objects, and which of them the viewer may identify, comes only from
//! the projection's [`ZonesView`]. Engine components are then read only for objects the
//! projection lists (public facts such as status and counters) and, for identity facts, only
//! for objects it marks identifiable.

use std::collections::{BTreeMap, BTreeSet};

use fineprint_base::ids::{CardId, EffectId, ObjectId, PlayerId};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::expr::ObjectSelectorAST;
use fineprint_dsl::vocab::RulesVocabulary;

use super::events::Sight;
use super::ids::{card_wire, effect_wire, hand_slot_wire, object_wire, player_wire};
use super::memory::choices_of;
use super::schema::{
    AbilityDescriptorView, CombatStateView, DesignationValueView, EvaluatedCharacteristicsView,
    HandEntryView, HiddenCardView, LibraryView, ManaPoolEntryView, ObjectEntryView,
    OmniscientGameState, OmniscientZonesView, PlayerDesignationsView, PlayerView,
    RedactedGameStateView, RedactedZonesView, StatusView, TurnInfoView,
};
use super::{Announcement, ViewError, ViewSource, Viewer};
use crate::designations::{CITYS_BLESSING, DayNight, INITIATIVE, MONARCH, RING_TEMPT_COUNT};
use crate::events::{GameEvent, Outcome, Phase, Step};
use crate::format::RULES_BASELINE;
use crate::knowledge::{HandView, Knowledge, ObjectView, PlayerZonesView, ZonesView};
use crate::layers::{
    DEFAULT_LAND_PLAYS, DEFAULT_MAX_HAND_SIZE, Evaluated, LayerCache, LayerModification,
    MatchContext, ObjectBase, OrderItem, OrderRecord, evaluate, evaluate_with_order, keyword_id,
    literal_of,
};
use crate::layouts::{LayoutQuery, LayoutStatus, base_characteristics};
use crate::mana::{ManaPool, ManaType};
use crate::objects::{Characteristics, ManaValueContext};
use crate::permanent::{AttachTarget, AttackState, AttackTarget};
use crate::sba::{LOST_THE_GAME, SPEED};
use crate::state::{DesignationValue, GameEnvironment, ObjectWorld};
use crate::zones::{ZoneId, ZoneKind};

/// The objects of a [`ViewSource`] as the layer system reads them (the same composition as
/// the engine hosts' boards).
struct Board<'a> {
    src: &'a ViewSource<'a>,
    vocab: Option<&'static RulesVocabulary>,
}

impl ObjectWorld for Board<'_> {
    fn layer_memories(&self) -> Option<&crate::memory::MemoryTable> {
        Some(self.src.memories)
    }

    fn layer_history(&self) -> Option<&crate::events::History> {
        Some(self.src.events?.history())
    }

    fn layer_inputs(&self) -> Option<crate::layers::LayerInputs<'_>> {
        Some((
            self.src.zones,
            self.src.permanents,
            self.src.events?.markers(),
        ))
    }

    fn objects(&self) -> Vec<ObjectId> {
        self.src.zones.all_object_ids()
    }

    fn base_mana_value_provenance(&self, id: ObjectId) -> crate::layers::ManaValueProvenance {
        let Some((record, def)) = self
            .src
            .zones
            .object(id)
            .and_then(|r| Some((r, self.src.defs.get(&r.card)?)))
        else {
            return crate::layers::ManaValueProvenance::plain();
        };
        let permanent = self.src.permanents.get(id);
        if let Some(melded) = crate::api::melded_value_source(permanent, self.src.defs, self.vocab)
        {
            return melded;
        }
        crate::api::mana_value_source(
            def,
            record.zone.kind(),
            self.src.back_faces.is_some_and(|s| s.contains(&id)),
            permanent,
            self.src
                .events
                .is_some_and(|e| e.markers().is_copy(record.card)),
        )
    }

    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        let record = self.src.zones.object(id)?;
        let def = self.src.defs.get(&record.card)?;
        let permanent = self.src.permanents.get(id);
        let status = LayoutStatus {
            face_up: if permanent.is_some_and(|p| p.transformed) {
                crate::layouts::FaceUp::Back
            } else {
                crate::layouts::FaceUp::Front
            },
            flipped: permanent.is_some_and(|p| p.status().flipped),
            ..LayoutStatus::default()
        };
        let kind = record.zone.kind();
        let query = crate::api::modal_query(
            def,
            LayoutQuery::new(kind).with_status(status),
            self.src.back_faces.is_some_and(|s| s.contains(&id)),
        );
        let characteristics = if self
            .src
            .events
            .is_some_and(|e| e.markers().is_prepare_spell(record.card))
        {
            crate::layouts::prepare_spell_characteristics(def, self.vocab?).ok()?
        } else if def.layout == fineprint_dsl::card::LayoutBehavior::Room
            && permanent.is_none_or(|p| p.components.is_empty())
        {
            crate::api::room_base(
                def,
                kind,
                self.src.back_faces.is_some_and(|s| s.contains(&id)),
                permanent,
                self.vocab?,
            )?
        } else if let Some(p) = permanent.filter(|p| !p.components.is_empty()) {
            crate::sandbox::combined(p, self.src.defs, query, self.vocab?)?
        } else {
            base_characteristics(def, &query, self.vocab?)
                .ok()
                .or_else(|| crate::support::smoke::characteristics(def, kind).ok())?
        };
        let controller = match permanent {
            Some(p) => Some(p.controller()),
            None if kind == ZoneKind::Command => self
                .src
                .planar
                .filter(|&(plane, _)| plane == id)
                .map(|(_, p)| p)
                .or(Some(record.owner)),
            None => record.rules_controller(),
        };
        Some(ObjectBase {
            characteristics,
            controller,
            on_battlefield: kind == ZoneKind::Battlefield,
        })
    }

    fn counters(&self, id: ObjectId) -> BTreeMap<String, i64> {
        self.src
            .events
            .map(|e| e.markers().counters(id))
            .unwrap_or_default()
    }

    fn attached_here(&self, id: ObjectId) -> Vec<ObjectId> {
        self.src
            .permanents
            .attachments_of(AttachTarget::Permanent(id))
    }

    fn owner(&self, id: ObjectId) -> Option<PlayerId> {
        self.src.zones.object(id).map(|o| o.owner)
    }

    fn matches(&self, selector: &ObjectSelectorAST, ctx: &MatchContext<'_>) -> bool {
        let empty = crate::events::History::default();
        let board = crate::layers::statics::Board {
            world: self,
            game: self.src.game,
            zones: self.src.zones,
            permanents: self.src.permanents,
            leaders: self.src.leaders,
            entered: &[],
            starting: None,
            memories: Some(self.src.memories),
            history: self.src.events.map_or(&empty, |e| e.history()),
        };
        crate::layers::statics::matches(&board, selector, ctx)
    }
}

/// Who the entries are built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Audience {
    /// The omniscient state.
    Omniscient,
    /// A player's view.
    Player(PlayerId),
    /// The spectator view.
    Spectator,
}

/// The per-call context: the source and the layer system's results for every object.
struct Builder<'a> {
    src: &'a ViewSource<'a>,
    board: Board<'a>,
    evaluated: BTreeMap<ObjectId, Evaluated>,
}

impl<'a> Builder<'a> {
    fn new(src: &'a ViewSource<'a>) -> Builder<'a> {
        let board = Board {
            src,
            vocab: RulesVocabulary::bundled().ok(),
        };
        let evaluated = {
            let env = GameEnvironment::new(src.game, &board);
            let effects = src.game.effects();
            // REQ-LAYER-001: one layer-major pass; one object at a time if a base is missing.
            LayerCache::new()
                .evaluate_all(effects, &env)
                .unwrap_or_else(|_| {
                    src.zones
                        .all_object_ids()
                        .into_iter()
                        .filter_map(|id| evaluate(effects, &env, id).ok().map(|e| (id, e)))
                        .collect()
                })
        };
        Builder {
            src,
            board,
            evaluated,
        }
    }

    // ---------------------------------------------------------------------------------------
    // Root and players (public information only)
    // ---------------------------------------------------------------------------------------

    /// `0x` and the lowercase hex of the game state hash (REQ-NET-001).
    fn state_hash(&self) -> String {
        format!("0x{}", self.src.game.state_hash().to_hex())
    }

    fn rules_baseline(&self) -> String {
        self.src
            .format
            .map_or_else(|| RULES_BASELINE.to_owned(), |f| f.rules_baseline.clone())
    }

    /// The first player in turn order holding the player designation `key`.
    fn holder_of(&self, key: &str) -> Option<String> {
        self.src
            .game
            .turn_order()
            .iter()
            .copied()
            .find(|&p| {
                self.src
                    .game
                    .player(p)
                    .is_some_and(|s| s.designation(key).is_some())
            })
            .map(player_wire)
    }

    fn turn_info(&self) -> TurnInfoView {
        let turn = self.src.game.turn();
        TurnInfoView {
            turn_number: turn.turn_number(),
            active_player_id: turn.active_player().map(player_wire),
            priority_player_id: turn.priority_player().map(player_wire),
            phase: self.src.events.and_then(|e| e.phase()).map(phase_wire),
            step: self.src.events.and_then(|e| e.step()).map(step_wire),
            day_night: self.src.day_night.map(|d| {
                match d {
                    DayNight::Neither => "NEITHER",
                    DayNight::Day => "DAY",
                    DayNight::Night => "NIGHT",
                }
                .to_owned()
            }),
            monarch: self.holder_of(MONARCH),
            initiative: self.holder_of(INITIATIVE),
        }
    }

    fn players(&self) -> Vec<PlayerView> {
        let game = self.src.game;
        game.turn_order()
            .iter()
            .filter_map(|&p| game.player(p).map(|s| (p, s)))
            .map(|(p, s)| {
                let int = |key: &str| match s.designation(key) {
                    Some(DesignationValue::Int(i)) => Some(*i),
                    _ => None,
                };
                PlayerView {
                    sticker_sheets: Vec::new(),
                    chosen_sheets: Vec::new(),
                    placed_stickers: Vec::new(),
                    player_id: player_wire(p),
                    life: s.life(),
                    in_game: s.designation(LOST_THE_GAME).is_none(),
                    mana_pool: self
                        .src
                        .play
                        .and_then(|play| play.pools.get(&p))
                        .map(mana_pool_view)
                        .unwrap_or_default(),
                    counters: s.counters().clone(),
                    designations: PlayerDesignationsView {
                        companion: match s.designation("companion") {
                            Some(DesignationValue::Text(name)) => Some(name.clone()),
                            _ => None,
                        },
                        companion_options: BTreeMap::new(),
                        speed: int(SPEED),
                        citys_blessing: s.designation(CITYS_BLESSING).is_some(),
                        ring_tempt_count: int(RING_TEMPT_COUNT).unwrap_or(0),
                    },
                    lands_played_this_turn: self.src.play.and_then(|play| {
                        u64::try_from(play.lands.get(&p).copied().unwrap_or_default()).ok()
                    }),
                    land_plays_allowed: self
                        .src
                        .play
                        .map_or(DEFAULT_LAND_PLAYS, |play| play.rules.land_plays_allowed(p)),
                    max_hand_size: self.src.play.map_or(DEFAULT_MAX_HAND_SIZE, |play| {
                        let modifier = self
                            .src
                            .zones
                            .contents(ZoneId::Command)
                            .into_iter()
                            .find_map(|id| {
                                let record = self.src.zones.object(id)?;
                                let def = self.def_of(record.card)?;
                                if record.owner == p
                                    && def.layout == fineprint_dsl::card::LayoutBehavior::Persona
                                {
                                    def.faces.first()?.hand_modifier
                                } else {
                                    None
                                }
                            })
                            .unwrap_or_default();
                        play.rules
                            .hand_limit_from(p, DEFAULT_MAX_HAND_SIZE.saturating_add(modifier))
                            .unwrap_or(i64::MAX)
                    }),
                    hand_count: count(self.src.zones.len(ZoneId::Hand(p))),
                    library_count: count(self.src.zones.len(ZoneId::Library(p))),
                    leader_damage_taken: self
                        .src
                        .command_damage
                        .and_then(|m| m.get(&p))
                        .into_iter()
                        .flatten()
                        .map(|(card, n)| (format!("CARD_{}", card.get()), *n))
                        .collect(),
                }
            })
            .collect()
    }

    // ---------------------------------------------------------------------------------------
    // Objects
    // ---------------------------------------------------------------------------------------

    fn def_of(&self, card: CardId) -> Option<&'a CardDefinitionDSL> {
        self.src.defs.get(&card)
    }

    /// The turn number of `player`'s most recent turn: the current turn when they are active,
    /// else the last `TurnBegins` of theirs in the event log; `None` if they had none. A team
    /// has its turns together (CR 805.4).
    fn most_recent_turn(&self, player: PlayerId) -> Option<u64> {
        let turn = self.src.game.turn();
        let theirs = |p| crate::format::paired::allied(self.src.game, p, player);
        if turn.active_player().is_some_and(theirs) {
            return Some(turn.turn_number());
        }
        self.src.events?.log().batches().iter().rev().find_map(|b| {
            b.events
                .iter()
                .rev()
                .find_map(|e| match (e.instance.event(), &e.outcome) {
                    (GameEvent::TurnBegins { player: p }, Outcome::TurnBegan { turn })
                        if theirs(*p) =>
                    {
                        Some(*turn)
                    }
                    _ => None,
                })
        })
    }

    /// The effect that granted `ability` to `id` in layer 6, if one did (the last such effect
    /// in application order).
    fn granted_by(&self, order: &OrderRecord, ability: &AbilityAST) -> Option<EffectId> {
        let effects = self.src.game.effects();
        order
            .steps
            .iter()
            .rev()
            .filter(|step| step.applied)
            .filter_map(|s| match &s.item {
                OrderItem::Effect(eid) => Some(*eid),
                OrderItem::Counter(_) => None,
            })
            .find(|eid| {
                effects.get(*eid).is_some_and(
                    |e| matches!(&e.modification, LayerModification::AddAbility(a) if a == ability),
                )
            })
    }

    fn abilities(
        &self,
        id: ObjectId,
        evaluated: &Characteristics,
        base: Option<&Characteristics>,
        activation_viewer: Option<PlayerId>,
    ) -> Vec<AbilityDescriptorView> {
        let mut order = None;
        evaluated
            .abilities
            .iter()
            .map(|a| {
                let b = a.base();
                let printed = base.is_some_and(|c| c.abilities.contains(a));
                let granted = if printed {
                    None
                } else {
                    order
                        .get_or_insert_with(|| {
                            let env = GameEnvironment::new(self.src.game, &self.board);
                            evaluate_with_order(self.src.game.effects(), &env, id)
                                .ok()
                                .map(|(_, order)| order)
                        })
                        .as_ref()
                        .and_then(|order| self.granted_by(order, a))
                };
                AbilityDescriptorView {
                    ability_id: b.ability_id.clone(),
                    kind: a.kind().to_owned(),
                    text_span: b.text_span.map(|(s, e)| [s, e]),
                    keyword: match a {
                        AbilityAST::Keyword(k) => Some(keyword_id(&k.keyword)),
                        _ => None,
                    },
                    is_activatable_now: match a {
                        AbilityAST::Activated(_) => activation_viewer.map(|viewer| {
                            self.src.activations.iter().any(|(actor, object, ability)| {
                                *actor == viewer && *object == id && *ability == b.ability_id
                            })
                        }),
                        _ => None,
                    },
                    granted_by: granted.map(effect_wire),
                }
            })
            .collect()
    }

    /// The evaluated characteristics of `id`, if the layer system knows it.
    fn characteristics(
        &self,
        id: ObjectId,
        on_battlefield: bool,
        activation_viewer: Option<PlayerId>,
    ) -> Option<EvaluatedCharacteristicsView> {
        let evaluated = self.evaluated.get(&id)?;
        let c = &evaluated.characteristics;
        let base = self.board.base(id).map(|b| b.characteristics);
        let pt = |chars: &Characteristics| {
            if chars.pt_applies(on_battlefield) {
                (
                    chars.power.as_ref().and_then(literal_of),
                    chars.toughness.as_ref().and_then(literal_of),
                )
            } else {
                (None, None)
            }
        };
        let (power, toughness) = pt(c);
        let (base_power, base_toughness) = base.as_ref().map_or((None, None), pt);
        // An object with the names of many cards is still shown under its own.
        let own = |name: &&String| {
            c.names.len() <= 2 || base.as_ref().is_none_or(|base| base.names.contains(*name))
        };
        let names: Vec<&str> = c.names.iter().filter(own).map(String::as_str).collect();
        Some(EvaluatedCharacteristicsView {
            name: (!names.is_empty()).then(|| names.join(" // ")),
            mana_cost: c.mana_cost.as_ref().map(ToString::to_string),
            mana_value: evaluated.mana_value(
                if self
                    .src
                    .zones
                    .object(id)
                    .is_some_and(|r| r.zone == ZoneId::Stack)
                {
                    let x = self
                        .src
                        .memories
                        .get(id)
                        .and_then(|m| m.spell_history())
                        .and_then(|h| h.x_value)
                        .and_then(|x| u32::try_from(x).ok())
                        .unwrap_or_default();
                    ManaValueContext::OnStack(crate::objects::VariableValues {
                        x,
                        ..Default::default()
                    })
                } else {
                    ManaValueContext::OffStack
                },
            ),
            colors: color_letters(c.colors.bits()),
            card_types: c.card_types.iter().map(|t| t.to_uppercase()).collect(),
            subtypes: c.subtypes.iter().cloned().collect(),
            power,
            toughness,
            base_power,
            base_toughness,
            abilities: self.abilities(id, c, base.as_ref(), activation_viewer),
        })
    }

    /// CR 302.6, 702.10c: a creature is summoning sick unless it has haste or has been under
    /// its controller's control continuously since their most recent turn began.
    fn summoning_sick(&self, id: ObjectId) -> bool {
        let Some(permanent) = self.src.permanents.get(id) else {
            return false;
        };
        let Some(evaluated) = self.evaluated.get(&id) else {
            return false;
        };
        let c = &evaluated.characteristics;
        let creature = c.card_types.contains("Creature");
        let haste = c.abilities.iter().any(|a| match a {
            AbilityAST::Keyword(k) => keyword_id(&k.keyword) == "HASTE",
            _ => false,
        });
        let continuous = self
            .most_recent_turn(permanent.controller())
            .is_some_and(|t| permanent.controlled_continuously_since_start_of(t));
        creature && !haste && !continuous
    }

    /// The card that identifies `id`. CR 731.2a, 731.2e: that is the topmost component of a
    /// merged permanent. A face-down component below it stays hidden (CR 708.5).
    fn shown_card(&self, id: ObjectId) -> Option<CardId> {
        let record = self.src.zones.object(id)?;
        let top = self
            .src
            .permanents
            .get(id)
            .filter(|_| record.zone == ZoneId::Battlefield)
            .and_then(|p| p.components.first());
        Some(top.copied().unwrap_or(record.card))
    }

    /// The entry of object `id`; identity facts, which are those of `card`, only when known.
    fn entry(
        &self,
        id: ObjectId,
        card: Option<CardId>,
        audience: Audience,
    ) -> Option<ObjectEntryView> {
        let src = self.src;
        let record = *src.zones.object(id)?;
        let permanent = src.permanents.get(id);
        let on_battlefield = record.zone.kind() == ZoneKind::Battlefield;
        let controller = src
            .planar
            .filter(|&(plane, _)| plane == id)
            .map(|(_, p)| p)
            .unwrap_or_else(|| permanent.map_or(record.controller, |p| p.controller()));
        let status = permanent.map_or(
            StatusView {
                face_down: record.face_down,
                ..StatusView::default()
            },
            |p| {
                let s = p.status();
                StatusView {
                    tapped: s.tapped,
                    flipped: s.flipped,
                    face_down: s.face_down || record.face_down,
                    phased_out: s.phased_out,
                }
            },
        );
        let combat_state = permanent.map_or_else(CombatStateView::default, |p| {
            let combat = p.combat();
            let attacking = match combat.attack {
                AttackState::NotAttacking => None,
                AttackState::Attacking(Some(AttackTarget::Player(t))) => Some(player_wire(t)),
                AttackState::Attacking(Some(AttackTarget::Permanent(t))) => Some(object_wire(t)),
                AttackState::Attacking(None) => Some("REMOVED".to_owned()),
            };
            CombatStateView {
                blocked: attacking.as_ref().map(|_| combat.blocked),
                attacking,
                blocking: combat.blocking.iter().map(|&o| object_wire(o)).collect(),
            }
        });
        let designations = permanent.map_or_else(BTreeMap::new, |p| {
            p.designations()
                .iter()
                .map(|(k, v)| (k.clone(), designation_view(v)))
                .collect()
        });
        let attachments = if on_battlefield {
            let mut a: Vec<ObjectId> = src.permanents.attachments_of(AttachTarget::Permanent(id));
            a.sort_unstable();
            a.into_iter().map(object_wire).collect()
        } else {
            Vec::new()
        };
        let mut entry = ObjectEntryView {
            object_id: object_wire(id),
            card_id: None,
            card_def_id: None,
            definition_hash: None,
            support_status: None,
            owner_id: player_wire(record.owner),
            controller_id: player_wire(controller),
            evaluated_characteristics: None,
            status,
            summoning_sick: false,
            designations,
            memory: BTreeMap::new(),
            counters: src
                .events
                .map(|e| e.markers().counters(id))
                .unwrap_or_default(),
            marked_damage: src.events.map_or(0, |e| e.markers().damage(id)),
            combat_state,
            attached_to: permanent.and_then(|p| p.attached_to()).map(attach_wire),
            attachments,
            announcement: None,
        };
        if let Some(card) = card {
            // R11: the support status is the loaded definition's, never set or upgraded here.
            let def = self.def_of(card);
            let activatable = match audience {
                Audience::Omniscient => Some(controller),
                Audience::Player(p) if p == controller => Some(controller),
                Audience::Player(_) | Audience::Spectator => None,
            };
            entry.card_id = Some(card_wire(card));
            entry.card_def_id = def.map(|d| d.card_def_id.clone());
            entry.definition_hash = def.map(|d| format!("sha256:{}", d.definition_hash));
            entry.support_status = def.map(|d| d.support_status.as_str().to_owned());
            entry.evaluated_characteristics = self.characteristics(id, on_battlefield, activatable);
            entry.summoning_sick = on_battlefield && self.summoning_sick(id);
            let subjects = match audience {
                Audience::Omniscient => None,
                Audience::Player(p) => Some(
                    src.control
                        .map_or_else(|| BTreeSet::from([p]), |control| control.viewing_players(p)),
                ),
                Audience::Spectator => Some(BTreeSet::new()),
            };
            entry.memory = src
                .memories
                .get(id)
                .map(|m| choices_of(m, subjects.as_ref()))
                .unwrap_or_default();
        }
        Some(entry)
    }

    /// The entries of the projection's `objects`, identity iff the projection identified them.
    fn entries(&self, objects: &[ObjectView], audience: Audience) -> Vec<ObjectEntryView> {
        objects
            .iter()
            .filter_map(|o| self.entry(o.id, o.card, audience))
            .collect()
    }

    /// Every object of `zone` in full (omniscient).
    fn all_entries(&self, zone: ZoneId) -> Vec<ObjectEntryView> {
        self.src
            .zones
            .contents(zone)
            .into_iter()
            .filter_map(|id| self.entry(id, self.shown_card(id), Audience::Omniscient))
            .collect()
    }

    /// The sorted `cardDefId`s of `cards` (one per card; unknown definitions skipped).
    fn def_ids(&self, cards: &BTreeSet<CardId>) -> Vec<String> {
        let mut ids: Vec<String> = cards
            .iter()
            .filter_map(|c| self.def_of(*c).map(|d| d.card_def_id.clone()))
            .collect();
        ids.sort_unstable();
        ids
    }

    // ---------------------------------------------------------------------------------------
    // Redacted zones
    // ---------------------------------------------------------------------------------------

    /// The hand of `owner` in a redacted view.
    fn hand(&self, owner: PlayerId, view: &HandView, audience: Audience) -> Vec<HandEntryView> {
        match view {
            HandView::Own(objects) => self
                .entries(objects, audience)
                .into_iter()
                .map(|e| HandEntryView::Visible(Box::new(e)))
                .collect(),
            HandView::Opponent { count, known_cards } => {
                // Identified cards first (sorted by cardDefId), then the hidden ones: the order
                // carries nothing beyond the projection's set knowledge.
                let known = self.def_ids(known_cards);
                let hidden = count.saturating_sub(known.len());
                let mut out: Vec<HandEntryView> = known
                    .into_iter()
                    .map(|def| {
                        (
                            false,
                            Some(def),
                            Some("REVEALED".to_owned()), // the reveal or look that made it known
                        )
                    })
                    .chain((0..hidden).map(|_| (true, None, None)))
                    .enumerate()
                    .map(|(slot, (hidden, card_def_id, known_because))| {
                        HandEntryView::Hidden(HiddenCardView {
                            slot_id: hand_slot_wire(owner, slot),
                            hidden,
                            card_def_id,
                            known_because,
                        })
                    })
                    .collect();
                out.truncate(*count);
                out
            }
        }
    }

    /// The library of `owner` in a redacted view: count and set knowledge; known positions
    /// only in the viewer's own library (SRS 2.4).
    fn library(&self, owner: PlayerId, zones: &PlayerZonesView, audience: Audience) -> LibraryView {
        let known_positions = match audience {
            Audience::Player(p)
                if p == owner
                    || self
                        .src
                        .control
                        .is_some_and(|c| c.controller_of(owner) == p) =>
            {
                Some(
                    self.src
                        .knowledge
                        .position_known(self.src.zones, owner, owner)
                        .into_iter()
                        .filter_map(|(index, id)| {
                            let card = self.src.zones.object(id)?.card;
                            let def = self.def_of(card)?;
                            Some((u64::try_from(index).ok()?, def.card_def_id.clone()))
                        })
                        .collect(),
                )
            }
            _ => None,
        };
        LibraryView {
            count: count(zones.library.count),
            known_contents: self.def_ids(&zones.library.known_cards),
            known_positions,
        }
    }

    /// Adds what was announced for the entries of the stack; `sight` is `None` for the omniscient
    /// view. Whoever may not know the source is told nothing (R12).
    fn announce(&self, stack: &mut [ObjectEntryView], sight: Option<&Sight>) {
        let Some(announced) = self.src.announced else {
            return;
        };
        for item in self.src.stack {
            let Some(known) = announced.get(&item.id) else {
                continue;
            };
            if sight.is_some_and(|s| !s.told(known)) {
                continue;
            }
            let id = object_wire(item.id);
            if let Some(entry) = stack.iter_mut().find(|e| e.object_id == id) {
                // An effect can have changed the targets since.
                let known = Announcement {
                    targets: item.targets.iter().map(|t| (t.slot, t.target)).collect(),
                    ..known.clone()
                };
                entry.announcement = Some(known.shown(|o| sight.is_none_or(|s| s.visible(o))));
            }
        }
    }

    /// The zone projection already enforces card visibility. Keep its entries intact and
    /// interleave public ability objects in top-first order. Cards still being announced
    /// can precede the completed entries without having a resolution record yet.
    fn stack(&self, cards: Vec<ObjectEntryView>) -> Vec<ObjectEntryView> {
        if self.src.stack.is_empty() {
            return cards;
        }
        let mut ordered = Vec::with_capacity(self.src.stack.len());
        let mut positions = BTreeMap::new();
        for item in self.src.stack.iter().rev() {
            let id = object_wire(item.id);
            positions.insert(id.clone(), ordered.len());
            // Never project the source: it may have moved or be hidden from this viewer.
            ordered.push(ObjectEntryView {
                object_id: id,
                owner_id: player_wire(item.owner),
                controller_id: player_wire(item.controller),
                card_id: None,
                card_def_id: None,
                definition_hash: None,
                support_status: None,
                evaluated_characteristics: None,
                status: StatusView::default(),
                summoning_sick: false,
                designations: BTreeMap::new(),
                memory: BTreeMap::new(),
                counters: BTreeMap::new(),
                marked_damage: 0,
                combat_state: CombatStateView::default(),
                attached_to: None,
                attachments: Vec::new(),
                announcement: None,
            });
        }
        let mut pending = Vec::new();
        for card in cards {
            if let Some(&i) = positions.get(&card.object_id) {
                ordered[i] = card;
            } else {
                pending.push(card);
            }
        }
        if pending.is_empty() {
            return ordered;
        }
        pending.extend(ordered);
        pending
    }

    fn redacted_zones(&self, zv: &ZonesView, audience: Audience) -> RedactedZonesView {
        let mut hands = BTreeMap::new();
        let mut libraries = BTreeMap::new();
        let mut graveyards = BTreeMap::new();
        for (&p, pz) in &zv.players {
            hands.insert(player_wire(p), self.hand(p, &pz.hand, audience));
            libraries.insert(player_wire(p), self.library(p, pz, audience));
            graveyards.insert(player_wire(p), self.entries(&pz.graveyard, audience));
        }
        let viewer = match audience {
            Audience::Player(p) => Some(p),
            Audience::Omniscient | Audience::Spectator => None,
        };
        let mut stack = self.stack(self.entries(&zv.stack, audience));
        self.announce(&mut stack, Some(&Sight::of(self.src, viewer, zv)));
        RedactedZonesView {
            battlefield: self.entries(&zv.battlefield, audience),
            stack,
            hands,
            libraries,
            graveyards,
            exile: self.entries(&zv.exile, audience),
            ante: Vec::new(),
            agenda_reveals: BTreeMap::new(),
            command: self.entries(&zv.command, audience),
        }
    }
}

/// The projection a spectator sees: that of a player who knows nothing beyond public
/// information. It is the empty-knowledge projection for a seat with that seat's own
/// entitlements removed: its hand becomes a count (CR 402.3 gives the hand only to its owner)
/// and the face-down objects it controls lose their identity (CR 708.5 gives them only to the
/// controller). With empty knowledge nothing else is identifiable beyond public information
/// (CR 400.2).
pub(super) fn spectator_projection(src: &ViewSource<'_>) -> Result<ZonesView, ViewError> {
    let Some(&seat) = src.zones.players().first() else {
        return Ok(ZonesView {
            viewer: PlayerId::new(0),
            players: BTreeMap::new(),
            battlefield: Vec::new(),
            stack: Vec::new(),
            exile: Vec::new(),
            command: Vec::new(),
        });
    };
    let mut zv = Knowledge::new()
        .project(src.zones, seat)
        .map_err(|_| ViewError::UnknownPlayer(seat))?;
    let strip = |objects: &mut Vec<ObjectView>| {
        for o in objects.iter_mut() {
            if o.face_down {
                o.card = None;
            }
        }
    };
    for pz in zv.players.values_mut() {
        if let HandView::Own(objects) = &pz.hand {
            pz.hand = HandView::Opponent {
                count: objects.len(),
                known_cards: BTreeSet::new(),
            };
        }
        pz.library.known_cards.clear();
        strip(&mut pz.graveyard);
    }
    update_permanent_sight(src, &mut zv);
    strip(&mut zv.battlefield);
    strip(&mut zv.stack);
    strip(&mut zv.exile);
    strip(&mut zv.command);
    Ok(zv)
}

/// Shared by public state and event redaction (REQ-CORE-004).
pub(super) fn player_projection(src: &ViewSource<'_>, p: PlayerId) -> Result<ZonesView, ViewError> {
    // REQ-CORE-004: the projection V(S, P) decides what the viewer can see.
    let mut zv = src
        .knowledge
        .project_controlled(
            src.zones,
            p,
            src.control.unwrap_or(&crate::turn::PlayerControl::new()),
        )
        .map_err(|_| ViewError::UnknownPlayer(p))?;
    if src.game.player(p).is_none() {
        return Err(ViewError::UnknownPlayer(p));
    }
    if let Some(mate) = crate::format::paired::partner(src.game, p)
        && let Some(player) = zv.players.get_mut(&mate)
    {
        let partner = src
            .knowledge
            .project(src.zones, mate)
            .map_err(|_| ViewError::UnknownPlayer(mate))?;
        if let Some(own) = partner.players.get(&mate) {
            player.hand = own.hand.clone();
        }
    }
    update_permanent_sight(src, &mut zv);
    Ok(zv)
}

fn update_permanent_sight(src: &ViewSource<'_>, zv: &mut ZonesView) {
    let subjects = src
        .control
        .unwrap_or(&crate::turn::PlayerControl::new())
        .viewing_players(zv.viewer);
    for object in &mut zv.battlefield {
        if let Some(record) = src.zones.object(object.id) {
            *object = src
                .knowledge
                .live_object_view(*record, &subjects, src.permanents);
        }
    }
}

/// Builds the redacted view of `viewer` (see [`super::project_view`]).
pub(super) fn project(
    src: &ViewSource<'_>,
    viewer: Viewer,
) -> Result<RedactedGameStateView, ViewError> {
    let (zv, audience, viewer_id) = match viewer {
        Viewer::Player(p) => {
            let zv = player_projection(src, p)?;
            (zv, Audience::Player(p), Some(player_wire(p)))
        }
        Viewer::Spectator => (spectator_projection(src)?, Audience::Spectator, None),
    };
    let b = Builder::new(src);
    Ok(RedactedGameStateView {
        match_id: src.match_id.clone(),
        state_version: src.state_version,
        state_hash: b.state_hash(),
        rules_baseline: b.rules_baseline(),
        sandboxed: src.sandboxed,
        viewer_id,
        turn_info: b.turn_info(),
        players: b.players(),
        zones: b.redacted_zones(&zv, audience),
    })
}

/// Builds the omniscient state (see [`super::omniscient_state`]).
pub(super) fn omniscient(src: &ViewSource<'_>) -> OmniscientGameState {
    let b = Builder::new(src);
    let mut hands = BTreeMap::new();
    let mut libraries = BTreeMap::new();
    let mut graveyards = BTreeMap::new();
    for p in src.zones.players() {
        hands.insert(player_wire(p), b.all_entries(ZoneId::Hand(p)));
        libraries.insert(player_wire(p), b.all_entries(ZoneId::Library(p)));
        graveyards.insert(player_wire(p), b.all_entries(ZoneId::Graveyard(p)));
    }
    let mut stack = b.stack(b.all_entries(ZoneId::Stack));
    b.announce(&mut stack, None);
    OmniscientGameState {
        match_id: src.match_id.clone(),
        state_version: src.state_version,
        state_hash: b.state_hash(),
        rules_baseline: b.rules_baseline(),
        sandboxed: src.sandboxed,
        turn_info: b.turn_info(),
        players: b.players(),
        zones: OmniscientZonesView {
            battlefield: b.all_entries(ZoneId::Battlefield),
            stack,
            hands,
            libraries,
            graveyards,
            exile: b.all_entries(ZoneId::Exile),
            ante: Vec::new(),
            agenda_reveals: BTreeMap::new(),
            command: b.all_entries(ZoneId::Command),
        },
    }
}

/// Group by visible facts only. Sources and riders are private to the engine.
fn mana_pool_view(pool: &ManaPool) -> Vec<ManaPoolEntryView> {
    let mut groups = BTreeMap::new();
    for unit in pool.units() {
        let amount = groups
            .entry((unit.mana_type, &unit.restrictions))
            .or_insert(0_i64);
        *amount = amount.saturating_add(1);
    }
    groups
        .into_iter()
        .map(|((kind, restrictions), amount)| {
            let color = match kind {
                ManaType::White => "W",
                ManaType::Blue => "U",
                ManaType::Black => "B",
                ManaType::Red => "R",
                ManaType::Green => "G",
                ManaType::Colorless => "C",
            };
            ManaPoolEntryView {
                color: color.to_owned(),
                amount,
                restrictions: restrictions
                    .iter()
                    .map(|restriction| {
                        let tags = restriction.tags();
                        if let Some(tag) = tags
                            .first()
                            .filter(|tag| tags.len() == 1 && !tag.starts_with('['))
                        {
                            tag.clone()
                        } else {
                            // Preserve the alternatives of each restriction as one string.
                            serde_json::to_string(tags).expect("sets of strings serialize")
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

/// A zone size as a wire count.
fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// `W`, `U`, `B`, `R`, `G` for the bits of a color mask (W 1, U 2, B 4, R 8, G 16).
fn color_letters(bits: u8) -> Vec<String> {
    [(1, "W"), (2, "U"), (4, "B"), (8, "R"), (16, "G")]
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, l)| (*l).to_owned())
        .collect()
}

fn attach_wire(t: AttachTarget) -> String {
    match t {
        AttachTarget::Permanent(o) | AttachTarget::Card(o) => object_wire(o),
        AttachTarget::Player(p) => player_wire(p),
    }
}

fn designation_view(v: &DesignationValue) -> DesignationValueView {
    match v {
        DesignationValue::Flag => DesignationValueView::Flag(true),
        DesignationValue::Int(i) => DesignationValueView::Int(*i),
        DesignationValue::Text(t) => DesignationValueView::Text(t.clone()),
    }
}

/// The SRS 15.2 phase names.
pub(super) fn phase_wire(p: Phase) -> String {
    match p {
        Phase::Beginning => "BEGINNING",
        Phase::PrecombatMain => "PRECOMBAT_MAIN",
        Phase::Combat => "COMBAT",
        Phase::PostcombatMain => "POSTCOMBAT_MAIN",
        Phase::Ending => "ENDING",
    }
    .to_owned()
}

/// The SRS 15.2 step names.
pub(super) fn step_wire(s: Step) -> String {
    match s {
        Step::Untap => "UNTAP",
        Step::Upkeep => "UPKEEP",
        Step::Draw => "DRAW",
        Step::BeginningOfCombat => "BEGINNING_OF_COMBAT",
        Step::DeclareAttackers => "DECLARE_ATTACKERS",
        Step::DeclareBlockers => "DECLARE_BLOCKERS",
        Step::FirstStrikeDamage => "FIRST_STRIKE_DAMAGE",
        Step::CombatDamage => "COMBAT_DAMAGE",
        Step::EndOfCombat => "END_OF_COMBAT",
        Step::End => "END",
        Step::Cleanup => "CLEANUP",
    }
    .to_owned()
}
