// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shapes that the DSL reads and play would carry out wrongly or not at all without saying so
//! (REQ-ING-008, REQ-ING-010a): a definition that has one is UNSUPPORTED with a fault, and an
//! override that has one is refused.
//!
//! - a replacement ability that no reader of its event takes ([`super::replacement::unread`]);
//! - a static ability granted in layer 6 with an effect in an earlier layer;
//! - targets of a mode of CHOOSE_MODE, which nothing announces;
//! - a second modal spell ability on one face, which would take the place of the first one's modes;
//! - target slots with one number, of which only the last one would keep its target;
//! - a target whose selector names a target;
//! - a delayed trigger with a STATE trigger, which never triggers;
//! - a printed power or toughness that can't be worked out;
//! - a keyword with a special action whose cost can't be paid ([`super::specials`]);
//! - a permission to cast from the library for a cost that isn't one fixed payment.
//!
//! [`check_mode_counts`] keeps the work of all this in bounds (REQ-NFR-006, R12).
//!
//! `inline_tokens` walks over the definition and calls [`silent`] at every node, so this module
//! looks at one node at a time.
use super::replacement::{unread, unread_entry_grant};
use crate::layers::statics::{check_printed_size, grant_too_late};
use fineprint_dsl::ability::{
    KeywordInstanceAST, ModeSetAST, RuleKind, StaticEffect, TargetSlotAST,
};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL, CardFaceDSL};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Why play would pass over a part of `v` in silence, if `v` is an ability or an instruction with
/// such a part. `installed` is `false` for the ability that a keyword stands for, which the host
/// carries out by itself.
pub(super) fn silent(v: &Value, installed: bool) -> Option<String> {
    let map = v.as_object()?;
    if map.contains_key("abilityId") {
        // Nothing reads an ability that the DSL can't read, and its holder is refused for it.
        let ability = AbilityAST::deserialize(v).ok()?;
        let why = in_ability(&ability, installed)?;
        return Some(format!(
            "{} ability {}: {why}",
            ability.kind(),
            ability.base().ability_id
        ));
    }
    if let Some(key) = map.get("MEMORY").and_then(Value::as_str) {
        let wrong =
            key.starts_with(crate::interp::ROLLED) && crate::interp::rolled_result(key).is_none();
        return wrong.then(|| format!("{key}: a die result is a positive number"));
    }
    let op = map.get("op")?.as_str()?;
    if let Some(why) = lasting_fault(v) {
        return Some(format!("{op}: {why}"));
    }
    match op {
        "ADD_ABILITY" | "ADD_ABILITIES" => late_grant(map),
        "ADD_KEYWORD" => granted_keyword(map),
        "CHOOSE_MODE" => mode_targets(map),
        "PLAY_PERMISSION_GRANT" => super::play::grant_mode_fault(map.get("alsoAs")?.as_str()?),
        "NATIVE_EFFECT" => super::become_copy::copy_call_fault(map)
            .or_else(|| super::cost_laws::copy_price_fault(map))
            .or_else(|| super::action_native::each_choice_fault(map))
            .or_else(|| super::procedures::procedure_fault(map))
            .or_else(|| super::digital::digital_fault(map))
            .or_else(|| crate::native::phase_opening_fault(map)),
        "CREATE_DELAYED_TRIGGER" => {
            let mode = map.get("trigger")?.get("mode")?;
            (mode == "STATE")
                .then(|| "CREATE_DELAYED_TRIGGER: a delayed STATE trigger never triggers".into())
        }
        "CREATE_CONTINUOUS_EFFECT" => {
            let effects = map.get("effects")?.clone();
            let effects: Vec<StaticEffect> = serde_json::from_value(effects).ok()?;
            let rule = effects.iter().find_map(|e| match e {
                StaticEffect::Rule(rule) => super::damage_rules::damage_rule_fault(rule)
                    .or_else(|| super::damage_rules::draw_rule_fault(rule))
                    .or_else(|| super::replacement::dying_rule_fault(rule))
                    .or_else(|| super::replacement::replacing_rule_fault(rule))
                    .or_else(|| targeting_fault(rule))
                    .or_else(|| super::cast_grants::cast_grant_fault(rule))
                    .or_else(|| super::cast_grants::next_cast_fault(rule, true))
                    .or_else(|| super::play::use_limit_fault(rule, true))
                    .or_else(|| super::payments::keyword_price_fault(rule))
                    .or_else(|| super::cost_laws::cost_law_fault(rule))
                    .or_else(|| super::specials::ignore_rule_fault(rule, true))
                    .or_else(|| super::rules::further_spells_fault(rule, true))
                    .or_else(|| super::offers::next_roll_fault(rule, true))
                    .or_else(|| {
                        let raises = rule.params.get("action");
                        raises
                            .is_some_and(|a| a == crate::interp::DEVOTION_PLUS)
                            .then(|| "only a static ability has DEVOTION_PLUS".into())
                    })
                    .or_else(|| ban_fault(rule))
                    .or_else(|| super::loyalty_window::added_loyalty_fault(rule))
                    .or_else(|| cause_fault(rule)),
                StaticEffect::Char(_) | StaticEffect::Player(_) => None,
            });
            rule.or_else(|| unread_entry_grant(&effects, false))
        }
        _ => None,
    }
}

/// REQ-ING-008. Why play would never read the TARGETING_RULE `rule` with the permission it states.
fn targeting_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    if rule.kind != RuleKind::TargetingRule {
        return None;
    }
    if let Some(word) = rule.params.get(crate::casting::ONLY_TARGETS) {
        let known = |w: &str| {
            fineprint_dsl::vocab::RulesVocabulary::bundled().is_ok_and(|v| {
                v.subtype_groups
                    .iter()
                    .any(|g| g.subtypes.iter().any(|s| s == w))
            })
        };
        if !word.as_str().is_some_and(known) || rule.params.contains_key("effect") {
            return Some("TARGETING_RULE: onlyTargets is a subtype, for a prohibition".into());
        }
    }
    let keyword = match rule.params.get("effect")?.as_str() {
        Some("PROHIBIT") => return None,
        Some("IGNORE_HEXPROOF") => "HEXPROOF",
        Some("IGNORE_SHROUD") => "SHROUD",
        Some("REQUIRE") => {
            let selector = rule.params.get("objects").cloned();
            let objects = selector.and_then(|v| {
                serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(v).ok()
            });
            let known = ["effect", "objects", "players"];
            let sound = objects.is_some()
                && rule.params.contains_key("players")
                && rule.params.keys().all(|k| known.contains(&k.as_str()));
            return (!sound)
                .then(|| "TARGETING_RULE: REQUIRE takes players and objects only".into());
        }
        _ => return Some("TARGETING_RULE has an effect that a match doesn't read".into()),
    };
    (rule.params.get("keyword").is_none_or(|k| k != keyword))
        .then(|| format!("TARGETING_RULE: this effect needs the keyword {keyword}"))
}

/// The actions on permanents that a prohibition bans whatever causes them.
const BANS: [&str; 6] = [
    "SACRIFICE",
    "UNTAP",
    "PHASE_IN",
    "PHASE_OUT",
    "TURN_FACE_UP",
    "SUSPECT",
];

/// REQ-ING-008. What keeps a ban on an action of permanents, on a kind of ability or on more spells
/// of one kind, or a maximum hand size, from being carried out.
fn ban_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST, Zone};
    let param = |key: &str| rule.params.get(key);
    if let Some(why) = crate::combat::attack::company_fault(rule) {
        return Some(why);
    }
    if rule.kind == RuleKind::Evasion && param("blockedByAll").is_some_and(|v| v != true) {
        return Some("EVASION: blockedByAll is true".into());
    }
    if param(super::open_zones::TOP_CARD).is_some()
        && super::open_zones::top_card_test(rule).is_none()
    {
        return Some(
            "topCard: a test of the card, in a permission or a ZONE_RULE LOOK_AT_TOP for the zone LIBRARY"
                .into(),
        );
    }
    if param("chosenCardType").is_some() {
        let sound = rule.kind == RuleKind::UntapRule
            && super::combat::chosen_card_types(rule).is_some()
            && param("players").is_some()
            && rule.cost.is_none()
            && rule.params.len() == 2;
        return (!sound).then(|| {
            "chosenCardType: two or more card types, in an UNTAP_RULE with players only".into()
        });
    }
    if param(super::specials::IGNORE_COST).is_some()
        && (rule.kind != RuleKind::Prohibition || super::specials::ignore_cost(rule).is_none())
    {
        return Some("ignoreCost: costs that a player can pay, in a PROHIBITION".into());
    }
    if rule.kind == RuleKind::UntapRule
        && let Some(counter) = param("insteadRemoveCounters")
    {
        let sound = counter.as_str().is_some_and(|k| !k.is_empty())
            && param("objects").is_some()
            && (rule.params.keys())
                .all(|k| matches!(k.as_str(), "insteadRemoveCounters" | "objects" | "players"));
        return (!sound).then(|| {
            "UNTAP_RULE: insteadRemoveCounters is a kind of counter, with objects and players only"
                .into()
        });
    }
    if rule.kind == RuleKind::MaxHandSize {
        let sound = ["set", "delta"].iter().all(|key| {
            param(key).is_none_or(|v| {
                v.is_i64() || serde_json::from_value::<ValueExpressionAST>(v.clone()).is_ok()
            })
        });
        return (!sound).then(|| "MAX_HAND_SIZE has a value that a match can't read".into());
    }
    if param("action").is_some_and(|a| a == DECK_LIMIT) {
        let sound = crate::format::stated_copy_limit(rule).is_some();
        return (!sound).then(|| "DECK_LIMIT: a ZONE_RULE with max, a number or ANY".into());
    }
    if param("action").is_some_and(|a| a == "DECK_IDENTITY") {
        let sound = crate::format::stated_identity_exceptions(rule).is_some()
            || crate::format::stated_color_choice(rule).is_some();
        return (!sound).then(|| {
            "DECK_IDENTITY: a ZONE_RULE with anyIdentity or oneColor, a list of types, supertypes \
             and minManaValue"
                .into()
        });
    }
    if param("action").is_some_and(|a| a == "COLOR_WORDS") {
        let sound = super::rules::color_word_rule(rule);
        return (!sound).then(|| "COLOR_WORDS: a ZONE_RULE with chosenColor: true only".into());
    }
    if param("action").is_some_and(|a| a == "DECK_SIZE") {
        let sound = crate::format::lifts_deck_size(rule);
        return (!sound).then(|| "DECK_SIZE: a ZONE_RULE with max ANY only".into());
    }
    if param("action").is_some_and(|a| a == "LEADER_COLOR") {
        let sound = crate::format::chooses_leader_color(rule);
        return (!sound).then(|| "LEADER_COLOR: a ZONE_RULE with choose ONE only".into());
    }
    if param("action").is_some_and(|a| a == "DECK_COLORS") {
        let sound = crate::format::chooses_deck_colors(rule);
        return (!sound).then(|| "DECK_COLORS: a ZONE_RULE with choose TWO only".into());
    }
    if let Some(why) = combat_number_fault(rule) {
        return Some(why);
    }
    if param("action").is_some_and(|a| a == "EXTRA_VOTE") {
        let sound = rule.kind == RuleKind::ZoneRule
            && param("optional").is_none_or(|v| v == true)
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "optional" | "players"));
        return (!sound).then(|| "EXTRA_VOTE: a ZONE_RULE with players and optional: true".into());
    }
    if let Some(name) = param("action").and_then(Value::as_str)
        && [
            super::rules::DRAW_FROM_BOTTOM,
            super::rules::TAKE_TOKENS,
            super::rules::EXTRA_VILLAINOUS_CHOICE,
            super::rules::CASCADE_LAND,
        ]
        .contains(&name)
    {
        let sound = rule.kind == RuleKind::ZoneRule
            && param("players").is_some()
            && rule.cost.is_none()
            && rule.params.len() == 2;
        return (!sound).then(|| format!("{name}: a ZONE_RULE with players only"));
    }
    if param("action").is_some_and(|a| a == super::rules::EXILE_FOUND_CARDS) {
        let sound = rule.kind == RuleKind::ZoneRule
            && param("players").is_some()
            && param("linkId")
                .and_then(Value::as_str)
                .is_some_and(|link| !link.is_empty())
            && param("permission").is_none_or(|name| {
                let name = name.as_str().filter(|name| name.starts_with("PLAY"));
                name.is_some_and(|name| super::play::grant_mode_fault(name).is_none())
            })
            && rule.cost.is_none()
            && rule.params.len() == 3 + usize::from(param("permission").is_some());
        let why = "EXILE_FOUND_CARDS: a ZONE_RULE with players, linkId and perhaps a permission";
        return (!sound).then(|| why.into());
    }
    if param("action").is_some_and(|a| a == super::rules::NOTE_EXILED) {
        let key = param("key").and_then(Value::as_str);
        let sound = rule.kind == RuleKind::ZoneRule
            && param("players").is_some()
            && key.is_some_and(|key| {
                key.strip_prefix(crate::interp::GREATEST_THIS_TURN)
                    .is_some_and(|name| !name.is_empty())
            })
            && rule.cost.is_none()
            && rule.params.len() == 3;
        return (!sound)
            .then(|| "NOTE_EXILED: a ZONE_RULE with players and a turn.greatest key".into());
    }
    if param("action").is_some_and(|a| a == "CONTROL_SEARCHES") {
        let sound = rule.kind == RuleKind::ZoneRule
            && param("players").is_some()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "players"));
        return (!sound).then(|| "CONTROL_SEARCHES: a ZONE_RULE with players only".into());
    }
    if param("action").is_some_and(|a| a == super::rules::SEARCH_TOP) {
        let sound = rule.kind == RuleKind::ZoneRule
            && param("players").is_some()
            && param("count")
                .and_then(|n| n.as_u64())
                .is_some_and(|n| n > 0)
            && rule.cost.is_none()
            && rule.params.len() == 3;
        return (!sound).then(|| "SEARCH_TOP: a ZONE_RULE with players and a count only".into());
    }
    if let Some(fault) = object_law_fault(rule)
        .or_else(|| super::rules::action_only_fault(rule))
        .or_else(|| super::offers::offer_fault(rule))
    {
        return Some(fault);
    }
    // Players described by a predicate, and numbers about the affected player (`live_rules`).
    let described = super::World::described_players(rule).is_some();
    let affected = param("objects").is_some_and(super::combat::names_affected);
    let limited = param("maxSpellsPerTurn").is_some();
    let casts = param("action").is_some_and(|a| a == "CAST" || a == "PLAY_LAND");
    if (described || affected)
        && (rule.kind != RuleKind::Prohibition || !casts || limited || described && affected)
        && (rule.kind != RuleKind::AttackRestriction || affected)
    {
        return Some(
            "only an ATTACK_RESTRICTION or a PROHIBITION of CAST or PLAY_LAND has players described by a predicate or \
             objects that name the AFFECTED player"
                .into(),
        );
    }
    if rule.kind != RuleKind::Prohibition {
        return None;
    }
    let action = param("action")?.as_str()?;
    let selector =
        param("objects").map(|v| serde_json::from_value::<ObjectSelectorAST>(v.clone()).ok());
    if BANS.contains(&action) && param("causes").is_none() {
        let sound = matches!(selector, Some(Some(_)))
            && rule.cost.is_none()
            && rule
                .params
                .keys()
                .all(|k| matches!(k.as_str(), "action" | "objects" | "players"));
        return (!sound)
            .then(|| format!("PROHIBITION {action}: it needs objects, and nothing else"));
    }
    if action == "REMOVE_COUNTERS" {
        // Loyalty costs and the removal of counters by rules aren't covered.
        let sound = matches!(selector, Some(Some(_)))
            && param("counterKind")
                .and_then(Value::as_str)
                .is_some_and(|kind| !kind.is_empty() && kind != "loyalty")
            && rule.params.len() == 3
            && rule.cost.is_none();
        return (!sound).then(|| {
            "PROHIBITION REMOVE_COUNTERS: it needs objects and a counterKind that isn't loyalty"
                .into()
        });
    }
    if action == "EXILE" && param("causes").is_none() {
        return Some("PROHIBITION EXILE: it needs causes".into());
    }
    if action == "BECOME_MONARCH" {
        let sound = param("players").is_some() && rule.params.len() == 2 && rule.cost.is_none();
        return (!sound).then(|| "PROHIBITION BECOME_MONARCH: it needs players alone".into());
    }
    if action == "VENTURE" {
        let sound = param("players").is_some()
            && rule.cost.is_none()
            && param("maxVenturesPerTurn").is_none_or(|n| n.as_u64().is_some_and(|n| n > 0))
            && (rule.params.keys())
                .all(|k| matches!(k.as_str(), "action" | "players" | "maxVenturesPerTurn"));
        return (!sound).then(|| {
            "PROHIBITION VENTURE: it needs players, and maxVenturesPerTurn at most".into()
        });
    }
    if action == "BECOME_NIGHT" {
        let sound = rule.cost.is_none() && rule.params.len() == 1;
        return (!sound).then(|| "PROHIBITION BECOME_NIGHT: it has no other member".into());
    }
    if action == "COPY" {
        let itself = param("objects") == Some(&serde_json::json!({"ref":"SELF"}));
        let sound = itself && rule.cost.is_none() && rule.params.len() == 2;
        return (!sound).then(|| "PROHIBITION COPY: its objects are SELF, and nothing else".into());
    }
    if param("activationKeyword").is_some_and(|k| action != "ACTIVATE" || !k.is_string()) {
        return Some("PROHIBITION: activationKeyword is a word, and only for ACTIVATE".into());
    }
    if param("exceptKeyword").is_some_and(|k| {
        action != "ACTIVATE" || !k.is_string() || param("activationKeyword").is_some()
    }) {
        return Some(
            "PROHIBITION: exceptKeyword is a word, only for ACTIVATE without activationKeyword"
                .into(),
        );
    }
    let counted = matches!(&selector, Some(Some(ObjectSelectorAST::Filter(f)))
        if f.zones.as_deref() == Some(&[Zone::Stack]) && f.count.is_none() && f.ordering.is_none());
    (param("maxSpellsPerTurn").is_some() && selector.is_some() && !counted)
        .then(|| "PROHIBITION maxSpellsPerTurn: its objects are a filter of the STACK".into())
}

/// REQ-ING-008. What keeps a rule about counters that stay or have a ceiling,
/// luminaries without loyalty, or what a spell can be countered by, from being carried out.
fn object_law_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    use fineprint_dsl::expr::ObjectSelectorAST;
    let param = |key: &str| rule.params.get(key);
    let only = |keys: &[&str]| {
        rule.cost.is_none() && rule.params.keys().all(|k| keys.contains(&k.as_str()))
    };
    let selects = |key: &str| {
        param(key).is_some_and(|v| serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok())
    };
    let zone = rule.kind == RuleKind::ZoneRule;
    let checks = rule.kind == RuleKind::SbaRule;
    let law = param("action").or_else(|| param("rule"))?.as_str()?;
    let sound = match law {
        "KEEP_COUNTERS" => {
            zone && only(&["action", "objects"])
                && param("objects") == Some(&serde_json::json!({"ref":"SELF"}))
        }
        "NO_ZERO_LOYALTY" | "LETHAL_BY_POWER" | "LETHAL_SINGLE_SOURCE" => {
            checks && only(&["rule", "objects"]) && selects("objects")
        }
        "COUNTER_LIMIT" => {
            checks
                && only(&["rule", "objects", "counterKind", "limit"])
                && selects("objects")
                && param("counterKind").is_some_and(|k| k.as_str().is_some_and(|k| !k.is_empty()))
                && param("limit").is_some_and(|n| n.as_i64().is_some_and(|n| n >= 0))
        }
        "GAIN_CONTROL" => {
            rule.kind == RuleKind::Prohibition && only(&["action", "objects"]) && selects("objects")
        }
        "SURVEIL_EXTRA" => {
            zone && only(&["action", "players", "amount"])
                && param("amount")
                    .is_some_and(|n| n.as_u64().is_some_and(|n| (1..=64).contains(&n)))
        }
        "COUNTER" if rule.kind == RuleKind::Prohibition => {
            (param("by").is_none() || selects("by"))
                && param("abilities").is_none_or(|v| {
                    v == true && param("nextCast").or(param("castThisTurn")).is_none()
                })
        }
        _ => return None,
    };
    (!sound).then(|| format!("{law}: a wrong kind of rule, or a member that no match reads"))
}

/// The action of the rule about the number of copies in a deck, which no match reads.
const DECK_LIMIT: &str = "DECK_LIMIT";

/// REQ-ING-008. What keeps a number of blockers, a requirement that waits for an attacker or a
/// filter of a TRIGGER_RULE from being carried out.
fn combat_number_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST};
    let param = |key: &str| rule.params.get(key);
    let selector = |key: &str| {
        param(key).is_none_or(|v| serde_json::from_value::<ObjectSelectorAST>(v.clone()).is_ok())
    };
    let only = |keys: &[&str]| rule.params.keys().all(|k| keys.contains(&k.as_str()));
    let whole = |key: &str| param(key).is_none_or(Value::is_u64);
    // Which players are attacked is a test of a player.
    let unread = |v: &Value| {
        ["attackedPlayer", "defendingPlayer"]
            .iter()
            .filter_map(|key| v.get(key))
            .any(|v| {
                serde_json::from_value::<fineprint_dsl::expr::PredicateAST>(v.clone()).is_err()
            })
    };
    if param("attackTarget").is_some_and(unread) {
        return Some("attackTarget: an unreadable test of the attacked player".into());
    }
    match rule.kind {
        RuleKind::BlockCapacity => {
            let sound = param("additional").is_none_or(|v| {
                v.is_u64() || serde_json::from_value::<ValueExpressionAST>(v.clone()).is_ok()
            });
            (!sound).then(|| "BLOCK_CAPACITY: additional is a number".into())
        }
        RuleKind::BlockRestriction if param("maxBlockers").is_some() => {
            let sound = whole("maxBlockers")
                && selector("blockers")
                && only(&["maxBlockers", "blockers", "players"]);
            (!sound).then(|| "BLOCK_RESTRICTION maxBlockers: a number, with blockers only".into())
        }
        RuleKind::BlockRequirement
            if param("minBlockers").is_some() || param("maxBlockers").is_some() =>
        {
            let least = param("minBlockers").and_then(Value::as_u64).unwrap_or(1);
            let most = param("maxBlockers").and_then(Value::as_u64);
            let sound = whole("minBlockers")
                && whole("maxBlockers")
                && least > 0
                && most.is_none_or(|most| most >= least)
                && param("perAttacker").is_some_and(|v| v == true)
                && param("attackers").is_some();
            (!sound).then(|| {
                "BLOCK_REQUIREMENT: minBlockers and maxBlockers are a range, with perAttacker and \
                 attackers"
                    .into()
            })
        }
        RuleKind::AttackAsThough if param("ignore").is_some_and(|v| v == "TAPPING") => {
            let sound = param("attackers").is_some()
                && selector("attackers")
                && only(&["ignore", "attackers", "players"]);
            (!sound)
                .then(|| "ATTACK_AS_THOUGH TAPPING: it needs attackers, and nothing else".into())
        }
        RuleKind::DamageAssignment => {
            const KNOWN: [&str; 12] = [
                "AS_POSITIVE",
                "AS_UNBLOCKED",
                "BANDING",
                "BANDS_WITH_OTHER",
                "BY_DEFENDER",
                "MAY_AS_UNBLOCKED",
                "MAY_DIVIDE_AMONG_DEFENDERS",
                "MAY_TO_CREATURE",
                "NONE",
                "TOUGHNESS",
                "TRAMPLE",
                "TRAMPLE_OVER_LUMINARIES",
            ];
            let sound = param("assignment")
                .and_then(Value::as_str)
                .is_some_and(|a| KNOWN.contains(&a));
            (!sound).then(|| "DAMAGE_ASSIGNMENT: unknown assignment".into())
        }
        RuleKind::AttackRequirement if param("ifAttacking").is_some() => {
            crate::combat::attack::requirement_fault(rule)
        }
        RuleKind::BlockRequirement if param("randomPiles").is_some() => {
            crate::combat::attack::requirement_fault(rule)
        }
        RuleKind::TriggerRule if param("keyword").is_some() || param("rooms").is_some() => {
            let only = |keys: &[&str]| {
                (rule.params.keys()).all(|k| k == "action" || keys.contains(&k.as_str()))
            };
            let ward = param("keyword").is_some_and(|k| k == "WARD")
                && param("action").is_some_and(|a| a == "SUPPRESS")
                && param("objects").is_some()
                && only(&["keyword", "objects", "players"]);
            let rooms = param("rooms").is_some_and(|r| r == true)
                && param("action").is_some_and(|a| a == "ADDITIONAL")
                && only(&["rooms", "players"]);
            (!ward && !rooms).then(|| {
                "TRIGGER_RULE: keyword is WARD, to SUPPRESS those of objects, and rooms is true, \
                 with ADDITIONAL"
                    .into()
            })
        }
        RuleKind::TriggerRule if param("emblems").is_some() => {
            let sound = param("emblems").is_some_and(|v| v == true)
                && param("action").is_some_and(|a| a == "ADDITIONAL")
                && param("players").is_some()
                && selector("causes")
                && only(&["action", "emblems", "players", "kinds", "causes"]);
            (!sound).then(|| {
                "TRIGGER_RULE: emblems is true, with ADDITIONAL, players, kinds and causes".into()
            })
        }
        RuleKind::TriggerRule if param("recipients").is_some() => {
            let sound = param("toPlayer").is_none()
                && param("combat").is_none_or(Value::is_boolean)
                && param("recipients").is_some_and(|v| {
                    serde_json::from_value::<fineprint_dsl::expr::ObjectSelectorAST>(v.clone())
                        .is_ok()
                })
                && param("kinds").is_some_and(|k| *k == serde_json::json!(["DAMAGE_DEALT"]));
            (!sound).then(|| {
                "TRIGGER_RULE: recipients is a selector, for the kinds [DAMAGE_DEALT] alone".into()
            })
        }
        RuleKind::TriggerRule if param("combat").is_some() || param("toPlayer").is_some() => {
            let sound = param("combat").is_none_or(Value::is_boolean)
                && param("toPlayer").is_none_or(|v| v == true)
                && param("kinds").is_some_and(|k| *k == serde_json::json!(["DAMAGE_DEALT"]));
            (!sound).then(|| {
                "TRIGGER_RULE: combat and toPlayer belong to the kinds [DAMAGE_DEALT] alone".into()
            })
        }
        RuleKind::TriggerRule if param("eventPlayers").is_some() => {
            use fineprint_dsl::ability::EventKind as K;
            use fineprint_dsl::expr::PlayerSelectorAST;
            // The events that a player does, whose player is known with them.
            let of_player = [K::LifeGained, K::LifeLost, K::Drawn, K::Cast, K::Discarded];
            let sound = param("eventPlayers")
                .is_some_and(|v| serde_json::from_value::<PlayerSelectorAST>(v.clone()).is_ok())
                && param("kinds")
                    .and_then(Value::as_array)
                    .is_some_and(|kinds| {
                        !kinds.is_empty()
                            && kinds
                                .iter()
                                .all(|k| of_player.iter().any(|p| k == p.as_str()))
                    });
            (!sound).then(|| {
                "TRIGGER_RULE: eventPlayers are players, with kinds of events that a player does"
                    .into()
            })
        }
        _ => None,
    }
}

/// CR 611.2b. Why the duration FOR_AS_LONG_AS `v` would be over before it starts: its predicate is
/// about the effect's controller, and this test holds only for an object. A COMPARE of a COUNT asks
/// about objects.
fn lasting_fault(v: &Value) -> Option<String> {
    fn of_object(p: &Value) -> Option<&str> {
        match p.get("op").and_then(Value::as_str) {
            Some("NOT") => of_object(p.get("condition")?),
            Some("AND" | "OR") => p.get("conditions")?.as_array()?.iter().find_map(of_object),
            _ => {
                let test = p.get("pred")?.as_str()?;
                matches!(test, "HAS_COUNTER" | "TAPPED" | "UNTAPPED").then_some(test)
            }
        }
    }
    let duration = v.get("duration")?;
    if duration.get("kind")? != "FOR_AS_LONG_AS" {
        return None;
    }
    let name = of_object(duration.get("predicate")?)?;
    Some(format!(
        "FOR_AS_LONG_AS: {name} doesn't say of which object, use a COMPARE of a COUNT"
    ))
}

/// What keeps a PROHIBITION by the cause of an action from being carried out.
fn cause_fault(rule: &fineprint_dsl::ability::RuleModification) -> Option<String> {
    let causes = rule.params.get("causes")?;
    if rule.kind != RuleKind::Prohibition && causes.is_object() {
        // in a rule about triggers the causes are the objects of the event, not who acts
        return None;
    }
    if let Some(fault) = super::cost_laws::cost_ban_fault(rule) {
        return fault;
    }
    let action = rule.params.get("action").and_then(Value::as_str);
    let sound = rule.kind == RuleKind::Prohibition
        && rule.cost.is_none()
        && match causes.as_str() {
            Some("OPPONENTS" | "CONTROLLER") => {
                matches!(action, Some("SACRIFICE" | "DISCARD" | "SEARCH_LIBRARY"))
            }
            // Only the player's own triggered abilities.
            Some(super::rules::OWN_TRIGGERS) => {
                matches!(action, Some("SACRIFICE" | "EXILE")) && rule.params.contains_key("objects")
            }
            _ => false,
        }
        && rule.params.keys().all(|key| {
            matches!(key.as_str(), "action" | "causes" | "players")
                || key == "objects" && matches!(action, Some("SACRIFICE" | "EXILE"))
        });
    (!sound).then(|| {
        "PROHIBITION causes: it needs OPPONENTS or CONTROLLER, one of SACRIFICE, DISCARD and \
         SEARCH_LIBRARY, and objects only for SACRIFICE; or OWN_TRIGGERS, SACRIFICE or EXILE, and \
         objects"
            .into()
    })
}

/// The most modes that a spell or an ability can have. To announce one looks at every mode and, for
/// each, at the whole ability again, so the work grows with the square of their number. Definitions
/// are untrusted, and the limit is far above what a printed card needs.
pub(crate) const MAX_MODES: usize = 256;

/// The modes of a spell ability, an activated or a triggered ability.
fn modes_of(a: &AbilityAST) -> Option<&ModeSetAST> {
    match a {
        AbilityAST::Spell(a) => a.modes.as_ref(),
        AbilityAST::Activated(a) => a.modes.as_ref(),
        AbilityAST::Triggered(a) => a.modes.as_ref(),
        AbilityAST::Static(_) | AbilityAST::Replacement(_) | AbilityAST::Keyword(_) => None,
    }
}

fn too_many_modes(a: &AbilityAST) -> Option<String> {
    let count = modes_of(a)?.modes.len();
    (count > MAX_MODES).then(|| format!("{count} modes are above the limit of {MAX_MODES}"))
}

/// REQ-ING-008, REQ-NFR-006, R12. Refuses a definition with an ability of more than [`MAX_MODES`]
/// modes, before anything looks at every mode.
pub(crate) fn check_mode_counts(d: &CardDefinitionDSL) -> Result<(), String> {
    let mut abilities = d.faces.iter().flat_map(|f| &f.abilities);
    let why = abilities.find_map(|a| {
        let why = too_many_modes(a)?;
        let id = &a.base().ability_id;
        Some(format!("{id}: {} ability {id}: {why}", a.kind()))
    });
    why.map_or(Ok(()), Err)
}

fn in_ability(a: &AbilityAST, installed: bool) -> Option<String> {
    let shared = |targets: &Option<Vec<TargetSlotAST>>, modes: &Option<ModeSetAST>| {
        too_many_modes(a)
            .or_else(|| shared_slot(targets.as_deref(), modes.as_ref()))
            .or_else(|| linked_slot(targets.as_deref(), modes.as_ref()))
    };
    match a {
        AbilityAST::Replacement(a) if installed => unread(a),
        AbilityAST::Static(a) if installed => unread_entry_grant(&a.effects, true)
            .or_else(|| super::rules::devotion_fault(a))
            .or_else(|| super::past_events::goaded_fault(a))
            .or_else(|| super::cast_facts::cast_fact_fault(a))
            .or_else(|| {
                a.effects.iter().find_map(|e| match e {
                    // A printed ability that changes damage is a REPLACEMENT ability.
                    StaticEffect::Rule(rule)
                        if super::damage_rules::keeps_damage(rule)
                            || super::damage_rules::withers(rule)
                            || super::damage_rules::infects(rule)
                            || super::damage_rules::leaves_one(rule)
                            || super::damage_rules::holds_damage(rule) =>
                    {
                        super::damage_rules::damage_rule_fault(rule)
                    }
                    StaticEffect::Rule(rule) if rule.kind == RuleKind::DamageRule => {
                        Some("a static ability has no DAMAGE_RULE".into())
                    }
                    StaticEffect::Rule(rule)
                        if rule.kind == RuleKind::DrawRule
                            && ["ability", "uses"]
                                .iter()
                                .any(|k| rule.params.contains_key(*k))
                            || super::replacement::is_dying_rule(rule)
                            || super::replacement::is_entry_rule(rule)
                            || super::replacement::is_replacing_rule(rule) =>
                    {
                        Some("a static ability has no rule that replaces an event".into())
                    }
                    StaticEffect::Rule(rule)
                        if super::cast_grants::is_own_grant(rule)
                            && a.base.functions_in.as_deref()
                                != Some(&[fineprint_dsl::expr::Zone::Stack]) =>
                    {
                        Some("GRANT_CAST_TRIGGER for SELF needs functionsIn STACK".into())
                    }
                    StaticEffect::Rule(rule)
                        if super::rules::hand_exchange(rule)
                            && a.base.functions_in.as_deref()
                                != Some(&[fineprint_dsl::expr::Zone::Hand]) =>
                    {
                        Some("EXILE_HAND_TO_REDRAW needs functionsIn HAND".into())
                    }
                    StaticEffect::Rule(rule) => super::payments::library_price_fault(rule)
                        .or_else(|| super::symbols::x_law_fault(rule))
                        .or_else(|| super::play::use_limit_fault(rule, false))
                        .or_else(|| super::play::look_permission_fault(rule))
                        .or_else(|| super::play::link_of_player_fault(rule))
                        .or_else(|| super::play::exile_look_fault(rule))
                        .or_else(|| super::payments::keyword_price_fault(rule))
                        .or_else(|| super::cost_laws::cost_law_fault(rule))
                        .or_else(|| super::specials::ignore_rule_fault(rule, false))
                        .or_else(|| targeting_fault(rule))
                        .or_else(|| super::payments::land_output::output_law_fault(rule))
                        .or_else(|| super::loyalty_window::loyalty_timing_fault(rule))
                        .or_else(|| super::entry_ban::entry_ban_fault(rule))
                        .or_else(|| super::extra_turns::skipped_turn_fault(rule))
                        .or_else(|| super::cast_grants::cast_grant_fault(rule))
                        .or_else(|| super::cast_grants::next_cast_fault(rule, false))
                        .or_else(|| super::play::cast_zone_fault(rule))
                        .or_else(|| super::play::tapped_permission_fault(rule))
                        .or_else(|| super::play::follow_up_fault(rule))
                        .or_else(|| super::play::free_exile_fault(rule))
                        .or_else(|| super::play::land_ban_fault(rule))
                        .or_else(|| super::play::plot_rule_fault(rule))
                        .or_else(|| super::payments::tribute_fault(rule))
                        .or_else(|| super::instructions::echo_cost_fault(rule))
                        .or_else(|| super::rules::life_floor_fault(rule))
                        .or_else(|| super::leader::tax_fault(rule))
                        .or_else(|| super::rules::further_spells_fault(rule, false))
                        .or_else(|| super::offers::next_roll_fault(rule, false))
                        .or_else(|| super::play::alternative_timing_fault(rule))
                        .or_else(|| ban_fault(rule))
                        .or_else(|| crate::combat::attack::requirement_fault(rule))
                        .or_else(|| cause_fault(rule)),
                    StaticEffect::Char(_) | StaticEffect::Player(_) => None,
                })
            }),
        AbilityAST::Spell(a) => shared(&a.targets, &a.modes),
        AbilityAST::Activated(a) => shared(&a.targets, &a.modes),
        AbilityAST::Triggered(a) => shared(&a.targets, &a.modes),
        AbilityAST::Keyword(k) => super::specials::special_fault(k),
        AbilityAST::Replacement(_) | AbilityAST::Static(_) => None,
    }
}

/// REQ-ING-008. A granted keyword whose special action could never be taken.
fn granted_keyword(map: &Map<String, Value>) -> Option<String> {
    let base = fineprint_dsl::ability::AbilityBase::new("granted");
    let mut k = KeywordInstanceAST::new(base, map.get("keyword")?.as_str()?);
    k.params = serde_json::from_value(map.get("params")?.clone()).ok();
    let why = super::specials::special_fault(&k)?;
    Some(format!("ADD_KEYWORD: {why}"))
}

/// CR 613.1. A granted static ability with an effect in a layer before the one that grants it.
fn late_grant(map: &Map<String, Value>) -> Option<String> {
    let one = map.get("ability").into_iter();
    let many = map.get("abilities").and_then(Value::as_array);
    one.chain(many.into_iter().flatten())
        .filter(|a| a.get("kind").is_some_and(|k| k == "STATIC"))
        .find_map(|a| {
            let AbilityAST::Static(a) = AbilityAST::deserialize(a).ok()? else {
                return None;
            };
            let why = grant_too_late(&a)?;
            Some(format!("STATIC ability {}: {why}", a.base.ability_id))
        })
}

/// REQ-DSL-010, docs/DECISIONS.md "#63 FP-061". CHOOSE_MODE chooses while it resolves, when no
/// target is announced any more (CR 601.2c, 603.3d).
fn mode_targets(map: &Map<String, Value>) -> Option<String> {
    let mode = map.get("modes")?.as_array()?.iter().find(|m| {
        m.get("targets")
            .and_then(Value::as_array)
            .is_some_and(|t| !t.is_empty())
    })?;
    let id = mode.get("id").and_then(Value::as_str).unwrap_or_default();
    Some(format!(
        "CHOOSE_MODE: mode {id} has targets, which a choice on resolution can't announce"
    ))
}

/// The slot numbers of the modes of `set`, or the first one that two modes chosen together share.
/// Modes that can only be chosen one at a time may share a number. A mode that is chosen again gets
/// new numbers (`Script::select`).
fn mode_slots(set: &ModeSetAST) -> Result<BTreeSet<u32>, u32> {
    let most = set.conditional.as_ref().map_or(0, |b| b.max).max(set.max);
    let mut all = BTreeSet::new();
    for slot in set.modes.iter().flat_map(|m| m.targets.iter().flatten()) {
        // The numbers in one list are distinct, so a repeated one is of another mode.
        if !all.insert(slot.slot) && most > 1 {
            return Err(slot.slot);
        }
    }
    Ok(all)
}

fn collision(slot: u32) -> String {
    format!("two of its targets have slot {slot}, so they can't be told apart")
}

/// REQ-ING-008, REQ-DSL-005, CR 601.2c. A slot number that the ability with `targets` and `modes`
/// gives to two targets of one announcement.
fn shared_slot(targets: Option<&[TargetSlotAST]>, modes: Option<&ModeSetAST>) -> Option<String> {
    let chosen = match modes.map(mode_slots)? {
        Ok(chosen) => chosen,
        Err(slot) => return Some(collision(slot)),
    };
    let own = targets.into_iter().flatten().map(|t| t.slot);
    own.into_iter()
        .find(|slot| chosen.contains(slot))
        .map(collision)
}

/// REQ-ING-008, CR 601.2c. A target whose selector names a target: the choices are offered and
/// checked without it.
fn linked_slot(targets: Option<&[TargetSlotAST]>, modes: Option<&ModeSetAST>) -> Option<String> {
    fn names_target(v: &Value) -> bool {
        match v {
            Value::Object(map) => {
                map.get("ref").and_then(Value::as_str) == Some("TARGET")
                    || map.values().any(names_target)
            }
            Value::Array(list) => list.iter().any(names_target),
            _ => false,
        }
    }
    let of_modes = modes
        .iter()
        .flat_map(|m| m.modes.iter())
        .flat_map(|m| m.targets.iter().flatten());
    targets
        .into_iter()
        .flatten()
        .chain(of_modes)
        .find(|t| serde_json::to_value(&t.selector).is_ok_and(|v| names_target(&v)))
        .map(|t| {
            format!(
                "the selector of target slot {} names a target, which a match doesn't read",
                t.slot
            )
        })
}

/// REQ-ING-008. What is wrong with the face `f` as a whole: a printed power or toughness that has no
/// value in play (CR 208.1, 613.4a), a second spell ability with modes, of which the announcement
/// takes one set (CR 601.2b), or a slot number that two of its spell abilities use, whose targets are
/// announced together (CR 601.2c).
pub(super) fn silent_face(f: &CardFaceDSL) -> Option<String> {
    for (name, value) in [("power", &f.power), ("toughness", &f.toughness)] {
        if let Some(value) = value
            && let Err(why) = check_printed_size(value, &f.text)
        {
            return Some(format!("{name} of {}: {why}", f.name));
        }
    }
    let mut used = BTreeSet::new();
    let mut modal = false;
    for a in &f.abilities {
        let AbilityAST::Spell(a) = a else {
            continue;
        };
        if a.modes.is_some() && std::mem::replace(&mut modal, true) {
            let id = &a.base.ability_id;
            return Some(format!(
                "{id}: SPELL ability {id}: another spell ability of this face also has modes, and \
                 only one of them can be announced"
            ));
        }
        let own = a.targets.iter().flatten().map(|t| t.slot);
        let modes = a.modes.iter().flat_map(|set| &set.modes);
        let chosen = modes
            .flat_map(|m| m.targets.iter().flatten())
            .map(|t| t.slot);
        let slots: BTreeSet<u32> = own.chain(chosen).collect();
        if let Some(slot) = slots.intersection(&used).next() {
            let id = &a.base.ability_id;
            return Some(format!(
                "{id}: SPELL ability {id}: another spell ability of this face also has a target \
                 with slot {slot}, so they can't be told apart"
            ));
        }
        used.extend(slots);
    }
    None
}
