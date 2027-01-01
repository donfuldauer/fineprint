// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Parameters of rules about costs, mana and cast permissions (REQ-DSL-013, REQ-CAST-001):
//! `perTarget` and `times` of a cost change, `castFrom` with several origins, bans on what pays a
//! cost, `sources` of a spending permission, mana that changes instead of being lost, and
//! `spendAs` and `entryCounters` of a CAST_PERMISSION.

use super::*;
use crate::actions::ActionHost;
use crate::casting::{CastKind, CastRequest, CostChoice};
use crate::choice::ChoicePayload;
use crate::layers::{RuleEntry, RuleSet};
use crate::mana::ManaType;
use crate::memory::ChoiceValue;
use fineprint_base::ids::EffectId;
use fineprint_dsl::ability::{CostAST, RuleKind, RuleModification};
use fineprint_dsl::card::CardFaceDSL;
use fineprint_dsl::effect::SpendAs;
use fineprint_dsl::expr::{ObjectSelectorAST, ValueExpressionAST};
use serde_json::Value;

/// The value of `causes` for a ban on what pays for spells and activated abilities.
const COSTS: &str = "COSTS";
/// The parameter of a CAST_PERMISSION with the counters that a permanent enters with.
const ENTRY_COUNTERS: &str = "entryCounters";
/// What a CAST_PERMISSION adds to the costs of the spells that it allows.
const ADDITIONAL_PRICE: &str = "additionalCost";

/// The most times that a permission can ask for its additional cost. Definitions are untrusted.
const MAX_PRICE_TIMES: i64 = 256;

/// The payments of an `additionalCost` value.
fn additional_price(value: &Value) -> Option<Vec<CostAST>> {
    let cost: Vec<CostAST> = serde_json::from_value(value.clone()).ok()?;
    let plain = |c: &CostAST| {
        !matches!(
            c,
            CostAST::PayOneOf { .. } | CostAST::Loyalty { .. } | CostAST::TapSource
        )
    };
    (!cost.is_empty() && cost.iter().all(plain) && !super::symbols::has_x(&cost)).then_some(cost)
}

fn spend_as(value: &Value) -> Option<SpendAs> {
    match value.as_str()? {
        "ANY_COLOR" => Some(SpendAs::AnyColor),
        "ANY_TYPE" => Some(SpendAs::AnyType),
        "COLORLESS_AS_ANY_COLOR" => Some(SpendAs::ColorlessAsAnyColor),
        "SNOW_AS_ANY_COLOR" => Some(SpendAs::SnowAsAnyColor),
        _ => None,
    }
}

/// The mana type that a symbol like `{C}` names.
pub(super) fn mana_type(value: &Value) -> Option<ManaType> {
    Some(match value.as_str()? {
        "{W}" => ManaType::White,
        "{U}" => ManaType::Blue,
        "{B}" => ManaType::Black,
        "{R}" => ManaType::Red,
        "{G}" => ManaType::Green,
        "{C}" => ManaType::Colorless,
        _ => return None,
    })
}

/// The action of a MANA_RULE of a spell that no mana can be spent to cast.
const NO_MANA: &str = "NO_MANA";
/// The parameter of a CAST_PERMISSION with the keywords that the spell gains until end of turn.
const GAINS: &str = "gains";
/// The member of a permission after which the spell is exiled instead of put into a graveyard.
const EXILE_AFTER: &str = "exileOnGraveyard";
/// The member of a permission that also allows the cards in other players' graveyards.
const ANY_GRAVEYARD: &str = "anyGraveyard";
/// The member of such a permission that treats those cards as though they were in the player's own
/// graveyard: costs that work only from there can be paid too.
const AS_YOURS: &str = "asYours";
/// The member of a permission with the subtypes that the spell and its permanent have in addition.
const ADDED_SUBTYPES: &str = "addSubtypes";
/// The member of a permission for the top card of the graveyard alone.
const TOP_ONLY: &str = "topOnly";
/// The member of a ban on costs that leaves the costs of mana abilities alone.
const EXCEPT_MANA: &str = "exceptManaAbilities";

/// The member of an ALT_COST_GRANT for `spells` with the keyword whose cost it is.
pub(super) const AS_KEYWORD: &str = "asKeyword";

/// The action of a MANA_RULE by which mana is spent only as though it were colorless, unless it is of
/// the type that `except` names.
pub(super) const ONLY_COLORLESS: &str = "SPEND_ONLY_AS_COLORLESS";
/// The member of that rule with the symbol of the other mana.
const EXCEPT: &str = "except";

/// CR 609.4b. The spending tag of the rule `params` with the action [`ONLY_COLORLESS`].
pub(super) fn only_colorless_tag(
    params: &std::collections::BTreeMap<String, Value>,
) -> Option<String> {
    let symbol = params.get(EXCEPT)?;
    mana_type(symbol)?;
    let letter = symbol.as_str()?.chars().nth(1)?;
    Some(crate::mana::as_colorless_tag(letter))
}

/// The member of a SPEND_AS rule that is about the mana cost of one spell, which its player picks
/// while casting it.
pub(super) const ONE_SPELL: &str = "oneSpell";

/// Whether a spell uses such a permission, in its memory.
const FREE_COST: &str = "cast.freeCost";

fn on_stack(o: &crate::zones::ObjectRecord) -> bool {
    o.zone == ZoneId::Stack
}

/// The member of a SPEND_AS rule that is about activated abilities gained from other objects alone.
const BORROWED: &str = "borrowedOnly";
/// The member of a permission with how often its `additionalCost` is paid.
const PRICE_TIMES: &str = "additionalTimes";

/// CR 609.4b, 113.10. Whether the SPEND_AS rule `entry` is about the activated ability `name`, if it
/// is only about abilities that an object gained from another one.
pub(super) fn spends_on(entry: &RuleEntry, name: Option<&str>) -> bool {
    !entry.modification.params.contains_key(BORROWED)
        || name.is_some_and(|name| name.starts_with("acquired."))
}

/// Whether the permission `entry` is also about other players' graveyards.
pub(super) fn any_graveyard(entry: &RuleEntry) -> bool {
    let value = entry.modification.params.get(ANY_GRAVEYARD);
    value.is_some_and(|v| *v == true)
}

/// Whether the permission `entry` is about the top card of a graveyard alone.
pub(super) fn top_only(entry: &RuleEntry) -> bool {
    let value = entry.modification.params.get(TOP_ONLY);
    value.is_some_and(|v| *v == true)
}

/// Whether the permission `entry` treats the cards in other graveyards as cards in one's own.
pub(super) fn as_yours(entry: &RuleEntry) -> bool {
    let value = entry.modification.params.get(AS_YOURS);
    any_graveyard(entry) && value.is_some_and(|v| *v == true)
}

/// The creature types of an `addSubtypes` value.
fn added_subtypes(value: &Value) -> Option<Vec<String>> {
    let names = value.as_array().filter(|list| !list.is_empty())?;
    let vocab = RulesVocabulary::bundled().ok()?;
    let known = |name: &str| {
        vocab.subtype_groups.iter().any(|g| {
            g.card_types.iter().any(|t| t == "Creature") && g.subtypes.iter().any(|s| s == name)
        })
    };
    let names = names.iter().map(|n| n.as_str().filter(|n| known(n)));
    names.map(|n| n.map(str::to_owned)).collect()
}

/// CR 118.3a, 601.3. Whether the spell with this face says that no mana can be spent on it.
pub(super) fn refuses_mana(face: &fineprint_dsl::card::CardFaceDSL) -> bool {
    use fineprint_dsl::ability::{AbilityAST, StaticEffect};
    face.abilities.iter().any(|a| {
        matches!(a, AbilityAST::Static(a) if a.effects.iter().any(|e| {
            matches!(e, StaticEffect::Rule(r) if r.kind == RuleKind::ManaRule
                && r.params.get("action").is_some_and(|v| v == NO_MANA))
        }))
    })
}

/// CR 609.4b. The spending tag of a SPEND_AS rule for mana of one type only, which it can spend as
/// one other or as any color.
pub(super) fn recolor_tag(params: &std::collections::BTreeMap<String, Value>) -> Option<String> {
    let letter = |value: &Value| {
        mana_type(value)?;
        value.as_str()?.chars().nth(1)
    };
    let from = letter(params.get("mana")?)?;
    let to = match params.get("as")? {
        any if any == "ANY_COLOR" => '*',
        one => letter(one).filter(|to| *to != from)?,
    };
    Some(format!("spend-as:mana:{from}>{to}"))
}

/// The keywords of a `gains` value: each one works without parameters.
fn gained(value: &Value) -> Option<Vec<String>> {
    let names = value.as_array().filter(|list| !list.is_empty())?;
    names
        .iter()
        .map(|name| {
            let base = fineprint_dsl::ability::AbilityBase::new("gained");
            let k = fineprint_dsl::ability::KeywordInstanceAST::new(base, name.as_str()?);
            crate::keywords::ALL_KEYWORDS.get(&k.keyword)?;
            crate::keywords::check_instance(&k).ok()?;
            Some(k.keyword)
        })
        .collect()
}

/// The kinds and numbers of counters of an `entryCounters` value.
fn entry_counters(value: &Value) -> Option<Vec<(String, u32)>> {
    let map = value.as_object().filter(|m| !m.is_empty())?;
    map.iter()
        .map(|(kind, n)| {
            let n = match n {
                Value::Object(value) if value.len() == 1 => value.get("LITERAL")?,
                n => n,
            };
            let n = u32::try_from(n.as_u64()?).ok().filter(|n| *n > 0)?;
            (!kind.is_empty()).then(|| (kind.clone(), n))
        })
        .collect()
}

fn is_value(raw: &Value) -> bool {
    serde_json::from_value::<ValueExpressionAST>(raw.clone()).is_ok()
}

/// CR 113.6b, 601.2f. Whether `rule` of a spell changes the cost of spells that target that spell.
pub(super) fn prices_targeting_itself(rule: &RuleModification) -> bool {
    matches!(rule.kind, RuleKind::CostReduction | RuleKind::CostIncrease)
        && rule.params.get("ifTargetMatches")
            == Some(&serde_json::json!({"zones":["STACK"],"pred":"SAME_AS","ref":"SELF"}))
}

fn is_filter(raw: &Value) -> bool {
    matches!(
        serde_json::from_value(raw.clone()),
        Ok(ObjectSelectorAST::Filter(_))
    )
}

/// The origins that the `castFrom` of a cost change names.
fn origins(raw: &Value) -> Vec<&str> {
    match raw {
        Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
        one => one.as_str().into_iter().collect(),
    }
}

/// Whether `rule` makes activated abilities of `objects` cost a sacrifice too.
pub(super) fn imposed_sacrifice(rule: &RuleModification) -> bool {
    let known = |key: &String| matches!(key.as_str(), "activationOnly" | "objects" | "players");
    rule.kind == RuleKind::CostIncrease
        && rule
            .params
            .get("activationOnly")
            .is_some_and(|v| *v == true)
        && rule.params.keys().all(known)
        && matches!(
            rule.cost.as_deref(),
            Some([CostAST::Sacrifice {
                count: ValueExpressionAST::Literal(1..),
                ..
            }])
        )
}

/// REQ-ING-008. Why play would never read one of the parameters of this module.
pub(super) fn cost_law_fault(rule: &RuleModification) -> Option<String> {
    let param = |key: &str| rule.params.get(key);
    let why = |text: &str| Some(text.to_owned());
    if let Some(fault) = super::payments::own_mana_fault(rule) {
        return Some(fault);
    }
    let price = matches!(rule.kind, RuleKind::CostReduction | RuleKind::CostIncrease);
    let mana = matches!(rule.cost.as_deref(), Some([CostAST::PayMana { .. }]));
    let sacrifices_one = rule.kind == RuleKind::CostIncrease
        && matches!(
            rule.cost.as_deref(),
            Some([CostAST::Sacrifice {
                count: ValueExpressionAST::Literal(1..),
                ..
            }])
        );
    if let Some(each) = param("perTarget") {
        let life = rule.kind == RuleKind::CostIncrease
            && matches!(rule.cost.as_deref(), Some([CostAST::PayLife { .. }]));
        let amount = (mana || life) != (rule.cost.is_none() && param("genericAmount").is_some());
        let clash = [
            "ifTargetMatches",
            "perTargetBeyondFirst",
            "activationOnly",
            "costKeyword",
            "times",
        ];
        if !price
            || !(each == true || is_filter(each))
            || !amount
            || clash.iter().any(|k| param(k).is_some())
        {
            return why(
                "perTarget is true or a filter of objects, in a COST_REDUCTION or COST_INCREASE of mana, or \
                 COST_INCREASE of life, for spells",
            );
        }
    }
    if let Some(times) = param("times")
        && price
        && (!(mana || sacrifices_one)
            || !is_value(times)
            || param("genericAmount").is_some()
            || param("perTargetBeyondFirst").is_some())
    {
        return why(
            "times of a cost change is a value, beside a cost of one PAY_MANA, or of one SACRIFICE \
             of a number of permanents in a COST_INCREASE",
        );
    }
    if let Some(from) = param("castFrom")
        && price
    {
        let named = origins(from);
        let known = named.iter().all(|o| {
            matches!(
                *o,
                "YOUR_GRAVEYARD" | "ANY_GRAVEYARD" | "EXILE" | "OUTSIDE_YOUR_HAND"
            )
        });
        let whole = from.as_array().is_none_or(|l| l.len() == named.len());
        if named.is_empty() || !known || !whole {
            return why(
                "castFrom names YOUR_GRAVEYARD, ANY_GRAVEYARD, EXILE or OUTSIDE_YOUR_HAND, or a list",
            );
        }
    }
    if let Some(value) = param(AS_KEYWORD)
        && (rule.kind != RuleKind::AltCostGrant
            || !matches!(value.as_str(), Some("PROWL" | "FREERUNNING"))
            || param("spells").is_none()
            || param("keyword").is_none_or(|k| k != "ALTERNATIVE"))
    {
        return why(
            "asKeyword is PROWL or FREERUNNING, in an ALT_COST_GRANT ALTERNATIVE for spells",
        );
    }
    if rule.kind == RuleKind::ManaRule {
        let action = param("action").and_then(Value::as_str);
        if action == Some("LOST_BECOMES") && param("mana").and_then(mana_type).is_none() {
            return why("MANA_RULE LOST_BECOMES needs `mana` with one symbol like {C}");
        }
        if action == Some(ONLY_COLORLESS)
            && (only_colorless_tag(&rule.params).is_none()
                || rule.cost.is_some()
                || rule
                    .params
                    .keys()
                    .any(|k| !["action", "players", EXCEPT].contains(&k.as_str())))
        {
            return why("MANA_RULE SPEND_ONLY_AS_COLORLESS: players and `except` with one symbol");
        }
        if action == Some("SPEND_AS") && param("sources").is_some_and(|s| !is_filter(s)) {
            return why("MANA_RULE SPEND_AS: `sources` is a filter of objects");
        }
    }
    if rule.kind == RuleKind::ManaRule {
        let action = param("action").and_then(Value::as_str);
        if action == Some("SPEND_AS")
            && param("mana").is_some()
            && recolor_tag(&rule.params).is_none()
        {
            return why("MANA_RULE SPEND_AS: `mana` is one symbol, spent as ANY_COLOR or a symbol");
        }
        if let Some(value) = param(ONE_SPELL)
            && (action != Some("SPEND_AS")
                || *value != true
                || param("as").is_none_or(|v| v != "ANY_TYPE")
                || rule
                    .params
                    .keys()
                    .any(|k| !["action", "as", "players", ONE_SPELL].contains(&k.as_str())))
        {
            return why("oneSpell is true, in a MANA_RULE SPEND_AS ANY_TYPE with players alone");
        }
        if let Some(value) = param(BORROWED)
            && (action != Some("SPEND_AS") || *value != true)
        {
            return why("borrowedOnly is true, in a MANA_RULE SPEND_AS");
        }
        let own = serde_json::json!({"ref":"SELF"});
        if action == Some(NO_MANA)
            && (param("objects") != Some(&own) || rule.params.len() != 2 || rule.cost.is_some())
        {
            return why("MANA_RULE NO_MANA is about the objects SELF and says nothing else");
        }
    }
    let permission = rule.kind == RuleKind::CastPermission;
    if let Some(value) = param(GAINS)
        && (!permission || gained(value).is_none())
    {
        return why("gains: a list of keywords without parameters, in a CAST_PERMISSION");
    }
    if let Some(value) = param("spendAs")
        && permission
        && (spend_as(value).is_none() || param("onlyMode").is_some())
    {
        return why(
            "CAST_PERMISSION: spendAs is ANY_COLOR, ANY_TYPE, COLORLESS_AS_ANY_COLOR or SNOW_AS_ANY_COLOR, without onlyMode",
        );
    }
    if let Some(value) = param(EXILE_AFTER)
        && permission
        && value != true
    {
        return why("CAST_PERMISSION: exileOnGraveyard is true or left out");
    }
    for key in [ANY_GRAVEYARD, TOP_ONLY] {
        let Some(value) = param(key) else { continue };
        let clash = ["onlyMode", "limit", "onceOnYourTurn", "oncePerTurn"];
        // One card each turn, or one in all, is counted for every graveyard.
        let counted =
            |k: &str| key == ANY_GRAVEYARD && (k == "onceOnYourTurn" || k == "limit" && permission);
        if !(permission || rule.kind == RuleKind::PlayPermission)
            || value != true
            || param("zone").is_none_or(|z| z != "GRAVEYARD")
            || param("objects").is_none()
            || param("objects").is_some_and(|o| o.get("ref").is_some())
            || clash.iter().any(|k| param(k).is_some() && !counted(k))
        {
            return why(
                "anyGraveyard and topOnly are true, in a permission for the zone GRAVEYARD with a \
                 filter of objects and no limit (only onceOnYourTurn or limit beside anyGraveyard)",
            );
        }
    }
    if let Some(times) = param(PRICE_TIMES)
        && (!permission || param(ADDITIONAL_PRICE).is_none() || !is_value(times))
    {
        return why("additionalTimes is a value, beside the additionalCost of a CAST_PERMISSION");
    }
    if let Some(value) = param(AS_YOURS)
        && (!permission || *value != true || param(ANY_GRAVEYARD).is_none())
    {
        return why("asYours is true, in a CAST_PERMISSION with anyGraveyard");
    }
    if let Some(value) = param(ADDED_SUBTYPES)
        && (!permission || added_subtypes(value).is_none())
    {
        return why("addSubtypes: a list of creature types, in a CAST_PERMISSION");
    }
    if let Some(value) = param(ADDITIONAL_PRICE) {
        let clash = ["onlyMode", "spells", "limit"];
        if !permission
            || additional_price(value).is_none()
            || rule.cost.is_some()
            || clash.iter().any(|k| param(k).is_some())
        {
            return why(
                "additionalCost: a list of payments that name no X, in a CAST_PERMISSION without \
                 a cost, onlyMode or limit",
            );
        }
    }
    let exiles = rule.kind == RuleKind::ZoneRule
        && param("action").is_some_and(|a| a == "EXILE_AS_RESOLVES");
    if let Some(value) = param(ENTRY_COUNTERS)
        && (!(permission || exiles) || entry_counters(value).is_none())
    {
        return why(
            "entryCounters: numbers of counters by kind, in a CAST_PERMISSION or a ZONE_RULE \
             EXILE_AS_RESOLVES",
        );
    }
    None
}

/// Whether `rule` states a ban on what pays a cost, if its `causes` say COSTS.
pub(super) fn cost_ban_fault(rule: &RuleModification) -> Option<Option<String>> {
    if rule.kind != RuleKind::Prohibition || rule.params.get("causes")? != COSTS {
        return None;
    }
    let action = rule.params.get("action").and_then(Value::as_str);
    let sound = rule.cost.is_none()
        && matches!(action, Some("SACRIFICE" | "PAY_LIFE"))
        && rule.params.iter().all(|(key, value)| match key.as_str() {
            "action" | "causes" | "players" => true,
            "objects" => action == Some("SACRIFICE") && is_filter(value),
            EXCEPT_MANA => *value == true,
            _ => false,
        });
    Some((!sound).then(|| {
        "PROHIBITION causes COSTS: it bans PAY_LIFE, or SACRIFICE with a filter of objects".into()
    }))
}

/// REQ-ING-008. Why the `altCost` of a copied card that is cast can't be read.
pub(super) fn copy_price_fault(call: &serde_json::Map<String, Value>) -> Option<String> {
    if call.get("id")? != "native.copy.cast_copy_of_card" {
        return None;
    }
    let params = call.get("params")?;
    if let Some(named) = params.get(crate::support::smoke::NAMED_CARDS) {
        let ids = serde_json::from_value::<Vec<String>>(named.clone()).unwrap_or_default();
        let unlike: std::collections::BTreeSet<&String> = ids.iter().collect();
        if !(1..=64).contains(&ids.len())
            || unlike.len() != ids.len()
            || ids.iter().any(String::is_empty)
            || params.get("objects").is_some()
        {
            let why = "namedCards is a list of different cards, without objects";
            return Some(format!("native.copy.cast_copy_of_card: {why}"));
        }
    }
    if let Some(less) = params.get("less")
        && !(less.as_i64().is_some_and(|n| (1..=64).contains(&n))
            && params.get("offer").is_none()
            && params.get("withoutPaying").is_none_or(|v| v == false))
    {
        let why = "less is a positive number, without offer and withoutPaying";
        return Some(format!("native.copy.cast_copy_of_card: {why}"));
    }
    let cost: Result<Vec<CostAST>, _> = serde_json::from_value(params.get("altCost")?.clone());
    let sound =
        cost.is_ok_and(|c| !c.is_empty()) && params.get("withoutPaying").is_none_or(|v| v == false);
    (!sound).then(|| {
        "native.copy.cast_copy_of_card: altCost is a list of costs, without withoutPaying".into()
    })
}

/// CR 106.4, 101.2. The type that unspent mana of `player` becomes instead of being lost.
pub(super) fn lost_becomes(rules: &RuleSet, player: PlayerId) -> Option<ManaType> {
    rules
        .applying(RuleKind::ManaRule, player)
        .filter(|e| e.action() == Some("LOST_BECOMES"))
        .find_map(|e| mana_type(e.modification.params.get("mana")?))
}

/// CR 601.2a. Whether a spell of `caster` from the zone `from` fits `castFrom`.
pub(super) fn cast_from(raw: &Value, from: Option<ZoneId>, caster: PlayerId) -> bool {
    from.is_some_and(|zone| {
        origins(raw).into_iter().any(|origin| match origin {
            "YOUR_GRAVEYARD" => zone == ZoneId::Graveyard(caster),
            "ANY_GRAVEYARD" => matches!(zone, ZoneId::Graveyard(_)),
            "EXILE" => zone == ZoneId::Exile,
            "OUTSIDE_YOUR_HAND" => zone != ZoneId::Hand(caster),
            _ => false,
        })
    })
}

impl World {
    /// CR 101.2, 707.10. Whether the spell `id` says that it can't be copied.
    pub(super) fn copy_banned(&self, id: ObjectId) -> bool {
        use fineprint_dsl::ability::{AbilityAST, StaticEffect};
        let own = |a: &AbilityAST| {
            matches!(a, AbilityAST::Static(a) if a.effects.iter().any(|e| {
                matches!(e, StaticEffect::Rule(r) if r.kind == RuleKind::Prohibition
                    && r.params.get("action").is_some_and(|v| v == "COPY"))
            }))
        };
        // CR 101.2. An ability says it with a marker among its instructions.
        let marked = |i: &fineprint_dsl::effect::Instruction| {
            matches!(i, fineprint_dsl::effect::Instruction::NativeEffect(n)
                if n.id == "native.ability.uncopyable")
        };
        if (self.play.stack.iter().find(|e| e.id == id))
            .is_some_and(|e| e.instructions.iter().any(marked))
        {
            return true;
        }
        self.zones
            .object(id)
            .is_some_and(|o| o.zone == ZoneId::Stack)
            && self.face(id).is_some_and(|f| f.abilities.iter().any(own))
    }

    /// CR 107.3a. The least X that the mana ability `name` of `id` can remove counters for.
    pub(super) fn least_mana_x(&self, player: PlayerId, id: ObjectId, name: &str) -> u64 {
        let req = CastRequest {
            caster: player,
            object: id,
            kind: CastKind::Ability {
                ability_id: name.to_owned(),
            },
        };
        self.x_law(&req).min
    }

    /// Whether `id` has the counters for the least X of its mana ability `name`.
    pub(super) fn has_least_mana_x(&self, player: PlayerId, id: ObjectId, name: &str) -> bool {
        let Some(a) = self.activation(id, name) else {
            return true;
        };
        a.cost.iter().all(|cost| match cost {
            CostAST::RemoveCounters {
                kind,
                amount: ValueExpressionAST::X,
                ..
            } => {
                let held = u64::try_from(self.events.markers().counter(id, kind)).unwrap_or(0);
                self.least_mana_x(player, id, name) <= held
            }
            _ => true,
        })
    }

    /// CR 101.2, 118.3. Whether `player` can't do `action`, to `object` if there is one, to pay for
    /// a spell or an activated ability. Costs of a resolution and of special actions are others.
    pub(super) fn cost_banned(
        &self,
        player: PlayerId,
        action: &str,
        object: Option<ObjectId>,
    ) -> bool {
        let mana = matches!(&self.play.activating,
            Some((_, a, _)) if a.base.is_mana_ability == Some(true));
        self.cost_banned_for(player, action, object, mana)
    }

    /// The same, for a mana ability if `mana` is true (CR 605.1a).
    pub(super) fn cost_banned_for(
        &self,
        player: PlayerId,
        action: &str,
        object: Option<ObjectId>,
        mana: bool,
    ) -> bool {
        if self.play.paying_on_resolution || self.play.hooks.special_object.is_some() {
            return false;
        }
        let bans = self.play.rules.applying(RuleKind::Prohibition, player);
        bans.filter(|e| {
            e.action() == Some(action)
                && e.modification
                    .params
                    .get("causes")
                    .is_some_and(|c| c == COSTS)
                && !(mana && e.modification.params.contains_key(EXCEPT_MANA))
        })
        .any(|e| {
            !e.modification.params.contains_key("objects")
                || object.is_some_and(|id| self.combat_selects(e, "objects", id))
        })
    }

    /// CR 609.4b. Whether the SPEND_AS rule `entry` is about the abilities of `source`.
    pub(super) fn spends_for(&self, entry: &RuleEntry, source: Option<ObjectId>) -> bool {
        use crate::interp::InterpEnv;
        let Some(raw) = entry.modification.params.get("sources") else {
            return true;
        };
        let Some(view) = source.and_then(|id| self.object(id).or_else(|| self.lki(id))) else {
            return false;
        };
        let mut about = entry.clone();
        about
            .modification
            .params
            .insert("objects".into(), raw.clone());
        self.covers(&about, &view)
    }

    /// The zone of `req`'s card, as a permission names it.
    fn permission_zone(&self, req: &CastRequest) -> Option<&'static str> {
        Some(match self.zones.object(req.object)?.zone {
            ZoneId::Hand(_) => "HAND",
            ZoneId::Graveyard(_) => "GRAVEYARD",
            ZoneId::Library(_) => "LIBRARY",
            ZoneId::Exile => "EXILE",
            _ => return None,
        })
    }

    /// The static permissions with the parameter `key` that allow the cast `req`.
    fn permissions_with<'a>(
        &'a self,
        req: &'a CastRequest,
        key: &'a str,
    ) -> impl Iterator<Item = &'a RuleEntry> + 'a {
        let zone = self.permission_zone(req);
        let rules = self
            .play
            .rules
            .applying(RuleKind::CastPermission, req.caster);
        rules.filter(move |e| {
            let params = &e.modification.params;
            let CastKind::Spell {
                face_index,
                cast_mode,
            } = &req.kind
            else {
                return false;
            };
            params.contains_key(key)
                && zone.is_some_and(|z| params.get("zone").is_some_and(|v| v == z))
                && self.permission_covers(e, req.caster, req.object, *face_index, Some(cast_mode))
        })
    }

    /// The effects that let `player` pay the mana cost of one spell with mana of any type.
    fn one_spell_permissions(&self, player: PlayerId) -> impl Iterator<Item = EffectId> + '_ {
        let rules = self.play.rules.applying(RuleKind::ManaRule, player);
        rules
            .filter(|e| e.modification.params.contains_key(ONE_SPELL))
            .filter_map(|e| e.modification.params.get("resolvedPriceId")?.as_u64())
            .map(EffectId::new)
            .filter(|id| self.play.hooks.flow.post.rule_effect(*id).is_some())
    }

    /// CR 609.4b, 118.9. The tags that let mana of any type pay the symbols of the mana cost of the
    /// spell `id`, if such a permission is used for it or, before that is decided, can be. An
    /// alternative or additional cost is paid as usual.
    pub(super) fn free_symbols(
        &self,
        player: PlayerId,
        id: ObjectId,
        face: Option<&CardFaceDSL>,
    ) -> Vec<String> {
        let decided = (self.memories.get(id)).and_then(|m| m.choice(FREE_COST));
        let used = match decided {
            Some(ChoiceValue::Number(n)) if self.zones.object(id).is_some_and(on_stack) => *n > 0,
            _ => self.one_spell_permissions(player).next().is_some(),
        };
        let alternative = (self.play.proposals.get(&id))
            .is_some_and(|proposal| proposal.costs.alternative.is_some());
        let Some(mana) = face
            .and_then(|f| f.mana_cost.as_ref())
            .filter(|_| used && !alternative)
        else {
            return vec![];
        };
        let symbols: Vec<String> = mana.symbols().iter().map(ToString::to_string).collect();
        "WUBRGC"
            .chars()
            .filter_map(|c| {
                let n = symbols.iter().filter(|s| s.contains(c)).count();
                (n > 0).then(|| format!("{}{c}{n}", crate::mana::FREE_SYMBOLS))
            })
            .collect()
    }

    /// CR 601.2b, 609.4b. Asks whether the spell `id` that is being cast uses up a permission of
    /// [`World::free_symbols`].
    pub(super) fn offer_free_spending(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        req: &CastRequest,
        id: ObjectId,
        costs: &CostChoice,
    ) -> Result<(), Interrupt> {
        let CastKind::Spell { cast_mode, .. } = &req.kind else {
            return Ok(());
        };
        let Some(permission) = self.one_spell_permissions(req.caster).next() else {
            return Ok(());
        };
        let plain = costs.alternative.is_none()
            && cast_mode != "ALTERNATIVE"
            && self.zones.object(id).is_some_and(|o| !o.face_down);
        let face = self.face(id).cloned().filter(|_| plain);
        let some = !self.free_symbols(req.caster, id, face.as_ref()).is_empty();
        let used = some
            && super::replacement::ask(
                choices,
                req.caster,
                id,
                ChoicePayload::ChooseOptionalTrigger {
                    description: "Spend mana as though it were mana of any type?".into(),
                },
                ChoiceResponse::Yes,
            )? == ChoiceResponse::Yes;
        if used {
            self.expire_flow_with(None, vec![permission])?;
        }
        let memory = self.memories.get_mut_or_default(id);
        memory.set_choice(FREE_COST, ChoiceValue::Number(i64::from(used)));
        Ok(())
    }

    /// CR 609.4b. How mana can be spent on a spell that a static permission allows.
    pub(super) fn permission_spending(&self, req: &CastRequest) -> Option<SpendAs> {
        let kinds: Vec<_> = self
            .permissions_with(req, "spendAs")
            .filter_map(|e| spend_as(e.modification.params.get("spendAs")?))
            .collect();
        // The widest of several permissions.
        [SpendAs::AnyType, SpendAs::AnyColor]
            .into_iter()
            .find(|k| kinds.contains(k))
            .or_else(|| kinds.first().copied())
    }

    /// CR 601.2f, 118.8. What the permission that `req` is cast with adds to its cost: nothing, if
    /// it could be cast without a permission that adds something.
    pub(super) fn permission_price(&self, req: &CastRequest) -> Vec<CostAST> {
        let read = |e: &RuleEntry| {
            let params = &e.modification.params;
            let once = additional_price(params.get(ADDITIONAL_PRICE)?)?;
            let Some(times) = params.get(PRICE_TIMES) else {
                return Some(once);
            };
            // CR 601.2f. Counted as the cost is determined.
            let times: ValueExpressionAST = serde_json::from_value(times.clone()).ok()?;
            let ctx = Self::rule_context(e);
            let n = crate::interp::eval_value(self, &ctx, &times).ok()?;
            let n = usize::try_from(n.clamp(0, MAX_PRICE_TIMES)).ok()?;
            Some(std::iter::repeat_n(once, n).flatten().collect())
        };
        let found = self.permissions_with(req, ADDITIONAL_PRICE).find_map(read);
        let Some(found) = found else {
            return vec![];
        };
        let mut other = self.clone();
        other.play.rules.retain(RuleKind::CastPermission, |e| {
            !e.modification.params.contains_key(ADDITIONAL_PRICE)
        });
        if other.play_allowed(req.caster, req.object, Some(req)) {
            return vec![];
        }
        found
    }

    /// CR 614.1c, 601.3. The counters that the permanent of `req` enters with, by the permission it
    /// is cast with: the limited one `used`, else one without which it couldn't be cast.
    pub(super) fn permission_counters(
        &self,
        req: &CastRequest,
        used: Option<&(ObjectId, String)>,
    ) -> Vec<(String, u32)> {
        self.permission_extras(req, used, ENTRY_COUNTERS, entry_counters)
    }

    /// CR 601.3, 400.7a. The keywords that the spell of `req` gains until end of turn, by the
    /// permission it is cast with, found as in [`World::permission_counters`].
    pub(super) fn permission_keywords(
        &self,
        req: &CastRequest,
        used: Option<&(ObjectId, String)>,
    ) -> Vec<String> {
        self.permission_extras(req, used, GAINS, gained)
    }

    /// CR 205.1b, 601.3. The subtypes that the spell of `req` and its permanent have in addition, by
    /// the permission it is cast with, found as in [`World::permission_counters`].
    pub(super) fn permission_subtypes(
        &self,
        req: &CastRequest,
        used: Option<&(ObjectId, String)>,
    ) -> Vec<String> {
        self.permission_extras(req, used, ADDED_SUBTYPES, added_subtypes)
    }

    /// CR 400.7a. The spell `id` has these subtypes in addition, and so does its permanent.
    pub(super) fn keep_subtypes(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        id: ObjectId,
        subtypes: &[String],
    ) -> Result<(), Interrupt> {
        if subtypes.is_empty() {
            return Ok(());
        }
        let step = serde_json::from_value(serde_json::json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "effects":[{"type":"CHAR","layer":"4","affected":{"ref":"SELF"},
                "modification":{"op":"ADD_TYPES","subtypes":subtypes}}],
            "duration":{"kind":"PERMANENT"}}))
        .map_err(|e| failure(e.to_string()))?;
        let ctx = super::environment::context(player, id);
        self.instruction(choices, &ctx, &step)
    }

    /// CR 614.1a, 601.3. Whether the spell of `req` is exiled instead of being put into a graveyard,
    /// by the permission without a limit that it is cast with.
    pub(super) fn permission_exiles(&self, req: &CastRequest) -> bool {
        let yes = |value: &Value| (*value == true).then(|| vec![()]);
        if !self
            .permission_extras(req, None, EXILE_AFTER, yes)
            .is_empty()
        {
            return true;
        }
        // CR 118.9. The permission with its own price is the only one for this kind of cast.
        let CastKind::Spell {
            face_index,
            cast_mode,
        } = &req.kind
        else {
            return false;
        };
        self.cost_rules(req.object, *face_index).iter().any(|r| {
            World::own_cast_permission(r, "GRAVEYARD")
                && r.params.get("onlyMode").is_some_and(|m| m == cast_mode)
                && r.params.get(EXILE_AFTER).is_some_and(|v| v == true)
        })
    }

    /// The spell `id` gains `keywords` until end of turn, and so does the permanent it becomes.
    pub(super) fn gain_until_end_of_turn(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        id: ObjectId,
        keywords: &[String],
    ) -> Result<(), Interrupt> {
        if keywords.is_empty() {
            return Ok(());
        }
        let effects: Vec<Value> = keywords
            .iter()
            .map(|name| {
                serde_json::json!({"type":"CHAR","layer":"6","affected":{"ref":"SELF"},
                    "modification":{"op":"ADD_KEYWORD","keyword":name}})
            })
            .collect();
        let step = serde_json::from_value(serde_json::json!({"op":"CREATE_CONTINUOUS_EFFECT",
            "effects":effects,"duration":{"kind":"UNTIL_END_OF_TURN"}}))
        .map_err(|e| failure(e.to_string()))?;
        let ctx = super::environment::context(player, id);
        self.instruction(choices, &ctx, &step)
    }

    /// What `read` makes of the member `key` of the permission that `req` is cast with.
    fn permission_extras<T>(
        &self,
        req: &CastRequest,
        used: Option<&(ObjectId, String)>,
        key: &str,
        read: impl Fn(&Value) -> Option<Vec<T>>,
    ) -> Vec<T> {
        let read = |e: &RuleEntry| read(e.modification.params.get(key)?);
        let limited = |e: &RuleEntry| e.modification.params.contains_key("usageKey");
        if let Some((source, key)) = used {
            let rules = self.play.rules.entries(RuleKind::CastPermission).iter();
            return rules
                .filter(|e| {
                    let named = e.modification.params.get("usageKey");
                    e.source == Some(*source) && named.is_some_and(|k| k == key)
                })
                .find_map(read)
                .unwrap_or_default();
        }
        let found = self
            .permissions_with(req, key)
            .filter(|e| !limited(e))
            .find_map(read);
        let Some(found) = found else {
            return vec![];
        };
        let mut other = self.clone();
        other.play.rules.retain(RuleKind::CastPermission, |e| {
            !e.modification.params.contains_key(key)
        });
        if other.play_allowed(req.caster, req.object, Some(req)) {
            return vec![];
        }
        found
    }

    /// CR 601.2f. While `action` lets `caster` cast one spell, that spell costs `less` generic mana
    /// less.
    pub(super) fn with_price_cut(
        &mut self,
        caster: PlayerId,
        less: Option<i64>,
        action: impl FnOnce(&mut Self) -> Result<(), Interrupt>,
    ) -> Result<(), Interrupt> {
        let Some(less) = less else {
            return action(self);
        };
        let modification = serde_json::from_value(serde_json::json!({
            "type":"RULE","kind":"COST_REDUCTION","params":{
                "genericAmount":{"LITERAL":less},"objects":{"zones":["STACK"]},
                "players":{"ref":"CONTROLLER"}}}))
        .map_err(|e| failure(e.to_string()))?;
        let fineprint_dsl::ability::StaticEffect::Rule(modification) = modification else {
            return Err(failure("a price is a rule".into()));
        };
        let timestamp = self
            .game
            .stamp_resolved_effect()
            .map_err(|e| failure(e.to_string()))?;
        let id = (self.game.issue_effect_id()).map_err(|e| failure(e.to_string()))?;
        let effect = crate::layers::RuleEffect {
            source: None,
            controller: caster,
            timestamp,
            origin: crate::layers::EffectOrigin::Resolved,
            players: crate::layers::PlayerAffected::Fixed([caster].into()),
            modification,
        };
        (self.play.hooks.flow.post.register_rule(id, effect))
            .map_err(|e| failure(e.to_string()))?;
        self.play.rules = self.live_rules()?;
        let result = action(self);
        self.play.hooks.flow.post.remove(id);
        self.play.rules = self.live_rules()?;
        result
    }

    /// CR 614.1c, 614.12. The permanent that `spell` becomes enters with `counters`.
    pub(super) fn enter_with(
        &mut self,
        spell: ObjectId,
        controller: PlayerId,
        counters: Vec<(String, u32)>,
    ) -> Result<(), Interrupt> {
        use crate::layers::{Affected, ContinuousEffect, EffectOrigin, LayerModification};
        for (index, (kind, n)) in counters.into_iter().enumerate() {
            let grant = serde_json::from_value(serde_json::json!({
                "kind":"REPLACEMENT","abilityId":format!("permission.counter.{index}"),
                "match":{"event":"ENTERS","affected":{"ref":"SELF"}},
                "replaceWith":[{"op":"MODIFY_EVENT",
                    "set":{"counterKind":kind,"counterCount":n}}]}))
            .map_err(|e| failure(e.to_string()))?;
            let timestamp = self
                .game
                .stamp_resolved_effect()
                .map_err(|e| failure(e.to_string()))?;
            let effect = ContinuousEffect {
                source: Some(spell),
                controller,
                timestamp,
                origin: EffectOrigin::Resolved,
                layer: fineprint_dsl::ability::Layer::L6,
                is_cda: false,
                affected: Affected::Objects([spell].into()),
                modification: LayerModification::AddAbility(grant),
            };
            self.game
                .register_effect(effect, None)
                .map_err(|e| failure(e.to_string()))?;
        }
        Ok(())
    }
}
