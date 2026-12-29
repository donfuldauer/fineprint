// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Offers, default answers and payments that have to agree in a live match (issues #516, #512 and
//! #507; REQ-CAST-001, REQ-API-002; CR 601.2a, 601.2b, 601.2f, 601.2h, 702.48b, 702.119c, 107.4e).
//! Public match API only; synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::ChoicePayload;
use fineprint_core::mana::{ManaType, ManaUnit};
use fineprint_core::sandbox::{PermanentMutation, SandboxCommand};
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const SPELL: &str = "test.spell";
const FIVE: &str = "test.five";
const ROCK: &str = "test.rock";
const LAW: &str = "test.law";

/// "You gain 1 life" for `cost`.
fn spell(cost: &str, extra: Vec<Value>) -> CardDefinitionDSL {
    let mut abilities = vec![json!({"kind": "SPELL", "abilityId": "s", "script": [gain(1)]})];
    abilities.extend(extra);
    card(SPELL, "Sorcery", &[], cost, json!(abilities))
}
fn alternative(name: &str, cost: &str) -> Value {
    keyword("alt", name, json!({"cost": [mana(cost)]}))
}
fn life(t: &Table) -> i64 {
    t.view()["players"][0]["life"].as_i64().unwrap()
}
fn colored(kinds: &[ManaType]) -> Vec<ManaUnit> {
    let unit = |&kind| ManaUnit::new(kind, ObjectId::new(1));
    kinds.iter().map(unit).collect()
}

// ---------------------------------------------------------------------------------------------
// #516: the announced creature pays another item first.

fn creatures() -> Value {
    within("BATTLEFIELD", json!({"pred": "IS_CREATURE"}))
}
/// "As an additional cost to cast this spell, tap an untapped creature you control."
fn tapping() -> Value {
    fixed(
        "tapping",
        json!([{"type": "RULE", "kind": "ADDITIONAL_COST_REQUIRE", "keyword": "EXTRA",
            "optional": false,
            "cost": [{"cost": "TAP_OBJECTS", "selector": creatures(), "count": lit(1)}]}]),
    )
}
/// The spell in hand, `fives` untapped creatures with mana value 5 and `rocks` mana sources.
fn announced(def: CardDefinitionDSL, fives: usize, rocks: usize) -> (Table, ObjectId) {
    let mut t = game(vec![
        def,
        card(FIVE, "Creature", &[], "{5}", json!([])),
        rock(ROCK, "{C}"),
    ]);
    for _ in 0..fives {
        field(&mut t, FIVE);
    }
    for _ in 0..rocks {
        field(&mut t, ROCK);
    }
    let id = in_hand(&mut t, SPELL);
    (t, id)
}
fn announcing() -> Vec<(CardDefinitionDSL, &'static str, usize)> {
    let quality = json!({"quality": {"pred": "IS_CREATURE"}});
    vec![
        (
            spell("{9}", vec![alternative("EMERGE", "{5}"), tapping()]),
            "EMERGE",
            0,
        ),
        (
            spell("{9}", vec![alternative("EMERGE", "{6}"), tapping()]),
            "EMERGE",
            1,
        ),
        (
            spell("{5}", vec![keyword("off", "OFFERING", quality), tapping()]),
            "NORMAL",
            0,
        ),
    ]
}

/// REQ-CAST-001, CR 601.2h, 702.48b, 702.119c (#516): one creature is tapped and then sacrificed
/// for the same spell; a creature that is tapped already can't do both.
#[test]
fn req_cast_001_the_announced_creature_is_tapped_before_it_is_sacrificed() {
    for (def, mode, rocks) in announcing() {
        let (mut t, id) = announced(def.clone(), 1, rocks);
        assert_eq!(modes(&t, id), [mode], "{mode} with one creature");
        cast(&mut t, id, mode);
        // The sacrifice for offering is optional: announce it.
        if let ChoicePayload::ChooseCostsAndX {
            additional_costs, ..
        } = &t.request().payload
            && let Some(i) = additional_costs.iter().position(|c| c == "OFFERING")
        {
            let mut answer = t.request().default_on_timeout.clone();
            if let R::ConfigureCosts { additional, .. } = &mut answer {
                *additional = vec![i as u32];
            }
            submit(&mut t, answer);
        }
        complete(&mut t);
        assert_eq!(life(&t), 21, "{mode}: resolved");
        assert!(find(&t, "graveyards", FIVE).is_some(), "{mode}: sacrificed");
        assert!(find(&t, "battlefield", FIVE).is_none(), "{mode}");

        let (mut t, id) = announced(def, 1, rocks);
        let five = found(&t, "battlefield", FIVE);
        arrange(
            &mut t,
            SandboxCommand::MutatePermanent {
                object: five,
                mutations: vec![PermanentMutation::SetTapped(true)],
            },
        );
        assert!(!offered(&t, id), "{mode}: nothing to tap");
    }
}

/// REQ-CAST-001, CR 601.2h (#516): with a second creature the player still chooses which one is
/// tapped, and only one is sacrificed.
#[test]
fn req_cast_001_either_creature_is_tapped_for_an_announced_sacrifice() {
    for pick in 0..2 {
        let (def, mode, rocks) = announcing().remove(0);
        let (mut t, id) = announced(def, 2, rocks);
        cast(&mut t, id, mode);
        let mut asked = false;
        while !has_priority(&t) {
            let q = t.request();
            let answer = match &q.payload {
                ChoicePayload::SelectObjectsFromZone { candidates }
                    if q.reason.cr == "CR 601.2h" =>
                {
                    assert_eq!(candidates.len(), 2, "both creatures can be tapped");
                    asked = true;
                    R::SubmitObjectSelection {
                        objects: vec![candidates[pick]],
                    }
                }
                _ => reply(&q, true),
            };
            submit(&mut t, answer);
        }
        assert!(asked, "the player picks the creature to tap");
        settle(&mut t);
        assert_eq!(life(&t), 21);
        assert!(find(&t, "battlefield", FIVE).is_some(), "one is left");
        assert!(find(&t, "graveyards", FIVE).is_some(), "one is sacrificed");
    }
}

// ---------------------------------------------------------------------------------------------
// #512: the cost is determined with the spell on the stack.

/// A static ability of the spell that makes it cheaper by an amount.
fn reduced_by(amount: Value) -> Value {
    fixed(
        "less",
        json!([{"type": "RULE", "kind": "COST_REDUCTION", "genericAmount": amount}]),
    )
}
fn cards_in(zone: &str) -> Value {
    let own = json!({"zones": [zone], "pred": "OWNED_BY", "player": you()});
    json!({ "COUNT": own })
}
/// Casts `id` with the defaults and says whether it resolved.
fn resolves(t: &mut Table, id: ObjectId, mode: &str) -> bool {
    let before = life(t);
    cast(t, id, mode);
    complete(t);
    life(t) == before + 1
}

/// REQ-CAST-001, CR 601.2a, 601.2f (#512): a reduction for the cards in the graveyard doesn't count
/// the spell that is cast from there. What is offered can be paid with exactly that mana.
#[test]
fn req_cast_001_the_offer_does_not_count_the_spell_in_the_graveyard_it_leaves() {
    let def = || {
        spell(
            "{9}",
            vec![
                reduced_by(cards_in("GRAVEYARD")),
                alternative("FLASHBACK", "{3}"),
            ],
        )
    };
    // The other cards in the graveyard, the mana, and whether the cast is offered.
    for (others, mana, expected) in [
        (0, 2, false),
        (0, 3, true),
        (1, 1, false),
        (1, 2, true),
        (2, 0, false),
        (2, 1, true),
    ] {
        let mut t = game(vec![def()]);
        for _ in 0..others {
            put(&mut t, FILLER, ZoneId::Graveyard(P1), P1);
        }
        let id = put(&mut t, SPELL, ZoneId::Graveyard(P1), P1);
        pool(&mut t, units(mana, &[]));
        assert_eq!(offered(&t, id), expected, "{others} others, {mana} mana");
        if expected {
            assert!(resolves(&mut t, id, "FLASHBACK"), "{others}, {mana}");
            assert_eq!(mana_left(&t), 0);
        }
    }
}

/// REQ-CAST-001, CR 601.2a, 601.2f (#512): the opposite direction. An increase for the cards in
/// the hand doesn't count the spell either, so a cast that can be paid is offered.
#[test]
fn req_cast_001_an_increase_does_not_count_the_spell_in_the_hand_it_leaves() {
    let more = fixed(
        "more",
        json!([{"type": "RULE", "kind": "COST_INCREASE", "genericAmount": cards_in("HAND")}]),
    );
    // One other card is in hand, so the total is {2}.
    for (mana, expected) in [(1, false), (2, true)] {
        let mut t = game(vec![spell("{1}", vec![more.clone()])]);
        let id = in_hand(&mut t, SPELL);
        pool(&mut t, units(mana, &[]));
        assert_eq!(offered(&t, id), expected, "{mana} mana");
        if expected {
            assert!(resolves(&mut t, id, "NORMAL"));
        }
    }
}

/// REQ-CAST-001, CR 601.2a, 601.2f (#512): the same for a condition of another permanent's cost
/// change, on both sides of its limit and for a tax as well as for a reduction.
#[test]
fn req_cast_001_a_conditional_cost_change_sees_the_spell_on_the_stack() {
    let law = |kind: &str, cmp: &str, limit: i64| {
        let mut a = fixed(
            "law",
            json!([{"type": "RULE", "kind": kind, "genericAmount": lit(1),
                "objects": {"zones": ["STACK"]}}]),
        );
        a["condition"] = json!({"pred": "COMPARE", "cmp": cmp, "lhs": cards_in("HAND"),
            "rhs": lit(limit)});
        card(LAW, "Enchantment", &[], "{9}", json!([a]))
    };
    // The hand has the spell and one other card: 2 cards before the cast, 1 when the cost is
    // determined. The printed cost is {2}.
    for (kind, cmp, limit, total) in [
        ("COST_REDUCTION", "GE", 2, 2),
        ("COST_REDUCTION", "GE", 1, 1),
        ("COST_REDUCTION", "LE", 1, 1),
        ("COST_INCREASE", "GE", 2, 2),
        ("COST_INCREASE", "GE", 1, 3),
        ("COST_INCREASE", "LE", 1, 3),
    ] {
        for mana in [total - 1, total] {
            let mut t = game(vec![spell("{2}", vec![]), law(kind, cmp, limit)]);
            field(&mut t, LAW);
            let id = in_hand(&mut t, SPELL);
            pool(&mut t, units(mana, &[]));
            let what = format!("{kind} {cmp} {limit} with {mana}");
            assert_eq!(offered(&t, id), mana == total, "{what}");
            if mana == total {
                assert!(resolves(&mut t, id, "NORMAL"), "{what}");
                assert_eq!(mana_left(&t), 0, "{what}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// #507: the default answer names symbol options that can be paid.

/// REQ-CAST-001, CR 601.2b, 107.4e (#507): taking every default casts a spell of which only some
/// options can be paid, for the mana cost and for an alternative cost.
#[test]
fn req_cast_001_the_default_symbol_options_can_be_paid() {
    use ManaType::{Blue, Green, White};
    let rows = [
        ("{W/U}", vec![Blue], vec![1]),
        ("{W/U}", vec![White], vec![0]),
        ("{2/G}", vec![Green], vec![1]),
        ("{W/U}{W/U}", vec![White, Blue], vec![0, 1]),
        ("{W/U}{U/B}", vec![Blue, Blue], vec![1, 0]),
    ];
    for (cost, mana, wanted) in rows {
        for flashback in [false, true] {
            let what = format!("{cost} with {mana:?}, flashback {flashback}");
            let (def, zone, mode) = if flashback {
                let extra = vec![alternative("FLASHBACK", cost)];
                (spell("{9}", extra), ZoneId::Graveyard(P1), "FLASHBACK")
            } else {
                (spell(cost, vec![]), ZoneId::Hand(P1), "NORMAL")
            };
            let mut t = game(vec![def]);
            let id = put(&mut t, SPELL, zone, P1);
            pool(&mut t, colored(&mana));
            cast(&mut t, id, mode);
            let mut named = None;
            while !has_priority(&t) {
                let q = t.request();
                if let ChoicePayload::ChooseCostsAndX { symbol_slots, .. } = &q.payload
                    && !symbol_slots.is_empty()
                    && let R::ConfigureCosts { symbol_options, .. } = &q.default_on_timeout
                {
                    named = Some((symbol_slots.clone(), symbol_options.clone()));
                }
                // Exactly the default, as after a timeout.
                submit(&mut t, q.default_on_timeout.clone());
            }
            let (slots, options) = named.unwrap_or_else(|| panic!("{what}: not asked"));
            assert_eq!(options.len(), slots.len(), "{what}");
            let mut sorted = [options.clone(), wanted.clone()];
            if cost == "{W/U}{W/U}" {
                // Either symbol may get the blue mana.
                sorted.iter_mut().for_each(|o| o.sort_unstable());
            }
            assert_eq!(sorted[0], sorted[1], "{what}: {slots:?}");
            settle(&mut t);
            assert_eq!(life(&t), 21, "{what}: resolved");
            assert_eq!(mana_left(&t), 0, "{what}");
        }
    }
}
