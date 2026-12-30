// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Repeats, draws and nested instructions above a work limit (REQ-DSL-010, REQ-LOOP-001,
//! REQ-API-002; by analogy with CR 101.3, 609.3 and 608.2c; SRS 14.4.5). Public API only;
//! synthetic cards only.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use fineprint_core::api::GameOverReason;
use support::*;

/// "Repeat X times: create X tokens. You gain 1 life."
fn rows() -> CardDefinitionDSL {
    let row = repeat(json!("X"), json!([things(json!("X"))]));
    plain("{X}", json!([row, gain(1)]))
}

/// REQ-DSL-010, REQ-API-002: one resolution creates at most 4096 tokens in total, also inside
/// REPEAT. At X = 255 the first 16 rows fit, each later one is left out whole, and one fault is
/// reported.
#[test]
fn req_dsl_010_repeated_tokens_share_one_limit() {
    let mut l = Live::new(game(vec![rows()]));
    l.cast(SPELL, Some(255), 255);
    l.both_pass();
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (4080, 21, 1));
    assert_eq!(l.t.count("graveyards", SPELL), 1);
    assert!(has_priority(&l.t));
}

/// REQ-DSL-010: 64 rows of 64 tokens are exactly the limit.
#[test]
fn req_dsl_010_repeated_tokens_up_to_the_limit() {
    let mut l = Live::new(game(vec![rows()]));
    l.cast(SPELL, Some(64), 64);
    l.both_pass();
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (4096, 21, 0));
}

/// REQ-DSL-010: the total counts over the instructions of one resolution, not over the next one.
#[test]
fn req_dsl_010_one_token_above_the_total_is_left_out() {
    let effect = json!([things(squared()), things(lit(1)), gain(1)]);
    let one = spell_of(
        "test.one",
        "Sorcery",
        "{0}",
        json!({"effect": [things(lit(1))]}),
    );
    let mut l = Live::new(game(vec![plain("{X}", effect), one]));
    l.cast(SPELL, Some(64), 64);
    l.both_pass();
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (4096, 21, 1));
    l.cast("test.one", None, 0);
    l.both_pass();
    assert_eq!((l.tokens(), l.faults), (4097, 1));
}

/// REQ-DSL-010, REQ-LOOP-001, SRS 14.4.5: the completed iterations of REPEAT_WHILE stay, the loop
/// ends with a fault, the later instruction is carried out and the match is not paused.
#[test]
fn req_loop_001_repeat_while_past_its_bound_keeps_its_iterations() {
    let endless = json!({"op": "REPEAT_WHILE", "cond": always(true), "maxIter": 3,
        "body": [gain(1)]});
    let mut l = Live::new(refused_game(
        vec![plain("{0}", json!([endless, gain(10)]))],
        "",
    ));
    l.cast(SPELL, None, 0);
    l.both_pass();
    assert_eq!((l.t.life(1), l.faults), (33, 1));
    assert!(has_priority(&l.t));
    assert_eq!(l.t.count("graveyards", SPELL), 1);
    l.goes_on();
}

/// REQ-LOOP-001, REQ-DSL-010: once a resolution has run a million nested instructions the rest is
/// not carried out; the object finishes resolving and the match is not paused.
#[test]
fn req_loop_001_nested_instruction_budget_ends_the_resolution() {
    let nothing = json!([{"op": "IF", "cond": always(false), "then": [gain(100)]}]);
    let long = repeat(lit(LIMIT), json!([repeat(lit(LIMIT), nothing)]));
    let mut l = Live::new(refused_game(
        vec![plain("{0}", json!([gain(1), long, gain(10)]))],
        "",
    ));
    l.cast(SPELL, None, 0);
    l.both_pass();
    assert_eq!((l.t.life(1), l.faults), (21, 1));
    assert_eq!((stack(&l.t), l.t.count("graveyards", SPELL)), (0, 1));
    assert!(has_priority(&l.t));
    l.send(R::PassPriority);
    assert_eq!(l.faults, 1);
}

/// REQ-DSL-010, REQ-CAST-001, CR 608.2c: a REPEAT of 4097 does nothing, not even once, and the
/// later instruction is carried out. The body
/// would gain life each time.
#[test]
fn req_dsl_010_repeat_above_the_limit_does_nothing() {
    let effect = json!([gain(2), repeat(seventeen_x(), json!([gain(1)])), gain(10)]);
    let mut l = Live::new(game(vec![plain("{X}", effect)]));
    l.cast(SPELL, Some(241), 241);
    l.both_pass();
    assert_eq!((l.t.life(1), l.faults), (32, 1));
    assert_eq!((l.t.count("graveyards", SPELL), mana_left(&l.t)), (1, 0));
    l.goes_on();
}

/// The cards in player 1's library.
fn library(l: &Live) -> usize {
    let v = json!(l.t.engine.get_omniscient_state(l.t.session).unwrap());
    let p1 = &v["zones"]["libraries"]["PLAYER_1"];
    p1.as_array()
        .map(Vec::len)
        .or_else(|| p1["count"].as_u64().map(|n| usize::try_from(n).unwrap()))
        .unwrap_or_else(|| panic!("{p1}"))
}
/// The cards in player 1's hand.
fn hand(l: &Live) -> usize {
    l.t.view()["zones"]["hands"]["PLAYER_1"]
        .as_array()
        .unwrap()
        .len()
}
/// "Draw 17 times X cards. You gain 1 life." with this X and this replacement of draws.
fn huge_draw(x: u64, affected: Option<Value>) -> (Live, usize, usize, StepResult) {
    let effect = json!([draw(seventeen_x()), gain(1)]);
    let mut cards = vec![plain("{X}", effect)];
    let replaced = affected.is_some();
    if let Some(affected) = affected {
        // "If a player would draw a card, you gain 1 life instead."
        let no_draw = json!([{"kind": "REPLACEMENT", "abilityId": "no_draw",
            "functionsIn": ["BATTLEFIELD"],
            "match": {"event": "DRAWN", "affected": affected},
            "replaceWith": [{"op": "INSTEAD", "instructions": [gain(1)]}]}]);
        cards.push(card("test.no_draw", "Artifact", &[], "{0}", no_draw));
    }
    let mut l = Live::new(game(cards));
    if replaced {
        field(&mut l.t, "test.no_draw");
    }
    l.cast(SPELL, Some(x), usize::try_from(x).unwrap());
    let (held, left) = (hand(&l), library(&l));
    assert!(left > 0);
    l.send(R::PassPriority);
    let r = l.send(R::PassPriority);
    (l, held, left, r)
}

/// REQ-DSL-010, CR 121.4: a DRAW above the limit draws the whole library, and the player loses for
/// drawing from an empty library, without a fault. A replacement effect that applies to the other
/// player's draws only changes nothing.
#[test]
fn req_dsl_010_a_huge_draw_empties_the_library_and_loses() {
    let other = json!({"players": "OTHER_PLAYERS"});
    // X = 2 draws 34 cards, more than the library has: the control.
    for (x, affected) in [
        (2, None),
        (2, Some(other.clone())),
        (241, None),
        (241, Some(other)),
    ] {
        let (l, held, left, r) = huge_draw(x, affected);
        assert_eq!(l.faults, 0);
        let end = r.game_over.expect("the player loses");
        assert_eq!((end.winners, end.losers), (vec![P2], vec![P1]));
        assert_eq!(end.reason, GameOverReason::StateBasedAction);
        assert_eq!((hand(&l), library(&l)), (held + left, 0));
        assert_eq!(l.t.life(1), 21);
    }
}

/// REQ-DSL-010, REQ-EVENT-001, CR 101.3: with a replacement effect that could apply to the draws,
/// a DRAW above the limit does nothing at all.
#[test]
fn req_dsl_010_a_huge_draw_that_could_be_replaced_is_left_out() {
    // X = 2 is the control: each of the 34 draws is replaced.
    for (x, life, faults) in [(2, 55, 0), (241, 21, 1)] {
        let (mut l, held, left, _) = huge_draw(x, Some(json!({"players": "ALL_PLAYERS"})));
        assert_eq!((hand(&l), library(&l), l.faults), (held, left, faults));
        assert_eq!(l.t.life(1), life);
        l.goes_on();
    }
}
