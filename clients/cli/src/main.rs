// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Local terminal host for the Fine Print Rust API (REQ-API-002).
// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]

use fineprint_base::ids::ObjectId;
use fineprint_bot::DemoBot;
use fineprint_core::{
    api::{
        ApiError, CardDatabaseArtifact, IRulesEngine, MatchConfig, MatchSessionId, PlayerAction,
        PlayerId, RedactedGameStateView, RulesEngine, UNSUPPORTED, Viewer,
    },
    choice::{ChoicePayload, ChoiceResponse, PendingChoiceRequest},
    format::{ALL_PRESET_IDS, preset},
    replay::ReplayLog,
    view::{HandEntryView, ObjectEntryView},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    fs,
    io::{self, IsTerminal, Write},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "fineprint-cli [--db FILE] [--decks FILE] [--seed UINT64] [--format ID] [--players N] [--human 1,2|all] [--save FILE] [--load FILE] [--list]";
const CLEAR: &str = "\x1b[2J\x1b[3J\x1b[H";

fn card(c: &ObjectEntryView) {
    let info = c.evaluated_characteristics.as_ref();
    let name = info
        .and_then(|e| e.name.as_deref())
        .or(c.card_def_id.as_deref())
        .unwrap_or("Face down");
    let cost = info.and_then(|e| e.mana_cost.as_deref()).unwrap_or("");
    let stats = info
        .and_then(|e| Some(format!(" {}/{}", e.power?, e.toughness?)))
        .unwrap_or_default();
    let tapped = if c.status.tapped { " tapped" } else { "" };
    println!(
        "  {}  {}  {:?} {}{}{}",
        c.object_id,
        c.controller_id,
        name,
        cost.escape_default(),
        stats,
        tapped
    );
}

fn board(v: &RedactedGameStateView) {
    let t = &v.turn_info;
    println!(
        "Turn {}  {}  {}  {}",
        t.turn_number,
        t.active_player_id.as_deref().unwrap_or(""),
        t.phase.as_deref().unwrap_or(""),
        t.step.as_deref().unwrap_or("")
    );
    for p in &v.players {
        println!(
            "{}   life {}   hand {}   library {}   mana {:?}",
            p.player_id, p.life, p.hand_count, p.library_count, p.mana_pool
        );
    }
    for (label, zone) in [
        ("Battlefield", &v.zones.battlefield),
        ("Stack", &v.zones.stack),
        ("Command", &v.zones.command),
    ] {
        println!("{label} ({})", zone.len());
        zone.iter().for_each(card);
    }
    if let Some(id) = &v.viewer_id {
        println!("{id} • Your hand");
        for entry in v.zones.hands.get(id).into_iter().flatten() {
            if let HandEntryView::Visible(c) = entry {
                card(c)
            }
        }
    }
}

fn read(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err("input closed".into());
    }
    Ok(line.trim().into())
}

fn options(q: &PendingChoiceRequest) -> Vec<ChoiceResponse> {
    let mut menu = vec![q.default_on_timeout.clone()];
    match &q.payload {
        ChoicePayload::PriorityAction { actions, .. } => menu.extend(
            actions
                .iter()
                .filter(|a| **a != q.default_on_timeout)
                .cloned(),
        ),
        ChoicePayload::MulliganDecision { .. } => menu.push(ChoiceResponse::TakeMulligan),
        ChoicePayload::ChooseOptionalTrigger { .. } => {
            let other = if menu[0] == ChoiceResponse::Yes {
                ChoiceResponse::No
            } else {
                ChoiceResponse::Yes
            };
            if q.validate(&other).is_ok() {
                menu.push(other)
            }
        }
        _ => {}
    }
    menu
}

fn answer(input: &str, menu: &[ChoiceResponse]) -> Result<ChoiceResponse> {
    if input.is_empty() {
        return Ok(menu[0].clone());
    }
    if let Ok(n) = input.parse::<usize>() {
        return menu.get(n).cloned().ok_or_else(|| "unknown option".into());
    }
    Ok(serde_json::from_str(input)?)
}

fn human(engine: &mut RulesEngine, s: MatchSessionId, q: &PendingChoiceRequest) -> Result<()> {
    let p = q.chooser;
    let viewer = Viewer::Player(p);
    let v = engine.get_player_view(s, viewer)?;
    board(&v);
    let menu = options(q);
    println!(
        "{:?} ({}–{})\n{:?}\n{:?}",
        q.choice_type, q.min, q.max, q.payload, q.options
    );
    for (i, response) in menu.iter().enumerate() {
        println!("[{i}] {}", serde_json::to_string(response)?)
    }
    loop {
        let input = read(
            "Number, Enter for default, JSON, inspect ID, explain-legality ANSWER, view or concede > ",
        )?;
        if input == "concede" {
            engine.concede(s, p)?;
            return Ok(());
        }
        if input == "view" {
            println!("{}", serde_json::to_string_pretty(&v)?);
            continue;
        }
        if let Some(id) = input.strip_prefix("inspect ") {
            if let Ok(n) = id.trim_start_matches("OBJ_").parse() {
                println!(
                    "Inspection: {:?}",
                    engine.inspect_object(s, ObjectId::new(n), viewer)?
                );
            } else {
                println!("Use inspect OBJ_1 or inspect 1")
            }
            continue;
        }
        let explain = input.strip_prefix("explain-legality ");
        let response = match answer(explain.unwrap_or(&input), &menu) {
            Ok(r) => r,
            Err(e) => {
                println!("Invalid answer: {e}");
                continue;
            }
        };
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        if explain.is_some() {
            println!("Legality: {:?}", engine.explain_legality(s, p, &action)?);
            continue;
        }
        match engine.submit_action(s, p, action) {
            Ok(_) => return Ok(()),
            Err(ApiError::IllegalResponse(reason)) => println!("Rejected: {reason:?}"),
            Err(e) => return Err(e.into()),
        }
    }
}

fn seats(input: &str, players: &[PlayerId]) -> Result<BTreeSet<PlayerId>> {
    if input == "all" {
        return Ok(players.iter().copied().collect());
    }
    if input.is_empty() {
        return Ok(BTreeSet::new());
    }
    input
        .split(',')
        .map(|item| {
            let n = item
                .parse::<usize>()?
                .checked_sub(1)
                .ok_or("seats start at 1")?;
            players
                .get(n)
                .copied()
                .ok_or_else(|| "seat out of range".into())
        })
        .collect()
}

fn play(engine: &mut RulesEngine, s: MatchSessionId, seed: u64, selected: &str) -> Result<()> {
    let players = engine.players(s)?;
    let humans = seats(selected, &players)?;
    let shared = humans.len() > 1;
    if shared && !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err("Pass-and-play requires an interactive terminal".into());
    }
    let mut viewer = None;
    let mut bot = DemoBot::new(!seed);
    for _ in 0..100_000 {
        for event in engine.get_domain_events(s, Viewer::Spectator)? {
            println!("Event {}", serde_json::to_string(&event)?)
        }
        if let Some(end) = engine.game_over(s)? {
            if shared {
                print!("{CLEAR}")
            }
            println!(
                "Result {end:?}\nHash {}",
                engine.get_player_view(s, Viewer::Spectator)?.state_hash
            );
            return Ok(());
        }
        let q = engine.get_pending_choice(s)?.ok_or("match stalled")?;
        if shared && viewer.is_some() && viewer != Some(q.chooser) {
            print!("{CLEAR}");
            io::stdout().flush()?;
            viewer = None;
        }
        if humans.contains(&q.chooser) {
            if shared && viewer != Some(q.chooser) {
                let seat = players
                    .iter()
                    .position(|&id| id == q.chooser)
                    .ok_or("missing seat")?
                    + 1;
                read(&format!(
                    "{CLEAR}Pass to seat {seat}. Press Enter when ready > "
                ))?;
                viewer = Some(q.chooser)
            }
            human(engine, s, &q)?;
            continue;
        }
        let mut attempts = 0;
        loop {
            let response = bot.retry(&q, attempts).ok_or("no legal answer")?;
            attempts += 1;
            let action = PlayerAction::Respond {
                request_id: q.request_id,
                response,
            };
            match engine.submit_action(s, q.chooser, action) {
                Ok(_) => break,
                Err(ApiError::IllegalResponse(m))
                    if !m.starts_with(UNSUPPORTED) && attempts < 512 =>
                {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    Err("match exceeded 100000 decisions".into())
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut values = BTreeMap::new();
    while let Some(key) = args.next() {
        match key.as_str() {
            "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--list" => {
                for id in ALL_PRESET_IDS {
                    if preset(id).is_some() {
                        println!("{id}");
                    }
                }
                return Ok(());
            }
            "--db" | "--decks" | "--seed" | "--format" | "--players" | "--human" | "--save"
            | "--load" => {
                if values.insert(key, args.next().ok_or(USAGE)?).is_some() {
                    return Err(USAGE.into());
                }
            }
            _ => return Err(USAGE.into()),
        }
    }
    let arg = |key: &str| values.get(key).map(String::as_str);
    let mut engine = RulesEngine::new();
    let db = CardDatabaseArtifact::from_bytes(&fs::read(
        arg("--db").unwrap_or("target/demo/demo.fpdb"),
    )?)?;
    let cards = db.cards().to_vec();
    let report = engine.register_card_database(db);
    if !report.rejected.is_empty() {
        return Err(format!("database rejected: {:?}", report.rejected).into());
    }
    let (session, seed) = if let Some(path) = arg("--load") {
        let log = ReplayLog::decode(&fs::read(path)?)?;
        let loaded = engine.load_replay_log(&log, &cards, None)?;
        (
            loaded
                .session
                .ok_or_else(|| format!("replay drift: {:?}", loaded.drift))?,
            log.seed,
        )
    } else {
        let seed = arg("--seed").unwrap_or("42").parse()?;
        let pack: Value = serde_json::from_slice(&fs::read(
            arg("--decks").unwrap_or("target/demo/decks.json"),
        )?)?;
        let mode = arg("--format")
            .or(pack["formatId"].as_str())
            .ok_or("missing format")?;
        let mut format = preset(mode).ok_or("unknown format (see --list)")?;
        // The local demo uses no external tournament ban list.
        format.banlist_ref = None;
        let lists = pack["byFormat"]
            .get(mode)
            .unwrap_or(&pack["decks"])
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or("missing decks")?;
        let count = arg("--players")
            .map(str::parse::<usize>)
            .transpose()?
            .unwrap_or(lists.len());
        if !(format.players.min as usize..=format.players.max as usize).contains(&count) {
            return Err("invalid player count for format".into());
        }
        let decks = lists
            .iter()
            .cycle()
            .take(count)
            .map(|d| serde_json::from_value(d["deck"].clone()))
            .collect::<serde_json::Result<_>>()?;
        (
            engine.create_match(
                MatchConfig {
                    format,
                    decks,
                    starting_player: None,
                },
                seed,
            )?,
            seed,
        )
    };
    play(&mut engine, session, seed, arg("--human").unwrap_or(""))?;
    if let Some(path) = arg("--save") {
        fs::write(path, engine.export_replay_log(session)?.encode()?)?
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_net_003_response_formats() {
        let menu = [ChoiceResponse::PassPriority, ChoiceResponse::TakeMulligan];
        assert_eq!(answer("", &menu).unwrap(), menu[0]);
        assert_eq!(answer("1", &menu).unwrap(), menu[1]);
        assert_eq!(answer("\"yes\"", &menu).unwrap(), ChoiceResponse::Yes);
        assert!(answer("2", &menu).is_err());
        assert!(answer("oops", &menu).is_err());
    }
    #[test]
    fn req_net_003_untrusted_answer_bytes() {
        let mut state = 42_u32;
        let menu = [ChoiceResponse::PassPriority];
        for len in 0..512 {
            let bytes: Vec<_> = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    state.to_be_bytes()[0]
                })
                .collect();
            if let Ok(response) = answer(&String::from_utf8_lossy(&bytes), &menu) {
                assert_eq!(
                    answer(&serde_json::to_string(&response).unwrap(), &menu).unwrap(),
                    response
                );
            }
        }
    }
    #[test]
    fn req_net_002_route_only_selected_seats() {
        let players = [PlayerId::new(33), PlayerId::new(11)];
        assert_eq!(seats("all", &players).unwrap().len(), 2);
        assert_eq!(seats("2", &players).unwrap(), BTreeSet::from([players[1]]));
        assert!(seats("0", &players).is_err());
        assert!(seats("3", &players).is_err());
    }
}
