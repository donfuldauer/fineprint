// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-003. A rule effect injected through the sandbox applies to the players its `players`
//! member selects, like a resolved printed effect, or is refused with nothing changed. The
//! printed effect of a synthetic card in the same match position is the oracle. A group or
//! `EACH_OPPONENT` is matched live (CR 611.2c); any other reference is fixed when the effect is
//! injected (CR 608.2h). Black-box.

#[path = "spec_api_hand_support.rs"]
mod hand;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_core::permanent::AttachTarget;
use fineprint_core::sandbox::{PermanentMutation, PlayerMutation, SandboxCommand, SandboxRequest};
use fineprint_core::zones::{Position, ZoneId};
use fineprint_dsl::card::CardDefinitionDSL;
use hand::support::{Rng, bytes};
use hand::*;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

type Seats = BTreeSet<usize>;

/// (seats, controller) pairs: the two-player default and a controller other than P1 among three.
const SHAPES: [(usize, usize); 2] = [(2, 1), (3, 2)];

#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Printed,
    Injected,
}
const BOTH: [How; 2] = [How::Printed, How::Injected];

fn pid(p: usize) -> PlayerId {
    PlayerId::new(p as u64)
}

/// The `players` members every path is tried with.
fn selections() -> [Option<Value>; 4] {
    [
        None,
        Some(json!({"ref": "CONTROLLER"})),
        Some(json!({"ref": "EACH_OPPONENT"})),
        Some(json!({"players": "ALL_PLAYERS"})),
    ]
}

/// Who a selection must affect. Without `players`, a permission is the controller's and any
/// other rule everyone's.
fn expected(players: &Option<Value>, controller: usize, seats: usize, permission: bool) -> Seats {
    let all: Seats = (1..=seats).collect();
    let only: Seats = [controller].into();
    let name = players.as_ref().map(Value::to_string).unwrap_or_default();
    if name.contains("EACH_OPPONENT") {
        all.difference(&only).copied().collect()
    } else if name.contains("CONTROLLER") || (players.is_none() && permission) {
        only
    } else {
        all
    }
}

fn rule_node(players: &Option<Value>, rule: &Value) -> Value {
    let mut node = rule.clone();
    node["type"] = json!("RULE");
    if let Some(players) = players {
        node["players"] = players.clone();
    }
    node
}

fn lasting(node: Value) -> Value {
    json!([{"op": "CREATE_CONTINUOUS_EFFECT", "duration": {"kind": "PERMANENT"},
        "effects": [node]}])
}

/// The sorcery `test.rule` printing the rule, plus `others`.
fn deck_with(
    players: &Option<Value>,
    rule: &Value,
    others: Vec<(CardDefinitionDSL, u32)>,
) -> Vec<(CardDefinitionDSL, u32)> {
    let mut cards = vec![(
        sorcery(
            "test.rule",
            Value::Null,
            lasting(rule_node(players, rule)),
            &[],
        ),
        1,
    )];
    cards.extend(others);
    cards
}

fn command(t: &mut Table, command: SandboxCommand, run_sba: bool) -> Result<(), String> {
    t.engine
        .execute_sandbox_command(
            t.session,
            &SandboxRequest {
                command,
                run_sba_and_triggers_after: run_sba,
            },
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn inject(
    t: &mut Table,
    node: Value,
    controller: usize,
    source: Option<ObjectId>,
) -> Result<(), String> {
    command(
        t,
        SandboxCommand::InjectContinuousEffect {
            node,
            controller: pid(controller),
            source,
        },
        false,
    )
}

fn spawn(t: &mut Table, card: &str, zone: ZoneId, player: usize) {
    command(
        t,
        SandboxCommand::SpawnCard {
            card_def_id: card.into(),
            zone,
            position: Position::Top,
            owner: pid(player),
            controller: pid(player),
            face_down: false,
        },
        false,
    )
    .unwrap();
}

/// Resolves the stack.
fn resolve(t: &mut Table) {
    for _ in 0..80 {
        if t.stack_len() == 0 && matches!(t.request().payload, ChoicePayload::PriorityAction { .. })
        {
            return;
        }
        t.step();
    }
    panic!("the stack does not empty");
}

fn play(t: &mut Table, card: &str, ability: Option<&str>) {
    t.begin(card, ability);
    resolve(t);
}

type Cards = Vec<(CardDefinitionDSL, u32)>;

/// A card nobody can afford, so that libraries are never empty.
fn filler() -> CardDefinitionDSL {
    card("test.filler", "Creature", &[], "{9}", json!([]))
}

/// The deck every seat plays: one of each card, to register it, over the filler.
fn decked(cards: &[(CardDefinitionDSL, u32)]) -> Cards {
    let mut deck: Cards = cards.iter().map(|c| (c.0.clone(), 1)).collect();
    deck.push((filler(), 24));
    deck
}

/// A match in P1's second turn (turn `seats + 1`) in which every player was given `cards` in
/// hand before the first round, so that every offered action is up to date.
fn seated_as(cards: &[(CardDefinitionDSL, u32)], seats: usize, rewindable: bool) -> Table {
    let deck = decked(cards);
    let library = deck.iter().map(|c| c.1).sum();
    let mut t = if rewindable {
        Table::rewindable(&deck, seats, library)
    } else {
        Table::new(&deck, seats, library)
    };
    for p in 1..=seats {
        for (c, n) in cards {
            for _ in 0..*n {
                spawn(&mut t, &c.card_def_id, ZoneId::Hand(pid(p)), p);
            }
        }
    }
    t.advance_to(seats as u64 + 1, "MAIN");
    t
}

fn seated(cards: &[(CardDefinitionDSL, u32)], seats: usize) -> Table {
    seated_as(cards, seats, false)
}

/// The turn of player `p` in the second round.
fn turn_of(seats: usize, p: usize) -> u64 {
    (seats + p) as u64
}

/// The turns of one full round after the controller applied the rule.
fn round_after(seats: usize, controller: usize) -> std::ops::RangeInclusive<u64> {
    turn_of(seats, controller) + 1..=turn_of(seats, controller) + seats as u64
}

/// Puts the rule in force in the controller's main phase of the second round.
fn apply(t: &mut Table, how: How, controller: usize, players: &Option<Value>, rule: &Value) {
    let seats = t.view()["players"].as_array().unwrap().len();
    t.advance_to(turn_of(seats, controller), "MAIN");
    match how {
        How::Printed => play(t, "test.rule", None),
        How::Injected => inject(t, rule_node(players, rule), controller, None)
            .unwrap_or_else(|e| panic!("injection of {players:?} {rule}: {e}")),
    }
}

/// Runs `observe` for every shape, selection and origin, and compares with [`expected`].
fn matrix(
    rule: Value,
    permission: bool,
    observe: impl Fn(How, usize, usize, &Option<Value>, &Value) -> Seats,
) {
    let mut wrong = vec![];
    for (seats, controller) in SHAPES {
        for players in selections() {
            let want = expected(&players, controller, seats, permission);
            for how in BOTH {
                let got = observe(how, seats, controller, &players, &rule);
                if got != want {
                    wrong.push(format!(
                        "{how:?} seats={seats} controller={controller} players={players:?}: \
                         affected {got:?}, wanted {want:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{rule}\n{}", wrong.join("\n"));
}

fn number(t: &Table, player: usize, field: &str) -> i64 {
    let v = t.view();
    v["players"][player - 1][field]
        .as_i64()
        .unwrap_or_else(|| panic!("{field}: {}", v["players"][player - 1]))
}

fn active(turn: u64, seats: usize) -> usize {
    ((turn - 1) as usize % seats) + 1
}

fn bear() -> CardDefinitionDSL {
    card("test.bear", "Creature", &[], "{0}", json!([]))
}
fn runner() -> CardDefinitionDSL {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    card("test.runner", "Creature", &[], "{0}", haste)
}
fn gainer() -> CardDefinitionDSL {
    let effect = json!([{"op": "GAIN_LIFE", "player": {"players": "ALL_PLAYERS"},
        "amount": {"LITERAL": 1}}]);
    sorcery("test.gain", Value::Null, effect, &[])
}
fn creatures() -> Value {
    of_type("Creature")
}

// -------------------------------------------------------------------------------------------
// Requirement 1: the issue's case.

/// Life totals after the rule is in force and each player gains 1.
fn gains(how: How, seats: usize, controller: usize, players: &Option<Value>) -> Vec<i64> {
    let rule = json!({"kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"});
    let cards = deck_with(players, &rule, vec![(gainer(), 1)]);
    let mut t = seated(&cards, seats);
    apply(&mut t, how, controller, players, &rule);
    play(&mut t, "test.gain", None);
    (1..=seats).map(|p| t.life(p)).collect()
}

#[test]
fn req_api_003_injected_life_rule_applies_to_the_selected_players() {
    for how in BOTH {
        let life = |players: Option<Value>| gains(how, 2, 1, &players);
        let [none, controller, opponents, all] = selections();
        assert_eq!(life(controller), [20, 21], "{how:?} CONTROLLER");
        assert_eq!(life(opponents), [21, 20], "{how:?} EACH_OPPONENT");
        assert_eq!(life(all), [20, 20], "{how:?} ALL_PLAYERS");
        assert_eq!(life(none), [20, 20], "{how:?} none");
    }
}

// -------------------------------------------------------------------------------------------
// Requirements 2, 3 and 4: one kind for each observable consuming path.

#[test]
fn req_api_003_life_gain_path_with_three_players_and_controller_p2() {
    let rule = json!({"kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"});
    matrix(rule, false, |how, seats, controller, players, _| {
        let life = gains(how, seats, controller, players);
        (1..=seats).filter(|p| life[p - 1] == 20).collect()
    });
}

#[test]
fn req_api_003_life_loss_path() {
    let rule = json!({"kind": "LIFE_RULE", "action": "CANT_LOSE_LIFE"});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let lose = json!([{"op": "LOSE_LIFE", "player": {"players": "ALL_PLAYERS"},
            "amount": {"LITERAL": 1}}]);
        let lose = sorcery("test.lose", Value::Null, lose, &[]);
        let cards = deck_with(players, rule, vec![(lose, 1)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        play(&mut t, "test.lose", None);
        (1..=seats).filter(|&p| t.life(p) == 20).collect()
    });
}

#[test]
fn req_api_003_draw_path() {
    let rule = json!({"kind": "DRAW_RULE", "action": "CANT_DRAW"});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let draw = json!([{"op": "DRAW", "player": {"players": "ALL_PLAYERS"},
            "count": {"LITERAL": 1}}]);
        let draw = sorcery("test.draw", Value::Null, draw, &[]);
        let cards = deck_with(players, rule, vec![(draw, 1), (bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let before: Vec<_> = (1..=seats).map(|p| number(&t, p, "libraryCount")).collect();
        play(&mut t, "test.draw", None);
        (1..=seats)
            .filter(|&p| number(&t, p, "libraryCount") == before[p - 1])
            .collect()
    });
}

#[test]
fn req_api_003_win_lose_path() {
    let rule = json!({"kind": "WIN_LOSE_RULE", "action": "CANT_LOSE"});
    matrix(rule, false, |how, seats, controller, players, rule| {
        (1..=seats)
            .filter(|&p| {
                let cards = deck_with(players, rule, vec![(bear(), 3)]);
                let mut t = seated(&cards, seats);
                apply(&mut t, how, controller, players, rule);
                let die = SandboxCommand::MutatePlayer {
                    player: pid(p),
                    mutations: vec![PlayerMutation::SetLife(0)],
                };
                command(&mut t, die, true).unwrap();
                t.view()["players"][p - 1]["inGame"] == json!(true)
            })
            .collect()
    });
}

#[test]
fn req_api_003_skip_path() {
    let rule = json!({"kind": "SKIP", "step": "DRAW"});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let mut skipped = Seats::new();
        for turn in round_after(seats, controller) {
            let p = active(turn, seats);
            let before = number(&t, p, "libraryCount");
            t.advance_to(turn, "MAIN");
            if number(&t, p, "libraryCount") == before {
                skipped.insert(p);
            }
        }
        skipped
    });
}

fn object_id(o: &Value) -> ObjectId {
    let id = o["objectId"].as_str().unwrap().trim_start_matches("OBJ_");
    ObjectId::new(id.parse().unwrap())
}

// Casting, cost and permission paths are read off the offered actions.

/// Whether the pending priority request offers to cast one of the objects `wanted`.
fn offers(t: &Table, wanted: &[ObjectId]) -> bool {
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        panic!("no priority")
    };
    actions
        .iter()
        .any(|a| matches!(a, R::InitiateCast { object, .. } if wanted.contains(object)))
}

/// The objects of definition `card` in the hand (or graveyard) of player `p`.
fn held(t: &Table, zone: &str, p: usize, card: &str) -> Vec<ObjectId> {
    let v = t.view();
    v["zones"][zone][format!("PLAYER_{p}")]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["cardDefId"] == card)
        .map(object_id)
        .collect()
}

/// The players offered a cast of `card` from `zone` in the main phase of their next turn.
fn castable(t: &mut Table, seats: usize, controller: usize, zone: &str, card: &str) -> Seats {
    let mut out = Seats::new();
    for turn in round_after(seats, controller) {
        let p = active(turn, seats);
        t.advance_to(turn, "MAIN");
        assert_eq!(t.request().chooser, pid(p));
        if offers(t, &held(t, zone, p, card)) {
            out.insert(p);
        }
    }
    out
}

#[test]
fn req_api_003_cast_prohibition_path() {
    let rule = json!({"kind": "PROHIBITION", "action": "CAST"});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let can = castable(&mut t, seats, controller, "hands", "test.bear");
        (1..=seats).filter(|p| !can.contains(p)).collect()
    });
}

#[test]
fn req_api_003_cost_increase_path() {
    let rule = json!({"kind": "COST_INCREASE", "cost": [{"cost": "PAY_MANA", "mana": "{1}"}]});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let can = castable(&mut t, seats, controller, "hands", "test.bear");
        (1..=seats).filter(|p| !can.contains(p)).collect()
    });
}

#[test]
fn req_api_003_cost_reduction_is_the_controllers_without_players() {
    let rule = json!({"kind": "COST_REDUCTION", "genericAmount": {"LITERAL": 1}});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let dear = card("test.dear", "Creature", &[], "{1}", json!([]));
        let cards = deck_with(players, rule, vec![(dear, 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        castable(&mut t, seats, controller, "hands", "test.dear")
    });
}

#[test]
fn req_api_003_payment_method_is_the_controllers_without_players() {
    let rule = json!({"kind": "PAYMENT_METHOD", "keyword": "CONVOKE"});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let dear = card("test.dear", "Creature", &[], "{1}", json!([]));
        let cards = deck_with(players, rule, vec![(dear, 3), (bear(), 1)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        for p in 1..=seats {
            spawn(&mut t, "test.bear", ZoneId::Battlefield, p);
        }
        castable(&mut t, seats, controller, "hands", "test.dear")
    });
}

#[test]
fn req_api_003_cast_permission_is_the_controllers_without_players() {
    let rule = json!({"kind": "CAST_PERMISSION", "action": "CAST", "zone": "GRAVEYARD"});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        for p in 1..=seats {
            spawn(&mut t, "test.bear", ZoneId::Graveyard(pid(p)), p);
        }
        castable(&mut t, seats, controller, "graveyards", "test.bear")
    });
}

#[test]
fn req_api_003_timing_permission_is_the_controllers_without_players() {
    let rule = json!({"kind": "TIMING_PERMISSION", "action": "CAST"});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 3)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let mut early = Seats::new();
        for turn in round_after(seats, controller) {
            t.advance_to(turn, "MAIN");
            // The other players receive priority in the same main phase.
            for _ in 1..seats {
                t.step();
                let q = t.request();
                assert_eq!(t.view()["turnInfo"]["turnNumber"], json!(turn));
                let p = q.chooser.get() as usize;
                assert_ne!(p, active(turn, seats));
                if offers(&t, &held(&t, "hands", p, "test.bear")) {
                    early.insert(p);
                }
            }
        }
        early
    });
}

/// Lands each player could play in their next turn.
fn land_plays(t: &mut Table, seats: usize, controller: usize) -> Seats {
    let mut out = Seats::new();
    for turn in round_after(seats, controller) {
        let p = active(turn, seats);
        t.advance_to(turn, "MAIN");
        let mut played = 0;
        loop {
            let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
                panic!("no priority")
            };
            let land = actions
                .into_iter()
                .find(|a| matches!(a, R::PlayLand { .. }));
            let Some(land) = land else { break };
            t.answer(land);
            played += 1;
        }
        assert!((1..=2).contains(&played), "player {p} played {played}");
        if played == 2 {
            out.insert(p);
        }
    }
    out
}

#[test]
fn req_api_003_additional_land_play_is_the_controllers_without_players() {
    let rule = json!({"kind": "ADDITIONAL_LAND_PLAY"});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let land = card("test.land", "Land", &[], "", json!([]));
        let cards = deck_with(players, rule, vec![(land, 5)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        land_plays(&mut t, seats, controller)
    });
}

#[test]
fn req_api_003_max_hand_size_is_the_controllers_without_players() {
    let rule = json!({"kind": "MAX_HAND_SIZE", "set": 2});
    matrix(rule, true, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(bear(), 5)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        let shown: Seats = (1..=seats)
            .filter(|&p| number(&t, p, "maxHandSize") == 2)
            .collect();
        let mut discarded = Seats::new();
        for turn in round_after(seats, controller) {
            let p = active(turn, seats);
            t.advance_to(turn + 1, "MAIN");
            if number(&t, p, "handCount") <= 2 {
                discarded.insert(p);
            }
        }
        assert_eq!(shown, discarded, "{how:?} {players:?}");
        shown
    });
}

/// The players who have no creature offered as an attacker in their next turn.
fn cannot_attack(t: &mut Table, seats: usize, controller: usize) -> Seats {
    let mut able = Seats::new();
    let (applied, last) = (
        turn_of(seats, controller),
        *round_after(seats, controller).end(),
    );
    loop {
        let turn = t.view()["turnInfo"]["turnNumber"].as_u64().unwrap();
        if turn > last {
            break;
        }
        if let ChoicePayload::DeclareAttackers { attackers, .. } = t.request().payload
            && turn > applied
            && !attackers.is_empty()
        {
            able.insert(active(turn, seats));
        }
        t.step();
    }
    (1..=seats).filter(|p| !able.contains(p)).collect()
}

#[test]
fn req_api_003_attack_restriction_path() {
    let rule = json!({"kind": "ATTACK_RESTRICTION", "attackers": creatures()});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(runner(), 2)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        for p in 1..=seats {
            spawn(&mut t, "test.runner", ZoneId::Battlefield, p);
        }
        cannot_attack(&mut t, seats, controller)
    });
}

/// The players offered no blocker when attacked. Each turn the active player attacks the next.
fn cannot_block(t: &mut Table, seats: usize, controller: usize) -> Seats {
    let mut able = Seats::new();
    let mut attacked = Seats::new();
    let (applied, last) = (
        turn_of(seats, controller),
        *round_after(seats, controller).end(),
    );
    loop {
        let turn = t.view()["turnInfo"]["turnNumber"].as_u64().unwrap();
        if turn > last {
            break;
        }
        let q = t.request();
        match q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } if turn > applied => {
                let defender = active(turn, seats) % seats + 1;
                let target = ChoiceTarget::Player(pid(defender));
                let attacker = attackers
                    .iter()
                    .find(|(_, legal)| legal.contains(&target))
                    .unwrap_or_else(|| panic!("no attack on {defender}: {attackers:?}"));
                attacked.insert(defender);
                t.answer(R::SubmitAttackers {
                    attacks: vec![(attacker.0, target)],
                });
            }
            ChoicePayload::DeclareBlockers { blockers } => {
                if turn > applied && !blockers.is_empty() {
                    able.insert(q.chooser.get() as usize);
                }
                t.step();
            }
            _ => t.step(),
        }
    }
    assert_eq!(attacked.len(), seats, "every player is attacked");
    (1..=seats).filter(|p| !able.contains(p)).collect()
}

#[test]
fn req_api_003_block_restriction_path() {
    let rule = json!({"kind": "BLOCK_RESTRICTION", "blockers": creatures()});
    matrix(rule, false, |how, seats, controller, players, rule| {
        let cards = deck_with(players, rule, vec![(runner(), 2)]);
        let mut t = seated(&cards, seats);
        apply(&mut t, how, controller, players, rule);
        // One runner attacks and is still tapped later in the round; the other stays home.
        for p in 1..=seats {
            spawn(&mut t, "test.runner", ZoneId::Battlefield, p);
            spawn(&mut t, "test.runner", ZoneId::Battlefield, p);
        }
        cannot_block(&mut t, seats, controller)
    });
}

// -------------------------------------------------------------------------------------------
// Requirement 5: groups and EACH_OPPONENT are matched live.

#[test]
fn req_api_003_cr_611_2c_groups_stay_right_after_a_player_leaves() {
    let rule = json!({"kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"});
    for (players, controller, leaver, want) in [
        ("EACH_OPPONENT", 1, 2, [(1, 21), (3, 20)]),
        ("EACH_OPPONENT", 2, 3, [(1, 20), (2, 21)]),
        ("ALL_PLAYERS", 2, 3, [(1, 20), (2, 20)]),
    ] {
        let players = Some(match players {
            "ALL_PLAYERS" => json!({"players": players}),
            _ => json!({"ref": players}),
        });
        for how in BOTH {
            let cards = deck_with(&players, &rule, vec![(gainer(), 1)]);
            let mut t = seated(&cards, 3);
            apply(&mut t, how, controller, &players, &rule);
            t.engine.concede(t.session, pid(leaver)).unwrap();
            assert_eq!(t.request().chooser, pid(controller));
            play(&mut t, "test.gain", None);
            for (p, life) in want {
                assert_eq!(t.life(p), life, "{how:?} {players:?} {controller} P{p}");
            }
        }
    }
}

// -------------------------------------------------------------------------------------------
// Requirement 6: any other reference is fixed when the effect is injected.

fn stop_gain() -> Value {
    json!({"kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE"})
}

/// Life totals after each player gains 1 during P2's turn of the second round.
fn gain_on_p2_turn(t: &mut Table) -> (i64, i64) {
    t.advance_to(turn_of(2, 2), "MAIN");
    play(t, "test.gain", None);
    (t.life(1), t.life(2))
}

#[test]
fn req_api_003_cr_608_2h_active_player_is_fixed_when_applied() {
    let players = Some(json!({"ref": "ACTIVE_PLAYER"}));
    let rule = stop_gain();
    let table = || seated(&deck_with(&players, &rule, vec![(gainer(), 1)]), 2);
    for how in BOTH {
        for (controller, want) in [(1, (20, 21)), (2, (21, 20))] {
            let mut t = table();
            apply(&mut t, how, controller, &players, &rule);
            assert_eq!(
                gain_on_p2_turn(&mut t),
                want,
                "{how:?} on the turn of P{controller}"
            );
        }
    }
    // Another player's injection during P1's turn names P1, the active player.
    let mut t = table();
    inject(&mut t, rule_node(&players, &rule), 2, None).unwrap();
    assert_eq!(gain_on_p2_turn(&mut t), (20, 21));
}

/// A `test.source` artifact of P1 whose ability `lock` prints the rule.
fn source_card(players: &Option<Value>) -> CardDefinitionDSL {
    let lock = json!({"kind": "ACTIVATED", "abilityId": "lock",
        "cost": [{"cost": "PAY_MANA", "mana": "{0}"}],
        "effect": lasting(rule_node(players, &stop_gain()))});
    card("test.source", "Artifact", &[], "{0}", json!([lock]))
}

fn source_id(t: &Table) -> ObjectId {
    object_id(&t.objects("battlefield", "test.source")[0])
}

#[test]
fn req_api_003_cr_608_2h_owner_of_the_source_survives_control_change_and_departure() {
    let players = Some(json!({"ref": "OWNER"}));
    for how in BOTH {
        for later in ["nothing", "control", "leaves"] {
            let cards = [(source_card(&players), 1), (gainer(), 1)];
            let mut t = seated(&cards, 2);
            play(&mut t, "test.source", None);
            let source = source_id(&t);
            match how {
                How::Printed => play(&mut t, "test.source", Some("lock")),
                How::Injected => {
                    // The controller of the injected effect is not the owner of its source.
                    inject(&mut t, rule_node(&players, &stop_gain()), 2, Some(source)).unwrap();
                }
            }
            match later {
                "control" => command(
                    &mut t,
                    SandboxCommand::MutatePermanent {
                        object: source,
                        mutations: vec![PermanentMutation::SetController(pid(2))],
                    },
                    false,
                )
                .unwrap(),
                "leaves" => command(
                    &mut t,
                    SandboxCommand::MoveObject {
                        object: source,
                        to: ZoneId::Graveyard(pid(1)),
                        position: Position::Top,
                        bypass_replacements: false,
                        bypass_triggers: false,
                    },
                    false,
                )
                .unwrap(),
                _ => {}
            }
            play(&mut t, "test.gain", None);
            assert_eq!((t.life(1), t.life(2)), (20, 21), "{how:?} {later}");
        }
    }
}

#[test]
fn req_api_003_cr_608_2h_enchanted_player_is_fixed_when_applied() {
    let players = Some(json!({"ref": "ENCHANTED"}));
    for how in BOTH {
        for later in ["nothing", "moved", "leaves"] {
            let enchant = json!({"kind": "KEYWORD", "abilityId": "enchant", "keyword": "ENCHANT",
                "params": {"object": {"player": true}}});
            let lock = json!({"kind": "ACTIVATED", "abilityId": "lock",
                "cost": [{"cost": "PAY_MANA", "mana": "{0}"}],
                "effect": lasting(rule_node(&players, &stop_gain()))});
            let curse = card(
                "test.source",
                "Enchantment",
                &["Aura"],
                "{0}",
                json!([enchant, lock]),
            );
            let mut t = seated(&[(curse, 1), (gainer(), 1)], 2);
            spawn(&mut t, "test.source", ZoneId::Battlefield, 1);
            let source = source_id(&t);
            let attach = |t: &mut Table, to: AttachTarget| {
                command(
                    t,
                    SandboxCommand::MutatePermanent {
                        object: source,
                        mutations: vec![PermanentMutation::Attach(to)],
                    },
                    false,
                )
                .unwrap();
            };
            attach(&mut t, AttachTarget::Player(pid(2)));
            match how {
                How::Printed => {
                    // Priority is offered afresh in P1's next turn.
                    t.advance_to(4, "MAIN");
                    t.advance_to(5, "MAIN");
                    play(&mut t, "test.source", Some("lock"));
                }
                How::Injected => {
                    inject(&mut t, rule_node(&players, &stop_gain()), 1, Some(source)).unwrap();
                }
            }
            match later {
                "moved" => attach(&mut t, AttachTarget::Player(pid(1))),
                "leaves" => command(
                    &mut t,
                    SandboxCommand::MoveObject {
                        object: source,
                        to: ZoneId::Graveyard(pid(1)),
                        position: Position::Top,
                        bypass_replacements: false,
                        bypass_triggers: false,
                    },
                    false,
                )
                .unwrap(),
                _ => {}
            }
            play(&mut t, "test.gain", None);
            assert_eq!((t.life(1), t.life(2)), (21, 20), "{how:?} {later}");
        }
    }
}

// -------------------------------------------------------------------------------------------
// Requirement 7: refusals.

/// A table that has already run one successful sandbox command, so `sandboxed` is latched.
fn warmed() -> Table {
    let mut t = Table::new(&[(gainer(), 1), (source_card(&None), 1)], 2, 0);
    let same = SandboxCommand::MutatePlayer {
        player: pid(1),
        mutations: vec![PlayerMutation::SetLife(20)],
    };
    command(&mut t, same, false).unwrap();
    t
}

/// The refusal message; the state hash and the saved state must not change.
fn refused(t: &mut Table, players: &Value, source: Option<ObjectId>) -> String {
    let before = (t.checkpoint(), bytes(&t.engine, t.session));
    let node = rule_node(&Some(players.clone()), &stop_gain());
    let shown: String = players.to_string().chars().take(120).collect();
    let Err(message) = inject(t, node, 1, source) else {
        panic!("accepted: {shown}")
    };
    assert_eq!(t.checkpoint(), before.0, "{shown}");
    assert_eq!(bytes(&t.engine, t.session), before.1, "{shown}");
    let names_it = message.contains("players")
        && (message.contains("malformed") || message.contains("no player"));
    assert!(names_it, "{shown}: {message}");
    message
}

#[test]
fn req_api_003_unusable_selectors_are_refused_and_change_nothing() {
    let mut t = warmed();
    for players in [
        json!(5),
        json!(null),
        json!(true),
        json!("ALL_PLAYERS"),
        json!([]),
        json!([{"ref": "CONTROLLER"}]),
        json!({}),
        json!({"ref": "test.nobody"}),
        json!({"ref": 3}),
        json!({"players": "test.nobody"}),
        json!({"ref": "CONTROLLER", "extra": 1}),
        json!({"ref": "BOUND", "var": "$x"}),
        json!({"ref": "TARGET", "slot": 0}),
        json!({"ref": "THAT_PLAYER"}),
        json!({"ref": "LINKED", "linkId": "test.link"}),
        json!({"ref": "OWNER"}),
        json!({"ref": "SELF"}),
    ] {
        refused(&mut t, &players, None);
    }
    play(&mut t, "test.gain", None);
    assert_eq!((t.life(1), t.life(2)), (21, 21), "no rule is in force");
}

#[test]
fn req_api_003_self_naming_an_object_is_refused() {
    let mut t = warmed();
    play(&mut t, "test.source", None);
    let source = source_id(&t);
    refused(&mut t, &json!({"ref": "SELF"}), Some(source));
    play(&mut t, "test.gain", None);
    assert_eq!((t.life(1), t.life(2)), (21, 21), "no rule is in force");
}

#[test]
fn req_api_003_refusal_text_is_bounded() {
    let mut t = warmed();
    let long = "x".repeat(200_000);
    for players in [
        json!(long),
        json!({"ref": long}),
        json!({"players": long}),
        json!({"ref": "BOUND", "var": format!("${long}")}),
        json!({"ref": "LINKED", "linkId": long}),
        json!({ long.as_str(): 1 }),
    ] {
        let message = refused(&mut t, &players, None);
        assert!(message.len() < 2_000, "{} bytes", message.len());
    }
}

// -------------------------------------------------------------------------------------------
// Requirement 8: a group with no members.

#[test]
fn req_api_003_empty_and_opposing_groups_are_accepted() {
    for how in BOTH {
        let players = Some(json!({"players": "TEAMMATES"}));
        for (seats, controller) in SHAPES {
            let life = gains(how, seats, controller, &players);
            assert_eq!(life, vec![21; seats], "{how:?} TEAMMATES");
        }
    }
    let mut t = warmed();
    let each = Some(json!({"ref": "EACH_OPPONENT"}));
    inject(&mut t, rule_node(&each, &stop_gain()), 1, None).unwrap();
}

// -------------------------------------------------------------------------------------------
// Requirement 9: save and restore, fork, replay, rewind.

/// A three-player match with a rule injected by P2 for `players` in P2's turn 5.
fn injected_match(players: &Option<Value>, rewindable: bool) -> (Table, Vec<CardDefinitionDSL>) {
    let cards = [(gainer(), 1)];
    let mut t = seated_as(&cards, 3, rewindable);
    t.advance_to(turn_of(3, 2), "MAIN");
    inject(&mut t, rule_node(players, &stop_gain()), 2, None).unwrap();
    (t, decked(&cards).into_iter().map(|c| c.0).collect())
}

fn lives_after_gain(t: &mut Table) -> [i64; 3] {
    play(t, "test.gain", None);
    [t.life(1), t.life(2), t.life(3)]
}

/// Each selection with the life totals that show it, when P2 is the controller.
fn kept() -> [(Option<Value>, [i64; 3]); 3] {
    [
        (Some(json!({"ref": "EACH_OPPONENT"})), [20, 21, 20]),
        (Some(json!({"ref": "CONTROLLER"})), [21, 20, 21]),
        (Some(json!({"ref": "ACTIVE_PLAYER"})), [21, 20, 21]),
    ]
}

#[test]
fn req_api_003_save_restore_and_fork_keep_the_players() {
    for (players, want) in kept() {
        let (mut t, _) = injected_match(&players, false);
        let original = t.session;
        let restored = t.restored();
        assert_eq!(
            t.engine.replay_checkpoint(restored).unwrap(),
            t.engine.replay_checkpoint(original).unwrap()
        );
        t.session = restored;
        assert_eq!(lives_after_gain(&mut t), want, "restored {players:?}");
        t.session = original;
        let fork = t.fork(None, &[]);
        t.session = fork;
        assert_eq!(lives_after_gain(&mut t), want, "fork {players:?}");
    }
}

#[test]
fn req_api_003_replay_keeps_the_players() {
    for (players, want) in kept() {
        let (mut t, cards) = injected_match(&players, false);
        let log = t.engine.export_replay_log(t.session).unwrap();
        let checkpoint = t.checkpoint();
        let mut engine = RulesEngine::new();
        let loaded = engine.load_replay_log(&log, &cards, None).unwrap();
        t.engine = engine;
        t.session = loaded.session.expect("a replayed session");
        assert_eq!(t.checkpoint(), checkpoint, "{players:?}");
        assert_eq!(lives_after_gain(&mut t), want, "replayed {players:?}");
    }
}

#[test]
fn req_api_003_rewind_keeps_the_players() {
    for (players, want) in kept() {
        let (mut t, _) = injected_match(&players, true);
        // One pass by each player makes decision ticks after the injection.
        t.advance_to(6, "MAIN");
        t.advance_to(7, "MAIN");
        command(&mut t, SandboxCommand::RewindToSnapshot { ticks: 1 }, false).unwrap();
        t.advance_to(8, "MAIN");
        assert_eq!(t.request().chooser, pid(2));
        assert_eq!(lives_after_gain(&mut t), want, "rewound {players:?}");
    }
}

// -------------------------------------------------------------------------------------------
// Requirement 10: forged internal parameters.

#[test]
fn req_api_003_forged_internal_parameters_change_nothing() {
    let forged = json!({
        "bound:players": ["PLAYER_2"], "boundPlayers:players": [2], "fixed:players": [2],
        "bound:$x": 2, "boundPlayers:$x": ["PLAYER_2"], "fixed:": 0,
        "fixed:ACTIVE_PLAYER": [2], "bound:attackers": [1], "fixed:objects": {"ref": "SELF"},
    });
    for players in selections() {
        let run = |extra: &Value| {
            let mut t = warmed();
            let mut node = rule_node(&players, &stop_gain());
            for (key, value) in extra.as_object().unwrap() {
                node[key.as_str()] = value.clone();
            }
            inject(&mut t, node, 1, None).unwrap_or_else(|e| panic!("{players:?}: {e}"));
            play(&mut t, "test.gain", None);
            (t.life(1), t.life(2))
        };
        assert_eq!(run(&forged), run(&json!({})), "{players:?}");
    }
    // A forged binding does not make an unbound variable or a missing source usable.
    let mut t = warmed();
    for players in [
        json!({"ref": "BOUND", "var": "$x"}),
        json!({"ref": "OWNER"}),
    ] {
        let mut node = rule_node(&Some(players.clone()), &stop_gain());
        for (key, value) in forged.as_object().unwrap() {
            node[key.as_str()] = value.clone();
        }
        assert!(inject(&mut t, node, 1, None).is_err(), "{players}");
    }
}

// -------------------------------------------------------------------------------------------
// Requirement 11: arbitrary input.

const WORDS: [&str; 18] = [
    "ref",
    "players",
    "CONTROLLER",
    "EACH_OPPONENT",
    "OWNER",
    "SELF",
    "ALL_PLAYERS",
    "TEAMMATES",
    "ACTIVE_PLAYER",
    "BOUND",
    "var",
    "$x",
    "slot",
    "key",
    "REMEMBERED",
    "bound:players",
    "fixed:players",
    "",
];

fn word(rng: &mut Rng) -> &'static str {
    WORDS[rng.below(WORDS.len() as u64) as usize]
}

fn arbitrary(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth == 0 { 4 } else { 8 }) {
        0 => Value::Null,
        1 => json!(rng.flip()),
        2 => json!(rng.below(5) as i64 - 2),
        3 => json!(word(rng)),
        4 => (0..rng.below(3))
            .map(|_| arbitrary(rng, depth - 1))
            .collect(),
        5 => json!({"ref": word(rng)}),
        6 => json!({"players": word(rng)}),
        _ => {
            let mut map = Map::new();
            for _ in 0..rng.below(4) {
                map.insert(word(rng).into(), arbitrary(rng, depth - 1));
            }
            Value::Object(map)
        }
    }
}

#[test]
fn req_api_003_arbitrary_players_and_parameters_are_refused_or_saveable() {
    let mut rng = Rng::new(455);
    let (mut accepted, mut rejected) = (0, 0);
    let mut t = warmed();
    for case in 0..160 {
        if case % 16 == 0 {
            t = warmed();
        }
        let mut node = rule_node(&None, &stop_gain());
        if rng.below(8) != 0 {
            node["players"] = arbitrary(&mut rng, 3);
        }
        for _ in 0..rng.below(3) {
            let key = word(&mut rng);
            if key != "players" && !key.is_empty() {
                node[key] = arbitrary(&mut rng, 2);
            }
        }
        let shown = node.to_string();
        let before = t.checkpoint();
        let controller = 1 + rng.below(2) as usize;
        match inject(&mut t, node, controller, None) {
            Ok(()) => {
                accepted += 1;
                let restored = t.restored();
                assert_eq!(
                    t.engine.replay_checkpoint(restored).unwrap().unwrap(),
                    t.checkpoint(),
                    "{shown}"
                );
            }
            Err(_) => {
                rejected += 1;
                assert_eq!(t.checkpoint(), before, "{shown}");
            }
        }
    }
    assert!(accepted > 0 && rejected > 0, "{accepted} / {rejected}");
}
