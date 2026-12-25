// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Random small costs and boards against a brute-force model of which objects can pay which item
//! (issue #448; REQ-CAST-001, REQ-API-002, REQ-CORE-001; CR 601.2h, 118.3, 734.1). Sacrifices,
//! returns and taps only, so that the model is certain. Public match API only; synthetic cards
//! only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

const MIXED: [&str; 2] = ["test.mixed_small", "test.mixed_large"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    Sacrifice,
    Return,
    Tap,
}
#[derive(Clone, Copy, Debug)]
enum Filter {
    Creature,
    Big,
    Artifact,
}
#[derive(Clone, Copy, Debug)]
struct Item {
    using: Use,
    filter: Filter,
    count: usize,
}
#[derive(Clone, Copy, Debug)]
struct Thing {
    name: &'static str,
    creature: bool,
    big: bool,
    artifact: bool,
    tapped: bool,
}
/// Which things (by index, ascending id) have left and which are tapped.
#[derive(Clone, Copy)]
struct State {
    gone: u32,
    tapped: u32,
}

fn item_cost(item: Item) -> Value {
    let selector = match item.filter {
        Filter::Creature => creatures(),
        Filter::Big => big(),
        Filter::Artifact => artifacts(),
    };
    let count = i64::try_from(item.count).unwrap();
    match item.using {
        Use::Sacrifice => sacrifice(&selector, count),
        Use::Return => give_back(&selector),
        Use::Tap => tap_objects(&selector, count),
    }
}

/// The model.
struct Model<'a> {
    things: &'a [Thing],
    items: &'a [Item],
}

impl Model<'_> {
    fn start(&self) -> State {
        let tapped = |(i, t): (usize, &Thing)| u32::from(t.tapped) << i;
        State {
            gone: 0,
            tapped: self.things.iter().enumerate().map(tapped).sum(),
        }
    }
    fn fits(&self, item: Item, i: usize, state: State) -> bool {
        let t = self.things[i];
        let kind = match item.filter {
            Filter::Creature => t.creature,
            Filter::Big => t.creature && t.big,
            Filter::Artifact => t.artifact,
        };
        let free = item.using != Use::Tap || state.tapped >> i & 1 == 0;
        kind && free && state.gone >> i & 1 == 0
    }
    fn after(item: Item, set: u32, mut state: State) -> State {
        match item.using {
            Use::Tap => state.tapped |= set,
            _ => state.gone |= set,
        }
        state
    }
    /// The sets of things that pay item `at` and leave the rest payable, first by lowest ids.
    fn sets(&self, at: usize, state: State) -> Vec<Vec<usize>> {
        let item = self.items[at];
        let fit: Vec<_> = (0..self.things.len())
            .filter(|i| self.fits(item, *i, state))
            .collect();
        let mut sets: Vec<Vec<usize>> = match item.count {
            1 => fit.iter().map(|i| vec![*i]).collect(),
            2 => (0..fit.len())
                .flat_map(|a| (a + 1..fit.len()).map(move |b| (a, b)))
                .map(|(a, b)| vec![fit[a], fit[b]])
                .collect(),
            n => panic!("count {n}"),
        };
        sets.retain(|set| self.payable(at + 1, Self::after(item, mask(set), state)));
        sets
    }
    fn payable(&self, at: usize, state: State) -> bool {
        at == self.items.len() || !self.sets(at, state).is_empty()
    }
}
fn mask(set: &[usize]) -> u32 {
    set.iter().map(|i| 1 << i).sum()
}

fn below(rng: &mut Rng, n: usize) -> usize {
    usize::try_from(rng.below(n as u64)).unwrap()
}
fn random_items(rng: &mut Rng) -> Vec<Item> {
    let n = 2 + below(rng, 3);
    let one = |rng: &mut Rng| {
        let using = [Use::Sacrifice, Use::Sacrifice, Use::Return, Use::Tap][below(rng, 4)];
        Item {
            using,
            filter: [Filter::Creature, Filter::Big, Filter::Artifact][below(rng, 3)],
            count: if using == Use::Return || rng.below(4) != 0 {
                1
            } else {
                2
            },
        }
    };
    (0..n).map(|_| one(rng)).collect()
}
/// The items in their order, some of them inside COMPOSITE.
fn random_shape(rng: &mut Rng, items: &[Item]) -> Value {
    let costs: Vec<_> = items.iter().map(|i| item_cost(*i)).collect();
    let from = below(rng, costs.len());
    match rng.below(3) {
        0 => json!(costs),
        1 => json!([composite(&json!(costs))]),
        _ => json!([&costs[..from], &[composite(&json!(costs[from..]))]].concat()),
    }
}
fn random_things(rng: &mut Rng) -> Vec<Thing> {
    let n = 1 + below(rng, 5);
    let one = |rng: &mut Rng| {
        let (name, creature, big, artifact) = [
            (SMALL, true, false, false),
            (LARGE, true, true, false),
            (MIXED[0], true, false, true),
            (MIXED[1], true, true, true),
            (RELIC, false, false, true),
        ][below(rng, 5)];
        Thing {
            name,
            creature,
            big,
            artifact,
            tapped: rng.below(6) == 0,
        }
    };
    (0..n).map(|_| one(rng)).collect()
}

fn board(cost: &Value, things: &[Thing]) -> (Game, ObjectId, Vec<ObjectId>) {
    let mixed = [(MIXED[0], 2), (MIXED[1], 5)]
        .map(|(id, size)| card(id, &["Artifact", "Creature"], &[], size, json!([])));
    let names: Vec<_> = things.iter().map(|t| t.name).collect();
    let (mut g, id, ids) = Game::board_of(cost, &mixed, &names);
    for (thing, id) in things.iter().zip(&ids) {
        g.set_tapped(*id, thing.tapped);
    }
    (g, id, ids)
}

/// Pays the cost and compares every question with the model. With `rng`, the answers are random
/// ones that the question allows; without, they are the defaults. Gives whether it was paid.
fn walk(model: &Model, cost: &Value, mut rng: Option<&mut Rng>) -> bool {
    let (mut g, id, ids) = board(cost, model.things);
    let case = format!("{:?} {cost}", model.things);
    let before = (g.board_state(), g.life());
    let mut state = model.start();
    let mut wanted = [vec![], vec![]];
    g.begin(id);
    for (at, item) in model.items.iter().enumerate() {
        let sets = model.sets(at, state);
        if sets.is_empty() {
            assert!(rng.is_some(), "a default left the rest unpayable: {case}");
            break;
        }
        let listed: Vec<_> = (0..ids.len())
            .filter(|i| sets.iter().any(|s| s.contains(i)))
            .collect();
        let named = |set: &[usize]| set.iter().map(|i| ids[*i]).collect::<Vec<_>>();
        let mut set = sets[0].clone();
        if listed.len() > item.count {
            let r = g
                .next_pick()
                .unwrap_or_else(|| panic!("no pick {at}: {case}"));
            assert_eq!(candidates(&r), named(&listed), "item {at}: {case}");
            assert_eq!(
                r.default_on_timeout,
                pick(&named(&set)),
                "item {at}: {case}"
            );
            if let Some(rng) = rng.as_deref_mut() {
                let mut rest = listed.clone();
                set = (0..item.count)
                    .map(|_| rest.remove(below(rng, rest.len())))
                    .collect();
                set.sort_unstable();
            }
            g.answer(pick(&named(&set)));
        }
        wanted[usize::from(item.using == Use::Tap)].extend(named(&set).iter().map(|i| i.get()));
        state = Model::after(*item, mask(&set), state);
    }
    let paid = model.payable(model.items.len(), state)
        && wanted.iter().map(Vec::len).sum::<usize>()
            == model.items.iter().map(|i| i.count).sum::<usize>();
    assert_eq!(g.next_pick(), None, "one question too many: {case}");
    g.settle();
    if paid {
        assert_eq!(g.life(), before.1 + 1, "{case}");
        for (event, mut wanted) in ["move", "tap"].into_iter().zip(wanted) {
            let mut seen = moved(&g, event);
            seen.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(seen, wanted, "{event}: {case}");
        }
    } else {
        assert_eq!((g.board_state(), g.life()), before, "reversed: {case}");
    }
    paid
}

/// REQ-CAST-001, REQ-CORE-001, CR 601.2h, 118.3: a cost is offered exactly if the model finds an
/// assignment, for the board and for the same board entered the other way round.
#[test]
fn req_cast_001_offered_exactly_if_an_assignment_exists() {
    let mut rng = Rng::new(448);
    let mut offers = 0;
    let rounds = 300;
    for round in 0..rounds {
        let items = random_items(&mut rng);
        let cost = random_shape(&mut rng, &items);
        let mut things = random_things(&mut rng);
        let mut seen = vec![];
        for _ in 0..2 {
            let model = Model {
                things: &things,
                items: &items,
            };
            let wanted = model.payable(0, model.start());
            let (g, id, _) = board(&cost, &things);
            assert_eq!(
                g.offered(id, "go"),
                wanted,
                "round {round}: {things:?} {cost}"
            );
            offers += usize::from(wanted);
            seen.push(wanted);
            things.reverse();
        }
        assert_eq!(seen[0], seen[1], "the model depends on the order");
    }
    assert!(offers > rounds / 4 && offers < rounds * 7 / 4, "{offers}");
}

/// REQ-API-002, REQ-CAST-001, CR 601.2h, 734.1: every question lists exactly the objects of the
/// model, the default is its first assignment and pays, and any other allowed answer pays too or,
/// for a bad combination, reverses the activation.
#[test]
fn req_api_002_questions_and_defaults_match_the_model() {
    let mut rng = Rng::new(601);
    let (mut paid, mut reversed) = (0, 0);
    for _ in 0..300 {
        let items = random_items(&mut rng);
        let cost = random_shape(&mut rng, &items);
        let mut things = random_things(&mut rng);
        for _ in 0..2 {
            let model = Model {
                things: &things,
                items: &items,
            };
            if model.payable(0, model.start()) {
                assert!(walk(&model, &cost, None));
                if walk(&model, &cost, Some(&mut rng)) {
                    paid += 1;
                } else {
                    reversed += 1;
                }
            }
            things.reverse();
        }
    }
    assert!(paid > 80 && reversed > 0, "{paid} {reversed}");
}
