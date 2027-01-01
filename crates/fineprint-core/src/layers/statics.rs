// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Battlefield STATIC CHAR adapter (REQ-TEST-001, REQ-LAYER-001/002/003).
//! The host compiles DSL payloads, never the layer ordering or the lock-in rules.

use fineprint_dsl::ability::{
    AbilityBase, Affected as DslAffected, CharacteristicEffect, KeywordInstanceAST, Layer,
    Modification, PtValue, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::card::{ColorBitmask, TextTokenStream};
use fineprint_dsl::expr::{
    DistinctAttr, MathOp, ObjectAttr, PlayerAttr, PlayerSelectorAST, PredicateAST, ReferenceAST,
    ValueExpressionAST, Zone,
};

use super::lockin::{Flaw, PartView, judge_group};
use crate::events::History;
use crate::interp::{
    EvalContext, InterpEnv, ObjectView, PlayerStat, Referent, eval_predicate_object, eval_value,
};
use crate::layers::{
    Affected, ContinuousEffect, EffectOrigin, Evaluated, LayerModification, compile_text_effect,
    resolve_selector_words,
};
use crate::layers::{MatchContext, evaluate};
use crate::permanent::Permanents;
use crate::state::GeneratingAbility;
use crate::state::{GameEnvironment, GameState, ObjectWorld};
use crate::zones::{ZoneId, ZoneKind, Zones};
use fineprint_base::ids::{EffectId, ObjectId, PlayerId, Timestamp};
use fineprint_dsl::{card::AbilityAST, expr::ObjectSelectorAST};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// CR 103.4. Only the live match has the format and pregame modifiers.
/// A position without that metadata cannot invent a starting total.
pub(crate) trait StaticFacts {
    fn sacrifices(&self) -> &[ObjectView];
    fn chronicle(&self) -> &crate::interp::Chronicle;
    /// The spells cast this turn, as they were cast.
    fn spells_cast(&self) -> &[(PlayerId, ObjectView)];
    fn turn_events(&self) -> &crate::events::EventLog;
    /// CR 608.2i. An object as it last was, only for questions about this turn's events.
    fn departed(&self, id: ObjectId) -> Option<ObjectView>;
    fn cards_moved_with(&self, id: ObjectId) -> &[ObjectId];
    fn command_casts(&self, player: PlayerId) -> i64;
    /// CR 903.4. The colors in the identity of the player's leaders, as a mask.
    fn leader_identity(&self, player: PlayerId) -> u8;
    /// The names of the cards the match knows whose face fits `filter`.
    fn card_names(&self, _filter: &PredicateAST) -> BTreeSet<String> {
        BTreeSet::new()
    }
    fn crime_this_turn(&self, player: PlayerId) -> bool;
    fn declared_attacker(&self, id: ObjectId) -> bool;
    fn starting_life(&self, player: PlayerId) -> i64;
    /// A number that the match keeps about the player under `key`.
    fn noted_fact(&self, _player: PlayerId, _key: &str) -> Option<i64> {
        None
    }
    /// The greatest number that `source` noted under `key` this turn (`turn.greatest.<name>`).
    fn greatest_noted(&self, _source: ObjectId, _key: &str) -> i64 {
        0
    }
    /// What the match knows about an object besides its permanent state: `MARKED_DAMAGE`, and
    /// `STARTING_DECK` for a card from the starting deck of its controller or, without one, owner.
    fn marks(&self, _id: ObjectId) -> Vec<&'static str> {
        Vec::new()
    }
    fn started_game(&self, player: PlayerId) -> Option<i64>;
    fn day_night_fact(&self) -> i64;
    /// The player's unspent mana, of the type with that letter or of all.
    fn unspent_mana(&self, player: PlayerId, kind: Option<&str>) -> i64;
    fn linked_exiles(&self, source: ObjectId, link: &str) -> Vec<ObjectId>;
    /// The top card of the player's library, if they play with it revealed.
    fn revealed_top(&self, player: PlayerId) -> Option<ObjectId>;
    /// The facts `turn.controllerEnd` and its kin, about the current step or phase.
    fn turn_window(&self, player: PlayerId, key: &str) -> Option<i64>;
}

/// The facts about a step or phase of the player's own turn that a condition can read.
pub(crate) const TURN_WINDOWS: [&str; 5] = [
    "turn.controllerUpkeep",
    "turn.controllerDraw",
    "turn.controllerMain",
    "turn.controllerCombat",
    "turn.controllerEnd",
];

/// CR 903.4. The number of colors in a leader identity, or whether one color is in it.
pub(crate) fn leader_color_fact(key: &str, identity: u8) -> Option<i64> {
    if key == "controller.leaderColors" {
        return Some(i64::from(identity.count_ones()));
    }
    let letter = key.strip_prefix("controller.leaderColor.")?;
    fineprint_dsl::mana::Color::ALL
        .into_iter()
        .find(|color| color.letter().to_string() == letter)
        .map(|color| i64::from(crate::objects::color_mask(color).bits() & identity != 0))
}

/// CR 701.9. A discarded card can go to exile. Count actual discards
/// from the player's hand, regardless of the new destination.
pub(crate) fn discards(log: &crate::events::EventLog, turn: u64, player: PlayerId) -> i64 {
    use crate::events::{GameEvent, Outcome, ZoneChangeCause};
    let total = log
        .batches()
        .iter()
        .rev()
        .take_while(|batch| batch.turn == turn)
        .flat_map(|batch| &batch.events)
        .filter(|entry| {
            matches!((entry.instance.event(),&entry.outcome),
            (GameEvent::ZoneChange{cause:ZoneChangeCause::Discard,..},Outcome::ZoneChange(m))
            if m.from==ZoneId::Hand(player)&&m.old!=m.new)
        })
        .count();
    i64::try_from(total).unwrap_or(i64::MAX)
}

/// Inputs shared by scenario, match and view boards. Candidate characteristics
/// always come from the evolving layer pass, never a recursive board evaluation.
pub(crate) struct Board<'a> {
    pub(crate) world: &'a dyn ObjectWorld,
    pub(crate) game: &'a GameState,
    pub(crate) zones: &'a Zones,
    pub(crate) permanents: &'a Permanents,
    pub(crate) history: &'a History,
    pub(crate) leaders: Option<&'a BTreeMap<fineprint_base::ids::CardId, PlayerId>>,
    pub(crate) entered: &'a [ObjectView],
    pub(crate) starting: Option<&'a dyn StaticFacts>,
    pub(crate) memories: Option<&'a crate::memory::MemoryTable>,
}

// CR 702.95a-e. A pairing links two incarnations and the controller
// that formed the pair. Both records must agree.
pub(crate) fn pair_link(permanents: &Permanents, id: ObjectId) -> Option<(PlayerId, ObjectId)> {
    let crate::state::DesignationValue::Text(link) = permanents.get(id)?.designation("PAIRED")?
    else {
        return None;
    };
    let (owner, other) = link.split_once(':')?;
    Some((
        PlayerId::new(owner.parse().ok()?),
        ObjectId::new(other.parse().ok()?),
    ))
}

fn reciprocal(board: &Board<'_>, id: ObjectId) -> Option<(PlayerId, ObjectId)> {
    let (controller, partner) = pair_link(board.permanents, id)?;
    (partner != id
        && pair_link(board.permanents, partner) == Some((controller, id))
        && !board.permanents.get(partner)?.status().phased_out)
        .then_some((controller, partner))
}

fn unsupported(what: impl std::fmt::Display) -> String {
    what.to_string()
}
// Restrict the interpreter to data available without recursive layer evaluation.
// Characteristics for the candidate come from MatchContext, never its base (CR 613.5).
fn attachment_filter(sel: &ObjectSelectorAST) -> bool {
    fn attached(p: &PredicateAST) -> bool {
        use PredicateAST as P;
        match p {
            P::And(ps) | P::Or(ps) => ps.iter().any(attached),
            P::Not(p) => attached(p),
            P::HasDesignation { kind } => {
                matches!(kind.as_str(), "EQUIPPED" | "ENCHANTED" | "MODIFIED")
            }
            P::AttachedTo { .. } | P::HasAttached { .. } => true,
            _ => false,
        }
    }
    matches!(sel,ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(attached))
}

fn asks_for_no_abilities(sel: &ObjectSelectorAST) -> bool {
    fn asks(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().any(asks),
            PredicateAST::Not(p) => asks(p),
            p => *p == PredicateAST::NoAbilities,
        }
    }
    matches!(sel, ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(asks))
}

/// The key of the permanent that was chosen for the source (CR 607.2d).
const CHOSEN_OBJECT: &str = "chosenObject";

/// Whether `player` is the player that was chosen for the source (CR 607.2d).
fn chosen_player(player: &PlayerSelectorAST) -> bool {
    matches!(player, PlayerSelectorAST::Ref(r) if chosen_player_ref(r))
}

fn chosen_player_ref(reference: &ReferenceAST) -> bool {
    matches!(reference, ReferenceAST::Remembered { key } if crate::memory::chosen_player_key(key))
}

/// A number that no layer changes: a printed one or the one chosen for the source (CR 607.2d).
fn fixed_number(value: &ValueExpressionAST) -> bool {
    match value {
        ValueExpressionAST::Literal(_) => true,
        ValueExpressionAST::Memory(key) => key == "chosenNumber",
        _ => false,
    }
}

/// CR 613.1f. Whether the selector reads which kinds of abilities an object has.
fn asks_for_ability_kind(sel: &ObjectSelectorAST) -> bool {
    fn asks(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().any(asks),
            PredicateAST::Not(p) => asks(p),
            p => matches!(
                p,
                PredicateAST::HasAbility { .. } | PredicateAST::HasAbilityId { .. }
            ),
        }
    }
    matches!(sel, ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(asks))
}

/// CR 613.4b. Whether a power or toughness of `m` counts by base power or toughness, which is
/// settled only after layer 7b.
fn counts_base_size(m: &Modification) -> bool {
    [&m.power, &m.toughness]
        .into_iter()
        .any(|v| matches!(v, Some(PtValue::Expr(e)) if reads_base_size(e)))
}

fn reads_base_size(e: &ValueExpressionAST) -> bool {
    fn asks(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().any(asks),
            PredicateAST::Not(p) => asks(p),
            p => matches!(
                p,
                PredicateAST::BasePower { .. } | PredicateAST::BaseToughness { .. }
            ),
        }
    }
    match e {
        // The power of a card in a graveyard is settled there after layer 7b too.
        ValueExpressionAST::Aggregate {
            attr:
                fineprint_dsl::expr::AggregateAttr::Power
                | fineprint_dsl::expr::AggregateAttr::Toughness,
            selector: sel,
            ..
        } if in_graveyard(sel) => true,
        ValueExpressionAST::Count(sel)
        | ValueExpressionAST::Aggregate { selector: sel, .. }
        | ValueExpressionAST::Distinct { selector: sel, .. } => {
            matches!(sel.as_ref(), ObjectSelectorAST::Filter(f)
                if f.predicate.as_deref().is_some_and(asks))
        }
        ValueExpressionAST::Math { lhs, rhs, .. } => reads_base_size(lhs) || reads_base_size(rhs),
        _ => false,
    }
}

fn in_graveyard(sel: &ObjectSelectorAST) -> bool {
    matches!(sel, ObjectSelectorAST::Filter(f) if f.zones.as_deref() == Some(&[Zone::Graveyard]))
}

/// The test of a `COUNT` of players that reads nothing but what is settled before the grants of
/// layer 6.
fn settled_players(sel: &ObjectSelectorAST) -> bool {
    fn test(p: &PredicateAST) -> bool {
        use PredicateAST as P;
        match p {
            P::And(ps) | P::Or(ps) => ps.iter().all(test),
            P::Not(p) => test(p),
            P::IsPlayer | P::DamageThisTurn { .. } => true,
            P::HasDesignation { kind } => matches!(kind.as_str(), "monarch" | "initiative"),
            P::SameAs { reference } => matches!(
                reference,
                ReferenceAST::Controller
                    | ReferenceAST::EachOpponent
                    | ReferenceAST::ActivePlayer
                    | ReferenceAST::Enchanted
            ),
            P::Controls {
                selector,
                player: None,
            } => gate_selector(selector),
            P::Compare { lhs, rhs, .. } => number(lhs) && number(rhs),
            _ => false,
        }
    }
    fn number(v: &ValueExpressionAST) -> bool {
        use ValueExpressionAST as V;
        use fineprint_dsl::expr::HistoryQuery as H;
        let tested = |s: &PlayerSelectorAST| *s == PlayerSelectorAST::Ref(ReferenceAST::Affected);
        match v {
            V::Literal(_) => true,
            V::Memory(key) => key == "affected.startingLife",
            V::PlayerAttr {
                reference: ReferenceAST::Affected | ReferenceAST::Controller,
                attr,
            } => matches!(
                attr,
                PlayerAttr::Life
                    | PlayerAttr::HandSize
                    | PlayerAttr::GraveyardSize
                    | PlayerAttr::LibrarySize
                    | PlayerAttr::Counters(_)
            ),
            V::Math { lhs, rhs, .. } => number(lhs) && number(rhs),
            V::History(query) => match query.as_ref() {
                H::LifeLostThisTurn { player }
                | H::LifeGainedThisTurn { player }
                | H::CardsDrawnThisTurn { player }
                | H::SpellsCastThisTurn {
                    player: Some(player),
                    condition: None,
                } => tested(player),
                _ => false,
            },
            // The objects of the tested player are judged like those of the controller.
            V::Count(sel) => {
                let ObjectSelectorAST::Filter(f) = sel.as_ref() else {
                    return false;
                };
                let mut own = f.clone();
                own.predicate = f.predicate.as_deref().map(|p| Box::new(as_own(p)));
                gate_selector(&ObjectSelectorAST::Filter(own))
            }
            _ => false,
        }
    }
    fn as_own(p: &PredicateAST) -> PredicateAST {
        use PredicateAST as P;
        let whose = |s: &PlayerSelectorAST| match s {
            PlayerSelectorAST::Ref(ReferenceAST::Affected) => {
                PlayerSelectorAST::Ref(ReferenceAST::Controller)
            }
            other => other.clone(),
        };
        match p {
            P::And(ps) => P::And(ps.iter().map(as_own).collect()),
            P::Or(ps) => P::Or(ps.iter().map(as_own).collect()),
            P::Not(p) => P::Not(Box::new(as_own(p))),
            P::ControlledBy { player } => P::ControlledBy {
                player: whose(player),
            },
            P::OwnedBy { player } => P::OwnedBy {
                player: whose(player),
            },
            other => other.clone(),
        }
    }
    crate::interp::counted_players(sel).is_some_and(test)
}

/// Whether a test of the controller of an object reads nothing but what [`settled_players`] allows.
fn of_players(test: &PredicateAST) -> bool {
    settled_players(&ObjectSelectorAST::Filter(
        fineprint_dsl::expr::SelectorFilter {
            zones: None,
            predicate: Some(Box::new(PredicateAST::And(vec![
                PredicateAST::IsPlayer,
                test.clone(),
            ]))),
            count: None,
            ordering: None,
        },
    ))
}

/// Whether the selector tests the controllers of its objects, which counts what they control.
fn asks_for_controller(sel: &ObjectSelectorAST) -> bool {
    fn asks(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().any(asks),
            PredicateAST::Not(p) => asks(p),
            p => matches!(p, PredicateAST::ControllerMatches { .. }),
        }
    }
    matches!(sel, ObjectSelectorAST::Filter(f) if f.predicate.as_deref().is_some_and(asks))
}

fn supported(p: &PredicateAST) -> bool {
    use PredicateAST as P;
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(supported),
        P::HasDesignation { kind }
            if kind == crate::interp::NAMELESS || kind == crate::interp::TURNED_FACE_UP =>
        {
            true
        }
        P::HasDesignation { kind } if matches!(kind.as_str(), "HAS_COUNTERS" | "LEADER" | "STICKERED" | "TRANSFORMED") => true,
        P::HasDesignation { kind } => matches!(
            kind.as_str(),
            "EQUIPPED"
                | "ENCHANTED"
                | "MODIFIED"
                | crate::designations::RING_BEARER
                | "attackedLastTurn"
                | "attackedBattleThisTurn"
                | "dealtDamage"
                | "dealtCombatDamage"
        ),
        P::CrewedThisTurn { reference } => *reference == ReferenceAST::SelfRef,
        P::CountersPutThisTurn { by, .. } => matches!(
            by,
            None | Some(
                PlayerSelectorAST::Players(_)
                    | PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent)
            )
        ),
        P::SameAs {
            reference: ReferenceAST::Linked { link_id },
        } => link_id == "PAIRED",
        // CR 607.2d. What was chosen for the source is in its Memory, which no layer changes.
        P::SameAs {
            reference: ReferenceAST::Remembered { key },
        } => key == CHOSEN_OBJECT,
        P::ControlledBy { player }
        | P::OwnedBy { player }
        | P::AttackingPlayer { player }
        | P::AttackingLuminary { player }
            if chosen_player(player) =>
        {
            true
        }
        P::Not(inner) => supported(inner),
        P::ControllerMatches { matches } => of_players(matches),
        // CR 301.5, 303.4. The other side of the attachment is read from the evaluated board.
        P::AttachedTo { to: other } | P::HasAttached { selector: other } => match other.as_ref() {
            ObjectSelectorAST::Ref(r) => matches!(
                r,
                ReferenceAST::SelfRef
                    | ReferenceAST::Enchanted
                    | ReferenceAST::Equipped
                    | ReferenceAST::AttachedTo
            ),
            ObjectSelectorAST::Filter(f) => {
                matches!(f.zones.as_deref(), None | Some([Zone::Battlefield]))
                    && gate_selector(other)
            }
        },
        P::ManaValue { value, .. } => fixed_number(value),
        P::HasCounter { compare, .. } => compare
            .as_ref()
            .is_none_or(|(_, value)| matches!(value.as_ref(), ValueExpressionAST::Literal(_))),
        P::IsCreature
        | P::IsLand
        | P::IsPermanent
        | P::IsCardOrToken
        | P::IsToken
        | P::IsColorless
        | P::HasAdventure
        | P::IsDoubleFaced
        | P::HasAbility { .. }
        | P::NoAbilities
        | P::IsMulticolored
        | P::FaceUp
        | P::FaceDown
        | P::Tapped
        | P::Untapped
        | P::Attacking
        | P::Blocking
        | P::Blocked
        | P::Unblocked
        | P::Blocks {reference:ReferenceAST::SelfRef|ReferenceAST::Enchanted|ReferenceAST::Equipped}
        | P::BlockedBy {reference:ReferenceAST::SelfRef|ReferenceAST::Enchanted|ReferenceAST::Equipped}
        | P::EnteredThisTurn
        | P::PutIntoZoneThisTurn { .. }
        | P::DamageThisTurn { .. }
        | P::HasKeyword { .. }
        | P::HasManaSymbol { .. }
        | P::HasName { .. }
        | P::HasNameIn { .. }
        | P::HasCardType { .. }
        | P::HasSubtype { .. }
        | P::HasSupertype { .. }
        | P::HasColor { .. }
        // CR 303.4, 301.5. StaticEnv resolves the attachment identity
        // directly from the board, independent of current characteristics.
        | P::SameAs {
            reference: ReferenceAST::SelfRef | ReferenceAST::Enchanted | ReferenceAST::Equipped,
        }
        // Group membership is available through StaticEnv's current game.
        | P::AttackingPlayer {
            player: PlayerSelectorAST::Ref(
                ReferenceAST::Controller | ReferenceAST::EachOpponent | ReferenceAST::Enchanted
            ),
        }
        | P::AttackingLuminary {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent),
        }
        | P::ControlledBy { player: PlayerSelectorAST::Players(_) }
        | P::OwnedBy { player: PlayerSelectorAST::Players(_) }
        // CR 303.4. The player that the source is attached to; an object there matches nothing.
        | P::ControlledBy {
            player:
                PlayerSelectorAST::Ref(
                    ReferenceAST::Controller
                    | ReferenceAST::Enchanted
                    | ReferenceAST::EachOpponent
                    | ReferenceAST::ActivePlayer,
                ),
        }
        | P::OwnedBy {
            player:
                PlayerSelectorAST::Ref(
                    ReferenceAST::Controller
                    | ReferenceAST::Enchanted
                    | ReferenceAST::EachOpponent
                    | ReferenceAST::ActivePlayer,
                ),
        } => true,
        _ => false,
    }
}

// CR 613.1f, 613.4. A comparison between two different objects
// reads the already evaluated board. The current layer candidate on
// its own is insufficient, so do not admit this via supported().
fn count_predicate(p: &PredicateAST) -> bool {
    match p {
        PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().all(count_predicate),
        PredicateAST::Not(p) => count_predicate(p),
        PredicateAST::Shares {
            with:
                ReferenceAST::SelfRef
                | ReferenceAST::Equipped
                | ReferenceAST::Enchanted
                | ReferenceAST::Affected,
            ..
        } => true,
        // CR 607.2a. The cards exiled with the source, which no layer of a permanent changes.
        PredicateAST::SharesAny {
            with_any,
            most_common: false,
            ..
        } => linked_exile(with_any).is_some(),
        // The object whose number is worked out (`numbers_by_object`).
        PredicateAST::SameAs {
            reference: ReferenceAST::Affected,
        } => true,
        // CR 508.5. The player whom the source attacks now.
        PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::DefendingPlayer),
        } => true,
        // Only in the numbers of layer 7c (`counts_base_size`).
        PredicateAST::BasePower { value, .. } | PredicateAST::BaseToughness { value, .. } => {
            matches!(value.as_ref(), ValueExpressionAST::Literal(_))
        }
        _ => supported(p),
    }
}

/// Whether `p` is `supported`, or also asks for a fixed place in a library ("the top card").
fn placed(p: &PredicateAST) -> bool {
    match p {
        PredicateAST::And(ps) => ps.iter().all(placed),
        PredicateAST::ZonePosition { value, .. } => {
            matches!(value.as_ref(), ValueExpressionAST::Literal(_))
        }
        _ => supported(p),
    }
}

fn selector(
    sel: &ObjectSelectorAST,
    zone: Zone,
    text: &TextTokenStream,
) -> Result<ObjectSelectorAST, String> {
    match sel {
        ObjectSelectorAST::Ref(
            ReferenceAST::SelfRef | ReferenceAST::Equipped | ReferenceAST::Enchanted,
        ) if zone == Zone::Battlefield => {}
        ObjectSelectorAST::Ref(ReferenceAST::Remembered { key })
            if zone == Zone::Battlefield && key == CHOSEN_OBJECT => {}
        ObjectSelectorAST::Filter(f)
            if f.count.is_none()
                && f.ordering.is_none()
                && f.zones.as_deref().unwrap_or(&[Zone::Battlefield]) == [zone]
                && f.predicate
                    .as_deref()
                    .is_none_or(|p| supported(p) || zone == Zone::Library && placed(p)) => {}
        _ => return Err(unsupported("STATIC selector")),
    }
    resolve_selector_words(sel, text).map_err(|e| unsupported(format!("STATIC selector: {e}")))
}

/// A conservative candidate set for the live adapter's `matches` below.
/// These bounds depend only on immutable zone and attachment relationships.
/// In particular, don't pre-test a filter against *current* characteristics:
/// another step in the layer can change which objects match it.
pub(super) fn include_candidates(board: &Board<'_>, needed: &mut BTreeSet<ObjectId>) -> bool {
    use crate::permanent::AttachTarget;
    for (_, effect) in board.game.effects().iter() {
        match &effect.affected {
            Affected::Objects(ids) => needed.extend(ids),
            Affected::SameAsLayer(_) => return false,
            Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::SelfRef)) => {
                let Some(source) = effect.source else {
                    return false;
                };
                needed.insert(source);
            }
            Affected::Selector(ObjectSelectorAST::Ref(
                ReferenceAST::Equipped | ReferenceAST::Enchanted,
            )) => {
                let Some(source) = effect.source else {
                    return false;
                };
                if let Some(AttachTarget::Permanent(target)) = board.permanents.attached_to(source)
                {
                    needed.insert(target);
                }
            }
            Affected::Selector(ObjectSelectorAST::Filter(filter)) => {
                match filter.zones.as_deref() {
                    None | Some([Zone::Battlefield]) => needed.extend(board.permanents.ids()),
                    Some([zone]) if offboard_kind(*zone).is_some() => {
                        let wanted = offboard_kind(*zone);
                        needed.extend(board.zones.all_object_ids().into_iter().filter(|&id| {
                            board
                                .zones
                                .object(id)
                                .is_some_and(|record| Some(record.zone.kind()) == wanted)
                        }));
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    true
}

pub(crate) fn matches(
    board: &Board<'_>,
    selector: &ObjectSelectorAST,
    ctx: &MatchContext<'_>,
) -> bool {
    let id = ctx.candidate;
    // CR 113.6, 611.3a. The controller's own hidden hand is an
    // activation domain, not a new publicly enumerable zone.
    let offboard = match selector {
        ObjectSelectorAST::Filter(f) => match f.zones.as_deref() {
            Some([zone]) => offboard_kind(*zone).map(|kind| (*zone, kind)),
            _ => None,
        },
        _ => None,
    };
    if let Some((_, zone)) = offboard {
        if board.zones.object(id).is_none_or(|o| o.zone.kind() != zone) {
            return false;
        }
    } else if board
        .permanents
        .get(id)
        .is_none_or(|p| p.status().phased_out)
    {
        return false;
    }
    match selector {
        ObjectSelectorAST::Ref(ReferenceAST::SelfRef) => Some(id) == ctx.source,
        ObjectSelectorAST::Ref(ReferenceAST::Equipped | ReferenceAST::Enchanted) => {
            ctx.source.and_then(|s| board.permanents.attached_to(s))
                == Some(crate::permanent::AttachTarget::Permanent(id))
        }
        ObjectSelectorAST::Ref(_) => false,
        ObjectSelectorAST::Filter(f) => {
            let Some(record) = board.zones.object(id) else {
                return false;
            };
            let Some(p) = &f.predicate else { return true };
            let mut subject = ObjectView::new(
                id,
                offboard.map_or(Zone::Battlefield, |(zone, _)| zone),
                record.owner,
                without_bodies(&ctx.candidate_view.characteristics),
            );
            subject.controller = ctx.candidate_view.controller;
            subject.mana_value = ctx
                .candidate_view
                .mana_value(crate::objects::ManaValueContext::OffStack);
            subject.counters = board.world.counters(id);
            if record.zone.kind() == ZoneKind::Library {
                let place = board.zones.contents(record.zone);
                let place = place.iter().position(|&other| other == id);
                subject.zone_position = place
                    .and_then(|i| u32::try_from(i).ok())
                    .unwrap_or(u32::MAX);
            }
            populate(board, &mut subject);
            if !ctx.candidate_view.characteristics.abilities.is_empty() {
                subject
                    .designations
                    .insert(crate::interp::HAS_ABILITIES.into());
                use fineprint_dsl::expr::AbilityKindWanted as Kind;
                for &kind in Kind::ALL {
                    let of_kind = |a: &AbilityAST| crate::interp::is_of_kind(a, kind);
                    let abilities = &ctx.candidate_view.characteristics.abilities;
                    if abilities.iter().any(of_kind) {
                        let mark = crate::interp::ability_mark(kind);
                        subject.designations.insert(mark.into());
                    }
                }
            }
            let mut eval = EvalContext::new(ctx.effect_controller);
            eval.source = ctx.source;
            if let Some((_, partner)) = ctx.source.and_then(|id| reciprocal(board, id)) {
                eval.linked
                    .insert("PAIRED".into(), vec![Referent::Object(partner)]);
            }
            // Only total predicates with all word references resolved are registered.
            let env = StaticEnv {
                board,
                values: None,
                whole_library: false,
            };
            eval_predicate_object(&env, &eval, p, &subject) == Ok(true)
        }
    }
}

// Predicates read no ability of their subject but its keywords. Copying the others, which nested
// grants make large, was most of the work of the dependency tests.
fn without_bodies(from: &crate::objects::Characteristics) -> crate::objects::Characteristics {
    use crate::objects::Characteristics;
    let Characteristics {
        names,
        mana_cost,
        color_indicator,
        colors,
        supertypes,
        card_types,
        subtypes,
        rules_text,
        abilities,
        power,
        toughness,
        loyalty,
        defense,
        hand_modifier,
        life_modifier,
    } = from;
    let keyword = |a: &&AbilityAST| matches!(a, AbilityAST::Keyword(_));
    Characteristics {
        names: names.clone(),
        mana_cost: mana_cost.clone(),
        color_indicator: *color_indicator,
        colors: *colors,
        supertypes: supertypes.clone(),
        card_types: card_types.clone(),
        subtypes: subtypes.clone(),
        rules_text: rules_text.clone(),
        abilities: abilities.iter().filter(keyword).cloned().collect(),
        power: power.clone(),
        toughness: toughness.clone(),
        loyalty: *loyalty,
        defense: *defense,
        hand_modifier: *hand_modifier,
        life_modifier: *life_modifier,
    }
}

// CR 110.5, 613.1f. Populate only facts read by supported() without
// evaluating the board again. The keyword set belongs to the candidate view.
fn populate(board: &Board<'_>, subject: &mut ObjectView) {
    let id = subject.id;
    if let Some(o) = board.zones.object(id) {
        subject.face_down = o.face_down;
        // CR 701.27h. A double-faced permanent with its back face up.
        if board.permanents.get(id).is_some_and(|p| p.transformed) {
            subject.designations.insert("TRANSFORMED".into());
        }
        if board.game.timestamps().stickered(id) {
            subject.designations.insert("STICKERED".into());
        }
        if let Some(leaders) = board.leaders.filter(|leaders| !leaders.is_empty()) {
            let components = board
                .permanents
                .get(id)
                .map(|p| p.components.as_slice())
                .unwrap_or_default();
            if components.is_empty() && leaders.contains_key(&o.card)
                || components.iter().any(|part| leaders.contains_key(part))
            {
                subject.designations.insert("LEADER".into());
            }
        }
        subject.is_token = board
            .world
            .layer_inputs()
            .is_some_and(|(_, _, marks)| marks.is_token(o.card));
    }
    // CR 400.7, 400.7c. Use this object's cast record only.
    subject.was_cast = board
        .memories
        .and_then(|memories| memories.get(id))
        .is_some_and(crate::memory::Memory::was_cast);
    if let Some(facts) = board.starting {
        for key in facts.chronicle().designations(id, subject.controller) {
            subject.designations.insert(key.into());
        }
        for key in facts.marks(id) {
            subject.designations.insert(key.into());
        }
    }
    if let Some(p) = board.permanents.get(id) {
        // CR 701.37b, 701.64b, 702.112b. These designations do not depend
        // on retaining the counters that accompanied them.
        for key in [
            "Monstrous",
            "Renowned",
            "Suspected",
            "Harnessed",
            "solved",
            "Harnessed",
            "class.level.2",
            "class.level.3",
            crate::designations::RING_BEARER,
        ] {
            if p.designation(key).is_some() {
                subject.designations.insert(key.into());
            }
        }
        if board
            .starting
            .is_some_and(|facts| facts.declared_attacker(id))
        {
            subject.designations.insert("attackedThisTurn".into());
        }
        subject.face_down = p.status().face_down;
        subject.tapped = p.status().tapped;
        subject.entered_this_turn = p.entered_turn() == board.game.turn().turn_number();
        subject.attacking = matches!(
            p.combat().attack,
            crate::permanent::AttackState::Attacking(_)
        );
        subject.blocking = !p.combat().blocking.is_empty();
    }
    subject.keywords = subject
        .characteristics
        .abilities
        .iter()
        .filter_map(|a| {
            if let AbilityAST::Keyword(k) = a {
                Some(k.keyword.clone())
            } else {
                None
            }
        })
        .collect();
}

/// The layer results a P/T `COUNT` reads (CR 604.7, 613.5).
pub(crate) type CountValues = BTreeMap<ObjectId, Evaluated>;

/// Evaluates the objects a `COUNT` can enumerate under the board's current effects.
/// `supported` admits nothing decided in layer 7, so the P/T operands of the
/// counting effects themselves never change what a predicate reads here. The board is read as it is
/// after layer 7b, so that power and toughness are the base ones (CR 613.4b).
pub(crate) fn count_values(board: &Board<'_>) -> CountValues {
    let ids: Vec<_> = board
        .zones
        .all_object_ids()
        .into_iter()
        .filter(|&id| {
            board.zones.object(id).is_some_and(|o| {
                matches!(o.zone.kind(), ZoneKind::Battlefield | ZoneKind::Graveyard)
            })
        })
        .collect();
    let env = GameEnvironment::new(board.game, board.world);
    let early: Vec<Layer> = Layer::ALL
        .iter()
        .copied()
        .filter(|l| !matches!(l, Layer::L7c | Layer::L7d))
        .collect();
    super::pipeline::evaluate_in(board.game.effects(), &env, &ids, &early)
}

/// CR 810.10a. Only paired seats share a poison ledger. A raid
/// coalition shares turn order but still has separate ledgers.
pub(crate) fn poison_total(game: &GameState, opponents: impl Iterator<Item = PlayerId>) -> i64 {
    opponents
        .map(|p| crate::format::paired::partner(game, p).map_or(p, |other| p.min(other)))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|p| game.player(p))
        .map(|p| p.counter("poison"))
        .fold(0, i64::saturating_add)
}

// COUNT enumerates only the battlefield or the graveyards, as admitted by selector().
// Selector matching during a layer pass needs only SELF identity and the controller,
// so it carries no `values` and can never start a nested evaluation.
// No accepted expression can read another statistic, a history query or LKI.
struct StaticEnv<'a> {
    board: &'a Board<'a>,
    values: Option<&'a CountValues>,
    /// A size counts all cards of a library, and only the number shows. Everything else sees just
    /// the card on top that everyone sees.
    whole_library: bool,
}

impl StaticEnv<'_> {
    fn has_left(&self, player: PlayerId) -> bool {
        let seat = self.board.game.player(player);
        seat.is_none_or(|p| p.designation(crate::sba::LOST_THE_GAME).is_some())
    }
}

impl InterpEnv for StaticEnv<'_> {
    // Only the greatest numbers noted this turn: `expression` admits no key of an ability.
    fn activations_this_turn(&self, source: ObjectId, key: &str) -> i64 {
        (self.board.starting).map_or(0, |facts| facts.greatest_noted(source, key))
    }
    // CR 107.2. A static ability has no X that anyone chose.
    fn undetermined(&self) -> Option<i64> {
        Some(0)
    }
    fn opponents(&self, first: PlayerId, second: PlayerId) -> bool {
        !crate::format::paired::allied(self.board.game, first, second)
    }
    fn players(&self) -> Vec<PlayerId> {
        let seats = self.board.game.turn_order().iter().copied();
        seats.filter(|&p| !self.has_left(p)).collect()
    }
    fn departed_players(&self) -> Vec<PlayerId> {
        let seats = self.board.game.turn_order().iter().copied();
        seats.filter(|&p| self.has_left(p)).collect()
    }
    fn active_player(&self) -> Option<PlayerId> {
        self.board.game.turn().active_player()
    }
    fn is_active(&self, id: PlayerId) -> bool {
        self.active_player().is_some_and(|active| {
            crate::format::paired::members(self.board.game, active).any(|p| p == id)
        })
    }
    fn turn_number(&self) -> u64 {
        self.board.game.turn().turn_number()
    }
    fn objects_in(&self, zone: Zone) -> Vec<ObjectId> {
        // CR 401.5. Of a library only the card that everyone sees.
        if zone == Zone::Library && self.whole_library {
            let players = self.board.game.turn_order().iter();
            return players
                .flat_map(|&p| self.board.zones.contents(ZoneId::Library(p)))
                .collect();
        }
        if zone == Zone::Library {
            let Some(facts) = self.board.starting else {
                return vec![];
            };
            let players = self.board.game.turn_order().iter();
            return players.filter_map(|&p| facts.revealed_top(p)).collect();
        }
        self.board
            .world
            .objects()
            .into_iter()
            .filter(|&id| {
                self.board.zones.object(id).is_some_and(|o| {
                    matches!(
                        (zone, o.zone.kind()),
                        (Zone::Graveyard, ZoneKind::Graveyard)
                            | (Zone::Exile, ZoneKind::Exile)
                            | (Zone::Battlefield, ZoneKind::Battlefield)
                    )
                })
            })
            .collect()
    }
    fn object(&self, id: ObjectId) -> Option<ObjectView> {
        let record = self.board.zones.object(id)?;
        let top = || {
            let facts = self.board.starting;
            facts.is_some_and(|facts| facts.revealed_top(record.owner) == Some(id))
        };
        let zone = match record.zone.kind() {
            ZoneKind::Graveyard => Zone::Graveyard,
            ZoneKind::Exile if record.face_down => {
                // CR 406.3. Never ask for the underlying definition of
                // hidden exiled cards, even when evaluating a public count.
                let hidden = crate::objects::Characteristics {
                    names: BTreeSet::new(),
                    mana_cost: None,
                    color_indicator: None,
                    colors: ColorBitmask::NONE,
                    supertypes: BTreeSet::new(),
                    card_types: BTreeSet::new(),
                    subtypes: BTreeSet::new(),
                    rules_text: TextTokenStream::default(),
                    abilities: Vec::new(),
                    power: None,
                    toughness: None,
                    loyalty: None,
                    defense: None,
                    hand_modifier: None,
                    life_modifier: None,
                };
                let mut result = ObjectView::new(id, Zone::Exile, record.owner, hidden);
                result.face_down = true;
                if let Some(facts) = self.board.starting
                    && facts.marks(id).contains(&FORETOLD)
                {
                    result.designations.insert(FORETOLD.into());
                }
                return Some(result);
            }
            ZoneKind::Exile => Zone::Exile,
            ZoneKind::Library if self.whole_library || top() => Zone::Library,
            ZoneKind::Battlefield if !self.board.permanents.get(id)?.status().phased_out => {
                Zone::Battlefield
            }
            _ => return None,
        };
        let (characteristics, controller) = match self.values.and_then(|v| v.get(&id)) {
            Some(value) => (value.characteristics.clone(), value.controller),
            None => {
                let base = self.board.world.base(id)?;
                (base.characteristics, base.controller)
            }
        };
        let mut result = ObjectView::new(id, zone, record.owner, characteristics);
        result.controller = controller;
        let context = crate::objects::ManaValueContext::OffStack;
        result.mana_value = self.values.and_then(|values| values.get(&id)).map_or_else(
            || result.characteristics.mana_value(context),
            |live| live.mana_value(context),
        );
        // The values end after layer 7b (`count_values`).
        let number = |v: &Option<ValueExpressionAST>| v.as_ref().and_then(super::literal_of);
        result.power = number(&result.characteristics.power);
        result.toughness = number(&result.characteristics.toughness);
        result.counters = self.board.world.counters(id);
        populate(self.board, &mut result);
        if zone == Zone::Library && top() {
            result.designations.insert(REVEALED_TOP.into());
        }
        if let Some((owner, partner)) = reciprocal(self.board, id)
            && result.controller == Some(owner)
            && result.characteristics.card_types.contains("Creature")
            && self
                .values
                .and_then(|values| values.get(&partner))
                .is_some_and(|other| {
                    other.controller == Some(owner)
                        && other.characteristics.card_types.contains("Creature")
                })
        {
            result.designations.insert("PAIRED".into());
        }
        Some(result)
    }
    // CR 604.7: a static ability never reads LKI.
    fn lki(&self, _: ObjectId) -> Option<ObjectView> {
        None
    }
    fn departed(&self, id: ObjectId) -> Option<ObjectView> {
        self.board.starting.and_then(|facts| facts.departed(id))
    }
    fn permanents_sacrificed_this_turn(&self) -> &[ObjectView] {
        self.board.starting.map_or(&[], |facts| facts.sacrifices())
    }
    fn permanents_entered_this_turn(&self) -> &[ObjectView] {
        self.board.entered
    }
    fn chronicle(&self) -> Option<&crate::interp::Chronicle> {
        self.board.starting.map(|facts| facts.chronicle())
    }
    fn event_log(&self) -> Option<&crate::events::EventLog> {
        self.board.starting.map(|facts| facts.turn_events())
    }
    fn cards_moved_with(&self, id: ObjectId) -> &[ObjectId] {
        self.board
            .starting
            .map_or(&[], |facts| facts.cards_moved_with(id))
    }
    fn history(&self) -> &crate::events::History {
        self.board.history
    }
    fn player_stat(&self, player: PlayerId, stat: &PlayerStat) -> Option<i64> {
        match stat {
            PlayerStat::Life => Some(self.board.game.player(player)?.life()),
            PlayerStat::Counters(kind) => Some(self.board.game.player(player)?.counter(kind)),
            PlayerStat::LibrarySize => {
                i64::try_from(self.board.zones.len(ZoneId::Library(player))).ok()
            }
            PlayerStat::HandSize => i64::try_from(self.board.zones.len(ZoneId::Hand(player))).ok(),
            PlayerStat::GraveyardSize => {
                i64::try_from(self.board.zones.len(ZoneId::Graveyard(player))).ok()
            }
            PlayerStat::UnspentMana(kind) => self
                .board
                .starting
                .map(|facts| facts.unspent_mana(player, kind.as_deref())),
            PlayerStat::CommandCasts => self.condition_fact(player, "controller.commandCasts"),
            PlayerStat::Speed => {
                let player = self.board.game.player(player)?;
                Some(match player.designation("speed") {
                    Some(crate::state::DesignationValue::Int(speed)) => *speed,
                    _ => player.counter("speed"),
                })
            }
            _ => None,
        }
    }
    fn devotion(&self, player: PlayerId, colors: &[String]) -> i64 {
        // CR 700.5. A hybrid symbol matching both colors counts only once.
        self.board
            .permanents
            .ids()
            .into_iter()
            .filter_map(|id| self.object(id))
            .filter(|v| v.controller == Some(player))
            .map(|v| {
                let symbols = v.characteristics.mana_cost.as_ref().map_or(0, |cost| {
                    cost.symbols()
                        .iter()
                        .map(ToString::to_string)
                        .filter(|symbol| {
                            colors
                                .iter()
                                .any(|color| crate::interp::symbol_has_color(symbol, color))
                        })
                        .fold(0_i64, |n, _| n.saturating_add(1))
                });
                symbols.saturating_add(crate::interp::devotion_plus(&v))
            })
            .fold(0_i64, i64::saturating_add)
    }
    fn has_max_speed(&self, player: PlayerId) -> bool {
        self.board
            .game
            .player(player)
            .is_some_and(|p| match p.designation("speed") {
                Some(crate::state::DesignationValue::Int(speed)) => *speed >= 4,
                _ => p.counter("speed") >= 4,
            })
    }
    fn condition_fact(&self, player: PlayerId, key: &str) -> Option<i64> {
        let kind = match key {
            _ if TURN_WINDOWS.contains(&key) => {
                return self.board.starting?.turn_window(player, key);
            }
            "game.dayNight" => return Some(self.board.starting?.day_night_fact()),
            "controller.startedGame" => return self.board.starting?.started_game(player),
            _ if crate::api::TURN_DEEDS.contains(&key) => {
                return self.board.starting?.noted_fact(player, key);
            }
            "controller.boons"
            | "controller.spellsCastNotFromStartingDeck"
            | "controller.startingDeckSize"
            | "controller.unlockedDoors"
            | "controller.greatestLeaderManaValue"
            | "controller.dungeonsCompleted"
            | "controller.diceRolledThisTurn"
            | "controller.energyLostThisTurn"
            | "controller.venuesVisitedThisTurn"
            | "game.playersLost" => {
                return self.board.starting?.noted_fact(player, key);
            }
            _ if crate::interp::rolled_result(key).is_some() => {
                return self.board.starting?.noted_fact(player, key);
            }
            "opponent.minCreatures" | "game.minCreatures" => {
                let mut counts: BTreeMap<PlayerId, i64> = (self.players().into_iter())
                    .filter(|p| key.starts_with("game.") || self.opponents(player, *p))
                    .map(|p| (p, 0))
                    .collect();
                for id in self.objects_in(Zone::Battlefield) {
                    if let Some(object) = self.object(id)
                        && object.characteristics.card_types.contains("Creature")
                        && let Some(n) = object.controller.and_then(|p| counts.get_mut(&p))
                    {
                        *n = n.saturating_add(1);
                    }
                }
                return Some(counts.into_values().min().unwrap_or(i64::MAX));
            }
            "controller.startingLife" => return Some(self.board.starting?.starting_life(player)),
            "game.hasMonarch" => {
                return Some(i64::from(self.players().into_iter().any(|p| {
                    self.board
                        .game
                        .player(p)
                        .is_some_and(|p| p.designation(crate::designations::MONARCH).is_some())
                })));
            }
            "opponent.totalPoison" => {
                return Some(poison_total(
                    self.board.game,
                    self.players()
                        .into_iter()
                        .filter(|p| self.opponents(player, *p)),
                ));
            }
            "opponent.maxPoison" => {
                let poison = PlayerStat::Counters("poison".into());
                return Some(
                    self.players()
                        .into_iter()
                        .filter(|p| self.opponents(player, *p))
                        .filter_map(|p| self.player_stat(p, &poison))
                        .max()
                        .unwrap_or(i64::MIN),
                );
            }
            "controller.enduringStory" => {
                return Some(i64::from(
                    self.board
                        .game
                        .player(player)?
                        .designation("EnduringStory")
                        .is_some(),
                ));
            }
            "controller.discardsThisTurn" => {
                return Some(discards(self.event_log()?, self.turn_number(), player));
            }
            "controller.commandCasts" => {
                // A fresh scenario with no command designation has zero
                // casts. A live match must read its actual command history.
                return self
                    .board
                    .starting
                    .map(|f| f.command_casts(player))
                    .or_else(|| {
                        self.board
                            .leaders
                            .is_none_or(BTreeMap::is_empty)
                            .then_some(0)
                    });
            }
            _ if key.starts_with("controller.attackedWith") => {
                return self.board.starting?.noted_fact(player, key);
            }
            _ if key.starts_with("controller.leaderColor") => {
                return leader_color_fact(key, self.board.starting?.leader_identity(player));
            }
            "controller.crimeThisTurn" => {
                return Some(i64::from(self.board.starting?.crime_this_turn(player)));
            }
            "controller.monarch"
            | "controller.initiative"
            | "controller.citysBlessing"
            | "controller.completedDungeon" => {
                let flag = key.strip_prefix("controller.")?;
                return Some(i64::from(
                    self.board.game.player(player)?.designation(flag).is_some(),
                ));
            }
            // CR 903.3b-d. A component card keeps its
            // designation through a merge. Controller comes from layer 2.
            "controller.controlsLeader" | "controller.controlsOwnLeader" => {
                let leaders = self.board.leaders?;
                let is_leader = |card: &fineprint_base::ids::CardId| {
                    leaders
                        .get(card)
                        .is_some_and(|owner| key == "controller.controlsLeader" || *owner == player)
                };
                let found = !leaders.is_empty()
                    && self.objects_in(Zone::Battlefield).into_iter().any(|id| {
                        self.object(id)
                            .is_some_and(|o| o.controller == Some(player))
                            && self.board.permanents.get(id).is_some_and(|p| {
                                if p.components.is_empty() {
                                    self.board
                                        .zones
                                        .object(id)
                                        .is_some_and(|o| is_leader(&o.card))
                                } else {
                                    p.components.iter().any(is_leader)
                                }
                            })
                    });
                return Some(i64::from(found));
            }
            "opponent.maxLands" => "Land",
            "opponent.maxCreatures" => "Creature",
            "opponent.maxArtifacts" => "Artifact",
            _ => return None,
        };
        let mut counts = BTreeMap::<PlayerId, i64>::new();
        for id in self.objects_in(Zone::Battlefield) {
            if let Some(object) = self.object(id)
                && let Some(owner) = object.controller
                && self.opponents(player, owner)
                && object.characteristics.card_types.contains(kind)
            {
                *counts.entry(owner).or_default() += 1;
            }
        }
        Some(counts.into_values().max().unwrap_or(0))
    }
    fn attached_to(&self, id: ObjectId) -> Option<Referent> {
        match self.board.permanents.attached_to(id)? {
            crate::permanent::AttachTarget::Permanent(host)
            | crate::permanent::AttachTarget::Card(host) => Some(Referent::Object(host)),
            crate::permanent::AttachTarget::Player(player) => Some(Referent::Player(player)),
        }
    }
    fn attack_target(&self, attacker: ObjectId) -> Option<Referent> {
        use crate::permanent::AttackTarget;
        match self.board.permanents.attack_target(attacker)? {
            AttackTarget::Player(p) => Some(Referent::Player(p)),
            AttackTarget::Permanent(o) => Some(Referent::Object(o)),
        }
    }
    fn blocks(&self, blocker: ObjectId, attacker: ObjectId) -> bool {
        self.board.permanents.blocks(blocker, attacker)
    }
    fn has_adventure(&self, object: ObjectId) -> bool {
        self.board.world.has_adventure(object)
    }
    fn is_double_faced(&self, object: ObjectId) -> bool {
        self.board.world.is_double_faced(object)
    }
    fn unblocked(&self, attacker: ObjectId) -> bool {
        self.board.permanents.unblocked(attacker)
    }
    fn blocked(&self, attacker: ObjectId) -> bool {
        self.board.permanents.blocked(attacker)
    }
    fn blocker_count(&self, attacker: ObjectId) -> i64 {
        self.board.permanents.blocker_count(attacker)
    }
    // CR 508.5. Only while it attacks a player or a permanent that a player controls. The protector
    // of a battle isn't known here.
    fn defending_player(&self, id: ObjectId) -> Option<PlayerId> {
        match self.attack_target(id)? {
            Referent::Player(p) => Some(p),
            Referent::Object(o) => {
                let target = self.object(o)?;
                let battle = target.characteristics.card_types.contains("Battle");
                target.controller.filter(|_| !battle)
            }
        }
    }
    // CR 607.2d. What was chosen for a permanent, unless it is face down (CR 708.2).
    fn memory(&self, id: ObjectId) -> Option<&crate::memory::Memory> {
        let face_down = |id| {
            self.board.zones.object(id).is_none_or(|o| o.face_down)
                || (self.board.permanents.get(id)).is_some_and(|p| p.status().face_down)
        };
        self.board.memories?.get(id).filter(|_| !face_down(id))
    }
    fn spells_cast_this_turn(&self) -> Vec<(PlayerId, ObjectView)> {
        self.board
            .starting
            .map_or_else(Vec::new, |facts| facts.spells_cast().to_vec())
    }
    fn creatures_died_this_turn(&self) -> Vec<ObjectView> {
        Vec::new()
    }
    fn mana_spent_to_cast(&self, _: ObjectId, _: Option<&str>) -> i64 {
        0
    }
    fn text_token_value(&self, id: ObjectId, key: &str) -> Option<String> {
        crate::memory::CHOSEN_WORDS.contains(&key).then(|| {
            self.memory(id)
                .and_then(|m| m.choice(key))
                .and_then(crate::memory::ChoiceValue::word)
                .unwrap_or_default()
                .to_owned()
        })
    }
}

// CR 613.4a, 613.5, 604.7. Only inputs already known by the start
// of layer 7. Hidden-zone counts expose cardinality and nothing else.
fn expression(
    expr: &ValueExpressionAST,
    text: &TextTokenStream,
) -> Result<ValueExpressionAST, String> {
    use ValueExpressionAST as V;
    use fineprint_dsl::expr::HistoryQuery as H;
    let resolve = |s: &ObjectSelectorAST| {
        let ObjectSelectorAST::Filter(f) = s else {
            return Err(unsupported("STATIC count selector"));
        };
        let zone = match f.zones.as_deref() {
            None | Some([Zone::Battlefield]) => Zone::Battlefield,
            Some([Zone::Graveyard]) => Zone::Graveyard,
            // Only the number shows, as the power or toughness that it makes.
            Some([Zone::Library]) => Zone::Library,
            _ => return Err(unsupported("STATIC count zone")),
        };
        // CR 109.5, 303.4. The cards of the player who controls the attached object or the source.
        // Control is settled in layer 2.
        if zone == Zone::Graveyard
            && f.count.is_none()
            && f.ordering.is_none()
            && let Some(PredicateAST::And(tests)) = f.predicate.as_deref()
            && tests
                .iter()
                .all(|p| owned_by_controller_of(p) || supported(p))
            && tests.iter().any(owned_by_controller_of)
        {
            return resolve_selector_words(s, text)
                .map(Box::new)
                .map_err(|e| unsupported(format!("STATIC count selector: {e}")));
        }
        if zone == Zone::Battlefield
            && f.count.is_none()
            && f.ordering.is_none()
            && f.predicate.as_deref().is_some_and(count_predicate)
        {
            return resolve_selector_words(s, text)
                .map(Box::new)
                .map_err(|e| unsupported(format!("STATIC count selector: {e}")));
        }
        selector(s, zone, text).map(Box::new)
    };
    Ok(match expr {
        V::Literal(_) => expr.clone(),
        // Only executed totals, without a predicate that could inspect
        // the characteristics currently being computed.
        V::History(q)
            if matches!(
                q.as_ref(),
                H::CardsDrawnThisTurn {
                    player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                } | H::LifeGainedThisTurn {
                    player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                } | H::LifeLostThisTurn {
                    player: PlayerSelectorAST::Ref(ReferenceAST::Controller)
                } | H::SpellsCastThisTurn {
                    player: None | Some(PlayerSelectorAST::Ref(ReferenceAST::Controller)),
                    condition: None
                }
            ) =>
        {
            expr.clone()
        }
        // CR 608.2i. The entries of this turn, as they were seen then.
        V::History(q)
            if matches!(q.as_ref(), H::PermanentsEnteredThisTurn { condition, turns: None, .. }
                if condition.as_ref().is_none_or(frozen_entry_test)) =>
        {
            expr.clone()
        }
        // CR 607.2d. The totals of the player chosen for the source.
        V::History(q)
            if matches!(
                q.as_ref(),
                H::CardsDrawnThisTurn { player }
                    | H::LifeGainedThisTurn { player }
                    | H::LifeLostThisTurn { player }
                    | H::SpellsCastThisTurn { player: Some(player), condition: None }
                    if chosen_player(player)
            ) =>
        {
            expr.clone()
        }
        V::Count(s) if settled_players(s) => {
            V::Count(Box::new(resolve_selector_words(s, text).map_err(|e| {
                unsupported(format!("STATIC count of players: {e}"))
            })?))
        }
        // CR 208.1. Of cards in a graveyard, once layer 7b is over (`reads_base_size`).
        V::Aggregate {
            op,
            attr:
                attr @ (fineprint_dsl::expr::AggregateAttr::Power
                | fineprint_dsl::expr::AggregateAttr::Toughness),
            color: None,
            counter_kind: None,
            selector: s,
        } if in_graveyard(s) => V::Aggregate {
            op: *op,
            attr: *attr,
            color: None,
            counter_kind: None,
            selector: resolve(s)?,
        },
        V::Count(s) if count_owner(s, Zone::Hand).is_some_and(chosen_player_ref) => V::PlayerAttr {
            reference: count_owner(s, Zone::Hand)
                .cloned()
                .unwrap_or(ReferenceAST::Controller),
            attr: PlayerAttr::HandSize,
        },
        V::Count(s) if count_owner(s, Zone::Hand).is_some_and(controller_of) => V::PlayerAttr {
            reference: count_owner(s, Zone::Hand)
                .cloned()
                .unwrap_or(ReferenceAST::Controller),
            attr: PlayerAttr::HandSize,
        },
        V::Memory(_) if fixed_number(expr) => expr.clone(),
        V::PlayerAttr {
            reference,
            attr:
                PlayerAttr::Life
                | PlayerAttr::HandSize
                | PlayerAttr::GraveyardSize
                | PlayerAttr::LibrarySize
                | PlayerAttr::Counters(_),
        } if chosen_player_ref(reference) => expr.clone(),
        V::Count(s) if matches!(count_owner(s, Zone::Hand), Some(ReferenceAST::EachOpponent)) => {
            V::Memory("opponent.handTotal".into())
        }
        V::Count(s) if matches!(count_owner(s, Zone::Hand), Some(ReferenceAST::Controller)) => {
            V::PlayerAttr {
                reference: ReferenceAST::Controller,
                attr: PlayerAttr::HandSize,
            }
        }
        // CR 607.2a. The cards exiled with the source, as a condition can count them. No layer of
        // the battlefield changes what they are.
        V::Count(s) if linked_exile(s).is_some() => V::Count(linked_cards(s, text)?),
        V::Aggregate {
            op,
            attr:
                attr @ (fineprint_dsl::expr::AggregateAttr::Power
                | fineprint_dsl::expr::AggregateAttr::Toughness
                | fineprint_dsl::expr::AggregateAttr::ManaValue),
            color: None,
            counter_kind: None,
            selector: s,
        } if linked_exile(s).is_some() => V::Aggregate {
            op: *op,
            attr: *attr,
            color: None,
            counter_kind: None,
            selector: linked_cards(s, text)?,
        },
        V::Distinct {
            attr,
            selector: s,
            largest,
        } if linked_exile(s).is_some() => V::Distinct {
            attr: *attr,
            largest: *largest,
            selector: linked_cards(s, text)?,
        },
        V::Count(s)
            if matches!(s.as_ref(),
                ObjectSelectorAST::Filter(f) if f.zones.as_deref() == Some(&[Zone::Exile])
            ) =>
        {
            if exile_facts(s) {
                return resolve_selector_words(s, text)
                    .map(|s| V::Count(Box::new(s)))
                    .map_err(|e| unsupported(format!("STATIC count selector: {e}")));
            }
            V::Count(Box::new(selector(s, Zone::Exile, text)?))
        }
        V::Count(s) => V::Count(resolve(s)?),
        V::Aggregate {
            op,
            attr:
                attr @ (fineprint_dsl::expr::AggregateAttr::ManaValue
                | fineprint_dsl::expr::AggregateAttr::ManaSymbols
                | fineprint_dsl::expr::AggregateAttr::Counters),
            color,
            counter_kind,
            selector: s,
        } => V::Aggregate {
            op: *op,
            attr: *attr,
            color: color
                .as_ref()
                .map(|word| {
                    super::resolve_word_ref(text, word)
                        .map(fineprint_dsl::expr::WordRef::Name)
                        .map_err(|e| unsupported(format!("STATIC aggregate color: {e}")))
                })
                .transpose()?,
            counter_kind: counter_kind.clone(),
            selector: resolve(s)?,
        },
        V::Distinct {
            attr:
                attr @ (DistinctAttr::CardType
                | DistinctAttr::CreatureType
                | DistinctAttr::Color
                | DistinctAttr::Name
                | DistinctAttr::ManaValue),
            selector: s,
            largest,
        } => V::Distinct {
            attr: *attr,
            largest: *largest,
            selector: resolve(s)?,
        },
        V::Math {
            op: op @ (MathOp::DivCeil | MathOp::DivFloor),
            lhs,
            rhs,
        } if matches!(rhs.as_ref(), V::Literal(n) if *n > 0) => V::Math {
            op: *op,
            lhs: Box::new(expression(lhs, text)?),
            rhs: rhs.clone(),
        },
        V::Math {
            op: op @ (MathOp::Add | MathOp::Sub | MathOp::Mul | MathOp::Min | MathOp::Max),
            lhs,
            rhs,
        } => V::Math {
            op: *op,
            lhs: Box::new(expression(lhs, text)?),
            rhs: Box::new(expression(rhs, text)?),
        },
        V::Memory(key)
            if key.starts_with("stored.")
                || key.contains(crate::memory::CHOSE)
                || key.starts_with(crate::interp::GREATEST_THIS_TURN)
                || crate::api::TURN_DEEDS.contains(&key.as_str())
                || key == crate::interp::REGENERATED
                || matches!(
                    key.as_str(),
                    "controller.partySize"
                        | "intensity"
                        | "controller.boons"
                        | "controller.spellsCastNotFromStartingDeck"
                        | "controller.unlockedDoors"
                        | "controller.greatestLeaderManaValue"
                        | "controller.diceRolledThisTurn"
                        | "controller.energyLostThisTurn"
                        | "controller.venuesVisitedThisTurn"
                        | "game.playersLost"
                        | "game.minCreatures"
                        | "opponent.minCreatures"
                        | "turn.controllerActive"
                        | "controller.startingDeckSize"
                        | "controller.opponents"
                        | "controller.dungeonsCompleted"
                        | "game.handTotal"
                        | "opponent.highestLife"
                        | "game.minLife"
                        | "game.maxLife"
                        | "opponent.largestHand"
                        | "opponent.totalPoison"
                        | "controller.basicLandTypes"
                        | "source.auras"
                        | "source.attacksThisGame"
                        | "source.equipment"
                        | "source.modified"
                        | "attachment.modified"
                        | "source.auraOrEquipment"
                        | "source.counters"
                        | "attachment.auras"
                        | "attachment.equipment"
                        | "attachment.auraOrEquipment"
                        | "attachment.counters"
                ) =>
        {
            expr.clone()
        }
        V::Attr {
            reference: ReferenceAST::SelfRef | ReferenceAST::Enchanted | ReferenceAST::Equipped,
            attr: ObjectAttr::Counters(_) | ObjectAttr::ManaValue,
        }
        | V::PlayerAttr {
            reference: ReferenceAST::Controller,
            attr:
                PlayerAttr::Life
                | PlayerAttr::HandSize
                | PlayerAttr::GraveyardSize
                | PlayerAttr::UnspentMana(_)
                | PlayerAttr::Speed
                | PlayerAttr::Counters(_),
        } => expr.clone(),
        V::PlayerAttr {
            reference: ReferenceAST::ControllerOf { of },
            attr:
                PlayerAttr::Life
                | PlayerAttr::HandSize
                | PlayerAttr::GraveyardSize
                | PlayerAttr::LibrarySize,
        } if matches!(
            of.as_ref(),
            ReferenceAST::SelfRef | ReferenceAST::Equipped | ReferenceAST::Enchanted
        ) =>
        {
            expr.clone()
        }
        V::PlayerAttr {
            reference: ReferenceAST::Controller,
            attr: PlayerAttr::Devotion(colors),
        } if colors
            .iter()
            .all(|color| matches!(color, fineprint_dsl::expr::WordRef::Name(_))) =>
        {
            expr.clone()
        }
        _ => return Err(unsupported("STATIC P/T value")),
    })
}

// A pure ownership count has no type, name or other characteristic filter.
fn count_owner(s: &ObjectSelectorAST, zone: Zone) -> Option<&ReferenceAST> {
    let ObjectSelectorAST::Filter(f) = s else {
        return None;
    };
    if f.zones.as_deref() != Some(&[zone]) || f.count.is_some() || f.ordering.is_some() {
        return None;
    }
    match f.predicate.as_deref()? {
        PredicateAST::OwnedBy {
            player: PlayerSelectorAST::Ref(owner),
        } => Some(owner),
        PredicateAST::And(tests) => match tests.as_slice() {
            [
                PredicateAST::OwnedBy {
                    player: PlayerSelectorAST::Ref(owner),
                },
                PredicateAST::IsCardOrToken,
            ] => Some(owner),
            _ => None,
        },
        _ => None,
    }
}

/// The controller of the source or of what it is attached to.
fn controller_of(reference: &ReferenceAST) -> bool {
    matches!(reference, ReferenceAST::ControllerOf { of } if matches!(
        of.as_ref(),
        ReferenceAST::SelfRef | ReferenceAST::Equipped | ReferenceAST::Enchanted
    ))
}

fn owned_by_controller_of(p: &PredicateAST) -> bool {
    matches!(p, PredicateAST::OwnedBy { player: PlayerSelectorAST::Ref(r) } if controller_of(r))
}

fn pt_expression(
    v: Option<&PtValue>,
    text: &TextTokenStream,
) -> Result<ValueExpressionAST, String> {
    match v {
        Some(PtValue::Int(n)) => Ok(ValueExpressionAST::Literal(*n)),
        // Command-zone cast history belongs to the active host. Do not
        // make it an input to unrelated off-board characteristic formulas.
        Some(PtValue::Expr(e @ ValueExpressionAST::Memory(key)))
            if key == "controller.commandCasts" =>
        {
            Ok(e.clone())
        }
        Some(PtValue::Expr(e)) => expression(e, text),
        None => Err(unsupported("STATIC P/T value")),
    }
}

/// CR 604.3, 113.6a, 613.4a. Evaluate a supported formula outside the
/// battlefield from the same frozen post-layer-6 universe used for COUNT.
/// A source without a controller uses its owner. Only ledger facts, never
/// the identities of hidden cards, can supply a history formula.
pub(crate) fn off_board_value(
    game: &GameState,
    world: &dyn ObjectWorld,
    expr: &ValueExpressionAST,
    source: ObjectId,
    view: &crate::layers::EvaluatedView<'_>,
) -> Option<i64> {
    let (zones, permanents, _) = world.layer_inputs()?;
    let card = view.get(source)?;
    // The view ends before layer 7b.
    if reads_base_size(expr) {
        return None;
    }
    // A card in hand has no public object view. SELF counters can be read
    // directly, without making that hidden zone enumerable to StaticEnv.
    fn bind_counters(expr: &mut ValueExpressionAST, world: &dyn ObjectWorld, source: ObjectId) {
        match expr {
            ValueExpressionAST::Attr {
                reference: ReferenceAST::SelfRef,
                attr: ObjectAttr::Counters(kind),
            } => {
                *expr = ValueExpressionAST::Literal(crate::interp::counters_of_kind(
                    &world.counters(source),
                    kind,
                ));
            }
            ValueExpressionAST::Math { lhs, rhs, .. } => {
                bind_counters(lhs, world, source);
                bind_counters(rhs, world, source);
            }
            _ => (),
        }
    }
    let mut expr = expression(expr, &card.characteristics.rules_text).ok()?;
    bind_counters(&mut expr, world, source);
    fn needs_ledger(expr: &ValueExpressionAST) -> bool {
        match expr {
            ValueExpressionAST::History(_) => true,
            ValueExpressionAST::Math { lhs, rhs, .. } => needs_ledger(lhs) || needs_ledger(rhs),
            _ => false,
        }
    }
    let empty = History::default();
    let history = if needs_ledger(&expr) {
        world.layer_history()?
    } else {
        &empty
    };
    let mut ctx = EvalContext::new(card.controller.or_else(|| world.owner(source))?);
    ctx.source = Some(source);
    let board = Board {
        world,
        game,
        zones,
        permanents,
        history,
        memories: world.layer_memories(),
        leaders: None,
        entered: &[],
        starting: None,
    };
    eval_value(
        &StaticEnv {
            board: &board,
            values: Some(view.states),
            whole_library: false,
        },
        &ctx,
        &expr,
    )
    .ok()
}

/// REQ-ING-008, CR 208.1, 613.4a. Why play can't work out `value` as the printed power or toughness
/// of an object with `text`, whose value would then be 0. A count over the battlefield or the
/// graveyards has its own procedure ([`crate::state::ObjectWorld::eval_value_with_view`]).
pub(crate) fn check_printed_size(
    value: &ValueExpressionAST,
    text: &TextTokenStream,
) -> Result<(), String> {
    // CR 107.2. Nobody chooses this X, so it is 0.
    if matches!(value, ValueExpressionAST::X) {
        return Ok(());
    }
    if let ValueExpressionAST::Count(s) = value
        && let ObjectSelectorAST::Filter(f) = s.as_ref()
        && matches!(
            f.zones.as_deref(),
            None | Some([Zone::Battlefield | Zone::Graveyard])
        )
        && f.count.is_none()
        && f.ordering.is_none()
    {
        return resolve_selector_words(s, text)
            .map(drop)
            .map_err(|e| unsupported(format!("printed size: {e}")));
    }
    expression(value, text).map(drop)
}

fn pt(
    board: &Board<'_>,
    ctx: &EvalContext,
    text: &TextTokenStream,
    values: Option<&CountValues>,
    v: Option<&PtValue>,
) -> Result<i64, String> {
    let expr = pt_expression(v, text)?;
    let env = StaticEnv {
        board,
        values,
        whole_library: true,
    };
    eval_value(&env, ctx, &expr).map_err(|e| unsupported(format!("STATIC P/T: {e}")))
}

fn words(m: &Modification, key: &str) -> Result<Option<BTreeSet<String>>, String> {
    m.params
        .get(key)
        .map(|value| {
            serde_json::from_value::<BTreeSet<String>>(value.clone())
                .ok()
                .filter(|set| !set.iter().any(String::is_empty))
                .ok_or_else(|| unsupported(format!("STATIC {} {key}", m.op)))
        })
        .transpose()
}

/// CR 702.148a-b, 612. Preserve surviving token identities across
/// delimiters inside literals, including spans containing rewritable words.
pub(crate) fn cleaved_text(stream: &TextTokenStream) -> Result<TextTokenStream, String> {
    use fineprint_dsl::text::TextToken;
    let mut depth = 0usize;
    let mut out = Vec::new();
    for token in stream.tokens() {
        if let TextToken::Literal { id, text } = token {
            let mut visible = String::new();
            for ch in text.chars() {
                match ch {
                    '[' => depth += 1,
                    ']' => {
                        depth = depth
                            .checked_sub(1)
                            .ok_or_else(|| unsupported("unmatched closing bracket"))?
                    }
                    _ if depth == 0 => visible.push(ch),
                    _ => {}
                }
            }
            if !visible.is_empty() {
                out.push(TextToken::Literal {
                    id: id.clone(),
                    text: visible,
                });
            }
        } else if depth == 0 {
            out.push(token.clone());
        }
    }
    if depth != 0 {
        return Err(unsupported("unmatched opening bracket"));
    }
    TextTokenStream::new(out).map_err(|e| unsupported(format!("cleave: {e:?}")))
}

/// What a modification or a group leaves open in the definition and only play knows. Everything
/// else is decided by the same code in play and at registration (REQ-ING-007, REQ-ING-008).
trait Known {
    fn linked_activations(
        &self,
        _link: &str,
        _ty: Option<&str>,
        _triggered: bool,
    ) -> Result<Vec<LayerModification>, String> {
        Ok(vec![])
    }
    fn grave_activations(
        &self,
        _filter: &ObjectSelectorAST,
    ) -> Result<Vec<LayerModification>, String> {
        Ok(Vec::new())
    }

    /// The activated abilities of the permanents that `filter` picks, or of the revealed top card
    /// of the library.
    fn donated_activations(
        &self,
        _filter: &ObjectSelectorAST,
        _triggered: bool,
    ) -> Result<Vec<LayerModification>, String> {
        Ok(Vec::new())
    }

    /// The objects that a `GAIN_KEYWORDS` reads, with their abilities.
    fn keyword_donors(&self, _from: &Donors) -> Result<Vec<(ObjectId, Vec<AbilityAST>)>, String> {
        Ok(Vec::new())
    }

    /// The last card of this type that the source exiled by `link` and that is still there.
    fn last_linked(&self, _link: &str, _ty: &str) -> Option<ObjectView> {
        None
    }

    /// The top card of the controller's library, if everybody sees it.
    fn shown_top(&self) -> Option<crate::objects::Characteristics> {
        None
    }

    fn attached_members(&self, _filter: &ObjectSelectorAST) -> Result<BTreeSet<ObjectId>, String> {
        Ok(BTreeSet::new())
    }
    fn source(&self) -> Option<ObjectId> {
        None
    }
    /// `m` for every permanent, as evaluated so far ([`for_affected`]).
    fn by_permanent(&self, _m: &Modification) -> Result<Vec<(ObjectId, Modification)>, String> {
        Ok(Vec::new())
    }
    fn entry_choice(&self, _key: &str) -> Option<&crate::memory::ChoiceValue> {
        None
    }
    /// The names of the cards the match knows whose face fits `filter`.
    fn card_names(&self, _filter: &PredicateAST) -> BTreeSet<String> {
        BTreeSet::new()
    }

    /// The power or toughness `value`.
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String>;
    /// The power or toughness `value` of `object`, which `AFFECTED` names there.
    fn number_of(&self, value: Option<&PtValue>, _object: ObjectId) -> Result<i64, String> {
        self.number(value)
    }
    /// The player that a SET_CONTROLLER names, if there is one now.
    fn named_controller(&self, _player: &PlayerSelectorAST) -> Option<PlayerId> {
        None
    }
    /// The rules text without its bracketed parts (CR 702.148b).
    fn unbracketed(&self) -> Result<TextTokenStream, String>;
    /// The members of an `ADD_KEYWORD` with the words chosen for the source put into a protection
    /// (CR 702.16a). Without a choice the protection is from nothing.
    fn settled_words(
        &self,
        members: &BTreeMap<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        Ok(members.clone())
    }
    /// The selector of an effect of a static ability, with the words of the text put in.
    fn selector(
        &self,
        selector: &ObjectSelectorAST,
        zone: Zone,
    ) -> Result<ObjectSelectorAST, String>;
}

/// Whose keyword abilities a `GAIN_KEYWORDS` copies.
enum Donors {
    /// The cards that the source exiled by this link, or that were used to craft it.
    Linked(String),
    /// Those of them that have this card type.
    LinkedOfType(String, String),
    /// Permanents, cards in graveyards, or face-up cards in exile.
    Among(ObjectSelectorAST),
}

/// Play: the values come from the board and from the text of the source.
struct Live<'a> {
    board: &'a Board<'a>,
    ctx: &'a EvalContext,
    text: &'a TextTokenStream,
    values: Option<&'a CountValues>,
}

/// The activated abilities among `abilities`, of the object `id`, as additions to another object.
pub(crate) fn collect_activations(
    id: ObjectId,
    abilities: &[AbilityAST],
    out: &mut Vec<LayerModification>,
) {
    collect_abilities(id, abilities, false, out);
}

/// [`collect_activations`], with `triggered` also the triggered abilities.
fn collect_abilities(
    id: ObjectId,
    abilities: &[AbilityAST],
    triggered: bool,
    out: &mut Vec<LayerModification>,
) {
    for ability in abilities {
        let expanded = match ability {
            AbilityAST::Activated(_) => vec![ability.clone()],
            AbilityAST::Triggered(_) if triggered => vec![ability.clone()],
            AbilityAST::Keyword(k) => crate::keywords::ALL_KEYWORDS
                .expand(k)
                .map(|e| e.abilities)
                .unwrap_or_default(),
            _ => continue,
        };
        for mut a in expanded {
            let base = match &mut a {
                AbilityAST::Activated(a) => &mut a.base,
                AbilityAST::Triggered(t) if triggered => &mut t.base,
                _ => continue,
            };
            // An acquired basic land ability isn't intrinsic to
            // this permanent. Keep donor identities distinct.
            base.ability_id = format!("acquired.{}.{}", id.get(), base.ability_id);
            out.push(LayerModification::AddAbility(a));
        }
    }
}

/// CR 113.10, 201.5b. What gives the activated abilities of the object `id` to another one.
pub(crate) fn activations_of(id: ObjectId, abilities: &[AbilityAST]) -> Vec<LayerModification> {
    let mut out = Vec::new();
    collect_activations(id, abilities, &mut out);
    out
}

/// Whether `sel` is the object that was chosen for the source (`REMEMBERED`, `chosenObject`).
fn is_chosen_object(sel: &ObjectSelectorAST) -> bool {
    matches!(sel, ObjectSelectorAST::Ref(ReferenceAST::Remembered { key }) if key == "chosenObject")
}

/// CR 612.1, 613.1c. The characteristics `of` the object `id` with the words that resolved
/// effects have changed in its text and the text box that one gave it, or `None` if there is no
/// such effect.
pub(crate) fn reworded(
    game: &GameState,
    id: ObjectId,
    of: &crate::objects::Characteristics,
) -> Option<crate::objects::Characteristics> {
    let mut changes: Vec<_> = game
        .effects()
        .iter()
        .filter_map(|(_, e)| match (&e.modification, &e.affected) {
            (
                change @ (LayerModification::RewriteText { .. }
                | LayerModification::SetTextBox { .. }),
                Affected::Objects(ids),
            ) if ids.contains(&id) => Some((e.timestamp, change)),
            _ => None,
        })
        .collect();
    if changes.is_empty() {
        return None;
    }
    changes.sort_by_key(|(timestamp, _)| *timestamp);
    let mut new = of.clone();
    for (_, change) in changes {
        match change {
            LayerModification::RewriteText { category, from, to } => {
                for ability in &mut new.abilities {
                    let words = (*category, from.as_str(), to.as_str());
                    super::text::reword_ability(ability, words);
                }
                if let Ok(text) =
                    super::text::rewrite_text_words(&new.rules_text, *category, from, to)
                {
                    new.rules_text = text;
                }
            }
            LayerModification::SetTextBox {
                rules_text,
                abilities,
            } => {
                new.rules_text = rules_text.clone();
                new.abilities.clone_from(abilities);
            }
            _ => {}
        }
    }
    Some(new)
}

impl Known for Live<'_> {
    // CR 400.7, 406.3 and 607.2a. Read only the public objects
    // successfully exiled by this specific source incarnation.
    fn linked_activations(
        &self,
        link: &str,
        ty: Option<&str>,
        triggered: bool,
    ) -> Result<Vec<LayerModification>, String> {
        let mut out = Vec::new();
        let (Some(host), Some(source)) = (self.board.starting, self.ctx.source) else {
            return Ok(out);
        };
        for id in host.linked_exiles(source, link) {
            let Some(base) = self.board.world.base(id) else {
                continue;
            };
            if ty.is_none_or(|name| base.characteristics.card_types.contains(name)) {
                collect_abilities(id, &base.characteristics.abilities, triggered, &mut out);
            }
        }
        Ok(out)
    }

    // CR 113.10, 201.5b, 613.1f. Read the cards after their
    // graveyard abilities may have been removed. Only activated
    // abilities move across. SELF now means the receiving permanent.
    fn grave_activations(
        &self,
        filter: &ObjectSelectorAST,
    ) -> Result<Vec<LayerModification>, String> {
        let Some(values) = self.values else {
            return Ok(vec![]);
        };
        let env = StaticEnv {
            board: self.board,
            values: Some(values),
            whole_library: false,
        };
        let filter = selector(filter, Zone::Graveyard, self.text)?;
        let ids = crate::interp::select_objects(&env, self.ctx, &filter)
            .map_err(|e| unsupported(format!("STATIC graveyard activations: {e}")))?;
        let mut out = Vec::new();
        for id in ids.items {
            let Some(value) = values.get(&id) else {
                continue;
            };
            collect_activations(id, &value.characteristics.abilities, &mut out);
        }
        Ok(out)
    }

    // CR 113.10, 201.5b, 613.1f. As above, from permanents or from the top card of a library that
    // is played with revealed. An ability that a donor has from such an effect isn't passed on, so
    // two of them don't feed each other.
    fn donated_activations(
        &self,
        filter: &ObjectSelectorAST,
        triggered: bool,
    ) -> Result<Vec<LayerModification>, String> {
        // CR 406.3, 607.2d. A card that was chosen, while it is face up in exile.
        if is_chosen_object(filter) {
            let mut out = Vec::new();
            if let Some(crate::memory::ChoiceValue::Object(id)) = self.entry_choice("chosenObject")
                && self
                    .board
                    .zones
                    .object(*id)
                    .is_some_and(|o| o.zone.kind() == ZoneKind::Exile && !o.face_down)
                && let Some(base) = self.board.world.base(*id)
            {
                collect_abilities(*id, &base.characteristics.abilities, triggered, &mut out);
            }
            return Ok(out);
        }
        let (Some(values), ObjectSelectorAST::Filter(f)) = (self.values, filter) else {
            return Ok(vec![]);
        };
        let env = StaticEnv {
            board: self.board,
            values: Some(values),
            whole_library: false,
        };
        let wrong = |e| unsupported(format!("STATIC activations: {e}"));
        let mut out = Vec::new();
        if f.zones.as_deref() == Some(&[Zone::Library]) {
            let top = self
                .board
                .starting
                .and_then(|facts| facts.revealed_top(self.ctx.controller));
            let Some((id, base)) = top.and_then(|id| Some((id, self.board.world.base(id)?))) else {
                return Ok(out);
            };
            let abilities = base.characteristics.abilities.clone();
            let mut view =
                ObjectView::new(id, Zone::Library, self.ctx.controller, base.characteristics);
            view.mana_value = view
                .characteristics
                .mana_value(crate::objects::ManaValueContext::OffStack);
            let fits = match f.predicate.as_deref() {
                None => true,
                Some(p) => {
                    let p = super::resolve_predicate_words(p, self.text)
                        .map_err(|e| unsupported(format!("STATIC activations: {e}")))?;
                    eval_predicate_object(&env, self.ctx, &p, &view).map_err(wrong)?
                }
            };
            if fits {
                collect_activations(id, &abilities, &mut out);
            }
            return Ok(out);
        }
        let filter = resolve_selector_words(filter, self.text)
            .map_err(|e| unsupported(format!("STATIC activations: {e}")))?;
        let ids = crate::interp::select_objects(&env, self.ctx, &filter).map_err(wrong)?;
        if f.zones.as_deref() == Some(&[Zone::Exile]) {
            for id in ids.items {
                // CR 406.3. A card that is exiled face down has no abilities to give.
                if self.board.zones.object(id).is_none_or(|o| o.face_down) {
                    continue;
                }
                if let Some(base) = self.board.world.base(id) {
                    collect_abilities(id, &base.characteristics.abilities, triggered, &mut out);
                }
            }
            return Ok(out);
        }
        for id in ids.items {
            let Some(value) = values.get(&id).filter(|_| Some(id) != self.ctx.source) else {
                continue;
            };
            let own: Vec<AbilityAST> = value
                .characteristics
                .abilities
                .iter()
                .filter(|a| !a.base().ability_id.starts_with("acquired."))
                .cloned()
                .collect();
            collect_activations(id, &own, &mut out);
        }
        Ok(out)
    }

    fn keyword_donors(&self, from: &Donors) -> Result<Vec<(ObjectId, Vec<AbilityAST>)>, String> {
        let mut out = Vec::new();
        match from {
            // CR 406.3, 607.2a. `linked_exiles` leaves out what is face down.
            Donors::Linked(link) | Donors::LinkedOfType(link, _) => {
                let ty = match from {
                    Donors::LinkedOfType(_, ty) => Some(ty),
                    _ => None,
                };
                let (Some(host), Some(source)) = (self.board.starting, self.ctx.source) else {
                    return Ok(out);
                };
                for id in host.linked_exiles(source, link) {
                    if let Some(base) = self.board.world.base(id)
                        && ty.is_none_or(|ty| base.characteristics.card_types.contains(ty))
                    {
                        out.push((id, base.characteristics.abilities));
                    }
                }
            }
            Donors::Among(filter) => {
                let Some(values) = self.values else {
                    return Ok(out);
                };
                let env = StaticEnv {
                    board: self.board,
                    values: Some(values),
                    whole_library: false,
                };
                let filter = resolve_selector_words(filter, self.text)
                    .map_err(|e| unsupported(format!("STATIC keywords: {e}")))?;
                let ids = crate::interp::select_objects(&env, self.ctx, &filter)
                    .map_err(|e| unsupported(format!("STATIC keywords: {e}")))?;
                for id in ids.items {
                    if let Some(value) = values.get(&id) {
                        out.push((id, value.characteristics.abilities.clone()));
                    } else if crate::interp::InterpEnv::object(&env, id)
                        .is_some_and(|v| v.zone != Zone::Exile || !v.face_down)
                        && let Some(base) = self.board.world.base(id)
                    {
                        // CR 406.3. A face-up card in exile has its own abilities.
                        out.push((id, base.characteristics.abilities));
                    }
                }
            }
        }
        Ok(out)
    }

    fn last_linked(&self, link: &str, ty: &str) -> Option<ObjectView> {
        let env = StaticEnv {
            board: self.board,
            values: self.values,
            whole_library: false,
        };
        // CR 400.7. A card that is exiled later is a newer object.
        let ids = self.board.starting?.linked_exiles(self.ctx.source?, link);
        let views = ids.into_iter().rev().filter_map(|id| env.object(id));
        let mut views = views.filter(|v| v.characteristics.card_types.contains(ty));
        views.next()
    }

    fn shown_top(&self) -> Option<crate::objects::Characteristics> {
        let top = self.board.starting?.revealed_top(self.ctx.controller)?;
        Some(self.board.world.base(top)?.characteristics)
    }

    fn attached_members(&self, filter: &ObjectSelectorAST) -> Result<BTreeSet<ObjectId>, String> {
        if self.values.is_none() {
            return Ok(BTreeSet::new());
        }
        let env = StaticEnv {
            board: self.board,
            values: self.values,
            whole_library: false,
        };
        crate::interp::select_objects(&env, self.ctx, filter)
            .map(|resolved| resolved.items.into_iter().collect())
            .map_err(|e| unsupported(format!("STATIC attachment filter: {e}")))
    }
    fn source(&self) -> Option<ObjectId> {
        self.ctx.source
    }
    fn by_permanent(&self, m: &Modification) -> Result<Vec<(ObjectId, Modification)>, String> {
        let env = StaticEnv {
            board: self.board,
            values: self.values,
            whole_library: false,
        };
        self.board
            .permanents
            .ids()
            .into_iter()
            .filter_map(|id| env.object(id))
            .map(|o| Ok((o.id, for_affected(m, Some((&env, &o)))?)))
            .collect()
    }
    fn card_names(&self, filter: &PredicateAST) -> BTreeSet<String> {
        (self.board.starting).map_or_else(BTreeSet::new, |host| host.card_names(filter))
    }
    fn entry_choice(&self, key: &str) -> Option<&crate::memory::ChoiceValue> {
        let source = self.ctx.source?;
        let object = self.board.zones.object(source)?;
        if object.face_down || self.board.permanents.get(source)?.status().face_down {
            return None;
        }
        self.board.memories?.get(source)?.choice(key)
    }

    fn number(&self, value: Option<&PtValue>) -> Result<i64, String> {
        pt(self.board, self.ctx, self.text, self.values, value)
    }
    fn number_of(&self, value: Option<&PtValue>, object: ObjectId) -> Result<i64, String> {
        let mut own = self.ctx.clone();
        own.bindings.insert(
            crate::interp::AFFECTED_PLAYER.into(),
            vec![Referent::Object(object)],
        );
        pt(self.board, &own, self.text, self.values, value)
    }
    fn named_controller(&self, player: &PlayerSelectorAST) -> Option<PlayerId> {
        let env = StaticEnv {
            board: self.board,
            values: self.values,
            whole_library: false,
        };
        let named = crate::interp::resolve_players(&env, self.ctx, player).ok()?;
        named.items.first().copied()
    }
    fn unbracketed(&self) -> Result<TextTokenStream, String> {
        cleaved_text(self.text)
    }
    fn settled_words(
        &self,
        members: &BTreeMap<String, serde_json::Value>,
    ) -> Result<BTreeMap<String, serde_json::Value>, String> {
        let mut members = members.clone();
        if members.get("keyword").is_some_and(|k| k == "PROTECTION")
            && let Some(params) = members.get_mut("params")
        {
            self.settle_noted(params);
            settle_words(params, self.text);
            if let Some(id) = self.ctx.source {
                pin_grantor(params, id);
            }
        }
        Ok(members)
    }
    fn selector(&self, sel: &ObjectSelectorAST, zone: Zone) -> Result<ObjectSelectorAST, String> {
        selector(sel, zone, self.text)
    }
}

/// Registration: there is no board and no object, so what they decide is taken to work. Only a
/// power or toughness that the definition doesn't state is missing in play too.
struct Definition;

impl Known for Definition {
    fn number(&self, value: Option<&PtValue>) -> Result<i64, String> {
        value
            .map(|_| 0)
            .ok_or_else(|| "no power or toughness".into())
    }
    fn unbracketed(&self) -> Result<TextTokenStream, String> {
        Ok(TextTokenStream::default())
    }
    fn selector(&self, sel: &ObjectSelectorAST, _zone: Zone) -> Result<ObjectSelectorAST, String> {
        Ok(sel.clone())
    }
}

/// CR 613.1f. The single grants that an `ADD_ABILITIES` stands for, or `None` for any other
/// operation. Static abilities, resolved effects and the check at registration all split it here.
pub(crate) fn split_grants(
    part: &CharacteristicEffect,
) -> Result<Option<Vec<CharacteristicEffect>>, String> {
    if part.modification.op != "ADD_ABILITIES" {
        return Ok(None);
    }
    let params = &part.modification.params;
    let items = params
        .get("abilities")
        .and_then(|v| v.as_array())
        .filter(|v| !v.is_empty() && params.len() == 1)
        .ok_or_else(|| unsupported("STATIC modification ADD_ABILITIES"))?;
    let single = |ability: &serde_json::Value| {
        let mut one = CharacteristicEffect {
            layer: part.layer,
            affected: part.affected.clone(),
            modification: Modification::new("ADD_ABILITY"),
            is_cda: part.is_cda,
        };
        let params = &mut one.modification.params;
        params.insert("ability".into(), ability.clone());
        one
    };
    Ok(Some(items.iter().map(single).collect()))
}

/// The layer modifications of `part`, which share one timestamp (CR 613.7a).
fn compile_parts(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<Vec<LayerModification>, String> {
    let m = &part.modification;
    if m.op == "GAIN_LINKED_ACTIVATIONS" {
        let invalid = || unsupported("STATIC linked activation source");
        let link = m
            .params
            .get("linkId")
            .and_then(|v| v.as_str())
            .filter(|v| v.starts_with("action.linked.exiled."))
            .ok_or_else(invalid)?;
        let ty = m.params.get("cardType").and_then(|v| v.as_str());
        let triggered = m.params.get("andTriggered");
        let only_triggered = m.params.get("onlyTriggered");
        let once = m.params.get("oncePerTurn");
        let extras = [
            ty.is_some(),
            triggered.is_some(),
            once.is_some(),
            only_triggered.is_some(),
        ];
        if m.params.len() != 1 + extras.iter().filter(|x| **x).count()
            || triggered.is_some_and(|v| v != true)
            || once.is_some_and(|v| v != true)
            || only_triggered.is_some_and(|v| v != true)
            || only_triggered.is_some() && (triggered.is_some() || once.is_some())
            || m.power.is_some()
            || m.toughness.is_some()
            || part.layer != Layer::L6
            || part.is_cda == Some(true)
            || ty.is_some_and(|card_type| !matches!(card_type, "Artifact" | "Land" | "Creature"))
        {
            return Err(invalid());
        }
        let both = triggered.or(only_triggered).is_some();
        let mut gained = known.linked_activations(link, ty, both)?;
        if only_triggered.is_some() {
            gained.retain(|one| {
                matches!(one, LayerModification::AddAbility(AbilityAST::Triggered(_)))
            });
        }
        // CR 602.5b. "Only once each turn", beside a limit of its own.
        for change in gained.iter_mut().filter(|_| once.is_some()) {
            if let LayerModification::AddAbility(AbilityAST::Activated(a)) = change {
                a.limits
                    .get_or_insert_default()
                    .push(fineprint_dsl::ability::ActivationLimit {
                        group: None,
                        per_turn: Some(1),
                        per_game: None,
                    });
            }
        }
        return Ok(gained);
    }
    if m.op == "GAIN_GRAVEYARD_ACTIVATIONS" {
        let invalid = || unsupported("STATIC graveyard activation selector");
        let filter: ObjectSelectorAST =
            serde_json::from_value(m.params.get("cards").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        if m.params.len() != 1
            || m.power.is_some()
            || m.toughness.is_some()
            || part.layer != Layer::L6
            || part.is_cda == Some(true)
            || !gate_selector(&filter)
            || !matches!(&filter,ObjectSelectorAST::Filter(f) if f.zones.as_deref()==Some(&[Zone::Graveyard]))
        {
            return Err(invalid());
        }
        return known.grave_activations(&filter);
    }
    if m.op == "GAIN_ACTIVATIONS" {
        let invalid = || unsupported("STATIC activation selector");
        let filter: ObjectSelectorAST =
            serde_json::from_value(m.params.get("cards").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        let once = m.params.get("oncePerTurn");
        let no_mana = m.params.get("exceptManaAbilities");
        let loyalty = m.params.get("onlyLoyalty");
        let triggered = m.params.get("andTriggered");
        let more = [once, no_mana, loyalty, triggered];
        // Only a card in exile gives its triggered abilities, all of them.
        let exiled = is_chosen_object(&filter)
            || matches!(&filter, ObjectSelectorAST::Filter(f)
                if f.zones.as_deref() == Some(&[Zone::Exile]));
        if m.params.len() != 1 + more.iter().flatten().count()
            || more
                .into_iter()
                .flatten()
                .any(|v| *v != serde_json::Value::Bool(true))
            || m.power.is_some()
            || m.toughness.is_some()
            || part.layer != Layer::L6
            || part.is_cda == Some(true)
            || !donor_selector(&filter)
            || triggered.is_some() && (!exiled || loyalty.is_some() || once.is_some())
        {
            return Err(invalid());
        }
        let mut given = known.donated_activations(&filter, triggered.is_some())?;
        if no_mana.is_some() {
            given.retain(|one| {
                !matches!(one, LayerModification::AddAbility(a)
                    if a.base().is_mana_ability == Some(true))
            });
        }
        // CR 606.3.
        if loyalty.is_some() {
            given.retain(|one| {
                matches!(one, LayerModification::AddAbility(AbilityAST::Activated(a))
                    if a.is_loyalty == Some(true))
            });
        }
        // CR 602.5b. The limit is one of each ability that is gained.
        if once.is_some() {
            for one in &mut given {
                if let LayerModification::AddAbility(AbilityAST::Activated(a)) = one {
                    a.limits.get_or_insert_default().push(
                        fineprint_dsl::ability::ActivationLimit {
                            group: None,
                            per_turn: Some(1),
                            per_game: None,
                        },
                    );
                }
            }
        }
        return Ok(given);
    }
    if m.op == GAIN_KEYWORDS {
        return gained_keywords(known, part);
    }
    if matches!(m.op.as_str(), LINKED_SIZE | LINKED_TYPES) {
        return like_linked_card(known, part);
    }
    if m.op == BECOME_COPY || m.op == HAS_FULL_TEXT {
        // Play installs these before everything else (`install_copies`).
        CopyOf::read(part)?;
        return Ok(Vec::new());
    }
    if m.op == SET_CONTROLLER {
        let invalid = || unsupported("STATIC SET_CONTROLLER needs a DESIGNATED_PLAYER");
        let player: PlayerSelectorAST =
            serde_json::from_value(m.params.get("player").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        if m.params.len() != 1
            || m.power.is_some()
            || m.toughness.is_some()
            || part.layer != Layer::L2
            || part.is_cda == Some(true)
            || !matches!(
                player,
                PlayerSelectorAST::Ref(ReferenceAST::DesignatedPlayer { .. })
            )
        {
            return Err(invalid());
        }
        // CR 613.1b. Nobody has the designation, so nothing changes.
        return Ok(known
            .named_controller(&player)
            .map(LayerModification::SetController)
            .into_iter()
            .collect());
    }
    match split_grants(part)? {
        None => compile_with(known, part).map(|one| vec![one]),
        Some(grants) => grants
            .iter()
            .map(|one| compile_with(known, one))
            .collect::<Result<_, _>>()
            .map_err(|why| format!("ADD_ABILITIES: {why}")),
    }
}

/// The operation of layer 6 that copies keyword abilities, their parameters included.
const GAIN_KEYWORDS: &str = "GAIN_KEYWORDS";
/// The operation of layer 7b that sets the size to that of the last card exiled by a link.
const LINKED_SIZE: &str = "SET_SIZE_OF_LINKED";
/// The operation of layer 4 that sets the creature types to those of the last card exiled by a link.
const LINKED_TYPES: &str = "SET_CREATURE_TYPES_OF_LINKED";
/// The operation of layer 1a that makes a permanent a copy of the chosen object.
const BECOME_COPY: &str = "BECOME_COPY";
/// The operation of layer 3 that gives the source the full text of the top card of a graveyard.
const HAS_FULL_TEXT: &str = "HAS_FULL_TEXT";

/// Whether the operation stands for as many changes as the board has objects for it, also none.
fn reads_other_cards(op: &str) -> bool {
    matches!(
        op,
        GAIN_KEYWORDS | LINKED_SIZE | LINKED_TYPES | BECOME_COPY | HAS_FULL_TEXT
    )
}

/// CR 113.10, 613.1f, 702.11, 702.16. Every keyword ability of the donors that is one of the listed
/// keywords, once. Hexproof and protection keep the qualities that they are from.
fn gained_keywords(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<Vec<LayerModification>, String> {
    let m = &part.modification;
    let invalid = || unsupported("STATIC GAIN_KEYWORDS");
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
    let ty = m.params.get("cardType");
    let from = match (m.params.get("linkId"), m.params.get("cards")) {
        (Some(link), None) => {
            let link = link
                .as_str()
                .filter(|l| !l.trim().is_empty())
                .ok_or_else(invalid)?
                .to_owned();
            match ty {
                None => Donors::Linked(link),
                Some(ty) => {
                    let known = |t: &&str| vocab.card_types.iter().any(|one| one == t);
                    let ty = ty.as_str().filter(known).ok_or_else(invalid)?;
                    Donors::LinkedOfType(link, ty.to_owned())
                }
            }
        }
        (None, Some(_)) if ty.is_some() => return Err(invalid()),
        (None, Some(cards)) => {
            let cards = serde_json::from_value(cards.clone()).map_err(|_| invalid())?;
            let permanents = matches!(&cards, ObjectSelectorAST::Filter(f)
                if matches!(f.zones.as_deref(), Some([Zone::Battlefield | Zone::Graveyard])))
                && gate_selector(&cards);
            if !permanents && !exile_facts(&cards) {
                return Err(invalid());
            }
            Donors::Among(cards)
        }
        _ => return Err(invalid()),
    };
    let names = words(m, "keywords")?.ok_or_else(invalid)?;
    let known_name = |name: &String| vocab.keyword_abilities.iter().any(|k| k.id == *name);
    let colors_only = m.params.get("onlyFromColors");
    if names.is_empty()
        || !names.iter().all(known_name)
        || colors_only.is_some_and(|v| v != true)
        || m.params.len() != 2 + usize::from(colors_only.is_some()) + usize::from(ty.is_some())
        || m.power.is_some()
        || m.toughness.is_some()
        || part.layer != Layer::L6
        || part.is_cda == Some(true)
    {
        return Err(invalid());
    }
    let of_color = |quality: &serde_json::Value| {
        quality.get("pred").is_some_and(|p| p == "HAS_COLOR")
            || quality
                .get("predicate")
                .and_then(|p| p.get("pred"))
                .is_some_and(|p| p == "HAS_COLOR")
    };
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    for (id, abilities) in known.keyword_donors(&from)? {
        for ability in abilities {
            let AbilityAST::Keyword(mut k) = ability else {
                continue;
            };
            if !names.contains(&k.keyword) || k.base.ability_id.starts_with("acquired.") {
                continue;
            }
            if colors_only.is_some() && k.keyword == "PROTECTION" {
                let from = k.params.as_ref().and_then(|p| p.get("from"));
                let from = from.and_then(|v| v.as_array());
                if !from.is_some_and(|list| !list.is_empty() && list.iter().all(of_color)) {
                    continue;
                }
            }
            let same = (k.keyword.clone(), k.params.clone());
            if seen.contains(&same) {
                continue;
            }
            seen.push(same);
            k.base.ability_id = format!("acquired.{}.{}", id.get(), k.base.ability_id);
            out.push(LayerModification::AddAbility(AbilityAST::Keyword(k)));
        }
    }
    Ok(out)
}

/// CR 607.2a, 613.1d, 613.4b. The size or the creature types of the last card that the source
/// exiled by a link. Without such a card nothing changes.
fn like_linked_card(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<Vec<LayerModification>, String> {
    let m = &part.modification;
    let invalid = || unsupported(format!("STATIC {}", m.op));
    let word = |key: &str| m.params.get(key).and_then(|v| v.as_str());
    let link = word("linkId")
        .filter(|l| l.starts_with("action.linked.exiled."))
        .ok_or_else(invalid)?;
    let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
    let ty = word("cardType")
        .filter(|ty| vocab.card_types.iter().any(|t| t == ty))
        .ok_or_else(invalid)?;
    let types = m.op == LINKED_TYPES;
    let keep = words(m, "keep")?;
    if m.params.len() != 2 + usize::from(keep.is_some())
        || keep.is_some() && !types
        || keep
            .iter()
            .flatten()
            .any(|name| !vocab.is_subtype_of("Creature", name))
        || m.power.is_some()
        || m.toughness.is_some()
        || part.layer != (if types { Layer::L4 } else { Layer::L7b })
        || part.is_cda == Some(true)
    {
        return Err(invalid());
    }
    let Some(card) = known.last_linked(link, ty) else {
        return Ok(Vec::new());
    };
    if !types {
        return Ok(vec![LayerModification::SetPt {
            power: Some(card.power.unwrap_or(0)),
            toughness: Some(card.toughness.unwrap_or(0)),
        }]);
    }
    let subtypes: BTreeSet<String> = card
        .characteristics
        .subtypes
        .into_iter()
        .filter(|name| vocab.is_subtype_of("Creature", name))
        .chain(keep.into_iter().flatten())
        .collect();
    let gone = vocab
        .subtypes_of("Creature")
        .filter(|name| !subtypes.contains(*name))
        .map(str::to_owned)
        .collect();
    Ok(vec![
        LayerModification::RemoveSubtypes(gone),
        LayerModification::AddTypes {
            supertypes: BTreeSet::new(),
            card_types: BTreeSet::new(),
            subtypes,
        },
    ])
}

/// What a `BECOME_COPY` or a `HAS_FULL_TEXT` says.
struct CopyOf {
    /// The changed permanent: the source, or what it is attached to.
    affected: ReferenceAST,
    /// `HAS_FULL_TEXT`: the abilities that the source has beside those of the card, and the card
    /// type that the card must have. `None` for a copy.
    text: Option<(Vec<AbilityAST>, String)>,
}

impl CopyOf {
    fn read(part: &CharacteristicEffect) -> Result<Self, String> {
        let m = &part.modification;
        let invalid = || unsupported(format!("STATIC {}", m.op));
        let DslAffected::Selector(ObjectSelectorAST::Ref(affected)) = &part.affected else {
            return Err(invalid());
        };
        if m.power.is_some() || m.toughness.is_some() || part.is_cda == Some(true) {
            return Err(invalid());
        }
        let text = if m.op == BECOME_COPY {
            let of = m.params.get("of").ok_or_else(invalid)?;
            let of: ObjectSelectorAST =
                serde_json::from_value(of.clone()).map_err(|_| invalid())?;
            if !is_chosen_object(&of)
                || m.params.len() != 1
                || part.layer != Layer::L1a
                || !matches!(
                    affected,
                    ReferenceAST::SelfRef | ReferenceAST::Enchanted | ReferenceAST::Equipped
                )
            {
                return Err(invalid());
            }
            None
        } else {
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            let ty = m.params.get("cardType").and_then(|v| v.as_str());
            let ty = ty
                .filter(|ty| vocab.card_types.iter().any(|t| t == ty))
                .ok_or_else(invalid)?;
            let also: Vec<AbilityAST> = match m.params.get("abilities") {
                Some(list) => serde_json::from_value(list.clone()).map_err(|_| invalid())?,
                None => vec![],
            };
            // An ability of the added text that is static would need an install of its own.
            if m.params.get("of").is_none_or(|v| v != "GRAVEYARD_TOP")
                || m.params.len() != 2 + usize::from(m.params.contains_key("abilities"))
                || also.iter().any(|a| static_of(a).is_some())
                || part.layer != Layer::L3
                || *affected != ReferenceAST::SelfRef
            {
                return Err(invalid());
            }
            Some((also, ty.to_owned()))
        };
        Ok(CopyOf {
            affected: affected.clone(),
            text,
        })
    }

    /// The only effect of `a`, if it is one of these.
    fn of(a: &StaticAbilityAST) -> Option<&CharacteristicEffect> {
        match a.effects.as_slice() {
            [StaticEffect::Char(c)]
                if matches!(c.modification.op.as_str(), BECOME_COPY | HAS_FULL_TEXT) =>
            {
                Some(c)
            }
            _ => None,
        }
    }
}

/// CR 611.3a, 613.2a, 707.2. Installs the static copies and full texts, which decide what the other
/// static abilities of the board are. The abilities are read from the copiable values without them.
fn install_copies(
    board: &Board<'_>,
    game: &mut GameState,
    skipped: &mut Skipped,
) -> Result<(), String> {
    let mut plans = Vec::new();
    {
        let before = &*game;
        let env = GameEnvironment::new(before, board.world);
        for source in board.permanents.ids() {
            let Some(permanent) = board.permanents.get(source) else {
                continue;
            };
            if permanent.status().phased_out || permanent.status().face_down {
                continue;
            }
            let Some(base) = board.world.base(source) else {
                continue;
            };
            let chars = if layer_one_changes(before) {
                match super::copiable_values(before.effects(), &env, source) {
                    Ok(values) => values.characteristics,
                    Err(_) => continue,
                }
            } else {
                base.characteristics
            };
            for ability in &chars.abilities {
                let Some(a) = static_of(ability) else {
                    continue;
                };
                let Some(part) = CopyOf::of(&a) else {
                    continue;
                };
                let plan = match CopyOf::read(part) {
                    Ok(plan) if a.base.condition.is_none() && a.base.functions_in.is_none() => plan,
                    Ok(_) => {
                        let why = unsupported("STATIC copy with a condition or a zone");
                        skipped.insert((source, a.base.ability_id.clone()), why);
                        continue;
                    }
                    Err(why) => {
                        skipped.insert((source, a.base.ability_id.clone()), why);
                        continue;
                    }
                };
                plans.push((
                    source,
                    permanent.controller(),
                    ability.clone(),
                    plan,
                    part.layer,
                ));
            }
        }
    }
    for (source, controller, ability, plan, layer) in plans {
        let changed = match plan.affected {
            ReferenceAST::SelfRef => Some(source),
            _ => match board.permanents.attached_to(source) {
                Some(crate::permanent::AttachTarget::Permanent(host)) => Some(host),
                _ => None,
            },
        };
        let Some(changed) = changed else {
            continue;
        };
        let affected = Affected::Objects([changed].into());
        let of = match &plan.text {
            None => match board
                .memories
                .and_then(|m| m.get(source)?.choice("chosenObject"))
            {
                Some(crate::memory::ChoiceValue::Object(id)) => Some(*id),
                _ => None,
            },
            // CR 404.2. The top card of the graveyard comes first.
            Some(_) => board
                .zones
                .contents(crate::zones::ZoneId::Graveyard(controller))
                .first()
                .copied(),
        };
        // CR 707.2c. What a permanent is copied as is settled when the copy effect starts.
        let on_battlefield = of.is_none_or(|id| {
            board
                .zones
                .object(id)
                .is_none_or(|o| o.zone.kind() == ZoneKind::Battlefield)
        });
        let running = (plan.text.is_none() && on_battlefield)
            .then(|| {
                board.game.effects().iter().find(|(_, e)| {
                    e.source == Some(source)
                        && e.layer == Layer::L1a
                        && matches!(e.origin, EffectOrigin::Static { .. })
                        && e.affected == affected
                })
            })
            .flatten()
            .map(|(_, e)| e.modification.clone());
        let modification = match (running, of) {
            (Some(running), _) => running,
            (None, Some(id)) => {
                let Some(record) = board.zones.object(id) else {
                    continue;
                };
                // CR 406.3. Nobody can tell what a face-down card is.
                if record.zone.kind() != ZoneKind::Battlefield && record.face_down {
                    continue;
                }
                let env = GameEnvironment::new(game, board.world);
                let Ok(values) = super::copiable_values(game.effects(), &env, id) else {
                    continue;
                };
                match &plan.text {
                    None => super::copy::copy_modification(&values),
                    Some((also, ty)) => {
                        let mut full = values.characteristics;
                        if !full.card_types.contains(ty) {
                            continue;
                        }
                        full.abilities.extend(also.iter().cloned());
                        LayerModification::SetFullText(Box::new(full))
                    }
                }
            }
            (None, None) => continue,
        };
        let origin = EffectOrigin::Static { granted_at: None };
        let stamp = game
            .timestamps()
            .object_timestamp(source)
            .ok_or_else(|| unsupported("unstamped STATIC source"))?;
        let effect = ContinuousEffect {
            source: Some(source),
            controller,
            timestamp: super::static_effect_timestamp(stamp, &origin),
            layer,
            is_cda: false,
            origin,
            affected,
            modification,
        };
        game.register_effect(effect, Some(GeneratingAbility::new(source, ability)))
            .map_err(|e| unsupported(format!("STATIC copy: {e}")))?;
    }
    Ok(())
}

/// The operation of layer 2 that gives control to the player with a designation.
const SET_CONTROLLER: &str = "SET_CONTROLLER";

/// Whether GAIN_ACTIVATIONS can read `sel`: a filter of permanents or of exiled cards, the top
/// card of the library, or the chosen object.
fn donor_selector(sel: &ObjectSelectorAST) -> bool {
    if is_chosen_object(sel) {
        return true;
    }
    let ObjectSelectorAST::Filter(f) = sel else {
        return false;
    };
    match f.zones.as_deref() {
        Some([Zone::Battlefield]) => gate_selector(sel),
        // No layer changes a card in exile, so the same tests are settled there.
        Some([Zone::Exile]) => {
            let mut card = f.clone();
            card.zones = None;
            gate_selector(&ObjectSelectorAST::Filter(card))
        }
        Some([Zone::Library]) => {
            let mut card = f.clone();
            let one = card.count.take();
            card.zones = None;
            matches!(one.as_deref(), Some(ValueExpressionAST::Literal(1)))
                && gate_selector(&ObjectSelectorAST::Filter(card))
        }
        _ => false,
    }
}

// CR 613.1d-e: type and color changes that read nothing but their own parameters.
fn types_or_colors(m: &Modification) -> Result<LayerModification, String> {
    let only = |allowed: &[&str]| m.params.keys().all(|k| allowed.contains(&k.as_str()));
    let invalid = || unsupported(format!("STATIC modification {}", m.op));
    match m.op.as_str() {
        "REMOVE_CARD_TYPES" if only(&["cardTypes"]) => {
            let types = words(m, "cardTypes")?.ok_or_else(invalid)?;
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            if types.is_empty() || types.iter().any(|ty| !vocab.card_types.contains(ty)) {
                return Err(invalid());
            }
            Ok(LayerModification::RemoveCardTypes(types))
        }
        // CR 205.1a, 205.3m. "Loses all creature types" or "land types": the subtypes of other
        // card types stay.
        "SET_TYPES"
            if m.params.contains_key("creatureTypes") || m.params.contains_key("landTypes") =>
        {
            let (key, owner) = if m.params.contains_key("landTypes") {
                ("landTypes", "Land")
            } else {
                ("creatureTypes", "Creature")
            };
            if m.params.len() != 1 || !words(m, key)?.is_some_and(|w| w.is_empty()) {
                return Err(invalid());
            }
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            Ok(LayerModification::RemoveSubtypes(
                vocab
                    .subtype_groups
                    .iter()
                    .filter(|g| g.card_types.iter().any(|t| t == owner))
                    .flat_map(|g| g.subtypes.iter().cloned())
                    .collect(),
            ))
        }
        "ADD_TYPES" | "SET_TYPES"
            if !m.params.is_empty() && only(&["supertypes", "cardTypes", "subtypes"]) =>
        {
            let supertypes = words(m, "supertypes")?;
            let card_types = words(m, "cardTypes")?;
            let subtypes = words(m, "subtypes")?;
            Ok(if m.op == "SET_TYPES" {
                LayerModification::SetTypes {
                    supertypes,
                    card_types,
                    subtypes,
                }
            } else {
                LayerModification::AddTypes {
                    supertypes: supertypes.unwrap_or_default(),
                    card_types: card_types.unwrap_or_default(),
                    subtypes: subtypes.unwrap_or_default(),
                }
            })
        }
        "ADD_COLORS" | "SET_COLORS" if only(&["colors"]) => {
            let mut bits = 0;
            for color in words(m, "colors")?.ok_or_else(invalid)? {
                bits |= match color.as_str() {
                    "W" => ColorBitmask::WHITE,
                    "U" => ColorBitmask::BLUE,
                    "B" => ColorBitmask::BLACK,
                    "R" => ColorBitmask::RED,
                    "G" => ColorBitmask::GREEN,
                    _ => return Err(invalid()),
                }
                .bits();
            }
            let colors = ColorBitmask::new(bits).ok_or_else(invalid)?;
            Ok(if m.op == "ADD_COLORS" {
                LayerModification::AddColors(colors)
            } else {
                LayerModification::SetColors(colors)
            })
        }
        _ => Err(invalid()),
    }
}

// CR 604.3a. One ability may define just one characteristic.
// An actual expression, distinct from the bare integer of the layer-7b op.
pub(crate) fn independent_stat(m: &Modification) -> Option<PtValue> {
    if !matches!(m.op.as_str(), "SET_BASE_POWER" | "SET_BASE_TOUGHNESS")
        || m.params.len() != 1
        || m.power.is_some()
        || m.toughness.is_some()
    {
        return None;
    }
    serde_json::from_value::<ValueExpressionAST>(m.params.get("value")?.clone())
        .ok()
        .map(PtValue::Expr)
}

fn reads_variable_stat(c: &CharacteristicEffect) -> bool {
    let m = &c.modification;
    let reads = |v: &Option<PtValue>| matches!(v,Some(PtValue::Expr(e)) if !matches!(e,ValueExpressionAST::Literal(_)));
    reads(&m.power)
        || reads(&m.toughness)
        || ((c.layer == Layer::L7b || c.layer == Layer::L7a && c.is_cda == Some(true))
            && reads(&independent_stat(m)))
}

/// CR 613.4b-c. Whether the power or toughness that `m` sets or adds is worked out for each
/// affected object on its own (`AFFECTED`).
pub(crate) fn reads_affected(m: &Modification) -> bool {
    fn names(e: &ValueExpressionAST) -> bool {
        match e {
            ValueExpressionAST::Attr { reference, .. } => *reference == ReferenceAST::Affected,
            ValueExpressionAST::Memory(key) => crate::memory::asks_choice_of_affected(key),
            ValueExpressionAST::Math { lhs, rhs, .. } => names(lhs) || names(rhs),
            ValueExpressionAST::Count(sel)
            | ValueExpressionAST::Aggregate { selector: sel, .. }
            | ValueExpressionAST::Distinct { selector: sel, .. } => {
                matches!(sel.as_ref(), ObjectSelectorAST::Filter(f)
                    if f.predicate.as_deref().is_some_and(compared))
            }
            _ => false,
        }
    }
    // The counted objects are compared with the affected one.
    fn compared(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().any(compared),
            PredicateAST::Not(p) => compared(p),
            PredicateAST::SameAs { reference }
            | PredicateAST::Shares {
                with: reference, ..
            } => *reference == ReferenceAST::Affected,
            _ => false,
        }
    }
    [&m.power, &m.toughness]
        .into_iter()
        .any(|v| matches!(v, Some(PtValue::Expr(e)) if names(e)))
}

/// `m` for one affected object: what it reads of `AFFECTED` becomes that number of `object`. Only
/// facts that are settled before layer 7 can be read. Without an object, only the form is judged.
pub(crate) fn for_affected(
    m: &Modification,
    object: Option<(&dyn InterpEnv, &ObjectView)>,
) -> Result<Modification, String> {
    fn bind(
        e: &mut ValueExpressionAST,
        object: Option<(&dyn InterpEnv, &ObjectView)>,
    ) -> Result<(), String> {
        match e {
            ValueExpressionAST::Attr {
                reference: ReferenceAST::Affected,
                attr,
            } => {
                let n = match attr {
                    ObjectAttr::Counters(_)
                    | ObjectAttr::ManaValue
                    | ObjectAttr::ColorCount
                    | ObjectAttr::AttacksThisTurn
                    | ObjectAttr::Attached(_)
                    | ObjectAttr::KeywordSum(_) => {
                        object.map_or(0, |(env, o)| crate::interp::object_attr(env, o, attr))
                    }
                    _ => {
                        return Err(unsupported(
                            "AFFECTED has only COUNTERS, MANA_VALUE, COLOR_COUNT, \
                             ATTACKS_THIS_TURN, ATTACHED and KEYWORD_SUM",
                        ));
                    }
                };
                *e = ValueExpressionAST::Literal(n);
                Ok(())
            }
            ValueExpressionAST::Math { lhs, rhs, .. } => {
                bind(lhs, object)?;
                bind(rhs, object)
            }
            // CR 607.2d. What the controller of the object chose for the source.
            ValueExpressionAST::Memory(key) if crate::memory::asks_choice_of_affected(key) => {
                *e = match object.and_then(|(_, o)| o.controller) {
                    Some(p) => ValueExpressionAST::Memory(
                        key.replace(".$affected", &format!(".player.{}", p.get())),
                    ),
                    None => ValueExpressionAST::Literal(0),
                };
                Ok(())
            }
            _ => Ok(()),
        }
    }
    let mut out = m.clone();
    for value in [&mut out.power, &mut out.toughness] {
        if let Some(PtValue::Expr(e)) = value {
            bind(e, object)?;
        }
    }
    Ok(out)
}

/// REQ-ING-008. Why `c`, which reads `AFFECTED`, can't be carried out: `Ok(true)` if it sets
/// power and toughness, `Ok(false)` if it adds to them.
pub(crate) fn affected_form(c: &CharacteristicEffect) -> Result<bool, String> {
    let m = &c.modification;
    let set = match (m.op.as_str(), c.layer) {
        ("SET_BASE_PT", Layer::L7b) => true,
        ("MODIFY_PT", Layer::L7c) => false,
        _ => {
            return Err(unsupported(
                "AFFECTED needs SET_BASE_PT in 7b or MODIFY_PT in 7c",
            ));
        }
    };
    if c.is_cda == Some(true) || !m.params.is_empty() || m.power.is_none() || m.toughness.is_none()
    {
        return Err(unsupported(
            "AFFECTED needs a power, a toughness and no CDA",
        ));
    }
    for_affected(m, None)?;
    Ok(set)
}

/// The numbers of every permanent. The affected set of the effect stays live and decides which of
/// them count (CR 611.3a, 613.6).
fn numbers_by_object(
    known: &impl Known,
    c: &CharacteristicEffect,
) -> Result<LayerModification, String> {
    let set = affected_form(c)?;
    let mut values = BTreeMap::new();
    for (object, one) in known.by_permanent(&c.modification)? {
        let power = known.number_of(one.power.as_ref(), object)?;
        let toughness = known.number_of(one.toughness.as_ref(), object)?;
        values.insert(object, (power, toughness));
    }
    Ok(LayerModification::PtByObject { set, values })
}

/// One effect of a characteristic-defining ability of a card outside the battlefield.
pub(super) enum CdaPart {
    /// CR 613.1d-e, 613.3.
    Fixed(Box<LayerModification>),
    /// CR 613.4a: power and toughness.
    Pt(Option<ValueExpressionAST>, Option<ValueExpressionAST>),
}

/// CR 604.3, 113.6a: the effects of `ability` that define characteristics of the object it is
/// on, with their layers. `install` registers those of permanents; for every other object the
/// board pass applies them itself, as it has no installed effect. Anything `install` would
/// refuse gives nothing.
pub(super) fn cda_parts(ability: &AbilityAST, text: &TextTokenStream) -> Vec<(Layer, CdaPart)> {
    let AbilityAST::Static(a) = ability else {
        return Vec::new();
    };
    // CR 604.3a (5), 113.6b.
    // CR 113.6b. One that functions in every zone but the battlefield applies wherever this is read.
    let elsewhere = a.base.functions_in.as_deref().is_none_or(|zones| {
        !zones.contains(&Zone::Battlefield)
            && [
                Zone::Hand,
                Zone::Library,
                Zone::Graveyard,
                Zone::Exile,
                Zone::Stack,
                Zone::Command,
            ]
            .iter()
            .all(|zone| zones.contains(zone))
    });
    if a.base.condition.is_some() || !elsewhere {
        return Vec::new();
    }
    let cdas = || {
        a.effects.iter().filter_map(|e| match e {
            StaticEffect::Char(c) if c.is_cda == Some(true) => Some(c),
            _ => None,
        })
    };
    let on_self = |c: &CharacteristicEffect| {
        matches!(
            c.affected,
            DslAffected::Selector(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
    };
    cdas()
        .filter(|c| match &c.affected {
            DslAffected::SameAsLayer(l) => cdas().any(|o| o.layer == *l && on_self(o)),
            DslAffected::Selector(_) => on_self(c),
        })
        .filter_map(|c| {
            let m = &c.modification;
            let part = match (c.layer, m.op.as_str()) {
                (Layer::L4, "ADD_TYPES" | "SET_TYPES") | (Layer::L5, "SET_COLORS") => {
                    CdaPart::Fixed(Box::new(types_or_colors(m).ok()?))
                }
                (Layer::L7a, "SET_BASE_PT") if m.params.is_empty() => CdaPart::Pt(
                    Some(pt_expression(m.power.as_ref(), text).ok()?),
                    Some(pt_expression(m.toughness.as_ref(), text).ok()?),
                ),
                (Layer::L7a, "SET_BASE_POWER") => CdaPart::Pt(
                    Some(pt_expression(independent_stat(m).as_ref(), text).ok()?),
                    None,
                ),
                (Layer::L7a, "SET_BASE_TOUGHNESS") => CdaPart::Pt(
                    None,
                    Some(pt_expression(independent_stat(m).as_ref(), text).ok()?),
                ),
                _ => return None,
            };
            Some((c.layer, part))
        })
        .collect()
}

/// Whether a card outside the battlefield defines its power or toughness by reading other
/// objects ([`cda_parts`]), so that its evaluation needs the whole board.
pub(super) fn cda_reads_board(abilities: &[AbilityAST]) -> bool {
    abilities.iter().any(|a| {
        matches!(a, AbilityAST::Static(a) if a.effects.iter().any(|e| {
            matches!(e, StaticEffect::Char(c) if c.is_cda == Some(true)
                && reads_variable_stat(c))
        }))
    })
}

/// REQ-ING-007, REQ-ING-008. The keyword ability that an `ADD_KEYWORD` with the members `members`
/// (all but `op`) grants, or why it is refused. Play and the check at registration
/// ([`crate::api::check_inline_tokens`]) both use it, so neither accepts what the other refuses.
///
/// Whether the name and the parameters are well-formed is the DSL's decision: the ability is
/// serialized, as saving the match would do. Whether the keyword can work with these parameters is
/// decided by [`crate::keywords::check_instance`] (REQ-DSL-014).
pub(crate) fn granted_keyword(
    members: &BTreeMap<String, serde_json::Value>,
) -> Result<KeywordInstanceAST, String> {
    if let Some(extra) = members.keys().find(|k| *k != "keyword" && *k != "params") {
        return Err(format!("a granted keyword has no member {extra:?}"));
    }
    let name = members
        .get("keyword")
        .and_then(|v| v.as_str())
        .ok_or("a granted keyword needs a name")?;
    let mut k = KeywordInstanceAST::new(AbilityBase::new(format!("grant.{name}")), name);
    k.params = members
        .get("params")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| format!("the params of keyword {name:?} are not an object"))?;
    serde_json::to_value(&k).map_err(|e| e.to_string())?;
    crate::keywords::check_granted(&k)?;
    Ok(k)
}

/// REQ-ING-008. The operation and the error of the first effect in `ability` that the DSL can't
/// read, if that is why it can't read the ability. The parameters of an effect that it can read are
/// opaque to it, so they are never the reason.
fn unreadable_effect(ability: &serde_json::Value) -> Option<String> {
    use serde_json::Value;
    let mut todo = vec![ability];
    while let Some(v) = todo.pop() {
        let Some(op) = v.get("modification").and_then(|m| m.get("op")) else {
            match v {
                Value::Object(map) => todo.extend(map.values().rev()),
                Value::Array(items) => todo.extend(items.iter().rev()),
                _ => {}
            }
            continue;
        };
        if let (Some(op), Err(e)) = (
            op.as_str(),
            serde_json::from_value::<StaticEffect>(v.clone()),
        ) {
            return Some(format!("STATIC modification {op}: {e}"));
        }
    }
    None
}

// Pin the original grantor in the live AST. Costs run before the stack
// object exists, so neither context bindings nor a later attachment lookup
// can identify the appropriate instance for both payment and resolution.
fn pin_grantor(value: &mut serde_json::Value, id: ObjectId) {
    match value {
        serde_json::Value::Object(map) => {
            if map.get("ref").is_some_and(|r| r == "GRANT_SOURCE") {
                map.insert("grantObject".into(), id.get().into());
            } else {
                map.values_mut().for_each(|v| pin_grantor(v, id));
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| pin_grantor(v, id)),
        _ => {}
    }
}

/// REQ-DSL-014, REQ-ING-008. The ability that an `ADD_ABILITY` or a member of `ADD_ABILITIES`
/// grants, or why it is refused: the DSL can't read it (it is no object, has no id, or its keyword
/// has a malformed name), or it is a keyword that can't work ([`crate::keywords::check_instance`]).
fn granted_ability(
    ability: &serde_json::Value,
    source: Option<ObjectId>,
) -> Result<AbilityAST, String> {
    let mut live = ability.clone();
    if let Some(id) = source {
        pin_grantor(&mut live, id);
    }
    let ability = serde_json::from_value(live)
        .map_err(|e| unreadable_effect(ability).unwrap_or_else(|| e.to_string()))?;
    if let AbilityAST::Keyword(k) = &ability {
        crate::keywords::check_granted(k)?;
    }
    Ok(ability)
}

/// REQ-ING-008, CR 613.1, 613.1f. Why the characteristic effects of a static ability that an effect
/// adds in layer 6 can't apply: one of them belongs to an earlier layer, which is over before the
/// object has the ability. What such an effect does isn't settled, so it is reported instead of
/// ignored.
pub(crate) fn grant_too_late(a: &StaticAbilityAST) -> Option<String> {
    a.effects.iter().find_map(|part| match part {
        StaticEffect::Char(c) if c.layer < Layer::L6 => Some(unsupported(format!(
            "{} in layer {} of an ability granted in layer 6",
            c.modification.op,
            c.layer.as_str()
        ))),
        _ => None,
    })
}

/// What `part` does in its layer, in play. The registry also checks that each operation belongs
/// to its declared layer.
pub(crate) fn compile(
    board: &Board<'_>,
    ctx: &EvalContext,
    text: &TextTokenStream,
    values: Option<&CountValues>,
    part: &CharacteristicEffect,
) -> Result<LayerModification, String> {
    let live = Live {
        board,
        ctx,
        text,
        values,
    };
    compile_with(&live, part)
}

// CR 613.1c-f, 613.4. Every operation that the engine carries out, for play and registration.
fn compile_with(
    known: &impl Known,
    part: &CharacteristicEffect,
) -> Result<LayerModification, String> {
    let m = &part.modification;
    let only = |allowed: &[&str]| m.params.keys().all(|k| allowed.contains(&k.as_str()));
    let invalid = || unsupported(format!("STATIC modification {}", m.op));
    match m.op.as_str() {
        "SET_SOURCE_CONTROLLER"
            if m.params.is_empty() && m.power.is_none() && m.toughness.is_none() =>
        {
            Ok(LayerModification::SetSourceController)
        }
        "REMOVE_BRACKETED_TEXT" if m.params.is_empty() => {
            known.unbracketed().map(LayerModification::SetText)
        }
        // CR 613.1c. The name is no copiable value.
        "SET_NAME" if only(&["name"]) && m.power.is_none() && m.toughness.is_none() => m
            .params
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .map(|name| LayerModification::SetName(name.to_owned()))
            .ok_or_else(invalid),
        // CR 201.2, 613.1c. The object has these names beside its own.
        "ADD_CARD_NAMES" if only(&["filter"]) && m.power.is_none() && m.toughness.is_none() => m
            .params
            .get("filter")
            .and_then(|v| serde_json::from_value::<PredicateAST>(v.clone()).ok())
            .filter(fineprint_dsl::choice::of_types)
            .map(|filter| LayerModification::AddNames(known.card_names(&filter)))
            .ok_or_else(invalid),
        Modification::REPLACE_TEXT_WORD => {
            compile_text_effect(part).map_err(|e| unsupported(format!("STATIC: {e}")))
        }
        "GRANT_SCAVENGE_AT_MANA_COST"
            if m.params.is_empty() && m.power.is_none() && m.toughness.is_none() =>
        {
            Ok(LayerModification::GrantScavengeAtManaCost)
        }
        "ADD_KEYWORD" => known
            .settled_words(&m.params)
            .and_then(|members| granted_keyword(&members))
            .map(|k| LayerModification::AddAbility(AbilityAST::Keyword(k)))
            .map_err(|why| unsupported(format!("STATIC modification {}: {why}", m.op))),
        "ADD_ABILITY" if only(&["ability"]) => {
            granted_ability(m.params.get("ability").ok_or_else(invalid)?, known.source())
                .map(LayerModification::AddAbility)
                .map_err(|why| unsupported(format!("STATIC modification {}: {why}", m.op)))
        }
        // CR 613.1f. This form removes every instance, never an arbitrary
        // instance of a parameterized ability. A missing scope is ambiguous.
        "REMOVE_KEYWORD" | "FORBID_KEYWORD"
            if only(&["keyword", "allInstances"])
                && m.params
                    .get("allInstances")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true) =>
        {
            let name = m
                .params
                .get("keyword")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(invalid)?;
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            if !vocab.keyword_abilities.iter().any(|k| k.id == name)
                && crate::keywords::basic_walk(name).is_none()
            {
                return Err(invalid());
            }
            Ok(if m.op == "FORBID_KEYWORD" {
                LayerModification::ForbidKeyword(name.into())
            } else {
                LayerModification::RemoveKeyword(name.into())
            })
        }
        // CR 702.16. Only the protection from this one quality.
        "REMOVE_KEYWORD"
            if only(&["keyword", "from"])
                && m.params.get("keyword").is_some_and(|k| k == "PROTECTION") =>
        {
            let quality = m.params.get("from").ok_or_else(invalid)?;
            serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(quality.clone())
                .map_err(|_| invalid())?;
            Ok(LayerModification::RemoveKeyword(format!(
                "{}{quality}",
                super::pipeline::PROTECTION_FROM
            )))
        }
        // CR 702.22b. Every "bands with other" ability; plain banding stays.
        "REMOVE_KEYWORD"
            if only(&["keyword", "param"])
                && m.params.get("keyword").is_some_and(|k| k == "BANDING")
                && m.params
                    .get("param")
                    .is_some_and(|k| k == crate::keywords::BANDS_WITH_OTHER) =>
        {
            Ok(LayerModification::RemoveKeyword(
                super::pipeline::BANDS_WITH_OTHERS.into(),
            ))
        }
        "REMOVE_ABILITY" if part.layer == Layer::L6 && only(&["abilityId", "endCost"]) => {
            let ability_id = m
                .params
                .get("abilityId")
                .and_then(|v| v.as_str())
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(invalid)?;
            let end_cost = m
                .params
                .get("endCost")
                .map(|v| {
                    use fineprint_dsl::mana::{ManaCostDSL, ManaSymbol};
                    let mana = ManaCostDSL::parse(v.as_str().ok_or_else(invalid)?)
                        .map_err(|_| invalid())?;
                    if mana.symbols().is_empty()
                        || mana
                            .symbols()
                            .iter()
                            .any(|s| matches!(s, ManaSymbol::Variable(_)))
                    {
                        return Err(invalid());
                    }
                    Ok(mana)
                })
                .transpose()?;
            Ok(LayerModification::RemoveAbility {
                ability_id: ability_id.into(),
                end_cost,
            })
        }
        "REMOVE_ALL_ABILITIES" if m.params.is_empty() => Ok(LayerModification::RemoveAllAbilities),
        "REMOVE_ALL_ABILITIES"
            if only(&["exceptManaAbilities"])
                && m.params.get("exceptManaAbilities") == Some(&serde_json::Value::Bool(true)) =>
        {
            Ok(LayerModification::RemoveNonmanaAbilities)
        }
        "SWITCH_PT"
            if part.layer == Layer::L7d
                && m.params.is_empty()
                && m.power.is_none()
                && m.toughness.is_none() =>
        {
            Ok(LayerModification::SwitchPt)
        }
        "SET_BASE_POWER" | "SET_BASE_TOUGHNESS"
            if part.layer == Layer::L7a && part.is_cda == Some(true) =>
        {
            let stat = independent_stat(m).ok_or_else(invalid)?;
            let value = known.number(Some(&stat))?;
            Ok(LayerModification::SetPt {
                power: (m.op == "SET_BASE_POWER").then_some(value),
                toughness: (m.op == "SET_BASE_TOUGHNESS").then_some(value),
            })
        }
        "SET_BASE_POWER" | "SET_BASE_TOUGHNESS"
            if part.layer == Layer::L7b
                && part.is_cda != Some(true)
                && m.params.len() == 1
                && m.power.is_none()
                && m.toughness.is_none() =>
        {
            let value = match m.params.get("value").and_then(serde_json::Value::as_i64) {
                Some(n) => n,
                None => known.number(Some(&independent_stat(m).ok_or_else(invalid)?))?,
            };
            Ok(LayerModification::SetPt {
                power: (m.op == "SET_BASE_POWER").then_some(value),
                toughness: (m.op == "SET_BASE_TOUGHNESS").then_some(value),
            })
        }
        // CR 613.4c. "Y is X or its toughness minus 1, whichever is smaller."
        "MODIFY_PT" if only(&["leastToughness"]) && !m.params.is_empty() => {
            let least = m.params["leastToughness"]
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or_else(invalid)?;
            let toughness = known.number(m.toughness.as_ref())?.min(0);
            Ok(LayerModification::ShrinkPt {
                power: known.number(m.power.as_ref())?,
                toughness,
                least,
            })
        }
        "SET_BASE_PT" | "MODIFY_PT" if m.params.is_empty() => {
            let named = |why: String| format!("{}: {why}", m.op);
            let power = known.number(m.power.as_ref()).map_err(named)?;
            let toughness = known.number(m.toughness.as_ref()).map_err(named)?;
            Ok(if m.op == "SET_BASE_PT" {
                LayerModification::SetPt {
                    power: Some(power),
                    toughness: Some(toughness),
                }
            } else {
                LayerModification::ModifyPt { power, toughness }
            })
        }
        "ADD_TYPES" | "SET_TYPES" | "SET_COLORS" | "ADD_COLORS" | "REMOVE_CARD_TYPES" => {
            types_or_colors(m)
        }
        _ => Err(invalid()),
    }
}

// CR 613.1f, 611.3a. Bind the characteristic change to a live zone selector
// so new graveyard objects and control changes are reflected at evaluation.
fn graveyard_selector(part: &StaticEffect) -> Option<Affected> {
    let StaticEffect::Rule(rule) = part else {
        return None;
    };
    if !crate::layers::RuleSet::removes_graveyard_abilities(rule) {
        return None;
    }
    let predicate = match rule.params.get("players") {
        Some(value) => Some(Box::new(PredicateAST::OwnedBy {
            player: serde_json::from_value(value.clone()).ok()?,
        })),
        None => None,
    };
    Some(Affected::Selector(ObjectSelectorAST::Filter(
        fineprint_dsl::expr::SelectorFilter {
            zones: Some(vec![Zone::Graveyard]),
            predicate,
            count: None,
            ordering: None,
        },
    )))
}

/// Whether the match host installs the graveyard effects of `a` with its characteristic effects,
/// for a source in `zone` ([`graveyard_selector`]).
fn has_zone_effect(a: &StaticAbilityAST, zone: Zone) -> bool {
    a.base.condition.is_none()
        && a.base.functions_in.as_deref().is_none_or(|z| z == [zone])
        && a.effects
            .iter()
            .any(|part| graveyard_selector(part).is_some())
}

/// The static abilities that can't be carried out, by object and ability id, with the reason.
/// Each was left out alone.
pub(crate) type Skipped = BTreeMap<(ObjectId, String), String>;

// CR 613.1. Only read what is known before layer 6. The first
// pass establishes status, controller and types for these predicates.
fn gate_selector(sel: &ObjectSelectorAST) -> bool {
    fn before_grants(p: &PredicateAST) -> bool {
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().all(before_grants),
            PredicateAST::Not(inner) => before_grants(inner),
            PredicateAST::HasKeyword { .. }
            | PredicateAST::NoAbilities
            | PredicateAST::HasAbility { .. }
            | PredicateAST::BasePower { .. }
            | PredicateAST::BaseToughness { .. } => false,
            // The controller of the permanent that the source is attached to.
            PredicateAST::ControlledBy {
                player: PlayerSelectorAST::Ref(ReferenceAST::ControllerOf { of }),
            } => matches!(
                of.as_ref(),
                ReferenceAST::Enchanted | ReferenceAST::Equipped
            ),
            PredicateAST::WasCast => true,
            PredicateAST::HasDesignation { kind }
                if matches!(
                    kind.as_str(),
                    "attackedThisTurn"
                        | "attackedLastTurn"
                        | "attackedBattleThisTurn"
                        | "dealtDamage"
                        | "dealtCombatDamage"
                ) =>
            {
                true
            }
            PredicateAST::SameAs {
                reference:
                    ReferenceAST::Equipped | ReferenceAST::Enchanted | ReferenceAST::AttachedTo,
            } => true,
            PredicateAST::HasDesignation { kind }
                if matches!(
                    kind.as_str(),
                    "Monstrous"
                        | "Renowned"
                        | "Suspected"
                        | "Harnessed"
                        | "solved"
                        | "class.level.2"
                        | "class.level.3"
                ) =>
            {
                true
            }
            _ => count_predicate(p),
        }
    }
    // CR 401.5. The card on top of a library, only while everyone sees it.
    let top = |p: &PredicateAST| {
        let is_mark = |p: &PredicateAST| matches!(p, PredicateAST::HasDesignation { kind } if kind == REVEALED_TOP);
        match p {
            PredicateAST::And(ps) => {
                ps.iter().any(is_mark) && ps.iter().all(|p| is_mark(p) || before_grants(p))
            }
            p => is_mark(p),
        }
    };
    if let ObjectSelectorAST::Filter(f) = sel
        && f.zones.as_deref() == Some(&[Zone::Library])
    {
        return f.count.is_none()
            && f.ordering.is_none()
            && f.predicate.as_deref().is_some_and(top);
    }
    if exile_facts(sel) {
        return true;
    }
    // Permanents by what is attached to them now.
    if let ObjectSelectorAST::Filter(f) = sel
        && f.zones.as_deref() == Some(&[Zone::Battlefield])
        && f.count.is_none()
        && f.ordering.is_none()
        && let Some(PredicateAST::HadAttached { matches }) = f.predicate.as_deref()
    {
        return before_grants(matches);
    }
    matches!(sel, ObjectSelectorAST::Filter(f) if f.count.is_none()
        && f.ordering.is_none()
        && matches!(f.zones.as_deref(),None|Some([Zone::Battlefield | Zone::Graveyard]))
        && f.predicate.as_deref().is_none_or(before_grants))
}

/// CR 406.3. A test of a card in exile. No layer of the battlefield changes it, and one that is
/// exiled face down has no characteristics.
fn exiled_card(p: &PredicateAST) -> bool {
    use PredicateAST as P;
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(exiled_card),
        P::Not(p) => exiled_card(p),
        P::HasDesignation { kind } => kind == FORETOLD,
        P::HasKeyword { .. } | P::HasCounter { .. } | P::HasAdventure | P::ManaValue { .. } => {
            supported(p)
        }
        P::IsCreature
        | P::IsLand
        | P::IsColorless
        | P::IsMulticolored
        | P::FaceUp
        | P::FaceDown
        | P::HasCardType { .. }
        | P::HasSubtype { .. }
        | P::HasSupertype { .. }
        | P::HasColor { .. }
        | P::HasName { .. }
        | P::HasNameIn { .. } => true,
        P::OwnedBy { .. } => supported(p),
        _ => false,
    }
}

/// The designation of a card on top of a library while that is played with revealed.
pub(crate) const REVEALED_TOP: &str = "REVEALED_TOP";

/// CR 702.143. The designation of a foretold card in exile.
pub(crate) const FORETOLD: &str = "FORETOLD";

/// CR 406.3. Whether `sel` counts cards in exile by facts that no layer of the battlefield changes.
fn exile_facts(sel: &ObjectSelectorAST) -> bool {
    matches!(sel, ObjectSelectorAST::Filter(f)
        if f.zones.as_deref() == Some(&[Zone::Exile])
            && f.count.is_none()
            && f.ordering.is_none()
            && f.predicate.as_deref().is_some_and(exiled_card))
}

/// CR 406.3, 607.2a. The link of a selector that finds the cards that an ability of the same
/// object exiled, or those of them with some characteristics of their own. Their characteristics
/// in exile don't depend on any layer of the battlefield.
fn linked_exile(sel: &ObjectSelectorAST) -> Option<&str> {
    let ObjectSelectorAST::Filter(f) = sel else {
        return None;
    };
    let own = |p: &PredicateAST| {
        let own = |p: &PredicateAST| {
            matches!(
                p,
                PredicateAST::HasKeyword { .. }
                    | PredicateAST::HasCardType { .. }
                    | PredicateAST::HasColor { .. }
                    | PredicateAST::IsCreature
            )
        };
        own(p) || matches!(p, PredicateAST::Not(inner) if own(inner))
    };
    let linked = match f.predicate.as_deref()? {
        PredicateAST::And(parts) => match parts.as_slice() {
            [link, rest @ ..] if rest.iter().all(own) => link,
            _ => return None,
        },
        whole => whole,
    };
    match linked {
        PredicateAST::SameAs {
            reference: ReferenceAST::Linked { link_id },
        } if f.count.is_none()
            && f.ordering.is_none()
            && f.zones.as_deref() == Some(&[Zone::Exile])
            && link_id.starts_with("action.linked.exiled.") =>
        {
            Some(link_id)
        }
        _ => None,
    }
}

/// The selector of [`linked_exile`] with its words resolved.
fn linked_cards(
    sel: &ObjectSelectorAST,
    text: &TextTokenStream,
) -> Result<Box<ObjectSelectorAST>, String> {
    resolve_selector_words(sel, text)
        .map(Box::new)
        .map_err(|e| unsupported(format!("STATIC linked cards: {e}")))
}

/// The links that a condition admitted by [`gate_predicate`] reads.
fn gate_links<'a>(p: &'a PredicateAST, out: &mut Vec<&'a str>) {
    match p {
        PredicateAST::And(ps) | PredicateAST::Or(ps) => {
            ps.iter().for_each(|p| gate_links(p, out));
        }
        PredicateAST::Not(inner) => gate_links(inner, out),
        PredicateAST::Compare { lhs, rhs, .. } => {
            for side in [lhs, rhs] {
                if let ValueExpressionAST::Count(sel)
                | ValueExpressionAST::Distinct { selector: sel, .. } = side.as_ref()
                {
                    out.extend(linked_exile(sel));
                }
            }
        }
        _ => (),
    }
}

/// As [`frozen_spell_test`], for a permanent as it entered: also under whose control.
fn frozen_entry_test(p: &PredicateAST) -> bool {
    match p {
        PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().all(frozen_entry_test),
        PredicateAST::Not(inner) => frozen_entry_test(inner),
        PredicateAST::IsToken => true,
        PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent),
        } => true,
        _ => frozen_spell_test(p),
    }
}

/// Whether `p` asks only what the frozen view of a spell tells, whatever the layers do now.
fn frozen_spell_test(p: &PredicateAST) -> bool {
    use PredicateAST as P;
    use fineprint_dsl::expr::WordRef;
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(frozen_spell_test),
        P::Not(inner) => frozen_spell_test(inner),
        P::IsCreature | P::IsLand | P::IsColorless | P::IsMulticolored => true,
        P::HasCardType { value }
        | P::HasSubtype { value }
        | P::HasSupertype { value }
        | P::HasColor { value } => matches!(value, WordRef::Name(_)),
        P::ManaValue { value, .. } => matches!(value.as_ref(), ValueExpressionAST::Literal(_)),
        _ => false,
    }
}

fn gate_value(expr: &ValueExpressionAST) -> bool {
    use fineprint_dsl::expr::HistoryQuery;
    match expr {
        // CR 601.2i. The spells as they were cast.
        ValueExpressionAST::History(query)
            if matches!(query.as_ref(), HistoryQuery::SpellsCastThisTurn {
                condition: Some(p), ..
            } if frozen_spell_test(p)) =>
        {
            true
        }
        ValueExpressionAST::Count(sel) | ValueExpressionAST::Distinct { selector: sel, .. }
            if linked_exile(sel).is_some() =>
        {
            true
        }
        // CR 122.6. The record of the turn, asked of the objects as they are after layer 5.
        ValueExpressionAST::History(query)
            if matches!(query.as_ref(), HistoryQuery::CountersPutThisTurn { .. }) =>
        {
            let HistoryQuery::CountersPutThisTurn { condition, .. } = query.as_ref() else {
                return false;
            };
            condition.as_ref().is_none_or(|p| {
                gate_selector(&ObjectSelectorAST::Filter(fineprint_dsl::expr::SelectorFilter {
                    zones: None,
                    predicate: Some(Box::new(p.clone())),
                    count: None,
                    ordering: None,
                }))
            })
        }
        // Entries have frozen views, even if the object has since
        // changed zones. Spell history supplies only aggregate counts.
        ValueExpressionAST::History(query) => matches!(
            query.as_ref(),
            HistoryQuery::LifeLostThisTurn { .. }
                | HistoryQuery::LifeGainedThisTurn { .. }
                | HistoryQuery::PermanentsSacrificedThisTurn { .. }
                | HistoryQuery::PermanentsEnteredThisTurn { .. }
                | HistoryQuery::CardsDrawnThisTurn { .. }
                | HistoryQuery::CardsDiscardedThisTurn { .. }
                | HistoryQuery::ScriedOrSurveilledThisTurn { .. }
                | HistoryQuery::SearchedLibraryThisTurn { .. }
                | HistoryQuery::LandsTappedForManaThisTurn { .. }
                | HistoryQuery::DamageThisTurn(_)
                // What left the battlefield is frozen, and no layer changes a card in a graveyard.
                | HistoryQuery::ZoneChangesThisTurn {
                    from: Some(Zone::Battlefield),
                    arrived: false,
                    ..
                }
                | HistoryQuery::ZoneChangesThisTurn {
                    to: Some(Zone::Graveyard),
                    ..
                }
                | HistoryQuery::ZoneChangesThisTurn {
                    condition: None, ..
                }
                | HistoryQuery::SpellsCastThisTurn {
                    condition: None,
                    ..
                }
        ),
        ValueExpressionAST::Literal(_) => true,
        ValueExpressionAST::Count(sel) if settled_players(sel) => true,
        // CR 400.7d. How the spell that became the permanent was paid for never changes.
        ValueExpressionAST::Memory(key) if key.starts_with("costPaid.") => true,
        // CR 607.2d. What was chosen for the source.
        ValueExpressionAST::Memory(key) if key == "chosenNumber" => true,
        // CR 702.82b. What the source devoured is settled as it enters.
        ValueExpressionAST::Memory(key) if key == "devour.devoured" => true,
        ValueExpressionAST::PlayerAttr {
            reference,
            attr:
                PlayerAttr::Life
                | PlayerAttr::HandSize
                | PlayerAttr::GraveyardSize
                | PlayerAttr::Counters(_)
                | PlayerAttr::LibrarySize,
        } if chosen_player_ref(reference) => true,
        ValueExpressionAST::Count(sel)
            if count_owner(sel, Zone::Hand).is_some_and(chosen_player_ref) =>
        {
            true
        }
        ValueExpressionAST::Math {
            op: MathOp::Mul | MathOp::Add | MathOp::Sub,
            lhs,
            rhs,
        } => gate_value(lhs) && gate_value(rhs),
        // CR 406.3. Face-down cards in exile retain their owners. This
        // admits a count only, never an aggregate over hidden characteristics.
        ValueExpressionAST::Count(sel)
            if matches!(
                count_owner(sel, Zone::Exile),
                Some(ReferenceAST::Controller | ReferenceAST::EachOpponent)
            ) =>
        {
            true
        }
        ValueExpressionAST::Count(sel)
        | ValueExpressionAST::Aggregate {
            attr:
                fineprint_dsl::expr::AggregateAttr::ManaValue
                | fineprint_dsl::expr::AggregateAttr::ManaSymbols
                | fineprint_dsl::expr::AggregateAttr::Counters,
            selector: sel,
            ..
        }
        | ValueExpressionAST::Distinct {
            attr:
                DistinctAttr::CardType
                | DistinctAttr::CreatureType
                | DistinctAttr::Color
                | DistinctAttr::Name
                | DistinctAttr::ManaValue
                // No layer changes which counters an object has (CR 122.1).
                | DistinctAttr::CounterKind,
            selector: sel,
            ..
        } => gate_selector(sel),
        ValueExpressionAST::Memory(key) if TURN_WINDOWS.contains(&key.as_str()) => true,
        // CR 508.1. Declared before now; the types of the attackers are read as they are.
        ValueExpressionAST::Memory(key) if key.starts_with("controller.attackedWith") => true,
        // CR 701.19a. Only a replaced destruction changes it.
        ValueExpressionAST::Memory(key) if key == crate::interp::REGENERATED => true,
        // CR 706.3. Settled as the dice were rolled.
        ValueExpressionAST::Memory(key) if crate::interp::rolled_result(key).is_some() => true,
        ValueExpressionAST::Memory(key)
            if crate::api::TURN_DEEDS.contains(&key.as_str()) =>
        {
            true
        }
        ValueExpressionAST::Memory(key) => matches!(
            key.as_str(),
            "controller.partySize"
                | "intensity"
                | "controller.boons"
                | "controller.spellsCastNotFromStartingDeck"
                | "controller.unlockedDoors"
                | "controller.greatestLeaderManaValue"
                | "controller.diceRolledThisTurn"
                | "controller.energyLostThisTurn"
                | "controller.venuesVisitedThisTurn"
                | "game.playersLost"
                | "game.minCreatures"
                | "opponent.minCreatures"
                | "controller.startingDeckSize"
                | "game.handTotal"
                | "opponent.largestHand"
                | "game.dayNight"
                | "controller.startedGame"
                | "controller.startingLife"
                | "controller.basicLandTypes"
                | "turn.controllerActive"
                | "controller.citysBlessing"
                | "controller.commandCasts"
                | "controller.crimeThisTurn"
                | "controller.completedDungeon"
                | "controller.dungeonsCompleted"
                | "controller.discardsThisTurn"
                | "controller.tokensCreatedThisTurn"
                | "controller.lifeLostLastTurn"
                | "controller.lifeGainedLastTurn"
                | "controller.cardsDrawnLastTurn"
                | "controller.spellsCastLastTurn"
                | "opponent.maxSpellsCastThisTurn"
                | "game.maxDrawnThisTurn"
                | "game.maxDrawnLastTurn"
                | "game.maxLifeGainedThisTurn"
                | "game.maxLifeGainedLastTurn"
                | "game.maxLifeLostThisTurn"
                | "game.maxLifeLostLastTurn"
                | "opponent.maxDrawnThisTurn"
                | "opponent.maxDrawnLastTurn"
                | "opponent.maxLifeGainedThisTurn"
                | "opponent.maxLifeGainedLastTurn"
                | "opponent.maxLifeLostThisTurn"
                | "opponent.maxLifeLostLastTurn"
                | "controller.enduringStory"
                | "controller.monarch"
                | "controller.initiative"
                | "controller.controlsLeader"
                | "controller.leaderColors"
                | "controller.leaderColor.W"
                | "controller.leaderColor.U"
                | "controller.leaderColor.B"
                | "controller.leaderColor.R"
                | "controller.leaderColor.G"
                | "controller.controlsOwnLeader"
                | "opponent.maxLands"
                | "opponent.maxCreatures"
                | "opponent.maxArtifacts"
                | "game.minLife"
                | "game.maxLife"
                | "game.hasMonarch"
                | "opponent.totalPoison"
                | "opponent.maxPoison"
                | "controller.opponents"
                | "opponent.maxLife"
                | "opponent.minLife"
                | "game.minHand"
                | "game.maxHand"
                | "game.minGraveyard"
                | "game.maxGraveyard"
                | "game.minLibrary"
                | "opponent.minHand"
                | "opponent.minGraveyard"
                | "opponent.maxHand"
                | "opponent.maxGraveyard"
                | "source.counters"
                | "attachment.counters"
                | "source.modified"
                | "attachment.modified"
                | "source.auras"
                | "source.equipment"
                | "attachment.auras"
                | "attachment.equipment"
        ),
        ValueExpressionAST::PlayerAttr {
            reference: ReferenceAST::Controller,
            attr: PlayerAttr::Devotion(colors),
        } => colors
            .iter()
            .all(|c| matches!(c, fineprint_dsl::expr::WordRef::Name(_))),
        ValueExpressionAST::PlayerAttr {
            reference: ReferenceAST::Controller,
            attr:
                PlayerAttr::Life
                | PlayerAttr::HandSize
                | PlayerAttr::GraveyardSize
                | PlayerAttr::Counters(_)
                | PlayerAttr::UnspentMana(_)
                | PlayerAttr::LibrarySize,
        } => true,
        _ => false,
    }
}

fn gate_predicate(p: &PredicateAST) -> bool {
    use PredicateAST as P;
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(gate_predicate),
        P::Not(inner) => gate_predicate(inner),
        P::Controls {
            selector,
            player:
                None
                | Some(PlayerSelectorAST::Ref(ReferenceAST::Controller | ReferenceAST::EachOpponent))
                | Some(PlayerSelectorAST::Players(_)),
        } => gate_selector(selector),
        P::Controls {
            selector,
            player: Some(player),
        } if chosen_player(player) => gate_selector(selector),
        // CR 614.12c. The word chosen for the source.
        P::TextTokenMatch { text_token, .. } => {
            crate::memory::CHOSEN_WORDS.contains(&text_token.as_str())
        }
        P::Compare { lhs, rhs, .. } => gate_value(lhs) && gate_value(rhs),
        P::HasDesignation { kind } => {
            matches!(
                kind.as_str(),
                "PAIRED"
                    | "attackedThisTurn"
                    | "Monstrous"
                    | "Renowned"
                    | "Suspected"
                    | "Harnessed"
                    | "solved"
                    | "class.level.2"
                    | "class.level.3"
            ) || supported(p)
        }
        P::PlayerHasMaxSpeed {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        } => true,
        P::WasCast => true,
        P::HasKeyword { .. } => false,
        _ => supported(p),
    }
}

fn gate(a: &StaticAbilityAST) -> Option<&PredicateAST> {
    let condition = a.base.condition.as_ref()?;
    // CR 613.1d-e, 700.5. These tests depend only on facts already
    // settled before layer four. Exclude tests on the types and colors
    // an early-layer operation might itself change.
    let early = settled_early(condition) || settled_by_count(condition, &a.effects);
    let later = a.effects.iter().all(|e| match e {
        StaticEffect::Char(c) if matches!(c.layer, Layer::L4 | Layer::L5) => early,
        // CR 613.1c. The same facts are settled before a name is set.
        StaticEffect::Char(c)
            if c.layer == Layer::L3
                && matches!(c.modification.op.as_str(), "SET_NAME" | "ADD_CARD_NAMES") =>
        {
            early
        }
        StaticEffect::Char(c) => {
            matches!(c.layer, Layer::L6 | Layer::L7b | Layer::L7c | Layer::L7d)
        }
        StaticEffect::Rule(_) => true,
        _ => false,
    });
    (later && gate_predicate(condition)).then_some(condition)
}

/// Whether nothing that layers four and five change can decide `condition`.
fn settled_early(condition: &PredicateAST) -> bool {
    match condition {
        PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().all(settled_early),
        PredicateAST::Not(p) => settled_early(p),
        PredicateAST::TextTokenMatch { .. } => true,
        PredicateAST::HasDesignation { kind } => matches!(
            kind.as_str(),
            "Monstrous" | "Renowned" | "Harnessed" | "solved" | "class.level.2" | "class.level.3"
        ),
        PredicateAST::Tapped
        | PredicateAST::Untapped
        | PredicateAST::Attacking
        | PredicateAST::Blocking
        | PredicateAST::Blocked
        | PredicateAST::Unblocked
        | PredicateAST::HasCounter { .. } => true,
        PredicateAST::Compare { lhs, rhs, .. }
            if matches!(rhs.as_ref(), ValueExpressionAST::Literal(_)) =>
        {
            match lhs.as_ref() {
                ValueExpressionAST::PlayerAttr { .. } => true,
                ValueExpressionAST::Memory(k) => {
                    matches!(
                        k.as_str(),
                        "turn.controllerActive"
                            | "source.counters"
                            | "intensity"
                            | "game.minLibrary"
                    ) || k.starts_with("controller.attackedWith")
                        || TURN_WINDOWS.contains(&k.as_str())
                }
                // Recorded as it happened; no layer changes it now.
                ValueExpressionAST::History(_) => gate_value(lhs),
                // CR 122.1. The counters on the source itself.
                ValueExpressionAST::Aggregate {
                    attr: fineprint_dsl::expr::AggregateAttr::Counters,
                    selector: sel,
                    ..
                } => matches!(sel.as_ref(), ObjectSelectorAST::Filter(f)
                if matches!(f.zones.as_deref(), None | Some([Zone::Battlefield]))
                    && matches!(f.predicate.as_deref(), Some(PredicateAST::SameAs {
                        reference: ReferenceAST::SelfRef
                    }))),
                // CR 613.1. Cards in other zones; what they are isn't changed there by `a`.
                ValueExpressionAST::Count(sel) => {
                    exile_facts(sel)
                        || matches!(sel.as_ref(),ObjectSelectorAST::Filter(f)
                        if f.zones.as_deref() == Some(&[Zone::Graveyard])
                            && f.count.is_none()
                            && f.ordering.is_none()
                            && match f.predicate.as_deref() {
                                Some(PredicateAST::And(ps)) => {
                                    ps.iter().any(|p| matches!(p, PredicateAST::OwnedBy { .. }))
                                        && ps.iter().all(counts_in_graveyard)
                                }
                                Some(p) => matches!(p, PredicateAST::OwnedBy { .. }),
                                None => false,
                            })
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn counts_in_graveyard(p: &PredicateAST) -> bool {
    matches!(
        p,
        PredicateAST::OwnedBy { .. }
            | PredicateAST::IsCreature
            | PredicateAST::IsLand
            | PredicateAST::HasCardType { .. }
            | PredicateAST::HasSubtype { .. }
            | PredicateAST::HasSupertype { .. }
    )
}

/// The card types and subtypes that a count of permanents asks for, by name.
#[derive(Default)]
struct CountedTypes {
    card: BTreeSet<String>,
    sub: BTreeSet<String>,
}

impl CountedTypes {
    /// Adds what `p` asks for. False if it asks for anything that layers four and five decide and
    /// that isn't one of these, or for the absence of one.
    fn read(&mut self, p: &PredicateAST) -> bool {
        use fineprint_dsl::expr::WordRef::Name;
        match p {
            PredicateAST::And(ps) | PredicateAST::Or(ps) => ps.iter().all(|p| self.read(p)),
            PredicateAST::ControlledBy { .. } | PredicateAST::OwnedBy { .. } => supported(p),
            PredicateAST::Not(p) => match p.as_ref() {
                PredicateAST::ControlledBy { .. }
                | PredicateAST::OwnedBy { .. }
                | PredicateAST::IsToken
                | PredicateAST::HasName { .. }
                | PredicateAST::HasNameIn { .. }
                | PredicateAST::SameAs {
                    reference: ReferenceAST::SelfRef,
                } => supported(p),
                _ => false,
            },
            PredicateAST::IsToken
            | PredicateAST::IsPermanent
            | PredicateAST::HasName { .. }
            | PredicateAST::HasNameIn { .. }
            | PredicateAST::Tapped
            | PredicateAST::Untapped
            | PredicateAST::SameAs {
                reference: ReferenceAST::SelfRef,
            } => true,
            PredicateAST::IsCreature => self.noted(false, "Creature"),
            PredicateAST::IsLand => self.noted(false, "Land"),
            PredicateAST::HasCardType { value: Name(n) } => self.noted(false, n),
            PredicateAST::HasSubtype { value: Name(n) } => self.noted(true, n),
            _ => false,
        }
    }

    fn noted(&mut self, subtype: bool, name: &str) -> bool {
        let types = if subtype {
            &mut self.sub
        } else {
            &mut self.card
        };
        types.insert(name.to_owned());
        true
    }

    /// Whether `m` can't take one of these types from an object.
    fn kept_by(&self, m: &Modification) -> bool {
        let named = |key: &str| {
            let list = m.params.get(key).and_then(serde_json::Value::as_array);
            list.map(|l| l.iter().filter_map(|v| v.as_str()).collect::<BTreeSet<_>>())
        };
        let within = |types: &BTreeSet<String>, key: &str| {
            named(key).is_some_and(|l| types.iter().all(|t| l.contains(t.as_str())))
        };
        match m.op.as_str() {
            "ADD_TYPES" | "SET_NAME" | "ADD_CARD_NAMES" | "ADD_COLORS" | "SET_COLORS" => true,
            "REMOVE_CARD_TYPES" => {
                self.sub.is_empty()
                    && named("cardTypes")
                        .is_some_and(|l| self.card.iter().all(|t| !l.contains(t.as_str())))
            }
            // CR 205.1a. Subtypes stand under card types, so both lists have to keep them.
            "SET_TYPES" => {
                self.card.is_empty() && self.sub.is_empty()
                    || (named("cardTypes").is_none() || within(&self.card, "cardTypes"))
                        && (self.sub.is_empty() || within(&self.sub, "subtypes"))
                        && !m.params.contains_key("chosenSubtype")
            }
            _ => self.card.is_empty() && self.sub.is_empty(),
        }
    }
}

/// CR 611.3a, 613.6. Whether `condition` is settled for effects of layers three to five because it
/// asks for at least a number of permanents that these effects can only leave as many or make more.
/// It is read from the board without the effects first, so they never hold themselves up.
fn settled_by_count(condition: &PredicateAST, effects: &[StaticEffect]) -> bool {
    use fineprint_dsl::expr::Cmp;
    fn on_board(sel: &ObjectSelectorAST) -> Option<&PredicateAST> {
        match sel {
            ObjectSelectorAST::Filter(f)
                if f.count.is_none()
                    && f.ordering.is_none()
                    && matches!(f.zones.as_deref(), None | Some([Zone::Battlefield])) =>
            {
                f.predicate.as_deref()
            }
            _ => None,
        }
    }
    let kept = |types: &CountedTypes| {
        effects.iter().all(|e| match e {
            StaticEffect::Char(c) if matches!(c.layer, Layer::L3 | Layer::L4 | Layer::L5) => {
                types.kept_by(&c.modification)
            }
            _ => true,
        })
    };
    match condition {
        PredicateAST::And(ps) | PredicateAST::Or(ps) => ps
            .iter()
            .all(|p| settled_early(p) || settled_by_count(p, effects)),
        PredicateAST::Compare { cmp, lhs, rhs } => {
            let (ValueExpressionAST::Count(sel), ValueExpressionAST::Literal(_)) =
                (lhs.as_ref(), rhs.as_ref())
            else {
                return false;
            };
            let mut types = CountedTypes::default();
            on_board(sel).is_some_and(|p| types.read(p))
                && kept(&types)
                // Without a type in question the number is that of layer two.
                && (matches!(cmp, Cmp::Ge | Cmp::Gt)
                    || types.card.is_empty() && types.sub.is_empty())
        }
        PredicateAST::Controls { selector, player } => {
            let mut types = CountedTypes::default();
            matches!(
                player,
                None | Some(PlayerSelectorAST::Ref(
                    ReferenceAST::Controller | ReferenceAST::EachOpponent
                ))
            ) && on_board(selector).is_some_and(|p| types.read(p))
                && kept(&types)
        }
        PredicateAST::Not(p) => {
            // The same, turned round: only what no type decides.
            let mut types = CountedTypes::default();
            match p.as_ref() {
                PredicateAST::Compare { lhs, .. } => match lhs.as_ref() {
                    ValueExpressionAST::Count(sel) => {
                        settled_by_count(p, effects)
                            && on_board(sel).is_some_and(|p| types.read(p))
                            && types.card.is_empty()
                            && types.sub.is_empty()
                    }
                    _ => false,
                },
                _ => false,
            }
        }
        _ => false,
    }
}

/// The static ability that `ability` is. MAX_SPEED and INFINITY are written as keywords whose
/// expansion is one conditional static ability that grants another ability to its own object
/// (CR 702.178a, 702.186b), SOLVED can hold a static ability (CR 702.169b), and LIVING_METAL is one
/// (CR 702.161a). DASH and BLITZ have one with a condition, which gives haste (CR 702.109a,
/// 702.152a). The keyword stays the ability that generates the effect.
fn static_of(ability: &AbilityAST) -> Option<Cow<'_, StaticAbilityAST>> {
    match ability {
        AbilityAST::Static(a) => Some(Cow::Borrowed(a)),
        AbilityAST::Keyword(k)
            if is_conditional_grant(&k.keyword)
                || matches!(
                    k.keyword.as_str(),
                    "SOLVED" | "LIVING_METAL" | "DASH" | "BLITZ"
                ) =>
        {
            let expansion = crate::keywords::ALL_KEYWORDS.expand(k).ok()?;
            expansion.abilities.into_iter().find_map(|a| match a {
                AbilityAST::Static(a)
                    if !matches!(k.keyword.as_str(), "DASH" | "BLITZ")
                        || a.base.condition.is_some() =>
                {
                    Some(Cow::Owned(a))
                }
                _ => None,
            })
        }
        _ => None,
    }
}

/// Whether the keyword `id` grants an ability only while a condition is true ([`static_of`]).
pub(crate) fn is_conditional_grant(id: &str) -> bool {
    matches!(id, "MAX_SPEED" | "INFINITY")
}

/// CR 611.3a, 613.1. Why the characteristic effects of `a` can't follow its condition: the
/// condition may read what those effects change, so it isn't settled before their layer.
fn condition_fault(a: &StaticAbilityAST) -> Option<String> {
    let characteristic = a.effects.iter().any(|e| matches!(e, StaticEffect::Char(_)));
    let installed = a.base.functions_in.as_deref().is_none_or(|zones| {
        zones
            .iter()
            .any(|z| matches!(z, Zone::Battlefield | Zone::Graveyard))
    });
    (characteristic && installed && a.base.condition.is_some() && gate(a).is_none())
        .then(|| unsupported("STATIC condition isn't settled before the layer of its effects"))
}

// CR 113.6b. Graveyard sources must opt in. A card's ordinary battlefield
// abilities and any cast permission on it belong to different passes.
fn yard_ability(a: &StaticAbilityAST) -> bool {
    a.base.functions_in.as_deref() == Some(&[Zone::Graveyard])
        && a.effects.iter().any(|e| matches!(e, StaticEffect::Char(_)))
}

// CR 113.6b. "As long as this is on the stack, each creature has ...": a spell that gives
// permanents abilities. What a spell does to itself or to other spells belongs to other passes.
fn stack_ability(a: &StaticAbilityAST) -> bool {
    a.base.functions_in.as_deref() == Some(&[Zone::Stack])
        && a.effects.iter().all(|e| {
            matches!(e, StaticEffect::Char(c) if c.layer == Layer::L6
            && c.modification.op == "ADD_ABILITY"
            && matches!(&c.affected, DslAffected::Selector(ObjectSelectorAST::Filter(f))
                if f.zones.as_deref() == Some(&[Zone::Battlefield])))
        })
}

fn stack_sources(board: &Board<'_>) -> Vec<ObjectId> {
    let mut found = board.zones.contents(ZoneId::Stack);
    found.retain(|&id| {
        board.zones.object(id).is_some_and(|o| !o.face_down)
            && board.world.base(id).is_some_and(|base| {
                (base.characteristics.abilities.iter())
                    .any(|a| static_of(a).is_some_and(|s| stack_ability(&s)))
            })
    });
    found
}

fn yard_sources(board: &Board<'_>) -> Vec<ObjectId> {
    board
        .game
        .turn_order()
        .iter()
        .flat_map(|&p| board.zones.contents(ZoneId::Graveyard(p)))
        .filter(|&id| {
            board.world.base(id).is_some_and(|base| {
                base.characteristics
                    .abilities
                    .iter()
                    .any(|a| static_of(a).is_some_and(|s| yard_ability(&s)))
            })
        })
        .collect()
}

fn layer_one_changes(game: &GameState) -> bool {
    game.effects()
        .iter()
        .any(|(_, effect)| matches!(effect.layer, Layer::L1a | Layer::L1b))
        || full_texts(game)
}

/// Whether some object has the full text of a card (`HAS_FULL_TEXT`).
fn full_texts(game: &GameState) -> bool {
    game.effects()
        .iter()
        .any(|(_, e)| matches!(e.modification, LayerModification::SetFullText(_)))
}

// CR 611.3a, 613.1f, 613.7a. A granted ability belongs to its
// recipient. The order record distinguishes otherwise identical grants,
// gives the actual affected set, and respects removal, copying and lock-in.
fn has_characteristic_effect(ability: &AbilityAST) -> bool {
    static_of(ability).is_some_and(|a| a.effects.iter().any(|p| matches!(p, StaticEffect::Char(_))))
}

fn grants_characteristics(effect: &ContinuousEffect) -> bool {
    matches!(&effect.modification, LayerModification::AddAbility(a) if has_characteristic_effect(a))
}

fn installed_by_host(game: &GameState, id: EffectId, effect: &ContinuousEffect) -> bool {
    match effect.origin {
        // Reinstall only effects produced by this layer compiler. An
        // external effect can also have a printed generator (e.g. a
        // rule-only ability). Layer 1 may suppress its source temporarily
        // without erasing the registered effect or changing its id.
        EffectOrigin::Static { granted_at: None } => {
            // A printed effect without a source cannot survive a rebuild.
            // In particular, removing a perpetual ability on the stack
            // must not leave its last incarnation installed (CR 611.3b).
            effect.source.is_none()
                || game.effect_generators().get(&id).is_some_and(|link| {
                    has_characteristic_effect(&link.ability)
                        || matches!(&link.ability, AbilityAST::Static(a)
                    if a.effects.iter().any(|part| graveyard_selector(part).is_some()))
                })
        }
        // Standalone external effects without a generator remain external.
        EffectOrigin::Static {
            granted_at: Some(_),
        } => game
            .effect_generators()
            .get(&id)
            .is_some_and(|link| has_characteristic_effect(&link.ability)),
        EffectOrigin::Resolved => false,
    }
}

/// The most static abilities installed that effects of other granted static abilities add. Abilities
/// that n objects give each other through d grants number n to the power of d, and a definition is
/// untrusted, so the rest is left out with a fault.
const MAX_NESTED_GRANTS: usize = 64;

/// An ability, and the effect that adds it with its timestamp.
type Granted<'a> = (&'a AbilityAST, Option<(EffectId, Timestamp)>);

/// The static abilities that effects in layer 6 add to each object, with the effect that adds each
/// one and its timestamp (CR 613.1f, 613.7a). An ability of `known` isn't listed again.
fn granted_characteristics<'a>(
    game: &'a GameState,
    env: &GameEnvironment<'_>,
    known: &BTreeSet<(ObjectId, EffectId)>,
) -> BTreeMap<ObjectId, Vec<Granted<'a>>> {
    let mut grants = BTreeMap::<ObjectId, Vec<_>>::new();
    let Some(end) = Layer::ALL.iter().position(|l| *l == Layer::L6) else {
        return grants;
    };
    let evaluated = super::board::run_board(
        game.effects(),
        env,
        super::board::universe_known(env),
        &Layer::ALL[..=end],
    );
    for (id, (_, steps)) in evaluated {
        for step in steps {
            if step.applied
                && step.layer == Layer::L6
                && let super::OrderItem::Effect(eid) = step.item
                && let Some(e) = game.effects().get(eid)
                && grants_characteristics(e)
                && !known.contains(&(id, eid))
                && let LayerModification::AddAbility(a) = &e.modification
            {
                grants
                    .entry(id)
                    .or_default()
                    .push((a, Some((eid, e.timestamp))));
            }
        }
    }
    grants
}

// A currently false condition has no installed generator. Check the source
// too, so changes of control and type can turn an inactive bonus on.
fn needs_values(board: &Board<'_>, game: &GameState) -> bool {
    // An acquired ability can start out inactive. Printed abilities alone
    // cannot tell whether a conditional generator could turn on later.
    layer_one_changes(game)
        || game.effects().iter().any(|(id, e)| {
            grants_characteristics(e)
                || (matches!(
                    e.origin,
                    EffectOrigin::Static {
                        granted_at: Some(_)
                    }
                ) && installed_by_host(game, id, e))
        })
        || game
            .effect_generators()
            .values()
            .any(|link| counts_objects(&link.ability))
        || !yard_sources(board).is_empty()
        // It starts and ends with a move of the spell that no permanent takes part in.
        || !stack_sources(board).is_empty()
        || game
            .effect_generators()
            .values()
            .any(|link| static_of(&link.ability).is_some_and(|a| stack_ability(&a)))
        || board.permanents.ids().into_iter().any(|id| {
            board.world.base(id).is_some_and(|base| {
                base.characteristics.abilities.iter().any(|ability| {
                    static_of(ability)
                        .is_some_and(|a| gate(&a).is_some() || has_donor_activations(&a))
                })
            })
        })
}

// CR 611.3, 613.6, 613.7a: install each ability as a group with its source's final stamp.
// Rebuild after SBA batches so departed sources, text changes and counts never go stale.
// With `strict` the first ability that can't be carried out is the error. Otherwise only a
// broken invariant is one, and such abilities are left out one by one.
pub(crate) fn rebuild(board: &Board<'_>, strict: bool) -> Result<(GameState, Skipped), String> {
    let (game, mut skipped) = install(board, strict, None)?;
    if !needs_values(board, &game) {
        return Ok((game, skipped));
    }
    // CR 613.1, 613.4: a count applied in layer 7 reads its objects after layers 1-6 with every
    // static ability installed. Both installs start from `board.game`, so the ids are the same.
    let values = count_values(&Board {
        game: &game,
        ..*board
    });
    let (game, more) = install(board, strict, Some(&values))?;
    skipped.extend(more);
    // A conditional name, type or color change can enable or disable later gates.
    // Its own condition is independent of layers four through seven.
    let game = if game.effect_generators().values().any(|link| {
        matches!(&link.ability, AbilityAST::Static(a) if a.base.condition.is_some()
            && a.effects.iter().any(|e| matches!(e,StaticEffect::Char(c) if matches!(c.layer, Layer::L3 | Layer::L4 | Layer::L5))))
    }) {
        let values = count_values(&Board {
            game: &game,
            ..*board
        });
        let (updated, more) = install(board, strict, Some(&values))?;
        skipped.extend(more);
        updated
    } else {
        game
    };
    // A conditional layer-six grant was absent on the provisional board.
    // Gates read only earlier layers. Once they are decided, layer-seven
    // counts can read the granted keywords without a fixed-point loop.
    let generators = game.effect_generators();
    let conditional_grant = generators.values().any(|link| {
        static_of(&link.ability).is_some_and(|a| {
            a.base.condition.is_some()
                && a.effects
                    .iter()
                    .any(|e| matches!(e, StaticEffect::Char(c) if c.layer == Layer::L6))
        })
    });
    if conditional_grant
        && generators
            .values()
            .any(|link| counts_objects(&link.ability))
    {
        let values = count_values(&Board {
            game: &game,
            ..*board
        });
        let (game, more) = install(board, strict, Some(&values))?;
        skipped.extend(more);
        return Ok((game, skipped));
    }
    Ok((game, skipped))
}

fn has_donor_activations(a: &StaticAbilityAST) -> bool {
    a.effects.iter().any(
        |p| matches!(p,StaticEffect::Char(c) if matches!(c.modification.op.as_str(),"GAIN_GRAVEYARD_ACTIVATIONS"|"GAIN_LINKED_ACTIVATIONS"|"GAIN_ACTIVATIONS"|SET_CONTROLLER) || reads_other_cards(&c.modification.op)),
    )
}

/// Whether a static ability needs the provisional evaluated board.
fn counts_objects(ability: &AbilityAST) -> bool {
    let AbilityAST::Static(a) = ability else {
        return false;
    };
    a.effects.iter().any(|e| {
        let StaticEffect::Char(c) = e else {
            return false;
        };
        if matches!(
            c.modification.op.as_str(),
            "GAIN_GRAVEYARD_ACTIVATIONS"
                | "GAIN_LINKED_ACTIVATIONS"
                | "GAIN_ACTIVATIONS"
                | SET_CONTROLLER
        ) || reads_other_cards(&c.modification.op)
            || matches!(&c.affected,DslAffected::Selector(sel) if attachment_filter(sel))
        {
            return true;
        }
        reads_variable_stat(c)
    })
}

/// CR 611.3a, 613.5: a static count is never locked in. Recompiles when a control, type or
/// counter change without a zone change left an installed count out of date; `None` if every
/// installed effect is still correct (the state, its ids included, then stays as it is).
pub(crate) fn recount(board: &Board<'_>) -> Result<(Option<GameState>, Skipped), String> {
    if !needs_values(board, board.game) {
        return Ok((None, Skipped::new()));
    }
    reinstall(board)
}

/// CR 611.3a, 611.3b: brings the static effects up to date after `changed` permanents got
/// another face, controller, set of components or phased status with no zone change. Recompiles
/// only if one of them has or had a static effect, or a count may have changed. `None` as in
/// [`recount`].
pub(crate) fn refresh(
    board: &Board<'_>,
    changed: &[ObjectId],
) -> Result<(Option<GameState>, Skipped), String> {
    let had = board.game.effects().iter().any(|(id, e)| {
        installed_by_host(board.game, id, e) && e.source.is_some_and(|s| changed.contains(&s))
    });
    let has = |id: &ObjectId| {
        board.world.base(*id).is_some_and(|b| {
            let mut abilities = b.characteristics.abilities.iter();
            abilities.any(|a| static_of(a).is_some())
        })
    };
    if had || changed.iter().any(has) {
        reinstall(board)
    } else {
        recount(board)
    }
}

/// [`rebuild`], or `None` if that installs exactly the effects installed now.
fn reinstall(board: &Board<'_>) -> Result<(Option<GameState>, Skipped), String> {
    let installed = |game: &GameState| -> Vec<_> {
        game.effects()
            .iter()
            .filter(|(id, e)| installed_by_host(game, *id, e))
            .map(|(id, e)| (e.clone(), game.effect_generators().get(&id).cloned()))
            .collect()
    };
    let (game, skipped) = rebuild(board, false)?;
    let changed = installed(&game) != installed(board.game);
    Ok((changed.then_some(game), skipped))
}

/// CR 607.2d. The words chosen for `source` that a power or toughness of `a` can count by. An object
/// without such a choice has a word that nothing matches. `None` if nothing
/// was chosen and no value of `a` counts.
fn chosen_words(
    board: &Board<'_>,
    source: ObjectId,
    a: &StaticAbilityAST,
) -> Option<Vec<fineprint_dsl::text::TextToken>> {
    use fineprint_dsl::text::{RewritableCategory as Category, TextToken};
    let hidden = board.zones.object(source).is_none_or(|o| o.face_down)
        || board
            .permanents
            .get(source)
            .is_none_or(|p| p.status().face_down);
    let memory = board
        .memories
        .filter(|_| !hidden)
        .and_then(|m| m.get(source));
    let chosen = |key: &str| memory?.choice(key)?.word();
    let counts = |e: &StaticEffect| matches!(e, StaticEffect::Char(c) if reads_variable_stat(c));
    if !a.effects.iter().any(counts)
        && !crate::memory::CHOSEN_WORDS
            .iter()
            .any(|key| chosen(key).is_some())
    {
        return None;
    }
    let word = |key: &str| TextToken::Word {
        id: key.to_owned(),
        category: match key {
            "chosenColor" | "chosenColor2" => Category::ColorWord,
            "chosenName" | "chosenName2" | "chosenName3" => Category::CardName,
            _ => Category::CreatureType,
        },
        value: (chosen(key).filter(|w| !w.is_empty()))
            .unwrap_or("-")
            .to_owned(),
    };
    Some(crate::memory::CHOSEN_WORDS.map(word).into())
}

impl Live<'_> {
    /// Every "of a noted creature type" in `value` becomes one of the types noted for the source.
    fn settle_noted(&self, value: &mut serde_json::Value) {
        use serde_json::{Value, json};
        match value {
            Value::Object(map)
                if map.get("pred").is_some_and(|p| p == "HAS_SUBTYPE")
                    && map.get("value") == Some(&json!({"textToken": "notedType"})) =>
            {
                let memory = self
                    .ctx
                    .source
                    .filter(|id| self.board.zones.object(*id).is_some_and(|o| !o.face_down))
                    .and_then(|id| self.board.memories?.get(id));
                let noted: Vec<Value> = memory
                    .into_iter()
                    .flat_map(crate::memory::Memory::choices)
                    .filter_map(|(key, _)| key.strip_prefix(crate::memory::NOTED_TYPE))
                    .map(|name| json!({"pred":"HAS_SUBTYPE","value":{"name":name}}))
                    .collect();
                *value = if noted.is_empty() {
                    json!({"pred":"HAS_SUBTYPE","value":{"name":"-"}})
                } else {
                    json!({"op":"OR","conditions":noted})
                };
            }
            Value::Object(map) => map.values_mut().for_each(|v| self.settle_noted(v)),
            Value::Array(items) => items.iter_mut().for_each(|v| self.settle_noted(v)),
            _ => {}
        }
    }
}

/// CR 607.2d. Every word in `value` that was chosen for the source becomes a plain one.
fn settle_words(value: &mut serde_json::Value, text: &TextTokenStream) {
    use fineprint_dsl::text::TextToken;
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let key = (map.len() == 1)
                .then(|| map.get("textToken").and_then(Value::as_str))
                .flatten()
                .filter(|key| crate::memory::CHOSEN_WORDS.contains(key));
            if let Some(key) = key {
                let word = match text.find(key) {
                    Some(TextToken::Word { value, .. }) => value.as_str(),
                    _ => "-",
                };
                *value = serde_json::json!({"name": word});
            } else {
                map.values_mut().for_each(|v| settle_words(v, text));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| settle_words(v, text)),
        _ => {}
    }
}

/// `text` with those of `words` whose ids it doesn't have.
fn with_words(
    text: TextTokenStream,
    words: Vec<fineprint_dsl::text::TextToken>,
) -> Result<TextTokenStream, String> {
    let mut tokens = text.tokens().to_vec();
    for word in words {
        if text.find(word.id()).is_none() {
            tokens.push(word);
        }
    }
    TextTokenStream::new(tokens).map_err(|e| unsupported(format!("STATIC chosen word: {e}")))
}

/// Installs every static ability, reading counted objects from `values` (their base if absent).
fn install(
    board: &Board<'_>,
    strict: bool,
    values: Option<&CountValues>,
) -> Result<(GameState, Skipped), String> {
    let mut skipped = Skipped::new();
    let mut game = board.game.clone();
    for (id, effect) in board.game.effects().iter() {
        if installed_by_host(board.game, id, effect) {
            game.remove_effect(id);
        }
    }
    // CR 613.7a, 613.7d. A change into or out of a graveyard
    // rebuilds the board. Keep a single entry stamp through recounts,
    // including when a source's condition is initially false.
    let graves = if strict {
        Vec::new()
    } else {
        yard_sources(board)
    };
    let spells = if strict {
        Vec::new()
    } else {
        stack_sources(board)
    };
    for &id in graves.iter().chain(&spells) {
        if game.timestamps().object_timestamp(id).is_none() {
            game.stamp_object(id, super::StampReason::EntersZone)
                .map_err(|e| unsupported(format!("STATIC graveyard timestamp: {e}")))?;
        }
    }
    install_copies(board, &mut game, &mut skipped)?;
    // CR 613.2c, 707.2, 707.9a. Copying and face-down status replace
    // the printed characteristics before later static effects are compiled.
    // Compute the whole prefix once, never the later conditional layers.
    let copied = layer_one_changes(&game).then(|| {
        let env = GameEnvironment::new(&game, board.world);
        super::board::run_board(
            game.effects(),
            &env,
            super::board::universe_known(&env),
            if full_texts(&game) {
                &[Layer::L1a, Layer::L1b, Layer::L2, Layer::L3]
            } else {
                &[Layer::L1a, Layer::L1b]
            },
        )
    });
    // CR 612.1: read later selectors from the text after all layer 3 changes. No
    // earlier-layer operations or text-dependent layer 3 selectors are supported.
    // Each later pass installs the static abilities that the effects of the pass before it add. An
    // ability is larger than one that it grants, so the passes end; `nested` bounds their work.
    let mut passes = VecDeque::from([(true, false), (false, false), (false, true)]);
    let mut expanded = BTreeSet::new();
    let (mut generation, mut nested) = (0, 0);
    while let Some((text_pass, grant_pass)) = passes.pop_front() {
        if grant_pass
            && !game
                .effects()
                .iter()
                .any(|(_, e)| grants_characteristics(e))
        {
            continue;
        }
        let mut again = false;
        let before = game.clone();
        let env = GameEnvironment::new(&before, board.world);
        let grants = if grant_pass {
            let grants = granted_characteristics(&before, &env, &expanded);
            if grants.is_empty() {
                continue;
            }
            generation += 1;
            grants
        } else {
            BTreeMap::new()
        };
        // CR 114.4, 901.7, 904.8. Public supplementary objects and emblems.
        let commands = board
            .zones
            .contents(crate::zones::ZoneId::Command)
            .into_iter()
            .filter(|&id| {
                !strict
                    && board.zones.object(id).is_some_and(|o| !o.face_down)
                    && board.world.base(id).is_some_and(|b| {
                        b.characteristics.emblem_profile()
                            || b.characteristics.card_types.iter().any(|ty| {
                                matches!(
                                    ty.as_str(),
                                    "Plane" | "Phenomenon" | "Scheme" | "Persona" | "Intrigue"
                                )
                            })
                    })
            });
        for source in board
            .permanents
            .ids()
            .into_iter()
            .chain(commands)
            .chain(graves.iter().copied())
            .chain(spells.iter().copied())
        {
            let permanent = board.permanents.get(source);
            if permanent.is_some_and(|p| p.status().phased_out) {
                continue;
            }
            let base = board
                .world
                .base(source)
                .ok_or_else(|| unsupported("STATIC source layout"))?;
            let source_zone = if permanent.is_some() {
                Zone::Battlefield
            } else if board
                .zones
                .object(source)
                .is_some_and(|o| o.zone.kind() == ZoneKind::Graveyard)
            {
                Zone::Graveyard
            } else if spells.contains(&source) {
                Zone::Stack
            } else {
                Zone::Command
            };
            let Some(controller) = values
                .and_then(|v| v.get(&source)?.controller)
                .or_else(|| permanent.map(|p| p.controller()))
                .or(base.controller)
                .or_else(|| {
                    (source_zone == Zone::Graveyard)
                        .then(|| board.world.owner(source))
                        .flatten()
                })
            else {
                continue;
            };
            let mut ctx = EvalContext::new(controller);
            ctx.source = Some(source);
            let source_chars = copied
                .as_ref()
                .and_then(|v| v.get(&source))
                .map_or(&base.characteristics, |(live, _)| &live.characteristics);
            let reworded = reworded(&game, source, source_chars);
            let source_chars = reworded.as_ref().unwrap_or(source_chars);
            let printed = source_chars
                .abilities
                .iter()
                .filter(|_| !grant_pass)
                .map(|a| (a, None));
            let granted = grants.get(&source).into_iter().flatten().copied();
            for (ability, grant) in printed.chain(granted) {
                let Some(a) = static_of(ability) else {
                    continue;
                };
                let a = a.as_ref();
                if grant.is_none() && CopyOf::of(a).is_some() {
                    continue;
                }
                let granted_at = grant.map(|(_, at)| at);
                if let Some((by, _)) = grant {
                    expanded.insert((source, by));
                }
                // CR 113.6b. A static ability expressly limited to another
                // zone is inactive here, including in strict scenario runs.
                if a.base
                    .functions_in
                    .as_deref()
                    .is_some_and(|zones| !zones.contains(&source_zone))
                    || source_zone == Zone::Graveyard && !yard_ability(a)
                    || source_zone == Zone::Stack && !stack_ability(a)
                {
                    continue;
                }
                // Non-characteristic effects are compiled by the match host's other passes.
                let zone_effect = !strict && has_zone_effect(a, source_zone);
                if !strict
                    && !zone_effect
                    && !a.effects.iter().any(|e| matches!(e, StaticEffect::Char(_)))
                {
                    continue;
                }
                // An ability that can't be carried out is left out alone.
                let mut leave_out = |why: String| {
                    if strict {
                        return Err(why);
                    }
                    skipped.insert((source, a.base.ability_id.clone()), why);
                    Ok(())
                };
                if grant.is_some() {
                    if let Some(why) = grant_too_late(a) {
                        leave_out(why)?;
                        continue;
                    }
                    nested += usize::from(generation > 1);
                    if nested > MAX_NESTED_GRANTS {
                        leave_out(unsupported("too many nested grants of static abilities"))?;
                        continue;
                    }
                }
                let gate = gate(a);
                if (a.base.condition.is_some() && (gate.is_none() || source_zone == Zone::Command))
                    || a.base
                        .functions_in
                        .as_deref()
                        .is_some_and(|z| z != [source_zone])
                    || a.effects.is_empty()
                {
                    leave_out(unsupported("STATIC condition, zone or empty effects"))?;
                    continue;
                }
                if a.effects.iter().any(changes_text) != text_pass {
                    continue;
                }
                let text = if text_pass || before.effects().is_empty() {
                    source_chars.rules_text.clone()
                } else {
                    evaluate(before.effects(), &env, source)
                        .map_err(|e| unsupported(format!("STATIC text: {e}")))?
                        .characteristics
                        .rules_text
                };
                let text = match chosen_words(board, source, a) {
                    Some(words) => with_words(text, words)?,
                    None => text,
                };
                if let Some(guard) = gate {
                    let Some(values) = values else { continue };
                    let cond = match super::resolve_predicate_words(guard, &text) {
                        Ok(cond) => cond,
                        Err(e) => {
                            leave_out(unsupported(format!("STATIC condition: {e}")))?;
                            continue;
                        }
                    };
                    let env = StaticEnv {
                        board,
                        values: Some(values),
                        whole_library: false,
                    };
                    let Some(subject) = env.object(source) else {
                        continue;
                    };
                    // CR 702.178b. A card outside the battlefield has no controller, so
                    // `controller` is its owner there.
                    let mut links = Vec::new();
                    gate_links(&cond, &mut links);
                    let mut linked = Cow::Borrowed(&ctx);
                    for link in links {
                        let found = board
                            .starting
                            .map_or_else(Vec::new, |facts| facts.linked_exiles(source, link));
                        linked.to_mut().linked.insert(
                            link.to_owned(),
                            found.into_iter().map(Referent::Object).collect(),
                        );
                    }
                    match eval_predicate_object(&env, &linked, &cond, &subject) {
                        Ok(true) => (),
                        Ok(false) => continue,
                        Err(e) => {
                            leave_out(unsupported(format!("STATIC control condition: {e}")))?;
                            continue;
                        }
                    }
                }
                let timestamp = game
                    .timestamps()
                    .object_timestamp(source)
                    .ok_or_else(|| unsupported("unstamped STATIC source"))?;
                let origin = EffectOrigin::Static { granted_at };
                let timestamp = super::static_effect_timestamp(timestamp, &origin);
                // CR 607.2a. What the amounts of the ability count.
                let mut linked = Cow::Borrowed(&ctx);
                let links = a.base.link_ids.iter().flatten();
                for link in links.filter(|l| l.starts_with("action.linked.exiled.")) {
                    let found = board
                        .starting
                        .map_or_else(Vec::new, |facts| facts.linked_exiles(source, link));
                    linked.to_mut().linked.insert(
                        link.clone(),
                        found.into_iter().map(Referent::Object).collect(),
                    );
                }
                let live = Live {
                    board,
                    ctx: &linked,
                    text: &text,
                    values,
                };
                let how = Reading {
                    zone_effect,
                    text_pass: Some(text_pass),
                    strict,
                };
                let part = |p: Part<'_>| {
                    (
                        ContinuousEffect {
                            source: Some(source),
                            controller,
                            timestamp,
                            layer: p.layer,
                            is_cda: p.is_cda,
                            origin: origin.clone(),
                            affected: match p.affected {
                                // CR 113.6b, 702.178b. In a graveyard the source isn't a
                                // permanent that the selector could find.
                                Affected::Selector(ObjectSelectorAST::Ref(
                                    ReferenceAST::SelfRef,
                                )) if source_zone == Zone::Graveyard => {
                                    Affected::Objects([source].into())
                                }
                                affected => affected,
                            },
                            modification: p.modification,
                        },
                        Some(GeneratingAbility::new(source, ability.clone())),
                    )
                };
                let parts = group_parts(&live, &a.effects, how)
                    .map(|parts| parts.into_iter().map(part).collect());
                let registered = parts.and_then(|parts: Vec<_>| {
                    // CR 611.3a. An empty set of donors generates no grants.
                    if parts.is_empty() && has_donor_activations(a) {
                        return Ok(Vec::new());
                    }
                    game.register_effect_group(&env, parts)
                        .map_err(|e| unsupported(format!("STATIC group: {e}")))
                });
                match registered {
                    Ok(ids) => {
                        again |= grant_pass
                            && ids.iter().any(|id| {
                                game.effects().get(*id).is_some_and(grants_characteristics)
                            })
                    }
                    Err(why) => leave_out(why)?,
                }
            }
        }
        if again {
            passes.push_back((false, true));
        }
    }
    Ok((game, skipped))
}

/// Whether `p` applies in layer 3 (CR 613.1c).
fn changes_text(p: &StaticEffect) -> bool {
    matches!(p, StaticEffect::Char(c) if c.layer == Layer::L3)
}

/// How the effects of one ability or instruction form a group (CR 613.6).
struct Reading {
    /// Whether [`graveyard_selector`] parts join it.
    zone_effect: bool,
    /// For a static ability, whether it is installed with those that change text. All of its
    /// effects must belong there. `None` for a resolved effect.
    text_pass: Option<bool>,
    /// Whether an effect that belongs to no layer is an error.
    strict: bool,
}

/// One effect in one layer.
struct Part<'a> {
    /// The operation that the definition names.
    op: &'a str,
    layer: Layer,
    is_cda: bool,
    affected: Affected,
    modification: LayerModification,
}

/// The zone in which cards can use the ability that a static ability adds with `m`: the hand or the
/// graveyard for a keyword whose alternative cost or special action the host offers there (CR 116.2,
/// 118.9), otherwise the battlefield. Madness isn't one: the exiled card no longer has a grant.
fn granted_domain(m: &fineprint_dsl::ability::Modification, sel: &ObjectSelectorAST) -> Zone {
    let stated = match sel {
        ObjectSelectorAST::Filter(f) => match f.zones.as_deref() {
            Some([zone]) => Some(*zone),
            _ => None,
        },
        _ => None,
    };
    let name = match m.op.as_str() {
        "GRANT_SCAVENGE_AT_MANA_COST" if !m.params.contains_key("keyword") => {
            return Zone::Graveyard;
        }
        "ADD_KEYWORD" => m.params.get("keyword"),
        // CR 113.6. An activated ability that says that it is used from the graveyard.
        "ADD_ABILITY"
            if m.params.get("ability").is_some_and(|a| {
                a.get("kind").is_some_and(|kind| kind == "ACTIVATED")
                    && a.get("functionsIn") == Some(&serde_json::json!(["GRAVEYARD"]))
            }) =>
        {
            return Zone::Graveyard;
        }
        // CR 113.6. An ability that says that it works in exile.
        "ADD_ABILITY"
            if m.params.get("ability").is_some_and(|a| {
                a.get("kind")
                    .is_some_and(|kind| kind == "ACTIVATED" || kind == "TRIGGERED")
                    && a.get("functionsIn") == Some(&serde_json::json!(["EXILE"]))
            }) =>
        {
            return Zone::Exile;
        }
        "ADD_ABILITY" => m
            .params
            .get("ability")
            .filter(|a| a.get("kind").is_some_and(|kind| kind == "KEYWORD"))
            .and_then(|a| a.get("keyword")),
        _ => None,
    };
    match name.and_then(serde_json::Value::as_str) {
        // CR 702.62. Only the abilities that work in exile are given.
        Some("SUSPEND")
            if m.params
                .get("params")
                .or_else(|| m.params.get("ability").and_then(|a| a.get("params")))
                .is_some_and(|p| p.get("countersOnly").is_some()) =>
        {
            Zone::Exile
        }
        Some(
            "SCAVENGE" | "UNEARTH" | "FLASHBACK" | "DISTURB" | "ESCAPE" | "HARMONIZE" | "MAYHEM"
            | "ENCORE" | "RETRACE" | "JUMP_START" | "DREDGE" | "EMBALM" | "ETERNALIZE"
            | "BEAM_ME_UP",
        ) => Zone::Graveyard,
        // CR 113.6, 120.3, 702.88a. Spells deal damage with these and are exiled with that one.
        Some("LIFELINK" | "DEATHTOUCH" | "REBOUND" | "WITHER" | "INFECT")
            if stated == Some(Zone::Stack) =>
        {
            Zone::Stack
        }
        // CR 601.3. A card can be cast for these costs from wherever its player may cast it.
        Some(
            "PROWL" | "FREERUNNING" | "SPECTACLE" | "SURGE" | "BLITZ" | "EMERGE" | "SNEAK"
            | "WEB_SLINGING",
        ) if stated.is_some_and(|zone| {
            matches!(
                zone,
                Zone::Graveyard | Zone::Library | Zone::Exile | Zone::Command
            )
        }) =>
        {
            stated.unwrap_or(Zone::Hand)
        }
        // CR 702.170. Another rule lets a player plot the top card of their library.
        Some("PLOT") if stated == Some(Zone::Library) => Zone::Library,
        // CR 702.49a. The activated ability works from the hand.
        Some("NINJUTSU") if stated == Some(Zone::Hand) => Zone::Hand,
        Some("CYCLING" | "MORPH" | "SUSPEND" | "MIRACLE" | "MADNESS") => Zone::Hand,
        Some(keyword)
            if crate::keywords::cost_kind(keyword)
                == Some(crate::keywords::CostKind::Alternative) =>
        {
            Zone::Hand
        }
        _ => Zone::Battlefield,
    }
}

/// CR 105.3, 113.6b, 205.1b. Types, colors and power can be changed for the objects of one zone off
/// the battlefield.
fn added_type_domain(
    c: &fineprint_dsl::ability::CharacteristicEffect,
    sel: &ObjectSelectorAST,
) -> Zone {
    match sel {
        ObjectSelectorAST::Filter(f)
            if c.layer == Layer::L4
                && (c.modification.op == "ADD_TYPES"
                    || c.modification.op == "SET_TYPES"
                        && c.modification.params.contains_key("chosenSubtype"))
                && ["chosenSubtype", "subtypes", "cardTypes"]
                    .iter()
                    .any(|key| c.modification.params.contains_key(*key))
                || c.layer == Layer::L5
                    && matches!(c.modification.op.as_str(), "ADD_COLORS" | "SET_COLORS")
                // CR 604.3, 613.4c. A card has a power and a toughness in every zone.
                || c.layer == Layer::L7c && c.modification.op == "MODIFY_PT" =>
        {
            match f.zones.as_deref() {
                Some([zone]) if offboard_kind(*zone).is_some() => *zone,
                _ => Zone::Battlefield,
            }
        }
        _ => Zone::Battlefield,
    }
}

/// The zones off the battlefield whose objects a live selector can pick.
fn offboard_kind(zone: Zone) -> Option<ZoneKind> {
    Some(match zone {
        Zone::Hand => ZoneKind::Hand,
        Zone::Graveyard => ZoneKind::Graveyard,
        Zone::Library => ZoneKind::Library,
        Zone::Exile => ZoneKind::Exile,
        Zone::Command => ZoneKind::Command,
        Zone::Stack => ZoneKind::Stack,
        _ => return None,
    })
}

/// The parts of a group in the layers (CR 611.3, 613.6, 613.7a), or why it can't be carried out.
fn group_parts<'a>(
    known: &impl Known,
    effects: &'a [StaticEffect],
    how: Reading,
) -> Result<Vec<Part<'a>>, String> {
    let mut parts = Vec::new();
    for p in effects {
        if let StaticEffect::Rule(rule) = p
            && rule
                .params
                .get("action")
                .is_some_and(|action| action == "ADD_POWER")
        {
            use fineprint_dsl::ability::RuleKind;
            let params = &rule.params;
            let shape = match rule.kind {
                RuleKind::PaymentMethod => {
                    matches!(
                        params.get("method").and_then(|v| v.as_str()),
                        Some("CREW" | "SADDLE")
                    ) && params.len() == 5
                }
                RuleKind::StationSubstitute => params.len() == 4,
                _ => false,
            };
            if !shape
                || rule.cost.is_some()
                || rule.fallback_cost.is_some()
                || !params.get("amount").is_some_and(|raw| match raw.as_u64() {
                    Some(n) => n > 0 && u32::try_from(n).is_ok(),
                    None => {
                        raw.is_object()
                            && serde_json::from_value::<ValueExpressionAST>(raw.clone()).is_ok()
                    }
                })
                || !params
                    .get("players")
                    .is_some_and(|s| serde_json::from_value::<PlayerSelectorAST>(s.clone()).is_ok())
                || !params
                    .get("creatures")
                    .is_some_and(|s| serde_json::from_value::<ObjectSelectorAST>(s.clone()).is_ok())
            {
                return Err(unsupported("invalid ADD_POWER contribution"));
            }
        }
        if how.zone_effect
            && let Some(affected) = graveyard_selector(p)
        {
            parts.push(Part {
                op: "RULE",
                layer: Layer::L6,
                is_cda: false,
                affected,
                modification: LayerModification::RemoveAllAbilities,
            });
            continue;
        }
        let StaticEffect::Char(c) = p else {
            if how.strict {
                return Err(unsupported("non-CHAR STATIC effect"));
            }
            continue;
        };
        if matches!(
            c.modification.op.as_str(),
            "GAIN_GRAVEYARD_ACTIVATIONS"
                | "GAIN_LINKED_ACTIVATIONS"
                | "GAIN_ACTIVATIONS"
                | GAIN_KEYWORDS
                | BECOME_COPY
                | HAS_FULL_TEXT
        ) && (how.text_pass.is_none() || effects.len() != 1)
        {
            return Err(unsupported(
                "STATIC donor activations must be a single live effect",
            ));
        }
        if how.text_pass.is_none() && reads_other_cards(&c.modification.op) {
            return Err(unsupported("a live operation in a resolving effect"));
        }
        if c.modification.op == SET_CONTROLLER && how.text_pass.is_none() {
            return Err(unsupported("SET_CONTROLLER in a resolving effect"));
        }
        if how.text_pass.is_some_and(|text| changes_text(p) != text) {
            return Err(unsupported("STATIC group mixing text and other effects"));
        }
        let mut affected = match &c.affected {
            DslAffected::SameAsLayer(l) => Affected::SameAsLayer(*l),
            DslAffected::Selector(sel) => {
                // CR 113.6, 702.29, 702.84, 702.97. These grants
                // explicitly function outside the battlefield.
                let zone =
                    if c.layer == Layer::L6 && how.text_pass.is_some() && c.is_cda != Some(true) {
                        granted_domain(&c.modification, sel)
                    } else {
                        added_type_domain(c, sel)
                    };
                // A printed keyword may also be granted to a permanent
                // (where the ability will be dormant). Preserve that domain.
                let zone = if matches!(sel,ObjectSelectorAST::Filter(f) if f.zones.as_deref()==Some(&[zone]))
                {
                    zone
                } else {
                    Zone::Battlefield
                };
                if c.modification.op == "GRANT_SCAVENGE_AT_MANA_COST" && zone != Zone::Graveyard {
                    return Err(unsupported("STATIC scavenge requires a graveyard selector"));
                }
                let resolved = known.selector(sel, zone)?;
                // CR 613.1f. Whether an object has abilities is settled after layer 6.
                if asks_for_no_abilities(&resolved)
                    && !matches!(c.layer, Layer::L7a | Layer::L7b | Layer::L7c | Layer::L7d)
                {
                    return Err(unsupported("STATIC NO_ABILITIES before layer 7"));
                }
                if (asks_for_ability_kind(&resolved) || asks_for_controller(&resolved))
                    && !matches!(
                        c.layer,
                        Layer::L6 | Layer::L7a | Layer::L7b | Layer::L7c | Layer::L7d
                    )
                {
                    return Err(unsupported(
                        "STATIC HAS_ABILITY or CONTROLLER_MATCHES before layer 6",
                    ));
                }
                if how.text_pass == Some(true) && &resolved != sel {
                    return Err(unsupported("text-dependent STATIC layer 3 selector"));
                }
                Affected::Selector(resolved)
            }
        };
        // CR 607.1, 607.2d, 607.5a. Entry choices bind to this incarnation
        // only. With no such choice, the linked part does nothing. Keep the
        // resolved subtype/color in the live selector so membership tracks
        // changes in layers four and five.
        let mut bound;
        let mut current = c;
        let m = &c.modification;
        let fixed = m.op == "AURA_PROTECTION";
        if fixed || m.op == "PROTECTION_FROM_CHOSEN_COLOR" || m.params.contains_key("chosenColor") {
            use crate::memory::ChoiceValue;
            let invalid = || unsupported("STATIC linked color");
            if c.is_cda == Some(true) || how.text_pass.is_none() || m.params.len() != 1 {
                return Err(invalid());
            }
            let kind = m.params.get("cardType").filter(|_| fixed);
            let color = if let Some(kind) = kind {
                Some(
                    kind.as_str()
                        .filter(|s| {
                            matches!(
                                *s,
                                "Artifact"
                                    | "Battle"
                                    | "Creature"
                                    | "Enchantment"
                                    | "Instant"
                                    | "Land"
                                    | "Luminary"
                                    | "Sorcery"
                            )
                        })
                        .ok_or_else(invalid)?,
                )
            } else if fixed {
                Some(
                    m.params
                        .get("color")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| {
                            matches!(
                                *s,
                                "white" | "blue" | "black" | "red" | "green" | "colorless"
                            )
                        })
                        .ok_or_else(invalid)?,
                )
            } else {
                match known.entry_choice("chosenColor") {
                    Some(ChoiceValue::Color(name)) => Some(name.as_str()),
                    _ => {
                        affected = Affected::Objects(BTreeSet::new());
                        None
                    }
                }
            };
            bound = c.clone();
            let params = &mut bound.modification.params;
            if matches!(m.op.as_str(), "SET_COLORS" | "ADD_COLORS")
                && params.remove("chosenColor").is_some_and(|v| v == true)
            {
                params.insert(
                    "colors".into(),
                    serde_json::json!(color.into_iter().collect::<Vec<_>>()),
                );
            } else if fixed || m.op == "PROTECTION_FROM_CHOSEN_COLOR" {
                let keep = if fixed {
                    params.remove("color");
                    params.remove("cardType");
                    true
                } else {
                    params
                        .remove("keepGrantingAura")
                        .and_then(|v| v.as_bool())
                        .ok_or_else(invalid)?
                };
                if keep
                    && !matches!(
                        c.affected,
                        DslAffected::Selector(ObjectSelectorAST::Ref(ReferenceAST::Enchanted))
                    )
                {
                    return Err(invalid());
                }
                // CR 702.16n. Identify only this protection instance when
                // checking attachment legality. Independently granted or
                // printed protection still applies to the granting Aura.
                let id = match (keep, known.source()) {
                    (true, Some(grantor)) => format!("grant.keepAura.{}", grantor.get()),
                    _ => "grant.chosenColor".to_owned(),
                };
                let quality = match color {
                    Some(name) if kind.is_some() => {
                        serde_json::json!({"pred":"HAS_CARD_TYPE","value":{"name":name}})
                    }
                    Some("colorless") => serde_json::json!({"pred":"IS_COLORLESS"}),
                    Some(name) => serde_json::json!({"pred":"HAS_COLOR","value":{"name":name}}),
                    None => {
                        serde_json::json!({"op":"AND","conditions":[{"pred":"IS_COLORLESS"},{"op":"NOT","condition":{"pred":"IS_COLORLESS"}}]})
                    }
                };
                bound.modification.op = "ADD_ABILITY".into();
                params.insert("ability".into(),serde_json::json!({"kind":"KEYWORD","keyword":"PROTECTION","abilityId":id,"params":{"from":[quality]}}));
            } else {
                return Err(invalid());
            }
            current = &bound;
        } else if m.params.contains_key("chosenLandType") {
            // CR 305.7, 607.2d, 613.1d. Setting the land's type to the one chosen as it entered.
            // Without a choice the ability does nothing.
            if m.op != "SET_TYPES"
                || c.layer != Layer::L4
                || c.is_cda == Some(true)
                || how.text_pass.is_none()
                || m.params.len() != 1
                || !(m.params["chosenLandType"] == true
                    || m.params["chosenLandType"] == "chosenType2")
            {
                return Err(unsupported("STATIC chosen land type"));
            }
            bound = c.clone();
            // CR 607.2d. The second of two chosen types, or the only one.
            let key = m.params["chosenLandType"]
                .as_str()
                .unwrap_or("chosenLandType");
            let subtypes = match known.entry_choice(key) {
                Some(crate::memory::ChoiceValue::CreatureType(name)) => vec![name],
                _ => {
                    affected = Affected::Objects(BTreeSet::new());
                    vec![]
                }
            };
            bound.modification.params =
                [("subtypes".to_owned(), serde_json::json!(subtypes))].into();
            current = &bound;
        } else if m.op == "SET_NAME" && m.params.contains_key("chosenName") {
            // CR 201.4, 607.2d. "Its name becomes the chosen name." Before the choice it does nothing.
            if c.is_cda == Some(true)
                || how.text_pass.is_none()
                || m.params.len() != 1
                || m.params["chosenName"] != true
            {
                return Err(unsupported("STATIC chosen name"));
            }
            bound = c.clone();
            let name = match known.entry_choice("chosenName") {
                Some(crate::memory::ChoiceValue::CardName(name)) => name.clone(),
                _ => {
                    affected = Affected::Objects(BTreeSet::new());
                    "-".to_owned()
                }
            };
            bound.modification.params = [("name".to_owned(), serde_json::json!(name))].into();
            current = &bound;
        } else if m.params.contains_key("sharesColorWithTopCard") {
            // CR 105.2, 401.5. The objects with a color of the revealed top card of the library,
            // while it is a card of the stated type.
            let invalid = || unsupported("STATIC sharesColorWithTopCard");
            bound = c.clone();
            let ty = bound.modification.params.remove("sharesColorWithTopCard");
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            let ty = ty
                .as_ref()
                .and_then(|v| v.as_str())
                .filter(|ty| vocab.card_types.iter().any(|t| t == ty))
                .ok_or_else(invalid)?;
            let Affected::Selector(ObjectSelectorAST::Filter(f)) = &mut affected else {
                return Err(invalid());
            };
            if c.is_cda == Some(true)
                || how.text_pass.is_none()
                || !matches!(c.layer, Layer::L6 | Layer::L7b | Layer::L7c)
            {
                return Err(invalid());
            }
            let mut tests = Vec::new();
            if let Some(top) = known.shown_top().filter(|top| top.card_types.contains(ty)) {
                for (bit, name) in [
                    (ColorBitmask::WHITE, "white"),
                    (ColorBitmask::BLUE, "blue"),
                    (ColorBitmask::BLACK, "black"),
                    (ColorBitmask::RED, "red"),
                    (ColorBitmask::GREEN, "green"),
                ] {
                    if top.colors.bits() & bit.bits() != 0 {
                        tests.push(PredicateAST::HasColor {
                            value: fineprint_dsl::expr::WordRef::Name(name.into()),
                        });
                    }
                }
            }
            if tests.is_empty() {
                affected = Affected::Objects(BTreeSet::new());
            } else {
                let test = PredicateAST::Or(tests);
                f.predicate = Some(Box::new(match f.predicate.take() {
                    Some(base) => PredicateAST::And(vec![*base, test]),
                    None => test,
                }));
            }
            current = &bound;
        } else if m.params.contains_key("ofChoice") || m.params.contains_key("chosenSubtype") {
            use crate::memory::ChoiceValue;
            use fineprint_dsl::expr::WordRef;
            let invalid = || unsupported("STATIC linked choice");
            if c.is_cda == Some(true) || how.text_pass.is_none() {
                return Err(invalid());
            }
            bound = c.clone();
            let params = &mut bound.modification.params;
            if let Some(key) = params.remove("ofChoice") {
                let Affected::Selector(ObjectSelectorAST::Filter(f)) = &mut affected else {
                    return Err(invalid());
                };
                let key = key.as_str().ok_or_else(invalid)?;
                let test = match (key, known.entry_choice(key)) {
                    ("chosenType", Some(choice)) => choice.of_chosen_type(),
                    ("chosenColor", Some(ChoiceValue::Color(c))) => Some(PredicateAST::HasColor {
                        value: WordRef::Name(c.clone()),
                    }),
                    // CR 201.4. "With the chosen name", the name chosen as the source entered.
                    ("chosenName", Some(ChoiceValue::CardName(n))) => Some(PredicateAST::HasName {
                        value: WordRef::Name(n.clone()),
                    }),
                    ("chosenType" | "chosenColor" | "chosenName", _) => None,
                    _ => return Err(invalid()),
                };
                if let Some(test) = test {
                    f.predicate = Some(Box::new(match f.predicate.take() {
                        Some(base) => PredicateAST::And(vec![*base, test]),
                        None => test,
                    }));
                } else {
                    affected = Affected::Objects(BTreeSet::new());
                }
            } else {
                let set = m.op == "SET_TYPES";
                if !(set || m.op == "ADD_TYPES")
                    || params.len() != 1
                    || params.remove("chosenSubtype").and_then(|v| v.as_bool()) != Some(true)
                {
                    return Err(invalid());
                }
                let types =
                    if let Some(ChoiceValue::CreatureType(t)) = known.entry_choice("chosenType") {
                        // CR 205.1a. Its other creature types go first; other subtypes stay.
                        if set {
                            let mut none = c.clone();
                            none.modification.params =
                                [("creatureTypes".to_owned(), serde_json::json!([]))].into();
                            for modification in compile_parts(known, &none)? {
                                parts.push(Part {
                                    op: &c.modification.op,
                                    layer: c.layer,
                                    is_cda: false,
                                    affected: affected.clone(),
                                    modification,
                                });
                            }
                            "ADD_TYPES".clone_into(&mut bound.modification.op);
                        }
                        vec![t]
                    } else {
                        affected = Affected::Objects(BTreeSet::new());
                        vec![]
                    };
                params.insert("subtypes".into(), serde_json::json!(types));
            }
            current = &bound;
        }
        // CR 613.1, 700.9. Resolve membership from the preliminary board:
        // layers two and four determine both controllers and attachment
        // types. Rebuild this set on the same schedule as a live count.
        // CR 607.2d. "The chosen permanent". Without one the ability does nothing.
        if let Affected::Selector(ObjectSelectorAST::Ref(ReferenceAST::Remembered { key })) =
            &affected
        {
            affected = Affected::Objects(match known.entry_choice(key) {
                Some(crate::memory::ChoiceValue::Object(id)) => [*id].into(),
                _ => BTreeSet::new(),
            });
        }
        if let Affected::Selector(sel) = &affected
            && attachment_filter(sel)
        {
            if !matches!(c.layer, Layer::L6 | Layer::L7b | Layer::L7c | Layer::L7d)
                || !gate_selector(sel)
            {
                return Err(unsupported("STATIC early or circular attachment filter"));
            }
            affected = Affected::Objects(known.attached_members(sel)?);
        }
        if counts_base_size(&current.modification) && c.layer != Layer::L7c {
            return Err(unsupported("STATIC count by base power before layer 7c"));
        }
        if reads_affected(&current.modification) {
            // CR 608.2h, 611.2c. A resolving effect fixes the objects and the numbers together.
            if how.text_pass.is_none() && !matches!(c.affected, DslAffected::Selector(_)) {
                return Err(unsupported(
                    "AFFECTED needs a selector in a resolving effect",
                ));
            }
            parts.push(Part {
                op: &c.modification.op,
                layer: c.layer,
                is_cda: false,
                affected,
                modification: numbers_by_object(known, current)?,
            });
            continue;
        }
        for modification in compile_parts(known, current)? {
            parts.push(Part {
                op: &c.modification.op,
                layer: c.layer,
                is_cda: c.is_cda.unwrap_or(false),
                affected: affected.clone(),
                modification,
            });
        }
    }
    Ok(parts)
}

/// Why the registry would refuse the group `parts` ([`judge_group`], CR 613.1, 613.6).
fn check_group(parts: &[Part<'_>]) -> Result<(), String> {
    let views: Vec<_> = parts
        .iter()
        .map(|p| PartView {
            layer: p.layer,
            affected: &p.affected,
            modification: &p.modification,
        })
        .collect();
    let Err((at, flaw)) = judge_group(&views) else {
        return Ok(());
    };
    let Part { op, layer, .. } = &parts[at];
    Err(match flaw {
        Flaw::Layer => format!("STATIC modification {op} does not belong to layer {layer}"),
        Flaw::Text(e) => format!("STATIC modification {op}: {e}"),
        Flaw::Link => format!(
            "STATIC modification {op}: its sameAsLayer does not name the first layer of the \
             effect, or layer {layer} is not a later one"
        ),
    })
}

/// CR 205.1a-b, 608.2d. The choice is a property of a resolving
/// instruction. It does not make a static effect ask a new question.
pub(crate) struct SubtypeChange {
    keep: bool,
    except: Option<String>,
    basic: Option<Vec<String>>,
}
impl SubtypeChange {
    pub(crate) fn read(c: &CharacteristicEffect) -> Result<Option<Self>, String> {
        let m = &c.modification;
        let invalid = || {
            unsupported(
                "subtype choice requires a resolving layer 4 non-CDA, boolean keep and a legal domain",
            )
        };
        let basic = match m.op.as_str() {
            "CHOOSE_CREATURE_TYPE" => None,
            "CHOOSE_BASIC_LAND_TYPE" => {
                let all = super::pipeline::BASIC_LAND_MANA.map(|(name, _)| name);
                Some(if let Some(raw) = m.params.get("options") {
                    let list = raw
                        .as_array()
                        .filter(|values| (2..=5).contains(&values.len()))
                        .ok_or_else(invalid)?;
                    let mut names = Vec::new();
                    for item in list {
                        let name = item
                            .as_str()
                            .filter(|s| all.contains(s))
                            .ok_or_else(invalid)?;
                        if names.iter().any(|s| s == name) {
                            return Err(invalid());
                        }
                        names.push(name.to_owned());
                    }
                    names
                } else {
                    all.map(str::to_owned).to_vec()
                })
            }
            _ => return Ok(None),
        };
        let keep = m
            .params
            .get("keep")
            .and_then(|v| v.as_bool())
            .ok_or_else(invalid)?;
        let except = if basic.is_none()
            && let Some(v) = m.params.get("except")
        {
            let name = v.as_str().ok_or_else(invalid)?;
            let vocab = fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|_| invalid())?;
            if !vocab.is_subtype_of("Creature", name) {
                return Err(invalid());
            }
            Some(name.to_owned())
        } else {
            None
        };
        let expected = 1
            + usize::from(basic.is_some() && m.params.contains_key("options"))
            + usize::from(except.is_some());
        if c.layer != Layer::L4 || c.is_cda == Some(true) || m.params.len() != expected {
            return Err(invalid());
        }
        Ok(Some(Self {
            keep,
            basic,
            except,
        }))
    }
    pub(crate) fn domain(
        &self,
        vocab: &fineprint_dsl::vocab::RulesVocabulary,
    ) -> (&'static str, Vec<String>) {
        match &self.basic {
            Some(names) => ("BASIC_LAND_TYPE", names.clone()),
            None => (
                "CREATURE_TYPE",
                vocab
                    .subtypes_of("Creature")
                    .filter(|name| Some(*name) != self.except.as_deref())
                    .map(str::to_owned)
                    .collect(),
            ),
        }
    }
    pub(crate) fn selected(self, name: &str) -> Modification {
        let mut modification = Modification::new(if self.keep { "ADD_TYPES" } else { "SET_TYPES" });
        modification
            .params
            .insert("subtypes".into(), serde_json::json!([name]));
        modification
    }
}

/// CR 701.10b-c. The two flags say which signed values to sample on
/// resolution. These operations cannot be static generators or use
/// sameAsLayer: the affected set must be known before installing the group.
pub(crate) fn double_stats(c: &CharacteristicEffect) -> Result<Option<(bool, bool)>, String> {
    let m = &c.modification;
    let stats = match m.op.as_str() {
        "DOUBLE_POWER" => (true, false),
        "DOUBLE_TOUGHNESS" => (false, true),
        "DOUBLE_PT" => (true, true),
        _ => return Ok(None),
    };
    if c.layer != Layer::L7c
        || c.is_cda == Some(true)
        || !m.params.is_empty()
        || m.power.is_some()
        || m.toughness.is_some()
        || !matches!(c.affected, fineprint_dsl::ability::Affected::Selector(_))
    {
        return Err(unsupported(
            "doubling requires a layer 7c selector and no parameters",
        ));
    }
    Ok(Some(stats))
}

// CR 611.2a. Resolution grants may track a specific future cast.
// Only the duration marker is removed before validating the grant.
pub(crate) fn cast_linked_grant(c: &CharacteristicEffect) -> Result<Option<Modification>, String> {
    let m = &c.modification;
    let Some(flag) = m.params.get("untilSourceCastFromExile") else {
        return Ok(None);
    };
    if m.op != "ADD_ABILITY"
        || flag.as_bool() != Some(true)
        || c.layer != Layer::L6
        || c.is_cda == Some(true)
    {
        return Err(unsupported(
            "untilSourceCastFromExile requires a resolving layer 6 ability grant and true",
        ));
    }
    let mut grant = m.clone();
    grant.params.remove("untilSourceCastFromExile");
    Ok(Some(grant))
}

/// Whether `c` is a GAIN_ACTIVATIONS from objects that a resolving effect names one by one.
fn names_donors(c: &fineprint_dsl::ability::CharacteristicEffect) -> bool {
    let params = &c.modification.params;
    c.modification.op == "GAIN_ACTIVATIONS"
        && params.len() == 1
        && params.get("cards").is_some_and(|cards| {
            matches!(
                serde_json::from_value(cards.clone()),
                Ok(ObjectSelectorAST::Ref(_))
            )
        })
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003. Why play could never carry out the characteristic
/// effects of a CREATE_CONTINUOUS_EFFECT, as far as the definition alone tells. It reads them with
/// the functions of play. Values, selectors and the text are known only there, so none of them is
/// a reason.
pub(crate) fn check_resolved(effects: &[StaticEffect]) -> Result<(), String> {
    let how = Reading {
        zone_effect: false,
        text_pass: None,
        strict: false,
    };
    // The decision changes only the name, never the shape or layer.
    // Validate the instantiated group with the same conversion as play.
    let mut concrete = std::borrow::Cow::Borrowed(effects);
    for (index, part) in effects.iter().enumerate() {
        if let StaticEffect::Char(c) = part
            && let Some(grant) = cast_linked_grant(c)?
        {
            let mut resolved = c.clone();
            resolved.modification = grant;
            concrete.to_mut()[index] = StaticEffect::Char(resolved);
        } else if let StaticEffect::Char(c) = part
            && let Some(change) = SubtypeChange::read(c)?
        {
            let vocab =
                fineprint_dsl::vocab::RulesVocabulary::bundled().map_err(|e| e.to_string())?;
            let (_, names) = change.domain(vocab);
            let name = names
                .first()
                .ok_or_else(|| unsupported("empty subtype vocabulary"))?;
            let mut resolved = c.clone();
            resolved.modification = change.selected(name);
            concrete.to_mut()[index] = StaticEffect::Char(resolved);
        } else if let StaticEffect::Char(c) = part
            && double_stats(c)?.is_some()
        {
            let mut resolved = c.clone();
            let mut modification = Modification::new("MODIFY_PT");
            modification.power = Some(PtValue::Int(0));
            modification.toughness = Some(PtValue::Int(0));
            resolved.modification = modification;
            concrete.to_mut()[index] = StaticEffect::Char(resolved);
        } else if let StaticEffect::Char(c) = part
            && names_donors(c)
        {
            // CR 608.2h. Play gives the abilities one by one, as this one stands for them.
            let mut resolved = c.clone();
            let given = KeywordInstanceAST::new(AbilityBase::new("given"), "FLYING");
            let given = serde_json::to_value(AbilityAST::Keyword(given));
            resolved.modification = Modification::new("ADD_ABILITY");
            (resolved.modification.params)
                .insert("ability".into(), given.map_err(|e| e.to_string())?);
            concrete.to_mut()[index] = StaticEffect::Char(resolved);
        }
    }
    check_group(&group_parts(&Definition, &concrete, how)?)
}

/// REQ-ING-007, REQ-ING-008, REQ-LAYER-003. As [`check_resolved`], for the effects of a static
/// ability, which [`install`] leaves out for the same reasons.
pub(crate) fn check_static(a: &StaticAbilityAST) -> Result<(), String> {
    if let Some(why) = condition_fault(a) {
        return Err(why);
    }
    if CopyOf::of(a).is_some() && (a.base.condition.is_some() || a.base.functions_in.is_some()) {
        return Err(unsupported("STATIC copy with a condition or a zone"));
    }
    let zone = match a.base.functions_in.as_deref() {
        // CR 901.7, 904.8.
        Some([Zone::Command]) => Zone::Command,
        _ => Zone::Battlefield,
    };
    let how = Reading {
        zone_effect: has_zone_effect(a, zone),
        text_pass: Some(a.effects.iter().any(changes_text)),
        strict: false,
    };
    check_group(&group_parts(&Definition, &a.effects, how)?)
}

/// CR 604.3, 113.6a. Whether an object outside the battlefield applies every effect of `ability`
/// to itself ([`cda_parts`]). It isn't installed there, so its group is never judged.
pub(crate) fn defines_only_itself(ability: &AbilityAST, text: &TextTokenStream) -> bool {
    matches!(ability, AbilityAST::Static(a) if cda_parts(ability, text).len() == a.effects.len())
}

/// REQ-DSL-014, CR 702.148b. A bracketed span can cross token boundaries.
#[test]
fn req_dsl_014_action_cleave_text() {
    use fineprint_dsl::text::{NameRefKind, TextToken};
    let literal = |id: &str, text: &str| TextToken::Literal {
        id: id.into(),
        text: text.into(),
    };
    let stream = TextTokenStream::new(vec![
        literal("a", "A [B "),
        TextToken::NameRef {
            id: "name".into(),
            kind: NameRefKind::SelfRef,
            name: None,
        },
        literal("b", " C]D[E]F"),
    ])
    .unwrap();
    assert_eq!(
        cleaved_text(&stream).unwrap().tokens(),
        &[literal("a", "A "), literal("b", "DF")]
    );
    assert!(cleaved_text(&TextTokenStream::new(vec![literal("x", "[")]).unwrap()).is_err());
}

#[cfg(test)]
#[path = "statics_tests.rs"]
mod check_tests;
