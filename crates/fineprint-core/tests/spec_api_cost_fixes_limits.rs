// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The number of items of one cost is bounded at registration (issue #487; REQ-ING-008,
//! REQ-NFR-006, R12; CR 601.2h). Counted by questions and events, never by time. Public match API
//! only; synthetic cards only.

#[path = "spec_api_cost_assignment_support.rs"]
mod support;

use support::*;

/// The limit that registration states in its fault.
const LIMIT: usize = 64;

fn faults(cost: &Value) -> Vec<String> {
    let mut e = RulesEngine::new();
    let r = e.register_card_definitions(vec![source(cost)]);
    assert!(r.rejected.is_empty(), "{r:?}");
    let reports = e.get_card_support_report().into_iter();
    reports.flat_map(|r| r.faults).collect()
}
fn many(n: usize) -> Value {
    json!(vec![sacrifice(&artifacts(), 1); n])
}

/// REQ-ING-008, REQ-NFR-006 (#487): a cost of up to 64 items is accepted, one with more is refused
/// with a fault, however the items are nested and wherever the cost is.
#[test]
fn req_ing_008_costs_with_too_many_items_are_refused() {
    let half = LIMIT / 2;
    let nested = |a: usize, b: usize| json!([composite(&many(a)), composite(&many(b))]);
    for ok in [many(LIMIT), nested(half, half)] {
        assert_eq!(faults(&ok), Vec::<String>::new());
    }
    for bad in [
        many(LIMIT + 1),
        many(400),
        nested(half, half + 1),
        json!([composite(&many(LIMIT + 1))]),
    ] {
        let found = faults(&bad);
        assert!(
            found.iter().any(|f| f.contains("more than 64 items")),
            "{found:?}"
        );
    }
    // One item with a large count is one question.
    assert_eq!(
        faults(&json!([sacrifice(&artifacts(), 400)])),
        Vec::<String>::new()
    );
    // The cost of an instruction and of a keyword.
    let unless = json!({"kind":"ACTIVATED","abilityId":"go","cost":[tap()],
        "effect":[{"op":"UNLESS","payer":{"ref":"CONTROLLER"},"cost":many(LIMIT + 1),
            "body":[{"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},"amount":lit(1)}]}]});
    let kicker = json!({"kind":"KEYWORD","abilityId":"k","keyword":"FLASHBACK",
        "params":{"cost":many(LIMIT + 1)}});
    for ability in [unless, kicker] {
        let mut e = RulesEngine::new();
        e.register_card_definitions(vec![card(SOURCE, &["Sorcery"], &[], 0, json!([ability]))]);
        let found = e.get_card_support_report();
        let found: Vec<_> = found.into_iter().flat_map(|r| r.faults).collect();
        assert!(
            found.iter().any(|f| f.contains("more than 64 items")),
            "{found:?}"
        );
    }
}

/// REQ-CAST-001, REQ-NFR-006, CR 601.2h (#487): the offer, the questions and the payment agree, and
/// a cost with n picks asks at most n questions and moves n objects.
#[test]
fn req_nfr_006_separate_picks_ask_one_question_each() {
    for n in [4, 8, 16] {
        let (mut g, id, _) = Game::board_of(&many(n), &[], &vec![RELIC; n - 1]);
        assert!(!g.offered(id, "go"), "{n}: one artifact too few");
        g.spawn(RELIC);
        g.spawn(RELIC);
        g.begin(id);
        let mut asked = 0;
        for _ in 0..4 * n {
            if g.at_main() {
                break;
            }
            asked += usize::from(matches!(
                g.request().payload,
                ChoicePayload::SelectObjectsFromZone { .. }
            ));
            g.nudge();
        }
        assert!(g.at_main(), "{n}");
        assert!(asked <= n, "{n}: {asked} questions");
        let moved = g.log.iter().filter(|(what, _)| *what == "move").count();
        assert_eq!((moved, g.life()), (n, 21), "{n}");
        assert_eq!(g.board(RELIC).len(), 1, "{n}");
    }
}
