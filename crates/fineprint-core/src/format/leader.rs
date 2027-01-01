// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//! Command-zone selection, partner abilities and color identity (REQ-FMT-002).
use super::{
    CardCatalog, DeckIssueCode as Error, DeckSubmission, FormatConfig, LeaderRules, community,
    multiplayer,
};
use fineprint_dsl::{
    ability::{AbilityAST, KeywordInstanceAST, RuleModification, StaticEffect},
    card::{CardDefinitionDSL as Card, CardFaceDSL},
};
use std::collections::{BTreeMap, BTreeSet};

/// Singleton Leader.
#[must_use]
pub fn leader() -> FormatConfig {
    variant("leader", 100, 40, 21, false)
}
/// ShortLeader. Multiplayer games start at 30 life.
#[must_use]
pub fn short_leader() -> FormatConfig {
    variant("short-leader", 60, 25, 0, false)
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
    f.leader = Some(LeaderRules {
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
        return has(&a.card_types, "Luminary");
    }
    c.leader_eligibility.as_ref().is_some_and(|k| k.eligible)
        || has(&a.supertypes, "Legendary")
            && (has(&a.card_types, "Creature")
                || has(&a.subtypes, "Vehicle")
                || (has(&a.subtypes, "Spacecraft") && a.power.is_some() && a.toughness.is_some())
                || (f.format_id == "short-leader" && has(&a.card_types, "Luminary")))
}
fn abilities(c: &Card) -> impl Iterator<Item = &KeywordInstanceAST> {
    c.leader_eligibility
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
            has(&a.faces[0].supertypes, "Legendary")
                && has(&a.faces[0].card_types, "Creature")
                && has(&face.supertypes, "Legendary")
                && eligible(b, f)
                && has(&face.card_types, "Creature")
                && has(&face.subtypes, "Time Keeper")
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
/// The rules that the static abilities on the front face of `leader` state.
pub(super) fn stated_rules(leader: &Card) -> impl Iterator<Item = &RuleModification> {
    let abilities = leader.faces.first().into_iter().flat_map(|f| &f.abilities);
    let effects = abilities.filter_map(|a| match a {
        AbilityAST::Static(a) => Some(&a.effects),
        _ => None,
    });
    effects.flatten().filter_map(|e| match e {
        StaticEffect::Rule(rule) => Some(rule),
        _ => None,
    })
}

/// CR 903.4. Whether an ability of `leader` lets its deck have the card with this front face
/// whatever its color identity.
fn admits_any_identity(leader: &Card, face: &CardFaceDSL) -> bool {
    let stated = stated_rules(leader).filter_map(super::stated_identity_exceptions);
    stated.flatten().any(|exception| exception.admits(face))
}

/// Whether an ability of `leader` lets the color identity of this card have the one color more
/// that its owner chooses for the deck.
fn admits_one_color(leader: &Card, face: &CardFaceDSL) -> bool {
    let stated = stated_rules(leader).filter_map(super::stated_color_choice);
    stated.flatten().any(|exception| exception.admits(face))
}

/// Whether a leader of the deck lifts the maximum size of the deck.
pub(super) fn any_size(d: &DeckSubmission, f: &FormatConfig, cat: &dyn CardCatalog) -> bool {
    f.leader.as_ref().is_some_and(|x| x.enabled)
        && (d.command_zone.iter())
            .filter_map(|id| cat.definition(id))
            .any(|card| stated_rules(card).any(super::lifts_deck_size))
}

/// The colors chosen before the game for the leaders that ask for one, by card definition id, as
/// masks. A color that the submission leaves out is the first one that the deck needs beside the
/// others, in the order of the command zone, or white. None if the submission names something that
/// is no color word, or a card that asks for no color.
pub(crate) fn chosen_colors<'a>(
    d: &DeckSubmission,
    definition: &dyn Fn(&str) -> Option<&'a Card>,
) -> Option<BTreeMap<String, u8>> {
    let leaders: Vec<&Card> = d
        .command_zone
        .iter()
        .filter_map(|id| definition(id))
        .collect();
    let asking = |card: &&&Card| stated_rules(card).any(super::chooses_leader_color);
    let mut chosen = BTreeMap::new();
    for (id, word) in &d.leader_colors {
        let at = ["white", "blue", "black", "red", "green"]
            .iter()
            .position(|color| color == word)?;
        leaders
            .iter()
            .filter(asking)
            .find(|c| c.card_def_id == *id)?;
        chosen.insert(id.clone(), 1u8 << at);
    }
    let open: Vec<_> = (leaders.iter().filter(asking))
        .filter(|card| !d.leader_colors.contains_key(&card.card_def_id))
        .collect();
    if open.is_empty() {
        return Some(chosen);
    }
    let known = leaders.iter().fold(0, |all, card| all | mask(card));
    let known = chosen.values().fold(known, |all, color| all | color);
    let listed = d.main.iter().chain(&d.sideboard);
    let needed = (listed.filter_map(|e| definition(&e.card_def_id)))
        .filter(|card| {
            card.faces
                .first()
                .is_some_and(|face| !leaders.iter().any(|l| admits_any_identity(l, face)))
        })
        .fold(0, |all, card| all | mask(card));
    let mut missing = needed & !known;
    for card in open {
        let color = if missing == 0 {
            1
        } else {
            missing & missing.wrapping_neg()
        };
        missing &= !color;
        chosen.insert(card.card_def_id.clone(), color);
    }
    Some(chosen)
}
pub(super) fn validate(
    d: &DeckSubmission,
    f: &FormatConfig,
    cat: &dyn CardCatalog,
) -> Result<(), Error> {
    let invalid = Error::InvalidLeader;
    if super::ext_carnival::enabled(f) {
        return super::ext_carnival::validate(d, cat);
    }
    if super::world_tour::enabled(f) || super::raid_boss::enabled(f) {
        return super::world_tour::validate(d, f, cat);
    }
    if !f.leader.as_ref().is_some_and(|x| x.enabled) {
        return if d.command_zone.is_empty() {
            Ok(())
        } else {
            Err(invalid)
        };
    }
    let own_colors = chosen_colors(d, &|id| cat.definition(id)).ok_or(invalid)?;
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
        let own = leader.color_identity.bits()
            | own_colors.get(&leader.card_def_id).copied().unwrap_or(0);
        identity |= own;
        if let Some(id) = pair.get(1) {
            let sig = cat.definition(id).ok_or(invalid)?;
            if !sig
                .faces
                .first()
                .is_some_and(|a| has(&a.card_types, "Instant") || has(&a.card_types, "Sorcery"))
            {
                return Err(invalid);
            }
            if mask(sig) & !own != 0 {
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
    let mut one_color = 0u8;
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
            && !leaders
                .iter()
                .any(|leader| admits_any_identity(leader, face))
            && !(f.format_id == "short-leader"
                && identity == 0
                && land
                && colors.count_ones() == 1
                && *basic.get_or_insert(colors) == colors)
        {
            // The color of the choice is the one that the cards need, the same for all.
            one_color |= colors & !identity;
            if one_color.count_ones() == 1 && leaders.iter().any(|l| admits_one_color(l, face)) {
                continue;
            }
            return Err(Error::ColorIdentity);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fineprint_dsl::card::{ColorBitmask, LeaderEligibilityDSL, PartnerAbilityDSL};
    use serde_json::json;
    fn sample(id: &str, kw: &str, params: serde_json::Value) -> Card {
        let mut c = Card::from_json(include_bytes!(
            "../../../../tests/fixtures/cards/creatures/vanilla_green_2_2.json"
        ))
        .unwrap();
        c.card_def_id = id.into();
        c.faces[0].name = id.into();
        c.faces[0].supertypes = vec!["Legendary".into()];
        let p: PartnerAbilityDSL = serde_json::from_value(
            json!({"kind":"KEYWORD","abilityId":"a1","keyword":kw,"params":params}),
        )
        .unwrap();
        c.leader_eligibility = Some(LeaderEligibilityDSL {
            eligible: true,
            partner_abilities: vec![p],
        });
        c
    }
    #[test]
    fn req_fmt_002_named_partners_reciprocal() {
        let f = leader();
        let a = sample("test.a", "PARTNER_WITH", json!({"with":"test.b"}));
        let b = sample("test.b", "PARTNER_WITH", json!({"with":"test.a"}));
        assert!(pairs(&a, &b, &f) && pairs(&b, &a, &f));
        let wrong = sample("test.b", "PARTNER_WITH", json!({"with":"test.c"}));
        assert!(!pairs(&a, &wrong, &f));
        assert!(!pairs(&a, &sample("test.b", "PARTNER", json!({})), &f));
    }
    #[test]
    fn req_fmt_002_pairings() {
        let f = leader();
        for k in [
            "PARTNER",
            "FRIENDS_FOREVER",
            "CHARACTER_SELECT",
            "FATHER_AND_SON",
            "SURVIVORS",
        ] {
            let a = sample("test.a", k, json!({}));
            let b = sample("test.b", k, json!({}));
            assert!(pairs(&a, &b, &f));
            assert!(!pairs(
                &a,
                &sample("test.b", "PARTNER", json!({"variant":"other"})),
                &f
            ));
        }
        let a = sample("test.a", "PARTNER", json!({"with":"test.b"}));
        assert!(pairs(
            &a,
            &sample("test.b", "PARTNER", json!({"with":"test.a"})),
            &f
        ));
        assert!(!pairs(
            &a,
            &sample("test.b", "PARTNER", json!({"with":"test.other"})),
            &f
        ));
        let a = sample("test.a", "CHOOSE_A_BACKGROUND", json!({}));
        let mut b = sample("test.b", "PARTNER", json!({}));
        assert!(!pairs(&a, &b, &f));
        b.faces[0].subtypes = vec!["Background".into()];
        b.faces[0].card_types = vec!["Enchantment".into()];
        assert!(pairs(&a, &b, &f));
        let a = sample("test.a", "DOCTORS_COMPANION", json!({}));
        b.faces[0].card_types = vec!["Creature".into()];
        b.faces[0].subtypes = vec!["Time Keeper".into(), "Doctor".into()];
        assert!(pairs(&a, &b, &f));
        b.faces[0].subtypes.push("Human".into());
        assert!(!pairs(&a, &b, &f));
    }
    #[test]
    fn req_fmt_002_short_leader_land_exception_and_partner_union() {
        struct Cards(Vec<Card>);
        impl CardCatalog for Cards {
            fn definition(&self, id: &str) -> Option<&Card> {
                self.0.iter().find(|x| x.card_def_id == id)
            }
            fn card_facts(&self, _: &str) -> Option<super::super::CardFacts> {
                None
            }
        }
        let mut data = Cards(
            ["test.a", "test.b", "test.c"]
                .map(|id| sample(id, "PARTNER", json!({})))
                .to_vec(),
        );
        let mut deck = DeckSubmission {
            leader_colors: Default::default(),
            card_colors: Default::default(),
            main: data
                .0
                .iter()
                .map(|x| super::super::DeckEntry {
                    card_def_id: x.card_def_id.clone(),
                    count: 1,
                })
                .collect(),
            sideboard: vec![],
            sticker_sheets: Vec::new(),
            command_zone: vec!["test.a".into(), "test.b".into()],
        };
        data.0[0].color_identity = ColorBitmask::RED;
        data.0[1].color_identity = ColorBitmask::GREEN;
        assert!(validate(&deck, &leader(), &data).is_ok());
        data.0[2].color_identity = ColorBitmask::WHITE;
        assert_eq!(validate(&deck, &leader(), &data), Err(Error::ColorIdentity));
        deck.command_zone.pop();
        data.0[0].color_identity = ColorBitmask::NONE;
        for x in &mut data.0[1..] {
            x.color_identity = ColorBitmask::NONE;
            x.faces[0].card_types = vec!["Land".into()];
            x.faces[0].supertypes = vec!["Basic".into()];
            x.faces[0].subtypes = vec!["Forest".into()];
        }
        assert!(validate(&deck, &short_leader(), &data).is_ok());
        assert_eq!(validate(&deck, &leader(), &data), Err(Error::ColorIdentity));
        data.0[1].faces[0].subtypes = vec!["Island".into()];
        assert_eq!(
            validate(&deck, &short_leader(), &data),
            Err(Error::ColorIdentity)
        );
    }
}
