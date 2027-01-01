// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Unit tests of the search for payable picks (`casting::assign`, compiled as its `tests` module).
// Through the match API it is tested in `tests/spec_api_payable_costs.rs`.

use fineprint_base::ids::PlayerId;
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_dsl::expr::{Cmp, SelectorFilter};
use fineprint_dsl::mana::ManaCostDSL;

use super::super::activate_tests::Fake;
use super::*;

fn all_ways(classes: &[u32], weights: &[i128], goal: Goal) -> Vec<Vec<usize>> {
    let (classes, weights) = (Rc::new(classes.to_vec()), Rc::new(weights.to_vec()));
    let mut ways = Ways::new(classes, weights, goal);
    let mut budget = Budget::new();
    let mut out = vec![];
    while let Some(way) = ways.next(&mut budget).expect("within the limit") {
        out.push(way);
    }
    out
}

/// Every set of positions that reaches the goal only with its last one, in lexicographic order.
/// Of those that differ only by positions of one class the first.
fn brute(classes: &[u32], weights: &[i128], goal: Goal) -> Vec<Vec<usize>> {
    let target = match goal {
        Goal::Count(n) => i128::from(n),
        Goal::Total(n) | Goal::Power(n) => n,
    };
    let weight = |i: usize| match goal {
        Goal::Count(_) => 1,
        _ => weights[i],
    };
    fn grow(
        from: usize,
        n: usize,
        have: i128,
        target: i128,
        picked: &mut Vec<usize>,
        usable: &dyn Fn(usize) -> Option<i128>,
        out: &mut Vec<Vec<usize>>,
    ) {
        if have >= target {
            out.push(picked.clone());
            return;
        }
        for i in from..n {
            let Some(w) = usable(i) else { continue };
            picked.push(i);
            grow(i + 1, n, have + w, target, picked, usable, out);
            picked.pop();
        }
    }
    let usable = |i: usize| {
        let w = weight(i);
        (w > 0 || !matches!(goal, Goal::Power(_))).then_some(w)
    };
    let mut out = vec![];
    grow(0, classes.len(), 0, target, &mut vec![], &usable, &mut out);
    let mut seen = BTreeSet::new();
    out.retain(|way| {
        let mut kinds: Vec<u32> = way.iter().map(|&i| classes[i]).collect();
        kinds.sort_unstable();
        seen.insert(kinds)
    });
    out
}

/// REQ-CORE-001, REQ-CORE-006, CR 601.2h: the picks for one item come in lexicographic order, each
/// group of like objects once.
#[test]
fn req_core_006_picks_come_in_order_and_once_per_group() {
    let mut rng = Pcg64Dxsm::from_u64_seed(448);
    let mut below = |n: u64| rng.next_bounded(n).expect("not 0");
    for _ in 0..400 {
        let n = below(7);
        let classes: Vec<u32> = (0..n)
            .map(|_| u32::try_from(below(4)).expect("small"))
            .collect();
        // Like objects add the same to a total.
        let of_class: Vec<i128> = (0..4).map(|_| i128::from(below(4))).collect();
        let weights: Vec<i128> = classes.iter().map(|&c| of_class[c as usize]).collect();
        let least = i128::from(1 + below(7));
        let count = Goal::Count(1 + below(4));
        assert_eq!(
            all_ways(&classes, &weights, count),
            brute(&classes, &weights, count),
            "{classes:?} {count:?}"
        );
        // A total can be reached with more objects than it takes. Of those picks, one that only
        // adds to a like pick may be left out.
        let kinds = |way: &[usize]| {
            let mut n = [0; 4];
            for &i in way {
                n[classes[i] as usize] += 1;
            }
            n
        };
        for goal in [Goal::Power(least), Goal::Total(least)] {
            let (ways, all) = (
                all_ways(&classes, &weights, goal),
                brute(&classes, &weights, goal),
            );
            assert_eq!(ways.first(), all.first());
            assert!(ways.iter().all(|way| all.contains(way)));
            for way in &all {
                let has = kinds(way);
                let covered = ways
                    .iter()
                    .any(|found| kinds(found).iter().zip(has).all(|(&a, b)| a <= b));
                assert!(covered, "{classes:?} {weights:?} {goal:?} {way:?}");
            }
        }
    }
}

fn order(objects: &[u64]) -> Order<u64> {
    Order::all_different(objects.to_vec(), vec![1; objects.len()])
}

/// REQ-API-002, CR 601.2h: with an object that has to be in the pick, the others are chosen around
/// it. One that is no candidate leaves nothing.
#[test]
fn req_api_002_a_forced_object_is_in_every_pick() {
    let picks = |objects: &[u64], goal, forced| {
        let mut options = Options::of(order(objects), std::iter::once(goal), forced);
        let mut budget = Budget::new();
        let mut out = vec![];
        while let Some(way) = options.next(&mut budget).expect("within the limit") {
            out.push(way);
        }
        out
    };
    let two = Goal::Count(2);
    assert_eq!(picks(&[1, 2, 3], two, None), [[1, 2], [1, 3], [2, 3]]);
    assert_eq!(picks(&[1, 2, 3], two, Some(3)), [[1, 3], [2, 3]]);
    assert_eq!(picks(&[1, 2, 3], Goal::Count(1), Some(2)), [[2]]);
    assert_eq!(picks(&[1, 2, 3], two, Some(4)), Vec::<Vec<u64>>::new());
    assert_eq!(picks(&[1, 2, 3], Goal::Total(2), Some(2)), [[1, 2], [3, 2]]);
    // Everybody crews first, and then as few as are needed.
    let power = picks(&[1, 2, 3], Goal::Power(2), None);
    assert_eq!(power[..2], [vec![1, 2, 3], vec![1, 2]]);
}

/// REQ-CORE-006: the search counts its states and stops at 4096.
#[test]
fn req_core_006_the_search_stops_at_its_limit() {
    let classes: Rc<Vec<u32>> = Rc::new((0..30).collect());
    let mut ways = Ways::new(classes, Rc::new(vec![0; 30]), Goal::Count(5));
    let mut budget = Budget::new();
    let mut n = 0;
    while ways.next(&mut budget).is_ok_and(|way| way.is_some()) {
        n += 1;
    }
    assert!((2000..=4096).contains(&n), "{n}");
    assert!(ways.next(&mut budget).is_err());
}

/// REQ-CORE-006, REQ-CAST-001: what a selector reads decides whether one look at the board is
/// enough: nothing that depends on other objects.
#[test]
fn req_core_006_selectors_that_read_only_the_object() {
    let filter = |predicate| {
        ObjectSelectorAST::Filter(SelectorFilter {
            zones: None,
            count: None,
            ordering: None,
            predicate: Some(Box::new(predicate)),
        })
    };
    let power = |value| PredicateAST::Power {
        cmp: Cmp::Ge,
        value: Box::new(value),
    };
    let fixed = || power(ValueExpressionAST::Literal(3));
    let layers = [
        filter(PredicateAST::Untapped),
        filter(PredicateAST::IsCreature),
        filter(fixed()),
        filter(PredicateAST::And(vec![PredicateAST::IsCreature, fixed()])),
        filter(PredicateAST::Not(Box::new(fixed()))),
    ]
    .map(|s| reads(&s));
    assert!(layers.iter().all(Option::is_some), "{layers:?}");
    assert!(layers[0] < layers[1] && layers[1] < layers[2]);
    assert_eq!(layers[2], layers[3]);
    assert_eq!(layers[2], layers[4]);
    // Counting counters reads as little as looking for one.
    let charged = |compare| {
        filter(PredicateAST::HasCounter {
            kind: "a".to_owned(),
            compare,
        })
    };
    let two = (Cmp::Ge, Box::new(ValueExpressionAST::Literal(2)));
    assert_eq!(reads(&charged(Some(two))), layers[0]);
    assert_eq!(reads(&charged(None)), layers[0]);
    for other in [
        filter(power(ValueExpressionAST::X)),
        filter(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            power(ValueExpressionAST::X),
        ])),
        filter(PredicateAST::HasCounter {
            kind: "a".to_owned(),
            compare: Some((Cmp::Ge, Box::new(ValueExpressionAST::X))),
        }),
        filter(PredicateAST::ManaValue {
            cmp: Cmp::Ge,
            value: Box::new(ValueExpressionAST::X),
        }),
        ObjectSelectorAST::Ref(ReferenceAST::Equipped),
        ObjectSelectorAST::Filter(SelectorFilter {
            zones: None,
            count: Some(Box::new(ValueExpressionAST::Literal(1))),
            ordering: None,
            predicate: None,
        }),
    ] {
        assert_eq!(reads(&other), None, "{other:?}");
    }
    assert!(reads_status(&filter(PredicateAST::Not(Box::new(
        PredicateAST::Tapped
    )))));
    assert!(!reads_status(&filter(fixed())));
}

/// REQ-CAST-001, CR 601.2h: a COMPOSITE counts as its parts, without LOYALTY, and only plain
/// numbers of picks are added up.
#[test]
fn req_cast_001_items_count_their_picks() {
    let lit = ValueExpressionAST::Literal;
    let me = || ObjectSelectorAST::Ref(ReferenceAST::SelfRef);
    let sacrifice = |n| CostAST::Sacrifice {
        selector: me(),
        count: n,
    };
    let nested = CostAST::Composite {
        costs: vec![
            sacrifice(lit(1)),
            CostAST::Loyalty { delta: lit(-1) },
            CostAST::Composite {
                costs: vec![CostAST::TapSource, sacrifice(lit(2))],
            },
        ],
    };
    assert_eq!(leaf_count(&nested), 3);
    assert_eq!(plain_picks(&sacrifice(lit(2))), Some(2));
    assert_eq!(plain_picks(&sacrifice(lit(-2))), None);
    assert_eq!(plain_picks(&sacrifice(ValueExpressionAST::X)), None);
    assert_eq!(plain_picks(&CostAST::TapSource), Some(0));
    assert_eq!(plain_picks(&CostAST::Forage), None);
    let remove = CostAST::RemoveCounters {
        from: me(),
        kind: "test".to_owned(),
        amount: lit(5),
    };
    assert_eq!(plain_picks(&remove), Some(1));
    let random = CostAST::Discard {
        selector: me(),
        count: lit(1),
        random: Some(true),
    };
    assert_eq!(plain_picks(&random), None);
}

/// REQ-CAST-001, CR 601.2b: of several announced sacrifices with the same selector each item gets
/// its own: how many came before it is counted.
#[test]
fn req_cast_001_like_sacrifices_are_counted() {
    let sacrifice = |predicate| CostAST::Sacrifice {
        selector: matching(predicate),
        count: lit(1),
    };
    let creature = || sacrifice(Some(PredicateAST::IsCreature));
    let costs = [creature(), sacrifice(None), creature(), CostAST::TapSource];
    let leaves = flatten(costs.iter(), SOURCE, true);
    let counted: Vec<usize> = (0..leaves.len())
        .map(|at| earlier(&leaves[..at], &leaves[at].node))
        .collect();
    assert_eq!(counted, [0, 0, 1, 0]);
}

/// REQ-CORE-006, CR 601.2h: a cost that takes off counters of a kind that it put on before can
/// find objects that the board doesn't show yet. With another kind, or before, one look is enough.
#[test]
fn req_core_006_counters_put_on_and_taken_off() {
    let put = |kind: &str| CostAST::PutCounters {
        on: matching(None),
        kind: kind.to_owned(),
        amount: lit(1),
    };
    let remove = |kind: &str| CostAST::RemoveCounters {
        from: matching(None),
        kind: kind.to_owned(),
        amount: lit(1),
    };
    let ids = || Some(vec![ObjectId::new(12)]);
    let fake = Fake::new().with_movers(ids());
    for (costs, known) in [
        (vec![remove("a")], true),
        (vec![remove("a"), remove("a")], true),
        (vec![put("a"), remove("b")], true),
        (vec![remove("a"), put("a")], true),
        (vec![put("a"), remove("a")], false),
        (vec![put("b"), put("a"), remove("b")], false),
    ] {
        let leaves = flatten(costs.iter(), SOURCE, true);
        let expected = if known { ids() } else { None };
        assert_eq!(movers(&fake, PAYER, &leaves), expected, "{costs:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// The model against scratch boards

const SOURCE: ObjectId = ObjectId::new(11);
const PAYER: PlayerId = PlayerId::new(1);

fn lit(n: u64) -> ValueExpressionAST {
    ValueExpressionAST::Literal(i64::try_from(n).expect("small"))
}

fn matching(predicate: Option<PredicateAST>) -> ObjectSelectorAST {
    ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: predicate.map(Box::new),
    })
}

/// A selector for permanents: all, creatures, or by the status or the counters.
fn some_selector(below: &mut dyn FnMut(u64) -> u64) -> ObjectSelectorAST {
    matching(match below(9) {
        0..=2 => None,
        3..=5 => Some(PredicateAST::IsCreature),
        6 => Some(PredicateAST::Tapped),
        7 => Some(PredicateAST::And(vec![
            PredicateAST::IsCreature,
            PredicateAST::Not(Box::new(PredicateAST::Tapped)),
        ])),
        _ => Some(PredicateAST::HasCounter {
            kind: "a".to_owned(),
            compare: None,
        }),
    })
}

fn some_cost(below: &mut dyn FnMut(u64) -> u64, nested: bool) -> CostAST {
    let kind = |n| ["a", "b"][usize::from(n == 0)].to_owned();
    let selector = some_selector(below);
    let one_or_two = lit([1, 1, 1, 2, 2, 0][usize::try_from(below(6)).expect("small")]);
    match below(if nested { 19 } else { 21 }) {
        0 | 1 => CostAST::TapSource,
        2 => CostAST::UntapSource,
        3 | 4 => CostAST::TapObjects {
            selector,
            count: one_or_two,
        },
        5..=7 => CostAST::Sacrifice {
            selector,
            count: one_or_two,
        },
        8 => CostAST::Discard {
            selector: matching(None),
            count: one_or_two,
            random: None,
        },
        9 => CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: matching(None),
            count: Some(one_or_two),
            min_total_mv: None,
        },
        10 => CostAST::ExileFromZone {
            zone: Zone::Graveyard,
            selector: matching(None),
            count: None,
            min_total_mv: Some(lit(1 + below(4))),
        },
        11 => CostAST::ReturnToHand { selector },
        12 => CostAST::Reveal {
            selector: matching(None),
        },
        13 | 14 => CostAST::RemoveCounters {
            from: selector,
            kind: kind(below(2)),
            amount: one_or_two,
        },
        15 => CostAST::PutCounters {
            on: selector,
            kind: kind(below(2)),
            amount: one_or_two,
        },
        16 => match below(3) {
            0 => CostAST::Forage,
            1 => CostAST::CollectEvidence {
                n: lit(1 + below(5)),
            },
            _ => CostAST::PayEnergy { amount: one_or_two },
        },
        17 => CostAST::Waterbend {
            mana: ManaCostDSL::parse(["{1}", "{2}"][usize::from(below(2) == 0)]).expect("mana"),
            creatures_only: false,
        },
        18 => CostAST::PayLife {
            amount: lit(1 + below(5)),
        },
        _ => CostAST::Composite {
            costs: (0..=below(3)).map(|_| some_cost(below, true)).collect(),
        },
    }
}

/// REQ-CAST-001, REQ-CORE-001, REQ-API-002, CR 601.2h, 118.3: what the search finds without paying
/// anything is what paying every item in every way on scratch boards finds: the same first
/// assignment, the same objects in a question, and the same offers.
#[test]
fn req_cast_001_the_search_agrees_with_scratch_boards() {
    let mut rng = Pcg64Dxsm::from_u64_seed(4481);
    let below = &mut |n: u64| rng.next_bounded(n).expect("not 0");
    let (mut found, mut impossible, mut unknown) = (0, 0, 0);
    for round in 0..6000 {
        let costs: Vec<CostAST> = (0..=below(4)).map(|_| some_cost(below, false)).collect();
        let tracks = below(3) > 0;
        let fake = Fake::shuffled(below).tracking(tracks.then_some(&costs));
        let some = [11, 12, 13, 14, 30].map(ObjectId::new);
        let mut some = some.to_vec();
        some.retain(|_| below(3) == 0);
        let what = format!("{round} {tracks} {costs:?}");

        let items: Vec<&CostAST> = costs.iter().collect();
        let by = Payer {
            player: PAYER,
            id: SOURCE,
            source: SOURCE,
        };
        let leaves = flatten(items.iter().copied(), SOURCE, tracks);
        let own = Symbols::before(&fake, SOURCE, tracks, &leaves);
        // Nothing changes others here, except as the cost itself says.
        let known = |ids: Vec<ObjectId>| movers(&fake.with_movers(Some(ids)), PAYER, &leaves);
        let solver = |movers| Solver::new(&fake, by, &leaves, &own, None, movers);
        let (model, boards) = (solver(known(vec![])), solver(None));
        let solve = |solver: &Solver<'_, Fake>, forced| {
            let mut budget = Budget::new();
            budget.boards = 4096;
            solver.solve(forced, false, &mut budget)
        };
        let first = solve(&boards, None);
        if first == Assignment::LimitReached {
            continue;
        }
        assert_eq!(solve(&model, None), first, "{what}");
        let payable_with = |movers| {
            let mut budget = Budget::new();
            budget.boards = 4096;
            payable(
                &fake.with_movers(movers),
                PAYER,
                SOURCE,
                SOURCE,
                &items,
                &mut budget,
            )
        };
        let is_payable = matches!(first, Assignment::Found(_));
        for movers in [None, Some(vec![]), Some(some.clone())] {
            assert_eq!(
                payable_with(movers.clone()),
                is_payable,
                "{what} {movers:?}"
            );
        }
        for mana in [Mana::None, Mana::Taps, Mana::Moves] {
            let seen = outlook(
                &fake.with_movers(Some(some.clone())),
                PAYER,
                SOURCE,
                SOURCE,
                &items,
                || mana,
                &mut Budget::new(),
            );
            assert!(!is_payable || seen != Outlook::Hopeless, "{what} {mana:?}");
        }
        match first {
            Assignment::Found(_) => found += 1,
            _ => impossible += 1,
        }

        // The question for the first item. It doesn't look at life and energy, which no pick
        // changes: only what an offer found payable is asked for.
        let resource = |leaf: &Leaf| {
            matches!(
                leaf.node,
                CostAST::PayLife { .. } | CostAST::PayEnergy { .. }
            )
        };
        if !is_payable && leaves.iter().any(resource) {
            continue;
        }
        let item = evaluate(&fake, by, &leaves, 0);
        let Item::Pick {
            goal: Goal::Count(_),
            ..
        } = item
        else {
            continue;
        };
        let symbols = own
            .start
            .clone()
            .unwrap_or_else(|| own.of_scope(SOURCE, &leaves, own.scope));
        let all = board_order(&fake, by, &item, &symbols, |_| false).objects;
        let mut usable_objects = Vec::new();
        for &id in &all {
            let forced = solve(&boards, Some(id));
            assert_eq!(
                matches!(solve(&model, Some(id)), Assignment::Found(_)),
                matches!(forced, Assignment::Found(_)),
                "{what} {id:?}"
            );
            if matches!(forced, Assignment::Found(_)) {
                usable_objects.push(id);
            }
        }
        if matches!(costs[0], CostAST::Composite { .. }) {
            continue;
        }
        for movers in [Some(vec![]), Some(some)] {
            let calm = known(movers.clone().unwrap_or_default()).is_some_and(|m| m.is_empty());
            let mut asked = fake.with_movers(movers);
            let ahead = ItemsAhead::new(&asked, PAYER, SOURCE, SOURCE, &items).after_first();
            let Goal::Count(n) = (match &item {
                Item::Pick { goal, .. } => *goal,
                _ => continue,
            }) else {
                continue;
            };
            let lowest: Vec<ObjectId> = all
                .iter()
                .copied()
                .take(usize::try_from(n).expect("small"))
                .collect();
            if u64::try_from(lowest.len()).expect("small") < n {
                continue;
            }
            asked = asked.looking_ahead(ahead);
            let got = usable(&asked, PAYER, &costs[0], all.clone(), lowest.clone());
            let want = match solve(&boards, None) {
                Assignment::Found(picks) => Some(Usable {
                    listed: usable_objects.clone(),
                    first: picks[0].clone(),
                }),
                _ => None,
            };
            let beyond_the_bound = got
                == Some(Usable {
                    listed: all.clone(),
                    first: lowest,
                });
            if got != want && beyond_the_bound && !calm {
                unknown += 1;
                continue;
            }
            assert_eq!(got, want, "{what}");
        }
    }
    assert!(
        found > 1000 && impossible > 1000 && unknown < 50,
        "{found} {impossible} {unknown}"
    );
}

/// Costs of `n` items that each sacrifice any one of five permanents, 11 to 15, of which 12
/// changes others.
fn with_a_mover(n: usize) -> (Fake, Vec<CostAST>) {
    let any = ObjectSelectorAST::Filter(SelectorFilter {
        zones: None,
        count: None,
        ordering: None,
        predicate: None,
    });
    let item = CostAST::Sacrifice {
        selector: any,
        count: ValueExpressionAST::Literal(1),
    };
    let mut fake = Fake::new().with_movers(Some(vec![ObjectId::new(12)]));
    fake.battlefield.insert(ObjectId::new(15));
    (fake, vec![item; n])
}

/// REQ-CORE-006, REQ-CAST-001, CR 601.2h: a model that decides what is left after the last mover
/// spends states set aside for it. When these run out, the search on scratch boards goes on as if
/// there was no model, and finds the same.
#[test]
fn req_core_006_models_take_no_states_from_the_search_on_boards() {
    let (fake, costs) = with_a_mover(3);
    let by = Payer {
        player: PAYER,
        id: SOURCE,
        source: SOURCE,
    };
    let items: Vec<&CostAST> = costs.iter().collect();
    let leaves = flatten(items.iter().copied(), SOURCE, false);
    let own = Symbols::before(&fake, SOURCE, false, &leaves);
    let mover = ObjectId::new(12);
    let solver = Solver::new(&fake, by, &leaves, &own, None, Some(vec![mover]));
    let solve = |forced, aside| {
        let mut budget = Budget::new();
        budget.aside = aside;
        let found = solver.solve(forced, false, &mut budget);
        let spent = MAX_STATES - budget.states;
        (
            found,
            spent,
            MAX_BOARDS - budget.boards,
            aside - budget.aside,
        )
    };
    for forced in [Some(mover), None] {
        let (found, states, boards, aside) = solve(forced, MAX_STATES);
        assert!(matches!(found, Assignment::Found(_)));
        assert!(aside > 0, "{forced:?}: the model decided something");
        // Each board costs a state too, and a step to its picks.
        assert!(states >= 2 * boards, "{forced:?}: {states} {boards}");
        let (without, more_states, more_boards, none) = solve(forced, 0);
        assert_eq!((without, none), (found, 0), "{forced:?}");
        assert!(more_boards > boards && more_states > states, "{forced:?}");
    }

    // The question for the first item: the model finds an assignment for every object but 12.
    let ahead = ItemsAhead::new(&fake, PAYER, SOURCE, SOURCE, &items).after_first();
    let all: Vec<ObjectId> = (11..=15).map(ObjectId::new).collect();
    let ask = |all: &[ObjectId], aside| {
        let mut budget = Budget::new();
        budget.aside = aside;
        let Assigned::Usable(usable) = usable_in(&fake, by, &ahead, all, &mut budget) else {
            panic!("usable");
        };
        assert_eq!(usable.listed, all);
        (MAX_STATES - budget.states, aside - budget.aside)
    };
    let (_, default_states, _, default_aside) = solve(None, MAX_STATES);
    let (_, mover_states, _, _) = solve(Some(mover), MAX_STATES);
    // Only the default and 12 take states from the search on boards.
    let (states, _) = ask(&all, MAX_STATES);
    assert_eq!(states, default_states + mover_states);
    assert!(ask(&all, 0).0 > states);
    // An object that the default takes is not looked at again.
    assert_eq!(ask(&all[..1], MAX_STATES), (default_states, default_aside));
}

/// REQ-CAST-001, CR 118.11, 601.2h: where an effect can keep what is paid, no model decides what is
/// left, because only paying tells which objects are taken.
#[test]
fn req_cast_001_boards_decide_what_is_left_where_an_effect_replaces_payments() {
    let (mut fake, costs) = with_a_mover(3);
    fake.replaced = true;
    fake.refused.insert(ObjectId::new(11));
    let by = Payer {
        player: PAYER,
        id: SOURCE,
        source: SOURCE,
    };
    let leaves = flatten(costs.iter(), SOURCE, false);
    let own = Symbols::before(&fake, SOURCE, false, &leaves);
    let mover = ObjectId::new(12);
    let solver = Solver::new(&fake, by, &leaves, &own, None, Some(vec![mover]));
    let found = solver.solve(Some(mover), false, &mut Budget::new());
    let picks = [12, 13, 14].map(|id| vec![ObjectId::new(id)]).to_vec();
    assert_eq!(found, Assignment::Found(picks));
}
