// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Generated smoke scenarios are reproducible checks of an individual definition.
//! They are never behavioral evidence. Ruling candidates stay in the caller's data.
use crate::import::normalize::Ruling;
use fineprint_base::ids::PlayerId;
use fineprint_core::{
    format::RULES_BASELINE,
    scenario::{StateHost, parse_scenario, run_scenario},
    support::smoke::{FORMAT, plan},
    zones::ZoneKind,
};
use fineprint_dsl::{
    canonical::to_canonical_vec,
    card::{AbilityAST, CardDefinitionDSL},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod checks;

/// Emit a canonical, pinned `.pzl` with a prepaid subject in hand. The host
/// validates explicit ability zones against the layout and resolves the spell
/// with the API resolver once both players pass. Land plays bypass the stack.
///
/// # Errors
/// Rejects unsealed cards, impossible layouts and invalid scenarios.
pub fn smoke(definition: &CardDefinitionDSL) -> Result<Vec<u8>, String> {
    generate(definition, &BTreeMap::new())
}

fn draft_dependencies(definition: &CardDefinitionDSL) -> Result<BTreeSet<String>, String> {
    let mut dependencies = BTreeSet::new();
    for face in &definition.faces {
        for ability in &face.abilities {
            let AbilityAST::Spell(spell) = ability else {
                continue;
            };
            for op in &spell.effect {
                let fineprint_dsl::effect::Instruction::NativeEffect(n) = op else {
                    continue;
                };
                if n.id != "native.digital"
                    || n.version != 1
                    || n.params.get("kind").and_then(Value::as_str) != Some("DRAFT")
                {
                    continue;
                }
                let pool: Vec<String> = serde_json::from_value(
                    n.params.get("pool").ok_or("missing draft pool")?.clone(),
                )
                .map_err(|e| e.to_string())?;
                dependencies.extend(pool);
            }
        }
    }
    Ok(dependencies)
}

/// The scenario id of a player.
fn seat(player: PlayerId) -> String {
    format!("p{}", player.get())
}

// A spell can put other cards in the same graveyard before it finishes resolving.
// In that case assert the subject's move, not the entire contents of the zone.
fn may_fill_graveyard(ability: &AbilityAST) -> bool {
    use fineprint_dsl::effect::Instruction;
    fn moves(op: &Instruction) -> bool {
        match op {
            Instruction::Discard { .. } | Instruction::Mill { .. } => true,
            Instruction::May { body, .. } => body.iter().any(moves),
            Instruction::If {
                then, otherwise, ..
            } => then.iter().chain(otherwise.iter().flatten()).any(moves),
            _ => false,
        }
    }
    let AbilityAST::Spell(spell) = ability else {
        return false;
    };
    // Choosing one mode may leave the other mode's trial card behind.
    use fineprint_dsl::expr::{ObjectSelectorAST, Zone};
    if spell
        .modes
        .iter()
        .flat_map(|set| &set.modes)
        .flat_map(|mode| mode.targets.iter().flatten())
        .any(|slot| {
            matches!(&slot.selector, ObjectSelectorAST::Filter(filter)
            if filter.zones.as_ref().is_some_and(|zones| zones.contains(&Zone::Graveyard)))
        })
    {
        return true;
    }
    spell
        .effect
        .iter()
        .chain(
            spell
                .modes
                .iter()
                .flat_map(|set| &set.modes)
                .flat_map(|mode| &mode.effect),
        )
        .any(moves)
}

// A draft must see the same sealed spellbook entries when its exported
// scenario is loaded in a fresh host. Include them as real library cards.
fn generate(
    definition: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<Vec<u8>, String> {
    definition.verify_hash().map_err(|e| e.to_string())?;
    let plan = plan(definition)?;
    let id = &definition.card_def_id;
    let mut hashes = BTreeMap::from([(id.clone(), definition.definition_hash.clone())]);
    let mut library = vec![id, id];
    for key in draft_dependencies(definition)? {
        if key == *id {
            continue;
        }
        let card = catalog
            .get(&key)
            .filter(|card| card.card_def_id == key)
            .ok_or_else(|| format!("missing draft dependency {key}"))?;
        card.verify_hash().map_err(|e| e.to_string())?;
        hashes.insert(key, card.definition_hash.clone());
        library.push(&card.card_def_id);
    }
    let mut battlefield = vec![];
    let mut result = vec!["subject"];
    let (owner, controller) = plan.target_seats();
    // The caster's own helper can end up in the graveyard with the subject. The events then show
    // where the subject goes.
    let shares_graveyard = plan.destination == ZoneKind::Graveyard
        && ((plan.target.is_some() && owner == PlayerId::new(1))
            || plan.result.abilities.iter().any(may_fill_graveyard));
    let tapped = plan.target_tapped();
    let combat = plan.in_combat();
    let needs_attacker = plan.needs_attacker();
    if let Some(aux) = plan.target {
        let mut helper = json!({"id":"target","card":aux.card_def_id,"owner":seat(owner)});
        if tapped {
            helper["tapped"] = json!(true);
        }
        if controller != owner {
            helper["controller"] = json!(seat(controller));
        }
        battlefield.push(helper);
        if needs_attacker {
            battlefield
                .push(json!({"id":"attacker","card":aux.card_def_id,"owner":"p1","tapped":true}));
        }
        hashes.insert(aux.card_def_id, aux.definition_hash);
        if plan.destination == ZoneKind::Battlefield {
            result.push("target");
        }
    }
    // Registration observes the entrant before the first state-based actions. The
    // exported scenario also observes its subsequent move to the graveyard.
    let dies = !plan.placement
        && plan.destination == ZoneKind::Battlefield
        && plan.result.card_types.contains("Creature")
        && plan
            .result
            .toughness
            .as_ref()
            .and_then(fineprint_core::layers::literal_of)
            .is_some_and(|n| n <= 0);
    let exiled = plan.destination == ZoneKind::Graveyard
        && plan.result.abilities.iter().any(|a| matches!(a, AbilityAST::Keyword(k) if matches!(k.keyword.as_str(), "REBOUND" | "PARADIGM")));
    use fineprint_dsl::{
        effect::Instruction,
        expr::{ObjectSelectorAST, ReferenceAST, Zone},
    };
    let returned = plan.destination == ZoneKind::Graveyard && plan.result.abilities.iter().any(|ability| {
        matches!(ability, AbilityAST::Spell(spell) if spell.effect.iter().any(|op| matches!(op,
            Instruction::Move { objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef), to_zone: Zone::Hand, .. }
        )))
    });
    let observed = if dies {
        &definition.faces[0].abilities
    } else {
        &plan.result.abilities
    };
    let abilities = observed
        .iter()
        .map(|a| match a {
            AbilityAST::Keyword(k) => fineprint_core::layers::keyword_id(&k.keyword),
            other => other.kind().into(),
        })
        .collect::<BTreeSet<_>>();
    let step = |who: &str, action: &str| json!({"expect":{"chooser":who,"choiceType":"PRIORITY_ACTION"},"answer":{"type":action}});
    let script = if plan.land {
        vec![step("p1", "PLAY_LAND")]
    } else {
        vec![
            step("p1", "INITIATE_CAST"),
            step("p1", "PASS_PRIORITY"),
            step("p2", "PASS_PRIORITY"),
        ]
    };
    let destination = if returned {
        json!({"kind":"zone","zone":"hand","owner":"p1","contents":["subject"]})
    } else if exiled {
        json!({"kind":"zone","zone":"exile","owner":"p1","contents":["subject"]})
    } else if dies {
        json!({"kind":"zone","zone":"graveyard","owner":"p1","contents":["subject"]})
    } else if plan.destination == ZoneKind::Graveyard {
        json!({"kind":"zone","zone":"graveyard","owner":"p1","contents":result})
    } else {
        json!({"kind":"zone","zone":"battlefield","order":"any","contents":result})
    };
    let change = |from: &str, to: &str| json!({"type":"ZONE_CHANGE","fields":{"object":"subject","from":from,"to":to}});
    let mut events = if plan.land {
        vec![change("HAND", "BATTLEFIELD")]
    } else {
        vec![
            change("HAND", "STACK"),
            change(
                "STACK",
                if returned {
                    "HAND"
                } else if exiled {
                    "EXILE"
                } else if plan.destination == ZoneKind::Graveyard {
                    "GRAVEYARD"
                } else {
                    "BATTLEFIELD"
                },
            ),
        ]
    };
    if dies {
        events.push(change("BATTLEFIELD", "GRAVEYARD"));
    }
    if !battlefield.is_empty() && plan.result.subtypes.contains("Aura") {
        events.push(json!({"type":"ATTACH","fields":{"attachment":"subject","target":"target"}}));
    }
    let mut doc = json!({
        "pzlVersion":1,"title":format!("Smoke {:?} {}",definition.layout,definition.definition_hash),
        "requirements":["REQ-ING-010"],"cr":[],"format":FORMAT,"rulesBaseline":RULES_BASELINE,
        "cardDatabase":{"version":"1","definitionHashes":hashes},
        "prngSeed":1,"players":[{"id":"p1","life":20,"zones":{"hand":[{"id":"subject","card":id}],"library":[id,id]}},
                                {"id":"p2","life":20,"zones":{"hand":[id],"library":library}}],
        "battlefield":battlefield,"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":script,"assertions":[destination,
            {"kind":"zone","zone":"stack","contents":[]},
            {"kind":"events","events":events},
            {"kind":"characteristics","object":"subject","expect":{"types":plan.result.card_types,"abilities":abilities}}
        ]
    });
    if combat {
        doc["turn"]["phase"] = json!("COMBAT");
        doc["turn"]["step"] = json!("DECLARE_BLOCKERS");
    }
    if plan.placement {
        doc["players"] = json!([{"id":"p1","life":20},{"id":"p2","life":20}]);
        doc["priority"] = Value::Null;
        doc["script"] = json!([]);
        doc["assertions"]
            .as_array_mut()
            .ok_or("missing assertions")?
            .remove(2);
        if plan.destination == ZoneKind::Command {
            doc["players"][0]["zones"] = json!({"command":[{"card":id,"id":"subject"}]});
            doc["assertions"][0] =
                json!({"kind":"zone","zone":"command","owner":"p1","contents":["subject"]});
        } else {
            doc["battlefield"] = json!([{"id":"subject","card":id,"owner":"p1"}]);
        }
    }
    if shares_graveyard && !exiled && !returned {
        doc["assertions"]
            .as_array_mut()
            .ok_or("missing assertions")?
            .remove(0);
    }
    let bytes = to_canonical_vec(&doc).map_err(|e| e.to_string())?;
    parse_scenario(&bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Execute the exported scenario in a fresh reference host and return its bytes.
///
/// # Errors
/// Fails on generation, loading, execution or assertion errors.
pub fn run_smoke(definition: &CardDefinitionDSL) -> Result<Vec<u8>, String> {
    run_with_catalog(definition, &BTreeMap::new())
}

pub(crate) fn run_with_catalog(
    definition: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<Vec<u8>, String> {
    let bytes = generate(definition, catalog)?;
    let scenario = parse_scenario(&bytes).map_err(|e| e.to_string())?;
    let mut host = StateHost::new();
    host.add_card(definition.clone())?;
    for id in scenario.setup.card_database.definition_hashes.keys() {
        if id != &definition.card_def_id
            && let Some(card) = catalog.get(id)
        {
            host.add_card(card.clone())?;
        }
    }
    let report = run_scenario(&scenario, &mut host);
    if !report.passed {
        return Err(report.to_text());
    }
    Ok(bytes)
}

/// Suggest assertion kinds for engine-observable rulings. Output contains the
/// original client text. Keep it local and outside distributed artifacts.
/// The caller decides which rulings to turn into actual behavioral scenarios.
#[must_use]
pub fn triage(rulings: &BTreeMap<String, Vec<Ruling>>) -> Value {
    let mut rows = vec![];
    for (id, items) in rulings {
        for item in items {
            let lower = item.comment.to_ascii_lowercase();
            let words = lower
                .split(|c: char| !c.is_ascii_alphabetic())
                .collect::<BTreeSet<_>>();
            let mut assertions = vec![];
            for (kind, triggers) in [
                (
                    "characteristics",
                    &[
                        "power",
                        "toughness",
                        "color",
                        "colors",
                        "types",
                        "abilities",
                        "controller",
                        "mana",
                    ][..],
                ),
                (
                    "zone",
                    &[
                        "graveyard",
                        "battlefield",
                        "hand",
                        "library",
                        "exile",
                        "exiled",
                        "stack",
                        "draw",
                        "draws",
                    ],
                ),
                ("life", &["life", "damage"]),
                ("counters", &["counters", "counter"]),
                (
                    "events",
                    &[
                        "trigger",
                        "triggers",
                        "dies",
                        "enters",
                        "leaves",
                        "cast",
                        "casts",
                        "resolves",
                        "destroyed",
                    ],
                ),
            ] {
                if triggers.iter().any(|word| words.contains(word)) {
                    assertions.push(kind);
                }
            }
            if !assertions.is_empty() {
                rows.push(json!({"sourceId":id,"source":item.source,"published_at":item.published_at,"comment":item.comment,"assertions":assertions}));
            }
        }
    }
    Value::Array(rows)
}
