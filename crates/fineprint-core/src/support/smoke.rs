// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Minimal two-seat smoke host. Generated casts start with paid costs.
use crate::api::SpellTrial;
use crate::keywords::KeywordRegistry;
use crate::layouts::{LayoutQuery, base_characteristics};
use crate::state::GameState;
use crate::zones::{MoveRequest, ZoneKind, Zones, ZonesConfig};
use fineprint_base::ids::{IdGenerator, PlayerId};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::expr::Zone;
use fineprint_dsl::vocab::RulesVocabulary;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) fn run(d: &CardDefinitionDSL) -> Result<(), String> {
    check(d).map_err(|e| format!("smoke test: {e}"))
}

fn check(d: &CardDefinitionDSL) -> Result<(), String> {
    let vocab = RulesVocabulary::bundled().map_err(|e| e.to_string())?;
    let chars =
        |zone| base_characteristics(d, &LayoutQuery::new(zone), vocab).map_err(|e| e.to_string());
    let hand = chars(ZoneKind::Hand)?;
    let land = hand.card_types.contains("Land");
    let mut registry = None;
    let mut seen = std::collections::BTreeSet::new();
    for a in d.faces.iter().flat_map(|f| &f.abilities) {
        if !seen.insert(&a.base().ability_id) {
            return Err("duplicate ability id".into());
        }
        if let AbilityAST::Keyword(k) = a {
            // The API host handles the two parameterless opening actions directly,
            // outside the expansion registry (api/host/play.rs: pregame_action).
            if matches!(
                k.keyword.as_str(),
                "BEGIN_ON_BATTLEFIELD" | "REVEAL_FROM_OPENING_HAND"
            ) {
                if k.params.as_ref().is_some_and(|p| !p.is_empty()) {
                    return Err("opening action takes no parameters".into());
                }
            } else {
                // The host accepts either a cost list or compact printed mana for these
                // special actions. Validate the latter through the same cost-list macro.
                let mut normalized = k.clone();
                if matches!(normalized.keyword.as_str(), "PLOT" | "FORETELL")
                    && let Some(cost) = normalized.params.as_mut().and_then(|p| p.get_mut("cost"))
                    && let Some(mana) = cost.as_str()
                {
                    *cost = serde_json::json!([{"cost":"PAY_MANA","mana":mana}]);
                }
                registry
                    .get_or_insert_with(KeywordRegistry::with_all)
                    .expand(&normalized)
                    .map_err(|e| e.to_string())?;
            }
        }
        for zone in a.base().functions_in.iter().flatten() {
            let zone = match zone {
                Zone::Library => ZoneKind::Library,
                Zone::Hand => ZoneKind::Hand,
                Zone::Battlefield => ZoneKind::Battlefield,
                Zone::Graveyard => ZoneKind::Graveyard,
                Zone::Stack => ZoneKind::Stack,
                Zone::Exile => ZoneKind::Exile,
                Zone::Command => ZoneKind::Command,
                Zone::Ante | Zone::OutsideGame => return Err("unsupported functionsIn zone".into()),
            };
            if !chars(zone)?.abilities.contains(a) {
                return Err(format!("{} unavailable in {zone:?}", a.base().ability_id));
            }
        }
    }
    let player = PlayerId::new(1);
    let mut game = GameState::new(1, 2, 20).map_err(|e| e.to_string())?;
    game.set_active_player(Some(player))
        .map_err(|e| e.to_string())?;
    let mut zones = Zones::new(game.turn_order(), ZonesConfig::default());
    let mut ids = IdGenerator::new();
    let mut defs = BTreeMap::new();
    let card = game.issue_card_id().map_err(|e| e.to_string())?;
    let object = zones
        .create_object(&mut ids, card, player, MoveRequest::new(ZoneKind::Hand))
        .map_err(|e| e.to_string())?;
    let to = if land {
        ZoneKind::Battlefield
    } else {
        ZoneKind::Stack
    };
    let id = zones
        .move_object(&mut ids, object, MoveRequest::new(to))
        .map_err(|e| e.to_string())?
        .new;
    game.stamp_object(id, crate::layers::StampReason::EntersZone)
        .map_err(|e| e.to_string())?;
    let c = chars(to)?;
    if land {
        return Ok(());
    }
    let expected = if c.card_types.contains("Instant") || c.card_types.contains("Sorcery") {
        // Materialize hands and libraries so draw, reveal and look effects have real inputs.
        for owner in [player, PlayerId::new(2)] {
            for zone in [ZoneKind::Hand, ZoneKind::Library, ZoneKind::Library] {
                let other = game.issue_card_id().map_err(|e| e.to_string())?;
                zones
                    .create_object(&mut ids, other, owner, MoveRequest::new(zone))
                    .map_err(|e| e.to_string())?;
                defs.insert(other, d.clone());
            }
        }
        ZoneKind::Graveyard
    } else if ![
        "Artifact",
        "Battle",
        "Creature",
        "Enchantment",
        "Planeswalker",
    ]
    .iter()
    .any(|t| c.card_types.contains(*t))
    {
        return Err("no supported cast or play".into());
    } else {
        ZoneKind::Battlefield
    };
    defs.insert(card, d.clone());
    let trial = SpellTrial {
        game,
        zones,
        ids,
        defs: Arc::new(defs),
        permanents: Default::default(),
        memories: Default::default(),
        lki: Default::default(),
        events: Default::default(),
        replacements: Default::default(),
    }
    .resolve(false)?;
    let zone = trial
        .zones
        .object_of_card(card)
        .and_then(|o| trial.zones.object(o))
        .map(|o| o.zone.kind());
    if zone != Some(expected) {
        return Err("unexpected spell destination".into());
    }
    chars(expected)?;
    Ok(())
}
