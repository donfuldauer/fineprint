// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Small host queries behind printed clauses: mixed stack targets, the size of a whole draw
//! instruction, a basic land type chosen on entry and prices that depend on the caster.
use super::*;
use crate::choice::ChoiceContext;
use crate::interp::{self, EvalContext};
use crate::resolve::{EntryKind, StackEntry};
use fineprint_dsl::ability::{FilterValue as Field, ReplacementAbilityAST, ReplacementOp};
use fineprint_dsl::choice::{ChoiceCandidates, ChoiceSpec};
use fineprint_dsl::expr::PredicateAST;

/// The designation of a triggered ability on the stack in a mixed stack selector (CR 113.9).
const TRIGGERED: &str = "TRIGGERED_ABILITY";
/// The same for an activated ability.
const ACTIVATED: &str = "ACTIVATED_ABILITY";
/// The same for a loyalty ability of a luminary (CR 606.3), and the key under which the stack object
/// remembers that it is one.
pub(super) const LUMINARY_LOYALTY: &str = "LUMINARY_LOYALTY_ABILITY";
/// The replacement field: how many cards an instruction draws beyond its own number.
const DRAW_EXTRA: &str = "drawExtra";

impl World {
    /// Whether the stack `entry` meets a mixed selector (CR 113.9, 115.5, 405.4). An ability on
    /// the stack has a controller but no card characteristics, so of the other predicates it
    /// meets none: only a spell is ever tested against them. `None` is an unreadable predicate
    /// and matches nothing.
    fn stack_entry_is(
        &self,
        ctx: &EvalContext,
        entry: &StackEntry,
        pred: &PredicateAST,
    ) -> Option<bool> {
        match pred {
            PredicateAST::And(parts) => parts.iter().try_fold(true, |met, part| {
                Some(self.stack_entry_is(ctx, entry, part)? && met)
            }),
            PredicateAST::Or(parts) => parts.iter().try_fold(false, |met, part| {
                Some(self.stack_entry_is(ctx, entry, part)? || met)
            }),
            PredicateAST::HasDesignation { kind } if kind == TRIGGERED => {
                Some(matches!(entry.kind, EntryKind::Triggered(_)))
            }
            PredicateAST::HasDesignation { kind } if kind == ACTIVATED => {
                Some(matches!(entry.kind, EntryKind::Activated))
            }
            PredicateAST::HasDesignation { kind } if kind == LUMINARY_LOYALTY => {
                let noted = self.memories.get(entry.id).and_then(|m| m.choice(kind));
                Some(matches!(entry.kind, EntryKind::Activated) && noted.is_some())
            }
            PredicateAST::ControlledBy { player } => interp::resolve_players(self, ctx, player)
                .ok()
                .map(|found| found.items.contains(&entry.controller)),
            _ if matches!(entry.kind, EntryKind::Spell(_)) => {
                let view = interp::InterpEnv::object(self, entry.id)?;
                interp::eval_predicate_object(self, ctx, pred, &view).ok()
            }
            _ => Some(false),
        }
    }

    /// CR 606.3. The activated ability `id` of `source` remembers that it is a loyalty ability of a
    /// luminary, if an ability in the match asks for one. Its source can be gone later.
    pub(super) fn note_loyalty_ability(&mut self, source: ObjectId, id: ObjectId) {
        let loyal = matches!(&self.play.activating, Some((from, a, _))
            if *from == source && a.is_loyalty == Some(true));
        if !loyal || !self.uses_turn_fact(LUMINARY_LOYALTY) {
            return;
        }
        let view = interp::InterpEnv::object(self, source)
            .or_else(|| interp::InterpEnv::lki(self, source));
        if view.is_some_and(|v| v.characteristics.card_types.contains("Luminary")) {
            let noted = crate::memory::ChoiceValue::Number(1);
            let record = self.memories.get_mut_or_default(id);
            record.set_choice(LUMINARY_LOYALTY, noted);
        }
    }

    /// Whether a stack slot's selector admits `entry`. No predicate admits every entry.
    pub(super) fn stack_selector_admits(
        &self,
        ctx: &EvalContext,
        entry: &StackEntry,
        pred: Option<&PredicateAST>,
    ) -> bool {
        pred.is_none_or(|p| self.stack_entry_is(ctx, entry, p) == Some(true))
    }

    /// CR 603.12, 614.12. "When you do, exile that card": the reflexive trigger of a permanent
    /// that entered as a copy of a card, about that card and no later object of it.
    pub(super) fn exile_copied_card(
        &mut self,
        entered: ObjectId,
        copied: ObjectId,
    ) -> Result<(), Interrupt> {
        let controller = self
            .live_controller(entered)
            .ok_or_else(|| failure("missing entrant".into()))?;
        let effect = serde_json::from_value::<fineprint_dsl::effect::Instruction>(
            serde_json::json!({"op":"MOVE","objects":{"ref":"BOUND","var":"$copied"},"toZone":"EXILE"}),
        )
        .map_err(|e| failure(e.to_string()))?;
        let pending = crate::effects::reflexive_on(entered, controller, &[effect], copied, None);
        crate::effects::ContinuousHost::queue_triggers(self, pending).map_err(Interrupt::from)
    }

    /// CR 614.12. The spells `player` has cast this turn that match `filter`, as they were cast.
    pub(super) fn spells_cast_matching(
        &self,
        player: PlayerId,
        object: ObjectId,
        filter: &PredicateAST,
    ) -> Result<i64, Interrupt> {
        use fineprint_dsl::expr::{
            HistoryQuery, PlayerSelectorAST, ReferenceAST, ValueExpressionAST,
        };
        let history = HistoryQuery::SpellsCastThisTurn {
            player: Some(PlayerSelectorAST::Ref(ReferenceAST::Controller)),
            condition: Some(filter.clone()),
        };
        interp::eval_value(
            self,
            &self.linked_context(player, object),
            &ValueExpressionAST::History(Box::new(history)),
        )
        .map_err(|e| failure(e.to_string()))
    }

    /// CR 614.12, 305.6. The basic land type chosen as `source` enters. The choice names its
    /// closed domain; any other domain is not an entry choice of a land type.
    pub(super) fn entry_land_type(
        c: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
        choice: &ChoiceSpec,
    ) -> Result<String, Interrupt> {
        let names = land_type_domain(choice)
            .filter(|names| !names.is_empty())
            .ok_or_else(|| unsupported("invalid entry types"))?;
        let basic = |name: &String| super::play::BASIC_LAND_TYPES.contains(&name.as_str());
        let kind = if names.iter().all(basic) {
            "BASIC_LAND_TYPE"
        } else {
            choice.kind.as_str()
        };
        super::replacement::text(c, player, source, kind, names.to_vec())
    }

    /// CR 614.12a, 701.20e. As `source` enters, `player` looks at the hand of one opponent of
    /// their choice. No other player learns the cards.
    pub(super) fn look_on_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        player: PlayerId,
        source: ObjectId,
    ) -> Result<(), Interrupt> {
        use fineprint_dsl::effect::Instruction;
        let invalid = |e: serde_json::Error| failure(e.to_string());
        let look: Instruction = serde_json::from_value(serde_json::json!(
            {"op":"CHOOSE_FROM","bind":"$lookedAt",
                "choice":{"chooser":{"ref":"CONTROLLER"},"kind":"PLAYER",
                    "min":{"LITERAL":1},"max":{"LITERAL":1},
                    "candidates":{"PLAYERS":{"ref":"EACH_OPPONENT"}}},
                "body":[{"op":"LOOK_AT","player":{"ref":"CONTROLLER"},
                    "objects":{"zones":["HAND"],"pred":"OWNED_BY",
                        "player":{"ref":"BOUND","var":"$lookedAt"}}}]}
        ))
        .map_err(invalid)?;
        let ctx = self.linked_context(player, source);
        self.instruction(c, &ctx, &look)
    }
}

/// The member of MODIFY_EVENT for "look at an opponent's hand" as a permanent enters.
pub(super) const LOOK_AT_HAND: &str = "lookAtHand";

/// The scope of a stack-only selector that names triggered or activated abilities as one of its
/// alternatives. Such a selector states its own kinds, so its slot has no `stackKind`.
pub(super) fn mixed_scope(
    selector: &fineprint_dsl::expr::ObjectSelectorAST,
) -> Option<fineprint_dsl::ability::StackTargetKind> {
    use fineprint_dsl::expr::{ObjectSelectorAST, Zone};
    let ObjectSelectorAST::Filter(f) = selector else {
        return None;
    };
    let parts = match f.predicate.as_deref() {
        Some(PredicateAST::Or(parts)) => parts.as_slice(),
        Some(one @ PredicateAST::HasDesignation { kind }) if kind == LUMINARY_LOYALTY => {
            std::slice::from_ref(one)
        }
        _ => return None,
    };
    (f.zones.as_deref() == Some(&[Zone::Stack])
        && f.count.is_none()
        && f.ordering.is_none()
        && parts.iter().any(|p| {
            matches!(p, PredicateAST::HasDesignation { kind }
if kind == TRIGGERED || kind == ACTIVATED || kind == LUMINARY_LOYALTY)
        }))
    .then_some(fineprint_dsl::ability::StackTargetKind::SpellOrAbility)
}

/// The closed subtype domain of an entry choice, if it has one.
pub(super) fn land_type_domain(choice: &ChoiceSpec) -> Option<&[String]> {
    match &choice.candidates {
        Some(ChoiceCandidates::Enum(names)) => Some(names),
        _ => None,
    }
}

/// CR 614.12. Whether the permanent enters under the control of an opponent whom the controller of
/// the rule chooses.
pub(super) fn chosen_opponent(set: &std::collections::BTreeMap<String, Field>) -> bool {
    matches!(set.get("controller"), Some(Field::Name(n)) if n == "CHOSEN_OPPONENT")
}

/// The dice a rule adds to a roll. As many of the lowest rolls are ignored.
pub(super) fn dice_addition(ops: &[ReplacementOp]) -> Option<usize> {
    let [ReplacementOp::ModifyEvent { set }] = ops else {
        return None;
    };
    match set.get("extraDice") {
        Some(Field::Int(n)) if set.len() == 1 && (1..=16).contains(n) => usize::try_from(*n).ok(),
        _ => None,
    }
}

/// Whether `a` lets the player who rolls exchange one result with the base power or the base
/// toughness of its source, for dice with as many sides as its filter names.
pub(super) fn exchanges_result(a: &ReplacementAbilityAST) -> bool {
    let [ReplacementOp::ModifyEvent { set }] = a.replace_with.as_slice() else {
        return false;
    };
    a.optional == Some(true)
        && set.len() == 1
        && matches!(set.get("exchangeResult"), Some(Field::Name(with)) if with == "BASE_SIZE")
        && a.matcher
            .filters
            .iter()
            .flatten()
            .all(|(key, v)| matches!((key.as_str(), v), ("sides", Field::Int(1..))))
}

/// The cards a rule adds to a whole draw instruction.
pub(super) fn draw_addition(ops: &[ReplacementOp]) -> Option<usize> {
    let [ReplacementOp::ModifyEvent { set }] = ops else {
        return None;
    };
    match set.get(DRAW_EXTRA) {
        Some(Field::Int(n)) if set.len() == 1 && *n > 0 => usize::try_from(*n).ok(),
        _ => None,
    }
}
