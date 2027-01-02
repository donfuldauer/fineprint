// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A triggered ability that divides a counted amount, which can be zero (REQ-CAST-001,
//! REQ-EVENT-002; CR 107.1c, 601.2d, 603.3d). Synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

/// "When this enters, it deals X damage divided as you choose among `least` or more target
/// players, where X is the number of creatures you control. Gain 1 life."
fn divider(least: u32) -> CardDefinitionDSL {
    let mine = json!({"zones": ["BATTLEFIELD"], "op": "AND", "conditions": [
        {"pred": "IS_CREATURE"}, {"pred": "CONTROLLED_BY", "player": you()}]});
    let mut ability = enters(json!([
        {"op": "DEAL_DAMAGE", "source": itself(), "divided": true,
            "recipients": {"ref": "TARGET", "slot": 0}, "amount": {"COUNT": mine}},
        gain(1)
    ]));
    ability["targets"] = json!([{"slot": 0, "min": least, "max": u32::MAX,
        "selector": {"pred": "IS_PLAYER"}}]);
    thing(json!([ability]))
}

/// CR 601.2d, 603.3d: with nothing to divide, an ability that needs a target has no legal choice
/// and is removed; one that allows no target stays and does the rest. Neither is a broken
/// definition.
#[test]
fn req_cast_001_trigger_divides_a_count_of_zero() {
    for (least, life) in [(0, 21), (1, 20)] {
        let mut l = open(&[divider(least)]);
        l.play(THING);
        assert_eq!(l.counted(), (0, 0), "least {least}: {:?}", l.faults);
        assert_eq!(l.t.life(1), life, "least {least}");
        assert_eq!(l.t.life(2), 20);
    }
}

/// CR 107.1c, 601.2d: "any number of" targets includes none, whether or not there is something to
/// divide; such a spell resolves and does the rest.
#[test]
fn req_cast_001_spell_divides_among_no_target() {
    let mine = json!({"zones": ["BATTLEFIELD"], "pred": "IS_CREATURE"});
    let counters = json!({"op": "PUT_COUNTERS", "kind": "+1/+1", "divided": true,
        "objects": {"ref": "TARGET", "slot": 0}, "count": {"COUNT": mine}});
    let harm = json!({"op": "DEAL_DAMAGE", "source": itself(), "divided": true,
        "recipients": {"ref": "TARGET", "slot": 0}, "amount": lit(3)});
    for (divided, creatures) in [(counters.clone(), 0), (counters, 2), (harm, 2)] {
        let spell = spell_of(
            "test.spread",
            "Sorcery",
            "{0}",
            json!({"targets": [{"slot": 0, "min": 0, "max": u32::MAX, "selector": mine}],
                "effect": [divided, gain(1)]}),
        );
        let mut l = open(&[spell, bear("test.bear", json!([]))]);
        for _ in 0..creatures {
            l.play("test.bear");
        }
        let it = in_hand(&mut l.t, "test.spread");
        l.take(it);
        for _ in 0..4 {
            if !has_priority(&l.t) {
                l.send(R::SelectTargets {
                    targets: vec![vec![]],
                });
            }
        }
        l.resolve();
        assert_eq!(l.counted(), (0, 0), "{creatures}: {:?}", l.faults);
        assert_eq!(l.t.life(1), 21, "{creatures}");
    }
}
