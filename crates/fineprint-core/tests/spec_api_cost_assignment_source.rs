// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A source that pays its own cost next to other objects, and costs with waterbend next to picks
//! (issue #448; REQ-CAST-001, REQ-API-002, REQ-DSL-007; CR 601.2h, 602.2b, 118.3, 701.67a). Public
//! match API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

const PROBE: &str = "test.probe";
const BOTH: &str = "test.both";

fn food() -> Value {
    on_board(&[kind("Food")])
}
fn no_food() -> Value {
    on_board(&[is("Artifact"), json!({"op":"NOT","condition":kind("Food")})])
}
/// An artifact Food with "go".
fn probe(cost: &Value) -> CardDefinitionDSL {
    card(PROBE, &["Artifact"], &["Food"], 0, json!([go(cost)]))
}
/// These permanents in this order; `PROBE` is the source.
fn table(probe: CardDefinitionDSL, names: &[&str]) -> (Game, ObjectId) {
    let both = card(BOTH, &["Artifact", "Creature"], &[], 2, json!([]));
    let mut g = Game::new(vec![probe, both]);
    for name in names {
        g.spawn(name);
    }
    let id = g.board(PROBE)[0];
    (g, id)
}
fn either_place(other: &str) -> [[&str; 2]; 2] {
    [[PROBE, other], [other, PROBE]]
}

/// REQ-CAST-001, CR 601.2h, 602.2b, 118.3: only the source fits the first item, or only the
/// second. It pays its {T} right before it moves.
#[test]
fn req_cast_001_the_source_goes_to_the_item_that_needs_it() {
    for (items, source_first) in [
        ([sacrifice(&artifacts(), 1), sacrifice(&no_food(), 1)], true),
        ([sacrifice(&artifacts(), 1), give_back(&no_food())], true),
        ([sacrifice(&artifacts(), 1), sacrifice(&food(), 1)], false),
        // The other artifact is needed for the tap, which never takes the source.
        (
            [sacrifice(&artifacts(), 1), tap_objects(&artifacts(), 1)],
            true,
        ),
    ] {
        let [one, two] = items;
        for cost in [
            json!([one, two, tap()]),
            json!([one, tap(), two]),
            json!([composite(&json!([one, two, tap()]))]),
            json!([one, composite(&json!([two, tap()]))]),
        ] {
            for names in either_place(RELIC) {
                let (mut g, id) = table(probe(&cost), &names);
                assert!(g.offered(id, "go"), "{names:?} {cost}");
                let other = g.board(RELIC)[0];
                g.begin(id);
                assert_eq!(g.next_pick(), None, "{names:?} {cost}");
                g.settle();
                assert_eq!(g.life(), 21, "{names:?} {cost}");
                assert_eq!(g.events_of(id), ["tap", "move"], "{names:?} {cost}");
                let at = |object: ObjectId| {
                    g.log
                        .iter()
                        .rposition(|e| e.1 == object.get())
                        .expect("used")
                };
                assert_eq!(at(id) < at(other), source_first, "{names:?} {cost}");
                // Its {T} can't be paid.
                let (mut g, id) = table(probe(&cost), &names);
                g.set_tapped(id, true);
                assert!(!g.offered(id, "go"), "{names:?} {cost}");
            }
        }
    }
}

/// REQ-CAST-001, CR 601.2h: the same with {Q} and a tapped source.
#[test]
fn req_cast_001_a_tapped_source_pays_its_untap_symbol_first() {
    let cost = json!([
        sacrifice(&artifacts(), 1),
        sacrifice(&no_food(), 1),
        untap()
    ]);
    for cost in shapes(&cost) {
        for names in either_place(RELIC) {
            let (mut g, id) = table(probe(&cost), &names);
            assert!(!g.offered(id, "go"), "untapped: {cost}");
            g.set_tapped(id, true);
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            g.pay(id);
            assert_eq!(g.events_of(id), ["untap", "move"], "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, CR 601.2h, 602.2b: a creature that came under its controller's control this turn
/// can't pay {T}, whatever the objects would allow; with haste it can.
#[test]
fn req_cast_001_a_source_that_cannot_tap_pays_nothing() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1), tap()]);
    for cost in shapes(&cost) {
        for names in either_place(LARGE) {
            let slow = card(PROBE, &["Creature"], &[], 2, json!([go(&cost)]));
            let (g, id) = table(slow, &names);
            assert!(!g.offered(id, "go"), "{names:?} {cost}");
            let fast = card(PROBE, &["Creature"], &[], 2, json!([go(&cost), haste()]));
            let (mut g, id) = table(fast, &names);
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            g.pay(id);
            assert_eq!(g.events_of(id), ["tap", "move"], "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: "{T}, sacrifice a creature, sacrifice an artifact". The
/// source is a creature with the lowest id, the other one an artifact creature. The {T} is already
/// paid when the first pick comes; the only solution is the source for the creature.
#[test]
fn req_cast_001_a_source_with_its_symbol_paid_is_picked_when_needed() {
    let cost = json!([
        tap(),
        sacrifice(&creatures(), 1),
        sacrifice(&artifacts(), 1)
    ]);
    for cost in shapes(&cost) {
        for names in either_place(BOTH) {
            let source = card(PROBE, &["Creature"], &[], 2, json!([go(&cost), haste()]));
            let (mut g, id) = table(source, &names);
            let other = g.board(BOTH)[0];
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            g.begin(id);
            assert_eq!(g.next_pick(), None, "one solution: {names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {cost}");
            let wanted = [("tap", id), ("move", id), ("move", other)];
            assert_eq!(g.log, wanted.map(|e| (e.0, e.1.get())), "{names:?} {cost}");
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: a source with its own {T}, unpaid or already paid, comes
/// last in the list and is not the default, whichever entered first.
#[test]
fn req_api_002_the_source_of_a_tap_cost_comes_last() {
    let sacrificed = sacrifice(&artifacts(), 1);
    for cost in [json!([sacrificed, tap()]), json!([tap(), sacrificed])] {
        for cost in shapes(&cost) {
            for names in either_place(RELIC) {
                for choice in [0, 1] {
                    let (mut g, id) = table(probe(&cost), &names);
                    let listed = [g.board(RELIC)[0], id];
                    g.begin(id);
                    let r = g.next_pick().expect("two can pay");
                    assert_eq!(candidates(&r), listed, "{names:?} {cost}");
                    assert_eq!(r.default_on_timeout, pick(&listed[..1]));
                    g.answer(pick(&[listed[choice]]));
                    g.settle();
                    assert_eq!(g.life(), 21, "{names:?} {cost}");
                    assert_eq!(g.in_play(id), choice == 0);
                }
            }
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: without an own {T} or {Q} the source is listed by its id
/// like every other object, and is the default when it is the oldest.
#[test]
fn req_api_002_the_source_without_a_symbol_keeps_its_place() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    for cost in shapes(&cost) {
        for names in orders(&[PROBE, SMALL, LARGE]) {
            let source = card(PROBE, &["Creature"], &[], 2, json!([go(&cost)]));
            let (mut g, id) = table(source, &names);
            let mut listed = vec![id, g.board(SMALL)[0]];
            listed.sort();
            g.begin(id);
            let r = g.next_pick().expect("two can pay");
            assert_eq!(candidates(&r), listed, "{names:?} {cost}");
            assert_eq!(r.default_on_timeout, pick(&listed[..1]));
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {cost}");
            assert!(!g.in_play(listed[0]) && g.in_play(listed[1]));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Waterbend next to picks.

/// The open payment window's `auto_pay`; it must be open.
fn auto_pay(g: &Game) -> bool {
    match g.request().payload {
        ChoicePayload::PayManaAndCosts { auto_pay, .. } => auto_pay,
        other => panic!("no payment window: {other:?}"),
    }
}

/// Activates "go": the window can't pay yet and its default is to cancel; the mana source is
/// tapped, and default answers pay the rest.
fn pay_from_the_font(g: &mut Game, id: ObjectId) {
    let font = g.board(FONT)[0];
    let before = g.board_state();
    // The default of the first window cancels, which undoes everything.
    g.begin(id);
    assert!(!auto_pay(g), "the pool is empty");
    let default = g.request().default_on_timeout;
    assert_eq!(default, R::CancelAndRollback);
    g.answer(default);
    assert!(g.at_main());
    assert_eq!(g.board_state(), before);

    g.begin(id);
    let mana_abilities = vec![(font, "m".to_owned())];
    g.answer(R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    for _ in 0..20 {
        if g.at_main() {
            break;
        }
        let a = scripted_answer(&g.request());
        g.answer(a);
    }
    assert!(g.at_main());
    assert_eq!(g.life(), 21, "paid and resolved");
    assert!(g.tapped(font));
    assert_eq!(g.events_of(font), ["tap"]);
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 118.3, 701.67a: "sacrifice an artifact, waterbend {1}"
/// with one artifact and one mana source: the artifact is sacrificed, the mana pays the {1}.
#[test]
fn req_cast_001_waterbend_after_the_only_artifact_is_sacrificed() {
    let cost = json!([sacrifice(&artifacts(), 1), waterbend()]);
    for cost in shapes(&cost) {
        for names in orders(&[RELIC, FONT]) {
            let (mut g, id, _) = Game::board_of(&cost, &[], &names);
            let relic = g.board(RELIC)[0];
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            pay_from_the_font(&mut g, id);
            assert_eq!(g.events_of(relic), ["move"], "{names:?} {cost}");
            assert_eq!(g.count("graveyards", RELIC), 1);
        }
        // Mana that is already in the pool covers everything together.
        let (mut g, id, ids) = Game::board_of(&cost, &[], &[RELIC, FONT]);
        g.answer(R::Activate {
            object: ids[1],
            ability_id: "m".into(),
        });
        assert!(g.offered(id, "go"), "{cost}");
        g.begin(id);
        if matches!(g.request().payload, ChoicePayload::PayManaAndCosts { .. }) {
            assert!(auto_pay(&g), "{cost}");
        }
        g.settle();
        assert_eq!(g.life(), 21, "{cost}");
        assert_eq!(g.events_of(ids[0]), ["move"], "{cost}");
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3, 701.67a: "exile two artifacts, remove two charge
/// counters from an artifact, {T} and waterbend {1}". The counters are on the source, so the two
/// others are exiled, and nothing but mana is left for the waterbend.
#[test]
fn req_cast_001_exile_counters_tap_and_waterbend() {
    let mut either = artifacts();
    either["zones"] = json!(["GRAVEYARD", "BATTLEFIELD"]);
    let cost = json!([
        exile("GRAVEYARD", &either, 2),
        remove(&artifacts(), 2),
        composite(&json!([tap(), waterbend()]))
    ]);
    for names in orders(&[PROBE, MEAL, RELIC, FONT]) {
        let source = card(PROBE, &["Artifact"], &[], 0, json!([go(&cost)]));
        let (mut g, id) = table(source, &names);
        g.set_counters(id, 2);
        assert!(g.offered(id, "go"), "{names:?}");
        pay_from_the_font(&mut g, id);
        assert_eq!((g.exiled(MEAL), g.exiled(RELIC)), (1, 1), "{names:?}");
        assert_eq!(g.counters(id), 0, "{names:?}");
        assert_eq!(g.events_of(id), ["tap"], "{names:?}");
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h, 118.3, 701.67a: "waterbend {1}, remove a charge counter
/// from an untapped artifact, exile artifacts with total mana value 4 or more, {Q}" with a tapped
/// source that has two counters and an untapped Food with one. The Food has to stay untapped to
/// give its counter, so only mana can pay the {1}.
#[test]
fn req_cast_001_waterbend_counters_exile_and_untap() {
    let untapped = on_board(&[is("Artifact"), json!({"pred":"UNTAPPED"})]);
    let cost = json!([
        waterbend(),
        remove(&untapped, 1),
        {"cost":"EXILE_FROM_ZONE","zone":"BATTLEFIELD","selector":artifacts(),
            "minTotalMV":lit(4)},
        untap()
    ]);
    for names in orders(&[PROBE, MEAL, FONT]) {
        let source = card(PROBE, &["Artifact"], &[], 0, json!([go(&cost)]));
        let (mut g, id) = table(source, &names);
        let meal = g.board(MEAL)[0];
        g.set_counters(id, 2);
        g.set_counters(meal, 1);
        g.set_tapped(id, true);
        assert!(g.offered(id, "go"), "{names:?}");
        pay_from_the_font(&mut g, id);
        assert_eq!((g.exiled(MEAL), g.exiled(PROBE)), (1, 1), "{names:?}");
        assert_eq!(g.events_of(id), ["untap", "move"], "{names:?}");
        assert_eq!(g.events_of(meal), ["move"], "{names:?}");
    }
}

/// Pays "{1}" and `picks` from the mana source in every entry order.
fn mana_and_picks(picks: &[Value]) {
    let cost = json!([&[pay_mana()], picks].concat());
    for names in orders(&[RELIC, MEAL, FONT]) {
        let (mut g, id, _) = Game::board_of(&cost, &[], &names);
        assert!(g.offered(id, "go"), "{names:?} {cost}");
        pay_from_the_font(&mut g, id);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: a cost with mana and picks but no waterbend opens the same
/// window as before: it can't pay from an empty pool, and pays once the mana source is tapped.
#[test]
fn req_api_002_the_window_of_a_cost_without_waterbend() {
    mana_and_picks(&[sacrifice(&artifacts(), 1)]);
    mana_and_picks(&[sacrifice(&food(), 1), sacrifice(&artifacts(), 1)]);
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h: the same window when the picks compete for the Food.
#[test]
fn req_api_002_the_window_of_a_cost_whose_picks_compete() {
    mana_and_picks(&[sacrifice(&artifacts(), 1), sacrifice(&food(), 1)]);
}
