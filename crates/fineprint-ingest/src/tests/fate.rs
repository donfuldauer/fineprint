// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What a generated smoke scenario expects of its subject, read from the definition alone and never
//! from the state that the replay reaches (REQ-ING-010a).
use fineprint_dsl::{
    ability::{EventKind, EventSubject, FilterValue, ReplacementAbilityAST, ReplacementOp},
    card::{AbilityAST, CardDefinitionDSL},
    effect::{Instruction, MemoryStore, RememberSource},
    expr::{
        Cmp, ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST,
        ValueExpressionAST, WordRef, Zone,
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// The name under which a characteristics assertion lists an ability.
pub(super) fn ability_name(ability: &AbilityAST) -> String {
    match ability {
        AbilityAST::Keyword(k) => fineprint_core::layers::keyword_id(&k.keyword),
        other => other.kind().into(),
    }
}

/// The rule of an ability that always changes how this permanent itself enters (CR 614.1c).
fn own_entry(ability: &AbilityAST) -> Option<&ReplacementAbilityAST> {
    let AbilityAST::Replacement(a) = ability else {
        return None;
    };
    (a.matcher.event == EventKind::Enters
        && a.base.condition.is_none()
        && a.optional != Some(true)
        && a.matcher.filters.as_ref().is_none_or(|f| f.is_empty())
        && matches!(
            a.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        ))
    .then_some(a)
}

/// CR 122.1b. The keywords of the counters with which the permanent always enters.
pub(super) fn counter_keywords(ability: &AbilityAST) -> Vec<String> {
    let ops = own_entry(ability).map_or(&[][..], |a| &a.replace_with);
    ops.iter()
        .filter_map(|op| {
            let ReplacementOp::ModifyEvent { set } = op else {
                return None;
            };
            let Some(FilterValue::Name(kind)) = set.get("counterKind") else {
                return None;
            };
            let amount = set.get("amount").or_else(|| set.get("counterCount"));
            if set.len() != 2 || !matches!(amount, Some(FilterValue::Int(1..))) {
                return None;
            }
            let keyword = fineprint_core::layers::keyword_counter_keyword(kind)?;
            Some(fineprint_core::layers::keyword_id(keyword))
        })
        .collect()
}

/// CR 614.12a, 705.1. The abilities of the form that the permanent enters as. The chooser of the
/// scenario takes the first one. A coin settles it with the first number of the seeded sequence.
pub(super) fn form_abilities(ability: &AbilityAST) -> Vec<String> {
    let Some(
        [
            ReplacementOp::EnterAs {
                forms,
                random,
                flip_coin,
            },
        ],
    ) = own_entry(ability).map(|a| a.replace_with.as_slice())
    else {
        return vec![];
    };
    let index = match (random, flip_coin) {
        (Some(true), _) => return vec![],
        (_, Some(true)) => {
            let mut rng = fineprint_base::prng::Pcg64Dxsm::from_u64_seed(super::SMOKE_SEED);
            usize::from(rng.next_bounded(2) != Some(0))
        }
        _ => 0,
    };
    let grants = forms.get(index).map_or(&[][..], |form| &form.grants);
    grants.iter().map(ability_name).collect()
}

/// Whether `test` can't hold for an object with none of the types in `types`.
fn needs_other_type(test: &PredicateAST, types: &BTreeSet<&str>) -> bool {
    match test {
        PredicateAST::And(all) => all.iter().any(|p| needs_other_type(p, types)),
        PredicateAST::Or(any) => any.iter().all(|p| needs_other_type(p, types)),
        PredicateAST::IsCreature => !types.contains("Creature"),
        PredicateAST::IsLand => !types.contains("Land"),
        PredicateAST::HasCardType {
            value: WordRef::Name(name),
        } => !types.contains(name.as_str()),
        _ => false,
    }
}

/// The printed card types of every face.
fn printed_types(definition: &CardDefinitionDSL) -> BTreeSet<&str> {
    let types = definition.faces.iter().flat_map(|f| &f.card_types);
    types.map(String::as_str).collect()
}

/// CR 306.5b, 704.5i. Whether a luminary without a printed loyalty enters with no loyalty counter in
/// the scenario, where it is the only permanent and is cast from the hand.
pub(super) fn enters_without_loyalty(definition: &CardDefinitionDSL) -> bool {
    let types = printed_types(definition);
    let Some(face) = definition.faces.first() else {
        return false;
    };
    let mut none = false;
    for op in (face.abilities.iter().filter_map(own_entry)).flat_map(|a| &a.replace_with) {
        let ReplacementOp::ModifyEvent { set } = op else {
            continue;
        };
        if !matches!(set.get("counterKind"), Some(FilterValue::Name(kind)) if kind == "loyalty") {
            continue;
        }
        let zero = match set.get("counterMultiplier") {
            Some(FilterValue::Name(n)) if n == "MATCHING_PERMANENTS" => {
                matches!(set.get("counterFilter"), Some(FilterValue::Predicate(test))
                    if needs_other_type(test, &types))
            }
            Some(FilterValue::Name(n)) if n == "VALUE" => {
                matches!(set.get("counterValue"), Some(FilterValue::Value(value))
                    if matches!(&**value, ValueExpressionAST::Memory(key)
                        if key == "controller.commandCasts"))
            }
            _ => false,
        };
        if !zero {
            return false;
        }
        none = true;
    }
    none && face.loyalty.unwrap_or(0) == 0 && face.card_types.iter().any(|t| t == "Luminary")
}

/// The least and the greatest value that a number can have in the scenario.
type Range = (i64, i64);
const ANY: Range = (i64::MIN, i64::MAX);

/// Follows the instructions of a spell as far as the scenario settles them.
#[derive(Clone)]
struct Walk<'a> {
    types: &'a BTreeSet<&'a str>,
    /// Whether every card in a hand or library is the subject's.
    alone: bool,
    memory: BTreeMap<String, Range>,
    /// The first zone that an instruction puts the spell into.
    moved: Option<Zone>,
    /// Whether what would go to the caster's graveyard is exiled.
    exiling: bool,
}

/// CR 608.2m, 614.6. The zone that the instructions of the subject, a spell, or an effect that they
/// create put it into, if that is not the caster's graveyard.
pub(super) fn own_destination(
    definition: &CardDefinitionDSL,
    abilities: &[AbilityAST],
    alone: bool,
) -> Option<Zone> {
    let types = printed_types(definition);
    let mut walk = Walk {
        types: &types,
        alone,
        memory: BTreeMap::new(),
        moved: None,
        exiling: false,
    };
    for ability in abilities {
        if let AbilityAST::Spell(spell) = ability {
            walk.run(&spell.effect);
        }
    }
    match walk.moved {
        None | Some(Zone::Graveyard) => walk.exiling.then_some(Zone::Exile),
        moved => moved,
    }
}

/// Whether a movement of `objects` always takes the resolving spell along.
fn takes_itself(objects: &ObjectSelectorAST) -> bool {
    fn itself(test: &PredicateAST) -> bool {
        match test {
            PredicateAST::SameAs { reference } => *reference == ReferenceAST::SelfRef,
            PredicateAST::Or(any) => any.iter().any(itself),
            _ => false,
        }
    }
    match objects {
        ObjectSelectorAST::Ref(reference) => *reference == ReferenceAST::SelfRef,
        ObjectSelectorAST::Filter(f) => {
            f.count.is_none()
                && f.zones.as_ref().is_some_and(|z| z.contains(&Zone::Stack))
                && f.predicate.as_deref().is_some_and(itself)
        }
    }
}

/// Whether `op` exiles for a while what would go to the caster's graveyard.
pub(super) fn exiles_the_buried(op: &Instruction) -> bool {
    use fineprint_dsl::ability::{RuleKind, StaticEffect};
    let Instruction::CreateContinuousEffect { effects, .. } = op else {
        return false;
    };
    effects.iter().any(|effect| {
        let StaticEffect::Rule(rule) = effect else {
            return false;
        };
        let players = rule.params.get("players").cloned();
        let players = players.and_then(|p| serde_json::from_value(p).ok());
        rule.kind == RuleKind::ZoneRule
            && rule.params.get("action").and_then(|a| a.as_str()) == Some("GRAVEYARD_TO_EXILE")
            && matches!(
                players,
                Some(
                    PlayerSelectorAST::Ref(ReferenceAST::Controller)
                        | PlayerSelectorAST::Players(PlayerGroup::AllPlayers)
                )
            )
    })
}

impl Walk<'_> {
    fn run<'i>(&mut self, ops: impl IntoIterator<Item = &'i Instruction>) {
        for op in ops {
            self.exiling |= exiles_the_buried(op);
            match op {
                Instruction::Move {
                    objects, to_zone, ..
                } if takes_itself(objects) => {
                    self.moved.get_or_insert(*to_zone);
                }
                Instruction::Remember {
                    key,
                    into: MemoryStore::Memory,
                    source,
                } => {
                    let range = match source {
                        RememberSource::Value(value) => self.value(value),
                        RememberSource::Objects(_) => ANY,
                    };
                    self.memory.insert(key.clone(), range);
                }
                Instruction::Vote { .. } => self.vote(op),
                Instruction::If {
                    cond,
                    then,
                    otherwise,
                } => match self.holds(cond) {
                    Some(true) => self.run(then),
                    Some(false) => self.run(otherwise.iter().flatten()),
                    None => self.perhaps(op),
                },
                // What follows a movement happens once.
                Instruction::FollowMove { body, .. } => self.run(body),
                // So does what follows a choice that can always be made.
                Instruction::ChooseFrom {
                    each_chooser: None,
                    choice,
                    body,
                    ..
                } if choice.min == Some(ValueExpressionAST::Literal(0))
                    && choice.kind == fineprint_dsl::choice::ChoiceKind::Objects =>
                {
                    self.run(body);
                }
                _ => self.perhaps(op),
            }
        }
    }

    /// What is inside `op` may happen any number of times: no movement there is certain, and no
    /// number is any longer if it changes one.
    fn perhaps(&mut self, op: &Instruction) {
        let inside = super::nested(op);
        if inside.is_empty() {
            return;
        }
        let mut other = self.clone();
        other.run(inside);
        if self
            .memory
            .iter()
            .any(|(k, v)| other.memory.get(k) != Some(v))
        {
            self.memory.clear();
        }
    }

    /// CR 701.38a. Both players vote for the first word, which the scenario's chooser takes.
    fn vote(&mut self, op: &Instruction) {
        // Only a vote that begins with the controller keeps the count of each word.
        let Instruction::Vote {
            controller_first: Some(true),
            voters,
            choice,
            store,
            ..
        } = op
        else {
            return;
        };
        let all = *voters == PlayerSelectorAST::Players(PlayerGroup::AllPlayers);
        let Some(fineprint_dsl::choice::ChoiceCandidates::Enum(words)) = &choice.candidates else {
            return;
        };
        for i in 0..words.len() {
            let votes = if i == 0 { 2 } else { 0 };
            let range = if all { (votes, votes) } else { ANY };
            self.memory.insert(format!("{store}.count.{i}"), range);
        }
    }

    fn value(&self, value: &ValueExpressionAST) -> Range {
        match value {
            ValueExpressionAST::Literal(n) => (*n, *n),
            ValueExpressionAST::Memory(key) => match self.memory.get(key) {
                Some(range) => *range,
                // The subject is the only spell that is cast.
                None if key.starts_with("controller.spellsCastThisGame.") => (0, 1),
                None => ANY,
            },
            ValueExpressionAST::Count(objects) => {
                let ObjectSelectorAST::Filter(f) = &**objects else {
                    return (0, i64::MAX);
                };
                let hidden = f.zones.as_ref().is_some_and(|zones| {
                    zones
                        .iter()
                        .all(|z| matches!(z, Zone::Library | Zone::Hand))
                });
                let other = |test: &PredicateAST| needs_other_type(test, self.types);
                if self.alone && hidden && f.predicate.as_deref().is_some_and(other) {
                    (0, 0)
                } else {
                    (0, i64::MAX)
                }
            }
            _ => ANY,
        }
    }

    /// Whether `cond` holds in the scenario, if that is settled.
    fn holds(&self, cond: &PredicateAST) -> Option<bool> {
        match cond {
            PredicateAST::Not(inner) => self.holds(inner).map(|b| !b),
            PredicateAST::And(all) => {
                let parts: Vec<_> = all.iter().map(|p| self.holds(p)).collect();
                if parts.contains(&Some(false)) {
                    return Some(false);
                }
                (!parts.contains(&None)).then_some(true)
            }
            PredicateAST::Or(any) => {
                let parts: Vec<_> = any.iter().map(|p| self.holds(p)).collect();
                if parts.contains(&Some(true)) {
                    return Some(true);
                }
                (!parts.contains(&None)).then_some(false)
            }
            PredicateAST::Compare { cmp, lhs, rhs } => {
                let ((a, b), (c, d)) = (self.value(lhs), self.value(rhs));
                let settled = |yes: bool, no: bool| match (yes, no) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                };
                match cmp {
                    Cmp::Lt => settled(b < c, a >= d),
                    Cmp::Le => settled(b <= c, a > d),
                    Cmp::Gt => settled(a > d, b <= c),
                    Cmp::Ge => settled(a >= d, b < c),
                    Cmp::Eq => settled(a == b && a == c && c == d, b < c || a > d),
                    Cmp::Ne => settled(b < c || a > d, a == b && a == c && c == d),
                }
            }
            _ => None,
        }
    }
}
