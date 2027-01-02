// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Short plain words for what a "may" of a resolution offers (CR 608.2d), such as "Search your
//! library". Only the kinds of the instructions and their printed numbers are read, never an
//! object, so the words tell nobody anything hidden. An empty answer means that there are no good
//! words and a client shows the card's text.

use fineprint_dsl::choice::ChoiceSpec;
use fineprint_dsl::effect::{Instruction, TapAction};
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST, Zone,
};

/// What `player` is offered by "may `body`", or an empty text.
pub(super) fn optional_part(player: &PlayerSelectorAST, body: &[Instruction]) -> String {
    let mut words: Vec<String> = Vec::new();
    for instruction in body {
        if matches!(instruction, Instruction::Remember { .. }) {
            continue;
        }
        // What only follows up on the first action needs no words of its own.
        if !words.is_empty()
            && matches!(
                instruction,
                Instruction::Shuffle { .. }
                    | Instruction::If { .. }
                    | Instruction::CreateContinuousEffect { .. }
                    | Instruction::CreateDelayedTrigger { .. }
            )
        {
            continue;
        }
        let word = one(player, instruction);
        if words.last() == Some(&word) {
            continue;
        }
        // Half of what is offered would mislead.
        let turns = words.first().is_some_and(|w| w.starts_with("A player"))
            && !word.starts_with("A player");
        if word.is_empty() || words.len() == 2 || turns {
            return String::new();
        }
        words.push(word);
    }
    let mut words = words.into_iter();
    let mut text = words.next().unwrap_or_default();
    for next in words {
        let mut letters = next.chars();
        let first = letters.next().map(|c| c.to_ascii_lowercase());
        text.push_str(", then ");
        text.extend(first);
        text.push_str(letters.as_str());
    }
    text
}

fn number(value: &ValueExpressionAST) -> Option<i64> {
    match value {
        ValueExpressionAST::Literal(n) => Some(*n),
        _ => None,
    }
}

/// "a card", "3 cards" or, for a computed number, "cards".
fn counted(count: Option<i64>, one: &str, many: &str) -> String {
    let article = match one.starts_with(['a', 'e', 'i', 'o', 'u']) {
        true => "an",
        false => "a",
    };
    match count {
        Some(1) => format!("{article} {one}"),
        Some(n) => format!("{n} {many}"),
        None => many.to_owned(),
    }
}

/// "this card", "the target" or "the card": what a reference names, without naming it.
fn named(reference: &ReferenceAST, this: &str) -> String {
    match reference {
        ReferenceAST::SelfRef => format!("this {this}"),
        _ => "it".to_owned(),
    }
}

fn target_or(objects: &ObjectSelectorAST, this: &str) -> Option<String> {
    let text = serde_json::to_value(objects).ok()?;
    match objects {
        _ if text["ref"] == "TARGET" => Some("the target".to_owned()),
        ObjectSelectorAST::Ref(reference) => Some(named(reference, this)),
        ObjectSelectorAST::Filter(_) => None,
    }
}

/// Whether the filter takes only objects that `player` owns or controls.
fn own(player: &PlayerSelectorAST, predicate: Option<&PredicateAST>) -> bool {
    match predicate {
        Some(PredicateAST::OwnedBy { player: p } | PredicateAST::ControlledBy { player: p }) => {
            p == player
        }
        Some(PredicateAST::And(parts)) => parts.iter().any(|part| own(player, Some(part))),
        _ => false,
    }
}

fn moved(
    player: &PlayerSelectorAST,
    objects: &ObjectSelectorAST,
    to: Zone,
    choice: Option<&ChoiceSpec>,
) -> String {
    let most = choice.map(|c| {
        let max = c.max.as_ref().map_or(Some(1), number);
        let fewer = c.min.as_ref().is_some_and(|min| number(min) != max);
        (max, c.up_to == Some(true) || fewer)
    });
    let (what, from) = match objects {
        ObjectSelectorAST::Filter(filter) => {
            // Without a choice or a count, every matching object moves.
            let Some((count, up_to)) =
                most.or_else(|| Some((number(filter.count.as_deref()?), false)))
            else {
                return String::new();
            };
            let from = filter.zones.as_deref().unwrap_or(&[Zone::Battlefield]);
            // Where several players each decide, the choice names them by a variable.
            let chooser = choice.map(|c| &c.chooser).filter(|chooser| {
                matches!(chooser, PlayerSelectorAST::Ref(ReferenceAST::Bound { .. }))
            });
            let mine = [Some(player), chooser]
                .into_iter()
                .flatten()
                .any(|who| own(who, filter.predicate.as_deref()));
            let (card, cards) = match from {
                [Zone::Battlefield] => ("permanent", "permanents"),
                _ => ("card", "cards"),
            };
            let whose = if mine { "your" } else { "a" };
            let from = match from {
                [Zone::Hand] => format!(" from {whose} hand"),
                [Zone::Graveyard] => format!(" from {whose} graveyard"),
                [Zone::Hand, Zone::Graveyard] => format!(" from {whose} hand or graveyard"),
                [Zone::Exile] => " from exile".to_owned(),
                [Zone::Battlefield] => String::new(),
                _ => String::new(),
            };
            let some = counted(count, card, cards);
            match up_to && count.is_some_and(|n| n > 1) {
                true => (format!("up to {some}"), from),
                false => (some, from),
            }
        }
        ObjectSelectorAST::Ref(_) => match target_or(objects, "card") {
            Some(what) => (what, String::new()),
            None => return String::new(),
        },
    };
    let on_battlefield = matches!(objects, ObjectSelectorAST::Filter(f)
        if matches!(f.zones.as_deref(), None | Some([Zone::Battlefield])));
    match to {
        Zone::Battlefield if from.ends_with("graveyard") => {
            format!("Return {what}{from} to the battlefield")
        }
        Zone::Battlefield => format!("Put {what}{from} onto the battlefield"),
        Zone::Hand if from.ends_with("graveyard") => {
            format!("Return {what}{from} to your hand")
        }
        Zone::Hand if on_battlefield && what != "it" => {
            format!("Return {what} to its owner's hand")
        }
        Zone::Hand if from.is_empty() => format!("Put {what} into its owner's hand"),
        Zone::Hand => format!("Put {what}{from} into your hand"),
        Zone::Exile => format!("Exile {what}{from}"),
        Zone::Graveyard => format!("Put {what}{from} into the graveyard"),
        Zone::Library => format!("Put {what}{from} into the library"),
        _ => String::new(),
    }
}

fn one(player: &PlayerSelectorAST, instruction: &Instruction) -> String {
    use Instruction as I;
    // "Draw a card" for the player who decides, "That player draws a card" for another one.
    let deed = |who: &PlayerSelectorAST, verb: &str, third: &str, what: &str| {
        if who == player {
            format!("{verb} {what}")
        } else {
            format!("A player {third} {what}")
        }
    };
    match instruction {
        I::SearchLibrary { player: who, .. } if who == player => "Search your library".to_owned(),
        I::SearchLibrary { .. } => "Search a library".to_owned(),
        I::Shuffle { player: who } if who == player => "Shuffle your library".to_owned(),
        I::Draw { player: who, count } => deed(
            who,
            "Draw",
            "draws",
            &counted(number(count), "card", "cards"),
        ),
        I::Mill { player: who, count } => deed(
            who,
            "Mill",
            "mills",
            &counted(number(count), "card", "cards"),
        ),
        I::Discard {
            player: who, count, ..
        } => deed(
            who,
            "Discard",
            "discards",
            &counted(number(count), "card", "cards"),
        ),
        I::GainLife {
            player: who,
            amount,
        } => {
            let life = number(amount).map_or("life".to_owned(), |n| format!("{n} life"));
            deed(who, "Gain", "gains", &life)
        }
        I::LoseLife {
            player: who,
            amount,
        } => {
            let life = number(amount).map_or("life".to_owned(), |n| format!("{n} life"));
            deed(who, "Lose", "loses", &life)
        }
        I::Sacrifice {
            player: who,
            selector,
            count,
            ..
        } => {
            let what = match selector {
                ObjectSelectorAST::Ref(reference) => named(reference, "permanent"),
                ObjectSelectorAST::Filter(_) => counted(number(count), "permanent", "permanents"),
            };
            deed(who, "Sacrifice", "sacrifices", &what)
        }
        I::Move {
            objects,
            to_zone,
            choice,
            ..
        } => moved(player, objects, *to_zone, choice.as_ref()),
        I::Destroy { objects, .. } => target_or(objects, "permanent")
            .map_or_else(String::new, |what| format!("Destroy {what}")),
        I::TapOrUntap { objects, action } => {
            let verb = match action {
                TapAction::Tap => "Tap",
                TapAction::Untap => "Untap",
            };
            target_or(objects, "permanent")
                .map_or_else(String::new, |what| format!("{verb} {what}"))
        }
        I::Transform { objects } => target_or(objects, "permanent")
            .map_or_else(String::new, |what| format!("Transform {what}")),
        I::PutCounters {
            objects,
            kind,
            count,
            ..
        } => target_or(objects, "permanent").map_or_else(String::new, |what| {
            // A kind that is chosen before has no word yet.
            if kind.starts_with('$') {
                return format!("Put a counter on {what}");
            }
            let counters = counted(
                number(count),
                &format!("{kind} counter"),
                &format!("{kind} counters"),
            );
            format!("Put {counters} on {what}")
        }),
        I::DealDamage { amount, .. } => {
            number(amount).map_or("Deal damage".to_owned(), |n| format!("Deal {n} damage"))
        }
        I::CreateToken { count, .. } => {
            format!("Create {}", counted(number(count), "token", "tokens"))
        }
        I::CreatePredefinedToken { kind, count } => {
            let count = count.as_ref().map_or(Some(1), number);
            let tokens = counted(count, &format!("{kind} token"), &format!("{kind} tokens"));
            format!("Create {tokens}")
        }
        I::CastFrom { objects, .. } => target_or(objects, "card")
            .map_or("Cast a spell".to_owned(), |what| format!("Cast {what}")),
        I::CopySpellOrAbility { .. } => "Copy a spell or ability".to_owned(),
        I::FollowMove { body, .. } => optional_part(player, body),
        I::Repeat { times, body, .. } if number(times) == Some(1) => optional_part(player, body),
        _ => String::new(),
    }
}
