// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Node-level validity and encoding of [`Instruction`] (REQ-DSL-010, REQ-NFR-006). The check is
//! shallow: nested instructions, costs, choices, effects and modes check themselves when they
//! are decoded or written.

use serde::ser::SerializeMap;

use super::util::{check_non_empty, check_opaque_map, put_opt};
use super::{Instruction, TokenSource};
use crate::expr::json::{JResult, Members, check_bound_var, check_free_str, ser_check};

/// The movement of cards that `step` makes. A single choice, permission or condition around it
/// doesn't change what moves.
fn movement(step: &Instruction) -> Option<&Instruction> {
    use Instruction as I;
    match step {
        I::Mill { .. }
        | I::Draw { .. }
        | I::Discard { .. }
        | I::Sacrifice { .. }
        | I::Destroy { .. }
        | I::Manifest { .. }
        | I::Cloak { .. }
        | I::ExileUntil { .. }
        | I::CounterSpell {
            abilities: None, ..
        }
        | I::SearchLibrary {
            face_down: None | Some(false),
            remainder_zone: None,
            shuffle_first: None | Some(false),
            ..
        } => Some(step),
        // CR 601.2a. A card that is cast moves to the stack.
        I::Move { .. } | I::CastFrom { .. } => Some(step),
        // CR 707.12. A copy of a card that is cast moves to the stack too.
        I::NativeEffect(n) if n.id == "native.copy.cast_copy_of_card" => Some(step),
        // docs/EXT-DIGITAL.md. The cards that these actions find or make.
        I::NativeEffect(n)
            if n.id == "native.digital"
                && n.params
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .is_some_and(|k| {
                        matches!(
                            k,
                            "CONJURE"
                                | "CONJURE_RANDOM"
                                | "CONJURE_FROM_BOOK"
                                | "DUPLICATE"
                                | "DRAFT"
                                | "SEEK"
                                | "UNSPECIALIZE"
                        )
                    }) =>
        {
            Some(step)
        }
        I::ChooseFrom { body, .. }
        | I::May { body, .. }
        | I::If {
            then: body,
            otherwise: None,
            ..
        } => match body.as_slice() {
            [only] => movement(only),
            _ => None,
        },
        _ => None,
    }
}

impl Instruction {
    /// Checks the node-level rules a hand-built value could break: STR members non-empty,
    /// every instruction and cost list non-empty, opaque objects valid, `captures` and `bind`
    /// names, the `CHOOSE_MODE` bounds and distinct mode ids, and the `NATIVE_EFFECT` rules.
    pub(crate) fn check(&self) -> JResult<()> {
        use Instruction as I;
        if let I::ExileUntil { duration, .. }
        | I::PlayPermissionGrant { duration, .. }
        | I::Prevent { duration, .. }
        | I::RedirectDamage { duration, .. }
        | I::GainControl { duration, .. }
        | I::CreateDelayedTrigger {
            duration: Some(duration),
            ..
        } = self
            && duration.starts_later()
        {
            return Err("fromTurnStart is for prohibitions only".to_owned());
        }
        if let I::ExileUntil {
            duration,
            host: Some(_),
            ..
        } = self
            && *duration != super::DurationAST::WhileSourceOnBattlefield
        {
            return Err("whileOnBattlefield needs WHILE_SOURCE_ON_BATTLEFIELD".to_owned());
        }
        match self {
            I::Move {
                attached_to,
                entry_counters,
                attacking,
                to_zone,
                face_down,
                face_down_as,
                enter_as,
                transformed,
                ..
            } => {
                if enter_as.is_some() && (face_down.is_some() || *transformed == Some(true)) {
                    return Err("enterAs excludes faceDown and transformed".to_owned());
                }
                if face_down_as.is_some()
                    && (*face_down != Some(true) || *transformed == Some(true))
                {
                    return Err("faceDownAs requires faceDown and excludes transformed".to_owned());
                }
                if attached_to.is_some()
                    || entry_counters.is_some()
                    || face_down_as.is_some()
                    || enter_as.is_some()
                    || attacking
                        .as_ref()
                        .is_some_and(super::EnterAttacking::attacks)
                {
                    if *to_zone != crate::expr::Zone::Battlefield {
                        return Err("entry modifiers require BATTLEFIELD".to_owned());
                    }
                    if entry_counters
                        .as_ref()
                        .is_some_and(|m| m.is_empty() || m.keys().any(String::is_empty))
                    {
                        return Err("entryCounters requires nonempty counter kinds".to_owned());
                    }
                }
                Ok(())
            }
            I::SearchLibrary {
                link_id: Some(link),
                to_zone,
                ..
            } if *to_zone != crate::expr::Zone::Exile || link.trim().is_empty() => {
                Err("linkId needs a name and the destination EXILE".into())
            }
            I::SearchLibrary {
                attached_to,
                entry_counters,
                to_zone,
                remainder_zone,
                ..
            } if (attached_to.is_some() || entry_counters.is_some())
                && (*to_zone != crate::expr::Zone::Battlefield
                    || remainder_zone.is_some()
                    || entry_counters.as_ref().is_some_and(|m| {
                        m.is_empty() || m.keys().any(|k| k.trim().is_empty())
                    })) =>
            {
                Err(
                    "attachedTo and entryCounters of a search require BATTLEFIELD, no \
                     remainderZone, and nonempty counter kinds"
                        .into(),
                )
            }
            I::SearchLibrary {
                face_down: Some(face_down),
                to_zone,
                remainder_zone,
                reveal,
                ..
            } if !face_down
                || *to_zone != crate::expr::Zone::Exile
                || remainder_zone.is_some()
                || *reveal == Some(true) =>
            {
                Err(
                    "faceDown of a search is true and requires EXILE, no remainderZone and no \
                     reveal"
                        .into(),
                )
            }
            I::SearchLibrary {
                under_control_of: Some(_),
                to_zone,
                ..
            } if *to_zone != crate::expr::Zone::Battlefield => {
                Err("a search controller requires a battlefield destination".into())
            }
            I::SearchLibrary {
                split_count: Some(n),
                remainder_zone,
                ..
            } if *n < 2 || remainder_zone.is_none() => {
                Err("splitCount is at least 2 and requires a remainderZone".into())
            }
            I::SearchLibrary {
                remainder_tapped: Some(tapped),
                remainder_zone,
                ..
            } if !tapped || *remainder_zone != Some(crate::expr::Zone::Battlefield) => {
                Err("remainderTapped is true and requires the remainderZone BATTLEFIELD".into())
            }
            I::SearchLibrary {
                split_chooser: Some(_),
                remainder_zone,
                reveal,
                ..
            } if remainder_zone.is_none() || *reveal != Some(true) => {
                Err("splitChooser requires a revealed search with a remainderZone".into())
            }
            I::SearchLibrary {
                remainder_zone: Some(second),
                to_zone,
                position,
                ..
            } if second == to_zone
                || position.is_some()
                || !matches!(
                    second,
                    crate::expr::Zone::Hand
                        | crate::expr::Zone::Graveyard
                        | crate::expr::Zone::Exile
                        | crate::expr::Zone::Battlefield
                )
                || !matches!(
                    to_zone,
                    crate::expr::Zone::Hand
                        | crate::expr::Zone::Graveyard
                        | crate::expr::Zone::Exile
                        | crate::expr::Zone::Battlefield
                        | crate::expr::Zone::Library
                ) =>
            {
                Err("invalid split search destination".into())
            }
            I::SearchLibrary {
                aura_for: Some(host),
                ..
            } if !matches!(host, crate::expr::ObjectSelectorAST::Ref(_)) => {
                Err("auraFor names one object by a reference".into())
            }
            // One question for each filter or object, so no other rule about the found cards.
            I::SearchLibrary {
                one_of_each,
                named_as_each,
                max_total_mana_value,
                shares,
                different_names,
                remainder_zone,
                shuffle_first,
                include_graveyard,
                include_hand,
                choice,
                ..
            } if (one_of_each.is_some() || named_as_each.is_some())
                && (one_of_each.is_some() && named_as_each.is_some()
                    || max_total_mana_value.is_some()
                    || shares.is_some()
                    || *different_names == Some(true)
                    || remainder_zone.is_some()
                    || *shuffle_first == Some(true)
                    || *include_graveyard == Some(true)
                    || *include_hand == Some(true)
                    || choice.as_ref().is_some_and(|s| s.random == Some(true))) =>
            {
                Err("oneOfEach or namedAsEach needs a plain search of one library".into())
            }
            I::SearchLibrary {
                max_total_mana_value: Some(_),
                shares,
                different_names,
                remainder_zone,
                include_graveyard,
                include_hand,
                choice,
                ..
            } if shares.is_some()
                || *different_names == Some(true)
                || remainder_zone.is_some()
                || *include_graveyard == Some(true)
                || *include_hand == Some(true)
                || choice.as_ref().is_some_and(|s| s.random == Some(true)) =>
            {
                Err("maxTotalManaValue needs a search of one library without a split".into())
            }
            I::SearchLibrary {
                shares: Some(shared),
                different_names,
                remainder_zone,
                shuffle_first,
                include_graveyard,
                include_hand,
                choice,
                ..
            } if !matches!(
                shared.as_str(),
                "LAND_TYPE" | "CREATURE_TYPE" | "NO_POWER" | "ALL_OR_NONE" | "ONE_PER_NAMESAKE"
            ) || *different_names == Some(true) && shared != "ALL_OR_NONE"
                || remainder_zone.is_some()
                    && !matches!(shared.as_str(), "NO_POWER" | "ALL_OR_NONE")
                || *shuffle_first == Some(true)
                || *include_graveyard == Some(true)
                || *include_hand == Some(true)
                || choice.as_ref().is_some_and(|s| s.random == Some(true)) =>
            {
                Err(
                    "shares is LAND_TYPE, CREATURE_TYPE, NO_POWER, ALL_OR_NONE or ONE_PER_NAMESAKE, in one library"
                        .into(),
                )
            }
            I::SearchLibrary {
                different_names,
                remainder_zone,
                shuffle_first,
                include_hand,
                choice,
                ..
            } if (*different_names == Some(true) || remainder_zone.is_some())
                && (*shuffle_first == Some(true)
                    || *include_hand == Some(true)
                    || choice.as_ref().is_some_and(|s| s.random == Some(true))) =>
            {
                Err("split or different-name search requires a normal library choice".into())
            }
            I::SearchLibrary {
                shuffle_first: Some(true),
                include_graveyard: Some(true),
                ..
            }
            | I::SearchLibrary {
                shuffle_first: Some(true),
                include_hand: Some(true),
                ..
            } => Err("shuffleFirst requires a library-only search".into()),
            I::SearchLibrary {
                shuffle_first: Some(true),
                to_zone,
                position,
                tapped,
                ..
            } if *to_zone != crate::expr::Zone::Library
                || *position != Some(super::Position::Top)
                || *tapped == Some(true) =>
            {
                Err("shuffleFirst requires an untapped LIBRARY TOP destination".into())
            }
            I::Amass {
                subtype: Some(name),
                ..
            } if !crate::vocab::RulesVocabulary::bundled()
                .is_ok_and(|v| v.is_subtype_of("Creature", name)) =>
            {
                Err("AMASS subtype must be a creature subtype".into())
            }
            I::Amass {
                remember_as: Some(key),
                ..
            } => check_free_str(key, "rememberAs"),
            I::PlayPermissionGrant {
                until_next_grant: Some(false),
                ..
            }
            | I::PlayPermissionGrant {
                enters_tapped: Some(false),
                ..
            } => Err("untilNextGrant and entersTapped are true or absent".into()),
            I::PlayPermissionGrant {
                also_as: Some(s), ..
            } => check_free_str(s, "alsoAs"),
            I::CounterSpell {
                unless: Some(_),
                generic_unless: Some(_),
                ..
            } => Err("choose only one counter payment".into()),
            I::CounterSpell {
                abilities: None | Some(super::CounterAbilities::Also(false)),
                remember_sources: Some(_),
                ..
            } => Err("rememberSources needs abilities".into()),
            I::CounterSpell {
                remember_sources: Some(key),
                ..
            } if key.is_empty() => Err("rememberSources is empty".into()),
            I::CounterSpell {
                abilities: Some(super::CounterAbilities::Also(true) | super::CounterAbilities::Only),
                destination: Some(_),
                ..
            } => Err("an ability has no alternate destination".into()),
            I::CounterSpell {
                abilities: Some(super::CounterAbilities::Also(true) | super::CounterAbilities::Only),
                objects: crate::expr::ObjectSelectorAST::Filter(f),
                ..
            } if f.zones.as_deref() != Some(&[crate::expr::Zone::Stack])
                || f.count.is_some()
                || f.ordering.is_some()
                || !f.predicate.as_deref().is_none_or(fits_abilities) =>
            {
                Err(
                    "abilities are filtered by their controller and SELF alone, on the STACK"
                        .into(),
                )
            }
            I::CounterSpell {
                unless: Some(c), ..
            } => crate::ability::CostAST::ordinary(c, "unless"),
            I::PutCounters {
                maximum_total: Some(_),
                divided: Some(true),
                ..
            } => Err("cannot divide a capped placement".into()),
            I::PutCounters {
                up_to: true,
                divided,
                objects,
                ..
            } if *divided != Some(true)
                || !matches!(
                    objects,
                    crate::expr::ObjectSelectorAST::Ref(crate::expr::ReferenceAST::Target { .. })
                ) =>
            {
                Err("PUT_COUNTERS upTo needs divided among the objects of a TARGET slot".into())
            }
            I::CopyCounters {
                or_remove: true,
                each,
                from,
                ..
            } if each.is_none() || from.is_some() => Err("orRemove needs each without from".into()),
            I::RemoveSelectedCounters {
                kind: Some(kind), ..
            }
            | I::CopyCounters {
                kind: Some(kind), ..
            }
            | I::PutCounters { kind, .. }
            | I::RemoveCounters { kind, .. }
            | I::MoveCounters { kind, .. }
            | I::CreatePredefinedToken { kind, .. } => check_free_str(kind, "kind"),
            I::CreateToken {
                token, modifiers, ..
            } => {
                token.check()?;
                match modifiers {
                    Some(m) => check_opaque_map(m, true, "modifiers"),
                    None => Ok(()),
                }
            }
            I::CreateEmblem { abilities, .. } => {
                use crate::ability::AbilityAST;
                let mut ids = std::collections::BTreeSet::new();
                check_non_empty(abilities, "abilities")?;
                for a in abilities {
                    if matches!(a, AbilityAST::Keyword(_) | AbilityAST::Spell(_))
                        || a.base().functions_in.as_deref() != Some(&[crate::expr::Zone::Command])
                        || !ids.insert(&a.base().ability_id)
                    {
                        return Err(
                            "expected distinct static, triggered or activated command abilities"
                                .into(),
                        );
                    }
                }
                Ok(())
            }
            I::CopySpellOrAbility {
                for_each_target: Some(_),
                new_targets: Some(_),
                ..
            } => Err("forEachTarget excludes newTargets".into()),
            I::CreateCopyToken {
                except: Some(e), ..
            }
            | I::CopySpellOrAbility {
                except: Some(e), ..
            } => check_opaque_map(e, true, "except"),
            I::CastFrom {
                additional_cost: Some(c),
                alt_cost,
                alt_cost_keyword: None,
                ..
            } => {
                crate::ability::CostAST::ordinary(c, "additionalCost")?;
                match alt_cost {
                    Some(c) => crate::ability::CostAST::ordinary(c, "altCost"),
                    None => Ok(()),
                }
            }
            I::CastFrom {
                additional_cost: Some(_),
                ..
            } => Err("additionalCost excludes altCostKeyword".into()),
            I::CastFrom {
                alt_cost_keyword: Some(k),
                alt_cost,
                without_paying,
                ..
            } => {
                if k != "SUSPEND" {
                    return Err(format!("altCostKeyword: {k} is not SUSPEND"));
                }
                if alt_cost.is_some() || without_paying.is_some() {
                    return Err("altCostKeyword stands in place of the other costs".into());
                }
                Ok(())
            }
            I::CastFrom {
                alt_cost: Some(c), ..
            } => crate::ability::CostAST::ordinary(c, "altCost"),
            I::TurnFaceUp {
                profile: Some(p), ..
            }
            | I::TurnFaceDown {
                profile: Some(p), ..
            } => check_free_str(p, "profile"),
            I::SetDesignation { kind, value, .. } => {
                check_free_str(kind, "kind")?;
                value.check()
            }
            I::Waterbend { cost } => crate::ability::CostAST::ordinary(cost, "cost"),
            I::CreateContinuousEffect {
                effects,
                lock_affected_set,
                duration,
            } => {
                check_non_empty(effects, "effects")?;
                if duration.starts_later()
                    && !effects.iter().all(|e| {
                        matches!(e, crate::ability::StaticEffect::Rule(rule)
                        if matches!(
                            rule.kind,
                            crate::ability::RuleKind::Prohibition
                                | crate::ability::RuleKind::AttackRequirement
                                | crate::ability::RuleKind::AttackRestriction
                        ))
                    })
                {
                    return Err(
                        "fromTurnStart is for prohibitions and rules about attacks only".to_owned(),
                    );
                }
                let other = |rule: &crate::ability::RuleModification| {
                    let who = rule.params.get("declaredBy");
                    who.is_some_and(|who| *who != serde_json::json!({"ref":"CONTROLLER"}))
                };
                if effects
                    .iter()
                    .any(|e| matches!(e, crate::ability::StaticEffect::Rule(rule) if other(rule)))
                {
                    return Err("declaredBy names the CONTROLLER".to_owned());
                }
                super::check_lock_in(effects, *lock_affected_set)
            }
            I::CreateDelayedTrigger {
                trigger,
                effect,
                captures,
                this_turn,
                duration,
                terms,
                one_shot,
                ..
            } => {
                use super::DurationAST as D;
                if let Some(terms) = terms {
                    if **terms == super::DelayedTerms::default() {
                        return Err("empty terms of a delayed trigger".to_owned());
                    }
                    if terms.uses.is_some_and(|n| n < 2) || terms.uses.is_some() && *one_shot {
                        return Err("`uses` is 2 or more and excludes `oneShot`".to_owned());
                    }
                    if [terms.not_this_turn, terms.boon].contains(&Some(false)) {
                        return Err("`notThisTurn` and `boon` are true or absent".to_owned());
                    }
                    let of_event = |t: &crate::ability::Trigger| {
                        matches!(t, crate::ability::Trigger::Event(_))
                    };
                    if terms.or_triggers.as_ref().is_some_and(|others| {
                        others.is_empty()
                            || terms.uses.is_some()
                            || !of_event(trigger)
                            || !others.iter().all(of_event)
                    }) {
                        return Err("`orTriggers` are EVENT triggers, as the first one is, \
                                    without `uses`"
                            .to_owned());
                    }
                    if terms.not_this_turn.is_some() && *this_turn == Some(true) {
                        return Err("`notThisTurn` contradicts `thisTurn`".to_owned());
                    }
                }
                if duration.is_some()
                    && (*this_turn == Some(true)
                        || !matches!(
                            duration,
                            Some(
                                D::UntilEndOfTurn
                                    | D::UntilEndOfCombat
                                    | D::UntilYourNextTurn
                                    | D::UntilEndOfYourNextTurn
                                    | D::UntilEndOfNextTurnOf {
                                        ends_with_combat: false,
                                        ..
                                    }
                            )
                        ))
                {
                    return Err("delayed triggers require one supported timing boundary".into());
                }
                check_non_empty(effect, "effect")?;
                if let Some(c) = captures {
                    if c.is_empty() {
                        return Err("captures must not be an empty object".to_owned());
                    }
                    c.keys().try_for_each(|k| check_bound_var(k))?;
                }
                Ok(())
            }
            I::Prevent {
                divided,
                recipients,
                amount,
                live_groups,
                next_time,
                ..
            } if divided.is_some() => {
                // CR 601.2d. The division is announced for the targets of one slot.
                let sound = *divided == Some(true)
                    && amount.is_some()
                    && live_groups.is_none()
                    && next_time.is_none()
                    && matches!(
                        recipients,
                        Some(crate::ability::EventSubject::Object(
                            crate::expr::ObjectSelectorAST::Ref(
                                crate::expr::ReferenceAST::Target { .. }
                            )
                        ))
                    );
                if sound {
                    Ok(())
                } else {
                    Err("a divided prevention needs an amount and target recipients".to_owned())
                }
            }
            I::Regenerate {
                then: Some(then), ..
            } => check_non_empty(then, "then"),
            I::ReflexiveTrigger {
                if_action_taken,
                payment,
                effect,
                modes,
                targets,
            } => {
                match payment {
                    Some(cost) if if_action_taken.is_empty() => {
                        crate::ability::CostAST::ordinary(cost, "payment")?
                    }
                    Some(_) => {
                        return Err("payment and ifActionTaken are mutually exclusive".into());
                    }
                    None => check_non_empty(if_action_taken, "ifActionTaken")?,
                }
                if modes.is_some() {
                    if targets.is_some() || !effect.is_empty() {
                        return Err("modes stand in place of targets and effect".into());
                    }
                    return Ok(());
                }
                check_non_empty(effect, "effect")
            }
            I::If {
                then, otherwise, ..
            } => {
                check_non_empty(then, "then")?;
                match otherwise {
                    Some(e) => check_non_empty(e, "else"),
                    None => Ok(()),
                }
            }
            I::ChooseFrom {
                choice,
                bind,
                body,
                pile_chooser,
                each_chooser,
                also_choose,
                start_with_controller,
                each,
            } => {
                use crate::choice::{ChoiceCandidates, ChoiceKind};
                if let Some(player) = each_chooser {
                    check_bound_var(player)?;
                    if choice.kind != ChoiceKind::Objects
                        || player == bind
                        || pile_chooser.is_some()
                    {
                        return Err("eachChooser requires a distinct player binding and OBJECTS without pileChooser".into());
                    }
                    if also_choose
                        .as_ref()
                        .is_some_and(|v| v.is_empty() || v.len() > 31)
                    {
                        return Err("alsoChoose expects 1 to 31 additional selections".into());
                    }
                } else if also_choose.is_some() || start_with_controller.is_some() {
                    return Err("alsoChoose and startWithController require eachChooser".into());
                }
                if *each && choice.kind != ChoiceKind::CounterKind {
                    return Err("CHOOSE_FROM each is only for COUNTER_KIND".into());
                }
                if pile_chooser.is_some()
                    && (choice.kind != ChoiceKind::Objects
                        || choice.reveal_to.is_some()
                        || choice.random == Some(true)
                        || !matches!(
                            choice.min,
                            Some(crate::expr::ValueExpressionAST::Literal(0))
                        ))
                {
                    return Err("pileChooser needs an OBJECTS division allowing empty piles".into());
                }
                check_bound_var(bind)?;
                if matches!(
                    choice.kind,
                    ChoiceKind::Color
                        | ChoiceKind::CreatureType
                        | ChoiceKind::CardType
                        | ChoiceKind::CardName
                ) {
                    let mut expected =
                        crate::choice::ChoiceSpec::new(choice.chooser.clone(), choice.kind);
                    // A SELECTOR stands for the most common creature types of those cards.
                    let closed =
                        matches!(choice.kind, ChoiceKind::CreatureType | ChoiceKind::CardType)
                            && matches!(&choice.candidates, Some(ChoiceCandidates::Enum(words))
                        if !words.is_empty())
                            || choice.kind == ChoiceKind::CreatureType
                                && matches!(choice.candidates, Some(ChoiceCandidates::Selector(_)));
                    if choice.card_name_type().is_some()
                        || closed
                        || choice.kind == ChoiceKind::Color
                            && matches!(&choice.candidates,Some(ChoiceCandidates::Enum(words)) if
                             !words.is_empty() && words.iter().all(|w|matches!(w.as_str(),"W"|"U"|"B"|"R"|"G")))
                    {
                        expected.candidates = choice.candidates.clone();
                    }
                    if *choice != expected {
                        return Err(
                            "CHOOSE_FROM needs one public word from the rules vocabulary".into(),
                        );
                    }
                } else if choice.kind == ChoiceKind::CounterKind {
                    let mut expected =
                        crate::choice::ChoiceSpec::new(choice.chooser.clone(), choice.kind);
                    expected.candidates.clone_from(&choice.candidates);
                    if *choice != expected
                        || !matches!(choice.candidates, Some(ChoiceCandidates::Selector(_)))
                    {
                        return Err(
                            "CHOOSE_FROM needs one public COUNTER_KIND from a SELECTOR".into()
                        );
                    }
                } else if choice.kind == ChoiceKind::Number {
                    if choice.candidates.is_some()
                        || choice.hidden == Some(true)
                        || choice.random == Some(true)
                        || choice.reveal_to.is_some()
                        || choice.max.is_none()
                        || (choice.up_to != Some(true) && choice.min.is_none())
                    {
                        return Err("CHOOSE_FROM needs a bounded public NUMBER".into());
                    }
                } else if choice.kind == ChoiceKind::Player {
                    use crate::expr::ValueExpressionAST::Literal;
                    // The players of a predicate, which says nothing about zones or an order.
                    let described = matches!(&choice.candidates,
                        Some(ChoiceCandidates::Selector(crate::expr::ObjectSelectorAST::Filter(f)))
                            if f.predicate.is_some()
                                && f.zones.is_none()
                                && f.count.is_none()
                                && f.ordering.is_none());
                    if !(described
                        || matches!(choice.candidates, Some(ChoiceCandidates::Players(_))))
                        || !matches!(choice.min, Some(Literal(1)))
                        || !matches!(choice.max, Some(Literal(1)))
                        || choice.up_to == Some(true)
                    {
                        return Err(
                            "CHOOSE_FROM needs exactly one PLAYER from PLAYERS or a predicate"
                                .into(),
                        );
                    }
                } else if choice.kind != ChoiceKind::Objects
                    || !matches!(choice.candidates, Some(ChoiceCandidates::Selector(_)))
                    || choice.max.is_none()
                    || (choice.up_to != Some(true) && choice.min.is_none())
                {
                    return Err("CHOOSE_FROM needs bounded OBJECTS with SELECTOR candidates".into());
                }
                check_non_empty(body, "body")
            }
            I::RandomTrial {
                action,
                sides,
                modifier,
                count,
                until_loss,
                uncalled,
                keep,
                ..
            } => {
                let coin = *action == super::TrialAction::FlipCoin;
                if coin && (sides.is_some() || modifier.is_some() || keep.is_some()) {
                    return Err("a coin has neither die sides nor modifiers".into());
                }
                if !coin && (until_loss.is_some() || uncalled.is_some()) {
                    return Err("nobody calls a die".into());
                }
                if until_loss.is_some() && (count.is_some() || uncalled.is_some()) {
                    return Err("untilLoss counts the flips itself".into());
                }
                if (keep.is_some() && count.is_none())
                    || (modifier.is_some() && count.is_some() && keep.is_none())
                {
                    return Err("keep picks one of a count of dice".into());
                }
                Ok(())
            }
            I::LibraryUntil { body, .. } => check_non_empty(body, "body"),
            I::DealDamage {
                divided: Some(true),
                excess_to: Some(_),
                ..
            } => Err("excessTo needs damage that is not divided".into()),
            I::DealDamageGroup { body } => {
                let forced = matches!(
                    body.first(),
                    Some(I::DealDamage {
                        unpreventable: Some(true),
                        ..
                    })
                );
                if body.iter().any(|part| {
                    matches!(
                        part,
                        I::DealDamage {
                            unpreventable: Some(true),
                            ..
                        }
                    ) != forced
                }) {
                    return Err("DEAL_DAMAGE_GROUP requires a uniform prevention policy".into());
                }
                if body.len() < 2
                    || !body.iter().all(|part| {
                        matches!(
                            part,
                            I::DealDamage {
                                divided: None | Some(false),
                                excess_to: None,
                                choice: None,
                                ..
                            }
                        )
                    })
                {
                    return Err("DEAL_DAMAGE_GROUP requires at least two fixed assignments".into());
                }
                Ok(())
            }
            I::FollowDamage { bind, body, .. } => {
                check_bound_var(bind)?;
                if body.len() < 2
                    || !matches!(
                        body.first(),
                        Some(
                            I::DealDamage { .. }
                                | I::DealDamageGroup { .. }
                                | I::Fight { .. }
                                | I::Bite { .. }
                        )
                    )
                {
                    return Err("FOLLOW_DAMAGE needs a damage action followed by an effect".into());
                }
                Ok(())
            }
            I::FollowMove {
                bind,
                body,
                before,
                controller_bind,
                previous_bind,
                bind_hidden,
                arrived_in,
                every_player,
            } => {
                check_bound_var(bind)?;
                if arrived_in.is_some() && bind_hidden.is_some()
                    || *every_player && controller_bind.is_none()
                {
                    return Err(
                        "arrivedIn stands without bindHidden, everyPlayer beside controllerBind"
                            .into(),
                    );
                }
                if bind_hidden == &Some(false)
                    || bind_hidden.is_some()
                        && (before.is_some()
                            || controller_bind.is_some()
                            || previous_bind.is_some())
                {
                    return Err("bindHidden is true or absent, and stands alone".into());
                }
                if let Some(player) = controller_bind {
                    check_bound_var(player)?;
                    if player == bind {
                        return Err(
                            "FOLLOW_MOVE requires separate object and player bindings".into()
                        );
                    }
                }
                if let Some(previous) = previous_bind {
                    check_bound_var(previous)?;
                    if previous == bind || controller_bind.as_ref() == Some(previous) {
                        return Err("FOLLOW_MOVE needs a distinct previous binding".into());
                    }
                }
                let action = body.first().and_then(movement);
                if (before.is_some()
                    || controller_bind.is_some()
                    || previous_bind.is_some()
                    || arrived_in.is_some())
                    && matches!(
                        action,
                        Some(
                            I::Mill { .. }
                                | I::Discard { .. }
                                | I::CounterSpell { .. }
                                | I::Draw { .. }
                                | I::SearchLibrary { .. }
                                | I::NativeEffect(_)
                                | I::CastFrom { .. }
                                | I::Move {
                                    to_zone: crate::expr::Zone::Battlefield,
                                    ..
                                }
                        )
                    )
                {
                    return Err("FOLLOW_MOVE needs a battlefield departure for this filter".into());
                }
                // CR 406.3, 708.2. Nobody could name the cards otherwise.
                if bind_hidden.is_none()
                    && matches!(
                        action,
                        Some(I::Move {
                            face_down: Some(true),
                            ..
                        })
                    )
                {
                    return Err("FOLLOW_MOVE of a face-down movement needs bindHidden".into());
                }
                if body.len() < 2 || action.is_none() {
                    return Err("FOLLOW_MOVE needs a movement followed by an effect".into());
                }
                Ok(())
            }
            I::ForEach {
                iterator,
                include_gone: true,
                ..
            } if !matches!(
                iterator,
                crate::ability::EventSubject::Object(crate::expr::ObjectSelectorAST::Ref(
                    crate::expr::ReferenceAST::Bound { .. }
                        | crate::expr::ReferenceAST::Remembered { .. }
                        | crate::expr::ReferenceAST::Linked { .. }
                        | crate::expr::ReferenceAST::Chosen { .. }
                        | crate::expr::ReferenceAST::Target { .. }
                ))
            ) =>
            {
                Err("includeGone needs an iterator that refers to objects".into())
            }
            I::ForEach { bind, body, .. } | I::May { bind, body, .. } => {
                if let Some(b) = bind {
                    check_bound_var(b)?;
                }
                check_non_empty(body, "body")
            }
            I::Repeat { body, .. } | I::RepeatWhile { body, .. } => check_non_empty(body, "body"),
            I::Unless {
                cost,
                body,
                if_paid,
                mandatory,
                unpaid_bind,
                first_payer,
                cost_x,
                cost_times,
                mana_cost_of,
                mana_cost_less,
                payer,
            } => {
                use crate::ability::CostAST as C;
                if cost_times.is_some()
                    && (first_payer.is_some()
                        || unpaid_bind.is_some()
                        || cost_x.is_some()
                        || mana_cost_of.is_some()
                        || *mandatory == Some(true))
                {
                    return Err("costTimes needs a written, optional cost of one payer".into());
                }
                if let Some(var) = first_payer {
                    check_bound_var(var)?;
                    if unpaid_bind.is_some()
                        || *mandatory == Some(true)
                        || cost_x.is_some()
                        || !matches!(
                            payer,
                            crate::expr::PlayerSelectorAST::Players(_)
                                | crate::expr::PlayerSelectorAST::Ref(
                                    crate::expr::ReferenceAST::EachOpponent
                                )
                        )
                    {
                        return Err("firstPayer requires an optional group offer without unpaidBind or costX".into());
                    }
                }
                if cost_x.is_some() {
                    use crate::mana::{ManaSymbol, Variable};
                    let variable = match cost.as_slice() {
                        [C::PayMana { mana }] => {
                            let mut x = mana.symbols().iter().filter_map(|s| match s {
                                ManaSymbol::Variable(v) => Some(*v),
                                _ => None,
                            });
                            x.next() == Some(Variable::X) && x.next().is_none()
                        }
                        [
                            C::PayLife {
                                amount: crate::expr::ValueExpressionAST::X,
                            },
                        ]
                        | [
                            C::PayEnergy {
                                amount: crate::expr::ValueExpressionAST::X,
                            },
                        ] => true,
                        _ => false,
                    };
                    if !variable || unpaid_bind.is_some() || *mandatory == Some(true) {
                        return Err(
                            "costX requires one optional mana, life or energy cost with one X"
                                .into(),
                        );
                    }
                }
                if let Some(var) = unpaid_bind {
                    check_bound_var(var)?;
                    if if_paid.is_some()
                        || *mandatory == Some(true)
                        || !matches!(
                            payer,
                            crate::expr::PlayerSelectorAST::Players(_)
                                | crate::expr::PlayerSelectorAST::Ref(
                                    crate::expr::ReferenceAST::EachOpponent
                                )
                        )
                    {
                        return Err(
                            "unpaidBind requires a group and optional payment without ifPaid"
                                .into(),
                        );
                    }
                }
                use crate::expr::ValueExpressionAST::Literal;
                if mana_cost_less.is_some_and(|n| n == 0 || mana_cost_of.is_none()) {
                    return Err("reduceGeneric is 1 or more, beside manaCostOf".into());
                }
                if mana_cost_of.is_some() {
                    if !cost.is_empty()
                        || first_payer.is_some()
                        || unpaid_bind.is_some()
                        || cost_x.is_some()
                        || *mandatory == Some(true)
                    {
                        return Err(
                            "manaCostOf is the whole of one optional cost of one payer".into()
                        );
                    }
                } else if !matches!(cost.as_slice(), [C::PayOneOf { .. }]) {
                    // CR 118.12a. The payer can choose which of several costs to pay.
                    C::ordinary(cost, "cost")?;
                }
                // CR 118.12. A mandatory instruction that can be done
                // partially cannot be modeled by a transactional payment.
                use crate::mana::ManaSymbol;
                let fixed_mana = matches!(cost.as_slice(), [C::PayMana { mana }]
                    if mana.symbols().iter().all(|s| matches!(s,
                        ManaSymbol::Colored(_) | ManaSymbol::Generic(_) |
                        ManaSymbol::Snow | ManaSymbol::Colorless)));
                if *mandatory == Some(true)
                    && !fixed_mana
                    && !matches!(
                        cost.as_slice(),
                        [C::Sacrifice {
                            count: Literal(1),
                            ..
                        } | C::Discard {
                            count: Literal(1),
                            ..
                        } | C::ReturnToHand { .. }
                            | C::ExileFromZone {
                                count: Some(Literal(1)),
                                ..
                            }
                            | C::CollectEvidence { .. }
                            | C::RemoveCounters {
                                amount: Literal(1),
                                ..
                            }]
                    )
                {
                    return Err("mandatory requires one unit action or fixed mana cost".to_owned());
                }
                match if_paid {
                    Some(items) => check_non_empty(items, "ifPaid"),
                    None => check_non_empty(body, "body"),
                }
            }
            I::ChooseMode {
                min,
                max,
                modes,
                hidden,
                random,
                ..
            } => {
                if *hidden == Some(false) {
                    return Err("`hidden` is true or absent".into());
                }
                if *random == Some(false) || random.is_some() && hidden.is_some() {
                    return Err("`random` is true or absent, and not beside `hidden`".into());
                }
                check_non_empty(modes, "modes")?;
                let mut seen = std::collections::BTreeSet::new();
                for mode in modes {
                    if !seen.insert(mode.id.as_str()) {
                        return Err(format!("mode id {:?} is listed twice", mode.id));
                    }
                }
                if min > max {
                    return Err(format!("CHOOSE_MODE min {min} is greater than max {max}"));
                }
                if u64::from(*max) > modes.len() as u64 {
                    return Err(format!(
                        "CHOOSE_MODE max {max} exceeds the {} modes",
                        modes.len()
                    ));
                }
                Ok(())
            }
            I::Vote {
                store, voter_bind, ..
            } => {
                if let Some(bind) = voter_bind {
                    check_bound_var(bind)?;
                }
                check_free_str(store, "store")
            }
            I::Remember { key, .. } => check_free_str(key, "key"),
            I::NativeEffect(n) => n.check(),
            _ => Ok(()),
        }
    }
}

impl Members for Instruction {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        if let Instruction::NativeEffect(n) = self {
            return n.members(m);
        }
        ser_check(self.check())?;
        m.serialize_entry("op", self.name())?;
        if self.is_nested() {
            self.nested_members(m)
        } else {
            self.flat_members(m)
        }
    }
}

impl Instruction {
    /// Whether this op holds instruction lists (directly or through modes): the only ops on the
    /// recursion path of a nested instruction tree, written by a function of their own so that
    /// one nesting level costs a small stack frame even in unoptimised builds.
    const fn is_nested(&self) -> bool {
        matches!(
            self,
            Instruction::CreateDelayedTrigger { .. }
                | Instruction::ReflexiveTrigger { .. }
                | Instruction::If { .. }
                | Instruction::DealDamageGroup { .. }
                | Instruction::RandomTrial { .. }
                | Instruction::LibraryUntil { .. }
                | Instruction::ChooseFrom { .. }
                | Instruction::FollowDamage { .. }
                | Instruction::FollowMove { .. }
                | Instruction::ForEach { .. }
                | Instruction::Repeat { .. }
                | Instruction::RepeatWhile { .. }
                | Instruction::May { .. }
                | Instruction::Unless { .. }
                | Instruction::ChooseMode { .. }
        )
    }

    /// Writes the members (other than `op`) of an op for which [`Instruction::is_nested`]
    /// holds; any other op is written by [`Instruction::flat_members`].
    fn nested_members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        use Instruction as I;
        match self {
            I::CreateDelayedTrigger {
                targets,
                trigger,
                effect,
                captures,
                one_shot,
                this_turn,
                duration,
                terms,
            } => {
                crate::ability::put_targets(m, targets.as_ref())?;
                m.serialize_entry("trigger", trigger)?;
                m.serialize_entry("effect", effect)?;
                put_opt(m, "captures", captures.as_ref())?;
                put_opt(m, "thisTurn", this_turn.as_ref())?;
                put_opt(m, "duration", duration.as_ref())?;
                if let Some(terms) = terms {
                    put_opt(m, "uses", terms.uses.as_ref())?;
                    put_opt(m, "player", terms.player.as_ref())?;
                    put_opt(m, "interveningIf", terms.intervening_if.as_ref())?;
                    put_opt(m, "notThisTurn", terms.not_this_turn.as_ref())?;
                    put_opt(m, "boon", terms.boon.as_ref())?;
                    put_opt(m, "orTriggers", terms.or_triggers.as_ref())?;
                }
                if terms.as_ref().is_some_and(|t| t.uses.is_some()) {
                    return Ok(());
                }
                m.serialize_entry("oneShot", one_shot)
            }
            I::ReflexiveTrigger {
                targets,
                payment,
                if_action_taken,
                effect,
                modes,
            } => {
                crate::ability::put_targets(m, targets.as_ref())?;
                if let Some(cost) = payment {
                    m.serialize_entry("payment", cost)?;
                } else {
                    m.serialize_entry("ifActionTaken", if_action_taken)?;
                }
                if let Some(modes) = modes {
                    return m.serialize_entry("modes", modes);
                }
                m.serialize_entry("effect", effect)
            }
            I::If {
                cond,
                then,
                otherwise,
            } => {
                m.serialize_entry("cond", cond)?;
                m.serialize_entry("then", then)?;
                put_opt(m, "else", otherwise.as_ref())
            }
            I::ChooseFrom {
                choice,
                bind,
                body,
                pile_chooser,
                each_chooser,
                also_choose,
                start_with_controller,
                each,
            } => {
                put_opt(m, "each", each.then_some(&true))?;
                put_opt(m, "eachChooser", each_chooser.as_ref())?;
                put_opt(m, "alsoChoose", also_choose.as_ref())?;
                put_opt(m, "startWithController", start_with_controller.as_ref())?;
                put_opt(m, "pileChooser", pile_chooser.as_ref())?;
                m.serialize_entry("choice", choice)?;
                m.serialize_entry("bind", bind)?;
                m.serialize_entry("body", body)
            }
            I::RandomTrial {
                player,
                action,
                sides,
                count,
                until_loss,
                uncalled,
                keep,
                modifier,
                body,
            } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("action", action)?;
                put_opt(m, "count", count.as_ref())?;
                put_opt(m, "untilLoss", until_loss.as_ref())?;
                put_opt(m, "uncalled", uncalled.as_ref())?;
                put_opt(m, "sides", sides.as_ref())?;
                put_opt(m, "keep", keep.as_ref())?;
                put_opt(m, "modifier", modifier.as_ref())?;
                put_opt(m, "body", (!body.is_empty()).then_some(body))
            }
            I::LibraryUntil {
                combined,
                player,
                filter,
                count,
                exile,
                body,
            } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("filter", filter)?;
                put_opt(m, "count", count.as_ref())?;
                put_opt(m, "exile", exile.as_ref())?;
                put_opt(m, "combined", combined.as_ref())?;
                m.serialize_entry("body", body)
            }
            I::DealDamageGroup { body } => m.serialize_entry("body", body),
            I::FollowDamage {
                players,
                bind,
                body,
            } => {
                m.serialize_entry("bind", bind)?;
                put_opt(m, "players", players.then_some(&true))?;
                m.serialize_entry("body", body)
            }
            I::FollowMove {
                bind,
                body,
                before,
                controller_bind,
                previous_bind,
                bind_hidden,
                arrived_in,
                every_player,
            } => {
                put_opt(m, "arrivedIn", arrived_in.as_ref())?;
                put_opt(m, "everyPlayer", every_player.then_some(&true))?;
                put_opt(m, "bindHidden", bind_hidden.as_ref())?;
                put_opt(m, "before", before.as_ref())?;
                put_opt(m, "controllerBind", controller_bind.as_ref())?;
                put_opt(m, "previousBind", previous_bind.as_ref())?;
                m.serialize_entry("bind", bind)?;
                m.serialize_entry("body", body)
            }
            I::ForEach {
                iterator,
                bind,
                include_gone,
                body,
            } => {
                m.serialize_entry("iterator", iterator)?;
                put_opt(m, "bind", bind.as_ref())?;
                put_opt(m, "includeGone", include_gone.then_some(&true))?;
                m.serialize_entry("body", body)
            }
            I::Repeat {
                times,
                body,
                with_x,
            } => {
                put_opt(m, "withX", with_x.as_ref())?;
                m.serialize_entry("times", times)?;
                m.serialize_entry("body", body)
            }
            I::RepeatWhile {
                cond,
                max_iter,
                body,
            } => {
                m.serialize_entry("cond", cond)?;
                m.serialize_entry("maxIter", &max_iter.get())?;
                m.serialize_entry("body", body)
            }
            I::May { player, bind, body } => {
                m.serialize_entry("player", player)?;
                put_opt(m, "bind", bind.as_ref())?;
                m.serialize_entry("body", body)
            }
            I::Unless {
                payer,
                cost,
                body,
                if_paid,
                mandatory,
                unpaid_bind,
                first_payer,
                cost_x,
                cost_times,
                mana_cost_of,
                mana_cost_less,
            } => {
                put_opt(m, "manaCostOf", mana_cost_of.as_ref())?;
                put_opt(m, "reduceGeneric", mana_cost_less.as_ref())?;
                put_opt(m, "firstPayer", first_payer.as_ref())?;
                put_opt(m, "costX", cost_x.as_ref())?;
                put_opt(m, "costTimes", cost_times.as_ref())?;
                put_opt(m, "unpaidBind", unpaid_bind.as_ref())?;
                put_opt(m, "mandatory", mandatory.as_ref())?;
                put_opt(m, "ifPaid", if_paid.as_ref())?;
                m.serialize_entry("payer", payer)?;
                m.serialize_entry("cost", cost)?;
                m.serialize_entry("body", body)
            }
            I::ChooseMode {
                chooser,
                min,
                max,
                modes,
                hidden,
                random,
            } => {
                put_opt(m, "hidden", hidden.as_ref())?;
                put_opt(m, "random", random.as_ref())?;
                m.serialize_entry("chooser", chooser)?;
                m.serialize_entry("min", min)?;
                m.serialize_entry("max", max)?;
                m.serialize_entry("modes", modes)
            }
            _ => self.flat_members(m),
        }
    }

    /// Writes the members (other than `op`) of an op for which [`Instruction::is_nested`] does
    /// not hold; nested ops are handed to [`Instruction::nested_members`].
    #[inline(never)]
    fn flat_members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        use Instruction as I;
        match self {
            I::Draw { player, count } | I::Mill { player, count } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("count", count)
            }
            I::Discard {
                player,
                count,
                choice,
            } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("count", count)?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::Move {
                attached_to,
                entry_counters,
                attacking,
                objects,
                to_zone,
                position,
                face_down,
                face_down_as,
                enter_as,
                tapped,
                under_control_of,
                transformed,
                choice,
            } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("toZone", to_zone)?;
                put_opt(m, "position", position.as_ref())?;
                put_opt(m, "faceDown", face_down.as_ref())?;
                put_opt(m, "faceDownAs", face_down_as.as_ref())?;
                put_opt(m, "enterAs", enter_as.as_ref())?;
                put_opt(m, "tapped", tapped.as_ref())?;
                put_opt(m, "underControlOf", under_control_of.as_ref())?;
                put_opt(m, "transformed", transformed.as_ref())?;
                put_opt(m, "attachedTo", attached_to.as_ref())?;
                put_opt(m, "entryCounters", entry_counters.as_ref())?;
                put_opt(m, "attacking", attacking.as_ref())?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::SearchLibrary {
                attached_to,
                entry_counters,
                face_down,
                link_id,
                different_names,
                shares,
                max_total_mana_value,
                one_of_each,
                named_as_each,
                aura_for,
                remainder_zone,
                split_chooser,
                split_count,
                remainder_tapped,
                shuffle_first,
                include_graveyard,
                include_hand,
                under_control_of,
                tapped,
                reveal,
                player,
                selector,
                count,
                to_zone,
                position,
                choice,
            } => {
                put_opt(m, "attachedTo", attached_to.as_ref())?;
                put_opt(m, "entryCounters", entry_counters.as_ref())?;
                put_opt(m, "faceDown", face_down.as_ref())?;
                put_opt(m, "linkId", link_id.as_ref())?;
                put_opt(m, "differentNames", different_names.as_ref())?;
                put_opt(m, "shares", shares.as_ref())?;
                put_opt(m, "maxTotalManaValue", max_total_mana_value.as_ref())?;
                put_opt(m, "oneOfEach", one_of_each.as_ref())?;
                put_opt(m, "namedAsEach", named_as_each.as_ref())?;
                put_opt(m, "auraFor", aura_for.as_ref())?;
                put_opt(m, "remainderZone", remainder_zone.as_ref())?;
                put_opt(m, "splitChooser", split_chooser.as_ref())?;
                put_opt(m, "splitCount", split_count.as_ref())?;
                put_opt(m, "remainderTapped", remainder_tapped.as_ref())?;
                put_opt(m, "shuffleFirst", shuffle_first.as_ref())?;
                put_opt(m, "includeGraveyard", include_graveyard.as_ref())?;
                put_opt(m, "includeHand", include_hand.as_ref())?;
                put_opt(m, "underControlOf", under_control_of.as_ref())?;
                put_opt(m, "tapped", tapped.as_ref())?;
                put_opt(m, "reveal", reveal.as_ref())?;
                m.serialize_entry("player", player)?;
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("count", count)?;
                m.serialize_entry("toZone", to_zone)?;
                put_opt(m, "position", position.as_ref())?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::Shuffle { player } => m.serialize_entry("player", player),
            I::Reveal {
                objects,
                to,
                choice,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "to", to.as_ref())?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::LookAt { objects, player } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("player", player)
            }
            I::PutOnTopOrBottom {
                objects,
                player,
                choice,
            } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("player", player)?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::ExileUntil {
                objects,
                duration,
                face_down,
                host,
            } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("duration", duration)?;
                put_opt(m, "faceDown", face_down.as_ref())?;
                put_opt(m, "whileOnBattlefield", host.as_ref())
            }
            I::PlayPermissionGrant {
                objects,
                duration,
                who,
                also_as,
                exile_on_graveyard,
                limit,
                until_next_grant,
                enters_tapped,
                only_if,
            } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("duration", duration)?;
                m.serialize_entry("who", who)?;
                put_opt(m, "exileOnGraveyard", exile_on_graveyard.as_ref())?;
                put_opt(m, "limit", limit.as_ref())?;
                put_opt(m, "untilNextGrant", until_next_grant.as_ref())?;
                put_opt(m, "entersTapped", enters_tapped.as_ref())?;
                put_opt(m, "onlyIf", only_if.as_ref())?;
                put_opt(m, "alsoAs", also_as.as_ref())
            }
            I::DealDamage {
                source,
                recipients,
                amount,
                unpreventable,
                divided,
                excess_to,
                choice,
            } => {
                m.serialize_entry("source", source)?;
                m.serialize_entry("recipients", recipients)?;
                m.serialize_entry("amount", amount)?;
                put_opt(m, "unpreventable", unpreventable.as_ref())?;
                put_opt(m, "divided", divided.as_ref())?;
                put_opt(m, "excessTo", excess_to.as_ref())?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::CreateEmblem {
                player,
                abilities,
                until_end_of_turn,
                linked_to_source,
            } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("abilities", abilities)?;
                if *until_end_of_turn {
                    m.serialize_entry("untilEndOfTurn", &true)?;
                }
                if *linked_to_source {
                    m.serialize_entry("linkedToSource", &true)?;
                }
                Ok(())
            }
            I::RedirectDamage {
                from,
                to,
                duration,
                amount,
                live_group,
                optional,
            } => {
                m.serialize_entry("from", from)?;
                m.serialize_entry("to", to)?;
                m.serialize_entry("duration", duration)?;
                put_opt(m, "liveGroup", live_group.then_some(&true))?;
                put_opt(m, "optional", optional.then_some(&true))?;
                put_opt(m, "amount", amount.as_ref())
            }
            I::ExchangeLife { first, second } => {
                m.serialize_entry("first", first)?;
                m.serialize_entry("second", second)
            }
            I::Fight { first, second } | I::ExchangeControl { first, second } => {
                m.serialize_entry("first", first)?;
                m.serialize_entry("second", second)
            }
            I::Bite { source, target } => {
                m.serialize_entry("source", source)?;
                m.serialize_entry("target", target)
            }
            I::GainLife { player, amount }
            | I::LoseLife { player, amount }
            | I::SetLife { player, amount } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("amount", amount)
            }
            I::Prevent {
                duration,
                source,
                recipients,
                amount,
                combat_only,
                choose_source,
                next_time,
                live_groups,
                include_controller,
                gain_prevented_life,
                divided,
            } => {
                m.serialize_entry("duration", duration)?;
                put_opt(m, "source", source.as_ref())?;
                put_opt(m, "recipients", recipients.as_ref())?;
                put_opt(m, "amount", amount.as_ref())?;
                put_opt(m, "combatOnly", combat_only.as_ref())?;
                put_opt(m, "chooseSource", choose_source.as_ref())?;
                put_opt(m, "nextTime", next_time.as_ref())?;
                put_opt(m, "liveGroups", live_groups.as_ref())?;
                put_opt(m, "includeController", include_controller.as_ref())?;
                put_opt(m, "gainPreventedLife", gain_prevented_life.as_ref())?;
                put_opt(m, "divided", divided.as_ref())
            }
            I::Destroy {
                objects,
                no_regeneration,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "noRegeneration", no_regeneration.as_ref())
            }
            I::Sacrifice {
                player,
                selector,
                count,
                choice,
            } => {
                m.serialize_entry("player", player)?;
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("count", count)?;
                put_opt(m, "choice", choice.as_ref())
            }
            I::PutSticker { objects, kind } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "kind", kind.as_ref())
            }
            I::Regenerate { objects, then } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "then", then.as_ref())
            }
            I::RemoveFromCombat { objects, unblocks } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "unblocks", unblocks.then_some(&true))
            }
            I::BecomeBlocked { objects, by } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "by", by.as_ref())
            }
            I::PhaseOut {
                objects,
                until_visit_roll,
                until_source_leaves,
                until_source_untaps,
                tap_on_phase_in,
            } => {
                m.serialize_entry("objects", objects)?;
                let until = if *until_source_untaps {
                    "SOURCE_LEAVES_OR_UNTAPS"
                } else {
                    "SOURCE_LEAVES"
                };
                put_opt(m, "until", until_source_leaves.then_some(&until))?;
                put_opt(m, "untilVisitRoll", until_visit_roll.as_ref())?;
                put_opt(m, "tapOnPhaseIn", tap_on_phase_in.then_some(&true))
            }
            I::Goad { objects, ends } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "ends", ends.then_some(&true))
            }
            I::Transform { objects }
            | I::Convert { objects }
            | I::Meld { objects }
            | I::Explore { objects } => m.serialize_entry("objects", objects),
            I::Connive { objects, n } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "n", n.as_ref())
            }
            I::Cloak {
                objects,
                player,
                shuffled,
                tapped,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "player", player.as_ref())?;
                put_opt(m, "shuffled", shuffled.then_some(&true))?;
                put_opt(m, "tapped", tapped.then_some(&true))
            }
            I::Manifest {
                objects,
                player,
                shuffled,
                tapped,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "player", player.as_ref())?;
                put_opt(m, "shuffled", shuffled.then_some(&true))?;
                put_opt(m, "tapped", tapped.then_some(&true))
            }
            I::CounterSpell {
                objects,
                unless,
                abilities,
                destination,
                generic_unless,
                remember_sources,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "abilities", abilities.as_ref())?;
                put_opt(m, "destination", destination.as_ref())?;
                put_opt(m, "genericUnless", generic_unless.as_ref())?;
                put_opt(m, "unless", unless.as_ref())?;
                put_opt(m, "rememberSources", remember_sources.as_ref())
            }
            I::PutCounters {
                maximum_total,
                objects,
                kind,
                count,
                divided,
                up_to,
            } => {
                m.serialize_entry("objects", objects)?;
                crate::expr::put_counter_kind(m, kind)?;
                m.serialize_entry("count", count)?;
                put_opt(m, "upTo", up_to.then_some(&true))?;
                put_opt(m, "maximumTotal", maximum_total.as_ref())?;
                put_opt(m, "divided", divided.as_ref())
            }
            I::RemoveCounters {
                objects,
                kind,
                count,
            } => {
                m.serialize_entry("objects", objects)?;
                crate::expr::put_counter_kind(m, kind)?;
                m.serialize_entry("count", count)
            }
            I::RemoveSelectedCounters {
                objects,
                kind,
                count,
                up_to,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "kind", kind.as_ref())?;
                put_opt(m, "count", count.as_ref())?;
                put_opt(m, "upTo", up_to.as_ref())
            }
            I::CopyCounters {
                from,
                objects,
                kind,
                each,
                or_remove,
            } => {
                put_opt(m, "each", each.as_ref())?;
                put_opt(m, "orRemove", or_remove.then_some(&true))?;
                put_opt(m, "from", from.as_ref())?;
                m.serialize_entry("objects", objects)?;
                put_opt(m, "kind", kind.as_ref())
            }
            I::MoveCounters {
                from,
                to,
                kind,
                count,
            } => {
                m.serialize_entry("from", from)?;
                m.serialize_entry("to", to)?;
                crate::expr::put_counter_kind(m, kind)?;
                m.serialize_entry("count", count)
            }
            I::Proliferate { choice } => put_opt(m, "choice", choice.as_ref()),
            I::CreateToken {
                token,
                count,
                modifiers,
                controller,
            } => {
                match token {
                    TokenSource::Def(d) => m.serialize_entry("tokenDef", d)?,
                    TokenSource::Inline(i) => m.serialize_entry("inline", i)?,
                }
                m.serialize_entry("count", count)?;
                put_opt(m, "modifiers", modifiers.as_ref())?;
                put_opt(m, "controller", controller.as_ref())
            }
            I::CreatePredefinedToken { kind, count } => {
                m.serialize_entry("kind", kind)?;
                put_opt(m, "count", count.as_ref())
            }
            I::CreateCopyToken { of, count, except } => {
                m.serialize_entry("of", of)?;
                put_opt(m, "count", count.as_ref())?;
                put_opt(m, "except", except.as_ref())
            }
            I::Populate | I::ChaosEnsues | I::Venture | I::RingTempts => Ok(()),
            I::Amass {
                player,
                n,
                subtype,
                remember_as,
            } => {
                put_opt(m, "player", player.as_ref())?;
                m.serialize_entry("n", n)?;
                put_opt(m, "subtype", subtype.as_ref())?;
                put_opt(m, "rememberAs", remember_as.as_ref())
            }
            I::Blight { n, player } => {
                m.serialize_entry("n", n)?;
                put_opt(m, "player", player.as_ref())
            }
            I::Incubate { n } | I::EmpowerAlly { n } | I::Discover { n } => {
                m.serialize_entry("n", n)
            }
            I::CopySpellOrAbility {
                objects,
                new_targets,
                for_each_target,
                copier,
                except,
                grants,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "newTargets", new_targets.as_ref())?;
                put_opt(m, "forEachTarget", for_each_target.as_ref())?;
                put_opt(m, "copier", copier.as_ref())?;
                put_opt(m, "except", except.as_ref())?;
                put_opt(m, "grants", grants.as_ref())
            }
            I::ChangeTargets {
                objects,
                choice,
                new_target,
                to,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "choice", choice.as_ref())?;
                put_opt(m, "newTarget", new_target.as_ref())?;
                put_opt(m, "to", to.as_ref())
            }
            I::CastFrom {
                max_spells,
                max_mana_value,
                offer,
                spell_filter,
                exile_on_graveyard,
                spend_as,
                objects,
                without_paying,
                alt_cost,
                alt_cost_keyword,
                additional_cost,
                transformed,
                lands,
                caster,
            } => {
                m.serialize_entry("objects", objects)?;
                put_opt(m, "caster", caster.as_ref())?;
                put_opt(m, "lands", lands.as_ref())?;
                put_opt(m, "exileOnGraveyard", exile_on_graveyard.as_ref())?;
                put_opt(m, "maxSpells", max_spells.as_ref())?;
                put_opt(m, "maxManaValue", max_mana_value.as_ref())?;
                put_opt(m, "offer", offer.as_ref())?;
                put_opt(m, "spellFilter", spell_filter.as_ref())?;
                put_opt(m, "spendAs", spend_as.as_ref())?;
                put_opt(m, "withoutPaying", without_paying.as_ref())?;
                put_opt(m, "altCost", alt_cost.as_ref())?;
                put_opt(m, "altCostKeyword", alt_cost_keyword.as_ref())?;
                put_opt(m, "additionalCost", additional_cost.as_ref())?;
                put_opt(m, "transformed", transformed.as_ref())
            }
            I::TapOrUntap { objects, action } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("action", action)
            }
            I::TurnFaceUp { objects, profile } | I::TurnFaceDown { objects, profile } => {
                m.serialize_entry("objects", objects)?;
                if let Some(listed) = profile.as_deref().and_then(super::FaceDownAs::of_text) {
                    return m.serialize_entry("faceDownAs", &listed);
                }
                put_opt(m, "profile", profile.as_ref())
            }
            I::Attach { objects, to } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("to", to)
            }
            I::GainControl {
                objects,
                duration,
                player,
            } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("duration", duration)?;
                put_opt(m, "player", player.as_ref())
            }
            I::SetDesignation { kind, value, to } => {
                m.serialize_entry("kind", kind)?;
                m.serialize_entry("value", value)?;
                put_opt(m, "to", to.as_ref())
            }
            I::IncreaseSpeed { player, amount } => {
                m.serialize_entry("player", player)?;
                put_opt(m, "amount", amount.as_ref())
            }
            I::MutateMerge { objects, onto } => {
                m.serialize_entry("objects", objects)?;
                m.serialize_entry("onto", onto)
            }
            I::Waterbend { cost } => m.serialize_entry("cost", cost),
            I::CreateContinuousEffect {
                effects,
                duration,
                lock_affected_set,
            } => {
                m.serialize_entry("effects", effects)?;
                m.serialize_entry("duration", duration)?;
                put_opt(m, "lockAffectedSet", lock_affected_set.as_ref())
            }
            I::Vote {
                voters,
                choice,
                store,
                controller_first,
                voter_bind,
            } => {
                put_opt(m, "controllerFirst", controller_first.as_ref())?;
                m.serialize_entry("voters", voters)?;
                put_opt(m, "voterBind", voter_bind.as_ref())?;
                m.serialize_entry("choice", choice)?;
                m.serialize_entry("store", store)
            }
            I::Remember { key, into, source } => {
                m.serialize_entry("key", key)?;
                m.serialize_entry("into", into)?;
                source.members(m)
            }

            I::NativeEffect(n) => n.members(m),
            I::CreateDelayedTrigger { .. }
            | I::ReflexiveTrigger { .. }
            | I::If { .. }
            | I::DealDamageGroup { .. }
            | I::RandomTrial { .. }
            | I::LibraryUntil { .. }
            | I::ChooseFrom { .. }
            | I::FollowDamage { .. }
            | I::FollowMove { .. }
            | I::ForEach { .. }
            | I::Repeat { .. }
            | I::RepeatWhile { .. }
            | I::May { .. }
            | I::Unless { .. }
            | I::ChooseMode { .. } => self.nested_members(m),
        }
    }
}

/// Whether `p` can be asked of an ability on the stack, which has no characteristics of a card.
fn fits_abilities(p: &crate::expr::PredicateAST) -> bool {
    use crate::expr::{PredicateAST as P, ReferenceAST};
    match p {
        P::And(ps) | P::Or(ps) => ps.iter().all(fits_abilities),
        P::Not(p) => fits_abilities(p),
        P::ControlledBy { .. } => true,
        P::SameAs { reference } => *reference == ReferenceAST::SelfRef,
        _ => false,
    }
}
