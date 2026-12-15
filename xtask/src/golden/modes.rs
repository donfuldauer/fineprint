// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-CORE-006, REQ-NFR-003, REQ-TEST-001. Record complete public games in
//! every client preset. Only the chooser's prompt goes to the responding bot.
use fineprint_bot::DemoBot;
use fineprint_core::{
    api::{GameOverReason, IRulesEngine, MatchConfig, PlayerAction, PlayerId, RulesEngine},
    choice::{ChoicePayload, ChoiceResponse as R},
    format::{ALL_PRESET_IDS, PRESET_IDS, preset},
};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

fn checked<T, E: std::fmt::Debug>(result: Result<T, E>) -> Result<T, String> {
    result.map_err(|e| format!("{e:?}"))
}

fn config(pack: &Value, id: &str) -> Result<MatchConfig, String> {
    let mut format = preset(id).ok_or_else(|| format!("unknown preset {id}"))?;
    if format.format_id != id {
        return Err(format!("preset {id} resolved to {}", format.format_id));
    }
    // The synthetic library uses no external list. Keep all other deck,
    // life, hand, command and team requirements as advertised.
    format.banlist_ref = None;
    let seats = if PRESET_IDS.contains(&id) {
        &pack["decks"]
    } else {
        &pack["byFormat"][id]
    };
    let decks = seats
        .as_array()
        .ok_or_else(|| format!("missing decks for {id}"))?
        .iter()
        .map(|s| checked(serde_json::from_value(s["deck"].clone())))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MatchConfig {
        format,
        decks,
        starting_player: None,
    })
}

#[derive(Default)]
struct Coverage {
    land: bool,
    cast: bool,
    targets: bool,
    attack: bool,
}

impl Coverage {
    fn observe(&mut self, r: &R) {
        match r {
            R::PlayLand { .. } => self.land = true,
            R::InitiateCast { .. } => self.cast = true,
            R::SelectTargets { targets } if targets.iter().any(|s| !s.is_empty()) => {
                self.targets = true
            }
            R::SubmitAttackers { attacks } if !attacks.is_empty() => self.attack = true,
            _ => {}
        }
    }
}

fn play(
    out: &Path,
    name: &str,
    config: MatchConfig,
    cards: &[CardDefinitionDSL],
    departure: Option<PlayerId>,
    coverage: &mut Coverage,
) -> Result<Value, String> {
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards.to_vec());
    if !report.rejected.is_empty() || report.accepted.len() != cards.len() {
        return Err(format!("registration failed: {:?}", report.rejected));
    }
    let seed = 42;
    let mut bot = DemoBot::new(!seed);
    let seats = config.decks.len();
    let spread = config.format.players.attack_multiple_players;
    let session = checked(engine.create_match(config, seed))?;
    let mut answered = BTreeSet::new();
    let mut departed = false;
    let mut rolled = BTreeSet::new();
    let mut survivors = BTreeSet::new();
    for turn in 0..16384 {
        let q = checked(engine.get_pending_choice(session))?.ok_or("missing choice")?;
        if let Some(player) = departure.filter(|_| !departed && answered.len() == seats) {
            let step = checked(engine.concede(session, player))?;
            if step.game_over.is_some() {
                return Err("premature end after one departure".into());
            }
            let save = checked(engine.serialize_state(session))?;
            let restored = checked(engine.deserialize_state(&save))?;
            if checked(engine.get_pending_choice(restored))? != step.pending
                || checked(engine.get_omniscient_state(restored))?.state_hash
                    != checked(engine.get_omniscient_state(session))?.state_hash
            {
                return Err("departure restore mismatch".into());
            }
            departed = true;
            continue;
        }
        // A planar roll is a special action. Exercise the first available
        // roll for each seat before resuming the ordinary client policy.
        let special = match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } if spread => {
                let attacks = attackers
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (id, legal))| {
                        legal.iter().cycle().nth(i).map(|target| (*id, *target))
                    })
                    .collect();
                Some(R::SubmitAttackers { attacks })
            }
            ChoicePayload::PriorityAction { actions, .. } if !rolled.contains(&q.chooser) => {
                actions
                    .iter()
                    .find(|a| matches!(a,R::SpecialAction{kind,..} if kind=="ROLL_PLANAR_DIE"))
                    .cloned()
            }
            _ => None,
        };
        if matches!(special, Some(R::SpecialAction { .. })) {
            rolled.insert(q.chooser);
        }
        let response = special
            .or_else(|| {
                (0..32)
                    .filter_map(|_| bot.answer(&q))
                    .find(|a| q.validate(a).is_ok())
            })
            .ok_or_else(|| format!("no response at decision {turn} for {:?}", q.choice_type))?;
        coverage.observe(&response);
        answered.insert(q.chooser);
        if departed {
            if Some(q.chooser) == departure {
                return Err("pending choice for departed player".into());
            }
            survivors.insert(q.chooser);
        }
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        let step = checked(engine.submit_action(session, q.chooser, action))?;
        if let Some(end) = step.game_over {
            if !matches!(
                end.reason,
                GameOverReason::StateBasedAction | GameOverReason::Draw
            ) || answered.len() != seats
                || (departure.is_some() && survivors.len() != seats - 1)
            {
                return Err(format!(
                    "incomplete table {answered:?}, survivors {survivors:?}, result {end:?}"
                ));
            }
            let log = checked(engine.export_replay_log(session))?;
            if log.actions.len() != turn + 1 {
                return Err("lost decisions".into());
            }
            let bytes = checked(log.encode())?;
            checked(fs::write(out.join(format!("{name}.fpreplay")), bytes))?;
            return Ok(
                json!({"name":name,"actions":log.actions.len(),"hash":log.final_state_hash(),"seats":seats,
            "losers":end.losers.iter().map(|p|p.get()).collect::<Vec<_>>(),"winners":end.winners.iter().map(|p|p.get()).collect::<Vec<_>>(),"reason":format!("{:?}",end.reason)}),
            );
        }
    }
    Err("decision budget exceeded".into())
}

pub(super) fn record(out: &Path) -> Result<(), String> {
    let (build, pack) = crate::demo_db::golden_pack()?;
    let dir = out.join("cards");
    checked(fs::create_dir_all(&dir))?;
    let haste = build
        .definitions
        .get("test.haste_2_1")
        .ok_or("missing haste template")?
        .faces[0]
        .abilities
        .clone();
    let mut cards = Vec::new();
    for (i, mut def) in build.definitions.into_values().enumerate() {
        // Keep variant text, decks and rule settings intact. Use free,
        // hasty attackers in this separate synthetic corpus to bound the
        // length of interactive replays on slower WASM runners. Keep the
        // commander's colored cost for identity and command-zone casting.
        let face = &mut def.faces[0];
        if face.abilities.is_empty() && face.power.is_some() {
            if def.card_def_id != "test.expedition_00" {
                face.mana_cost = Some(checked(fineprint_dsl::mana::ManaCostDSL::parse("{0}"))?);
            }
            face.abilities.clone_from(&haste);
            face.power = Some(checked(serde_json::from_value(json!({"LITERAL":50})))?);
            def = checked(def.seal())?;
        }
        checked(fs::write(
            dir.join(format!("{i}.json")),
            checked(serde_json::to_vec(&def))?,
        ))?;
        cards.push(def);
    }
    let mut cases = Vec::new();
    let mut coverage = Coverage::default();
    let mut names = BTreeSet::new();
    for &id in ALL_PRESET_IDS {
        if !names.insert(id) {
            return Err(format!("duplicate format {id}"));
        }
        let config = config(&pack, id)?;
        let departures = if id == "multiplayer" {
            config.decks.len()
        } else {
            0
        };
        for i in 0..=departures {
            let departure = (i != 0).then(|| PlayerId::new(i as u64));
            let name = if i == 0 {
                format!("play-{id}")
            } else {
                format!("leave-{i}")
            };
            eprintln!("Recording {name}");
            cases.push(
                play(out, &name, config.clone(), &cards, departure, &mut coverage)
                    .map_err(|e| format!("{name}: {e}"))?,
            );
        }
    }
    if !(coverage.land && coverage.cast && coverage.attack && coverage.targets) {
        return Err("missing land, cast, attack or target choices".into());
    }
    let manifest = json!({"cards":cards,"cases":cases,"modes":ALL_PRESET_IDS});
    checked(fs::write(
        out.join("manifest.json"),
        checked(serde_json::to_vec(&manifest))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_core_006_nfr_003_missing_pack_is_rejected() {
        assert!(config(&json!({"decks":[]}), "multiplayer").is_err());
        assert!(config(&json!({}), "unknown").is_err());
    }
}
