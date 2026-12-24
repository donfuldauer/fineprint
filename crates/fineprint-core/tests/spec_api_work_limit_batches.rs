// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Event batches, replacement effects and triggers above a work limit (REQ-EVENT-001,
//! REQ-EVENT-002, REQ-LOOP-001; CR 603.3, 614.5, 704.3). Public API only; synthetic cards only.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use support::*;

/// 4096 creature tokens of player 1 (as many as one resolution makes) and 10 creature cards. Then
/// a sorcery with `effect` resolves.
///
/// "Destroy all creatures" is not among the effects: its time grows with the square of the number
/// of creatures. These effects submit as many events and move as many creatures.
fn crowd(effect: Value) -> Live {
    let last = spell_of(
        "test.last",
        "Sorcery",
        "{0}",
        json!({ "effect": [effect, gain(1)] }),
    );
    let mut l = Live::new(game(vec![
        plain("{X}", json!([bodies(squared())])),
        creature("test.body", 1),
        last,
    ]));
    for _ in 0..10 {
        field(&mut l.t, "test.body");
    }
    let last = in_hand(&mut l.t, "test.last");
    l.cast(SPELL, Some(64), 64);
    l.both_pass();
    assert_eq!(battlefield(&l.t, "test."), (10, 4096));
    assert_eq!(l.faults, 0);
    // A sandbox command starts a new save point: the tokens are not made again for each answer.
    pool(&mut l.t, vec![]);
    cast(&mut l.t, last, "NORMAL");
    finish(&mut l.t);
    // The cards reach their owner's graveyard at once, so the owner orders them.
    let asked = l.resolve();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].reason.cr, "CR 404.3");
    l
}
fn assert_all_gone(l: &Live) {
    assert_eq!(battlefield(&l.t, "test."), (0, 0));
    assert_eq!(l.t.count("graveyards", "test.body"), 10);
    assert_eq!((l.t.life(1), l.faults), (21, 0));
    assert!(has_priority(&l.t));
}

/// REQ-EVENT-001, REQ-DSL-010, CR 608.2c, 704.3: one instruction deals damage to more than 4096
/// existing creatures, and the state-based action then moves them all.
#[test]
fn req_event_001_damage_to_more_creatures_than_the_limit() {
    let l = crowd(json!({"op": "DEAL_DAMAGE", "source": {"ref": "SELF"},
        "recipients": of_type("Creature"), "amount": lit(9)}));
    assert_all_gone(&l);
}

/// REQ-EVENT-001, CR 704.3: a state-based action moves more than 4096 creatures with toughness 0
/// or less at once.
#[test]
fn req_event_001_a_state_based_action_moves_more_than_the_limit() {
    let less = json!({"op": "MODIFY_PT", "power": 0, "toughness": -9});
    let l = crowd(change("7c", of_type("Creature"), less));
    assert_all_gone(&l);
}

// ---------------------------------------------------------------------------------------------
// Replacement effects.

const RUNAWAY: &str = "runaway";
const DOUBLE: &str = "double";

/// "If a player would be dealt combat damage, `factor` times that much instead."
fn inject(l: &mut Live, id: &str, factor: i64, again: bool) {
    let mut node = json!({"kind": "REPLACEMENT", "abilityId": id,
        "match": {"event": "DAMAGE_DEALT", "affected": {"players": "ALL_PLAYERS"},
            "filters": {"combat": true}},
        "replaceWith": [{"op": "MODIFY_EVENT", "set": {"multiply": factor}}]});
    if again {
        node["overrides614_5"] = json!(true);
    }
    arrange(
        &mut l.t,
        SandboxCommand::InjectReplacementEffect {
            node,
            controller: P1,
            source: None,
        },
    );
}
/// Player 1 attacks with everything in `turn` and goes to the second main phase. Of the
/// replacement effects on offer the harmless one is chosen, at the first question or, if `late`,
/// at the second.
fn attack(l: &mut Live, turn: u64, late: bool) {
    l.until(turn, "PRECOMBAT_MAIN", P1);
    let (mut attacked, mut offers) = (false, 0);
    for _ in 0..100 {
        let q = l.t.request();
        let a = match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                assert!(!attackers.is_empty());
                attacked = true;
                R::SubmitAttackers {
                    attacks: attackers.iter().map(|a| (a.0, a.1[0])).collect(),
                }
            }
            ChoicePayload::ChooseReplacementEffect { effects, .. } => {
                offers += 1;
                assert!(offers < 5, "asked again and again: {q:?}");
                let wanted = if late && offers == 1 { RUNAWAY } else { DOUBLE };
                let index = effects.iter().position(|e| e.contains(wanted));
                let index = index.unwrap_or_else(|| panic!("{wanted}: {q:?}"));
                R::SelectReplacement {
                    index: u32::try_from(index).unwrap(),
                }
            }
            _ if has_priority(&l.t) => {
                if l.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN" {
                    assert!(attacked);
                    assert_eq!(l.t.view()["turnInfo"]["turnNumber"], turn);
                    return;
                }
                R::PassPriority
            }
            _ => reply(&q, true),
        };
        l.send(a);
    }
    panic!("the combat phase does not end");
}
fn duel() -> Live {
    let mut l = Live::new(game(vec![creature("test.attacker", 3)]));
    field(&mut l.t, "test.attacker");
    l
}

/// REQ-EVENT-001, REQ-LOOP-001, CR 614.5: a replacement effect that applies to its own result for
/// ever is left out of the batch that it takes over a limit. The combat damage is dealt once, the
/// turn goes on, and the same happens in the next attack.
#[test]
fn req_event_001_a_runaway_replacement_effect_is_left_out() {
    let mut l = duel();
    inject(&mut l, RUNAWAY, 1, true);
    attack(&mut l, 3, false);
    assert_eq!((l.t.life(2), l.faults), (17, 1));
    attack(&mut l, 5, false);
    assert_eq!((l.t.life(2), l.faults), (14, 2));
    l.until(6, "PRECOMBAT_MAIN", P2);
}

/// REQ-EVENT-001, CR 614.5, 616.1: another replacement effect of the same event still applies,
/// once, in both timestamp orders and whichever is chosen first.
#[test]
fn req_event_001_a_harmless_effect_applies_next_to_a_runaway() {
    for (runaway_first, late) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut l = duel();
        for runaway in [runaway_first, !runaway_first] {
            if runaway {
                inject(&mut l, RUNAWAY, 1, true);
            } else {
                inject(&mut l, DOUBLE, 2, false);
            }
        }
        attack(&mut l, 3, late);
        let what = format!("runaway first: {runaway_first}, chosen late: {late}");
        assert_eq!((l.t.life(2), l.faults), (14, 1), "{what}");
    }
}

/// REQ-EVENT-001: control. Without the runaway effect the damage is doubled and no fault is
/// reported.
#[test]
fn req_event_001_a_harmless_effect_alone() {
    let mut l = duel();
    inject(&mut l, DOUBLE, 2, false);
    attack(&mut l, 3, false);
    assert_eq!((l.t.life(2), l.faults), (14, 0));
}

// ---------------------------------------------------------------------------------------------
// Triggers.

/// An artifact with `n` abilities, each "Whenever a token enters, you gain 1 life."
fn watcher(n: usize) -> CardDefinitionDSL {
    let entry = json!({"kind": "ENTERS",
        "subject": {"zones": ["BATTLEFIELD"], "pred": "IS_TOKEN"}});
    let all: Vec<Value> = (0..n)
        .map(|n| triggered(&format!("w{n}"), entry.clone(), json!([gain(1)])))
        .collect();
    card("test.watcher", "Artifact", &[], "{0}", json!(all))
}

/// REQ-EVENT-002, REQ-LOOP-001, CR 603.3: a batch of 65 tokens gives 65 times 64 triggers, more
/// than may wait. The tokens are there and no trigger of the batch is put on the stack.
#[test]
fn req_event_002_a_batch_with_too_many_triggers_gives_none() {
    let spell = plain("{0}", json!([things(lit(65)), gain(1)]));
    let mut l = Live::new(game(vec![watcher(32), spell]));
    field(&mut l.t, "test.watcher");
    field(&mut l.t, "test.watcher");
    l.cast(SPELL, None, 0);
    l.both_pass();
    assert!(has_priority(&l.t), "{:?}", l.t.request());
    assert_eq!((l.tokens(), stack(&l.t), l.faults), (65, 0, 1));
    assert_eq!(l.t.life(1), 21);
    l.goes_on();
    assert_eq!(l.t.life(1), 21);
}

/// REQ-EVENT-002, CR 603.3: the triggers of the other batches of the same resolution, before and
/// after the one that is too large, are put on the stack and resolve.
#[test]
fn req_event_002_triggers_of_other_batches_stay() {
    let gained = json!({"kind": "LIFE_GAINED", "subject": {"players": "ALL_PLAYERS"}});
    let drain = json!([{"op": "LOSE_LIFE", "player": {"ref": "EACH_OPPONENT"}, "amount": lit(1)}]);
    let all: Vec<Value> = (0..3)
        .map(|n| triggered(&format!("d{n}"), gained.clone(), drain.clone()))
        .collect();
    let drainer = card("test.drainer", "Artifact", &[], "{0}", json!(all));
    for (after, triggers) in [(false, 3), (true, 6)] {
        let mut effect = vec![gain(1), things(lit(65))];
        if after {
            effect.push(gain(1));
        }
        let spell = plain("{0}", json!(effect));
        let mut l = Live::new(game(vec![watcher(32), drainer.clone(), spell]));
        field(&mut l.t, "test.watcher");
        field(&mut l.t, "test.watcher");
        field(&mut l.t, "test.drainer");
        l.cast(SPELL, None, 0);
        l.both_pass();
        for _ in 0..5 {
            if has_priority(&l.t) {
                break;
            }
            // CR 603.3b: the order of the triggers.
            l.advance();
        }
        assert_eq!((l.tokens(), l.faults), (65, 1));
        assert_eq!(stack(&l.t), triggers);
        // A new save point: the large batch is not made again for each answer.
        pool(&mut l.t, vec![]);
        l.resolve();
        let lost = i64::try_from(triggers).unwrap();
        assert_eq!(l.t.life(1), if after { 22 } else { 21 });
        assert_eq!((l.t.life(2), l.faults), (20 - lost, 1));
        l.goes_on();
    }
}

/// REQ-EVENT-002, CR 603.3: control. A few tokens give their triggers, and no fault.
#[test]
fn req_event_002_a_small_batch_gives_its_triggers() {
    let spell = plain("{0}", json!([things(lit(1))]));
    let mut l = Live::new(game(vec![watcher(3), spell]));
    field(&mut l.t, "test.watcher");
    l.cast(SPELL, None, 0);
    l.resolve();
    assert_eq!((l.tokens(), l.t.life(1), l.faults), (1, 23, 0));
}
