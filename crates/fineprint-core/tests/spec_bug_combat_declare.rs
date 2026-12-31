// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Entrants that would attack their own controller, and timed-out combat declarations when a
//! creature must attack or block (REQ-TURN-002, REQ-TEST-001; CR 508.1d, 508.4a, 509.1c).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use live::*;

fn fighter(extra: Value) -> CardDefinitionDSL {
    card(
        "test.fighter",
        "Creature",
        &[],
        "{0}",
        json!([{"kind":"KEYWORD","abilityId":"h","keyword":"HASTE"}, extra]),
    )
}
fn table(extra: Value, seats: usize) -> Table {
    let mut t = Table::new(&[(fighter(extra), 9)], seats, 6);
    t.act("test.fighter", None);
    t
}
fn must(rule: Value) -> Value {
    json!({"kind":"STATIC","abilityId":"must","effects":[rule]})
}

#[test]
fn a_token_cannot_enter_attacking_its_controller() {
    let copies = triggered(
        "copies",
        on_event("ATTACKS", json!({"ref":"SELF"})),
        json!([{"op":"FOR_EACH","iterator":everyone(),"bind":"$p","body":[
            {"op":"CREATE_COPY_TOKEN","of":{"ref":"SELF"},"except":{"attacking":"$p"}}]}]),
    );
    let mut t = table(copies, 3);
    for _ in 0..60 {
        match t.request().payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                t.answer(R::SubmitAttackers {
                    attacks: vec![(attackers[0].0, ChoiceTarget::Player(P2))],
                });
                break;
            }
            _ => t.step(),
        }
    }
    settle(&mut t);
    // Token copies have a definition of their own.
    let mut attacked: Vec<String> = t.view()["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["combatState"]["attacking"].to_string())
        .collect();
    attacked.sort();
    // The declared attacker, one token for each opponent, and one that is not attacking.
    assert_eq!(
        attacked,
        ["\"PLAYER_2\"", "\"PLAYER_2\"", "\"PLAYER_3\"", "null"]
    );
}

#[test]
fn a_timed_out_declaration_of_a_forced_attacker_is_legal() {
    let rule = json!({"type":"RULE","kind":"ATTACK_REQUIREMENT","attackers":{"ref":"SELF"}});
    let mut t = table(must(rule), 2);
    for _ in 0..30 {
        let q = t.request();
        if matches!(q.payload, ChoicePayload::DeclareAttackers { .. }) {
            let r = t.engine.submit_timeout(t.session, q.chooser);
            assert!(r.is_ok(), "{:?}", r.err());
            return;
        }
        t.step();
    }
    panic!("no declaration");
}

#[test]
fn a_timed_out_declaration_of_a_forced_blocker_is_legal() {
    let rule = json!({"type":"RULE","kind":"BLOCK_REQUIREMENT","blockers":{"ref":"SELF"}});
    let mut t = table(must(rule), 2);
    // Player 2 plays one in turn 2; player 1 attacks in turn 3.
    t.advance_to(2, "MAIN");
    while t.request().chooser != P2 {
        t.step();
    }
    open_action(&mut t, "test.fighter");
    settle(&mut t);
    t.advance_to(3, "MAIN");
    for _ in 0..40 {
        let q = t.request();
        match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => {
                let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
                t.answer(R::SubmitAttackers { attacks });
            }
            ChoicePayload::DeclareBlockers { .. } => {
                let r = t.engine.submit_timeout(t.session, q.chooser);
                assert!(r.is_ok(), "{:?}", r.err());
                return;
            }
            _ => t.step(),
        }
    }
    panic!("no block declaration");
}
