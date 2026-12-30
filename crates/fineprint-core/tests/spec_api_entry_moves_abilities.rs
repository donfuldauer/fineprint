// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A copied ninjutsu ability and a damage prevention inside SOLVED (issues #425, #505;
//! CR 702.49a, 707.10, 702.169b; REQ-DSL-014, REQ-EVENT-001).
//! Black-box, public match API; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use fineprint_core::state::DesignationValue;
use support::*;

const SCOUT: &str = "test.scout";
const SNEAK: &str = "test.sneak";
const COPIER: &str = "test.copier";
const CASE: &str = "test.case";
const BURN: &str = "test.burn";

/// Passes until player 1 has priority with an empty stack in the declare blockers step, with
/// every creature attacking player 2.
fn to_blockers(l: &mut Live) {
    for _ in 0..600 {
        let q = l.t.request();
        if has_priority(&l.t) && q.chooser == P1 {
            let v = l.t.view();
            if v["turnInfo"]["step"] == "DECLARE_BLOCKERS" {
                return;
            }
        }
        if let ChoicePayload::DeclareAttackers { attackers, .. } = &q.payload {
            let attacks = attackers.iter().map(|a| (a.0, a.1[0])).collect();
            l.send(R::SubmitAttackers { attacks });
        } else {
            l.advance();
        }
    }
    panic!("no blockers step: {}", l.t.view()["turnInfo"]);
}

/// REQ-DSL-014; CR 702.49a, 707.10: a copy of a ninjutsu ability that resolves first puts the card
/// onto the battlefield tapped and attacking what the returned creature attacked; the original
/// then does nothing.
#[test]
fn req_dsl_014_a_copied_ninjutsu_ability_puts_the_card_in_attacking() {
    let copier = card(
        COPIER,
        "Instant",
        &[],
        "{0}",
        json!([{"kind": "SPELL", "abilityId": "run",
            "targets": [target(0, json!({"zones": ["STACK"]}))],
            "effect": [{"op": "COPY_SPELL_OR_ABILITY",
                "objects": {"ref": "TARGET", "slot": 0}}]}]),
    );
    let sneak = bear(
        SNEAK,
        json!([keyword("in", "NINJUTSU", json!({"cost": mana("{0}")}))]),
    );
    let mut l = open(&[bear(SCOUT, json!([])), sneak, copier]);
    field(&mut l.t, SCOUT);
    let it = in_hand(&mut l.t, SNEAK);
    let copy = in_hand(&mut l.t, COPIER);
    to_blockers(&mut l);
    l.activate(it, "in");
    assert!(find(&l.t, "battlefield", SCOUT).is_none(), "returned");
    l.take(copy);
    while !has_priority(&l.t) {
        if matches!(l.t.request().payload, ChoicePayload::ChooseTargets { .. }) {
            let first = legal_targets(&l.t)[0][0];
            l.send(R::SelectTargets {
                targets: vec![vec![first]],
            });
        } else {
            l.advance();
        }
    }
    assert_eq!(stack(&l.t), 2);
    // The copy is on top of the original once the copier has resolved.
    while find(&l.t, "graveyards", COPIER).is_none() || !has_priority(&l.t) {
        l.advance();
    }
    assert_eq!(stack(&l.t), 2);
    for mut l in [l.restored(), l] {
        while stack(&l.t) > 1 || !has_priority(&l.t) {
            l.advance();
        }
        let entered = l.permanent(SNEAK);
        assert_eq!(entered["status"]["tapped"], true);
        assert!(entered["combatState"]["attacking"].is_string(), "{entered}");
        l.resolve();
        assert_eq!(l.permanent(SNEAK)["objectId"], entered["objectId"]);
        l.until(3, "POSTCOMBAT_MAIN", P1, false);
        assert_eq!(l.life(), (20, 18));
        assert_eq!(l.counted(), (0, 0));
    }
}

/// A match with the creature on the battlefield and "2 damage to each creature" in hand.
fn burned(creature: CardDefinitionDSL, solved: bool) -> bool {
    let burn = json!([damage(within("BATTLEFIELD", has_type("Creature")), lit(2))]);
    let mut l = open(&[creature, ritual(BURN, burn)]);
    let it = field(&mut l.t, CASE);
    if solved {
        l.arrange(SandboxCommand::MutatePermanent {
            object: it,
            mutations: vec![PermanentMutation::SetDesignation {
                key: "solved".into(),
                value: DesignationValue::Flag,
            }],
        });
    }
    // A save keeps only the definitions that the match uses.
    in_hand(&mut l.t, BURN);
    let mut l = l.restored();
    l.play(BURN);
    assert_eq!(l.counted(), (0, 0));
    find(&l.t, "battlefield", CASE).is_none()
}

/// REQ-DSL-014, REQ-EVENT-001; CR 702.169b: a damage prevention inside SOLVED works only while the
/// permanent is solved, and its `affected` names what is dealt the damage.
#[test]
fn req_dsl_014_a_prevention_inside_solved_needs_the_solved_designation() {
    let case = |affected: Value| {
        let safe = json!({"kind": "REPLACEMENT", "abilityId": "safe",
            "match": {"event": "DAMAGE_DEALT", "affected": affected},
            "replaceWith": [{"op": "PREVENT"}]});
        bear(
            CASE,
            json!([keyword("case", "SOLVED", json!({"ability": safe}))]),
        )
    };
    for zones in [json!(["BATTLEFIELD", "STACK"]), json!(["BATTLEFIELD"])] {
        let affected = json!({"zones": zones});
        for solved in [false, true] {
            let died = burned(case(affected.clone()), solved);
            assert_eq!(died, !solved, "{affected}, solved: {solved}");
        }
    }
    let other = json!({"zones": ["BATTLEFIELD"], "pred": "IS_LAND"});
    assert!(burned(case(other), true), "it protects only lands");
}

/// REQ-DSL-014, REQ-EVENT-001: the prevention of the other keywords still names the sources.
#[test]
fn req_dsl_014_protection_still_prevents_damage() {
    let safe = keyword("safe", "PROTECTION", json!({"from": "EVERYTHING"}));
    assert!(!burned(bear(CASE, json!([safe])), false));
    assert!(burned(bear(CASE, json!([])), false));
}
