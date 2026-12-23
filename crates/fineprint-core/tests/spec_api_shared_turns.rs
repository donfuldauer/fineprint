// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TURN-002, REQ-TURN-003 (CR 805). Shared team turns through the public API, seats (1, 2)
//! against (3, 4). Seats 1 and 3 are primary.

#[path = "spec_api_support.rs"]
mod support;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse};
use fineprint_dsl::card::CardDefinitionDSL;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use support::*;

fn card(id: &str, ty: &str, abilities: Value) -> CardDefinitionDSL {
    let mut card = def(GREEN_2_2);
    card.card_def_id = id.into();
    let f = &mut card.faces[0];
    f.name = id.into();
    f.card_types = vec![ty.into()];
    if ty != "Creature" {
        f.power = None;
        f.toughness = None;
        f.subtypes = vec![];
    }
    f.mana_cost = Some(ManaCostDSL::parse("{0}").expect("cost"));
    f.abilities = serde_json::from_value(abilities).expect("abilities");
    card.seal().expect("seal")
}
fn sorcery(id: &str, effect: Value) -> CardDefinitionDSL {
    card(
        id,
        "Sorcery",
        json!([{"kind":"SPELL","abilityId":"s","effect":effect}]),
    )
}
fn native(id: &str, effect: &str, params: Value) -> CardDefinitionDSL {
    sorcery(
        id,
        json!([{"op":"NATIVE_EFFECT","id":format!("native.turn.{effect}"),"version":1,"params":params}]),
    )
}
fn nothing() -> CardDefinitionDSL {
    sorcery(
        "test.null",
        json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":1}}]),
    )
}

/// The synthetic initiative dungeon, never part of a deck.
fn dungeon() -> CardDefinitionDSL {
    let mut d = card(
        "test.vault",
        "Dungeon",
        json!([
        {"kind":"KEYWORD","abilityId":"layout","keyword":"DUNGEON_LAYOUT","params":{"rooms":[
          {"id":"hall","exits":["mid"]},{"id":"mid","exits":["vault"]},{"id":"vault","exits":[]}]}},
        {"kind":"TRIGGERED","abilityId":"hall","trigger":{"mode":"EVENT","event":{"kind":"VENTURE"}},
         "effect":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":{"LITERAL":2}}]}]),
    );
    d.layout = fineprint_dsl::card::LayoutBehavior::Dungeon;
    d.faces[0].subtypes = vec!["Undercity".into()];
    d.faces[0].mana_cost = None;
    d.seal().expect("seal")
}

struct Snap {
    chooser: PlayerId,
    turn: u64,
    phase: String,
    step: String,
    stack: usize,
    state: Value,
}

/// Casts the (seat, card, mode) script, each on an empty stack as soon as the seat can, and
/// returns the omniscient state at every decision until turn `until` reaches its main phase.
/// A mode `NORMAL@3` waits for turn 3.
fn play(cards: Vec<CardDefinitionDSL>, script: &[(u64, &str, &str)], until: u64) -> Vec<Snap> {
    play_in(cards, script, until, true)
}
fn play_in(
    mut cards: Vec<CardDefinitionDSL>,
    script: &[(u64, &str, &str)],
    until: u64,
    teams: bool,
) -> Vec<Snap> {
    if !cards.iter().any(|c| c.card_def_id == "test.null") {
        cards.push(nothing());
    }
    let mut config = cfg();
    let mut f = fineprint_core::format::preset("paired-teams").expect("preset");
    f.deck = config.format.deck.clone();
    f.timeout_policy = config.format.timeout_policy;
    if teams {
        config.format = f;
    }
    let n = u32::try_from(cards.len()).unwrap();
    config.format.deck.max_copies = 90;
    config.format.deck.max_main = None;
    config.starting_player = Some(PlayerId::new(1));
    let list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 14)).collect();
    config.decks = vec![deck(&list); if teams { 4 } else { 2 }];
    config.format.starting_hand_size = n * 14 - 12;
    let mut engine = RulesEngine::new();
    cards.push(dungeon());
    let report = engine.register_card_definitions(cards);
    assert!(report.rejected.is_empty(), "{report:?}");
    let s = start(&mut engine, config, 78);
    let (mut done, mut out) = (0, vec![]);
    for _ in 0..900 {
        let Some(req) = pending(&engine, s) else {
            panic!("game over");
        };
        let state = json!(engine.get_omniscient_state(s).expect("state"));
        let t = &state["turnInfo"];
        let snap = Snap {
            chooser: req.chooser,
            turn: t["turnNumber"].as_u64().unwrap(),
            phase: t["phase"].as_str().unwrap_or("").into(),
            step: t["step"].as_str().unwrap_or("").into(),
            stack: state["zones"]["stack"].as_array().unwrap().len(),
            state: state.clone(),
        };
        let (empty, end) = (
            snap.stack == 0,
            snap.turn == until && snap.phase == "PRECOMBAT_MAIN",
        );
        let turn = snap.turn;
        out.push(snap);
        if end {
            assert_eq!(done, script.len(), "script incomplete");
            return out;
        }
        let mut answer = scripted_answer(&req);
        if req.validate(&ChoiceResponse::Yes).is_ok() {
            answer = ChoiceResponse::Yes;
        }
        if let ChoiceResponse::ConfigureCosts { alternative, .. } = &mut answer
            && script.iter().any(|s| s.2 == "IMPENDING")
        {
            *alternative = Some(0);
        }
        if empty
            && let ChoicePayload::PriorityAction { actions, .. } = &req.payload
            && let Some((seat, name, mode)) = script.get(done)
            && let (mode, from) = mode.split_once('@').unwrap_or((*mode, "1"))
            && turn >= from.parse::<u64>().unwrap()
            && req.chooser == PlayerId::new(*seat)
            && let Some(a) = actions.iter().find(|a| {
                matches!(a, ChoiceResponse::InitiateCast { cast_mode, .. } if cast_mode == mode)
                    && {
                        let text = format!("{a:?}");
                        let id: String = text
                            .split("ObjectId(")
                            .nth(1)
                            .unwrap()
                            .chars()
                            .take_while(char::is_ascii_digit)
                            .collect();
                        is_card(&state, &id, name)
                    }
            })
        {
            answer = a.clone();
            done += 1;
        }
        respond(&mut engine, s, req.chooser, req.request_id, answer)
            .unwrap_or_else(|e| panic!("{req:?}: {e:?}"));
    }
    panic!("turn {until} not reached, script at {done}");
}
fn is_card(v: &Value, id: &str, name: &str) -> bool {
    match v {
        Value::Object(m) => {
            let digits: String = m
                .get("objectId")
                .map(Value::to_string)
                .unwrap_or_default()
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            digits == id && m.get("cardDefId").is_some_and(|c| c == name)
                || m.values().any(|v| is_card(v, id, name))
        }
        Value::Array(a) => a.iter().any(|v| is_card(v, id, name)),
        _ => false,
    }
}
fn permanent<'a>(s: &'a Snap, name: &str) -> &'a Value {
    s.state["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["cardDefId"] == name)
        .unwrap_or_else(|| panic!("absent: {}", s.state["zones"]))
}

// ---- Impending (CR 702.176a) ----
fn soon() -> CardDefinitionDSL {
    card(
        "test.soon",
        "Creature",
        json!([{"kind":"KEYWORD","abilityId":"k",
        "keyword":"IMPENDING","params":{"n":4,"cost":[{"cost":"PAY_MANA","mana":"{0}"}]}}]),
    )
}
fn time_left(snaps: &[Snap]) -> &Value {
    &permanent(snaps.last().unwrap(), "test.soon")["counters"]["time"]
}
/// REQ-DSL-014, CR 702.176a, 603.2b: one end step removes one counter, not two.
#[test]
fn an_end_step_removes_one_impending_counter() {
    let snaps = play_in(vec![soon()], &[(1, "test.soon", "IMPENDING")], 2, false);
    let stacked = snaps
        .iter()
        .filter(|s| s.turn == 1 && s.step == "END")
        .map(|s| s.stack)
        .max();
    assert_eq!(stacked, Some(1));
    assert_eq!(time_left(&snaps), 3);
}
/// REQ-DSL-014, REQ-TURN-002, CR 702.176a, 805.4: also for either member of a team.
#[test]
fn a_team_end_step_removes_one_impending_counter() {
    for seat in [1, 2] {
        let snaps = play(vec![soon()], &[(seat, "test.soon", "IMPENDING")], 2);
        assert_eq!(time_left(&snaps), 3, "seat {seat}");
    }
}

// ---- Beginning-of-step abilities (CR 726.2, 727.2, 702.30a, 805.4d) ----
fn library(s: &Snap, seat: usize) -> u64 {
    s.state["players"][seat - 1]["libraryCount"]
        .as_u64()
        .unwrap()
}
fn upkeep_stack(snaps: &[Snap], turn: u64) -> usize {
    snaps
        .iter()
        .filter(|s| s.turn == turn && s.step == "UPKEEP")
        .map(|s| s.stack)
        .max()
        .unwrap()
}
/// REQ-SUB-003, REQ-TURN-002, CR 726.2, 805.4: the monarch draws in the team's end step.
#[test]
fn either_teammate_draws_as_the_monarch() {
    let c = sorcery(
        "test.crown",
        json!([{"op":"SET_DESIGNATION","kind":"monarch","value":true}]),
    );
    for seat in [1, 2] {
        let snaps = play(vec![c.clone()], &[(seat, "test.crown", "NORMAL")], 2);
        let i = usize::try_from(seat).unwrap();
        assert_eq!(
            library(&snaps[0], i) - library(snaps.last().unwrap(), i),
            1,
            "seat {seat}"
        );
    }
}
/// REQ-SUB-003, REQ-TURN-002, CR 727.2, 805.4: the upkeep venture.
#[test]
fn either_teammate_ventures_with_the_initiative() {
    let c = sorcery(
        "test.init",
        json!([{"op":"SET_DESIGNATION","kind":"initiative","value":true}]),
    );
    for seat in [1, 2] {
        let snaps = play(vec![c.clone()], &[(seat, "test.init", "NORMAL")], 3);
        assert_eq!(upkeep_stack(&snaps, 3), 1, "seat {seat}");
    }
}
fn clock(whose: Value, player: &str) -> CardDefinitionDSL {
    card(
        "test.clock",
        "Artifact",
        json!([{"kind":"TRIGGERED","abilityId":"t",
        "trigger":{"mode":"PHASE_STEP","step":"UPKEEP","whose":whose},
        "effect":[{"op":"LOSE_LIFE","player":{"ref":player},"amount":{"LITERAL":1}}]}]),
    )
}
/// REQ-EVENT-002, REQ-TURN-002, CR 805.4: "your upkeep" is the team's upkeep.
#[test]
fn a_teammates_own_upkeep_ability_triggers() {
    let c = clock(json!({"ref":"CONTROLLER"}), "CONTROLLER");
    for seat in [1, 2] {
        let snaps = play(vec![c.clone()], &[(seat, "test.clock", "NORMAL")], 3);
        assert_eq!(
            (upkeep_stack(&snaps, 2), upkeep_stack(&snaps, 3)),
            (0, 1),
            "seat {seat}"
        );
    }
}
/// REQ-EVENT-002, REQ-TURN-002, CR 805.4d: "each player's upkeep" triggers once per member
/// only if the ability refers to "that player".
#[test]
fn each_players_upkeep_counts_members_only_for_that_player() {
    for (player, n) in [("CONTROLLER", 1), ("THAT_PLAYER", 2)] {
        let c = clock(json!({"players":"ALL_PLAYERS"}), player);
        let snaps = play(vec![c], &[(1, "test.clock", "NORMAL")], 2);
        assert_eq!(upkeep_stack(&snaps, 2), n, "{player}");
        let life = |s: &Snap| s.state["players"][2]["life"].as_i64().unwrap();
        let lost = life(&snaps[0]) - life(snaps.last().unwrap());
        assert_eq!(lost, if n == 2 { 2 } else { 0 }, "{player}");
    }
}
/// The life (seat 1, seat 2) lost in a two-player game when turn 4 reaches its main phase, for
/// an upkeep ability of seat 1 that makes "that player" lose 1 life. Upkeeps 2, 3 and 4 pass.
fn upkeep_losses(whose: Value) -> (i64, i64) {
    let c = clock(whose, "THAT_PLAYER");
    let snaps = play_in(vec![c], &[(1, "test.clock", "NORMAL")], 4, false);
    let lost = |i: usize| {
        let life = |s: &Snap| s.state["players"][i]["life"].as_i64().unwrap();
        life(&snaps[0]) - life(snaps.last().unwrap())
    };
    (lost(0), lost(1))
}
/// REQ-EVENT-002, REQ-DSL-003, CR 603.2b: "that player" is the player whose upkeep it is.
#[test]
fn each_players_upkeep_names_that_player_in_a_two_player_game() {
    assert_eq!(upkeep_losses(json!({"players":"ALL_PLAYERS"})), (1, 2));
}
/// REQ-EVENT-002, REQ-DSL-003, CR 603.2b: only the opponent's upkeeps.
#[test]
fn each_opponents_upkeep_names_that_player_in_a_two_player_game() {
    assert_eq!(upkeep_losses(json!({"ref":"EACH_OPPONENT"})), (0, 2));
}
fn echo() -> CardDefinitionDSL {
    card(
        "test.echo",
        "Creature",
        json!([{"kind":"KEYWORD","abilityId":"k",
        "keyword":"ECHO","params":{"cost":{"cost":"PAY_LIFE","amount":{"LITERAL":1}}}}]),
    )
}
/// REQ-DSL-014, REQ-TURN-002, CR 702.30a, 805.4: echo is asked for at the first upkeep only.
#[test]
fn a_teammates_echo_is_asked_for_once() {
    for seat in [1, 2] {
        let snaps = play(vec![echo()], &[(seat, "test.echo", "NORMAL")], 5);
        assert_eq!(
            (upkeep_stack(&snaps, 3), upkeep_stack(&snaps, 5)),
            (1, 0),
            "seat {seat}"
        );
    }
}
/// REQ-DSL-014, REQ-TURN-003, CR 702.30a: nor at the upkeep of a later extra turn.
#[test]
fn a_teammates_echo_is_not_asked_for_in_an_extra_turn() {
    let extra = native("test.time", "extra_turn", json!({}));
    for seat in [1, 2] {
        let script = [
            (seat, "test.echo", "NORMAL"),
            (seat, "test.time", "NORMAL@3"),
        ];
        let snaps = play(vec![echo(), extra.clone()], &script, 4);
        assert_eq!(
            (upkeep_stack(&snaps, 3), upkeep_stack(&snaps, 4)),
            (1, 0),
            "seat {seat}"
        );
    }
}

// ---- Control of a player (CR 724.1, 805.8) ----
/// The seats deciding for (seat 1, seat 2) in turn 3 after `script` is cast.
fn deciders(cards: Vec<CardDefinitionDSL>, script: &[(u64, &str, &str)]) -> Vec<Vec<u64>> {
    let snaps = play(cards, script, 4);
    ["PLAYER_1", "PLAYER_2"]
        .iter()
        .map(|who| {
            let mut seats: Vec<_> = snaps
                .iter()
                .filter(|s| s.turn == 3 && s.state["turnInfo"]["priorityPlayerId"] == *who)
                .map(|s| s.chooser.get())
                .collect();
            seats.sort_unstable();
            seats.dedup();
            seats
        })
        .collect()
}
/// REQ-TURN-003, CR 724.1, 805.8: control of either member is control of the team.
#[test]
fn control_of_either_member_covers_the_team_turn() {
    for target in [1, 2] {
        let c = native("test.mind", "control_player", json!({"player":target}));
        assert_eq!(
            deciders(vec![c], &[(3, "test.mind", "NORMAL")]),
            [[3], [3]],
            "seat {target}"
        );
    }
}
/// REQ-TURN-003, CR 724.1a, 805.8: the last effect on the team works, whichever member it names.
#[test]
fn the_last_control_effect_on_the_team_works() {
    let first = native("test.first", "control_player", json!({"player":2}));
    let last = native("test.last", "control_player", json!({"player":1}));
    let script = [(3, "test.first", "NORMAL"), (4, "test.last", "NORMAL")];
    assert_eq!(deciders(vec![first, last], &script), [[4], [4]]);
}

// ---- Day and night (CR 502.2a) ----
fn day_after(set: &str, seat: u64, casts: &[u64]) -> Value {
    let c = sorcery(
        "test.sky",
        json!([{"op":"SET_DESIGNATION","kind":"dayNight","value":set}]),
    );
    let mut script = vec![(seat, "test.sky", "NORMAL")];
    script.extend(casts.iter().map(|&p| (p, "test.null", "NORMAL")));
    play(vec![c], &script, 2).last().unwrap().state["turnInfo"]["dayNight"].clone()
}
/// REQ-TURN-002, CR 502.2a, 732.2a: a spell of any member keeps it day.
#[test]
fn a_spell_of_either_teammate_keeps_day() {
    assert_eq!(day_after("DAY", 1, &[]), "DAY");
    assert_eq!(day_after("DAY", 2, &[]), "DAY");
}
/// REQ-TURN-002, CR 502.2a, 732.2b: two spells of one member make it day, one of each do not.
#[test]
fn two_spells_of_one_teammate_make_it_day() {
    assert_eq!(day_after("NIGHT", 1, &[2, 2]), "DAY");
    assert_eq!(day_after("NIGHT", 1, &[2]), "NIGHT");
}

// ---- Skips and additions (CR 500.10a, 614.10, 805.8) ----
fn after_skip(params: Value, until: u64) -> Vec<Snap> {
    play(
        vec![native("test.skip", "skip", params)],
        &[(3, "test.skip", "NORMAL")],
        until,
    )
}
/// REQ-TURN-003, CR 614.10, 805.8: the team skips what either member skips, once.
#[test]
fn a_team_skips_what_either_member_skips() {
    for seat in [1, 2] {
        let snaps = after_skip(json!({"player":seat,"step":"Draw"}), 5);
        let drew = |turn| snaps.iter().any(|s| s.turn == turn && s.step == "DRAW");
        assert_eq!((drew(3), drew(5)), (false, true), "seat {seat}");
        let snaps = after_skip(json!({"player":seat,"phase":"Combat"}), 4);
        assert!(
            !snaps.iter().any(|s| s.turn == 3 && s.phase == "COMBAT"),
            "seat {seat}"
        );
        let snaps = after_skip(json!({"player":seat}), 3);
        assert_eq!(
            snaps.last().unwrap().state["turnInfo"]["activePlayerId"],
            "PLAYER_3"
        );
    }
}
/// REQ-TURN-002, CR 614.10, 805.8: a static skip of either member's draw step.
#[test]
fn a_team_skips_the_draw_step_for_a_static_ability_of_either_member() {
    let c = card(
        "test.still",
        "Artifact",
        json!([{"kind":"STATIC","abilityId":"s","effects":[
        {"type":"RULE","kind":"SKIP","players":{"ref":"CONTROLLER"},"step":"DRAW"}]}]),
    );
    for seat in [1, 2] {
        let snaps = play(vec![c.clone()], &[(seat, "test.still", "NORMAL")], 3);
        assert!(
            !snaps.iter().any(|s| s.turn == 3 && s.step == "DRAW"),
            "seat {seat}"
        );
    }
}
/// REQ-TURN-003, CR 500.10a, 805.8: phases and steps either member gets in the team's turn.
#[test]
fn a_team_gets_the_additions_of_either_member() {
    let phase = native(
        "test.more",
        "extra_phase",
        json!({"after":"PostcombatMain","phase":"Combat"}),
    );
    let step = native(
        "test.more",
        "extra_step",
        json!({"after":"End","step":"End"}),
    );
    for seat in [1, 2] {
        let snaps = play(vec![phase.clone()], &[(seat, "test.more", "NORMAL")], 2);
        let main = snaps
            .iter()
            .position(|s| s.phase == "POSTCOMBAT_MAIN")
            .unwrap();
        assert!(
            snaps[main..]
                .iter()
                .any(|s| s.turn == 1 && s.phase == "COMBAT"),
            "seat {seat}"
        );
        let snaps = play(vec![step.clone()], &[(seat, "test.more", "NORMAL")], 2);
        let ends = snaps
            .iter()
            .filter(|s| s.turn == 1 && s.step == "END")
            .count();
        assert_eq!(ends, 8, "seat {seat}");
    }
}
