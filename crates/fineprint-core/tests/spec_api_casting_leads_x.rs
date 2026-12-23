// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spells and activated abilities whose target selector depends on X (REQ-CAST-001, REQ-API-002;
//! CR 107.3a, 107.3b, 107.3k, 601.2b, 601.2c, 602.2b, 608.2b, 734.1). Synthetic cards only.

#[path = "spec_api_casting_leads_support.rs"]
mod support;

use fineprint_base::ids::ObjectId;
use fineprint_core::choice::{ChoicePayload, ChoiceTarget};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::{Value, json};
use support::*;

const SPELL: &str = "test.spell";
const DEVICE: &str = "test.device";

/// A creature on the battlefield whose power compares `cmp` with X.
fn sized(cmp: &str) -> Value {
    within(
        "BATTLEFIELD",
        both(&[json!({"pred": "IS_CREATURE"}), power(cmp, json!("X"))]),
    )
}
/// A sorcery: "Destroy target creature with power X or less. You gain 5 life."
fn spell(cost: &str, extra: &[Value]) -> CardDefinitionDSL {
    let mut all = vec![json!({"kind": "SPELL", "abilityId": "run",
        "targets": [target(0, sized("LE"))], "effect": destroy_and_gain()})];
    all.extend_from_slice(extra);
    card(SPELL, "Sorcery", &[], cost, json!(all))
}
/// An artifact with the same effect as an ability "`{X}`, {T}: ...".
fn device() -> CardDefinitionDSL {
    let mut go = activated("go", json!([mana("{X}"), tap()]), destroy_and_gain());
    go["targets"] = json!([target(0, sized("LE"))]);
    card(DEVICE, "Artifact", &[], "{0}", json!([go]))
}
/// Creatures of power 0 to 4, the spell and the device.
fn cards() -> Vec<CardDefinitionDSL> {
    let mut all: Vec<_> = (0..5)
        .map(|n| creature(&format!("test.power_{n}"), n))
        .collect();
    all.extend([
        spell("{X}", &[]),
        device(),
        rock("test.rock_two", "{C}{C}"),
        rock("test.rock_three", "{C}{C}{C}"),
        console(&[(
            "grow",
            json!([change(
                "7c",
                of_type("Creature"),
                json!({"op": "MODIFY_PT", "power": 1, "toughness": 1})
            )]),
        )]),
    ]);
    all
}
/// The spell in hand (true) or the device on the battlefield, and whether it is offered.
fn source(t: &mut Table, is_spell: bool) -> ObjectId {
    if is_spell {
        in_hand(t, SPELL)
    } else {
        field(t, DEVICE)
    }
}
fn begin(t: &mut Table, object: ObjectId, is_spell: bool) {
    if is_spell {
        cast(t, object, "NORMAL");
    } else {
        activate(t, object, "go");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 107.3a, 601.2b, 601.2c, 602.2b: offered when some X that has a
/// legal target is payable; the announced X decides the targets, and the target is destroyed.
#[test]
fn req_cast_001_offered_when_some_x_works() {
    for is_spell in [true, false] {
        let mut t = game(cards());
        let two = field(&mut t, "test.power_2");
        let three = field(&mut t, "test.power_3");
        field(&mut t, "test.power_4");
        field(&mut t, "test.rock_three");
        let it = source(&mut t, is_spell);
        assert!(offered(&t, it), "spell: {is_spell}");
        begin(&mut t, it, is_spell);
        assert_eq!(x_range(&t), Some((0, 3)));
        choose_x(&mut t, 3);
        assert_eq!(
            legal_targets(&t),
            [vec![ChoiceTarget::Object(two), ChoiceTarget::Object(three)]],
            "power 3 or less"
        );
        choose_targets(&mut t, &[three]);
        complete(&mut t);
        assert_eq!(t.life(1), 25, "spell: {is_spell}");
        assert_eq!(t.count("graveyards", "test.power_3"), 1);
        assert_eq!(t.count("battlefield", "test.power_2"), 1);
        assert_eq!(t.count("battlefield", "test.power_4"), 1);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2c, 601.2h: not offered while every X that has a
/// legal target is unpayable; the exact boundary is offered.
#[test]
fn req_cast_001_not_offered_when_the_needed_x_is_unpayable() {
    for is_spell in [true, false] {
        let mut t = game(cards());
        field(&mut t, "test.power_3");
        let it = source(&mut t, is_spell);
        assert!(!offered(&t, it), "no mana, spell: {is_spell}");
        field(&mut t, "test.rock_two");
        assert!(!offered(&t, it), "two mana, spell: {is_spell}");
        pool(&mut t, units(1, &[]));
        assert!(offered(&t, it), "three mana, spell: {is_spell}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2c: not offered when no X in the range has a legal target,
/// however much mana there is; X = 0 alone is enough for a creature with power 0.
#[test]
fn req_cast_001_not_offered_without_any_legal_target() {
    for is_spell in [true, false] {
        let mut t = game(cards());
        field(&mut t, "test.rock_three");
        let it = source(&mut t, is_spell);
        assert!(!offered(&t, it), "no creature, spell: {is_spell}");
        field(&mut t, "test.power_4");
        assert!(!offered(&t, it), "power 4, X up to 3, spell: {is_spell}");

        let mut t = game(cards());
        field(&mut t, "test.power_0");
        let it = source(&mut t, is_spell);
        assert!(offered(&t, it), "power 0 and no mana, spell: {is_spell}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2c: one X has to serve every required target slot.
#[test]
fn req_cast_001_one_x_serves_every_target_slot() {
    let mine = json!({"pred": "CONTROLLED_BY", "player": you()});
    let theirs = json!({"op": "NOT", "condition": mine});
    let slot = |cmp: &str, side: &Value| {
        within(
            "BATTLEFIELD",
            both(&[
                json!({"pred": "IS_CREATURE"}),
                side.clone(),
                power(cmp, json!("X")),
            ]),
        )
    };
    // "Target creature you control with power X or less and target creature you don't control
    // with power X or greater."
    let pair = card(
        "test.pair",
        "Sorcery",
        &[],
        "{X}",
        json!([{"kind": "SPELL", "abilityId": "run", "effect": [gain(5)],
            "targets": [target(0, slot("LE", &mine)), target(1, slot("GE", &theirs))]}]),
    );
    for (own, other, works) in [(2, 2, true), (1, 3, true), (3, 1, false)] {
        let mut all = cards();
        all.push(pair.clone());
        let mut t = game(all);
        pool(&mut t, units(4, &[]));
        field(&mut t, &format!("test.power_{own}"));
        put(
            &mut t,
            &format!("test.power_{other}"),
            fineprint_core::zones::ZoneId::Battlefield,
            P2,
        );
        let it = in_hand(&mut t, "test.pair");
        assert_eq!(offered(&t, it), works, "powers {own} and {other}");
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2b, 601.2c: a range that exceeds the probing budget of 4096
/// is offered; a high X then really works.
#[test]
fn req_cast_001_range_over_the_budget_is_offered() {
    let mut all = cards();
    all.push(creature("test.giant", 4100));
    let mut t = game(all);
    let it = in_hand(&mut t, SPELL);
    let giant = field(&mut t, "test.giant");
    pool(&mut t, units(4120, &[]));
    assert!(offered(&t, it), "the first X that works is over the budget");
    cast(&mut t, it, "NORMAL");
    assert_eq!(x_range(&t), Some((0, 4120)));
    choose_x(&mut t, 4100);
    if !has_priority(&t) && matches!(t.request().payload, ChoicePayload::ChooseTargets { .. }) {
        choose_targets(&mut t, &[giant]);
    }
    complete(&mut t);
    assert_eq!(t.count("graveyards", "test.giant"), 1);

    // Nothing is proved about X over the budget, so the action is offered then too.
    let mut t = game(cards());
    let it = in_hand(&mut t, SPELL);
    pool(&mut t, units(4120, &[]));
    assert!(offered(&t, it), "the budget ends before the range");
    // Control: inside the budget the answer is exact.
    pool(&mut t, units(100, &[]));
    assert!(!offered(&t, it));
}

/// The state a reversed action has to restore: everything player 1 can see, but not the counters
/// of accepted answers.
fn position(t: &Table) -> Value {
    let v = t.view();
    json!([v["zones"], v["players"], v["turnInfo"]])
}

/// REQ-CAST-001, REQ-API-002, CR 601.2c, 601.2e, 602.2, 734.1, 734.2: choosing an X without a
/// legal target reverses the whole action: the card is back in hand, no mana is spent and nothing
/// is tapped. The player keeps priority and may take the action again.
#[test]
fn req_cast_001_x_without_a_target_reverses_the_action() {
    for is_spell in [true, false] {
        let mut t = game(cards());
        let three = field(&mut t, "test.power_3");
        field(&mut t, "test.rock_two");
        let it = source(&mut t, is_spell);
        pool(&mut t, units(2, &[]));
        let before = position(&t);
        for x in [0, 1, 2] {
            assert!(offered(&t, it), "spell: {is_spell}, X = {x}");
            begin(&mut t, it, is_spell);
            choose_x(&mut t, x);
            assert!(has_priority(&t), "X = {x}: {:?}", t.request());
            assert_eq!(t.request().chooser, P1);
            assert_eq!(position(&t), before, "spell: {is_spell}, X = {x}");
            assert_eq!(mana_left(&t), 2);
        }
        // The action may be redone in a legal way (CR 734.2).
        begin(&mut t, it, is_spell);
        choose_x(&mut t, 3);
        choose_targets(&mut t, &[three]);
        complete(&mut t);
        assert_eq!(t.count("graveyards", "test.power_3"), 1);
        assert_eq!(t.life(1), 25);
    }
}

/// REQ-CAST-001, CR 608.2b: the target is checked again on resolution against the announced X.
/// One that grew past X is illegal, so nothing of the spell or ability happens; one that grew up
/// to X is still legal.
#[test]
fn req_cast_001_resolution_rechecks_against_the_announced_x() {
    for is_spell in [true, false] {
        for (x, legal) in [(2, false), (3, true)] {
            let mut t = game(cards());
            let two = field(&mut t, "test.power_2");
            let c = field(&mut t, CONSOLE);
            let it = source(&mut t, is_spell);
            pool(&mut t, units(4, &[]));
            assert!(offered(&t, it), "spell: {is_spell}");
            begin(&mut t, it, is_spell);
            choose_x(&mut t, x);
            choose_targets(&mut t, &[two]);
            finish(&mut t);
            assert_eq!(stack(&t), 1);
            respond_with(&mut t, c, "grow");
            let power = &t.objects("battlefield", "test.power_2")[0];
            assert_eq!(power["evaluatedCharacteristics"]["power"], 3);
            settle(&mut t);
            let what = format!("spell: {is_spell}, X = {x}");
            // The console costs 1 life.
            assert_eq!(t.life(1), if legal { 24 } else { 19 }, "{what}");
            let left = usize::from(!legal);
            assert_eq!(t.count("battlefield", "test.power_2"), left, "{what}");
        }
    }
}

/// The spell with `mana_cost` in player 1's graveyard, with flashback {cost}, five mana and a
/// creature with this power.
fn from_graveyard(flashback: &str, strength: i32) -> (Table, ObjectId) {
    let mut all = cards();
    all.retain(|c| c.card_def_id != SPELL);
    let back = keyword("fb", "FLASHBACK", json!({"cost": [mana(flashback)]}));
    all.push(spell("{X}", &[back]));
    let mut t = game(all);
    field(&mut t, &format!("test.power_{strength}"));
    pool(&mut t, units(5, &[]));
    let it = put(
        &mut t,
        SPELL,
        fineprint_core::zones::ZoneId::Graveyard(P1),
        P1,
    );
    (t, it)
}

/// REQ-CAST-001, REQ-API-002, CR 107.3b, 118.9: with an alternative cost that has no X, X is 0, so
/// the cast is offered only if 0 gives a legal target; with one that includes X, X is announced.
#[test]
fn req_cast_001_x_is_zero_with_an_alternative_cost_without_x() {
    let (t, it) = from_graveyard("{1}", 1);
    assert!(!offered(&t, it), "X = 0 has no target");
    let (mut t, it) = from_graveyard("{1}", 0);
    assert_eq!(modes(&t, it), ["FLASHBACK"], "X = 0 has a target");
    cast(&mut t, it, "FLASHBACK");
    while !has_priority(&t) {
        if let ChoicePayload::ChooseCostsAndX { x_range, .. } = t.request().payload {
            assert!(matches!(x_range, None | Some((0, 0))), "{x_range:?}");
        }
        let q = t.request();
        submit(&mut t, reply(&q, true));
    }
    settle(&mut t);
    assert_eq!(t.life(1), 25);
    assert_eq!(mana_left(&t), 4, "only {{1}} was paid");

    let (mut t, it) = from_graveyard("{X}", 3);
    assert_eq!(modes(&t, it), ["FLASHBACK"], "X = 3 has a target");
    cast(&mut t, it, "FLASHBACK");
    choose_x(&mut t, 3);
    complete(&mut t);
    assert_eq!(t.life(1), 25);
}

/// The spell, plotted for {0} in turn 1, in player 1's next main phase, with three mana and a
/// creature with this power.
fn plotted(strength: i32) -> (Table, ObjectId) {
    let mut all = cards();
    all.retain(|c| c.card_def_id != SPELL);
    let plot = keyword("plot", "PLOT", json!({"cost": [mana("{0}")]}));
    all.push(spell("{X}", &[plot]));
    let mut t = game(all);
    field(&mut t, "test.rock_three");
    field(&mut t, &format!("test.power_{strength}"));
    let it = in_hand(&mut t, SPELL);
    let plot = actions(&t)
        .into_iter()
        .find(|a| matches!(a, R::SpecialAction { object, .. } if *object == it))
        .unwrap_or_else(|| panic!("no plot action: {:?}", actions(&t)));
    submit(&mut t, plot);
    complete(&mut t);
    let it = found(&t, "exile", SPELL);
    until(&mut t, 3, "PRECOMBAT_MAIN", None, P1);
    (t, it)
}

/// REQ-CAST-001, REQ-API-002, CR 107.3b, 702.170d: cast without paying its mana cost, X can only
/// be 0, whatever mana there is: not offered when 0 gives no legal target.
#[test]
fn req_cast_001_x_is_zero_without_paying_the_mana_cost() {
    let (t, it) = plotted(1);
    assert!(!offered(&t, it), "X = 0 has no target");
    let (mut t, it) = plotted(0);
    assert_eq!(modes(&t, it), ["PLOT"], "X = 0 has a target");
    cast(&mut t, it, "PLOT");
    for q in finish(&mut t) {
        if let ChoicePayload::ChooseCostsAndX { x_range, .. } = q.payload {
            assert!(matches!(x_range, None | Some((0, 0))), "{x_range:?}");
        }
    }
    settle(&mut t);
    assert_eq!(t.life(1), 25);
    assert_eq!(t.count("graveyards", "test.power_0"), 1);
}

/// REQ-CAST-001, REQ-API-002, CR 107.3b, 118.9d: an effect that only reduces the cost, even to
/// zero, leaves X free.
#[test]
fn req_cast_001_a_cost_reduction_leaves_x_free() {
    let cheap = json!({"type": "RULE", "kind": "COST_REDUCTION",
        "objects": {"zones": ["STACK"], "pred": "HAS_CARD_TYPE", "value": {"name": "Sorcery"}},
        "cost": [mana("{3}")]});
    let mut all = cards();
    all.push(card(
        "test.discount",
        "Enchantment",
        &[],
        "{0}",
        json!([fixed("less", json!([cheap]))]),
    ));
    let mut t = game(all);
    let three = field(&mut t, "test.power_3");
    let it = in_hand(&mut t, SPELL);
    assert!(!offered(&t, it), "no mana");
    field(&mut t, "test.discount");
    assert!(offered(&t, it), "X = 3 costs nothing");
    cast(&mut t, it, "NORMAL");
    choose_x(&mut t, 3);
    choose_targets(&mut t, &[three]);
    complete(&mut t);
    assert_eq!(t.life(1), 25);
}

/// REQ-CAST-001, REQ-API-002: control. A target selector without X is offered as before, for a
/// spell with {X} and for one without a range of X.
#[test]
fn req_cast_001_selectors_without_x_are_unchanged() {
    for cost in ["{X}", "{2}"] {
        let selector = within(
            "BATTLEFIELD",
            both(&[json!({"pred": "IS_CREATURE"}), power("LE", lit(2))]),
        );
        let plain = card(
            "test.plain",
            "Sorcery",
            &[],
            cost,
            json!([{"kind": "SPELL", "abilityId": "run", "targets": [target(0, selector)],
                "effect": destroy_and_gain()}]),
        );
        let mut all = cards();
        all.push(plain);
        let mut t = game(all);
        let it = in_hand(&mut t, "test.plain");
        pool(&mut t, units(2, &[]));
        field(&mut t, "test.power_3");
        assert!(!offered(&t, it), "{cost}: power 3");
        field(&mut t, "test.power_2");
        assert!(offered(&t, it), "{cost}: power 2");
    }
}

/// REQ-CAST-001, REQ-API-002: over random boards, the offer agrees with an independent count, and
/// every offered action is accepted.
#[test]
fn req_cast_001_offers_agree_with_an_oracle() {
    let mut rng = 0x383_u64;
    let mut next = |n: u64| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng % n
    };
    let mut seen = [0; 2];
    for round in 0..24 {
        let mut t = game(cards());
        let is_spell = next(2) == 0;
        let it = source(&mut t, is_spell);
        let powers: Vec<u64> = (0..next(3)).map(|_| next(5)).collect();
        for p in &powers {
            field(&mut t, &format!("test.power_{p}"));
        }
        let budget = next(5);
        pool(&mut t, units(usize::try_from(budget).unwrap(), &[]));
        let expected = powers.iter().any(|p| *p <= budget);
        seen[usize::from(expected)] += 1;
        assert_eq!(
            offered(&t, it),
            expected,
            "round {round}: spell {is_spell}, powers {powers:?}, mana {budget}"
        );
        if expected {
            begin(&mut t, it, is_spell);
            choose_x(&mut t, budget);
            complete(&mut t);
            assert_eq!(t.life(1), 25, "round {round}");
        }
    }
    assert!(seen[0] > 3 && seen[1] > 3, "{seen:?}");
}
