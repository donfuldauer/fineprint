// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Optional additional costs that were announced and cannot be paid: the whole casting is reversed
//! as an illegal action (REQ-CAST-001, REQ-API-002; CR 601.2, 601.2b, 601.2h, 734.1, 734.2,
//! 702.48a, 702.194a). It is not a broken definition, so no engine fault is reported. Public API
//! only; synthetic cards only.

#[path = "spec_api_definition_error_support.rs"]
mod support;

use support::*;

const SORCERY: &str = "test.sorcery";
const WATCHER: &str = "test.watcher";
const BEARS: [&str; 3] = ["test.bear_a", "test.bear_b", "test.bear_c"];

fn offering(id: &str) -> Value {
    keyword(id, "OFFERING", json!({"quality": {"pred": "IS_CREATURE"}}))
}
fn teamwork(id: &str, n: i64) -> Value {
    keyword(id, "TEAMWORK", json!({ "n": n }))
}
/// A sorcery "gain 1 life" with these optional costs.
fn sorcery_with(cost: &str, options: &[Value]) -> CardDefinitionDSL {
    let mut all = options.to_vec();
    all.push(json!({"kind": "SPELL", "abilityId": "run", "effect": [gain(1)]}));
    card(SORCERY, "Sorcery", &[], cost, json!(all))
}
/// "Whenever you cast a spell, gain 100 life."
fn watcher() -> CardDefinitionDSL {
    let casts = json!({"kind": "CAST", "subject": you()});
    let a = triggered("w", casts, json!([gain(100)]));
    card(WATCHER, "Artifact", &[], "{0}", json!([a]))
}
fn bears() -> Vec<CardDefinitionDSL> {
    let mut all: Vec<_> = BEARS.iter().map(|id| bear(id, json!([]))).collect();
    all.push(watcher());
    all
}
/// The board: the watcher, `n` creatures and the sorcery in hand.
fn table(sorcery: CardDefinitionDSL, n: usize) -> (Live, ObjectId) {
    let mut all = bears();
    all.push(sorcery);
    let mut l = open(&all);
    field(&mut l.t, WATCHER);
    for id in &BEARS[..n] {
        field(&mut l.t, id);
    }
    let it = in_hand(&mut l.t, SORCERY);
    (l, it)
}
/// The additional costs of the pending question, which offers `n` of them: those that can be paid,
/// each on its own (CR 601.2b).
fn costs_offered(l: &Live, n: usize) -> R {
    let q = l.t.request();
    let ChoicePayload::ChooseCostsAndX {
        additional_costs,
        symbol_slots,
        ..
    } = &q.payload
    else {
        panic!("no cost question: {q:?}")
    };
    assert_eq!(additional_costs.len(), n, "{q:?}");
    let answer = R::ConfigureCosts {
        alternative: None,
        additional: (0..u32::try_from(n).unwrap()).collect(),
        x: None,
        symbol_options: symbol_slots.iter().map(|_| 0).collect(),
        harmonize: None,
    };
    q.validate(&answer).expect("offered, so it can be chosen");
    answer
}
/// Everything a reversal restores.
fn picture(l: &Live) -> Value {
    let v = l.t.view();
    let mut board: Vec<Value> = v["zones"]["battlefield"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| json!([o["cardDefId"], o["status"]["tapped"], o["counters"]]))
        .collect();
    board.sort_by_key(Value::to_string);
    json!([
        board,
        v["players"][0]["life"],
        v["players"][0]["handCount"],
        v["zones"]["stack"],
        v["zones"]["graveyards"]["PLAYER_1"]
            .as_array()
            .unwrap()
            .len(),
        v["players"][0]["manaPool"]
    ])
}
/// Announces every option and answers what follows, until player 1 has priority again. Creatures for
/// a cost are picked where they are asked for: as few as the question allows, or all if `greedy`.
fn overreach(l: &mut Live, it: ObjectId, options: usize, greedy: bool) {
    l.take(it);
    let all = costs_offered(l, options);
    l.send(all);
    for _ in 0..20 {
        if has_priority(&l.t) {
            return;
        }
        let q = l.t.request();
        let a = match &q.payload {
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                let mut picks = (1..=candidates.len()).map(|n| R::SubmitObjectSelection {
                    objects: candidates[..n].to_vec(),
                });
                let pick = if greedy {
                    picks.rfind(|a| q.validate(a).is_ok())
                } else {
                    picks.find(|a| q.validate(a).is_ok())
                };
                pick.unwrap_or_else(|| panic!("nothing can be picked: {q:?}"))
            }
            ChoicePayload::PayManaAndCosts {
                mana_abilities,
                auto_pay: false,
                ..
            } if mana_abilities.is_empty() => q.default_on_timeout.clone(),
            _ => reply(&q, true),
        };
        l.send(a);
    }
    panic!("the casting does not end: {:?}", l.t.request());
}
/// CR 734.1, 734.2: the card is back, nothing was paid, nothing triggered, no engine fault, and
/// player 1 has priority and may cast the same card without the options.
fn assert_reversed(l: &mut Live, before: &Value) {
    assert_eq!(l.t.request().chooser, P1);
    assert!(has_priority(&l.t));
    assert_eq!(&picture(l), before);
    assert_eq!(l.t.count("hands", SORCERY), 1);
    assert_eq!(l.counted(), (0, 0));
    let it = found(&l.t, "hands", SORCERY);
    let life = l.t.life(1);
    l.take(it);
    l.resolve();
    assert_eq!(l.t.life(1), life + 101, "cast once, resolved once");
    assert_eq!(l.t.count("graveyards", SORCERY), 1);
    assert_eq!(l.counted(), (0, 0));
    l.goes_on();
}

/// REQ-CAST-001, REQ-API-002, CR 601.2, 601.2b, 601.2h, 734.1, 734.2, 702.48a, 702.194a: one, two
/// or three announced costs that the board can't pay together reverse the whole casting, however
/// late that is noticed.
#[test]
fn req_cast_001_unpayable_options_reverse_the_casting() {
    let (o, t) = (offering, teamwork);
    let cases = [
        ("two offerings, one creature", vec![o("k"), o("l")], 1),
        ("two teamworks, one creature", vec![t("k", 2), t("l", 2)], 1),
        (
            "two teamworks, three creatures",
            vec![t("k", 4), t("l", 4)],
            3,
        ),
        (
            "three offerings, one creature",
            vec![o("k"), o("l"), o("m")],
            1,
        ),
        (
            "three offerings, two creatures",
            vec![o("k"), o("l"), o("m")],
            2,
        ),
        (
            "three teamworks, two creatures",
            vec![t("k", 2), t("l", 2), t("m", 2)],
            2,
        ),
        (
            "two offerings and teamwork, one creature",
            vec![o("k"), o("l"), t("m", 2)],
            1,
        ),
    ];
    each_case(
        cases.map(|(name, options, n)| (name.to_owned(), (options, n))),
        |(options, n)| {
            let (mut l, it) = table(sorcery_with("{0}", &options), n);
            let before = picture(&l);
            overreach(&mut l, it, options.len(), false);
            assert_reversed(&mut l, &before);
        },
    );
}

/// REQ-CAST-001, CR 601.2b, 601.2h: options that can't be paid are not offered. Without any other
/// option there is no question, and the spell is cast.
#[test]
fn req_cast_001_options_that_cannot_be_paid_are_not_offered() {
    let (o, t) = (offering, teamwork);
    for (options, n, offered) in [
        (vec![o("k")], 0, 0),
        (vec![t("k", 2)], 0, 0),
        (vec![t("k", 9)], 2, 0),
        (vec![o("k"), o("l")], 0, 0),
        (vec![t("k", 4), o("l")], 1, 1),
    ] {
        let (mut l, it) = table(sorcery_with("{0}", &options), n);
        if offered == 0 {
            l.take(it);
        } else {
            overreach(&mut l, it, offered, false);
        }
        assert_eq!(
            stack(&l.t),
            2,
            "cast, and the watcher triggered: {options:?}"
        );
        l.resolve();
        assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)), "{options:?}");
        l.goes_on();
    }
}

/// REQ-CAST-001, CR 601.2h, 734.1: two creatures could pay both costs, but the first one is given
/// both. The answers are legal, and the casting is reversed at the later question.
#[test]
fn req_cast_001_a_wasteful_choice_reverses_the_casting() {
    let options = [teamwork("k", 2), teamwork("l", 2)];
    let (mut l, it) = table(sorcery_with("{0}", &options), 2);
    let before = picture(&l);
    overreach(&mut l, it, 2, true);
    assert_reversed(&mut l, &before);
}

/// REQ-CAST-001, CR 601.2b, 601.2f, 601.2h, 701.21a, 701.26a, 702.48a, 702.194a: one creature pays
/// for teamwork and for offering. Tapping needs an untapped permanent and sacrificing does not, so
/// it is tapped first and then sacrificed, whatever the printed order and the order of the
/// announcement. Its mana cost reduces the total from {3} to the {1} in the pool. No question asks
/// for the order of payment, so the order that can't be paid can't be chosen.
#[test]
fn req_cast_001_one_creature_for_two_kinds_of_cost() {
    const BODY: &str = "test.body";
    for options in [
        [offering("k"), teamwork("l", 2)],
        [teamwork("l", 2), offering("k")],
    ] {
        for additional in [vec![0, 1], vec![1, 0]] {
            let body = card(BODY, "Creature", &[], "{2}", json!([]));
            let mut l = open(&[watcher(), body, sorcery_with("{3}", &options)]);
            field(&mut l.t, WATCHER);
            field(&mut l.t, BODY);
            pool(&mut l.t, units(1, &[]));
            let it = in_hand(&mut l.t, SORCERY);
            l.take(it);
            costs_offered(&l, 2);
            l.send(R::ConfigureCosts {
                alternative: None,
                additional: additional.clone(),
                x: None,
                symbol_options: vec![],
                harmonize: None,
            });
            let mut paid = vec![];
            for _ in 0..8 {
                if has_priority(&l.t) {
                    break;
                }
                let a = reply(&l.t.request(), true);
                for e in l.send(a).domain_events {
                    let e = json!(e);
                    if e["type"] == "TappedChangedEvent" {
                        assert_eq!(e["tapped"], true);
                        paid.push("tapped");
                    } else if e["from"] == "BATTLEFIELD" && e["to"] == "GRAVEYARD" {
                        paid.push("sacrificed");
                    }
                }
            }
            let case = format!("{options:?}, {additional:?}");
            assert_eq!(paid, ["tapped", "sacrificed"], "{case}");
            assert_eq!(l.t.count("graveyards", BODY), 1, "{case}");
            // The spell and the trigger of the watcher.
            assert_eq!((stack(&l.t), mana_left(&l.t)), (2, 0), "{case}");
            l.resolve();
            assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)), "{case}");
            assert_eq!(l.t.count("graveyards", SORCERY), 1, "{case}");
            l.goes_on();
        }
    }
}

/// REQ-CAST-001, CR 601.2h: control: what the board can pay is paid, and the spell is cast.
#[test]
fn req_cast_001_payable_options_are_paid() {
    for (options, n, tapped, gone) in [
        (vec![offering("k")], 1, 0, 1),
        (vec![teamwork("k", 2)], 1, 1, 0),
        (vec![offering("k"), offering("l")], 2, 0, 2),
        (vec![teamwork("k", 2), teamwork("l", 2)], 2, 2, 0),
    ] {
        let (mut l, it) = table(sorcery_with("{0}", &options), n);
        overreach(&mut l, it, options.len(), false);
        l.resolve();
        assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)), "{options:?}");
        let v = l.t.view();
        let board = v["zones"]["battlefield"].as_array().unwrap();
        let used = board
            .iter()
            .filter(|o| o["status"]["tapped"] == true)
            .count();
        assert_eq!((used, board.len()), (tapped, 1 + n - gone), "{options:?}");
        l.goes_on();
    }
}

/// REQ-CAST-001, REQ-API-002, CR 601.2h, 734.1: the only creature that can pay the announced cost
/// is also the only source of the mana, and it can't do both. A sacrifice is not offered then.
/// Teamwork is, since only its creatures are looked at, and the casting is reversed; mana that was
/// made may stay or be reversed with it, but it is not spent. The creature or its mana then pays.
#[test]
fn req_cast_001_a_mana_ability_uses_up_what_a_cost_needed() {
    const DORK: &str = "test.dork";
    let make = |cost: Value| {
        let mut a = activated(
            "make",
            json!([cost]),
            json!([{"op": "NATIVE_EFFECT", "id": "native.mana.add", "version": 1,
                "params": {"mana": "{C}"}}]),
        );
        a["isManaAbility"] = json!(true);
        bear(DORK, json!([haste(), a]))
    };
    let sacrifice = json!({"cost": "SACRIFICE", "selector": itself(), "count": lit(1)});
    let cases = [
        ("tapped for teamwork", make(tap()), vec![teamwork("k", 2)]),
        (
            "sacrificed for offering",
            make(sacrifice),
            vec![offering("k")],
        ),
    ];
    each_case(
        cases.map(|(n, d, o)| (n.to_owned(), (d, o))),
        |(dork, options)| {
            let mut l = open(&[watcher(), dork, sorcery_with("{1}", &options)]);
            field(&mut l.t, WATCHER);
            field(&mut l.t, DORK);
            let it = in_hand(&mut l.t, SORCERY);
            if options[0]["keyword"] == "TEAMWORK" {
                overreach(&mut l, it, 1, false);
                assert_eq!(l.t.request().chooser, P1);
                assert_eq!(stack(&l.t), 0, "the spell is not cast");
                assert_eq!((l.t.life(1), l.counted()), (20, (0, 0)));
                assert_eq!(l.t.count("hands", SORCERY), 1);
                // The creature is as before, or its mana is there.
                let as_before =
                    l.t.objects("battlefield", DORK)
                        .iter()
                        .any(|o| o["status"]["tapped"] == false);
                assert_eq!(mana_left(&l.t), i64::from(!as_before));
                let it = found(&l.t, "hands", SORCERY);
                l.take(it);
                l.resolve();
                assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)));
                l.goes_on();
                return;
            }
            l.take(it);
            let asked = l.resolve();
            let costs = |q: &PendingChoiceRequest| {
                matches!(q.payload, ChoicePayload::ChooseCostsAndX { .. })
            };
            assert!(!asked.iter().any(costs), "{asked:?}");
            assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)));
            l.goes_on();
        },
    );
}

/// REQ-CAST-001, REQ-API-002: a wrong answer to the cost question is refused, the question stays,
/// and the right answer then casts the spell with its option.
#[test]
fn req_api_002_a_wrong_cost_answer_is_refused() {
    let (mut l, it) = table(sorcery_with("{0}", &[offering("k"), teamwork("l", 2)]), 2);
    l.take(it);
    let all = costs_offered(&l, 2);
    for additional in [vec![2], vec![0, 0], vec![7, 1]] {
        l.refused(&R::ConfigureCosts {
            alternative: None,
            additional,
            x: None,
            symbol_options: vec![],
            harmonize: None,
        });
    }
    l.send(all);
    l.resolve();
    assert_eq!((l.t.life(1), l.counted()), (121, (0, 0)));
}

/// REQ-CAST-001, REQ-API-002, CR 734.1, 734.2: a mode is chosen whose own cost has no value. The
/// casting or activation is reversed as a whole and player 1 keeps priority; the other mode still
/// works. Whether this counts as a cost that can't be paid or as a broken definition is not
/// observable otherwise, so at most one public fault is allowed.
#[test]
fn req_cast_001_a_mode_with_a_cost_without_a_value() {
    for ((what, v), spell) in bad_values()
        .into_iter()
        .flat_map(|b| [(b.clone(), true), (b, false)])
    {
        let modes = json!({"min": 1, "max": 1, "modes": [
            {"id": "a", "cost": [{"cost": "PAY_LIFE", "amount": v}], "effect": [gain(5)]},
            {"id": "b", "effect": [gain(7)]}]});
        let mut ability = if spell {
            json!({"kind": "SPELL", "abilityId": "run", "effect": []})
        } else {
            activated("run", json!([tap()]), json!([]))
        };
        ability["modes"] = modes;
        let kind = if spell { "Sorcery" } else { "Artifact" };
        let mut l = open(&[watcher(), card(THING, kind, &[], "{0}", json!([ability]))]);
        let it = if spell {
            in_hand(&mut l.t, THING)
        } else {
            field(&mut l.t, THING);
            found(&l.t, "battlefield", THING)
        };
        field(&mut l.t, WATCHER);
        field(&mut l.t, FILLER);
        let before = picture(&l);
        let start = |l: &mut Live| {
            let all = actions(&l.t);
            let a = all.into_iter().find(|a| {
                about(a) == Some(it) || matches!(a, R::Activate { object, .. } if *object == it)
            });
            l.send(a.unwrap_or_else(|| panic!("{what}: not offered")));
            assert_eq!(l.t.request().choice_type, ChoiceType::ChooseModes);
        };
        start(&mut l);
        l.send(R::SelectModes { modes: vec![0] });
        assert!(has_priority(&l.t) && l.t.request().chooser == P1, "{what}");
        assert_eq!(picture(&l), before, "{what}");
        let faults = l.counted();
        assert!(faults.0 <= 1 && faults.1 == 0, "{what}: {faults:?}");
        start(&mut l);
        l.send(R::SelectModes { modes: vec![1] });
        l.resolve();
        let cast = if spell { 100 } else { 0 };
        assert_eq!((l.t.life(1), l.counted()), (27 + cast, faults), "{what}");
        l.goes_on();
    }
}
