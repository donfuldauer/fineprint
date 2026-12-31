// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The evergreen keyword macros (REQ-DSL-014, SRS 14.7): deathtouch, defender, double strike,
//! enchant, equip, first strike, flash, flying, haste, hexproof, indestructible, lifelink,
//! menace, protection, reach, shroud, trample, vigilance and ward. (The CR never uses the word
//! "evergreen"; the list is the issue's.) Each macro's doc comment names the engine seam that
//! reads its output. Expansion shapes and parameter keys: `docs/DECISIONS.md`, "#70 FP-068 —
//! Keyword macro registry".

use std::collections::BTreeMap;

use fineprint_dsl::ability::{
    AbilityAST, ActivatedAbilityAST, ActivationTiming, EventKind, EventMatcher, EventSubject,
    FilterValue, ReplacementAbilityAST, ReplacementMatch, ReplacementOp, RuleKind,
    RuleModification, StaticAbilityAST, StaticEffect, TargetSlotAST, Trigger, TriggeredAbilityAST,
};
use fineprint_dsl::canonical::to_canonical_vec;
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::{
    ObjectSelectorAST, PlayerGroup, PlayerSelectorAST, PredicateAST, ReferenceAST, SelectorFilter,
    WordRef, Zone,
};
use serde::Serialize;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamKind, ParamSpec,
};
use crate::combat::damage::Trample;

/// The evergreen keyword ids, ascending (REQ-DSL-014).
pub const EVERGREEN_IDS: &[&str] = &[
    DEATHTOUCH.id,
    DEFENDER.id,
    DOUBLE_STRIKE.id,
    ENCHANT.id,
    EQUIP.id,
    FIRST_STRIKE.id,
    FLASH.id,
    FLYING.id,
    HASTE.id,
    HEXPROOF.id,
    INDESTRUCTIBLE.id,
    LIFELINK.id,
    MENACE.id,
    PROTECTION.id,
    REACH.id,
    SHROUD.id,
    TRAMPLE.id,
    VIGILANCE.id,
    WARD.id,
];

/// Registers the nineteen evergreen macros (REQ-DSL-014). The extension pattern: each later
/// keyword family adds its own `register_<family>`.
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_evergreen(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [
        DEATHTOUCH,
        DEFENDER,
        DOUBLE_STRIKE,
        ENCHANT,
        EQUIP,
        FIRST_STRIKE,
        FLASH,
        FLYING,
        HASTE,
        HEXPROOF,
        INDESTRUCTIBLE,
        LIFELINK,
        MENACE,
        PROTECTION,
        REACH,
        SHROUD,
        TRAMPLE,
        VIGILANCE,
        WARD,
    ] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Parameter and key names (the consumers fix the rule param keys; see the module docs of
// combat::attack, combat::block and casting::announce)
// ---------------------------------------------------------------------------------------------

/// `"attackers"`: the attack and block solvers' attacker selector.
const ATTACKERS: &str = "attackers";
/// `"blockers"`: the block solver's blocker selector.
const BLOCKERS: &str = "blockers";
/// `"blockedOnlyBy"`: the block solver's EVASION pair selector.
const BLOCKED_ONLY_BY: &str = "blockedOnlyBy";
/// `"minBlockers"`: the block solver's EVASION minimum.
const MIN_BLOCKERS: &str = "minBlockers";
/// `"keyword"`: the TARGETING_RULE keyword of the casting procedure (and the tag of the
/// DEFENDER restriction).
const KEYWORD: &str = "keyword";
/// `"sources"`: the TARGETING_RULE scope of the casting procedure.
const SOURCES: &str = "sources";
/// `"OPPONENTS"`: the hexproof scope.
const OPPONENTS: &str = "OPPONENTS";
/// `"quality"`: the TARGETING_RULE quality of the casting procedure.
const QUALITY: &str = "quality";
/// `"source_player"`: the TARGETING_RULE protection-from-a-player key.
const SOURCE_PLAYER: &str = "source_player";
/// `"objects"`: the objects a HASTE_AS_THOUGH or DAMAGE_ASSIGNMENT rule is about.
const OBJECTS: &str = "objects";
/// `"assignment"`: the DAMAGE_ASSIGNMENT variant.
const ASSIGNMENT: &str = "assignment";
/// `"rule"`: the SBA_RULE attachment-legality form.
const RULE: &str = "rule";
/// `"host"`: the permanent or player a protection attachment rule protects.
const HOST: &str = "host";
/// `"attachments"`: the Auras and Equipment a protection attachment rule bars.
const ATTACHMENTS: &str = "attachments";
/// `"keepAttached"`: what a protection doesn't remove once it is attached (CR 702.16c, 702.16n).
const KEEP_ATTACHED: &str = "keepAttached";
/// `"attachment"`: the Aura an enchant rule restricts.
const ATTACHMENT: &str = "attachment";
/// `"object"`: the enchant parameter and the enchant rule's object selector.
const OBJECT: &str = "object";
/// `"onlyAsChosen"`: the condition for the choice of what an Aura spell enchants.
pub(crate) const ONLY_AS_CHOSEN: &str = "onlyAsChosen";
/// `"player"`: the player form of enchant and protection.
const PLAYER: &str = "player";
/// `"cost"`: the ward and equip cost.
const COST: &str = "cost";
/// `"from"`: the hexproof and protection qualities.
const FROM: &str = "from";
/// `"restriction"`: the equip target quality.
const RESTRICTION: &str = "restriction";
/// `"luminary"`: the equip luminary variant.
const LUMINARY: &str = "luminary";
/// `"overLuminaries"`: the trample over luminaries variant.
const OVER_LUMINARIES: &str = "overLuminaries";
/// `"EVERYTHING"`: protection from everything.
const EVERYTHING: &str = "EVERYTHING";
/// The ward trigger's event field naming the targeting spell or ability, and its binding.
const BY: &str = "by";
/// The variable the ward trigger binds the targeting spell or ability to.
const WARD_VAR: &str = "$wardTarget";

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// `{"ref":"SELF"}`.
const fn self_ref() -> ObjectSelectorAST {
    ObjectSelectorAST::Ref(ReferenceAST::SelfRef)
}

/// A filter selector over `predicate` (no zones, count or ordering).
fn filter(predicate: PredicateAST) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: Some(Box::new(predicate)),
    })
}

/// The JSON value of a DSL value, as parameter `name`.
fn json<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<Value, KeywordError> {
    serde_json::to_value(v).map_err(|e| a.bad(name, e.to_string()))
}

/// The RFC 8785 canonical JSON text of a DSL value (one spelling per value).
fn canonical<T: Serialize>(a: &KeywordArgs<'_>, name: &str, v: &T) -> Result<String, KeywordError> {
    let bytes = to_canonical_vec(v).map_err(|e| a.bad(name, e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| a.bad(name, e.to_string()))
}

/// A rule modification of `kind` with `params`.
fn rule(kind: RuleKind, params: Vec<(&str, Value)>) -> RuleModification {
    let mut m = RuleModification::new(kind);
    m.params = params
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect::<BTreeMap<_, _>>();
    m
}

/// The STATIC ability `n` of the expansion with `rules` as its effects.
fn static_rules(a: &KeywordArgs<'_>, n: usize, rules: Vec<RuleModification>) -> AbilityAST {
    AbilityAST::Static(StaticAbilityAST {
        base: a.base(n),
        effects: rules.into_iter().map(StaticEffect::Rule).collect(),
    })
}

/// An expansion of one STATIC ability with one rule.
fn one_rule(a: &KeywordArgs<'_>, r: RuleModification) -> Expansion {
    Expansion {
        abilities: vec![static_rules(a, 0, vec![r])],
        facts: KeywordFacts::default(),
    }
}

/// An expansion with only facts.
fn facts_only(facts: KeywordFacts) -> Expansion {
    Expansion {
        abilities: Vec::new(),
        facts,
    }
}

/// Keeps the first of each item whose canonical key repeats (CR 702.11h, 702.16m: the same
/// quality twice is redundant).
fn dedupe<T>(items: Vec<(String, T)>) -> Vec<T> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (key, item) in items {
        if !seen.contains(&key) {
            seen.push(key);
            out.push(item);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Facts-only macros
// ---------------------------------------------------------------------------------------------

/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

// CR 702.2
// CR 702.2a
// CR 702.2b
// CR 702.2c
// CR 702.2d
// CR 702.2e
// CR 702.2f
/// DEATHTOUCH (CR 702.2): facts only, `deathtouch`. Read by the combat damage lethal floor
/// (`CombatantFacts::deathtouch`, `lethal_floor`, CR 702.2c) and by the SBA for creatures
/// dealt damage by a deathtouch source (CR 702.2b, 704.5h).
const DEATHTOUCH: KeywordMacro = KeywordMacro {
    id: "DEATHTOUCH",
    name: "Deathtouch",
    cr_ref: "702.2",
    cr_rules: &["702.2a", "702.2b", "702.2c", "702.2d", "702.2e", "702.2f"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_deathtouch,
};

/// CR 702.2b, 702.2c: the deathtouch fact.
fn expand_deathtouch(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        deathtouch: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.4
// CR 702.4a
// CR 702.4b
// CR 702.4c
// CR 702.4d
// CR 702.4e
/// DOUBLE_STRIKE (CR 702.4): facts only, `double_strike`. Read by the combat damage steps
/// (`CombatantFacts::double_strike`, CR 510.4).
const DOUBLE_STRIKE: KeywordMacro = KeywordMacro {
    id: "DOUBLE_STRIKE",
    name: "Double Strike",
    cr_ref: "702.4",
    cr_rules: &["702.4a", "702.4b", "702.4c", "702.4d", "702.4e"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_double_strike,
};

/// CR 702.4b: the double strike fact.
fn expand_double_strike(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        double_strike: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.7
// CR 702.7a
// CR 702.7b
// CR 702.7c
// CR 702.7d
/// FIRST_STRIKE (CR 702.7): facts only, `first_strike`. Read by the combat damage steps
/// (`CombatantFacts::first_strike`, CR 510.4).
const FIRST_STRIKE: KeywordMacro = KeywordMacro {
    id: "FIRST_STRIKE",
    name: "First Strike",
    cr_ref: "702.7",
    cr_rules: &["702.7a", "702.7b", "702.7c", "702.7d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_first_strike,
};

/// CR 702.7b: the first strike fact.
fn expand_first_strike(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        first_strike: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.8
// CR 702.8a
// CR 702.8b
/// FLASH (CR 702.8): facts only, `flash`. Read by the casting timing check (the legal-action
/// generator's "any time you could cast an instant", CR 702.8a).
const FLASH: KeywordMacro = KeywordMacro {
    id: "FLASH",
    name: "Flash",
    cr_ref: "702.8",
    cr_rules: &["702.8a", "702.8b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_flash,
};

/// CR 702.8a: the flash fact.
fn expand_flash(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        flash: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.12
// CR 702.12a
// CR 702.12b
// CR 702.12c
/// INDESTRUCTIBLE (CR 702.12): facts only, `indestructible`. Read by destroy and by the
/// lethal-damage SBA (CR 702.12b, 704.5g, 701.8a).
const INDESTRUCTIBLE: KeywordMacro = KeywordMacro {
    id: "INDESTRUCTIBLE",
    name: "Indestructible",
    cr_ref: "702.12",
    cr_rules: &["702.12a", "702.12b", "702.12c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_indestructible,
};

/// CR 702.12b: the indestructible fact.
fn expand_indestructible(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        indestructible: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.15
// CR 702.15a
// CR 702.15b
// CR 702.15c
// CR 702.15d
// CR 702.15e
// CR 702.15f
/// LIFELINK (CR 702.15): facts only, `lifelink`. Read by the damage results of the damage
/// events (CR 702.15b, 120.3f).
const LIFELINK: KeywordMacro = KeywordMacro {
    id: "LIFELINK",
    name: "Lifelink",
    cr_ref: "702.15",
    cr_rules: &[
        "702.15a", "702.15b", "702.15c", "702.15d", "702.15e", "702.15f",
    ],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_lifelink,
};

/// CR 702.15b: the lifelink fact.
fn expand_lifelink(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        lifelink: true,
        ..KeywordFacts::default()
    }))
}

// CR 702.20
// CR 702.20a
// CR 702.20b
// CR 702.20c
/// VIGILANCE (CR 702.20): facts only, `vigilance`. Read by the attack solver
/// (`AttackCandidate::has_vigilance`: declared attackers with it are not tapped, CR 702.20b,
/// 508.1f). There is no `ATTACK` rule kind and no rule-set consumer of a vigilance rule, so no
/// RULE node is generated (docs/DECISIONS.md).
const VIGILANCE: KeywordMacro = KeywordMacro {
    id: "VIGILANCE",
    name: "Vigilance",
    cr_ref: "702.20",
    cr_rules: &["702.20a", "702.20b", "702.20c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_vigilance,
};

/// CR 702.20b: the vigilance fact.
fn expand_vigilance(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(facts_only(KeywordFacts {
        vigilance: true,
        ..KeywordFacts::default()
    }))
}

// ---------------------------------------------------------------------------------------------
// Combat
// ---------------------------------------------------------------------------------------------

// CR 702.3
// CR 702.3a
// CR 702.3b
// CR 702.3c
/// DEFENDER (CR 702.3): `facts.defender` (read by the attack solver as
/// `AttackCandidate::has_defender`) and STATIC [RULE `ATTACK_RESTRICTION`
/// `{"attackers":{"ref":"SELF"},"keyword":"DEFENDER"}`] (read by the attack solver: a pair
/// restriction, "this creature can't attack", CR 702.3b). The `keyword` tag lets an
/// "as though it didn't have defender" effect find it (docs/DECISIONS.md).
const DEFENDER: KeywordMacro = KeywordMacro {
    id: "DEFENDER",
    name: "Defender",
    cr_ref: "702.3",
    cr_rules: &["702.3a", "702.3b", "702.3c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_defender,
};

/// CR 702.3b: a creature with defender can't attack.
fn expand_defender(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut out = one_rule(
        a,
        rule(
            RuleKind::AttackRestriction,
            vec![
                (ATTACKERS, json(a, ATTACKERS, &self_ref())?),
                (KEYWORD, Value::String(DEFENDER.id.to_owned())),
            ],
        ),
    );
    out.facts.defender = true;
    Ok(out)
}

// CR 702.9
// CR 702.9a
// CR 702.9b
// CR 702.9c
/// FLYING (CR 702.9): STATIC [RULE `EVASION` `{"attackers":{"ref":"SELF"},
/// "blockedOnlyBy":{"op":"OR","conditions":[HAS_KEYWORD FLYING, HAS_KEYWORD REACH]}}`], read
/// by the block solver (CR 702.9b, 509.1b).
const FLYING: KeywordMacro = KeywordMacro {
    id: "FLYING",
    name: "Flying",
    cr_ref: "702.9",
    cr_rules: &["702.9a", "702.9b", "702.9c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_flying,
};

/// CR 702.9b, 702.17b: can't be blocked except by creatures with flying and/or reach.
fn expand_flying(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let only_by = filter(PredicateAST::Or(vec![
        PredicateAST::HasKeyword {
            keyword: FLYING.id.to_owned(),
        },
        PredicateAST::HasKeyword {
            keyword: REACH.id.to_owned(),
        },
    ]));
    Ok(one_rule(
        a,
        rule(
            RuleKind::Evasion,
            vec![
                (ATTACKERS, json(a, ATTACKERS, &self_ref())?),
                (BLOCKED_ONLY_BY, json(a, BLOCKED_ONLY_BY, &only_by)?),
            ],
        ),
    ))
}

// CR 702.17
// CR 702.17a
// CR 702.17b
// CR 702.17c
/// REACH (CR 702.17): no node and no fact. Reach acts only through the FLYING evasion rule,
/// whose `blockedOnlyBy` selector admits blockers that have REACH (CR 702.17b, 702.1d: "with
/// reach").
const REACH: KeywordMacro = KeywordMacro {
    id: "REACH",
    name: "Reach",
    cr_ref: "702.17",
    cr_rules: &["702.17a", "702.17b", "702.17c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_reach,
};

/// CR 702.17b: nothing of its own.
fn expand_reach(_: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(Expansion::default())
}

// CR 702.111
// CR 702.111a
// CR 702.111b
// CR 702.111c
/// MENACE (CR 702.111): STATIC [RULE `EVASION` `{"attackers":{"ref":"SELF"},"minBlockers":2}`],
/// read by the block solver (CR 702.111b, 509.1b).
const MENACE: KeywordMacro = KeywordMacro {
    id: "MENACE",
    name: "Menace",
    cr_ref: "702.111",
    cr_rules: &["702.111a", "702.111b", "702.111c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_menace,
};

/// CR 702.111b: can't be blocked except by two or more creatures.
fn expand_menace(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(one_rule(
        a,
        rule(
            RuleKind::Evasion,
            vec![
                (ATTACKERS, json(a, ATTACKERS, &self_ref())?),
                (MIN_BLOCKERS, Value::from(2u64)),
            ],
        ),
    ))
}

// CR 702.10
// CR 702.10a
// CR 702.10b
// CR 702.10c
// CR 702.10d
/// HASTE (CR 702.10): STATIC [RULE `HASTE_AS_THOUGH` `{"objects":{"ref":"SELF"}}`]: the CR 302.6
/// check is ignored for this creature, both for attacking (CR 702.10b) and for activated
/// abilities with the tap or untap symbol (CR 702.10c). No rule-set consumer exists yet: the
/// attack solver reads `AttackCandidate::has_haste` from the host (docs/DECISIONS.md).
const HASTE: KeywordMacro = KeywordMacro {
    id: "HASTE",
    name: "Haste",
    cr_ref: "702.10",
    cr_rules: &["702.10a", "702.10b", "702.10c", "702.10d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_haste,
};

/// CR 702.10b, 702.10c, 302.6: as though controlled continuously since the turn began.
fn expand_haste(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(one_rule(
        a,
        rule(
            RuleKind::HasteAsThough,
            vec![(OBJECTS, json(a, OBJECTS, &self_ref())?)],
        ),
    ))
}

// CR 702.19
// CR 702.19a
// CR 702.19b
// CR 702.19c
// CR 702.19d
// CR 702.19e
// CR 702.19f
// CR 702.19g
/// TRAMPLE (CR 702.19), parameter `overLuminaries` (optional flag, CR 702.19c): STATIC
/// [RULE `DAMAGE_ASSIGNMENT` `{"objects":{"ref":"SELF"},"assignment":"TRAMPLE"}` or
/// `"TRAMPLE_OVER_LUMINARIES"`] and `facts.trample`. The combat damage assigner reads the
/// fact (`CombatantFacts::trample`, lethal floors CR 702.19b); no rule-set consumer of
/// `DAMAGE_ASSIGNMENT` exists yet.
const TRAMPLE: KeywordMacro = KeywordMacro {
    id: "TRAMPLE",
    name: "Trample",
    cr_ref: "702.19",
    cr_rules: &[
        "702.19a", "702.19b", "702.19c", "702.19d", "702.19e", "702.19f", "702.19g",
    ],
    params: &[ParamSpec {
        name: OVER_LUMINARIES,
        kind: ParamKind::Flag,
        required: false,
    }],
    multiplicity: Multiplicity::Redundant,
    expand: expand_trample,
};

/// CR 702.19b, 702.19c: trample or trample over luminaries.
fn expand_trample(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let over = a.flag(OVER_LUMINARIES)?.unwrap_or(false);
    let (variant, fact) = if over {
        ("TRAMPLE_OVER_LUMINARIES", Trample::OverLuminaries)
    } else {
        ("TRAMPLE", Trample::Trample)
    };
    let mut out = one_rule(
        a,
        rule(
            RuleKind::DamageAssignment,
            vec![
                (OBJECTS, json(a, OBJECTS, &self_ref())?),
                (ASSIGNMENT, Value::String(variant.to_owned())),
            ],
        ),
    );
    out.facts.trample = fact;
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Targeting
// ---------------------------------------------------------------------------------------------

// CR 702.11
// CR 702.11a
// CR 702.11b
// CR 702.11c
// CR 702.11d
// CR 702.11e
// CR 702.11f
// CR 702.11g
// CR 702.11h
/// HEXPROOF (CR 702.11), parameter `from` (optional non-empty array of qualities). Without
/// `from`: STATIC [RULE `TARGETING_RULE` `{"keyword":"HEXPROOF","sources":"OPPONENTS"}`]
/// (CR 702.11b, 702.11c). With `from`: one STATIC per distinct quality (CR 702.11d, 702.11f),
/// each with the same rule plus `"quality"`: the canonical JSON text of the quality selector.
/// Read by the casting procedure's targeting check, which needs `target_object` or
/// `target_player` bound when the static ability becomes a rule effect (docs/DECISIONS.md).
const HEXPROOF: KeywordMacro = KeywordMacro {
    id: "HEXPROOF",
    name: "Hexproof",
    cr_ref: "702.11",
    cr_rules: &[
        "702.11a", "702.11b", "702.11c", "702.11d", "702.11e", "702.11f", "702.11g", "702.11h",
    ],
    params: &[
        ParamSpec {
            name: FROM,
            kind: ParamKind::QualityList,
            required: false,
        },
        ParamSpec {
            name: "abilitiesOnly",
            kind: ParamKind::Flag,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Redundant,
    expand: expand_hexproof,
};

/// The hexproof TARGETING_RULE, optionally from a quality (CR 702.11b-d).
fn hexproof_rule(quality: Option<String>) -> RuleModification {
    let mut params = vec![
        (KEYWORD, Value::String(HEXPROOF.id.to_owned())),
        (SOURCES, Value::String(OPPONENTS.to_owned())),
    ];
    if let Some(q) = quality {
        params.push((QUALITY, Value::String(q)));
    }
    rule(RuleKind::TargetingRule, params)
}

/// CR 702.11b-d, 702.11f, 702.11h.
fn expand_hexproof(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    // CR 702.11d. Restrict the targeting stack instance, independently
    // of the characteristics of its source permanent or card.
    if let Some(only) = a.flag("abilitiesOnly")? {
        if !only || a.raw(FROM).is_some() {
            return Err(a.bad("abilitiesOnly", "expected true without a quality list"));
        }
        let mut effect = hexproof_rule(None);
        effect.params.insert("sourceKind".into(), "ABILITY".into());
        return Ok(one_rule(a, effect));
    }
    let Some(qualities) = a.quality_list(FROM)? else {
        return Ok(one_rule(a, hexproof_rule(None)));
    };
    let keyed = qualities
        .iter()
        .map(|q| canonical(a, FROM, q).map(|k| (k.clone(), k)))
        .collect::<Result<Vec<_>, _>>()?;
    let abilities = dedupe(keyed)
        .into_iter()
        .enumerate()
        .map(|(n, q)| static_rules(a, n, vec![hexproof_rule(Some(q))]))
        .collect();
    Ok(Expansion {
        abilities,
        facts: KeywordFacts::default(),
    })
}

// CR 702.18
// CR 702.18a
// CR 702.18b
/// SHROUD (CR 702.18): STATIC [RULE `TARGETING_RULE` `{"keyword":"SHROUD"}`] (universal scope:
/// no `sources`). Read by the casting procedure's targeting check (binding as for hexproof).
const SHROUD: KeywordMacro = KeywordMacro {
    id: "SHROUD",
    name: "Shroud",
    cr_ref: "702.18",
    cr_rules: &["702.18a", "702.18b"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_shroud,
};

/// CR 702.18a: can't be the target of spells or abilities.
fn expand_shroud(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    Ok(one_rule(
        a,
        rule(
            RuleKind::TargetingRule,
            vec![(KEYWORD, Value::String(SHROUD.id.to_owned()))],
        ),
    ))
}

// CR 702.16
// CR 702.16a
// CR 702.16b
// CR 702.16c
// CR 702.16d
// CR 702.16e
// CR 702.16f
// CR 702.16g
// CR 702.16h
// CR 702.16i
// CR 702.16j
// CR 702.16k
// CR 702.16m
/// PROTECTION (CR 702.16), parameter `from` (required): a non-empty array whose elements are
/// qualities (`ObjectSelectorAST`s describing the source), the string `"EVERYTHING"`
/// (CR 702.16j) or `{"player": PlayerSelectorAST}` (CR 702.16k); a single `"EVERYTHING"` or
/// player object may also be given without the array. Each distinct element is a separate
/// protection ability (CR 702.16g, 702.16m) and expands into the bundle
///
/// - `k(2n)`: STATIC with three RULE effects: `TARGETING_RULE` (CR 702.16b; casting procedure),
///   `BLOCK_RESTRICTION` (CR 702.16f; block solver) and `SBA_RULE` attachment legality
///   (CR 702.16c, 702.16d; the SBAs 704.5m and 704.5n and the attach procedures);
/// - `k(2n+1)`: REPLACEMENT preventing damage from those sources to this object or player
///   (CR 702.16e, 615.1).
///
/// Shapes: docs/DECISIONS.md.
const PROTECTION: KeywordMacro = KeywordMacro {
    id: "PROTECTION",
    name: "Protection",
    cr_ref: "702.16",
    cr_rules: &[
        "702.16a", "702.16b", "702.16c", "702.16d", "702.16e", "702.16f", "702.16g", "702.16h",
        "702.16i", "702.16j", "702.16k", "702.16m",
    ],
    params: &[
        ParamSpec {
            name: FROM,
            kind: ParamKind::QualityList,
            required: true,
        },
        ParamSpec {
            name: KEEP_ATTACHED,
            kind: ParamKind::Selector,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Redundant,
    expand: expand_protection,
};

/// One protection quality.
#[derive(Clone)]
enum From {
    /// Sources with the quality (CR 702.16a).
    Quality(ObjectSelectorAST),
    /// Everything (CR 702.16j).
    Everything,
    /// A player (CR 702.16k).
    Player(PlayerSelectorAST),
}

/// Whether `v` is the player form `{"player": ...}`.
fn player_form(v: &Value) -> Option<&Value> {
    match v {
        Value::Object(m) if m.len() == 1 => m.get(PLAYER),
        _ => None,
    }
}

/// Parses one element of protection's `from`.
fn protection_item(a: &KeywordArgs<'_>, v: &Value) -> Result<From, KeywordError> {
    if v.as_str() == Some(EVERYTHING) {
        return Ok(From::Everything);
    }
    if let Some(p) = player_form(v) {
        return Ok(From::Player(a.player_selector_of(FROM, p)?));
    }
    Ok(From::Quality(a.selector_of(FROM, v)?))
}

/// Parses protection's `from` (CR 702.16g: each element is a separate ability).
fn protection_from(a: &KeywordArgs<'_>) -> Result<Vec<From>, KeywordError> {
    let v = a.raw(FROM).ok_or_else(|| a.missing(FROM))?;
    let items = match v {
        Value::Array(items) if items.is_empty() => return Err(a.bad(FROM, "must not be empty")),
        Value::Array(items) => items
            .iter()
            .map(|i| protection_item(a, i))
            .collect::<Result<Vec<_>, _>>()?,
        Value::String(_) | Value::Object(_) => vec![protection_item(a, v)?],
        _ => {
            return Err(a.bad(
                FROM,
                "must be an array of qualities, \"EVERYTHING\" or {\"player\": ...}",
            ));
        }
    };
    let keyed = items
        .into_iter()
        .map(|f| {
            let key = match &f {
                From::Quality(q) => format!("q{}", canonical(a, FROM, q)?),
                From::Everything => EVERYTHING.to_owned(),
                From::Player(p) => format!("p{}", canonical(a, FROM, p)?),
            };
            Ok((key, f))
        })
        .collect::<Result<Vec<_>, KeywordError>>()?;
    Ok(dedupe(keyed))
}

/// The sources protection from `p` names (CR 702.16k): objects the player controls, and objects
/// the player owns that no player controls.
fn from_player_selector(p: &PlayerSelectorAST) -> ObjectSelectorAST {
    filter(PredicateAST::Or(vec![
        PredicateAST::ControlledBy { player: p.clone() },
        PredicateAST::And(vec![
            PredicateAST::OwnedBy { player: p.clone() },
            PredicateAST::Not(Box::new(PredicateAST::ControlledBy {
                player: PlayerSelectorAST::Players(PlayerGroup::AllPlayers),
            })),
        ]),
    ]))
}

/// Any object in any zone (protection from everything prevents all damage, CR 702.16j).
fn any_object() -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(Zone::ALL.to_vec()),
        count: None,
        ordering: None,
        predicate: None,
    })
}

/// The protection bundle of one quality: abilities `k(2n)` and `k(2n+1)`.
fn protection_bundle(
    a: &KeywordArgs<'_>,
    n: usize,
    from: &From,
) -> Result<[AbilityAST; 2], KeywordError> {
    let sources: Option<ObjectSelectorAST> = match from {
        From::Quality(q) => Some(q.clone()),
        From::Everything => None,
        From::Player(p) => Some(from_player_selector(p)),
    };
    // CR 702.16b, 702.16j, 702.16k: can't be targeted by spells or abilities from the sources.
    let mut targeting = vec![(KEYWORD, Value::String(PROTECTION.id.to_owned()))];
    match from {
        From::Quality(q) => targeting.push((QUALITY, Value::String(canonical(a, FROM, q)?))),
        From::Everything => {}
        From::Player(p) => targeting.push((SOURCE_PLAYER, json(a, FROM, p)?)),
    }
    // CR 702.16f: can't be blocked by creatures with the quality.
    let mut blocking = vec![(ATTACKERS, json(a, FROM, &self_ref())?)];
    // CR 702.16c, 702.16d: can't be enchanted or equipped by such sources.
    let mut attach = vec![
        (RULE, Value::String(PROTECTION.id.to_owned())),
        (HOST, json(a, FROM, &self_ref())?),
    ];
    if let Some(s) = &sources {
        blocking.push((BLOCKERS, json(a, FROM, s)?));
        attach.push((ATTACHMENTS, json(a, FROM, s)?));
    }
    if let Some(kept) = a.selector(KEEP_ATTACHED)? {
        if sources.is_none() {
            return Err(a.bad(KEEP_ATTACHED, "needs protection from a quality or a player"));
        }
        attach.push((KEEP_ATTACHED, json(a, KEEP_ATTACHED, &kept)?));
    }
    let statics = static_rules(
        a,
        2 * n,
        vec![
            rule(RuleKind::TargetingRule, targeting),
            rule(RuleKind::BlockRestriction, blocking),
            rule(RuleKind::SbaRule, attach),
        ],
    );
    // CR 702.16e, 615.1, 615.1a: damage from the sources to this object or player is prevented.
    let mut filters = BTreeMap::new();
    filters.insert(
        "recipient".to_owned(),
        FilterValue::Predicate(PredicateAST::SameAs {
            reference: ReferenceAST::SelfRef,
        }),
    );
    let prevent = AbilityAST::Replacement(ReplacementAbilityAST {
        base: a.base(2 * n + 1),
        is_self_replacement: None,
        tier_hint: None,
        matcher: ReplacementMatch {
            event: EventKind::DamageDealt,
            filters: Some(filters),
            affected: EventSubject::Object(sources.unwrap_or_else(any_object)),
        },
        replace_with: vec![ReplacementOp::Prevent { amount: None }],
        optional: None,
        overrides_614_5: None,
        shield: None,
    });
    Ok([statics, prevent])
}

/// CR 702.16a-k, 702.16m.
fn expand_protection(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let mut abilities = Vec::new();
    for (n, from) in protection_from(a)?.iter().enumerate() {
        abilities.extend(protection_bundle(a, n, from)?);
    }
    Ok(Expansion {
        abilities,
        facts: KeywordFacts::default(),
    })
}

// CR 702.21
// CR 702.21a
// CR 702.21b
/// WARD (CR 702.21), parameter `cost` (required non-empty array of `CostAST`; a cost with X
/// stays unevaluated, CR 702.21b): exactly one TRIGGERED ability, never a targeting
/// restriction. Trigger: EVENT `BECAME_TARGET` with subject `{"ref":"SELF"}`, filter
/// `"by"`: `CONTROLLED_BY {"ref":"EACH_OPPONENT"}` (the targeting spell or ability is controlled
/// by an opponent, CR 702.21a) and bind `"by"` → `$wardTarget`. Effect: `COUNTER_SPELL`
/// `{objects: {"ref":"BOUND","var":"$wardTarget"}, unless: cost}` (its controller may pay,
/// CR 118.12a; the "unless" is dealt with on resolution, CR 603.5). Read by trigger detection.
const WARD: KeywordMacro = KeywordMacro {
    id: "WARD",
    name: "Ward",
    cr_ref: "702.21",
    cr_rules: &["702.21a", "702.21b"],
    params: &[ParamSpec {
        name: COST,
        kind: ParamKind::CostList,
        required: true,
    }],
    multiplicity: Multiplicity::Independent,
    expand: expand_ward,
};

/// CR 702.21a, 702.21b, 603.2e, 118.12a.
fn expand_ward(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = a.cost_list(COST)?.ok_or_else(|| a.missing(COST))?;
    let mut filters = BTreeMap::new();
    filters.insert(
        BY.to_owned(),
        FilterValue::Predicate(PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::EachOpponent),
        }),
    );
    let mut bind = BTreeMap::new();
    bind.insert(BY.to_owned(), WARD_VAR.to_owned());
    let trigger = Trigger::Event(EventMatcher {
        kind: EventKind::BecameTarget,
        subject: Some(EventSubject::Object(self_ref())),
        filters: Some(filters),
        bind: Some(bind),
        batch: None,
        batch_by: None,
        or_kinds: None,
    });
    let ward = TriggeredAbilityAST {
        base: a.base(0),
        trigger,
        intervening_if: None,
        optional: None,
        limit: None,
        targets: None,
        modes: None,
        effect: vec![Instruction::CounterSpell {
            abilities: None,
            destination: None,
            generic_unless: None,
            objects: ObjectSelectorAST::Ref(ReferenceAST::Bound {
                var: WARD_VAR.to_owned(),
            }),
            unless: Some(cost),
            remember_sources: None,
        }],
    };
    Ok(Expansion {
        abilities: vec![AbilityAST::Triggered(ward)],
        facts: KeywordFacts::default(),
    })
}

// ---------------------------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------------------------

// CR 702.5
// CR 702.5a
// CR 702.5c
// CR 702.5d
/// ENCHANT (CR 702.5), parameter `object` (required): an `ObjectSelectorAST` ("Enchant
/// [object]") or the player form `{"player": true}` (any player) / `{"player":
/// PlayerSelectorAST}` (CR 702.5d). Expands into STATIC [RULE `SBA_RULE`
/// `{"rule":"ENCHANT","attachment":{"ref":"SELF"},"object": selector}` or `..."player": true |
/// selector}`]: what the Aura spell can target and what the Aura can enchant (CR 702.5a,
/// 303.4a, 303.4j), read by the Aura's targeting and attach procedures and the SBA for an
/// illegally attached Aura (CR 704.5m, 303.4c). Every instance applies (CR 702.5c).
const ENCHANT: KeywordMacro = KeywordMacro {
    id: "ENCHANT",
    name: "Enchant",
    cr_ref: "702.5",
    cr_rules: &["702.5a", "702.5c", "702.5d"],
    params: &[
        ParamSpec {
            name: OBJECT,
            kind: ParamKind::Selector,
            required: true,
        },
        // CR 115.1. What the target must also be as it is chosen, but not later.
        ParamSpec {
            name: ONLY_AS_CHOSEN,
            kind: ParamKind::Selector,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_enchant,
};

/// CR 702.5a, 702.5c, 702.5d.
fn expand_enchant(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let v = a.raw(OBJECT).ok_or_else(|| a.missing(OBJECT))?;
    if let Some(also) = a.selector(ONLY_AS_CHOSEN)?
        && (player_form(v).is_some()
            || !matches!(also, ObjectSelectorAST::Filter(f)
                if f.predicate.is_some() && f.zones.is_none() && f.count.is_none()))
    {
        return Err(a.bad(ONLY_AS_CHOSEN, "must be a predicate about an object"));
    }
    let mut params = vec![
        (RULE, Value::String(ENCHANT.id.to_owned())),
        (ATTACHMENT, json(a, OBJECT, &self_ref())?),
    ];
    if let Some(p) = player_form(v) {
        // CR 702.5d: an Aura that can enchant a player.
        let value = match p {
            Value::Bool(true) => Value::Bool(true),
            Value::Bool(false) => {
                return Err(a.bad(OBJECT, "the player form must be true or a player selector"));
            }
            other => json(a, OBJECT, &a.player_selector_of(OBJECT, other)?)?,
        };
        params.push((PLAYER, value));
    } else {
        let sel = a.selector_of(OBJECT, v)?;
        params.push((OBJECT, json(a, OBJECT, &sel)?));
    }
    Ok(one_rule(a, rule(RuleKind::SbaRule, params)))
}

// CR 702.6
// CR 702.6a
// CR 702.6c
// CR 702.6d
// CR 702.6e
/// EQUIP (CR 702.6), parameters `cost` (required non-empty array of `CostAST`), `restriction`
/// (optional filter selector whose predicate the target must also satisfy: "Equip [quality]",
/// CR 702.6c) and `luminary` (optional flag, "Equip luminary", CR 702.6e). Expands into
/// one ACTIVATED ability: cost `cost`, timing `SORCERY` (CR 602.5d), target slot 0 (min 1,
/// max 1) `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[IS_CREATURE (or HAS_CARD_TYPE
/// Luminary), CONTROLLED_BY {"ref":"CONTROLLER"}, restriction?]}`, effect
/// `ATTACH {objects: {"ref":"SELF"}, to: {"ref":"TARGET","slot":0}}` (CR 702.6a). Read by the
/// activation procedure. Every instance can be activated (CR 702.6d).
const EQUIP: KeywordMacro = KeywordMacro {
    id: "EQUIP",
    name: "Equip",
    cr_ref: "702.6",
    cr_rules: &["702.6a", "702.6c", "702.6d", "702.6e"],
    params: &[
        ParamSpec {
            name: COST,
            kind: ParamKind::CostList,
            required: true,
        },
        ParamSpec {
            name: LUMINARY,
            kind: ParamKind::Flag,
            required: false,
        },
        ParamSpec {
            name: RESTRICTION,
            kind: ParamKind::Selector,
            required: false,
        },
        ParamSpec {
            name: "perTurn",
            kind: ParamKind::Count,
            required: false,
        },
        ParamSpec {
            name: "perGame",
            kind: ParamKind::Count,
            required: false,
        },
        ParamSpec {
            name: "activationPrice",
            kind: ParamKind::ActivationPrice,
            required: false,
        },
    ],
    multiplicity: Multiplicity::Independent,
    expand: expand_equip,
};

/// The predicate of an equip restriction: a filter selector with a predicate, no count or
/// ordering, and no zones other than the battlefield.
fn restriction_predicate(
    a: &KeywordArgs<'_>,
    sel: ObjectSelectorAST,
) -> Result<PredicateAST, KeywordError> {
    let ObjectSelectorAST::Filter(f) = sel else {
        return Err(a.bad(RESTRICTION, "must be a filter selector, not a reference"));
    };
    if f.count.is_some() || f.ordering.is_some() {
        return Err(a.bad(RESTRICTION, "must not have a count or an ordering"));
    }
    if f.zones
        .as_ref()
        .is_some_and(|z| z.as_slice() != [Zone::Battlefield])
    {
        return Err(a.bad(RESTRICTION, "may name only the BATTLEFIELD zone"));
    }
    f.predicate
        .map(|p| *p)
        .ok_or_else(|| a.bad(RESTRICTION, "must have a predicate"))
}

/// CR 702.6a, 702.6c, 702.6e, 602.5d.
fn expand_equip(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    let cost = a.cost_list(COST)?.ok_or_else(|| a.missing(COST))?;
    let luminary = a.flag(LUMINARY)?.unwrap_or(false);
    let restriction = a
        .selector(RESTRICTION)?
        .map(|s| restriction_predicate(a, s))
        .transpose()?;
    let kind = if luminary {
        PredicateAST::HasCardType {
            value: WordRef::Name("Luminary".to_owned()),
        }
    } else {
        PredicateAST::IsCreature
    };
    let mut conditions = vec![
        kind,
        PredicateAST::ControlledBy {
            player: PlayerSelectorAST::Ref(ReferenceAST::Controller),
        },
    ];
    conditions.extend(restriction);
    let selector = ObjectSelectorAST::Filter(SelectorFilter {
        zones: Some(vec![Zone::Battlefield]),
        count: None,
        ordering: None,
        predicate: Some(Box::new(PredicateAST::And(conditions))),
    });
    // CR 602.5b, 702.6d. Limits track this particular instance of equip.
    let limit = |name| {
        a.count(name)?
            .map(|n| {
                u32::try_from(n)
                    .ok()
                    .filter(|&v| v > 0)
                    .ok_or_else(|| a.bad(name, "expected a positive 32-bit integer"))
            })
            .transpose()
    };
    let per_turn = limit("perTurn")?;
    let per_game = limit("perGame")?;
    let limits = (per_turn.is_some() || per_game.is_some()).then(|| {
        vec![fineprint_dsl::ability::ActivationLimit {
            group: None,
            per_turn,
            per_game,
        }]
    });
    let activation_price = a
        .raw("activationPrice")
        .map(|price| {
            serde_json::from_value(price.clone())
                .map_err(|e| a.bad("activationPrice", e.to_string()))
        })
        .transpose()?;
    let equip = ActivatedAbilityAST {
        base: a.base(0),
        cost,
        timing: Some(ActivationTiming::Sorcery),
        limits,
        activate_only_if: None,
        activation_price,
        activators: None,
        is_loyalty: None,
        targets: Some(vec![TargetSlotAST {
            x_bound: None,
            single_graveyard: None,
            per_opponent: None,
            per_player: None,
            only_as_chosen: None,
            group: None,
            total: None,
            previous: None,
            stack_kind: None,
            chooser: None,
            stack_targets: None,
            if_cost: None,
            random: None,
            slot: 0,
            selector,
            min: 1,
            max: 1,
        }]),
        modes: None,
        effect: vec![Instruction::Attach {
            objects: self_ref(),
            to: ObjectSelectorAST::Ref(ReferenceAST::Target { slot: 0 }),
        }],
    };
    Ok(Expansion {
        abilities: vec![AbilityAST::Activated(equip)],
        facts: KeywordFacts::default(),
    })
}
