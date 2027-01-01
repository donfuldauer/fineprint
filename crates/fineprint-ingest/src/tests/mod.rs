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
mod fate;

/// Emit a canonical, pinned `.pzl` with a prepaid subject in hand. The host
/// validates explicit ability zones against the layout and resolves the spell
/// with the API resolver once both players pass. Land plays bypass the stack.
///
/// # Errors
/// Rejects unsealed cards, impossible layouts and invalid scenarios.
pub fn smoke(definition: &CardDefinitionDSL) -> Result<Vec<u8>, String> {
    generate(definition, &BTreeMap::new())
}

/// The scenario id of a player.
fn seat(player: PlayerId) -> String {
    format!("p{}", player.get())
}

/// The instructions directly inside `op`.
fn nested(op: &fineprint_dsl::effect::Instruction) -> Vec<&fineprint_dsl::effect::Instruction> {
    use fineprint_dsl::effect::Instruction;
    match op {
        Instruction::Unless { body, if_paid, .. } => {
            body.iter().chain(if_paid.iter().flatten()).collect()
        }
        Instruction::May { body, .. }
        | Instruction::LibraryUntil { body, .. }
        | Instruction::RandomTrial { body, .. }
        | Instruction::FollowDamage { body, .. }
        | Instruction::FollowMove { body, .. }
        | Instruction::ChooseFrom { body, .. }
        | Instruction::ForEach { body, .. }
        | Instruction::Repeat { body, .. }
        | Instruction::RepeatWhile { body, .. } => body.iter().collect(),
        Instruction::ChooseMode { modes, .. } => modes.iter().flat_map(|m| &m.effect).collect(),
        Instruction::If {
            then, otherwise, ..
        } => then.iter().chain(otherwise.iter().flatten()).collect(),
        _ => Vec::new(),
    }
}

/// Whether `op` exiles something other than the spell itself.
fn exiles_others(op: &fineprint_dsl::effect::Instruction) -> bool {
    use fineprint_dsl::{
        effect::Instruction,
        expr::{ObjectSelectorAST, ReferenceAST, Zone},
    };
    match op {
        Instruction::Move {
            objects,
            to_zone: Zone::Exile,
            ..
        } => !matches!(objects, ObjectSelectorAST::Ref(ReferenceAST::SelfRef)),
        other => nested(other).into_iter().any(exiles_others),
    }
}

/// Whether `op` changes cards for the rest of the game and leaves them where they are.
fn changes_forever(op: &fineprint_dsl::effect::Instruction) -> bool {
    matches!(op, fineprint_dsl::effect::Instruction::NativeEffect(native)
        if native.id == "native.digital"
            && native.params.get("kind").and_then(Value::as_str) == Some("PERPETUAL"))
}

/// Whether `test` asks for an object that the caster controls.
fn casters_own(test: &fineprint_dsl::expr::PredicateAST) -> bool {
    use fineprint_dsl::expr::{PlayerSelectorAST, PredicateAST, ReferenceAST};
    match test {
        PredicateAST::And(all) => all.iter().any(casters_own),
        PredicateAST::ControlledBy { player } | PredicateAST::OwnedBy { player } => {
            *player == PlayerSelectorAST::Ref(ReferenceAST::Controller)
        }
        _ => false,
    }
}

// A spell can put other cards in the same graveyard before it finishes resolving.
// In that case check both the move and the final presence of the subject.
fn may_fill_graveyard(ability: &AbilityAST) -> bool {
    use fineprint_dsl::effect::Instruction;
    fn moves(op: &Instruction) -> bool {
        match op {
            Instruction::Discard { .. }
            | Instruction::Sacrifice { .. }
            | Instruction::Destroy { .. }
            | Instruction::Mill { .. }
            | Instruction::Move {
                to_zone: Zone::Graveyard,
                ..
            }
            | Instruction::SearchLibrary {
                remainder_zone: Some(Zone::Graveyard),
                ..
            }
            | Instruction::SearchLibrary {
                to_zone: Zone::Graveyard,
                ..
            } => true,
            // A trial creature entering with negative toughness counters
            // can die to state-based actions after the spell resolves.
            Instruction::Move {
                to_zone: Zone::Battlefield,
                entry_counters: Some(counters),
                ..
            } => counters
                .keys()
                .any(|k| fineprint_core::layers::pt_counter_delta(k).is_some_and(|(_, t)| t < 0)),
            other => nested(other).into_iter().any(moves),
        }
    }
    let AbilityAST::Spell(spell) = ability else {
        return false;
    };
    // Choosing a mode or an alternative cost may leave an unused
    // graveyard fixture. A continuous effect granting the target an
    // ability can also leave that card in the graveyard on resolution, and
    // so can a price in the effect that the trial player can't pay.
    let stays = spell.effect.iter().any(|op| {
        matches!(
            op,
            Instruction::CreateContinuousEffect { .. }
                | Instruction::Unless { .. }
                // The trial player declines what is optional.
                | Instruction::May { .. }
        ) || changes_forever(op)
    });
    use fineprint_dsl::expr::{ObjectSelectorAST, Zone};
    // CR 608.1. A spell of the caster's that a copy leaves on the stack resolves after this one.
    let slots = spell.modes.iter().flat_map(|set| &set.modes);
    let slots = slots.flat_map(|mode| mode.targets.iter().flatten());
    if (slots.chain(spell.targets.iter().flatten())).any(|slot| {
        matches!(&slot.selector, ObjectSelectorAST::Filter(f)
            if f.zones.as_ref().is_some_and(|zones| zones.contains(&Zone::Stack))
                && f.predicate.as_deref().is_some_and(casters_own))
    }) {
        return true;
    }
    if spell
        .modes
        .iter()
        .flat_map(|set| &set.modes)
        .flat_map(|mode| mode.targets.iter().flatten())
        .chain(
            spell
                .targets
                .iter()
                .flatten()
                .filter(|slot| stays || slot.if_cost.is_some()),
        )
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

// CR 608.2, 614.6. Derive the expected transition from the printed,
// mandatory self-replacement, independently of the replay being checked.
fn stack_to_library(ability: &AbilityAST) -> bool {
    use fineprint_dsl::{
        ability::{EventKind, EventSubject, FilterValue, ReplacementOp},
        expr::{ObjectSelectorAST, ReferenceAST, Zone},
    };
    let AbilityAST::Replacement(rule) = ability else {
        return false;
    };
    let [ReplacementOp::ModifyEvent { set }] = rule.replace_with.as_slice() else {
        return false;
    };
    rule.optional != Some(true)
        && rule
            .base
            .functions_in
            .as_ref()
            .is_some_and(|zones| zones.contains(&Zone::Stack))
        && rule.matcher.event == EventKind::ZoneChange
        && matches!(
            rule.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
        && rule.matcher.filters.as_ref().is_some_and(|f| {
            f.len() == 1 && matches!(f.get("to"), Some(FilterValue::Zone(Zone::Graveyard)))
        })
        && matches!(set.get("to"), Some(FilterValue::Zone(Zone::Library)))
        && matches!(set.get("revealAndShuffle"), Some(FilterValue::Bool(true)))
}

// CR 122.1b, 614.12. The deterministic scenario chooser takes the
// first legal modes in order. Predict those counters from the printed
// replacement, independently of the resulting game state.
fn entry_keywords(ability: &AbilityAST) -> Option<Vec<String>> {
    use fineprint_dsl::{
        ability::{EventKind, FilterValue, ReplacementOp},
        choice::ChoiceCandidates,
        expr::ValueExpressionAST,
    };
    let AbilityAST::Replacement(a) = ability else {
        return None;
    };
    let [
        ReplacementOp::Choose { choice, store },
        ReplacementOp::ModifyEvent { set },
    ] = a.replace_with.as_slice()
    else {
        return None;
    };
    if a.matcher.event != EventKind::Enters
        || !matches!(set.get("counterKindFrom"),Some(FilterValue::Name(key)) if key==store)
    {
        return None;
    }
    let Some(ChoiceCandidates::Enum(kinds)) = &choice.candidates else {
        return None;
    };
    let Some(ValueExpressionAST::Literal(n)) = choice.min else {
        return None;
    };
    Some(
        kinds
            .iter()
            .take(usize::try_from(n).ok()?)
            .filter_map(|name| fineprint_core::layers::keyword_counter_keyword(name))
            .map(fineprint_core::layers::keyword_id)
            .collect(),
    )
}

/// "Exile this card", alone or as the movement that further instructions follow.
fn exiles_itself(op: &fineprint_dsl::effect::Instruction) -> bool {
    use fineprint_dsl::{
        effect::Instruction,
        expr::{ObjectSelectorAST, ReferenceAST, Zone},
    };
    match op {
        Instruction::Move {
            objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef),
            to_zone: Zone::Exile,
            ..
        } => true,
        Instruction::FollowMove { body, .. } => body.iter().any(exiles_itself),
        _ => false,
    }
}

// The prepaid hand contains only the subject. If it goes back to hand
// immediately before a required discard, the spell itself must be discarded.
fn discards_returned_spell(ability: &AbilityAST) -> bool {
    use fineprint_dsl::{
        effect::Instruction,
        expr::{ObjectSelectorAST, PlayerSelectorAST, ReferenceAST, ValueExpressionAST, Zone},
    };
    matches!(ability,AbilityAST::Spell(s) if s.effect.windows(2).any(|pair| matches!(pair,[
        Instruction::Move{objects:ObjectSelectorAST::Ref(ReferenceAST::SelfRef),to_zone:Zone::Hand,..},
        Instruction::Discard{player:PlayerSelectorAST::Ref(ReferenceAST::Controller),count:ValueExpressionAST::Literal(1..),..}
    ])))
}

// CR 705.1. The prepaid scenario always calls heads. Follow the
// seeded sequence when a returned card depends on a flip. Stop at any
// operation that can itself consume randomness or change the call.
const SMOKE_SEED: u64 = 1;
fn coin_destination(ability: &AbilityAST, destination: fineprint_dsl::expr::Zone) -> bool {
    use fineprint_base::prng::Pcg64Dxsm;
    use fineprint_dsl::{
        effect::{Instruction, TrialAction},
        expr::{Cmp, ObjectSelectorAST, PredicateAST, ReferenceAST, ValueExpressionAST},
    };
    let AbilityAST::Spell(spell) = ability else {
        return false;
    };
    let mut rng = Pcg64Dxsm::from_u64_seed(SMOKE_SEED);
    for step in &spell.effect {
        match step {
            Instruction::CreateToken { .. }
            | Instruction::GainLife { .. }
            | Instruction::LoseLife { .. } => continue,
            Instruction::RandomTrial {
                action: TrialAction::FlipCoin,
                body,
                ..
            } => {
                let Some(flip) = rng.next_bounded(2) else {
                    return false;
                };
                let [
                    Instruction::If {
                        cond:
                            PredicateAST::Compare {
                                cmp: Cmp::Eq,
                                lhs,
                                rhs,
                            },
                        then,
                        otherwise,
                    },
                ] = body.as_slice()
                else {
                    return false;
                };
                let ValueExpressionAST::Memory(key) = &**lhs else {
                    return false;
                };
                let ValueExpressionAST::Literal(expected) = &**rhs else {
                    return false;
                };
                if key != "trial.result" {
                    return false;
                }
                let branch = if i64::from(flip == 0) == *expected {
                    then.as_slice()
                } else {
                    otherwise.as_deref().unwrap_or_default()
                };
                return branch.iter().any(|op|matches!(op,Instruction::Move{objects:ObjectSelectorAST::Ref(ReferenceAST::SelfRef),to_zone,..}if *to_zone==destination));
            }
            _ => return false,
        }
    }
    false
}

// The land trial starts with an empty battlefield and no other cards in
// hand. No other object can be sacrificed or discarded for a required
// self-entry payment. Predict the failed payment independently of replay.
fn unpaid_entry(ability: &AbilityAST) -> bool {
    use fineprint_dsl::{
        ability::{EventKind, EventSubject, FilterValue, ReplacementOp},
        expr::{ObjectSelectorAST, ReferenceAST},
    };
    let AbilityAST::Replacement(rule) = ability else {
        return false;
    };
    let [ReplacementOp::ModifyEvent { set }] = rule.replace_with.as_slice() else {
        return false;
    };
    rule.optional != Some(true)
        && rule.matcher.event == EventKind::Enters
        && matches!(
            rule.matcher.affected,
            EventSubject::Object(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        )
        && rule.matcher.filters.as_ref().is_none_or(|f| f.is_empty())
        && matches!(set.get("entryPayment"),Some(FilterValue::Name(action)) if matches!(action.as_str(),"SACRIFICE"|"DISCARD"))
        && matches!(set.get("paymentCount"),Some(FilterValue::Int(n)) if *n>0)
}

/// Whether the permanent makes cards outside the game as it enters.
fn makes_cards_on_entry(ability: &AbilityAST) -> bool {
    use fineprint_dsl::ability::EventKind;
    matches!(ability, AbilityAST::Replacement(rule) if rule.matcher.event == EventKind::Enters)
        && serde_json::to_string(ability).is_ok_and(|text| text.contains("\"native.digital\""))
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
    for key in fineprint_core::support::smoke::digital_dependencies(definition)? {
        if key == *id {
            continue;
        }
        let card = catalog
            .get(&key)
            .filter(|card| card.card_def_id == key)
            .ok_or_else(|| format!("missing draft dependency or conjured definition {key}"))?;
        card.verify_hash().map_err(|e| e.to_string())?;
        hashes.insert(key, card.definition_hash.clone());
        library.push(&card.card_def_id);
    }
    let mut battlefield = vec![];
    let mut result = vec!["subject"];
    let shares_graveyard = plan.destination == ZoneKind::Graveyard
        && (plan.helpers().iter().any(|h| h.owner == PlayerId::new(1))
            || plan.result.abilities.iter().any(may_fill_graveyard));
    let combat = plan.in_combat();
    for aux in plan.helpers() {
        let mut helper =
            json!({"id":aux.label,"card":aux.definition.card_def_id,"owner":seat(aux.owner)});
        if !aux.counters.is_empty() {
            helper["counters"] = json!(aux.counters);
        }
        if aux.tapped {
            helper["tapped"] = json!(true);
        }
        if aux.entered_this_turn {
            helper["controlledSinceTurn"] = json!(1);
        }
        if aux.face_down {
            helper["faceDown"] = json!(true);
        }
        if let Some(name) = &aux.attached_to {
            helper["attachedTo"] = json!(name);
        }
        if aux.controller != aux.owner {
            helper["controller"] = json!(seat(aux.controller));
        }
        battlefield.push(helper);
        hashes.insert(
            aux.definition.card_def_id.clone(),
            aux.definition.definition_hash.clone(),
        );
        if plan.destination == ZoneKind::Battlefield {
            result.push(&aux.label);
        }
    }
    // Registration observes the entrant before the first state-based actions. The
    // exported scenario also observes its subsequent move to the graveyard.
    let starves = !plan.placement
        && plan.destination == ZoneKind::Battlefield
        && battlefield.is_empty()
        && fate::enters_without_loyalty(definition);
    let shrinks = !plan.placement
        && plan.destination == ZoneKind::Battlefield
        && plan.result.card_types.contains("Creature")
        && plan
            .result
            .toughness
            .as_ref()
            .and_then(fineprint_core::layers::literal_of)
            .is_some_and(|n| n <= 0);
    let dies = starves || shrinks;
    use fineprint_dsl::{
        effect::Instruction,
        expr::{ObjectSelectorAST, ReferenceAST, Zone},
    };
    // The cards that the spell can find in a hand or library are the subject's own unless it
    // names others or can bring one there.
    let targets = |a: &AbilityAST| matches!(a, AbilityAST::Spell(s) if s.targets.is_some() || s.modes.is_some());
    let alone =
        library.len() == 2 && battlefield.is_empty() && !plan.result.abilities.iter().any(targets);
    let fate = (plan.destination == ZoneKind::Graveyard)
        .then(|| fate::own_destination(definition, &plan.result.abilities, alone))
        .flatten();
    // What else the spell puts into that graveyard is exiled as well.
    let buried_too =
        plan.result.abilities.iter().any(
            |a| matches!(a, AbilityAST::Spell(s) if s.effect.iter().any(fate::exiles_the_buried)),
        );
    let exiled = fate == Some(Zone::Exile)
        || plan.destination == ZoneKind::Graveyard
            && plan.result.abilities.iter().any(|a| match a {
                AbilityAST::Keyword(k) => matches!(k.keyword.as_str(), "REBOUND" | "PARADIGM"),
                AbilityAST::Spell(s) => {
                    coin_destination(a, Zone::Exile)
                        || s.effect.iter().any(|op| {
                            // CR 725.1b, 725.2b. Ending the turn or combat exiles
                            // everything on the stack, including this resolving spell.
                            ends_turn(op)
                // The trial casts on the caster's own turn.
                || matches!(op, Instruction::If { cond, then, .. }
                    if caster_turn(cond) && then.iter().any(ends_turn))
                || exiles_itself(op)
                        })
                }
                _ => false,
            });
    let returned = fate == Some(Zone::Hand) || plan.destination == ZoneKind::Graveyard && plan.result.abilities.iter().any(|ability| {
        coin_destination(ability,Zone::Hand) ||
        matches!(ability, AbilityAST::Spell(spell) if spell.effect.iter().any(|op| matches!(op,
            Instruction::Move { objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef), to_zone: Zone::Hand, .. }
        )))
    });
    // CR 608.2. An instruction moving the spell itself off the stack
    // takes precedence over its usual destination. Assert that exact
    // movement even when the rest of the library is shuffled or searched.
    let shuffled = fate == Some(Zone::Library) || plan.destination == ZoneKind::Graveyard && plan.result.abilities.iter().any(|ability| {
        (!exiled && !returned && stack_to_library(ability)) ||
        matches!(ability, AbilityAST::Spell(spell) if spell.effect.iter().any(|op| matches!(op,
            Instruction::Move { objects: ObjectSelectorAST::Ref(ReferenceAST::SelfRef), to_zone: Zone::Library, .. }
        )))
    });
    let observed = if dies {
        &definition.faces[0].abilities
    } else {
        &plan.result.abilities
    };
    let discarded = returned && plan.result.abilities.iter().any(discards_returned_spell);
    let mut abilities = observed
        .iter()
        .map(fate::ability_name)
        .collect::<BTreeSet<_>>();
    if !dies && !plan.placement && plan.destination == ZoneKind::Battlefield {
        abilities.extend(observed.iter().filter_map(entry_keywords).flatten());
        abilities.extend(observed.iter().flat_map(fate::counter_keywords));
        abilities.extend(observed.iter().flat_map(fate::form_abilities));
    }
    let step = |who: &str, action: &str| json!({"expect":{"chooser":who,"choiceType":"PRIORITY_ACTION"},"answer":{"type":action}});
    let mut script = if plan.land {
        vec![step("p1", "PLAY_LAND")]
    } else {
        vec![
            step("p1", "INITIATE_CAST"),
            step("p1", "PASS_PRIORITY"),
            step("p2", "PASS_PRIORITY"),
        ]
    };
    let tokens: Vec<_> = plan
        .helpers()
        .iter()
        .filter(|h| h.token)
        .map(|h| &h.label)
        .collect();
    // CR 310.9a, 310.12a. A battle that starts in play already has
    // a protector. Set it before the first state-based action check.
    let mut protectors = BTreeMap::new();
    for helper in plan.helpers() {
        let face = &helper.definition.faces[0];
        if face.card_types.iter().any(|kind| kind == "Battle") && !helper.face_down {
            let protector = if face.subtypes.iter().any(|kind| kind == "Siege") {
                if helper.controller == PlayerId::new(1) {
                    PlayerId::new(2)
                } else {
                    PlayerId::new(1)
                }
            } else {
                helper.controller
            };
            protectors.insert(&helper.label, seat(protector));
        }
    }
    if !tokens.is_empty() || !protectors.is_empty() {
        let mut setup = json!({"type":"SETUP"});
        if !tokens.is_empty() {
            setup["tokens"] = json!(tokens);
        }
        if !protectors.is_empty() {
            setup["protectors"] = json!(protectors);
        }
        script.insert(0, json!({"answer":setup}));
    }
    let unpaid =
        plan.land && battlefield.is_empty() && plan.result.abilities.iter().any(unpaid_entry);
    let destination = if discarded || unpaid {
        json!({"kind":"zone","zone":"graveyard","owner":"p1","contents":["subject"]})
    } else if returned {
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
        vec![change(
            "HAND",
            if unpaid { "GRAVEYARD" } else { "BATTLEFIELD" },
        )]
    } else {
        vec![
            change("HAND", "STACK"),
            change(
                "STACK",
                if shuffled {
                    "LIBRARY"
                } else if returned {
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
    if discarded {
        events.push(change("HAND", "GRAVEYARD"));
    }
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
        "prngSeed":SMOKE_SEED,"players":[{"id":"p1","life":20,"zones":{"hand":[{"id":"subject","card":id}],"library":[id,id]}},
                                {"id":"p2","life":20,"zones":{"hand":[id],"library":library}}],
        "battlefield":battlefield,"stack":[],
        "turn":{"number":1,"activePlayer":"p1","phase":"PRECOMBAT_MAIN","step":"MAIN"},
        "priority":"p1","script":script,"assertions":[destination,
            {"kind":"zone","zone":"stack","contents":[]},
            {"kind":"events","events":events},
            {"kind":"characteristics","object":"subject","expect":{"types":plan.result.card_types,"abilities":abilities}}
        ]
    });
    if plan.destination == ZoneKind::Battlefield && !plan.placement {
        // Match the permanent registration trial. Library and opposing
        // hand fixtures are inputs for resolving instants and sorceries.
        // They can otherwise change an entrant's characteristic-defining
        // ability between the preview and the replay (CR 604.3, 704.5f).
        doc["players"][0]["zones"]["library"] = json!([]);
        doc["players"][1]["zones"] = json!({});
        // CR 614.12. What it makes as it enters has to be known, like the cards that a spell makes.
        if plan.result.abilities.iter().any(makes_cards_on_entry) {
            let made = library.iter().filter(|card| **card != id);
            doc["players"][1]["zones"]["library"] = json!(made.collect::<Vec<_>>());
        }
    }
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
    if shuffled || (shares_graveyard && !exiled && !returned) {
        let zone = if shuffled { "library" } else { "graveyard" };
        doc["assertions"][0] = json!({"kind":"zone","zone":zone,"owner":"p1","order":"includes","contents":["subject"]});
    }
    if exiled
        && plan.result.abilities.iter().any(|a| {
            matches!(a, AbilityAST::Spell(spell) if spell.effect.iter().any(exiles_others))
                || buried_too && may_fill_graveyard(a)
        })
    {
        doc["assertions"][0]["order"] = json!("includes");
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

// CR 123.2, 123.7. A sheet is a supply of independent grants. Replay
// each on a fresh creature, as in the engine's smoke check. No sheet
// enters a deck and a failure of either grant fails the whole definition.
pub(crate) fn verify_with_catalog(
    definition: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    use fineprint_dsl::{expr::ValueExpressionAST, mana::ManaCostDSL};
    let Some(sheet) = &definition.sticker_sheet else {
        return run_with_catalog(definition, catalog).map(|_| ());
    };
    definition.verify_hash().map_err(|e| e.to_string())?;
    if !definition.valid_sticker_sheet() {
        return Err("invalid sticker sheet".into());
    }
    let (first, second) = definition.faces[0]
        .abilities
        .split_at(usize::from(sheet.ability_split));
    for (index, abilities) in [first, second].into_iter().enumerate() {
        let mut host = definition.clone();
        host.sticker_sheet = None;
        let face = &mut host.faces[0];
        face.card_types = vec!["Creature".into()];
        face.abilities = abilities.to_vec();
        face.power = Some(ValueExpressionAST::Literal(2));
        face.toughness = Some(ValueExpressionAST::Literal(2));
        face.mana_cost = Some(ManaCostDSL::parse("{0}").map_err(|e| e.to_string())?);
        run_with_catalog(&host.seal().map_err(|e| e.to_string())?, catalog)
            .map_err(|why| format!("sticker grant {}: {why}", index + 1))?;
    }
    Ok(())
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

/// CR 725.1b, 725.2b. Whether `op` ends the turn or the combat phase.
fn ends_turn(op: &fineprint_dsl::effect::Instruction) -> bool {
    matches!(op, fineprint_dsl::effect::Instruction::NativeEffect(native)
        if matches!(native.id.as_str(), "native.turn.end_turn" | "native.turn.end_combat"))
}

/// Whether `cond` is the parser's "it's your turn".
fn caster_turn(cond: &fineprint_dsl::expr::PredicateAST) -> bool {
    serde_json::to_value(cond).is_ok_and(|cond| {
        cond == serde_json::json!({"pred":"COMPARE","cmp":"EQ",
            "lhs":{"MEMORY":"turn.controllerActive"},"rhs":{"LITERAL":1}})
    })
}
