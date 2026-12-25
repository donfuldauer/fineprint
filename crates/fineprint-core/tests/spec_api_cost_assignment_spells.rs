// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Additional costs of spells, special actions and picks from the hand and the graveyard that share
//! their objects (issue #448; REQ-CAST-001, REQ-API-002, REQ-DSL-007; CR 601.2h, 602.2b, 734.1).
//! Public match API only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

const SPELL: &str = "test.spell";
const ELF: &str = "test.elf";
const PAIR: &str = "test.pair";

/// A spell "gain 1 life" for {0} with these further abilities.
fn spell(more: &[Value]) -> CardDefinitionDSL {
    let effect = json!([{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]);
    let run = json!({"kind":"SPELL","abilityId":"z","effect":effect});
    let abilities = json!([&[run], more].concat());
    costing(card(SPELL, &["Sorcery"], &[], 0, abilities), "{0}")
}
fn additional(id: &str, cost: &Value) -> Value {
    json!({"kind":"STATIC","abilityId":id,"functionsIn":["STACK"],"effects":[{"type":"RULE",
        "kind":"ADDITIONAL_COST_REQUIRE","keyword":"EXTRA","optional":false,"cost":cost}]})
}
/// The spell in hand and these permanents, in this order.
fn table(spell: CardDefinitionDSL, names: &[&str]) -> (Game, ObjectId) {
    let mut g = Game::new(vec![spell]);
    for name in names {
        g.spawn(name);
    }
    let it = g.put_new(SPELL, ZoneId::Hand(P1), "hands");
    (g, it)
}
fn action(g: &Game, it: ObjectId, special: bool) -> Option<R> {
    let ChoicePayload::PriorityAction { actions, .. } = g.request().payload else {
        panic!("not priority")
    };
    actions.into_iter().find(|a| match a {
        R::InitiateCast { object, .. } => !special && *object == it,
        R::SpecialAction { object, .. } => special && *object == it,
        _ => false,
    })
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: mandatory additional costs with two picks, as one cost,
/// nested, and as two abilities.
#[test]
fn req_cast_001_mandatory_additional_costs_of_a_spell() {
    let (any, large) = (sacrifice(&creatures(), 1), sacrifice(&big(), 1));
    let both = json!([any, large]);
    for abilities in [
        vec![additional("a", &both)],
        vec![additional("a", &json!([composite(&both)]))],
        vec![
            additional("a", &json!([any])),
            additional("b", &json!([large])),
        ],
    ] {
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let (mut g, it) = table(spell(&abilities), &names);
            let cast = action(&g, it, false).unwrap_or_else(|| panic!("{names:?} {abilities:?}"));
            g.answer(cast);
            g.settle();
            assert_eq!(g.life(), 21, "{names:?} {abilities:?}");
            assert_eq!(g.count("graveyards", SPELL), 1);
            assert!(g.board(SMALL).is_empty() && g.board(LARGE).is_empty());
        }
        for names in [vec![LARGE], vec![SMALL, SMALL]] {
            let (g, it) = table(spell(&abilities), &names);
            assert_eq!(action(&g, it, false), None, "{names:?} {abilities:?}");
        }
        // The question for the first item leaves the 5/5 out.
        let (mut g, it) = table(spell(&abilities), &[LARGE, SMALL, SMALL]);
        let cast = action(&g, it, false).expect("offered");
        g.answer(cast);
        let r = g.next_pick().expect("two can pay");
        assert_eq!(candidates(&r), g.board(SMALL));
        g.settle();
        assert_eq!(g.life(), 21);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 734.1: an optional additional cost is offered although it
/// can't be paid now; announcing it reverses the casting. When some assignment pays it, it is paid.
#[test]
fn req_api_002_optional_costs_are_offered_and_checked_on_payment() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    let abilities = [json!({"kind":"KEYWORD","abilityId":"a","keyword":"KICKER",
        "params":{"cost":cost}})];
    for (names, payable) in [
        (vec![], false),
        (vec![LARGE], false),
        (vec![SMALL, SMALL], false),
        (vec![SMALL, LARGE], true),
        (vec![LARGE, SMALL], true),
    ] {
        for announced in [true, false] {
            let (mut g, it) = table(spell(&abilities), &names);
            let before = g.board_state();
            let cast = action(&g, it, false).expect("castable without the option");
            g.answer(cast);
            let r = g.request();
            let ChoicePayload::ChooseCostsAndX {
                additional_costs, ..
            } = &r.payload
            else {
                panic!("no cost question: {r:?}")
            };
            assert_eq!(additional_costs.len(), 1, "{names:?}");
            g.answer(R::ConfigureCosts {
                alternative: None,
                additional: if announced { vec![0] } else { vec![] },
                x: None,
                symbol_options: vec![],
                harmonize: None,
            });
            g.settle();
            if announced && !payable {
                assert_eq!(g.board_state(), before, "reversed: {names:?}");
                assert!(action(&g, it, false).is_some(), "castable again");
            } else {
                assert_eq!(g.life(), 21, "{names:?} {announced}");
                assert_eq!(
                    g.board(LARGE).is_empty(),
                    announced || !names.contains(&LARGE)
                );
            }
        }
    }
}

/// REQ-CAST-001, CR 601.2h: a special action with two picks (plotting a card from the hand).
#[test]
fn req_cast_001_a_special_action_with_two_picks() {
    let cost = json!([sacrifice(&creatures(), 1), sacrifice(&big(), 1)]);
    for cost in shapes(&cost) {
        let plot = json!({"kind":"KEYWORD","abilityId":"plot","keyword":"PLOT",
            "params":{"cost":cost}});
        for names in [[SMALL, LARGE], [LARGE, SMALL]] {
            let (mut g, it) = table(spell(std::slice::from_ref(&plot)), &names);
            let act = action(&g, it, true).unwrap_or_else(|| panic!("{names:?} {cost}"));
            g.answer(act);
            assert_eq!(g.next_pick(), None, "one choice: {names:?} {cost}");
            g.settle();
            assert_eq!(g.exiled(SPELL), 1, "{names:?} {cost}");
            assert_eq!(g.count("graveyards", SMALL), 1);
            assert_eq!(g.count("graveyards", LARGE), 1);
        }
        let (g, it) = table(spell(std::slice::from_ref(&plot)), &[SMALL, SMALL]);
        assert_eq!(action(&g, it, true), None, "{cost}");
    }
}

// ---------------------------------------------------------------------------------------------
// The hand.

fn in_hand(subtype: &str) -> Value {
    within("HAND", &[kind(subtype)])
}
fn reveal(selector: &Value) -> Value {
    json!({"cost":"REVEAL","selector":selector})
}
/// The source with `cost` in play and these cards in hand: an Elf, an Elf Goblin.
fn hand(cost: &Value, names: &[&str]) -> (Game, ObjectId, Vec<ObjectId>) {
    let elf = card(ELF, &["Creature"], &["Elf"], 2, json!([]));
    let pair = card(PAIR, &["Creature"], &["Elf", "Goblin"], 2, json!([]));
    let (mut g, id, _) = Game::board_of(cost, &[elf, pair], &[]);
    let ids = names
        .iter()
        .map(|n| g.put_new(n, ZoneId::Hand(P1), "hands"))
        .collect();
    (g, id, ids)
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: "discard an Elf card" and "discard a Goblin card".
#[test]
fn req_cast_001_two_discards_share_the_hand() {
    let cost = json!([discard(&in_hand("Elf"), 1), discard(&in_hand("Goblin"), 1)]);
    for cost in shapes(&cost) {
        for names in [[ELF, PAIR], [PAIR, ELF]] {
            let (mut g, id, _) = hand(&cost, &names);
            assert!(g.offered(id, "go"), "{names:?} {cost}");
            g.begin(id);
            assert_eq!(g.next_pick(), None, "one choice: {names:?} {cost}");
            g.settle();
            assert_eq!(g.life(), 21);
            assert_eq!(g.count("graveyards", ELF), 1);
            assert_eq!(g.count("graveyards", PAIR), 1);
        }
        for names in [vec![], vec![PAIR], vec![ELF, ELF]] {
            let (g, id, _) = hand(&cost, &names);
            assert!(!g.offered(id, "go"), "{names:?} {cost}");
        }
    }
    let cost = json!([discard(&in_hand("Elf"), 2), discard(&in_hand("Goblin"), 1)]);
    for names in orders(&[ELF, ELF, PAIR]) {
        let (mut g, id, _) = hand(&cost, &names);
        assert!(g.offered(id, "go"), "{names:?}");
        g.pay(id);
    }
}

/// REQ-CAST-001, REQ-DSL-007, CR 601.2h: a revealed card stays in the hand and can be discarded for
/// the next item; a discarded one can't be revealed or exiled any more.
#[test]
fn req_cast_001_other_picks_from_the_hand() {
    let (elves, goblins) = (in_hand("Elf"), in_hand("Goblin"));
    let cost = json!([reveal(&elves), discard(&goblins, 1)]);
    for cost in shapes(&cost) {
        let (mut g, id, _) = hand(&cost, &[PAIR]);
        assert!(g.offered(id, "go"), "{cost}");
        g.pay(id);
    }
    for second in [reveal(&goblins), exile("HAND", &goblins, 1)] {
        for cost in shapes(&json!([discard(&elves, 1), second])) {
            let (g, id, _) = hand(&cost, &[PAIR]);
            assert!(!g.offered(id, "go"), "{cost}");
            for names in [[ELF, PAIR], [PAIR, ELF]] {
                let (mut g, id, _) = hand(&cost, &names);
                assert!(g.offered(id, "go"), "{names:?} {cost}");
                g.pay(id);
                assert_eq!(g.count("graveyards", ELF), 1, "{names:?} {cost}");
            }
        }
    }
}

/// REQ-API-002, CR 601.2h: which cards of the hand could be discarded is asked of their owner
/// alone. Neither the other player nor a spectator sees the candidates.
#[test]
fn req_api_002_hand_candidates_stay_hidden() {
    let cost = json!([discard(&in_hand("Elf"), 1), discard(&in_hand("Goblin"), 1)]);
    for cost in shapes(&cost) {
        for names in [[ELF, ELF, PAIR], [PAIR, ELF, ELF]] {
            let (mut g, id, ids) = hand(&cost, &names);
            g.begin(id);
            let r = g.next_pick().expect("two can pay");
            assert_eq!(r.chooser, P1);
            let elves: Vec<_> = (0..3)
                .filter(|i| names[*i] == ELF)
                .map(|i| ids[i])
                .collect();
            assert_eq!(candidates(&r), elves, "{names:?} {cost}");
            let own = g.view().to_string();
            for viewer in [Viewer::Player(P2), Viewer::Spectator] {
                let view = json!(g.e.get_player_view(g.s, viewer).unwrap()).to_string();
                let told = json!(g.e.get_domain_events(g.s, viewer).unwrap()).to_string();
                for text in [&view, &told] {
                    assert!(!text.contains(ELF) && !text.contains(PAIR), "{text}");
                    for id in &ids {
                        let id = format!("\"OBJ_{}\"", id.get());
                        assert!(own.contains(&id), "the owner sees {id}");
                        assert!(!text.contains(&id), "{viewer:?} sees {id}: {text}");
                    }
                }
            }
            g.settle();
            assert_eq!(g.life(), 21);
        }
    }
}
