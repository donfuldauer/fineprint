// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The costs of mana abilities (issue #449; REQ-CAST-001, REQ-ING-008, REQ-CORE-001; CR 605.1a,
//! 605.3a, 118.3, 118.3c): which are offered and paid as a whole, which are refused at registration, and
//! that automatic payment uses none that spends more than {T} and the source itself. Public match
//! API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use fineprint_dsl::card::SupportStatus;
use support::*;

const DEVICE: &str = "test.device";
const SPELL: &str = "test.spell";

fn itself() -> Value {
    json!({"ref":"SELF"})
}
fn life(n: i64) -> Value {
    json!({"cost":"PAY_LIFE","amount":lit(n)})
}
fn in_hand() -> Value {
    json!({"zones":["HAND"]})
}
fn in_graveyard() -> Value {
    json!({"zones":["GRAVEYARD"]})
}
fn mana(cost: &str) -> Value {
    json!({"cost":"PAY_MANA","mana":cost})
}
/// An artifact with "`cost`: Add {C}." It isn't an artifact that another cost could pick: those
/// name a creature or a Food.
fn device(cost: &Value) -> CardDefinitionDSL {
    card(
        DEVICE,
        &["Artifact"],
        &[],
        0,
        json!([mana_ability("make", cost)]),
    )
}
/// A sorcery "gain 1 life" for {2}.
fn spell() -> CardDefinitionDSL {
    let run = json!([{"kind":"SPELL","abilityId":"z","effect":
        [{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]}]);
    costing(card(SPELL, &["Sorcery"], &[], 0, run), "{2}")
}
fn pool(g: &Game) -> i64 {
    let view = g.view();
    let units = view["players"][0]["manaPool"].as_array().unwrap();
    units.iter().map(|u| u["amount"].as_i64().unwrap()).sum()
}
fn make(id: ObjectId) -> R {
    R::Activate {
        object: id,
        ability_id: "make".into(),
    }
}
/// Activates "make" with default answers.
fn produce(g: &mut Game, id: ObjectId) {
    g.log.clear();
    g.answer(make(id));
    while !g.at_main() {
        let a = g.request().default_on_timeout;
        g.answer(a);
    }
}
fn cast(g: &Game, it: ObjectId) -> Option<R> {
    let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
        panic!("not priority: {:?}", g.request())
    };
    actions
        .into_iter()
        .find(|a| matches!(a, R::InitiateCast { object, .. } if *object == it))
}
/// The faults of a card with `ability`.
fn faults(d: CardDefinitionDSL) -> (SupportStatus, Vec<String>) {
    let mut e = RulesEngine::new();
    let id = d.card_def_id.clone();
    let _ = e.register_card_definitions(vec![d]);
    let report = e.get_card_support_report();
    let r = report.into_iter().find(|r| r.card_def_id == id).unwrap();
    (r.status, r.faults)
}

/// What a cost needs and what is gone after it was paid once.
struct Case {
    cost: Value,
    /// Put on the battlefield, in the hand and in the graveyard first.
    board: &'static [&'static str],
    hand: usize,
    graveyard: usize,
    counters: i64,
    tapped: bool,
    /// Afterwards: life, creatures, cards in hand, cards in graveyard, exiled cards; whether the
    /// device is tapped (`None`: gone) and its counters.
    after: (i64, usize, usize, usize, usize, Option<bool>, i64),
}

fn cases() -> Vec<(&'static str, Case)> {
    let case = |cost: Value, after| Case {
        cost,
        board: &[],
        hand: 0,
        graveyard: 0,
        counters: 0,
        tapped: false,
        after,
    };
    vec![
        (
            "{T}, life",
            case(json!([tap(), life(1)]), (19, 0, 0, 0, 0, Some(true), 0)),
        ),
        (
            "life, {T}",
            case(json!([life(2), tap()]), (18, 0, 0, 0, 0, Some(true), 0)),
        ),
        (
            "life twice",
            case(json!([life(1), life(2)]), (17, 0, 0, 0, 0, Some(false), 0)),
        ),
        (
            "{Q}",
            Case {
                tapped: true,
                ..case(json!([untap()]), (20, 0, 0, 0, 0, Some(false), 0))
            },
        ),
        (
            "sacrifice two",
            Case {
                board: &[SMALL, SMALL],
                ..case(
                    json!([sacrifice(&creatures(), 2)]),
                    (20, 0, 0, 2, 0, Some(false), 0),
                )
            },
        ),
        (
            "sacrifice one and one with power, {T}",
            Case {
                board: &[LARGE, SMALL],
                ..case(
                    json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1), tap()]),
                    (20, 0, 0, 2, 0, Some(true), 0),
                )
            },
        ),
        (
            "tap a creature, sacrifice this",
            Case {
                board: &[SMALL],
                ..case(
                    json!([tap_objects(&creatures(), 1), sacrifice(&itself(), 1)]),
                    (20, 1, 0, 1, 0, None, 0),
                )
            },
        ),
        (
            "tap and sacrifice the same creature",
            Case {
                board: &[SMALL],
                ..case(
                    json!([
                        tap_objects(&creatures(), 1),
                        sacrifice(&creatures(), 1),
                        life(1)
                    ]),
                    (19, 0, 0, 1, 0, Some(false), 0),
                )
            },
        ),
        (
            "discard two",
            Case {
                hand: 2,
                ..case(
                    json!([discard(&in_hand(), 1), discard(&in_hand(), 1)]),
                    (20, 0, 0, 2, 0, Some(false), 0),
                )
            },
        ),
        (
            "exile from the graveyard, {T}",
            Case {
                graveyard: 2,
                ..case(
                    json!([exile("GRAVEYARD", &in_graveyard(), 2), tap()]),
                    (20, 0, 0, 0, 2, Some(true), 0),
                )
            },
        ),
        (
            "return a creature",
            Case {
                board: &[SMALL],
                ..case(
                    json!([give_back(&creatures()), life(1)]),
                    (19, 0, 1, 0, 0, Some(false), 0),
                )
            },
        ),
        (
            "remove a counter, life",
            Case {
                counters: 2,
                ..case(
                    json!([remove(&itself(), 1), life(1)]),
                    (19, 0, 0, 0, 0, Some(false), 1),
                )
            },
        ),
        (
            "put counters twice",
            case(
                json!([
                    {"cost":"PUT_COUNTERS","on":itself(),"kind":"charge","amount":lit(2)},
                    tap(),
                    {"cost":"PUT_COUNTERS","on":itself(),"kind":"charge","amount":lit(1)}
                ]),
                (20, 0, 0, 0, 0, Some(true), 3),
            ),
        ),
        (
            "evidence, {T}, sacrifice this",
            Case {
                graveyard: 1,
                ..case(
                    json!([{"cost":"COLLECT_EVIDENCE","n":lit(2)}, tap(), sacrifice(&itself(), 1)]),
                    (20, 0, 0, 1, 1, None, 0),
                )
            },
        ),
        (
            "life equal to the creatures",
            Case {
                board: &[SMALL, SMALL],
                ..case(
                    json!([tap(), {"cost":"PAY_LIFE","amount":{"COUNT":creatures()}}]),
                    (18, 2, 0, 0, 0, Some(true), 0),
                )
            },
        ),
    ]
}

impl Case {
    /// The device with this cost, and what the cost needs but for `less` of it.
    fn table(&self, cost: &Value) -> (Game, ObjectId) {
        let mut g = Game::new(vec![device(cost), spell()]);
        empty_hand(&mut g);
        let id = g.spawn(DEVICE);
        for name in self.board {
            g.spawn(name);
        }
        for _ in 0..self.hand {
            g.put(RELIC, ZoneId::Hand(P1));
        }
        for _ in 0..self.graveyard {
            g.put(RELIC, ZoneId::Graveyard(P1));
        }
        g.set_counters(id, self.counters);
        g.set_tapped(id, self.tapped);
        (g, id)
    }
    fn assert_paid(&self, g: &Game, id: ObjectId, name: &str) {
        let creatures = g.board(SMALL).len() + g.board(LARGE).len();
        let sum = |zone: &str| {
            [SMALL, LARGE, RELIC, DEVICE]
                .iter()
                .map(|n| g.count(zone, n))
                .sum::<usize>()
        };
        let exiled = g.exiled(RELIC);
        let there = g.in_play(id);
        let now = (
            g.life(),
            creatures,
            sum("hands"),
            sum("graveyards"),
            exiled,
            there.then(|| g.tapped(id)),
            if there { g.counters(id) } else { 0 },
        );
        assert_eq!(now, self.after, "{name}");
    }
}

/// REQ-CAST-001, REQ-ING-008, CR 605.3a, 118.3: every supported cost is offered at priority, taken as
/// a whole exactly once, and gives its mana at once; the same cost in one COMPOSITE too. Two
/// matches with the same answers are in the same state (REQ-CORE-001).
#[test]
fn req_cast_001_mana_ability_costs_are_paid_as_a_whole_at_priority() {
    for (name, case) in cases() {
        for cost in [case.cost.clone(), json!([composite(&case.cost)])] {
            let mut hashes = vec![];
            for _ in 0..2 {
                let (mut g, id) = case.table(&cost);
                assert!(g.offered(id, "make"), "{name}: not offered");
                produce(&mut g, id);
                assert_eq!(pool(&g), 1, "{name}");
                case.assert_paid(&g, id, name);
                assert_eq!(g.view()["zones"]["stack"], json!([]), "{name}");
                hashes.push(g.state_hash());
            }
            assert_eq!(hashes[0], hashes[1], "{name}");
        }
    }
}

/// Starts the cast of `it` and returns when its payment window is open.
fn window(g: &mut Game, it: ObjectId) {
    let action = cast(g, it).expect("two fonts pay");
    g.answer(action);
    for _ in 0..10 {
        let r = g.request();
        if matches!(r.payload, ChoicePayload::PayManaAndCosts { .. }) {
            return;
        }
        g.answer(r.default_on_timeout);
    }
    panic!("no payment window: {:?}", g.request());
}
/// Activates these in the open payment window, with default answers, until something else than
/// a choice for them is asked.
fn activate_in_window(g: &mut Game, mana_abilities: Vec<(ObjectId, String)>) {
    g.answer(R::PayCosts {
        auto_pay: false,
        methods: vec![],
        mana_abilities,
    });
    for _ in 0..20 {
        let r = g.request();
        if matches!(
            r.payload,
            ChoicePayload::PayManaAndCosts { .. } | ChoicePayload::PriorityAction { .. }
        ) {
            return;
        }
        g.answer(r.default_on_timeout);
    }
    panic!("endless questions: {:?}", g.request());
}

/// REQ-CAST-001, CR 605.3a, 118.3c, 734.1: in a payment window the player can activate the same
/// abilities, but the offer of a spell and automatic payment never count on them. Cancelling the
/// cast gives back all that the mana ability cost.
#[test]
fn req_cast_001_only_the_player_uses_a_mana_ability_with_another_cost() {
    for (name, case) in cases() {
        for how in ["automatic", "by hand", "cancelled"] {
            let (mut g, id) = case.table(&case.cost);
            let first = g.spawn(FONT);
            let it = g.put_new(SPELL, ZoneId::Hand(P1), "hands");
            assert_eq!(cast(&g, it), None, "{name}: counted without the player");
            let second = g.spawn(FONT);
            let before = g.board_state();
            window(&mut g, it);
            let ChoicePayload::PayManaAndCosts { mana_abilities, .. } = g.request().payload else {
                unreachable!()
            };
            let own = (id, "make".to_owned());
            assert!(
                mana_abilities.contains(&own),
                "{name}: not in the window: {mana_abilities:?}"
            );
            match how {
                "automatic" => {
                    g.settle();
                    assert!(g.tapped(first) && g.tapped(second), "{name}");
                    assert_eq!(g.life(), 21, "{name}: life was spent");
                    assert!(g.in_play(id) && g.tapped(id) == case.tapped, "{name}");
                    assert_eq!(g.counters(id), case.counters, "{name}");
                }
                "by hand" => {
                    activate_in_window(&mut g, vec![own, (first, "m".into())]);
                    g.settle();
                    assert!(g.tapped(first) && !g.tapped(second), "{name}");
                    assert_eq!((pool(&g), g.life()), (0, case.after.0 + 1), "{name}");
                    let status = g.in_play(id).then(|| g.tapped(id));
                    assert_eq!(status, case.after.5, "{name}");
                }
                _ => {
                    activate_in_window(&mut g, vec![own]);
                    g.answer(R::CancelAndRollback);
                    assert_eq!(g.board_state(), before, "{name}: cancelled");
                }
            }
        }
    }
}

/// REQ-CAST-001, CR 118.3: a mana ability is not offered while one object would have to pay two of
/// its items, or something is missing.
#[test]
fn req_cast_001_mana_ability_costs_that_cannot_be_paid_are_not_offered() {
    let evidence = json!({"cost":"COLLECT_EVIDENCE","n":lit(3)});
    let energy = json!({"cost":"PAY_ENERGY","amount":lit(1)});
    let cases: [(&str, Value, &[&str]); 9] = [
        (
            "one creature twice",
            json!([sacrifice(&creatures(), 1), sacrifice(&creatures(), 1)]),
            &[SMALL],
        ),
        (
            "no power",
            json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1), life(1)]),
            &[SMALL, SMALL],
        ),
        ("too much life", json!([life(11), life(11)]), &[]),
        ("untapped", json!([untap(), life(1)]), &[]),
        (
            "no card",
            json!([tap(), discard(&in_hand(), 1), life(1)]),
            &[],
        ),
        ("no counter", json!([remove(&itself(), 1), life(1)]), &[]),
        ("no evidence", json!([evidence, tap()]), &[]),
        ("no energy", json!([tap(), energy]), &[]),
        ("no mana", json!([mana("{1}"), tap(), life(1)]), &[]),
    ];
    for (name, cost, names) in cases {
        for cost in shapes(&cost) {
            let mut g = Game::new(vec![device(&cost)]);
            let id = g.spawn(DEVICE);
            for name in names {
                g.spawn(name);
            }
            empty_hand(&mut g);
            assert!(!g.offered(id, "make"), "{name}: {cost}");
        }
    }
}
/// Moves the opening hand into the library, so that no cost can take it.
fn empty_hand(g: &mut Game) {
    let view = g.view();
    let hand = view["zones"]["hands"]["PLAYER_1"].as_array().unwrap();
    for id in hand.iter().map(id_of).collect::<Vec<_>>() {
        g.sandbox(SandboxCommand::MoveObject {
            object: id,
            to: ZoneId::Library(P1),
            position: Position::Bottom,
            bypass_replacements: false,
            bypass_triggers: false,
        });
    }
}

/// REQ-CAST-001, CR 605.3a, 118.3: the mana part of a mana ability is paid only with mana that is
/// in the pool, beside the other items, and never by the solver.
#[test]
fn req_cast_001_mana_part_of_a_mana_ability_is_paid_from_the_pool() {
    let cost = json!([mana("{1}"), tap(), life(1), sacrifice(&creatures(), 1)]);
    let mut g = Game::new(vec![device(&cost), spell()]);
    let id = g.spawn(DEVICE);
    let font = g.spawn(FONT);
    g.spawn(SMALL);
    assert!(!g.offered(id, "make"), "the pool is empty");
    g.answer(R::Activate {
        object: font,
        ability_id: "m".into(),
    });
    assert_eq!(pool(&g), 1);
    assert!(g.offered(id, "make"));
    produce(&mut g, id);
    assert_eq!((pool(&g), g.life()), (1, 19));
    assert!(g.tapped(id) && g.board(SMALL).is_empty());
}

/// REQ-CAST-001, CR 118.3: an ability that sacrifices another permanent leaves its own source
/// usable, and one that sacrifices any creature lists each that leaves the rest payable.
#[test]
fn req_cast_001_picks_for_a_mana_ability_leave_its_other_items_payable() {
    for names in orders(&[SMALL, LARGE]) {
        let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
        let mut g = Game::new(vec![device(&cost)]);
        let id = g.spawn(DEVICE);
        for name in &names {
            g.spawn(name);
        }
        let small = g.board(SMALL)[0];
        g.answer(make(id));
        if is_pick(&g.request()) {
            assert_eq!(candidates(&g.request()), [small], "{names:?}");
            g.answer(pick(&[small]));
        }
        assert!(g.at_main(), "{:?}", g.request());
        assert_eq!(pool(&g), 1);
        assert!(g.board(SMALL).is_empty() && g.board(LARGE).is_empty());
        assert!(g.in_play(id) && !g.tapped(id));
    }
}

/// REQ-CAST-001, CR 113.6b, 605.3a: a card that discards itself from the hand as the cost of a mana
/// ability. It is offered there only, to its owner.
#[test]
fn req_cast_001_a_card_discards_itself_for_mana() {
    let mut ability = mana_ability("make", &json!([life(1), discard(&itself(), 1)]));
    ability["functionsIn"] = json!(["HAND"]);
    let d = card(DEVICE, &["Artifact"], &[], 0, json!([ability]));
    let mut g = Game::new(vec![d]);
    let there = g.spawn(DEVICE);
    assert!(!g.offered(there, "make"), "not on the battlefield");
    let id = g.put_new(DEVICE, ZoneId::Hand(P1), "hands");
    assert!(g.offered(id, "make"));
    produce(&mut g, id);
    assert_eq!((pool(&g), g.life()), (1, 19));
    assert_eq!(
        (g.count("hands", DEVICE), g.count("graveyards", DEVICE)),
        (0, 1)
    );
}

/// REQ-ING-008, CR 605.1a: a cost that a mana ability can't have, or that the host can't pay for
/// one, is a fault that names the ability and the item. The control: the costs of [`cases`].
#[test]
fn req_ing_008_mana_ability_costs_that_play_refuses_are_faults() {
    let library = json!({"zones":["LIBRARY"]});
    for (cost, item) in [
        (json!([mana("{X}"), tap()]), "PAY_MANA"),
        (json!([tap(), waterbend()]), "WATERBEND"),
        (json!([{"cost":"MILL","amount":lit(1)}]), "MILL"),
        (json!([exile("LIBRARY", &library, 1)]), "EXILE_FROM_ZONE"),
        (
            json!([life(1), {"cost":"LOYALTY","delta":lit(1)}]),
            "LOYALTY",
        ),
        (
            json!([mana("{1}"), tap(), mana("{1}")]),
            "combination of costs",
        ),
        (
            json!([sacrifice(&itself(), 1), give_back(&itself())]),
            "combination of costs",
        ),
    ] {
        for cost in [cost.clone(), json!([composite(&cost)])] {
            let (status, faults) = faults(device(&cost));
            assert_eq!(status, SupportStatus::Unsupported, "{cost}");
            let named = |f: &String| ["make", "mana ability", item].iter().all(|p| f.contains(p));
            assert!(faults.iter().any(named), "{item}: {faults:?}");
        }
    }
    // CR 118.5: {0} is a cost that can be paid.
    let (status, found) = faults(device(&json!([tap(), mana("{0}")])));
    assert_eq!(status, SupportStatus::AutoParsed, "{found:?}");
    for (name, case) in cases() {
        let (status, faults) = faults(device(&case.cost));
        assert_eq!(status, SupportStatus::AutoParsed, "{name}: {faults:?}");
    }
}

/// REQ-ING-008, CR 605.3b: "Add {C}. You gain 1 life." happens at once, as part of the mana ability.
#[test]
fn req_ing_008_life_gained_with_the_mana_is_part_of_the_ability() {
    let mut ability = mana_ability("make", &json!([tap(), life(3)]));
    let gain = json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)});
    ability["effect"].as_array_mut().unwrap().push(gain);
    let mut g = Game::new(vec![card(DEVICE, &["Artifact"], &[], 0, json!([ability]))]);
    let id = g.spawn(DEVICE);
    produce(&mut g, id);
    assert_eq!((pool(&g), g.life()), (1, 18));
    assert!(g.tapped(id));
}

/// REQ-CAST-001, CR 602.2b: "{T}, pay 1 life, sacrifice this: ..." of a land that makes no mana is an
/// ordinary activated ability: offered at priority, paid once, and it resolves from the stack.
#[test]
fn req_cast_001_a_land_that_pays_life_and_itself_is_offered_at_priority() {
    let cost = json!([tap(), life(1), sacrifice(&itself(), 1)]);
    let mut land = card(DEVICE, &["Land"], &[], 0, json!([go(&cost)]));
    land.faces[0].mana_cost = None;
    let mut g = Game::new(vec![land.seal().unwrap()]);
    let id = g.spawn(DEVICE);
    assert!(g.offered(id, "go"));
    g.begin(id);
    g.settle();
    // The ability gains the life back.
    assert_eq!((g.life(), g.count("graveyards", DEVICE)), (20, 1));
}
