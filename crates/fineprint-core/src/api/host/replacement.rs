// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolve active replacement definitions at live event boundaries (REQ-EVENT-001).
use super::event_clauses::chosen_opponent;
use super::work_limits::Fault;
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, DefinitionError,
    PendingChoiceRequest, ValidatorContract, ValidatorRule,
};
use crate::effects::EffectHost;
use crate::events::CounterTarget;
use crate::replacement::{Tier, choose_replacement, tier_from_ability};
use fineprint_dsl::ability::{
    AbilityAST, EventKind, EventSubject, FilterValue as Field, ReplacementAbilityAST, ReplacementOp,
};
use fineprint_dsl::expr::{ObjectSelectorAST, PlayerGroup, ReferenceAST};
use std::collections::BTreeSet;

mod cohort;
pub(super) use cohort::valid_extra_tokens;
mod sba;
pub(super) use sba::LiveRedirects;
mod shared_rules;
use shared_rules::SharedRules;

/// Beside the multiplier `MANA_SPENT_TO_CAST`: only mana from sources of this quality.
pub(super) const MANA_SOURCE: &str = "counterManaSource";
mod unread;
pub(super) use unread::{unread, unread_entry_grant};

struct MoveChanges<'a> {
    by: Option<PlayerId>,
    counters: Option<(String, i64)>,
    shuffles: &'a mut Vec<AfterMove>,
    /// Forgotten before anything changes the match.
    shared: &'a mut SharedRules,
}

/// What an applied replacement of a move still does once the move is over.
pub(super) enum AfterMove {
    Shuffle(PlayerId),
    Do(Box<MoveFollowup>),
    /// What a replacement of counters does once they are there.
    Count(Box<CountFollowup>),
}

/// The second part of "they get one counter instead, and …" for the player that got them.
#[derive(Clone)]
pub(super) struct CountFollowup {
    rule: Rule,
    player: PlayerId,
}

/// The instructions of a replacement that fixes a number of counters and does something more.
fn counted_and_more(a: &ReplacementAbilityAST) -> Option<&[fineprint_dsl::effect::Instruction]> {
    match a.replace_with.as_slice() {
        [
            ReplacementOp::ModifyEvent { set },
            ReplacementOp::Instead { instructions },
        ] if set.len() == 1 && matches!(set.get("amount"), Some(Field::Int(0..))) => {
            Some(instructions)
        }
        _ => None,
    }
}

/// Whether [`World::replace_counters`] fixes the number of counters for `a`, with something more
/// to do only for the counters of a player.
pub(super) fn fixes_counters(a: &ReplacementAbilityAST, players: bool) -> bool {
    counted_and_more(a).is_some_and(|more| players && !more.is_empty())
        || matches!(a.replace_with.as_slice(), [ReplacementOp::ModifyEvent { set }]
            if set.len() == 1 && matches!(set.get("amount"), Some(Field::Int(0..))))
}

/// The second part of "[move it there] instead, and [do something]" (CR 614.1a).
#[derive(Clone)]
pub(super) struct MoveFollowup {
    rule: Rule,
    /// The object before the move, and where the first part sends it.
    object: ObjectId,
    to: ZoneKind,
}

/// The instructions of a replacement that changes where an object goes and does something more.
fn moved_and_more(a: &ReplacementAbilityAST) -> Option<&[fineprint_dsl::effect::Instruction]> {
    match a.replace_with.as_slice() {
        [
            ReplacementOp::ModifyEvent { set },
            ReplacementOp::Instead { instructions },
        ] if set.len() == 1 && matches!(set.get("to"), Some(Field::Zone(_))) => Some(instructions),
        _ => None,
    }
}

/// "If [this holds], that player instead puts it onto the battlefield, then does something more":
/// the condition, judged before the entry with the player as THAT_PLAYER, and the instructions.
fn entered_and_more(
    a: &ReplacementAbilityAST,
) -> Option<(
    &fineprint_dsl::expr::PredicateAST,
    &[fineprint_dsl::effect::Instruction],
)> {
    let [
        ReplacementOp::ModifyEvent { set },
        ReplacementOp::Instead { instructions },
    ] = a.replace_with.as_slice()
    else {
        return None;
    };
    match set.get("thenIf") {
        Some(Field::Predicate(test)) if set.len() == 1 && a.matcher.event == EventKind::Enters => {
            Some((test, instructions))
        }
        _ => None,
    }
}

/// What a replacement still does once the object `entrant` has entered.
#[derive(Clone, Debug)]
pub(super) struct EntryFollowup {
    source: ObjectId,
    controller: PlayerId,
    ability: String,
    instructions: Vec<fineprint_dsl::effect::Instruction>,
    /// The player under whose control the object enters.
    player: PlayerId,
}

crate::rename::rename_ids!(EntryFollowup { source, instructions } keep { controller, ability, player });

/// What `a` makes of a life total that would be reduced to 0 or less, and what happens then
/// (CR 614.1a, 614.6): `[MODIFY_EVENT{lifeBecomes}, INSTEAD]` of LIFE_LOST with the one filter
/// `reducesToZero`.
pub(super) fn saves_life(
    a: &ReplacementAbilityAST,
) -> Option<(i64, &[fineprint_dsl::effect::Instruction])> {
    let filters = a.matcher.filters.as_ref()?;
    if a.matcher.event != EventKind::LifeLost
        || a.optional == Some(true)
        || has_limited_uses(a)
        || filters.len() != 1
        || filters.get("reducesToZero") != Some(&Field::Bool(true))
        || !matches!(
            a.matcher.affected,
            EventSubject::Players(_)
                | EventSubject::Object(ObjectSelectorAST::Ref(
                    ReferenceAST::Controller | ReferenceAST::EachOpponent | ReferenceAST::Enchanted
                ))
        )
    {
        return None;
    }
    let (set, then) = match a.replace_with.as_slice() {
        [ReplacementOp::ModifyEvent { set }] => (set, &[][..]),
        [
            ReplacementOp::ModifyEvent { set },
            ReplacementOp::Instead { instructions },
        ] => (set, instructions.as_slice()),
        _ => return None,
    };
    match (set.len(), set.get("lifeBecomes")) {
        (1, Some(Field::Int(n))) if *n > 0 => Some((*n, then)),
        _ => None,
    }
}

/// The member of MODIFY_EVENT by which the entrant may exchange its text box with that of another
/// permanent that meets the condition.
const EXCHANGE_TEXT: &str = "exchangeText";

/// The action of a rule by which something else happens instead of a destruction.
const DESTROYED_INSTEAD: &str = "DESTROYED_INSTEAD";

/// The action of a rule by which the next permanents enter as copies of a certain one.
const ENTER_AS_COPY: &str = "ENTER_AS_COPY";

/// Whether `v` is a filter of permanents.
fn permanents_filter(v: &serde_json::Value) -> bool {
    matches!(serde_json::from_value(v.clone()), Ok(ObjectSelectorAST::Filter(f))
        if f.count.is_none()
            && f.zones.as_deref().is_none_or(|z| z == [fineprint_dsl::expr::Zone::Battlefield]))
}

/// Whether `rule` exiles what would die, whichever permanents its filter selects then.
pub(super) fn is_dying_rule(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|a| a == "DIES_TO_EXILE")
        && !rule.params.contains_key("then")
}

/// Whether `rule` makes what its filter selects enter tapped.
pub(super) fn is_entry_rule(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    rule.kind == fineprint_dsl::ability::RuleKind::ZoneRule
        && rule
            .params
            .get("action")
            .is_some_and(|a| a == "ENTER_TAPPED")
}

/// The member of a rule that is about the next matching spell that its controller casts.
const NEXT_CAST: &str = "nextCast";

/// The replacement ability that a live rule of a resolved effect stands for: permanents enter with
/// counters, counters that are put are changed, or cards are exiled instead of going to a graveyard.
/// `Err` says what a match couldn't carry out, `None` that `rule` is no such rule (REQ-ING-008).
fn replacing_rule(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<Result<ReplacementAbilityAST, String>> {
    use serde_json::{Value, json};
    if rule.kind != fineprint_dsl::ability::RuleKind::ZoneRule {
        return None;
    }
    let param = |key: &str| rule.params.get(key);
    let action = param("action")?.as_str()?;
    let only = |keys: &[&str]| {
        rule.cost.is_none()
            && rule.fallback_cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| k == "action" || k.starts_with("fixed:") || keys.contains(&k.as_str()))
    };
    let refuse = |why: &str| Some(Err(format!("ZONE_RULE {action}: {why}")));
    let ability = match action {
        "ENTER_WITH_COUNTERS" => {
            let kind = param("counterKind").and_then(Value::as_str);
            // CR 608.2h. A number that the effect still has to work out is a number here.
            let open = param("count").filter(|v| !v.is_number()).is_some_and(|v| {
                serde_json::from_value::<fineprint_dsl::expr::ValueExpressionAST>(v.clone()).is_ok()
            });
            let count = param("count").and_then(Value::as_i64).or(open.then_some(1));
            let filter = param("objects").filter(|v| {
                matches!(serde_json::from_value((*v).clone()), Ok(ObjectSelectorAST::Filter(f))
                    if f.count.is_none()
                        && f.zones.as_deref().is_none_or(|z| z == [fineprint_dsl::expr::Zone::Battlefield]))
            });
            let (Some(kind), Some(count @ 1..), Some(objects), true) = (
                kind,
                count,
                filter,
                only(&["objects", "counterKind", "count", "once", NEXT_CAST])
                    && param("once").is_none_or(|v| v == true)
                    && param(NEXT_CAST).is_none_or(|v| v == true && param("once").is_none()),
            ) else {
                return refuse(
                    "it needs a filter of permanents, a counterKind and a positive count",
                );
            };
            // The entrant comes from another zone (CR 614.12).
            let mut objects = objects.clone();
            if let Some(filter) = objects.as_object_mut() {
                filter.remove("zones");
            }
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ENTERS","affected":objects},
                "replaceWith":[{"op":"MODIFY_EVENT",
                    "set":{"counterKind":kind,"counterCount":count}}]})
        }
        // CR 614.1c, 707.5. The original is fixed when the effect is created, as `bound:copyOf`.
        ENTER_AS_COPY => {
            let objects = param("objects").filter(|v| permanents_filter(v));
            let named = param("copyOf").is_some_and(|v| {
                matches!(
                    serde_json::from_value((*v).clone()),
                    Ok(ObjectSelectorAST::Ref(
                        ReferenceAST::Bound { .. } | ReferenceAST::Target { .. }
                    ))
                )
            });
            let (Some(objects), true, true, true) = (
                objects,
                named,
                only(&["objects", "copyOf", "bound:copyOf", "once"]),
                param("once").is_some_and(|v| *v == true),
            ) else {
                return refuse(
                    "it needs a filter of permanents, a copyOf that is BOUND or a TARGET, once, \
                     and nothing else",
                );
            };
            let mut objects = objects.clone();
            if let Some(filter) = objects.as_object_mut() {
                filter.remove("zones");
            }
            let original = match param("bound:copyOf") {
                Some(id) => json!({"zones":["BATTLEFIELD"],"pred":"SAME_AS",
                    "ref":"GRANT_SOURCE","grantObject":id}),
                None => json!({"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    {"pred":"IS_TOKEN"},{"op":"NOT","condition":{"pred":"IS_TOKEN"}}]}),
            };
            // A definition writes COPY_ENTRY for its own entry alone, this rule for what it selects.
            let ability = json!({"kind":"REPLACEMENT","abilityId":"rule","tierHint":"COPY_ETB",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"COPY_ENTRY","selector":original}]});
            let ability = serde_json::from_value::<ReplacementAbilityAST>(ability);
            let affected = serde_json::from_value::<ObjectSelectorAST>(objects);
            return Some(match (ability, affected) {
                (Ok(mut ability), Ok(affected)) => {
                    ability.matcher.affected = EventSubject::Object(affected);
                    Ok(ability)
                }
                (Err(e), _) | (_, Err(e)) => Err(format!("ZONE_RULE {action}: {e}")),
            });
        }
        "ENTER_TO_EXILE" => {
            let objects = param("objects").filter(|v| {
                matches!(serde_json::from_value((*v).clone()), Ok(ObjectSelectorAST::Filter(f))
                    if f.count.is_none() && f.zones.is_none())
            });
            let (Some(objects), true) = (objects, only(&["objects"])) else {
                return refuse("it needs a filter of objects without zones, and nothing else");
            };
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ZONE_CHANGE","affected":objects,
                    "filters":{"to":"BATTLEFIELD","cast":false}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]})
        }
        "ENTER_UNDER_YOUR_CONTROL" => {
            let objects = param("objects").filter(|v| {
                matches!(serde_json::from_value((*v).clone()), Ok(ObjectSelectorAST::Filter(f))
                    if f.count.is_none() && f.zones.is_none())
            });
            let (Some(objects), true) = (objects, only(&["objects"])) else {
                return refuse("it needs a filter of objects without zones, and nothing else");
            };
            // CR 614.1c, 616.1. The controller is that of the effect.
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ENTERS","affected":objects},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"controller":"CONTROLLER"}}]})
        }
        "GRAVEYARD_TO_EXILE" => {
            let players = param("players").filter(|v| {
                matches!(
                    serde_json::from_value((*v).clone()),
                    Ok(fineprint_dsl::expr::PlayerSelectorAST::Ref(
                        ReferenceAST::Controller | ReferenceAST::EachOpponent
                    )) | Ok(fineprint_dsl::expr::PlayerSelectorAST::Players(
                        PlayerGroup::AllPlayers
                    ))
                )
            });
            let (Some(players), true) = (players, only(&["players"])) else {
                return refuse(
                    "it needs players CONTROLLER, EACH_OPPONENT or ALL_PLAYERS, and nothing else",
                );
            };
            // CR 108.3, 111.1. A card goes to its owner's graveyard, and a token is no card.
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ZONE_CHANGE","filters":{"to":"GRAVEYARD"},"affected":{
                    "op":"AND","conditions":[
                        {"pred":"OWNED_BY","player":players},
                        {"op":"NOT","condition":{"pred":"IS_TOKEN"}}]}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]})
        }
        "EXILE_AS_RESOLVES" => {
            // The objects are fixed when the effect is created, as `bound:objects`.
            let mut spells: Vec<Value> = param("bound:objects")
                .map(|v| v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]))
                .unwrap_or_default()
                .into_iter()
                .map(|id| json!({"pred":"SAME_AS","ref":"GRANT_SOURCE","grantObject":id}))
                .collect();
            if spells.is_empty() {
                // A definition fixes none yet, and an effect may find none: no spell matches.
                spells.push(json!({"op":"AND","conditions":[{"pred":"IS_TOKEN"},
                    {"op":"NOT","condition":{"pred":"IS_TOKEN"}}]}));
            }
            let named = param("objects").is_some_and(|v| {
                matches!(
                    serde_json::from_value((*v).clone()),
                    Ok(ObjectSelectorAST::Ref(
                        ReferenceAST::Bound { .. } | ReferenceAST::Target { .. }
                    ))
                )
            });
            let then = param("then").map_or(Some(vec![]), |v| {
                v.as_array().filter(|then| !then.is_empty()).cloned()
            });
            let counters = param("entryCounters").map_or(Some(vec![]), |v| {
                let kinds = v.as_object().filter(|kinds| !kinds.is_empty())?;
                Some(
                    kinds
                        .iter()
                        .map(|(kind, n)| {
                            json!({"op":"PUT_COUNTERS","kind":kind,"count":n,
                                "objects":{"ref":"BOUND","var":"$replacedObject"}})
                        })
                        .collect(),
                )
            });
            let (true, Some(then), Some(mut more), true) = (
                named,
                then,
                counters,
                only(&[
                    "objects",
                    "bound:objects",
                    "entryCounters",
                    "then",
                    "linkId",
                    "to",
                ]) && param("linkId").is_none_or(|v| v.as_str().is_some_and(|s| !s.is_empty())),
            ) else {
                return refuse(
                    "it needs objects that are BOUND or a TARGET, and nothing but entryCounters, \
                     then and linkId",
                );
            };
            // CR 608.2n. It can go to its owner's hand instead, where nothing more is done to it.
            let to = match param("to") {
                None => "EXILE",
                Some(v) if *v == "HAND" && more.is_empty() && then.is_empty() => {
                    if param("linkId").is_some() {
                        return refuse("a card that goes to a hand has no linkId");
                    }
                    "HAND"
                }
                Some(_) => return refuse("`to` is HAND, without entryCounters and then"),
            };
            // CR 607.2a. The exiled card is one "exiled with" the source.
            if let Some(link) = param("linkId") {
                more.push(json!({"op":"REMEMBER","into":"LINKED","key":link,
                    "objects":{"ref":"BOUND","var":"$replacedObject"}}));
            }
            more.extend(then);
            let mut with = vec![json!({"op":"MODIFY_EVENT","set":{"to":to}})];
            if !more.is_empty() {
                with.push(json!({"op":"INSTEAD","instructions":more}));
            }
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ZONE_CHANGE",
                    "filters":{"from":"STACK","to":"GRAVEYARD","resolving":true},
                    "affected":{"op":"OR","conditions":spells}},
                "replaceWith":with})
        }
        // CR 614.1a. What would enter from `from`, or as a spell cast from `castFrom`, is shuffled
        // into its owner's library instead.
        "ENTER_TO_LIBRARY" => {
            let objects = param("objects").filter(|v| {
                matches!(serde_json::from_value((*v).clone()), Ok(ObjectSelectorAST::Filter(f))
                    if f.count.is_none() && f.zones.is_none())
            });
            let place = ["from", "castFrom"]
                .into_iter()
                .filter_map(|key| Some((key, param(key)?.clone())))
                .collect::<Vec<_>>();
            let (Some(objects), [(key, zone)], true) = (
                objects,
                place.as_slice(),
                only(&["objects", "from", "castFrom"]),
            ) else {
                return refuse(
                    "it needs a filter of objects without zones, and one of from and castFrom",
                );
            };
            let mut filters = json!({"to":"BATTLEFIELD"});
            filters[*key] = zone.clone();
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ZONE_CHANGE","affected":objects,"filters":filters},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"LIBRARY"}},
                    {"op":"INSTEAD","instructions":[{"op":"SHUFFLE","player":
                        {"ref":"OWNER_OF","of":{"ref":"BOUND","var":"$replacedObject"}}}]}]})
        }
        // CR 614.1a. What would be exiled instead of dying, with something more to do then.
        "DIES_TO_EXILE" if param("then").is_some() => {
            let then = param("then").and_then(Value::as_array);
            let (Some(objects), Some(then), true) = (
                param("objects").filter(|v| permanents_filter(v)),
                then.filter(|then| !then.is_empty()),
                only(&["objects", "then"]),
            ) else {
                return refuse("it needs a filter of permanents, then, and nothing else");
            };
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"ZONE_CHANGE",
                    "filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"},"affected":objects},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}},
                    {"op":"INSTEAD","instructions":then}]})
        }
        // CR 614.1a, 701.8b. What happens instead of a destruction.
        DESTROYED_INSTEAD => {
            let bound = param("bound:objects")
                .map(|v| v.as_array().cloned().unwrap_or_else(|| vec![v.clone()]));
            let fixed = param("objects").is_some_and(|v| {
                matches!(
                    serde_json::from_value((*v).clone()),
                    Ok(ObjectSelectorAST::Ref(
                        ReferenceAST::Bound { .. } | ReferenceAST::Target { .. }
                    ))
                )
            });
            let affected = if fixed {
                let mut named: Vec<Value> = bound
                    .unwrap_or_default()
                    .into_iter()
                    .map(|id| json!({"pred":"SAME_AS","ref":"GRANT_SOURCE","grantObject":id}))
                    .collect();
                if named.is_empty() {
                    named.push(json!({"op":"AND","conditions":[{"pred":"IS_TOKEN"},
                        {"op":"NOT","condition":{"pred":"IS_TOKEN"}}]}));
                }
                Some(json!({"zones":["BATTLEFIELD"],"op":"OR","conditions":named}))
            } else {
                param("objects").filter(|v| permanents_filter(v)).cloned()
            };
            let instead = param("instructions").and_then(Value::as_array);
            let (Some(affected), Some(instead), true) = (
                affected,
                instead.filter(|list| !list.is_empty()),
                only(&["objects", "bound:objects", "instructions", "once"])
                    && param("once").is_none_or(|v| v == true && fixed),
            ) else {
                return refuse(
                    "it needs objects, a filter of permanents or one BOUND or TARGET object, and \
                     instructions; `once` needs one object",
                );
            };
            json!({"kind":"REPLACEMENT","abilityId":"rule",
                "match":{"event":"DESTROYED","affected":affected},
                "replaceWith":[{"op":"INSTEAD","instructions":instead}]})
        }
        "COUNTERS_PUT" | "TOKEN_CREATED" | "PLAYER_LOST" => {
            // Its references are read as in an ability of the source, not as the effect resolves.
            fn resolving(v: &Value) -> bool {
                match v {
                    Value::Array(items) => items.iter().any(resolving),
                    Value::Object(map) => {
                        map.get("ref")
                            .and_then(Value::as_str)
                            .is_some_and(|r| !matches!(r, "SELF" | "CONTROLLER" | "EACH_OPPONENT"))
                            || map.values().any(resolving)
                    }
                    _ => false,
                }
            }
            let (Some(ability), true) = (
                param("ability"),
                only(&["ability"])
                    || action == "PLAYER_LOST"
                        && only(&["ability", "uses"])
                        && param("uses").is_some_and(|n| *n == 1),
            ) else {
                return refuse("it needs a REPLACEMENT ability, and nothing else");
            };
            if ability.get("match").is_none_or(resolving) || ability.get("condition").is_some() {
                return refuse("its ability has a reference or a condition that isn't supported");
            }
            ability.clone()
        }
        _ => return None,
    };
    let event = match action {
        "ENTER_WITH_COUNTERS" | "ENTER_UNDER_YOUR_CONTROL" | ENTER_AS_COPY => EventKind::Enters,
        "COUNTERS_PUT" => EventKind::CountersPut,
        "TOKEN_CREATED" => EventKind::TokenCreated,
        "PLAYER_LOST" => EventKind::PlayerLost,
        DESTROYED_INSTEAD => EventKind::Destroyed,
        _ => EventKind::ZoneChange,
    };
    match serde_json::from_value(ability) {
        Ok(AbilityAST::Replacement(a)) if a.matcher.event == event => {
            match unread::unread(&a).filter(|_| {
                matches!(
                    event,
                    EventKind::Destroyed | EventKind::TokenCreated | EventKind::PlayerLost
                )
            }) {
                Some(why) => refuse(&why),
                None => Some(Ok(a)),
            }
        }
        Ok(_) => refuse("its ability replaces another event"),
        Err(why) => refuse(&why.to_string()),
    }
}

/// REQ-ING-008. Whether `rule` replaces an event as [`replacing_rule`] says, and what a match
/// couldn't carry out of it.
pub(super) fn is_replacing_rule(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    replacing_rule(rule).is_some()
}

/// Whether `rule` changes only what enters next (CR 614.1c).
pub(super) fn is_single_entry_rule(rule: &fineprint_dsl::ability::RuleModification) -> bool {
    is_replacing_rule(rule)
        && rule.params.get("once").is_some_and(|v| v == true)
        && !rule
            .params
            .get("action")
            .is_some_and(|a| a == DESTROYED_INSTEAD)
}

pub(super) fn replacing_rule_fault(
    rule: &fineprint_dsl::ability::RuleModification,
) -> Option<String> {
    replacing_rule(rule)?.err()
}

/// The start of the ability id of a [`Rule`] that stands for a live rule of a resolved effect.
/// Its source needn't be on the battlefield.
const EFFECT_RULE: &str = "effect.enter_tapped:";

/// REQ-ING-008. Why play would never apply the `DIES_TO_EXILE` or `ENTER_TAPPED` rule `rule`, or
/// not as written.
pub(super) fn dying_rule_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let filter = |v: &serde_json::Value| {
        matches!(serde_json::from_value(v.clone()), Ok(ObjectSelectorAST::Filter(f))
            if f.count.is_none()
                && f.zones.as_deref().is_none_or(|z| z == [fineprint_dsl::expr::Zone::Battlefield]))
    };
    ((is_dying_rule(rule) || is_entry_rule(rule))
        && (rule.params.len() != 2
            || rule.cost.is_some()
            || rule.fallback_cost.is_some()
            || !rule.params.get("objects").is_some_and(filter)))
    .then(|| "DIES_TO_EXILE and ENTER_TAPPED need a filter of permanents, and nothing else".into())
}

/// The filter of a replacement of drawing at least so many cards by one instruction.
const AT_LEAST: &str = "amountAtLeast";
/// The filter about the card whose cycling ability would make the player draw (CR 702.29a).
pub(super) const CYCLING_OF: &str = "cyclingOf";

/// The start of the identifier of an entry replacement that a resolved effect gave to a spell.
const ENTRY_GRANT: &str = "entry.grant.";

#[derive(Clone)]
struct Rule {
    source: ObjectId,
    controller: PlayerId,
    ability: ReplacementAbilityAST,
}

impl Rule {
    fn tier(&self) -> Tier {
        // CR 616.1d.
        if self.transforms() {
            return Tier::BackFaceEtb;
        }
        tier_from_ability(self.ability.is_self_replacement, self.ability.tier_hint)
    }
    fn field(&self, key: &str) -> Option<&Field> {
        self.ability.replace_with.iter().find_map(|op| match op {
            ReplacementOp::ModifyEvent { set } => set.get(key),
            _ => None,
        })
    }
    /// Whether the permanent enters transformed (CR 701.27j, 702.145b).
    fn transforms(&self) -> bool {
        matches!(self.field("transformed"), Some(Field::Bool(true)))
    }
    /// Why this ability can't be carried out.
    fn fault(&self, message: &str) -> DefinitionError {
        DefinitionError::new(message)
            .of_ability(&self.ability.base.ability_id)
            .of_object(Some(self.source))
    }
    fn filter(&self, key: &str) -> Option<&Field> {
        self.ability.matcher.filters.as_ref()?.get(key)
    }
    /// Whether it stands for a rule of a resolved effect, which outlasts its source.
    fn of_effect(&self) -> bool {
        self.ability.base.ability_id.starts_with(EFFECT_RULE)
    }
    /// The effect whose rule it stands for.
    fn origin(&self) -> Option<fineprint_base::ids::EffectId> {
        let id = self.ability.base.ability_id.strip_prefix(EFFECT_RULE)?;
        id.parse().ok().map(fineprint_base::ids::EffectId::new)
    }
    fn self_only(&self) -> bool {
        matches!(
            self.ability.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
    }
    fn reveal_and_shuffle(&self) -> bool {
        self.self_only()
            && matches!(
                self.field("to"),
                Some(Field::Zone(fineprint_dsl::expr::Zone::Library))
            )
            && matches!(self.field("revealAndShuffle"), Some(Field::Bool(true)))
    }
    fn matches_damage_history(&self, w: &World, target: ObjectId) -> bool {
        let source = match self.filter("damagedBySourceThisTurn") {
            None => return true,
            Some(Field::Bool(true)) => self.source,
            // CR 608.2i. Who controlled the source as it dealt the damage.
            Some(Field::Name(whose)) if whose == "CONTROLLED" => {
                return w.damaged_by_player_this_turn(self.controller, target);
            }
            Some(Field::Name(relation)) if relation == "ATTACHED" => {
                let Some(crate::permanent::AttachTarget::Permanent(id)) =
                    w.permanents.attached_to(self.source)
                else {
                    return false;
                };
                id
            }
            _ => return false,
        };
        w.source_damaged_this_turn(source, target)
    }
    fn matches(&self, w: &World, id: ObjectId) -> bool {
        if !self.matches_damage_history(w, id) {
            return false;
        }
        if w.zones.object(id).is_some_and(|o| {
            !w.influence(
                self.controller,
                w.live_controller(id).unwrap_or(o.controller),
            )
        }) {
            return false;
        }
        if self.self_only() {
            return self.source == id;
        }
        let EventSubject::Object(sel) = &self.ability.matcher.affected else {
            return false;
        };
        let ctx = w.context_of(self);
        // CR 614.12. A replacement's affected subject is bound by the
        // event, including an entrant currently on the stack. Only an
        // explicit zone filter restricts the proposed object's residency.
        // An unconstrained zone means the single object bound by
        // the event. Do not scan its hidden neighbors (CR 400.2).
        if let ObjectSelectorAST::Filter(filter) = sel
            && filter.zones.is_none()
            && filter.count.is_none()
            && filter.ordering.is_none()
            && let Some(predicate) = filter.predicate.as_deref()
        {
            return crate::interp::InterpEnv::object(w, id).is_some_and(|object| {
                crate::interp::eval_predicate_object(w, &ctx, predicate, &object) == Ok(true)
            });
        }
        let mut sel = sel.clone();
        if let ObjectSelectorAST::Filter(filter) = &mut sel
            && filter.zones.is_none()
            && let Some(o) = crate::interp::InterpEnv::object(w, id)
        {
            filter.zones = Some(vec![o.zone]);
        }
        crate::interp::select_objects(w, &ctx, &sel).is_ok_and(|set| set.items.contains(&id))
    }
    /// Whether an event affecting player `p` is in this rule's scope.
    /// CR 614.12, 712.9. Whether this rule applies to the move of `id` onto the battlefield, judged
    /// by the permanent it would become: `entrant` in the world `after` the move. An explicit zone
    /// filter still means where `id` is now.
    fn matches_entrant(&self, w: &World, id: ObjectId, after: &World, entrant: ObjectId) -> bool {
        let EventSubject::Object(ObjectSelectorAST::Filter(filter)) =
            &self.ability.matcher.affected
        else {
            return self.matches(w, id);
        };
        if filter.count.is_some() || filter.ordering.is_some() {
            return self.matches(w, id);
        }
        let resides = |zones: &Vec<fineprint_dsl::expr::Zone>| {
            let zone = w.zones.object(id).map(|o| o.zone.kind());
            zones.iter().any(|z| crate::effects::zone_kind(*z) == zone)
        };
        if !filter.zones.as_ref().is_none_or(resides) {
            return false;
        }
        let mut rule = self.clone();
        if let EventSubject::Object(ObjectSelectorAST::Filter(f)) =
            &mut rule.ability.matcher.affected
        {
            f.zones = None;
        }
        rule.matches(after, entrant)
    }
    fn matches_player(&self, w: &World, p: PlayerId) -> bool {
        let affected = match &self.ability.matcher.affected {
            &EventSubject::Players(group) => match group {
                PlayerGroup::AllPlayers => true,
                PlayerGroup::OtherPlayers => self.controller != p,
                PlayerGroup::PlayerOnLeft
                | PlayerGroup::PlayerOnRight
                | PlayerGroup::DefendingPlayers => crate::interp::resolve_players(
                    w,
                    &w.linked_context(self.controller, self.source),
                    &fineprint_dsl::expr::PlayerSelectorAST::Players(group),
                )
                .is_ok_and(|resolved| resolved.items.contains(&p)),
                PlayerGroup::YourTeam => crate::format::paired::allied(&w.game, self.controller, p),
                PlayerGroup::Teammates => {
                    self.controller != p
                        && crate::format::paired::allied(&w.game, self.controller, p)
                }
            },
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Controller)) => {
                self.controller == p
            }
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::EachOpponent)) => {
                crate::casting::CastState::are_opponents(w, self.controller, p)
            }
            // CR 303.4. The player whom the Aura enchants.
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Enchanted)) => {
                w.permanents.attached_to(self.source)
                    == Some(crate::permanent::AttachTarget::Player(p))
            }
            // CR 607.2d. The player chosen for the source.
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::Remembered { key })) => {
                w.kept_player(self.source, key.as_str()) == Some(p)
            }
            _ => false,
        };
        let player = match self.filter("player") {
            Some(Field::Name(v)) if v == "CONTROLLER" => self.controller == p,
            Some(Field::Name(v)) if v == "OPPONENT" => {
                crate::casting::CastState::are_opponents(w, self.controller, p)
            }
            None | Some(Field::Any) => true,
            _ => false,
        };
        affected && player && w.influence(self.controller, p)
    }
}

pub(super) fn ask(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    payload: ChoicePayload,
    default: ChoiceResponse,
) -> Result<ChoiceResponse, Interrupt> {
    ask_with_reason(c, p, source, payload, default, "CR 616.1")
}

pub(super) fn ask_with_reason(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    payload: ChoicePayload,
    default: ChoiceResponse,
    cr: &str,
) -> Result<ChoiceResponse, Interrupt> {
    c.ask(value_request(
        c.next_request_id(),
        p,
        source,
        payload,
        default,
        cr,
    ))
}

/// The open request for one answer that `payload` allows.
fn value_request(
    request_id: crate::choice::RequestId,
    p: PlayerId,
    source: ObjectId,
    payload: ChoicePayload,
    default: ChoiceResponse,
    cr: &str,
) -> PendingChoiceRequest {
    PendingChoiceRequest {
        request_id,
        chooser: p,
        choice_type: default.choice_type(),
        reason: ChoiceReason {
            cr: cr.into(),
            source: Some(source),
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: default,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload,
    }
}

pub(super) fn text(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    kind: &str,
    values: Vec<String>,
) -> Result<String, Interrupt> {
    let first = values
        .first()
        .ok_or_else(|| broken("empty choice domain"))?
        .clone();
    let response = ask(
        c,
        p,
        source,
        ChoicePayload::ChooseOptionOrValue {
            option_type: kind.into(),
            allowed: AllowedValues::Texts(values),
        },
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(first),
        },
    )?;
    match response {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(t),
        } => Ok(t),
        _ => Err(failure("expected replacement value".into())),
    }
}

/// CR 614.12a. Asks `p` for one of the creature `types` as `source` enters. A `hidden` choice is
/// disclosed to no other player (REQ-CORE-004, REQ-DSL-011).
fn creature_type(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    types: Vec<String>,
    hidden: bool,
) -> Result<String, Interrupt> {
    if hidden {
        private_text(c, p, source, "CREATURE_TYPE", types)
    } else {
        text(c, p, source, "CREATURE_TYPE", types)
    }
}

/// Asks `p` for one of `types`. No other player learns what is offered or answered
/// (REQ-CORE-004).
pub(super) fn private_text(
    c: &mut ChoiceContext<'_>,
    p: PlayerId,
    source: ObjectId,
    kind: &str,
    types: Vec<String>,
) -> Result<String, Interrupt> {
    let first = types.first().ok_or_else(|| broken("empty choice domain"))?;
    let default = ChoiceResponse::SubmitChoiceValue {
        value: ChoiceValue::Text(first.clone()),
    };
    let mut request = value_request(
        c.next_request_id(),
        p,
        source,
        ChoicePayload::ChooseOptionOrValue {
            option_type: kind.into(),
            allowed: AllowedValues::Texts(types),
        },
        default,
        "CR 616.1",
    );
    request.hidden = true;
    match c.ask(request)? {
        ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(t),
        } => Ok(t),
        _ => Err(failure("expected replacement value".into())),
    }
}

/// Why play can't ask for the creature type that `choice` describes as a permanent enters, if it
/// can't (REQ-ING-008). The controller picks one type of all; the choice can be hidden. No other
/// member has an effect, so a definition that sets one is refused.
pub(super) fn entry_type_fault(choice: &fineprint_dsl::choice::ChoiceSpec) -> Option<&'static str> {
    use fineprint_dsl::{
        choice::{ChoiceKind, ChoiceSpec},
        expr::PlayerSelectorAST,
    };
    let mut expected = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::CreatureType,
    );
    expected.hidden = choice.hidden;
    if matches!(
        choice.candidates,
        Some(fineprint_dsl::choice::ChoiceCandidates::Selector(_))
    ) {
        expected.candidates.clone_from(&choice.candidates);
    }
    (*choice != expected).then_some(
        "an entry choice of a creature type has the CONTROLLER as chooser and can only set hidden \
         and a SELECTOR",
    )
}

// CR 616.1a–e. Filter to the first available tier, then ask the affected
// player. A decline is scoped to the proposed event, not a future event.
fn select<'a>(
    world: &World,
    choices: &mut ChoiceContext<'_>,
    player: PlayerId,
    event: &GameEvent,
    mut options: Vec<&'a Rule>,
) -> Result<Option<(&'a Rule, bool)>, Interrupt> {
    let Some(tier) = options.iter().map(|r| r.tier()).min() else {
        return Ok(None);
    };
    options.retain(|r| r.tier() == tier);
    let i = choose_replacement(
        choices,
        event,
        player,
        options
            .iter()
            .map(|r| format!("{}:{}", r.source.get(), r.ability.base.ability_id))
            .collect(),
    )?;
    let r = options[i];
    // CR 702.104a. The affected player orders replacements and chooses
    // the opponent. That opponent decides whether to pay tribute.
    let chooser = if matches!(r.field("chooseOpponent"), Some(Field::Bool(true)))
        && matches!(r.field("decidedBy"),Some(Field::Name(key)) if key == "CHOSEN_OPPONENT")
    {
        let players: Vec<_> = crate::interp::InterpEnv::players(world)
            .into_iter()
            .filter(|&p| crate::casting::CastState::are_opponents(world, player, p))
            .collect();
        match players.as_slice() {
            [] => return Ok(Some((r, false))),
            [only] => *only,
            [first, ..] => {
                let default = ChoiceResponse::SubmitPlayer { player: *first };
                let ChoiceResponse::SubmitPlayer { player } = ask(
                    choices,
                    player,
                    r.source,
                    ChoicePayload::ChoosePlayer { players },
                    default,
                )?
                else {
                    return Err(failure("expected opponent".into()));
                };
                player
            }
        }
    } else {
        player
    };
    // COPY_ENTRY offers zero or one objects directly, without a second
    // yes/no question or a mandatory prompt if no candidate exists.
    let accepted = matches!(
        r.ability.replace_with.as_slice(),
        [ReplacementOp::CopyEntry { .. }]
    ) || r.ability.optional != Some(true)
        || ask(
            choices,
            chooser,
            r.source,
            ChoicePayload::ChooseOptionalTrigger {
                description: r.ability.base.ability_id.clone(),
            },
            ChoiceResponse::No,
        )? == ChoiceResponse::Yes;
    Ok(Some((r, accepted)))
}

/// The abilities that the keywords among `abilities` with an entry replacement stand for
/// (CR 614.1c, 702.43a).
fn entry_keyword_abilities(abilities: &[AbilityAST]) -> Vec<AbilityAST> {
    let mut expanded = vec![];
    for a in abilities {
        if let AbilityAST::Keyword(k) = a
            && matches!(
                k.keyword.as_str(),
                "MODULAR"
                    | "FADING"
                    | "VANISHING"
                    | "GRAFT"
                    | "BLOODTHIRST"
                    | "SUNBURST"
                    | "UNLEASH"
                    | "AMPLIFY"
                    | "DEVOUR"
                    | "TRIBUTE"
                    | "RIOT"
                    | "RAVENOUS"
                    | "READ_AHEAD"
                    | "REMADE"
                    | "DAYBOUND_AND_NIGHTBOUND"
            )
            && let Ok(e) = combat::ALL_KEYWORDS.expand(k)
        {
            expanded.extend(e.abilities);
        }
    }
    expanded
}

/// Whether the printed ability `a` has a limited number of uses. Nothing counts them and the rules
/// know no such limit for a static ability (CR 604.2, 701.19b), so play leaves the ability out, the
/// loop detector doesn't look at it and registration refuses it (REQ-ING-008; docs/DECISIONS.md
/// "#451"). An injected effect with such a limit is on the event bus and never comes here.
pub(super) fn has_limited_uses(a: &ReplacementAbilityAST) -> bool {
    a.shield.is_some()
}

/// CR 615.1, 616.1. Whether the optional rule `a` only prevents damage: the controller of the
/// ability can decline.
pub(super) fn may_prevent(a: &ReplacementAbilityAST) -> bool {
    matches!(
        a.replace_with.as_slice(),
        [ReplacementOp::Prevent { .. }]
            | [ReplacementOp::Prevent { .. }, ReplacementOp::Instead { .. }]
    )
}

/// CR 615.5. This follow-up is bound to the actual recipient and has no
/// independent shield, amount, or cost. Reject unrelated event shapes.
pub(super) fn prevention_counter(a: &ReplacementAbilityAST) -> Option<&str> {
    use fineprint_dsl::ability::{EventKind, EventSubject, FilterValue};
    use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};
    let [
        ReplacementOp::Prevent { amount: None },
        ReplacementOp::ModifyEvent { set },
    ] = a.replace_with.as_slice()
    else {
        return None;
    };
    if a.matcher.event != EventKind::DamageDealt
        || a.shield.is_some()
        || set.len() != 1
        || !matches!(
            &a.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
    {
        return None;
    }
    match set.get("removeCounter")? {
        FilterValue::Name(kind) if !kind.trim().is_empty() => Some(kind),
        _ => None,
    }
}

/// CR 614.1c, 614.12. One local choice, multiple distinct counter
/// kinds. Its binding is consumed before the entry event is committed.
pub(super) fn counter_modes(
    a: &ReplacementAbilityAST,
) -> Option<(&fineprint_dsl::choice::ChoiceSpec, &[String], u64)> {
    use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
    use fineprint_dsl::expr::{PlayerSelectorAST, ValueExpressionAST};
    let [
        ReplacementOp::Choose { choice, store },
        ReplacementOp::ModifyEvent { set },
    ] = a.replace_with.as_slice()
    else {
        return None;
    };
    let Some(ChoiceCandidates::Enum(labels)) = &choice.candidates else {
        return None;
    };
    let Some(ValueExpressionAST::Literal(n)) = &choice.min else {
        return None;
    };
    let mut expected = ChoiceSpec::new(
        PlayerSelectorAST::Ref(ReferenceAST::Controller),
        ChoiceKind::Mode,
    );
    expected.min.clone_from(&choice.min);
    expected.max.clone_from(&choice.min);
    expected.candidates.clone_from(&choice.candidates);
    if a.matcher.event != EventKind::Enters
        || *n < 1
        || usize::try_from(*n).ok()? >= labels.len()
        || store != "entry.counterKinds"
        || **choice != expected
        || set.len() != 2
        || !matches!(set.get("counterKindFrom"),Some(Field::Name(key)) if key == store)
        || !matches!(set.get("counterCount"), Some(Field::Int(1)))
    {
        return None;
    }
    Some((choice, labels, *n as u64))
}

/// The kinds in `counterForEachPaid`, for example `+2/+0,+0/+2`: the permanent enters with one
/// counter of one of them, chosen anew, for each object that the entry price took. Empty without
/// that member, and nothing if it is malformed.
fn entry_price_counters(set: &BTreeMap<String, Field>) -> Option<Vec<String>> {
    let Some(raw) = set.get("counterForEachPaid") else {
        return Some(vec![]);
    };
    let Field::Name(raw) = raw else {
        return None;
    };
    let kinds: Vec<String> = raw.split(',').map(str::to_owned).collect();
    let distinct: std::collections::BTreeSet<_> = kinds.iter().collect();
    (kinds.len() > 1
        && distinct.len() == kinds.len()
        && kinds.iter().all(|k| !k.is_empty() && k.trim() == k))
    .then_some(kinds)
}

/// The total of the dice that the controller rolled as the object enters (CR 706.3).
pub(super) const ENTRY_ROLLED: &str = "entry.rolled";

/// The key of the permanent, chosen as an object enters, that it enters attached to.
pub(super) const ENTERS_ATTACHED: &str = "attachedTo";

/// REQ-ING-008. Why play can't let `spec` choose what an object enters attached to.
pub(super) fn attached_choice_fault(
    spec: &fineprint_dsl::choice::ChoiceSpec,
) -> Option<&'static str> {
    use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind};
    let sound = spec.kind == ChoiceKind::Objects
        && matches!(spec.candidates, Some(ChoiceCandidates::Selector(_)))
        && matches!(
            spec.chooser,
            fineprint_dsl::expr::PlayerSelectorAST::Ref(ReferenceAST::Controller)
        )
        && spec.hidden.is_none()
        && spec.random.is_none()
        && spec.reveal_to.is_none()
        && spec.min.is_none()
        && spec.max.is_none();
    (!sound)
        .then_some("what it enters attached to is one object among some that its controller sees")
}

/// The numbers that instructions carried out as an object enters leave for its counters.
const ENTRY_TALLIES: [&str; 6] = [
    "entry.moved",
    "entry.removed",
    "entry.lifePaid",
    "entry.sacrificedPower",
    "entry.sacrificedToughness",
    ENTRY_ROLLED,
];

/// What the name of the number of devoured permanents with a subtype begins with. The subtype
/// follows in lower case.
const DEVOURED_TYPE: &str = "devour.devoured.type.";

/// The start of the tallies that are 1 if a card moved as the object enters has a keyword ability,
/// for example `entry.movedKeyword.FLYING`, and 0 if none has it.
const MOVED_KEYWORD: &str = "entry.movedKeyword.";

/// Whether `name` is a number that instructions carried out as an object enters leave.
fn is_entry_tally(name: &str) -> bool {
    ENTRY_TALLIES.contains(&name)
        || (name.strip_prefix(MOVED_KEYWORD))
            .is_some_and(|id| crate::keywords::ALL_KEYWORDS.get(id).is_some())
}

/// What MODIFY_EVENT adds to the types of a permanent as it enters, and its base size. It lasts as
/// long as the permanent does (CR 611.2c, 613.1).
const ENTRY_CHANGES: [&str; 4] = ["addCardType", "addSubtype", "setPower", "setToughness"];

/// The effects that the [`ENTRY_CHANGES`] of `set` stand for.
fn entry_changes(
    set: &BTreeMap<String, Field>,
) -> Vec<(
    fineprint_dsl::ability::Layer,
    crate::layers::LayerModification,
)> {
    use crate::layers::LayerModification as M;
    use fineprint_dsl::ability::Layer;
    let word = |key: &str| match set.get(key) {
        Some(Field::Name(word)) => std::collections::BTreeSet::from([word.clone()]),
        _ => std::collections::BTreeSet::new(),
    };
    let size = |key: &str| match set.get(key) {
        Some(Field::Int(n)) => Some(*n),
        _ => None,
    };
    let mut out = vec![];
    let (card_types, subtypes) = (word("addCardType"), word("addSubtype"));
    if !(card_types.is_empty() && subtypes.is_empty()) {
        out.push((
            Layer::L4,
            M::AddTypes {
                supertypes: std::collections::BTreeSet::new(),
                card_types,
                subtypes,
            },
        ));
    }
    if let (Some(power), Some(toughness)) = (size("setPower"), size("setToughness")) {
        out.push((
            Layer::L7b,
            M::SetPt {
                power: Some(power),
                toughness: Some(toughness),
            },
        ));
    }
    out
}

/// Whether the [`ENTRY_CHANGES`] of `set` can't be carried out as written.
fn unsound_entry_changes(set: &BTreeMap<String, Field>) -> bool {
    set.contains_key("setPower") != set.contains_key("setToughness")
        || ENTRY_CHANGES.iter().any(|key| {
            set.get(*key).is_some_and(|v| {
                let number = key.starts_with("set");
                !matches!((number, v), (true, Field::Int(_)) | (false, Field::Name(_)))
            })
        })
}

/// The members of MODIFY_EVENT that name a tally as the power or toughness (CR 208.2b, 614.1c).
const ENTRY_SIZES: [&str; 2] = ["basePower", "baseToughness"];

/// CR 614.1e. The counters that `a` puts on its own permanent as that is turned face up: the kind,
/// how many, and by what number that is multiplied. `None` for any other ability.
fn face_up_change(
    a: &ReplacementAbilityAST,
) -> Option<(&str, i64, Option<&fineprint_dsl::expr::ValueExpressionAST>)> {
    let [ReplacementOp::ModifyEvent { set }] = a.replace_with.as_slice() else {
        return None;
    };
    let own = matches!(
        a.matcher.affected,
        EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
    );
    if a.matcher.event != EventKind::TurnedFaceUp
        || !own
        || a.optional == Some(true)
        || has_limited_uses(a)
        || a.matcher.filters.as_ref().is_some_and(|f| !f.is_empty())
    {
        return None;
    }
    let (Some(Field::Name(kind)), Some(Field::Int(count @ 1..))) =
        (set.get("counterKind"), set.get("counterCount"))
    else {
        return None;
    };
    match (
        set.len(),
        set.get("counterMultiplier"),
        set.get("counterValue"),
    ) {
        (2, None, None) => Some((kind, *count, None)),
        (4, Some(Field::Name(by)), Some(Field::Value(value))) if by == "VALUE" => {
            Some((kind, *count, Some(value)))
        }
        _ => None,
    }
}

/// The replacement abilities that the SOLVED keywords among `abilities` hand on, each with the
/// condition that the permanent is solved (CR 702.169b). The bus takes those of damage.
fn solved_replacements(abilities: &[AbilityAST], event: EventKind) -> Vec<AbilityAST> {
    let solved = |a: &AbilityAST| matches!(a, AbilityAST::Keyword(k) if k.keyword == "SOLVED");
    let mut found = vec![];
    let mut todo: Vec<_> = abilities.iter().filter(|a| solved(a)).cloned().collect();
    while let Some(AbilityAST::Keyword(k)) = todo.pop() {
        let Ok(expansion) = combat::ALL_KEYWORDS.expand(&k) else {
            continue;
        };
        for a in expansion.abilities {
            match &a {
                AbilityAST::Replacement(r) if r.matcher.event == event => found.push(a),
                // An ability inside itself is smaller each time, so this ends.
                _ if solved(&a) => todo.push(a),
                _ => {}
            }
        }
    }
    found
}

/// The ability that the static ability behind `effect` gives, if it modifies how its object enters.
fn given_entry_ability(effect: &crate::layers::ContinuousEffect) -> Option<&AbilityAST> {
    match &effect.modification {
        crate::layers::LayerModification::AddAbility(a)
            if matches!(effect.origin, crate::layers::EffectOrigin::Static { .. })
                && !own_entry_rules(
                    ObjectId::new(0),
                    PlayerId::new(0),
                    std::slice::from_ref(a),
                )
                .is_empty() =>
        {
            Some(a)
        }
        _ => None,
    }
}

/// The replacements among `abilities` of `source` that modify how that permanent itself enters
/// (CR 614.1c, 614.12), those its keywords stand for included.
fn own_entry_rules(source: ObjectId, controller: PlayerId, abilities: &[AbilityAST]) -> Vec<Rule> {
    abilities
        .iter()
        .chain(&entry_keyword_abilities(abilities))
        .filter_map(|a| match a {
            AbilityAST::Replacement(a)
                if a.matcher.event == EventKind::Enters && !has_limited_uses(a) =>
            {
                Some(Rule {
                    source,
                    controller,
                    ability: a.clone(),
                })
            }
            _ => None,
        })
        .filter(Rule::self_only)
        .collect()
}

#[derive(Clone, Debug, Default)]
pub(super) struct Entry {
    // This entry was replaced by a move to the owner's graveyard.
    unpaid: bool,
    pub(super) controller: Option<PlayerId>,
    pub(super) loyalty_reduction: i64,
    copy: Option<(ObjectId, crate::layers::CopiableValues)>,
    /// The changes of the form that was chosen for it (ENTER_AS).
    form: Vec<crate::layers::CopyException>,
    /// What the moving effect makes of it as it enters (`enterAs`). No copiable value.
    becomes: Vec<(
        fineprint_dsl::ability::Layer,
        crate::layers::LayerModification,
    )>,
    /// It enters with its back face up.
    transformed: bool,
    /// CR 710.2. It enters flipped.
    flipped: bool,
    /// Counters that it gets only if it enters as a creature.
    creature_counters: Vec<(String, i64)>,
    /// The abilities that it gains until end of turn. No copiable value.
    this_turn: Vec<AbilityAST>,
    /// It is what it copies only until end of turn.
    copy_ends: bool,
    /// It is what it copies only until it is turned face down.
    copy_until_down: bool,
    /// The permanent that it exchanges its text box with, and the text box that it gives.
    exchanged: Option<ObjectId>,
    given_text: Option<crate::layers::LayerModification>,
    /// The chosen values. One chosen in secret comes with the player who chose it.
    values: Vec<(String, crate::memory::ChoiceValue, Option<PlayerId>)>,
    counters: Vec<(String, i64)>,
    counts: BTreeMap<String, i64>,
    /// It enters tapped (CR 110.5b, 614.1d).
    tapped: bool,
    /// CR 723.3a. It enters with its prepare spell available.
    /// It enters attacking (CR 508.4).
    attacking: bool,
    /// The permanent that it enters attached to.
    attached: Option<ObjectId>,
    /// What follows its entry.
    then: Vec<EntryFollowup>,
    prepared: bool,
    begin_day: bool,
    /// CR 603.12. The card it copied is exiled by a reflexive trigger.
    exile_copied: bool,
    grants: Vec<String>,
    /// It is a created token: only a card type among its copiable values gives it intrinsic
    /// counters. For a card, the evaluated types decide alone.
    token: bool,
    /// The profile of a card that enters face down (CR 708.2a).
    face_down: Option<String>,
}

/// The counters of this entry change are there if a matching card is revealed or a matching
/// permanent is controlled.
pub(super) const COUNTER_IF_REVEAL: &str = "counterIfRevealOrControl";

crate::rename::rename_ids!(Entry { copy, values, attached, then, exchanged } keep { given_text, copy_until_down, form, becomes, unpaid, controller, loyalty_reduction, transformed, flipped, creature_counters, this_turn, copy_ends, counters, counts, tapped, prepared, begin_day, exile_copied, grants, token, face_down, attacking });

impl Entry {
    pub(super) fn enters_face_down(&self) -> bool {
        self.face_down.is_some()
    }

    /// Whether no replacement changed how the object enters.
    fn is_unchanged(&self) -> bool {
        !self.unpaid
            && self.controller.is_none()
            && self.loyalty_reduction == 0
            && self.copy.is_none()
            && self.form.is_empty()
            && self.becomes.is_empty()
            && self.exchanged.is_none()
            && !self.transformed
            && !self.flipped
            && self.creature_counters.is_empty()
            && self.this_turn.is_empty()
            && !self.tapped
            && !self.attacking
            && self.attached.is_none()
            && self.then.is_empty()
            && !self.prepared
            && !self.begin_day
            && !self.exile_copied
            && self.grants.is_empty()
            && self.values.is_empty()
            && self.counters.is_empty()
            && self.counts.is_empty()
    }
}

/// An entry whose plan is being made (CR 616.1).
struct Planning {
    object: ObjectId,
    /// Who it would enter under, by the replacements applied so far.
    controller: PlayerId,
    rules: Vec<Rule>,
    /// The rules that had their one opportunity (CR 614.5).
    used: BTreeSet<(ObjectId, String)>,
    plan: Entry,
}

impl Planning {
    fn new(object: ObjectId, controller: PlayerId, rules: Vec<Rule>, token: bool) -> Planning {
        Planning {
            object,
            controller,
            rules,
            used: BTreeSet::new(),
            plan: Entry {
                token,
                ..Entry::default()
            },
        }
    }
}

/// How far [`World::advance_entry`] goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Advance {
    /// To the end of the plan.
    Finish,
    /// While an effect that changes who controls the entrant can apply (CR 616.1b).
    SettleControl,
    /// To the end of the plan, or until the entrant would enter under another player.
    WhileController,
}

/// What an ability that replaces a destruction does besides its events.
#[derive(Clone, Default)]
pub(super) struct Saved {
    /// What happens instead, once the batch is over, and to which permanent.
    pub(super) instead: Option<InsteadOfDestruction>,
    /// These lose their marked damage.
    pub(super) healed: Vec<ObjectId>,
    /// These also leave combat (CR 701.19a).
    pub(super) regenerated: Vec<ObjectId>,
}

/// The instructions that a rule carries out instead of the destruction of a permanent.
#[derive(Clone)]
pub(super) struct InsteadOfDestruction {
    rule: Rule,
    object: ObjectId,
}

impl World {
    /// The context in which the selectors of `rule` are read. CR 608.2h: one that stands for a rule
    /// of a resolved effect finds what the references of the effect named.
    fn context_of(&self, rule: &Rule) -> crate::interp::EvalContext {
        let mut ctx = self.linked_context(rule.controller, rule.source);
        if let Some(origin) = rule.origin()
            && let Some(effect) = self.play.hooks.flow.post.rule_effect(origin)
        {
            let fixed = Self::rule_context(&crate::layers::RuleEntry {
                id: origin,
                players: BTreeSet::new(),
                controller: effect.controller,
                source: effect.source,
                timestamp: effect.timestamp,
                modification: effect.modification.clone(),
            });
            ctx.linked.extend(fixed.linked);
            ctx.bindings.extend(fixed.bindings);
        }
        ctx
    }

    /// CR 614.6. Carries out what happens instead of the destruction of a permanent, which is
    /// `$replacedObject`. "The next time" is used up first.
    pub(super) fn instead_of_destruction(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        done: &InsteadOfDestruction,
    ) -> Result<(), Interrupt> {
        let InsteadOfDestruction { rule, object } = done;
        let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice() else {
            return Ok(());
        };
        let mut ctx = self.context_of(rule);
        if let Some(origin) = rule.origin()
            && (self.play.hooks.flow.post.rule_effect(origin))
                .is_some_and(|e| e.modification.params.contains_key("once"))
        {
            self.expire_flow_with(None, vec![origin])?;
        }
        if self.game_over.is_some() || self.has_lost(rule.controller) {
            return Ok(());
        }
        ctx.bindings.insert(
            "$replacedObject".into(),
            vec![crate::interp::Referent::Object(*object)],
        );
        ctx.that_player = self.live_controller(*object);
        self.perform_replacement(choices, ctx, &rule.ability.base.ability_id, instructions)
    }

    fn rules_for(&self, event: EventKind) -> Vec<Rule> {
        self.rules_for_entrant(event, None, false)
    }
    /// Whether a replacement of `event` functions now that does one of `ops`.
    pub(super) fn replaces(&self, event: EventKind, ops: impl Fn(&ReplacementOp) -> bool) -> bool {
        let rules = self.rules_for(event);
        rules
            .iter()
            .any(|r| r.ability.replace_with.iter().any(&ops))
    }
    /// The keyword abilities that replace `event` from the one zone they function in, read from
    /// the live characteristics of the objects there (CR 113.6b, 702.52a, 702.88a, 702.89a).
    fn keyword_rules(&self, event: EventKind) -> Vec<Rule> {
        let (keyword, kind) = match event {
            EventKind::Drawn => ("DREDGE", ZoneKind::Graveyard),
            EventKind::ZoneChange => ("REBOUND", ZoneKind::Stack),
            EventKind::Destroyed => ("UMBRA_ARMOR", ZoneKind::Battlefield),
            _ => return vec![],
        };
        let ids: Vec<_> = match kind {
            ZoneKind::Graveyard => self
                .zones
                .players()
                .into_iter()
                .filter(|&p| !self.graveyard_abilities_lost(p))
                .flat_map(|p| self.zones.contents(ZoneId::Graveyard(p)))
                .collect(),
            ZoneKind::Stack => self.zones.contents(ZoneId::Stack),
            _ => self.zones.contents(ZoneId::Battlefield),
        };
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|&id| {
                !self.zones.object(id).is_some_and(|o| o.face_down)
                    && !self
                        .permanents
                        .get(id)
                        .is_some_and(|p| p.status().phased_out || p.status().face_down)
            })
            .collect();
        if ids.is_empty() {
            return vec![];
        }
        let board = Board::of(self);
        let mut values = crate::layers::evaluate_live(&board.static_inputs(), &ids, None);
        let mut rules = vec![];
        for source in ids {
            let Some(value) = values
                .remove(&source)
                .map(|(v, _)| v)
                .or_else(|| board.live_value(source))
            else {
                continue;
            };
            let keywords: Vec<_> = value
                .characteristics
                .abilities
                .iter()
                .filter_map(|a| match a {
                    AbilityAST::Keyword(k) if k.keyword == keyword => Some(k.clone()),
                    _ => None,
                })
                .collect();
            let Ok(expansion) = combat::ALL_KEYWORDS.expand_all(&keywords) else {
                continue;
            };
            let Some(record) = self.zones.object(source) else {
                continue;
            };
            rules.extend(
                expansion
                    .replacements()
                    .into_iter()
                    .filter(|a| a.matcher.event == event)
                    .map(|a| Rule {
                        source,
                        controller: value.controller.unwrap_or(record.owner),
                        ability: a.clone(),
                    }),
            );
        }
        rules
    }

    /// Whether the condition of `rule` holds for its source now.
    fn rule_condition_holds(&self, rule: &Rule) -> bool {
        rule.ability.base.condition.as_ref().is_none_or(|pred| {
            let ctx = self.linked_context(rule.controller, rule.source);
            crate::interp::InterpEnv::object(self, rule.source).is_some_and(|o| {
                crate::interp::eval_predicate_object(self, &ctx, pred, &o).unwrap_or(false)
            })
        })
    }

    /// CR 614.6. Carries out what happens instead of the replaced event. CR 614.5: the rule can't
    /// apply again to an event inside its own body. CR 400.7j: a later instruction that names the
    /// source finds the object it became in the public zone the body moved it to.
    fn run_instead(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        rule: &Rule,
        affected: Option<PlayerId>,
        instructions: &[fineprint_dsl::effect::Instruction],
    ) -> Result<(), Interrupt> {
        self.play
            .hooks
            .replacing
            .push((rule.source, rule.ability.base.ability_id.clone()));
        let mut ctx = environment::context(rule.controller, rule.source);
        ctx.that_player = affected;
        let outcome = self.perform_body(choices, ctx, instructions);
        self.play.hooks.replacing.pop();
        outcome
    }

    /// CR 614.6, 615.5. As [`World::run_instead`], for the ability `ability` of the source of `ctx`.
    /// The numbers that `native.choice.each` left for `id`.
    fn numbers_of_players(&self, id: ObjectId) -> BTreeMap<String, i64> {
        let kept = |key: &str| {
            let parts = [".player.", ".count.", crate::memory::CHOSE];
            parts.iter().any(|part| key.contains(part))
        };
        let memory = self.memories.get(id).into_iter();
        memory
            .flat_map(crate::memory::Memory::choices)
            .filter_map(|(key, value)| match value {
                crate::memory::ChoiceValue::Number(n) if kept(key) => Some((key.to_string(), *n)),
                _ => None,
            })
            .collect()
    }

    pub(super) fn perform_replacement(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: crate::interp::EvalContext,
        ability: &str,
        instructions: &[fineprint_dsl::effect::Instruction],
    ) -> Result<(), Interrupt> {
        let Some(source) = ctx.source else {
            return Ok(());
        };
        self.play.hooks.replacing.push((source, ability.to_owned()));
        let outcome = self.perform_body(choices, ctx, instructions);
        self.play.hooks.replacing.pop();
        outcome
    }

    /// CR 614.1a, 614.6. Carries out the second part of a replacement of counters. The player that
    /// got them is THAT_PLAYER.
    pub(super) fn after_count(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        done: &CountFollowup,
    ) -> Result<(), Interrupt> {
        let CountFollowup { rule, player } = done;
        let Some(instructions) = counted_and_more(&rule.ability) else {
            return Ok(());
        };
        if self.game_over.is_some() || self.has_lost(rule.controller) {
            return Ok(());
        }
        let mut ctx = self.linked_context(rule.controller, rule.source);
        ctx.that_player = Some(*player);
        self.perform_replacement(choices, ctx, &rule.ability.base.ability_id, instructions)
    }

    /// CR 614.1a, 614.6. Carries out the second part of a replaced move, if the object did go where
    /// the first part sends it. `$replacedObject` names the card there, `$replacedBefore` the
    /// object that it was (CR 608.2h).
    pub(super) fn after_move(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        done: &MoveFollowup,
    ) -> Result<(), Interrupt> {
        let MoveFollowup { rule, object, to } = done;
        let Some(instructions) = moved_and_more(&rule.ability) else {
            return Ok(());
        };
        let batches = self.events.log().batches().iter().rev();
        let moved = batches
            .flat_map(|b| &b.events)
            .find_map(|e| match e.outcome {
                crate::events::Outcome::ZoneChange(m) if m.old == *object => Some(m),
                _ => None,
            });
        let Some(moved) = moved.filter(|m| m.to.kind() == *to) else {
            return Ok(());
        };
        if self.game_over.is_some() || self.has_lost(rule.controller) {
            return Ok(());
        }
        let mut ctx = self.linked_context(rule.controller, rule.source);
        for (key, id) in [
            ("$replacedObject", moved.new),
            ("$replacedBefore", moved.old),
        ] {
            ctx.bindings
                .insert(key.into(), vec![crate::interp::Referent::Object(id)]);
        }
        let id = rule.ability.base.ability_id.clone();
        self.perform_replacement(choices, ctx, &id, instructions)
    }

    /// CR 614.1a. What the life total of `p` becomes instead of falling to 0 or less, and what
    /// follows. The first of several rules applies: after it the total isn't 0 or less.
    pub(super) fn saving_life(&self, p: PlayerId) -> Option<(i64, EntryFollowup)> {
        let seats = [Some(p), crate::format::paired::partner(&self.game, p)];
        self.rules_for(EventKind::LifeLost)
            .into_iter()
            .find_map(|rule| {
                let (becomes, instructions) = saves_life(&rule.ability)?;
                let applies = (seats.iter().flatten()).any(|&s| rule.matches_player(self, s))
                    && self.rule_condition_holds(&rule);
                applies.then(|| {
                    let then = EntryFollowup {
                        source: rule.source,
                        controller: rule.controller,
                        ability: rule.ability.base.ability_id.clone(),
                        instructions: instructions.to_vec(),
                        player: p,
                    };
                    (becomes, then)
                })
            })
    }

    /// CR 614.6. Carries out what follows the life totals that were replaced.
    pub(super) fn after_life_saved(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        for done in std::mem::take(&mut self.play.hooks.life_saved) {
            if self.game_over.is_some() || self.has_lost(done.controller) {
                continue;
            }
            let mut ctx = self.linked_context(done.controller, done.source);
            ctx.that_player = Some(done.player);
            self.perform_replacement(choices, ctx, &done.ability, &done.instructions)?;
        }
        Ok(())
    }

    /// CR 614.1a, 614.6. Carries out what follows the entries of the batch that is over.
    pub(super) fn after_entries(
        &mut self,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.play.hooks.assembling_entry {
            return Ok(());
        }
        for done in std::mem::take(&mut self.play.hooks.entered_then) {
            if self.game_over.is_some()
                || self.has_lost(done.controller)
                || self.has_lost(done.player)
            {
                continue;
            }
            let mut ctx = self.linked_context(done.controller, done.source);
            ctx.that_player = Some(done.player);
            self.perform_replacement(choices, ctx, &done.ability, &done.instructions)?;
        }
        Ok(())
    }

    fn perform_body(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        mut ctx: crate::interp::EvalContext,
        instructions: &[fineprint_dsl::effect::Instruction],
    ) -> Result<(), Interrupt> {
        let log = self.events.log().len();
        let outer = self.play.hooks.flow.effect_start.replace(log);
        let outcome = instructions.iter().try_for_each(|i| {
            if self.work_spent() {
                return Ok(());
            }
            self.instruction(choices, &ctx, i)?;
            if let Some(old) = ctx.source
                && self.zones.object(old).is_none()
                && let Some(new) = self.public_successor(old)
            {
                super::activated_keywords::follow_to(&mut ctx, new);
            }
            Ok(())
        });
        self.play.hooks.flow.effect_start = outer;
        outcome
    }

    /// Whether spell `id` was cast from `zone` of its controller. The event log keeps the move
    /// that put it onto the stack (CR 601.2a); a copy of a spell was not moved there.
    fn spell_cast_from(&self, id: ObjectId, zone: ZoneKind) -> bool {
        self.zones.object(id).is_some_and(|o| {
            o.zone == ZoneId::Stack
                && (zone != ZoneKind::Hand || o.controller == o.owner)
                && self
                    .events
                    .log()
                    .batches()
                    .iter()
                    .rev()
                    .flat_map(|b| &b.events)
                    .find_map(|e| match e.outcome {
                        crate::events::Outcome::ZoneChange(m) if m.new == id && m.old != id => {
                            Some(m.from.kind())
                        }
                        _ => None,
                    })
                    == Some(zone)
        })
    }

    /// CR 603.12, 701.19a. Queues the triggered abilities of the regeneration shields of `before`
    /// that `used` accepts.
    pub(super) fn regeneration_followups(
        &mut self,
        before: &World,
        used: impl Fn(fineprint_base::ids::EffectId) -> bool,
    ) -> Result<(), Interrupt> {
        use crate::effects::ContinuousHost;
        for (id, then) in &before.replacements.regeneration_then {
            if used(*id) {
                let pending = crate::effects::reflexive_on(
                    then.source,
                    then.controller,
                    &then.effect,
                    then.object,
                    then.player,
                );
                self.queue_triggers(pending)?;
            }
        }
        Ok(())
    }

    /// CR 614.8, 701.8b. Registers, for one proposed batch or one state-based-action pass, the
    /// live abilities that replace a destruction. Returns each effect with the permanents that
    /// it saves when it is applied; the caller removes the effects again.
    pub(super) fn destruction_effects(
        &self,
        registry: &mut crate::replacement::ReplacementRegistry,
    ) -> Result<Vec<(fineprint_base::ids::EffectId, Saved)>, Interrupt> {
        use crate::replacement::{Action, BusEventKind, EventMatcher, ReplacementEffect, Shield};
        use fineprint_base::ids::EffectId;
        use fineprint_dsl::effect::Instruction;
        let select = |ctx: &crate::interp::EvalContext, sel: &ObjectSelectorAST| {
            crate::interp::select_objects(self, ctx, sel).map(|set| {
                set.items
                    .into_iter()
                    .filter(|&id| {
                        self.permanents
                            .get(id)
                            .is_some_and(|p| !p.status().phased_out)
                    })
                    .collect::<Vec<_>>()
            })
        };
        let mut added = vec![];
        let mut next = u64::MAX;
        // CR 701.19c and 704.5g-h. A prohibition does not stop a shield
        // being created and does not consume it. Evaluate live restrictions
        // before each destruction batch, including state-based destruction.
        let shields = registry
            .ids()
            .into_iter()
            .filter_map(|id| {
                let entry = registry.get(id)?;
                if entry.description != crate::effects::REGENERATION_SHIELD {
                    return None;
                }
                Some((id, entry.matcher.affected_object?))
            })
            .collect::<Vec<_>>();
        if !shields.is_empty() {
            let rules = self.live_rules()?;
            let restrictions = rules.entries(fineprint_dsl::ability::RuleKind::Prohibition);
            for (id, object) in shields {
                if restrictions.iter().any(|entry| {
                    entry.action() == Some("REGENERATE")
                        && self.combat_selects(entry, "objects", object)
                }) {
                    registry.blocked_regeneration.insert(id);
                }
            }
        }
        for rule in self.rules_for(EventKind::Destroyed) {
            let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice()
            else {
                continue;
            };
            let EventSubject::Object(affected) = &rule.ability.matcher.affected else {
                continue;
            };
            if rule.ability.optional == Some(true)
                || rule
                    .ability
                    .matcher
                    .filters
                    .as_ref()
                    .is_some_and(|f| !f.is_empty())
                || !self.rule_condition_holds(&rule)
            {
                continue;
            }
            let mut ctx = self.context_of(&rule);
            // Anything else happens once the batch or the pass is over.
            let later = !unread::saves(instructions);
            for object in select(&ctx, affected).unwrap_or_default() {
                if !rule.matches(self, object) {
                    continue;
                }
                // CR 614.6. "It" in the new event is the permanent that would be destroyed.
                ctx.bindings.insert(
                    "$replacedObject".into(),
                    vec![crate::interp::Referent::Object(object)],
                );
                let mut saved = Saved::default();
                let mut events = vec![];
                let mut known = true;
                for i in instructions.iter().filter(|_| !later) {
                    match i {
                        // CR 101.2, 614.6. A part of the new event that can't happen is ignored.
                        Instruction::Destroy {
                            objects,
                            no_regeneration: None | Some(false),
                        } => events.extend(
                            select(&ctx, objects)
                                .unwrap_or_default()
                                .into_iter()
                                .filter(|&id| {
                                    !self.prohibited(&crate::effects::Prohibited::Destroy(id))
                                })
                                .map(|object| GameEvent::ZoneChange {
                                    object,
                                    request: MoveRequest::new(ZoneKind::Graveyard),
                                    cause: ZoneChangeCause::Destroy,
                                }),
                        ),
                        Instruction::NativeEffect(n) if n.id == "native.damage.remove_all" => {
                            let objects = n
                                .params
                                .get("objects")
                                .and_then(|v| serde_json::from_value(v.clone()).ok());
                            match objects {
                                Some(sel) => {
                                    saved.healed.extend(select(&ctx, &sel).unwrap_or_default())
                                }
                                None => known = false,
                            }
                        }
                        // CR 614.8, 701.19b-c. An object that can't be regenerated is destroyed.
                        Instruction::Regenerate {
                            objects,
                            then: None,
                        } => {
                            for object in select(&ctx, objects).unwrap_or_default() {
                                if registry.no_regeneration.contains(&object)
                                    || self
                                        .prohibited(&crate::effects::Prohibited::Regenerate(object))
                                {
                                    known = false;
                                } else {
                                    events.push(GameEvent::Tap { object });
                                    saved.regenerated.push(object);
                                }
                            }
                        }
                        // CR 122.1. "Remove all counters of that kind from it."
                        Instruction::RemoveCounters {
                            objects,
                            kind,
                            count,
                        } => {
                            let most = crate::interp::eval_value(self, &ctx, count).unwrap_or(0);
                            for object in select(&ctx, objects).unwrap_or_default() {
                                let amount = self.events.markers().counter(object, kind).min(most);
                                if amount > 0 {
                                    events.push(GameEvent::RemoveCounters {
                                        target: crate::events::CounterTarget::Object(object),
                                        kind: kind.clone(),
                                        amount,
                                    });
                                }
                            }
                        }
                        _ => known = false,
                    }
                }
                if !known {
                    continue;
                }
                // CR 701.8b. Both an effect and lethal damage or deathtouch destroy.
                for cause in [ZoneChangeCause::Destroy, ZoneChangeCause::StateBasedDestroy] {
                    while registry.get(EffectId::new(next)).is_some() {
                        next = next.saturating_sub(1);
                    }
                    let key = EffectId::new(next);
                    let matcher = EventMatcher {
                        affected_object: Some(object),
                        from: Some(ZoneKind::Battlefield),
                        cause: Some(cause),
                        ..EventMatcher::new(BusEventKind::ZoneChange)
                    };
                    let effect =
                        ReplacementEffect::new(key, matcher, Action::Instead(events.clone()))
                            .with_source(rule.source)
                            .with_tier(rule.tier())
                            .with_description(rule.ability.base.ability_id.clone())
                            .with_shield(Shield::Uses(1));
                    registry.add(effect).map_err(|e| failure(e.to_string()))?;
                    let mut saved = saved.clone();
                    saved.instead = later.then(|| InsteadOfDestruction {
                        rule: rule.clone(),
                        object,
                    });
                    added.push((key, saved));
                }
            }
        }
        Ok(added)
    }

    /// Whether `id` is a card being played as a land with its back face up (CR 712.9).
    fn plays_back(&self, id: ObjectId) -> bool {
        self.play.play_back == Some(id)
    }

    /// The face that the entrant `id` will have up on the battlefield (CR 614.12, 712.9). Until
    /// it moves, [`World::face`] gives the front face of a played card (CR 712.6a).
    fn entering_face(&self, id: ObjectId) -> Option<&fineprint_dsl::card::CardFaceDSL> {
        if self.melds(id) {
            // CR 614.12, 701.42a. The entry reads the combined back face.
            self.own_definition(id)?.faces.get(1)
        } else if self.plays_back(id) {
            self.face_at(id, 1)
        } else {
            self.face(id)
        }
    }

    /// `transformed`: `entrant` enters with its back face up, which supplies its abilities.
    fn rules_for_entrant(
        &self,
        event: EventKind,
        entrant: Option<ObjectId>,
        transformed: bool,
    ) -> Vec<Rule> {
        let mut rules: Vec<_> = self
            .play
            .injected_replacements
            .iter()
            .filter(|(_, _, a)| a.matcher.event == event)
            .map(|(source, controller, ability)| Rule {
                source: *source,
                controller: *controller,
                ability: ability.clone(),
            })
            .collect();
        let mut sources = self.zones.contents(ZoneId::Battlefield);
        // CR 122.6, 613.1. A live replacement can be copied,
        // controlled by another player or removed before placement.
        let mut live_sources = (matches!(
            event,
            EventKind::Enters
                | EventKind::CountersPut
                | EventKind::LifeGained
                | EventKind::LifeLost
                | EventKind::ZoneChange
                | EventKind::TokenCreated
                | EventKind::Drawn
                | EventKind::Destroyed
                | EventKind::PlayerLost
                | EventKind::Explore
                | EventKind::Connived
                | EventKind::Proliferated
                | EventKind::EmpoweredAlly
                | EventKind::Learned
                | EventKind::Untapped
                | EventKind::Scry
                | EventKind::Milled
                | EventKind::FlippedCoin
        ) && !self.game.effects().is_empty())
        .then(|| self.evaluated_permanents(&sources));
        let dying = if event == EventKind::ZoneChange {
            self.dying_to_exile()
        } else {
            BTreeSet::new()
        };
        sources.extend(self.zones.contents(ZoneId::Stack));
        for player in self.zones.players() {
            let graveyard = self.zones.contents(ZoneId::Graveyard(player));
            if !graveyard.is_empty()
                && (event == EventKind::Enters || !self.graveyard_abilities_lost(player))
            {
                sources.extend(graveyard);
            }
        }
        sources.extend(entrant);
        sources.sort_unstable();
        sources.dedup();
        for source in sources {
            let Some(o) = self.zones.object(source) else {
                continue;
            };
            // CR 611.2, 614.1. This is a resolved rule, not an ability
            // granted to the permanent. Face-down and token objects qualify.
            if event == EventKind::ZoneChange
                && let Some(p) = self.permanents.get(source)
                && !p.status().phased_out
                // Check the type just before the departure. Damage to
                // a noncreature permanent can precede an animation effect.
                && (p.designation("exileIfDies").is_some()
                    || dying.contains(&source)
                    || (p.designation("exileIfCreatureDies").is_some()
                        && self.combat_object(source).is_some_and(|card| card.characteristics.card_types.contains("Creature"))))
                && let Ok(ability) = serde_json::from_value(serde_json::json!({
                    "kind":"REPLACEMENT","abilityId":"action.exileIfDies",
                    "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},
                       "filters":{"from":"BATTLEFIELD","to":"GRAVEYARD"}},
                    "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
                }))
            {
                rules.push(Rule {
                    source,
                    controller: p.controller(),
                    ability,
                });
            }
            // CR 404.2. No card in a graveyard is face down; one put there by a test position
            // hides its abilities like a face-down spell.
            if (o.face_down && matches!(o.zone, ZoneId::Stack | ZoneId::Graveyard(_)))
                || self
                    .permanents
                    .get(source)
                    .is_some_and(|p| p.status().phased_out || p.status().face_down)
            {
                continue;
            }
            if let Some(values) = &mut live_sources
                && o.zone == ZoneId::Battlefield
                && let Some(card) = values
                    .remove(&source)
                    .or_else(|| self.combat_object(source))
            {
                let mut abilities = card.characteristics.abilities;
                abilities.extend(solved_replacements(&abilities, event));
                if event == EventKind::ZoneChange {
                    abilities.extend(self.unearthed_replacement(source));
                }
                for ability in abilities {
                    if let AbilityAST::Replacement(a) = ability
                        && a.matcher.event == event
                        && !has_limited_uses(&a)
                        && a.base.functions_in.as_ref().is_none_or(|zones| {
                            zones.contains(&fineprint_dsl::expr::Zone::Battlefield)
                        })
                    {
                        rules.push(Rule {
                            source,
                            controller: card.controller.unwrap_or(o.controller),
                            ability: a,
                        });
                    }
                }
                continue;
            }
            let face = if transformed && Some(source) == entrant {
                self.defs.get(&o.card).and_then(|d| d.faces.get(1))
            } else if event == EventKind::Enters && Some(source) == entrant {
                self.entering_face(source)
            } else {
                self.face(source)
            };
            let Some(face) = face else {
                continue;
            };
            // CR 702.43a: the generated enters-with modification participates in the same
            // ordered replacement pass as an explicitly authored one.
            let mut extra = vec![];
            if event == EventKind::Enters && Some(source) == entrant {
                extra = entry_keyword_abilities(&face.abilities);
                // CR 611.2c, 614.12. A resolving grant can modify
                // entry of the spell it locked on the stack. Separate
                // effects grant separate replacements, including two
                // instances of the same printed ability (CR 614.5).
                if o.zone == ZoneId::Stack {
                    use crate::layers::{Affected, EffectOrigin, LayerModification};
                    for (id, effect) in self.game.effects().iter() {
                        if matches!(effect.origin, EffectOrigin::Resolved)
                            && matches!(&effect.affected, Affected::Objects(set) if set.contains(&source))
                            && let LayerModification::AddAbility(given) = &effect.modification
                        {
                            match given {
                                AbilityAST::Replacement(grant)
                                    if grant.matcher.event == EventKind::Enters =>
                                {
                                    let mut grant = grant.clone();
                                    grant.base.ability_id = format!("{ENTRY_GRANT}{}", id.get());
                                    extra.push(AbilityAST::Replacement(grant));
                                }
                                // CR 702.136a. A keyword keeps its name: what is remembered about
                                // the entry is linked to it.
                                AbilityAST::Keyword(_) => {
                                    extra.extend(entry_keyword_abilities(std::slice::from_ref(
                                        given,
                                    )));
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            if event == EventKind::ZoneChange {
                extra.extend(self.unearthed_replacement(source));
            }
            if o.zone == ZoneId::Battlefield {
                extra.extend(solved_replacements(&face.abilities, event));
            }
            for a in face.abilities.iter().chain(&extra) {
                let AbilityAST::Replacement(a) = a else {
                    continue;
                };
                if a.matcher.event != event || has_limited_uses(a) {
                    continue;
                }
                let active = (event == EventKind::Enters
                    && matches!(
                        a.matcher.affected,
                        fineprint_dsl::ability::EventSubject::Object(
                            fineprint_dsl::expr::ObjectSelectorAST::Ref(
                                fineprint_dsl::expr::ReferenceAST::SelfRef
                            )
                        )
                    ))
                    || a.base
                        .functions_in
                        .as_ref()
                        .map_or(o.zone == ZoneId::Battlefield, |zs| {
                            zs.iter()
                                .any(|z| crate::effects::zone_kind(*z) == Some(o.zone.kind()))
                        });
                if active {
                    rules.push(Rule {
                        source,
                        controller: self
                            .permanents
                            .get(source)
                            .map_or(o.controller, |p| p.controller()),
                        ability: a.clone(),
                    });
                }
            }
        }
        // CR 113.2c, 614.5. Two instances of one ability are two effects.
        let mut seen = BTreeMap::<_, u32>::new();
        for rule in &mut rules {
            let id = &mut rule.ability.base.ability_id;
            let n = seen.entry((rule.source, id.clone())).or_default();
            if *n > 0 {
                *id = format!("{id}#{n}");
            }
            *n += 1;
        }
        rules.extend(self.keyword_rules(event));
        if event == EventKind::Enters {
            rules.extend(self.entering_tapped());
        }
        rules.extend(self.replacing_rules(event));
        // CR 614.5. Children of a replacement cannot choose it again.
        rules.retain(|r| {
            !self
                .play
                .hooks
                .replacing
                .iter()
                .any(|(s, id)| *s == r.source && *id == r.ability.base.ability_id)
        });
        rules
    }

    /// CR 611.2c, 614.1d. The live rules of resolved effects by which permanents enter tapped, each
    /// as the replacement of the entry that it is.
    fn entering_tapped(&self) -> Vec<Rule> {
        let rules = self.play.hooks.flow.post.rule_effects();
        rules
            .into_iter()
            .filter(|(_, effect)| is_entry_rule(&effect.modification))
            .filter_map(|(id, effect)| {
                let ability = serde_json::from_value(serde_json::json!({
                    "abilityId": format!("{EFFECT_RULE}{}", id.get()),
                    "match": {"event": "ENTERS",
                        "affected": effect.modification.params.get("objects")?},
                    "replaceWith": [{"op": "MODIFY_EVENT", "set": {"tapped": true}}],
                    "kind": "REPLACEMENT",
                }));
                let Ok(AbilityAST::Replacement(ability)) = ability else {
                    return None;
                };
                Some(Rule {
                    source: effect.source?,
                    controller: effect.controller,
                    ability,
                })
            })
            .collect()
    }

    /// CR 611.2c, 614.1. The replacements of `event` that live rules of resolved effects stand for.
    fn replacing_rules(&self, event: EventKind) -> Vec<Rule> {
        let rules = self.play.hooks.flow.post.rule_effects();
        rules
            .into_iter()
            .filter_map(|(id, effect)| {
                // A rule about the next spell waits for that spell.
                if effect.modification.params.contains_key(NEXT_CAST) {
                    return None;
                }
                let mut ability = replacing_rule(&effect.modification)?.ok()?;
                if ability.matcher.event != event {
                    return None;
                }
                ability.base.ability_id = format!("{EFFECT_RULE}{}", id.get());
                Some(Rule {
                    source: effect.source?,
                    controller: effect.controller,
                    ability,
                })
            })
            .collect()
    }

    /// CR 614.3. "The next time": the live rule that `rule` stands for is gone once it was used.
    fn use_up_rule(&mut self, rule: &Rule) -> Result<(), Interrupt> {
        let id = &rule.ability.base.ability_id;
        let Some(n) = id.strip_prefix(EFFECT_RULE).and_then(|n| n.parse().ok()) else {
            return Ok(());
        };
        let used = fineprint_base::ids::EffectId::new(n);
        let once = (self.play.hooks.flow.post.rule_effects())
            .any(|(id, effect)| id == used && effect.modification.params.contains_key("uses"));
        if once {
            self.expire_flow_with(None, vec![used])?;
        }
        Ok(())
    }

    /// CR 601.2i, 614.1c. The rules by which the next spell that `caster` casts becomes a permanent
    /// with counters, as far as they are about `spell`, with the kind and the number of each.
    pub(super) fn next_spell_counters(
        &self,
        caster: PlayerId,
        spell: ObjectId,
    ) -> Vec<(fineprint_base::ids::EffectId, String, u32)> {
        let rules = self.play.hooks.flow.post.rule_effects();
        rules
            .into_iter()
            .filter_map(|(id, effect)| {
                let params = &effect.modification.params;
                if !params.contains_key(NEXT_CAST) || effect.controller != caster {
                    return None;
                }
                replacing_rule(&effect.modification)?.ok()?;
                let entry = crate::layers::RuleEntry {
                    id,
                    players: BTreeSet::new(),
                    source: effect.source,
                    controller: effect.controller,
                    timestamp: effect.timestamp,
                    modification: effect.modification.clone(),
                };
                let kind = params.get("counterKind")?.as_str()?.to_owned();
                let count = u32::try_from(params.get("count")?.as_u64()?).ok()?;
                self.combat_selects(&entry, "objects", spell)
                    .then_some((id, kind, count))
            })
            .collect()
    }

    /// CR 111.2, 614.1. The batch without the tokens that a live rule exiles instead of letting
    /// them enter. Each token is looked at as it would be on the battlefield (CR 614.12).
    pub(super) fn without_exiled_tokens(&self, batch: EventBatch) -> Result<EventBatch, Interrupt> {
        let rules: Vec<_> = self
            .play
            .hooks
            .flow
            .post
            .rule_effects()
            .filter(|(_, e)| {
                e.modification.kind == fineprint_dsl::ability::RuleKind::ZoneRule
                    && (e.modification.params.get("action")).is_some_and(|a| a == "ENTER_TO_EXILE")
            })
            .map(|(id, effect)| crate::layers::RuleEntry {
                id,
                players: BTreeSet::new(),
                source: effect.source,
                controller: effect.controller,
                timestamp: effect.timestamp,
                modification: effect.modification.clone(),
            })
            .collect();
        if rules.is_empty() {
            return Ok(batch);
        }
        let mut kept = Vec::new();
        for event in batch.events() {
            if let GameEvent::CreateToken { card, .. } = event.event() {
                let mut projected = self.clone();
                projected
                    .with_context(|ctx| ctx.execute(event.clone()))
                    .map_err(|e| failure(e.to_string()))?;
                let there = projected.zones.object_of_card(*card);
                if there.is_some_and(|id| {
                    (rules.iter()).any(|rule| projected.combat_selects(rule, "objects", id))
                }) {
                    continue;
                }
            }
            kept.push(event.clone());
        }
        Ok(EventBatch::new(kept))
    }

    /// CR 611.2c. The permanents that a live rule of a resolved effect exiles instead of letting
    /// them die. It changes the rules, not the permanents, so it covers later ones too.
    fn dying_to_exile(&self) -> BTreeSet<ObjectId> {
        let mut found = BTreeSet::new();
        for (id, effect) in self.play.hooks.flow.post.rule_effects() {
            if !is_dying_rule(&effect.modification) {
                continue;
            }
            let ctx = Self::rule_context(&crate::layers::RuleEntry {
                id,
                players: BTreeSet::new(),
                controller: effect.controller,
                source: effect.source,
                timestamp: effect.timestamp,
                modification: effect.modification.clone(),
            });
            let objects = effect.modification.params.get("objects");
            if let Some(Ok(sel)) = objects.map(|v| serde_json::from_value(v.clone()))
                && let Ok(set) = crate::interp::select_objects(self, &ctx, &sel)
            {
                found.extend(set.items);
            }
        }
        found
    }

    fn marked_leader(&self, id: ObjectId) -> bool {
        self.permanents
            .get(id)
            .is_some_and(|p| p.designation("leader").is_some())
    }

    // CR 400.7, 614.1a. Triggers and replacements inspect the same
    // actual damage records and exact incarnations before a move.
    pub(super) fn source_damaged_this_turn(&self, source: ObjectId, object: ObjectId) -> bool {
        self.events
            .log()
            .batches()
            .iter()
            .rev()
            .take_while(|batch| batch.turn == self.game.turn().turn_number())
            .flat_map(|batch| &batch.events)
            .any(|record| {
                matches!(*record.instance.event(),
                GameEvent::Damage {
                    source: Some(id),
                    target: crate::events::DamageTarget::Object(target),
                    amount,
                    ..
                } if id == source && target == object && amount > 0)
            })
    }

    /// Whether a source that `player` controlled dealt damage to `object` this turn (CR 120.8).
    fn damaged_by_player_this_turn(&self, player: PlayerId, object: ObjectId) -> bool {
        let turn = self.game.turn().turn_number();
        (self.events.log().batches().iter().rev())
            .take_while(|batch| batch.turn == turn)
            .flat_map(|batch| &batch.events)
            .any(|record| {
                matches!(*record.instance.event(),
                GameEvent::Damage {
                    source_controller: Some(p),
                    target: crate::events::DamageTarget::Object(target),
                    amount,
                    ..
                } if p == player && target == object && amount > 0)
            })
    }

    /// Whether the zone-change ability `r` functions for a move out of a zone of kind `from`,
    /// whatever its destination. `spell` is the moving object where it can be a spell.
    fn zone_rule_runs(&self, r: &Rule, spell: Option<ObjectId>, from: ZoneKind) -> bool {
        if let Some(Field::Zone(zone)) = r.filter("from")
            && crate::effects::zone_kind(*zone) != Some(from)
        {
            return false;
        }
        let runs = match r.ability.replace_with.as_slice() {
            [ReplacementOp::Skip] => self
                .play
                .injected_replacements
                .iter()
                .any(|(s, _, a)| *s == r.source && a == &r.ability),
            [ReplacementOp::Instead { instructions }] => {
                instructions.iter().all(super::instructions::supported)
            }
            _ => {
                matches!(r.field("to"), Some(Field::Zone(_)))
                    && moved_and_more(&r.ability)
                        .is_none_or(|more| more.iter().all(super::instructions::supported))
            }
        };
        // CR 604.2. Whatever it changes, the ability functions only while its condition holds.
        if !runs || !self.rule_condition_holds(r) {
            return false;
        }
        // CR 608.2n. Only the last step of a spell that resolved.
        if let Some(Field::Bool(resolving)) = r.filter("resolving")
            && *resolving != (spell.is_some() && self.play.hooks.resolved_spell == spell)
        {
            return false;
        }
        // CR 608.3. Only a spell that resolves enters from the stack.
        if let Some(Field::Bool(cast)) = r.filter("cast")
            && *cast != (from == ZoneKind::Stack)
        {
            return false;
        }
        // CR 702.29a. The card is discarded for its own cycling ability.
        if let Some(Field::Bool(cycled)) = r.filter("cycled")
            && *cycled != spell.is_some_and(|id| self.is_being_cycled(id))
        {
            return false;
        }
        if let Some(Field::Zone(zone)) = r.filter("castFrom") {
            let cast =
                |id| crate::effects::zone_kind(*zone).is_some_and(|z| self.spell_cast_from(id, z));
            return spell.is_some_and(cast);
        }
        true
    }

    // CR 614.5, CR 614.6, CR 903.9b. Only the destination reset by a
    // competing replacement may be offered again after a decline.
    fn redirect(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        id: ObjectId,
        mut request: MoveRequest,
        cause: ZoneChangeCause,
        refused: &mut BTreeMap<ObjectId, ZoneKind>,
        changes: &mut MoveChanges<'_>,
    ) -> Result<Option<MoveRequest>, Interrupt> {
        let Some(object) = self.zones.object(id).copied() else {
            return Ok(Some(request));
        };
        let signature = self.play.command.signatures.contains_key(&object.card);
        let leader = self.is_leader(id) && self.parts(id).len() == 1;
        // A card that replaces its own move can function in its old zone,
        // even in a hand or library. Do not scan unrelated hidden cards.
        let rules = if matches!(object.zone, ZoneId::Battlefield | ZoneId::Stack) {
            changes.shared.zone_change(self)
        } else {
            self.rules_for_entrant(EventKind::ZoneChange, Some(id), false)
                .into()
        };
        let mut disclosed = false;
        let mut used = BTreeSet::new();
        let mut declined = BTreeSet::new();
        let player = self
            .permanents
            .get(id)
            .map_or(object.owner, |p| p.controller());
        // CR 614.12, 712.9. A card played with its back face shows its front face where it is
        // (CR 712.6a), so the rules of other objects look at the permanent it would become.
        let entering = if self.plays_back(id)
            && request.to == ZoneKind::Battlefield
            && rules.iter().any(|r| !r.self_only())
        {
            let controller = request.controller.unwrap_or(object.owner);
            let event = GameEvent::ZoneChange {
                object: id,
                request,
                cause,
            };
            Some(self.project_entry(id, &event, controller, &Entry::default(), None)?)
        } else {
            None
        };
        loop {
            if signature && request.to != ZoneKind::Stack {
                return Ok(Some(MoveRequest::new(ZoneKind::Command)));
            }
            let event = GameEvent::ZoneChange {
                object: id,
                request,
                cause,
            };
            let mut pool: Vec<_> = rules
                .iter()
                .filter(|r| {
                    let key = (r.source, &r.ability.base.ability_id);
                    if used.contains(&key)
                        || declined.contains(&key)
                        || !match entering
                            .as_ref()
                            .filter(|_| request.to == ZoneKind::Battlefield)
                        {
                            Some((after, entrant)) => r.matches_entrant(self, id, after, *entrant),
                            None => r.matches(self, id),
                        }
                        || !self.zone_rule_runs(r, Some(id), object.zone.kind())
                    {
                        return false;
                    }
                    if let Some(field) = r.filter("opposingDiscard")
                        && !(matches!(field, Field::Bool(true))
                            && cause == ZoneChangeCause::Discard
                            && r.self_only()
                            && changes.by.is_some_and(|p| {
                                crate::casting::CastState::are_opponents(self, object.owner, p)
                            }))
                    {
                        return false;
                    }
                    // CR 701.9a. An effect names who makes the player discard. A cost and the
                    // hand size of the cleanup step name nobody.
                    if let Some(field) = r.filter("discardCause")
                        && !(cause == ZoneChangeCause::Discard
                            && changes.by.is_some_and(|p| {
                                matches!(field, Field::Name(by) if by == "EFFECT"
                                || by == "OPPONENT"
                                    && crate::casting::CastState::are_opponents(
                                        self,
                                        object.owner,
                                        p,
                                    ))
                            }))
                    {
                        return false;
                    }
                    match r.filter("to") {
                        Some(Field::Zone(to)) => crate::effects::zone_kind(*to) == Some(request.to),
                        Some(Field::Name(n)) if n == "HAND_OR_LIBRARY" => {
                            matches!(request.to, ZoneKind::Hand | ZoneKind::Library)
                                && self.marked_leader(id)
                        }
                        None | Some(Field::Any) => true,
                        _ => false,
                    }
                })
                .collect();
            // Give the affected player the same ordering decision against
            // live DSL replacements as against registered bus replacements.
            if leader
                && refused.get(&id) != Some(&request.to)
                && (matches!(request.to, ZoneKind::Hand | ZoneKind::Library)
                    || crate::format::community::active(&self.format)
                        && matches!(request.to, ZoneKind::Exile | ZoneKind::Graveyard))
                && !pool.is_empty()
                && pool.iter().all(|r| r.tier() == Tier::Other)
            {
                let mut effects = pool
                    .iter()
                    .map(|r| format!("{}:{}", r.source.get(), r.ability.base.ability_id))
                    .collect::<Vec<_>>();
                effects.push("Command zone return".into());
                let index = choose_replacement(choices, &event, player, effects)?;
                if index == pool.len() {
                    changes.shared.forget();
                    let next = self.command_redirect(choices, id, request)?;
                    if next.to == request.to {
                        refused.insert(id, request.to);
                    } else {
                        request = next;
                        declined.clear();
                    }
                    continue;
                }
                pool = vec![pool[index]];
            }
            let Some((r, accepted)) = select(self, choices, player, &event, pool)? else {
                break;
            };
            let key = (r.source, &r.ability.base.ability_id);
            if !accepted && r.ability.overrides_614_5 == Some(true) {
                declined.insert(key);
                continue;
            }
            used.insert(key);
            if accepted {
                match r.ability.replace_with.as_slice() {
                    [ReplacementOp::Skip] => return Ok(None),
                    [ReplacementOp::Instead { instructions }] => {
                        changes.shared.forget();
                        self.run_instead(choices, r, None, instructions)?;
                        return Ok(None);
                    }
                    _ => {}
                }
            }
            if accepted && let Some(Field::Zone(to)) = r.field("to") {
                // Only this effect is left out; the event goes on.
                let to = match crate::effects::destination("MODIFY_EVENT", *to) {
                    Ok(to) => to,
                    Err(why) => {
                        changes.shared.forget();
                        self.report_definition(
                            &r.fault(&format!("unsupported destination: {why}")),
                        );
                        continue;
                    }
                };
                if r.reveal_and_shuffle() {
                    // CR 701.20d, 701.24c. The reveal precedes the move.
                    // Shuffle even if another replacement changes it.
                    changes.shared.forget();
                    self.show_action_object(id)?;
                    changes.shuffles.push(AfterMove::Shuffle(object.owner));
                    disclosed = true;
                    if object.zone == ZoneId::Library(object.owner) {
                        // CR 701.24a. No new zone or second move.
                        return Ok(None);
                    }
                }
                if moved_and_more(&r.ability).is_some() {
                    changes.shuffles.push(AfterMove::Do(Box::new(MoveFollowup {
                        rule: r.clone(),
                        object: id,
                        to,
                    })));
                }
                if request.to != to {
                    refused.remove(&id);
                    declined.clear();
                    changes.counters = None;
                }
                if to == ZoneKind::Battlefield
                    && r.filter("opposingDiscard").is_some()
                    && let (Some(Field::Name(kind)), Some(Field::Int(n))) =
                        (r.field("entryKind"), r.field("entryCount"))
                    && *n > 0
                {
                    changes.counters = Some((kind.clone(), *n));
                }
                request = MoveRequest::new(to);
            }
        }
        if disclosed && matches!(object.zone, ZoneId::Hand(_)) && request.to == ZoneKind::Library {
            changes.shared.forget();
            self.play.hooks.revealed_shuffles.insert(id);
        }
        Ok(Some(request))
    }

    /// CR 121.6. Whether something could replace a draw of `p` during an instruction that draws
    /// many cards, whatever its condition is now: "your library is empty" can become true on the
    /// way.
    pub(super) fn draw_could_be_replaced(&self, p: PlayerId) -> bool {
        self.replacements.replaces_draws_of(p)
            || self
                .rules_for(EventKind::Drawn)
                .iter()
                .any(|r| r.matches_player(self, p))
            || self.resolved_draw_rules(p).next().is_some()
    }

    /// CR 611.2a. The replacements of draws of `p` that resolved effects made. CR 614.5: none of
    /// them applies to a draw inside its own body.
    fn resolved_draw_rules(
        &self,
        p: PlayerId,
    ) -> impl Iterator<Item = (Rule, super::damage_rules::DrawRule)> {
        self.draw_rules(p).into_iter().filter_map(move |made| {
            let rule = Rule {
                source: made.ctx.source?,
                controller: made.ctx.controller,
                ability: made.ability.clone(),
            };
            let id = &rule.ability.base.ability_id;
            let inside = &self.play.hooks.replacing;
            (rule.matches_player(self, p)
                && !inside.iter().any(|(s, a)| *s == rule.source && a == id))
            .then_some((rule, made))
        })
    }

    /// CR 121.2, 614.11. How many cards `player` draws when an instruction says `count`: each
    /// replacement of "one or more cards" applies once to the instruction, before its first
    /// draw. The draws themselves stay individual and individually replaceable.
    pub(super) fn whole_draw(&self, player: PlayerId, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        self.rules_for(EventKind::Drawn)
            .iter()
            .filter(|rule| rule.matches_player(self, player) && self.rule_condition_holds(rule))
            .filter_map(|rule| super::event_clauses::draw_addition(&rule.ability.replace_with))
            .fold(count, usize::saturating_add)
    }

    /// CR 614.1a. "Roll that many dice plus one and ignore the lowest roll", from every source.
    pub(super) fn dice_added(&self, player: PlayerId) -> usize {
        self.rules_for(EventKind::RolledDie)
            .iter()
            .filter(|rule| rule.matches_player(self, player) && self.rule_condition_holds(rule))
            .filter_map(|rule| super::event_clauses::dice_addition(&rule.ability.replace_with))
            .fold(0, usize::saturating_add)
    }

    /// Whether an effect may exchange a result of the dice that `player` rolls.
    pub(super) fn exchanges_dice(&self, player: PlayerId) -> bool {
        self.rules_for(EventKind::RolledDie).iter().any(|rule| {
            super::event_clauses::exchanges_result(&rule.ability)
                && rule.matches_player(self, player)
                && self.rule_condition_holds(rule)
        })
    }

    /// CR 614.1a. `player` may exchange one of the `results` of dice with `faces` sides with the
    /// base power or the base toughness of the source of each effect that says so. The exchange
    /// has no duration.
    pub(super) fn exchange_die(
        &mut self,
        c: &mut ChoiceContext<'_>,
        player: PlayerId,
        faces: u32,
        results: &mut [i64],
    ) -> Result<(), Interrupt> {
        use crate::interp::InterpEnv;
        let rules: Vec<_> = self
            .rules_for(EventKind::RolledDie)
            .into_iter()
            .filter(|rule| {
                super::event_clauses::exchanges_result(&rule.ability)
                    && rule.matches_player(self, player)
                    && self.rule_condition_holds(rule)
                    && match rule.filter("sides") {
                        Some(Field::Int(n)) => *n == i64::from(faces),
                        _ => true,
                    }
            })
            .collect();
        for rule in rules {
            let Some(view) = InterpEnv::object(self, rule.source) else {
                continue;
            };
            let (power, toughness) =
                InterpEnv::base_size(self, rule.source).unwrap_or((view.power, view.toughness));
            let mut offers = vec![("NONE".to_owned(), None)];
            for (name, base) in [("POWER", power), ("TOUGHNESS", toughness)] {
                let Some(base) = base else { continue };
                let seen: std::collections::BTreeSet<i64> = results.iter().copied().collect();
                offers.extend(
                    seen.into_iter()
                        .map(|n| (format!("{name} {n}"), Some((name, base, n)))),
                );
            }
            if offers.len() == 1 {
                continue;
            }
            let words = offers.iter().map(|(word, _)| word.clone()).collect();
            let word = text(c, player, rule.source, "EXCHANGE_RESULT", words)?;
            let Some((name, base, n)) = offers
                .into_iter()
                .find_map(|(offer, what)| what.filter(|_| offer == word))
            else {
                continue;
            };
            if let Some(result) = results.iter_mut().find(|result| **result == n) {
                *result = base;
            }
            let timestamp = self
                .game
                .stamp_resolved_effect()
                .map_err(|e| failure(e.to_string()))?;
            let effect = crate::layers::ContinuousEffect {
                source: Some(rule.source),
                controller: rule.controller,
                timestamp,
                layer: fineprint_dsl::ability::Layer::L7b,
                is_cda: false,
                origin: crate::layers::EffectOrigin::Resolved,
                affected: crate::layers::Affected::Objects([rule.source].into()),
                modification: crate::layers::LayerModification::SetPt {
                    power: (name == "POWER").then_some(n), // guard-allow: card-branch (a characteristic)
                    toughness: (name == "TOUGHNESS").then_some(n),
                },
            };
            self.game
                .register_effect(effect, None)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    // CR 121.2, 121.6, 504.1. A skipped draw is not a drawn card.
    // A second draw step resets the exception, as does a shared team's
    // other member drawing their own first card.
    /// CR 121.1. Whether `p` has drawn a card this turn that wasn't the first one of a draw step of
    /// their own.
    fn drew_beyond_step(&self, p: PlayerId) -> bool {
        let turn = self.game.turn().turn_number();
        let batches = self.events.log().batches().iter().rev();
        let mut batches: Vec<_> = batches.take_while(|batch| batch.turn == turn).collect();
        batches.reverse();
        let own = crate::interp::InterpEnv::is_active(self, p);
        let mut fresh = false;
        for item in batches.into_iter().flat_map(|batch| &batch.events) {
            match (item.instance.event(), &item.outcome) {
                (GameEvent::Draw { player }, crate::events::Outcome::ZoneChange(_))
                    if *player == p =>
                {
                    if !std::mem::take(&mut fresh) {
                        return true;
                    }
                }
                (GameEvent::StepBegins { step }, _) => fresh = own && *step == Step::Draw,
                (GameEvent::PhaseBegins { .. } | GameEvent::TurnBegins { .. }, _) => fresh = false,
                _ => (),
            }
        }
        false
    }

    pub(super) fn first_in_own_draw_step(&self, p: PlayerId) -> bool {
        if self.events.step() != Some(Step::Draw) || !crate::interp::InterpEnv::is_active(self, p) {
            return false;
        }
        for item in self
            .events
            .log()
            .batches()
            .iter()
            .rev()
            .flat_map(|batch| batch.events.iter().rev())
        {
            match (item.instance.event(), &item.outcome) {
                (GameEvent::Draw { player }, crate::events::Outcome::ZoneChange(_))
                    if *player == p =>
                {
                    return false;
                }
                (GameEvent::StepBegins { step }, _) => return *step == Step::Draw,
                (GameEvent::PhaseBegins { .. } | GameEvent::TurnBegins { .. }, _) => return false,
                _ => (),
            }
        }
        false
    }

    // CR 121.6. A replacement completes before the next draw, without
    // generating an artificial draw for the card put into the player's hand.
    /// CR 614.6, 616.1. What the rules that replace an explore or a connive of `actor`, or a
    /// proliferation of `player`, do instead. `player` controls the actor and chooses among several
    /// rules; `$replacedObject` names the actor.
    pub(super) fn action_instead(
        &mut self,
        c: &mut ChoiceContext<'_>,
        kind: EventKind,
        actor: Option<ObjectId>,
        player: PlayerId,
    ) -> Result<bool, Interrupt> {
        let done = self.replace_action(c, kind, (actor, player), None)?;
        Ok(done.is_none())
    }

    /// CR 614.6, 616.1, 701.22a. What a scry of `n` cards by `player` becomes: the number of cards
    /// to look at, or `None` once something else was done instead.
    pub(super) fn scry_instead(
        &mut self,
        c: &mut ChoiceContext<'_>,
        player: PlayerId,
        n: i64,
    ) -> Result<Option<i64>, Interrupt> {
        self.replace_action(c, EventKind::Scry, (None, player), Some(n))
    }

    /// CR 121.2, 614.1a. Whether something else happens instead of the whole instruction by which
    /// `player` would draw `n` cards.
    pub(super) fn whole_draw_instead(
        &mut self,
        c: &mut ChoiceContext<'_>,
        player: PlayerId,
        n: usize,
    ) -> Result<bool, Interrupt> {
        let n = i64::try_from(n).unwrap_or(i64::MAX);
        let done = self.replace_action(c, EventKind::Drawn, (None, player), Some(n))?;
        Ok(done.is_none())
    }

    /// CR 614.6, 701.71a. As [`World::action_instead`], for an action with a number.
    pub(super) fn counted_action_instead(
        &mut self,
        c: &mut ChoiceContext<'_>,
        kind: EventKind,
        player: PlayerId,
        n: i64,
    ) -> Result<bool, Interrupt> {
        let done = self.replace_action(c, kind, (None, player), Some(n))?;
        Ok(done.is_none())
    }

    fn replace_action(
        &mut self,
        c: &mut ChoiceContext<'_>,
        kind: EventKind,
        (actor, player): (Option<ObjectId>, PlayerId),
        amount: Option<i64>,
    ) -> Result<Option<i64>, Interrupt> {
        use crate::events::CounterTarget;
        let mut n = amount.unwrap_or(0);
        let rules = self.rules_for(kind);
        let mut pool: Vec<_> = rules
            .iter()
            .filter(|r| {
                actor.map_or_else(|| r.matches_player(self, player), |id| r.matches(self, id))
                    && self.rule_condition_holds(r)
                    // Without this filter the rule replaces the single draws.
                    && match r.filter(AT_LEAST) {
                        Some(Field::Int(least)) => *least <= n,
                        _ => kind != EventKind::Drawn,
                    }
                    // The replacement bus changes the amount of a gain.
                    && (kind != EventKind::LifeGained
                        || matches!(
                            r.ability.replace_with.as_slice(),
                            [ReplacementOp::Instead { .. }]
                        ))
            })
            .collect();
        // The first thing that the action does to the permanent stands for the event.
        let event = GameEvent::AddCounters {
            target: actor.map_or(CounterTarget::Player(player), CounterTarget::Object),
            kind: "+1/+1".into(),
            amount: 1,
        };
        while let Some((rule, accepted)) = select(self, c, player, &event, pool.clone())? {
            pool.retain(|r| !std::ptr::eq(*r, rule));
            if !accepted {
                continue;
            }
            if let (Some(_), Some(Field::Int(more))) = (amount, rule.field("add")) {
                n = n.saturating_add(*more);
                continue;
            }
            let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice()
            else {
                continue;
            };
            let mut ctx = self.linked_context(rule.controller, rule.source);
            if let Some(actor) = actor {
                ctx.bindings.insert(
                    "$replacedObject".into(),
                    vec![crate::interp::Referent::Object(actor)],
                );
            }
            if amount.is_some() {
                ctx.chosen.insert(
                    crate::triggers::EVENT_AMOUNT.into(),
                    crate::interp::ChosenValue::Number(n),
                );
            }
            ctx.that_player = Some(player);
            let id = &rule.ability.base.ability_id;
            self.perform_replacement(c, ctx, id, instructions)?;
            return Ok(None);
        }
        Ok(Some(n))
    }

    /// CR 614.1a, 701.17a. How many cards `player` mills when an instruction says `count`. Each
    /// addition applies once to the instruction.
    pub(super) fn whole_mill(&self, player: PlayerId, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let rules = self.rules_for(EventKind::Milled);
        let rules = rules
            .iter()
            .filter(|rule| rule.matches_player(self, player) && self.rule_condition_holds(rule));
        // CR 616.1. The player who mills orders the changes, which is best for them this way.
        let count = rules
            .clone()
            .filter_map(|rule| match rule.field("multiply") {
                Some(Field::Int(n)) => usize::try_from(*n).ok(),
                _ => None,
            })
            .fold(count, usize::saturating_mul);
        rules
            .filter_map(|rule| match rule.field("add") {
                Some(Field::Int(n)) => usize::try_from(*n).ok(),
                _ => None,
            })
            .fold(count, usize::saturating_add)
    }

    /// CR 614.1a. "Flip two coins and ignore one", from every source.
    pub(super) fn coins_added(&self, player: PlayerId) -> usize {
        self.rules_for(EventKind::FlippedCoin)
            .iter()
            .filter(|rule| rule.matches_player(self, player) && self.rule_condition_holds(rule))
            .filter_map(|rule| match rule.field("extraCoins") {
                Some(Field::Int(n)) => usize::try_from(*n).ok(),
                _ => None,
            })
            .fold(0, usize::saturating_add)
    }

    /// CR 614.1a. Whether a replacement makes the first coins that `player` flips in a turn come up
    /// heads.
    pub(super) fn first_coins_are_heads(&self, player: PlayerId) -> bool {
        self.rules_for(EventKind::FlippedCoin).iter().any(|rule| {
            matches!(
                rule.field(super::past_events::FIRST_HEADS),
                Some(Field::Bool(true))
            ) && rule.matches_player(self, player)
                && self.rule_condition_holds(rule)
        })
    }

    /// CR 614.1a. Whether the card that is cycled is one that `rule` is about.
    fn matches_cycled(&self, rule: &Rule, test: &Field, cycled: Option<ObjectId>) -> bool {
        let view = cycled.and_then(|id| {
            crate::interp::InterpEnv::object(self, id)
                .or_else(|| crate::interp::InterpEnv::lki(self, id))
        });
        let (Field::Predicate(test), Some(view)) = (test, view) else {
            return false;
        };
        let ctx = self.linked_context(rule.controller, rule.source);
        crate::interp::eval_predicate_object(self, &ctx, test, &view) == Ok(true)
    }

    fn replace_draw(
        &mut self,
        p: PlayerId,
        c: &mut ChoiceContext<'_>,
    ) -> Result<Option<Vec<GameEvent>>, Interrupt> {
        let rules = self.rules_for(EventKind::Drawn);
        let resolved: Vec<_> = self.resolved_draw_rules(p).collect();
        let library = self.library(p);
        let cycled = self.resolving_cycled_card();
        let mut pool: Vec<_> = rules
            .iter()
            .chain(resolved.iter().map(|(rule, _)| rule))
            .filter(|r| {
                // CR 604.2. Whatever it does, it functions only while its condition holds.
                if !r.matches_player(self, p)
                    || !self.rule_condition_holds(r)
                    || r.filter(AT_LEAST).is_some()
                    || r.filter(CYCLING_OF)
                        .is_some_and(|test| !self.matches_cycled(r, test, cycled))
                    || (matches!(r.filter("exceptFirstDraw"), Some(Field::Bool(true)))
                        && self.first_in_own_draw_step(p))
                    || (r.filter(super::past_events::FIRST_THIS_TURN).is_some()
                        && self.drew_beyond_step(p))
                {
                    return false;
                }
                if matches!(r.ability.replace_with.as_slice(), [ReplacementOp::Skip]) {
                    return true;
                }
                if let Some(Field::Int(n)) = r.field("dredge") {
                    return *n > 0 && usize::try_from(*n).is_ok_and(|n| library.len() >= n);
                }
                if let [ReplacementOp::Instead { instructions }] = r.ability.replace_with.as_slice()
                {
                    return instructions.iter().all(super::instructions::supported);
                }
                matches!(r.field("drawSelection"), Some(Field::Name(v)) if v == "LAND_OR_NONLAND")
            })
            .collect();
        while let Some((rule, accepted)) =
            select(self, c, p, &GameEvent::Draw { player: p }, pool.clone())?
        {
            if !accepted {
                pool.retain(|r| !std::ptr::eq(*r, rule));
                continue;
            }
            if let Some((_, made)) = resolved.iter().find(|(r, _)| std::ptr::eq(r, rule)) {
                // "The next time" is used up before anything of the new event happens.
                if made.once {
                    self.expire_flow_with(None, vec![made.origin])?;
                }
                if let [ReplacementOp::Instead { instructions }] =
                    rule.ability.replace_with.as_slice()
                {
                    let id = &rule.ability.base.ability_id;
                    self.perform_replacement(c, made.ctx.clone(), id, instructions)?;
                }
                return Ok(Some(vec![]));
            }
            if matches!(rule.ability.replace_with.as_slice(), [ReplacementOp::Skip]) {
                return Ok(Some(vec![]));
            }
            // CR 121.6b, 614.11a. The whole replacement is completed before the next draw.
            if let [ReplacementOp::Instead { instructions }] = rule.ability.replace_with.as_slice()
            {
                let mut ctx = environment::context(rule.controller, rule.source);
                ctx.that_player = Some(p);
                if rule.filter(CYCLING_OF).is_some() {
                    let cycled = cycled.map(crate::interp::Referent::Object);
                    ctx.bindings
                        .insert("$cycled".into(), cycled.into_iter().collect());
                }
                let id = &rule.ability.base.ability_id;
                self.perform_replacement(c, ctx, id, instructions)?;
                return Ok(Some(vec![]));
            }
            let change = |object, to, cause| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause,
            };
            if let Some(Field::Int(n)) = rule.field("dredge") {
                let count = usize::try_from(*n).map_err(|e| failure(e.to_string()))?;
                let mill = library
                    .iter()
                    .take(count)
                    .map(|&id| change(id, ZoneKind::Graveyard, ZoneChangeCause::Mill))
                    .collect();
                self.emit(c, EventBatch::from_events(mill))?;
                return Ok(Some(vec![change(
                    rule.source,
                    ZoneKind::Hand,
                    ZoneChangeCause::Other,
                )]));
            }
            let land = text(
                c,
                p,
                rule.source,
                "CARD_TYPE",
                vec!["LAND".into(), "NONLAND".into()],
            )? == "LAND";
            let mut result = vec![];
            for id in library {
                self.show_action_object(id)?;
                self.play.hooks.revealed_draws.insert(id);
                if self
                    .face(id)
                    .is_some_and(|f| play::has_type(f, "Land") == land)
                {
                    result.push(change(id, ZoneKind::Hand, ZoneChangeCause::Other));
                    break;
                }
                result.push(GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest {
                        position: Position::Bottom,
                        ..MoveRequest::new(ZoneKind::Library)
                    },
                    cause: ZoneChangeCause::Other,
                });
            }
            return Ok(Some(result));
        }
        Ok(None)
    }

    /// CR 111.2, 614.1. Tokens that are created under the control of another player instead.
    fn tokens_taken(&self, batch: EventBatch) -> EventBatch {
        let events = batch.events().iter().map(|event| {
            let GameEvent::CreateToken {
                owner,
                card,
                controller,
            } = event.event()
            else {
                return event.clone();
            };
            let Some(taker) = self.token_taker(controller.unwrap_or(*owner)) else {
                return event.clone();
            };
            let taken = GameEvent::CreateToken {
                owner: taker,
                card: *card,
                controller: Some(taker),
            };
            EventInstance::new(taken).with_applied(event.applied_effects().clone())
        });
        EventBatch::new(events.collect())
    }

    // CR 111.2, 614.5, 614.12. Unconditional multiplicative changes
    // commute. Determine the entire cohort on the pre-event board before
    // issuing identities. No token can multiply its simultaneous siblings.
    pub(super) fn multiply_tokens(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
        fixed: &mut BTreeMap<CardId, crate::permanent::AttachTarget>,
    ) -> Result<EventBatch, Interrupt> {
        use crate::choice::{WorkLimit, WorkLimitKind};
        if !batch
            .events()
            .iter()
            .any(|e| matches!(e.event(), GameEvent::CreateToken { .. }))
        {
            return Ok(batch);
        }
        let batch = self.tokens_taken(batch);
        let rules=self.rules_for(EventKind::TokenCreated).into_iter().filter(|rule|{
            self.rule_condition_holds(rule) && (
                (rule.token_template() && valid_extra_tokens(&rule.ability))
                || (rule.ability.optional!=Some(true)
                    && matches!(rule.ability.replace_with.as_slice(),[ReplacementOp::ModifyEvent{set}] if set.len()==1)
                    && rule.ability.matcher.filters.iter().flatten().all(|(key,v)|matches!((key.as_str(),v),("creature"|"effect",Field::Bool(true)))))
            )
        }).collect::<Vec<_>>();
        if rules.is_empty() {
            return Ok(batch);
        }
        let (batch, counts) = if rules.iter().any(Rule::token_template) {
            self.extra_cohort(choices, batch, &rules)?
        } else {
            let mut counts = Vec::with_capacity(batch.len());
            let mut total = 0u64;
            let limit = crate::effects::MAX_REPEATED_EVENTS as u64;
            for event in batch.events() {
                let mut count = 1u64;
                if let GameEvent::CreateToken {
                    owner,
                    card,
                    controller,
                } = event.event()
                {
                    for rule in &rules {
                        if !rule.matches_player(self, controller.unwrap_or(*owner))
                        // CR 614.16 also covers tokens generated by an
                        // earlier replacement of a non-effect event.
                        || (rule.filter("effect").is_some()
                            && self.play.hooks.current.is_none()
                            && event.applied_effects().is_empty())
                        {
                            continue;
                        }
                        if rule.filter("creature").is_some() {
                            let back = self
                                .play
                                .hooks
                                .token_copies
                                .get(card)
                                .is_some_and(|(_, back)| *back);
                            let Some(face) = self
                                .defs
                                .get(card)
                                .and_then(|def| def.faces.get(usize::from(back)))
                            else {
                                return Err(unsupported("missing token definition"));
                            };
                            if !face.card_types.iter().any(|kind| kind == "Creature") {
                                continue;
                            }
                        }
                        if let Some(Field::Int(n)) = rule.field("multiply")
                            && *n > 1
                        {
                            count = count.saturating_mul(*n as u64);
                        }
                    }
                    total = total.saturating_add(count);
                    if total > limit {
                        return Err(WorkLimit::new(WorkLimitKind::TokenCount, total, limit)
                            .of_instruction("CREATE_TOKEN")
                            .into());
                    }
                }
                counts.push(count);
            }
            (batch, counts)
        };
        if counts.iter().all(|&n| n == 1) {
            return Ok(batch);
        }
        let total = batch
            .events()
            .iter()
            .zip(&counts)
            .filter(|(ev, _)| matches!(ev.event(), GameEvent::CreateToken { .. }))
            .map(|(_, n)| *n as usize)
            .sum();
        self.check_objects(total)?;
        let mut expanded = Vec::new();
        for (event, n) in batch.events().iter().zip(counts) {
            expanded.push(event.clone());
            let GameEvent::CreateToken {
                owner,
                card,
                controller,
            } = event.event()
            else {
                continue;
            };
            for _ in 1..n {
                let def = self
                    .defs
                    .get(card)
                    .cloned()
                    .ok_or_else(|| unsupported("missing token definition"))?;
                let new = self.issue_token(def)?;
                if let Some(values) = self.play.hooks.token_copies.get(card).cloned() {
                    self.play.hooks.token_copies.insert(new, values);
                }
                if self.events.markers().is_double_faced_copy(*card) {
                    self.events.markers_mut().mark_double_faced_copy(new);
                }
                if let Some(target) = fixed.get(card).copied() {
                    fixed.insert(new, target);
                }
                expanded.push(
                    EventInstance::new(GameEvent::CreateToken {
                        owner: *owner,
                        card: new,
                        controller: *controller,
                    })
                    .with_applied(event.applied_effects().clone()),
                );
            }
        }
        Ok(EventBatch::new(expanded))
    }

    // CR 119.9, 120.3a, 120.3f, 614.5, 616.1. Compile only while a change of life is
    // pending. The same bus orders replacement choices for direct changes, for those of damage
    // and for the one gain per lifelink source in a simultaneous damage batch.
    //
    // The loss that damage causes isn't an event of its own on the bus: the executor asks
    // `loss_from_damage` for it.
    pub(super) fn life_effects(
        &self,
        batch: &EventBatch,
        registry: &mut crate::replacement::ReplacementRegistry,
    ) -> Result<Vec<fineprint_base::ids::EffectId>, Interrupt> {
        use crate::replacement::{
            Action, BusEventKind, EventMatcher, Modification, ReplacementEffect,
        };
        use fineprint_base::ids::EffectId;
        let mut ids = Vec::new();
        let mut next = u64::MAX;
        let mut turned: Vec<Rule> = vec![];
        for kind in [EventKind::LifeGained, EventKind::LifeLost] {
            let gained = kind == EventKind::LifeGained;
            let mut players = batch
                .events()
                .iter()
                .filter_map(|e| match e.event() {
                    GameEvent::LifeChange { player, delta }
                        if *delta != 0 && (*delta > 0) == gained =>
                    {
                        Some(*player)
                    }
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            // CR 616.1. A gain that became a loss is changed like any other loss.
            if !gained && !turned.is_empty() {
                players.extend(batch.events().iter().filter_map(|e| match e.event() {
                    GameEvent::LifeChange { player, delta }
                        if *delta > 0 && turned.iter().any(|r| r.matches_player(self, *player)) =>
                    {
                        Some(*player)
                    }
                    _ => None,
                }));
            }
            if players.is_empty() {
                continue;
            }
            for (rule, change) in self.life_adjustments(kind) {
                if gained && change == crate::replacement::AmountOp::Mul(-1) {
                    turned.push(rule.clone());
                }
                for &player in &players {
                    if !rule.matches_player(self, player) {
                        continue;
                    }
                    // CR 119.9, 608.2h. Only what a resolving spell or ability of the player does.
                    let own = (self.play.hooks.current.as_ref())
                        .is_some_and(|ctx| ctx.controller == player);
                    if rule.filter("byController").is_some() && !own {
                        continue;
                    }
                    while registry.get(EffectId::new(next)).is_some() {
                        next = next
                            .checked_sub(1)
                            .ok_or_else(|| failure("life adjustment ids exhausted".into()))?;
                    }
                    let id = EffectId::new(next);
                    let matcher = EventMatcher {
                        affected_player: Some(player),
                        ..EventMatcher::new(BusEventKind::LifeChange)
                    };
                    let effect = ReplacementEffect::new(
                        id,
                        matcher,
                        Action::Modify(Modification::Amount(change)),
                    )
                    .with_source(rule.source)
                    .with_description(rule.ability.base.ability_id.clone());
                    registry.add(effect).map_err(|e| failure(e.to_string()))?;
                    if gained {
                        registry.gain_only.insert(id);
                    } else {
                        registry.loss_only.insert(id);
                    }
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    }

    /// The changes that apply to gains (`LifeGained`) or losses (`LifeLost`) of life now.
    fn life_adjustments(&self, kind: EventKind) -> Vec<(Rule, crate::replacement::AmountOp)> {
        use crate::replacement::AmountOp;
        let mut found = Vec::new();
        for rule in self.rules_for(kind) {
            if rule.ability.optional == Some(true)
                || !self.rule_condition_holds(&rule)
                || rule
                    .ability
                    .matcher
                    .filters
                    .as_ref()
                    .is_some_and(|m| !unread::life_filters(kind, m))
            {
                continue;
            }
            let [ReplacementOp::ModifyEvent { set }] = rule.ability.replace_with.as_slice() else {
                continue;
            };
            if set.len() != 1 {
                continue;
            }
            let change = match set
                .first_key_value()
                .map(|(key, value)| (key.as_str(), value))
            {
                Some(("add", Field::Int(n))) => AmountOp::Add(*n),
                Some(("multiply", Field::Int(n)))
                    if *n >= 0 || (*n == -1 && kind == EventKind::LifeGained) =>
                {
                    AmountOp::Mul(*n)
                }
                Some(("amount", Field::Int(n))) if *n >= 0 => AmountOp::Set(*n),
                _ => continue,
            };
            found.push((rule, change));
        }
        found
    }

    /// CR 120.3a, 616.1. The life that `amount` damage costs `player`. The player would choose
    /// the order with the smallest loss: multiplied before anything is added.
    pub(super) fn loss_from_damage(&self, player: PlayerId, amount: i64) -> i64 {
        use crate::replacement::AmountOp;
        // CR 101.2, 120.3a. "Damage doesn't cause you to lose life."
        if self.life_rule(player, super::rules::NO_LOSS_FROM_DAMAGE) {
            return 0;
        }
        let mut changes: Vec<_> = self
            .life_adjustments(EventKind::LifeLost)
            .into_iter()
            .filter(|(rule, _)| rule.matches_player(self, player))
            .map(|(_, change)| change)
            .collect();
        changes.sort_by_key(|change| match change {
            AmountOp::Mul(_) => 0,
            AmountOp::Add(_) => 1,
            AmountOp::Set(_) | AmountOp::Half(_) => 2,
        });
        changes
            .into_iter()
            .fold(amount, |lost, change| change.apply(lost))
    }

    /// CR 614.12. Whether `rule` can't change the counters that a permanent is entering with: it is
    /// from that permanent, without being about it alone, or from one that enters together with it.
    /// The batches of an entry stay unobserved until it is complete.
    fn enters_now(&self, rule: &Rule) -> bool {
        use crate::events::Outcome;
        self.play.hooks.assembling_entry
            && !rule.self_only()
            && !rule.of_effect()
            && self
                .events
                .log()
                .batches_since(self.play.cursor as u64)
                .into_iter()
                .flat_map(|b| &b.events)
                .any(|e| match e.outcome {
                    Outcome::ZoneChange(m) => {
                        m.to == ZoneId::Battlefield && m.old != m.new && m.new == rule.source
                    }
                    Outcome::TokenCreated { object } => object == rule.source,
                    _ => false,
                })
    }

    // CR 616.1. An optional multiplier can be declined. A zero multiplier
    // leaves no counters to replace. Consume each offer only for this event.
    fn replace_counters(
        &mut self,
        c: &mut ChoiceContext<'_>,
        target: CounterTarget,
        kind: &str,
        amount: &mut i64,
        later: &mut Vec<AfterMove>,
    ) -> Result<(), Interrupt> {
        let rules = self.rules_for(EventKind::CountersPut);
        let mut pool: Vec<_> = rules
            .iter()
            .filter(|r| {
                (matches!(r.field("multiply"),Some(Field::Int(n)) if *n>=0)
                    || matches!(r.field("divide"), Some(Field::Int(2..)))
                    || matches!(r.field("add"), Some(Field::Int(_)))
                    || matches!(r.field("amount"), Some(Field::Int(0..))))
                    && self.rule_condition_holds(r)
                    && !self.enters_now(r)
                    // CR 614.16. Entry counters come from a replacement effect. Costs, combat
                    // damage and turn-based actions aren't effects.
                    && (r.filter("effect").is_none()
                        || !self.play.hooks.counter_cost
                            && (self.play.hooks.counter_actor.is_some()
                                || self.play.hooks.current.is_some()))
                    && r.filter("keyword").is_none_or(|field| {
                        matches!(field, Field::Name(word)
                            if self.resolving_keyword().is_some_and(|k| k == *word))
                    })
                    && r.filter("byPlayer").is_none_or(|field| match field {
                        Field::Any => true,
                        Field::Predicate(test) => self.play.hooks.counter_actor.is_some_and(|p| {
                            let ctx = self.linked_context(r.controller, r.source);
                            crate::interp::eval_predicate_player(self, &ctx, test, p)
                                .unwrap_or(false)
                        }),
                        _ => false,
                    })
                    && match target {
                        CounterTarget::Object(id) => r.matches(self, id),
                        CounterTarget::Player(p) => r.matches_player(self, p),
                    }
                    && r.filter("kind").is_none_or(|f| {
                        matches!(f, Field::Any) || matches!(f,Field::Name(name) if name==kind)
                    })
            })
            .collect();
        if pool.is_empty() {
            return Ok(());
        }
        let player = match target {
            CounterTarget::Player(p) => p,
            CounterTarget::Object(id) => {
                let Some(record) = self.zones.object(id) else {
                    return Ok(());
                };
                self.combat_object(id)
                    .and_then(|o| o.controller)
                    .unwrap_or(record.owner)
            }
        };
        while *amount > 0 {
            let event = GameEvent::AddCounters {
                target,
                kind: kind.into(),
                amount: *amount,
            };
            let Some((rule, accepted)) = select(self, c, player, &event, pool.clone())? else {
                break;
            };
            pool.retain(|r| !std::ptr::eq(*r, rule));
            if accepted {
                // CR 107.1a. Rounded down.
                if let Some(Field::Int(by @ 2..)) = rule.field("divide") {
                    *amount /= by;
                    continue;
                }
                // CR 614.1a. "They get one of those counters instead, and …"
                if let Some(Field::Int(fixed)) = rule.field("amount") {
                    *amount = *fixed;
                    if counted_and_more(&rule.ability).is_some() {
                        let done = CountFollowup {
                            rule: Rule::clone(rule),
                            player,
                        };
                        later.push(AfterMove::Count(Box::new(done)));
                    }
                    continue;
                }
                let next = match (rule.field("multiply"), rule.field("add")) {
                    (Some(Field::Int(n)), None) => amount.checked_mul(*n),
                    (None, Some(Field::Int(n))) => amount.checked_add(*n),
                    _ => return Err(unsupported("counter amount modification")),
                };
                *amount = next
                    .unwrap_or_else(|| {
                        self.report_number();
                        i64::MAX
                    })
                    .max(0);
            }
        }
        Ok(())
    }

    // CR 614.6 and CR 616.1. Rewrite proposed events before the common
    // prevention and replacement bus snapshots simultaneous departures.
    pub(super) fn apply_live_replacements(
        &mut self,
        c: &mut ChoiceContext<'_>,
        batch: EventBatch,
        entries: &mut Vec<(CardId, Entry)>,
        refused: &mut BTreeMap<ObjectId, ZoneKind>,
        shuffles: &mut Vec<AfterMove>,
    ) -> Result<EventBatch, Interrupt> {
        // Prevent this attribution from leaking to payments or moves
        // made by replacements during this batch.
        let discard_by = self.play.hooks.discard_actor.take();
        // CR 101.3, 400.7. What happens instead of one event can move the object of another
        // event of this batch, whose own move then can't be carried out.
        let live: BTreeMap<ObjectId, CardId> = batch
            .events()
            .iter()
            .filter_map(|e| match e.event() {
                GameEvent::ZoneChange { object, .. } => Some(*object),
                _ => None,
            })
            .filter_map(|id| self.zones.object(id).map(|o| (id, o.card)))
            .collect();
        let gone = |w: &World, e: &GameEvent| {
            matches!(e, GameEvent::ZoneChange { object, .. }
                if live.contains_key(object) && w.zones.object(*object).is_none())
        };
        let mut events = Vec::new();
        let mut shared = SharedRules::default();
        for (position, instance) in batch.events().iter().enumerate() {
            // Only the judging of a move keeps track of what it changes.
            if !matches!(instance.event(), GameEvent::ZoneChange { .. }) {
                shared.forget();
            }
            if gone(self, instance.event()) || !self.permits_counter_event(instance.event()) {
                continue;
            }
            let proposed = match instance.event() {
                GameEvent::Draw { player } if self.draw_prohibited(*player) => continue,
                GameEvent::LifeChange { player, delta }
                    if self.life_prohibited(*player, *delta) =>
                {
                    continue;
                }
                // CR 614.6, 119.9. Something else happens instead of the gain.
                GameEvent::LifeChange { player, delta }
                    if *delta > 0
                        && (self.replace_action(
                            c,
                            EventKind::LifeGained,
                            (None, *player),
                            Some(*delta),
                        )?)
                        .is_none() =>
                {
                    continue;
                }
                GameEvent::Draw { player } => self
                    .replace_draw(*player, c)?
                    .unwrap_or_else(|| vec![instance.event().clone()]),
                other => vec![other.clone()],
            };
            for mut e in proposed {
                let saved = shared.destruction_replaced(self, batch.events(), position)?;
                match &mut e {
                    // CR 616.1g, 701.8a. The move is contained in the destruction, which the bus
                    // replaces, so nothing applies to the move.
                    GameEvent::ZoneChange { .. } if saved => {}
                    GameEvent::ZoneChange {
                        object,
                        request,
                        cause,
                    } => {
                        let mut changes = MoveChanges {
                            by: discard_by,
                            counters: None,
                            shuffles,
                            shared: &mut shared,
                        };
                        let Some(updated) =
                            self.redirect(c, *object, *request, *cause, refused, &mut changes)?
                        else {
                            continue;
                        };
                        *request = updated;
                        // CR 903.9b. The parts of a merged leader; an entry is planned with its
                        // own costs and choices.
                        if request.to == ZoneKind::Battlefield || self.is_leader(*object) {
                            changes.shared.forget();
                        }
                        self.component_returns(c, *object, request.to)?;
                        if request.to == ZoneKind::Battlefield
                            && let Some(record) = self.zones.object(*object).copied()
                            && record.zone != ZoneId::Battlefield
                        {
                            let controller = request.controller.unwrap_or(record.owner);
                            let several = live.len() > 1 || changes.counters.is_some();
                            let plan = self.plan_entry_excluding(
                                c,
                                *object,
                                controller,
                                several.then_some(&live),
                                changes.counters,
                                request.face_down.then(|| "DEFAULT".into()),
                            )?;
                            if plan.unpaid {
                                // CR 614.6. No entry, including any of its earlier
                                // changes, occurs. Recheck the new destination.
                                if record.zone.kind() == ZoneKind::Graveyard {
                                    continue;
                                }
                                *cause = ZoneChangeCause::Other;
                                let Some(next) = self.redirect(
                                    c,
                                    *object,
                                    MoveRequest::new(ZoneKind::Graveyard),
                                    *cause,
                                    refused,
                                    &mut MoveChanges {
                                        by: None,
                                        counters: None,
                                        shuffles,
                                        shared: &mut shared,
                                    },
                                )?
                                else {
                                    continue;
                                };
                                *request = next;
                            } else {
                                request.controller = plan.controller.or(request.controller);
                                entries.push((record.card, plan));
                            }
                        }
                    }
                    GameEvent::AddCounters {
                        target,
                        amount,
                        kind,
                    } => {
                        self.replace_counters(c, *target, kind, amount, shuffles)?;
                        if *amount == 0 {
                            continue;
                        }
                    }
                    _ => {}
                }
                if self.game.player_count() == 2 || self.effect_in_scope(&e) {
                    events.push(
                        EventInstance::new(e).with_applied(instance.applied_effects().clone()),
                    );
                }
            }
        }
        events.retain(|e: &EventInstance| !gone(self, e.event()));
        // The entry planned for such an object must not complete another entry of its card.
        for (&id, card) in &live {
            if self.zones.object(id).is_none() {
                entries.retain(|(planned, _)| planned != card);
            }
        }
        Ok(EventBatch::new(events))
    }

    // CR 702.38a, CR 702.82a. Resolve the choice against this entrant's
    // proposed controller. Only actual sacrifices count toward devour.
    // CR 614.12. `view` is the projection the entry is planned in and the id of the entrant there:
    // the entrant is read as it would exist on the battlefield. The candidates are live, except for
    // a created `token`: nothing that enters or leaves together with it can be chosen (CR 614.13a).
    #[allow(clippy::too_many_arguments)]
    fn entry_choice(
        &mut self,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        controller: PlayerId,
        choice: &fineprint_dsl::choice::ChoiceSpec,
        (sacrifice, kin): (bool, bool),
        token: bool,
        view: (&World, ObjectId),
    ) -> Result<i64, Interrupt> {
        use crate::interp::InterpEnv;
        let Some(fineprint_dsl::choice::ChoiceCandidates::Selector(selector)) = &choice.candidates
        else {
            return Err(unsupported("missing entry choice selector"));
        };
        let ctx = self.linked_context(controller, object);
        let (after, shown) = view;
        let (world, entrant) = if token { view } else { (&*self, object) };
        let seen = world.linked_context(controller, entrant);
        let mut candidates = crate::interp::select_objects(world, &seen, selector)
            .map_err(|e| broken(format!("entry candidates: {e:?}")))?
            .items;
        if token {
            let card = |w: &World, id| w.zones.object(id).map(|o| o.card);
            candidates.retain(|&id| id != entrant && card(self, id) == card(world, id));
        }
        // CR 702.38a. Only this keyword asks for a creature type in common.
        if kin {
            let entrant = after
                .object(shown)
                .ok_or_else(|| failure("missing entrant".into()))?;
            candidates.retain(|id| {
                world.object(*id).is_some_and(|candidate| {
                    self.vocabulary.subtypes_of("Creature").any(|ty| {
                        entrant.characteristics.subtypes.contains(ty)
                            && candidate.characteristics.subtypes.contains(ty)
                    })
                })
            });
        }
        let selected = crate::effects::choose_objects(
            self,
            c,
            &ctx,
            crate::effects::ObjectChoice {
                spec: Some(choice),
                default_chooser: controller,
                candidates,
                min: 0,
                max: usize::MAX,
                cr: if sacrifice {
                    "CR 702.82a"
                } else {
                    "CR 702.38a"
                },
            },
        )?;
        if sacrifice && !selected.is_empty() {
            self.emit(
                c,
                EventBatch::from_events(
                    selected
                        .iter()
                        .map(|&object| GameEvent::ZoneChange {
                            object,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause: ZoneChangeCause::Sacrifice,
                        })
                        .collect(),
                ),
            )?;
            return Ok(selected
                .iter()
                .filter(|id| self.zones.object(**id).is_none())
                .count() as i64);
        }
        for &id in &selected {
            self.show_action_object(id)?;
        }
        Ok(selected.len() as i64)
    }

    /// CR 111.7, 614.12. A token whose own replacement exiles it instead of letting it enter never
    /// reaches the battlefield, and it ceases to exist in exile. No mana was spent on a token.
    fn without_self_exiled_tokens(&self, batch: EventBatch) -> EventBatch {
        let unpaid = serde_json::json!({"pred":"COMPARE","cmp":"EQ",
            "lhs":{"HISTORY":{"MANA_SPENT_TO_CAST":{"ref":"SELF"}}},"rhs":{"LITERAL":0}});
        let exiled = |ability: &AbilityAST| {
            let AbilityAST::Replacement(a) = ability else {
                return false;
            };
            let field = |fields: &BTreeMap<String, Field>,
                         key: &str,
                         zone: fineprint_dsl::expr::Zone| matches!(fields.get(key), Some(Field::Zone(z)) if *z == zone);
            a.matcher.event == EventKind::ZoneChange
                && a.optional != Some(true)
                && matches!(
                    a.matcher.affected,
                    EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
                )
                && (a.matcher.filters.as_ref()).is_some_and(|f| {
                    f.len() == 1 && field(f, "to", fineprint_dsl::expr::Zone::Battlefield)
                })
                && matches!(a.replace_with.as_slice(),
                    [ReplacementOp::ModifyEvent { set }] if field(set, "to", fineprint_dsl::expr::Zone::Exile))
                && (a.base.condition.as_ref())
                    .is_none_or(|c| serde_json::to_value(c).is_ok_and(|c| c == unpaid))
        };
        let enters = |event: &EventInstance| {
            let GameEvent::CreateToken { card, .. } = event.event() else {
                return true;
            };
            let copy = self.play.hooks.token_copies.get(card);
            let back = usize::from(copy.is_some_and(|(_, back)| *back));
            let face = self.defs.get(card).and_then(|d| d.faces.get(back));
            !face.is_some_and(|f| f.abilities.iter().any(exiled))
        };
        if batch.events().iter().all(enters) {
            return batch;
        }
        let kept = batch.events().iter().filter(|e| enters(e)).cloned();
        EventBatch::new(kept.collect())
    }

    // CR 111.5, 614.13a, 616.1g. A copied payment on a token's
    // face must be paid before publication of its creation. Each extra
    // token made by a multiplier makes a separate choice.
    pub(super) fn token_entry_prices(
        &mut self,
        c: &mut ChoiceContext<'_>,
        batch: EventBatch,
    ) -> Result<EventBatch, Interrupt> {
        let batch = self.without_self_exiled_tokens(batch);
        let mut prices = BTreeMap::new();
        for event in batch.events() {
            let GameEvent::CreateToken {
                card,
                owner,
                controller,
            } = event.event()
            else {
                continue;
            };
            let back = self
                .play
                .hooks
                .token_copies
                .get(card)
                .is_some_and(|(_, back)| *back);
            let Some(face) = self
                .defs
                .get(card)
                .and_then(|d| d.faces.get(usize::from(back)))
            else {
                continue;
            };
            for ability in &face.abilities {
                if let AbilityAST::Replacement(a) = ability
                    && a.matcher.event == EventKind::Enters
                    && matches!(
                        a.matcher.affected,
                        EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
                    )
                    && let [ReplacementOp::ModifyEvent { set }] = a.replace_with.as_slice()
                    && set.contains_key("entryPayment")
                    && prices
                        .insert(*card, (controller.unwrap_or(*owner), set.clone()))
                        .is_some()
                {
                    return Err(unsupported("multiple token entry payments"));
                }
            }
        }
        if prices.is_empty() {
            return Ok(batch);
        }
        let moving = batch
            .events()
            .iter()
            .filter_map(|e| match e.event() {
                GameEvent::ZoneChange { object, .. } => {
                    Some((*object, self.zones.object(*object)?.card))
                }
                _ => None,
            })
            .collect();
        let mut events = Vec::new();
        for event in batch.events() {
            if let GameEvent::CreateToken { card, .. } = event.event()
                && let Some((payer, fields)) = prices.get(card)
            {
                let copies = std::mem::take(&mut self.play.hooks.token_copies);
                let result = self.pay_entry_price(c, *payer, None, fields, Some(&moving));
                self.play.hooks.token_copies = copies;
                if !result? {
                    self.play.hooks.token_copies.remove(card);
                    continue;
                }
            }
            events.push(event.clone());
        }
        Ok(EventBatch::new(events))
    }

    /// How many objects an entry price takes: a number, or `"X"` for the X of the spell that
    /// becomes `object`, which is 0 without such a spell (CR 107.3m).
    fn entry_price_count(&self, object: Option<ObjectId>, number: &Field) -> Option<usize> {
        match number {
            Field::Int(n) => usize::try_from(*n).ok().filter(|&n| n > 0), // guard-allow: card-branch (a number)
            Field::Name(name) if name == "X" => {
                let x = object
                    .and_then(|id| self.memories.get(id))
                    .and_then(|m| m.spell_history())
                    .and_then(|h| h.x_value);
                usize::try_from(x.unwrap_or(0)).ok()
            }
            _ => None,
        }
    }

    // CR 118.12, 614.12a, 614.13a. Determine all eligible objects
    // before asking. Never sacrifice a partial group or choose a card
    // that is changing zones in the simultaneous batch.
    fn pay_entry_price(
        &mut self,
        c: &mut ChoiceContext<'_>,
        controller: PlayerId,
        object: Option<ObjectId>,
        fields: &BTreeMap<String, Field>,
        moving: Option<&BTreeMap<ObjectId, CardId>>,
    ) -> Result<bool, Interrupt> {
        use crate::casting::{CostAction, CostHost};
        use fineprint_dsl::{
            choice::{ChoiceKind, ChoiceSpec},
            expr::{PlayerSelectorAST, SelectorFilter, Zone},
        };
        let (
            Some(Field::Name(action)),
            Some(number),
            Some(Field::Predicate(test)),
            Some(Field::Bool(optional)),
        ) = (
            fields.get("entryPayment"),
            fields.get("paymentCount"),
            fields.get("paymentFilter"),
            fields.get("mayDecline"),
        )
        else {
            return Err(unsupported("invalid entry price"));
        };
        let count = self
            .entry_price_count(object, number)
            .ok_or_else(|| unsupported("invalid entry price count"))?;
        if entry_price_counters(fields).is_none() {
            return Err(unsupported("invalid entry price counters"));
        }
        let (action, zone) = match action.as_str() {
            "EXILE_FROM_GRAVEYARD" => {
                let zone = Zone::Graveyard;
                (CostAction::Exile { zone }, zone)
            }
            "SACRIFICE" => (CostAction::Sacrifice, Zone::Battlefield),
            "DISCARD" => (CostAction::Discard { random: false }, Zone::Hand),
            _ => return Err(unsupported("unknown entry payment")),
        };
        if count == 0 {
            return Ok(true);
        }
        let selector = ObjectSelectorAST::Filter(SelectorFilter {
            zones: Some(vec![zone]),
            count: None,
            ordering: None,
            predicate: Some(Box::new(test.clone())),
        });
        let mut ctx = crate::interp::EvalContext::new(controller);
        ctx.source = object;
        // A proposed token has no object id yet. Its filter is independent
        // of SELF and no synthetic identity may appear on the request.
        let source = object.unwrap_or(ObjectId::new(0));
        let mut candidates = self.eligible(controller, source, &action, Some(&selector));
        candidates
            .retain(|id| Some(*id) != object && moving.is_none_or(|batch| !batch.contains_key(id)));
        if candidates.len() < count {
            return Ok(false);
        }
        let mut spec = ChoiceSpec::new(
            PlayerSelectorAST::Ref(ReferenceAST::Controller),
            ChoiceKind::Objects,
        );
        let private = zone == Zone::Hand;
        if private {
            spec.hidden = Some(true);
        }
        if *optional && count > 1 {
            return Err(unsupported("entry price needs a single optional object"));
        }
        let objects = crate::effects::choose_objects(
            self,
            c,
            &ctx,
            crate::effects::ObjectChoice {
                spec: Some(&spec),
                default_chooser: controller,
                candidates,
                min: if *optional { 0 } else { count },
                max: count,
                cr: "CR 614.13a",
            },
        )?;
        if objects.len() != count {
            return Ok(false);
        }
        Ok(self
            .apply_with_replacements(controller, source, &action, &objects, Some(c))?
            .is_ok())
    }

    // CR 614.12, 701.20. Eligibility is private. Only the selected
    // card is revealed. The entering card is already being played.
    fn reveal_on_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        controller: PlayerId,
        object: ObjectId,
        filter: &fineprint_dsl::expr::PredicateAST,
        behold: bool,
    ) -> Result<bool, Interrupt> {
        use crate::interp::InterpEnv;
        use fineprint_dsl::{
            choice::{ChoiceKind, ChoiceSpec},
            expr::PlayerSelectorAST,
        };
        let ctx = self.linked_context(controller, object);
        let mut candidates = Vec::new();
        let mut offered = self.zones.contents(ZoneId::Hand(controller));
        // To behold is to choose a permanent one controls or to reveal a card from one's hand.
        if behold {
            offered.extend(self.permanents.ids().into_iter().filter(|&id| {
                self.live_controller(id) == Some(controller)
                    && self
                        .permanents
                        .get(id)
                        .is_some_and(|o| !o.status().phased_out)
            }));
        }
        for id in offered {
            if id == object {
                continue;
            }
            let card = self
                .object(id)
                .ok_or_else(|| failure("missing reveal candidate".into()))?;
            if crate::interp::eval_predicate_object(self, &ctx, filter, &card)
                .map_err(|e| broken(format!("entry reveal: {e:?}")))?
            {
                candidates.push(id);
            }
        }
        let mut spec = ChoiceSpec::new(
            PlayerSelectorAST::Ref(ReferenceAST::Controller),
            ChoiceKind::Objects,
        );
        spec.hidden = Some(true);
        let selected = crate::effects::choose_objects(
            self,
            c,
            &ctx,
            crate::effects::ObjectChoice {
                spec: Some(&spec),
                default_chooser: controller,
                candidates,
                min: 0,
                max: 1,
                cr: "CR 614.12",
            },
        )?;
        let Some(&id) = selected.first() else {
            return Ok(false);
        };
        if self.permanents.get(id).is_none() {
            self.show_action_object(id)?;
        }
        Ok(true)
    }

    /// Whether `controller` controls a permanent other than `object` that `filter` fits.
    fn controls_matching(
        &self,
        controller: PlayerId,
        object: ObjectId,
        filter: &fineprint_dsl::expr::PredicateAST,
    ) -> Result<bool, Interrupt> {
        let ctx = self.linked_context(controller, object);
        for id in self.permanents.ids() {
            if id == object || self.live_controller(id) != Some(controller) {
                continue;
            }
            if let Some(view) = crate::interp::InterpEnv::object(self, id)
                && crate::interp::eval_predicate_object(self, &ctx, filter, &view)
                    .map_err(|e| broken(format!("entry reveal: {e:?}")))?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    // CR 614.12. These values refer to the pre-move world, not the
    // prospective permanent after it and its batch have already entered.
    fn entry_match_count(
        &self,
        controller: PlayerId,
        object: ObjectId,
        zone: fineprint_dsl::expr::Zone,
        filter: &fineprint_dsl::expr::PredicateAST,
        aggregate: (Option<&Field>, Option<&Field>, Option<&Field>),
    ) -> Result<i64, Interrupt> {
        use fineprint_dsl::expr::{AggregateAttr, AggregateOp, ValueExpressionAST};
        let selector = ObjectSelectorAST::Filter(fineprint_dsl::expr::SelectorFilter {
            zones: Some(vec![zone]),
            count: None,
            ordering: None,
            predicate: Some(Box::new(filter.clone())),
        });
        let ctx = self.linked_context(controller, object);
        let value = match aggregate {
            (None, None, None) => ValueExpressionAST::Count(Box::new(selector)),
            (Some(Field::Name(op)), Some(Field::Name(attr)), kind) => {
                ValueExpressionAST::Aggregate {
                    op: AggregateOp::from_wire(op)
                        .ok_or_else(|| unsupported("entry counter aggregate"))?,
                    attr: AggregateAttr::from_wire(attr)
                        .ok_or_else(|| unsupported("entry counter attribute"))?,
                    color: None,
                    counter_kind: match kind {
                        None => None,
                        Some(Field::Name(k)) if attr == "COUNTERS" && !k.trim().is_empty() => {
                            Some(k.clone())
                        }
                        _ => return Err(unsupported("entry counter source kind")),
                    },
                    selector: Box::new(selector),
                }
            }
            _ => return Err(unsupported("incomplete entry counter aggregate")),
        };
        crate::interp::eval_value(self, &ctx, &value)
            .map_err(|e| broken(format!("entry counter candidates: {e:?}")))
    }

    /// CR 614.12, 702.155b, 715.2d. `source` is the entrant in this projection, so its chapters are
    /// those of the face it enters with, of what it copies and of what other effects give it.
    pub(super) fn choose_chapter(
        &self,
        c: &mut ChoiceContext<'_>,
        source: ObjectId,
        p: PlayerId,
    ) -> Result<i64, Interrupt> {
        fn last(abilities: &[AbilityAST]) -> Option<i64> {
            let chapters = abilities.iter().filter_map(|a| match a {
                AbilityAST::Triggered(t) => super::sagas::chapter(t),
                _ => None,
            });
            chapters.max()
        }
        let view = crate::interp::InterpEnv::object(self, source)
            .ok_or_else(|| failure("missing entrant".into()))?;
        let last = match last(&view.characteristics.abilities) {
            Some(n) => n,
            // An effect took its abilities, so there is nothing to choose.
            None if self
                .face(source)
                .is_some_and(|f| last(&f.abilities).is_some()) =>
            {
                1
            }
            None => return Err(broken("missing chapter")),
        };
        if last == 1 {
            return Ok(1);
        }
        let default = ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Number(1),
        };
        let request = PendingChoiceRequest {
            request_id: c.next_request_id(),
            chooser: p,
            choice_type: default.choice_type(),
            reason: ChoiceReason {
                cr: "CR 702.155b".into(),
                source: Some(source),
            },
            min: 1,
            max: last as u64,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: default,
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: last as u64,
                rule: ValidatorRule::IntegerRange,
            }),
            payload: ChoicePayload::ChooseOptionOrValue {
                option_type: "NUMBER".into(),
                allowed: AllowedValues::Range,
            },
        };
        let response = c.ask(request.clone())?;
        request.validate(&response).map_err(failure)?;
        match response {
            ChoiceResponse::SubmitChoiceValue {
                value: ChoiceValue::Number(n),
            } => Ok(n),
            _ => Err(failure("expected chapter number".into())),
        }
    }

    /// How the card or spell `object` enters under `controller`, planned before it moves.
    pub(super) fn plan_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        controller: PlayerId,
    ) -> Result<Entry, Interrupt> {
        // CR 708.3. A spell cast face down enters face down.
        let profile = self.play.cost_layers.get(&object).map(|(mode, _)| mode);
        let down = profile.filter(|mode| matches!(mode.as_str(), "MORPH" | "DISGUISE"));
        let down = down.cloned();
        self.plan_entry_excluding(c, object, controller, None, None, down)
    }

    fn plan_entry_excluding(
        &mut self,
        c: &mut ChoiceContext<'_>,
        object: ObjectId,
        controller: PlayerId,
        moving: Option<&BTreeMap<ObjectId, CardId>>,
        discard_counters: Option<(String, i64)>,
        face_down: Option<String>,
    ) -> Result<Entry, Interrupt> {
        let mut rules = self.rules_for_entrant(EventKind::Enters, Some(object), false);
        // CR 708.2a. A face-down permanent has none of the abilities of its card.
        rules.retain(|r| face_down.is_none() || r.source != object);
        let mut entry = Planning::new(object, controller, rules, false);
        entry.plan.face_down = face_down;
        // CR 614.12. Start with the instructions of the moving effect.
        // Other entries produced while replacing this event remain separate.
        if let Some(seed) = &self.play.hooks.entering
            && seed.origins.contains(&object)
        {
            entry.plan.counters.clone_from(&seed.counters);
            entry.plan.tapped = seed.tapped;
            entry.plan.flipped = seed.flipped;
            entry
                .plan
                .creature_counters
                .clone_from(&seed.creature_counters);
            entry.plan.becomes.clone_from(&seed.becomes);
        }
        entry.plan.tapped |= self.play.stack_enters_tapped.contains(&object);
        // The spell or activated ability supplies the initial status.
        // Subsequent replacements can still make the entrant untapped.
        entry.plan.tapped |= self.play.sneak.get(&object).is_some_and(Option::is_some)
            || self.play.stack.last().is_some_and(|ability| {
                matches!(ability.kind, crate::resolve::EntryKind::Activated)
                    && ability.source == Some(object)
                    && self
                        .play
                        .sneak
                        .get(&ability.id)
                        .is_some_and(Option::is_some)
            });
        entry.plan.counters.extend(discard_counters);
        Ok(self
            .advance_entry(c, entry, None, Advance::Finish, moving)?
            .0
            .plan)
    }

    // CR 613.1f, 611.2a. An ability acquired on entry is a layer-six
    // effect, independent of its accompanying counters or copiable values.
    fn grant_entry_keyword(&mut self, id: ObjectId, keyword: &str) -> Result<(), Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, LayerModification};
        let controller = self
            .permanents
            .get(id)
            .ok_or_else(|| failure("missing entrant".into()))?
            .controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        self.game
            .register_effect(
                ContinuousEffect {
                    source: Some(id),
                    controller,
                    timestamp,
                    layer: fineprint_dsl::ability::Layer::L6,
                    is_cda: false,
                    origin: crate::layers::EffectOrigin::Resolved,
                    affected: Affected::Objects([id].into()),
                    modification: LayerModification::AddAbility(
                        crate::layers::keyword_counter_ability(keyword),
                    ),
                },
                None,
            )
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }

    /// Whether a static ability gives objects abilities that modify how they enter.
    fn gives_entry_rules(&self) -> bool {
        self.game
            .effects()
            .iter()
            .any(|(_, effect)| given_entry_ability(effect).is_some())
    }

    /// CR 614.12, 604.2. In the projection `self`, the entry replacements that static abilities
    /// give `entrant`, as rules of `object`. Each instance applies by itself.
    fn granted_entry_rules(
        &self,
        entrant: ObjectId,
        object: ObjectId,
        controller: PlayerId,
    ) -> Vec<Rule> {
        let Some(live) = Board::of(self).live_value(entrant) else {
            return vec![];
        };
        let has = |a: &AbilityAST| {
            let all = &live.characteristics.abilities;
            all.iter().filter(|b| *b == a).count()
        };
        // Those among them that are its own come first.
        let mut taken: Vec<(AbilityAST, usize)> = vec![];
        let own = self
            .face(entrant)
            .map_or(&[][..], |f| f.abilities.as_slice());
        let mut out = vec![];
        let mut given = BTreeMap::<u64, usize>::new();
        for (_, effect) in self.game.effects().iter() {
            let Some(ability) = given_entry_ability(effect) else {
                continue;
            };
            let source = effect.source.map_or(0, ObjectId::get);
            let n = *given.entry(source).and_modify(|n| *n += 1).or_default();
            let at = taken
                .iter()
                .position(|(a, _)| a == ability)
                .unwrap_or_else(|| {
                    let printed = own.iter().filter(|a| *a == ability).count();
                    taken.push((ability.clone(), printed));
                    taken.len() - 1
                });
            if taken[at].1 >= has(ability) {
                continue;
            }
            taken[at].1 += 1;
            for mut rule in own_entry_rules(object, controller, std::slice::from_ref(ability)) {
                let id = &rule.ability.base.ability_id;
                rule.ability.base.ability_id = format!("entry.given.{source}.{n}.{id}");
                // CR 702.136b. Each instance notes its own answer.
                for op in &mut rule.ability.replace_with {
                    if let ReplacementOp::ModifyEvent { set } = op
                        && let Some(Field::Name(key)) = set.get_mut("remember")
                    {
                        key.push_str(&format!(".{source}.{n}"));
                    }
                }
                out.push(rule);
            }
        }
        out
    }

    /// CR 614.12. The world as it would be with `object` on the battlefield under `controller`
    /// and `plan` applied so far, and the id of `object` there. The original residency remains
    /// intact for explicit "from" checks. A created token is projected into `base`.
    fn project_entry(
        &self,
        object: ObjectId,
        event: &GameEvent,
        controller: PlayerId,
        plan: &Entry,
        base: Option<&World>,
    ) -> Result<(World, ObjectId), Interrupt> {
        let record = self
            .zones
            .object(object)
            .ok_or_else(|| failure("missing entrant".into()))?;
        let card = record.card;
        let mut projected = base.unwrap_or(self).clone();
        let event = match base {
            Some(_) => GameEvent::CreateToken {
                owner: record.owner,
                card,
                controller: Some(controller),
            },
            None => event.clone(),
        };
        projected
            .with_context(|ctx| ctx.execute(EventInstance::new(event)))
            .map_err(|e| failure(e.to_string()))?;
        let entrant = projected
            .zones
            .object_of_card(card)
            .ok_or_else(|| failure("missing entry projection".into()))?;
        // CR 400.7a. What an effect did to the spell applies to the permanent it becomes.
        if base.is_none() && record.zone == ZoneId::Stack {
            projected
                .game
                .effects_mut()
                .spell_became_permanent(object, entrant);
        }
        if let Some(profile) = &plan.face_down {
            crate::effects::StateHost::set_face_down_profile(&mut projected, entrant, profile)?;
        } else if base.is_some() {
            projected.finish_token_copies()?;
        } else if self.play.back_faces.contains(&object) || self.play.play_back == Some(object) {
            projected.play.back_faces.insert(entrant);
            projected.show_back(entrant)?;
        }
        if let Some((melds, partner)) = self.play.melding
            && melds == object
        {
            projected.unite(entrant, partner)?;
        }
        if plan.transformed {
            projected
                .permanents
                .get_mut(entrant)
                .map_err(|e| failure(e.to_string()))?
                .transformed = true;
        }
        if plan.flipped {
            projected.enter_flipped(entrant)?;
        }
        if plan.tapped {
            projected
                .permanents
                .set_tapped(entrant, true)
                .map_err(|e| failure(e.to_string()))?;
        }
        if plan.begin_day
            && matches!(
                projected.play.day_night,
                None | Some(crate::designations::DayNight::Neither)
            )
        {
            projected.play.day_night = Some(crate::designations::DayNight::Day);
        }
        // CR 607.2d, 614.12. Its later replacements can depend on what was chosen for it.
        projected.keep(entrant, &plan.values);
        if plan.prepared {
            projected
                .permanents
                .set_designation(
                    entrant,
                    crate::layouts::PREPARED_DESIGNATION,
                    crate::state::DesignationValue::Flag,
                )
                .map_err(|e| failure(e.to_string()))?;
        }
        if let Some((_, values)) = &plan.copy {
            projected.install_entry_copy(entrant, values)?;
        }
        projected.install_entry_form(entrant, &plan.form)?;
        projected.install_entry_changes(entrant, &plan.becomes)?;
        // CR 613.7d. The static abilities of the entrant need its timestamp, as they will when it
        // has entered.
        for id in projected.permanents.ids() {
            if projected.game.timestamps().object_timestamp(id).is_none() {
                projected
                    .game
                    .stamp_object(id, crate::layers::StampReason::EntersZone)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        for name in &plan.grants {
            projected.grant_entry_keyword(entrant, name)?;
        }
        // What is left out is reported when the object enters, not for this projection.
        projected.game =
            crate::layers::statics::rebuild(&Board::of(&projected).static_inputs(), false)
                .map_err(failure)?
                .0;
        Ok((projected, entrant))
    }

    /// Whether an entrant with the printed `face` could gain a keyword with an entry replacement
    /// from an effect in this world or from a static ability of its own (CR 614.12).
    fn may_gain_entry_keyword(
        &self,
        face: Option<&fineprint_dsl::card::CardFaceDSL>,
        plan: &Entry,
    ) -> bool {
        use fineprint_dsl::ability::StaticEffect;
        let entry = |a: &AbilityAST| !entry_keyword_abilities(std::slice::from_ref(a)).is_empty();
        let copied = plan
            .copy
            .as_ref()
            .map(|(_, v)| &v.characteristics.abilities);
        self.game.effects().iter().any(|(_, e)| {
            matches!(&e.modification, crate::layers::LayerModification::AddAbility(a) if entry(a))
        }) || face
            .map(|f| &f.abilities)
            .into_iter()
            .chain(copied)
            .flatten()
            .filter_map(|a| match a {
                AbilityAST::Static(a) => Some(&a.effects),
                _ => None,
            })
            .flatten()
            .any(|e| {
                matches!(e, StaticEffect::Char(c) if c.modification.op == "ADD_KEYWORD"
                    && crate::layers::statics::granted_keyword(&c.modification.params)
                        .is_ok_and(|k| entry(&AbilityAST::Keyword(k))))
            })
    }

    /// CR 614.12. `rules` with the entry abilities of the entrant itself, whose source is
    /// `template`, as its characteristics in this projection have them: without those that an
    /// effect took away. `None` if that changes nothing.
    fn own_rules_as(
        &self,
        entrant: ObjectId,
        template: ObjectId,
        controller: PlayerId,
        plan: &Entry,
        rules: &[Rule],
    ) -> Option<Vec<Rule>> {
        if self.game.effects().is_empty() {
            return None;
        }
        let mut abilities = self.combat_object(entrant)?.characteristics.abilities;
        // CR 702.136b. Each granted instance works separately, but all have the same identifier.
        let mut seen = BTreeSet::new();
        for a in &mut abilities {
            if let AbilityAST::Keyword(k) = a {
                let id = k.base.ability_id.clone();
                let mut n = 1;
                while !seen.insert(k.base.ability_id.clone()) {
                    n += 1;
                    k.base.ability_id = format!("{id}.{n}");
                }
            }
        }
        let live = own_entry_rules(template, controller, &abilities);
        let has = |list: &[Rule], id: &str| list.iter().any(|r| r.ability.base.ability_id == id);
        // An ability that isn't among the base characteristics didn't go because of an effect.
        let base = match &plan.copy {
            Some(_) => None,
            None => {
                let base = Board::of(self).base(entrant)?.characteristics.abilities;
                Some(own_entry_rules(template, controller, &base))
            }
        };
        let injected = &self.play.injected_replacements;
        let lost = |r: &Rule| {
            let id = &r.ability.base.ability_id;
            if r.source != template
                || !r.self_only()
                || r.of_effect()
                || injected
                    .iter()
                    .any(|(s, _, a)| *s == r.source && *a == r.ability)
            {
                return false;
            }
            if id.starts_with(ENTRY_GRANT) {
                return !live.iter().any(|l| {
                    let mut a = l.ability.clone();
                    a.base.ability_id.clone_from(id);
                    a == r.ability
                });
            }
            !has(&live, id) && base.as_ref().is_none_or(|b| has(b, id))
        };
        let own: Vec<_> = rules.iter().filter(|r| !lost(r)).cloned().collect();
        (own.len() != rules.len()).then_some(own)
    }

    /// Whether a card that has moved since `mark` has the keyword ability `keyword` where it is now.
    fn moved_keyword_since(&self, mark: u64, keyword: &str) -> bool {
        let has = |entry: &crate::events::ExecutedEvent| {
            matches!(&entry.outcome, crate::events::Outcome::ZoneChange(m) if m.old != m.new
            && crate::interp::InterpEnv::object(self, m.new).is_some_and(|card| {
                card.characteristics.abilities.iter().any(|a| {
                    matches!(a, AbilityAST::Keyword(k) if k.keyword == keyword)
                })
            }))
        };
        for batch in self.events.log().batches_since(mark) {
            if batch.events.iter().any(has) {
                return true;
            }
        }
        false
    }

    /// How many objects changed zones, and how many counters were removed, since `mark`. Also the
    /// total power and toughness of what was sacrificed, as it last existed (CR 608.2h).
    fn tallied_since(&self, mark: u64, player: PlayerId) -> [i64; 5] {
        let (mut moved, mut removed, mut paid) = (0i64, 0i64, 0i64);
        let (mut power, mut toughness) = (0i64, 0i64);
        for batch in self.events.log().batches_since(mark) {
            for entry in &batch.events {
                if let GameEvent::LifeChange { player: who, delta } = entry.instance.event()
                    && *who == player
                    && *delta < 0
                {
                    paid = paid.saturating_sub(*delta);
                }
                match &entry.outcome {
                    crate::events::Outcome::ZoneChange(m) if m.old != m.new => {
                        moved = moved.saturating_add(1);
                        if let GameEvent::ZoneChange { cause, .. } = entry.instance.event()
                            && *cause == ZoneChangeCause::Sacrifice
                            && let Some(gone) = crate::interp::InterpEnv::lki(self, m.old)
                        {
                            power = power.saturating_add(gone.power.unwrap_or(0));
                            toughness = toughness.saturating_add(gone.toughness.unwrap_or(0));
                        }
                    }
                    crate::events::Outcome::CountersRemoved { removed: n } => {
                        removed = removed.saturating_add(*n);
                    }
                    _ => {}
                }
            }
        }
        [moved, removed, paid, power.max(0), toughness.max(0)]
    }

    /// CR 614.1e. Puts on the permanent `id`, which has just been turned face up, the counters that
    /// its own replacement abilities put on it as that happens.
    pub(super) fn face_up_counters(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
    ) -> Result<(), Interrupt> {
        let Some(view) = crate::interp::InterpEnv::object(self, id).filter(|v| !v.face_down) else {
            return Ok(());
        };
        let controller = view.controller.unwrap_or(view.owner);
        let mut events = vec![];
        for ability in &view.characteristics.abilities {
            let AbilityAST::Replacement(a) = ability else {
                continue;
            };
            let rule = Rule {
                source: id,
                controller,
                ability: a.clone(),
            };
            let Some((kind, count, value)) = face_up_change(a) else {
                continue;
            };
            if !self.rule_condition_holds(&rule) {
                continue;
            }
            let times = match value {
                Some(value) => {
                    let ctx = self.linked_context(controller, id);
                    crate::interp::eval_value(self, &ctx, value)
                        .map_err(|e| failure(e.to_string()))?
                }
                None => 1,
            };
            let amount = count.saturating_mul(times.max(0));
            if amount > 0 {
                events.push(GameEvent::AddCounters {
                    target: crate::events::CounterTarget::Object(id),
                    kind: kind.to_owned(),
                    amount,
                });
            }
        }
        if !events.is_empty() {
            crate::effects::EffectHost::emit(self, c, EventBatch::from_events(events))?;
        }
        self.as_becomes(c, id, EventKind::TurnedFaceUp)
    }

    // CR 614.12 and CR 616.1b–g. Recompute eligibility after each
    // replacement using the projected controller and copiable values.
    //
    // A created token is already on the battlefield. `base` is then the world it is planned
    // against: the one before its batch, without the token or anything that enters with it.
    //
    // The result says whether the plan is complete.
    fn advance_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        entry: Planning,
        mut base: Option<&mut World>,
        until: Advance,
        moving: Option<&BTreeMap<ObjectId, CardId>>,
    ) -> Result<(Planning, bool), Interrupt> {
        let Planning {
            object,
            mut controller,
            mut rules,
            mut used,
            mut plan,
        } = entry;
        let first = controller;
        let stops = |pool: &[&Rule]| {
            until == Advance::SettleControl && pool.iter().all(|r| r.tier() != Tier::ControlEtb)
        };
        // CR 702.145b, 712.11a. Only a double-faced card enters transformed: no token does,
        // nor a copy of a spell, which becomes one (CR 111.6, 608.3f).
        let hidden = plan.face_down.is_some();
        let turns = !hidden
            && self.zones.object(object).is_some_and(|o| {
                let markers = self.events.markers();
                !markers.is_token(o.card)
                    && !markers.is_spell_copy(o.card)
                    && self.defs.get(&o.card).is_some_and(|d| {
                        d.layout == fineprint_dsl::card::LayoutBehavior::DfcNonmodal
                    })
            });
        let done = loop {
            if until == Advance::WhileController && controller != first {
                break false;
            }
            let template = plan.copy.as_ref().map_or(object, |(source, _)| *source);
            let event = GameEvent::ZoneChange {
                object,
                request: MoveRequest {
                    controller: Some(controller),
                    face_down: hidden,
                    ..MoveRequest::new(ZoneKind::Battlefield)
                },
                cause: ZoneChangeCause::Other,
            };
            // What needs no projection comes first, so that an entry nothing can modify
            // costs no snapshot.
            let sources = base.as_deref().unwrap_or(&*self);
            let mut pool: Vec<_> =
                rules
                    .iter()
                    .filter(|r| {
                        if used.contains(&(r.source, r.ability.base.ability_id.clone())) {
                            return false;
                        }
                        if r.transforms() && (plan.transformed || !turns) {
                            return false;
                        }
                        if r.self_only() {
                            if template != r.source {
                                return false;
                            }
                        } else if !r.of_effect() && sources.permanents.get(r.source).is_none() {
                            return false;
                        }
                        match r.filter("from") {
                            None | Some(Field::Any) => {}
                            // CR 111.1, 701.7a. A created token comes from no zone.
                            Some(_) if plan.token => return false,
                            Some(Field::Zone(z)) => {
                                if self.zones.object(object).map(|o| o.zone.kind())
                                    != crate::effects::zone_kind(*z)
                                {
                                    return false;
                                }
                            }
                            Some(_) => {}
                        }
                        // CR 614.12, 601.2i, 707.10. A copied spell can have
                        // history but wasn't cast. Check the actual caster, not
                        // just the owner of the card in the previous zone.
                        if let Some(test) = r.filter("caster")
                            && (!matches!(test,Field::Name(n) if n=="CONTROLLER")
                                || !self.play.cast.iter().any(|(player, spell)| {
                                    *player == controller && spell.id == object
                                }))
                        {
                            return false;
                        }
                        if let Some(Field::Bool(wanted)) = r.filter("fromCasterHand")
                            && self
                                .recorded_cast_origin(object)
                                .is_none_or(|from| (from == ZoneId::Hand(controller)) != *wanted)
                        {
                            return false;
                        }
                        match r.filter("controller") {
                            Some(Field::Name(n)) if n == "OPPONENT" => controller != r.controller,
                            Some(Field::Name(n)) if n == "CONTROLLER" => controller == r.controller,
                            Some(Field::Any) | None => true,
                            _ => false,
                        }
                    })
                    .collect();
            let given = sources.gives_entry_rules()
                || sources.may_gain_entry_keyword(self.face(object), &plan);
            if pool.is_empty() && !given {
                break true;
            }
            if !pool.is_empty() && stops(&pool) {
                break false;
            }
            let (projected, entrant) =
                self.project_entry(object, &event, controller, &plan, base.as_deref())?;
            if let Some(own) = projected.own_rules_as(entrant, template, controller, &plan, &rules)
            {
                rules = own;
                continue;
            }
            // CR 614.12. What static abilities would give the entrant on the battlefield.
            let mut granted = if given {
                projected.granted_entry_rules(entrant, object, controller)
            } else {
                vec![]
            };
            granted.retain(|r| !used.contains(&(r.source, r.ability.base.ability_id.clone())));
            pool.extend(&granted);
            pool.retain(|r| {
                if !r.self_only() && !r.matches(&projected, entrant) {
                    return false;
                }
                if let Some(pred) = &r.ability.base.condition {
                    let (player, source) = if r.self_only() {
                        (controller, entrant)
                    } else {
                        (r.controller, r.source)
                    };
                    let ctx = projected.linked_context(player, source);
                    if !crate::interp::InterpEnv::object(&projected, source).is_some_and(|o| {
                        crate::interp::eval_predicate_object(&projected, &ctx, pred, &o)
                            .unwrap_or(false)
                    }) {
                        return false;
                    }
                }
                // CR 607.2d, 614.12. Use the choice made for this
                // source and the entrant's projected creature types.
                if let Some(choice) = r.filter("ofChoice") {
                    if !matches!(choice, Field::Name(slot) if slot == "chosenType") {
                        return false;
                    }
                    let Some(ty) = self
                        .memories
                        .get(r.source)
                        .and_then(|m| m.choice("chosenType")?.of_chosen_type())
                    else {
                        return false;
                    };
                    let ctx = projected.linked_context(r.controller, r.source);
                    if crate::interp::InterpEnv::object(&projected, entrant).is_none_or(|view| {
                        crate::interp::eval_predicate_object(&projected, &ctx, &ty, &view)
                            != Ok(true)
                    }) {
                        return false;
                    }
                }
                if let Some(Field::Bool(creature)) = r.filter("asCreature")
                    && crate::interp::InterpEnv::object(&projected, entrant).is_none_or(|o| {
                        o.characteristics.card_types.contains("Creature") != *creature
                    })
                {
                    return false;
                }
                true
            });
            if pool.is_empty() {
                break true;
            }
            if stops(&pool) {
                break false;
            }
            let Some((rule, accepted)) = select(self, c, controller, &event, pool)? else {
                break true;
            };
            let rule = rule.clone();
            used.insert((rule.source, rule.ability.base.ability_id.clone()));
            if accepted && rule.transforms() {
                // CR 614.12, 616.1f. The back face's own abilities apply from here on.
                plan.transformed = true;
                used.retain(|(source, _)| *source != object);
                rules = self.rules_for_entrant(EventKind::Enters, Some(object), true);
                continue;
            }
            if let Some(Field::Name(key)) = rule.field("remember") {
                plan.counts.insert(key.clone(), i64::from(accepted));
            }
            if !accepted {
                continue;
            }
            if let [ReplacementOp::ModifyEvent { set }] = rule.ability.replace_with.as_slice()
                && set.contains_key("entryPayment")
                && rule.self_only()
            {
                // Direct token costs were paid before token creation.
                if plan.token && plan.copy.is_some() {
                    // Replaying a new cost after publishing token creation
                    // could expose a token that should never have existed.
                    return Err(unsupported("entry price acquired by an entering token"));
                }
                if !plan.token {
                    let paid = self.pay_entry_price(c, controller, Some(object), set, moving)?;
                    if !paid {
                        plan.unpaid = true;
                        break true;
                    }
                    // CR 614.12a. One counter of a chosen kind for each object paid.
                    let kinds = entry_price_counters(set).unwrap_or_default();
                    let number = set.get("paymentCount");
                    let paid = number.and_then(|n| self.entry_price_count(Some(object), n));
                    for _ in 0..if kinds.is_empty() {
                        0
                    } else {
                        paid.unwrap_or(0)
                    } {
                        let kind = text(c, controller, rule.source, "COUNTER", kinds.clone())?;
                        plan.counters.push((kind, 1));
                    }
                    // Remove departed sources before recomputing the remaining offers.
                    rules.retain(|r| {
                        r.source == object
                            || r.self_only()
                            || r.of_effect()
                            || self.zones.object(r.source).is_some()
                    });
                }
                continue;
            }
            // CR 614.1c. A rule that can't be carried out is left out alone; the object enters.
            let undo = (controller, rules.clone(), plan.clone());
            let chooses = |op: &ReplacementOp| {
                matches!(
                    op,
                    ReplacementOp::Choose { .. }
                        | ReplacementOp::CopyEntry { .. }
                        | ReplacementOp::EnterAs { .. }
                        | ReplacementOp::Instead { .. }
                ) || matches!(op, ReplacementOp::ModifyEvent { set } if chosen_opponent(set) || set.contains_key("tapUnlessPayLife") || set.contains_key("tapUnlessReveal") || set.contains_key("tapUnlessBehold") || set.contains_key(COUNTER_IF_REVEAL) || set.contains_key(EXCHANGE_TEXT) || set.contains_key(super::event_clauses::LOOK_AT_HAND))
            };
            let guard = rule
                .ability
                .replace_with
                .iter()
                .any(chooses)
                .then(|| (self.guard(c), base.as_deref().cloned()));
            let mut apply = || -> Result<(), Interrupt> {
                if let Some((test, more)) = entered_and_more(&rule.ability) {
                    let before = base.as_deref().unwrap_or(self);
                    let mut ctx = before.linked_context(rule.controller, rule.source);
                    ctx.that_player = Some(controller);
                    let holds = match crate::interp::InterpEnv::object(before, rule.source) {
                        Some(view) => {
                            crate::interp::eval_predicate_object(before, &ctx, test, &view)
                                .map_err(|e| failure(e.to_string()))?
                        }
                        None => false,
                    };
                    if holds {
                        plan.then.push(EntryFollowup {
                            source: rule.source,
                            controller: rule.controller,
                            ability: rule.ability.base.ability_id.clone(),
                            instructions: more.to_vec(),
                            player: controller,
                        });
                    }
                    return Ok(());
                }
                if let Some((spec, labels, n)) = counter_modes(&rule.ability) {
                    use crate::choice::{
                        Generated, ResolvedCandidates, ResolvedChoice, generate_request,
                    };
                    let resolved = ResolvedChoice {
                        chooser: controller,
                        candidates: ResolvedCandidates::Strings(labels.to_vec()),
                        min: n,
                        max: n,
                        reveal_to: vec![],
                        division: None,
                        default: None,
                        reason: ChoiceReason {
                            cr: "CR 614.12".into(),
                            source: Some(rule.source),
                        },
                    };
                    let Generated::Ask(request) =
                        generate_request(c.next_request_id(), spec, resolved)?
                    else {
                        return Err(unsupported("invalid entry counter choice"));
                    };
                    let ChoiceResponse::SelectModes { mut modes } = c.ask(request)? else {
                        return Err(failure("missing chosen entry counter kinds".into()));
                    };
                    modes.sort_unstable();
                    if modes.len() as u64 != n || modes.windows(2).any(|s| s[0] == s[1]) {
                        return Err(failure("expected distinct entry counter kinds".into()));
                    }
                    for index in modes {
                        let kind = labels
                            .get(index as usize)
                            .ok_or_else(|| broken("unknown entry counter kind"))?;
                        plan.counters.push((kind.clone(), 1));
                    }
                    return Ok(());
                }
                let tallies = ENTRY_TALLIES.map(str::to_owned);
                let mut chosen = BTreeMap::new();
                for (at, op) in rule.ability.replace_with.iter().enumerate() {
                    let known = plan.values.len();
                    match op {
                        // CR 607.2d, 614.12a. The choices that need no reader of their own.
                        ReplacementOp::Choose { choice, store }
                            if super::entry_choices::keeps(choice, store) =>
                        {
                            let ctx = self.linked_context(controller, object);
                            let what = (choice.as_ref(), store.as_str());
                            let kept =
                                self.kept_choice(c, &ctx, what, base.as_deref(), Some(object))?;
                            plan.values.extend(kept);
                        }
                        // CR 614.12, 701.3a. The entrant is judged as it would be on the battlefield.
                        ReplacementOp::Choose { choice, store } if store == ENTERS_ATTACHED => {
                            if let Some(why) = attached_choice_fault(choice) {
                                return Err(unsupported(why));
                            }
                            let Some(fineprint_dsl::choice::ChoiceCandidates::Selector(among)) =
                                &choice.candidates
                            else {
                                return Err(broken("no candidates"));
                            };
                            let ctx = self.linked_context(controller, object);
                            let before = base.as_deref().unwrap_or(self);
                            let mut candidates = crate::interp::select_objects(before, &ctx, among)
                                .map_err(|e| failure(e.to_string()))?
                                .items;
                            candidates.retain(|&id| {
                                id != object
                                    && self.permanents.get(id).is_some()
                                    && projected.attachable_to(entrant, id)
                            });
                            let picked = crate::effects::choose_objects(
                                self,
                                c,
                                &ctx,
                                crate::effects::ObjectChoice {
                                    spec: Some(choice.as_ref()),
                                    default_chooser: controller,
                                    candidates,
                                    min: usize::from(choice.up_to != Some(true)),
                                    max: 1,
                                    cr: "CR 614.12",
                                },
                            )?;
                            plan.attached = picked.first().copied();
                        }
                        // CR 614.12a. What is done as the object enters happens before it does.
                        ReplacementOp::Instead { instructions } if rule.self_only() => {
                            if plan.token {
                                // It is on the battlefield already and would act on itself.
                                return Err(unsupported("instructions as a token enters"));
                            }
                            let held = self.permanents.ids();
                            let mark = self.events.log().len() as u64;
                            let rolled = self.rolled_total(controller);
                            let mut ctx = self.linked_context(controller, object);
                            // CR 107.3m. X is what was announced for the spell that becomes it.
                            ctx.x = (self.memories.get(object))
                                .and_then(|m| m.spell_history())
                                .and_then(|h| h.x_value);
                            let id = &rule.ability.base.ability_id;
                            let earlier = self.numbers_of_players(object);
                            self.perform_replacement(c, ctx, id, instructions)?;
                            // CR 607.2d. The permanent keeps what each player chose for it.
                            let now = self.numbers_of_players(object);
                            let new = now.into_iter().filter(|(k, n)| earlier.get(k) != Some(n));
                            plan.counts.extend(new);
                            plan.values.extend(self.entry_notes(object));
                            if let Some(base) = base.as_deref_mut() {
                                base.mirror_departures(self, &held)?;
                            }
                            // Those that have left modify the entry no more.
                            rules.retain(|r| {
                                r.source == object
                                    || r.self_only()
                                    || r.of_effect()
                                    || self.zones.object(r.source).is_some()
                            });
                            for next in &rule.ability.replace_with[at + 1..] {
                                if let ReplacementOp::ModifyEvent { set } = next
                                    && let Some(Field::Name(name)) = set.get("counterMultiplier")
                                    && let Some(id) = name.strip_prefix(MOVED_KEYWORD)
                                {
                                    let n = i64::from(self.moved_keyword_since(mark, id));
                                    chosen.insert(name, n);
                                }
                            }
                            let rolled = self.rolled_total(controller).saturating_sub(rolled);
                            let done = self.tallied_since(mark, controller);
                            let done = done.into_iter().chain([rolled.max(0)]);
                            chosen.extend(tallies.iter().zip(done));
                        }
                        // CR 614.12a. The form is chosen before the permanent enters.
                        ReplacementOp::EnterAs {
                            forms,
                            random,
                            flip_coin,
                        } => {
                            let ids: Vec<String> = forms.iter().map(|f| f.id.clone()).collect();
                            let id = if *flip_coin == Some(true) {
                                // CR 705.1. Only the side that comes up matters.
                                let ctx = self.linked_context(controller, object);
                                let heads = crate::effects::coin_side(self, c, &ctx, controller)?;
                                ids.get(usize::from(!heads))
                                    .cloned()
                                    .ok_or_else(|| broken("no entry form"))?
                            } else if *random == Some(true) {
                                // Each form is as likely as the others.
                                let drawn = crate::effects::EffectHost::random_below(
                                    self,
                                    ids.len() as u64,
                                );
                                usize::try_from(drawn)
                                    .ok()
                                    .and_then(|i| ids.get(i).cloned())
                                    .ok_or_else(|| broken("no entry form"))?
                            } else {
                                text(c, controller, rule.source, "FORM", ids)?
                            };
                            let form = forms
                                .iter()
                                .find(|f| f.id == id)
                                .ok_or_else(|| broken("unknown entry form"))?;
                            plan.form
                                .extend(crate::effects::copy_exceptions(&form.except)?);
                            plan.form.extend(
                                form.grants
                                    .iter()
                                    .cloned()
                                    .map(crate::layers::CopyException::GainAbility),
                            );
                        }
                        ReplacementOp::CopyEntry {
                            selector,
                            except,
                            grants,
                            entry_counters,
                            tapped,
                            conditional,
                            copy_counters,
                            gains_this_turn,
                            this_turn,
                            until_face_down,
                            except_if,
                        } => {
                            // CR 614.12, 616.1c, 707.5. The controller
                            // chooses before the move. Never include other
                            // permanents entering in the same batch.
                            let ctx = self.linked_context(controller, object);
                            let before = base.as_deref().unwrap_or(self);
                            let mut candidates =
                                crate::interp::select_objects(before, &ctx, selector)
                                    .map_err(|e| broken(format!("entry copy candidates: {e:?}")))?
                                    .items;
                            candidates.retain(|&id| {
                                id != object
                                    // A face-down card in exile tells nobody what it is.
                                    && !(before.is_face_down(id)
                                        && before.permanents.get(id).is_none())
                                    && self.zones.object(id).is_some_and(|live| {
                                        before
                                            .zones
                                            .object(id)
                                            .is_some_and(|old| live.card == old.card)
                                    })
                            });
                            let picked = crate::effects::choose_objects(
                                self,
                                c,
                                &ctx,
                                crate::effects::ObjectChoice {
                                    spec: None,
                                    default_chooser: controller,
                                    candidates,
                                    min: usize::from(rule.ability.optional != Some(true)),
                                    max: 1,
                                    cr: "CR 616.1c",
                                },
                            )?;
                            let Some(&source) = picked.first() else {
                                continue;
                            };
                            // CR 603.12. "When you do" needs the copy to have been chosen.
                            plan.exile_copied =
                                matches!(rule.filter("exileCopied"), Some(Field::Bool(true)));
                            let world = base.as_deref().unwrap_or(self);
                            let board = Board::copying(world, source);
                            let env = GameEnvironment::new(&world.game, &board);
                            let original =
                                crate::layers::copiable_values(world.game.effects(), &env, source)
                                    .map_err(|e| failure(e.to_string()))?;
                            let mut except = except.clone().unwrap_or_default();
                            if let Some((when, more)) = except_if.as_deref()
                                && crate::interp::InterpEnv::object(self, object).is_some_and(
                                    |own| {
                                        crate::interp::eval_predicate_object(self, &ctx, when, &own)
                                            .unwrap_or(false)
                                    },
                                )
                            {
                                except.extend(more.clone());
                            }
                            // CR 707.9c. It keeps the size that it has itself.
                            let mut own = Vec::new();
                            except.retain(|key, value| {
                                let kept = *value == "OWN";
                                own.extend(kept.then_some(match key.as_str() {
                                    "power" => crate::layers::CopiedCharacteristic::Power,
                                    _ => crate::layers::CopiedCharacteristic::Toughness,
                                }));
                                !kept
                            });
                            let itself = if own.is_empty() {
                                original.characteristics.clone()
                            } else {
                                self.copiable_characteristics(object)?
                            };
                            let mut exceptions = crate::effects::copy_exceptions(&except)?;
                            exceptions.extend(
                                own.into_iter().map(crate::layers::CopyException::NotCopied),
                            );
                            exceptions.extend(
                                grants
                                    .iter()
                                    .cloned()
                                    .map(crate::layers::CopyException::GainAbility),
                            );
                            let mut values = original.copy_with(&itself, &exceptions);
                            // CR 707.9. What depends on the copy is judged by its values without it.
                            let mut entry_counters: Vec<_> =
                                entry_counters.iter().flatten().collect();
                            if !conditional.is_empty() {
                                let mut copy = crate::interp::InterpEnv::object(world, source)
                                    .ok_or_else(|| broken("missing copied object"))?;
                                let size = |v: &Option<fineprint_dsl::expr::ValueExpressionAST>| {
                                    v.as_ref().and_then(crate::layers::literal_of)
                                };
                                copy.power = size(&values.characteristics.power);
                                copy.toughness = size(&values.characteristics.toughness);
                                copy.characteristics = values.characteristics.clone();
                                let mut more = false;
                                for part in conditional {
                                    if crate::interp::eval_predicate_object(
                                        world, &ctx, &part.when, &copy,
                                    )
                                    .map_err(|e| broken(format!("copy condition: {e:?}")))?
                                    {
                                        entry_counters.extend(part.entry_counters.iter().flatten());
                                        exceptions.extend(
                                            part.grants
                                                .iter()
                                                .cloned()
                                                .map(crate::layers::CopyException::GainAbility),
                                        );
                                        more |= !part.grants.is_empty();
                                    }
                                }
                                if more {
                                    values = original.copy_with(&itself, &exceptions);
                                }
                            }
                            // CR 707.9e. These changes belong to the chosen entry,
                            // never the donor or the resulting copiable values.
                            {
                                use fineprint_dsl::expr::ValueExpressionAST as Amount;
                                for (kind, amount) in entry_counters {
                                    let n = match amount {
                                        Amount::Literal(n) => *n,
                                        Amount::X => self
                                            .memories
                                            .get(object)
                                            .and_then(|m| m.spell_history())
                                            .and_then(|h| h.x_value)
                                            .unwrap_or_default(),
                                        _ => {
                                            return Err(unsupported(
                                                "invalid copy entry counter amount",
                                            ));
                                        }
                                    };
                                    if n > 0 {
                                        plan.counters.push((kind.clone(), n));
                                    }
                                }
                            }
                            plan.tapped |= *tapped == Some(true);
                            if *copy_counters == Some(true)
                                && let Some(copied) = crate::interp::InterpEnv::object(
                                    base.as_deref().unwrap_or(self),
                                    source,
                                )
                            {
                                let held = copied.counters.into_iter().filter(|(_, n)| *n > 0);
                                plan.counters.extend(held);
                            }
                            plan.this_turn.extend(gains_this_turn.iter().cloned());
                            plan.copy_ends = *this_turn == Some(true);
                            plan.copy_until_down = *until_face_down == Some(true);
                            // CR 616.1f, 707.5. The initial pool also contains the
                            // donor's printed self-only replacements, normally
                            // hidden by the template check. Replace those with
                            // the copied values, never offer both instances.
                            rules.retain(|r| {
                                !r.self_only() || (r.source != rule.source && r.source != source)
                            });
                            rules.extend(
                                own_entry_rules(
                                    source,
                                    controller,
                                    &values.characteristics.abilities,
                                )
                                .into_iter()
                                .filter(|r| !r.transforms()),
                            );
                            plan.copy = Some((source, values));
                        }
                        ReplacementOp::Choose { choice, store }
                            if matches!(
                                store.as_str(),
                                "amplify.revealed" | "devour.devoured" | "entry.revealed"
                            ) =>
                        {
                            let sacrifice = matches!(rule.field("sacrifice"),Some(Field::Name(key)) if key == store);
                            let held = self.permanents.ids();
                            let n = self.entry_choice(
                                c,
                                object,
                                controller,
                                choice,
                                (sacrifice, store == "amplify.revealed"),
                                plan.token,
                                (&projected, entrant),
                            )?;
                            if let Some(base) = base.as_deref_mut() {
                                base.mirror_departures(self, &held)?;
                            }
                            // CR 702.82b. How many of the devoured permanents had each subtype.
                            if sacrifice && self.uses_fact_prefix(DEVOURED_TYPE) {
                                for id in held {
                                    if self.permanents.get(id).is_none()
                                        && let Some(gone) = crate::interp::InterpEnv::lki(self, id)
                                    {
                                        for name in &gone.characteristics.subtypes {
                                            let key =
                                                format!("{DEVOURED_TYPE}{}", name.to_lowercase());
                                            *plan.counts.entry(key).or_default() += 1;
                                        }
                                    }
                                }
                            }
                            chosen.insert(store, n);
                            *plan.counts.entry(store.clone()).or_default() += n;
                        }
                        ReplacementOp::ModifyEvent { set } => {
                            // CR 208.2b, 614.12a. Its size is what the instructions tallied.
                            for (member, tally) in
                                ENTRY_SIZES.iter().filter_map(|m| Some((*m, set.get(*m)?)))
                            {
                                use crate::layers::CopyException;
                                let Field::Name(tally) = tally else {
                                    return Err(unsupported("entry size without a tally"));
                                };
                                let n = *chosen
                                    .get(tally)
                                    .ok_or_else(|| unsupported("entry size before its tally"))?;
                                let n = fineprint_dsl::expr::ValueExpressionAST::Literal(n);
                                plan.form.push(if member == "basePower" {
                                    CopyException::SetPower(n)
                                } else {
                                    CopyException::SetToughness(n)
                                });
                            }
                            if set.contains_key("counterKindFrom") {
                                return Err(unsupported("unbound entry counter choice"));
                            }
                            if matches!(set.get("controller"),Some(Field::Name(n)) if n=="CONTROLLER")
                            {
                                controller = rule.controller;
                                plan.controller = Some(controller);
                            }
                            if chosen_opponent(set) {
                                // CR 614.12a. The choice is made before the permanent enters.
                                let mut players = self.game.turn_order().to_vec();
                                players.retain(|&q| {
                                    !self.has_lost(q)
                                        && crate::casting::CastState::are_opponents(
                                            self,
                                            rule.controller,
                                            q,
                                        )
                                });
                                let picked = match players.as_slice() {
                                    [] => None,
                                    [only] => Some(*only),
                                    _ => {
                                        let default =
                                            ChoiceResponse::SubmitPlayer { player: players[0] };
                                        let payload = ChoicePayload::ChoosePlayer { players };
                                        match ask(
                                            c,
                                            rule.controller,
                                            rule.source,
                                            payload,
                                            default,
                                        )? {
                                            ChoiceResponse::SubmitPlayer { player } => Some(player),
                                            _ => {
                                                return Err(failure(
                                                    "missing chosen opponent".into(),
                                                ));
                                            }
                                        }
                                    }
                                };
                                if let Some(picked) = picked {
                                    controller = picked;
                                    plan.controller = Some(picked);
                                }
                            }
                            if let Some((key, value)) = set
                                .get_key_value("tapUnlessReveal")
                                .or_else(|| set.get_key_value("tapUnlessBehold"))
                            {
                                let Field::Predicate(filter) = value else {
                                    return Err(unsupported("invalid entry reveal"));
                                };
                                if set.len() != 1 {
                                    return Err(unsupported("ambiguous entry reveal"));
                                }
                                let behold = key == "tapUnlessBehold";
                                if !self.reveal_on_entry(c, controller, object, filter, behold)? {
                                    plan.tapped = true;
                                }
                            }
                            // CR 612.1, 614.12a. The choice is made before the permanent enters.
                            if let Some(filter) =
                                set.get(EXCHANGE_TEXT).filter(|_| plan.exchanged.is_none())
                            {
                                let Field::Predicate(filter) = filter else {
                                    return Err(unsupported("invalid exchange of text boxes"));
                                };
                                let world = base.as_deref().unwrap_or(self);
                                let ctx = self.linked_context(controller, object);
                                let candidates = self.text_partners(world, &ctx, filter);
                                let picked = crate::effects::choose_objects(
                                    self,
                                    c,
                                    &ctx,
                                    crate::effects::ObjectChoice {
                                        spec: None,
                                        default_chooser: controller,
                                        candidates,
                                        min: 0,
                                        max: 1,
                                        cr: "CR 614.12a",
                                    },
                                )?;
                                if let Some(&other) = picked.first() {
                                    let world = base.as_deref().unwrap_or(self);
                                    let (theirs, abilities) = world.text_box(other)?;
                                    rules.retain(|r| !r.self_only() || r.source != object);
                                    rules.extend(own_entry_rules(object, controller, &abilities));
                                    // The gained rules are others, also under the same ability ids.
                                    used.retain(|(source, _)| *source != object);
                                    plan.given_text = Some(projected.text_box(entrant)?.0);
                                    plan.exchanged = Some(other);
                                    let layer = fineprint_dsl::ability::Layer::L3;
                                    plan.becomes.push((layer, theirs));
                                }
                            }
                            if set.contains_key(super::event_clauses::LOOK_AT_HAND) {
                                self.look_on_entry(c, controller, rule.source)?;
                            }
                            if let Some(cost) = set.get("tapUnlessPayLife") {
                                let Field::Int(n) = cost else {
                                    return Err(unsupported("invalid entry life payment"));
                                };
                                if *n <= 0 || set.len() != 1 {
                                    return Err(unsupported("ambiguous entry life payment"));
                                }
                                if self.life_prohibited(controller, -*n)
                                    || !self.game.player(controller).is_some_and(|p| p.life() >= *n)
                                    || ask(
                                        c,
                                        controller,
                                        rule.source,
                                        ChoicePayload::ChooseOptionalTrigger {
                                            description: format!("Pay {n} life"),
                                        },
                                        ChoiceResponse::No,
                                    )? != ChoiceResponse::Yes
                                {
                                    plan.tapped = true;
                                } else {
                                    use crate::casting::PayState;
                                    self.pay_life(controller, *n as u64)
                                        .map_err(|_| failure("entry payment failed".into()))?;
                                }
                            }
                            if matches!(set.get("beginDayIfNeither"), Some(Field::Bool(true))) {
                                plan.begin_day = true;
                            }
                            if matches!(set.get("prepared"), Some(Field::Bool(true))) {
                                plan.prepared = true;
                            }
                            plan.becomes.extend(entry_changes(set));
                            if let Some(Field::Name(name)) = set.get("grantKeyword") {
                                plan.grants.push(name.clone());
                            }
                            if let Some(Field::Bool(tapped)) = set.get("tapped") {
                                plan.tapped = *tapped;
                            }
                            if matches!(set.get("attacking"), Some(Field::Bool(true))) {
                                plan.attacking = true;
                            }
                            // CR 614.1c. One counter of each kind that the source has now.
                            if matches!(set.get("counterKindsFrom"),Some(Field::Name(n)) if n=="SOURCE")
                                && let Some(source) = crate::interp::InterpEnv::object(
                                    base.as_deref().unwrap_or(self),
                                    rule.source,
                                )
                            {
                                let kinds = source.counters.iter().filter(|(_, n)| **n > 0);
                                plan.counters
                                    .extend(kinds.map(|(kind, _)| (kind.clone(), 1)));
                            }
                            // CR 707.5. A copy of what the source enchants or is attached to.
                            let host = match set.get("copyFrom") {
                                Some(Field::Name(n)) if n == "ATTACHED_TO" => base
                                    .as_deref()
                                    .unwrap_or(self)
                                    .permanents
                                    .attached_to(rule.source)
                                    .and_then(|host| match host {
                                        AttachTarget::Permanent(id) => Some(id),
                                        _ => None,
                                    }),
                                _ => None,
                            };
                            if let Some(host) = host {
                                let world = base.as_deref().unwrap_or(self);
                                let board = Board::of(world);
                                let env = GameEnvironment::new(&world.game, &board);
                                let values = crate::layers::copiable_values(
                                    world.game.effects(),
                                    &env,
                                    host,
                                )
                                .map_err(|e| failure(e.to_string()))?;
                                // CR 616.1f. The entry abilities of the copy apply, not its own.
                                rules.retain(|r| !r.self_only() || r.source != object);
                                rules.extend(
                                    own_entry_rules(
                                        object,
                                        controller,
                                        &values.characteristics.abilities,
                                    )
                                    .into_iter()
                                    .filter(|r| !r.transforms()),
                                );
                                plan.copy = Some((host, values));
                            }
                            if matches!(set.get("copyFrom"),Some(Field::Name(n)) if n=="SOURCE") {
                                let (world, source) = match base.as_deref() {
                                    Some(base) if rule.source != object => (base, rule.source),
                                    // CR 614.12, 712.9. In its old zone it has its front face.
                                    _ if self.plays_back(rule.source) => (&projected, entrant),
                                    _ => (&*self, rule.source),
                                };
                                let board = Board::copying(world, source);
                                let env = GameEnvironment::new(&world.game, &board);
                                let values = crate::layers::copiable_values(
                                    world.game.effects(),
                                    &env,
                                    source,
                                )
                                .map_err(|e| failure(e.to_string()))?;
                                // CR 616.1f, 707.5. The copied entry abilities apply from here on,
                                // as the copiable values have them.
                                rules.retain(|r| !r.self_only() || r.source != rule.source);
                                rules.extend(
                                    own_entry_rules(
                                        rule.source,
                                        controller,
                                        &values.characteristics.abilities,
                                    )
                                    .into_iter()
                                    // CR 702.145b reads the card of the entrant itself.
                                    .filter(|r| !r.transforms()),
                                );
                                plan.copy = Some((rule.source, values));
                            }
                            if let (Some(Field::Name(kind)), Some(Field::Name(from))) =
                                (set.get("counterKind"), set.get("counterCountFrom"))
                            {
                                let n = match from.as_str() {
                                    "X" => self
                                        .memories
                                        .get(object)
                                        .and_then(|m| m.spell_history())
                                        .and_then(|h| h.x_value)
                                        .unwrap_or_default(),
                                    "CHOSEN_CHAPTER" => {
                                        projected.choose_chapter(c, entrant, controller)?
                                    }
                                    _ => return Err(unsupported("unknown counter source")),
                                };
                                if n > 0 {
                                    plan.counters.push((kind.clone(), n));
                                }
                            }
                            if let (Some(Field::Int(n)), Some(Field::Name(key))) = (
                                set.get("counterReductionPerSymbol"),
                                set.get("perSymbolMemory"),
                            ) && let Some(crate::memory::ChoiceValue::Number(count)) =
                                self.memories.get(object).and_then(|m| m.choice(key))
                            {
                                plan.loyalty_reduction = plan
                                    .loyalty_reduction
                                    .saturating_add(n.saturating_mul(*count));
                            }
                            // CR 614.12a. The reveal is offered even if a permanent is enough.
                            let earned = match set.get(COUNTER_IF_REVEAL) {
                                Some(Field::Predicate(filter)) => {
                                    self.reveal_on_entry(c, controller, object, filter, false)?
                                        || self.controls_matching(controller, object, filter)?
                                }
                                Some(_) => return Err(unsupported("invalid entry reveal")),
                                None => true,
                            };
                            if let (Some(Field::Name(kind)), Some(Field::Int(amount))) = (
                                set.get("counterKind"),
                                set.get("amount").or_else(|| set.get("counterCount")),
                            ) && *amount > 0
                                && earned
                            {
                                let multiplier = match set.get("counterMultiplier") {
                                    // CR 702.44b. Count colors, not mana units or sources.
                                    Some(Field::Name(key)) if key == "COLORS_SPENT_TO_CAST" => {
                                        ["white", "blue", "black", "red", "green"]
                                            .into_iter()
                                            .filter(|color| {
                                                crate::interp::InterpEnv::mana_spent_to_cast(
                                                    self,
                                                    object,
                                                    Some(color),
                                                ) > 0
                                            })
                                            .count() as i64
                                    }
                                    Some(Field::Name(key)) if key == "CREATURES_CONVOKED" => {
                                        self.convoker_count(object)
                                    }
                                    Some(Field::Name(key)) if key == "KICKER_PAID" => self
                                        .memories
                                        .get(object)
                                        .and_then(|m| m.spell_history())
                                        .map_or(0, |h| {
                                            crate::keywords::paid_times(h, "kicker") as i64
                                        }),
                                    Some(Field::Name(key)) if key == "MANA_SPENT_TO_CAST" => {
                                        match set.get(MANA_SOURCE) {
                                            Some(Field::Name(source)) => {
                                                crate::interp::InterpEnv::mana_spent_from(
                                                    self, object, source,
                                                )
                                            }
                                            _ => crate::interp::InterpEnv::mana_spent_to_cast(
                                                self, object, None,
                                            ),
                                        }
                                    }
                                    Some(Field::Name(key))
                                        if matches!(
                                            key.as_str(),
                                            "SOURCE_POWER"
                                                | "SOURCE_TOUGHNESS"
                                                | "SOURCE_SAME_COUNTERS"
                                        ) =>
                                    {
                                        // CR 614.12. A different permanent supplies its
                                        // value immediately before the entry batch.
                                        let origin = base.as_deref().unwrap_or(self);
                                        let source =
                                            crate::interp::InterpEnv::object(origin, rule.source)
                                                .ok_or_else(|| {
                                                unsupported("missing entry modifier source")
                                            })?;
                                        match key.as_str() {
                                            "SOURCE_POWER" => source.power,
                                            "SOURCE_TOUGHNESS" => source.toughness,
                                            _ => Some(
                                                source.counters.get(kind).copied().unwrap_or(0),
                                            ),
                                        }
                                        .ok_or_else(
                                            || {
                                                unsupported(
                                                    "undefined entry modifier characteristic",
                                                )
                                            },
                                        )?
                                    }
                                    Some(Field::Name(key))
                                        if matches!(
                                            key.as_str(),
                                            "TOTAL_HAND_SIZE" | "MAX_OPPONENT_DRAW"
                                        ) =>
                                    {
                                        use fineprint_dsl::expr::ValueExpressionAST;
                                        let memory = if key == "TOTAL_HAND_SIZE" {
                                            "game.handTotal"
                                        } else {
                                            "opponent.maxDrawnThisTurn"
                                        };
                                        crate::interp::eval_value(
                                            self,
                                            &self.linked_context(controller, object),
                                            &ValueExpressionAST::Memory(memory.into()),
                                        )
                                        .map_err(|e| failure(e.to_string()))?
                                    }
                                    Some(Field::Name(key)) if key == "SPELLS_CAST_THIS_TURN" => {
                                        let Some(Field::Predicate(filter)) =
                                            set.get("counterFilter")
                                        else {
                                            return Err(unsupported(
                                                "missing entry counter filter",
                                            ));
                                        };
                                        self.spells_cast_matching(controller, object, filter)?
                                    }
                                    Some(Field::Name(key)) if key == "CREATURES_DIED" => {
                                        let condition = match set.get("counterFilter") {
                                            Some(Field::Predicate(filter)) => Some(filter.clone()),
                                            None => None,
                                            _ => {
                                                return Err(unsupported(
                                                    "invalid entry counter filter",
                                                ));
                                            }
                                        };
                                        use fineprint_dsl::expr::{
                                            HistoryQuery, ValueExpressionAST,
                                        };
                                        let died =
                                            HistoryQuery::CreaturesDiedThisTurn { condition };
                                        crate::interp::eval_value(
                                            self,
                                            &self.linked_context(controller, object),
                                            &ValueExpressionAST::History(Box::new(died)),
                                        )
                                        .map_err(|e| failure(e.to_string()))?
                                    }
                                    // CR 614.12. Any number that is known as it enters.
                                    Some(Field::Name(key)) if key == "VALUE" => {
                                        let Some(Field::Value(value)) = set.get("counterValue")
                                        else {
                                            return Err(unsupported("missing entry counter value"));
                                        };
                                        let mut ctx = self.linked_context(controller, object);
                                        // CR 614.12. What it enters as a copy of, if anything.
                                        let copied = plan.copy.iter();
                                        let copied = copied
                                            .map(|(id, _)| crate::interp::Referent::Object(*id));
                                        ctx.bindings.insert("$copied".into(), copied.collect());
                                        crate::interp::eval_value(self, &ctx, value)
                                            .map_err(|e| failure(e.to_string()))?
                                    }
                                    Some(Field::Name(key))
                                        if matches!(
                                            key.as_str(),
                                            "LIFE_GAINED_THIS_TURN"
                                                | "LIFE_LOST_THIS_TURN"
                                                | "OPPONENT_LIFE_LOST"
                                        ) =>
                                    {
                                        use fineprint_dsl::expr::{
                                            HistoryQuery, PlayerSelectorAST, ValueExpressionAST,
                                        };
                                        let player = PlayerSelectorAST::Ref(
                                            if key == "OPPONENT_LIFE_LOST" {
                                                ReferenceAST::EachOpponent
                                            } else {
                                                ReferenceAST::Controller
                                            },
                                        );
                                        let history = if key == "LIFE_GAINED_THIS_TURN" {
                                            HistoryQuery::LifeGainedThisTurn { player }
                                        } else {
                                            HistoryQuery::LifeLostThisTurn { player }
                                        };
                                        crate::interp::eval_value(
                                            self,
                                            &self.linked_context(controller, object),
                                            &ValueExpressionAST::History(Box::new(history)),
                                        )
                                        .map_err(|e| {
                                            broken(format!("entry counter history: {e:?}"))
                                        })?
                                    }
                                    Some(Field::Name(key)) if key.starts_with("MATCHING_") => {
                                        use fineprint_dsl::expr::Zone;
                                        let zone = match key.as_str() {
                                            "MATCHING_PERMANENTS" => Zone::Battlefield,
                                            "MATCHING_GRAVEYARD" => Zone::Graveyard,
                                            "MATCHING_HAND" => Zone::Hand,
                                            _ => {
                                                return Err(unsupported(
                                                    "invalid entry counter zone",
                                                ));
                                            }
                                        };
                                        let Some(Field::Predicate(filter)) =
                                            set.get("counterFilter")
                                        else {
                                            return Err(unsupported(
                                                "missing entry counter filter",
                                            ));
                                        };
                                        base.as_deref().unwrap_or(self).entry_match_count(
                                            controller,
                                            object,
                                            zone,
                                            filter,
                                            (
                                                set.get("counterAggregate"),
                                                set.get("counterAttribute"),
                                                set.get("counterSourceKind"),
                                            ),
                                        )?
                                    }
                                    Some(Field::Name(key)) if chosen.contains_key(key) => {
                                        chosen[key]
                                    }
                                    // CR 702.82a. N is itself the number of objects chosen.
                                    Some(Field::Name(key))
                                        if let Some(n) = chosen.iter().find_map(|(from, n)| {
                                            (key.strip_suffix(".squared") == Some(from.as_str()))
                                                .then_some(*n)
                                        }) =>
                                    {
                                        n.saturating_mul(n)
                                    }
                                    None => 1,
                                    _ => {
                                        return Err(unsupported(
                                            "unknown entry counter multiplier",
                                        ));
                                    }
                                };
                                // CR 614.12. A fixed component plus a matching
                                // count is one placement. A zero multiplier
                                // still leaves the fixed counters in place.
                                let fixed = match set.get("counterBase") {
                                    Some(Field::Int(n)) if *n >= 0 => *n,
                                    None => 0,
                                    _ => return Err(unsupported("invalid fixed entry count")),
                                };
                                let placed =
                                    fixed.saturating_add(amount.saturating_mul(multiplier.max(0)));
                                if placed > 0 {
                                    plan.counters.push((kind.clone(), placed));
                                }
                            }
                        }
                        ReplacementOp::Choose { choice, store }
                            if super::event_clauses::land_type_domain(choice).is_some()
                                && matches!(
                                    choice.kind,
                                    fineprint_dsl::choice::ChoiceKind::CreatureType
                                        | fineprint_dsl::choice::ChoiceKind::CardType
                                ) =>
                        {
                            let value = Self::entry_land_type(c, controller, rule.source, choice)?;
                            let stored =
                                if choice.kind == fineprint_dsl::choice::ChoiceKind::CardType {
                                    crate::memory::ChoiceValue::CardType(value)
                                } else {
                                    crate::memory::ChoiceValue::CreatureType(value)
                                };
                            plan.values.push((store.clone(), stored, None));
                        }
                        ReplacementOp::Choose { choice, store }
                            if choice.kind == fineprint_dsl::choice::ChoiceKind::CreatureType =>
                        {
                            if let Some(why) = entry_type_fault(choice) {
                                return Err(unsupported(why));
                            }
                            let types: Vec<String> = match &choice.candidates {
                                // The most prevalent types among the cards of the selector.
                                Some(fineprint_dsl::choice::ChoiceCandidates::Selector(among)) => {
                                    let mut ctx = crate::interp::EvalContext::new(controller);
                                    ctx.source = Some(rule.source);
                                    // CR 607.2d. A player chosen just before, for this entry.
                                    for (key, value, _) in &plan.values {
                                        if let crate::memory::ChoiceValue::Player(p) = value {
                                            let of = vec![crate::interp::Referent::Player(*p)];
                                            ctx.linked.insert(key.clone(), of);
                                        }
                                    }
                                    let ids = crate::interp::select_objects(self, &ctx, among)
                                        .map_err(|e| failure(e.to_string()))?
                                        .items;
                                    crate::interp::most_common_types(self, &ids)
                                        .into_iter()
                                        .collect()
                                }
                                _ => {
                                    let types = self.vocabulary.subtypes_of("Creature");
                                    types.map(str::to_owned).collect()
                                }
                            };
                            if types.is_empty() && choice.candidates.is_some() {
                                continue;
                            }
                            let hidden = choice.hidden == Some(true);
                            let value = creature_type(c, controller, rule.source, types, hidden)?;
                            plan.values.push((
                                store.clone(),
                                crate::memory::ChoiceValue::CreatureType(value),
                                hidden.then_some(controller),
                            ));
                        }
                        ReplacementOp::Choose { choice, store }
                            if choice.kind == fineprint_dsl::choice::ChoiceKind::Color =>
                        {
                            use fineprint_dsl::choice::{ChoiceCandidates, ChoiceKind, ChoiceSpec};
                            let mut expected = ChoiceSpec::new(
                                fineprint_dsl::expr::PlayerSelectorAST::Ref(
                                    ReferenceAST::Controller,
                                ),
                                ChoiceKind::Color,
                            );
                            expected.candidates.clone_from(&choice.candidates);
                            let all: Vec<_> = fineprint_dsl::mana::Color::ALL
                                .into_iter()
                                .map(|color| color.letter().to_string())
                                .collect();
                            if **choice != expected {
                                return Err(broken("invalid entry color choice"));
                            }
                            let colors = match &choice.candidates {
                                None => all,
                                Some(ChoiceCandidates::Enum(list))
                                    if !list.is_empty() && list.iter().all(|v| all.contains(v)) =>
                                {
                                    list.clone()
                                }
                                _ => return Err(broken("invalid entry colors")),
                            };
                            let value = text(c, controller, rule.source, "COLOR", colors)?;
                            plan.values.push((
                                store.clone(),
                                crate::memory::ChoiceValue::Color(value),
                                None,
                            ));
                        }
                        ReplacementOp::Choose { choice, store }
                            if choice.kind == fineprint_dsl::choice::ChoiceKind::CardName =>
                        {
                            use fineprint_dsl::choice::{ChoiceKind, ChoiceSpec};
                            let mut expected = ChoiceSpec::new(
                                fineprint_dsl::expr::PlayerSelectorAST::Ref(
                                    ReferenceAST::Controller,
                                ),
                                ChoiceKind::CardName,
                            );
                            let filter = choice.card_name_type();
                            if filter.is_some() {
                                expected.candidates = choice.candidates.clone();
                            }
                            if **choice != expected {
                                return Err(unsupported("unsupported entry name constraint"));
                            }
                            let names = self.registered_face_names(filter);
                            let name = names
                                .first()
                                .cloned()
                                .ok_or_else(|| unsupported("no registered names"))?;
                            let response = ask(
                                c,
                                controller,
                                rule.source,
                                ChoicePayload::ChooseCardName,
                                ChoiceResponse::SubmitCardName { name },
                            )?;
                            let ChoiceResponse::SubmitCardName { name } = response else {
                                return Err(failure("expected a card name".into()));
                            };
                            if !names.contains(&name) {
                                return Err(super::refused(
                                    c,
                                    "expected an eligible registered card name",
                                ));
                            }
                            plan.values.push((
                                store.clone(),
                                crate::memory::ChoiceValue::CardName(name),
                                None,
                            ));
                        }
                        _ => return Err(unsupported("unsupported entry replacement")),
                    }
                    // CR 607.2d. What follows in the same ability can read what was chosen.
                    if at + 1 < rule.ability.replace_with.len() && plan.values.len() > known {
                        self.keep(object, &plan.values[known..]);
                        if let Some(base) = base.as_deref_mut() {
                            base.keep(object, &plan.values[known..]);
                        }
                    }
                }
                Ok(())
            };
            match apply() {
                Err(Interrupt::Error(ChoiceError::Definition(e))) => {
                    (controller, rules, plan) = undo;
                    let (guard, view) = guard.unzip();
                    if let (Some(base), Some(Some(view))) = (base.as_deref_mut(), view) {
                        *base = view;
                    }
                    let e = e
                        .of_ability(&rule.ability.base.ability_id)
                        .of_object(Some(rule.source));
                    self.leave_out(c, guard, Fault::Definition(e), None, None);
                }
                other => other?,
            }
        };
        let entry = Planning {
            object,
            controller,
            rules,
            used,
            plan,
        };
        Ok((entry, done))
    }

    /// CR 707.2, 707.5. Gives the entrant `id` the copiable `values` of what it copies, as a
    /// copy: that of a back face or a melded permanent has mana value 0 (CR 202.3b, 202.3c).
    pub(super) fn install_entry_copy(
        &mut self,
        id: ObjectId,
        values: &crate::layers::CopiableValues,
    ) -> Result<fineprint_base::ids::EffectId, Interrupt> {
        use crate::layers::{EffectOrigin, copiable_effect};
        let controller = self
            .permanents
            .get(id)
            .ok_or_else(|| failure("missing entrant".into()))?
            .controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let values = values.copy_with(&values.characteristics, &[]);
        let effect = copiable_effect(
            &values,
            None,
            controller,
            EffectOrigin::Resolved,
            timestamp,
            BTreeSet::from([id]),
        );
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))
    }

    /// CR 710.2, 710.4. Shows the other half of a flip card that enters flipped.
    fn enter_flipped(&mut self, id: ObjectId) -> Result<(), Interrupt> {
        let flips = self.parts(id).iter().any(|card| {
            self.defs
                .get(card)
                .is_some_and(|d| d.layout == fineprint_dsl::card::LayoutBehavior::Flip)
        });
        if flips {
            self.permanents
                .set_flipped(id, true)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    /// CR 707.2, 614.12. Makes the changes of a chosen form part of the copiable values of `id`.
    fn install_entry_form(
        &mut self,
        id: ObjectId,
        form: &[crate::layers::CopyException],
    ) -> Result<(), Interrupt> {
        if form.is_empty() {
            return Ok(());
        }
        let controller = self
            .permanents
            .get(id)
            .ok_or_else(|| failure("missing entrant".into()))?
            .controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = crate::layers::modification_effect(
            form,
            None,
            controller,
            crate::layers::EffectOrigin::Resolved,
            timestamp,
            BTreeSet::from([id]),
        );
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))?;
        Ok(())
    }

    /// CR 611.2c, 614.12. Makes `id` what the effect that moved it says from its entry on.
    /// The permanents in `world` that the entrant of `ctx` can exchange its text box with.
    fn text_partners(
        &self,
        world: &World,
        ctx: &crate::interp::EvalContext,
        filter: &fineprint_dsl::expr::PredicateAST,
    ) -> Vec<ObjectId> {
        let mut candidates = world.permanents.ids();
        candidates.retain(|&id| {
            Some(id) != ctx.source
                && self.permanents.get(id).is_some()
                && crate::interp::InterpEnv::object(world, id).is_some_and(|view| {
                    crate::interp::eval_predicate_object(world, ctx, filter, &view) == Ok(true)
                })
        });
        candidates
    }

    /// The copy effect `effect` on `id` ends when `id` is turned face down.
    fn end_copy_face_down(
        &mut self,
        id: ObjectId,
        effect: fineprint_base::ids::EffectId,
    ) -> Result<(), Interrupt> {
        let controller = self
            .live_controller(id)
            .ok_or_else(|| failure("missing entrant".into()))?;
        let face_up = serde_json::from_value(serde_json::json!({
            "pred":"COMPARE","cmp":"EQ","rhs":{"LITERAL":0},
            "lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                {"pred":"SAME_AS","ref":"SELF"},{"pred":"FACE_DOWN"}]}}}))
        .map_err(|e| failure(e.to_string()))?;
        let hook = crate::effects::ExpiryHook::WhilePredicateHolds(face_up);
        let ctx = self.linked_context(controller, id);
        self.expire_in_context(effect, hook, ctx);
        Ok(())
    }

    fn install_entry_changes(
        &mut self,
        id: ObjectId,
        changes: &[(
            fineprint_dsl::ability::Layer,
            crate::layers::LayerModification,
        )],
    ) -> Result<(), Interrupt> {
        for (layer, modification) in changes {
            self.install_entry_change(id, *layer, modification)?;
        }
        Ok(())
    }

    fn install_entry_change(
        &mut self,
        id: ObjectId,
        layer: fineprint_dsl::ability::Layer,
        modification: &crate::layers::LayerModification,
    ) -> Result<fineprint_base::ids::EffectId, Interrupt> {
        let controller = self
            .permanents
            .get(id)
            .ok_or_else(|| failure("missing entrant".into()))?
            .controller();
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let effect = crate::layers::ContinuousEffect {
            source: Some(id),
            controller,
            timestamp,
            layer,
            is_cda: false,
            origin: crate::layers::EffectOrigin::Resolved,
            affected: crate::layers::Affected::Objects([id].into()),
            modification: modification.clone(),
        };
        self.game
            .register_effect(effect, None)
            .map_err(|e| failure(e.to_string()))
    }

    /// Repeats in this planning world the departures of the permanents `held` that have left the
    /// live world, so that no later token of the batch sees or uses them (CR 614.13a).
    fn mirror_departures(&mut self, live: &World, held: &[ObjectId]) -> Result<(), Interrupt> {
        for &object in held {
            if live.permanents.get(object).is_some() || self.permanents.get(object).is_none() {
                continue;
            }
            let Some(record) = self.zones.object(object) else {
                continue;
            };
            let to = live
                .zones
                .object_of_card(record.card)
                .and_then(|id| live.zones.object(id))
                .map_or(ZoneKind::Graveyard, |o| o.zone.kind());
            let event = GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(to),
                cause: ZoneChangeCause::Sacrifice,
            };
            self.with_context(|ctx| ctx.execute(EventInstance::new(event)))
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }

    /// CR 614.12, 614.12a, 616.1g, 701.7b, 707.5, 707.6. How each token created by `report`
    /// enters, now that the replacements of its creation have applied. First the effects that change
    /// control settle under whom each token enters (CR 616.1b). The other choices are made in
    /// APNAP order of those players, in creation order within a player (CR 101.4). Each token is
    /// planned against `before`, the world without anything of the batch. Tokens a replacement put under
    /// another player's control are under it when this returns.
    ///
    /// The result is in creation order and has only the tokens that [`World::complete_entry`]
    /// has something to do for.
    pub(super) fn token_entries(
        &mut self,
        c: &mut ChoiceContext<'_>,
        before: &World,
        created: Vec<ObjectId>,
        enter: &crate::effects::TokenEntry,
    ) -> Result<Vec<(ObjectId, Entry)>, Interrupt> {
        if created.is_empty() {
            return Ok(vec![]);
        }
        let mut shared = before.rules_for(EventKind::Enters);
        shared.retain(|r| !r.self_only());
        let given = before.gives_entry_rules();
        let mut order = self.game.turn_order().to_vec();
        if let Some(i) = order
            .iter()
            .position(|p| Some(*p) == self.game.turn().active_player())
        {
            order.rotate_left(i);
        }
        let rank = |p: PlayerId| order.iter().position(|&q| q == p).unwrap_or(order.len());
        // In creation order, with the position in it.
        let mut waiting = Vec::new();
        for (i, &id) in created.iter().enumerate() {
            let Some(controller) = self.permanents.get(id).map(|p| p.controller()) else {
                continue;
            };
            let mut rules = self
                .face(id)
                .map_or_else(Vec::new, |f| own_entry_rules(id, controller, &f.abilities));
            rules.extend(shared.iter().cloned());
            if !enter.is_plain()
                || !rules.is_empty()
                || given
                || before.may_gain_entry_keyword(self.face(id), &Entry::default())
            {
                let mut entry = Planning::new(id, controller, rules, true);
                // CR 603.2e, 603.6d, 614.1c. The instruction that creates it comes first.
                entry.plan.tapped = enter.tapped;
                let counters = enter.counters.iter().map(|(k, n)| (k.clone(), *n));
                entry.plan.counters.extend(counters);
                waiting.push((i, entry));
            }
        }
        let mut plans = BTreeMap::new();
        if !waiting.is_empty() {
            let mut base = before.clone();
            waiting.sort_by_key(|(i, e)| (rank(e.controller), *i));
            let mut settled = Vec::new();
            for (i, entry) in waiting {
                let (entry, _) =
                    self.advance_entry(c, entry, Some(&mut base), Advance::SettleControl, None)?;
                settled.push((i, entry));
            }
            // CR 616.1f. A later replacement can still make a control effect applicable. The
            // rest of that plan then takes its place among those of the new controller.
            while let Some(next) =
                (0..settled.len()).min_by_key(|&n| (rank(settled[n].1.controller), settled[n].0))
            {
                let (i, entry) = settled.remove(next);
                let (entry, done) =
                    self.advance_entry(c, entry, Some(&mut base), Advance::WhileController, None)?;
                if !done {
                    settled.push((i, entry));
                } else if !entry.plan.is_unchanged() {
                    plans.insert(entry.object, entry.plan);
                }
            }
        }
        // CR 111.2, 616.1b. It enters under that player's control; its owner stays the same.
        let turn = self.game.turn().turn_number();
        for (&id, plan) in &plans {
            if let Some(player) = plan.controller
                && self.permanents.get(id).is_some()
            {
                self.zones
                    .set_controller(id, player)
                    .map_err(|e| failure(e.to_string()))?;
                self.permanents
                    .set_controller(id, player, turn)
                    .map_err(|e| failure(e.to_string()))?;
            }
        }
        // CR 111.3, 306.5b, 310.4b, 310.9a, 707.2. A token that nothing modified still enters
        // with its intrinsic counters or needs a battle protector.
        let values = self.evaluated_permanents(&created);
        let mut entries = Vec::new();
        for id in created {
            if let Some(plan) = plans.remove(&id) {
                entries.push((id, plan));
                continue;
            }
            let Some(live) = values.get(&id) else {
                continue;
            };
            let types = &live.characteristics.card_types;
            let battle = types.contains("Battle");
            if !battle && !types.contains("Luminary") {
                continue;
            }
            // CR 707.2. A type that another continuous effect adds is not copiable.
            let own = self.copiable_characteristics(id)?;
            if battle || own.card_types.contains("Luminary") && own.loyalty.is_some_and(|n| n > 0) {
                let plan = Entry {
                    token: true,
                    ..Entry::default()
                };
                entries.push((id, plan));
            }
        }
        Ok(entries)
    }

    /// The characteristics of `id` after layer 1 (CR 707.2).
    fn copiable_characteristics(
        &self,
        id: ObjectId,
    ) -> Result<crate::objects::Characteristics, Interrupt> {
        let board = Board::of(self);
        let env = GameEnvironment::new(&self.game, &board);
        Ok(
            crate::layers::copiable_values(self.game.effects(), &env, id)
                .map_err(|e| failure(e.to_string()))?
                .characteristics,
        )
    }

    // CR 122.6a. Keep the placement actor through both replacement
    // selection and the resulting trigger check. Restore it on suspension.
    pub(super) fn place_counters_as(
        &mut self,
        c: &mut ChoiceContext<'_>,
        actor: PlayerId,
        object: ObjectId,
        kind: String,
        amount: i64,
    ) -> Result<(), Interrupt> {
        let event = GameEvent::AddCounters {
            target: CounterTarget::Object(object),
            kind,
            amount,
        };
        self.place_all_as(c, actor, vec![event])
    }

    fn place_all_as(
        &mut self,
        c: &mut ChoiceContext<'_>,
        actor: PlayerId,
        counters: Vec<GameEvent>,
    ) -> Result<(), Interrupt> {
        let previous = self.play.hooks.counter_actor.replace(actor);
        let result = self.emit(c, EventBatch::from_events(counters));
        self.play.hooks.counter_actor = previous;
        result.map(|_| ())
    }

    /// [`World::complete_entry`] of the tokens of one creation. Their counters go on together, in
    /// one batch per run of tokens with the same controller (CR 122.6a).
    pub(super) fn complete_token_entries(
        &mut self,
        c: &mut ChoiceContext<'_>,
        tokens: Vec<(ObjectId, Entry)>,
    ) -> Result<(), Interrupt> {
        let mut placed: Vec<(PlayerId, Vec<GameEvent>)> = Vec::new();
        for (id, plan) in tokens {
            if self.permanents.get(id).is_none() {
                continue;
            }
            let counters = self.complete_status(c, id, plan)?;
            if counters.is_empty() {
                continue;
            }
            let actor = self
                .live_controller(id)
                .ok_or_else(|| failure("entry counter controller".into()))?;
            let events = counters
                .into_iter()
                .map(|(kind, amount)| GameEvent::AddCounters {
                    target: CounterTarget::Object(id),
                    kind,
                    amount,
                });
            match placed.last_mut() {
                Some((player, all)) if *player == actor => all.extend(events),
                _ => placed.push((actor, events.collect())),
            }
        }
        for (actor, counters) in placed {
            self.place_all_as(c, actor, counters)?;
        }
        Ok(())
    }

    pub(super) fn complete_entry(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        plan: Entry,
    ) -> Result<(), Interrupt> {
        for (kind, amount) in self.complete_status(c, id, plan)? {
            let actor = self
                .live_controller(id)
                .ok_or_else(|| failure("entry counter controller".into()))?;
            self.place_counters_as(c, actor, id, kind, amount)?;
        }
        Ok(())
    }

    /// Carries out `plan` for the entrant `id`, except for the counters that it enters with, which
    /// are the result.
    fn complete_status(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        plan: Entry,
    ) -> Result<Vec<(String, i64)>, Interrupt> {
        let combined = |face: &fineprint_dsl::card::CardFaceDSL| {
            face.face_kind == fineprint_dsl::card::FaceKind::MeldResult
        };
        if let Some((_, partner)) = self.play.melding
            && self
                .own_definition(id)
                .is_some_and(|d| d.faces.iter().any(combined))
        {
            // CR 614.12, 701.42a. It enters with its combined face up, which gives its counters.
            self.unite(id, partner)?;
        }
        if plan.transformed {
            // CR 701.27h. It enters with its back face up; it does not transform.
            self.permanents
                .get_mut(id)
                .map_err(|e| failure(e.to_string()))?
                .transformed = true;
        }
        if plan.flipped {
            self.enter_flipped(id)?;
        }
        if plan.tapped {
            // CR 110.5b, 603.2e. It enters tapped; it does not become tapped, so no Tap event.
            self.permanents
                .set_tapped(id, true)
                .map_err(|e| failure(e.to_string()))?;
        }
        let copied_from = plan.copy.as_ref().map(|(copied, _)| *copied);
        if let Some((copied, values)) = plan.copy {
            let effect = self.install_entry_copy(id, &values)?;
            if plan.copy_ends {
                // CR 614.12. A resolving permanent spell carries out no instruction.
                let controller = self
                    .live_controller(id)
                    .ok_or_else(|| failure("missing entrant".into()))?;
                self.expire_mana_benefit(
                    effect,
                    controller,
                    crate::effects::ExpiryHook::EndOfTurnCleanup,
                );
            }
            if plan.copy_until_down {
                self.end_copy_face_down(id, effect)?;
            }
            // CR 707.2. The original can have left in the same batch; its values stay.
            if self.zones.object(copied).is_some() {
                self.execute_one(GameEvent::BecomeCopy { object: id, copied })?;
            }
            if plan.exile_copied {
                self.exile_copied_card(id, copied)?;
            }
        }
        self.install_entry_form(id, &plan.form)?;
        self.install_entry_changes(id, &plan.becomes)?;
        if let (Some(other), Some(text)) = (plan.exchanged, &plan.given_text)
            && self.permanents.get(other).is_some()
        {
            self.install_entry_change(other, fineprint_dsl::ability::Layer::L3, text)?;
        }
        // CR 614.12, 732.1. Commit the designation only if the
        // permanent entered. Simultaneous entries cannot restart day.
        if plan.begin_day {
            use crate::designations::{DayNight, DesignationHost, set_day_night_to};
            if self.day_night() == DayNight::Neither {
                set_day_night_to(self, DayNight::Day)?;
            }
        }
        for name in &plan.grants {
            self.grant_entry_keyword(id, name)?;
        }
        for ability in &plan.this_turn {
            let controller = self
                .live_controller(id)
                .ok_or_else(|| failure("missing entrant".into()))?;
            let ctx = self.linked_context(controller, id);
            let given = self.given_ability(&ctx, ability)?;
            let effect =
                self.install_entry_change(id, fineprint_dsl::ability::Layer::L6, &given)?;
            self.expire_mana_benefit(
                effect,
                controller,
                crate::effects::ExpiryHook::EndOfTurnCleanup,
            );
        }
        if plan.prepared {
            self.prepare_permanent(id, false)?;
        }
        if plan.attacking {
            self.put_attacking(c, &[id], None)?;
        }
        self.play.hooks.entered_then.extend(plan.then);
        if let Some(host) = plan.attached.filter(|h| self.permanents.get(*h).is_some()) {
            self.attach_entrant(id, AttachTarget::Permanent(host))?;
        }
        self.keep(id, &plan.values);
        // CR 707.5. Its abilities can name the permanent that it copied, if that is still there.
        if let Some(copied) = copied_from {
            self.note_objects_for(Some(id), super::instructions::ENTRY_COPIED, &[copied])?;
        }
        for (key, n) in plan.counts {
            // CR 702.136a. Each instance that declined a counter grants haste.
            if n == 0 && key.starts_with("riot.counter.") {
                self.grant_entry_keyword(id, "haste")?;
            }
            self.memories
                .get_mut_or_default(id)
                .set_choice(&key, crate::memory::ChoiceValue::Number(n));
        }
        // CR 306.5b, CR 310.4b, CR 614.12. The resulting face (including
        // any as-enters copy) supplies printed values, not current counters.
        let mut counters = plan.counters;
        if let Some(view) = crate::interp::InterpEnv::object(self, id) {
            let face = view.characteristics;
            if face.card_types.contains("Creature") {
                counters.extend(plan.creature_counters);
            }
            let numbered = ["Luminary", "Battle"]
                .iter()
                .any(|t| face.card_types.contains(*t));
            let copiable = if plan.token && numbered {
                Some(self.copiable_characteristics(id)?.card_types)
            } else {
                None
            };
            let own = |t: &str| copiable.as_ref().is_none_or(|s| s.contains(t));
            if face.card_types.contains("Luminary")
                && own("Luminary")
                && let Some(n) = face.loyalty
                && n > plan.loyalty_reduction
            {
                counters.push(("loyalty".into(), n.saturating_sub(plan.loyalty_reduction)));
            }
            if face.card_types.contains("Battle") {
                let controller = view.controller.unwrap_or(view.owner);
                self.choose_entry_protector(c, id, controller, face.subtypes.contains("Siege"))?;
                if let Some(n) = face.defense.filter(|&n| n > 0 && own("Battle")) {
                    counters.push(("defense".into(), n));
                }
            }
        }
        // CR 122.6a, 616.1. All counters of one kind go on in one event, whatever gave them.
        let mut merged: Vec<(String, i64)> = Vec::new();
        for (kind, n) in counters {
            match merged.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, total)) => *total = total.saturating_add(n),
                None => merged.push((kind, n)),
            }
        }
        Ok(merged)
    }
    // CR 310.9a, CR 310.12a. Bind the protector to the new identity
    // before entry observers run. CR 310.11 handles no legal protector.
    fn choose_entry_protector(
        &mut self,
        c: &mut ChoiceContext<'_>,
        id: ObjectId,
        controller: PlayerId,
        siege: bool,
    ) -> Result<(), Interrupt> {
        let players: Vec<_> = self
            .game
            .turn_order()
            .iter()
            .copied()
            .filter(|&p| {
                self.influence(controller, p)
                    && self.sba_env.can_be_protector(id, p)
                    && if siege {
                        crate::casting::CastState::are_opponents(self, controller, p)
                    } else {
                        p == controller
                    }
            })
            .collect();
        let player = match players.as_slice() {
            [] => return Ok(()),
            [only] => *only,
            [first, ..] => {
                let default = ChoiceResponse::SubmitPlayer { player: *first };
                let ChoiceResponse::SubmitPlayer { player } = ask_with_reason(
                    c,
                    controller,
                    id,
                    ChoicePayload::ChoosePlayer { players },
                    default,
                    "CR 310.12a",
                )?
                else {
                    return Err(failure("expected battle protector".into()));
                };
                player
            }
        };
        self.sba_env.set_battle_protector(id, player);
        Ok(())
    }
}

#[cfg(test)]
mod entry_tests {
    use super::super::host_tests::{with_choices, world};
    use super::*;
    use crate::api::test_support::{P1, P2};
    use crate::casting::{CastKind, CastRequest, CastState, Proposal};
    use crate::choice::{ChoiceSession, Status};
    use fineprint_dsl::card::CardFaceDSL;
    use serde_json::json;
    fn face(w: &mut World, id: ObjectId) -> &mut CardFaceDSL {
        let card = w.zones.object(id).unwrap().card;
        &mut Arc::make_mut(&mut w.defs).get_mut(&card).unwrap().faces[0]
    }

    /// REQ-EVENT-001. CR 614.6, 701.9. Self-discard, opposing
    /// instruction and cleanup share a move cause but differ in who
    /// controlled the instruction, if there was one.
    #[test]
    fn req_event_001_opposing_discard_is_not_a_cost_or_cleanup() {
        for by in [Some(P1), Some(P2), None] {
            let (mut w, source) = world(1, 1);
            let object = w.zones.contents(ZoneId::Hand(P1))[0];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w, object).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.discard","functionsIn":["HAND"],
                "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},
                "filters":{"from":"HAND","to":"GRAVEYARD","opposingDiscard":true}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"BATTLEFIELD",
                    "entryCount":3,"entryKind":"charge"}}]
            }]))
            .unwrap();
            let mut choices = ChoiceContext::auto_default();
            if let Some(by) = by {
                let who = if by == P1 {
                    "CONTROLLER"
                } else {
                    "EACH_OPPONENT"
                };
                let discard = serde_json::from_value(json!({"op":"DISCARD",
                    "player":{"ref":who},"count":{"LITERAL":1}}))
                .unwrap();
                let ctx = w.linked_context(by, source);
                w.instruction(&mut choices, &ctx, &discard).unwrap();
            } else {
                w.emit(
                    &mut choices,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object,
                        request: MoveRequest::new(ZoneKind::Graveyard),
                        cause: ZoneChangeCause::Discard,
                    }]),
                )
                .unwrap();
            }
            let now = w.zones.object_of_card(card).unwrap();
            assert!(w.play.hooks.discard_actor.is_none());
            if by == Some(P2) {
                assert_eq!(w.permanents.get(now).unwrap().controller(), P1);
                assert_eq!(w.events.markers().counter(now, "charge"), 3);
            } else {
                assert_eq!(w.zones.object(now).unwrap().zone, ZoneId::Graveyard(P1));
            }
        }
    }

    fn entry_price(w: &mut World, object: ObjectId, n: u32, discard: bool) -> CardId {
        let card = w.zones.object(object).unwrap().card;
        face(w, object).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"entryFee",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{
                "entryPayment":if discard {"DISCARD"} else {"SACRIFICE"},
                "paymentCount":n, "mayDecline":discard,
                "paymentFilter":{"pred":"HAS_CARD_TYPE","value":{"name":"Creature"}}
            }}]
        }]))
        .unwrap();
        card
    }

    /// REQ-EVENT-001. CR 614.6, 614.13a. An incomplete payment
    /// cannot consume part of the group, nor another departing object.
    #[test]
    fn req_event_001_entry_price_reserves_movers_and_requires_full_payment() {
        for (n, moving, token) in [
            (1, false, false),
            (2, false, false),
            (1, true, false),
            (1, false, true),
            (2, false, true),
            (1, true, true),
        ] {
            let (mut w, fodder) = world(1, 0);
            face(&mut w, fodder).card_types = vec!["Creature".into()];
            let object = w.library(P1)[0];
            let mut card = entry_price(&mut w, object, n, false);
            let mut events = vec![if token {
                card = w.issue_token(w.defs.get(&card).unwrap().clone()).unwrap();
                GameEvent::CreateToken {
                    card,
                    owner: P1,
                    controller: Some(P1),
                }
            } else {
                GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                }
            }];
            if moving {
                events.push(GameEvent::ZoneChange {
                    object: fodder,
                    request: MoveRequest::new(ZoneKind::Hand),
                    cause: ZoneChangeCause::Other,
                });
            }
            w.emit(
                &mut ChoiceContext::auto_default(),
                EventBatch::from_events(events),
            )
            .unwrap();
            let paid = !moving && n == 1;
            let destination = w
                .zones
                .object_of_card(card)
                .and_then(|id| w.zones.object(id))
                .map(|o| o.zone);
            let expected = if paid {
                Some(ZoneId::Battlefield)
            } else if token {
                None
            } else {
                Some(ZoneId::Graveyard(P1))
            };
            assert_eq!(destination, expected, "{n} {moving} {token}");
            assert_eq!(w.permanents.get(fodder).is_some(), !moving && !paid);
            assert_eq!(
                w.zones.contents(ZoneId::Hand(P1)).len(),
                usize::from(moving)
            );
        }
    }

    /// REQ-EVENT-001. CR 614.13a, 701.9. A declined private
    /// payment keeps the hand intact. Both decisions replay identically.
    #[test]
    fn req_event_001_entry_price_private_discard() {
        for pay in [false, true] {
            let (mut w, _) = world(1, 1);
            let object = w.library(P1)[0];
            let hand = w.zones.contents(ZoneId::Hand(P1))[0];
            face(&mut w, hand).card_types = vec!["Creature".into()];
            let card = entry_price(&mut w, object, 1, true);
            let run = move |world: &mut World, c: &mut ChoiceContext<'_>| {
                world.put_onto_battlefield(c, P1, object)?;
                Ok(())
            };
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let req = session.pending().unwrap();
            assert!(req.hidden);
            assert_eq!((req.chooser, req.min, req.max), (P1, 0, 1));
            let id = req.request_id;
            session
                .submit(
                    id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: if pay { vec![hand] } else { vec![] },
                    },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected entry payment")
            };
            let now = state.zones.object_of_card(card).unwrap();
            assert_eq!(state.permanents.get(now).is_some(), pay);
            assert_eq!(state.zones.contents(ZoneId::Hand(P1)).is_empty(), pay);
            let replay = ChoiceSession::replay(w, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-EVENT-001, REQ-LAYER-001. CR 614.12, 616.1c, 707.2, 707.5, 707.9.
    #[test]
    fn req_event_001_entry_copy_survives_departure_and_replays() {
        use crate::interp::InterpEnv;
        for (from_yard, take) in [(false, false), (false, true), (true, true)] {
            let (mut world, source) = world(2, 0);
            let object = world.library(P1)[0];
            let card = world.zones.object(object).unwrap().card;
            let source = if from_yard {
                let id = world.library(P1)[1];
                world
                    .move_card(id, ZoneKind::Graveyard, None, ZoneChangeCause::Other)
                    .unwrap()
            } else {
                source
            };
            let src = face(&mut world, source);
            src.card_types = vec!["Artifact".into()];
            src.subtypes.clear();
            src.power = None;
            src.toughness = None;
            src.abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.entry",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2}}]
            },{
                "kind":"STATIC","abilityId":"test.static",
                "effects":[{"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_ABILITY","ability":{"kind":"KEYWORD","keyword":"FLYING","abilityId":"test.acquired"}}}]
            }])).unwrap();
            let dst = face(&mut world, object);
            dst.card_types = vec!["Land".into()];
            dst.subtypes.clear();
            dst.power = None;
            dst.toughness = None;
            dst.abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.copy","optional":true,"tierHint":"COPY_ETB",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"COPY_ENTRY","selector":{"zones":[if from_yard {"GRAVEYARD"}else{"BATTLEFIELD"}],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}},"except":{"addCardTypes":["Enchantment"]},"entryCounters":{"charge":{"LITERAL":3},"quest":"X"},"grants":[{"kind":"KEYWORD","abilityId":"test.added","keyword":"INDESTRUCTIBLE"}],"tapped":true}]
            }])).unwrap();
            let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
                state.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object,
                        request: MoveRequest::new(ZoneKind::Battlefield),
                        cause: ZoneChangeCause::Other,
                    }]),
                )?;
                Ok(())
            };
            // The fixture creates the resident permanent directly. As its
            // definition now includes a static effect it needs an entry stamp.
            if !from_yard {
                world
                    .game
                    .stamp_object(source, crate::layers::StampReason::EntersZone)
                    .unwrap();
            }
            world.rebuild_statics().unwrap();
            let mut session = ChoiceSession::start(world.clone(), run).unwrap();
            let req = session.pending().expect("optional copy");
            assert_eq!((req.chooser, req.min, req.max), (P1, 0, 1));
            session
                .submit(
                    req.request_id,
                    ChoiceResponse::SubmitObjectSelection {
                        objects: if take { vec![source] } else { vec![] },
                    },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("unfinished entry: {:?}", session.pending())
            };
            let mut live = state.clone();
            let now = live.zones.object_of_card(card).unwrap();
            let verify = |w: &World| {
                let view = w.object(now).unwrap();
                assert_eq!(view.characteristics.card_types.contains("Artifact"), take);
                assert_eq!(
                    view.characteristics.card_types.contains("Enchantment"),
                    take
                );
                assert_eq!(view.characteristics.card_types.contains("Land"), !take);
                assert_eq!(
                    view.counters.get("charge").copied().unwrap_or_default(),
                    if take { 5 } else { 0 }
                );
                assert!(!view.counters.contains_key("quest"));
                assert_eq!(view.tapped, take);
                assert_eq!(
                    view.characteristics
                        .abilities
                        .iter()
                        .any(|a| a.base().ability_id == "test.acquired"),
                    take
                );
                assert_eq!(
                    view.characteristics
                        .abilities
                        .iter()
                        .any(|a| a.base().ability_id == "test.added"),
                    take
                );
            };
            verify(&live);
            live.move_card(source, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            verify(&live);
            let replay = ChoiceSession::replay(world, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-EVENT-001. CR 614.12, 732.1, 732.1a.
    #[test]
    fn req_event_001_entry_starts_day_only_from_neither() {
        use crate::designations::{DayNight, DesignationHost};
        use crate::interp::InterpEnv;
        for (initial, expected, n) in [
            (DayNight::Neither, DayNight::Day, 1),
            (DayNight::Day, DayNight::Day, 1),
            (DayNight::Night, DayNight::Night, 2),
        ] {
            let (mut w, _) = world(1, 0);
            w.set_day_night(initial);
            let object = w.library(P1)[0];
            face(&mut w, object).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entry.day",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"beginDayIfNeither":true}}]
            }]))
            .unwrap();
            assert!(
                World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, object)
                    .unwrap()
            );
            assert_eq!(w.day_night(), expected);
            assert_eq!(w.condition_fact(P1, "game.dayNight"), Some(n));
        }
    }

    /// REQ-EVENT-001, REQ-LAYER-005. An entry grant has no keyword
    /// counter and does not follow the card through a subsequent zone change.
    #[test]
    fn req_event_001_entry_keyword_uses_the_paid_spell_history() {
        for paid in [true, false] {
            let (mut w, _) = world(1, 0);
            let obj = w.library(P1)[0];
            let spell = w
                .move_card(obj, ZoneKind::Stack, Some(P1), ZoneChangeCause::Other)
                .unwrap();
            let card = w.zones.object(spell).unwrap().card;
            face(&mut w,spell).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entryGrant",
                "condition":{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.kicker"},"rhs":{"LITERAL":1}},
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"grantKeyword":"flying","counterKind":"charge","counterCount":2}}]
            }])).unwrap();
            w.memories
                .get_mut_or_default(spell)
                .set_spell_history(crate::memory::SpellHistory {
                    costs_paid: if paid { vec!["kicker".into()] } else { vec![] },
                    ..Default::default()
                });
            assert!(
                w.put_onto_battlefield(&mut ChoiceContext::auto_default(), P1, spell)
                    .unwrap()
            );
            let entrant = w.zones.object_of_card(card).unwrap();
            let view = crate::interp::InterpEnv::object(&w, entrant).unwrap();
            assert_eq!(
                view.counters.get("charge").copied().unwrap_or(0),
                if paid { 2 } else { 0 }
            );
            assert!(!view.counters.contains_key("flying"));
            assert_eq!(
                view.characteristics
                    .abilities
                    .iter()
                    .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="FLYING")),
                paid
            );
            let exiled = w
                .move_card(entrant, ZoneKind::Exile, None, ZoneChangeCause::Other)
                .unwrap();
            assert!(
                w.put_onto_battlefield(&mut ChoiceContext::auto_default(), P1, exiled)
                    .unwrap()
            );
            let returned =
                crate::interp::InterpEnv::object(&w, w.zones.object_of_card(card).unwrap())
                    .unwrap();
            assert!(
                !returned
                    .characteristics
                    .abilities
                    .iter()
                    .any(|a| matches!(a,AbilityAST::Keyword(k) if k.keyword=="FLYING"))
            );
        }
    }

    /// REQ-EVENT-001. CR 601.2i, 614.12. Moving to the stack alone is not casting.
    #[test]
    fn req_event_001_entry_counter_from_hand() {
        for (from, caster, cast, expected) in [
            (ZoneKind::Hand, P1, true, 2),
            (ZoneKind::Hand, P2, true, 0),
            (ZoneKind::Hand, P1, false, 0),
            (ZoneKind::Exile, P1, true, 0),
        ] {
            let (mut w, _) = world(1, 0);
            let obj = w.library(P1)[0];
            let origin = w
                .move_card(obj, from, None, ZoneChangeCause::Other)
                .unwrap();
            let spell = w
                .move_card(
                    origin,
                    ZoneKind::Stack,
                    Some(caster),
                    ZoneChangeCause::Other,
                )
                .unwrap();
            face(&mut w,spell).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entryOwn",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"},"filters":{"caster":"CONTROLLER","fromCasterHand":true}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2}}]
            }])).unwrap();
            w.memories
                .get_mut_or_default(spell)
                .set_spell_history(crate::memory::SpellHistory::default());
            if cast {
                let view = crate::interp::InterpEnv::object(&w, spell).unwrap();
                w.play.cast.push((caster, view));
            }
            // move_card executes an already planned event directly. Use the
            // effect host for the one move whose replacement we are testing.
            let card = w.zones.object(spell).unwrap().card;
            assert!(
                w.put_onto_battlefield(&mut ChoiceContext::auto_default(), P1, spell)
                    .unwrap()
            );
            let now = w.zones.object_of_card(card).unwrap();
            let view = crate::interp::InterpEnv::object(&w, now).unwrap();
            assert_eq!(
                view.counters.get("charge").copied().unwrap_or(0),
                expected,
                "{from:?} {caster:?} {cast}"
            );
        }
    }

    /// REQ-EVENT-001, REQ-CORE-004. Filter privately, publish only an accepted reveal.
    #[test]
    fn req_event_001_private_reveal_for_entry() {
        for (eligible, pay) in [(true, true), (true, false), (false, false)] {
            let (mut world, _) = world(1, 2);
            let object = world.library(P1)[0];
            let card = world.zones.object(object).unwrap().card;
            let hand = world.zones.contents(ZoneId::Hand(P1));
            face(&mut world, hand[0]).card_types =
                vec![if eligible { "Artifact" } else { "Land" }.into()];
            face(&mut world, hand[1]).card_types = vec!["Land".into()];
            face(&mut world,object).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entryReveal",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapUnlessReveal":{"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}}}]
            }])).unwrap();
            let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
                state.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object,
                        request: MoveRequest::new(ZoneKind::Battlefield),
                        cause: ZoneChangeCause::Other,
                    }]),
                )?;
                Ok(())
            };
            let mut session = ChoiceSession::start(world.clone(), run).unwrap();
            if eligible {
                let req = session.pending().unwrap();
                assert!(req.hidden);
                assert_eq!((req.chooser, req.min, req.max), (P1, 0, 1));
                let request_id = req.request_id;
                session
                    .submit(
                        request_id,
                        ChoiceResponse::SubmitObjectSelection {
                            objects: if pay { vec![hand[0]] } else { vec![] },
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected reveal prompt")
            };
            let now = state.zones.object_of_card(card).unwrap();
            assert_eq!(state.permanents.get(now).unwrap().status().tapped, !pay);
            assert_eq!(state.zones.contents(ZoneId::Hand(P1)), hand);
            for (index, id) in hand.into_iter().enumerate() {
                assert_eq!(
                    state
                        .play
                        .knowledge
                        .known_to(&state.zones, id)
                        .unwrap()
                        .contains(&P2),
                    pay && index == 0
                );
            }
            let replay = ChoiceSession::replay(world, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-EVENT-001, REQ-DSL-011. CR 201.4. A land face is not
    /// eligible for a nonland name, even when it sorts first.
    #[test]
    fn req_event_001_name_eligibility_is_per_face() {
        let (mut w, _) = world(1, 0);
        let id = w.library(P1)[0];
        let card = w.zones.object(id).unwrap().card;
        let def = face(&mut w, id);
        def.name = "Synthetic Vessel".into();
        def.card_types = vec!["Artifact".into()];
        def.abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.name",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"chosenName","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"CARD_NAME",
                "candidates":{"SELECTOR":{"op":"NOT","condition":{"pred":"HAS_CARD_TYPE","value":{"name":"Land"}}}}}}]
        }])).unwrap();
        let mut both = w.defs[&card].clone();
        let mut back = both.faces[0].clone();
        back.card_types = vec!["Land".into()];
        back.name = "Synthetic Area".into();
        both.faces.push(back);
        w.catalog = Arc::new([(both.card_def_id.clone(), both)].into());
        assert_eq!(w.agenda_names().len(), 2);
        World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, id).unwrap();
        let now = w.zones.object_of_card(card).unwrap();
        assert_eq!(
            w.memories.get(now).and_then(|m| m.choice("chosenName")),
            Some(&crate::memory::ChoiceValue::CardName(
                "Synthetic Vessel".into()
            ))
        );
    }

    /// REQ-EVENT-001, REQ-DSL-011. One mode per chosen kind. Reject
    /// duplicate indices and apply each selected keyword counter once.
    #[test]
    fn req_event_001_entry_counter_choice_keeps_requested_distinct_kinds() {
        let (mut w, _) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        face(&mut w,object).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.counterChoice",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"CHOOSE","store":"entry.counterKinds",
                "choice":{"kind":"MODE","min":{"LITERAL":2},"max":{"LITERAL":2},
                "chooser":{"ref":"CONTROLLER"},"candidates":{"ENUM":["reach","flying","lifelink"]}}},
                {"op":"MODIFY_EVENT","set":{"counterKindFrom":"entry.counterKinds","counterCount":1}}]
        }])).unwrap();
        let mut session = ChoiceSession::start(w, move |w, c| {
            w.put_onto_battlefield(c, P1, object)?;
            Ok(())
        })
        .unwrap();
        let req = session.pending().expect("counter choice");
        assert_eq!((req.min, req.max, req.chooser), (2, 2, P1));
        let id = req.request_id;
        assert!(
            session
                .submit(id, ChoiceResponse::SelectModes { modes: vec![0, 0] })
                .is_err()
        );
        session
            .submit(id, ChoiceResponse::SelectModes { modes: vec![2, 0] })
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("unfinished entry: {:?}", session.pending())
        };
        let now = state.zones.object_of_card(card).unwrap();
        for (kind, count) in [("reach", 1), ("flying", 0), ("lifelink", 1)] {
            assert_eq!(state.events.markers().counter(now, kind), count);
        }
    }

    // REQ-EVENT-001. CR 122.6a. The placement actor is distinct
    // from the permanent's controller. On entry the controller puts
    // counters even when the outer instruction belongs to another player.
    #[test]
    fn req_event_001_counter_amount_depends_on_placement_actor() {
        let (mut w, source) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        face(&mut w,source).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.by-player",
            "match":{"event":"COUNTERS_PUT","filters":{"byPlayer":{"pred":"SAME_AS","ref":"CONTROLLER"}},
                "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
        }])).unwrap();
        face(&mut w, object).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.entry",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":3}}]
        }]))
        .unwrap();
        let mut choices = ChoiceContext::auto_default();
        w.play.hooks.counter_actor = Some(P2);
        w.put_onto_battlefield(&mut choices, P1, object).unwrap();
        let recipient = w.zones.object_of_card(card).unwrap();
        assert_eq!(w.events.markers().counter(recipient, "charge"), 6);
        assert_eq!(w.play.hooks.counter_actor, Some(P2));
        w.play.hooks.counter_actor = None;
        let put=serde_json::from_value(json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"charge","count":{"LITERAL":2}})).unwrap();
        for (by, total) in [(P2, 8), (P1, 12)] {
            let ctx = w.linked_context(by, recipient);
            w.instruction(&mut choices, &ctx, &put).unwrap();
            assert_eq!(w.events.markers().counter(recipient, "charge"), total);
            assert_eq!(w.play.hooks.counter_actor, None);
        }
        w.permanents.set_controller(recipient, P2, 2).unwrap();
        w.place_counters_as(&mut choices, P1, recipient, "charge".into(), 2)
            .unwrap();
        assert_eq!(w.events.markers().counter(recipient, "charge"), 14);
    }

    /// REQ-EVENT-001. CR 614.16. Counters put as a cost, by combat damage or by a turn-based
    /// action aren't put by an effect; those of an instruction and of an entry are.
    #[test]
    fn req_event_001_only_effects_put_more_counters() {
        let (mut w, source) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        face(&mut w, source).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.effect",
            "match":{"event":"COUNTERS_PUT","filters":{"effect":true},
                "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
        }]))
        .unwrap();
        face(&mut w, object).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.entry",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":3}}]
        }]))
        .unwrap();
        let mut choices = ChoiceContext::auto_default();
        w.put_onto_battlefield(&mut choices, P1, object).unwrap();
        let id = w.zones.object_of_card(card).unwrap();
        let count = |w: &World| w.events.markers().counter(id, "charge");
        assert_eq!(count(&w), 6);
        let put = serde_json::from_value(json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},
            "kind":"charge","count":{"LITERAL":1}}))
        .unwrap();
        let ctx = w.linked_context(P2, id);
        w.instruction(&mut choices, &ctx, &put).unwrap();
        assert_eq!(count(&w), 8);
        w.play.hooks.counter_cost = true;
        w.place_counters_as(&mut choices, P1, id, "charge".into(), 1)
            .unwrap();
        assert_eq!(count(&w), 9);
        w.play.hooks.counter_cost = false;
        let turn = EventBatch::from_events(vec![GameEvent::AddCounters {
            target: CounterTarget::Object(id),
            kind: "charge".into(),
            amount: 1,
        }]);
        w.emit(&mut choices, turn).unwrap();
        assert_eq!(count(&w), 10);
    }

    /// REQ-EVENT-001, REQ-DSL-010. CR 101.2, 608.2d, 614.6, 616.1f.
    /// One choice, even on replay. Replacement cannot bypass a ceiling
    /// or carry it to an unrelated placement by the same source.
    #[test]
    fn req_event_001_counter_ceiling_after_doubling() {
        let (mut w, source) = world(1, 0);
        let ctx = w.linked_context(P1, source);
        let put = |n| json!({"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"spark","count":{"LITERAL":n}});
        let ordinary = serde_json::from_value(put(1)).unwrap();
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &ordinary)
            .unwrap();
        face(&mut w, source).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.double",
            "match":{"event":"COUNTERS_PUT","filters":{"kind":"spark"},
                "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
        }])).unwrap();
        let step:fineprint_dsl::effect::Instruction=serde_json::from_value(json!({
            "op":"CHOOSE_FROM","bind":"$qty","choice":{"chooser":{"ref":"CONTROLLER"},"kind":"NUMBER","upTo":true,
            "max":{"MATH":{"op":"SUB","lhs":{"LITERAL":5},"rhs":{"ATTR":{"ref":"SELF","attr":{"COUNTERS":"spark"}}}}}},
            "body":[{"op":"PUT_COUNTERS","objects":{"ref":"SELF"},"kind":"spark","count":{"MEMORY":"resolution.number.$qty"},"maximumTotal":5}]
        })).unwrap();
        for (n, total) in [(0, 1), (1, 3), (3, 5), (3, 5)] {
            let action = step.clone();
            let mut session = ChoiceSession::start(w.clone(), move |world, c| {
                world.instruction(c, &world.linked_context(P1, source), &action)
            })
            .unwrap();
            let req = session.pending().expect("bounded number");
            assert_eq!((req.chooser, req.min, req.max), (P1, 0, 4));
            let id = req.request_id;
            let answer = |n| ChoiceResponse::SubmitChoiceValue {
                value: crate::choice::ChoiceValue::Number(n),
            };
            assert!(session.submit(id, answer(5)).is_err());
            session.submit(id, answer(n)).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("single number choice")
            };
            assert_eq!(state.events.markers().counter(source, "spark"), total);
            assert!(state.replacements.counter_ceiling.is_none());
            let mut changed = state.clone();
            let mut choices = ChoiceContext::auto_default();
            changed.instruction(&mut choices, &ctx, &ordinary).unwrap();
            assert_eq!(changed.events.markers().counter(source, "spark"), total + 2);
            if total == 5 {
                changed.instruction(&mut choices, &ctx, &step).unwrap();
                assert_eq!(changed.events.markers().counter(source, "spark"), 7);
            }
        }
    }

    /// REQ-EVENT-001. CR 122.6, 614.5, 616.1. Counter changes are
    /// ordered by the affected controller and only once per event.
    #[test]
    fn req_event_001_counter_amount_changes_apply_once_in_choice_order() {
        let (mut w, source) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        let rule = |id: &str, set: serde_json::Value| {
            json!({
            "kind":"REPLACEMENT","abilityId":id,
            "match":{"event":"COUNTERS_PUT","filters":{"kind":"charge"},
                "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":set}]})
        };
        face(&mut w, source).abilities = serde_json::from_value(json!([
            rule("test.add", json!({"add":1})),
            rule("test.double", json!({"multiply":2}))
        ]))
        .unwrap();
        face(&mut w, object).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.entry",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":3}}]
        }]))
        .unwrap();
        for (index, n) in [(0, 8), (1, 7)] {
            let mut session = ChoiceSession::start(w.clone(), move |w, c| {
                w.put_onto_battlefield(c, P1, object)?;
                Ok(())
            })
            .unwrap();
            let req = session.pending().expect("counter order");
            assert_eq!(req.chooser, P1);
            session
                .submit(req.request_id, ChoiceResponse::SelectReplacement { index })
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("expected one choice")
            };
            let now = state.zones.object_of_card(card).unwrap();
            assert_eq!(state.events.markers().counter(now, "charge"), n);
            let mut changed = state.clone();
            changed.permanents.set_controller(now, P2, 2).unwrap();
            for (target, kind) in [(now, "charge"), (source, "shield")] {
                changed
                    .emit(
                        &mut ChoiceContext::auto_default(),
                        EventBatch::from_events(vec![GameEvent::AddCounters {
                            target: CounterTarget::Object(target),
                            kind: kind.into(),
                            amount: 1,
                        }]),
                    )
                    .unwrap();
            }
            assert_eq!(changed.events.markers().counter(now, "charge"), n + 1);
            assert_eq!(changed.events.markers().counter(source, "shield"), 1);
        }
    }

    /// REQ-EVENT-001. Compare the approaching controller with the ability source.
    #[test]
    fn req_event_001_entry_counter_group_checks_entrant_and_source_separately() {
        for (controller, expected) in [(P1, 3), (P2, 0)] {
            let (mut w, source) = world(1, 0);
            let object = w.library(P1)[0];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w,source).abilities=serde_json::from_value(json!([{
              "kind":"REPLACEMENT","abilityId":"test.entryGroup",
              "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
              "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":1,
                  "counterMultiplier":"SOURCE_SAME_COUNTERS"}}]
            }])).unwrap();
            w.execute_one(GameEvent::AddCounters {
                target: CounterTarget::Object(source),
                kind: "charge".into(),
                amount: 3,
            })
            .unwrap();
            w.put_onto_battlefield(&mut ChoiceContext::auto_default(), controller, object)
                .unwrap();
            let now = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(now, "charge"), expected);
            assert_eq!(w.events.markers().counter(source, "charge"), 3);
        }
    }

    /// REQ-EVENT-001. CR 607.2d, 614.12. A chosen creature type
    /// must match the entrant and must come from the current source.
    #[test]
    fn req_event_001_entry_counter_uses_its_own_type_choice() {
        for (choice, n) in [(Some("Wizard"), 1), (Some("Bird"), 0), (None, 0)] {
            let (mut w, source) = world(1, 0);
            let object = w.library(P1)[0];
            face(&mut w, object).card_types = vec!["Creature".into()];
            face(&mut w, object).subtypes = vec!["Wizard".into()];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.type",
                "match":{"event":"ENTERS","filters":{"ofChoice":"chosenType"},
                    "affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":1}}]
            }])).unwrap();
            if let Some(ty) = choice {
                w.memories.get_mut_or_default(source).set_persistent_choice(
                    "chosenType",
                    crate::memory::ChoiceValue::CreatureType(ty.into()),
                );
            }
            World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, object)
                .unwrap();
            let now = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(now, "charge"), n);
        }
    }

    /// REQ-EVENT-001. CR 614.12. The fixed contribution remains
    /// when no existing permanent matches the count.
    #[test]
    fn req_event_001_entry_counter_sum_preserves_the_base() {
        for (player, n) in [("CONTROLLER", 3), ("EACH_OPPONENT", 2)] {
            let (mut w, _) = world(1, 0);
            let object = w.library(P1)[0];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w, object).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.base",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":1,
                    "counterBase":2,"counterMultiplier":"MATCHING_PERMANENTS",
                    "counterFilter":{"pred":"CONTROLLED_BY","player":{"ref":player}}}}]
            }]))
            .unwrap();
            World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, object)
                .unwrap();
            let now = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(now, "charge"), n);
        }
    }

    /// REQ-EVENT-001. CR 122.1, 614.12. The output kind need
    /// not match the observed kind, nor is every marker counted.
    #[test]
    fn req_event_001_entry_counter_aggregate_distinguishes_kinds() {
        let (mut w, source) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        for (kind, amount) in [("charge", 3), ("oil", 2)] {
            w.execute_one(crate::events::GameEvent::AddCounters {
                target: crate::events::CounterTarget::Object(source),
                kind: kind.into(),
                amount,
            })
            .unwrap();
        }
        face(&mut w,object).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.entryKinds",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"test","counterCount":2,
                "counterMultiplier":"MATCHING_PERMANENTS","counterAggregate":"SUM","counterAttribute":"COUNTERS",
                "counterSourceKind":"oil","counterFilter":{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}}]
        }])).unwrap();
        World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, object)
            .unwrap();
        let now = w.zones.object_of_card(card).unwrap();
        let view = crate::interp::InterpEnv::object(&w, now).unwrap();
        assert_eq!(view.counters.get("test"), Some(&4));
    }

    /// REQ-EVENT-001. CR 614.12. Read characteristics from the pre-entry
    /// board. The entering permanent cannot include its own mana value.
    #[test]
    fn req_event_001_entry_counter_aggregate_reads_the_previous_board() {
        let (mut w, source) = world(1, 0);
        let object = w.library(P1)[0];
        let card = w.zones.object(object).unwrap().card;
        for (id, cost) in [(source, "{3}{R}"), (object, "{6}")] {
            face(&mut w, id).mana_cost =
                Some(fineprint_dsl::mana::ManaCostDSL::parse(cost).unwrap());
        }
        face(&mut w,object).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.entryAggregate",
            "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","counterCount":2,
                "counterMultiplier":"MATCHING_PERMANENTS","counterAggregate":"SUM","counterAttribute":"MANA_VALUE",
                "counterFilter":{"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}}}}]
        }])).unwrap();
        World::put_onto_battlefield(&mut w, &mut ChoiceContext::auto_default(), P1, object)
            .unwrap();
        let now = w.zones.object_of_card(card).unwrap();
        let view = crate::interp::InterpEnv::object(&w, now).unwrap();
        assert_eq!(view.counters.get("charge"), Some(&8));
    }

    /// REQ-EVENT-001. CR 614.12. Price and quantities are read before the move.
    #[test]
    fn req_event_001_entry_counter_quantities() {
        for (multiplier, n) in [
            ("KICKER_PAID", 2),
            ("CREATURES_CONVOKED", 0),
            ("MANA_SPENT_TO_CAST", 3),
            ("CREATURES_DIED", 0),
            ("TOTAL_HAND_SIZE", 2),
            ("OPPONENT_LIFE_LOST", 0),
            ("MAX_OPPONENT_DRAW", 0),
            ("MATCHING_HAND", 2),
            ("MATCHING_PERMANENTS", 1),
            ("MATCHING_GRAVEYARD", 0),
        ] {
            let (mut w, _) = world(1, 2);
            let object = w.library(P1)[0];
            let card = w.zones.object(object).unwrap().card;
            let mut history = crate::memory::SpellHistory {
                costs_paid: vec!["kicker".into(), "bargain".into(), "kicker".into()],
                ..Default::default()
            };
            history.mana_spent.insert(("red".into(), "land".into()), 3);
            w.memories
                .get_mut_or_default(object)
                .set_spell_history(history);
            let mut set =
                json!({"counterKind":"charge","counterCount":2,"counterMultiplier":multiplier});
            if multiplier.starts_with("MATCHING") {
                set["counterFilter"] = json!({"pred":"OWNED_BY","player":{"ref":"CONTROLLER"}});
            }
            face(&mut w, object).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entryCounter",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":set}]
            }]))
            .unwrap();
            w.emit(
                &mut ChoiceContext::auto_default(),
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                }]),
            )
            .unwrap();
            let now = w.zones.object_of_card(card).unwrap();
            let view = crate::interp::InterpEnv::object(&w, now).unwrap();
            assert_eq!(
                view.counters.get("charge").copied().unwrap_or(0),
                2 * n,
                "{multiplier}"
            );
        }
    }

    /// REQ-EVENT-001, REQ-CAST-002. A positive payment happens once, on
    /// the entering controller's account, with no tap or untap action.
    #[test]
    fn req_event_001_life_on_entry() {
        for (n, pay) in [(2, true), (2, false), (20, true), (21, false)] {
            let (mut world, _) = world(1, 0);
            let object = world.library(P1)[0];
            let card = world.zones.object(object).unwrap().card;
            face(&mut world, object).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"entryLife",
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapUnlessPayLife":n}}]
            }]))
            .unwrap();
            let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
                state.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object,
                        request: MoveRequest {
                            controller: Some(P2),
                            ..MoveRequest::new(ZoneKind::Battlefield)
                        },
                        cause: ZoneChangeCause::Other,
                    }]),
                )?;
                Ok(())
            };
            let mut session = ChoiceSession::start(world.clone(), run).unwrap();
            if n <= 20 {
                let id = session.pending().expect("pay or decline").request_id;
                session
                    .submit(
                        id,
                        if pay {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("unexpected payment question")
            };
            let now = state.zones.object_of_card(card).unwrap();
            assert_eq!(state.permanents.get(now).unwrap().status().tapped, !pay);
            assert_eq!(
                state.game.player(P2).unwrap().life(),
                if pay { 20 - n } else { 20 }
            );
            assert_eq!(state.game.player(P1).unwrap().life(), 20);
            let replay = ChoiceSession::replay(world, run, session.answers()).unwrap();
            assert_eq!(session.state_hash(), replay.state_hash());
        }
    }

    /// REQ-EVENT-001. CR 121.2, 121.6b, 504.1, 614.5. Each draw
    /// step has its own first draw. Nested draws cannot double again.
    #[test]
    fn req_event_001_first_draw_is_per_player_per_draw_step() {
        use crate::turn::TurnHost;
        let (mut w, source) = world(12, 0);
        face(&mut w,source).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.draw-step",
            "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"},"filters":{"exceptFirstDraw":true}},
            "replaceWith":[{"op":"INSTEAD","instructions":[
                {"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2}}
            ]}]
        }])).unwrap();
        let mut c = ChoiceContext::auto_default();
        w.begin_turn(P1).unwrap();
        for (step, total) in [
            (Some(Step::Upkeep), 2),
            (Some(Step::Draw), 3),
            (None, 5),
            (Some(Step::Draw), 6),
            (None, 8),
        ] {
            if let Some(step) = step {
                w.begin_step(step).unwrap();
            }
            w.draw_card(P1, &mut c).unwrap();
            assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), total);
        }
        w.begin_turn(P2).unwrap();
        w.begin_step(Step::Draw).unwrap();
        w.draw_card(P1, &mut c).unwrap();
        assert_eq!(w.zones.contents(ZoneId::Hand(P1)).len(), 10);
    }

    /// REQ-EVENT-001, CR 121.6a. A conditional replacement checks
    /// the library immediately before each individual card is drawn.
    #[test]
    fn req_event_001_conditional_draw_rechecks_library_and_optional_skip() {
        let (mut w, source) = world(1, 0);
        face(&mut w,source).abilities=serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.skip",
            "match":{"event":"DRAWN","affected":{"ref":"CONTROLLER"}},
            "condition":{"pred":"COMPARE","cmp":"EQ","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIBRARY_SIZE"}},"rhs":{"LITERAL":0}},
            "optional":true,"replaceWith":[{"op":"SKIP"}]
        }])).unwrap();
        let run = move |world: &mut World, c: &mut ChoiceContext<'_>| {
            let op = serde_json::from_value(
                json!({"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2}}),
            )
            .unwrap();
            world.instruction(c, &super::super::environment::context(P1, source), &op)
        };
        for choice in [ChoiceResponse::Yes, ChoiceResponse::No] {
            let skip = choice == ChoiceResponse::Yes;
            let session = ChoiceSession::replay(w.clone(), run, &[choice]).unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("only the second draw is replaceable")
            };
            assert_eq!(state.zones.contents(ZoneId::Hand(P1)).len(), 1);
            assert_eq!(state.events.empty_library_draws().is_empty(), skip);
        }
    }

    /// REQ-EVENT-001. CR 614.5, 616.1. Two tokens created together
    /// produce one rider, before or after doubling at the player's choice.
    #[test]
    fn req_event_001_token_rider_orders_once_per_cohort() {
        let (mut w, source) = world(0, 0);
        face(&mut w, source).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"test.rider",
            "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"},
                "filters":{"extraToken":true,"tokenSubtype":"Treasure"}},
            "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"CREATE_PREDEFINED_TOKEN",
                "kind":"Food","count":{"LITERAL":1}}]}]
        },{
            "kind":"REPLACEMENT","abilityId":"test.double",
            "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]
        }]))
        .unwrap();
        let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
            let ctx = super::super::environment::context(P1, source);
            let op = serde_json::from_value(
                json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":{"LITERAL":2}}),
            )
            .unwrap();
            state.instruction(c, &ctx, &op)?;
            Ok(())
        };
        let mut sizes = Vec::new();
        for index in [0, 1] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let request = session.pending().expect("replacement order");
            assert_eq!(request.chooser, P1);
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SelectReplacement { index },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("one replacement choice");
            };
            let ids = state.zones.contents(ZoneId::Battlefield);
            let count = |subtype: &str| {
                ids.iter()
                    .filter(|&&id| {
                        state
                            .face(id)
                            .unwrap()
                            .subtypes
                            .iter()
                            .any(|s| s == subtype)
                    })
                    .count()
            };
            assert_eq!(count("Treasure"), 4);
            sizes.push(count("Food"));
            assert_eq!(ids.len(), 5 + count("Food"));
        }
        sizes.sort_unstable();
        assert_eq!(sizes, [1, 2]);
        let ctx = super::super::environment::context(P1, source);
        let op =
            serde_json::from_value(json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Clue"})).unwrap();
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op)
            .unwrap();
        assert_eq!(w.zones.contents(ZoneId::Battlefield).len(), 3);
    }

    /// REQ-EVENT-001. CR 614.5, 616.1. A substitution keeps the
    /// number of matches, even if the replacement is itself an artifact.
    #[test]
    fn req_event_001_token_rider_substitution_is_optional_and_nonrecursive() {
        for extra in [true, false] {
            let (mut w, source) = world(0, 0);
            let fields = if extra {
                json!({"extraToken":true,"perToken":true,"artifact":true})
            } else {
                json!({"replaceToken":true,"artifact":true})
            };
            face(&mut w,source).abilities = serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.fork","optional":true,
                "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"},"filters":fields},
                "replaceWith":[{"op":"INSTEAD","instructions":[{"op":"CREATE_PREDEFINED_TOKEN","kind":"Food"}]}]
            }])).unwrap();
            let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
                let ctx = super::super::environment::context(P1, source);
                let op = serde_json::from_value(
                    json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Clue","count":{"LITERAL":3}}),
                )
                .unwrap();
                state.instruction(c, &ctx, &op)?;
                Ok(())
            };
            for (response, accepted) in [(ChoiceResponse::Yes, true), (ChoiceResponse::No, false)] {
                let session = ChoiceSession::replay(w.clone(), run, &[response]).unwrap();
                let Status::Done { state, .. } = session.status() else {
                    panic!("one optional offer");
                };
                let ids = state.zones.contents(ZoneId::Battlefield);
                let count = |subtype: &str| {
                    ids.iter()
                        .filter(|&&id| {
                            state
                                .face(id)
                                .unwrap()
                                .subtypes
                                .iter()
                                .any(|s| s == subtype)
                        })
                        .count()
                };
                assert_eq!(count("Clue"), if accepted && !extra { 0 } else { 3 });
                assert_eq!(count("Food"), if accepted { 3 } else { 0 });
            }
        }
    }

    /// REQ-EVENT-001, REQ-CORE-006. Distinct token identities, one
    /// simultaneous batch. Each multiplier applies exactly once.
    #[test]
    fn req_event_001_token_multipliers_create_distinct_objects() {
        for (creature_only, expected) in [(true, 4), (false, 7)] {
            let (mut w, source) = world(0, 0);
            let mut rule = json!({"kind":"REPLACEMENT","abilityId":"test.double",
                "match":{"event":"TOKEN_CREATED","affected":{"ref":"CONTROLLER"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":2}}]});
            if creature_only {
                rule["match"]["filters"] = json!({"creature":true});
            }
            let mut triple = rule.clone();
            triple["abilityId"] = json!("test.triple");
            triple["match"]["filters"] = json!({"effect":true});
            triple["replaceWith"][0]["set"]["multiply"] = json!(3);
            face(&mut w, source).abilities = serde_json::from_value(json!([rule, triple])).unwrap();
            let ctx = super::super::environment::context(P1, source);
            let op = serde_json::from_value(
                json!({"op":"CREATE_PREDEFINED_TOKEN","kind":"Treasure","count":{"LITERAL":1}}),
            )
            .unwrap();
            w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op)
                .unwrap();
            let ids = w.zones.contents(ZoneId::Battlefield);
            assert_eq!(ids.len(), expected);
            assert_eq!(
                ids.iter()
                    .map(|id| w.zones.object(*id).unwrap().card)
                    .collect::<BTreeSet<_>>()
                    .len(),
                ids.len()
            );
        }
    }

    /// REQ-EVENT-001, REQ-CORE-004. The receiving graveyard is
    /// determined by ownership, regardless of who initiated the move.
    #[test]
    fn req_event_001_redirect_uses_only_the_moving_hidden_card() {
        let (mut w, source) = world(2, 0);
        let cards = w.library(P2);
        face(&mut w, cards[0]).card_types = vec!["Instant".into()];
        face(&mut w, cards[1]).card_types = vec!["Creature".into()];
        let top = w.library(P1)[0];
        face(&mut w, top).card_types = vec!["Instant".into()];
        face(&mut w, source).abilities = serde_json::from_value(json!([{
            "abilityId":"test.exile","kind":"REPLACEMENT",
            "match":{"event":"ZONE_CHANGE","filters":{"to":"GRAVEYARD"},
                "affected":{"op":"AND","conditions":[
                    {"pred":"OWNED_BY","player":{"ref":"EACH_OPPONENT"}},
                    {"pred":"HAS_CARD_TYPE","value":{"name":"Instant"}}
                ]}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
        }]))
        .unwrap();
        let from_top = w.zones.object(cards[0]).unwrap().card;
        let events = [top, cards[0], cards[1]]
            .into_iter()
            .map(|object| GameEvent::ZoneChange {
                object,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Mill,
            })
            .collect();
        w.emit(
            &mut ChoiceContext::auto_default(),
            EventBatch::from_events(events),
        )
        .unwrap();
        assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
        assert_eq!(w.zones.contents(ZoneId::Graveyard(P2)).len(), 1);
        assert_eq!(
            w.zones.contents(ZoneId::Exile),
            vec![w.zones.object_of_card(from_top).unwrap()]
        );
    }

    /// REQ-EVENT-001, REQ-CORE-004. CR 701.20d, 701.24. A card in
    /// the library never enters the graveyard. Both origins issue the
    /// reveal before randomization and leave no public position.
    #[test]
    fn req_event_001_reveal_shuffle_preserves_hidden_library() {
        for hand in [false, true] {
            let (mut w, _) = world(6, 1);
            let top = w.library(P1);
            let id = if hand {
                w.zones.contents(ZoneId::Hand(P1))[0]
            } else {
                top[0]
            };
            let key = w.zones.object(id).unwrap().card;
            face(&mut w,id).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"shuffle","functionsIn":["LIBRARY","HAND"],
                "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"LIBRARY","revealAndShuffle":true}}]
            }])).unwrap();
            let before = w.clone();
            let run = move |state: &mut World| {
                let cause = if hand {
                    ZoneChangeCause::Discard
                } else {
                    ZoneChangeCause::Other
                };
                state
                    .emit(
                        &mut ChoiceContext::auto_default(),
                        EventBatch::from_events(vec![GameEvent::ZoneChange {
                            object: id,
                            request: MoveRequest::new(ZoneKind::Graveyard),
                            cause,
                        }]),
                    )
                    .unwrap();
            };
            run(&mut w);
            let mut replay = before.clone();
            run(&mut replay);
            assert_eq!(w.library(P1), replay.library(P1));
            assert_ne!(w.game.prng(), before.game.prng());
            assert!(
                w.play
                    .domain
                    .iter()
                    .any(|(_, ev)| matches!(ev,Domain::CardRevealed{object} if *object==id))
            );
            assert_eq!(w.library(P1).len(), top.len() + usize::from(hand));
            assert!(w.zones.contents(ZoneId::Graveyard(P1)).is_empty());
            let now = w.zones.object_of_card(key).unwrap();
            assert!(w.library(P1).contains(&now));
            assert!(w.play.knowledge.position_known(&w.zones, P2, P1).is_empty());
            // REQ-CORE-004, CR 701.24a. The revealed card is still known
            // to be in the library, but the projection has no position for it.
            let view = w.play.knowledge.project(&w.zones, P2).unwrap();
            assert_eq!(view.players[&P1].library.known_cards, BTreeSet::from([key]));
            assert_eq!(view.players[&P1].library.count, w.library(P1).len());
            assert!(w.play.knowledge.position_known(&w.zones, P1, P1).is_empty());
        }
    }

    /// REQ-EVENT-001, REQ-CORE-004. The card about to move may redirect
    /// its own departure from a hidden zone, without affecting a neighbor.
    #[test]
    fn req_event_001_own_hidden_zone_redirect() {
        let (mut w, source) = world(3, 0);
        let top = w.library(P1);
        let card = w.zones.object(top[0]).unwrap().card;
        face(&mut w, top[0]).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"guard","functionsIn":["LIBRARY","HAND"],
            "match":{"event":"ZONE_CHANGE","affected":{"ref":"SELF"},"filters":{"to":"GRAVEYARD"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
        }]))
        .unwrap();
        let op = serde_json::from_value(
            json!({"op":"MILL","player":{"ref":"CONTROLLER"},"count":{"LITERAL":2}}),
        )
        .unwrap();
        let ctx = super::super::environment::context(P1, source);
        w.instruction(&mut ChoiceContext::auto_default(), &ctx, &op)
            .unwrap();
        assert_eq!(w.library(P1), top[2..]);
        assert_eq!(w.zones.contents(ZoneId::Graveyard(P1)).len(), 1);
        assert_eq!(
            w.zones.contents(ZoneId::Exile),
            vec![w.zones.object_of_card(card).unwrap()]
        );
    }
    fn announce(w: &mut World, id: ObjectId) -> ObjectId {
        let req = CastRequest {
            object: id,
            caster: P1,
            kind: CastKind::Spell {
                face_index: 0,
                cast_mode: "NORMAL".into(),
            },
        };
        let spell = w.put_on_stack(&req);
        w.finish_entry(&req, spell, &Proposal::default()).unwrap();
        spell
    }
    fn watcher(kind: &str) -> AbilityAST {
        serde_json::from_value(json!({
            "kind":"TRIGGERED","abilityId":"counted",
            "trigger":{"mode":"EVENT","event":{"kind":"ENTERS","subject":{"ref":"SELF"}}},
            "interveningIf":{"pred":"HAS_COUNTER","kind":kind,"cmp":"GE","value":{"LITERAL":3}},
            "effect":[{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]
        }))
        .unwrap()
    }
    // REQ-EVENT-001, REQ-EVENT-002, REQ-SBA-001, REQ-ING-010.
    // CR 310.4b, CR 310.9a, CR 310.12a, CR 614.1c.
    #[test]
    fn req_event_002_battle_before_entry_trigger() {
        for (siege, protector, multiplier) in [(false, P1, 1), (true, P2, 1), (true, P2, 2)] {
            let (mut w, _) = world(2, 1);
            let id = GameStartHost::hand(&w, P1)[0];
            let f = face(&mut w, id);
            f.card_types = vec!["Battle".into()];
            f.subtypes = if siege { vec!["Siege".into()] } else { vec![] };
            f.defense = Some(3);
            f.abilities = vec![watcher("defense")];
            if multiplier > 1 {
                f.abilities.push(
                    serde_json::from_value(json!({
                        "abilityId":"double","kind":"REPLACEMENT",
                        "match":{"event":"COUNTERS_PUT","affected":{"ref":"SELF"}},
                        "replaceWith":[{"op":"MODIFY_EVENT","set":{"multiply":multiplier}}]
                    }))
                    .unwrap(),
                );
            }
            let spell = announce(&mut w, id);
            let card = w.zones.object(spell).unwrap().card;
            with_choices(w, |w, c| {
                w.resolve_top(c).unwrap();
                let new = w.zones.object_of_card(card).unwrap();
                assert_eq!(w.sba_env.battle_protector(new), Some(protector));
                assert_eq!(w.events.markers().counter(new, "defense"), 3 * multiplier);
                assert_eq!(w.play.waiting.len(), 1);
                assert_eq!(w.play.waiting[0].0.source, Some(new));
            });
        }
    }
    // REQ-SBA-001, REQ-EVENT-001. CR 310.12a, CR 310.11.
    #[test]
    fn req_event_001_siege_protector_excludes_allies_and_prohibited_players() {
        let (mut w, battle) = world(0, 0);
        w.game.add_player(30).unwrap();
        w.game.add_player(30).unwrap();
        w.format = Arc::new(crate::format::paired::preset());
        crate::format::paired::install(&mut w.game);
        let third = PlayerId::new(3);
        let fourth = PlayerId::new(4);
        let mut session = ChoiceSession::start(w.clone(), move |w, c| {
            w.choose_entry_protector(c, battle, P1, true)
        })
        .unwrap();
        let request = session.pending().unwrap();
        assert_eq!(request.chooser, P1);
        assert_eq!(
            request.payload,
            ChoicePayload::ChoosePlayer {
                players: vec![third, fourth]
            }
        );
        session
            .submit(
                request.request_id,
                ChoiceResponse::SubmitPlayer { player: fourth },
            )
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        assert_eq!(state.sba_env.battle_protector(battle), Some(fourth));
        w.sba_env
            .illegal_protectors
            .extend([(battle, third), (battle, fourth)]);
        with_choices(w, |w, c| {
            w.choose_entry_protector(c, battle, P1, true).unwrap();
            assert_eq!(w.sba_env.battle_protector(battle), None);
        });
    }
    #[test]
    fn req_event_002_starting_loyalty_before_entry_trigger() {
        let (mut w, _) = world(2, 1);
        let id = GameStartHost::hand(&w, P1)[0];
        let f = face(&mut w, id);
        f.card_types = vec!["Luminary".into()];
        f.loyalty = Some(3);
        f.abilities = vec![watcher("loyalty")];
        let spell = announce(&mut w, id);
        let card = w.zones.object(spell).unwrap().card;
        with_choices(w, |w, c| {
            w.resolve_top(c).unwrap();
            let new = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(new, "loyalty"), 3);
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.source, Some(new));
        });
    }
    // REQ-EVENT-001. CR 603.2e, 614.12, 616.1. The orientation of an
    // entering object belongs to the event, not a later tap or untap.
    #[test]
    fn req_event_001_entry_orientation_follows_order_and_creation() {
        let rule = |id: &str, tapped: bool| {
            json!({
                "kind":"REPLACEMENT","abilityId":id,
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"],"pred":"HAS_CARD_TYPE","value":{"name":"Artifact"}}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapped":tapped}}]
            })
        };
        let (mut w, source) = world(1, 0);
        let entrant = w.library(P1)[0];
        let card = w.zones.object(entrant).unwrap().card;
        face(&mut w, entrant).card_types = vec!["Artifact".into()];
        face(&mut w, entrant).abilities.clear();
        face(&mut w, source).abilities =
            serde_json::from_value(json!([rule("first", true), rule("second", false)])).unwrap();
        let run = move |state: &mut World, c: &mut ChoiceContext<'_>| {
            state.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: entrant,
                    request: MoveRequest::new(ZoneKind::Battlefield),
                    cause: ZoneChangeCause::Other,
                }]),
            )?;
            Ok(())
        };
        let mut outcomes = Vec::new();
        for index in [0, 1] {
            let mut session = ChoiceSession::start(w.clone(), run).unwrap();
            let request = session.pending().expect("replacement order");
            session
                .submit(
                    request.request_id,
                    ChoiceResponse::SelectReplacement { index },
                )
                .unwrap();
            let Status::Done { state, .. } = session.status() else {
                panic!("one order choice")
            };
            let now = state.zones.object_of_card(card).unwrap();
            outcomes.push(state.permanents.get(now).unwrap().status().tapped);
        }
        outcomes.sort_unstable();
        assert_eq!(outcomes, [false, true]);
        for replaced in [false, true] {
            if replaced {
                face(&mut w, source).abilities =
                    serde_json::from_value(json!([rule("open", false)])).unwrap();
            } else {
                face(&mut w, source).abilities.clear();
            }
            with_choices(w.clone(), |state, c| {
                let ctx = super::super::environment::context(P1, source);
                let op = serde_json::from_value(
                    json!({"op":"CREATE_TOKEN","inline":{"cardTypes":["Artifact"]},
                    "count":{"LITERAL":2},"modifiers":{"tapped":true}}),
                )
                .unwrap();
                let mark = state.events.log().len();
                state.instruction(c, &ctx, &op).unwrap();
                let ids = state.zones.contents(ZoneId::Battlefield);
                assert_eq!(ids.len(), 3);
                for id in ids {
                    if id != source {
                        assert_eq!(state.permanents.get(id).unwrap().status().tapped, !replaced);
                    }
                }
                assert!(
                    !state
                        .events
                        .log()
                        .batches_since(mark as u64)
                        .iter()
                        .flat_map(|b| &b.events)
                        .any(|e| matches!(
                            e.instance.event(),
                            GameEvent::Tap { .. } | GameEvent::Untap { .. }
                        ))
                );
            });
        }
    }

    // CR 614.12. The owner's card can enter under either player.
    #[test]
    fn req_event_001_opponent_tap_reads_proposed_controller_and_type() {
        for (ty, controller, expected) in [
            ("Creature", P1, false),
            ("Creature", P2, true),
            ("Artifact", P2, false),
        ] {
            let (mut w, source) = world(2, 0);
            let id = w.library(P1)[0];
            let card = w.zones.object(id).unwrap().card;
            let entrant = face(&mut w, id);
            entrant.card_types = vec![ty.to_owned()];
            entrant.abilities.clear();
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"test.enter",
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[
                    {"pred":"IS_CREATURE"},{"pred":"CONTROLLED_BY","player":{"ref":"EACH_OPPONENT"}}]}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"tapped":true}}]
            }])).unwrap();
            with_choices(w, |w, c| {
                w.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest {
                            controller: Some(controller),
                            ..MoveRequest::new(ZoneKind::Battlefield)
                        },
                        cause: ZoneChangeCause::Other,
                    }]),
                )
                .unwrap();
                let now = w.zones.object_of_card(card).unwrap();
                assert_eq!(w.permanents.get(now).unwrap().status().tapped, expected);
            });
        }
    }

    #[test]
    fn req_event_001_project_controller_and_observe_complete_entrant() {
        for controller in [P1, P2] {
            let (mut w, source) = world(2, 0);
            let id = w.library(P2)[0];
            let card = w.zones.object(id).unwrap().card;
            face(&mut w, id).abilities = vec![watcher("charge")];
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "kind":"REPLACEMENT","abilityId":"count",
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"],"pred":"CONTROLLED_BY","player":{"ref":"CONTROLLER"}},"filters":{"from":"LIBRARY"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"counterKind":"charge","amount":3}}]
            }])).unwrap();
            with_choices(w, |w, c| {
                w.emit(
                    c,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request: MoveRequest {
                            controller: Some(controller),
                            ..MoveRequest::new(ZoneKind::Battlefield)
                        },
                        cause: ZoneChangeCause::Other,
                    }]),
                )
                .unwrap();
                let new = w.zones.object_of_card(card).unwrap();
                assert_eq!(
                    w.events.markers().counter(new, "charge"),
                    if controller == P1 { 3 } else { 0 }
                );
                assert_eq!(w.play.waiting.len(), usize::from(controller == P1));
            });
        }
    }
    #[test]
    fn req_event_002_copy_supplies_the_entering_trigger() {
        let (mut w, source) = world(2, 0);
        let id = w.library(P2)[0];
        let card = w.zones.object(id).unwrap().card;
        face(&mut w, id).abilities.clear();
        let f = face(&mut w, source);
        f.card_types = vec!["Luminary".into()];
        f.loyalty = Some(3);
        f.abilities = vec![
            watcher("loyalty"),
            serde_json::from_value(json!({
                "kind":"REPLACEMENT","abilityId":"copy","tierHint":"COPY_ETB",
                "match":{"event":"ENTERS","affected":{"zones":["BATTLEFIELD"]}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"copyFrom":"SOURCE"}}]
            }))
            .unwrap(),
        ];
        with_choices(w, |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::ZoneChange {
                    object: id,
                    request: MoveRequest {
                        controller: Some(P2),
                        ..MoveRequest::new(ZoneKind::Battlefield)
                    },
                    cause: ZoneChangeCause::Other,
                }]),
            )
            .unwrap();
            let new = w.zones.object_of_card(card).unwrap();
            assert_eq!(w.events.markers().counter(new, "loyalty"), 3);
            assert_eq!(w.play.waiting.len(), 1);
            assert_eq!(w.play.waiting[0].0.source, Some(new));
            assert_eq!(w.play.waiting[0].0.controller, P2);
        });
    }
    #[test]
    fn req_core_004_draw_selection_tracks_revealed_bottom_only() {
        let (mut w, source) = world(3, 0);
        let ids = w.library(P1);
        face(&mut w, ids[0]).card_types = vec!["Artifact".into()];
        face(&mut w, ids[1]).card_types = vec!["Land".into()];
        face(&mut w, source).abilities = serde_json::from_value(json!([{
            "kind":"REPLACEMENT","abilityId":"selection",
            "match":{"event":"DRAWN","affected":{"players":"ALL_PLAYERS"}},
            "replaceWith":[{"op":"MODIFY_EVENT","set":{"drawSelection":"LAND_OR_NONLAND"}}]
        }]))
        .unwrap();
        let mut session = ChoiceSession::start(w, |w, c| {
            w.emit(
                c,
                EventBatch::from_events(vec![GameEvent::Draw { player: P1 }]),
            )?;
            Ok::<(), Interrupt>(())
        })
        .unwrap();
        session
            .submit_default(session.pending().unwrap().request_id)
            .unwrap();
        let Status::Done { state, .. } = session.status() else {
            panic!("extra choice")
        };
        let bottom = state.library(P1)[1];
        assert_eq!(
            state
                .play
                .knowledge
                .position_known(&state.zones, P2, P1)
                .get(&1),
            Some(&bottom)
        );
        assert_eq!(
            state.play.knowledge.can_identify(&state.zones, P2, ids[2]),
            Ok(false)
        );
        assert_eq!(
            state
                .play
                .knowledge
                .can_identify(&state.zones, P2, GameStartHost::hand(state, P1)[0]),
            Ok(true)
        );
        let mut shuffled = state.clone();
        shuffled.shuffle_library(P1).unwrap();
        assert!(
            shuffled
                .play
                .knowledge
                .position_known(&shuffled.zones, P2, P1)
                .is_empty()
        );
    }

    #[test]
    fn req_event_001_bound_counter_respects_zone_replacements() {
        use crate::resolve::{EntryKind, ResolveState, SourceView, StackEntry, TargetCheck};
        use crate::triggers::{EventField, PendingTrigger, TriggerOrigin, WaitingTrigger};
        for (optional, yes) in [(false, true), (true, true), (true, false)] {
            let (mut w, source) = world(2, 1);
            let object = GameStartHost::hand(&w, P1)[0];
            let card = w.zones.object(object).unwrap().card;
            face(&mut w,source).abilities=serde_json::from_value(json!([{
                "abilityId":"redirect","kind":"REPLACEMENT","optional":optional,
                "match":{"event":"ZONE_CHANGE","affected":{"zones":["STACK"]},"filters":{"from":"STACK","to":"GRAVEYARD"}},
                "replaceWith":[{"op":"MODIFY_EVENT","set":{"to":"EXILE"}}]
            }])).unwrap();
            let spell = announce(&mut w, object);
            let AbilityAST::Triggered(a) = watcher("test") else {
                unreachable!()
            };
            let pending = PendingTrigger::from_waiting(
                WaitingTrigger {
                    source,
                    controller: P2,
                    ability_id: "counter".into(),
                    look_back: None,
                    event_indices: vec![],
                    bindings: BTreeMap::from([("spell".into(), EventField::Object(spell))]),
                },
                &a,
                TriggerOrigin::Event,
            );
            let entry = StackEntry {
                id: w.ids.issue().unwrap(),
                source: Some(source),
                controller: P2,
                owner: P2,
                kind: EntryKind::Triggered(pending),
                targets: vec![],
                has_intervening_if: false,
                instructions: vec![fineprint_dsl::effect::Instruction::CounterSpell {
                    abilities: None,
                    destination: None,
                    generic_unless: None,
                    objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                        var: "spell".into(),
                    }),
                    unless: None,
                    remember_sources: None,
                }],
            };
            let mut session = ChoiceSession::start(w, move |w, c| {
                w.execute_instruction(c, &entry, 0, &TargetCheck::default(), SourceView::Current)
            })
            .unwrap();
            if optional {
                let r = session.pending().unwrap();
                assert_eq!(r.chooser, P1);
                session
                    .submit(
                        r.request_id,
                        if yes {
                            ChoiceResponse::Yes
                        } else {
                            ChoiceResponse::No
                        },
                    )
                    .unwrap();
            }
            let Status::Done { state, .. } = session.status() else {
                panic!("extra prompt")
            };
            let new = state.zones.object_of_card(card).unwrap();
            assert_eq!(
                state.zones.object(new).unwrap().zone,
                if yes {
                    ZoneId::Exile
                } else {
                    ZoneId::Graveyard(P1)
                }
            );
            assert!(state.stack_entry(spell).is_none());
        }
    }
}
