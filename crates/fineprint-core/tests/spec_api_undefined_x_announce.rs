// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! An X that no cost has but that targets, modes or a division need: it is announced with the
//! spell or activated ability, and the same value is used on resolution (REQ-CAST-001,
//! REQ-CAST-002, REQ-API-002; CR 107.3f, 107.3i, 601.2b-d, 602.2b, 608.2b). Black-box, issue
//! #394. Synthetic cards only.

#[path = "spec_api_undefined_x_support.rs"]
mod support;

use support::*;

/// "Destroy target creature whose power is `cmp` X. You gain X life", as a sorcery for {1} or as
/// an ability for 1 life.
fn cards(cmp: &str) -> Vec<CardDefinitionDSL> {
    let mut go = activated(
        "go",
        json!([{"cost": "PAY_LIFE", "amount": lit(1)}]),
        json!([destroy_target(), gain_x()]),
    );
    go["targets"] = json!([target(0, sized(cmp))]);
    let grow = change(
        "7c",
        of_type("Creature"),
        json!({"op": "MODIFY_PT", "power": 1, "toughness": 1}),
    );
    let mut all = creatures();
    all.extend([
        aimed("{1}", cmp, json!([destroy_target(), gain_x()])),
        card(DEVICE, "Artifact", &[], "{0}", json!([go])),
        console(&[("grow", json!([grow]))]),
    ]);
    all
}
/// The spell in hand, payable, or the device; and the life left once its cost is paid.
fn source(t: &mut Table, is_spell: bool) -> (ObjectId, i64) {
    if is_spell {
        pool(t, units(1, &[]));
        (in_hand(t, SPELL), 20)
    } else {
        (field(t, DEVICE), 19)
    }
}
fn begin(t: &mut Table, it: ObjectId, is_spell: bool) {
    if is_spell {
        cast(t, it, "NORMAL");
    } else {
        activate(t, it, "go");
    }
}
/// The offered range, which is finite, not empty and contains `wanted`.
fn range_with(t: &Table, wanted: u64) -> (u64, u64) {
    let (lo, hi) = x_range(t).expect("X is asked on announcement");
    assert!(lo <= wanted && wanted <= hi, "{wanted} in {lo}..={hi}");
    assert!(i64::try_from(hi).is_ok());
    (lo, hi)
}

/// REQ-CAST-001, REQ-CAST-002, CR 107.3f, 107.3i, 601.2b, 601.2c, 602.2b: X is announced, decides
/// the legal targets and has the same value on resolution, where nobody is asked again.
#[test]
fn req_cast_001_target_filter_announces_x() {
    for is_spell in [true, false] {
        for (cmp, x, legal) in [
            ("LE", 2, vec![0, 2]),
            ("LE", 0, vec![0]),
            ("EQ", 3, vec![3]),
            ("GE", 1, vec![2, 3]),
        ] {
            let mut t = game(cards(cmp));
            let board: Vec<_> = [0, 2, 3]
                .map(|n| (n, field(&mut t, &format!("test.power_{n}"))))
                .into();
            let (it, life) = source(&mut t, is_spell);
            let what = format!("spell: {is_spell}, {cmp} {x}");
            assert!(offered(&t, it), "{what}");
            begin(&mut t, it, is_spell);
            assert_eq!(t.request().chooser, P1);
            range_with(&t, x);
            choose_x(&mut t, x);
            let expected: Vec<_> = board
                .iter()
                .filter(|(n, _)| legal.contains(n))
                .map(|(_, o)| ChoiceTarget::Object(*o))
                .collect();
            let slots = legal_targets(&t);
            assert_eq!(slots.len(), 1);
            assert_eq!(slots[0], expected, "{what}");
            let ChoiceTarget::Object(victim) = *expected.last().unwrap() else {
                panic!("{expected:?}")
            };
            choose_targets(&mut t, &[victim]);
            resolve(&mut t, &[]);
            assert_eq!(t.life(1), life + i64::try_from(x).unwrap(), "{what}");
            let last = legal.last().unwrap();
            assert_eq!(t.count("graveyards", &format!("test.power_{last}")), 1);
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2c, 601.2e, 107.3f: with a legal target for some X the action
/// is offered; an X without one reverses it, and it can be taken again.
#[test]
fn req_cast_001_x_without_a_target_reverses_the_action() {
    for is_spell in [true, false] {
        let mut t = game(cards("EQ"));
        field(&mut t, "test.power_3");
        let (it, life) = source(&mut t, is_spell);
        for x in [0, 1, 4] {
            assert!(offered(&t, it), "spell: {is_spell}");
            begin(&mut t, it, is_spell);
            let (lo, hi) = range_with(&t, 3);
            if !(lo..=hi).contains(&x) {
                // A range without this value: 3 is chosen below.
                break;
            }
            choose_x(&mut t, x);
            assert!(has_priority(&t), "{:?}", t.request());
            assert_eq!((t.request().chooser, stack(&t)), (P1, 0));
            assert_eq!(t.life(1), 20, "nothing is paid");
        }
        if has_priority(&t) {
            begin(&mut t, it, is_spell);
        }
        choose_x(&mut t, 3);
        resolve(&mut t, &[]);
        assert_eq!(t.life(1), life + 3);
        assert_eq!(t.count("graveyards", "test.power_3"), 1);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2c, 601.2e: without any creature no X has a legal target. If
/// the action is offered at all, taking it is reversed; either way the match goes on.
#[test]
fn req_cast_001_no_target_for_any_x_never_strands_the_match() {
    for is_spell in [true, false] {
        for cmp in ["LE", "EQ", "GE"] {
            let mut t = game(cards(cmp));
            let (it, _) = source(&mut t, is_spell);
            if offered(&t, it) {
                begin(&mut t, it, is_spell);
                let q = t.request();
                submit(&mut t, reply(&q, true));
                assert!(has_priority(&t), "{:?}", t.request());
            }
            assert_eq!((stack(&t), t.life(1)), (0, 20), "{cmp}");
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-001, REQ-CAST-002, CR 608.2b: the target is checked again with the announced X. One
/// that grew past X is illegal and nothing happens; one that grew up to X is still legal.
#[test]
fn req_cast_002_resolution_rechecks_with_the_announced_x() {
    for is_spell in [true, false] {
        for (x, legal) in [(2, false), (3, true)] {
            let mut t = game(cards("LE"));
            let two = field(&mut t, "test.power_2");
            let c = field(&mut t, CONSOLE);
            let (it, life) = source(&mut t, is_spell);
            begin(&mut t, it, is_spell);
            choose_x(&mut t, x);
            choose_targets(&mut t, &[two]);
            finish(&mut t);
            respond_with(&mut t, c, "grow");
            resolve(&mut t, &[]);
            // The console costs 1 life.
            let gained = if legal { 3 } else { 0 };
            assert_eq!(t.life(1), life - 1 + gained, "spell: {is_spell}, X = {x}");
            let left = usize::from(!legal);
            assert_eq!(t.count("battlefield", "test.power_2"), left);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Modes.

/// "Choose one — destroy target creature with power X, you gain X life; or you gain X life and 100
/// life."
fn modal(is_spell: bool) -> CardDefinitionDSL {
    let modes = json!({"min": 1, "max": 1, "modes": [
        {"id": "kill", "targets": [target(0, sized("EQ"))], "effect": [destroy_target(), gain_x()]},
        {"id": "life", "effect": [gain_x(), gain(100)]}]});
    if is_spell {
        spell_of(
            SPELL,
            "Sorcery",
            "{1}",
            json!({"modes": modes, "effect": []}),
        )
    } else {
        let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
        let mut go = activated("go", cost, json!([]));
        go["modes"] = modes;
        card(DEVICE, "Artifact", &[], "{0}", json!([go]))
    }
}
/// Announces `mode` and `x` in whatever order they are asked, then resolves. X may be asked for
/// once, on announcement or on resolution; gives whether it was announced.
fn choose_and_resolve(t: &mut Table, mode: &str, x: u64) -> bool {
    let (mut announced, mut chosen) = (0, 0);
    for _ in 0..60 {
        let q = t.request();
        let answer = match &q.payload {
            ChoicePayload::PriorityAction { .. } if stack(t) == 0 => {
                assert_eq!(announced + chosen, 1, "X is chosen once");
                return announced == 1;
            }
            ChoicePayload::ChooseModes { labels, .. } => {
                // Only legal modes are listed.
                let index = labels.iter().position(|l| l == mode).expect("a legal mode");
                R::SelectModes {
                    modes: vec![u32::try_from(index).unwrap()],
                }
            }
            _ if announces_x(&q) => {
                announced += 1;
                choose_x(t, x);
                continue;
            }
            _ if number(&q).is_some() => {
                assert_eq!(q.chooser, P1, "{q:?}");
                chosen += 1;
                value(i64::try_from(x).unwrap())
            }
            ChoicePayload::PriorityAction { .. } => R::PassPriority,
            _ => reply(&q, true),
        };
        submit(t, answer);
    }
    panic!("the match does not go on: {:?}", t.request());
}

/// REQ-CAST-001, CR 601.2b, 601.2c, 602.2b, 107.3f, 107.3i: a mode whose target needs X has X
/// announced; one that only uses X in its effect can be chosen without any creature. X is asked
/// for once either way.
#[test]
fn req_cast_001_modes_that_need_x() {
    for is_spell in [true, false] {
        for creature in [true, false] {
            for mode in ["kill", "life"] {
                if mode == "kill" && !creature {
                    continue;
                }
                let mut all = creatures();
                all.push(modal(is_spell));
                let mut t = game(all);
                if creature {
                    field(&mut t, "test.power_3");
                }
                let (it, life) = source(&mut t, is_spell);
                assert!(offered(&t, it), "spell: {is_spell}, creature: {creature}");
                begin(&mut t, it, is_spell);
                let announced = choose_and_resolve(&mut t, mode, 3);
                assert!(announced || mode == "life", "the target needs X");
                let gained = if mode == "kill" { 3 } else { 103 };
                assert_eq!(t.life(1), life + gained, "mode {mode}, spell: {is_spell}");
                let dead = usize::from(mode == "kill");
                assert_eq!(t.count("graveyards", "test.power_3"), dead);
                goes_on(&mut t);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Division.

/// "X damage divided as you choose among one or two target players. You gain X life."
fn divided(is_spell: bool) -> CardDefinitionDSL {
    let targets = json!([{"slot": 0, "min": 1, "max": 2, "selector": {"pred": "IS_PLAYER"}}]);
    let effect = json!([{"op": "DEAL_DAMAGE", "source": itself(), "amount": "X", "divided": true,
        "recipients": {"ref": "TARGET", "slot": 0}}, gain_x()]);
    if is_spell {
        spell_of(
            SPELL,
            "Sorcery",
            "{1}",
            json!({"targets": targets, "effect": effect}),
        )
    } else {
        let cost = json!([{"cost": "PAY_LIFE", "amount": lit(1)}]);
        let mut go = activated("go", cost, effect);
        go["targets"] = targets;
        card(DEVICE, "Artifact", &[], "{0}", json!([go]))
    }
}

/// REQ-CAST-001, CR 601.2b, 601.2c, 601.2d, 602.2b, 107.3f, 107.3i: a divided X is announced; the
/// division totals X with at least 1 for each target, and later uses of X have the same value.
#[test]
fn req_cast_001_divided_x_is_announced() {
    let both_players = [ChoiceTarget::Player(P1), ChoiceTarget::Player(P2)];
    for is_spell in [true, false] {
        for (x, shares) in [(5, [2, 3]), (2, [1, 1])] {
            let mut t = game(vec![divided(is_spell)]);
            let (it, life) = source(&mut t, is_spell);
            begin(&mut t, it, is_spell);
            range_with(&t, x);
            choose_x(&mut t, x);
            legal_targets(&t);
            submit(
                &mut t,
                R::SelectTargets {
                    targets: vec![both_players.to_vec()],
                },
            );
            let mut asked = false;
            while !has_priority(&t) {
                let q = t.request();
                if let ChoicePayload::DivideValue { total, recipients } = &q.payload {
                    asked = true;
                    assert_eq!(*total, x);
                    assert!(recipients.iter().all(|(_, min)| *min == 1), "{q:?}");
                    let split = |a: u64, b: u64| R::SubmitDivision {
                        assignments: both_players.into_iter().zip([a, b]).collect(),
                    };
                    assert!(q.validate(&split(0, x)).is_err(), "at least 1 each");
                    assert!(q.validate(&split(x, x)).is_err(), "the total is X");
                    submit(&mut t, split(shares[0], shares[1]));
                } else {
                    submit(&mut t, reply(&q, true));
                }
            }
            assert!(asked || x == 2, "the division is announced");
            assert_eq!(stack(&t), 1);
            resolve(&mut t, &[]);
            let gained = i64::try_from(x - shares[0]).unwrap();
            assert_eq!(t.life(1), life + gained, "spell: {is_spell}, X = {x}");
            assert_eq!(t.life(2), 20 - i64::try_from(shares[1]).unwrap());
            goes_on(&mut t);
        }
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2d, 601.2e: an X smaller than the number of targets cannot be
/// divided, so the action is reversed (or two targets are refused); the match goes on.
#[test]
fn req_cast_001_x_too_small_to_divide() {
    for is_spell in [true, false] {
        let mut t = game(vec![divided(is_spell)]);
        let (it, _) = source(&mut t, is_spell);
        begin(&mut t, it, is_spell);
        range_with(&t, 1);
        choose_x(&mut t, 1);
        let q = t.request();
        let two = R::SelectTargets {
            targets: vec![vec![ChoiceTarget::Player(P1), ChoiceTarget::Player(P2)]],
        };
        let refused = respond(&mut t.engine, t.session, P1, q.request_id, two).is_err();
        if refused {
            assert_eq!(t.request(), q);
            submit(
                &mut t,
                R::SelectTargets {
                    targets: vec![vec![ChoiceTarget::Player(P2)]],
                },
            );
            resolve(&mut t, &[]);
            assert_eq!(t.life(2), 19);
        } else {
            assert!(has_priority(&t), "{:?}", t.request());
            assert_eq!((stack(&t), t.life(1), t.life(2)), (0, 20, 20));
            assert!(offered(&t, it), "it can be taken again");
        }
        goes_on(&mut t);
    }
}

/// REQ-CAST-001, REQ-API-002, CR 107.3f, 601.2c: the greatest X the engine has can be announced when
/// a target needs it: the action is offered and works.
#[test]
fn req_cast_001_the_greatest_x_that_a_target_needs_can_be_announced() {
    let strength = greatest_x();
    let x = u64::try_from(strength).unwrap();
    for is_spell in [true, false] {
        for cmp in ["EQ", "LE"] {
            let mut all = cards(cmp);
            all.push(creature("test.giant", strength));
            let mut t = game(all);
            let giant = field(&mut t, "test.giant");
            let (it, life) = source(&mut t, is_spell);
            assert!(offered(&t, it), "spell: {is_spell}, {cmp}");
            begin(&mut t, it, is_spell);
            range_with(&t, x);
            choose_x(&mut t, x);
            choose_targets(&mut t, &[giant]);
            resolve(&mut t, &[]);
            assert_eq!(t.life(1), life + i64::from(strength));
            assert_eq!(t.count("graveyards", "test.giant"), 1);
        }
    }
}
