// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! Command-zone selection, partner abilities and color identity (REQ-FMT-002).
use super::{
    CardCatalog, CommanderRules, DeckIssueCode as Error, DeckSubmission, FormatConfig, community,
    multiplayer,
};
use fineprint_dsl::{
    ability::{AbilityAST, KeywordInstanceAST},
    card::CardDefinitionDSL as Card,
};
use std::collections::BTreeSet;

/// Singleton Commander.
#[must_use]
pub fn commander() -> FormatConfig {
    variant("commander", 100, 40, 21, false)
}
/// Brawl. Multiplayer games start at 30 life.
#[must_use]
pub fn brawl() -> FormatConfig {
    variant("brawl", 60, 25, 0, false)
}
pub(super) fn variant(id: &str, size: u32, life: i64, damage: u32, non_cr: bool) -> FormatConfig {
    let mut f = multiplayer();
    f.players.min = 2;
    f.format_id = id.into();
    f.starting_life = life;
    f.deck.min_main = size;
    f.deck.max_main = Some(size);
    f.deck.max_copies = 1;
    f.deck.max_sideboard = 0;
    f.deck.enforce_color_identity = true;
    f.commander = Some(CommanderRules {
        enabled: true,
        damage_threshold: damage,
        tax_per_cast: 2,
        remove_perpetual_on_command_zone: false,
        non_cr,
    });
    f
}
fn has(xs: &[String], s: &str) -> bool {
    xs.iter().any(|x| x == s)
}
fn eligible(c: &Card, f: &FormatConfig) -> bool {
    let Some(a) = c.faces.first() else {
        return false;
    };
    if community::active(f) {
        return has(&a.card_types, "Planeswalker");
    }
    c.commander_eligibility.as_ref().is_some_and(|k| k.eligible)
        || has(&a.supertypes, "Legendary")
            && (has(&a.card_types, "Creature")
                || has(&a.subtypes, "Vehicle")
                || (has(&a.subtypes, "Spacecraft") && a.power.is_some() && a.toughness.is_some())
                || (f.format_id == "brawl" && has(&a.card_types, "Planeswalker")))
}
fn abilities(c: &Card) -> impl Iterator<Item = &KeywordInstanceAST> {
    c.commander_eligibility
        .iter()
        .flat_map(|k| &k.partner_abilities)
        .map(|p| p.as_ability())
        .chain(c.faces.iter().take(1).flat_map(|a| &a.abilities))
        .filter_map(|k| {
            if let AbilityAST::Keyword(k) = k {
                Some(k)
            } else {
                None
            }
        })
}
fn param<'a>(k: &'a KeywordInstanceAST, key: &str) -> Option<&'a str> {
    k.params.as_ref()?.get(key)?.as_str()
}
fn pairs(a: &Card, b: &Card, f: &FormatConfig) -> bool {
    let Some(face) = b.faces.first() else {
        return false;
    };
    if !eligible(a, f) {
        return false;
    }
    abilities(a).any(|k| match k.keyword.as_str() {
        "CHOOSE_A_BACKGROUND" if !community::active(f) => {
            has(&face.supertypes, "Legendary")
                && has(&face.subtypes, "Background")
                && has(&face.card_types, "Enchantment")
        }
        "DOCTORS_COMPANION" if !community::active(f) => {
            eligible(b, f)
                && has(&face.card_types, "Creature")
                && has(&face.subtypes, "Time Lord")
                && has(&face.subtypes, "Doctor")
                && face.subtypes.len() == 2
        }
        "PARTNER" | "PARTNER_WITH" | "FRIENDS_FOREVER" | "CHARACTER_SELECT" | "FATHER_AND_SON"
        | "SURVIVORS" => {
            eligible(b, f)
                && abilities(b).any(|j| {
                    if k.keyword != j.keyword {
                        return false;
                    }
                    let named = |key: &KeywordInstanceAST| {
                        param(key, "with")
                            .or_else(|| param(key, "name"))
                            .map(str::to_owned)
                    };
                    match (named(k), named(j)) {
                        (Some(x), Some(y)) => {
                            (x == b.card_def_id || x == face.name)
                                && (y == a.card_def_id || y == a.faces[0].name)
                        }
                        (None, None) => k.keyword != "PARTNER_WITH" && k.params == j.params,
                        _ => false,
                    }
                })
        }
        _ => false,
    })
}
fn mask(c: &Card) -> u8 {
    let mut bits = c.color_identity.bits();
    if let Some(face) = c.faces.first().filter(|face| has(&face.card_types, "Land")) {
        for (i, s) in ["Plains", "Island", "Swamp", "Mountain", "Forest"]
            .iter()
            .enumerate()
        {
            if has(&face.subtypes, s) {
                bits |= 1 << i
            }
        }
    }
    bits
}
pub(super) fn validate(
    d: &DeckSubmission,
    f: &FormatConfig,
    cat: &dyn CardCatalog,
) -> Result<(), Error> {
    let invalid = Error::InvalidCommander;
    if !f.commander.as_ref().is_some_and(|x| x.enabled) {
        return if d.command_zone.is_empty() {
            Ok(())
        } else {
            Err(invalid)
        };
    }
    let step = if community::active(f) { 2 } else { 1 };
    if d.command_zone.len() != step && d.command_zone.len() != 2 * step {
        return Err(invalid);
    }
    let mut seen = BTreeSet::new();
    let mut leaders = vec![];
    let mut identity = 0;
    for pair in d.command_zone.chunks_exact(step) {
        for id in pair {
            if !seen.insert(id) || !d.main.iter().any(|e| e.count == 1 && e.card_def_id == *id) {
                return Err(invalid);
            }
        }
        let leader = cat.definition(&pair[0]).ok_or(invalid)?;
        leaders.push(leader);
        identity |= leader.color_identity.bits();
        if let Some(id) = pair.get(1) {
            let sig = cat.definition(id).ok_or(invalid)?;
            if !sig
                .faces
                .first()
                .is_some_and(|a| has(&a.card_types, "Instant") || has(&a.card_types, "Sorcery"))
            {
                return Err(invalid);
            }
            if mask(sig) & !leader.color_identity.bits() != 0 {
                return Err(Error::ColorIdentity);
            }
        }
    }
    let ok = match leaders.as_slice() {
        [a] => eligible(a, f),
        [a, b] => pairs(a, b, f) || pairs(b, a, f),
        _ => false,
    };
    if !ok {
        return Err(invalid);
    }
    let mut names = BTreeSet::new();
    let mut basic = None;
    for e in d.main.iter().chain(&d.sideboard) {
        let c = cat.definition(&e.card_def_id).ok_or(invalid)?;
        let face = c.faces.first().ok_or(invalid)?;
        let land = has(&face.supertypes, "Basic") && has(&face.card_types, "Land");
        if !land && !names.insert(&face.name) {
            return Err(Error::TooManyCopies);
        }
        let colors = mask(c);
        if f.deck.enforce_color_identity
            && colors & !identity != 0
            && !(f.format_id == "brawl"
                && identity == 0
                && land
                && colors.count_ones() == 1
                && *basic.get_or_insert(colors) == colors)
        {
            return Err(Error::ColorIdentity);
        }
    }
    Ok(())
}
