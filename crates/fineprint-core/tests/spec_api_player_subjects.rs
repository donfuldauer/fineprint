// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Triggered abilities whose event subject is a player reference ("whenever you lose life",
//! issue #407): REQ-EVENT-002, REQ-DSL-006, and the report of subjects that nothing can ever match,
//! REQ-ING-010. Black-box: written from the work-item brief only, synthetic cards, public API.
//!
//! A watcher puts one counter on itself for every trigger, of a kind named after the subject, so a
//! tally is a number of triggers. Every watcher also has the controls `group` (`ALL_PLAYERS`) and
//! `plain` (no subject), which show that the event took place; `group` is left out for an event
//! that never has a player.

#[allow(clippy::duplicate_mod)]
#[path = "spec_api_support.rs"]
mod base;
#[path = "spec_api_384_support.rs"]
mod game;

use fineprint_base::ids::PlayerId;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R, ChoiceTarget};
use fineprint_core::format::{PolicyAction, RULES_BASELINE};
use fineprint_core::memory::ChoiceValue;
use fineprint_core::sandbox::{PermanentMutation, SandboxCommand, SandboxRequest};
use fineprint_core::support::{CardOverride, Change};
use fineprint_dsl::ability::EventKind;
use fineprint_dsl::card::{CardDefinitionDSL, FaceKind, LayoutBehavior, SupportStatus};
use game::*;
use serde_json::{Value, json};

const WATCHER: &str = "test.watcher";
const THREE: [&str; 3] = ["PLAYER_1", "PLAYER_2", "PLAYER_3"];

// ---------------------------------------------------------------------------------------------
// DSL.

fn reference(name: &str) -> Value {
    json!({ "ref": name })
}
fn rivals() -> Value {
    reference("EACH_OPPONENT")
}
fn everyone() -> Value {
    json!({"players": "ALL_PLAYERS"})
}
fn creatures() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"})
}
fn keyed(store: &str) -> Value {
    let key = if store == "LINKED" { "linkId" } else { "key" };
    json!({"ref": store, key: "it"})
}
fn event(kind: &str, subject: &Value) -> Value {
    let mut event = json!({ "kind": kind });
    if !subject.is_null() {
        event["subject"] = subject.clone();
    }
    json!({"mode": "EVENT", "event": event})
}
/// "Whenever `kind` happens to `subject`, put a `tally` counter on this."
fn tallied(tally: &str, kind: &str, subject: &Value) -> Value {
    let effect = json!([counters(itself(), tally, 1)]);
    let mut ability = triggered(tally, event(kind, subject), effect);
    if subject["ref"] == "LINKED" {
        ability["linkIds"] = json!([subject["linkId"]]);
    }
    ability
}
fn on_player(op: &str, player: Value, member: &str, n: i64) -> Value {
    json!({"op": op, "player": player, member: lit(n)})
}
fn lose(player: Value, n: i64) -> Value {
    on_player("LOSE_LIFE", player, "amount", n)
}
fn gain_for(player: Value, n: i64) -> Value {
    on_player("GAIN_LIFE", player, "amount", n)
}
fn damage(recipients: Value, n: i64) -> Value {
    json!({"op": "DEAL_DAMAGE", "source": itself(), "recipients": recipients, "amount": lit(n)})
}
fn token(controller: Value, abilities: &[Value]) -> Value {
    json!({"op": "CREATE_TOKEN", "controller": controller, "count": lit(1),
        "inline": {"cardTypes": ["Creature"], "subtypes": ["Fish"], "colors": ["blue"],
            "power": 1, "toughness": 1, "abilities": abilities}})
}
fn keyword(name: &str, params: Value) -> Value {
    let mut k = json!({"kind": "KEYWORD", "abilityId": "k", "keyword": name});
    if !params.is_null() {
        k["params"] = params;
    }
    k
}
/// "Target player ..." as a free ability of the console.
fn at_player(id: &str, effect: Value) -> Value {
    button(id, &[a_player()], json!([effect]))
}
/// A one-off or lasting delayed trigger with an effect on the source, and its captures.
fn delayed(tally: &str, trigger: Value, captures: Value) -> Value {
    let mut d = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": false, "trigger": trigger,
        "effect": [counters(itself(), tally, 1)]});
    if !captures.is_null() {
        d["captures"] = captures;
    }
    d
}

// ---------------------------------------------------------------------------------------------
// Matches.

type Subjects<'a> = &'a [(&'a str, Value)];

/// The watched events that never have a player, so that `ALL_PLAYERS` is reported on them.
const WITHOUT_PLAYER: [&str; 1] = ["TAPPED"];

/// A watcher of `kind` for these subjects, with the two controls (`group` only where the event
/// has a player).
fn watcher(kind: &str, subjects: Subjects<'_>, extra: &[Value]) -> CardDefinitionDSL {
    let mut abilities = extra.to_vec();
    abilities.extend(subjects.iter().map(|(name, s)| tallied(name, kind, s)));
    if !WITHOUT_PLAYER.contains(&kind) {
        abilities.push(tallied("group", kind, &everyone()));
    }
    abilities.push(tallied("plain", kind, &Value::Null));
    card(WATCHER, "Artifact", &["Clue"], "{0}", json!(abilities))
}
/// A match in which every player has all of `cards` in hand; only consoles are in libraries.
fn table(seats: usize, cards: Vec<CardDefinitionDSL>, mut buttons: Vec<Value>) -> Game {
    let console = json!({"op": "AND", "conditions": [
        {"pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}},
        {"op": "NOT", "condition": has_subtype("Clue")},
        {"op": "NOT", "condition": has_subtype("Food")}]});
    let others = json!({"zones": ["LIBRARY"], "op": "NOT", "condition": console});
    buttons.push(button("fetch", &[], json!([move_to(others, "HAND")])));
    let mut g = Game::new(seats, cards, buttons);
    g.run("fetch", &[]);
    g
}
/// A match with this watcher on the battlefield.
fn watched(
    seats: usize,
    watcher: CardDefinitionDSL,
    mut cards: Vec<CardDefinitionDSL>,
    buttons: Vec<Value>,
) -> Game {
    cards.push(watcher);
    let mut g = table(seats, cards, buttons);
    g.take(WATCHER, None, &[]);
    g.settle();
    g
}
/// "You" and "an opponent".
fn both() -> Vec<(&'static str, Value)> {
    vec![("you", you()), ("rival", rivals())]
}
fn tally_on(g: &Game, card: &str, name: &str) -> i64 {
    let n = &g.permanent(card)["counters"][name];
    n.as_i64().unwrap_or_else(|| {
        assert!(n.is_null(), "{n}");
        0
    })
}
/// The new triggers on `card`, in the order of `names`, of what `act` does and lets resolve.
fn new_on(g: &mut Game, card: &str, names: &[&str], act: impl FnOnce(&mut Game)) -> Vec<i64> {
    let count = |g: &Game| -> Vec<i64> { names.iter().map(|n| tally_on(g, card, n)).collect() };
    let before = count(g);
    act(g);
    g.settle();
    let after = count(g);
    after.iter().zip(before).map(|(a, b)| a - b).collect()
}
/// The new triggers of the watcher for "you", "an opponent" and the two controls.
fn news(g: &mut Game, act: impl FnOnce(&mut Game)) -> Vec<i64> {
    new_on(g, WATCHER, &["you", "rival", "group", "plain"], act)
}
fn pressed(g: &mut Game, id: &str, aim: &[&str]) -> Vec<i64> {
    news(g, |g| g.run(id, aim))
}
/// `player` casts the free card `name` from its hand, when next it can.
fn cast_by(g: &mut Game, player: PlayerId, name: &str) {
    g.until("the priority of the caster", |g| {
        g.has_priority() && g.t.request().chooser == player && g.stack().is_empty()
    });
    let v = g.t.view();
    let hand = v["zones"]["hands"][format!("PLAYER_{}", player.get())].as_array();
    let ids: Vec<String> = hand
        .unwrap()
        .iter()
        .filter(|c| c["cardDefId"] == name)
        .map(|c| c["objectId"].as_str().unwrap().to_owned())
        .collect();
    let ChoicePayload::PriorityAction { actions, .. } = g.t.request().payload else {
        unreachable!()
    };
    let action = actions
        .iter()
        .find(|a| {
            matches!(a, R::InitiateCast { object, .. }
                if ids.contains(&format!("OBJ_{}", object.get())))
        })
        .unwrap_or_else(|| panic!("{player:?} cannot cast {name}: {actions:?}"))
        .clone();
    g.answer(action);
    while !g.has_priority() {
        g.step();
    }
    g.settle();
}
/// Attacks `player` with the creature `name`, in this turn's combat.
fn attack(g: &mut Game, name: &str, player: PlayerId) {
    g.until("the declaration of attackers", |g| {
        matches!(
            g.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        )
    });
    let attacks = vec![(g.id(name), ChoiceTarget::Player(player))];
    g.answer(R::SubmitAttackers { attacks });
}
/// Goes on from a save, in another engine.
fn restore(g: &mut Game) {
    let saved = g.t.engine.serialize_state(g.t.session).unwrap();
    let mut engine = RulesEngine::new();
    let session = engine.deserialize_state(&saved).unwrap();
    assert_eq!(engine.serialize_state(session).unwrap(), saved);
    (g.t.engine, g.t.session) = (engine, session);
}

// =============================================================================================
// Life events
// =============================================================================================

/// REQ-EVENT-002, REQ-DSL-006; CR 119.3, 109.5, 102.2, 603.2: "whenever you gain life" triggers
/// for its controller, "whenever an opponent gains life" for each opponent, and never the other
/// way round.
#[test]
fn req_event_002_cr_119_3_life_gain_of_you_and_of_an_opponent() {
    for seats in [2, 3] {
        let mut g = watched(
            seats,
            watcher("LIFE_GAINED", &both(), &[]),
            vec![],
            vec![at_player("gain", gain_for(target(0), 3))],
        );
        assert_eq!(pressed(&mut g, "gain", &["PLAYER_1"]), [1, 0, 1, 1]);
        for rival in &THREE[1..seats] {
            assert_eq!(pressed(&mut g, "gain", &[rival]), [0, 1, 1, 1], "{rival}");
        }
        assert_eq!((g.life(1), g.life(2)), (23, 23));
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 119.3, 109.5, 102.2: the same for a loss by an instruction.
#[test]
fn req_event_002_cr_109_5_life_loss_of_you_and_of_an_opponent() {
    for seats in [2, 3] {
        let mut g = watched(
            seats,
            watcher("LIFE_LOST", &both(), &[]),
            vec![],
            vec![at_player("lose", lose(target(0), 3))],
        );
        assert_eq!(pressed(&mut g, "lose", &["PLAYER_1"]), [1, 0, 1, 1]);
        for rival in &THREE[1..seats] {
            assert_eq!(pressed(&mut g, "lose", &[rival]), [0, 1, 1, 1], "{rival}");
        }
        assert_eq!((g.life(1), g.life(2)), (17, 17));
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 119.2, 120.3a: damage is a loss of life. The object of that
/// event is the source of the damage, here one that player 1 controls: it does not make an
/// opponent's loss player 1's.
#[test]
fn req_event_002_cr_120_3a_life_loss_from_damage() {
    for seats in [2, 3] {
        let mut g = watched(
            seats,
            watcher("LIFE_LOST", &both(), &[]),
            vec![],
            vec![at_player("burn", damage(target(0), 3))],
        );
        assert_eq!(pressed(&mut g, "burn", &["PLAYER_1"]), [1, 0, 1, 1]);
        for rival in &THREE[1..seats] {
            assert_eq!(pressed(&mut g, "burn", &[rival]), [0, 1, 1, 1], "{rival}");
        }
        assert_eq!((g.life(1), g.life(2)), (17, 17));
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 119.4: a payment of life is a loss of life, of the player who
/// pays.
#[test]
fn req_event_002_cr_119_4_payment_of_life() {
    let cost = json!([{"cost": "PAY_LIFE", "amount": lit(2)}]);
    // A cost of player 1, and one that the target may pay.
    let pay = json!({"kind": "ACTIVATED", "abilityId": "pay", "cost": cost,
        "effect": [counters(itself(), "charge", 1)]});
    let tax = json!({"op": "UNLESS", "payer": target(0), "cost": cost,
        "body": [counters(itself(), "charge", 1)]});
    let mut g = watched(
        2,
        watcher("LIFE_LOST", &both(), &[]),
        vec![],
        vec![pay, at_player("tax", tax)],
    );
    assert_eq!(pressed(&mut g, "pay", &[]), [1, 0, 1, 1]);
    assert_eq!((g.life(1), g.life(2)), (18, 20));
    assert_eq!(pressed(&mut g, "tax", &["PLAYER_2"]), [0, 1, 1, 1]);
    assert_eq!((g.life(1), g.life(2)), (18, 18));
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2c, 102.2: "whenever an opponent loses life" triggers once
/// for each opponent when several lose life at once, and never for its controller.
#[test]
fn req_event_002_cr_603_2c_each_opponent_that_loses_life_at_once() {
    let subjects = both();
    for (seats, others) in [(2, 1), (3, 2)] {
        let mut g = watched(
            seats,
            watcher("LIFE_LOST", &subjects, &[]),
            vec![],
            vec![
                button("rivals", &[], json!([lose(rivals(), 1)])),
                button("all", &[], json!([lose(everyone(), 1)])),
                button("burn", &[], json!([damage(rivals(), 1)])),
                button("fire", &[], json!([damage(everyone(), 1)])),
                button("me", &[], json!([lose(you(), 1)])),
            ],
        );
        let all = others + 1;
        for (id, own, theirs) in [
            ("rivals", 0, others),
            ("all", 1, others),
            ("burn", 0, others),
            ("fire", 1, others),
            ("me", 1, 0),
        ] {
            let total = own + theirs;
            assert!(total <= all);
            assert_eq!(
                pressed(&mut g, id, &[]),
                [own, theirs, total, total],
                "{id} with {seats} seats"
            );
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 119.9, 120.8: a gain of 0 life and 0 damage are no events.
#[test]
fn req_event_002_cr_119_9_nothing_gained_or_lost_triggers_nothing() {
    for (kind, id, act) in [
        ("LIFE_GAINED", "gain", gain_for as fn(Value, i64) -> Value),
        ("LIFE_LOST", "burn", damage),
    ] {
        let mut g = watched(
            2,
            watcher(kind, &both(), &[]),
            vec![],
            vec![
                at_player("none", act(target(0), 0)),
                at_player(id, act(target(0), 1)),
            ],
        );
        for player in &THREE[..2] {
            assert_eq!(pressed(&mut g, "none", &[player]), [0; 4], "{kind}");
        }
        assert_eq!((g.life(1), g.life(2)), (20, 20));
        assert_eq!(pressed(&mut g, id, &["PLAYER_1"]), [1, 0, 1, 1], "{kind}");
        assert_eq!(pressed(&mut g, id, &["PLAYER_2"]), [0, 1, 1, 1], "{kind}");
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 120.3a, 120.3b: damage by a source with infect gives poison
/// counters and is no loss of life; by one without it is.
#[test]
fn req_event_002_cr_120_3b_infect_damage_is_no_life_loss() {
    let hit = at_player("hit", damage(target(0), 2));
    let source = |id: &str, extra: &[Value]| {
        let abilities: Vec<_> = extra.iter().chain([&hit]).cloned().collect();
        card(id, "Artifact", &["Clue"], "{0}", json!(abilities))
    };
    let cards = vec![
        source("test.infect", &[keyword("INFECT", Value::Null)]),
        source("test.clean", &[]),
    ];
    let mut g = watched(2, watcher("LIFE_LOST", &both(), &[]), cards, vec![]);
    for name in ["test.infect", "test.clean"] {
        g.take(name, None, &[]);
        g.settle();
    }
    for (i, expected) in [(0, [1, 0, 1, 1]), (1, [0, 1, 1, 1])] {
        let aim = [THREE[i]];
        let infected = news(&mut g, |g| g.take("test.infect", Some("hit"), &aim));
        assert_eq!(infected, [0; 4], "{aim:?}");
        let player = &g.t.view()["players"][i];
        assert_eq!(
            (&player["life"], &player["counters"]["poison"]),
            (&json!(20), &json!(2))
        );
        let hurt = news(&mut g, |g| g.take("test.clean", Some("hit"), &aim));
        assert_eq!(hurt, expected, "{aim:?}");
        assert_eq!(g.life(i + 1), 18);
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 119.5, 119.9: setting a life total is a gain or a loss of the
/// difference, and nothing when there is none.
#[test]
fn req_event_002_cr_119_5_set_life_total_is_a_gain_or_a_loss() {
    let set = |id: &str, n| at_player(id, on_player("SET_LIFE", target(0), "amount", n));
    for (kind, gains) in [("LIFE_GAINED", true), ("LIFE_LOST", false)] {
        let mut g = watched(
            2,
            watcher(kind, &both(), &[]),
            vec![],
            vec![set("high", 25), set("low", 10)],
        );
        for (player, expected) in [("PLAYER_1", [1, 0, 1, 1]), ("PLAYER_2", [0, 1, 1, 1])] {
            for (id, up) in [("high", true), ("low", false)] {
                let want = if up == gains { expected } else { [0; 4] };
                assert_eq!(pressed(&mut g, id, &[player]), want, "{kind} {id} {player}");
                // The total is there already.
                assert_eq!(
                    pressed(&mut g, id, &[player]),
                    [0; 4],
                    "{kind} {id} {player}"
                );
            }
        }
        assert_eq!((g.life(1), g.life(2)), (10, 10));
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 303.4b: "whenever enchanted player loses life" (or gains life)
/// follows the player the Aura is attached to, whoever that is, and no other.
#[test]
fn req_event_002_cr_303_4b_player_enchanted_by_the_aura() {
    let subjects = [
        ("enchanted", reference("ENCHANTED")),
        ("attached", reference("ATTACHED_TO")),
    ];
    let names = ["enchanted", "attached", "plain"];
    for (kind, act) in [
        ("LIFE_LOST", damage as fn(Value, i64) -> Value),
        ("LIFE_GAINED", gain_for),
    ] {
        for host in THREE {
            let enchant = keyword("ENCHANT", json!({"object": {"player": true}}));
            let mut aura = watcher(kind, &subjects, &[enchant]);
            aura.faces[0].card_types = vec!["Enchantment".into()];
            aura.faces[0].subtypes = vec!["Aura".into()];
            let buttons = vec![at_player("act", act(target(0), 1))];
            let mut g = table(3, vec![aura.seal().unwrap()], buttons);
            g.take(WATCHER, None, &[host]);
            g.settle();
            for player in THREE {
                let hits = i64::from(player == host);
                let seen = new_on(&mut g, WATCHER, &names, |g| g.run("act", &[player]));
                assert_eq!(seen, [hits, hits, 1], "{kind} {player}, attached to {host}");
            }
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 109.5, 102.2: "you" is the controller of the source when the
/// event happens, and "an opponent" one of that player's opponents. The owner stays the same.
#[test]
fn req_event_002_cr_109_5_you_after_a_control_change() {
    let mut subjects = both();
    subjects.push(("owner", reference("OWNER")));
    let names = ["you", "rival", "owner", "plain"];
    let seize = json!({"op": "GAIN_CONTROL", "player": target(0), "duration": {"kind": "PERMANENT"},
        "objects": {"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"name": "Clue"}}});
    for kind in ["LIFE_GAINED", "LIFE_LOST"] {
        let act = if kind == "LIFE_LOST" { lose } else { gain_for };
        let relic = watcher(kind, &subjects, &[]);
        let buttons = vec![
            at_player("seize", seize.clone()),
            at_player("act", act(target(0), 1)),
        ];
        for route in [&["PLAYER_2", "PLAYER_1"][..], &["PLAYER_3"]] {
            let mut g = watched(3, relic.clone(), vec![], buttons.clone());
            for &controller in route {
                g.run("seize", &[controller]);
                assert_eq!(g.permanent(WATCHER)["controllerId"], controller);
                for player in THREE {
                    let own = i64::from(player == controller);
                    let owner = i64::from(player == "PLAYER_1");
                    let seen = new_on(&mut g, WATCHER, &names, |g| g.run("act", &[player]));
                    assert_eq!(
                        seen,
                        [own, 1 - own, owner, 1],
                        "{kind} {player}, controlled by {controller}"
                    );
                }
            }
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2: "the active player" is the one whose turn it is.
#[test]
fn req_event_002_cr_603_2_active_player() {
    let subjects = [("active", reference("ACTIVE_PLAYER")), ("you", you())];
    let names = ["active", "you", "plain"];
    let mut g = watched(
        3,
        watcher("LIFE_LOST", &subjects, &[]),
        vec![],
        vec![at_player("lose", lose(target(0), 1))],
    );
    for (n, turn) in (1..).zip(THREE) {
        if n > 1 {
            g.main_of(PlayerId::new(n));
        }
        for player in THREE {
            let seen = new_on(&mut g, WATCHER, &names, |g| g.run("lose", &[player]));
            assert_eq!(g.t.view()["turnInfo"]["activePlayerId"], turn);
            let own = i64::from(player == "PLAYER_1");
            assert_eq!(
                seen,
                [i64::from(player == turn), own, 1],
                "{player} in {turn}"
            );
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2: "defending player" is the player whom the source, an
/// attacking creature, attacks; it matches nobody before the attack.
#[test]
fn req_event_002_cr_603_2_defending_player() {
    let names = ["defending", "plain"];
    for defender in [P2, P3] {
        let subjects = [("defending", reference("DEFENDING_PLAYER"))];
        let mut raider = watcher("LIFE_LOST", &subjects, &[keyword("HASTE", Value::Null)]);
        raider.faces[0].card_types = vec!["Creature".into()];
        raider.faces[0].subtypes = vec![];
        raider.faces[0].power = Some(serde_json::from_value(lit(2)).unwrap());
        raider.faces[0].toughness = Some(serde_json::from_value(lit(2)).unwrap());
        let mut g = watched(
            3,
            raider.seal().unwrap(),
            vec![],
            vec![at_player("lose", lose(target(0), 1))],
        );
        for player in THREE {
            let seen = new_on(&mut g, WATCHER, &names, |g| g.run("lose", &[player]));
            assert_eq!(seen, [0, 1], "{player} before combat");
        }
        attack(&mut g, WATCHER, defender);
        for player in THREE {
            let hits = i64::from(player == format!("PLAYER_{}", defender.get()));
            let seen = new_on(&mut g, WATCHER, &names, |g| g.run("lose", &[player]));
            assert_eq!(seen, [hits, 1], "{player}, {defender:?} attacked");
        }
        // Combat damage of the source itself.
        let life = g.life(defender.get() as usize);
        let seen = new_on(&mut g, WATCHER, &names, |g| {
            g.until("combat damage", |g| {
                g.life(defender.get() as usize) == life - 2 && g.has_priority()
            });
        });
        assert_eq!(seen, [1, 1], "combat damage to {defender:?}");
    }
}

/// The watcher remembers `player` as its choice `it`.
fn remember(g: &mut Game, player: &str) {
    let player = PlayerId::new(player["PLAYER_".len()..].parse().unwrap());
    let request = SandboxRequest {
        command: SandboxCommand::MutatePermanent {
            object: g.id(WATCHER),
            mutations: vec![PermanentMutation::SetMemoryChoice {
                key: "it".into(),
                value: ChoiceValue::Player(player),
            }],
        },
        run_sba_and_triggers_after: false,
    };
    g.t.engine
        .execute_sandbox_command(g.t.session, &request)
        .unwrap();
}
/// "Whenever `subject` loses life" triggers for the player that its source remembers, and only
/// for that one, in a live match.
fn follows_the_remembered_player(subject: &Value) {
    // The control: the effect of an ability of the source names the player it remembers.
    let probe = button("probe", &[], json!([gain_for(keyed("REMEMBERED"), 1)]));
    let watcher = watcher("LIFE_LOST", &[("stored", subject.clone())], &[probe]);
    let names = ["stored", "plain"];
    let start = || {
        let buttons = vec![at_player("lose", lose(target(0), 1))];
        watched(3, watcher.clone(), vec![], buttons)
    };
    let losses = |g: &mut Game, host: &str| {
        for player in THREE {
            let hits = i64::from(player == host);
            let seen = new_on(g, WATCHER, &names, |g| g.run("lose", &[player]));
            assert_eq!(seen, [hits, 1], "{subject}: {player}, remembered {host}");
        }
    };
    losses(&mut start(), "nobody");
    for host in THREE {
        let mut g = start();
        remember(&mut g, host);
        g.take(WATCHER, Some("probe"), &[]);
        g.settle();
        let gained = THREE.map(|p| 20 + i64::from(p == host));
        assert_eq!([1, 2, 3].map(|n| g.life(n)), gained, "remembered {host}");
        losses(&mut g, host);
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2: "whenever that player loses life", for the player whom the
/// source remembers.
#[test]
fn req_event_002_cr_603_2_player_remembered_by_the_source() {
    follows_the_remembered_player(&keyed("REMEMBERED"));
}

// =============================================================================================
// Other events with a player
// =============================================================================================

/// REQ-EVENT-002, REQ-DSL-006; CR 121.1, 701.9a, 701.17a, 701.21a, 109.5, 102.2: "whenever you
/// draw a card", "whenever an opponent discards a card" and so on: the player who acts matches.
#[test]
fn req_event_002_cr_121_1_player_who_draws_discards_mills_or_sacrifices() {
    let count = |op: &str| on_player(op, target(0), "count", 1);
    let sacrifice = json!({"op": "SACRIFICE", "player": target(0), "selector": creatures(),
        "count": lit(1)});
    for (kind, act) in [
        ("DRAWN", json!([count("DRAW")])),
        ("DISCARDED", json!([count("DISCARD")])),
        ("MILLED", json!([count("MILL")])),
        ("SACRIFICED", json!([token(target(0), &[]), sacrifice])),
    ] {
        for seats in [2, 3] {
            let mut g = watched(
                seats,
                watcher(kind, &both(), &[]),
                vec![],
                vec![button("act", &[a_player()], act.clone())],
            );
            assert_eq!(
                pressed(&mut g, "act", &["PLAYER_1"]),
                [1, 0, 1, 1],
                "{kind}"
            );
            for rival in &THREE[1..seats] {
                let seen = pressed(&mut g, "act", &[rival]);
                assert_eq!(seen, [0, 1, 1, 1], "{kind} {rival}");
            }
        }
    }
}

/// `player` cycles the card `name` from its hand, when next it can.
fn cycled_by(g: &mut Game, player: usize, name: &str) {
    let chooser = PlayerId::new(player as u64);
    g.until("the priority of the player", |g| {
        g.has_priority() && g.t.request().chooser == chooser && g.stack().is_empty()
    });
    let v = g.t.view();
    let hand = v["zones"]["hands"][format!("PLAYER_{player}")].as_array();
    let card = hand.unwrap().iter().find(|c| c["cardDefId"] == name);
    let id = card.expect("the card is in hand")["objectId"].clone();
    let ChoicePayload::PriorityAction { actions, .. } = g.t.request().payload else {
        unreachable!()
    };
    let action = actions
        .iter()
        .find(|a| matches!(a, R::Activate { object, .. } if id == format!("OBJ_{}", object.get())));
    g.answer(action.expect("cycling is offered").clone());
    while !g.has_priority() {
        g.step();
    }
    g.settle();
}

/// REQ-EVENT-002, REQ-DSL-006, REQ-ING-010; CR 702.29c, 702.29d, 701.9a, 109.5, 102.2: "whenever
/// you cycle a card" and "whenever an opponent cycles a card" trigger for the player who cycled.
/// One cycling is one discard too; a card that is only discarded is not cycled. "When you cycle
/// this card" still follows the card.
#[test]
fn req_event_002_cr_702_29d_player_who_cycles() {
    for subject in [you(), rivals(), everyone(), itself(), Value::Null] {
        check(
            true,
            &format!("{subject} on CYCLED"),
            &matcher("CYCLED", &subject),
        );
    }
    const OWN: i64 = 10;
    let cycler = |id: &str| {
        let free = json!({"cost": {"cost": "PAY_MANA", "mana": "{0}"}});
        let own = triggered("own", event("CYCLED", &itself()), json!([gain(lit(OWN))]));
        let abilities = json!([keyword("CYCLING", free), own]);
        card(id, "Creature", &[], "{0}", abilities)
    };
    let discards = [
        tallied("dropyou", "DISCARDED", &you()),
        tallied("droprival", "DISCARDED", &rivals()),
        tallied("drop", "DISCARDED", &Value::Null),
    ];
    let names = [
        "you",
        "rival",
        "group",
        "plain",
        "dropyou",
        "droprival",
        "drop",
    ];
    for seats in [2, 3] {
        let mut g = watched(
            seats,
            watcher("CYCLED", &both(), &discards),
            vec![cycler("test.wheel"), cycler("test.spare")],
            vec![at_player(
                "toss",
                on_player("DISCARD", target(0), "count", 100),
            )],
        );
        for player in 1..=seats {
            let what = format!("player {player} of {seats}");
            let (own, theirs) = if player == 1 { (1, 0) } else { (0, 1) };
            let seen = new_on(&mut g, WATCHER, &names, |g| {
                cycled_by(g, player, "test.wheel");
            });
            assert_eq!(seen, [own, theirs, 1, 1, own, theirs, 1], "{what} cycles");
            assert_eq!(g.held("graveyards", player, "test.wheel"), 1, "{what}");
            // Its own ability triggers once; that of the other card, still in hand, does not.
            assert_eq!(g.life(player), 20 + OWN, "{what} cycles");

            // Another card with cycling is discarded by an effect, with the rest of the hand.
            let hand = g.t.view()["zones"]["hands"][THREE[player - 1]].clone();
            let n = hand.as_array().unwrap().len() as i64;
            let seen = new_on(&mut g, WATCHER, &names, |g| {
                g.run("toss", &[THREE[player - 1]]);
            });
            assert_eq!(
                seen,
                [0, 0, 0, 0, own * n, theirs * n, n],
                "{what} discards {n}"
            );
            assert_eq!(g.held("graveyards", player, "test.spare"), 1, "{what}");
            assert_eq!(g.life(player), 20 + OWN, "{what} discards");
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 112.2, 109.5, 102.2: "whenever you cast a spell" and "whenever
/// an opponent casts a spell".
#[test]
fn req_event_002_cr_112_2_player_who_casts() {
    for seats in [2, 3] {
        let spell = json!([{"kind": "SPELL", "abilityId": "s", "effect": [gain(lit(1))]}]);
        let spell = card("test.spell", "Instant", &[], "{0}", spell);
        let mut g = watched(seats, watcher("CAST", &both(), &[]), vec![spell], vec![]);
        for (n, player) in (1..).zip(&THREE[..seats]) {
            let expected = if n == 1 { [1, 0, 1, 1] } else { [0, 1, 1, 1] };
            let seen = news(&mut g, |g| cast_by(g, PlayerId::new(n), "test.spell"));
            assert_eq!(seen, expected, "{player}");
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2: a delayed trigger on the life loss of the player captured
/// when it was made.
#[test]
fn req_event_002_cr_603_2_delayed_trigger_of_a_captured_player() {
    let plan = |id: &str, captured: Value| {
        let bound = delayed(
            "captured",
            on_event("LIFE_LOST", bound("$p")),
            json!({"$p": captured}),
        );
        let plain = delayed("plain", event("LIFE_LOST", &Value::Null), Value::Null);
        let slots = if captured == target(0) {
            vec![a_player()]
        } else {
            vec![]
        };
        button(id, &slots, json!([bound, plain]))
    };
    let names = ["captured", "plain"];
    let of_me = plan("me", you());
    let of_target = plan("plan", target(0));
    let cases = [
        ("me", "PLAYER_1"),
        ("plan", "PLAYER_1"),
        ("plan", "PLAYER_2"),
        ("plan", "PLAYER_3"),
    ];
    for (id, captured) in cases {
        for act in [lose as fn(Value, i64) -> Value, damage] {
            let mut g = Game::new(
                3,
                vec![],
                vec![
                    of_me.clone(),
                    of_target.clone(),
                    at_player("act", act(target(0), 1)),
                ],
            );
            let aim = [captured];
            g.run(id, if id == "me" { &[] } else { &aim });
            for player in THREE {
                let hits = i64::from(player == captured);
                let seen = new_on(&mut g, CONSOLE, &names, |g| g.run("act", &[player]));
                assert_eq!(seen, [hits, 1], "{id}: {player}, captured {captured}");
            }
        }
    }
}

/// REQ-EVENT-002, REQ-DSL-006; CR 603.2: "when you cast this spell" (SELF on CAST) triggers for that
/// spell alone, and "when you draw this card" (SELF on DRAWN) for that card alone. MIRACLE itself is
/// covered by `spec_api_miracle.rs`.
#[test]
fn req_event_002_cr_603_2_self_is_still_the_spell_or_the_card() {
    let mut cast = triggered("c", on_event("CAST", itself()), json!([gain(lit(5))]));
    cast["functionsIn"] = json!(["STACK"]);
    let mut drawn = triggered("d", on_event("DRAWN", itself()), json!([gain(lit(7))]));
    drawn["functionsIn"] = json!(["HAND"]);
    let spell = card("test.herald", "Artifact", &["Clue"], "{0}", json!([cast]));
    let other = card("test.other", "Artifact", &["Clue"], "{0}", json!([]));
    let letter = card("test.letter", "Artifact", &["Food"], "{0}", json!([drawn]));
    let letters = json!({"zones": ["HAND"], "op": "AND", "conditions": [
        has_subtype("Food"), {"pred": "OWNED_BY", "player": you()}]});
    let mut on_top = move_to(letters, "LIBRARY");
    on_top["position"] = json!("TOP");
    let draw = on_player("DRAW", you(), "count", 1);
    let mut g = table(
        2,
        vec![spell, other, letter],
        vec![
            button("letter", &[], json!([on_top, draw])),
            button("draw", &[], json!([draw])),
        ],
    );
    for (name, gained) in [("test.other", 0), ("test.herald", 5)] {
        let life = g.life(1);
        g.take(name, None, &[]);
        g.settle();
        assert_eq!(g.life(1) - life, gained, "{name}");
    }
    for (id, gained) in [("letter", 7), ("draw", 0)] {
        let life = g.life(1);
        g.run(id, &[]);
        assert_eq!(g.life(1) - life, gained, "{id}");
    }
    assert_eq!(g.life(2), 20);
}

/// REQ-EVENT-002, REQ-DSL-006; CR 120.1, 120.3a: the object of a life loss is the source of the
/// damage, so object subjects match that source, not a player, and nothing for other losses.
#[test]
fn req_event_002_cr_120_1_object_subject_of_a_life_loss_is_the_damage_source() {
    let hit = at_player("hit", damage(target(0), 1));
    let subjects = [
        ("self", itself()),
        ("artifact", of_type("Artifact")),
        ("creature", of_type("Creature")),
    ];
    let mut g = watched(
        2,
        watcher("LIFE_LOST", &subjects, std::slice::from_ref(&hit)),
        vec![],
        vec![hit, at_player("lose", lose(target(0), 1))],
    );
    let names = ["self", "artifact", "creature", "plain"];
    for player in &THREE[..2] {
        for (card, id, expected) in [
            (WATCHER, "hit", [1, 1, 0, 1]),
            (CONSOLE, "hit", [0, 1, 0, 1]),
            (CONSOLE, "lose", [0, 0, 0, 1]),
        ] {
            let seen = new_on(&mut g, WATCHER, &names, |g| {
                g.take(card, Some(id), &[player])
            });
            assert_eq!(seen, expected, "{card} {id} {player}");
        }
    }
}

/// REQ-DSL-006, REQ-EVENT-002; CR 120.1: a player reference on ENTERS, ZONE_CHANGE or
/// DAMAGE_DEALT names nobody of that event, also when the same event is a token's creation and has
/// a player as TOKEN_CREATED. That player is the one whose spell creates the token (CR 111.2),
/// whoever controls it. The cards are reported, so the match only admits them with a warning.
#[test]
fn req_event_002_cr_120_1_events_of_objects_never_match_a_player() {
    let watch = |id: &str, kind: &str, subject: Value| {
        card(
            id,
            "Artifact",
            &[],
            "{0}",
            json!([tallied("seen", kind, &subject)]),
        )
    };
    let act = sorcery(
        "test.act",
        Value::Null,
        json!([
            token(you(), &[]),
            token(rivals(), &[]),
            damage(everyone(), 1)
        ]),
        &[],
    );
    // Player 2 casts these: its token enters under its own control, or under player 1's.
    let instant = |id: &str, controller: Value| {
        let effect = json!([token(controller, &[]), damage(everyone(), 1)]);
        let spell = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
        card(id, "Instant", &[], "{0}", spell)
    };
    let mut cards = vec![
        act,
        instant("test.keep", you()),
        instant("test.give", rivals()),
    ];
    let mut watchers = vec![];
    for kind in ["ENTERS", "ZONE_CHANGE", "DAMAGE_DEALT", "TOKEN_CREATED"] {
        for (name, subject) in [("you", you()), ("rival", rivals()), ("plain", Value::Null)] {
            let id = format!("test.{}_{name}", kind.to_lowercase());
            cards.push(watch(&id, kind, subject));
            watchers.push((id, kind, name));
        }
    }
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(cards.clone());
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = base::cfg();
    config.format.banlist_ref = None;
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = cards.len() as u32;
    config.format.card_policy.on_unsupported = PolicyAction::Warn;
    config.starting_player = Some(P1);
    let list: Vec<_> = cards.iter().map(|c| (c.card_def_id.as_str(), 1)).collect();
    config.decks = vec![base::deck(&list); 2];
    let session = base::start(&mut engine, config, 7);
    let mut t = Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    t.advance_to(1, "MAIN");
    for (id, ..) in &watchers {
        t.act(id, None);
    }
    let seen = |t: &Table| -> Vec<i64> {
        let all = watchers.iter().map(|(id, ..)| {
            let o = t.objects("battlefield", id);
            o[0]["counters"]["seen"].as_i64().unwrap_or(0)
        });
        all.collect()
    };
    // The tokens under the control of each player.
    let tokens = |t: &Table| {
        let v = t.view();
        let all = v["zones"]["battlefield"].as_array().unwrap();
        ["PLAYER_1", "PLAYER_2"].map(|p| {
            let fish = json!(["Fish"]);
            let own = all.iter().filter(|o| {
                o["controllerId"] == p && o["evaluatedCharacteristics"]["subtypes"] == fish
            });
            own.count()
        })
    };
    for (spell, caster, board, created) in [
        ("test.act", P1, [1, 1], 2),
        ("test.keep", P2, [1, 2], 1),
        ("test.give", P2, [2, 2], 1),
    ] {
        let before = seen(&t);
        if caster == P1 {
            t.act(spell, None);
        } else {
            rival_casts(&mut t, spell);
        }
        assert_eq!(tokens(&t), board, "{spell}");
        let news = seen(&t).into_iter().zip(before).map(|(a, b)| a - b);
        for ((id, kind, name), new) in watchers.iter().zip(news) {
            let creator = if caster == P1 { "you" } else { "rival" };
            let expected = match (*kind, *name) {
                // Each spell damages both players.
                ("DAMAGE_DEALT", "plain") => 2,
                (_, "plain") => created,
                ("TOKEN_CREATED", name) if name == creator => created,
                _ => 0,
            };
            if (*kind, *name) == ("ZONE_CHANGE", "plain") {
                // The spell itself also changes zones.
                assert!(new >= expected, "{id}, {spell}: {new}");
            } else {
                assert_eq!(new, expected, "{id}, {spell}");
            }
        }
    }
}
/// Player 2 casts the free instant `name` in player 1's turn, and it resolves.
fn rival_casts(t: &mut Table, name: &str) {
    let open = |t: &Table, player: PlayerId| {
        let q = t.request();
        q.chooser == player
            && matches!(q.payload, ChoicePayload::PriorityAction { .. })
            && t.view()["zones"]["stack"] == json!([])
    };
    while !open(t, P2) {
        t.step();
    }
    let v = t.view();
    let hand = v["zones"]["hands"]["PLAYER_2"].as_array().unwrap();
    let card = hand.iter().find(|c| c["cardDefId"] == name).unwrap();
    let ChoicePayload::PriorityAction { actions, .. } = t.request().payload else {
        unreachable!()
    };
    let action = actions.iter().find(|a| {
        matches!(a, R::InitiateCast { object, .. }
            if card["objectId"] == format!("OBJ_{}", object.get()))
    });
    t.answer(action.expect("the instant is offered").clone());
    while !open(t, P1) {
        t.step();
    }
    assert_eq!(t.view()["turnInfo"]["turnNumber"], 1);
}

// =============================================================================================
// Registration
// =============================================================================================

const SUBJECT_CARD: &str = "test.subject";

/// A card with these abilities, written against the rules baseline.
fn definition(abilities: Value) -> CardDefinitionDSL {
    baseline(card(SUBJECT_CARD, "Artifact", &[], "{0}", abilities))
}
fn baseline(mut d: CardDefinitionDSL) -> CardDefinitionDSL {
    d.source.rules_baseline = RULES_BASELINE.into();
    d.seal().unwrap()
}
/// Whether the registry supports the card. A card that it does not is UNSUPPORTED, with a fault,
/// and refused as a client override; a card that it does has no fault and is a fine override.
fn supported(def: &CardDefinitionDSL) -> bool {
    let id = &def.card_def_id;
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![def.clone()]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let entries = engine.get_card_support_report();
    let entry = entries.iter().find(|e| &e.card_def_id == id);
    let faults = entry.map_or(0, |e| e.faults.len());
    let unsupported = entry.is_some_and(|e| e.status == SupportStatus::Unsupported);
    assert_eq!(unsupported, faults > 0, "{entry:?}");

    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![definition(json!([]))]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let change = CardOverride {
        source_id: id.clone(),
        rules_text_hash: def.source.rules_text_hash.clone(),
        override_source: Some("test".into()),
        change: Change::Definition(Box::new(def.clone())),
        tests: vec![],
    };
    let report = engine.register_card_overrides(vec![change]);
    assert_eq!(
        !report.rejected.is_empty(),
        unsupported,
        "{report:?} {entries:?}"
    );
    let effective = engine.card_definition(id).unwrap();
    assert_eq!(effective.faces[0].abilities.is_empty(), unsupported);
    !unsupported
}
/// A card with one trigger on `kind` and `subject`.
fn matcher(kind: &str, subject: &Value) -> CardDefinitionDSL {
    definition(json!([tallied("t", kind, subject)]))
}
#[track_caller]
fn check(expected: bool, what: &str, def: &CardDefinitionDSL) {
    let got = supported(def);
    assert_eq!(got, expected, "supported: {what}");
}

const LIFE: [&str; 2] = ["LIFE_GAINED", "LIFE_LOST"];
const PLAYER_ONLY: [&str; 6] = [
    "CONTROLLER",
    "OWNER",
    "ACTIVE_PLAYER",
    "DEFENDING_PLAYER",
    "THAT_PLAYER",
    "EACH_OPPONENT",
];

/// REQ-ING-010, REQ-DSL-006: a reference that nothing supplies when a life event is matched is
/// reported.
#[test]
fn req_ing_010_life_subject_that_nothing_supplies_is_reported() {
    for kind in LIFE {
        for subject in [reference("THAT_PLAYER"), target(0), bound("$p")] {
            check(
                false,
                &format!("{subject} on {kind}"),
                &matcher(kind, &subject),
            );
        }
    }
}

/// REQ-ING-010, REQ-DSL-006: these are never supplied when an event is matched, whatever the event.
#[test]
fn req_ing_010_subject_that_nothing_supplies_is_reported_on_every_event() {
    for kind in EventKind::ALL {
        let kind = kind.as_str();
        // The control: the event itself is supported.
        check(true, kind, &matcher(kind, &Value::Null));
        for subject in [reference("THAT_PLAYER"), target(0), bound("$p")] {
            check(
                false,
                &format!("{subject} on {kind}"),
                &matcher(kind, &subject),
            );
        }
    }
}

/// REQ-ING-010, REQ-DSL-006, REQ-EVENT-002; CR 607.1: a link of the source can supply both LINKED
/// and CHOSEN, so a card that uses one as a subject is supported, and it triggers for the linked
/// object only: the source of the damage that made a player lose life (CR 120.1), or the permanent
/// that became tapped. Without a link they match nothing.
///
/// No instruction, keyword or sandbox command of the public API links a *player* so that either
/// reference names it. So nothing is claimed here about either one on LIFE_GAINED and the other
/// events that never have an object.
#[test]
fn req_ing_010_chosen_and_linked_subjects_are_reported_or_work() {
    let subjects = [("linked", keyed("LINKED")), ("chosen", keyed("CHOSEN"))];
    let names = ["linked", "chosen", "plain"];
    let hit = at_player("hit", damage(target(0), 1));
    let tap = button(
        "tap",
        &[],
        json!([{"op": "TAP_OR_UNTAP", "action": "TAP", "objects": itself()}]),
    );
    for (kind, ability, aim) in [
        ("LIFE_LOST", "hit", &["PLAYER_2"][..]),
        ("TAPPED", "tap", &[][..]),
    ] {
        for (name, subject) in &subjects {
            check(true, &format!("{name} on {kind}"), &matcher(kind, subject));
        }
        let mut link = button(
            "link",
            &[],
            json!([{"op": "REMEMBER", "key": "it", "into": "LINKED", "objects": kin("Food")}]),
        );
        link["linkIds"] = json!(["it"]);
        // Two of the same: the snack gets linked, the other source does not.
        let source = |id: &str, kin: &str| {
            let abilities = json!([hit, tap]);
            card(id, "Artifact", &[kin], "{0}", abilities)
        };
        let cards = vec![source("test.snack", "Food"), source("test.other", "Clue")];
        for (used, hits) in [("test.snack", 1), ("test.other", 0)] {
            let watcher = watcher(kind, &subjects, std::slice::from_ref(&link));
            let mut g = watched(2, watcher, cards.clone(), vec![]);
            for name in ["test.snack", "test.other"] {
                g.take(name, None, &[]);
                g.settle();
            }
            let act =
                |g: &mut Game| new_on(g, WATCHER, &names, |g| g.take(used, Some(ability), aim));
            // A permanent becomes tapped once only, so that event is not tried without the link.
            if kind == "LIFE_LOST" {
                assert_eq!(act(&mut g), [0, 0, 1], "{kind} by {used}, no link");
            }
            g.take(WATCHER, Some("link"), &[]);
            g.settle();
            assert_eq!(act(&mut g), [hits, hits, 1], "{kind} by {used}");
        }
    }
}

/// REQ-ING-010, REQ-DSL-006: a reference that only names a player is reported on an event that has
/// no player as its subject.
#[test]
fn req_ing_010_player_reference_on_an_event_of_objects_is_reported() {
    for kind in [
        "ENTERS",
        "ZONE_CHANGE",
        "DAMAGE_DEALT",
        "DIES",
        "ATTACKS",
        "TAPPED",
    ] {
        for name in PLAYER_ONLY {
            check(
                false,
                &format!("{name} on {kind}"),
                &matcher(kind, &reference(name)),
            );
        }
        for subject in [itself(), creatures(), Value::Null] {
            check(
                true,
                &format!("{subject} on {kind}"),
                &matcher(kind, &subject),
            );
        }
    }
}

/// REQ-ING-010, REQ-DSL-006: a group of players is reported on an event that never has a player.
#[test]
fn req_ing_010_player_group_on_an_event_without_a_player_is_reported() {
    for kind in WITHOUT_PLAYER {
        let what = format!("ALL_PLAYERS on {kind}");
        check(false, &what, &matcher(kind, &everyone()));
        check(true, kind, &matcher(kind, &Value::Null));
    }
}

/// REQ-ING-010, REQ-DSL-006: events that never have an object cannot match a selector that only
/// names one; a player reference is fine there.
#[test]
fn req_ing_010_object_subject_on_an_event_of_players_is_reported() {
    for kind in ["LIFE_GAINED", "SCRY"] {
        for subject in [
            itself(),
            reference("SOURCE_LKI"),
            reference("EQUIPPED"),
            creatures(),
            json!({"zones": ["BATTLEFIELD"]}),
        ] {
            check(
                false,
                &format!("{subject} on {kind}"),
                &matcher(kind, &subject),
            );
        }
        for subject in [you(), rivals(), everyone(), Value::Null] {
            check(
                true,
                &format!("{subject} on {kind}"),
                &matcher(kind, &subject),
            );
        }
    }
}

/// REQ-ING-010, REQ-DSL-006: what can match is not reported.
#[test]
fn req_ing_010_subjects_that_can_match_are_supported() {
    let players = [
        you(),
        rivals(),
        reference("OWNER"),
        reference("ACTIVE_PLAYER"),
        reference("DEFENDING_PLAYER"),
        reference("ENCHANTED"),
        reference("ATTACHED_TO"),
        keyed("REMEMBERED"),
        everyone(),
        Value::Null,
    ];
    let kinds = ["DRAWN", "DISCARDED", "MILLED", "SACRIFICED", "CAST"];
    for kind in LIFE.iter().chain(&kinds) {
        for subject in &players {
            check(
                true,
                &format!("{subject} on {kind}"),
                &matcher(kind, subject),
            );
        }
    }
    // The object of a life loss is the source of the damage (CR 120.1).
    for subject in [
        itself(),
        reference("SOURCE_LKI"),
        reference("EQUIPPED"),
        creatures(),
    ] {
        check(
            true,
            &format!("{subject} on LIFE_LOST"),
            &matcher("LIFE_LOST", &subject),
        );
    }
    for (kind, zone) in [("CAST", "STACK"), ("DRAWN", "HAND")] {
        let mut own = tallied("t", kind, &itself());
        own["functionsIn"] = json!([zone]);
        check(true, kind, &definition(json!([own])));
    }
}

/// `trigger` in every place of a definition that can hold one.
fn places(trigger: &Value) -> Vec<(&'static str, CardDefinitionDSL)> {
    let ability = triggered("t", trigger.clone(), json!([gain(lit(1))]));
    let later = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "trigger": trigger,
        "effect": [gain(lit(1))]});
    let grant = |ability: &Value| {
        char_effect(
            "6",
            itself(),
            json!({"op": "ADD_ABILITY", "ability": ability}),
        )
    };
    let standing = |effect: Value| json!({"kind": "STATIC", "abilityId": "s", "effects": [effect]});
    let one = |ability: Value| definition(json!([ability]));
    let free = json!({"cost": "PAY_MANA", "mana": "{0}"});
    let two_faces = |layout: LayoutBehavior, kind: FaceKind| {
        let mut d = card(
            SUBJECT_CARD,
            "Artifact",
            &[],
            "{0}",
            json!([button("b", &[], json!([gain(lit(1))]))]),
        );
        let back = card("test.other_face", "Artifact", &[], "{0}", json!([ability]));
        let mut back = back.faces.into_iter().next().unwrap();
        back.face_kind = kind;
        if layout == LayoutBehavior::DfcNonmodal {
            back.mana_cost = None;
        }
        d.layout = layout;
        d.faces.push(back);
        baseline(d)
    };
    let token_with = |ability: &Value| token(you(), std::slice::from_ref(ability));
    let instead = json!({"kind": "REPLACEMENT", "abilityId": "r", "functionsIn": ["BATTLEFIELD"],
        "match": {"event": "LIFE_GAINED", "affected": you()},
        "replaceWith": [{"op": "INSTEAD", "instructions": [later]}]});
    vec![
        ("an ability", one(ability.clone())),
        (
            "a second face",
            two_faces(LayoutBehavior::DfcNonmodal, FaceKind::Back),
        ),
        (
            "a second modal face",
            two_faces(LayoutBehavior::DfcModal, FaceKind::Back),
        ),
        ("a granted ability", one(standing(grant(&ability)))),
        (
            "an ability granted by a granted ability",
            one(standing(grant(&standing(grant(&ability))))),
        ),
        (
            "an ability granted by an effect",
            one(button(
                "b",
                &[],
                json!([lasting("UNTIL_END_OF_TURN", json!([grant(&ability)]))]),
            )),
        ),
        ("a delayed trigger", one(button("b", &[], json!([later])))),
        (
            "a delayed trigger in a nested instruction",
            one(button(
                "b",
                &[],
                json!([{"op": "MAY", "player": you(), "body": [
                {"op": "FOR_EACH", "iterator": everyone(), "body": [later]}]}]),
            )),
        ),
        (
            "a delayed trigger of a delayed trigger",
            one(button(
                "b",
                &[],
                json!([{"op": "CREATE_DELAYED_TRIGGER", "oneShot": true,
                "trigger": event("LIFE_LOST", &Value::Null), "effect": [later]}]),
            )),
        ),
        ("a replacement", one(instead)),
        (
            "an inline token",
            one(button("b", &[], json!([token_with(&ability)]))),
        ),
        (
            "an ability granted by an inline token",
            one(button(
                "b",
                &[],
                json!([token_with(&standing(grant(&ability)))]),
            )),
        ),
        (
            "a delayed trigger in a keyword",
            one(keyword("EXHAUST", json!({"cost": free, "effect": [later]}))),
        ),
        (
            "an ability in a keyword",
            one(keyword("SOLVED", json!({"ability": ability}))),
        ),
    ]
}

/// REQ-ING-010, REQ-DSL-006: a subject that nothing can match is found wherever its matcher is, and
/// one that can match is supported in the same places.
#[test]
fn req_ing_010_nested_matchers_are_checked() {
    for (kind, subject, expected) in [
        ("LIFE_LOST", you(), true),
        ("LIFE_LOST", reference("THAT_PLAYER"), false),
        ("LIFE_GAINED", rivals(), true),
        ("LIFE_GAINED", creatures(), false),
        ("ENTERS", creatures(), true),
        ("ENTERS", you(), false),
    ] {
        for (place, def) in places(&event(kind, &subject)) {
            // Nothing plays an inline token with an ability that is no keyword, so only its report
            // is required.
            if expected && place.contains("inline token") {
                continue;
            }
            check(expected, &format!("{subject} on {kind} in {place}"), &def);
        }
    }
}

/// REQ-ING-010, REQ-DSL-006; CR 603.2: BOUND names a captured variable of its own delayed trigger
/// only.
#[test]
fn req_ing_010_bound_subject_needs_its_capture() {
    let plan = |captures: Value| {
        let trigger = on_event("LIFE_LOST", bound("$p"));
        definition(json!([button(
            "b",
            &[],
            json!([delayed("t", trigger, captures)])
        )]))
    };
    check(true, "captured", &plan(json!({"$p": you()})));
    check(
        false,
        "captures another variable",
        &plan(json!({"$q": you()})),
    );
    check(false, "captures nothing", &plan(Value::Null));
}

/// REQ-ING-010 (R12): a trigger under many nested grants is refused or found, never a crash.
#[test]
fn req_ing_010_deep_nesting_is_bounded() {
    let nested = |depth: usize, subject: &Value| {
        let mut ability = triggered("t", event("LIFE_LOST", subject), json!([gain(lit(1))]));
        for _ in 0..depth {
            ability = json!({"kind": "STATIC", "abilityId": "s", "effects": [
                char_effect("6", itself(), json!({"op": "ADD_ABILITY", "ability": ability}))]});
        }
        ability
    };
    let that = reference("THAT_PLAYER");
    for depth in [1, 2, 4] {
        check(true, "nested", &definition(json!([nested(depth, &you())])));
        check(false, "nested", &definition(json!([nested(depth, &that)])));
    }
    for depth in [8, 16, 32, 64, 128] {
        // The reader may refuse the shape; what it accepts must not pass as supported.
        let ability = nested(depth, &that);
        let Ok(ability) = serde_json::from_value(ability) else {
            continue;
        };
        let mut d = definition(json!([]));
        d.faces[0].abilities = vec![ability];
        let Ok(d) = d.seal() else { continue };
        let mut engine = RulesEngine::new();
        let refused = !engine
            .register_card_definitions(vec![d])
            .rejected
            .is_empty();
        let report = engine.get_card_support_report();
        let faulty = report.iter().any(|e| {
            e.card_def_id == SUBJECT_CARD
                && e.status == SupportStatus::Unsupported
                && !e.faults.is_empty()
        });
        assert!(refused || faulty, "depth {depth}: {report:?}");
    }
}

// =============================================================================================
// Nested abilities in play, and saves
// =============================================================================================

/// REQ-EVENT-002, REQ-DSL-006; CR 109.5, 603.2: a granted ability and the ability of a token see
/// their controller's life loss. (An inline token only has keywords, so the token is a copy.)
#[test]
fn req_event_002_cr_109_5_granted_and_token_abilities() {
    let inner = tallied("you", "LIFE_LOST", &you());
    let plain = tallied("plain", "LIFE_LOST", &Value::Null);
    let grant = json!({"kind": "STATIC", "abilityId": "s", "functionsIn": ["BATTLEFIELD"],
        "effects": [char_effect("6", kin("Food"),
            json!({"op": "ADD_ABILITY", "ability": inner}))]});
    let artifact = |id: &str, subtype: &str, abilities: Value| {
        card(id, "Artifact", &[subtype], "{0}", abilities)
    };
    let cards = vec![
        artifact("test.hero", "Food", json!([plain])),
        artifact("test.relic", "Clue", json!([inner, plain])),
        card("test.banner", "Enchantment", &[], "{0}", json!([grant])),
    ];
    let copy = json!({"op": "CREATE_COPY_TOKEN", "of": kin("Clue")});
    let mut g = table(
        2,
        cards,
        vec![
            button("copy", &[], json!([copy])),
            at_player("lose", lose(target(0), 1)),
        ],
    );
    for name in ["test.hero", "test.relic", "test.banner"] {
        g.take(name, None, &[]);
        g.settle();
    }
    g.run("copy", &[]);
    for (player, you, plain) in [("PLAYER_1", 1, 1), ("PLAYER_2", 1, 2)] {
        g.run("lose", &[player]);
        let granted = ["you", "plain"].map(|n| tally_on(&g, "test.hero", n));
        assert_eq!(granted, [you, plain], "granted, {player}");
        let v = g.t.view();
        let all = v["zones"]["battlefield"].as_array().unwrap().iter();
        let named = all.filter(|o| o["evaluatedCharacteristics"]["name"] == "test.relic");
        let relics: Vec<_> = named.collect();
        assert_eq!(relics.len(), 2, "the card and its token");
        for relic in relics {
            let seen = ["you", "plain"].map(|n| relic["counters"][n].as_i64().unwrap_or(0));
            assert_eq!(seen, [you, plain], "{player}: {relic}");
        }
    }
}

/// REQ-EVENT-002, REQ-CORE-006; CR 603.2: a save and restore while these triggers wait for their
/// event, at the question for their order and while they wait on the stack changes nothing.
#[test]
fn req_event_002_cr_603_2_save_and_restore_around_waiting_triggers() {
    let plan = delayed(
        "captured",
        on_event("LIFE_LOST", bound("$p")),
        json!({"$p": target(0)}),
    );
    let mut subjects = both();
    subjects.push(("remembered", keyed("REMEMBERED")));
    let play = |save: bool| {
        let mut g = watched(
            3,
            watcher("LIFE_LOST", &subjects, &[]),
            vec![],
            vec![
                at_player("plan", plan.clone()),
                at_player("lose", lose(target(0), 1)),
                button("all", &[], json!([damage(everyone(), 1)])),
            ],
        );
        remember(&mut g, "PLAYER_2");
        g.run("plan", &["PLAYER_3"]);
        let saved = |g: &mut Game| {
            if save {
                restore(g);
            }
        };
        for (id, aim) in [("lose", &["PLAYER_2"][..]), ("all", &[])] {
            saved(&mut g);
            g.begin(id, aim);
            // A restore replays the match, so only the telling moments have one.
            g.until("the question for the order", |g| {
                matches!(
                    g.t.request().payload,
                    ChoicePayload::OrderSimultaneousTriggers { .. }
                )
            });
            saved(&mut g);
            g.until("triggers on the stack", |g| {
                g.has_priority() && !g.stack().is_empty()
            });
            saved(&mut g);
            g.settle();
        }
        let names = ["you", "rival", "remembered", "group", "plain"];
        let seen: Vec<_> = names.iter().map(|n| tally_on(&g, WATCHER, n)).collect();
        assert_eq!(seen, [1, 3, 2, 4, 4], "saved: {save}");
        assert_eq!(tally_on(&g, CONSOLE, "captured"), 1, "saved: {save}");
        (g.t.view(), g.t.engine.serialize_state(g.t.session).unwrap())
    };
    assert_eq!(play(false), play(true));
}
