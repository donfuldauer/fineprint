// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Extra turns with something to say about themselves, turns that nobody may begin, and control of
//! another player's next turn (REQ-TURN-003, REQ-DSL-015, REQ-CORE-006).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use live::*;

fn active(t: &Table) -> (u64, String) {
    let info = &t.view()["turnInfo"];
    (
        info["turnNumber"].as_u64().unwrap(),
        info["activePlayerId"].as_str().unwrap_or("").to_owned(),
    )
}
/// The active players of the turns from now up to turn `last`.
fn turns(t: &mut Table, last: u64) -> Vec<String> {
    let mut out: Vec<(u64, String)> = vec![];
    for _ in 0..600 {
        let now = active(t);
        if now.0 > last {
            return out.into_iter().map(|(_, p)| p).collect();
        }
        if out.last().is_none_or(|seen| seen.0 != now.0) {
            out.push(now);
        }
        t.step();
    }
    panic!("turn {last} never ends: {:?}", active(t));
}
fn opponent() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
fn in_game(t: &Table, seat: usize) -> bool {
    t.view()["players"][seat - 1]["inGame"] == true
}
fn extra(params: Value) -> Value {
    turn("extra_turn", params)
}
fn permanent(id: &str, ability: Value) -> CardDefinitionDSL {
    card(id, "Artifact", &[], "{0}", json!([ability]))
}
fn rule(id: &str, effect: Value) -> CardDefinitionDSL {
    permanent(
        &format!("test.{id}"),
        json!({"kind": "STATIC", "abilityId": id, "effects": [effect]}),
    )
}

/// REQ-TURN-003, CR 500.7, 603.7: what an effect says about "that turn" happens in the extra turn
/// and in no other one.
#[test]
fn req_turn_003_the_end_of_the_extra_turn_loses_the_game() {
    let lose = native(
        "native.game.result",
        json!({"outcome": "LOSE", "player": you()}),
    );
    let end = json!({"mode": "PHASE_STEP", "step": "END", "whose": everyone()});
    let mut then = delayed(end, json!([lose]));
    then["thisTurn"] = json!(true);
    let mut t = staged(
        3,
        vec![button("go", json!([extra(json!({"then": [then]}))]))],
    );
    press(&mut t, "go", &[]);
    let (_, seen) = outcome(&mut t, &|t: &mut Table| {
        let first = turns(t, 1);
        t.advance_to(2, "MAIN");
        let alive = in_game(t, 1);
        let next = turns(t, 3);
        (first, alive, next, in_game(t, 1))
    });
    let names = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        seen,
        (
            names(&["PLAYER_1"]),
            true,
            names(&["PLAYER_1", "PLAYER_2"]),
            false
        )
    );
}

/// REQ-TURN-003, CR 614.10: an extra turn without its untap step.
#[test]
fn req_turn_003_an_extra_turn_can_lack_a_step() {
    let tap = json!([{"op": "TAP_OR_UNTAP", "objects": {"ref": "SELF"}, "action": "TAP"}]);
    let mut t = staged(
        2,
        vec![
            button("tap", tap),
            button("plain", json!([extra(json!({}))])),
            button("go", json!([extra(json!({"without": ["Untap"]}))])),
        ],
    );
    let tapped = |t: &Table| t.objects("battlefield", CONSOLE)[0]["status"]["tapped"] == true;
    press(&mut t, "tap", &[]);
    press(&mut t, "go", &[]);
    let (_, seen) = outcome(&mut t, &|t: &mut Table| {
        t.advance_to(2, "MAIN");
        let still = (active(t).1, tapped(t));
        press(t, "plain", &[]);
        t.advance_to(3, "MAIN");
        (still, active(t).1, tapped(t))
    });
    let me = "PLAYER_1".to_owned();
    assert_eq!(seen, ((me.clone(), true), me, false));
}

/// REQ-TURN-003, CR 500.7, 724.1: the controlled turn is the next one that the player takes, and
/// the extra turn follows it.
#[test]
fn req_turn_003_control_of_a_turn_and_an_extra_turn_after_it() {
    let mut t = staged(
        2,
        vec![button(
            "go",
            json!([
                turn("control_player", json!({"player": opponent()})),
                extra(json!({"player": opponent(), "afterNextTurn": true})),
            ]),
        )],
    );
    press(&mut t, "go", &[]);
    let (_, seen) = outcome(&mut t, &|t: &mut Table| {
        t.advance_to(2, "MAIN");
        ((active(t).1, t.request().chooser), turns(t, 4))
    });
    assert_eq!(seen.0, ("PLAYER_2".to_owned(), P1), "player 1 decides");
    assert_eq!(seen.1, ["PLAYER_2", "PLAYER_2", "PLAYER_1"]);
}

/// REQ-TURN-003, CR 614.10: a rule makes opponents skip every extra turn. The turn is lost with
/// everything that was to happen in it; normal turns and other players' extra turns stay.
#[test]
fn req_turn_003_a_player_skips_every_extra_turn() {
    let skip = json!({"type": "RULE", "kind": "SKIP", "turn": "EXTRA", "players": opponent()});
    let then = json!([gain_by(opponent(), 5)]);
    let mut t = staged_with(
        2,
        vec![
            button(
                "theirs",
                json!([extra(json!({"player": opponent(), "then": then}))]),
            ),
            button("mine", json!([extra(json!({}))])),
        ],
        vec![rule("refusal", skip)],
    );
    let free = plain_fork(&mut t);
    let order = |t: &mut Table| {
        press(t, "theirs", &[]);
        press(t, "mine", &[]);
        (turns(t, 4), lives(t)[0])
    };
    let before = lives(&t)[0];
    let without = within(&mut t, free, order);
    assert_eq!(
        without,
        (
            ["PLAYER_1", "PLAYER_1", "PLAYER_2", "PLAYER_2"]
                .map(str::to_owned)
                .to_vec(),
            before + 5
        )
    );
    t.act("test.refusal", None);
    let (_, with) = outcome(&mut t, &order);
    assert_eq!(
        with,
        (
            ["PLAYER_1", "PLAYER_1", "PLAYER_2", "PLAYER_1"]
                .map(str::to_owned)
                .to_vec(),
            before
        )
    );
}

/// REQ-DSL-014: the facts whether this is an extra turn and whether the player ever began one.
#[test]
fn req_dsl_014_facts_about_extra_turns() {
    let test = |key: &str, n: i64| {
        json!({"op": "IF", "cond": {"pred": "COMPARE", "cmp": "EQ",
            "lhs": {"MEMORY": key}, "rhs": lit(1)}, "then": [gain(n)]})
    };
    let mut t = staged(
        2,
        vec![
            button(
                "ask",
                json!([test("turn.extra", 1), test("controller.begunExtraTurn", 10)]),
            ),
            button("go", json!([extra(json!({}))])),
        ],
    );
    press(&mut t, "go", &[]);
    let (_, gained) = outcome(&mut t, &|t: &mut Table| {
        let mut out = vec![];
        let mut last = lives(t)[0];
        for turn in [1, 2, 4] {
            t.advance_to(turn, "MAIN");
            press(t, "ask", &[]);
            out.push(lives(t)[0] - last);
            last = lives(t)[0];
        }
        out
    });
    assert_eq!(gained, [0, 11, 10]);
}

/// CR 101.2, 701.23: a player who can't search finds nothing, but does the rest.
#[test]
fn req_dsl_014_a_player_who_cant_search_finds_nothing() {
    let search = json!([{"op": "SEARCH_LIBRARY", "player": you(), "count": lit(1),
        "selector": {"zones": ["LIBRARY"], "pred": "HAS_CARD_TYPE", "value": {"name": "Artifact"}},
        "toZone": "HAND"}, gain(1)]);
    let ban = json!({"type": "RULE", "kind": "PROHIBITION", "action": "SEARCH_LIBRARY",
        "players": everyone()});
    let mut t = staged_with(2, vec![button("go", search)], vec![rule("ban", ban)]);
    t.act("test.ban", None);
    let before = (t.view()["players"][0]["libraryCount"].clone(), lives(&t)[0]);
    press(&mut t, "go", &[]);
    let after = (t.view()["players"][0]["libraryCount"].clone(), lives(&t)[0]);
    assert_eq!(after, (before.0, before.1 + 1));
}
