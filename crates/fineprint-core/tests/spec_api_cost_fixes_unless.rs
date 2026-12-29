// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A cost paid while an ability resolves that takes {T} and a sacrifice from the source as separate
//! items (issue #483; REQ-DSL-007, REQ-CAST-001; CR 601.2h, 118.3). Public match API only;
//! synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

const PAYER: &str = "test.payer";

/// A creature with "Pay 1 life: You gain 5 life unless you pay `cost`."
fn payer(cost: &Value) -> CardDefinitionDSL {
    let ability = json!({"kind":"ACTIVATED","abilityId":"go",
        "cost":[{"cost":"PAY_LIFE","amount":lit(1)}],
        "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":cost,
            "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(5)}]}]});
    card(PAYER, &["Creature"], &[], 2, json!([haste(), ability]))
}

/// Resolves the ability and pays with the defaults. Gives the candidates that were listed.
fn pay(g: &mut Game, id: ObjectId) -> Vec<Vec<ObjectId>> {
    g.begin(id);
    let mut listed = vec![];
    for _ in 0..20 {
        if g.at_main() {
            return listed;
        }
        let r = g.request();
        g.answer(match &r.payload {
            ChoicePayload::PayManaAndCosts { .. } => R::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                listed.push(candidates.clone());
                r.default_on_timeout.clone()
            }
            _ => scripted_answer(&r),
        });
    }
    panic!("stuck: {:?}", g.request());
}

/// REQ-DSL-007, REQ-CAST-001, CR 601.2h, 118.3 (#483): the source pays both items, in either order
/// and also inside a COMPOSITE. It is tapped before it is sacrificed.
#[test]
fn req_dsl_007_the_source_pays_separate_items_on_resolution() {
    let items = [sacrifice(&creatures(), 1), tap()];
    for order in orders(&items) {
        for cost in shapes(&json!(order)) {
            let mut g = Game::new(vec![payer(&cost)]);
            let id = g.spawn(PAYER);
            assert_eq!(pay(&mut g, id), Vec::<Vec<_>>::new(), "{cost}");
            assert_eq!(g.log, [("tap", id.get()), ("move", id.get())], "{cost}");
            assert_eq!((g.life(), g.count("graveyards", PAYER)), (19, 1), "{cost}");
        }
    }
}

/// REQ-DSL-007, CR 601.2h (#483): with another creature the default leaves the source alone,
/// whichever of them is older, and the source can be picked all the same.
#[test]
fn req_dsl_007_the_source_is_the_last_default_on_resolution() {
    let cost = json!([sacrifice(&creatures(), 1), tap()]);
    for older in [true, false] {
        for own in [false, true] {
            let mut g = Game::new(vec![payer(&cost)]);
            let first = older.then(|| g.spawn(SMALL));
            let id = g.spawn(PAYER);
            let other = first.unwrap_or_else(|| g.spawn(SMALL));
            g.begin(id);
            let mut picked = false;
            for _ in 0..20 {
                if g.at_main() {
                    break;
                }
                let r = g.request();
                g.answer(match &r.payload {
                    ChoicePayload::PayManaAndCosts { .. } => R::PayCosts {
                        auto_pay: true,
                        methods: vec![],
                        mana_abilities: vec![],
                    },
                    ChoicePayload::SelectObjectsFromZone { candidates } => {
                        let mut both = vec![id, other];
                        both.sort();
                        let mut listed = candidates.clone();
                        listed.sort();
                        assert_eq!(listed, both);
                        assert_eq!(r.default_on_timeout, pick(&[other]));
                        picked = true;
                        pick(&[if own { id } else { other }])
                    }
                    _ => scripted_answer(&r),
                });
            }
            assert!(picked && g.at_main(), "older: {older}, own: {own}");
            assert_eq!(g.life(), 19, "older: {older}, own: {own}: paid");
            assert_eq!(g.board(PAYER).len(), usize::from(!own));
            assert_eq!(g.board(SMALL).len(), usize::from(own));
            if !own {
                assert!(g.tapped(id));
            }
        }
    }
}
