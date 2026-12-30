// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Several dice or coins in one instruction, and rules that add dice to a roll (REQ-DSL-010,
//! REQ-DSL-014, REQ-CORE-004; CR 614.1a, 705, 706). Dice with one side make the results certain.
//! Public API; synthetic cards.

#[path = "spec_api_registration_support.rs"]
mod support;

use support::*;

fn read(key: &str) -> Value {
    json!({"MEMORY": format!("trial.{key}")})
}
/// Counters named after what each of `keys` counts, on the console.
fn note(keys: &[&str]) -> Value {
    keys.iter()
        .map(|key| put_on_self(key, read(key)))
        .collect::<Vec<_>>()
        .into()
}
fn dice(count: i64, sides: i64, body: Value) -> Value {
    json!([{"op": "RANDOM_TRIAL", "player": you(), "action": "ROLL_DIE", "sides": sides,
        "count": lit(count), "body": body}])
}
fn coins(count: i64, body: Value) -> Value {
    json!([{"op": "RANDOM_TRIAL", "player": you(), "action": "FLIP_COIN", "count": lit(count),
        "uncalled": true, "body": body}])
}
fn counters(t: &Table) -> Value {
    t.objects("battlefield", CONSOLE)[0]["counters"].clone()
}
fn of(counters: &Value, kind: &str) -> i64 {
    counters[kind].as_i64().unwrap_or(0)
}

/// REQ-DSL-010, CR 706: the body runs once, after all the dice, and reads their results together.
#[test]
fn req_dsl_010_the_body_reads_all_the_dice() {
    let body = note(&["total", "distinct", "highest", "even", "odd"]);
    let mut t = game(vec![console(&[("ones", dice(4, 1, body))])]);
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "ones");
    complete(&mut t);
    let seen = counters(&t);
    for (key, n) in [
        ("total", 4),
        ("distinct", 1),
        ("highest", 1),
        ("even", 0),
        ("odd", 4),
    ] {
        assert_eq!(of(&seen, key), n, "{key}: {seen}");
    }
}

/// REQ-DSL-010: every die has an even or an odd result, whatever the results are.
#[test]
fn req_dsl_010_even_and_odd_results_add_up() {
    let body = note(&["total", "even", "odd", "highest"]);
    let mut t = game(vec![console(&[("many", dice(9, 6, body))])]);
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "many");
    complete(&mut t);
    let seen = counters(&t);
    assert_eq!(of(&seen, "even") + of(&seen, "odd"), 9, "{seen}");
    assert!((9..=54).contains(&of(&seen, "total")), "{seen}");
    assert!((1..=6).contains(&of(&seen, "highest")), "{seen}");
}

/// REQ-DSL-010, CR 705.1: coins that nobody calls have sides, and no one wins or loses them.
#[test]
fn req_dsl_010_uncalled_coins_have_sides() {
    let body = note(&["heads", "tails"]);
    let mut t = game(vec![console(&[("toss", coins(7, body))])]);
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "toss");
    complete(&mut t);
    let seen = counters(&t);
    assert_eq!(of(&seen, "heads") + of(&seen, "tails"), 7, "{seen}");
}

/// REQ-DSL-010, CR 705: "until you lose a flip" ends with the one flip that is lost.
#[test]
fn req_dsl_010_flips_until_the_first_loss() {
    let flips = json!([{"op": "RANDOM_TRIAL", "player": you(), "action": "FLIP_COIN",
        "untilLoss": true, "body": note(&["losses"])}]);
    let mut t = game(vec![console(&[("streak", flips)])]);
    let c = field(&mut t, CONSOLE);
    activate(&mut t, c, "streak");
    complete(&mut t);
    assert_eq!(of(&counters(&t), "losses"), 1);
}

/// REQ-DSL-014, CR 614.1a: a rule that adds dice ignores as many rolls, so one die still gives one
/// result, and only its controller rolls more.
#[test]
fn req_dsl_014_added_dice_are_ignored_again() {
    let law = card(
        DEVICE,
        "Artifact",
        &[],
        "{0}",
        json!([replacing(
            "law",
            "ROLLED_DIE",
            you(),
            json!([{"op": "MODIFY_EVENT", "set": {"extraDice": 2}}])
        )]),
    );
    let body = note(&["total", "odd"]);
    let mut t = game(vec![law, console(&[("ones", dice(3, 1, body))])]);
    let c = field(&mut t, CONSOLE);
    field(&mut t, DEVICE);
    activate(&mut t, c, "ones");
    complete(&mut t);
    let seen = counters(&t);
    assert_eq!((of(&seen, "total"), of(&seen, "odd")), (3, 3), "{seen}");
}

/// REQ-DSL-010: members that contradict each other are refused.
#[test]
fn req_dsl_010_contradicting_members_are_refused() {
    for wrong in [
        json!({"op": "RANDOM_TRIAL", "player": you(), "action": "ROLL_DIE", "sides": 6,
            "untilLoss": true, "body": []}),
        json!({"op": "RANDOM_TRIAL", "player": you(), "action": "ROLL_DIE", "sides": 6,
            "uncalled": true, "body": []}),
        json!({"op": "RANDOM_TRIAL", "player": you(), "action": "FLIP_COIN",
            "count": lit(2), "untilLoss": true, "body": []}),
    ] {
        assert!(
            serde_json::from_value::<fineprint_dsl::effect::Instruction>(wrong.clone()).is_err(),
            "{wrong}"
        );
    }
}
