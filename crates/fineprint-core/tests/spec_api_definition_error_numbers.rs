// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Life, counters and damage at the ends of the 64-bit range: a number that leaves it stops at the
//! limit, with the public fault of a work limit, and nothing else is lost (REQ-CORE-001,
//! REQ-NET-004, REQ-API-002). The range is the engine's; no rule covers it. Public API only;
//! synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const MAX: i64 = i64::MAX;
const HUGE: i64 = MAX - 1000;

fn kind(name: &str) -> Value {
    keyword("k", name, Value::Null)
}
/// Resolves the stack, or ends the game: gives its winners.
fn resolve_or_end(l: &mut Live) -> Option<Vec<PlayerId>> {
    for _ in 0..200 {
        if has_priority(&l.t) && stack(&l.t) == 0 {
            return None;
        }
        let a = if has_priority(&l.t) {
            R::PassPriority
        } else {
            reply(&l.t.request(), true)
        };
        if let Some(over) = l.send(a).game_over {
            return Some(over.winners);
        }
    }
    panic!("the match does not go on");
}

/// REQ-CORE-001, REQ-NET-004, REQ-API-002: life stops at the upper limit, by a spell, a trigger or
/// an ability, and what follows is carried out. Each resolution reports once.
#[test]
fn req_core_001_life_stops_at_the_upper_limit() {
    // Two spells.
    let mut l = open(&[
        ritual("test.first", json!([gains(huge())])),
        ritual(
            "test.second",
            json!([gain(1), gains(huge()), gain(2), loses(lit(3))]),
        ),
    ]);
    l.play("test.first");
    assert_eq!((l.life(), l.counted()), ((HUGE + 20, 20), (0, 0)));
    l.play("test.second");
    assert_eq!((l.life(), l.counted()), ((MAX, 17), (0, 1)));
    l.goes_on();
    // A spell and a trigger, at once.
    for trigger in [false, true] {
        let effect = json!([gain(1), gains(max()), loses(lit(3))]);
        let mut l = if trigger {
            open(&[thing(json!([enters(effect)]))])
        } else {
            open(&[ritual(THING, effect)])
        };
        l.play(THING);
        assert_eq!((l.life(), l.counted()), ((MAX, 17), (0, 1)));
        l.goes_on();
    }
    // An activated ability whose cost brings the total below the limit again.
    let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
    let mut l = open(&[thing(json!([activated("x", cost, json!([gains(max())]))]))]);
    l.play(THING);
    let it = found(&l.t, "battlefield", THING);
    for n in 1..=3 {
        l.activate(it, "x");
        assert_eq!(l.t.life(1), if n == 1 { 19 } else { MAX - 1 });
        l.resolve();
        assert_eq!((l.t.life(1), l.counted()), (MAX, (0, n)));
    }
    l.goes_on();
}

/// REQ-CORE-001, REQ-NET-004: at the limit exactly, nothing is out of range and nothing is
/// reported.
#[test]
fn req_net_004_the_limit_itself_is_no_fault() {
    let rest = math("SUB", max(), lit(20));
    let mut l = open(&[ritual(THING, json!([gains(rest)]))]);
    l.play(THING);
    assert_eq!((l.t.life(1), l.counted()), (MAX, (0, 0)));
    l.goes_on();
    let mut l = open(&[ritual(THING, json!([loses(max())]))]);
    l.begin(THING);
    assert_eq!(resolve_or_end(&mut l), Some(vec![P1]));
    assert_eq!((l.life(), l.counted()), ((20, 20 - MAX), (0, 0)));
}

/// REQ-CORE-001, REQ-NET-004: life stops at the lower limit, by loss or by damage, and a lethal
/// amount stays lethal.
#[test]
fn req_core_001_life_stops_at_the_lower_limit() {
    let lose = loses(max());
    let hit = damage(foes(), max());
    for effect in [
        json!([gain(1), lose, lose, gain(2)]),
        json!([gain(1), hit, hit, gain(2)]),
        json!([gain(1), lose, hit, gain(2)]),
    ] {
        let mut l = open(&[thing(json!([enters(effect)]))]);
        l.begin(THING);
        assert_eq!(resolve_or_end(&mut l), Some(vec![P1]), "player 2 has lost");
        assert_eq!((l.life(), l.counted()), ((23, i64::MIN), (0, 1)));
    }
}

/// REQ-CORE-001, REQ-NET-004, CR 120.3b: poison counters stop at the limit and still end the game.
#[test]
fn req_core_001_poison_stops_at_the_limit() {
    let hit = damage(foes(), max());
    let effect = json!([gain(1), hit, hit, gain(2)]);
    let mut l = open(&[bear(THING, json!([kind("INFECT"), enters(effect)]))]);
    l.begin(THING);
    assert_eq!(resolve_or_end(&mut l), Some(vec![P1]), "player 2 has lost");
    assert_eq!(l.t.view()["players"][1]["counters"]["poison"], MAX);
    assert_eq!((l.life(), l.counted()), ((23, 20), (0, 1)));
}

/// REQ-CORE-001, REQ-NET-004: counters on an object stop at the limit.
#[test]
fn req_core_001_counters_stop_at_the_limit() {
    let put = put_on_self("charge", huge());
    let effect = json!([put, gain(1), put, gain(2)]);
    let mut l = open(&[thing(json!([enters(effect)]))]);
    l.play(THING);
    assert_eq!(l.permanent(THING)["counters"]["charge"], MAX);
    assert_eq!((l.life(), l.counted()), ((23, 20), (0, 1)));
    l.goes_on();
}

/// REQ-CORE-001, REQ-EVENT-001, CR 614.1: a doubling replacement effect stops at the limit too.
#[test]
fn req_event_001_doubled_counters_stop_at_the_limit() {
    let double = json!([{"op": "MODIFY_EVENT", "set": {"multiply": 2}}]);
    let mut twice = replacing("d", "COUNTERS_PUT", anything(), double);
    twice["match"]["filters"] = json!({});
    let mut l = open(&[
        card("test.doubler", "Artifact", &[], "{0}", json!([twice])),
        thing(json!([enters(json!([
            gain(1),
            put_on_self("charge", huge()),
            put_on_self("storage", lit(3)),
            gain(2)
        ]))])),
    ]);
    l.play("test.doubler");
    l.play(THING);
    assert_eq!(
        l.permanent(THING)["counters"],
        json!({"charge": MAX, "storage": 6})
    );
    assert_eq!((l.life(), l.counted()), ((23, 20), (0, 1)));
    l.goes_on();
}

/// REQ-CORE-001, REQ-NET-004, CR 120.3e, 704.5g: marked damage stops at the limit; the creature is
/// destroyed if it can be. Lifelink gains stop at the limit as well (CR 120.3f).
#[test]
fn req_core_001_marked_damage_and_lifelink_stop_at_the_limit() {
    let hit = damage(itself(), max());
    for (word, stays, link) in [
        ("TRAMPLE", false, false),
        ("INDESTRUCTIBLE", true, false),
        ("LIFELINK", false, true),
    ] {
        let effect = json!([hit, hit, loses(lit(1))]);
        let mut l = open(&[bear(THING, json!([kind(word), enters(effect)]))]);
        l.play(THING);
        assert_eq!(
            l.t.count("battlefield", THING),
            usize::from(stays),
            "{word}"
        );
        assert_eq!(l.life(), (if link { MAX } else { 20 }, 19), "{word}");
        // Two numbers of one resolution are one report.
        assert_eq!(l.counted(), (0, 1), "{word}");
        l.goes_on();
    }
}

// ---------------------------------------------------------------------------------------------
// Combat.

/// Player 1 attacks with everything; player 2 blocks everything with `wall`, if there is one. Gives
/// the winners, or `None` in the second main phase.
fn fight(l: &mut Live, wall: Option<&str>) -> Option<Vec<PlayerId>> {
    for _ in 0..60 {
        let q = l.t.request();
        let a = match &q.payload {
            ChoicePayload::DeclareAttackers { attackers, .. } => R::SubmitAttackers {
                attacks: attackers.iter().map(|a| (a.0, a.1[0])).collect(),
            },
            ChoicePayload::DeclareBlockers { blockers } if wall.is_some() => {
                assert_eq!(blockers.len(), 1);
                R::SubmitBlockers {
                    blocks: vec![(blockers[0].0, blockers[0].1.clone())],
                }
            }
            _ if has_priority(&l.t) => {
                if l.t.view()["turnInfo"]["phase"] == "POSTCOMBAT_MAIN" {
                    return None;
                }
                R::PassPriority
            }
            _ => reply(&q, true),
        };
        if let Some(over) = l.send(a).game_over {
            return Some(over.winners);
        }
    }
    panic!("the combat phase does not end");
}
/// A hasty 2/2 that enters with `count` +1/+1 counters put by a trigger.
fn giant(id: &str, count: Value, word: &str) -> CardDefinitionDSL {
    let grows = enters(json!([put_on_self("+1/+1", count)]));
    bear(id, json!([haste(), kind(word), grows]))
}

/// REQ-CORE-001, REQ-NET-004, REQ-API-002, CR 510.2: two huge attackers and a small one with
/// lifelink: all damage is dealt, and the step reports once.
#[test]
fn req_core_001_combat_damage_of_two_huge_attackers() {
    let small = bear("test.small", json!([haste(), kind("LIFELINK")]));
    let mut l = open(&[
        giant("test.a", huge(), "TRAMPLE"),
        giant("test.b", huge(), "TRAMPLE"),
        small,
    ]);
    for id in ["test.a", "test.b", "test.small"] {
        l.play(id);
    }
    assert_eq!(l.counted(), (0, 0));
    assert_eq!(fight(&mut l, None), Some(vec![P1]));
    assert_eq!((l.life(), l.counted()), ((22, i64::MIN), (0, 1)));
}

/// The same with infect: poison counters instead of loss of life (CR 120.3b).
#[test]
fn req_core_001_combat_damage_of_two_huge_attackers_with_infect() {
    let mut l = open(&[
        giant("test.a", huge(), "INFECT"),
        giant("test.b", huge(), "INFECT"),
    ]);
    for id in ["test.a", "test.b"] {
        l.play(id);
    }
    assert_eq!(fight(&mut l, None), Some(vec![P1]));
    assert_eq!(l.t.view()["players"][1]["counters"]["poison"], MAX);
    assert_eq!((l.life(), l.counted()), ((20, 20), (0, 1)));
}

/// REQ-CORE-001, REQ-NET-004, CR 120.3f: an attacker with the greatest power and lifelink.
#[test]
fn req_core_001_combat_damage_of_a_greatest_attacker_with_lifelink() {
    let mut l = open(&[giant("test.a", max(), "LIFELINK")]);
    l.play("test.a");
    assert_eq!(fight(&mut l, None), Some(vec![P1]));
    assert_eq!((l.life(), l.counted()), ((MAX, 20 - MAX), (0, 1)));
}

/// REQ-CORE-001, REQ-API-002, CR 510.2: both huge attackers with lifelink are blocked by one small
/// indestructible creature with lifelink. No side loses its damage: player 1 is at the limit,
/// player 2 has gained 2, and the match goes on.
#[test]
fn req_core_001_neither_side_of_a_huge_combat_loses_its_damage() {
    const WALL: &str = "test.wall";
    let able = json!({"kind": "STATIC", "abilityId": "wide", "effects": [
        {"type": "RULE", "kind": "BLOCK_CAPACITY", "additional": 1}]});
    let wall = bear(
        WALL,
        json!([
            kind("LIFELINK"),
            keyword("i", "INDESTRUCTIBLE", Value::Null),
            able
        ]),
    );
    let mut l = open(&[
        giant("test.a", huge(), "LIFELINK"),
        giant("test.b", huge(), "LIFELINK"),
        wall,
    ]);
    for id in ["test.a", "test.b"] {
        l.play(id);
    }
    put(&mut l.t, WALL, ZoneId::Battlefield, P2);
    assert_eq!(fight(&mut l, Some(WALL)), None);
    assert_eq!((l.life(), l.counted()), ((MAX, 22), (0, 1)));
    for id in ["test.a", "test.b", WALL] {
        let all = l.t.view()["zones"]["battlefield"].clone();
        assert!(
            all.as_array().unwrap().iter().any(|o| o["cardDefId"] == id),
            "{id}"
        );
    }
    l.goes_on();
}
