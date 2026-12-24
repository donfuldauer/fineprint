// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The later cast of a warped card from exile pays the mana cost or an alternative cost that is
//! not tied to a zone (REQ-DSL-014, REQ-CAST-001, REQ-API-002; CR 118.9, 118.9a, 601.2b,
//! 702.185a, 702.185b). Synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const PROBE: &str = "test.probe";

fn cost(name: &str, mana_cost: &str) -> Value {
    keyword(
        &name.to_lowercase(),
        name,
        json!({"cost": [mana(mana_cost)]}),
    )
}
/// A creature with mana cost {4}, flash and these keywords. Flash lets a test tell "not allowed
/// yet" from "not the time for a creature spell".
fn probe(keywords: &[Value]) -> CardDefinitionDSL {
    let mut all = vec![keyword("flash", "FLASH", Value::Null)];
    all.extend_from_slice(keywords);
    card(PROBE, "Creature", &[], "{4}", json!(all))
}
/// The offered ways to cast `object`, ascending. The label of the cast for the mana cost under the
/// warp permission is not specified ("NORMAL", or "WARPED" as that permission is called), so
/// both read "NORMAL"; a second offer for the same cost would show twice.
fn ways(t: &Table, object: ObjectId) -> Vec<String> {
    let mut all: Vec<_> = modes(t, object)
        .into_iter()
        .map(|m| if m == "WARPED" { "NORMAL".into() } else { m })
        .collect();
    all.sort();
    all
}
/// Takes the cast `way` of [`ways`].
fn take(t: &mut Table, object: ObjectId, way: &str) {
    let own = way == "NORMAL" && modes(t, object).contains(&"WARPED".to_owned());
    cast(t, object, if own { "WARPED" } else { way });
}
/// The match with the probe cast from hand for its warp cost {1}, and on the battlefield.
fn warped(keywords: &[Value]) -> Table {
    let mut all = vec![cost("WARP", "{1}")];
    all.extend_from_slice(keywords);
    let mut t = game(vec![probe(&all)]);
    let it = in_hand(&mut t, PROBE);
    pool(&mut t, units(1, &[]));
    assert!(modes(&t, it).contains(&"WARP".to_owned()), "from hand");
    cast(&mut t, it, "WARP");
    complete(&mut t);
    assert_eq!(t.count("battlefield", PROBE), 1);
    t
}
/// The warped card in exile, with `available` mana, in player 1's next main phase.
fn later(keywords: &[Value], available: usize) -> (Table, ObjectId) {
    let mut t = warped(keywords);
    until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    let it = found(&t, "exile", PROBE);
    pool(&mut t, units(available, &[]));
    (t, it)
}

/// REQ-DSL-014, REQ-CAST-001, CR 118.9, 702.185a: the mana cost and every zone-free alternative
/// cost are offered, each only if it can be paid; warp is not offered from exile.
#[test]
fn req_dsl_014_warped_card_offers_its_zone_free_alternative_costs() {
    let evoke = cost("EVOKE", "{2}");
    let morph = keyword("morph", "MORPH", json!({"cost": mana("{1}")}));
    for (keywords, available, expected) in [
        (vec![], 4, vec!["NORMAL"]),
        (vec![], 3, vec![]),
        (vec![evoke.clone()], 4, vec!["EVOKE", "NORMAL"]),
        (vec![evoke.clone()], 2, vec!["EVOKE"]),
        (vec![evoke.clone()], 1, vec![]),
        // A face-down spell costs {3} (CR 702.37c).
        (vec![morph.clone()], 3, vec!["MORPH"]),
        (
            vec![evoke.clone(), morph.clone()],
            4,
            vec!["EVOKE", "MORPH", "NORMAL"],
        ),
        (vec![morph, evoke], 4, vec!["EVOKE", "MORPH", "NORMAL"]),
    ] {
        let (t, it) = later(&keywords, available);
        assert_eq!(ways(&t, it), expected, "{available} mana, {keywords:?}");
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 118.9, 702.185a: an alternative cost that is tied to a zone or
/// has a permission of its own is not added.
#[test]
fn req_dsl_014_warped_card_does_not_offer_zone_bound_costs() {
    for name in ["FLASHBACK", "MADNESS", "FORETELL", "PLOT"] {
        let (t, it) = later(&[cost(name, "{1}")], 4);
        assert_eq!(ways(&t, it), ["NORMAL"], "{name}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 118.9a, 601.2b: one spell has at most one alternative cost, and
/// the cost paid is the one chosen.
#[test]
fn req_cast_001_one_alternative_cost_per_warped_cast() {
    for (mode, paid, stays) in [("NORMAL", 4, true), ("EVOKE", 2, false)] {
        let (mut t, it) = later(&[cost("EVOKE", "{2}")], 7);
        take(&mut t, it, mode);
        for q in finish(&mut t) {
            if let ChoicePayload::ChooseCostsAndX {
                alternative_costs, ..
            } = q.payload
            {
                let expected: &[&str] = if stays { &[] } else { &["EVOKE"] };
                assert_eq!(alternative_costs, expected, "{mode}");
            }
        }
        settle(&mut t);
        assert_eq!(mana_left(&t), 7 - paid, "{mode}");
        assert_eq!(
            t.count("battlefield", PROBE),
            usize::from(stays),
            "{mode}: an evoked creature is sacrificed"
        );
        assert_eq!(t.count("exile", PROBE), 0, "{mode}");
        if stays {
            // It was not warped this time, so it stays (CR 702.185a).
            until(&mut t, 5, "PRECOMBAT_MAIN", None, P1);
            assert_eq!(t.count("battlefield", PROBE), 1);
        }
    }
}

/// REQ-DSL-014, REQ-CAST-001, CR 702.185a: nothing is offered before the turn has ended, though the
/// card has flash and there is mana; in the next turn it is.
#[test]
fn req_dsl_014_not_before_the_turn_ends() {
    let mut t = warped(&[cost("EVOKE", "{2}")]);
    let end = |t: &Table| t.view()["turnInfo"]["step"] == "END";
    for _ in 0..60 {
        if end(&t) && t.count("exile", PROBE) == 1 && has_priority(&t) && t.request().chooser == P1
        {
            break;
        }
        let q = t.request();
        submit(&mut t, scripted_answer(&q));
    }
    assert!(end(&t), "{}", t.view()["turnInfo"]);
    assert_eq!(t.view()["turnInfo"]["turnNumber"], 1);
    let it = found(&t, "exile", PROBE);
    pool(&mut t, units(4, &[]));
    assert!(ways(&t, it).is_empty(), "the same turn");

    until(&mut t, 2, "PRECOMBAT_MAIN", None, P1);
    pool(&mut t, units(4, &[]));
    assert_eq!(ways(&t, it), ["EVOKE", "NORMAL"], "the next turn");
}

/// The probe with `keywords`, put in exile by the special action of its keyword, in player 1's
/// next main phase with seven mana.
fn prepared(keywords: &[Value], units_first: usize) -> (Table, ObjectId) {
    let mut t = game(vec![probe(keywords)]);
    let it = in_hand(&mut t, PROBE);
    pool(&mut t, units(units_first, &[]));
    let special = actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::SpecialAction { object, .. } if *object == it))
        .unwrap_or_else(|| panic!("no special action: {:?}", actions(&t)));
    submit(&mut t, special);
    complete(&mut t);
    until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    let it = found(&t, "exile", PROBE);
    pool(&mut t, units(7, &[]));
    (t, it)
}

/// REQ-DSL-014, REQ-CAST-001, CR 118.9a, 702.143a, 702.170d: a permission that fixes its own cost is
/// unchanged: no mana cost and no other alternative cost is offered with it.
#[test]
fn req_dsl_014_permissions_with_a_fixed_cost_are_unchanged() {
    for (name, first) in [("PLOT", 1), ("FORETELL", 2)] {
        for with_warp in [false, true] {
            let mut keywords = vec![cost(name, "{1}"), cost("EVOKE", "{2}")];
            if with_warp {
                keywords.push(cost("WARP", "{1}"));
            }
            let (t, it) = prepared(&keywords, first);
            assert_eq!(ways(&t, it), [name], "warp: {with_warp}");
        }
    }
}
