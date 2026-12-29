// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Resolves every activated and every triggered ability of a definition once (REQ-ING-008,
//! REQ-ING-010a; CR 602.2, 603.3). The trial of a card casts it and resolves only the spell, so
//! without this an ability that can never resolve would register without a fault, on a land above all.
//!
//! The targets, modes and effect of the ability become the script of a synthetic spell, which gets
//! its targets and helpers as any spell of the smoke test does. Before it resolves, it becomes an
//! ability of a synthetic object with the characteristics of the card, in a zone where the ability
//! functions. So the costs are paid, and the event and the conditions of a trigger are taken for
//! granted.
//!
//! Only a definition error is a fault. An ability for which the trial finds no legal target, or that
//! needs something that only play knows ([`stands_alone`]), isn't judged here.
use super::{Plan, check_face_with, placement, plan_face, target};
use crate::zones::ZoneKind;
use fineprint_dsl::ability::{AbilityBase, ModeSetAST, SpellAbilityAST, TargetSlotAST};
use fineprint_dsl::card::{AbilityAST, CardDefinitionDSL};
use fineprint_dsl::effect::Instruction;
use fineprint_dsl::expr::Zone;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The object that has the ability.
pub(super) struct Source {
    pub(super) definition: CardDefinitionDSL,
    pub(super) zone: ZoneKind,
}

/// The parts of an activated or triggered ability that its resolution uses.
struct Script<'a> {
    base: &'a AbilityBase,
    targets: &'a Option<Vec<TargetSlotAST>>,
    modes: &'a Option<ModeSetAST>,
    effect: &'a Vec<Instruction>,
}

impl<'a> Script<'a> {
    fn of(a: &'a AbilityAST) -> Option<Self> {
        let (base, targets, modes, effect) = match a {
            AbilityAST::Activated(a) => (&a.base, &a.targets, &a.modes, &a.effect),
            AbilityAST::Triggered(a) => (&a.base, &a.targets, &a.modes, &a.effect),
            _ => return None,
        };
        // CR 605.3b, 605.4a. A mana ability doesn't use the stack and has its own check.
        (base.is_mana_ability != Some(true)).then_some(Script {
            base,
            targets,
            modes,
            effect,
        })
    }

    /// The same as a spell ability without what belongs to costs and to the announcement of a trigger.
    fn spell(&self) -> SpellAbilityAST {
        let mut modes = self.modes.clone();
        if let Some(set) = &mut modes {
            set.once_per = None;
            for mode in &mut set.modes {
                mode.cost = None;
            }
        }
        SpellAbilityAST {
            base: AbilityBase::new(self.base.ability_id.clone()),
            targets: self.targets.clone(),
            modes,
            effect: self.effect.clone(),
        }
    }

    /// Where the trial puts the object of the ability, if the ability can resolve from there.
    fn zone(&self, d: &CardDefinitionDSL) -> Option<ZoneKind> {
        let first = self.base.functions_in.as_ref().and_then(|z| z.first());
        let zone = match first {
            None => placement(d).unwrap_or(ZoneKind::Battlefield),
            Some(Zone::Battlefield) => ZoneKind::Battlefield,
            Some(Zone::Graveyard) => ZoneKind::Graveyard,
            Some(Zone::Hand) => ZoneKind::Hand,
            Some(Zone::Library) => ZoneKind::Library,
            Some(Zone::Exile) => ZoneKind::Exile,
            Some(Zone::Command) => ZoneKind::Command,
            Some(Zone::Stack | Zone::Ante | Zone::OutsideGame) => return None,
        };
        // CR 304.4, 307.4.
        let spell = d.faces.first().is_some_and(|f| {
            f.card_types
                .iter()
                .any(|t| t == "Instant" || t == "Sorcery")
        });
        (zone != ZoneKind::Battlefield || !spell).then_some(zone)
    }
}

/// Whether the trial knows everything that `script` names. It has no event, no payment, no link, no
/// attached object, no chosen X and no value from the match, so a part that reads one of them would
/// fail only here. Natives read such values by their own rules.
fn stands_alone(script: &Value) -> bool {
    const KNOWN: [&str; 8] = [
        "SELF",
        "CONTROLLER",
        "OWNER",
        "ACTIVE_PLAYER",
        "EACH_OPPONENT",
        "TARGET",
        "CONTROLLER_OF",
        "OWNER_OF",
    ];
    let mut read = BTreeSet::new();
    let mut bound = BTreeSet::new();
    let mut todo = vec![script];
    while let Some(v) = todo.pop() {
        match v {
            Value::Object(map) => {
                for (key, v) in map {
                    match (key.as_str(), v) {
                        ("MEMORY", _) => return false,
                        ("ref", Value::String(name)) if !KNOWN.contains(&name.as_str()) => {
                            return false;
                        }
                        ("op", Value::String(name)) if name == "NATIVE_EFFECT" => return false,
                        ("var" | "chosen", Value::String(name)) => {
                            read.insert(name);
                        }
                        (_, Value::String(name)) if name == "X" => return false,
                        (_, Value::String(name)) => {
                            bound.insert(name);
                        }
                        _ => todo.push(v),
                    }
                }
            }
            Value::Array(items) => todo.extend(items),
            Value::String(name) if name == "X" => return false,
            _ => {}
        }
    }
    read.is_subset(&bound)
}

/// The trial of one ability: the spell that has its script, and its object.
fn trial_of(
    d: &CardDefinitionDSL,
    face: usize,
    script: &Script<'_>,
) -> Option<(Plan, CardDefinitionDSL, Source)> {
    let zone = script.zone(d)?;
    let spell = AbilityAST::Spell(script.spell());
    if !stands_alone(&serde_json::to_value(&spell).ok()?) {
        return None;
    }
    // The other abilities have trials of their own.
    let mut bare = d.clone();
    for f in &mut bare.faces {
        f.abilities.clear();
    }
    let mut card = target(&bare, "Sorcery").ok()?;
    card.card_def_id.push_str("-ability");
    let front = card.faces.first_mut()?;
    front.mana_cost = Some(ManaCostDSL::parse("{0}").ok()?);
    // A selector or a value of the ability can name a word of its text.
    front.text = d.faces.get(face)?.text.clone();
    front.abilities.push(spell);
    let card = card.seal().ok()?;
    let plan = plan_face(&card, 0).ok()?;
    let definition = bare.seal().ok()?;
    Some((plan, card, Source { definition, zone }))
}

/// REQ-ING-008, REQ-ING-010a. The first activated or triggered ability of `d`, on any face, whose
/// definition play can't carry out when it resolves.
pub(super) fn check(
    d: &CardDefinitionDSL,
    catalog: &BTreeMap<String, CardDefinitionDSL>,
) -> Result<(), String> {
    for (face, f) in d.faces.iter().enumerate() {
        for a in &f.abilities {
            // CR 702.178a, 702.186b. The trial takes the condition of the grant for granted.
            let granted = match a {
                AbilityAST::Keyword(k) => {
                    let params = serde_json::to_value(&k.params).unwrap_or_default();
                    crate::api::conditional_ability(&k.keyword, Some(&params))
                }
                _ => None,
            };
            let Some(script) = Script::of(granted.as_ref().unwrap_or(a)) else {
                continue;
            };
            let Some((mut plan, card, source)) = trial_of(d, face, &script) else {
                continue;
            };
            // A trial that can't be set up says nothing about the ability.
            let fault = check_face_with(&card, 0, &mut plan, false, catalog, Some(&source));
            if let Ok(Some(why)) = fault {
                let id = &a.base().ability_id;
                return Err(format!("{id}: {} ability {id}: {why}", a.kind()));
            }
        }
    }
    Ok(())
}
