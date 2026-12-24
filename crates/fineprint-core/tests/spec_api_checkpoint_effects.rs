// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The trusted match checkpoint covers what resolved effects leave behind (REQ-NFR-006,
//! REQ-CORE-001, REQ-CORE-006, REQ-API-005): rule and player effects, control effects and base
//! controllers, links, added phases and steps, the used draw skip of the first turn, and the X of
//! a triggered ability on the stack. The two matches of a pair differ only in one answer.
//! Black-box: written from the brief of issue #391.

// Matches arranged card by card, for the first upkeep and the X of a trigger.
#[allow(clippy::duplicate_mod)]
#[path = "spec_api_undefined_x_support.rs"]
mod arranged;
#[path = "spec_api_384_support.rs"]
mod staged;

use fineprint_core::api::{ForkOptions, IRulesEngine, MatchSessionId, RulesEngine};
use fineprint_core::choice::{ChoicePayload, ChoiceResponse as R};
use fineprint_core::view::Viewer;
use serde_json::{Value, json};
use staged::*;

const FISH: &str = "test.fish";
const BEAR: &str = "test.bear";

// ---------------------------------------------------------------------------------------------
// Pairs of matches.

fn checkpoint_of(engine: &RulesEngine, session: MatchSessionId) -> String {
    engine.replay_checkpoint(session).unwrap().unwrap()
}
fn checkpoint(g: &Game) -> String {
    checkpoint_of(&g.t.engine, g.t.session)
}

/// Each run gives its checkpoint and what happens later. Equal answers give equal checkpoints.
fn assert_covered<T: PartialEq + std::fmt::Debug>(run: impl Fn(bool) -> (String, T)) {
    let (first, second) = (run(false), run(true));
    assert_eq!(first, run(false), "equal play, equal checkpoints");
    assert_eq!(second, run(true), "equal play, equal checkpoints");
    assert_ne!(first.1, second.1, "the matches must go on differently");
    assert_ne!(first.0, second.0, "equal checkpoints, different futures");
}

/// An effect that lets its controller choose between the instructions `a` and `b`.
fn either(a: Value, b: Value) -> Value {
    json!([{"op": "CHOOSE_MODE", "chooser": you(), "min": 1, "max": 1,
        "modes": [{"id": "a", "effect": a}, {"id": "b", "effect": b}]}])
}

/// [`Game::press`], with `second` deciding which mode of [`either`] is chosen.
fn choose(g: &mut Game, ability: &str, aim: &[&str], second: bool) {
    let mode = R::SelectModes {
        modes: vec![second.into()],
    };
    g.begin(ability, aim);
    let own = g.stack()[0].clone();
    let mut asked = 0;
    while !g.has_priority() || g.stack().contains(&own) {
        if g.t.request().validate(&mode).is_ok() {
            asked += 1;
            g.answer(mode.clone());
        } else {
            g.step();
        }
    }
    assert_eq!(asked, 1, "{ability} asks for one mode");
}

fn opponent() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
fn everyone_gains() -> Value {
    button(
        "gain",
        &[],
        json!([{"op": "GAIN_LIFE", "player": {"players": "ALL_PLAYERS"}, "amount": lit(1)}]),
    )
}
/// "`players` can't gain life."
fn no_gain(players: Value) -> Value {
    lasting(
        "PERMANENT",
        json!([{"type": "RULE", "kind": "LIFE_RULE", "action": "CANT_GAIN_LIFE",
            "players": players}]),
    )
}
/// A player effect that no part of the game reads.
fn mark(affected: Value, op: &str, locked: bool) -> Value {
    let mut e = lasting(
        "PERMANENT",
        json!([{"type": "PLAYER", "affected": affected, "modification": {"op": op}}]),
    );
    e["lockAffectedSet"] = json!(locked);
    e
}
fn lives(g: &Game) -> (i64, i64) {
    (g.life(1), g.life(2))
}

// ---------------------------------------------------------------------------------------------
// Rule and player effects.

/// REQ-NFR-006, REQ-CORE-006, CR 613.11: "you can't gain life" or "your opponents can't".
#[test]
fn req_nfr_006_cr_613_11_players_of_a_rule_effect_change_the_checkpoint() {
    assert_covered(|theirs| {
        let stop = either(json!([no_gain(you())]), json!([no_gain(opponent())]));
        let mut g = Game::new(2, vec![], vec![button("stop", &[], stop), everyone_gains()]);
        choose(&mut g, "stop", &[], theirs);
        let state = checkpoint(&g);
        g.press("gain", &[]);
        (state, lives(&g))
    });
}

/// REQ-NFR-006, CR 613.11: two rules for the same player: no life gain, or no spells.
#[test]
fn req_nfr_006_cr_613_11_kind_of_a_rule_effect_changes_the_checkpoint() {
    assert_covered(|casts| {
        let cast = lasting(
            "PERMANENT",
            json!([{"type": "RULE", "kind": "PROHIBITION", "action": "CAST", "players": you()}]),
        );
        let stop = either(json!([no_gain(you())]), json!([cast]));
        let mut g = Game::new(2, vec![], vec![button("stop", &[], stop), everyone_gains()]);
        choose(&mut g, "stop", &[], casts);
        let state = checkpoint(&g);
        g.press("gain", &[]);
        (state, lives(&g))
    });
}

/// The checkpoint after player 1 resolved one of two player effects. Nothing in the game reads
/// such an effect, so there is no later play to compare.
fn assert_mark_covered(a: Value, b: Value) {
    let run = |second: bool| {
        let effect = either(json!([a.clone()]), json!([b.clone()]));
        let mut g = Game::new(2, vec![], vec![button("mark", &[], effect)]);
        choose(&mut g, "mark", &[], second);
        checkpoint(&g)
    };
    let (first, second) = (run(false), run(true));
    assert_eq!(first, run(false), "equal play, equal checkpoints");
    assert_ne!(first, second, "equal checkpoints, different player effects");
}

/// REQ-NFR-006, CR 613.10: which player a resolved player effect affects.
#[test]
fn req_nfr_006_cr_613_10_player_of_a_player_effect_changes_the_checkpoint() {
    assert_mark_covered(
        mark(you(), "TEST_OP", true),
        mark(opponent(), "TEST_OP", true),
    );
}

/// REQ-NFR-006, CR 613.10: what a resolved player effect does.
#[test]
fn req_nfr_006_cr_613_10_modification_of_a_player_effect_changes_the_checkpoint() {
    assert_mark_covered(
        mark(you(), "TEST_OP", true),
        mark(you(), "TEST_OTHER_OP", true),
    );
}

/// REQ-NFR-006, CR 613.10: a live player selector that names the same player for now.
#[test]
fn req_nfr_006_cr_613_10_live_selector_of_a_player_effect_changes_the_checkpoint() {
    assert_mark_covered(
        mark(you(), "TEST_OP", false),
        mark(json!({"ref": "ACTIVE_PLAYER"}), "TEST_OP", false),
    );
}

/// REQ-NFR-006, CR 613.10: "the active player", fixed as the effect resolved or live.
#[test]
fn req_nfr_006_cr_613_10_locked_and_live_player_effects_have_different_checkpoints() {
    let active = || json!({"ref": "ACTIVE_PLAYER"});
    assert_mark_covered(
        mark(active(), "TEST_OP", true),
        mark(active(), "TEST_OP", false),
    );
}

/// The checkpoint after player 1 resolved `effect` aimed at `player`.
fn aimed_at(effect: Value, player: &str) -> (Game, String) {
    let stop = button("stop", &[a_player()], json!([effect]));
    let mut g = Game::new(2, vec![], vec![stop, everyone_gains()]);
    g.press("stop", &[player]);
    let state = checkpoint(&g);
    (g, state)
}

/// REQ-NFR-006, CR 613.10: one live selector, "target player", whose context names one player or
/// the other. Nothing reads the effect, so only the checkpoints are compared.
#[test]
fn req_nfr_006_cr_613_10_context_of_a_live_selector_changes_the_checkpoint() {
    let run = |player| aimed_at(mark(target(0), "TEST_OP", false), player).1;
    assert_eq!(run("PLAYER_1"), run("PLAYER_1"), "equal play");
    assert_ne!(run("PLAYER_1"), run("PLAYER_2"), "different players");
}

/// REQ-NFR-006, CR 613.11: "target player can't gain life": only the target differs.
#[test]
fn req_nfr_006_cr_613_11_target_player_of_a_rule_effect_changes_the_checkpoint() {
    assert_covered(|theirs| {
        let player = if theirs { "PLAYER_2" } else { "PLAYER_1" };
        let (mut g, state) = aimed_at(no_gain(target(0)), player);
        g.press("gain", &[]);
        (state, lives(&g))
    });
}

// ---------------------------------------------------------------------------------------------
// Links.

fn creature(id: &str, subtype: &str) -> fineprint_dsl::card::CardDefinitionDSL {
    let haste = json!([{"kind": "KEYWORD", "abilityId": "h", "keyword": "HASTE"}]);
    card(id, "Creature", &[subtype], "{0}", haste)
}
/// The cards of `subtype` that `owner` owns enter under the control of `controller`.
fn put(subtype: &str, owner: Value, controller: Value) -> Value {
    let mut put = move_to(
        json!({"zones": ["HAND", "LIBRARY"], "op": "AND", "conditions": [
            has_subtype(subtype), {"pred": "OWNED_BY", "player": owner}]}),
        "BATTLEFIELD",
    );
    put["underControlOf"] = controller;
    put
}
fn remember(key: &str) -> Value {
    json!({"op": "REMEMBER", "key": key, "into": "LINKED", "objects": kin("Fish")})
}

/// REQ-NFR-006, CR 607.1: the same object linked under one name or another; a later ability
/// reads one of them.
#[test]
fn req_nfr_006_cr_607_1_name_of_a_link_changes_the_checkpoint() {
    assert_covered(|other| {
        let link = either(json!([remember("it")]), json!([remember("other")]));
        let read = json!([gain(power_of(json!({"ref": "LINKED", "linkId": "it"})))]);
        let mut g = Game::new(
            2,
            vec![creature(FISH, "Fish")],
            vec![
                button("fish", &[], json!([put("Fish", you(), you())])),
                button("link", &[], link),
                button("read", &[], read),
            ],
        );
        g.press("fish", &[]);
        choose(&mut g, "link", &[], other);
        let state = checkpoint(&g);
        g.press("read", &[]);
        (state, g.life(1))
    });
}

// ---------------------------------------------------------------------------------------------
// Control.

/// "`player` gains control of the fish."
fn control(player: Value, duration: &str) -> Value {
    json!({"op": "GAIN_CONTROL", "player": player, "objects": kin("Fish"),
        "duration": {"kind": duration}})
}
/// The checkpoint after one of two effects that leave the fish under the control of player 1, and
/// who controls it in the next turn.
fn controlled_later(a: Value, b: Value, second: bool) -> (String, Value) {
    let mut g = Game::new(
        2,
        vec![creature(FISH, "Fish")],
        vec![button("run", &[], either(a, b))],
    );
    choose(&mut g, "run", &[], second);
    assert_eq!(g.permanent(FISH)["controllerId"], "PLAYER_1", "for now");
    let state = checkpoint(&g);
    g.main_of(P2);
    (state, g.permanent(FISH)["controllerId"].clone())
}

/// REQ-NFR-006, CR 611.2a: whose control effect is under the one that ends this turn.
#[test]
fn req_nfr_006_cr_611_2a_player_of_a_control_effect_changes_the_checkpoint() {
    assert_covered(|theirs| {
        let run = |player: Value| {
            json!([
                put("Fish", opponent(), opponent()),
                control(player, "PERMANENT"),
                control(you(), "UNTIL_END_OF_TURN")
            ])
        };
        controlled_later(run(you()), run(opponent()), theirs)
    });
}

/// REQ-NFR-006, CR 611.2a: under whose control the permanent entered, below a control effect that
/// ends this turn.
#[test]
fn req_nfr_006_cr_611_2a_base_controller_changes_the_checkpoint() {
    assert_covered(|theirs| {
        let run = |player: Value| {
            json!([
                put("Fish", opponent(), player),
                control(you(), "UNTIL_END_OF_TURN")
            ])
        };
        controlled_later(run(you()), run(opponent()), theirs)
    });
}

// ---------------------------------------------------------------------------------------------
// Added phases and steps.

fn native(id: &str, params: Value) -> Value {
    json!({"op": "NATIVE_EFFECT", "id": id, "version": 1, "params": params})
}
fn extra_phase(after: &str, phase: &str) -> Value {
    native(
        "native.turn.extra_phase",
        json!({"after": after, "phase": phase}),
    )
}
fn extra_step(after: &str, step: &str) -> Value {
    native(
        "native.turn.extra_step",
        json!({"after": after, "step": step}),
    )
}
/// The checkpoint after one of two effects in the first main phase, and the phases and steps in
/// which player 1 has priority in the rest of the turn.
fn rest_of_turn(a: Value, b: Value, second: bool) -> (String, Vec<String>) {
    let mut g = Game::new(2, vec![], vec![button("add", &[], either(a, b))]);
    choose(&mut g, "add", &[], second);
    let state = checkpoint(&g);
    let mut seen = vec![];
    for _ in 0..100 {
        let info = g.t.view()["turnInfo"].clone();
        if info["turnNumber"] == 2 {
            return (state, seen);
        }
        if g.has_priority() && g.t.request().chooser == P1 {
            seen.push(format!("{} {}", info["phase"], info["step"]));
        }
        g.step();
    }
    panic!("the turn does not end: {seen:?}");
}

/// REQ-NFR-006, CR 500.8: an added phase that is still to come, or none.
#[test]
fn req_nfr_006_cr_500_8_added_phase_changes_the_checkpoint() {
    assert_covered(|none| {
        let add = json!([extra_phase("Combat", "Combat")]);
        rest_of_turn(add, json!([gain(lit(0))]), none)
    });
}

/// REQ-NFR-006, CR 500.8: which phase is added.
#[test]
fn req_nfr_006_cr_500_8_kind_of_an_added_phase_changes_the_checkpoint() {
    assert_covered(|main| {
        let add = |phase| json!([extra_phase("PostcombatMain", phase)]);
        rest_of_turn(add("Combat"), add("PrecombatMain"), main)
    });
}

/// REQ-NFR-006, CR 500.8: after which phase it is added.
#[test]
fn req_nfr_006_cr_500_8_position_of_an_added_phase_changes_the_checkpoint() {
    assert_covered(|late| {
        let add = |after| json!([extra_phase(after, "Combat")]);
        rest_of_turn(add("Combat"), add("PostcombatMain"), late)
    });
}

/// REQ-NFR-006, CR 500.9: an added step that is still to come, or none.
#[test]
fn req_nfr_006_cr_500_9_added_step_changes_the_checkpoint() {
    assert_covered(|none| {
        let add = json!([extra_step("End", "End")]);
        rest_of_turn(add, json!([gain(lit(0))]), none)
    });
}

/// REQ-NFR-006, CR 500.9: which step is added.
#[test]
fn req_nfr_006_cr_500_9_kind_of_an_added_step_changes_the_checkpoint() {
    assert_covered(|end| {
        let add = |step| json!([extra_step("EndOfCombat", step)]);
        rest_of_turn(add("BeginningOfCombat"), add("EndOfCombat"), end)
    });
}

/// REQ-NFR-006, CR 500.9: after which step it is added.
#[test]
fn req_nfr_006_cr_500_9_position_of_an_added_step_changes_the_checkpoint() {
    assert_covered(|late| {
        let add = |after| json!([extra_step(after, "BeginningOfCombat")]);
        rest_of_turn(add("BeginningOfCombat"), add("EndOfCombat"), late)
    });
}

// ---------------------------------------------------------------------------------------------
// The draw step of the first turn.

const SETUP: &str = "test.setup";

fn step_of(t: &arranged::Table) -> Value {
    t.view()["turnInfo"]["step"].clone()
}
fn hand_size(t: &arranged::Table) -> usize {
    let v = t.view();
    v["zones"]["hands"]["PLAYER_1"].as_array().unwrap().len()
}
/// Player 1, who starts, resolves an instant in the upkeep of the first turn: `first`, and
/// then, in the mode `second` only, "skip your next draw step".
fn first_upkeep(first: &Value, second: bool) -> arranged::Table {
    let skip = native(
        "native.turn.skip",
        json!({"player": P1.get(), "step": "Draw"}),
    );
    let mut with_skip = first.as_array().unwrap().clone();
    with_skip.push(skip);
    let effect = either(first.clone(), json!(with_skip));
    let setup = arranged::spell_of(SETUP, "Instant", "{0}", json!({"effect": effect}));
    let mut engine = RulesEngine::new();
    let report = engine.register_card_definitions(vec![setup]);
    assert!(report.rejected.is_empty(), "{report:?}");
    let mut config = arranged::cfg();
    config.format.deck.min_main = 1;
    config.format.deck.max_copies = 100;
    config.format.deck.max_main = Some(100);
    config.format.starting_hand_size = 2;
    config.starting_player = Some(P1);
    config.decks = vec![arranged::deck(&[(SETUP, 20)]); 2];
    let session = arranged::start(&mut engine, config, 7);
    let mut t = arranged::Table {
        engine,
        session,
        asked: vec![],
        accept: true,
    };
    arranged::until(&mut t, 1, "BEGINNING", Some("UPKEEP"), P1);
    let action = arranged::actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { .. }))
        .expect("the instant is offered");
    arranged::submit(&mut t, action);
    arranged::finish(&mut t);
    let mode = R::SelectModes {
        modes: vec![second.into()],
    };
    while !arranged::has_priority(&t) || arranged::stack(&t) > 0 {
        let q = t.request();
        let a = if q.validate(&mode).is_ok() {
            mode.clone()
        } else if arranged::has_priority(&t) {
            R::PassPriority
        } else {
            arranged::reply(&q, true)
        };
        arranged::submit(&mut t, a);
    }
    assert_eq!((step_of(&t), hand_size(&t)), (json!("UPKEEP"), 1));
    t
}
/// In the first turn, an upkeep and a draw step were added after the draw step. The draw step is
/// over, skipped by the rule (`by_effect` false) or by an effect, and the added upkeep goes on.
fn added_upkeep(by_effect: bool) -> arranged::Table {
    // What is added last comes first.
    let add = json!([extra_step("Draw", "Draw"), extra_step("Draw", "Upkeep")]);
    let mut t = first_upkeep(&add, by_effect);
    for _ in 0..2 {
        assert!(arranged::has_priority(&t));
        arranged::submit(&mut t, R::PassPriority);
    }
    assert_eq!(t.view()["turnInfo"]["turnNumber"], 1);
    assert_eq!((step_of(&t), hand_size(&t)), (json!("UPKEEP"), 1));
    t
}

/// REQ-NFR-006, CR 103.8a, 500.9: whether the skip of the first draw step is used up decides
/// whether the starting player draws in a draw step that is still to come.
#[test]
fn req_nfr_006_cr_103_8a_used_draw_skip_changes_the_checkpoint() {
    assert_covered(|by_effect| {
        let mut t = added_upkeep(by_effect);
        let state = checkpoint_of(&t.engine, t.session);
        arranged::until(&mut t, 1, "PRECOMBAT_MAIN", None, P1);
        (state, hand_size(&t))
    });
}

// ---------------------------------------------------------------------------------------------
// The X of a triggered ability.

/// The trigger "destroy target creature with power up to X; you gain X life" is on the stack, aimed
/// at the only creature, which has power 1.
fn x_on_the_stack(x: i64) -> arranged::Table {
    let mut w = arranged::triggered(
        "w",
        json!({"kind": "LIFE_LOST", "subject": {"players": "ALL_PLAYERS"}}),
        json!([arranged::destroy_target(), arranged::gain_x()]),
    );
    w["targets"] = json!([arranged::target(0, arranged::sized("LE"))]);
    let lose = json!([{"op": "LOSE_LIFE", "player": you(), "amount": lit(1)}]);
    let mut t = arranged::game(vec![
        arranged::creature("test.power_1", 1),
        card("test.watcher", "Artifact", &[], "{0}", json!([w])),
        arranged::spell_of("test.bell", "Instant", "{0}", json!({"effect": lose})),
    ]);
    arranged::field(&mut t, "test.power_1");
    arranged::field(&mut t, "test.watcher");
    let bell = arranged::in_hand(&mut t, "test.bell");
    arranged::cast(&mut t, bell, "NORMAL");
    arranged::finish(&mut t);
    arranged::until_number(&mut t);
    arranged::submit(&mut t, arranged::value(x));
    arranged::finish(&mut t);
    assert_eq!((arranged::stack(&t), t.life(1)), (1, 19));
    t
}

/// REQ-NFR-006, CR 107.3f, 603.3d: the X chosen as a triggered ability went on the stack.
#[test]
fn req_nfr_006_cr_107_3f_x_of_a_trigger_on_the_stack_changes_the_checkpoint() {
    assert_covered(|large| {
        let mut t = x_on_the_stack(if large { 7 } else { 3 });
        let state = checkpoint_of(&t.engine, t.session);
        arranged::resolve(&mut t, &[]);
        assert_eq!(t.count("graveyards", "test.power_1"), 1);
        (state, t.life(1))
    });
}

// ---------------------------------------------------------------------------------------------
// Fixed references.

/// "Creatures that match `condition` can't attack."
fn cannot_attack(condition: Value) -> Value {
    let attackers = json!({"zones": ["BATTLEFIELD"], "op": "AND",
        "conditions": [{"pred": "IS_CREATURE"}, condition]});
    lasting(
        "PERMANENT",
        json!([{"type": "RULE", "kind": "ATTACK_RESTRICTION", "attackers": attackers}]),
    )
}
fn same_as(mut reference: Value) -> Value {
    reference["pred"] = json!("SAME_AS");
    reference
}
/// Player 1 has a 2/2 fish and a 3/3 bear and uses "stop".
fn stopping(stop: Value) -> Game {
    let mut g = Game::new(
        2,
        vec![creature(FISH, "Fish"), creature(BEAR, "Bear")],
        vec![
            button("fish", &[], json!([put("Fish", you(), you())])),
            button("bear", &[], json!([put("Bear", you(), you())])),
            button("grow", &[], json!([counters(kin("Bear"), "+1/+1", 1)])),
            stop,
        ],
    );
    for ability in ["fish", "bear", "grow"] {
        g.press(ability, &[]);
    }
    g
}
/// Which of the two creatures may attack in this turn.
fn attackers(g: &mut Game) -> Vec<&'static str> {
    g.until("an attack or its absence", |g| {
        matches!(
            g.t.request().payload,
            ChoicePayload::DeclareAttackers { .. }
        ) || g.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN"
    });
    let ChoicePayload::DeclareAttackers { attackers, .. } = g.t.request().payload else {
        return vec![];
    };
    [FISH, BEAR]
        .into_iter()
        .filter(|n| attackers.iter().any(|a| a.0 == g.id(n)))
        .collect()
}

/// REQ-NFR-006, CR 611.2c: "target creature can't attack": only the target differs.
#[test]
fn req_nfr_006_cr_611_2c_target_of_a_rule_effect_changes_the_checkpoint() {
    assert_covered(|bear| {
        let stop = json!([cannot_attack(same_as(target(0)))]);
        let mut g = stopping(button("stop", &[of_type("Creature")], stop));
        g.press("stop", &[if bear { BEAR } else { FISH }]);
        let state = checkpoint(&g);
        (state, attackers(&mut g))
    });
}

/// REQ-NFR-006, CR 611.2c: the same with an object that the effect itself found.
#[test]
fn req_nfr_006_cr_611_2c_bound_object_of_a_rule_effect_changes_the_checkpoint() {
    assert_covered(|bear| {
        let each = |subtype: &str| {
            json!([{"op": "FOR_EACH", "iterator": kin(subtype), "bind": "$it",
                "body": [cannot_attack(same_as(bound("$it")))]}])
        };
        let stop = either(each("Fish"), each("Bear"));
        let mut g = stopping(button("stop", &[], stop));
        choose(&mut g, "stop", &[], bear);
        let state = checkpoint(&g);
        (state, attackers(&mut g))
    });
}

/// REQ-NFR-006, CR 611.2c: "creatures with power up to the target's can't attack": the number read
/// from the target differs.
#[test]
fn req_nfr_006_cr_611_2c_number_of_a_rule_effect_changes_the_checkpoint() {
    assert_covered(|bear| {
        let number = json!({"pred": "POWER", "cmp": "LE", "value": power_of(target(0))});
        let stop = button(
            "stop",
            &[of_type("Creature")],
            json!([cannot_attack(number)]),
        );
        let mut g = stopping(stop);
        g.press("stop", &[if bear { BEAR } else { FISH }]);
        let state = checkpoint(&g);
        (state, attackers(&mut g))
    });
}

// ---------------------------------------------------------------------------------------------
// What does not change.

/// A match in which nothing of the above has happened.
fn ordinary() -> (RulesEngine, MatchSessionId) {
    let g = Game::new(2, vec![creature(FISH, "Fish")], vec![everyone_gains()]);
    (g.t.engine, g.t.session)
}
/// A match with every kind of lasting effect, a link, and an added phase and step to come.
fn crowded() -> (RulesEngine, MatchSessionId) {
    let steps = [
        put("Fish", opponent(), you()),
        control(opponent(), "PERMANENT"),
        control(you(), "UNTIL_END_OF_TURN"),
        remember("it"),
        no_gain(opponent()),
        mark(you(), "TEST_OP", true),
        mark(json!({"ref": "ACTIVE_PLAYER"}), "TEST_OP", false),
        extra_phase("PostcombatMain", "Combat"),
        extra_step("End", "End"),
    ];
    let stop = json!([cannot_attack(same_as(target(0)))]);
    let mut g = Game::new(
        2,
        vec![creature(FISH, "Fish")],
        vec![
            button("all", &[], json!(steps)),
            button("stop", &[of_type("Creature")], stop),
        ],
    );
    g.press("all", &[]);
    g.press("stop", &[FISH]);
    (g.t.engine, g.t.session)
}
type Build = fn() -> (RulesEngine, MatchSessionId);
/// The states whose saves, forks and views are examined.
const STATES: [(&str, Build); 4] = [
    ("ordinary", ordinary),
    ("crowded", crowded),
    ("used draw skip", || {
        let t = added_upkeep(false);
        (t.engine, t.session)
    }),
    ("X on the stack", || {
        let t = x_on_the_stack(3);
        (t.engine, t.session)
    }),
];

/// Gives the pending question its scripted answer.
fn go_on(engine: &mut RulesEngine, session: MatchSessionId) {
    let q = engine.get_pending_choice(session).unwrap().unwrap();
    let a = scripted_answer(&q);
    respond(engine, session, q.chooser, q.request_id, a).unwrap();
}
/// The checkpoints of the two sessions are equal now and after each of the next answers.
fn assert_same_future(name: &str, engines: [&mut RulesEngine; 2], sessions: [MatchSessionId; 2]) {
    let [a, b] = engines;
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..30 {
        let state = checkpoint_of(a, sessions[0]);
        assert_eq!(state, checkpoint_of(b, sessions[1]), "{name}, answer {n}");
        seen.insert(state);
        go_on(a, sessions[0]);
        go_on(b, sessions[1]);
    }
    assert!(seen.len() > 1, "{name}: the match goes on");
}

/// REQ-NFR-006, REQ-CORE-001, REQ-CORE-006: equal play gives equal checkpoints, now and later.
#[test]
fn req_nfr_006_equal_play_gives_equal_checkpoints() {
    for (name, build) in STATES {
        let ((mut a, s), (mut b, r)) = (build(), build());
        assert_same_future(name, [&mut a, &mut b], [s, r]);
    }
}

/// REQ-API-005, REQ-NFR-006: a restored match has the checkpoint of the saved one and keeps it, in
/// the engine that saved it and in another.
#[test]
fn req_api_005_restored_match_has_the_same_checkpoint() {
    for (name, build) in STATES {
        let ((mut a, s), (mut b, _)) = (build(), build());
        let state = checkpoint_of(&a, s);
        let saved = a.serialize_state(s).unwrap();
        let here = a.deserialize_state(&saved).unwrap();
        assert_eq!(state, checkpoint_of(&a, here), "{name}");
        assert_eq!(a.serialize_state(here).unwrap(), saved, "{name}");
        let there = b.deserialize_state(&saved).unwrap();
        assert_same_future(name, [&mut a, &mut b], [s, there]);
    }
}

/// REQ-NFR-006, REQ-CORE-006: forks of equal states have equal checkpoints, and a fork leaves
/// the checkpoint of its match alone.
#[test]
fn req_nfr_006_forks_of_equal_states_agree() {
    for (name, build) in STATES {
        let ((mut a, s), (mut b, r)) = (build(), build());
        let state = checkpoint_of(&a, s);
        let one = a.fork_match(s, ForkOptions::default()).unwrap();
        let two = b.fork_match(r, ForkOptions::default()).unwrap();
        assert_eq!(state, checkpoint_of(&a, s), "{name}");
        assert_same_future(name, [&mut a, &mut b], [one, two]);
        assert_eq!(state, checkpoint_of(&a, s), "{name}");
    }
}

/// REQ-NFR-006, REQ-CORE-006: the checkpoint is for trusted hosts; no view holds it.
#[test]
fn req_nfr_006_views_never_contain_the_checkpoint() {
    for (name, build) in STATES {
        let (mut engine, session) = build();
        for _ in 0..10 {
            let state = checkpoint_of(&engine, session);
            let secret = state.trim_start_matches("0x").to_lowercase();
            assert!(secret.len() >= 16, "a digest: {state}");
            for viewer in [Viewer::Player(P1), Viewer::Player(P2), Viewer::Spectator] {
                let view = json!(engine.get_player_view(session, viewer).unwrap());
                let view = view.to_string().to_lowercase();
                assert!(!view.contains(&secret), "{name}, {viewer:?}");
            }
            go_on(&mut engine, session);
        }
    }
}
