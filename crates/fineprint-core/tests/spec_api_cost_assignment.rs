// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cost that picks objects can be paid whenever some choice of objects pays all of it, whatever
//! entered first (issue #448; REQ-CAST-001, REQ-API-002, REQ-DSL-007; CR 601.2h, 602.2b, 118.3).
//! Public match API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

/// Creatures of these creature types.
fn folk(id: &str, types: &[&str]) -> CardDefinitionDSL {
    card(id, &["Creature"], types, 2, json!([]))
}
fn of(subtype: &str) -> Value {
    on_board(&[kind(subtype)])
}

/// Whether "go" with `cost` is offered next to these permanents.
fn offered(cost: &Value, extra: &[CardDefinitionDSL], names: &[&str]) -> bool {
    let (g, id, _) = Game::board_of(cost, extra, names);
    g.offered(id, "go")
}

/// In every entry order of `names`, `cost` is offered and default answers pay it.
fn payable_in_every_order(cost: &Value, extra: &[CardDefinitionDSL], names: &[&str]) {
    for order in orders(names) {
        let (mut g, id, _) = Game::board_of(cost, extra, &order);
        assert!(g.offered(id, "go"), "not offered: {order:?} {cost}");
        g.pay(id);
    }
}
fn unpayable_in_every_order(cost: &Value, extra: &[CardDefinitionDSL], names: &[&str]) {
    for order in orders(names) {
        assert!(!offered(cost, extra, &order), "offered: {order:?} {cost}");
    }
}

// ---------------------------------------------------------------------------------------------
// The table of the issue.

/// One row, for both entry orders and every shape: the only assignment pays without a question,
/// with exactly these events. `narrow_first`: the 5/5 pays the first item.
fn row(cost: &Value, narrow_first: bool, events: [&str; 2]) {
    for cost in shapes(cost) {
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let (mut g, id, _) = Game::board_of(&cost, &[], &names);
            assert!(g.offered(id, "go"), "not offered: {names:?} {cost}");
            let (small, large) = (g.board(SMALL)[0].get(), g.board(LARGE)[0].get());
            let order = if narrow_first {
                [large, small]
            } else {
                [small, large]
            };
            let life = g.life();
            g.begin(id);
            assert_eq!(g.next_pick(), None, "only one choice: {names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), life + 1, "{names:?} {cost}");
            let wanted = [(events[0], order[0]), (events[1], order[1])];
            assert_eq!(g.log, wanted, "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, REQ-DSL-007, REQ-API-002, CR 601.2h, 602.2b: "sacrifice a creature, sacrifice a
/// creature with power 3 or more".
#[test]
fn req_cast_001_table_sacrifice_and_sacrifice() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    row(&cost, false, ["move", "move"]);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3: "tap an untapped creature" twice.
#[test]
fn req_cast_001_table_tap_and_tap() {
    let cost = json!([tap_objects(&creatures(), 1), tap_objects(&big(), 1)]);
    row(&cost, false, ["tap", "tap"]);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: "return a creature to its owner's hand" twice.
#[test]
fn req_cast_001_table_return_and_return() {
    let cost = json!([give_back(&creatures()), give_back(&big())]);
    row(&cost, false, ["move", "move"]);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: a sacrifice, then a return.
#[test]
fn req_cast_001_table_sacrifice_and_return() {
    let cost = json!([sacrifice(&creatures(), 1), give_back(&big())]);
    row(&cost, false, ["move", "move"]);
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: the narrow item listed first was always offered.
#[test]
fn req_cast_001_table_narrow_item_first() {
    let cost = json!([sacrifice(&big(), 1), sacrifice(&creatures(), 1)]);
    row(&cost, true, ["move", "move"]);
}

/// REQ-CAST-001, CR 601.2h: the activation of the issue, a 2/2 and a 5/9.
#[test]
fn req_cast_001_the_example_of_the_issue() {
    let mut tall = creature("test.tall", 9);
    tall.faces[0].power = Some(serde_json::from_value(lit(5)).unwrap());
    let tall = [tall.seal().unwrap()];
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    payable_in_every_order(&cost, &tall, &[SMALL, "test.tall"]);
}

// ---------------------------------------------------------------------------------------------
// More than two items, more than one object.

/// REQ-CAST-001, CR 601.2h: three overlapping items where every one has two candidates, so that no
/// order of the items by their number of candidates helps.
#[test]
fn req_cast_001_three_items_that_overlap_in_a_ring() {
    let cards = [
        folk("test.a", &["Elf", "Goblin", "Wizard"]),
        folk("test.b", &["Elf"]),
        folk("test.c", &["Goblin", "Wizard"]),
    ];
    let names = ["test.a", "test.b", "test.c"];
    for items in orders(&["Elf", "Goblin", "Wizard"]) {
        let cost = json!(
            items
                .iter()
                .map(|t| sacrifice(&of(t), 1))
                .collect::<Vec<_>>()
        );
        payable_in_every_order(&cost, &cards, &names);
        payable_in_every_order(&json!([composite(&cost)]), &cards, &names);
    }
}

/// REQ-CAST-001, CR 601.2h: the item with the fewest candidates (Elf) must not take its lowest id:
/// the other three items need all of A, C and D.
#[test]
fn req_cast_001_the_narrowest_item_has_to_leave_an_object() {
    let rest = ["Goblin", "Wizard", "Soldier"];
    let cards = [
        folk("test.a", &["Elf", "Goblin", "Wizard", "Soldier"]),
        folk("test.b", &["Elf"]),
        folk("test.c", &rest),
        folk("test.d", &rest),
    ];
    let items = |narrow: usize| {
        let mut all: Vec<_> = rest.iter().map(|t| sacrifice(&of(t), 1)).collect();
        all.insert(narrow, sacrifice(&of("Elf"), 1));
        json!(all)
    };
    for narrow in 0..4 {
        payable_in_every_order(
            &items(narrow),
            &cards,
            &["test.a", "test.b", "test.c", "test.d"],
        );
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3: items that take more than one object.
#[test]
fn req_cast_001_items_with_counts_above_one() {
    for op in [sacrifice, tap_objects] {
        payable_in_every_order(
            &json!([op(&creatures(), 2), op(&big(), 1)]),
            &[],
            &[SMALL, SMALL, LARGE],
        );
        payable_in_every_order(
            &json!([op(&creatures(), 2), op(&big(), 2)]),
            &[],
            &[SMALL, SMALL, LARGE, LARGE],
        );
        payable_in_every_order(
            &json!([op(&creatures(), 1), composite(&json!([op(&big(), 2)]))]),
            &[],
            &[SMALL, LARGE, LARGE],
        );
        // One creature short, or one large one.
        unpayable_in_every_order(
            &json!([op(&creatures(), 2), op(&big(), 1)]),
            &[],
            &[SMALL, LARGE],
        );
        unpayable_in_every_order(
            &json!([op(&creatures(), 1), op(&big(), 2)]),
            &[],
            &[SMALL, SMALL, LARGE],
        );
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: exiles from the battlefield and from the graveyard, and
/// exiles by total mana value, share their objects in the same way.
#[test]
fn req_cast_001_exile_items_overlap() {
    let on = |zone: &str, more: &[Value]| within(zone, &[&[is_creature()], more].concat());
    for zone in ["BATTLEFIELD", "GRAVEYARD"] {
        for (first, second) in [
            (
                exile(zone, &on(zone, &[]), 1),
                exile(zone, &on(zone, &[kind("Elf")]), 1),
            ),
            (
                // Two cards of mana value 2 can't pay 4 and leave the Elf.
                json!({"cost":"EXILE_FROM_ZONE","zone":zone,"selector":on(zone, &[]),
                    "minTotalMV":lit(2)}),
                exile(zone, &on(zone, &[kind("Elf")]), 1),
            ),
        ] {
            for cost in shapes(&json!([first, second])) {
                for names in [["test.elf", "test.plain"], ["test.plain", "test.elf"]] {
                    let mut g = Game::new(vec![
                        source(&cost),
                        folk("test.elf", &["Elf"]),
                        folk("test.plain", &[]),
                    ]);
                    let id = g.spawn(SOURCE);
                    for name in names {
                        match zone {
                            "BATTLEFIELD" => _ = g.spawn(name),
                            _ => g.put(name, ZoneId::Graveyard(P1)),
                        }
                    }
                    assert!(g.offered(id, "go"), "{names:?} {cost}");
                    g.pay(id);
                    assert_eq!((g.exiled("test.elf"), g.exiled("test.plain")), (1, 1));
                }
            }
        }
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: the Food that only the forage can use is left for it.
#[test]
fn req_cast_001_forage_overlaps_with_a_sacrifice() {
    let forage = json!({"cost":"FORAGE"});
    let cost = json!([sacrifice(&artifacts(), 1), forage]);
    payable_in_every_order(&cost, &[], &[MEAL, RELIC]);
    payable_in_every_order(&json!([composite(&cost)]), &[], &[MEAL, RELIC]);
    unpayable_in_every_order(&cost, &[], &[RELIC, RELIC]);
    unpayable_in_every_order(&cost, &[], &[MEAL]);
}

// ---------------------------------------------------------------------------------------------
// Tapping and moving.

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3: a creature can be tapped for one item and then
/// leave for another. It can't be tapped twice, and it can't be used once it has left.
#[test]
fn req_cast_001_one_creature_is_tapped_and_then_moved() {
    let tapping = tap_objects(&creatures(), 1);
    for moving in [
        sacrifice(&creatures(), 1),
        give_back(&creatures()),
        exile("BATTLEFIELD", &creatures(), 1),
    ] {
        for cost in shapes(&json!([tapping, moving])) {
            let (mut g, id, ids) = Game::board_of(&cost, &[], &[SMALL]);
            assert!(g.offered(id, "go"), "{cost}");
            g.pay(id);
            assert_eq!(g.events_of(ids[0]), ["tap", "move"], "{cost}");
            // Already tapped: it can't be tapped for the cost.
            let (mut g, id, ids) = Game::board_of(&cost, &[], &[SMALL]);
            g.set_tapped(ids[0], true);
            assert!(!g.offered(id, "go"), "{cost}");
        }
        // Known limit: the items are paid in the listed order.
        for cost in shapes(&json!([moving, tapping])) {
            unpayable_in_every_order(&cost, &[], &[SMALL]);
            payable_in_every_order(&cost, &[], &[SMALL, SMALL]);
        }
        for cost in shapes(&json!([moving, moving])) {
            unpayable_in_every_order(&cost, &[], &[SMALL]);
        }
    }
    for cost in shapes(&json!([tapping, tapping])) {
        unpayable_in_every_order(&cost, &[], &[SMALL]);
        payable_in_every_order(&cost, &[], &[SMALL, SMALL]);
    }
}

/// REQ-CAST-001, CR 601.2h, 118.3: the only untapped creature is kept for the tap, and a creature
/// that has to be untapped for its own item isn't tapped for another.
#[test]
fn req_cast_001_tapped_objects_go_to_items_that_take_them() {
    let cost = json!([sacrifice(&creatures(), 1), tap_objects(&creatures(), 1)]);
    for cost in shapes(&cost) {
        for tapped in 0..2 {
            let (mut g, id, ids) = Game::board_of(&cost, &[], &[SMALL, SMALL]);
            g.set_tapped(ids[tapped], true);
            assert!(g.offered(id, "go"), "{tapped} {cost}");
            g.pay(id);
            assert_eq!(g.events_of(ids[tapped]), ["move"], "{cost}");
            assert_eq!(g.events_of(ids[1 - tapped]), ["tap"], "{cost}");
        }
    }
    let untapped = on_board(&[is_creature(), json!({"pred":"UNTAPPED"}), strong(3)]);
    let cost = json!([tap_objects(&creatures(), 1), sacrifice(&untapped, 1)]);
    for cost in shapes(&cost) {
        payable_in_every_order(&cost, &[], &[SMALL, LARGE]);
        unpayable_in_every_order(&cost, &[], &[LARGE]);
    }
}

/// REQ-CAST-001, CR 601.2h, 118.3, 701.67a: an artifact is tapped for waterbend and then
/// sacrificed; the other way round it is gone.
#[test]
fn req_cast_001_waterbend_taps_and_a_later_item_sacrifices() {
    let cost = json!([waterbend(), sacrifice(&artifacts(), 1)]);
    for cost in shapes(&cost) {
        let (mut g, id, ids) = Game::board_of(&cost, &[], &[RELIC]);
        g.pay(id);
        assert_eq!(g.events_of(ids[0]), ["tap", "move"], "{cost}");
    }
    let cost = json!([sacrifice(&artifacts(), 1), waterbend()]);
    for cost in shapes(&cost) {
        unpayable_in_every_order(&cost, &[], &[RELIC]);
    }
}

// ---------------------------------------------------------------------------------------------
// Counters.

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3: two items that remove counters, from one object
/// and from two. (from, amount) twice, the counters of a relic and of a Food, and whether that
/// pays.
#[test]
fn req_cast_001_two_items_that_remove_counters() {
    let any = artifacts();
    let food = on_board(&[kind("Food")]);
    for (items, relic, meal, payable) in [
        // One object.
        ([(&any, 1), (&any, 1)], 2, 0, true),
        ([(&any, 1), (&any, 1)], 1, 0, false),
        ([(&any, 1), (&food, 1)], 0, 2, true),
        ([(&any, 1), (&food, 1)], 0, 1, false),
        ([(&any, 2), (&food, 1)], 0, 3, true),
        // Across two.
        ([(&any, 1), (&food, 1)], 1, 1, true),
        ([(&any, 1), (&any, 2)], 2, 1, true),
        ([(&any, 1), (&any, 2)], 1, 2, true),
        ([(&any, 2), (&any, 1)], 2, 1, true),
        ([(&any, 2), (&any, 2)], 2, 1, false),
        ([(&any, 2), (&any, 2)], 3, 1, false),
        ([(&any, 1), (&food, 1)], 3, 0, false),
    ] {
        let cost = json!(items.map(|(from, n)| remove(from, n)));
        for cost in shapes(&cost) {
            for names in [[RELIC, MEAL], [MEAL, RELIC]] {
                let (mut g, id, _) = Game::board_of(&cost, &[], &names);
                let (r, m) = (g.board(RELIC)[0], g.board(MEAL)[0]);
                g.set_counters(r, relic);
                g.set_counters(m, meal);
                let case = format!("{names:?} {relic} {meal} {cost}");
                assert_eq!(g.offered(id, "go"), payable, "{case}");
                if payable {
                    g.pay(id);
                    let left = g.counters(r) + g.counters(m);
                    assert_eq!(left, relic + meal - items[0].1 - items[1].1, "{case}");
                }
            }
        }
    }
}

/// REQ-CAST-001, CR 601.2h: a permanent with the only counter isn't sacrificed first; after its
/// counter is gone it may be.
#[test]
fn req_cast_001_counters_and_moves_share_objects() {
    let items = [sacrifice(&artifacts(), 1), remove(&artifacts(), 1)];
    for cost in shapes(&json!(items)) {
        for with_counter in 0..2 {
            let (mut g, id, ids) = Game::board_of(&cost, &[], &[RELIC, RELIC]);
            assert!(!g.offered(id, "go"), "no counter: {cost}");
            g.set_counters(ids[with_counter], 1);
            assert!(g.offered(id, "go"), "{with_counter} {cost}");
            g.pay(id);
            assert_eq!(g.board(RELIC), [ids[with_counter]], "{cost}");
            assert_eq!(g.counters(ids[with_counter]), 0, "{cost}");
        }
    }
    for cost in shapes(&json!([items[1], items[0]])) {
        let (mut g, id, ids) = Game::board_of(&cost, &[], &[RELIC]);
        g.set_counters(ids[0], 1);
        g.pay(id);
        assert!(g.board(RELIC).is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// Permanents that change who is eligible.

/// A permanent with "creatures get `power`/+0".
fn banner(id: &str, types: &[&str], power: i64) -> CardDefinitionDSL {
    let anthem = json!({"kind":"STATIC","abilityId":"a","functionsIn":["BATTLEFIELD"],
        "effects":[{"type":"CHAR","layer":"7c",
            "affected":{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"},
            "modification":{"op":"MODIFY_PT","power":lit(power),"toughness":0}}]});
    card(id, types, &[], 2, json!([anthem]))
}
const BANNER: &str = "test.banner";

/// REQ-CAST-001, REQ-API-002, CR 601.2h: a 2/2 that gives creatures +1/+0 makes another 2/2 large
/// enough. Sacrificed first it would take that away, so the first item gets the other one.
#[test]
fn req_cast_001_a_permanent_that_makes_others_eligible_stays_for_last() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    let cards = [banner(BANNER, &["Creature"], 1)];
    for cost in shapes(&cost) {
        for names in [[SMALL, BANNER], [BANNER, SMALL]] {
            let (mut g, id, _) = Game::board_of(&cost, &cards, &names);
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            let (small, first) = (g.board(SMALL)[0].get(), g.board(BANNER)[0].get());
            g.begin(id);
            assert_eq!(g.next_pick(), None, "{names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), 21);
            assert_eq!(moved(&g, "move"), [small, first], "{names:?} {cost}");
        }
        // With a 5/5 too, every creature can pay the first item.
        for names in orders(&[SMALL, BANNER, LARGE]) {
            for choice in 0..3 {
                let (mut g, id, ids) = Game::board_of(&cost, &cards, &names);
                g.begin(id);
                let r = g.next_pick().expect("a question");
                assert_eq!(candidates(&r), ids, "{names:?} {cost}");
                g.answer(pick(&[ids[choice]]));
                g.settle();
                assert_eq!(g.life(), 21, "{names:?} {choice} {cost}");
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: an artifact that gives creatures -3/-0 keeps the 5/5 too
/// small until the first item sacrifices it. No other artifact works, and none is listed.
#[test]
fn req_cast_001_a_permanent_that_makes_others_too_small_goes_first() {
    let cost = json!([sacrifice(&artifacts(), 1), sacrifice(&big(), 1)]);
    let cards = [banner(BANNER, &["Artifact"], -3)];
    for cost in shapes(&cost) {
        for names in orders(&[RELIC, BANNER, LARGE]) {
            let (mut g, id, _) = Game::board_of(&cost, &cards, &names);
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            let (it, large) = (g.board(BANNER)[0].get(), g.board(LARGE)[0].get());
            g.begin(id);
            assert_eq!(g.next_pick(), None, "{names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {cost}");
            assert_eq!(moved(&g, "move"), [it, large], "{names:?} {cost}");
        }
    }
    unpayable_in_every_order(
        &json!([sacrifice(&big(), 1), sacrifice(&artifacts(), 1)]),
        &cards,
        &[RELIC, BANNER, LARGE],
    );
}

// ---------------------------------------------------------------------------------------------
// What can't be paid.

/// REQ-CAST-001, CR 118.3, 601.2h: a cost that no choice of objects pays is not offered.
#[test]
fn req_cast_001_unpayable_costs_stay_unoffered() {
    for op in [sacrifice, tap_objects] {
        let cost = json!([op(&creatures(), 1), op(&big(), 1)]);
        for cost in shapes(&cost) {
            for names in [vec![], vec![SMALL], vec![LARGE], vec![SMALL, SMALL]] {
                unpayable_in_every_order(&cost, &[], &names);
            }
        }
        for cost in shapes(&json!([op(&big(), 1), op(&creatures(), 1), op(&big(), 1)])) {
            unpayable_in_every_order(&cost, &[], &[SMALL, SMALL, LARGE]);
        }
    }
    // The objects suffice, the mana doesn't.
    let cost = json!([pay_mana(), sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    unpayable_in_every_order(&cost, &[], &[SMALL, LARGE]);
}

/// REQ-CAST-001, CR 601.2h: with one 5/5 more, a cost with two narrow items around a broad one is
/// payable in every entry order.
#[test]
fn req_cast_001_a_broad_item_between_two_narrow_ones() {
    for op in [sacrifice, tap_objects] {
        for cost in shapes(&json!([op(&big(), 1), op(&creatures(), 1), op(&big(), 1)])) {
            payable_in_every_order(&cost, &[], &[SMALL, LARGE, LARGE]);
        }
    }
    let cost = json!([pay_mana(), sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    payable_in_every_order(&cost, &[], &[SMALL, LARGE, FONT]);
}

/// REQ-CAST-001, CR 601.2h: the other player's creatures pay nothing.
#[test]
fn req_cast_001_other_players_creatures_do_not_count() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    let (mut g, id, _) = Game::board_of(&cost, &[], &[SMALL]);
    g.sandbox(SandboxCommand::SpawnCard {
        card_def_id: LARGE.into(),
        zone: ZoneId::Battlefield,
        position: Position::Top,
        owner: P2,
        controller: P2,
        face_down: false,
    });
    assert!(!g.offered(id, "go"));
    g.spawn(LARGE);
    g.pay(id);
}

// ---------------------------------------------------------------------------------------------
// The bound.

/// Runs "go" with default answers; gives the views it went through and whether it was paid.
fn run(cost: &Value, names: &[&str]) -> (Vec<Value>, bool, Option<bool>) {
    let (mut g, id, _) = Game::board_of(cost, &[], names);
    let (before, life) = (g.board_state(), g.life());
    let mut seen = vec![g.whole_view()];
    if !g.offered(id, "go") {
        return (seen, false, None);
    }
    g.begin(id);
    for _ in 0..60 {
        if g.at_main() {
            break;
        }
        let r = g.request();
        if is_pick(&r) {
            let listed = candidates(&r);
            assert!(listed.is_sorted() && !listed.is_empty());
        }
        seen.push(json!([
            g.whole_view(),
            format!("{:?}", r.default_on_timeout)
        ]));
        g.nudge();
    }
    assert!(g.at_main(), "stuck: {:?}", g.request());
    seen.push(g.whole_view());
    let paid = g.life() == life + 1;
    if !paid {
        assert_eq!(g.board_state(), before, "reversed as a whole");
    }
    (seen, true, Some(paid))
}

/// REQ-CAST-001, REQ-CORE-001, REQ-CORE-004, REQ-CORE-006, CR 601.2h, 734.1: large overlapping
/// costs. One that can be paid is offered, whether the search finds the assignment or stops at its
/// bound. One that can't is not offered, or offered and then reversed. Twice the same each time.
#[test]
fn req_core_004_a_large_overlapping_cost_is_bounded_and_repeatable() {
    let any = sacrifice(&creatures(), 1);
    let large = sacrifice(&big(), 1);
    for (items, needs_large) in [(8, 3), (8, 4), (12, 1), (6, 6)] {
        let cost = json!([vec![any.clone(); items], vec![large.clone(); needs_large]].concat());
        for cost in [cost.clone(), json!([composite(&cost)])] {
            for large_first in [true, false] {
                let mut names = vec![SMALL; 9];
                let at = if large_first { 0 } else { 9 };
                names.splice(at..at, [LARGE; 3]);
                let first = run(&cost, &names);
                let payable = needs_large <= 3 && items + needs_large <= 12;
                if payable {
                    assert!(first.1, "{items} {needs_large} {large_first}");
                } else {
                    assert_ne!(first.2, Some(true), "{items} {needs_large}");
                }
                assert!(first == run(&cost, &names), "{items} {needs_large}");
            }
        }
    }
}
